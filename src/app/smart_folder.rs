//! スマートフォルダ: 現在の一覧条件から保存した複数ルールを OR 結合し、
//! 実フォルダ / 画像 / 動画 / 音声 / アーカイブを収集する flat snapshot view。

use super::*;
use crate::app::listing_sort::without_lazy_metric_request;
use crate::ui_dialogs::steady_modal;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const SMART_FOLDER_MAX_DEPTH: u32 = 40;
const SMART_FOLDER_CONFIRM_THRESHOLD: usize = 100_000;
const SMART_FOLDER_PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const METADATA_CHUNK_SIZE: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmartFolderEntryKind {
    Folder,
    Image,
    Video,
    Audio,
    Zip,
    Pdf,
    Archive,
}

impl SmartFolderEntryKind {
    fn setting_kind(self) -> crate::settings::FacetItemKind {
        match self {
            Self::Folder => crate::settings::FacetItemKind::Folder,
            Self::Image => crate::settings::FacetItemKind::Image,
            Self::Video => crate::settings::FacetItemKind::Video,
            Self::Audio => crate::settings::FacetItemKind::Audio,
            Self::Zip => crate::settings::FacetItemKind::Zip,
            Self::Pdf => crate::settings::FacetItemKind::Pdf,
            Self::Archive => crate::settings::FacetItemKind::Archive,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SmartFolderEntry {
    /// 表示上の所属 source。場所表示や将来の source facet で使う snapshot 情報。
    #[allow(dead_code)]
    pub(crate) source_id: uuid::Uuid,
    #[allow(dead_code)]
    pub(crate) source_root: PathBuf,
    pub(crate) source_order: usize,
    pub(crate) relative_parent: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) kind: SmartFolderEntryKind,
    pub(crate) mtime: i64,
    pub(crate) file_size: Option<i64>,
    /// 安価な条件を通過したルールの definition.rules 上の index。prepare の ★ / タグ /
    /// 編集状態条件はこの集合を OR 評価する。
    pub(crate) matching_rule_indices: Vec<usize>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SmartFolderDiag {
    pub(crate) dirs_scanned: usize,
    pub(crate) containers_found: usize,
    pub(crate) source_failures: usize,
    pub(crate) source_failure_details: Vec<(PathBuf, String)>,
    pub(crate) read_dir_errors: usize,
    pub(crate) entry_errors: usize,
    pub(crate) file_type_errors: usize,
    pub(crate) metadata_errors: usize,
    pub(crate) depth_limit_hits: usize,
    pub(crate) visited_skips: usize,
    pub(crate) duplicates_removed: usize,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SmartFolderProgress {
    pub(crate) phase: SmartFolderPhase,
    pub(crate) completed: usize,
    pub(crate) total: usize,
    pub(crate) dirs_scanned: usize,
    pub(crate) containers_found: usize,
    pub(crate) current_dir: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SmartFolderPhase {
    #[default]
    Scanning,
    Ratings,
    Tags,
    Adjustments,
    Bookmarks,
    Filtering,
    Sorting,
    Building,
}

impl SmartFolderPhase {
    fn label(self) -> &'static str {
        match self {
            Self::Scanning => "検索元を走査中",
            Self::Ratings => "レーティングを読み込み中",
            Self::Tags => "タグを読み込み中",
            Self::Adjustments => "編集状態を確認中",
            Self::Bookmarks => "ブックマークを確認中",
            Self::Filtering => "条件を適用中",
            Self::Sorting => "並び順を計算中",
            Self::Building => "一覧を構築中",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SmartFolderSnapshot {
    pub(crate) file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    pub(crate) definition: crate::settings::SmartFolderDefinition,
    pub(crate) entries: Arc<Vec<SmartFolderEntry>>,
    /// 動画 path の正規化キー -> 同じ物理フォルダで一覧から除外した同名画像。
    pub(crate) video_thumb_overrides: HashMap<String, PathBuf>,
    pub(crate) diag: SmartFolderDiag,
}

struct SmartFolderScanResult {
    snapshot: SmartFolderSnapshot,
}

enum SmartFolderScanEvent {
    Progress(SmartFolderProgress),
    Done(SmartFolderScanResult),
    Cancelled,
}

pub(crate) struct SmartFolderPending {
    definition_id: uuid::Uuid,
    generation: u64,
    refresh: bool,
    /// Tombstones already present when this filesystem scan began. A successful fresh snapshot
    /// supersedes them; tombstones added later must still be applied to the scan result.
    tombstones_at_start: HashSet<String>,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<SmartFolderScanEvent>,
}

#[cfg(test)]
impl App {
    /// Fixed worker snapshots for geometry tests; never submit filesystem or metadata work.
    pub(crate) fn dialog_stability_smart(&mut self, ctx: &egui::Context, kind: u8) {
        fn receiver<T: Send + 'static>(
            ctx: &egui::Context,
            salt: &'static str,
        ) -> mpsc::Receiver<T> {
            let (tx, rx) = mpsc::channel();
            ctx.data_mut(|data| {
                data.insert_temp(egui::Id::unique(salt), Arc::new(std::sync::Mutex::new(tx)))
            });
            rx
        }
        let definition = crate::settings::SmartFolderDefinition::new("安定性テスト");
        let id = definition.id;
        self.settings.smart_folders = vec![definition.clone()];
        self.current_folder = Some(crate::data_dir::get());
        let scan = SmartFolderPending {
            definition_id: id,
            generation: self.smart_folder_generation,
            refresh: false,
            tombstones_at_start: Default::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            rx: receiver(ctx, "late_smart_scan"),
        };
        let confirm = SmartFolderConfirmPending {
            snapshot: SmartFolderSnapshot {
                file_type_visibility: Default::default(),
                definition,
                entries: Arc::new(vec![]),
                video_thumb_overrides: Default::default(),
                diag: Default::default(),
            },
            result_count: 120_000,
            membership: None,
            membership_revision: None,
            generation: self.smart_folder_generation,
            refresh: false,
            tombstones_at_start: Default::default(),
        };
        self.smart_folder_progress = Some(SmartFolderProgress::default());
        match kind {
            0 => self.smart_folder_pending = Some(scan),
            1 => {
                self.smart_folder_prepare_pending = Some(SmartFolderPreparePending {
                    definition_id: id,
                    generation: self.smart_folder_generation,
                    cancel: Arc::new(AtomicBool::new(false)),
                    rx: receiver(ctx, "late_smart_prepare"),
                })
            }
            2 => self.smart_folder_confirm_pending = Some(Box::new(confirm)),
            3 | 4 => {
                let navigation = self
                    .capture_smart_list_navigation(&SmartTransitionIntent::Refresh)
                    .expect("fixture source lease");
                self.smart_folder_transition = Some(Box::new(SmartFolderTransition {
                    restore_intent: super::StartupListIntent::ExplicitList,
                    request_id: self.smart_folder_transition_sequence,
                    navigation,
                    intent: SmartTransitionIntent::Refresh,
                    target: SmartFolderTransitionTarget::Root(
                        super::top_level_grid_view::SmartFolderViewState::root(id, vec![]),
                    ),
                    progress: SmartFolderProgress::default(),
                    phase: if kind == 3 {
                        SmartFolderTransitionPhase::RootScan(scan)
                    } else {
                        SmartFolderTransitionPhase::RootConfirm(confirm)
                    },
                }));
            }
            _ => panic!("unknown inert smart state"),
        }
    }
}

impl SmartFolderPending {
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(crate) struct SmartFolderConfirmPending {
    snapshot: SmartFolderSnapshot,
    /// Exact result count after saved rating/tag/edit filters were applied.  This is separate
    /// from `snapshot.entries.len()`, which is only the cheap filesystem-candidate upper bound.
    result_count: usize,
    /// Membership metadata already loaded by the exact-count worker. Reuse it after confirmation
    /// so a 700k-candidate rating query is not repeated just to materialize a small result.
    membership: Option<EvaluatedSmartFolderMembership>,
    membership_revision: Option<u64>,
    generation: u64,
    refresh: bool,
    tombstones_at_start: HashSet<String>,
}

struct CountedSmartFolder {
    snapshot: SmartFolderSnapshot,
    result_count: usize,
    membership: EvaluatedSmartFolderMembership,
    metadata_revision: u64,
    refresh: bool,
    tombstones_at_start: HashSet<String>,
}

struct PreparedSmartFolder {
    snapshot: SmartFolderSnapshot,
    presentation: SmartFolderPresentation,
    items: Vec<GridItem>,
    image_metas: Vec<Option<(i64, i64)>>,
    video_items: Vec<(usize, PathBuf, u64)>,
    metadata: super::subfolder_expansion::PreparedSubfolderMetadata,
    resort_metadata: Arc<ReusedSmartFolderMetadata>,
    item_rating_masks: Option<Vec<[bool; 6]>>,
    /// Metadata generation captured before the worker opened its DB snapshots. Installation
    /// rejects this result if an edit/tag/rating write advanced the UI-side generation.
    metadata_revision: u64,
    rating_write_generation: u64,
    rating_sort_failed: bool,
    refresh: bool,
    /// True only for a newly completed filesystem scan.  Its snapshot is authoritative and may
    /// retire the previous generation's delete tombstones after successful installation.
    authoritative_rescan: bool,
    authoritative_ignored_tombstones: HashSet<String>,
    applied_tombstones: HashSet<String>,
}

/// Type-erased ownership sent to the smart-folder drop worker. Payloads are never read again;
/// only their destructors matter. Keeping the type `Send` makes the UI-to-worker ownership
/// boundary explicit while allowing both cached metadata and complete prepared results.
pub(crate) type RetiredSmartFolderPayload = Box<dyn Send + 'static>;

/// Cancel in-flight work and move every owner that can retain a large queued result into the
/// payload-drop lane.  Dropping only the receiver on the UI thread is not cheap: a `Done` message
/// may already contain a million-entry snapshot/prepared grid, and a confirmation owner retains
/// the scanned snapshot directly.
fn cancelled_smart_folder_payloads(
    scan: Option<SmartFolderPending>,
    prepare: Option<SmartFolderPreparePending>,
    confirm: Option<Box<SmartFolderConfirmPending>>,
) -> Vec<RetiredSmartFolderPayload> {
    let mut retired = Vec::with_capacity(3);
    if let Some(pending) = scan {
        pending.cancel();
        retired.push(Box::new(pending) as RetiredSmartFolderPayload);
    }
    if let Some(pending) = prepare {
        pending.cancel();
        retired.push(Box::new(pending) as RetiredSmartFolderPayload);
    }
    if let Some(confirm) = confirm {
        retired.push(confirm as RetiredSmartFolderPayload);
    }
    retired
}

/// Path-keyed state retained from the currently installed smart-folder generation.  A sort-only
/// rebuild changes indices, not membership or metadata, so it can remap these values without
/// reopening every metadata database.
#[derive(Default)]
pub(crate) struct ReusedSmartFolderMetadata {
    /// Normalized keys are tied to `snapshot.entries` by index. Sort-only prepares reuse the Arc
    /// instead of allocating one String per entry again.
    normalized_keys: Arc<Vec<String>>,
    /// Membership in the same snapshot generation. Entry indices avoid cloning every included
    /// path and doing a HashSet lookup for each candidate during a sort-only prepare.
    included_entry_indices: Arc<Vec<usize>>,
    rating_masks: Option<Arc<Vec<[bool; 6]>>>,
    ratings_by_path: HashMap<String, u8>,
    tags_by_path: HashMap<String, Vec<String>>,
    local_adjust_paths: HashSet<String>,
    adjustment_by_path: HashMap<String, crate::adjustment::AdjustParams>,
    export_crop_by_path: HashMap<String, crate::export_crop::CropSettings>,
    view_trim_by_path: HashMap<String, crate::view_trim::ViewTrimPageOverride>,
    mask_paths: HashSet<String>,
    conceal_paths: HashSet<String>,
    comic_paths: HashSet<String>,
    folder_pin_map: HashMap<String, crate::folder_thumb_pins::FolderPin>,
    converted_archive_cache_paths: ConvertedArchiveSources,
}

/// The already-materialized root grid is moved here while the user is inside a folder, PDF, or
/// archive opened from the smart folder. Moving (rather than cloning) keeps million-row sessions
/// bounded, and restoring this state does not run the metadata/filter/sort/build pipeline again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SmartFolderPreparedGridMode {
    Thumbnail { cols: usize },
    Details,
}

impl SmartFolderPreparedGridMode {
    fn current(settings: &crate::settings::Settings) -> Self {
        match settings.grid_view_mode {
            crate::settings::GridViewMode::Thumbnail => Self::Thumbnail {
                cols: settings.grid_cols.max(1),
            },
            crate::settings::GridViewMode::Details => Self::Details,
        }
    }
}

struct SmartFolderPreparedGridLayout {
    /// The offset and the auto-aspect state that determined its row height are one snapshot.
    /// `AutoAspectState::samples` is also index-keyed, so moving only the resolved aspect would
    /// leave the restored grid with another context's decision inputs.
    grid_scroll: super::GridScrollState,
    auto_aspect: crate::auto_aspect::AutoAspectState,
    /// This is comparison-only: changed user settings are never restored. A mismatch asks the
    /// ordinary folder-navigation scroll owner to keep `selected` visible in the new layout.
    mode: SmartFolderPreparedGridMode,
    window_inner_size: Option<[f32; 2]>,
}

impl SmartFolderPreparedGridLayout {
    fn matches_current_layout(&self, app: &App) -> bool {
        fn size_matches(left: Option<[f32; 2]>, right: Option<[f32; 2]>) -> bool {
            match (left, right) {
                (Some(left), Some(right)) => {
                    (left[0] - right[0]).abs() <= 0.5 && (left[1] - right[1]).abs() <= 0.5
                }
                (None, None) => true,
                _ => false,
            }
        }

        self.mode == SmartFolderPreparedGridMode::current(&app.settings)
            && size_matches(self.window_inner_size, app.last_inner_size)
    }
}

pub(crate) struct SmartFolderPreparedGrid {
    items: Vec<GridItem>,
    page_identity_index: Arc<super::file_type_resume::PreparedPageIdentityIndex>,
    thumbnails: Vec<ThumbnailState>,
    image_metas: Vec<Option<(i64, i64)>>,
    video_thumb_overrides: HashMap<String, PathBuf>,
    selected: Option<usize>,
    grid_click_selection_anchor_index: Option<usize>,
    layout: SmartFolderPreparedGridLayout,
    checked: HashSet<usize>,
    visible_indices: Vec<usize>,
    details_order: Vec<usize>,
    show_search_bar: bool,
    /// Pinned drafts belong to the input, never to this parked listing.
    temporary_search_query: Option<String>,
    search_filter: Option<super::LocalSearchFilter>,
    search_filter_origin_folder: Option<PathBuf>,
    rating_cache: HashMap<usize, u8>,
    tags_cache: HashMap<String, Vec<String>>,
    local_adjust_pages: HashSet<usize>,
    adjustment_page_params: HashMap<usize, crate::adjustment::AdjustParams>,
    export_crop_page_settings: HashMap<usize, crate::export_crop::CropSettings>,
    view_trim_page_overrides: HashMap<usize, crate::view_trim::ViewTrimPageOverride>,
    mask_pages: HashSet<usize>,
    conceal_pages: HashSet<usize>,
    comic_pages: HashSet<usize>,
    folder_pin_map: HashMap<String, crate::folder_thumb_pins::FolderPin>,
    converted_archive_cache_paths: ConvertedArchiveSources,
    color_cache_map: Option<Arc<std::sync::RwLock<HashMap<String, crate::catalog::CacheEntry>>>>,
    color_catalog: Option<Arc<crate::catalog::CatalogDb>>,
}

fn remap_smart_folder_grid_index(index: usize, removed: &[usize]) -> Option<usize> {
    if removed.binary_search(&index).is_ok() {
        return None;
    }
    Some(index - removed.partition_point(|removed_index| *removed_index < index))
}

fn remap_smart_folder_grid_set(values: &mut HashSet<usize>, removed: &[usize]) {
    *values = values
        .drain()
        .filter_map(|index| remap_smart_folder_grid_index(index, removed))
        .collect();
}

fn remap_smart_folder_grid_map<T>(values: &mut HashMap<usize, T>, removed: &[usize]) {
    *values = values
        .drain()
        .filter_map(|(index, value)| {
            remap_smart_folder_grid_index(index, removed).map(|index| (index, value))
        })
        .collect();
}

impl SmartFolderPreparedGrid {
    fn remove_paths(
        &mut self,
        removed_paths: &HashSet<String>,
    ) -> Option<Arc<super::file_type_resume::PreparedPageIdentityIndex>> {
        let removed = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let path = item.drag_source_path()?;
                smart_folder_path_is_removed(
                    &crate::path_key::normalize_keep_drive(path),
                    removed_paths,
                )
                .then_some(index)
            })
            .collect::<Vec<_>>();
        if removed.is_empty() {
            return None;
        }
        let page_identity_index =
            Arc::new(self.page_identity_index.without_removed_indices(&removed));
        let retired_index = std::mem::replace(&mut self.page_identity_index, page_identity_index);
        for &index in removed.iter().rev() {
            self.items.remove(index);
            self.thumbnails.remove(index);
            self.image_metas.remove(index);
        }
        let remap_indices = |values: &mut Vec<usize>| {
            *values = values
                .drain(..)
                .filter_map(|index| remap_smart_folder_grid_index(index, &removed))
                .collect();
        };
        remap_indices(&mut self.visible_indices);
        remap_indices(&mut self.details_order);
        remap_smart_folder_grid_set(&mut self.checked, &removed);
        if let Some(filter) = self.search_filter.as_mut() {
            remap_smart_folder_grid_set(filter, &removed);
        }
        remap_smart_folder_grid_set(&mut self.local_adjust_pages, &removed);
        remap_smart_folder_grid_set(&mut self.mask_pages, &removed);
        remap_smart_folder_grid_set(&mut self.conceal_pages, &removed);
        remap_smart_folder_grid_set(&mut self.comic_pages, &removed);
        remap_smart_folder_grid_map(&mut self.rating_cache, &removed);
        remap_smart_folder_grid_map(&mut self.adjustment_page_params, &removed);
        remap_smart_folder_grid_map(&mut self.export_crop_page_settings, &removed);
        remap_smart_folder_grid_map(&mut self.view_trim_page_overrides, &removed);
        remap_smart_folder_grid_map(&mut self.layout.auto_aspect.samples, &removed);
        self.layout.auto_aspect.streak = None;
        self.grid_click_selection_anchor_index = self
            .grid_click_selection_anchor_index
            .and_then(|index| remap_smart_folder_grid_index(index, &removed));
        if let Some(index) = self.selected {
            let surviving_cursor = remap_smart_folder_grid_index(index, &removed);
            let target = surviving_cursor.or_else(|| {
                (!self.items.is_empty()).then(|| {
                    (index - removed.partition_point(|removed_index| *removed_index < index))
                        .min(self.items.len() - 1)
                })
            });
            if surviving_cursor.is_some() {
                self.selected = target;
            } else {
                super::apply_grid_cursor_move_indices(
                    &mut self.selected,
                    &mut self.grid_click_selection_anchor_index,
                    target,
                    super::GridCursorMove::Move,
                );
            }
        }
        self.tags_cache
            .retain(|path, _| !smart_folder_path_is_removed(path, removed_paths));
        self.video_thumb_overrides.retain(|video_path, image_path| {
            !smart_folder_path_is_removed(video_path, removed_paths)
                && !smart_folder_path_is_removed(
                    &crate::path_key::normalize_keep_drive(image_path),
                    removed_paths,
                )
        });
        self.folder_pin_map
            .retain(|path, _| !smart_folder_path_is_removed(path, removed_paths));
        self.converted_archive_cache_paths.retain(|path, state| {
            !smart_folder_path_is_removed(path, removed_paths)
                && state.load_path().is_none_or(|cache_path| {
                    !smart_folder_path_is_removed(
                        &crate::path_key::normalize_keep_drive(cache_path),
                        removed_paths,
                    )
                })
        });
        Some(retired_index)
    }
}

/// One owner for the settled session boundary. `TopLevelGridView` drops this value on every
/// explicit top-level transition (`begin`) and preserves it only for same-smart-folder scoped
/// navigation (`replace_surface`). History can still retain `SmartFolderViewState`, but it cannot
/// retain this snapshot/result owner after the session has been left.
pub(crate) struct SmartFolderSession {
    definition_id: uuid::Uuid,
    snapshot: Option<SmartFolderSnapshot>,
    resort_metadata: Option<Arc<ReusedSmartFolderMetadata>>,
    item_rating_masks: Option<Vec<[bool; 6]>>,
    /// Number of installed root rows satisfying the Smart Folder rule, before UI filters.
    pub(crate) rating_rule_qualifying_count: usize,
    /// Ctrl+F matches among rule-qualified rows, before other temporary UI filters.
    pub(crate) rating_rule_search_match_count: usize,
    rating_membership_generation: u64,
    rating_membership_pending: Option<SmartFolderRatingMembershipPending>,
    presentation: SmartFolderPresentation,
    metadata_revision: u64,
    /// Provenance of the staged navigation that installed this visible session. A Remote
    /// fullscreen restore can wait for this exact adoption instead of mistaking old rows for
    /// the refreshed result.
    adopted_request_id: Option<u64>,
    phase: SmartFolderOpenPhase,
}

enum SmartFolderOpenPhase {
    Root,
    Child {
        logical_path: PathBuf,
        parked_root: SmartFolderRootPayload,
    },
}

/// A resident Smart root has an exact moved grid. A no-resident history continuation has never
/// displayed its prepared root, so it keeps the worker result instead of fabricating a UI grid.
enum SmartFolderRootPayload {
    Visible(SmartFolderPreparedGrid),
    Offscreen(Box<PreparedSmartFolder>),
}

impl SmartFolderOpenPhase {
    fn visible(&self) -> &Self {
        self
    }

    fn into_parked_root(self) -> Option<SmartFolderRootPayload> {
        match self {
            Self::Root => None,
            Self::Child { parked_root, .. } => Some(parked_root),
        }
    }

    fn parked_root_mut(&mut self) -> Option<&mut SmartFolderPreparedGrid> {
        match self {
            Self::Root => None,
            Self::Child { parked_root, .. } => match parked_root {
                SmartFolderRootPayload::Visible(grid) => Some(grid),
                SmartFolderRootPayload::Offscreen(_) => None,
            },
        }
    }

    fn offscreen_root(&self) -> Option<&PreparedSmartFolder> {
        match self.visible() {
            Self::Child {
                parked_root: SmartFolderRootPayload::Offscreen(prepared),
                ..
            } => Some(prepared),
            _ => None,
        }
    }

    fn offscreen_root_mut(&mut self) -> Option<&mut PreparedSmartFolder> {
        match self {
            Self::Child {
                parked_root: SmartFolderRootPayload::Offscreen(prepared),
                ..
            } => Some(prepared),
            _ => None,
        }
    }
}

pub(crate) enum SmartFolderOpenOrigin {
    Direct(super::top_level_grid_view::TopLevelGridRestore),
    ReturnReprepare {
        prior: super::top_level_grid_view::TopLevelGridRestore,
        anchor: Option<PathBuf>,
    },
}

impl SmartFolderOpenOrigin {
    fn prior(&self) -> &super::top_level_grid_view::TopLevelGridRestore {
        match self {
            Self::Direct(prior) | Self::ReturnReprepare { prior, .. } => prior,
        }
    }

    fn into_prior(self) -> super::top_level_grid_view::TopLevelGridRestore {
        match self {
            Self::Direct(prior) | Self::ReturnReprepare { prior, .. } => prior,
        }
    }
}

impl SmartFolderSession {
    pub(super) fn append_cover_cache_inputs(
        &self,
        inputs: &mut super::cover_rotation_cache::CoverCacheInputs,
        settings: &crate::settings::Settings,
        pin_db: Option<&Arc<crate::folder_thumb_pins::FolderThumbPinDb>>,
    ) {
        if let SmartFolderOpenPhase::Child {
            parked_root: SmartFolderRootPayload::Visible(grid),
            ..
        } = &self.phase
        {
            let pool =
                super::ThumbnailPoolCatalog::View(smart_folder_synthetic_path(self.definition_id));
            inputs.grid(
                &grid.items,
                &grid.thumbnails,
                None,
                None,
                &grid.converted_archive_cache_paths,
                &pool,
                grid.color_cache_map.as_ref(),
                settings,
                pin_db,
            );
        }
    }

    fn new(
        snapshot: SmartFolderSnapshot,
        resort_metadata: Arc<ReusedSmartFolderMetadata>,
        item_rating_masks: Option<Vec<[bool; 6]>>,
        rating_membership_generation: u64,
        presentation: SmartFolderPresentation,
        metadata_revision: u64,
    ) -> Self {
        Self {
            definition_id: snapshot.definition.id,
            snapshot: Some(snapshot),
            resort_metadata: Some(resort_metadata),
            item_rating_masks,
            rating_rule_qualifying_count: 0,
            rating_rule_search_match_count: 0,
            rating_membership_generation,
            rating_membership_pending: None,
            presentation,
            metadata_revision,
            adopted_request_id: None,
            phase: SmartFolderOpenPhase::Root,
        }
    }

    pub(crate) fn definition_id(&self) -> uuid::Uuid {
        self.definition_id
    }

    #[cfg(all(windows, feature = "test-script"))]
    pub(crate) fn test_script_phase(&self) -> &'static str {
        match self.phase.visible() {
            SmartFolderOpenPhase::Root => "Root",
            SmartFolderOpenPhase::Child { .. } => "Child",
        }
    }

    /// The resident root has one snapshot owner: either the installed session or the parked
    /// offscreen prepare result. Its scan entries remain stable across deletes; tombstones carry
    /// removals until the next prepare, as they do for an installed root.
    fn root_snapshot(&self) -> Option<&SmartFolderSnapshot> {
        self.phase
            .offscreen_root()
            .map(|prepared| &prepared.snapshot)
            .or(self.snapshot.as_ref())
    }

    fn root_snapshot_mut(&mut self) -> Option<&mut SmartFolderSnapshot> {
        if let Some(prepared) = self.phase.offscreen_root_mut() {
            Some(&mut prepared.snapshot)
        } else {
            self.snapshot.as_mut()
        }
    }

    fn root_resort_metadata(&self) -> Option<Arc<ReusedSmartFolderMetadata>> {
        self.phase
            .offscreen_root()
            .map(|prepared| Arc::clone(&prepared.resort_metadata))
            .or_else(|| self.resort_metadata.clone())
    }

    #[cfg(test)]
    pub(crate) fn has_reused_metadata(&self) -> bool {
        self.resort_metadata.is_some()
    }

    #[cfg(test)]
    pub(crate) fn has_prepared_grid(&self) -> bool {
        matches!(self.phase.visible(), SmartFolderOpenPhase::Child { .. })
    }

    #[cfg(test)]
    pub(crate) fn has_offscreen_root(&self) -> bool {
        self.phase.offscreen_root().is_some()
    }

    fn owns_load(&self, path: &Path, source_alias: Option<&Path>) -> bool {
        let matches_load = |target: &Path| {
            crate::folder_tree::path_eq(target, path)
                || source_alias.is_some_and(|alias| crate::folder_tree::path_eq(target, alias))
        };
        match &self.phase {
            SmartFolderOpenPhase::Child { logical_path, .. } => matches_load(logical_path),
            SmartFolderOpenPhase::Root => false,
        }
    }

    fn returned_to_root(&mut self) {
        self.phase = SmartFolderOpenPhase::Root;
    }

    fn active_root_entry(
        &self,
        state: &super::top_level_grid_view::SmartFolderViewState,
    ) -> Option<PathBuf> {
        (state.definition_id == self.definition_id)
            .then_some(self.phase.visible())
            .and_then(|phase| match phase {
                SmartFolderOpenPhase::Child { logical_path, .. } => Some(logical_path.as_path()),
                _ => None,
            })
            .and_then(|path| match &state.position {
                super::top_level_grid_view::SmartFolderPosition::Container {
                    root_entry, ..
                } => Some(root_entry.as_path()),
                _ => state.containing_entry(path),
            })
            .map(Path::to_path_buf)
    }

    fn root_parent_target(&self) -> bool {
        matches!(self.phase.visible(), SmartFolderOpenPhase::Child { .. })
    }
}

static SMART_FOLDER_SESSION_DROP_BACKLOG: OnceLock<Mutex<Vec<RetiredSmartFolderPayload>>> =
    OnceLock::new();

pub(super) fn retire_smart_folder_session_payloads(values: Vec<RetiredSmartFolderPayload>) {
    let backlog = SMART_FOLDER_SESSION_DROP_BACKLOG.get_or_init(|| Mutex::new(Vec::new()));
    let mut retired = std::mem::take(&mut *backlog.lock().unwrap());
    retired.extend(values);
    if retired.is_empty() {
        return;
    }
    let (tx, rx) = mpsc::channel::<Vec<RetiredSmartFolderPayload>>();
    let spawn = std::thread::Builder::new()
        .name("smart-folder-session-drop".into())
        .spawn(move || {
            if let Ok(retired) = rx.recv() {
                drop(retired);
            }
        });
    if let Ok(_thread) = spawn {
        if let Err(error) = tx.send(retired) {
            backlog.lock().unwrap().extend(error.0);
        }
        return;
    }
    backlog.lock().unwrap().extend(retired);
}

impl Drop for SmartFolderSession {
    fn drop(&mut self) {
        let mut retired = Vec::with_capacity(4);
        if let Some(pending) = self.rating_membership_pending.take() {
            pending.cancel.store(true, Ordering::Relaxed);
            retired.push(Box::new(pending) as RetiredSmartFolderPayload);
        }
        if let Some(snapshot) = self.snapshot.take() {
            retired.push(Box::new(snapshot) as RetiredSmartFolderPayload);
        }
        if let Some(metadata) = self.resort_metadata.take() {
            retired.push(Box::new(metadata) as RetiredSmartFolderPayload);
        }
        if let Some(grid) =
            std::mem::replace(&mut self.phase, SmartFolderOpenPhase::Root).into_parked_root()
        {
            retired.push(Box::new(grid) as RetiredSmartFolderPayload);
        }
        retire_smart_folder_session_payloads(retired);
    }
}

struct SmartFolderRatingMembershipPending {
    definition_id: uuid::Uuid,
    write_generation: u64,
    metadata_revision: u64,
    page_edit_revision: u64,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<Option<SmartFolderRatingMembershipPrepared>, String>>,
}

struct SmartFolderRatingMembershipSource {
    context_id: super::viewer_context_registry::ViewerContextId,
    items_generation: u64,
    item_count: usize,
    page_identity_index: Arc<super::file_type_resume::PreparedPageIdentityIndex>,
}

struct SmartFolderRatingMembershipPrepared {
    prepared: PreparedSmartFolder,
    source: SmartFolderRatingMembershipSource,
    page_identity_index: Arc<super::file_type_resume::PreparedPageIdentityIndex>,
    append_slots: Vec<Option<usize>>,
}

fn prepare_smart_rating_membership_index(
    mut prepared: PreparedSmartFolder,
    source: SmartFolderRatingMembershipSource,
    mut current_keys: HashSet<String>,
    ratings: &HashMap<String, u8>,
) -> SmartFolderRatingMembershipPrepared {
    let masks = prepared
        .item_rating_masks
        .as_ref()
        .expect("rating-rule membership worker");
    let mut append_slots = vec![None; prepared.items.len()];
    let mut entrants = Vec::new();
    for (local_index, (item, mask)) in prepared.items.iter().zip(masks).enumerate() {
        let Some(path) = item.drag_source_path() else {
            continue;
        };
        let key = crate::adjustment_db::normalize_path(path);
        if current_keys.contains(&key) {
            continue;
        }
        let stars = ratings
            .get(&key)
            .copied()
            .or_else(|| prepared.metadata.rating_cache.get(&local_index).copied())
            .unwrap_or(0);
        if !mask[stars.min(5) as usize] {
            continue;
        }
        current_keys.insert(key);
        prepared.metadata.rating_cache.insert(local_index, stars);
        append_slots[local_index] = Some(source.item_count + entrants.len());
        entrants.push(item.clone());
    }
    let page_identity_index = if entrants.is_empty() {
        Arc::clone(&source.page_identity_index)
    } else {
        let additions = super::file_type_resume::PreparedPageIdentityIndex::prepare(
            &entrants,
            None,
            source.page_identity_index.policy.clone(),
        );
        let slots = (0..entrants.len())
            .map(|index| Some(source.item_count + index))
            .collect::<Vec<_>>();
        Arc::new(
            source
                .page_identity_index
                .with_mapped_additions(&additions, &slots),
        )
    };
    SmartFolderRatingMembershipPrepared {
        prepared,
        source,
        page_identity_index,
        append_slots,
    }
}

enum SmartFolderPrepareEvent {
    Progress(SmartFolderProgress),
    Counted(Box<CountedSmartFolder>),
    Done(Box<PreparedSmartFolder>),
    Cancelled,
    Error(String),
}

pub(crate) struct SmartFolderPreparePending {
    definition_id: uuid::Uuid,
    generation: u64,
    cancel: Arc<AtomicBool>,
    rx: mpsc::Receiver<SmartFolderPrepareEvent>,
}

/// A staged Smart navigation is authorized by the visible owner's meaning, not by its item
/// generation. A PDF placeholder may finish verification while this request is waiting; that
/// changes `items_generation` without handing navigation authority to a different viewer.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SmartFolderSourceIdentity {
    Folder(Option<PathBuf>),
    Search {
        view: super::top_level_grid_view::TopLevelSearchView,
        query: String,
        executed: String,
        location: Option<PathBuf>,
    },
    Smart {
        definition_id: uuid::Uuid,
        location: Option<PathBuf>,
    },
    Collection {
        identity: super::top_level_grid_view::CollectionGridIdentity,
        position: super::top_level_grid_view::CollectionGridPosition,
    },
    Other(super::top_level_grid_view::TopLevelGridSurface),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SmartFolderSourceLease {
    context_id: super::viewer_context_registry::ViewerContextId,
    /// Stable for a single top-level owner even when its rows/revision finish loading.
    surface_generation: u64,
    quick_slot: Option<super::QuickFolderSlotId>,
    source: SmartFolderSourceIdentity,
}

/// The next Smart navigation has exactly one worker phase and does not borrow the installed
/// surface. Installed Smart presentation work and a new navigation are different owners.
enum SmartFolderTransitionPhase {
    RootScan(SmartFolderPending),
    RootCount(SmartFolderPreparePending),
    RootConfirm(SmartFolderConfirmPending),
    RootPrepare(SmartFolderPreparePending),
    RootReady(Box<PreparedSmartFolder>),
    ChildPreflight {
        root: SmartFolderTransitionRoot,
        child: SmartPhysicalPreflight,
    },
    ChildReady {
        root: SmartFolderTransitionRoot,
        child: SmartPhysicalReady,
    },
    Retired,
}

enum SmartFolderTransitionRoot {
    Resident,
    Offscreen(Box<PreparedSmartFolder>),
}

#[derive(Clone)]
struct SmartChildSource {
    // The Smart row and favorite/history owner, including a Save PDF continuation's EPUB.
    logical_source: crate::pdf_loader::LeasedEpubPath,
    // The file read by the worker; Save PDF may redirect this to the sibling PDF.
    load_path: PathBuf,
}

impl SmartChildSource {
    fn try_new(
        logical_source: PathBuf,
        load_path: PathBuf,
    ) -> Result<Self, super::OpenAdmissionRefusal> {
        Ok(Self {
            logical_source: crate::pdf_loader::LeasedEpubPath::try_new(logical_source)
                .map_err(super::OpenAdmissionRefusal::from)?,
            load_path,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmartChildKind {
    Folder,
    Pdf,
    Zip,
    ConvertibleArchive,
}

/// A successful directory read corrects the candidate's navigation kind without replacing
/// the mounted root's entry Arc before its currentness check.
fn reconcile_smart_directory_position(
    state: &mut super::top_level_grid_view::SmartFolderViewState,
    path: &Path,
) {
    use super::top_level_grid_view::SmartFolderPosition;
    match &mut state.position {
        SmartFolderPosition::Scoped {
            current,
            current_kind,
            ..
        } if crate::folder_tree::path_eq(current, path) => {
            *current_kind = SmartChildKind::Folder;
        }
        SmartFolderPosition::Container {
            root_entry,
            current,
        } if crate::folder_tree::path_eq(root_entry, path)
            && crate::folder_tree::path_eq(current, path) =>
        {
            if let Some(entry_index) = state
                .navigation_entries
                .iter()
                .position(|entry| crate::folder_tree::path_eq(&entry.logical_path, path))
            {
                state.position = SmartFolderPosition::Scoped {
                    entry_index,
                    entry_root: path.to_path_buf(),
                    current: path.to_path_buf(),
                    current_kind: SmartChildKind::Folder,
                    back_stack: Vec::new(),
                };
            }
        }
        _ => {}
    }
}

fn reconcile_smart_directory_entry(
    entries: &mut [super::top_level_grid_view::SmartRootNavEntry],
    path: &Path,
) {
    if let Some(entry) = entries
        .iter_mut()
        .find(|entry| crate::folder_tree::path_eq(&entry.logical_path, path))
    {
        entry.kind = SmartChildKind::Folder;
    }
}

fn smart_root_navigation_entries<'a>(
    items: impl IntoIterator<Item = &'a GridItem>,
) -> Vec<super::top_level_grid_view::SmartRootNavEntry> {
    use super::top_level_grid_view::SmartRootNavEntry;
    items
        .into_iter()
        .filter_map(|item| {
            let (logical_path, kind) = match item {
                GridItem::Folder(path) => (path, SmartChildKind::Folder),
                GridItem::PdfFile(path) => (path, SmartChildKind::Pdf),
                GridItem::ZipFile(path) => (path, SmartChildKind::Zip),
                GridItem::ConvertibleArchive { path, .. } => {
                    (path, SmartChildKind::ConvertibleArchive)
                }
                _ => return None,
            };
            Some(SmartRootNavEntry {
                logical_path: logical_path.clone(),
                kind,
            })
        })
        .collect()
}

enum SmartFolderTransitionTarget {
    Root(super::top_level_grid_view::SmartFolderViewState),
    Child {
        state: super::top_level_grid_view::SmartFolderViewState,
        source: SmartChildSource,
        kind: SmartChildKind,
        auto_fullscreen: bool,
        effects: SmartPhysicalOpenEffects,
        archive_commit: Option<super::SmartFolderArchiveCommit>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmartHistoryDirection {
    Back,
    Forward,
}

#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Status vocabulary for retained request/adoption identity verification; runtime currently uses direct owner checks"
    )
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SmartFolderRequestStatus {
    Pending,
    Adopted,
    Retired,
}

pub(crate) enum StagedSmartHistoryAction {
    Handled,
    Dispatch {
        target: super::FolderNavHistoryEntry,
        navigation: super::MainListNavigation,
    },
}

enum SmartTransitionIntent {
    Direct {
        origin: Option<Box<super::top_level_grid_view::TopLevelGridOrigin>>,
    },
    Refresh,
    History,
    Return {
        anchor: Option<PathBuf>,
    },
    FolderNav(SmartFolderNavContinuation),
}

#[derive(Clone, Default)]
struct SmartPhysicalOpenEffects {
    suppress_rating_filter: bool,
    select_after_load: Option<String>,
}

enum SmartPhysicalPreflight {
    PdfSource {
        path: PathBuf,
        cancel: Arc<AtomicBool>,
        rx: mpsc::Receiver<std::io::Result<super::OpenPathKind>>,
        file_proof: super::PdfFileOpenProof,
    },
    Folder {
        path: PathBuf,
        cancel: Arc<AtomicBool>,
        rx: mpsc::Receiver<std::io::Result<ScannedDir>>,
    },
    Pdf {
        path: PathBuf,
        password: Option<super::PdfOpenPassword>,
        handle: crate::pdf_loader::PdfEnumerateHandle,
        warm: Option<(u32, i64, u64)>,
    },
    PdfPassword {
        path: PathBuf,
        invalid_password: bool,
    },
    Zip {
        path: PathBuf,
        cancel: Arc<AtomicBool>,
        rx: mpsc::Receiver<Result<crate::zip_loader::PreparedZipEnumeration, String>>,
    },
    ArchiveConvert,
    EpubConvert,
}

enum SmartPhysicalReady {
    Folder(ScannedDir),
    FolderPrepared(super::PreparedScannedFolderListing),
    PdfPages {
        pages: Vec<crate::pdf_loader::PdfPageEntry>,
        direction: Option<crate::pdf_loader::PdfReadingDirection>,
        password: Option<super::PdfOpenPassword>,
    },
    PdfWarm {
        page_count: u32,
        mtime: i64,
        file_size: u64,
        password: Option<super::PdfOpenPassword>,
        handle: crate::pdf_loader::PdfEnumerateHandle,
    },
    Zip(crate::zip_loader::PreparedZipEnumeration),
    ZipPrepared(super::PreparedZipGrid),
    Error(crate::empty_items_reason::EmptyItemsReason),
}

enum SmartPhysicalPoll {
    SourceKind(super::OpenPathKind),
    Waiting(SmartPhysicalPreflight),
    Ready(SmartPhysicalReady),
    PasswordRequired {
        path: PathBuf,
        origin: Option<super::PdfPasswordOrigin>,
    },
    OpenFailure {
        path: PathBuf,
        failure: super::PdfOpenFailure,
    },
    Cancelled,
    Failed(String),
}

impl SmartPhysicalPreflight {
    fn poll(self) -> SmartPhysicalPoll {
        match self {
            Self::PdfSource {
                path,
                cancel,
                rx,
                file_proof,
            } => {
                if cancel.load(Ordering::Relaxed) {
                    return SmartPhysicalPoll::Cancelled;
                }
                match rx.try_recv() {
                    Ok(Ok(super::OpenPathKind::File)) => {
                        SmartPhysicalPoll::SourceKind(super::OpenPathKind::PdfFile(file_proof))
                    }
                    Ok(Ok(kind)) => SmartPhysicalPoll::SourceKind(kind),
                    Ok(Err(error)) => {
                        SmartPhysicalPoll::Failed(format!("{}: {error}", path.display()))
                    }
                    Err(mpsc::TryRecvError::Empty) => SmartPhysicalPoll::Waiting(Self::PdfSource {
                        path,
                        cancel,
                        rx,
                        file_proof,
                    }),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        SmartPhysicalPoll::Failed("PDF の種類確認が中断されました".into())
                    }
                }
            }
            Self::Folder { path, cancel, rx } => {
                if cancel.load(Ordering::Relaxed) {
                    return SmartPhysicalPoll::Cancelled;
                }
                match rx.try_recv() {
                    Ok(Ok(scanned)) => {
                        SmartPhysicalPoll::Ready(SmartPhysicalReady::Folder(scanned))
                    }
                    Ok(Err(error)) if error.kind() == std::io::ErrorKind::Interrupted => {
                        SmartPhysicalPoll::Cancelled
                    }
                    Ok(Err(error)) => SmartPhysicalPoll::Failed(format!(
                        "フォルダを読み込めませんでした: {} ({error})",
                        path.display()
                    )),
                    Err(mpsc::TryRecvError::Empty) => {
                        SmartPhysicalPoll::Waiting(Self::Folder { path, cancel, rx })
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        SmartPhysicalPoll::Failed("フォルダの読み取りが中断されました".to_owned())
                    }
                }
            }
            Self::Pdf {
                path,
                password,
                handle,
                warm,
            } => {
                if handle.cancel.load(Ordering::Relaxed) {
                    return SmartPhysicalPoll::Cancelled;
                }
                if let Some((page_count, mtime, file_size)) = warm {
                    return SmartPhysicalPoll::Ready(SmartPhysicalReady::PdfWarm {
                        page_count,
                        mtime,
                        file_size,
                        password,
                        handle,
                    });
                }
                match handle.rx.try_recv() {
                    Ok(Ok(result)) => SmartPhysicalPoll::Ready(SmartPhysicalReady::PdfPages {
                        pages: result.pages,
                        direction: result.direction,
                        password,
                    }),
                    Ok(Err(error)) if error.kind() == std::io::ErrorKind::Interrupted => {
                        SmartPhysicalPoll::Cancelled
                    }
                    Ok(Err(error)) => {
                        let detail = error.to_string();
                        if matches!(error, crate::pdf_loader::PdfReadError::PasswordRequired) {
                            SmartPhysicalPoll::PasswordRequired {
                                path,
                                origin: password.as_ref().map(|password| password.origin),
                            }
                        } else if matches!(
                            error,
                            crate::pdf_loader::PdfReadError::NotConverted
                                | crate::pdf_loader::PdfReadError::EpubUnavailable { .. }
                        ) {
                            SmartPhysicalPoll::OpenFailure {
                                path,
                                failure: error.into(),
                            }
                        } else {
                            SmartPhysicalPoll::Ready(SmartPhysicalReady::Error(
                                crate::empty_items_reason::EmptyItemsReason::PdfEnumerateFailed {
                                    detail,
                                },
                            ))
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => SmartPhysicalPoll::Waiting(Self::Pdf {
                        path,
                        password,
                        handle,
                        warm: None,
                    }),
                    Err(mpsc::TryRecvError::Disconnected) => {
                        SmartPhysicalPoll::Ready(SmartPhysicalReady::Error(
                            crate::empty_items_reason::EmptyItemsReason::PdfWorkerLost,
                        ))
                    }
                }
            }
            Self::Zip { path, cancel, rx } => {
                if cancel.load(Ordering::Relaxed) {
                    return SmartPhysicalPoll::Cancelled;
                }
                match rx.try_recv() {
                    Ok(Ok(enumeration)) => {
                        SmartPhysicalPoll::Ready(SmartPhysicalReady::Zip(enumeration))
                    }
                    Ok(Err(detail)) => SmartPhysicalPoll::Ready(SmartPhysicalReady::Error(
                        crate::empty_items_reason::EmptyItemsReason::ZipEnumerateFailed { detail },
                    )),
                    Err(mpsc::TryRecvError::Empty) => {
                        SmartPhysicalPoll::Waiting(Self::Zip { path, cancel, rx })
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        SmartPhysicalPoll::Ready(SmartPhysicalReady::Error(
                            crate::empty_items_reason::EmptyItemsReason::ZipWorkerLost,
                        ))
                    }
                }
            }
            Self::PdfPassword {
                path,
                invalid_password,
            } => SmartPhysicalPoll::Waiting(Self::PdfPassword {
                path,
                invalid_password,
            }),
            Self::ArchiveConvert => SmartPhysicalPoll::Waiting(Self::ArchiveConvert),
            Self::EpubConvert => SmartPhysicalPoll::Waiting(Self::EpubConvert),
        }
    }
}

pub(crate) struct SmartFolderTransition {
    restore_intent: super::StartupListIntent,

    request_id: u64,
    navigation: super::MainListNavigation,
    intent: SmartTransitionIntent,
    target: SmartFolderTransitionTarget,
    progress: SmartFolderProgress,
    phase: SmartFolderTransitionPhase,
}

#[derive(Clone)]
struct SmartFolderNavContinuation {
    queued_steps: i32,
    mode: super::FolderNavMode,
    history_trigger: super::HistoryTrigger,
    restore_video_tile: bool,
}

impl SmartFolderTransition {
    fn cancel_work(&self) {
        match &self.phase {
            SmartFolderTransitionPhase::RootScan(pending) => pending.cancel(),
            SmartFolderTransitionPhase::RootCount(pending)
            | SmartFolderTransitionPhase::RootPrepare(pending) => pending.cancel(),
            SmartFolderTransitionPhase::RootConfirm(_)
            | SmartFolderTransitionPhase::RootReady(_)
            | SmartFolderTransitionPhase::ChildReady { .. }
            | SmartFolderTransitionPhase::Retired => {}
            SmartFolderTransitionPhase::ChildPreflight { child, .. } => match child {
                SmartPhysicalPreflight::PdfSource { cancel, .. }
                | SmartPhysicalPreflight::Folder { cancel, .. }
                | SmartPhysicalPreflight::Zip { cancel, .. } => {
                    cancel.store(true, Ordering::Relaxed);
                }
                SmartPhysicalPreflight::Pdf { handle, .. } => handle.cancel(),
                SmartPhysicalPreflight::PdfPassword { .. }
                | SmartPhysicalPreflight::ArchiveConvert
                | SmartPhysicalPreflight::EpubConvert => {}
            },
        }
    }
}

impl Drop for SmartFolderTransition {
    fn drop(&mut self) {
        self.cancel_work();
        let phase = std::mem::replace(&mut self.phase, SmartFolderTransitionPhase::Retired);
        let retired: Option<RetiredSmartFolderPayload> = match phase {
            SmartFolderTransitionPhase::RootScan(pending) => Some(Box::new(pending)),
            SmartFolderTransitionPhase::RootCount(pending)
            | SmartFolderTransitionPhase::RootPrepare(pending) => Some(Box::new(pending)),
            SmartFolderTransitionPhase::RootConfirm(pending) => Some(Box::new(pending)),
            SmartFolderTransitionPhase::RootReady(prepared) => Some(prepared),
            SmartFolderTransitionPhase::ChildPreflight { root, child } => {
                Some(Box::new((root, child)))
            }
            SmartFolderTransitionPhase::ChildReady { root, child } => Some(Box::new((root, child))),
            SmartFolderTransitionPhase::Retired => None,
        };
        if let Some(retired) = retired {
            retire_smart_folder_session_payloads(vec![retired]);
        }
    }
}

impl App {
    /// The Smart Folder rule is the root row domain. Other grids have no rule mask.
    pub(crate) fn smart_folder_rule_qualifies_index(&self, index: usize) -> bool {
        if !self.items_are_smart_folder_view {
            return true;
        }
        let Some(session) = self.top_level_grid_view.smart_folder_session() else {
            return true;
        };
        if !matches!(session.phase, SmartFolderOpenPhase::Root) {
            return true;
        }
        let Some(masks) = session.item_rating_masks.as_ref() else {
            return true;
        };
        let stars = self.rating_cache.get(&index).copied().unwrap_or(0).min(5);
        masks.get(index).is_some_and(|mask| mask[stars as usize])
    }

    pub(crate) fn smart_folder_rule_total(&self) -> usize {
        if self.items_are_smart_folder_view
            && let Some(session) = self.top_level_grid_view.smart_folder_session()
            && matches!(session.phase, SmartFolderOpenPhase::Root)
            && session.item_rating_masks.is_some()
        {
            session.rating_rule_qualifying_count
        } else if let Some(snapshot) = self
            .snapshot
            .as_ref()
            .filter(|_| self.direct_media_reader_active())
        {
            snapshot.list_view_items.len()
        } else {
            self.items.len()
        }
    }

    pub(crate) fn local_search_result_counts(&self) -> Option<(usize, usize)> {
        let filter = self.search_filter.as_ref()?;
        let total = self.smart_folder_rule_total();
        if self.items_are_smart_folder_view
            && let Some(session) = self.top_level_grid_view.smart_folder_session()
            && matches!(session.phase, SmartFolderOpenPhase::Root)
            && session.item_rating_masks.is_some()
        {
            Some((session.rating_rule_search_match_count, total))
        } else {
            Some((filter.len(), total))
        }
    }

    pub(crate) fn smart_folder_rating_membership_flags(&self) -> Option<Vec<bool>> {
        if !self.items_are_smart_folder_view {
            return None;
        }
        let session = self.top_level_grid_view.smart_folder_session()?;
        if !matches!(session.phase, SmartFolderOpenPhase::Root) {
            return None;
        }
        let masks = session.item_rating_masks.as_ref()?;
        let preview = self.rating_preview_recipe();
        Some(
            self.items
                .iter()
                .enumerate()
                .map(|(index, _)| {
                    let stars = self.rating_cache.get(&index).copied().unwrap_or(0).min(5);
                    masks.get(index).is_none_or(|mask| {
                        self.rating_path_key(index)
                            .is_some_and(|key| preview.allows(&key, stars, mask))
                    })
                })
                .collect(),
        )
    }

    pub(crate) fn remove_smart_folder_rating_masks(&mut self, indices_desc: &[usize]) {
        if !self.items_are_smart_folder_view {
            return;
        }
        if let Some(session) = self.top_level_grid_view.smart_folder_session_mut()
            && matches!(session.phase, SmartFolderOpenPhase::Root)
            && let Some(masks) = session.item_rating_masks.as_mut()
        {
            for &index in indices_desc {
                if index < masks.len() {
                    masks.remove(index);
                }
            }
        }
    }

    /// Root navigation follows rating-rule membership, independent of temporary UI filters.
    /// Updating the Arc only when its
    /// contents change also invalidates a staged Ctrl+Up/Down target captured before a departure.
    pub(crate) fn refresh_smart_folder_rating_navigation_entries(&mut self) {
        if !self.items_are_smart_folder_view {
            return;
        }
        let Some(session) = self.top_level_grid_view.smart_folder_session() else {
            return;
        };
        if !matches!(session.phase, SmartFolderOpenPhase::Root) {
            return;
        }
        let Some(masks) = session.item_rating_masks.as_ref() else {
            return;
        };
        let started = crate::perf::is_enabled().then(Instant::now);
        let qualifying_items = self.items.iter().enumerate().filter_map(|(index, item)| {
            let stars = self.rating_cache.get(&index).copied().unwrap_or(0).min(5);
            masks
                .get(index)
                .is_none_or(|mask| mask[stars as usize])
                .then_some(item)
        });
        let entries = smart_root_navigation_entries(qualifying_items);
        if let Some(started) = started {
            crate::perf::event(
                "smart_folder",
                "rating_navigation_projection",
                None,
                self.smart_folder_generation,
                &[
                    (
                        "qualifying",
                        serde_json::Value::from(session.rating_rule_qualifying_count),
                    ),
                    ("targets", serde_json::Value::from(entries.len())),
                    (
                        "ms",
                        serde_json::Value::from(started.elapsed().as_secs_f64() * 1000.0),
                    ),
                ],
            );
        }
        if let Some(state) = self.top_level_grid_view.smart_folder_mut()
            && state.navigation_entries.as_ref() != &entries
        {
            let _ = state.refresh_navigation_entries(entries);
        }
    }

    pub(crate) fn schedule_smart_folder_rating_membership(&mut self) {
        if !self.items_are_smart_folder_view || self.sidecar_restore_active() {
            return;
        }
        let Some(session) = self.top_level_grid_view.smart_folder_session() else {
            return;
        };
        if session.rating_membership_pending.is_some()
            || !matches!(session.phase, SmartFolderOpenPhase::Root)
            || !smart_folder_definition_uses_metadata(
                &session
                    .root_snapshot()
                    .expect("installed smart snapshot")
                    .definition,
                SmartFolderMetadataDependency::Rating,
            )
        {
            return;
        }
        let generation = session.rating_membership_generation;
        let Some(snapshot) = session.root_snapshot() else {
            return;
        };
        let definition_id = snapshot.definition.id;
        let definition = snapshot.definition.clone();
        let file_type_visibility = snapshot.file_type_visibility.clone();
        let entries = Arc::clone(&snapshot.entries);
        let changed = self.rating_session_writes_after(generation);
        if changed.is_empty() {
            return;
        }
        let changed_keys = changed
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<HashSet<_>>();
        let worker_keys = changed_keys.clone();
        let current_keys = self
            .items
            .iter()
            .filter_map(GridItem::drag_source_path)
            .map(crate::adjustment_db::normalize_path)
            .collect::<HashSet<_>>();
        let source = SmartFolderRatingMembershipSource {
            context_id: self.projected_viewer_context_id(),
            items_generation: self.items_generation,
            item_count: self.items.len(),
            page_identity_index: Arc::clone(&self.page_identity_index),
        };
        let write_generation = self.rating_session_write_generation;
        let display_order = self.settings.grid_display_order.clone();
        let removed_paths = self
            .smart_folder_removed_paths
            .get(&definition_id)
            .cloned()
            .unwrap_or_default();
        let load_ratings = self.rating_db.is_some();
        let load_tags = self.tags_db.is_some();
        let load_local_adjust = self.local_adjust_db.is_some();
        let resources = SmartFolderPrepareResources {
            catalog_work: crate::catalog::CatalogWork::default(),
            membership_only: true,
            prepare_catalog: false,
            load_adjustments: self.adjustment_db.is_some(),
            load_export_crops: self.export_crop_db.is_some(),
            load_view_trims: self.view_trim_db.is_some(),
            load_masks: self.mask_db.is_some(),
            load_conceals: self.conceal_db.is_some(),
            load_comics: self.comic_db.is_some(),
            load_video_pins: self.video_pin_db.is_some(),
            rating_write_overlay: changed.into_iter().collect(),
            folder_thumb_sort: self.settings.folder_thumb_sort,
            folder_thumb_depth: self.settings.folder_thumb_depth,
            folder_thumb_layout: self.settings.folder_thumb_layout,
            cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::from_settings(
                &self.settings,
            ),
            folder_pin_db: self.folder_thumb_pin_db.clone(),
            archive_cache_db: self.archive_cache_db.clone(),
            reused_catalog_db: None,
            reused_catalog_entries: None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_ratings = resources.rating_write_overlay.clone();
        let worker_cancel = Arc::clone(&cancel);
        let (result_tx, rx) = mpsc::channel();
        let spawn = std::thread::Builder::new()
            .name("smart-folder-rating-membership".into())
            .spawn(move || {
                let mut selected = Vec::new();
                for (index, entry) in entries.iter().enumerate() {
                    if index.is_multiple_of(METADATA_CHUNK_SIZE)
                        && worker_cancel.load(Ordering::Relaxed)
                    {
                        return;
                    }
                    let key = crate::adjustment_db::normalize_path(&entry.path);
                    if worker_keys.contains(&key)
                        && !smart_folder_path_is_removed(&key, &removed_paths)
                    {
                        selected.push(entry.clone());
                    }
                }
                let snapshot = SmartFolderSnapshot {
                    file_type_visibility,
                    definition,
                    entries: Arc::new(selected),
                    video_thumb_overrides: HashMap::new(),
                    diag: SmartFolderDiag::default(),
                };
                let (progress_tx, _progress_rx) = mpsc::channel();
                let result = prepare_smart_folder(
                    snapshot,
                    crate::rating_sort::ListingOrderRequest::Standard(
                        crate::settings::SortOrder::FileName,
                    ),
                    write_generation,
                    display_order,
                    false,
                    false,
                    HashSet::new(),
                    HashSet::new(),
                    load_ratings,
                    load_tags,
                    load_local_adjust,
                    None,
                    None,
                    resources,
                    &worker_cancel,
                    &progress_tx,
                );
                if worker_cancel.load(Ordering::Relaxed) {
                    return;
                }
                let result = result.map(|prepared| {
                    prepared.map(|prepared| {
                        prepare_smart_rating_membership_index(
                            prepared,
                            source,
                            current_keys,
                            &worker_ratings,
                        )
                    })
                });
                let _ = result_tx.send(result);
            });
        match spawn {
            Ok(_) => {
                if let Some(session) = self.top_level_grid_view.smart_folder_session_mut() {
                    session.rating_membership_pending = Some(SmartFolderRatingMembershipPending {
                        definition_id,
                        write_generation,
                        metadata_revision: self.smart_folder_metadata_revision,
                        page_edit_revision: self.page_edit_revision,
                        cancel,
                        rx,
                    });
                }
            }
            Err(error) => self.show_feedback_warning(format!(
                "スマートフォルダの評価更新を開始できませんでした: {error}"
            )),
        }
    }

    fn poll_smart_folder_rating_membership(&mut self, ctx: &egui::Context) {
        // Initial hydration owns the accepted root map. The first ordinary idle
        // poll retries writes that arrived before that map was ready.
        if self
            .top_level_grid_view
            .smart_folder_session()
            .is_some_and(|session| session.rating_membership_pending.is_none())
        {
            self.schedule_smart_folder_rating_membership();
        }
        let ready = {
            let Some(session) = self.top_level_grid_view.smart_folder_session_mut() else {
                return;
            };
            let Some(pending) = session.rating_membership_pending.as_ref() else {
                return;
            };
            match pending.rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("評価更新ワーカーが終了しました".into()))
                }
            }
        };
        let Some(result) = ready else {
            return;
        };
        let Some(pending) = self
            .top_level_grid_view
            .smart_folder_session_mut()
            .and_then(|session| session.rating_membership_pending.take())
        else {
            return;
        };
        if !self.items_are_smart_folder_view
            || self.current_smart_folder_id != Some(pending.definition_id)
        {
            self.retire_smart_folder_payloads([Box::new(result) as RetiredSmartFolderPayload]);
            return;
        }
        if pending.metadata_revision != self.smart_folder_metadata_revision
            || pending.page_edit_revision != self.page_edit_revision
        {
            self.retire_smart_folder_payloads([Box::new(result) as RetiredSmartFolderPayload]);
            self.schedule_smart_folder_rating_membership();
            return;
        }
        match result {
            Ok(Some(prepared)) => self.install_smart_folder_rating_membership(prepared, pending),
            Ok(None) => {}
            Err(error) => {
                crate::logger::log(format!("smart_folder: rating membership failed: {error}"));
                self.show_feedback_warning(
                    "スマートフォルダの評価条件を更新できませんでした".into(),
                );
            }
        }
    }

    fn install_smart_folder_rating_membership(
        &mut self,
        prepared: SmartFolderRatingMembershipPrepared,
        pending: SmartFolderRatingMembershipPending,
    ) {
        let Some(session) = self.top_level_grid_view.smart_folder_session() else {
            self.retire_smart_folder_payloads([Box::new(prepared) as RetiredSmartFolderPayload]);
            return;
        };
        if !matches!(session.phase, SmartFolderOpenPhase::Root)
            || session.definition_id != pending.definition_id
        {
            self.retire_smart_folder_payloads([Box::new(prepared) as RetiredSmartFolderPayload]);
            return;
        }
        if self.sidecar_restore_active()
            || prepared.source.context_id != self.projected_viewer_context_id()
            || prepared.source.items_generation != self.items_generation
            || prepared.source.item_count != self.items.len()
            || !Arc::ptr_eq(
                &prepared.source.page_identity_index,
                &self.page_identity_index,
            )
            || pending.write_generation != self.rating_session_write_generation
        {
            self.retire_smart_folder_payloads([Box::new(prepared) as RetiredSmartFolderPayload]);
            self.schedule_smart_folder_rating_membership();
            return;
        }
        let SmartFolderRatingMembershipPrepared {
            prepared,
            source,
            page_identity_index,
            append_slots,
        } = prepared;
        let PreparedSmartFolder {
            items,
            image_metas,
            item_rating_masks,
            video_items,
            metadata,
            ..
        } = prepared;
        let item_rating_masks = item_rating_masks.expect("rating-rule membership worker");
        let video_sources = video_items
            .into_iter()
            .map(|(index, path, size)| (index, (path, size)))
            .collect::<HashMap<_, _>>();
        let mut appended_videos = Vec::new();
        let mut aggregate = metadata.aggregate;
        for (source_index, ((item, image_meta), mask)) in items
            .into_iter()
            .zip(image_metas)
            .zip(item_rating_masks)
            .enumerate()
        {
            let Some(planned_index) = append_slots[source_index] else {
                continue;
            };
            let path = item
                .drag_source_path()
                .expect("prepared membership entrant path");
            let key = crate::adjustment_db::normalize_path(path);
            // A departed row stays at its original index. If it re-qualifies during this
            // session, the visible projection shows it there again; only truly new rows append.
            let stars = metadata
                .rating_cache
                .get(&source_index)
                .copied()
                .unwrap_or(0);
            let index = self.push_grid_item_pending(item);
            debug_assert_eq!(index, planned_index);
            self.image_metas.push(image_meta);
            if let Some((path, size)) = video_sources.get(&source_index) {
                appended_videos.push((index, path.clone(), *size));
            }
            self.rating_cache.insert(index, stars);
            if let Some(tags) = metadata.tags_cache.get(&key) {
                self.tags_cache.insert(key.clone(), tags.clone());
            }
            if metadata.local_adjust_pages.contains(&source_index) {
                self.local_adjust_pages.insert(index);
            }
            if let Some(extra) = aggregate.as_mut() {
                if let Some(value) = extra.adjustment_page_params.remove(&source_index) {
                    self.adjustment_page_params.insert(index, value);
                }
                if let Some(value) = extra.export_crop_page_settings.remove(&source_index) {
                    self.export_crop_page_settings.insert(index, value);
                }
                if let Some(value) = extra.view_trim_page_overrides.remove(&source_index) {
                    self.view_trim_page_overrides.insert(index, value);
                }
                if extra.mask_pages.contains(&source_index) {
                    self.mask_pages.insert(index);
                }
                if extra.conceal_pages.contains(&source_index) {
                    self.conceal_pages.insert(index);
                }
                if extra.comic_pages.contains(&source_index) {
                    self.comic_pages.insert(index);
                }
            }
            if let Some(session) = self.top_level_grid_view.smart_folder_session_mut() {
                session
                    .item_rating_masks
                    .as_mut()
                    .expect("rating-rule session")
                    .push(mask);
            }
        }
        let retired_index = std::mem::replace(&mut self.page_identity_index, page_identity_index);
        self.retire_smart_folder_payloads([
            Box::new(retired_index) as RetiredSmartFolderPayload,
            Box::new(source) as RetiredSmartFolderPayload,
        ]);
        if let Some(extra) = aggregate {
            self.folder_pin_map.extend(extra.folder_pin_map);
            let published_archive_keys = extra
                .converted_archive_cache_paths
                .iter()
                .filter(|(_, state)| state.load_path().is_some())
                .map(|(key, _)| key.clone())
                .collect();
            // Reconcile both owners against one log snapshot before combining their rows.
            // Even an unchanged Pending row can have an obsolete decision in flight.
            if self.converted_archive_cache_paths.merge_caught_up(
                extra.converted_archive_cache_paths,
                self.archive_cache_db.as_deref(),
            ) && let Some(pending) = self.converted_archive_cache_paths_pending.take()
            {
                pending.cancel();
            }
            self.reconcile_converted_archive_bindings(&published_archive_keys, HashSet::new());
        }
        if !appended_videos.is_empty() {
            self.spawn_video_thread(
                self.tx.clone(),
                Arc::clone(&self.cancel_token),
                appended_videos,
                self.video_thumb_overrides.clone(),
                Arc::new(metadata.video_pin_blobs),
            );
        }
        let retired_metadata = self
            .top_level_grid_view
            .smart_folder_session_mut()
            .and_then(|session| {
                session.rating_membership_generation = pending.write_generation;
                session.resort_metadata.take()
            });
        self.retire_smart_folder_payloads(
            retired_metadata.map(|metadata| Box::new(metadata) as RetiredSmartFolderPayload),
        );
        self.rebuild_visible_indices_after_rating_publication();
        self.schedule_smart_folder_rating_membership();
    }

    fn release_staged_smart_nav_lock(&mut self, request_id: u64, intent: &SmartTransitionIntent) {
        if let SmartTransitionIntent::FolderNav(nav) = intent
            && matches!(
                &nav.mode,
                super::FolderNavMode::SmartFolder {
                    fullscreen: true,
                    ..
                }
            )
        {
            self.finish_smart_folder_navigation_sequence(request_id);
        }
    }

    pub(crate) fn staged_smart_child_preflight_from_visible_scope(&self) -> bool {
        self.smart_folder_transition
            .as_ref()
            .is_some_and(|transition| {
                self.main_list_navigation_is_current(&transition.navigation)
                    && matches!(
                        &transition.target,
                        SmartFolderTransitionTarget::Child { .. }
                    )
            })
    }

    fn handoff_staged_smart_folder_nav(&mut self, nav: SmartFolderNavContinuation) -> bool {
        let Some(transition) = self.smart_folder_transition.as_mut() else {
            return false;
        };
        if !matches!(
            &transition.target,
            SmartFolderTransitionTarget::Child { .. }
        ) {
            return false;
        }
        let request_id = transition.request_id;
        let fullscreen = matches!(
            &nav.mode,
            super::FolderNavMode::SmartFolder {
                fullscreen: true,
                ..
            }
        );
        transition.intent = SmartTransitionIntent::FolderNav(nav);
        if fullscreen {
            self.mark_smart_folder_navigation_sequence();
            self.bind_smart_folder_navigation_sequence(request_id);
        }
        true
    }

    fn retire_smart_folder_transition(
        &mut self,
        epub_exit: crate::ui_dialogs::epub_convert::EpubConvertExit,
    ) -> bool {
        let Some(transition) = self.smart_folder_transition.take() else {
            return false;
        };
        if self.epub_convert.as_ref().is_some_and(|state| {
            matches!(&state.continuation,
                crate::ui_dialogs::epub_convert::EpubOpenContinuation::Direct { owner: super::OpenRequestOwner::MainGridArchive(intent), .. }
                    if matches!(intent.smart_folder_owner,
                        super::SmartGridArchiveOwner::Transition(id) if id == transition.request_id))
        }) {
            // The transition is already detached, so common EPUB cleanup cannot retire it
            // recursively. The caller says whether this request was cancelled or replaced.
            self.finish_epub_convert(epub_exit);
        }
        self.release_staged_smart_nav_lock(transition.request_id, &transition.intent);
        drop(transition);
        true
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Retain request/adoption identity verification in production rather than hiding its current test-only caller set"
        )
    )]
    pub(crate) fn smart_folder_request_status(
        &self,
        definition_id: uuid::Uuid,
        request_id: u64,
    ) -> SmartFolderRequestStatus {
        if self
            .smart_folder_transition
            .as_ref()
            .is_some_and(|transition| {
                transition.request_id == request_id
                    && match &transition.target {
                        SmartFolderTransitionTarget::Root(state) => {
                            state.definition_id == definition_id
                        }
                        SmartFolderTransitionTarget::Child { state, .. } => {
                            state.definition_id == definition_id
                        }
                    }
            })
        {
            return SmartFolderRequestStatus::Pending;
        }
        if self
            .top_level_grid_view
            .smart_folder_session()
            .is_some_and(|session| {
                session.definition_id == definition_id
                    && session.adopted_request_id == Some(request_id)
            })
        {
            SmartFolderRequestStatus::Adopted
        } else {
            SmartFolderRequestStatus::Retired
        }
    }

    fn clear_smart_pdf_dialog_if_unclaimed(&mut self) {
        if self.pdf_password_request_pending_in_any_context() {
            return;
        }
        self.pdf_password_input.clear();
        self.pdf_password_error = None;
    }

    pub(crate) fn smart_pdf_password_dialog_path(&self) -> Option<PathBuf> {
        let transition = self.smart_folder_transition.as_ref()?;
        let SmartFolderTransitionPhase::ChildPreflight {
            child: SmartPhysicalPreflight::PdfPassword { path, .. },
            ..
        } = &transition.phase
        else {
            return None;
        };
        Some(path.clone())
    }

    pub(crate) fn retry_smart_pdf_password_request(
        &mut self,
        password: String,
        save_password: bool,
    ) -> bool {
        let Some(mut transition) = self.smart_folder_transition.take() else {
            return false;
        };
        let phase = std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired);
        match phase {
            SmartFolderTransitionPhase::ChildPreflight {
                root,
                child: SmartPhysicalPreflight::PdfPassword { path, .. },
            } => {
                let has_saved_spread = self.spread_db.as_ref().is_ok_and(|db| {
                    let stored = db.get_state_with_fallback(&path, None);
                    !stored.needs_document_direction(true)
                });
                let want_direction =
                    self.settings.follow_document_reading_direction && !has_saved_spread;
                let handle = crate::pdf_loader::enumerate_pages_async_with_options(
                    &path,
                    Some(&password),
                    crate::pdf_loader::EnumerateOptions { want_direction },
                );
                transition.phase = SmartFolderTransitionPhase::ChildPreflight {
                    root,
                    child: SmartPhysicalPreflight::Pdf {
                        path,
                        password: Some(super::PdfOpenPassword {
                            value: password,
                            origin: super::PdfPasswordOrigin::Entered {
                                save: save_password,
                            },
                        }),
                        handle,
                        warm: None,
                    },
                };
                self.smart_folder_transition = Some(transition);
                true
            }
            phase => {
                transition.phase = phase;
                self.smart_folder_transition = Some(transition);
                false
            }
        }
    }

    pub(crate) fn cancel_smart_pdf_password_request(&mut self) -> bool {
        if self.smart_pdf_password_dialog_path().is_none() {
            return false;
        }
        self.retire_smart_folder_transition(
            crate::ui_dialogs::epub_convert::EpubConvertExit::Abort,
        );
        self.clear_smart_pdf_dialog_if_unclaimed();
        self.reprepare_visible_smart_root_after_staged_terminal();
        true
    }

    /// An independently requested navigation supersedes an offscreen Smart open at the input
    /// boundary. Visible PDF/ZIP verification and the current Smart session remain owned by the
    /// old display until the new navigation itself is adopted.
    pub(crate) fn retire_staged_smart_navigation_for_independent_intent(&mut self) {
        if self.projected_viewer_context_id() != self.viewer_context_main() {
            return;
        }
        if self.retire_smart_folder_transition(
            crate::ui_dialogs::epub_convert::EpubConvertExit::Superseded,
        ) {
            self.clear_smart_pdf_dialog_if_unclaimed();
        }
    }

    pub(crate) fn accumulate_staged_smart_folder_dfs_step(
        &mut self,
        forward: bool,
        mode: &super::FolderNavMode,
    ) -> bool {
        let navigation_current = self
            .smart_folder_transition
            .as_ref()
            .is_some_and(|transition| self.main_list_navigation_is_current(&transition.navigation));
        let Some(transition) = self.smart_folder_transition.as_mut() else {
            return false;
        };
        let SmartTransitionIntent::FolderNav(nav) = &mut transition.intent else {
            return false;
        };
        if !navigation_current || !super::folder_nav_mode_same_kind(&nav.mode, mode) {
            return false;
        }
        let step = if forward { 1 } else { -1 };
        nav.queued_steps =
            (nav.queued_steps + step).clamp(-super::MAX_PENDING_NAV, super::MAX_PENDING_NAV);
        true
    }

    pub(crate) fn accumulate_staged_smart_fullscreen_ctrl_step(&mut self, forward: bool) -> bool {
        if !self.staged_smart_fullscreen_ctrl_step_available() {
            return false;
        }
        let mode = self
            .smart_folder_transition
            .as_ref()
            .and_then(|transition| match &transition.intent {
                SmartTransitionIntent::FolderNav(nav)
                    if self.main_list_navigation_is_current(&transition.navigation)
                        && matches!(
                            &nav.mode,
                            super::FolderNavMode::SmartFolder {
                                fullscreen: true,
                                ..
                            }
                        ) =>
                {
                    Some(nav.mode.clone())
                }
                _ => None,
            });
        let Some(mode) = mode else {
            return false;
        };
        self.accumulate_staged_smart_folder_dfs_step(forward, &mode)
    }

    pub(crate) fn staged_smart_fullscreen_ctrl_step_available(&self) -> bool {
        self.smart_folder_transition.as_ref().is_some_and(|transition| {
            self.main_list_navigation_is_current(&transition.navigation)
                && matches!(&transition.intent, SmartTransitionIntent::FolderNav(nav)
                    if matches!(&nav.mode, super::FolderNavMode::SmartFolder { fullscreen: true, .. }))
        })
    }

    pub(crate) fn retire_staged_smart_fullscreen_nav_for_close(&mut self) {
        let fullscreen_nav = self
            .smart_folder_transition
            .as_ref()
            .is_some_and(|transition| {
                matches!(&transition.intent, SmartTransitionIntent::FolderNav(nav)
                if matches!(&nav.mode, super::FolderNavMode::SmartFolder { fullscreen: true, .. }))
            });
        if fullscreen_nav {
            self.retire_smart_folder_transition(
                crate::ui_dialogs::epub_convert::EpubConvertExit::Abort,
            );
        }
    }

    /// Status for an offscreen request. The visible PDF/ZIP receiver is a different owner and
    /// keeps its own loading badge while this request prepares the next destination.
    pub(crate) fn staged_smart_loading_message(&self) -> Option<String> {
        let transition = self.smart_folder_transition.as_ref()?;
        let message = match &transition.phase {
            SmartFolderTransitionPhase::RootScan(_)
            | SmartFolderTransitionPhase::RootCount(_)
            | SmartFolderTransitionPhase::RootPrepare(_) => return None,
            SmartFolderTransitionPhase::ChildPreflight { child, .. } => match child {
                SmartPhysicalPreflight::Folder { .. } => "次のフォルダを読み込み中…".to_owned(),
                SmartPhysicalPreflight::PdfSource { .. } | SmartPhysicalPreflight::Pdf { .. } => {
                    "次の PDF を読み込み中…".to_owned()
                }
                SmartPhysicalPreflight::PdfPassword { .. } => return None,
                SmartPhysicalPreflight::Zip { .. } => "次の ZIP を読み込み中…".to_owned(),
                SmartPhysicalPreflight::ArchiveConvert => "書庫を準備中…".to_owned(),
                SmartPhysicalPreflight::EpubConvert => "本を変換中…".to_owned(),
            },
            SmartFolderTransitionPhase::RootConfirm(_)
            | SmartFolderTransitionPhase::RootReady(_)
            | SmartFolderTransitionPhase::ChildReady { .. }
            | SmartFolderTransitionPhase::Retired => return None,
        };
        Some(message)
    }

    pub(crate) fn staged_smart_root_modal_visible(&self) -> bool {
        self.smart_folder_transition
            .as_ref()
            .is_some_and(|transition| {
                matches!(
                    transition.phase,
                    SmartFolderTransitionPhase::RootScan(_)
                        | SmartFolderTransitionPhase::RootCount(_)
                        | SmartFolderTransitionPhase::RootConfirm(_)
                        | SmartFolderTransitionPhase::RootPrepare(_)
                        | SmartFolderTransitionPhase::RootReady(_)
                )
            })
    }

    pub(crate) fn cancel_staged_smart_root_modal_request(&mut self, request_id: u64) -> bool {
        if !self.staged_smart_root_modal_visible()
            || !self
                .smart_folder_transition
                .as_ref()
                .is_some_and(|transition| transition.request_id == request_id)
        {
            return false;
        }
        self.retire_smart_folder_transition(
            crate::ui_dialogs::epub_convert::EpubConvertExit::Abort,
        );
        self.reprepare_visible_smart_root_after_staged_terminal();
        self.show_feedback_warning("スマートフォルダ処理を中止しました".into());
        true
    }

    #[cfg(test)]
    pub(crate) fn replace_staged_pdf_enumeration_for_test(
        &mut self,
        path: &Path,
        result: std::io::Result<Vec<crate::pdf_loader::PdfPageEntry>>,
    ) -> bool {
        let Some(mut transition) = self.smart_folder_transition.take() else {
            return false;
        };
        let phase = std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired);
        let replaced = match phase {
            SmartFolderTransitionPhase::ChildPreflight {
                root,
                child:
                    SmartPhysicalPreflight::Pdf {
                        path: pending_path,
                        password,
                        handle,
                        ..
                    },
            } if crate::folder_tree::path_eq(&pending_path, path) => {
                handle.cancel();
                transition.phase = SmartFolderTransitionPhase::ChildPreflight {
                    root,
                    child: SmartPhysicalPreflight::Pdf {
                        path: pending_path.clone(),
                        password,
                        handle: crate::pdf_loader::completed_enumerate_handle_for_test(
                            &pending_path,
                            result,
                        ),
                        warm: None,
                    },
                };
                true
            }
            phase => {
                transition.phase = phase;
                false
            }
        };
        self.smart_folder_transition = Some(transition);
        replaced
    }

    pub(super) fn smart_folder_source_lease(&self) -> Option<SmartFolderSourceLease> {
        let context_id = self.viewer_context_main();
        if self.projected_viewer_context_id() != context_id {
            return None;
        }
        use super::top_level_grid_view::{
            SmartFolderPosition, TopLevelGridSurface, TopLevelSearchView,
        };
        let source = match self.top_level_grid_view.surface() {
            TopLevelGridSurface::Folder => {
                SmartFolderSourceIdentity::Folder(self.current_folder.clone())
            }
            TopLevelGridSurface::Search(view) => {
                let (query, executed) = match view {
                    TopLevelSearchView::Global => (
                        self.global_search.draft().to_owned(),
                        self.global_search.last_executed.clone(),
                    ),
                    TopLevelSearchView::Favorite => (
                        self.favsearch.query.clone(),
                        self.favsearch.last_executed.clone(),
                    ),
                    TopLevelSearchView::Tag => (
                        self.tag_view.query.clone(),
                        self.tag_view.last_executed.clone(),
                    ),
                };
                SmartFolderSourceIdentity::Search {
                    view: *view,
                    query,
                    executed,
                    location: self.current_folder.clone(),
                }
            }
            TopLevelGridSurface::SmartFolder(state) => {
                let location = match &state.position {
                    SmartFolderPosition::Root => None,
                    SmartFolderPosition::Container { current, .. }
                    | SmartFolderPosition::Scoped { current, .. } => Some(current.clone()),
                };
                SmartFolderSourceIdentity::Smart {
                    definition_id: state.definition_id,
                    location,
                }
            }
            TopLevelGridSurface::Collection(identity) => {
                let session = self.top_level_grid_view.collection_session()?;
                SmartFolderSourceIdentity::Collection {
                    identity: *identity,
                    position: session.position.clone(),
                }
            }
            other => SmartFolderSourceIdentity::Other(other.clone()),
        };
        Some(SmartFolderSourceLease {
            context_id,
            surface_generation: self.top_level_grid_view.generation(),
            quick_slot: self.active_quick_folder_slot,
            source,
        })
    }

    fn capture_smart_list_navigation(
        &mut self,
        intent: &SmartTransitionIntent,
    ) -> Option<super::MainListNavigation> {
        // Direct/Return also describe in-place reprepare. Only the request owner may
        // opt into Navigation; history and a retained open origin do not supply that reason.
        self.capture_smart_list_navigation_with_cause(intent, super::AutoAspectResetCause::Reload)
    }

    fn capture_smart_list_navigation_with_cause(
        &mut self,
        intent: &SmartTransitionIntent,
        cause: super::AutoAspectResetCause,
    ) -> Option<super::MainListNavigation> {
        let history = match intent {
            SmartTransitionIntent::Direct { .. } | SmartTransitionIntent::FolderNav(_) => {
                super::MainHistoryOperation::Direct(crate::app::DirectNavigationPurpose::Navigation)
            }
            SmartTransitionIntent::Refresh => super::MainHistoryOperation::SameLocation,
            SmartTransitionIntent::Return { .. } => {
                super::MainHistoryOperation::Restore { route: None }
            }
            SmartTransitionIntent::History => return None,
        };
        let mut navigation = self
            .capture_main_list_navigation(
                history.clone(),
                super::MainListSourceProof::Surface(self.smart_folder_source_lease()?),
            )
            .with_auto_aspect_reset_cause(cause);
        // Opening another Smart definition exits Search, rather than drilling within its
        // transparent overlay. Keep the original explicit Direct operation until adoption.
        if matches!(intent, SmartTransitionIntent::Direct { .. }) {
            navigation.history = history;
        }
        Some(navigation)
    }

    fn begin_smart_folder_transition_root(
        &mut self,
        definition: crate::settings::SmartFolderDefinition,
        refresh: bool,
        intent: SmartTransitionIntent,
        target: SmartFolderTransitionTarget,
        navigation: Option<super::MainListNavigation>,
    ) -> Result<u64, String> {
        if self.archive_modal_refuses_new_child(true) {
            return Err("別の本を開く処理が完了するまでお待ちください".into());
        }
        self.capture_main_list_restore_cursor();
        let navigation = navigation
            .or_else(|| self.capture_smart_list_navigation(&intent))
            .ok_or_else(|| "メインの表示状態を確認できません".to_owned())?;
        let mut request_id = self.smart_folder_transition_sequence.wrapping_add(1);
        if request_id == 0 {
            request_id = 1;
        }
        let io_sem = self
            .indexer_init
            .as_ref()
            .map(|manager| manager.io_sem())
            .unwrap_or_else(|| {
                Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(
                    self.settings.indexer_speed_profile.io_permits().max(1),
                ))
            });
        let tombstones = self
            .smart_folder_removed_paths
            .get(&definition.id)
            .cloned()
            .unwrap_or_default();
        let pending = spawn_smart_folder_scan(
            definition,
            request_id,
            refresh,
            tombstones,
            SmartFolderScanOptions::from(&*self.settings),
            io_sem,
        )?;
        if self.smart_pdf_password_dialog_path().is_some() {
            self.clear_smart_pdf_dialog_if_unclaimed();
        }
        self.smart_folder_transition_sequence = request_id;
        self.retire_replaced_main_list_requests_with_startup_intent(
            Some(super::MainListRequestOwner::Smart),
            !matches!(intent, SmartTransitionIntent::Refresh),
        );
        self.retire_smart_folder_transition(
            crate::ui_dialogs::epub_convert::EpubConvertExit::Superseded,
        );
        self.smart_folder_transition = Some(Box::new(SmartFolderTransition {
            restore_intent: if matches!(intent, SmartTransitionIntent::Refresh) {
                super::StartupListIntent::PreservePresentation
            } else {
                super::StartupListIntent::ExplicitList
            },

            request_id,
            navigation,
            intent,
            target,
            progress: SmartFolderProgress::default(),
            phase: SmartFolderTransitionPhase::RootScan(pending),
        }));
        #[cfg(all(windows, feature = "test-script"))]
        if self
            .smart_folder_transition
            .as_ref()
            .is_some_and(|request| {
                matches!(request.target, SmartFolderTransitionTarget::Child { .. })
                    && self.main_list_navigation_is_current(&request.navigation)
            })
        {
            // A nonresident history child creates its owner before preparing its root.
            self.test_script_record_folder_load_owner(&super::StartupListIntent::ExplicitList);
        }
        Ok(request_id)
    }

    /// Rebuild a return target from the settled session's root facts without publishing an
    /// intermediate root or repeating the source scan. The old child remains the visible owner
    /// until the worker's prepared root is adopted.
    fn begin_staged_smart_root_reprepare(
        &mut self,
        mut snapshot: SmartFolderSnapshot,
        definition: &crate::settings::SmartFolderDefinition,
        state: super::top_level_grid_view::SmartFolderViewState,
        intent: SmartTransitionIntent,
        navigation: Option<super::MainListNavigation>,
    ) -> Result<u64, String> {
        if self.archive_modal_refuses_new_child(true) {
            return Err("別の本を開く処理が完了するまでお待ちください".into());
        }
        self.capture_main_list_restore_cursor();
        let navigation = navigation
            .or_else(|| self.capture_smart_list_navigation(&intent))
            .ok_or_else(|| "メインの表示状態を確認できません".to_owned())?;
        let mut request_id = self.smart_folder_transition_sequence.wrapping_add(1);
        if request_id == 0 {
            request_id = 1;
        }
        adopt_smart_folder_presentation(&mut snapshot.definition, definition);
        let mut transition = SmartFolderTransition {
            restore_intent: super::StartupListIntent::ExplicitList,

            request_id,
            navigation,
            intent,
            target: SmartFolderTransitionTarget::Root(state),
            progress: SmartFolderProgress::default(),
            phase: SmartFolderTransitionPhase::Retired,
        };
        let pending = self.spawn_smart_transition_prepare(
            &transition,
            snapshot,
            false,
            HashSet::new(),
            None,
        )?;
        transition.phase = SmartFolderTransitionPhase::RootPrepare(pending);
        self.smart_folder_transition_sequence = request_id;
        self.retire_replaced_main_list_requests_with_startup_intent(
            Some(super::MainListRequestOwner::Smart),
            !matches!(transition.intent, SmartTransitionIntent::Refresh),
        );
        self.retire_smart_folder_transition(
            crate::ui_dialogs::epub_convert::EpubConvertExit::Superseded,
        );
        self.smart_folder_transition = Some(Box::new(transition));
        Ok(request_id)
    }

    fn smart_physical_target_state(
        &self,
        path: &Path,
    ) -> Option<super::top_level_grid_view::SmartFolderViewState> {
        self.top_level_grid_view.smart_folder_session()?;
        let mut state = self.top_level_grid_view.smart_folder()?.clone();
        let accepted = if state.contains_scoped_path(path) {
            state.move_to(path)
        } else {
            state.enter_containing_path(path)
        };
        if !accepted {
            return None;
        }
        Some(state)
    }

    /// Classify an admitted Smart destination without another UI-thread filesystem probe. The
    /// current row supplies a nested virtual child's kind; history uses its adopted typed kind
    /// after that row's source session has gone away.
    pub(crate) fn smart_physical_target_kind(&self, path: &Path) -> Option<SmartChildKind> {
        use super::top_level_grid_view::SmartFolderPosition;
        let state = self.smart_physical_target_state(path)?;
        if let Some(kind) = self.items.iter().find_map(|item| {
            item.container_path()
                .filter(|visible| crate::folder_tree::path_eq(visible, path))
                .and_then(|_| match item {
                    GridItem::Folder(_) => Some(SmartChildKind::Folder),
                    GridItem::PdfFile(_) => Some(SmartChildKind::Pdf),
                    GridItem::ZipFile(_) => Some(SmartChildKind::Zip),
                    GridItem::ConvertibleArchive { .. } => Some(SmartChildKind::ConvertibleArchive),
                    _ => None,
                })
        }) {
            return Some(kind);
        }
        match state.position {
            SmartFolderPosition::Scoped { current_kind, .. } => Some(current_kind),
            SmartFolderPosition::Container { root_entry, .. } => state
                .navigation_entries
                .iter()
                .find(|entry| crate::folder_tree::path_eq(&entry.logical_path, &root_entry))
                .map(|entry| entry.kind),
            SmartFolderPosition::Root => None,
        }
    }

    /// Stage one resident Smart physical navigation without taking its current grid, workers,
    /// or pending PDF/ZIP verification. A ready pre-scan is transferred rather than repeated.
    #[cfg(test)]
    pub(crate) fn begin_smart_physical_navigation(
        &mut self,
        path: PathBuf,
        kind: SmartChildKind,
        auto_fullscreen: bool,
        pre_scan: Option<ScannedDir>,
        source_index: Option<usize>,

        restore_intent: crate::app::StartupListIntent,
    ) -> Result<(), Option<ScannedDir>> {
        self.begin_smart_physical_navigation_with_navigation(
            path,
            kind,
            auto_fullscreen,
            pre_scan,
            source_index,
            restore_intent,
            None,
            MainListRequestStage::Admission,
            None,
        )
    }

    pub(super) fn begin_smart_physical_navigation_with_navigation(
        &mut self,
        path: PathBuf,
        kind: SmartChildKind,
        auto_fullscreen: bool,
        pre_scan: Option<ScannedDir>,
        source_index: Option<usize>,
        restore_intent: super::StartupListIntent,
        navigation: Option<super::MainListNavigation>,
        stage: MainListRequestStage,
        source_kind: Option<super::OpenPathKind>,
    ) -> Result<(), Option<ScannedDir>> {
        self.begin_smart_physical_navigation_with_backing_at_stage(
            path.clone(),
            path,
            kind,
            auto_fullscreen,
            pre_scan,
            source_index,
            restore_intent,
            navigation,
            stage,
            source_kind,
        )
    }

    pub(super) fn begin_smart_physical_navigation_with_backing(
        &mut self,
        path: PathBuf,
        backing: PathBuf,
        kind: SmartChildKind,
        auto_fullscreen: bool,
        pre_scan: Option<ScannedDir>,
        source_index: Option<usize>,
        restore_intent: super::StartupListIntent,
        navigation: Option<super::MainListNavigation>,
        source_kind: Option<super::OpenPathKind>,
    ) -> Result<(), Option<ScannedDir>> {
        self.begin_smart_physical_navigation_with_backing_at_stage(
            path,
            backing,
            kind,
            auto_fullscreen,
            pre_scan,
            source_index,
            restore_intent,
            navigation,
            MainListRequestStage::Admission,
            source_kind,
        )
    }

    pub(super) fn begin_smart_physical_navigation_with_backing_at_stage(
        &mut self,
        path: PathBuf,
        backing: PathBuf,
        kind: SmartChildKind,
        auto_fullscreen: bool,
        pre_scan: Option<ScannedDir>,
        source_index: Option<usize>,
        restore_intent: super::StartupListIntent,
        navigation: Option<super::MainListNavigation>,
        stage: MainListRequestStage,
        source_kind: Option<super::OpenPathKind>,
    ) -> Result<(), Option<ScannedDir>> {
        self.begin_smart_physical_navigation_with_prepared_child(
            path,
            backing,
            kind,
            auto_fullscreen,
            pre_scan,
            source_index,
            restore_intent,
            navigation,
            stage,
            source_kind,
            None,
        )
    }

    fn begin_smart_physical_navigation_with_prepared_child(
        &mut self,
        path: PathBuf,
        backing: PathBuf,
        mut kind: SmartChildKind,
        auto_fullscreen: bool,
        pre_scan: Option<ScannedDir>,
        source_index: Option<usize>,
        restore_intent: super::StartupListIntent,
        navigation: Option<super::MainListNavigation>,
        stage: MainListRequestStage,
        source_kind: Option<super::OpenPathKind>,
        prepared_phase: Option<SmartFolderTransitionPhase>,
    ) -> Result<(), Option<ScannedDir>> {
        if (stage == MainListRequestStage::Admission
            && self.document_open_modal_admission_blocked())
            || (self.archive_convert_dialog_visible()
                && self.archive_convert.as_ref().is_some_and(|archive| {
                    archive.completion.context() == self.archive_convert_context_id()
                }))
        {
            if stage == MainListRequestStage::Admission {
                self.record_document_open_modal_refusal("smart_physical_navigation");
            }
            return Err(pre_scan);
        }
        let Some(mut state) = self.smart_physical_target_state(&path) else {
            return Err(pre_scan);
        };
        let source_kind = if pre_scan.is_some() {
            Some(super::OpenPathKind::Directory)
        } else {
            self.prefer_scanned_directory_kind(&backing, source_kind)
        };
        if source_kind == Some(super::OpenPathKind::Directory) {
            kind = SmartChildKind::Folder;
            reconcile_smart_directory_position(&mut state, &path);
        }
        if let super::top_level_grid_view::SmartFolderPosition::Scoped { current_kind, .. } =
            &mut state.position
        {
            *current_kind = kind;
        }
        let Some(source_lease) = self.smart_folder_source_lease() else {
            return Err(pre_scan);
        };
        if pre_scan.is_some() && kind != SmartChildKind::Folder {
            return Err(pre_scan);
        }
        let preflight_kind = if matches!(
            restore_intent.materialization_intent(),
            super::StartupListIntent::RefreshList {
                target: crate::settings::StartupListTarget::PhysicalList {
                    zip_prefix: Some(_),
                    ..
                },
                ..
            }
        ) || (path != backing
            && backing
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip")))
        {
            SmartChildKind::Zip
        } else if path != backing
            && backing
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        {
            SmartChildKind::Pdf
        } else {
            kind
        };
        let source = match SmartChildSource::try_new(path, backing) {
            Ok(source) => source,
            Err(reason) => {
                self.show_open_admission_refusal(reason);
                return Err(pre_scan);
            }
        };
        let mut effects = source_index
            .filter(|&index| {
                self.items.get(index).and_then(GridItem::container_path)
                    == Some(source.logical_source.as_path())
            })
            .map(|index| {
                let suppress_rating_filter =
                    self.rating_filter_suppressed_at.is_none() && self.rating_filter_active() && {
                        let stars = self.get_rating(index);
                        (1..=5).contains(&stars)
                            && self.items.get(index).is_some_and(|item| {
                                super::passes_rating_filter(
                                    item,
                                    stars,
                                    &self.settings.rating_filter,
                                )
                            })
                    };
                SmartPhysicalOpenEffects {
                    suppress_rating_filter,
                    select_after_load: None,
                }
            })
            .unwrap_or_default();
        let mut request_id = self.smart_folder_transition_sequence.wrapping_add(1);
        if request_id == 0 {
            request_id = 1;
        }
        let phase = if let Some(phase) = prepared_phase {
            phase
        } else if let Some(scan) = pre_scan {
            SmartFolderTransitionPhase::ChildReady {
                root: SmartFolderTransitionRoot::Resident,
                child: SmartPhysicalReady::Folder(scan),
            }
        } else {
            let Ok(child) = self.begin_smart_child_preflight_with_source_kind(
                &source,
                preflight_kind,
                source_kind,
            ) else {
                return Err(None);
            };
            SmartFolderTransitionPhase::ChildPreflight {
                root: SmartFolderTransitionRoot::Resident,
                child,
            }
        };
        if matches!(
            &phase,
            SmartFolderTransitionPhase::ChildReady {
                child: SmartPhysicalReady::Folder(_),
                ..
            } | SmartFolderTransitionPhase::ChildPreflight {
                child: SmartPhysicalPreflight::Folder { .. },
                ..
            }
        ) {
            kind = SmartChildKind::Folder;
            reconcile_smart_directory_position(&mut state, &source.logical_source);
        }
        if kind == SmartChildKind::Folder {
            effects.select_after_load = self.effective_folder().and_then(|current| {
                current
                    .parent()
                    .filter(|parent| crate::folder_tree::path_eq(parent, &source.logical_source))
                    .and_then(|_| current.file_name())
                    .and_then(|name| name.to_str())
                    .map(str::to_owned)
            });
        }
        if self.smart_pdf_password_dialog_path().is_some() {
            self.clear_smart_pdf_dialog_if_unclaimed();
        }
        self.smart_folder_transition_sequence = request_id;
        self.retire_replaced_main_list_requests_with_startup_intent(
            Some(super::MainListRequestOwner::Smart),
            restore_intent.replaces_deferred_startup_open()
                && stage == MainListRequestStage::Admission,
        );
        if stage == MainListRequestStage::Continuation
            && restore_intent.replaces_deferred_startup_open()
        {
            // A classified open can retire grid traversal only after preparation succeeds.
            self.retire_main_grid_folder_navigation_for_admission();
        }
        self.retire_smart_folder_transition(
            crate::ui_dialogs::epub_convert::EpubConvertExit::Superseded,
        );
        self.smart_folder_transition = Some(Box::new(SmartFolderTransition {
            restore_intent: restore_intent.clone(),

            request_id,
            navigation: navigation.unwrap_or_else(|| {
                self.capture_main_list_navigation(
                    super::MainHistoryOperation::Direct(
                        crate::app::DirectNavigationPurpose::Navigation,
                    ),
                    super::MainListSourceProof::Surface(source_lease),
                )
                .with_auto_aspect_reset_cause(restore_intent.auto_aspect_reset_cause())
            }),
            intent: SmartTransitionIntent::Direct { origin: None },
            target: SmartFolderTransitionTarget::Child {
                state,
                source,
                kind,
                auto_fullscreen,
                effects,
                archive_commit: None,
            },
            progress: SmartFolderProgress::default(),
            phase,
        }));
        #[cfg(all(windows, feature = "test-script"))]
        if self
            .smart_folder_transition
            .as_ref()
            .is_some_and(|request| self.main_list_navigation_is_current(&request.navigation))
        {
            // Direct dispatcher entries delegate here; they do not count a second start.
            // Prepared child adoption and conversion/password resumes keep this owner.
            self.test_script_record_folder_load_owner(&restore_intent);
        }
        // Archive conversion is a separate dialog/worker owner. Retire an older dialog only
        // after this request is admitted; its exact request ID prevents the old cancel callback
        // from retiring the newly staged Smart open, including a same-source re-open.
        if self.archive_convert.is_some() && !self.archive_convert_dialog_visible() {
            self.cancel_archive_convert_for_navigation("staged_smart_navigation_replaced_archive");
        }
        Ok(())
    }

    /// A Ctrl folder traversal is an input intent, not an already adopted folder. Keep its
    /// fullscreen reopen and queued DFS steps with the offscreen request until visible commit.
    pub(crate) fn begin_smart_folder_dfs_navigation(
        &mut self,
        path: PathBuf,
        kind: SmartChildKind,
        pre_scan: Option<ScannedDir>,
        queued_steps: i32,
        mode: super::FolderNavMode,
        history_trigger: super::HistoryTrigger,
        restore_video_tile: bool,
    ) -> Result<(), Option<ScannedDir>> {
        // apply_folder_nav_result checked the captured root entries' identity.
        // A typed root row is proof; a descendant's suffix fallback is not.
        let source_kind = self.top_level_grid_view.smart_folder().and_then(|state| {
            state
                .navigation_entries
                .iter()
                .find(|entry| crate::folder_tree::path_eq(&entry.logical_path, &path))
                .map(|entry| match entry.kind {
                    SmartChildKind::Folder => super::OpenPathKind::Directory,
                    _ => super::OpenPathKind::File,
                })
        });
        let source_kind = self.prefer_scanned_directory_kind(&path, source_kind);
        self.begin_smart_physical_navigation_with_navigation(
            path,
            kind,
            false,
            pre_scan,
            None,
            super::StartupListIntent::folder_navigation(&mode),
            None,
            MainListRequestStage::Continuation,
            source_kind,
        )?;
        if let Some(transition) = self.smart_folder_transition.as_mut() {
            let request_id = transition.request_id;
            let fullscreen = matches!(
                &mode,
                super::FolderNavMode::SmartFolder {
                    fullscreen: true,
                    ..
                }
            );
            transition.intent = SmartTransitionIntent::FolderNav(SmartFolderNavContinuation {
                queued_steps,
                mode,
                history_trigger,
                restore_video_tile,
            });
            if fullscreen {
                self.bind_smart_folder_navigation_sequence(request_id);
            }
        }
        // ArchiveConvert is a wait for the archive owner, not a worker of its own.
        // Start it only after the accepted DFS request owns its reopen/queued steps.
        if kind == SmartChildKind::ConvertibleArchive {
            self.start_smart_archive_conversion_current();
        }
        Ok(())
    }

    pub(super) fn adopt_prepared_smart_dfs(
        &mut self,
        path: PathBuf,
        backing: PathBuf,
        kind: SmartChildKind,
        payload: super::collection_navigation::PhysicalHistoryPreflightPayload,
        navigation: Option<super::MainListNavigation>,
        continuation: super::PhysicalHistoryDfsContinuation,
        restore_intent: super::StartupListIntent,
    ) -> bool {
        use super::collection_navigation::PhysicalHistoryPreflightPayload as Payload;
        let classified_kind = if matches!(payload, Payload::Folder(_)) {
            super::OpenPathKind::Directory
        } else {
            super::OpenPathKind::File
        };
        let (phase, failure, convert) = match payload {
            Payload::Folder(scan) => (
                SmartFolderTransitionPhase::ChildReady {
                    root: SmartFolderTransitionRoot::Resident,
                    child: SmartPhysicalReady::Folder(scan),
                },
                None,
                false,
            ),
            Payload::Zip(enumeration) => (
                SmartFolderTransitionPhase::ChildReady {
                    root: SmartFolderTransitionRoot::Resident,
                    child: SmartPhysicalReady::Zip(enumeration),
                },
                None,
                false,
            ),
            Payload::PdfPages(result) => (
                SmartFolderTransitionPhase::ChildReady {
                    root: SmartFolderTransitionRoot::Resident,
                    child: SmartPhysicalReady::PdfPages {
                        pages: result.pages,
                        direction: result.direction,
                        password: self.pdf_open_password_attempt(&path, None),
                    },
                },
                None,
                false,
            ),
            Payload::PdfPasswordRequired => (
                SmartFolderTransitionPhase::ChildPreflight {
                    root: SmartFolderTransitionRoot::Resident,
                    child: SmartPhysicalPreflight::PdfPassword {
                        path: path.clone(),
                        invalid_password: false,
                    },
                },
                None,
                false,
            ),
            Payload::PdfOpenFailure(failure) => (
                SmartFolderTransitionPhase::ChildPreflight {
                    root: SmartFolderTransitionRoot::Resident,
                    child: SmartPhysicalPreflight::EpubConvert,
                },
                Some(failure),
                false,
            ),
            Payload::ConvertibleArchive(_)
            | Payload::ConvertiblePasswordRequired
            | Payload::RarOpen => (
                SmartFolderTransitionPhase::ChildPreflight {
                    root: SmartFolderTransitionRoot::Resident,
                    child: SmartPhysicalPreflight::ArchiveConvert,
                },
                None,
                true,
            ),
            Payload::ZipCached { .. } | Payload::InspectedArchive(_) => {
                unreachable!("backing was split by the accepted DFS owner")
            }
        };
        if self
            .begin_smart_physical_navigation_with_prepared_child(
                path.clone(),
                backing,
                kind,
                false,
                None,
                None,
                restore_intent.clone(),
                navigation,
                MainListRequestStage::Continuation,
                Some(classified_kind),
                Some(phase),
            )
            .is_err()
        {
            return false;
        }
        let transition = self
            .smart_folder_transition
            .as_mut()
            .expect("prepared Smart request installed");
        let request_id = transition.request_id;
        transition.intent = SmartTransitionIntent::FolderNav(SmartFolderNavContinuation {
            queued_steps: continuation.queued_steps,
            mode: continuation.mode,
            history_trigger: continuation.history_trigger,
            restore_video_tile: continuation.restore_video_tile,
        });
        if continuation.fullscreen {
            self.bind_smart_folder_navigation_sequence(request_id);
        }
        if let Some(failure) = failure {
            let owner =
                super::OpenRequestOwner::MainGridArchive(super::MainGridArchiveTransitionIntent {
                    source_path: path.clone(),
                    reading_history_return_from: None,
                    suppress_rating_filter: false,
                    suppress_facet_filter: false,
                    smart_folder_owner: super::SmartGridArchiveOwner::Transition(request_id),
                    rating_grid_owner: None,
                    collection_grid_owner: None,
                });
            if self.route_pdf_open_failure(owner, &path, failure, restore_intent)
                != super::PdfOpenFailureRoute::ConversionDialogOpened
            {
                self.retire_smart_folder_transition(
                    crate::ui_dialogs::epub_convert::EpubConvertExit::Abort,
                );
                return false;
            }
        }
        if convert {
            self.start_smart_archive_conversion_current();
        }
        true
    }

    /// A DFS result belongs to the exact prepared root order it captured. Visible PDF page
    /// verification may advance items_generation without changing this order, so that counter
    /// is intentionally absent from the check.
    pub(crate) fn smart_folder_navigation_target_current(
        &self,
        state: &super::top_level_grid_view::SmartFolderViewState,
        path: &Path,
    ) -> bool {
        self.top_level_grid_view
            .smart_folder()
            .is_some_and(|current| {
                current.definition_id == state.definition_id
                    && Arc::ptr_eq(&current.navigation_entries, &state.navigation_entries)
            })
            && !self.smart_folder_navigation_target_removed(state.definition_id, path)
    }

    fn smart_folder_navigation_target_removed(
        &self,
        definition_id: uuid::Uuid,
        path: &Path,
    ) -> bool {
        self.smart_folder_removed_paths
            .get(&definition_id)
            .is_some_and(|removed| {
                smart_folder_path_is_removed(&crate::path_key::normalize_keep_drive(path), removed)
            })
    }

    /// The grid's Smart container opens share one staged owner. Ordinary, collection, search,
    /// and detached opens keep their existing navigation path when no Smart session is mounted.
    pub(crate) fn begin_smart_grid_container_navigation(
        &mut self,
        index: usize,
        path: PathBuf,
        auto_fullscreen: bool,

        restore_intent: crate::app::StartupListIntent,
    ) -> bool {
        self.begin_smart_grid_container_navigation_with_admission(
            index,
            path,
            auto_fullscreen,
            restore_intent,
        )
        .handled
    }

    pub(crate) fn begin_smart_grid_container_navigation_with_admission(
        &mut self,
        index: usize,
        path: PathBuf,
        auto_fullscreen: bool,

        restore_intent: crate::app::StartupListIntent,
    ) -> super::ActionRouteResult {
        if self.top_level_grid_view.smart_folder_session().is_none() {
            return super::ActionRouteResult::new(false, super::ActionAdmission::Rejected);
        }
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("smart_grid_container_navigation");
            return super::ActionRouteResult::new(true, super::ActionAdmission::Rejected);
        }
        if super::App::path_needs_open_classification(&path) {
            return match self.start_open_path_classification(
                path,
                super::ClassifiedOpenContinuation::SmartGrid {
                    restore_intent: restore_intent.clone(),

                    index,
                    auto_fullscreen,
                },
            ) {
                super::OpenAdmission::Accepted => {
                    super::ActionRouteResult::new(true, super::ActionAdmission::Accepted)
                }
                super::OpenAdmission::Refused(reason) => {
                    self.show_open_admission_refusal(reason);
                    super::ActionRouteResult::new(true, super::ActionAdmission::Rejected)
                }
                super::OpenAdmission::NotApplicable => {
                    unreachable!("the path was checked before classification")
                }
            };
        }
        self.begin_smart_grid_container_navigation_classified_with_admission(
            index,
            path.clone(),
            auto_fullscreen,
            self.prefer_scanned_directory_kind(&path, Some(super::OpenPathKind::File))
                .expect("a scanned container row supplies its kind"),
            None,
            restore_intent.clone(),
            None,
            MainListRequestStage::Admission,
        )
    }

    pub(in crate::app) fn begin_smart_grid_container_navigation_classified(
        &mut self,
        index: usize,
        path: PathBuf,
        auto_fullscreen: bool,
        classified_kind: super::OpenPathKind,
        pre_scan: Option<super::ScannedDir>,

        restore_intent: crate::app::StartupListIntent,
        navigation: Option<super::MainListNavigation>,
        stage: MainListRequestStage,
    ) -> bool {
        self.begin_smart_grid_container_navigation_classified_with_admission(
            index,
            path,
            auto_fullscreen,
            classified_kind,
            pre_scan,
            restore_intent,
            navigation,
            stage,
        )
        .handled
    }

    pub(in crate::app) fn begin_smart_grid_container_navigation_classified_with_admission(
        &mut self,
        index: usize,
        path: PathBuf,
        auto_fullscreen: bool,
        classified_kind: super::OpenPathKind,
        pre_scan: Option<super::ScannedDir>,

        restore_intent: crate::app::StartupListIntent,
        navigation: Option<super::MainListNavigation>,
        stage: MainListRequestStage,
    ) -> super::ActionRouteResult {
        if self.top_level_grid_view.smart_folder_session().is_none() {
            return super::ActionRouteResult::new(false, super::ActionAdmission::Rejected);
        }
        let Some(item) = self.items.get(index) else {
            return super::ActionRouteResult::new(false, super::ActionAdmission::Rejected);
        };
        // The classified request captured this row's path before the worker ran. Never read
        // a shifted successor's kind or source effects from the old index during handoff.
        if !item
            .container_path()
            .is_some_and(|source| crate::folder_tree::path_eq(source, &path))
        {
            return super::ActionRouteResult::new(false, super::ActionAdmission::Rejected);
        }
        let kind = match item {
            GridItem::Folder(_) => SmartChildKind::Folder,
            GridItem::PdfFile(_) => SmartChildKind::Pdf,
            GridItem::ZipFile(_) => SmartChildKind::Zip,
            GridItem::ConvertibleArchive { .. } => SmartChildKind::ConvertibleArchive,
            _ => return super::ActionRouteResult::new(false, super::ActionAdmission::Rejected),
        };
        let kind = if classified_kind == super::OpenPathKind::Directory {
            SmartChildKind::Folder
        } else {
            kind
        };
        if kind == SmartChildKind::ConvertibleArchive
            && self.settings.archive_file_handling_ignores_convertible()
        {
            self.show_feedback_warning("設定により変換が必要な本を無視しています".into());
            return super::ActionRouteResult::new(true, super::ActionAdmission::Rejected);
        }
        if kind == SmartChildKind::Pdf
            && self.settings.epub_file_handling_ignores_epub()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
        {
            self.show_feedback_warning("設定により EPUB を無視しています".into());
            return super::ActionRouteResult::new(true, super::ActionAdmission::Rejected);
        }
        if self
            .begin_smart_physical_navigation_with_navigation(
                path.clone(),
                kind,
                auto_fullscreen,
                pre_scan,
                Some(index),
                restore_intent.clone(),
                navigation,
                stage,
                matches!(
                    classified_kind,
                    super::OpenPathKind::Directory
                        | super::OpenPathKind::File
                        | super::OpenPathKind::PdfFile(_)
                )
                .then_some(classified_kind),
            )
            .is_err()
        {
            self.show_feedback_warning("コンテナの読み取りを開始できませんでした".into());
            return super::ActionRouteResult::new(true, super::ActionAdmission::Rejected);
        }
        if kind == SmartChildKind::ConvertibleArchive {
            self.start_smart_archive_conversion_current();
        }
        super::ActionRouteResult::new(true, super::ActionAdmission::Accepted)
    }

    /// Conversion belongs to the staged request, including a history target whose root has
    /// only been prepared offscreen and therefore has no visible source item index.
    pub(super) fn start_smart_archive_conversion_current(&mut self) {
        let Some(transition) = self.smart_folder_transition.as_ref() else {
            return;
        };
        let SmartFolderTransitionTarget::Child {
            source,
            kind: SmartChildKind::ConvertibleArchive,
            auto_fullscreen,
            ..
        } = &transition.target
        else {
            return;
        };
        let path = source.logical_source.to_path_buf();
        let auto_fullscreen = *auto_fullscreen;
        let owner =
            super::OpenRequestOwner::MainGridArchive(super::MainGridArchiveTransitionIntent {
                source_path: path.clone(),
                reading_history_return_from: None,
                suppress_rating_filter: false,
                suppress_facet_filter: false,
                smart_folder_owner: super::SmartGridArchiveOwner::Transition(transition.request_id),
                rating_grid_owner: None,
                collection_grid_owner: None,
            });
        let format = path
            .extension()
            .and_then(|extension| extension.to_str())
            .and_then(crate::archive_converter::ArchiveFormat::from_extension);
        let started = match format {
            Some(crate::archive_converter::ArchiveFormat::Rar) => {
                let restore_intent = transition.restore_intent.clone();
                !self.archive_modal_refuses_new_child(true)
                    && self.request_rar_open_owned(path, auto_fullscreen, owner, restore_intent)
            }
            Some(format) => {
                if let Some(cached) = self.try_archive_cache_lookup(&path) {
                    self.supply_smart_archive_load_alias(&cached, &owner)
                } else {
                    let restore_intent = transition.restore_intent.clone();
                    !self.archive_modal_refuses_new_child(true)
                        && self.request_archive_convert_owned(
                            path,
                            format,
                            auto_fullscreen,
                            owner,
                            restore_intent,
                        )
                }
            }
            None => false,
        };
        if !started {
            self.retire_smart_folder_transition(
                crate::ui_dialogs::epub_convert::EpubConvertExit::Abort,
            );
            self.reprepare_visible_smart_root_after_staged_terminal();
            self.show_feedback_warning("アーカイブの読み取りを開始できませんでした".into());
        }
    }

    pub(crate) fn smart_grid_archive_owner_for_source(
        &self,
        path: &Path,
    ) -> super::SmartGridArchiveOwner {
        if let Some(transition) = self.smart_folder_transition.as_ref()
            && self.main_list_navigation_is_current(&transition.navigation)
            && matches!(
                &transition.target,
                SmartFolderTransitionTarget::Child { source, kind: SmartChildKind::ConvertibleArchive, .. }
                    if crate::folder_tree::path_eq(&source.logical_source, path)
            )
        {
            return super::SmartGridArchiveOwner::Transition(transition.request_id);
        }
        if self.top_level_grid_view.smart_folder_session().is_some() {
            super::SmartGridArchiveOwner::UnclaimedSmart
        } else {
            super::SmartGridArchiveOwner::None
        }
    }

    pub(crate) fn smart_folder_transition_request_is_current(
        &self,
        request_id: u64,
        source_path: &Path,
    ) -> bool {
        self.smart_folder_transition.as_ref().is_some_and(|transition| {
            transition.request_id == request_id
                && self.main_list_navigation_is_current(&transition.navigation)
                && matches!(
                    &transition.target,
                    SmartFolderTransitionTarget::Child { source, kind: SmartChildKind::ConvertibleArchive, .. }
                        if crate::folder_tree::path_eq(&source.logical_source, source_path)
                )
        })
    }

    pub(crate) fn smart_epub_conversion_request_is_current(
        &self,
        request_id: u64,
        source_path: &Path,
    ) -> bool {
        self.smart_folder_transition
            .as_ref()
            .is_some_and(|transition| {
                transition.request_id == request_id
                    && self.main_list_navigation_is_current(&transition.navigation)
                    && matches!(
                        &transition.target,
                        SmartFolderTransitionTarget::Child { source, kind: SmartChildKind::Pdf, .. }
                            if crate::folder_tree::path_eq(&source.logical_source, source_path)
                    )
                    && matches!(
                        transition.phase,
                        SmartFolderTransitionPhase::ChildPreflight {
                            child: SmartPhysicalPreflight::EpubConvert,
                            ..
                        }
                    )
            })
    }

    /// A converted EPUB resumes the exact Smart Folder PDF preflight that requested it.
    pub(crate) fn supply_smart_epub_conversion(
        &mut self,
        source_path: &Path,
        owner: &super::OpenRequestOwner,
    ) -> bool {
        let super::OpenRequestOwner::MainGridArchive(intent) = owner else {
            return false;
        };
        let super::SmartGridArchiveOwner::Transition(request_id) = intent.smart_folder_owner else {
            return false;
        };
        let Some(mut transition) = self.smart_folder_transition.take() else {
            return false;
        };
        let valid = transition.request_id == request_id
            && matches!(&transition.target,
                SmartFolderTransitionTarget::Child { source, kind: SmartChildKind::Pdf, .. }
                    if crate::folder_tree::path_eq(&source.logical_source, source_path));
        if !valid {
            self.smart_folder_transition = Some(transition);
            return false;
        }
        let phase = std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired);
        let SmartFolderTransitionPhase::ChildPreflight {
            root,
            child: SmartPhysicalPreflight::EpubConvert,
        } = phase
        else {
            transition.phase = phase;
            self.smart_folder_transition = Some(transition);
            return false;
        };
        let source = match &transition.target {
            SmartFolderTransitionTarget::Child { source, .. } => source.clone(),
            _ => unreachable!(),
        };
        match self.begin_smart_child_preflight_with_source_kind(
            &source,
            SmartChildKind::Pdf,
            Some(super::OpenPathKind::File),
        ) {
            Ok(child) => {
                transition.phase = SmartFolderTransitionPhase::ChildPreflight { root, child };
                self.smart_folder_transition = Some(transition);
                true
            }
            Err(message) => {
                self.show_feedback_warning(message);
                false
            }
        }
    }

    /// Keep the EPUB row as the Smart Folder parent while loading the newly saved PDF.
    pub(crate) fn supply_smart_saved_epub_pdf(
        &mut self,
        source_path: &Path,
        pdf_path: &Path,
        owner: &super::OpenRequestOwner,
    ) -> bool {
        let super::OpenRequestOwner::MainGridArchive(intent) = owner else {
            return false;
        };
        let super::SmartGridArchiveOwner::Transition(request_id) = intent.smart_folder_owner else {
            return false;
        };
        if !self.smart_epub_conversion_request_is_current(request_id, source_path)
            || !crate::folder_tree::path_eq(&source_path.with_extension("pdf"), pdf_path)
        {
            return false;
        }
        let Some(mut transition) = self.smart_folder_transition.take() else {
            return false;
        };
        let phase = std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired);
        let SmartFolderTransitionPhase::ChildPreflight {
            root,
            child: SmartPhysicalPreflight::EpubConvert,
        } = phase
        else {
            transition.phase = phase;
            self.smart_folder_transition = Some(transition);
            return false;
        };
        let load_source =
            match SmartChildSource::try_new(source_path.to_path_buf(), pdf_path.to_path_buf()) {
                Ok(source) => source,
                Err(reason) => {
                    self.show_open_admission_refusal(reason);
                    transition.phase = SmartFolderTransitionPhase::ChildPreflight {
                        root,
                        child: SmartPhysicalPreflight::EpubConvert,
                    };
                    self.smart_folder_transition = Some(transition);
                    return false;
                }
            };
        // The conversion publisher has committed this PDF file. Keep its known type
        // across an optional warm-cache miss, with the original EPUB as logical owner.
        match self.begin_smart_child_preflight_with_source_kind(
            &load_source,
            SmartChildKind::Pdf,
            Some(super::OpenPathKind::File),
        ) {
            Ok(child) => {
                transition.restore_intent = transition.restore_intent.without_origin_page();
                if let SmartFolderTransitionTarget::Child { source, .. } = &mut transition.target {
                    *source = load_source;
                }
                transition.phase = SmartFolderTransitionPhase::ChildPreflight { root, child };
                self.smart_folder_transition = Some(transition);
                true
            }
            Err(message) => {
                self.show_feedback_warning(message);
                false
            }
        }
    }

    /// A converted cache path (or directly readable RAR) is a load alias for the original
    /// Smart row. It joins the same offscreen request instead of entering the ordinary loader.
    pub(crate) fn supply_smart_archive_load_alias(
        &mut self,
        load_path: &Path,
        owner: &super::OpenRequestOwner,
    ) -> bool {
        let super::OpenRequestOwner::MainGridArchive(intent) = owner else {
            return false;
        };
        let super::SmartGridArchiveOwner::Transition(request_id) = intent.smart_folder_owner else {
            return false;
        };
        // The row owner keeps the clicked logical path; the worker may resolve a later RAR
        // volume to a different physical first-volume source before delivering this alias.
        let source_path = intent.source_path.as_path();
        if !self.smart_folder_transition_request_is_current(request_id, source_path) {
            return false;
        }
        let Some(mut transition) = self.smart_folder_transition.take() else {
            return false;
        };
        let phase = std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired);
        let SmartFolderTransitionPhase::ChildPreflight {
            root,
            child: SmartPhysicalPreflight::ArchiveConvert,
        } = phase
        else {
            transition.phase = phase;
            self.smart_folder_transition = Some(transition);
            return false;
        };
        let load_source =
            match SmartChildSource::try_new(source_path.to_path_buf(), load_path.to_path_buf()) {
                Ok(source) => source,
                Err(reason) => {
                    self.show_open_admission_refusal(reason);
                    transition.phase = SmartFolderTransitionPhase::ChildPreflight {
                        root,
                        child: SmartPhysicalPreflight::ArchiveConvert,
                    };
                    self.smart_folder_transition = Some(transition);
                    return false;
                }
            };
        let child = match self.begin_smart_child_preflight_with_source_kind(
            &load_source,
            SmartChildKind::Zip,
            Some(super::OpenPathKind::File),
        ) {
            Ok(child) => child,
            Err(message) => {
                // The alias could not acquire its ZIP worker. This request is terminal;
                // retaining an ArchiveConvert phase would wait for a callback that is done.
                transition.phase = SmartFolderTransitionPhase::ChildPreflight {
                    root,
                    child: SmartPhysicalPreflight::ArchiveConvert,
                };
                drop(transition);
                self.show_feedback_warning(message);
                self.reprepare_visible_smart_root_after_staged_terminal();
                return false;
            }
        };
        let restore_reading_history = self
            .reading_history_return_from
            .as_ref()
            .filter(|from| crate::folder_tree::path_eq(&from.container, source_path))
            .cloned();
        let restore_bookmark_view = self
            .bookmark_view_state
            .as_ref()
            .filter(|state| {
                state
                    .target()
                    .is_some_and(|target| target.matches_loaded_container(source_path))
            })
            .cloned();
        if let SmartFolderTransitionTarget::Child {
            source,
            kind,
            archive_commit,
            ..
        } = &mut transition.target
        {
            *source = load_source;
            *kind = SmartChildKind::Zip;
            *archive_commit = Some(super::SmartFolderArchiveCommit {
                owner: owner.clone(),
                source_path: source_path.to_path_buf(),
                cache_path: load_path.to_path_buf(),
                restore_reading_history,
                restore_bookmark_view,
            });
        }
        transition.phase = SmartFolderTransitionPhase::ChildPreflight { root, child };
        self.smart_folder_transition = Some(transition);
        true
    }

    /// Replay adapters retain the committed source, route, and native surface lease.
    #[cfg(test)]
    pub(crate) fn begin_smart_history_navigation(
        &mut self,
        state: super::top_level_grid_view::SmartFolderViewState,
        direction: SmartHistoryDirection,
    ) -> bool {
        let direction = match direction {
            SmartHistoryDirection::Back => super::FolderHistoryDirection::Back,
            SmartHistoryDirection::Forward => super::FolderHistoryDirection::Forward,
        };
        let candidate = match direction {
            super::FolderHistoryDirection::Back => self.folder_history_back_entry(),
            super::FolderHistoryDirection::Forward => self.folder_history_forward_entry(),
        }
        .cloned();
        let target = super::FolderNavHistoryTarget::SmartFolder(
            self.smart_folder_restore_snapshot(state.clone()),
        );
        let Some(candidate) =
            candidate.filter(|candidate| Self::folder_nav_targets_eq(&candidate.location, &target))
        else {
            return false;
        };
        let Some(plan) = super::FolderHistoryPlan::capture(self, direction, candidate.clone())
        else {
            return false;
        };
        let Some(lease) = self.smart_folder_source_lease() else {
            return false;
        };
        let mut navigation = self
            .capture_main_list_navigation(
                super::MainHistoryOperation::Replay(Box::new(plan)),
                super::MainListSourceProof::Surface(lease),
            )
            .with_auto_aspect_navigation();
        navigation.destination = super::MainListRestoreDestination::Entry(candidate);
        self.begin_smart_history_navigation_request(state, navigation)
    }

    pub(crate) fn begin_smart_history_navigation_request(
        &mut self,
        state: super::top_level_grid_view::SmartFolderViewState,
        navigation: super::MainListNavigation,
    ) -> bool {
        self.begin_staged_smart_target_navigation(
            state,
            SmartTransitionIntent::History,
            Some(navigation),
        )
    }

    /// Borrow the existing request for read-only history button projection.
    pub(crate) fn staged_smart_history_navigation(&self) -> Option<&super::MainListNavigation> {
        self.smart_folder_transition
            .as_ref()
            .map(|transition| &transition.navigation)
    }

    /// A call-local dispatch snapshot distinguishes a newly accepted legacy return.
    pub(super) fn staged_smart_navigation_focus_owner(&self) -> Option<u64> {
        self.smart_folder_transition
            .as_ref()
            .filter(|transition| self.main_list_navigation_is_current(&transition.navigation))
            .map(|transition| transition.request_id)
    }

    /// Rapid input advances the one request's virtual cursor. A cross-kind
    /// handoff moves it unchanged; live history is never committed before load.
    pub(crate) fn advance_staged_smart_history(
        &mut self,
        direction: SmartHistoryDirection,
    ) -> Option<StagedSmartHistoryAction> {
        let transition = self.smart_folder_transition.as_ref()?;
        let super::MainHistoryOperation::Replay(plan) = &transition.navigation.history else {
            return None;
        };
        if !self.main_list_navigation_is_current(&transition.navigation) {
            self.retire_smart_folder_transition(
                crate::ui_dialogs::epub_convert::EpubConvertExit::Superseded,
            );
            self.reprepare_visible_smart_root_after_staged_terminal();
            return Some(StagedSmartHistoryAction::Handled);
        }
        let mut navigation = transition.navigation.clone();
        let mut next = plan.clone();
        let direction = match direction {
            SmartHistoryDirection::Back => super::FolderHistoryDirection::Back,
            SmartHistoryDirection::Forward => super::FolderHistoryDirection::Forward,
        };
        let Some(target) = next.advance(direction) else {
            return Some(StagedSmartHistoryAction::Handled);
        };
        self.retire_smart_folder_transition(
            crate::ui_dialogs::epub_convert::EpubConvertExit::Superseded,
        );
        if next.returned_to_origin() {
            self.reprepare_visible_smart_root_after_staged_terminal();
            return Some(StagedSmartHistoryAction::Handled);
        }
        navigation.history = super::MainHistoryOperation::Replay(next);
        navigation.destination = super::MainListRestoreDestination::Entry(target.clone());
        match &target.location {
            super::FolderNavHistoryTarget::SmartFolder(state) => {
                let _ =
                    self.begin_smart_history_navigation_request(state.state.clone(), navigation);
                Some(StagedSmartHistoryAction::Handled)
            }
            _ => Some(StagedSmartHistoryAction::Dispatch { target, navigation }),
        }
    }

    /// Search remains the visible owner until the saved Smart destination is adopted.
    pub(crate) fn begin_smart_search_return_navigation(
        &mut self,
        restore: super::top_level_grid_view::SmartFolderRestore,
    ) -> bool {
        let route = self
            .top_level_grid_view
            .return_origin()
            .map(|origin| origin.route.clone())
            .unwrap_or_else(|| self.facet_navigation.route().clone());
        let Some(mut navigation) = self.capture_smart_list_navigation_with_cause(
            &SmartTransitionIntent::Return { anchor: None },
            super::AutoAspectResetCause::Navigation,
        ) else {
            return false;
        };
        navigation.destination = super::MainListRestoreDestination::Origin(Box::new(
            super::top_level_grid_view::TopLevelGridOrigin {
                restore: super::top_level_grid_view::TopLevelGridRestore::SmartFolder(
                    restore.clone(),
                ),
                route,
            },
        ));
        self.begin_staged_smart_target_navigation(
            restore.state,
            SmartTransitionIntent::Return { anchor: None },
            Some(navigation),
        )
    }

    fn resident_smart_root_restore_is_exact(
        &self,
        definition: &crate::settings::SmartFolderDefinition,
    ) -> bool {
        let Some(session) = self.top_level_grid_view.smart_folder_session() else {
            return false;
        };
        if session.definition_id != definition.id
            || session.metadata_revision != self.smart_folder_metadata_revision
            || session.presentation
                != SmartFolderPresentation::for_location(
                    self,
                    &smart_folder_synthetic_path(definition.id),
                    definition.grouping,
                )
        {
            return false;
        }
        match session.phase.visible() {
            SmartFolderOpenPhase::Child {
                parked_root: SmartFolderRootPayload::Visible(_),
                ..
            } => session.root_snapshot().is_some_and(|snapshot| {
                snapshot.file_type_visibility == self.settings.file_type_visibility
                    && smart_folder_prepared_definition_matches(&snapshot.definition, definition)
            }),
            SmartFolderOpenPhase::Child {
                parked_root: SmartFolderRootPayload::Offscreen(prepared),
                ..
            } => {
                let removed_since_scan = self
                    .smart_folder_removed_paths
                    .get(&definition.id)
                    .map(|removed| {
                        smart_folder_tombstones_after_scan_start(
                            removed,
                            &prepared.authoritative_ignored_tombstones,
                        )
                    })
                    .unwrap_or_default();
                prepared.snapshot.file_type_visibility == self.settings.file_type_visibility
                    && prepared.metadata_revision == self.smart_folder_metadata_revision
                    && smart_folder_prepared_definition_matches(
                        &prepared.snapshot.definition,
                        definition,
                    )
                    && removed_since_scan.is_subset(&prepared.applied_tombstones)
            }
            SmartFolderOpenPhase::Root => false,
        }
    }

    fn begin_staged_smart_target_navigation(
        &mut self,
        state: super::top_level_grid_view::SmartFolderViewState,
        intent: SmartTransitionIntent,
        navigation: Option<super::MainListNavigation>,
    ) -> bool {
        use super::top_level_grid_view::SmartFolderPosition;
        let Some(definition) = self
            .settings
            .smart_folders
            .iter()
            .find(|definition| definition.id == state.definition_id)
            .cloned()
        else {
            return false;
        };
        let child = match &state.position {
            SmartFolderPosition::Root => None,
            SmartFolderPosition::Scoped {
                current,
                current_kind,
                ..
            } => {
                let source = match SmartChildSource::try_new(current.clone(), current.clone()) {
                    Ok(source) => source,
                    Err(reason) => {
                        self.show_open_admission_refusal(reason);
                        return false;
                    }
                };
                Some((source, *current_kind))
            }
            SmartFolderPosition::Container {
                root_entry,
                current,
            } => {
                let kind = match classify_entry_kind(root_entry, true, true) {
                    Some(SmartFolderEntryKind::Pdf) => SmartChildKind::Pdf,
                    Some(SmartFolderEntryKind::Zip) => SmartChildKind::Zip,
                    Some(SmartFolderEntryKind::Archive) => SmartChildKind::ConvertibleArchive,
                    _ => return false,
                };
                let source = match SmartChildSource::try_new(root_entry.clone(), current.clone()) {
                    Ok(source) => source,
                    Err(reason) => {
                        self.show_open_admission_refusal(reason);
                        return false;
                    }
                };
                Some((source, kind))
            }
        };
        if child.is_none()
            && matches!(intent, SmartTransitionIntent::History)
            && self.resident_smart_root_restore_is_exact(&definition)
        {
            let synthetic = smart_folder_synthetic_path(state.definition_id);
            return self
                .restore_smart_folder_for_synthetic_path_with_navigation(&synthetic, navigation);
        }
        if child.is_none() {
            let reusable_snapshot = self
                .top_level_grid_view
                .smart_folder_session()
                .filter(|session| session.definition_id == definition.id)
                .and_then(SmartFolderSession::root_snapshot)
                .filter(|snapshot| {
                    snapshot.file_type_visibility == self.settings.file_type_visibility
                        && smart_folder_scan_rules_match(&snapshot.definition, &definition)
                })
                .cloned();
            if let Some(snapshot) = reusable_snapshot {
                return match self.begin_staged_smart_root_reprepare(
                    snapshot,
                    &definition,
                    state,
                    intent,
                    navigation,
                ) {
                    Ok(_) => true,
                    Err(message) => {
                        self.show_feedback_warning(message);
                        false
                    }
                };
            }
        }
        let target = match child {
            Some((source, kind)) => SmartFolderTransitionTarget::Child {
                state,
                source,
                kind,
                auto_fullscreen: false,
                effects: SmartPhysicalOpenEffects::default(),
                archive_commit: None,
            },
            None => SmartFolderTransitionTarget::Root(state),
        };
        match self.begin_smart_folder_transition_root(definition, false, intent, target, navigation)
        {
            Ok(_) => true,
            Err(message) => {
                self.show_feedback_warning(message);
                false
            }
        }
    }

    fn smart_navigation_destination(
        &self,
        navigation: &super::MainListNavigation,
        state: super::top_level_grid_view::SmartFolderViewState,
    ) -> super::FolderNavHistoryEntry {
        self.main_list_requested_destination(
            navigation,
            super::FolderNavHistoryTarget::SmartFolder(self.smart_folder_restore_snapshot(state)),
            None,
        )
    }

    fn adopt_smart_transition_root(
        &mut self,
        request_id: u64,
        prepared: PreparedSmartFolder,
        record_history: bool,
        anchor: Option<PathBuf>,
        prior_origin: Option<super::top_level_grid_view::TopLevelGridOrigin>,
        navigation: super::MainListNavigation,
    ) -> bool {
        let definition_id = prepared.snapshot.definition.id;
        if self.sidecar_restore_active() {
            return false;
        }
        let target =
            super::top_level_grid_view::SmartFolderViewState::root(definition_id, Vec::new());
        let retains_local_search = matches!(
            navigation.history,
            super::MainHistoryOperation::SameLocation
        ) || self.smart_folder_local_search_reapply.is_some();
        let destination = self.smart_navigation_destination(&navigation, target);
        let Some(adoption) = self.prepare_main_list_adoption(navigation, destination) else {
            self.retire_smart_folder_payloads([Box::new(prepared) as RetiredSmartFolderPayload]);
            return false;
        };
        let local_search = retains_local_search
            .then(|| self.capture_local_search_replay())
            .flatten();
        self.adopt_main_list_navigation(
            adoption,
            super::MainListContextBoundaryPlan::None,
            |app, boundary| {
                app.install_adopted_smart_transition_root(
                    request_id,
                    prepared,
                    record_history,
                    anchor,
                    prior_origin,
                    local_search,
                    boundary,
                );
                None
            },
        )
    }

    fn install_adopted_smart_transition_root(
        &mut self,
        request_id: u64,
        prepared: PreparedSmartFolder,
        record_history: bool,
        anchor: Option<PathBuf>,
        prior_origin: Option<super::top_level_grid_view::TopLevelGridOrigin>,
        local_search: Option<super::LocalSearchReplay>,
        boundary: super::MainListInstallBoundary,
    ) {
        let definition_id = prepared.snapshot.definition.id;
        // All fallible work is complete. This is the first point at which the prior viewer may
        // be dismissed or its workers cancelled. In particular, Search and Collection remain
        // live while the new Smart root is scanning and preparing offscreen.
        let departed = self.close_transient_views_before_smart_folder();
        let prior = prior_origin
            .as_ref()
            .map(|origin| origin.restore.clone())
            .unwrap_or(departed);
        if self.smart_folder_pending.is_some()
            || self.smart_folder_prepare_pending.is_some()
            || self.smart_folder_confirm_pending.is_some()
        {
            self.cancel_smart_folder_pending();
        }
        if !self.items_are_smart_folder_view {
            self.smart_folder_saved_folder = self
                .effective_folder()
                .filter(|path| !is_synthetic_view_path(path));
        }
        self.smart_folder_open_origin = Some(Box::new(if record_history {
            SmartFolderOpenOrigin::Direct(prior.clone())
        } else {
            SmartFolderOpenOrigin::ReturnReprepare {
                prior: prior.clone(),
                anchor,
            }
        }));
        self.smart_folder_generation = self.top_level_grid_view.begin(
            super::top_level_grid_view::TopLevelGridSurface::SmartFolder(
                super::top_level_grid_view::SmartFolderViewState::root(definition_id, Vec::new()),
            ),
            Some(prior),
        );
        self.top_level_grid_view.replace_return_origin(prior_origin);
        self.smart_folder_local_search_reapply = local_search;
        self.install_current_prepared_smart_folder_with_boundary(prepared, boundary);
        if let Some(session) = self.top_level_grid_view.smart_folder_session_mut() {
            session.adopted_request_id = Some(request_id);
        }
    }

    fn prepare_smart_child_target(
        &self,
        root: &SmartFolderTransitionRoot,
        target: &mut super::top_level_grid_view::SmartFolderViewState,
        directory: Option<&Path>,
    ) -> bool {
        if let Some(path) = directory {
            reconcile_smart_directory_position(target, path);
        }
        match root {
            SmartFolderTransitionRoot::Resident => {
                if let Some(path) = directory
                    && target.navigation_entries.iter().any(|entry| {
                        crate::folder_tree::path_eq(&entry.logical_path, path)
                            && entry.kind != SmartChildKind::Folder
                    })
                {
                    reconcile_smart_directory_entry(
                        Arc::make_mut(&mut target.navigation_entries).as_mut_slice(),
                        path,
                    );
                }
                self.top_level_grid_view
                    .smart_folder_session()
                    .is_some_and(|session| session.definition_id == target.definition_id)
            }
            SmartFolderTransitionRoot::Offscreen(prepared) => {
                let mut entries = smart_root_navigation_entries(&prepared.items);
                if let Some(path) = directory {
                    reconcile_smart_directory_entry(&mut entries, path);
                }
                if prepared.snapshot.definition.id != target.definition_id
                    || !target.refresh_navigation_entries(entries)
                {
                    return false;
                }
                let root_entry = match &target.position {
                    super::top_level_grid_view::SmartFolderPosition::Container {
                        root_entry,
                        ..
                    } => Some(root_entry.as_path()),
                    super::top_level_grid_view::SmartFolderPosition::Scoped {
                        entry_root, ..
                    } => Some(entry_root.as_path()),
                    super::top_level_grid_view::SmartFolderPosition::Root => None,
                };
                root_entry.is_some_and(|root_entry| {
                    prepared.items.iter().any(|item| {
                        item.drag_source_path()
                            .is_some_and(|path| crate::folder_tree::path_eq(path, root_entry))
                    })
                })
            }
        }
    }

    fn adopt_smart_child_session(
        &mut self,
        request_id: u64,
        root: SmartFolderTransitionRoot,
        target: super::top_level_grid_view::SmartFolderViewState,
        source: &SmartChildSource,
    ) {
        let definition_id = target.definition_id;
        match root {
            SmartFolderTransitionRoot::Offscreen(prepared) => {
                let prior_origin = self.capture_top_level_origin();
                let prior = self.close_transient_views_before_smart_folder();
                if self.smart_folder_pending.is_some()
                    || self.smart_folder_prepare_pending.is_some()
                    || self.smart_folder_confirm_pending.is_some()
                {
                    self.cancel_smart_folder_pending();
                }
                self.smart_folder_saved_folder = self
                    .effective_folder()
                    .filter(|path| !is_synthetic_view_path(path));
                self.smart_folder_generation = self.top_level_grid_view.begin(
                    super::top_level_grid_view::TopLevelGridSurface::SmartFolder(target),
                    Some(prior),
                );
                self.top_level_grid_view.replace_return_origin(prior_origin);
                self.top_level_grid_view
                    .install_smart_folder_session(SmartFolderSession {
                        definition_id,
                        snapshot: None,
                        resort_metadata: None,
                        item_rating_masks: None,
                        rating_rule_qualifying_count: 0,
                        rating_rule_search_match_count: 0,
                        rating_membership_generation: prepared.rating_write_generation,
                        rating_membership_pending: None,
                        presentation: prepared.presentation.clone(),
                        metadata_revision: prepared.metadata_revision,
                        adopted_request_id: Some(request_id),
                        phase: SmartFolderOpenPhase::Child {
                            logical_path: source.logical_source.to_path_buf(),
                            parked_root: SmartFolderRootPayload::Offscreen(prepared),
                        },
                    });
            }
            SmartFolderTransitionRoot::Resident => {
                let mut session = self
                    .top_level_grid_view
                    .take_smart_folder_session()
                    .expect("prepared Smart resident session");
                debug_assert_eq!(session.definition_id, definition_id);
                let previous = std::mem::replace(&mut session.phase, SmartFolderOpenPhase::Root);
                let parked_root = match previous {
                    SmartFolderOpenPhase::Child { parked_root, .. } => parked_root,
                    SmartFolderOpenPhase::Root => {
                        SmartFolderRootPayload::Visible(self.take_visible_smart_folder_grid())
                    }
                };
                self.top_level_grid_view.replace_surface(
                    super::top_level_grid_view::TopLevelGridSurface::SmartFolder(target),
                );
                session.phase = SmartFolderOpenPhase::Child {
                    logical_path: source.logical_source.to_path_buf(),
                    parked_root,
                };
                session.adopted_request_id = Some(request_id);
                self.top_level_grid_view
                    .install_smart_folder_session(session);
            }
        }
        self.current_smart_folder_id = Some(definition_id);
        self.items_are_smart_folder_view = false;
        if let Some((anchor, _)) = self.rating_filter_suppressed_at.as_mut() {
            *anchor = source.logical_source.to_path_buf();
        }
    }

    /// Install an already-scanned Smart Folder child. The caller has checked every fallible
    /// admission and published the Smart session, so this tail only retires the old physical
    /// context and materializes the supplied scan once.
    fn install_smart_prepared_scanned_folder(
        &mut self,
        path: PathBuf,
        prepared: super::PreparedScannedFolderListing,
        authority: super::VisibleInstallAuthority<'_>,

        prepared_visible: super::PreparedVisibleInstall,
    ) -> super::MainListHydration {
        let folder_changes = self
            .current_folder
            .as_ref()
            .map(|current| !crate::folder_tree::path_eq(current, &path))
            .unwrap_or(true);
        if folder_changes {
            self.stack_mode_requested = false;

            crate::thumb_loader::bump_catchup_epoch();
            self.bump_render_epoch_only();
        }
        self.cancel_folder_pane_open(super::PaneOpenRestoreExit::Adopted);
        self.clear_meta_undo();
        crate::zip_loader::clear_nested_cache();
        self.zip_nav = None;
        self.install_prepared_scanned_folder_listing(prepared, authority, prepared_visible)
    }

    fn adopt_smart_child_ready(
        &mut self,
        request_id: u64,
        root: SmartFolderTransitionRoot,
        mut target: super::top_level_grid_view::SmartFolderViewState,
        source: SmartChildSource,
        child: SmartPhysicalReady,
        auto_fullscreen: bool,
        effects: SmartPhysicalOpenEffects,

        restore_intent: crate::app::StartupListIntent,
        navigation: super::MainListNavigation,
        archive_commit: Option<super::SmartFolderArchiveCommit>,
    ) -> bool {
        let restore_intent = self.capture_refresh_search(match &child {
            SmartPhysicalReady::Folder(scan) => restore_intent.for_scanned_folder(
                auto_fullscreen
                    && navigation.display_policy().image_folders_enabled()
                    && self.scanned_folder_is_image_book(&source.load_path, scan),
            ),
            _ => restore_intent.for_book(),
        });
        if let SmartPhysicalReady::Error(reason) = &child {
            crate::logger::log(reason.log_line());
            self.show_feedback_warning(reason.message().to_owned());
            self.retire_smart_folder_payloads([Box::new(child) as RetiredSmartFolderPayload]);
            return false;
        }
        let definition_id = target.definition_id;
        let path = source.load_path.clone();
        if self.smart_folder_navigation_target_removed(definition_id, &source.logical_source)
            || (matches!(&root, SmartFolderTransitionRoot::Resident)
                && !self.smart_folder_navigation_target_current(&target, &source.logical_source))
        {
            self.retire_smart_folder_payloads([Box::new(child) as RetiredSmartFolderPayload]);
            self.show_feedback_warning(
                "スマートフォルダの並びが変わりました。もう一度操作してください".into(),
            );
            return false;
        }
        // No visible owner may be retired while an admission check can still reject this
        // request. A successful ScannedDir is proof of a Folder target; do not re-enter the
        // ordinary loader's path-type check or its side-effectful pre-scan half.
        if self.sidecar_restore_active()
            || !self.snapshot_scope_allows_open(
                &source.logical_source,
                &super::OpenRequestOwner::Navigation,
            )
        {
            self.retire_smart_folder_payloads([Box::new(child) as RetiredSmartFolderPayload]);
            if !self.sidecar_restore_active() {
                self.show_snapshot_out_of_scope_open_feedback();
            }
            return false;
        }
        let directory = matches!(&child, SmartPhysicalReady::Folder(_))
            .then_some(source.logical_source.as_path());
        if !self.prepare_smart_child_target(&root, &mut target, directory) {
            self.retire_smart_folder_payloads([Box::new(child) as RetiredSmartFolderPayload]);
            return false;
        }
        // Keep the existing single pin lookup at the visible-adoption boundary, but finish
        // ZIP row construction before retiring the prior owner. The installed side then has
        // no fallible or I/O-bearing materialization step.
        let child = match child {
            SmartPhysicalReady::Folder(scan) => {
                let started = Instant::now();
                SmartPhysicalReady::FolderPrepared(self.prepare_scanned_folder_listing(
                    path.clone(),
                    scan,
                    super::FolderListingMetrics {
                        seq: self.input_seq,
                        started,
                        scan_started: started,
                        pre_scanned: true,
                        path_display: if crate::perf::is_enabled() {
                            path.display().to_string()
                        } else {
                            String::new()
                        },
                    },
                    restore_intent.clone(),
                    super::top_level_grid_view::TopLevelGridSurface::SmartFolder(target.clone()),
                    auto_fullscreen,
                    navigation.display_policy(),
                ))
            }
            SmartPhysicalReady::Zip(enumeration) => {
                if enumeration.policy != self.settings.file_type_visibility {
                    self.retire_smart_folder_payloads([
                        Box::new(enumeration) as RetiredSmartFolderPayload
                    ]);
                    return false;
                }
                SmartPhysicalReady::ZipPrepared(self.prepare_zip_grid(
                    path.clone(),
                    enumeration,
                    Some(&source.logical_source),
                    restore_intent.clone(),
                ))
            }
            other => other,
        };
        let rows = match &child {
            SmartPhysicalReady::PdfPages { pages, .. } => Some(
                super::book_materialization::materialize_document_rows(&path, pages),
            ),
            SmartPhysicalReady::PdfWarm {
                page_count,
                mtime,
                file_size,
                ..
            } => Some(
                super::book_materialization::materialize_cached_document_rows(
                    &path,
                    *page_count,
                    *mtime,
                    *file_size,
                ),
            ),
            _ => None,
        };
        let items = match &child {
            SmartPhysicalReady::FolderPrepared(prepared) => prepared.items.as_slice(),
            SmartPhysicalReady::ZipPrepared(prepared) => prepared.items.as_slice(),
            _ => rows
                .as_ref()
                .map_or(&[][..], |(items, _, _)| items.as_slice()),
        };
        let prepared_visible =
            match self.prepare_visible_install(&path, items, Some(&source.logical_source)) {
                Ok(prepared) => prepared,
                Err(reason) => {
                    self.show_open_admission_refusal(reason);
                    self.retire_smart_folder_payloads([
                        Box::new(child) as RetiredSmartFolderPayload
                    ]);
                    return false;
                }
            };
        let mut destination = self.smart_navigation_destination(&navigation, target.clone());
        let prefix = match &child {
            SmartPhysicalReady::ZipPrepared(prepared) => Some(prepared.nav.current().join("/")),
            SmartPhysicalReady::PdfPages { .. } | SmartPhysicalReady::PdfWarm { .. } => {
                Some(String::new())
            }
            _ => None,
        };
        if prefix.is_some() {
            destination = self.reconcile_main_list_saved_destination(
                destination.location,
                destination.route,
                prefix.as_deref(),
            );
        }
        let viewer_adoption = navigation.viewer_adoption();
        let Some(mut adoption) = self.prepare_main_list_adoption(navigation, destination) else {
            self.retire_smart_folder_payloads([Box::new(child) as RetiredSmartFolderPayload]);
            return false;
        };
        if let SmartPhysicalReady::ZipPrepared(prepared) = &child {
            self.reconcile_zip_refresh_adoption(&mut adoption, prepared);
        }
        let boundary_plan = self.physical_main_list_boundary_plan(&prepared_visible);
        self.adopt_main_list_navigation(adoption, boundary_plan, |app, boundary| {
            // The old root's captured cell state must include the same save as an Esc exit.
            app.end_page_edit_tools_for_viewer_item_change("smart_child_projection");
            app.adopt_smart_child_session(request_id, root, target, &source);
            let hydration = app.install_adopted_smart_child_ready(
                request_id,
                definition_id,
                source,
                child,
                auto_fullscreen,
                effects,
                restore_intent,
                rows,
                prepared_visible.with_install_boundary(boundary),
                boundary,
                viewer_adoption,
            );
            if let Some(commit) = archive_commit {
                app.commit_smart_folder_archive_source(commit);
            }
            hydration
        })
    }

    fn install_adopted_smart_child_ready(
        &mut self,
        request_id: u64,
        definition_id: uuid::Uuid,
        source: SmartChildSource,
        child: SmartPhysicalReady,
        auto_fullscreen: bool,
        effects: SmartPhysicalOpenEffects,
        restore_intent: super::StartupListIntent,
        rows: Option<(Vec<GridItem>, Vec<Option<(i64, i64)>>, HashSet<String>)>,
        prepared_visible: super::PreparedVisibleInstall,
        install_boundary: super::MainListInstallBoundary,
        viewer_adoption: super::ViewerOpenAdoption,
    ) -> super::MainListHydration {
        let path = source.load_path.clone();
        // The old visible PDF/ZIP receivers still belong to the prior view until this exact
        // adoption. Retire them now even when their path equals the new request's load alias;
        // path equality is not an ownership stamp. This also clears the old fullscreen defer
        // before the new request publishes its own reservation below.
        self.pdf_enumerate_pending = None;
        self.zip_enumerate_pending = None;
        self.fs_nav_after_pdf_enumerate = None;
        self.pdf_placeholder_count = None;
        self.note_reading_history_container_open_path(&source.logical_source);
        if effects.suppress_rating_filter
            && self.rating_filter_suppressed_at.is_none()
            && self.rating_filter_active()
        {
            self.rating_filter_suppressed_at = Some((
                source.logical_source.to_path_buf(),
                self.settings.rating_filter,
            ));
            self.show_feedback_toast("★フィルタ一時解除中 (親へ戻ると復元)".into());
        }
        if let Some(anchor) = effects.select_after_load {
            self.select_after_load = Some(anchor.into());
        }
        // Smart PDF pages and warm placeholders both become visible at this boundary.
        // Use the same one-time cleanup as ordinary PDF adoption before installing
        // their rows; the later enumerate result only verifies the adopted view.
        if let SmartPhysicalReady::PdfPages { password, .. }
        | SmartPhysicalReady::PdfWarm { password, .. } = &child
        {
            self.prepare_pdf_visible_adoption(
                &source.logical_source,
                password.as_ref().map(|password| password.value.clone()),
                install_boundary,
            );
        }
        if auto_fullscreen {
            if matches!(&child, SmartPhysicalReady::FolderPrepared(_)) {
                self.pending_auto_fs_open = true;
            } else if !matches!(&child, SmartPhysicalReady::Error(_)) {
                self.fs_nav_after_pdf_enumerate = Some(super::DeferredFsReopen {
                    viewer_adoption,
                    history_trigger: super::HistoryTrigger::UserChosen,
                    resume_slideshow: false,
                    target: super::DeferredFsTarget::First(
                        crate::app::ArchiveBookEntry::Activation,
                    ),
                    position: (self.settings.book_open_resume.resumes()).into(),
                    from_explicit_open: true,
                    preserve_after_password_prompt: true,
                });
            }
        }
        let authority = super::VisibleInstallAuthority::SmartPhysical {
            definition_id,
            logical_source: &source.logical_source,
            load_path: &source.load_path,
        };
        let mut hydration = match child {
            SmartPhysicalReady::FolderPrepared(prepared) => self
                .install_smart_prepared_scanned_folder(path, prepared, authority, prepared_visible),
            SmartPhysicalReady::PdfPages {
                pages,
                direction,
                password,
            } => {
                let page_count = pages.len() as u32;
                let (items, image_metas, existing_keys) = rows.expect("prepared PDF page rows");
                let hydration = self.install_loading_items_inner(
                    path.clone(),
                    items,
                    image_metas,
                    existing_keys,
                    Vec::new(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    authority,
                    prepared_visible,
                    None,
                    crate::app::MainListFilterPolicy::Clear,
                );
                if self.settings.follow_document_reading_direction {
                    let defaults = super::SpreadRestoreDefaults::for_book(&self.settings);
                    if let Err(error) = self.apply_spread_for_key_with_document_direction(
                        &path, None, defaults, direction,
                    ) {
                        crate::logger::log(format!(
                            "spread: failed to apply document direction: {error}"
                        ));
                    }
                }
                // The accepted rows are already final. Reuse the ordinary verification tail
                // for password persistence, page-count cache, and deferred fullscreen without
                // rebuilding the grid or enumerating the PDF again.
                self.pdf_placeholder_count = Some(page_count);
                let handle = crate::pdf_loader::completed_enumerate_handle(&path, Ok(pages));
                let owner = super::OpenRequestOwner::MainGridArchive(
                    super::MainGridArchiveTransitionIntent {
                        source_path: path.clone(),
                        reading_history_return_from: None,
                        suppress_rating_filter: false,
                        suppress_facet_filter: false,
                        smart_folder_owner: super::SmartGridArchiveOwner::Transition(request_id),
                        collection_grid_owner: None,
                        rating_grid_owner: None,
                    },
                );
                self.pdf_enumerate_pending = Some(Box::new((
                    path,
                    password,
                    handle,
                    Box::new(owner),
                    None,
                    super::PdfOpenPhase::CommittedVerification {
                        placeholder_count: page_count,
                    },
                    source.logical_source.clone(),
                )));
                hydration
            }
            SmartPhysicalReady::PdfWarm {
                page_count,
                mtime: _,
                file_size: _,
                password,
                handle,
            } => {
                let (items, image_metas, existing_keys) =
                    rows.expect("prepared PDF placeholder rows");
                let hydration = self.install_loading_items_inner(
                    path.clone(),
                    items,
                    image_metas,
                    existing_keys,
                    Vec::new(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                    authority,
                    prepared_visible,
                    None,
                    crate::app::MainListFilterPolicy::Clear,
                );
                self.pdf_placeholder_count = Some(page_count);
                let owner = super::OpenRequestOwner::MainGridArchive(
                    super::MainGridArchiveTransitionIntent {
                        source_path: path.clone(),
                        reading_history_return_from: None,
                        suppress_rating_filter: false,
                        suppress_facet_filter: false,
                        smart_folder_owner: super::SmartGridArchiveOwner::Transition(request_id),
                        collection_grid_owner: None,
                        rating_grid_owner: None,
                    },
                );
                self.pdf_enumerate_pending = Some(Box::new((
                    path,
                    password,
                    handle,
                    Box::new(owner),
                    None,
                    super::PdfOpenPhase::CommittedVerification {
                        placeholder_count: page_count,
                    },
                    source.logical_source.clone(),
                )));
                hydration
            }
            SmartPhysicalReady::ZipPrepared(prepared) => self.install_prepared_zip_grid(
                path,
                self.input_seq,
                prepared,
                authority,
                super::ZipEnumerationPresentation::Existing(
                    super::StartupListIntent::InternalInstall,
                ),
                prepared_visible,
            ),
            SmartPhysicalReady::Folder(_)
            | SmartPhysicalReady::Zip(_)
            | SmartPhysicalReady::Error(_) => {
                unreachable!("child rows were prepared and failures retired before adoption")
            }
        };
        if let Some((continuation, _)) = hydration.as_mut() {
            continuation.restore_intent = restore_intent;
        }
        hydration
    }

    fn spawn_smart_transition_count(
        &self,
        transition: &SmartFolderTransition,
        snapshot: SmartFolderSnapshot,
        refresh: bool,
        tombstones_at_start: HashSet<String>,
    ) -> Result<SmartFolderPreparePending, String> {
        let current_tombstones = self
            .smart_folder_removed_paths
            .get(&snapshot.definition.id)
            .cloned()
            .unwrap_or_default();
        let removed_paths =
            smart_folder_tombstones_after_scan_start(&current_tombstones, &tombstones_at_start);
        spawn_smart_folder_result_count(
            snapshot,
            matches!(
                without_lazy_metric_request(
                    crate::rating_sort::ListingOrderRequest::from_settings(&self.settings)
                ),
                crate::rating_sort::ListingOrderRequest::Rating(_)
            ),
            transition.request_id,
            self.smart_folder_metadata_revision,
            self.rating_session_write_generation,
            refresh,
            tombstones_at_start,
            removed_paths,
            self.rating_db.is_some(),
            self.tags_db.is_some(),
            self.local_adjust_db.is_some(),
            self.archive_cache_db.clone(),
        )
    }

    fn spawn_smart_transition_rescan(
        &self,
        transition: &SmartFolderTransition,
        definition: crate::settings::SmartFolderDefinition,
        refresh: bool,
    ) -> Result<SmartFolderPending, String> {
        let io_sem = self
            .indexer_init
            .as_ref()
            .map(|manager| manager.io_sem())
            .unwrap_or_else(|| {
                Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(
                    self.settings.indexer_speed_profile.io_permits().max(1),
                ))
            });
        let tombstones = self
            .smart_folder_removed_paths
            .get(&definition.id)
            .cloned()
            .unwrap_or_default();
        spawn_smart_folder_scan(
            definition,
            transition.request_id,
            refresh,
            tombstones,
            SmartFolderScanOptions::from(&*self.settings),
            io_sem,
        )
    }

    fn spawn_smart_transition_prepare(
        &self,
        transition: &SmartFolderTransition,
        snapshot: SmartFolderSnapshot,
        refresh: bool,
        tombstones_at_start: HashSet<String>,
        membership: Option<EvaluatedSmartFolderMembership>,
    ) -> Result<SmartFolderPreparePending, String> {
        let current_tombstones = self
            .smart_folder_removed_paths
            .get(&snapshot.definition.id)
            .cloned()
            .unwrap_or_default();
        let removed_paths =
            smart_folder_tombstones_after_scan_start(&current_tombstones, &tombstones_at_start);
        let presentation = SmartFolderPresentation::for_location(
            self,
            &smart_folder_synthetic_path(snapshot.definition.id),
            snapshot.definition.grouping,
        );
        spawn_smart_folder_prepare(
            snapshot,
            presentation.order_request,
            self.rating_session_write_generation,
            presentation.display,
            transition.request_id,
            self.smart_folder_metadata_revision,
            refresh,
            true,
            tombstones_at_start,
            removed_paths,
            self.rating_db.is_some(),
            self.tags_db.is_some(),
            self.local_adjust_db.is_some(),
            membership,
            None,
            SmartFolderPrepareResources {
                catalog_work: crate::catalog::CatalogWork::default(),
                membership_only: false,
                prepare_catalog: true,
                rating_write_overlay: self
                    .rating_session_writes
                    .iter()
                    .map(|(key, write)| (key.clone(), write.stars))
                    .collect(),
                load_adjustments: self.adjustment_db.is_some(),
                load_export_crops: self.export_crop_db.is_some(),
                load_view_trims: self.view_trim_db.is_some(),
                load_masks: self.mask_db.is_some(),
                load_conceals: self.conceal_db.is_some(),
                load_comics: self.comic_db.is_some(),
                load_video_pins: self.video_pin_db.is_some(),
                folder_thumb_sort: self.settings.folder_thumb_sort,
                folder_thumb_depth: self.settings.folder_thumb_depth,
                folder_thumb_layout: presentation.folder_thumb_layout,
                cover_auto_crop_scope: presentation.cover_auto_crop_scope.clone(),
                folder_pin_db: self.folder_thumb_pin_db.clone(),
                archive_cache_db: self.archive_cache_db.clone(),
                reused_catalog_db: None,
                reused_catalog_entries: None,
            },
        )
    }

    fn begin_smart_child_preflight_with_source_kind(
        &mut self,
        source: &SmartChildSource,
        kind: SmartChildKind,
        source_kind: Option<super::OpenPathKind>,
    ) -> Result<SmartPhysicalPreflight, String> {
        let kind = if source_kind == Some(super::OpenPathKind::Directory) {
            if source.logical_source.as_path() != source.load_path {
                return Err("PDF の読み込み先がフォルダに変わりました".into());
            }
            SmartChildKind::Folder
        } else {
            kind
        };
        let path = source.load_path.clone();
        match kind {
            SmartChildKind::Folder => {
                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = Arc::clone(&cancel);
                let worker_path = path.clone();
                let include_convertible =
                    !self.settings.archive_file_handling_ignores_convertible();
                let include_epub = !self.settings.epub_file_handling_ignores_epub();
                let show_hidden = self.settings.show_hidden_files;
                let books_root = self.settings.book_root.clone();
                let user_visibility = self.settings.file_type_visibility.clone();
                let (tx, rx) = mpsc::channel();
                std::thread::Builder::new()
                    .name("smart-folder-child-scan".into())
                    .spawn(move || {
                        let filename_policy = super::folder_scan::FolderFilenamePolicy::with_root(
                            &worker_path,
                            &books_root.unwrap_or_else(crate::books::default_books_root),
                        );
                        // Compiled entry eligibility follows visible pages. Ordinary entry
                        // inventory keeps the released order of visibility projection.
                        let visibility = if filename_policy.is_compiled() {
                            user_visibility
                        } else {
                            Default::default()
                        };
                        let result = super::folder_scan::scan_directory_with_filename_policy_cancel(
                            &worker_path,
                            include_convertible,
                            include_epub,
                            show_hidden,
                            &visibility,
                            filename_policy,
                            Some(&worker_cancel),
                        );
                        if !worker_cancel.load(Ordering::Relaxed) {
                            let _ = tx.send(result);
                        }
                    })
                    .map_err(|error| {
                        format!("フォルダの読み取りを開始できませんでした: {error}")
                    })?;
                Ok(SmartPhysicalPreflight::Folder { path, cancel, rx })
            }
            SmartChildKind::Pdf => {
                if self.settings.epub_file_handling_ignores_epub()
                    && path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
                {
                    return Err("設定により EPUB を無視しています".into());
                }
                let saved_password = self.pdf_passwords.get(&path);
                let password = self.pdf_open_password_attempt(&path, None);
                let is_epub = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"));
                let proof = match source_kind {
                    Some(super::OpenPathKind::PdfFile(proof)) => Some(proof),
                    _ if !is_epub => match self.prepare_pdf_open_source_kind(&path, source_kind) {
                        Some(super::OpenPathKind::Directory) => {
                            return self.begin_smart_child_preflight_with_source_kind(
                                source,
                                kind,
                                Some(super::OpenPathKind::Directory),
                            );
                        }
                        Some(super::OpenPathKind::PdfFile(proof)) => Some(proof),
                        unknown => {
                            let file_proof = match unknown {
                                Some(super::OpenPathKind::UnclassifiedPdf(proof)) => proof,
                                _ => super::PdfFileOpenProof {
                                    warm: None,
                                    want_direction: false,
                                },
                            };
                            let cancel = Arc::new(AtomicBool::new(false));
                            let worker_cancel = Arc::clone(&cancel);
                            let worker_path = path.clone();
                            let (tx, rx) = mpsc::channel();
                            std::thread::Builder::new()
                                .name("smart-pdf-source-kind".into())
                                .spawn(move || {
                                    let result = std::fs::metadata(&worker_path).map(|metadata| {
                                        if metadata.is_dir() {
                                            super::OpenPathKind::Directory
                                        } else if metadata.is_file() {
                                            super::OpenPathKind::File
                                        } else {
                                            super::OpenPathKind::Other
                                        }
                                    });
                                    if !worker_cancel.load(Ordering::Relaxed) {
                                        let _ = tx.send(result);
                                    }
                                })
                                .map_err(|error| error.to_string())?;
                            return Ok(SmartPhysicalPreflight::PdfSource {
                                path,
                                cancel,
                                rx,
                                file_proof,
                            });
                        }
                    },
                    _ => None,
                };
                let (want_direction, warm) = if let Some(proof) = proof {
                    (proof.want_direction, proof.warm)
                } else {
                    let (want_direction, allow_placeholder) = super::pdf_open_direction_policy(
                        &path,
                        self.settings.follow_document_reading_direction,
                        || {
                            self.spread_db.as_ref().is_ok_and(|db| {
                                !db.get_state_with_fallback(&path, None)
                                    .needs_document_direction(true)
                            })
                        },
                    );
                    (
                        want_direction,
                        if allow_placeholder {
                            self.peek_pdf_meta_cache(&path, saved_password.is_some())
                        } else {
                            None
                        },
                    )
                };
                let handle = crate::pdf_loader::enumerate_pages_async_with_options(
                    &path,
                    password.as_deref(),
                    crate::pdf_loader::EnumerateOptions {
                        want_direction: want_direction && !is_epub,
                    },
                );
                Ok(SmartPhysicalPreflight::Pdf {
                    path,
                    password,
                    handle,
                    warm,
                })
            }
            SmartChildKind::Zip => {
                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = Arc::clone(&cancel);
                let worker_path = path.clone();
                let visibility = self.settings.file_type_visibility.clone();
                let input_seq = self.input_seq;
                let (tx, rx) = mpsc::channel();
                std::thread::Builder::new()
                    .name("smart-folder-zip-enumerate".into())
                    .spawn(move || {
                        if worker_cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let result = if crate::rar_loader::is_rar_path(&worker_path) {
                            crate::rar_loader::enumerate_image_entries_detailed_traced(
                                &worker_path,
                                input_seq,
                            )
                        } else {
                            crate::zip_loader::enumerate_image_entries_detailed(&worker_path)
                        }
                        .map(|raw| {
                            crate::zip_loader::PreparedZipEnumeration::prepare(
                                worker_path.clone(),
                                raw,
                                visibility,
                            )
                        })
                        .map_err(|error| error.to_string());
                        if let Ok(enumeration) = &result {
                            // Existing ZIP-key maintenance belongs to the worker and must finish
                            // before a visible result reads the migrated page metadata.
                            crate::zip_key_migration::migrate_if_needed(
                                &worker_path,
                                &enumeration.legacy_renames,
                            );
                        }
                        if !worker_cancel.load(Ordering::Relaxed) {
                            let _ = tx.send(result);
                        }
                    })
                    .map_err(|error| format!("ZIP の読み取りを開始できませんでした: {error}"))?;
                Ok(SmartPhysicalPreflight::Zip { path, cancel, rx })
            }
            SmartChildKind::ConvertibleArchive => Ok(SmartPhysicalPreflight::ArchiveConvert),
        }
    }

    fn smart_transition_root_is_current(&self, root: &SmartFolderTransitionRoot) -> bool {
        match root {
            SmartFolderTransitionRoot::Offscreen(prepared) => {
                let Some(definition) = self
                    .settings
                    .smart_folders
                    .iter()
                    .find(|definition| definition.id == prepared.snapshot.definition.id)
                else {
                    return false;
                };
                let removed_since_scan = self
                    .smart_folder_removed_paths
                    .get(&definition.id)
                    .map(|removed| {
                        smart_folder_tombstones_after_scan_start(
                            removed,
                            &prepared.authoritative_ignored_tombstones,
                        )
                    })
                    .unwrap_or_default();
                prepared.snapshot.file_type_visibility == self.settings.file_type_visibility
                    && smart_folder_scan_rules_match(&prepared.snapshot.definition, definition)
                    && prepared.presentation
                        == SmartFolderPresentation::for_location(
                            self,
                            &smart_folder_synthetic_path(definition.id),
                            definition.grouping,
                        )
                    && prepared.metadata_revision == self.smart_folder_metadata_revision
                    && removed_since_scan.is_subset(&prepared.applied_tombstones)
            }
            SmartFolderTransitionRoot::Resident => {
                let Some(session) = self.top_level_grid_view.smart_folder_session() else {
                    return false;
                };
                let Some(definition) = self
                    .settings
                    .smart_folders
                    .iter()
                    .find(|definition| definition.id == session.definition_id)
                else {
                    return false;
                };
                // Presentation edits are deferred while this physical open is in flight. The
                // old root remains a valid source for the chosen child; its frozen stamp is
                // compared on return. Rule/source changes invalidate that source instead.
                session.root_snapshot().is_some_and(|snapshot| {
                    snapshot.file_type_visibility == self.settings.file_type_visibility
                        && smart_folder_scan_rules_match(&snapshot.definition, definition)
                })
            }
        }
    }

    fn poll_smart_folder_transition_root(&mut self, ctx: &egui::Context) {
        let Some(mut transition) = self.smart_folder_transition.take() else {
            return;
        };
        if !self.main_list_navigation_is_current(&transition.navigation) {
            // An independent navigation won. Drop cancels only this request's workers and retires
            // its unshown payload; it does not touch the still-visible source.
            if matches!(
                &transition.phase,
                SmartFolderTransitionPhase::ChildPreflight {
                    child: SmartPhysicalPreflight::PdfPassword { .. },
                    ..
                }
            ) {
                self.clear_smart_pdf_dialog_if_unclaimed();
            }
            self.release_staged_smart_nav_lock(transition.request_id, &transition.intent);
            return;
        }
        let mut adopted_folder_nav = false;
        let mut launch_archive_conversion = false;
        if self.sidecar_restore_active() {
            self.smart_folder_transition = Some(transition);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(50));
        let phase = std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired);
        let was_password_prompt = matches!(
            &phase,
            SmartFolderTransitionPhase::ChildPreflight {
                child: SmartPhysicalPreflight::PdfPassword { .. },
                ..
            }
        );
        let next = match phase {
            SmartFolderTransitionPhase::RootScan(pending) => match pending.rx.try_recv() {
                Ok(SmartFolderScanEvent::Progress(progress)) => {
                    transition.progress = progress;
                    Some(SmartFolderTransitionPhase::RootScan(pending))
                }
                Ok(SmartFolderScanEvent::Done(mut result)) => {
                    let current = self.settings.smart_folders.iter().find(|definition| {
                        definition.id == pending.definition_id
                            && smart_folder_scan_rules_match(
                                definition,
                                &result.snapshot.definition,
                            )
                    });
                    if pending.generation != transition.request_id || current.is_none() {
                        self.retire_smart_folder_payloads([
                            Box::new(result) as RetiredSmartFolderPayload
                        ]);
                        None
                    } else {
                        adopt_smart_folder_presentation(
                            &mut result.snapshot.definition,
                            current.expect("checked above"),
                        );
                        if result.snapshot.diag.source_failures
                            == active_rules(&result.snapshot.definition).len()
                        {
                            self.show_feedback_warning(
                                "スマートフォルダの検索元を1件も読み込めませんでした".into(),
                            );
                            self.retire_smart_folder_payloads([
                                Box::new(result) as RetiredSmartFolderPayload
                            ]);
                            None
                        } else if result.snapshot.entries.len() >= SMART_FOLDER_CONFIRM_THRESHOLD
                            && smart_folder_definition_needs_result_count(
                                &result.snapshot.definition,
                            )
                        {
                            match self.spawn_smart_transition_count(
                                &transition,
                                result.snapshot,
                                pending.refresh,
                                pending.tombstones_at_start.clone(),
                            ) {
                                Ok(count) => Some(SmartFolderTransitionPhase::RootCount(count)),
                                Err(message) => {
                                    self.show_feedback_warning(message);
                                    None
                                }
                            }
                        } else if result.snapshot.entries.len() >= SMART_FOLDER_CONFIRM_THRESHOLD {
                            let result_count = result.snapshot.entries.len();
                            Some(SmartFolderTransitionPhase::RootConfirm(
                                SmartFolderConfirmPending {
                                    snapshot: result.snapshot,
                                    result_count,
                                    membership: None,
                                    membership_revision: None,
                                    generation: transition.request_id,
                                    refresh: pending.refresh,
                                    tombstones_at_start: pending.tombstones_at_start.clone(),
                                },
                            ))
                        } else {
                            match self.spawn_smart_transition_prepare(
                                &transition,
                                result.snapshot,
                                pending.refresh,
                                pending.tombstones_at_start.clone(),
                                None,
                            ) {
                                Ok(prepare) => {
                                    Some(SmartFolderTransitionPhase::RootPrepare(prepare))
                                }
                                Err(message) => {
                                    self.show_feedback_warning(message);
                                    None
                                }
                            }
                        }
                    }
                }
                Ok(SmartFolderScanEvent::Cancelled) => None,
                Err(mpsc::TryRecvError::Empty) => {
                    Some(SmartFolderTransitionPhase::RootScan(pending))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.show_feedback_warning("スマートフォルダ走査が中断されました".into());
                    None
                }
            },
            SmartFolderTransitionPhase::RootCount(pending) => match pending.rx.try_recv() {
                Ok(SmartFolderPrepareEvent::Progress(progress)) => {
                    transition.progress = progress;
                    Some(SmartFolderTransitionPhase::RootCount(pending))
                }
                Ok(SmartFolderPrepareEvent::Counted(mut counted)) => {
                    let current = self.settings.smart_folders.iter().find(|definition| {
                        definition.id == pending.definition_id
                            && smart_folder_scan_rules_match(
                                definition,
                                &counted.snapshot.definition,
                            )
                    });
                    if pending.generation != transition.request_id || current.is_none() {
                        self.retire_smart_folder_payloads([counted as RetiredSmartFolderPayload]);
                        None
                    } else {
                        adopt_smart_folder_presentation(
                            &mut counted.snapshot.definition,
                            current.expect("checked above"),
                        );
                        if counted.metadata_revision != self.smart_folder_metadata_revision {
                            match self.spawn_smart_transition_count(
                                &transition,
                                counted.snapshot,
                                counted.refresh,
                                counted.tombstones_at_start.clone(),
                            ) {
                                Ok(count) => Some(SmartFolderTransitionPhase::RootCount(count)),
                                Err(message) => {
                                    self.show_feedback_warning(message);
                                    None
                                }
                            }
                        } else if counted.result_count >= SMART_FOLDER_CONFIRM_THRESHOLD {
                            Some(SmartFolderTransitionPhase::RootConfirm(
                                SmartFolderConfirmPending {
                                    snapshot: counted.snapshot,
                                    result_count: counted.result_count,
                                    membership: Some(counted.membership),
                                    membership_revision: Some(counted.metadata_revision),
                                    generation: transition.request_id,
                                    refresh: counted.refresh,
                                    tombstones_at_start: counted.tombstones_at_start.clone(),
                                },
                            ))
                        } else {
                            match self.spawn_smart_transition_prepare(
                                &transition,
                                counted.snapshot,
                                counted.refresh,
                                counted.tombstones_at_start.clone(),
                                Some(counted.membership),
                            ) {
                                Ok(prepare) => {
                                    Some(SmartFolderTransitionPhase::RootPrepare(prepare))
                                }
                                Err(message) => {
                                    self.show_feedback_warning(message);
                                    None
                                }
                            }
                        }
                    }
                }
                Ok(SmartFolderPrepareEvent::Error(message)) => {
                    self.show_feedback_warning(message);
                    None
                }
                Ok(SmartFolderPrepareEvent::Cancelled) => None,
                Ok(SmartFolderPrepareEvent::Done(prepared)) => {
                    self.retire_smart_folder_payloads([prepared as RetiredSmartFolderPayload]);
                    None
                }
                Err(mpsc::TryRecvError::Empty) => {
                    Some(SmartFolderTransitionPhase::RootCount(pending))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.show_feedback_warning("スマートフォルダの件数確認が中断されました".into());
                    None
                }
            },
            SmartFolderTransitionPhase::RootPrepare(pending) => match pending.rx.try_recv() {
                Ok(SmartFolderPrepareEvent::Progress(progress)) => {
                    transition.progress = progress;
                    Some(SmartFolderTransitionPhase::RootPrepare(pending))
                }
                Ok(SmartFolderPrepareEvent::Done(prepared)) => {
                    if pending.generation != transition.request_id {
                        self.retire_smart_folder_payloads([prepared as RetiredSmartFolderPayload]);
                        None
                    } else {
                        Some(SmartFolderTransitionPhase::RootReady(prepared))
                    }
                }
                Ok(SmartFolderPrepareEvent::Error(message)) => {
                    self.show_feedback_warning(message);
                    None
                }
                Ok(SmartFolderPrepareEvent::Cancelled) => None,
                Ok(SmartFolderPrepareEvent::Counted(counted)) => {
                    self.retire_smart_folder_payloads([counted as RetiredSmartFolderPayload]);
                    None
                }
                Err(mpsc::TryRecvError::Empty) => {
                    Some(SmartFolderTransitionPhase::RootPrepare(pending))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.show_feedback_warning("スマートフォルダの表示準備が中断されました".into());
                    None
                }
            },
            SmartFolderTransitionPhase::RootReady(prepared) => {
                let current_definition = self
                    .settings
                    .smart_folders
                    .iter()
                    .find(|definition| definition.id == prepared.snapshot.definition.id)
                    .cloned();
                if let Some(current_definition) = current_definition {
                    if prepared.snapshot.file_type_visibility != self.settings.file_type_visibility
                        || !smart_folder_scan_rules_match(
                            &prepared.snapshot.definition,
                            &current_definition,
                        )
                    {
                        // A changed rule or source invalidates the scanned facts. The same
                        // navigation authority starts a fresh scan; the old display is untouched.
                        match self.spawn_smart_transition_rescan(
                            &transition,
                            current_definition,
                            prepared.refresh,
                        ) {
                            Ok(pending) => Some(SmartFolderTransitionPhase::RootScan(pending)),
                            Err(message) => {
                                self.show_feedback_warning(message);
                                None
                            }
                        }
                    } else {
                        // This current request is about to replace the visible root. A child
                        // target is still only entering preflight and must retain its draft.
                        if matches!(transition.target, SmartFolderTransitionTarget::Root(_)) {
                            self.end_page_edit_tools_for_viewer_item_change(
                                "smart_root_projection",
                            );
                        }
                        let latest_presentation = SmartFolderPresentation::for_location(
                            self,
                            &smart_folder_synthetic_path(current_definition.id),
                            current_definition.grouping,
                        );
                        let removed_since_scan = self
                            .smart_folder_removed_paths
                            .get(&current_definition.id)
                            .map(|removed| {
                                smart_folder_tombstones_after_scan_start(
                                    removed,
                                    &prepared.authoritative_ignored_tombstones,
                                )
                            })
                            .unwrap_or_default();
                        let tombstones_stale =
                            !removed_since_scan.is_subset(&prepared.applied_tombstones);
                        if prepared.metadata_revision != self.smart_folder_metadata_revision
                            || prepared.presentation != latest_presentation
                            || tombstones_stale
                        {
                            let PreparedSmartFolder {
                                mut snapshot,
                                items,
                                image_metas,
                                video_items,
                                metadata,
                                resort_metadata,
                                refresh,
                                authoritative_ignored_tombstones,
                                applied_tombstones,
                                ..
                            } = *prepared;
                            self.retire_prepared_smart_folder_install_payload(
                                items,
                                image_metas,
                                video_items,
                                metadata,
                                resort_metadata,
                                applied_tombstones,
                            );
                            adopt_smart_folder_presentation(
                                &mut snapshot.definition,
                                &current_definition,
                            );
                            match self.spawn_smart_transition_prepare(
                                &transition,
                                snapshot,
                                refresh,
                                authoritative_ignored_tombstones,
                                None,
                            ) {
                                Ok(pending) => {
                                    Some(SmartFolderTransitionPhase::RootPrepare(pending))
                                }
                                Err(message) => {
                                    self.show_feedback_warning(message);
                                    None
                                }
                            }
                        } else {
                            match &mut transition.target {
                                SmartFolderTransitionTarget::Root(_) => {
                                    let history_ready = self
                                        .main_list_navigation_is_current(&transition.navigation);
                                    if history_ready {
                                        let record_history = matches!(
                                            transition.intent,
                                            SmartTransitionIntent::Direct { .. }
                                        );
                                        if self.adopt_smart_transition_root(
                                            transition.request_id,
                                            *prepared,
                                            record_history,
                                            match &transition.intent {
                                                SmartTransitionIntent::Return { anchor } => {
                                                    anchor.clone()
                                                }
                                                _ => None,
                                            },
                                            match &transition.intent {
                                                SmartTransitionIntent::Direct { origin } => {
                                                    origin.as_deref().cloned()
                                                }
                                                _ => self
                                                    .top_level_grid_view
                                                    .return_origin()
                                                    .cloned(),
                                            },
                                            transition.navigation.clone(),
                                        ) {
                                            self.reapply_local_search_after_smart_folder_prepare(
                                                ctx,
                                            );
                                        }
                                    }
                                    None
                                }
                                SmartFolderTransitionTarget::Child {
                                    state,
                                    source,
                                    kind,
                                    ..
                                } => {
                                    // Proof belongs to the prepared row's actual load path,
                                    // not to a different logical EPUB/cache alias.
                                    let source_kind = prepared.items.iter().find_map(|item| {
                                        let path = item.container_path()?;
                                        if !crate::folder_tree::path_eq(path, &source.load_path) {
                                            return None;
                                        }
                                        Some(if matches!(item, GridItem::Folder(_)) {
                                            super::OpenPathKind::Directory
                                        } else {
                                            super::OpenPathKind::File
                                        })
                                    });
                                    let source_kind = self.prefer_scanned_directory_kind(
                                        &source.load_path,
                                        source_kind,
                                    );
                                    match self.begin_smart_child_preflight_with_source_kind(
                                        source,
                                        *kind,
                                        source_kind,
                                    ) {
                                        Ok(child) => {
                                            if matches!(
                                                &child,
                                                SmartPhysicalPreflight::Folder { .. }
                                            ) {
                                                *kind = SmartChildKind::Folder;
                                                reconcile_smart_directory_position(
                                                    state,
                                                    &source.logical_source,
                                                );
                                            }
                                            launch_archive_conversion =
                                                *kind == SmartChildKind::ConvertibleArchive;
                                            Some(SmartFolderTransitionPhase::ChildPreflight {
                                                root: SmartFolderTransitionRoot::Offscreen(
                                                    prepared,
                                                ),
                                                child,
                                            })
                                        }
                                        Err(message) => {
                                            self.show_feedback_warning(message);
                                            None
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    self.show_feedback_warning("スマートフォルダが見つかりません".into());
                    None
                }
            }
            SmartFolderTransitionPhase::ChildPreflight { root, child } => match child.poll() {
                SmartPhysicalPoll::SourceKind(source_kind) => {
                    if let SmartFolderTransitionTarget::Child {
                        state,
                        source,
                        kind,
                        ..
                    } = &mut transition.target
                    {
                        if source_kind == super::OpenPathKind::Directory {
                            *kind = SmartChildKind::Folder;
                            reconcile_smart_directory_position(state, &source.logical_source);
                        }
                        if source_kind == super::OpenPathKind::Other {
                            None
                        } else {
                            match self.begin_smart_child_preflight_with_source_kind(
                                source,
                                *kind,
                                Some(source_kind),
                            ) {
                                Ok(child) => {
                                    Some(SmartFolderTransitionPhase::ChildPreflight { root, child })
                                }
                                Err(message) => {
                                    self.show_feedback_warning(message);
                                    None
                                }
                            }
                        }
                    } else {
                        None
                    }
                }
                SmartPhysicalPoll::Waiting(child) => {
                    Some(SmartFolderTransitionPhase::ChildPreflight { root, child })
                }
                SmartPhysicalPoll::Ready(child) => {
                    if matches!(&child, SmartPhysicalReady::Folder(_))
                        && let SmartFolderTransitionTarget::Child {
                            state,
                            source,
                            kind,
                            ..
                        } = &mut transition.target
                    {
                        *kind = SmartChildKind::Folder;
                        reconcile_smart_directory_position(state, &source.logical_source);
                    }
                    Some(SmartFolderTransitionPhase::ChildReady { root, child })
                }
                SmartPhysicalPoll::PasswordRequired { .. }
                    if self.archive_modal_refuses_new_child(true) =>
                {
                    None
                }
                SmartPhysicalPoll::PasswordRequired { path, origin } => {
                    let invalid_password =
                        origin.is_some_and(super::PdfPasswordOrigin::reports_invalid);
                    if !self.pdf_password_request_pending_in_any_context() {
                        self.pdf_password_input.clear();
                        self.pdf_password_error =
                            invalid_password.then(|| "パスワードが正しくありません".to_owned());
                        self.pdf_password_save = false;
                    }
                    self.foreground_main_context_dialog(super::MainContextDialog::Document, ctx);
                    Some(SmartFolderTransitionPhase::ChildPreflight {
                        root,
                        child: SmartPhysicalPreflight::PdfPassword {
                            path,
                            invalid_password,
                        },
                    })
                }
                SmartPhysicalPoll::OpenFailure { .. }
                    if self.archive_modal_refuses_new_child(true) =>
                {
                    None
                }
                SmartPhysicalPoll::OpenFailure { path, failure } => {
                    let owner = super::OpenRequestOwner::MainGridArchive(
                        super::MainGridArchiveTransitionIntent {
                            source_path: path.clone(),
                            reading_history_return_from: None,
                            suppress_rating_filter: false,
                            suppress_facet_filter: false,
                            smart_folder_owner: super::SmartGridArchiveOwner::Transition(
                                transition.request_id,
                            ),
                            collection_grid_owner: None,
                            rating_grid_owner: None,
                        },
                    );
                    if self.route_pdf_open_failure(
                        owner,
                        &path,
                        failure,
                        transition.restore_intent.clone(),
                    ) == super::PdfOpenFailureRoute::ConversionDialogOpened
                    {
                        Some(SmartFolderTransitionPhase::ChildPreflight {
                            root,
                            child: SmartPhysicalPreflight::EpubConvert,
                        })
                    } else {
                        None
                    }
                }
                SmartPhysicalPoll::Cancelled => None,
                SmartPhysicalPoll::Failed(message) => {
                    self.show_feedback_warning(message);
                    None
                }
            },
            SmartFolderTransitionPhase::ChildReady { root, child } => {
                if !self.smart_transition_root_is_current(&root) {
                    match root {
                        SmartFolderTransitionRoot::Offscreen(prepared) => {
                            self.retire_smart_folder_payloads([
                                Box::new(child) as RetiredSmartFolderPayload
                            ]);
                            Some(SmartFolderTransitionPhase::RootReady(prepared))
                        }
                        SmartFolderTransitionRoot::Resident => {
                            self.retire_smart_folder_payloads([
                                Box::new(child) as RetiredSmartFolderPayload
                            ]);
                            None
                        }
                    }
                } else if let SmartFolderTransitionTarget::Child {
                    state,
                    source,
                    auto_fullscreen,
                    effects,
                    archive_commit,
                    ..
                } = &transition.target
                {
                    let history_ready =
                        self.main_list_navigation_is_current(&transition.navigation);
                    if history_ready {
                        let adopted = self.adopt_smart_child_ready(
                            transition.request_id,
                            root,
                            state.clone(),
                            source.clone(),
                            child,
                            *auto_fullscreen,
                            effects.clone(),
                            transition.restore_intent.clone(),
                            transition.navigation.clone(),
                            archive_commit.clone(),
                        );
                        if adopted && let SmartTransitionIntent::FolderNav(nav) = &transition.intent
                        {
                            if matches!(
                                &nav.mode,
                                super::FolderNavMode::SmartFolder {
                                    fullscreen: true,
                                    ..
                                }
                            ) {
                                self.adopt_smart_folder_navigation_sequence(transition.request_id);
                                let reason = self.reopen_fullscreen_after_folder_nav_load(
                                    ctx,
                                    nav.restore_video_tile,
                                    false,
                                    nav.history_trigger,
                                );
                                if reason == "smart_transition_defer" {
                                    adopted_folder_nav =
                                        self.handoff_staged_smart_folder_nav(nav.clone());
                                }
                            }
                            if !adopted_folder_nav {
                                self.chain_folder_nav_if_pending(
                                    nav.queued_steps,
                                    nav.mode.clone(),
                                );
                                adopted_folder_nav = true;
                            }
                        }
                        None
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            ready @ SmartFolderTransitionPhase::RootConfirm(_) => Some(ready),
            SmartFolderTransitionPhase::Retired => None,
        };
        if let Some(next) = next {
            transition.phase = next;
            self.smart_folder_transition = Some(transition);
            if launch_archive_conversion {
                self.start_smart_archive_conversion_current();
            }
        } else {
            if !adopted_folder_nav {
                self.release_staged_smart_nav_lock(transition.request_id, &transition.intent);
            }
            if was_password_prompt {
                self.clear_smart_pdf_dialog_if_unclaimed();
            }
        }
        self.reprepare_visible_smart_root_after_staged_terminal();
    }
}

impl SmartFolderPreparePending {
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone)]
struct ActiveRule {
    id: uuid::Uuid,
    source: PathBuf,
    definition_order: usize,
    include_descendants: bool,
    filter: crate::settings::SmartFolderFilter,
    /// Candidate ごと・ルールごとの小文字化を避けるため、走査開始時に一度だけ作る。
    name_contains_lower: String,
}

#[derive(Clone)]
struct SmartFolderScanOptions {
    books_root: Option<PathBuf>,
    file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    show_hidden_files: bool,
    include_convertible_archives: bool,
    include_epub: bool,
    same_name_folder_book: crate::same_name_folder_book::SameNameFolderBookPolicy,
    skip_archive_if_zip_exists: bool,
    skip_epub_if_pdf_exists: bool,
    skip_image_if_video_exists: bool,
    skip_duplicate_images: bool,
    video_thumb_use_sidecar_image: bool,
    image_ext_priority: Vec<String>,
}

impl From<&crate::settings::Settings> for SmartFolderScanOptions {
    fn from(settings: &crate::settings::Settings) -> Self {
        Self {
            books_root: settings.book_root.clone(),
            file_type_visibility: settings.file_type_visibility.clone(),
            show_hidden_files: settings.show_hidden_files,
            include_convertible_archives: !settings.archive_file_handling_ignores_convertible(),
            include_epub: !settings.epub_file_handling_ignores_epub(),
            same_name_folder_book: settings.same_name_folder_book,
            skip_archive_if_zip_exists: settings.skip_archive_if_zip_exists,
            skip_epub_if_pdf_exists: settings.skip_epub_if_pdf_exists,
            skip_image_if_video_exists: settings.skip_image_if_video_exists,
            skip_duplicate_images: settings.skip_duplicate_images,
            video_thumb_use_sidecar_image: settings.video_thumb_use_sidecar_image,
            image_ext_priority: settings.image_ext_priority.clone(),
        }
    }
}

struct SmartFolderCandidate {
    path: PathBuf,
    kind: SmartFolderEntryKind,
    mtime: i64,
    file_size: Option<i64>,
}

fn smart_folder_root() -> PathBuf {
    crate::data_dir::get().join("__smart_folder__")
}

pub(crate) fn smart_folder_synthetic_path(id: uuid::Uuid) -> PathBuf {
    smart_folder_root().join(id.to_string())
}

pub(crate) fn smart_folder_id_from_synthetic_path(path: &Path) -> Option<uuid::Uuid> {
    let path = crate::path_key::lexical_normalize(path);
    let data_dir = crate::path_key::lexical_normalize(&crate::data_dir::get());
    smart_folder_id_from_normalized_synthetic_path(&path, &data_dir)
}

/// Both arguments are already lexically normalized; shared by ID parsing and generic guards.
pub(super) fn smart_folder_id_from_normalized_synthetic_path(
    path: &Path,
    data_dir: &Path,
) -> Option<uuid::Uuid> {
    let parent = path.parent()?;
    if !super::synthetic_view_name_eq(parent.file_name()?.to_str()?, "__smart_folder__")
        || !crate::path_key::eq_synthetic_path_base(parent.parent()?, data_dir)
    {
        return None;
    }
    uuid::Uuid::parse_str(path.file_name()?.to_str()?).ok()
}

pub(crate) fn is_smart_folder_synthetic_path(path: &Path) -> bool {
    smart_folder_id_from_synthetic_path(path).is_some()
}

fn path_depth(path: &Path) -> usize {
    path.components().count()
}

fn active_rules(definition: &crate::settings::SmartFolderDefinition) -> Vec<ActiveRule> {
    definition
        .rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.enabled && !rule.source.as_os_str().is_empty())
        .map(|(definition_order, rule)| {
            let filter = rule.filter.clone();
            let name_contains_lower = filter.name_contains.to_lowercase();
            ActiveRule {
                id: rule.id,
                source: rule.source.clone(),
                definition_order,
                include_descendants: rule.include_descendants,
                filter,
                name_contains_lower,
            }
        })
        .collect()
}

fn unique_rule_roots(rules: &[ActiveRule]) -> Vec<PathBuf> {
    let mut roots: Vec<_> = rules.iter().map(|rule| rule.source.clone()).collect();
    roots.sort_by(|a, b| path_depth(b).cmp(&path_depth(a)).then_with(|| a.cmp(b)));
    let mut seen = HashSet::new();
    roots.retain(|root| seen.insert(crate::path_key::normalize_keep_drive(root)));
    roots
}

fn entry_relative_parent(path: &Path, source_root: &Path) -> PathBuf {
    path.parent()
        .and_then(|parent| parent.strip_prefix(source_root).ok())
        .unwrap_or_else(|| Path::new(""))
        .to_path_buf()
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

fn passes_cheap_filter_values(
    kind: SmartFolderEntryKind,
    path: &Path,
    name_lower: &str,
    mtime: i64,
    file_size: Option<i64>,
    filter: &crate::settings::SmartFolderFilter,
    name_contains_lower: &str,
    now: i64,
) -> bool {
    if !filter.kinds.is_empty() && !filter.kinds.contains(&kind.setting_kind()) {
        return false;
    }
    if !filter.name_contains.is_empty() && !name_lower.contains(name_contains_lower) {
        return false;
    }
    if !filter.extensions.is_empty() {
        let extension = if kind == SmartFolderEntryKind::Folder {
            String::new()
        } else {
            path.extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
        };
        if extension.is_empty() || !filter.extensions.contains(&extension) {
            return false;
        }
    }
    if let Some(preset) = filter.date_preset {
        if !preset.matches_mtime(mtime, now) {
            return false;
        }
    }
    if let Some(preset) = filter.size_preset {
        // The normal size facet treats an unavailable/zero size as unknown and excludes it.
        // A captured smart-folder rule must produce the same set rather than admitting folders
        // and metadata failures into the "under 1 MB" bucket.
        let Some(file_size) = file_size.filter(|size| *size > 0) else {
            return false;
        };
        let (min, max) = preset.range_bytes();
        let size = file_size as u64;
        if size < min || max.is_some_and(|max| size >= max) {
            return false;
        }
    }
    true
}

fn classify_entry_kind(
    path: &Path,
    include_convertible_archives: bool,
    include_epub: bool,
) -> Option<SmartFolderEntryKind> {
    let extension = path.extension()?.to_str()?;
    let extension = extension.to_ascii_lowercase();
    let extension = extension.as_str();
    if crate::folder_tree::is_recognized_image_ext(extension) {
        Some(SmartFolderEntryKind::Image)
    } else if crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&extension) {
        Some(SmartFolderEntryKind::Video)
    } else if crate::folder_tree::is_audio_ext(extension) {
        Some(SmartFolderEntryKind::Audio)
    } else if crate::folder_tree::is_zip_extension(extension) {
        Some(SmartFolderEntryKind::Zip)
    } else if crate::folder_tree::is_paged_document_path(path) {
        (include_epub || extension != "epub").then_some(SmartFolderEntryKind::Pdf)
    } else if include_convertible_archives
        && crate::archive_converter::ArchiveFormat::from_extension(extension).is_some()
    {
        Some(SmartFolderEntryKind::Archive)
    } else {
        None
    }
}

fn rules_for_directory<'a>(rules: &'a [ActiveRule], dir: &Path) -> Vec<&'a ActiveRule> {
    rules
        .iter()
        .filter(|rule| {
            crate::folder_tree::path_eq(dir, &rule.source)
                || (rule.include_descendants
                    && crate::books::path_is_under_or_equal(dir, &rule.source))
        })
        .collect()
}

fn applicable_rules_need_name_lower(rules: &[&ActiveRule]) -> bool {
    rules
        .iter()
        .any(|rule| !rule.name_contains_lower.is_empty())
}

/// 通常一覧と同じ同名ファイル規則を、1 つの物理フォルダ分の候補へ適用する。
/// 条件適用より先に呼ぶことで、たとえば「画像だけ」のルールでも同名動画の sidecar
/// 画像を独立アイテムとして復活させない。フラット一覧全体では呼ばない。
fn normalize_smart_folder_candidates(
    candidates: &mut Vec<SmartFolderCandidate>,
    entry_file_names_ci: &HashSet<String>,
    options: &SmartFolderScanOptions,
) -> HashMap<String, PathBuf> {
    use super::folder_scan::ScanMediaKind;

    let raw_media = candidates
        .iter()
        .filter_map(|candidate| {
            let kind = match candidate.kind {
                SmartFolderEntryKind::Image => ScanMediaKind::Image,
                SmartFolderEntryKind::Video => ScanMediaKind::Video,
                SmartFolderEntryKind::Audio => ScanMediaKind::Audio,
                _ => return None,
            };
            Some(super::folder_scan::ScannedMediaEntry {
                path: candidate.path.clone(),
                kind,
                mtime: candidate.mtime,
                file_size: candidate.file_size.unwrap_or(0),
                sort_meta: crate::settings::ListingSortMetadata::new(
                    candidate.mtime,
                    candidate.file_size,
                ),
            })
        })
        .collect::<Vec<_>>();
    let books_root = options
        .books_root
        .clone()
        .unwrap_or_else(crate::books::default_books_root);
    let filename_conventions = raw_media
        .first()
        .and_then(|entry| entry.path.parent())
        .map(|parent| super::folder_scan::FolderFilenamePolicy::with_root(parent, &books_root))
        .is_none_or(|policy| policy.allow_upscale_derivatives());
    let preserved_sidecars = if filename_conventions
        && options.skip_image_if_video_exists
        && options.video_thumb_use_sidecar_image
    {
        super::folder_scan::AuxiliaryMediaCandidates::capture(
            &raw_media,
            &options.file_type_visibility,
            entry_file_names_ci,
        )
        .sidecars()
    } else {
        Vec::new()
    };
    candidates.retain(|candidate| {
        candidate.kind == SmartFolderEntryKind::Folder
            || options
                .file_type_visibility
                .allows_physical_file(&candidate.path)
    });
    let mut media = candidates
        .iter()
        .filter_map(|candidate| {
            let kind = match candidate.kind {
                SmartFolderEntryKind::Image => ScanMediaKind::Image,
                SmartFolderEntryKind::Video => ScanMediaKind::Video,
                SmartFolderEntryKind::Audio => ScanMediaKind::Audio,
                _ => return None,
            };
            Some(super::folder_scan::ScannedMediaEntry {
                path: candidate.path.clone(),
                kind,
                mtime: candidate.mtime,
                file_size: candidate.file_size.unwrap_or(0),
                sort_meta: crate::settings::ListingSortMetadata::new(
                    candidate.mtime,
                    candidate.file_size,
                ),
            })
        })
        .collect::<Vec<_>>();
    if filename_conventions {
        super::folder_scan::filter_upscaled_video_pairs_fast(&mut media, entry_file_names_ci);
    }
    let mut video_thumb_overrides = preserved_sidecars
        .into_iter()
        .filter(|(video, _)| options.file_type_visibility.allows_physical_file(video))
        .map(|(video, image)| (crate::path_key::normalize_keep_drive(&video), image))
        .collect::<HashMap<_, _>>();
    if filename_conventions && options.skip_image_if_video_exists {
        super::folder_scan::filter_video_image_duplicates(&mut media, false);
    }
    let surviving_sources = media
        .iter()
        .filter(|entry| matches!(entry.kind, ScanMediaKind::Video | ScanMediaKind::Audio))
        .map(|entry| crate::path_key::normalize_keep_drive(&entry.path))
        .collect::<HashSet<_>>();
    video_thumb_overrides.retain(|source, _| surviving_sources.contains(source));
    if options.skip_duplicate_images {
        super::folder_scan::filter_image_ext_duplicates(&mut media, &options.image_ext_priority);
    }

    let mut containers = Vec::new();
    let mut container_metas = Vec::new();
    for candidate in candidates.iter() {
        let item = match candidate.kind {
            SmartFolderEntryKind::Folder => Some(GridItem::Folder(candidate.path.clone())),
            SmartFolderEntryKind::Zip => Some(GridItem::ZipFile(candidate.path.clone())),
            SmartFolderEntryKind::Pdf => Some(GridItem::PdfFile(candidate.path.clone())),
            SmartFolderEntryKind::Archive => candidate
                .path
                .extension()
                .and_then(|extension| extension.to_str())
                .map(str::to_ascii_lowercase)
                .and_then(|extension| {
                    crate::archive_converter::ArchiveFormat::from_extension(&extension)
                })
                .map(|format| GridItem::ConvertibleArchive {
                    path: candidate.path.clone(),
                    format,
                }),
            _ => None,
        };
        if let Some(item) = item {
            containers.push(item);
            container_metas.push(Some((candidate.mtime, candidate.file_size.unwrap_or(0))));
        }
    }
    {
        super::folder_scan::filter_virtual_folder_duplicates(
            options.same_name_folder_book,
            &mut containers,
            &mut container_metas,
        );
    }
    if options.skip_archive_if_zip_exists {
        super::folder_scan::filter_convertible_archive_duplicates(
            &mut containers,
            &mut container_metas,
        );
    }
    if options.skip_epub_if_pdf_exists {
        super::folder_scan::filter_epub_pdf_duplicates(&mut containers, &mut container_metas);
    }

    let keep_paths = media
        .iter()
        .map(|entry| crate::path_key::normalize_keep_drive(&entry.path))
        .chain(containers.iter().filter_map(|item| {
            item.container_path()
                .map(crate::path_key::normalize_keep_drive)
        }))
        .collect::<HashSet<_>>();
    candidates.retain(|candidate| {
        keep_paths.contains(&crate::path_key::normalize_keep_drive(&candidate.path))
    });
    video_thumb_overrides
}

#[allow(clippy::too_many_arguments)]
fn scan_one_directory(
    rules: &[ActiveRule],
    dir: &Path,
    entries: std::fs::ReadDir,
    options: &SmartFolderScanOptions,
    cancel: &AtomicBool,
    result: &mut Vec<SmartFolderEntry>,
    video_thumb_overrides: &mut HashMap<String, PathBuf>,
    diag: &mut SmartFolderDiag,
) -> Vec<PathBuf> {
    let applicable_rules = rules_for_directory(rules, dir);
    if applicable_rules.is_empty() {
        return Vec::new();
    }
    let mut subdirs = Vec::new();
    let mut candidates = Vec::new();
    let mut entry_file_names_ci = HashSet::new();
    let now = now_unix_secs();

    for entry_result in entries {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let entry = match entry_result {
            Ok(entry) => entry,
            Err(_) => {
                diag.entry_errors += 1;
                continue;
            }
        };
        if crate::fs_entry::is_internal_app_entry_name(&entry.file_name()) {
            continue;
        }
        if options
            .file_type_visibility
            .allows_physical_file(&entry.path())
        {
            entry_file_names_ci.insert(entry.file_name().to_string_lossy().to_lowercase());
        }
        if crate::fs_entry::should_hide_fs_entry(&entry, options.show_hidden_files) {
            continue;
        }
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => {
                diag.file_type_errors += 1;
                continue;
            }
        };
        let entry_kind = crate::fs_entry::classify_dir_entry(&entry, &file_type);
        let path = entry.path();
        let kind = if entry_kind.is_directory() {
            if crate::video::upscale::paths::has_work_dir_suffix(&path) {
                continue;
            }
            if rules.iter().any(|rule| {
                rule.include_descendants
                    && crate::books::path_is_under_or_equal(&path, &rule.source)
            }) {
                subdirs.push(path.clone());
            }
            SmartFolderEntryKind::Folder
        } else {
            if !entry_kind.is_file() || crate::folder_tree::is_apple_double(&path) {
                continue;
            }
            let Some(kind) = classify_entry_kind(
                &path,
                options.include_convertible_archives,
                options.include_epub,
            ) else {
                continue;
            };
            kind
        };
        let metadata = entry.metadata().ok();
        let mtime = metadata
            .as_ref()
            .map(crate::ui_helpers::mtime_secs)
            .unwrap_or(0);
        let file_size = (kind != SmartFolderEntryKind::Folder)
            .then(|| metadata.as_ref().map(|metadata| metadata.len() as i64))
            .flatten();
        if metadata.is_none() {
            diag.metadata_errors += 1;
        }
        candidates.push(SmartFolderCandidate {
            path,
            kind,
            mtime,
            file_size,
        });
    }

    let before_normalize = candidates.len();
    let directory_video_overrides =
        normalize_smart_folder_candidates(&mut candidates, &entry_file_names_ci, options);
    diag.duplicates_removed += before_normalize.saturating_sub(candidates.len());
    let needs_name_lower = applicable_rules_need_name_lower(&applicable_rules);

    for candidate in candidates {
        let SmartFolderCandidate {
            path,
            kind,
            mtime,
            file_size,
        } = candidate;
        let name_lower = needs_name_lower.then(|| {
            path.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("")
                .to_lowercase()
        });
        let mut matching_rules = applicable_rules
            .iter()
            .copied()
            .filter(|rule| {
                passes_cheap_filter_values(
                    kind,
                    &path,
                    name_lower.as_deref().unwrap_or(""),
                    mtime,
                    file_size,
                    &rule.filter,
                    &rule.name_contains_lower,
                    now,
                )
            })
            .collect::<Vec<_>>();
        if matching_rules.is_empty() {
            continue;
        }
        matching_rules.sort_by(|a, b| {
            path_depth(&b.source)
                .cmp(&path_depth(&a.source))
                .then_with(|| a.definition_order.cmp(&b.definition_order))
        });
        let primary = matching_rules[0];
        if matches!(
            kind,
            SmartFolderEntryKind::Video | SmartFolderEntryKind::Audio
        ) {
            let video_key = crate::path_key::normalize_keep_drive(&path);
            if let Some(image) = directory_video_overrides.get(&video_key) {
                video_thumb_overrides.insert(video_key, image.clone());
            }
        }
        result.push(SmartFolderEntry {
            source_id: primary.id,
            source_root: primary.source.clone(),
            source_order: primary.definition_order,
            relative_parent: entry_relative_parent(&path, &primary.source),
            path,
            kind,
            mtime,
            file_size,
            matching_rule_indices: matching_rules
                .iter()
                .map(|rule| rule.definition_order)
                .collect(),
        });
    }
    subdirs
}

fn scan_smart_folder(
    definition: crate::settings::SmartFolderDefinition,
    options: SmartFolderScanOptions,
    cancel: &AtomicBool,
    io_sem: &crate::io_semaphore::GlobalIoSemaphore,
    tx: &mpsc::Sender<SmartFolderScanEvent>,
) -> Option<SmartFolderScanResult> {
    let mut options = options;
    if options.books_root.is_none() {
        options.books_root = Some(crate::books::default_books_root());
    }
    let rules = active_rules(&definition);
    let roots = unique_rule_roots(&rules);
    let mut entries = Vec::new();
    let mut video_thumb_overrides = HashMap::new();
    let mut diag = SmartFolderDiag::default();
    let root_scanned = std::cell::RefCell::new(vec![false; roots.len()]);
    let containers_found = std::cell::Cell::new(0usize);
    let last_progress = std::cell::Cell::new(Instant::now());
    // This foreground scan must not wait for background-indexer idle.
    let walk_diag = super::recursive_snapshot_scan::walk_snapshot_roots(
        &roots,
        SMART_FOLDER_MAX_DEPTH,
        cancel,
        Some(io_sem),
        |root_index, dir, read_dir, cancel| {
            if crate::folder_tree::path_eq(dir, &roots[root_index]) {
                root_scanned.borrow_mut()[root_index] = true;
            }
            let subdirs = scan_one_directory(
                &rules,
                dir,
                read_dir,
                &options,
                cancel,
                &mut entries,
                &mut video_thumb_overrides,
                &mut diag,
            );
            containers_found.set(entries.len());
            subdirs
        },
        |walk_diag, current_dir| {
            if current_dir.is_none()
                || last_progress.get().elapsed() >= SMART_FOLDER_PROGRESS_INTERVAL
            {
                let _ = tx.send(SmartFolderScanEvent::Progress(SmartFolderProgress {
                    phase: SmartFolderPhase::Scanning,
                    dirs_scanned: walk_diag.dirs_scanned,
                    containers_found: containers_found.get(),
                    current_dir: current_dir.map(Path::to_path_buf),
                    ..SmartFolderProgress::default()
                }));
                last_progress.set(Instant::now());
            }
        },
    );
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    diag.dirs_scanned = walk_diag.dirs_scanned;
    diag.read_dir_errors = walk_diag.read_dir_errors;
    diag.depth_limit_hits = walk_diag.depth_limit_hits;
    diag.visited_skips = walk_diag.visited_skips;
    let scanned_root_keys: HashSet<_> = root_scanned
        .borrow()
        .iter()
        .enumerate()
        .filter(|(_, scanned)| **scanned)
        .map(|(index, _)| crate::path_key::normalize_keep_drive(&roots[index]))
        .collect();
    diag.source_failure_details = rules
        .iter()
        .filter(|rule| {
            !scanned_root_keys.contains(&crate::path_key::normalize_keep_drive(&rule.source))
        })
        .map(|rule| {
            let detail = walk_diag
                .read_dir_failures
                .iter()
                .find(|(path, _)| crate::folder_tree::path_eq(path, &rule.source))
                .map(|(_, error)| error.clone())
                .unwrap_or_else(|| "検索元を読み込めませんでした".to_string());
            (rule.source.clone(), detail)
        })
        .collect();
    diag.source_failures = diag.source_failure_details.len();

    let before_dedupe = entries.len();
    let mut seen = HashSet::new();
    entries.retain(|entry| seen.insert(crate::path_key::normalize_keep_drive(&entry.path)));
    diag.duplicates_removed += before_dedupe.saturating_sub(entries.len());
    diag.containers_found = entries.len();
    Some(SmartFolderScanResult {
        snapshot: SmartFolderSnapshot {
            file_type_visibility: options.file_type_visibility.clone(),
            definition,
            entries: Arc::new(entries),
            video_thumb_overrides,
            diag,
        },
    })
}

#[allow(clippy::too_many_arguments)]
fn spawn_smart_folder_scan(
    definition: crate::settings::SmartFolderDefinition,
    generation: u64,
    refresh: bool,
    tombstones_at_start: HashSet<String>,
    options: SmartFolderScanOptions,
    io_sem: Arc<crate::io_semaphore::GlobalIoSemaphore>,
) -> Result<SmartFolderPending, String> {
    let definition_id = definition.id;
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("smart-folder-scan".into())
        .spawn(move || {
            let started = Instant::now();
            let event = match scan_smart_folder(definition, options, &cancel_worker, &io_sem, &tx) {
                Some(result) if !cancel_worker.load(Ordering::Relaxed) => {
                    SmartFolderScanEvent::Done(result)
                }
                _ => SmartFolderScanEvent::Cancelled,
            };
            if crate::perf::is_enabled() {
                let (status, entries) = match &event {
                    SmartFolderScanEvent::Done(result) => ("done", result.snapshot.entries.len()),
                    SmartFolderScanEvent::Cancelled => ("cancelled", 0),
                    SmartFolderScanEvent::Progress(_) => ("progress", 0),
                };
                crate::perf::event(
                    "smart_folder",
                    "scan_end",
                    None,
                    generation,
                    &[
                        ("status", serde_json::Value::from(status)),
                        ("entries", serde_json::Value::from(entries)),
                        (
                            "ms",
                            serde_json::Value::from(started.elapsed().as_secs_f64() * 1000.0),
                        ),
                    ],
                );
            }
            let _ = tx.send(event);
        })
        .map_err(|error| format!("スマートフォルダ走査を開始できませんでした: {error}"))?;
    Ok(SmartFolderPending {
        definition_id,
        generation,
        refresh,
        tombstones_at_start,
        cancel,
        rx,
    })
}

fn metadata_filter_passes(
    filter: &crate::settings::SmartFolderFilter,
    entry: &SmartFolderEntry,
    key: &str,
    ratings: &HashMap<String, u8>,
    tags: &HashMap<String, Vec<String>>,
    edits: &SmartEditKeySets,
    bookmarks: &crate::bookmark_browser::BookmarkPresence,
    converted_archive_paths: &HashMap<String, ConvertedArchiveSourceState>,
) -> bool {
    metadata_filter_passes_at_rating(
        filter,
        entry,
        key,
        ratings,
        tags,
        edits,
        bookmarks,
        converted_archive_paths,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn metadata_filter_passes_at_rating(
    filter: &crate::settings::SmartFolderFilter,
    entry: &SmartFolderEntry,
    key: &str,
    ratings: &HashMap<String, u8>,
    tags: &HashMap<String, Vec<String>>,
    edits: &SmartEditKeySets,
    bookmarks: &crate::bookmark_browser::BookmarkPresence,
    converted_archive_paths: &HashMap<String, ConvertedArchiveSourceState>,
    rating_override: Option<u8>,
) -> bool {
    use crate::settings::{FacetEditFlag, FacetTagMode};

    let rating = rating_override
        .unwrap_or_else(|| ratings.get(key).copied().unwrap_or(0))
        .min(5) as usize;
    if !filter.ratings[rating] {
        return false;
    }
    let item_tags = tags.get(key).map(Vec::as_slice).unwrap_or(&[]);
    // The normal tag facet keeps Folder rows navigable regardless of tag selection.  Capturing
    // the current facet into a smart-folder rule must preserve that pass-through behavior.
    if entry.kind != SmartFolderEntryKind::Folder
        && (!filter.tags.is_empty() || filter.include_untagged)
    {
        let normalized_tags = item_tags
            .iter()
            .map(|tag| crate::tags_db::normalize_tag_key(tag))
            .collect::<HashSet<_>>();
        let tag_match = match filter.tag_mode {
            FacetTagMode::Any => filter.tags.iter().any(|tag| normalized_tags.contains(tag)),
            FacetTagMode::All => filter.tags.iter().all(|tag| normalized_tags.contains(tag)),
        };
        if !tag_match && !(filter.include_untagged && item_tags.is_empty()) {
            return false;
        }
    }
    for flag in &filter.edits {
        let matched = match flag {
            FacetEditFlag::Adjustment | FacetEditFlag::AiAdjustment => edit_key_matches_for_entry(
                &edits.adjustment,
                entry,
                key,
                filter.edit_include_descendants,
                converted_archive_paths,
            ),
            FacetEditFlag::LocalAdjustment => edit_key_matches_for_entry(
                &edits.local_adjust,
                entry,
                key,
                filter.edit_include_descendants,
                converted_archive_paths,
            ),
            FacetEditFlag::Mask => edit_key_matches_for_entry(
                &edits.mask,
                entry,
                key,
                filter.edit_include_descendants,
                converted_archive_paths,
            ),
            FacetEditFlag::Conceal => edit_key_matches_for_entry(
                &edits.conceal,
                entry,
                key,
                filter.edit_include_descendants,
                converted_archive_paths,
            ),
            FacetEditFlag::Annotation => edit_key_matches_for_entry(
                &edits.annotation,
                entry,
                key,
                filter.edit_include_descendants,
                converted_archive_paths,
            ),
            FacetEditFlag::Rotation => edit_key_matches_for_entry(
                &edits.rotation,
                entry,
                key,
                filter.edit_include_descendants,
                converted_archive_paths,
            ),
            FacetEditFlag::Tagged => !item_tags.is_empty(),
            FacetEditFlag::Untagged => item_tags.is_empty(),
            FacetEditFlag::Rated => rating > 0,
            FacetEditFlag::Unrated => rating == 0,
            FacetEditFlag::Bookmarked => bookmark_matches_for_entry(bookmarks, entry),
            FacetEditFlag::Unbookmarked => !bookmark_matches_for_entry(bookmarks, entry),
        };
        if !matched {
            return false;
        }
    }
    true
}

fn bookmark_matches_for_entry(
    bookmarks: &crate::bookmark_browser::BookmarkPresence,
    entry: &SmartFolderEntry,
) -> bool {
    match entry.kind {
        SmartFolderEntryKind::Video | SmartFolderEntryKind::Audio => {
            bookmarks.has_media_path(&entry.path)
        }
        SmartFolderEntryKind::Folder
        | SmartFolderEntryKind::Zip
        | SmartFolderEntryKind::Pdf
        | SmartFolderEntryKind::Archive => bookmarks.has_book_container(&entry.path),
        SmartFolderEntryKind::Image => false,
    }
}

fn edit_key_matches_for_entry(
    keys: &std::collections::BTreeSet<String>,
    entry: &SmartFolderEntry,
    key: &str,
    include_descendants: bool,
    converted_archive_paths: &HashMap<String, ConvertedArchiveSourceState>,
) -> bool {
    if edit_key_matches(keys, entry, key, include_descendants) {
        return true;
    }
    if entry.kind != SmartFolderEntryKind::Archive {
        return false;
    }
    converted_archive_paths
        .get(&crate::path_key::normalize_keep_drive(&entry.path))
        .and_then(ConvertedArchiveSourceState::load_path)
        .is_some_and(|cache_path| {
            let cache_key = crate::adjustment_db::normalize_path(cache_path);
            edit_key_matches(keys, entry, &cache_key, include_descendants)
        })
}

#[derive(Default)]
struct SmartEditKeySets {
    adjustment: std::collections::BTreeSet<String>,
    local_adjust: std::collections::BTreeSet<String>,
    mask: std::collections::BTreeSet<String>,
    conceal: std::collections::BTreeSet<String>,
    annotation: std::collections::BTreeSet<String>,
    rotation: std::collections::BTreeSet<String>,
}

fn edit_key_matches(
    keys: &std::collections::BTreeSet<String>,
    entry: &SmartFolderEntry,
    key: &str,
    include_descendants: bool,
) -> bool {
    if keys.contains(key) {
        return true;
    }
    let separator = match entry.kind {
        SmartFolderEntryKind::Folder => "/",
        SmartFolderEntryKind::Zip | SmartFolderEntryKind::Pdf | SmartFolderEntryKind::Archive => {
            "::"
        }
        SmartFolderEntryKind::Image | SmartFolderEntryKind::Video | SmartFolderEntryKind::Audio => {
            return false;
        }
    };
    let prefix = format!("{}{}", key.trim_end_matches(['/', ':']), separator);
    for candidate in keys.range(prefix.clone()..) {
        if !candidate.starts_with(&prefix) {
            break;
        }
        if include_descendants {
            return true;
        }
        let rest = &candidate[prefix.len()..];
        if !rest.is_empty() && !rest.contains('/') {
            return true;
        }
    }
    false
}

fn load_edit_key_sets(
    wanted: &std::collections::BTreeSet<crate::settings::FacetEditFlag>,
    local_adjust: std::collections::BTreeSet<String>,
) -> Result<SmartEditKeySets, String> {
    use crate::settings::FacetEditFlag;
    let mut result = SmartEditKeySets {
        local_adjust,
        ..SmartEditKeySets::default()
    };
    if wanted.contains(&FacetEditFlag::Adjustment) || wanted.contains(&FacetEditFlag::AiAdjustment)
    {
        result.adjustment = crate::adjustment_db::AdjustmentDb::open()
            .map_err(|error| format!("補正 DB を読み込めませんでした: {error}"))?
            .load_page_param_keys();
    }
    if wanted.contains(&FacetEditFlag::Mask) {
        result.mask = crate::mask_db::MaskDb::open()
            .map_err(|error| format!("消しゴム DB を読み込めませんでした: {error}"))?
            .load_all_mask_keys();
    }
    if wanted.contains(&FacetEditFlag::Conceal) {
        result.conceal = crate::conceal_db::ConcealDb::open()
            .map_err(|error| format!("隠蔽加工 DB を読み込めませんでした: {error}"))?
            .load_all_conceal_keys();
    }
    if wanted.contains(&FacetEditFlag::Annotation) {
        result.annotation = crate::comic_db::ComicDb::open()
            .map_err(|error| format!("注釈 DB を読み込めませんでした: {error}"))?
            .load_all_comic_keys();
    }
    if wanted.contains(&FacetEditFlag::Rotation) {
        result.rotation = crate::rotation_db::RotationDb::open()
            .map_err(|error| format!("回転 DB を読み込めませんでした: {error}"))?
            .load_rotated_keys()
            .into_keys()
            .collect();
    }
    Ok(result)
}

fn load_edit_key_sets_readonly(
    wanted: &std::collections::BTreeSet<crate::settings::FacetEditFlag>,
    local_adjust: std::collections::BTreeSet<String>,
) -> Result<SmartEditKeySets, String> {
    use crate::settings::FacetEditFlag;
    let mut result = SmartEditKeySets {
        local_adjust,
        ..SmartEditKeySets::default()
    };
    if (wanted.contains(&FacetEditFlag::Adjustment)
        || wanted.contains(&FacetEditFlag::AiAdjustment))
        && crate::adjustment_db::AdjustmentDb::db_path()
            .try_exists()
            .unwrap_or(false)
    {
        result.adjustment = crate::adjustment_db::AdjustmentDb::open_readonly()
            .map_err(|error| format!("補正 DB を読み込めませんでした: {error}"))?
            .load_page_param_keys();
    }
    if wanted.contains(&FacetEditFlag::Mask)
        && crate::mask_db::MaskDb::db_path()
            .try_exists()
            .unwrap_or(false)
    {
        result.mask = crate::mask_db::MaskDb::open_readonly()
            .map_err(|error| format!("消しゴム DB を読み込めませんでした: {error}"))?
            .load_all_mask_keys();
    }
    if wanted.contains(&FacetEditFlag::Conceal)
        && crate::conceal_db::ConcealDb::db_path()
            .try_exists()
            .unwrap_or(false)
    {
        result.conceal =
            crate::conceal_db::ConcealDb::open_readonly(&crate::conceal_db::ConcealDb::db_path())
                .map_err(|error| format!("隠蔽加工 DB を読み込めませんでした: {error}"))?
                .load_all_conceal_keys();
    }
    if wanted.contains(&FacetEditFlag::Annotation)
        && crate::comic_db::ComicDb::db_path()
            .try_exists()
            .unwrap_or(false)
    {
        result.annotation = crate::comic_db::ComicDb::open_readonly()
            .map_err(|error| format!("注釈 DB を読み込めませんでした: {error}"))?
            .load_all_comic_keys();
    }
    if wanted.contains(&FacetEditFlag::Rotation)
        && crate::rotation_db::RotationDb::db_path()
            .try_exists()
            .unwrap_or(false)
    {
        result.rotation = crate::rotation_db::RotationDb::open_readonly()
            .map_err(|error| format!("回転 DB を読み込めませんでした: {error}"))?
            .load_rotated_keys()
            .into_keys()
            .collect();
    }
    Ok(result)
}

struct SmartEntrySortKey {
    display_row: usize,
    name: crate::settings::ListingRowKey,
    relative_parent: Arc<crate::filename_sort::SortNameKey>,
    rating: Option<crate::rating_sort::RatingSortKey>,
}

#[cfg(test)]
fn build_smart_entry_sort_keys(
    entries: &[SmartFolderEntry],
    included: &[usize],
    sort: crate::settings::SortOrder,
    display_order: &crate::settings::GridDisplayOrder,
) -> Vec<SmartEntrySortKey> {
    build_smart_entry_sort_keys_for_request(
        entries,
        included,
        crate::rating_sort::ListingOrderRequest::Standard(sort),
        None,
        display_order,
    )
}

fn build_smart_entry_sort_keys_for_request(
    entries: &[SmartFolderEntry],
    included: &[usize],
    request: crate::rating_sort::ListingOrderRequest,
    facts: Option<&crate::rating_db::CompleteRatingFacts>,
    display_order: &crate::settings::GridDisplayOrder,
) -> Vec<SmartEntrySortKey> {
    let request = without_lazy_metric_request(request);
    let mut relative_parent_keys =
        HashMap::<PathBuf, Arc<crate::filename_sort::SortNameKey>>::new();
    included
        .iter()
        .map(|&entry_index| {
            let entry = &entries[entry_index];
            let name = entry
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let relative_parent = relative_parent_keys
                .entry(entry.relative_parent.clone())
                .or_insert_with(|| {
                    Arc::new(crate::filename_sort::SortNameKey::file_name(
                        &entry.relative_parent.to_string_lossy(),
                    ))
                })
                .clone();
            SmartEntrySortKey {
                display_row: display_order.row_for(match entry.kind {
                    SmartFolderEntryKind::Folder => crate::settings::GridItemDisplayKind::Folder,
                    SmartFolderEntryKind::Zip
                    | SmartFolderEntryKind::Pdf
                    | SmartFolderEntryKind::Archive => {
                        crate::settings::GridItemDisplayKind::Archive
                    }
                    SmartFolderEntryKind::Image => crate::settings::GridItemDisplayKind::Image,
                    SmartFolderEntryKind::Video | SmartFolderEntryKind::Audio => {
                        crate::settings::GridItemDisplayKind::VideoAudio
                    }
                }),
                name: request.row_key(name, &entry.path),
                relative_parent,
                rating: match request {
                    crate::rating_sort::ListingOrderRequest::Standard(_)
                    | crate::rating_sort::ListingOrderRequest::Shuffle { .. } => None,
                    crate::rating_sort::ListingOrderRequest::Rating(_) => Some(
                        facts
                            .expect("smart-folder rating sort requires complete facts")
                            .key_for_requested(&crate::adjustment_db::normalize_path(&entry.path)),
                    ),
                },
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SmartFolderPresentation {
    file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    // A physical child's settings must not certify the parked root's old materials.
    folder_thumb_layout: crate::settings::FolderThumbLayout,
    cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope,
    order_request: crate::rating_sort::ListingOrderRequest,
    display: crate::settings::GridDisplayOrder,
    grouping: crate::settings::SubfolderExpansionOrder,
}

impl SmartFolderPresentation {
    fn current(app: &App, grouping: crate::settings::SubfolderExpansionOrder) -> Self {
        Self {
            file_type_visibility: app.settings.file_type_visibility.clone(),
            folder_thumb_layout: app.settings.folder_thumb_layout,
            cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::from_settings(
                &app.settings,
            ),
            order_request: without_lazy_metric_request(
                crate::rating_sort::ListingOrderRequest::from_settings(&app.settings),
            ),
            display: app.settings.grid_display_order.normalized(),
            grouping,
        }
    }

    /// Compare a parked root with the settings that will own its destination, without applying
    /// that destination's favorite overlay to the still-visible physical child.
    fn for_location(
        app: &App,
        path: &Path,
        grouping: crate::settings::SubfolderExpansionOrder,
    ) -> Self {
        let from_state = |state: &crate::settings::FavoriteViewState| Self {
            file_type_visibility: app.settings.file_type_visibility.clone(),
            folder_thumb_layout: app.settings.folder_thumb_layout,
            cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::from_settings(
                &app.settings,
            ),
            order_request: without_lazy_metric_request(
                crate::rating_sort::ListingOrderRequest::from_sort(
                    state.sort_order,
                    app.settings.rating_sort_unrated_position,
                    app.settings.listing_shuffle_seed,
                ),
            ),
            display: state.grid_display_order.normalized(),
            grouping,
        };
        let current = Self::current(app, grouping);
        let common = app
            .settings
            .favorite_view_overlay
            .as_ref()
            .map(|overlay| from_state(&overlay.common))
            .unwrap_or_else(|| current.clone());
        // The real transition clears an old overlay even after remember was turned off.
        if !app.settings.remember_favorite_view_state {
            return common;
        }
        match app.favorite_view_owner_for_path(path) {
            Some(id) if app.settings.active_favorite_view_id() == Some(id) => current,
            Some(id) => app
                .favorite_view_states
                .get(&id)
                .map(from_state)
                // A newly assigned favorite inherits the currently effective state.
                .unwrap_or(current),
            None => common,
        }
    }
}

fn compare_smart_entries_within_group(
    sort: crate::settings::SortOrder,
    a: &SmartFolderEntry,
    ak: &SmartEntrySortKey,
    b: &SmartFolderEntry,
    bk: &SmartEntrySortKey,
) -> std::cmp::Ordering {
    sort.compare_listing_keys(
        &ak.name,
        crate::settings::ListingSortMetadata::new(a.mtime, a.file_size),
        &bk.name,
        crate::settings::ListingSortMetadata::new(b.mtime, b.file_size),
    )
    .then_with(|| a.path.cmp(&b.path))
}

fn compare_smart_entries_for_request(
    request: crate::rating_sort::ListingOrderRequest,
    a: &SmartFolderEntry,
    ak: &SmartEntrySortKey,
    b: &SmartFolderEntry,
    bk: &SmartEntrySortKey,
) -> std::cmp::Ordering {
    match without_lazy_metric_request(request) {
        crate::rating_sort::ListingOrderRequest::Standard(sort) => {
            compare_smart_entries_within_group(sort, a, ak, b, bk)
        }
        crate::rating_sort::ListingOrderRequest::Shuffle { .. } => {
            compare_smart_entries_within_group(crate::settings::SortOrder::Shuffle, a, ak, b, bk)
        }
        crate::rating_sort::ListingOrderRequest::Rating(spec) => spec
            .compare(
                ak.rating.expect("complete smart-folder rating facts"),
                &ak.name.name,
                bk.rating.expect("complete smart-folder rating facts"),
                &bk.name.name,
            )
            .then_with(|| a.path.cmp(&b.path)),
    }
}

#[derive(Clone, Default)]
struct SmartFolderPrepareResources {
    catalog_work: crate::catalog::CatalogWork,
    membership_only: bool,
    prepare_catalog: bool,
    load_adjustments: bool,
    load_export_crops: bool,
    load_view_trims: bool,
    load_masks: bool,
    load_conceals: bool,
    load_comics: bool,
    load_video_pins: bool,
    /// Latest committed writes captured with this request. Sort-only metadata
    /// reuse must not publish badges from the prior prepared generation.
    rating_write_overlay: HashMap<String, u8>,
    folder_thumb_sort: crate::settings::SortOrder,
    folder_thumb_depth: u32,
    folder_thumb_layout: crate::settings::FolderThumbLayout,
    cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope,
    folder_pin_db: Option<Arc<crate::folder_thumb_pins::FolderThumbPinDb>>,
    archive_cache_db: Option<Arc<crate::archive_cache::ArchiveCacheDb>>,
    reused_catalog_db: Option<Arc<crate::catalog::CatalogDb>>,
    reused_catalog_entries:
        Option<Arc<std::sync::RwLock<HashMap<String, crate::catalog::CacheEntry>>>>,
}

fn prepared_converted_archive_path(
    path: &Path,
    mtime: i64,
    size: i64,
    db: Option<&crate::archive_cache::ArchiveCacheDb>,
    cancel: &AtomicBool,
) -> Option<ConvertedArchiveSourceState> {
    let candidate = ConvertedArchiveCandidate {
        archive_key: crate::path_key::normalize_keep_drive(path),
        path: path.to_path_buf(),
        mtime,
        file_size: size,
        idx: 0,
    };
    resolve_converted_archive_candidate(&candidate, db, cancel, 0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreparedVideoFolderPinSeed {
    pub(crate) cache_key: String,
    pub(crate) video_path: PathBuf,
    pub(crate) mtime: i64,
    pub(crate) file_size: i64,
}

pub(crate) fn prepare_video_folder_pin_seeds(
    items: &[GridItem],
    folder_pin_map: &HashMap<String, crate::folder_thumb_pins::FolderPin>,
    folder_pin_db: Option<&crate::folder_thumb_pins::FolderThumbPinDb>,
    folder_thumb_sort: crate::settings::SortOrder,
    folder_thumb_depth: u32,
    video_pin_db: Option<&crate::video_pins::VideoPinDb>,
    cancel: &AtomicBool,
) -> Vec<(PreparedVideoFolderPinSeed, Option<Vec<u8>>)> {
    if folder_pin_map.is_empty() {
        return Vec::new();
    }
    let mut resolved_seeds = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if index.is_multiple_of(METADATA_CHUNK_SIZE) && cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let GridItem::Folder(container_path) = item else {
            continue;
        };
        let container_key = crate::path_key::normalize_keep_drive(container_path);
        let Some(source) = folder_pin_map.get(&container_key) else {
            continue;
        };
        let Some(resolved) = super::resolve_pin_target_cascaded(
            container_path,
            source,
            folder_pin_db,
            folder_thumb_depth as usize,
        ) else {
            continue;
        };
        if resolved.kind != crate::folder_thumb_pins::ResolvedKind::Video {
            continue;
        }
        let Some(base_key) = crate::thumb_loader::folder_thumb_cache_key_for_path(
            container_path,
            true,
            folder_thumb_sort,
            folder_thumb_depth,
            crate::catalog::FolderThumbProvenance::Seeded,
        ) else {
            continue;
        };
        resolved_seeds.push(PreparedVideoFolderPinSeed {
            cache_key: resolved.pinned_cache_key(
                &base_key,
                crate::folder_thumb_pins::PinKeyMode::Exact,
                None,
            ),
            video_path: resolved.abs_path,
            mtime: resolved.mtime,
            file_size: resolved.file_size,
        });
    }
    if resolved_seeds.is_empty() || cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let Some(db) = video_pin_db else {
        return Vec::new();
    };
    let webps = db
        .lookup_webps_many(resolved_seeds.iter().map(|seed| &seed.video_path))
        .into_iter()
        .map(|(path, bytes)| (crate::path_key::normalize_keep_drive(&path), bytes))
        .collect::<HashMap<_, _>>();
    resolved_seeds
        .into_iter()
        .map(|seed| {
            let webp = webps
                .get(&crate::path_key::normalize_keep_drive(&seed.video_path))
                .filter(|bytes| !bytes.is_empty())
                .cloned();
            (seed, webp)
        })
        .collect()
}

struct EvaluatedSmartFolderMembership {
    keys: Arc<Vec<String>>,
    included: Vec<usize>,
    rating_masks: Option<Arc<Vec<[bool; 6]>>>,
    ratings: HashMap<String, u8>,
    rating_facts: Option<crate::rating_db::CompleteRatingFacts>,
    rating_read_failed: bool,
    rating_write_generation: u64,
    tags: HashMap<String, Vec<String>>,
    local_adjust: HashSet<String>,
    converted_archive_paths: ConvertedArchiveSources,
}

#[allow(clippy::too_many_arguments)]
fn evaluate_smart_folder_membership(
    snapshot: &SmartFolderSnapshot,
    removed_paths: &HashSet<String>,
    rating_order: bool,
    load_ratings: bool,
    load_tags: bool,
    load_local_adjust: bool,
    reused_metadata: Option<&ReusedSmartFolderMetadata>,
    archive_cache_db: Option<&crate::archive_cache::ArchiveCacheDb>,
    read_only: bool,
    rating_write_generation: u64,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<SmartFolderPrepareEvent>,
) -> Result<Option<EvaluatedSmartFolderMembership>, String> {
    let reuse_metadata = reused_metadata.is_some();
    let total = snapshot.entries.len();
    let report = |phase, completed| {
        let _ = tx.send(SmartFolderPrepareEvent::Progress(SmartFolderProgress {
            phase,
            completed,
            total,
            containers_found: total,
            ..SmartFolderProgress::default()
        }));
    };
    let keys: Arc<Vec<String>> = reused_metadata
        .map(|metadata| Arc::clone(&metadata.normalized_keys))
        .unwrap_or_else(|| {
            Arc::new(
                snapshot
                    .entries
                    .iter()
                    .map(|entry| crate::adjustment_db::normalize_path(&entry.path))
                    .collect(),
            )
        });

    let mut ratings = HashMap::new();
    let mut rating_facts = None;
    let mut rating_read_failed = false;
    if !reuse_metadata
        && load_ratings
        && (!read_only
            || crate::rating_db::RatingDb::db_path()
                .try_exists()
                .unwrap_or(false))
    {
        report(SmartFolderPhase::Ratings, 0);
        match crate::rating_db::RatingDb::open_readonly(crate::rating_db::RatingDb::db_path()) {
            Ok(db) if rating_order => match db.get_many_complete(&keys, rating_write_generation) {
                Ok(facts) => {
                    ratings.extend(
                        facts
                            .iter_requested_ratings()
                            .filter(|(_, stars)| *stars > 0)
                            .map(|(key, stars)| (key.to_owned(), stars)),
                    );
                    rating_facts = Some(facts);
                }
                Err(error) => {
                    rating_read_failed = true;
                    crate::logger::log(format!(
                        "smart_folder: complete rating read failed, using display fallback: {error}"
                    ));
                    for (chunk_index, chunk) in keys.chunks(METADATA_CHUNK_SIZE).enumerate() {
                        if cancel.load(Ordering::Relaxed) {
                            return Ok(None);
                        }
                        ratings.extend(db.get_many(chunk));
                        report(
                            SmartFolderPhase::Ratings,
                            ((chunk_index + 1) * METADATA_CHUNK_SIZE).min(total),
                        );
                    }
                }
            },
            Ok(db) => {
                for (chunk_index, chunk) in keys.chunks(METADATA_CHUNK_SIZE).enumerate() {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(None);
                    }
                    ratings.extend(db.get_many(chunk));
                    report(
                        SmartFolderPhase::Ratings,
                        ((chunk_index + 1) * METADATA_CHUNK_SIZE).min(total),
                    );
                }
            }
            Err(error) if rating_order => {
                rating_read_failed = true;
                crate::logger::log(format!("smart_folder: rating DB open failed: {error}"));
            }
            Err(error) => return Err(format!("レーティング DB を読み込めませんでした: {error}")),
        }
        report(SmartFolderPhase::Ratings, total);
    }

    let mut tags = HashMap::new();
    if !reuse_metadata
        && load_tags
        && (!read_only
            || crate::tags_db::TagsDb::db_path()
                .try_exists()
                .unwrap_or(false))
    {
        report(SmartFolderPhase::Tags, 0);
        let db = crate::tags_db::TagsDb::open_readonly(&crate::tags_db::TagsDb::db_path())
            .map_err(|error| format!("タグ DB を読み込めませんでした: {error}"))?;
        for (chunk_index, chunk) in keys.chunks(METADATA_CHUNK_SIZE).enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            tags.extend(db.get_many_display_tags(chunk));
            report(
                SmartFolderPhase::Tags,
                ((chunk_index + 1) * METADATA_CHUNK_SIZE).min(total),
            );
        }
    }

    let mut local_adjust = HashSet::new();
    if !reuse_metadata
        && load_local_adjust
        && (!read_only
            || crate::local_adjust_db::LocalAdjustDb::db_path()
                .try_exists()
                .unwrap_or(false))
    {
        report(SmartFolderPhase::Adjustments, 0);
        let db = crate::local_adjust_db::LocalAdjustDb::open_readonly(
            &crate::local_adjust_db::LocalAdjustDb::db_path(),
        )
        .map_err(|error| format!("補正レイヤー DB を読み込めませんでした: {error}"))?;
        for (chunk_index, chunk) in keys.chunks(METADATA_CHUNK_SIZE).enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            local_adjust.extend(db.load_existing_layer_keys(chunk));
            report(
                SmartFolderPhase::Adjustments,
                ((chunk_index + 1) * METADATA_CHUNK_SIZE).min(total),
            );
        }
    }

    let wanted_edit_flags = snapshot
        .definition
        .rules
        .iter()
        .flat_map(|rule| rule.filter.edits.iter().copied())
        .collect::<std::collections::BTreeSet<_>>();
    let edit_keys = if reuse_metadata {
        SmartEditKeySets::default()
    } else if read_only {
        load_edit_key_sets_readonly(&wanted_edit_flags, local_adjust.iter().cloned().collect())?
    } else {
        load_edit_key_sets(&wanted_edit_flags, local_adjust.iter().cloned().collect())?
    };
    let bookmark_presence = if reuse_metadata
        || !wanted_edit_flags.iter().any(|flag| {
            matches!(
                flag,
                crate::settings::FacetEditFlag::Bookmarked
                    | crate::settings::FacetEditFlag::Unbookmarked
            )
        }) {
        crate::bookmark_browser::BookmarkPresence::default()
    } else {
        report(SmartFolderPhase::Bookmarks, 0);
        if read_only {
            crate::bookmark_browser::load_presence_readonly()?
        } else {
            crate::bookmark_browser::load_presence()?
        }
    };
    let mut converted_archive_paths = reused_metadata
        .map(|metadata| metadata.converted_archive_cache_paths.clone())
        .unwrap_or_else(|| {
            ConvertedArchiveSources::new(archive_cache_db.map_or(0, |db| db.revision()))
        });
    if !reuse_metadata {
        for (index, entry) in snapshot.entries.iter().enumerate() {
            if index.is_multiple_of(METADATA_CHUNK_SIZE) && cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            if entry.kind != SmartFolderEntryKind::Archive {
                continue;
            }
            let Some(state) = prepared_converted_archive_path(
                &entry.path,
                entry.mtime,
                entry.file_size.unwrap_or(0),
                archive_cache_db,
                cancel,
            ) else {
                return Ok(None);
            };
            converted_archive_paths
                .insert(crate::path_key::normalize_keep_drive(&entry.path), state);
        }
    }

    report(SmartFolderPhase::Filtering, 0);
    let mut included = Vec::with_capacity(
        reused_metadata
            .map(|metadata| metadata.included_entry_indices.len())
            .unwrap_or(total),
    );
    let rating_membership_changes_with_stars = smart_folder_definition_uses_metadata(
        &snapshot.definition,
        SmartFolderMetadataDependency::Rating,
    );
    let mut fresh_rating_masks =
        (!reuse_metadata && rating_membership_changes_with_stars).then(|| vec![[false; 6]; total]);
    if let Some(metadata) = reused_metadata {
        for (position, &entry_index) in metadata.included_entry_indices.iter().enumerate() {
            if position.is_multiple_of(METADATA_CHUNK_SIZE) {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                report(SmartFolderPhase::Filtering, position);
            }
            let Some(entry) = snapshot.entries.get(entry_index) else {
                return Err("スマートフォルダの再ソート用キャッシュが一致しません".into());
            };
            if !removed_paths.is_empty()
                && smart_folder_path_is_removed(
                    &crate::path_key::normalize_keep_drive(&entry.path),
                    removed_paths,
                )
            {
                continue;
            }
            included.push(entry_index);
        }
    } else {
        for (index, key) in keys.iter().enumerate() {
            if index.is_multiple_of(METADATA_CHUNK_SIZE) {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                report(SmartFolderPhase::Filtering, index);
            }
            let entry = &snapshot.entries[index];
            if !removed_paths.is_empty()
                && smart_folder_path_is_removed(
                    &crate::path_key::normalize_keep_drive(&entry.path),
                    removed_paths,
                )
            {
                continue;
            }
            let included_by_rule = entry.matching_rule_indices.iter().any(|rule_index| {
                snapshot
                    .definition
                    .rules
                    .get(*rule_index)
                    .is_some_and(|rule| {
                        metadata_filter_passes(
                            &rule.filter,
                            entry,
                            key,
                            &ratings,
                            &tags,
                            &edit_keys,
                            &bookmark_presence,
                            &converted_archive_paths,
                        )
                    })
            });
            if included_by_rule {
                if let Some(masks) = fresh_rating_masks.as_mut() {
                    let mask = &mut masks[index];
                    for stars in 0..=5 {
                        mask[stars] = entry.matching_rule_indices.iter().any(|rule_index| {
                            snapshot
                                .definition
                                .rules
                                .get(*rule_index)
                                .is_some_and(|rule| {
                                    metadata_filter_passes_at_rating(
                                        &rule.filter,
                                        entry,
                                        key,
                                        &ratings,
                                        &tags,
                                        &edit_keys,
                                        &bookmark_presence,
                                        &converted_archive_paths,
                                        Some(stars as u8),
                                    )
                                })
                        });
                    }
                }
                included.push(index);
            }
        }
    }

    Ok(Some(EvaluatedSmartFolderMembership {
        keys,
        included,
        rating_masks: reused_metadata
            .and_then(|metadata| metadata.rating_masks.as_ref().map(Arc::clone))
            .or_else(|| fresh_rating_masks.map(Arc::new)),
        ratings,
        rating_facts,
        rating_read_failed,
        rating_write_generation,
        tags,
        local_adjust,
        converted_archive_paths,
    }))
}

fn prepare_smart_folder(
    snapshot: SmartFolderSnapshot,
    request: crate::rating_sort::ListingOrderRequest,
    rating_write_generation: u64,
    display_order: crate::settings::GridDisplayOrder,
    refresh: bool,
    authoritative_rescan: bool,
    authoritative_ignored_tombstones: HashSet<String>,
    removed_paths: HashSet<String>,
    load_ratings: bool,
    load_tags: bool,
    load_local_adjust: bool,
    precounted_membership: Option<EvaluatedSmartFolderMembership>,
    reused_metadata: Option<Arc<ReusedSmartFolderMetadata>>,
    resources: SmartFolderPrepareResources,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<SmartFolderPrepareEvent>,
) -> Result<Option<PreparedSmartFolder>, String> {
    let request = without_lazy_metric_request(request);
    let reuse_metadata = reused_metadata.is_some();
    let reuse_resort_metadata_unchanged = reuse_metadata && removed_paths.is_empty();
    let total = snapshot.entries.len();
    let report = |phase, completed| {
        let _ = tx.send(SmartFolderPrepareEvent::Progress(SmartFolderProgress {
            phase,
            completed,
            total,
            containers_found: total,
            ..SmartFolderProgress::default()
        }));
    };
    let membership = if let Some(mut membership) = precounted_membership {
        if !removed_paths.is_empty() {
            membership.included.retain(|&entry_index| {
                snapshot.entries.get(entry_index).is_some_and(|entry| {
                    !smart_folder_path_is_removed(
                        &crate::path_key::normalize_keep_drive(&entry.path),
                        &removed_paths,
                    )
                })
            });
        }
        membership
    } else {
        let Some(membership) = evaluate_smart_folder_membership(
            &snapshot,
            &removed_paths,
            matches!(request, crate::rating_sort::ListingOrderRequest::Rating(_)),
            load_ratings,
            load_tags,
            load_local_adjust,
            reused_metadata.as_deref(),
            resources.archive_cache_db.as_deref(),
            false,
            rating_write_generation,
            cancel,
            tx,
        )?
        else {
            return Ok(None);
        };
        membership
    };
    let EvaluatedSmartFolderMembership {
        keys,
        included,
        rating_masks,
        mut ratings,
        mut rating_facts,
        mut rating_read_failed,
        rating_write_generation,
        tags,
        local_adjust,
        converted_archive_paths: converted_archive_paths_for_filter,
    } = membership;

    // A sort-only prepare can reuse its other metadata, but rating order must
    // read current complete facts. The installed membership remains the
    // snapshot's candidate set until an explicit reopen or reload.
    if matches!(request, crate::rating_sort::ListingOrderRequest::Rating(_))
        && rating_facts.is_none()
        && !rating_read_failed
    {
        match crate::rating_db::RatingDb::open_readonly(crate::rating_db::RatingDb::db_path())
            .and_then(|db| db.get_many_complete(&keys, rating_write_generation))
        {
            Ok(facts) => {
                ratings = facts
                    .iter_requested_ratings()
                    .filter(|(_, stars)| *stars > 0)
                    .map(|(key, stars)| (key.to_owned(), stars))
                    .collect();
                rating_facts = Some(facts);
            }
            Err(error) => {
                crate::logger::log(format!("smart_folder: rating sort read failed: {error}"));
                rating_read_failed = true;
            }
        }
    }

    // Aggregate views cannot hydrate per-item state from one folder prefix. Query only the
    // filtered exact keys on this worker; loading each entire metadata DB would duplicate all
    // user edit rows and inflate peak memory for million-item snapshots.
    // Sort-only rebuilds reuse every path-keyed metadata map below.  Building a second
    // `Vec<&str>` for all included rows is therefore pure overhead (about 32 MiB at two million
    // entries on 64-bit targets).  Keep the exact-key batch only for fresh DB reads.
    let included_keys_storage: Option<Vec<&str>> =
        (!reuse_metadata).then(|| included.iter().map(|&index| keys[index].as_str()).collect());
    let included_keys = included_keys_storage.as_deref().unwrap_or_default();
    let all_adjustments = if reuse_metadata {
        reused_metadata
            .as_ref()
            .map(|metadata| metadata.adjustment_by_path.clone())
            .unwrap_or_default()
    } else if resources.load_adjustments {
        crate::adjustment_db::AdjustmentDb::open()
            .map_err(|error| format!("補正 DB を読み込めませんでした: {error}"))?
            .load_page_params_many(&included_keys)
    } else {
        HashMap::new()
    };
    let all_export_crops = if reuse_metadata {
        reused_metadata
            .as_ref()
            .map(|metadata| metadata.export_crop_by_path.clone())
            .unwrap_or_default()
    } else if resources.load_export_crops {
        crate::export_crop::CropDb::open()
            .map_err(|error| format!("切り取り DB を読み込めませんでした: {error}"))?
            .load_many(&included_keys)
    } else {
        HashMap::new()
    };
    let all_view_trims = if reuse_metadata {
        reused_metadata
            .as_ref()
            .map(|metadata| metadata.view_trim_by_path.clone())
            .unwrap_or_default()
    } else if resources.load_view_trims {
        crate::view_trim_db::ViewTrimDb::open()
            .map_err(|error| format!("表示トリミング DB を読み込めませんでした: {error}"))?
            .load_page_overrides_many(&included_keys)
    } else {
        HashMap::new()
    };
    let all_masks = if reuse_metadata {
        reused_metadata
            .as_ref()
            .map(|metadata| metadata.mask_paths.clone())
            .unwrap_or_default()
    } else if resources.load_masks {
        crate::mask_db::MaskDb::open()
            .map_err(|error| format!("消しゴム DB を読み込めませんでした: {error}"))?
            .load_existing_mask_keys(&included_keys)
    } else {
        HashSet::new()
    };
    let all_conceals = if reuse_metadata {
        reused_metadata
            .as_ref()
            .map(|metadata| metadata.conceal_paths.clone())
            .unwrap_or_default()
    } else if resources.load_conceals {
        crate::conceal_db::ConcealDb::open()
            .map_err(|error| format!("隠蔽加工 DB を読み込めませんでした: {error}"))?
            .load_existing_conceal_keys(&included_keys)
    } else {
        HashSet::new()
    };
    let all_comics = if reuse_metadata {
        reused_metadata
            .as_ref()
            .map(|metadata| metadata.comic_paths.clone())
            .unwrap_or_default()
    } else if resources.load_comics {
        crate::comic_db::ComicDb::open()
            .map_err(|error| format!("注釈 DB を読み込めませんでした: {error}"))?
            .load_existing_comic_keys(&included_keys)
    } else {
        HashSet::new()
    };
    drop(included_keys_storage);

    report(SmartFolderPhase::Sorting, 0);
    let grouping = snapshot.definition.grouping;
    let display_order = display_order.normalized();
    let rating_sort_failed = matches!(request, crate::rating_sort::ListingOrderRequest::Rating(_))
        && (rating_read_failed || rating_facts.is_none());
    let effective_request = if rating_sort_failed {
        crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::FileName)
    } else {
        request
    };
    let sort_keys = build_smart_entry_sort_keys_for_request(
        &snapshot.entries,
        &included,
        effective_request,
        rating_facts.as_ref(),
        &display_order,
    );
    let sorted_positions = if resources.membership_only {
        Some((0..included.len()).collect())
    } else {
        super::recursive_snapshot_scan::cancelable_sorted_indices(
            included.len(),
            cancel,
            |a_position, b_position| {
                let a_index = included[a_position];
                let b_index = included[b_position];
                let a = &snapshot.entries[a_index];
                let b = &snapshot.entries[b_index];
                let ak = &sort_keys[a_position];
                let bk = &sort_keys[b_position];
                let within = || compare_smart_entries_for_request(effective_request, a, ak, b, bk);
                ak.display_row
                    .cmp(&bk.display_row)
                    .then_with(|| match grouping {
                        crate::settings::SubfolderExpansionOrder::Flat => within()
                            .then_with(|| a.source_order.cmp(&b.source_order))
                            .then_with(|| {
                                ak.relative_parent.compare_file_name(&bk.relative_parent)
                            }),
                        crate::settings::SubfolderExpansionOrder::FolderGrouped => a
                            .source_order
                            .cmp(&b.source_order)
                            .then_with(|| ak.relative_parent.compare_file_name(&bk.relative_parent))
                            .then_with(within),
                    })
            },
            |completed| report(SmartFolderPhase::Sorting, completed),
        )
    };
    let Some(sorted_positions) = sorted_positions else {
        return Ok(None);
    };

    report(SmartFolderPhase::Building, 0);
    let mut items = Vec::with_capacity(sorted_positions.len());
    let mut image_metas = Vec::with_capacity(sorted_positions.len());
    let mut item_rating_masks = rating_masks
        .as_ref()
        .map(|_| Vec::with_capacity(sorted_positions.len()));
    let mut rating_cache = HashMap::new();
    let mut tags_cache = HashMap::new();
    let mut local_adjust_pages = HashSet::new();
    let mut adjustment_page_params = HashMap::new();
    let mut export_crop_page_settings = HashMap::new();
    let mut view_trim_page_overrides = HashMap::new();
    let mut mask_pages = HashSet::new();
    let mut conceal_pages = HashSet::new();
    let mut comic_pages = HashSet::new();
    let mut resort_ratings_by_path = HashMap::new();
    let mut resort_tags_by_path = HashMap::new();
    let mut resort_local_adjust_paths = HashSet::new();
    for (display_index, included_position) in sorted_positions.into_iter().enumerate() {
        if display_index.is_multiple_of(METADATA_CHUNK_SIZE) {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            report(SmartFolderPhase::Building, display_index);
        }
        let entry_index = included[included_position];
        let entry = &snapshot.entries[entry_index];
        let item = match entry.kind {
            SmartFolderEntryKind::Folder => GridItem::Folder(entry.path.clone()),
            SmartFolderEntryKind::Image => GridItem::Image(entry.path.clone()),
            SmartFolderEntryKind::Video => GridItem::Video(entry.path.clone()),
            SmartFolderEntryKind::Audio => GridItem::Audio(entry.path.clone()),
            SmartFolderEntryKind::Zip => GridItem::ZipFile(entry.path.clone()),
            SmartFolderEntryKind::Pdf => GridItem::PdfFile(entry.path.clone()),
            SmartFolderEntryKind::Archive => {
                let Some(format) = entry
                    .path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .and_then(crate::archive_converter::ArchiveFormat::from_extension)
                else {
                    continue;
                };
                GridItem::ConvertibleArchive {
                    path: entry.path.clone(),
                    format,
                }
            }
        };
        let key = &keys[entry_index];
        items.push(item);
        image_metas.push(Some((entry.mtime, entry.file_size.unwrap_or(0))));
        if let Some(masks) = item_rating_masks.as_mut() {
            masks.push(
                rating_masks
                    .as_ref()
                    .and_then(|all| all.get(entry_index))
                    .copied()
                    .unwrap_or([true; 6]),
            );
        }
        let rating = rating_facts
            .as_ref()
            .map(|facts| facts.value_for_requested(key))
            .or_else(|| resources.rating_write_overlay.get(key).copied())
            .or_else(|| {
                reused_metadata
                    .as_ref()
                    .and_then(|metadata| metadata.ratings_by_path.get(key))
                    .copied()
            })
            .or_else(|| ratings.get(key).copied())
            .filter(|rating| *rating > 0);
        if let Some(rating) = rating {
            rating_cache.insert(display_index, rating);
            resort_ratings_by_path.insert(key.clone(), rating);
        }
        let item_tags = reused_metadata
            .as_ref()
            .and_then(|metadata| metadata.tags_by_path.get(key))
            .or_else(|| tags.get(key))
            .filter(|tags| !tags.is_empty());
        if let Some(item_tags) = item_tags {
            tags_cache.insert(key.clone(), item_tags.clone());
            resort_tags_by_path.insert(key.clone(), item_tags.clone());
        }
        if reused_metadata
            .as_ref()
            .is_some_and(|metadata| metadata.local_adjust_paths.contains(key))
            || local_adjust.contains(key)
        {
            local_adjust_pages.insert(display_index);
            resort_local_adjust_paths.insert(key.clone());
        }
        if let Some(params) = all_adjustments.get(key) {
            adjustment_page_params.insert(display_index, params.clone());
        }
        if let Some(settings) = all_export_crops.get(key) {
            export_crop_page_settings.insert(display_index, *settings);
        }
        if let Some(page_override) = all_view_trims.get(key) {
            view_trim_page_overrides.insert(display_index, *page_override);
        }
        if all_masks.contains(key) {
            mask_pages.insert(display_index);
        }
        if all_conceals.contains(key) {
            conceal_pages.insert(display_index);
        }
        if all_comics.contains(key) {
            comic_pages.insert(display_index);
        }
    }
    let video_items = crate::filename_stack_ui::stack_video_items(&items, &image_metas);
    let folder_pin_map = if reuse_metadata {
        reused_metadata
            .as_ref()
            .map(|metadata| metadata.folder_pin_map.clone())
            .unwrap_or_default()
    } else {
        resources
            .folder_pin_db
            .as_ref()
            .map(|db| db.lookup_many(items.iter().filter_map(GridItem::container_path)))
            .unwrap_or_default()
    };
    let video_pin_db =
        if resources.load_video_pins && (!video_items.is_empty() || !folder_pin_map.is_empty()) {
            Some(
                crate::video_pins::VideoPinDb::open()
                    .map_err(|error| format!("動画ピン DB を読み込めませんでした: {error}"))?,
            )
        } else {
            None
        };
    let video_pin_blobs = video_pin_db
        .as_ref()
        .filter(|_| !video_items.is_empty())
        .map(|db| db.lookup_webps_many(video_items.iter().map(|(_, path, _)| path)))
        .unwrap_or_default();
    let video_folder_pin_seeds = prepare_video_folder_pin_seeds(
        &items,
        &folder_pin_map,
        resources.folder_pin_db.as_deref(),
        resources.folder_thumb_sort,
        resources.folder_thumb_depth,
        video_pin_db.as_ref(),
        cancel,
    );
    let visible_archive_keys: HashSet<String> = items
        .iter()
        .filter_map(|item| match item {
            GridItem::ConvertibleArchive { path, .. } => {
                Some(crate::path_key::normalize_keep_drive(path))
            }
            _ => None,
        })
        .collect();
    let mut converted_archive_cache_paths = converted_archive_paths_for_filter;
    converted_archive_cache_paths.retain(|key, _| visible_archive_keys.contains(key));
    let resort_metadata = if reuse_resort_metadata_unchanged {
        Arc::clone(reused_metadata.as_ref().expect("checked above"))
    } else {
        Arc::new(ReusedSmartFolderMetadata {
            normalized_keys: Arc::clone(&keys),
            included_entry_indices: Arc::new(included.clone()),
            rating_masks: rating_masks.as_ref().map(Arc::clone),
            ratings_by_path: resort_ratings_by_path,
            tags_by_path: resort_tags_by_path,
            local_adjust_paths: resort_local_adjust_paths,
            adjustment_by_path: all_adjustments.clone(),
            export_crop_by_path: all_export_crops.clone(),
            view_trim_by_path: all_view_trims.clone(),
            mask_paths: all_masks.clone(),
            conceal_paths: all_conceals.clone(),
            comic_paths: all_comics.clone(),
            folder_pin_map: folder_pin_map.clone(),
            converted_archive_cache_paths: converted_archive_cache_paths.clone(),
        })
    };
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    let catalog = if let (Some(db), Some(shared_entries)) = (
        resources.reused_catalog_db.as_ref(),
        resources.reused_catalog_entries.as_ref(),
    ) {
        Some(super::subfolder_expansion::PreparedAggregateCatalog {
            db: Arc::clone(db),
            entries: HashMap::new(),
            shared_entries: Some(Arc::clone(shared_entries)),
        })
    } else if !resources.prepare_catalog {
        None
    } else {
        match resources
            .catalog_work
            .open(&smart_folder_synthetic_path(snapshot.definition.id))
        {
            Ok(db) => {
                let db = Arc::new(db);
                let mut entries = db.load_all().unwrap_or_else(|error| {
                    crate::logger::log(format!(
                        "smart_folder: catalog load failed in prepare worker: {error}"
                    ));
                    HashMap::new()
                });
                let had_video_folder_pin_seeds = !video_folder_pin_seeds.is_empty();
                for (seed, webp) in video_folder_pin_seeds {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(None);
                    }
                    if let Some(webp) = webp {
                        let cover = crate::cover_identity::CoverIdentity::Page(
                            crate::adjustment_db::normalize_path(&seed.video_path),
                        );
                        let unchanged = entries.get(&seed.cache_key).is_some_and(|entry| {
                            entry.mtime == seed.mtime
                                && entry.file_size == seed.file_size
                                && entry.jpeg_data == webp
                                && entry.cover == cover
                        });
                        if !unchanged
                            && !matches!(
                                db.save_seeded_folder_bytes(
                                    &seed.cache_key,
                                    seed.mtime,
                                    seed.file_size,
                                    None,
                                    &webp,
                                    &cover,
                                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                                ),
                                Ok(true)
                            )
                        {
                            let _ = db.delete_one(&seed.cache_key);
                        }
                    } else if entries.contains_key(&seed.cache_key) {
                        let _ = db.delete_one(&seed.cache_key);
                    }
                }
                if had_video_folder_pin_seeds {
                    entries = db.load_all().unwrap_or(entries);
                }
                Some(super::subfolder_expansion::PreparedAggregateCatalog {
                    db,
                    entries,
                    shared_entries: None,
                })
            }
            Err(error) => {
                crate::logger::log(format!(
                    "smart_folder: catalog open failed in prepare worker: {error}"
                ));
                None
            }
        }
    };
    let presentation = SmartFolderPresentation {
        file_type_visibility: snapshot.file_type_visibility.clone(),
        folder_thumb_layout: resources.folder_thumb_layout,
        cover_auto_crop_scope: resources.cover_auto_crop_scope.clone(),
        order_request: request,
        display: display_order.normalized(),
        grouping: snapshot.definition.grouping,
    };
    Ok(Some(PreparedSmartFolder {
        snapshot,
        presentation,
        items,
        image_metas,
        video_items,
        metadata: super::subfolder_expansion::PreparedSubfolderMetadata {
            rating_cache,
            tags_cache,
            local_adjust_pages,
            page_edits: None,
            video_pin_blobs,
            folder_pin_map: None,
            aggregate: Some(super::subfolder_expansion::PreparedAggregateMetadata {
                adjustment_page_params,
                export_crop_page_settings,
                view_trim_page_overrides,
                mask_pages,
                conceal_pages,
                comic_pages,
                folder_pin_map,
                converted_archive_cache_paths,
                catalog,
            }),
        },
        resort_metadata,
        item_rating_masks,
        metadata_revision: 0,
        rating_write_generation,
        rating_sort_failed,
        refresh,
        authoritative_rescan,
        authoritative_ignored_tombstones,
        applied_tombstones: removed_paths,
    }))
}

#[allow(clippy::too_many_arguments)]
fn count_smart_folder_results(
    snapshot: SmartFolderSnapshot,
    rating_order: bool,
    metadata_revision: u64,
    rating_write_generation: u64,
    refresh: bool,
    tombstones_at_start: HashSet<String>,
    removed_paths: HashSet<String>,
    load_ratings: bool,
    load_tags: bool,
    load_local_adjust: bool,
    archive_cache_db: Option<Arc<crate::archive_cache::ArchiveCacheDb>>,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<SmartFolderPrepareEvent>,
) -> Result<Option<CountedSmartFolder>, String> {
    let Some(membership) = evaluate_smart_folder_membership(
        &snapshot,
        &removed_paths,
        rating_order,
        load_ratings,
        load_tags,
        load_local_adjust,
        None,
        archive_cache_db.as_deref(),
        false,
        rating_write_generation,
        cancel,
        tx,
    )?
    else {
        return Ok(None);
    };
    let result_count = membership.included.len();
    Ok(Some(CountedSmartFolder {
        snapshot,
        result_count,
        membership,
        metadata_revision,
        refresh,
        tombstones_at_start,
    }))
}

#[allow(clippy::too_many_arguments)]
fn spawn_smart_folder_result_count(
    snapshot: SmartFolderSnapshot,
    rating_order: bool,
    generation: u64,
    metadata_revision: u64,
    rating_write_generation: u64,
    refresh: bool,
    tombstones_at_start: HashSet<String>,
    removed_paths: HashSet<String>,
    load_ratings: bool,
    load_tags: bool,
    load_local_adjust: bool,
    archive_cache_db: Option<Arc<crate::archive_cache::ArchiveCacheDb>>,
) -> Result<SmartFolderPreparePending, String> {
    let definition_id = snapshot.definition.id;
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("smart-folder-result-count".into())
        .spawn(move || {
            let started = Instant::now();
            let event = match count_smart_folder_results(
                snapshot,
                rating_order,
                metadata_revision,
                rating_write_generation,
                refresh,
                tombstones_at_start,
                removed_paths,
                load_ratings,
                load_tags,
                load_local_adjust,
                archive_cache_db,
                &cancel_worker,
                &tx,
            ) {
                Ok(Some(counted)) if !cancel_worker.load(Ordering::Relaxed) => {
                    SmartFolderPrepareEvent::Counted(Box::new(counted))
                }
                Ok(_) => SmartFolderPrepareEvent::Cancelled,
                Err(message) => SmartFolderPrepareEvent::Error(message),
            };
            if crate::perf::is_enabled() {
                let (status, items) = match &event {
                    SmartFolderPrepareEvent::Counted(counted) => ("done", counted.result_count),
                    SmartFolderPrepareEvent::Cancelled => ("cancelled", 0),
                    SmartFolderPrepareEvent::Error(_) => ("error", 0),
                    SmartFolderPrepareEvent::Progress(_) => ("progress", 0),
                    SmartFolderPrepareEvent::Done(prepared) => ("prepared", prepared.items.len()),
                };
                crate::perf::event(
                    "smart_folder",
                    "result_count_end",
                    None,
                    generation,
                    &[
                        ("status", serde_json::Value::from(status)),
                        ("items", serde_json::Value::from(items)),
                        (
                            "ms",
                            serde_json::Value::from(started.elapsed().as_secs_f64() * 1000.0),
                        ),
                    ],
                );
            }
            let _ = tx.send(event);
        })
        .map_err(|error| format!("スマートフォルダの件数確認を開始できませんでした: {error}"))?;
    Ok(SmartFolderPreparePending {
        definition_id,
        generation,
        cancel,
        rx,
    })
}

fn spawn_smart_folder_prepare(
    snapshot: SmartFolderSnapshot,
    request: crate::rating_sort::ListingOrderRequest,
    rating_write_generation: u64,
    display_order: crate::settings::GridDisplayOrder,
    generation: u64,
    metadata_revision: u64,
    refresh: bool,
    authoritative_rescan: bool,
    authoritative_ignored_tombstones: HashSet<String>,
    removed_paths: HashSet<String>,
    load_ratings: bool,
    load_tags: bool,
    load_local_adjust: bool,
    precounted_membership: Option<EvaluatedSmartFolderMembership>,
    reused_metadata: Option<Arc<ReusedSmartFolderMetadata>>,
    resources: SmartFolderPrepareResources,
) -> Result<SmartFolderPreparePending, String> {
    let definition_id = snapshot.definition.id;
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("smart-folder-prepare".into())
        .spawn(move || {
            let started = Instant::now();
            let event = match prepare_smart_folder(
                snapshot,
                request,
                rating_write_generation,
                display_order,
                refresh,
                authoritative_rescan,
                authoritative_ignored_tombstones,
                removed_paths,
                load_ratings,
                load_tags,
                load_local_adjust,
                precounted_membership,
                reused_metadata,
                resources,
                &cancel_worker,
                &tx,
            ) {
                Ok(Some(mut prepared)) if !cancel_worker.load(Ordering::Relaxed) => {
                    prepared.metadata_revision = metadata_revision;
                    SmartFolderPrepareEvent::Done(Box::new(prepared))
                }
                Ok(_) => SmartFolderPrepareEvent::Cancelled,
                Err(message) => SmartFolderPrepareEvent::Error(message),
            };
            if crate::perf::is_enabled() {
                let (status, items) = match &event {
                    SmartFolderPrepareEvent::Done(prepared) => ("done", prepared.items.len()),
                    SmartFolderPrepareEvent::Counted(counted) => ("counted", counted.result_count),
                    SmartFolderPrepareEvent::Cancelled => ("cancelled", 0),
                    SmartFolderPrepareEvent::Error(_) => ("error", 0),
                    SmartFolderPrepareEvent::Progress(_) => ("progress", 0),
                };
                crate::perf::event(
                    "smart_folder",
                    "prepare_end",
                    None,
                    generation,
                    &[
                        ("status", serde_json::Value::from(status)),
                        ("items", serde_json::Value::from(items)),
                        (
                            "ms",
                            serde_json::Value::from(started.elapsed().as_secs_f64() * 1000.0),
                        ),
                    ],
                );
            }
            let _ = tx.send(event);
        })
        .map_err(|error| format!("スマートフォルダの表示準備を開始できませんでした: {error}"))?;
    Ok(SmartFolderPreparePending {
        definition_id,
        generation,
        cancel,
        rx,
    })
}

fn smart_folder_scan_rules_match(
    left: &crate::settings::SmartFolderDefinition,
    right: &crate::settings::SmartFolderDefinition,
) -> bool {
    left.id == right.id && left.rules == right.rules
}

fn smart_folder_prepared_definition_matches(
    left: &crate::settings::SmartFolderDefinition,
    right: &crate::settings::SmartFolderDefinition,
) -> bool {
    left.id == right.id && left.rules == right.rules && left.grouping == right.grouping
}

fn adopt_smart_folder_presentation(
    target: &mut crate::settings::SmartFolderDefinition,
    current: &crate::settings::SmartFolderDefinition,
) {
    target.name.clone_from(&current.name);
    target.grouping = current.grouping;
}

fn remove_paths_from_smart_folder_snapshot(
    snapshot: &mut SmartFolderSnapshot,
    removed: &HashSet<String>,
) -> bool {
    let before = snapshot.entries.len();
    Arc::make_mut(&mut snapshot.entries).retain(|entry| {
        !smart_folder_path_is_removed(&crate::path_key::normalize_keep_drive(&entry.path), removed)
    });
    snapshot
        .video_thumb_overrides
        .retain(|video_key, image_path| {
            !smart_folder_path_is_removed(video_key, removed)
                && !smart_folder_path_is_removed(
                    &crate::path_key::normalize_keep_drive(image_path),
                    removed,
                )
        });
    let changed = snapshot.entries.len() != before;
    if changed {
        snapshot.diag.containers_found = snapshot.entries.len();
    }
    changed
}

fn smart_folder_path_is_removed(path_key: &str, removed: &HashSet<String>) -> bool {
    removed.iter().any(|root| {
        path_key == root
            || path_key
                .strip_prefix(root)
                .is_some_and(|rest| rest.starts_with('/') || rest.starts_with("::"))
    })
}

fn smart_folder_tombstones_after_scan_start(
    current: &HashSet<String>,
    at_scan_start: &HashSet<String>,
) -> HashSet<String> {
    current.difference(at_scan_start).cloned().collect()
}

/// prepare worker と共有していない snapshot なら tombstone を実体へ反映し、
/// その世代の削除記録を解放できる状態にする。
fn compact_smart_folder_tombstones_if_unique(
    snapshot: &mut SmartFolderSnapshot,
    tombstones: &mut HashSet<String>,
) -> bool {
    if tombstones.is_empty() || Arc::strong_count(&snapshot.entries) != 1 {
        return false;
    }
    remove_paths_from_smart_folder_snapshot(snapshot, tombstones);
    tombstones.clear();
    true
}

#[derive(Clone, Copy)]
pub(crate) enum SmartFolderMetadataDependency {
    Rating,
    Tags,
    Edits,
    Bookmarks,
}

fn smart_folder_definition_uses_metadata(
    definition: &crate::settings::SmartFolderDefinition,
    dependency: SmartFolderMetadataDependency,
) -> bool {
    definition.rules.iter().any(|rule| match dependency {
        SmartFolderMetadataDependency::Rating => {
            rule.enabled
                && (rule.filter.ratings != [true; 6]
                    || rule.filter.edits.iter().any(|flag| {
                        matches!(
                            flag,
                            crate::settings::FacetEditFlag::Rated
                                | crate::settings::FacetEditFlag::Unrated
                        )
                    }))
        }
        SmartFolderMetadataDependency::Tags => {
            !rule.filter.tags.is_empty()
                || rule.filter.include_untagged
                || rule.filter.edits.iter().any(|flag| {
                    matches!(
                        flag,
                        crate::settings::FacetEditFlag::Tagged
                            | crate::settings::FacetEditFlag::Untagged
                    )
                })
        }
        SmartFolderMetadataDependency::Edits => rule.filter.edits.iter().any(|flag| {
            matches!(
                flag,
                crate::settings::FacetEditFlag::Adjustment
                    | crate::settings::FacetEditFlag::AiAdjustment
                    | crate::settings::FacetEditFlag::LocalAdjustment
                    | crate::settings::FacetEditFlag::Mask
                    | crate::settings::FacetEditFlag::Conceal
                    | crate::settings::FacetEditFlag::Annotation
                    | crate::settings::FacetEditFlag::Rotation
            )
        }),
        SmartFolderMetadataDependency::Bookmarks => rule.filter.edits.iter().any(|flag| {
            matches!(
                flag,
                crate::settings::FacetEditFlag::Bookmarked
                    | crate::settings::FacetEditFlag::Unbookmarked
            )
        }),
    })
}

fn smart_folder_definition_needs_result_count(
    definition: &crate::settings::SmartFolderDefinition,
) -> bool {
    definition.rules.iter().any(|rule| {
        rule.enabled
            && (rule.filter.ratings != [true; 6]
                || !rule.filter.tags.is_empty()
                || rule.filter.include_untagged
                || !rule.filter.edits.is_empty())
    })
}

/// remote IPC がスマートフォルダの既存 scan / metadata filter / sort を再利用するための
/// 読み出し専用 read model。絶対 path はこの crate 内だけで保持し、IPC 化する前に
/// `remote_ipc::path_guard` のお気に入り境界へ写像する。
#[derive(Clone, Debug)]
pub(crate) struct RemoteSmartFolderEntry {
    pub(crate) path: PathBuf,
    pub(crate) kind: SmartFolderEntryKind,
    pub(crate) rating: Option<u8>,
}

/// UI の `open_smart_folder` と同じ候補走査・保存条件評価・表示順を、IPC worker 上で
/// 同期的に最後まで構築する。UI thread からは呼ばない。
pub(crate) fn build_remote_smart_folder_entries(
    settings: &crate::settings::Settings,
    definition: crate::settings::SmartFolderDefinition,
) -> Result<Vec<RemoteSmartFolderEntry>, String> {
    if active_rules(&definition).is_empty() {
        return Ok(Vec::new());
    }
    let cancel = AtomicBool::new(false);
    let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(
        settings.indexer_speed_profile.io_permits().max(1),
    );
    let (scan_tx, _scan_rx) = mpsc::channel();
    let scanned = scan_smart_folder(
        definition,
        SmartFolderScanOptions::from(settings),
        &cancel,
        &io_sem,
        &scan_tx,
    )
    .ok_or_else(|| "スマートフォルダの走査が中断されました".to_owned())?;
    let snapshot = scanned.snapshot;
    let request = without_lazy_metric_request(
        crate::rating_sort::ListingOrderRequest::from_settings(settings),
    );
    let rating_order = matches!(request, crate::rating_sort::ListingOrderRequest::Rating(_));
    let load_ratings = rating_order
        || smart_folder_definition_uses_metadata(
            &snapshot.definition,
            SmartFolderMetadataDependency::Rating,
        );
    let load_tags = smart_folder_definition_uses_metadata(
        &snapshot.definition,
        SmartFolderMetadataDependency::Tags,
    );
    let load_local_adjust = smart_folder_definition_uses_metadata(
        &snapshot.definition,
        SmartFolderMetadataDependency::Edits,
    );
    let (prepare_tx, _prepare_rx) = mpsc::channel();
    let archive_cache = if crate::archive_cache::db_path()
        .try_exists()
        .unwrap_or(false)
    {
        crate::archive_cache::ArchiveCacheDb::open_readonly().ok()
    } else {
        None
    };
    let membership = evaluate_smart_folder_membership(
        &snapshot,
        &HashSet::new(),
        rating_order,
        load_ratings,
        load_tags,
        load_local_adjust,
        None,
        archive_cache.as_ref(),
        true,
        0,
        &cancel,
        &prepare_tx,
    )?
    .ok_or_else(|| "スマートフォルダの評価が中断されました".to_owned())?;

    let display_order = settings.grid_display_order.normalized();
    let grouping = snapshot.definition.grouping;
    if rating_order && (membership.rating_read_failed || membership.rating_facts.is_none()) {
        return Err("評価順の読み込みに失敗しました".to_owned());
    }
    let sort_keys = build_smart_entry_sort_keys_for_request(
        &snapshot.entries,
        &membership.included,
        request,
        membership.rating_facts.as_ref(),
        &display_order,
    );
    let sorted_positions = super::recursive_snapshot_scan::cancelable_sorted_indices(
        membership.included.len(),
        &cancel,
        |a_position, b_position| {
            let a = &snapshot.entries[membership.included[a_position]];
            let b = &snapshot.entries[membership.included[b_position]];
            let ak = &sort_keys[a_position];
            let bk = &sort_keys[b_position];
            let within = || compare_smart_entries_for_request(request, a, ak, b, bk);
            ak.display_row
                .cmp(&bk.display_row)
                .then_with(|| match grouping {
                    crate::settings::SubfolderExpansionOrder::Flat => within()
                        .then_with(|| a.source_order.cmp(&b.source_order))
                        .then_with(|| ak.relative_parent.compare_file_name(&bk.relative_parent)),
                    crate::settings::SubfolderExpansionOrder::FolderGrouped => a
                        .source_order
                        .cmp(&b.source_order)
                        .then_with(|| ak.relative_parent.compare_file_name(&bk.relative_parent))
                        .then_with(within),
                })
        },
        |_| {},
    )
    .ok_or_else(|| "スマートフォルダの並べ替えが中断されました".to_owned())?;

    Ok(sorted_positions
        .into_iter()
        .map(|position| {
            let entry_index = membership.included[position];
            let entry = &snapshot.entries[entry_index];
            RemoteSmartFolderEntry {
                path: entry.path.clone(),
                kind: entry.kind,
                rating: membership
                    .ratings
                    .get(&membership.keys[entry_index])
                    .copied(),
            }
        })
        .collect())
}

impl App {
    /// Move final drops for million-item smart-folder data away from the UI thread.
    ///
    /// The channel handoff is deliberate: if thread creation fails, the closure (and everything
    /// it captured) is destroyed by `Builder::spawn` on the caller.  Keeping the heavy values out
    /// of the closure until spawn succeeds prevents that failure path from recreating the stall.
    pub(crate) fn retire_smart_folder_payloads(
        &mut self,
        values: impl IntoIterator<Item = RetiredSmartFolderPayload>,
    ) {
        let mut retired = std::mem::take(&mut self.smart_folder_retired_payloads);
        retired.extend(values);
        if retired.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel::<Vec<RetiredSmartFolderPayload>>();
        match std::thread::Builder::new()
            .name("smart-folder-payload-drop".into())
            .spawn(move || {
                if let Ok(retired) = rx.recv() {
                    drop(retired);
                }
            }) {
            Ok(_thread) => {
                if let Err(error) = tx.send(retired) {
                    self.smart_folder_retired_payloads = error.0;
                }
            }
            Err(error) => {
                crate::logger::log(format!(
                    "smart_folder: failed to spawn payload drop worker; defer until next boundary: {error}"
                ));
                self.smart_folder_retired_payloads = retired;
            }
        }
    }

    fn retire_prepared_smart_folder(&mut self, prepared: PreparedSmartFolder) {
        self.retire_smart_folder_payloads(std::iter::once(
            Box::new(prepared) as RetiredSmartFolderPayload
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn retire_prepared_smart_folder_install_payload(
        &mut self,
        items: Vec<GridItem>,
        image_metas: Vec<Option<(i64, i64)>>,
        video_items: Vec<(usize, PathBuf, u64)>,
        metadata: super::subfolder_expansion::PreparedSubfolderMetadata,
        resort_metadata: Arc<ReusedSmartFolderMetadata>,
        applied_tombstones: HashSet<String>,
    ) {
        // These fields may collectively own several million rows. The tuple is intentionally
        // opaque: after a retry decision only its destructor is meaningful.
        let payload = Box::new((
            items,
            image_metas,
            video_items,
            metadata,
            resort_metadata,
            applied_tombstones,
        )) as RetiredSmartFolderPayload;
        self.retire_smart_folder_payloads(std::iter::once(payload));
    }

    /// Reject an in-flight prepare after a path-keyed metadata write. An installed session is a
    /// deliberately frozen result: direct cell state may still update, but membership/order and
    /// its reusable metadata remain unchanged until an explicit reopen.
    pub(crate) fn invalidate_smart_folder_resort_metadata(&mut self) {
        self.page_edit_revision = self.page_edit_revision.wrapping_add(1);
        if self.top_level_grid_view.smart_folder_session().is_some() {
            return;
        }
        self.smart_folder_metadata_revision = self.smart_folder_metadata_revision.wrapping_add(1);
    }

    /// A smart-folder scan/prepare owns the top-level grid.  Search modes and Snapshot Lock own
    /// the same surface, so they must be retired before a smart-folder generation is started.
    ///
    /// Search close is intentionally allowed to restore its saved origin first.  That restored
    /// real/synthetic location becomes the smart folder's history/return origin; the later smart
    /// install remains the only operation that replaces the grid.
    fn close_transient_views_before_smart_folder(
        &mut self,
    ) -> super::top_level_grid_view::TopLevelGridRestore {
        let mut return_context = self
            .current_top_level_restore_snapshot()
            .unwrap_or(super::top_level_grid_view::TopLevelGridRestore::Unavailable);
        if self.is_snapshot_active() {
            if let Some(snapshot_origin) = self.dismiss_snapshot_without_restore() {
                return_context = snapshot_origin;
            }
        }
        if self.favsearch.active {
            return_context = self.dismiss_favsearch_without_restore();
        }
        if self.global_search.active {
            return_context = self.dismiss_global_search_without_restore();
        }
        if self.tag_view.active {
            return_context = self.dismiss_tag_view_without_restore();
        }
        if self.show_search_bar {
            self.show_search_bar = false;
            self.clear_search_draft_on_end(crate::ui_pinned_search::PinnedSearchKind::Local);
            self.search_filter = None;
            self.search_filter_origin_folder = None;
            self.search_has_focus = false;
            self.search_tag_bridge.clear();
            self.cancel_search_pending();
            self.rebuild_visible_indices();
        }
        self.cancel_pending_folder_nav();
        return_context
    }

    fn smart_folder_has_conflicting_top_level_view(&self) -> bool {
        self.is_snapshot_active()
            // Ctrl+F is an in-view filter once a smart grid is installed. Other search modes
            // replace the grid, while Ctrl+F keeps it and is re-applied after a prepare.
            || (self.show_search_bar
                && !self.items_are_smart_folder_view
                && self.smart_folder_local_search_reapply.is_none())
            || self.favsearch.active
            || self.global_search.active
            || self.tag_view.active
    }

    /// Search entry points call this before they start their own asynchronous work.  The poll-side
    /// invariant below is the final guard, but cancelling here avoids wasting I/O until it notices.
    pub(crate) fn take_smart_folder_origin_for_search_entry(
        &mut self,
    ) -> Option<super::top_level_grid_view::TopLevelGridOrigin> {
        let staged_search_return = self
            .smart_folder_transition
            .as_ref()
            .filter(|transition| {
                self.projected_viewer_context_id() == self.viewer_context_main()
                    && self.main_list_navigation_is_current(&transition.navigation)
                    && matches!(
                        transition.navigation.history,
                        super::MainHistoryOperation::Restore { .. }
                    )
            })
            .map(|transition| {
                if let super::MainListRestoreDestination::Origin(origin) =
                    &transition.navigation.destination
                {
                    return (**origin).clone();
                }
                let state = match &transition.target {
                    SmartFolderTransitionTarget::Root(state)
                    | SmartFolderTransitionTarget::Child { state, .. } => state.clone(),
                };
                let route = match &transition.navigation.history {
                    super::MainHistoryOperation::Restore { route: Some(route) } => route.clone(),
                    _ => self.facet_navigation.route().clone(),
                };
                super::top_level_grid_view::TopLevelGridOrigin {
                    restore: super::top_level_grid_view::TopLevelGridRestore::SmartFolder(
                        self.smart_folder_restore_snapshot(state),
                    ),
                    route,
                }
            });
        let origin = self.smart_folder_open_origin.take();
        // A search-to-Smart return is still offscreen here. The next search inherits that typed
        // destination, while the abandoned request itself must not install over the new results.
        self.retire_staged_smart_navigation_for_independent_intent();
        self.cancel_smart_folder_pending();
        staged_search_return.or_else(|| {
            origin.map(|origin| super::top_level_grid_view::TopLevelGridOrigin {
                restore: (*origin).into_prior(),
                route: self.facet_navigation.route().clone(),
            })
        })
    }

    pub(crate) fn schedule_current_smart_folder_metadata_refresh(
        &mut self,
        dependency: SmartFolderMetadataDependency,
    ) {
        if matches!(dependency, SmartFolderMetadataDependency::Rating) {
            // Rating writes are published into each context without replacing
            // the resident root or rejecting an in-flight prepared order.
            return;
        }
        // Even when this metadata kind is not part of the definition's filter, the prepared grid
        // owns badges/adjustments/crops/pins that a later sort would otherwise roll back.
        self.invalidate_smart_folder_resort_metadata();
        if self.top_level_grid_view.smart_folder_session().is_some() {
            self.smart_folder_metadata_refresh_due = None;
            return;
        }
        // `current_smart_folder_id` belongs to the main aggregate view even while a detached
        // fullscreen context is temporarily mounted. Remember the invalidation globally and
        // apply it after the main context is restored instead of losing detached edits.
        let relevant = self
            .current_smart_folder_id
            .and_then(|id| {
                self.settings
                    .smart_folders
                    .iter()
                    .find(|definition| definition.id == id)
            })
            .is_some_and(|definition| {
                smart_folder_definition_uses_metadata(definition, dependency)
            });
        if relevant {
            self.smart_folder_metadata_refresh_due =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(250));
        }
    }

    pub(crate) fn poll_smart_folder_metadata_refresh(&mut self, ctx: &egui::Context) {
        let Some(due) = self.smart_folder_metadata_refresh_due else {
            return;
        };
        if self.top_level_grid_view.smart_folder_session().is_some() {
            self.smart_folder_metadata_refresh_due = None;
            return;
        }
        if !self.items_are_smart_folder_view {
            self.smart_folder_metadata_refresh_due = None;
            return;
        }
        let now = std::time::Instant::now();
        if now < due {
            ctx.request_repaint_after(due.saturating_duration_since(now));
            return;
        }
        if self.smart_folder_pending.is_some()
            || self.smart_folder_prepare_pending.is_some()
            || self.smart_folder_confirm_pending.is_some()
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        self.smart_folder_metadata_refresh_due = None;
    }

    #[cfg(test)]
    pub(crate) fn open_smart_folder(&mut self, definition_id: uuid::Uuid, refresh: bool) {
        self.open_smart_folder_staged(definition_id, refresh);
    }

    /// Legacy fixtures without a reason use the conservative Reload default.
    #[cfg(test)]
    pub(crate) fn open_smart_folder_staged(&mut self, definition_id: uuid::Uuid, refresh: bool) {
        self.open_smart_folder_staged_with_cause(
            definition_id,
            refresh,
            super::AutoAspectResetCause::Reload,
        );
    }

    /// Selection owners distinguish reselecting the visible root from entering it from a child,
    /// another surface, or another definition. The scan's refresh flag is independent.
    pub(super) fn smart_folder_selection_auto_aspect_reset_cause(
        &self,
        definition_id: uuid::Uuid,
    ) -> super::AutoAspectResetCause {
        if self
            .top_level_grid_view
            .smart_folder()
            .is_some_and(|state| {
                state.definition_id == definition_id
                    && matches!(
                        state.position,
                        super::top_level_grid_view::SmartFolderPosition::Root
                    )
            })
        {
            super::AutoAspectResetCause::Reload
        } else {
            super::AutoAspectResetCause::Navigation
        }
    }

    /// A user selection keeps scan refresh and history separate from the reset reason.
    pub(crate) fn open_smart_folder_from_navigation(
        &mut self,
        definition_id: uuid::Uuid,
        refresh: bool,
    ) {
        let cause = self.smart_folder_selection_auto_aspect_reset_cause(definition_id);
        self.open_smart_folder_staged_with_cause(definition_id, refresh, cause);
    }

    pub(crate) fn open_smart_folder_staged_with_cause(
        &mut self,
        definition_id: uuid::Uuid,
        refresh: bool,
        cause: super::AutoAspectResetCause,
    ) {
        let _ = self.begin_smart_folder_staged_with_cause(definition_id, refresh, cause);
    }

    #[cfg(test)]
    pub(crate) fn begin_smart_folder_staged(
        &mut self,
        definition_id: uuid::Uuid,
        refresh: bool,
    ) -> Option<u64> {
        self.begin_smart_folder_staged_with_cause(
            definition_id,
            refresh,
            super::AutoAspectResetCause::Reload,
        )
    }

    pub(crate) fn begin_smart_folder_staged_with_cause(
        &mut self,
        definition_id: uuid::Uuid,
        refresh: bool,
        cause: super::AutoAspectResetCause,
    ) -> Option<u64> {
        self.open_smart_folder_staged_with_intent(
            definition_id,
            refresh,
            SmartTransitionIntent::Direct {
                origin: self.capture_top_level_origin().map(Box::new),
            },
            cause,
        )
    }

    pub(crate) fn refresh_smart_folder_staged(&mut self, definition_id: uuid::Uuid) -> Option<u64> {
        self.open_smart_folder_staged_with_intent(
            definition_id,
            true,
            SmartTransitionIntent::Refresh,
            super::AutoAspectResetCause::Reload,
        )
    }

    fn open_smart_folder_staged_with_intent(
        &mut self,
        definition_id: uuid::Uuid,
        refresh: bool,
        intent: SmartTransitionIntent,
        cause: super::AutoAspectResetCause,
    ) -> Option<u64> {
        if matches!(&intent, SmartTransitionIntent::Direct { .. })
            && self.document_open_modal_admission_blocked()
        {
            self.record_document_open_modal_refusal("smart_folder_navigation");
            return None;
        }
        let Some(definition) = self
            .settings
            .smart_folders
            .iter()
            .find(|definition| definition.id == definition_id)
            .cloned()
        else {
            self.show_feedback_warning("スマートフォルダが見つかりません".into());
            return None;
        };
        if active_rules(&definition).is_empty() {
            self.show_feedback_warning("表示条件を追加してください".into());
            self.open_smart_folder_manager(Some(definition_id));
            return None;
        }
        let navigation = self.capture_smart_list_navigation_with_cause(&intent, cause);
        match self.begin_smart_folder_transition_root(
            definition.clone(),
            refresh,
            intent,
            SmartFolderTransitionTarget::Root(
                super::top_level_grid_view::SmartFolderViewState::root(definition_id, Vec::new()),
            ),
            navigation,
        ) {
            Ok(request_id) => {
                self.show_feedback_toast(format!(
                    "スマートフォルダ「{}」を走査中",
                    definition.name
                ));
                Some(request_id)
            }
            Err(message) => {
                self.show_feedback_warning(message);
                None
            }
        }
    }

    pub(crate) fn smart_folder_busy(&self) -> bool {
        self.smart_folder_transition.is_some()
            || self.smart_folder_pending.is_some()
            || self.smart_folder_prepare_pending.is_some()
            || self.smart_folder_confirm_pending.is_some()
    }

    /// テスト専用: snapshot から prepare 済み状態を組み立てるセットアップ helper。
    ///
    /// production はセッション復帰で prepare をやり直さなくなったため、この既定引数の
    /// 入口を呼ぶ経路は残っていない (`start_smart_folder_prepare_inner` を各文脈が
    /// 直接呼ぶ)。`_inner` は private なので tests から直接は呼べず、この薄い wrapper を
    /// `#[cfg(test)]` で残す。**production から呼びたくなったら、それは
    /// 「セッションを無視して prepare し直している」合図なので、まず §2.3 の方針を確認する。**
    #[cfg(test)]
    pub(crate) fn start_smart_folder_prepare(
        &mut self,
        snapshot: SmartFolderSnapshot,
        refresh: bool,
    ) {
        self.start_smart_folder_prepare_inner(snapshot, refresh, false, HashSet::new(), None, None);
    }

    /// Start preparing a snapshot that has just been produced by a successful filesystem scan.
    /// Unlike a resort/re-filter of a cached snapshot, this generation is authoritative: paths
    /// recreated after an earlier delete may reappear, but old tombstones are retired only after
    /// the prepared snapshot is actually accepted and installed.
    fn start_smart_folder_prepare_after_scan(
        &mut self,
        snapshot: SmartFolderSnapshot,
        refresh: bool,
        tombstones_at_start: HashSet<String>,
    ) {
        self.start_smart_folder_prepare_inner(
            snapshot,
            refresh,
            true,
            tombstones_at_start,
            None,
            None,
        );
    }

    fn start_smart_folder_prepare_after_count(
        &mut self,
        snapshot: SmartFolderSnapshot,
        refresh: bool,
        tombstones_at_start: HashSet<String>,
        membership: EvaluatedSmartFolderMembership,
    ) {
        self.start_smart_folder_prepare_inner(
            snapshot,
            refresh,
            true,
            tombstones_at_start,
            Some(membership),
            None,
        );
    }

    fn start_smart_folder_result_count_after_scan(
        &mut self,
        snapshot: SmartFolderSnapshot,
        refresh: bool,
        tombstones_at_start: HashSet<String>,
    ) {
        let retired =
            cancelled_smart_folder_payloads(None, self.smart_folder_prepare_pending.take(), None);
        self.retire_smart_folder_payloads(retired);
        let generation = self.smart_folder_generation;
        let definition_id = snapshot.definition.id;
        let current_tombstones = self
            .smart_folder_removed_paths
            .get(&definition_id)
            .cloned()
            .unwrap_or_default();
        let removed_paths =
            smart_folder_tombstones_after_scan_start(&current_tombstones, &tombstones_at_start);
        match spawn_smart_folder_result_count(
            snapshot,
            matches!(
                without_lazy_metric_request(
                    crate::rating_sort::ListingOrderRequest::from_settings(&self.settings)
                ),
                crate::rating_sort::ListingOrderRequest::Rating(_)
            ),
            generation,
            self.smart_folder_metadata_revision,
            self.rating_session_write_generation,
            refresh,
            tombstones_at_start,
            removed_paths,
            self.rating_db.is_some(),
            self.tags_db.is_some(),
            self.local_adjust_db.is_some(),
            self.archive_cache_db.clone(),
        ) {
            Ok(pending) => {
                self.smart_folder_progress = Some(SmartFolderProgress {
                    phase: SmartFolderPhase::Filtering,
                    ..SmartFolderProgress::default()
                });
                self.smart_folder_prepare_pending = Some(pending);
            }
            Err(message) => {
                self.show_feedback_warning(message);
                self.restore_pending_smart_folder_origin();
            }
        }
    }

    fn start_smart_folder_prepare_inner(
        &mut self,
        snapshot: SmartFolderSnapshot,
        refresh: bool,
        authoritative_rescan: bool,
        authoritative_ignored_tombstones: HashSet<String>,
        precounted_membership: Option<EvaluatedSmartFolderMembership>,
        reused_metadata: Option<Arc<ReusedSmartFolderMetadata>>,
    ) {
        if snapshot.file_type_visibility != self.settings.file_type_visibility {
            let _ = self.refresh_smart_folder_staged(snapshot.definition.id);
            return;
        }
        // Keep the search over the still-visible list alive. Capture its latest
        // submission only at adoption, after all reprepare/rejection checks.
        let retired =
            cancelled_smart_folder_payloads(None, self.smart_folder_prepare_pending.take(), None);
        self.retire_smart_folder_payloads(retired);
        let is_sort_only = reused_metadata.is_some();
        let reused_catalog_db = is_sort_only
            .then(|| self.current_color_catalog.clone())
            .flatten();
        let reused_catalog_entries = is_sort_only
            .then(|| self.current_color_cache_map.clone())
            .flatten();
        let generation = self.smart_folder_generation;
        let definition_id = snapshot.definition.id;
        let current_tombstones = self
            .smart_folder_removed_paths
            .get(&definition_id)
            .cloned()
            .unwrap_or_default();
        let applied_tombstones = if authoritative_rescan {
            smart_folder_tombstones_after_scan_start(
                &current_tombstones,
                &authoritative_ignored_tombstones,
            )
        } else {
            current_tombstones
        };
        match spawn_smart_folder_prepare(
            snapshot,
            without_lazy_metric_request(crate::rating_sort::ListingOrderRequest::from_settings(
                &self.settings,
            )),
            self.rating_session_write_generation,
            self.settings.grid_display_order.clone(),
            generation,
            self.smart_folder_metadata_revision,
            refresh,
            authoritative_rescan,
            authoritative_ignored_tombstones,
            applied_tombstones,
            self.rating_db.is_some(),
            self.tags_db.is_some(),
            self.local_adjust_db.is_some(),
            precounted_membership,
            reused_metadata,
            SmartFolderPrepareResources {
                catalog_work: crate::catalog::CatalogWork::default(),
                membership_only: false,
                prepare_catalog: !is_sort_only,
                rating_write_overlay: self
                    .rating_session_writes
                    .iter()
                    .map(|(key, write)| (key.clone(), write.stars))
                    .collect(),
                load_adjustments: self.adjustment_db.is_some(),
                load_export_crops: self.export_crop_db.is_some(),
                load_view_trims: self.view_trim_db.is_some(),
                load_masks: self.mask_db.is_some(),
                load_conceals: self.conceal_db.is_some(),
                load_comics: self.comic_db.is_some(),
                // Existing generation catalog entries already contain completed video/pinned
                // thumbnails.  Sort-only rebuilds reuse that catalog and need no video-pin DB.
                load_video_pins: !is_sort_only && self.video_pin_db.is_some(),
                folder_thumb_sort: self.settings.folder_thumb_sort,
                folder_thumb_depth: self.settings.folder_thumb_depth,
                folder_thumb_layout: self.settings.folder_thumb_layout,
                cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::from_settings(
                    &self.settings,
                ),
                folder_pin_db: self.folder_thumb_pin_db.clone(),
                archive_cache_db: self.archive_cache_db.clone(),
                reused_catalog_db,
                reused_catalog_entries,
            },
        ) {
            Ok(pending) => {
                self.smart_folder_progress = Some(SmartFolderProgress {
                    phase: SmartFolderPhase::Filtering,
                    ..SmartFolderProgress::default()
                });
                self.smart_folder_prepare_pending = Some(pending);
            }
            Err(message) => self.show_feedback_warning(message),
        }
    }

    pub(crate) fn cancel_smart_folder_pending(&mut self) {
        let scan_pending = self.smart_folder_pending.is_some();
        let prepare_pending = self.smart_folder_prepare_pending.is_some();
        let retired = cancelled_smart_folder_payloads(
            self.smart_folder_pending.take(),
            self.smart_folder_prepare_pending.take(),
            self.smart_folder_confirm_pending.take(),
        );
        self.retire_smart_folder_payloads(retired);
        self.smart_folder_progress = None;
        self.smart_folder_local_search_reapply = None;
        // Cancellation owns only these workers. History suppression belongs to the
        // typed navigation adoption, including an empty A/B slot's Drive-list move.
        if crate::perf::is_enabled() && (scan_pending || prepare_pending) {
            crate::perf::event(
                "smart_folder",
                "cancel",
                None,
                self.smart_folder_generation,
                &[
                    ("scan_pending", serde_json::Value::from(scan_pending)),
                    ("prepare_pending", serde_json::Value::from(prepare_pending)),
                ],
            );
        }
    }

    pub(crate) fn cancel_smart_folder_pending_and_restore_origin(&mut self) {
        // A staged request has not changed the source surface, so cancellation retires only its
        // offscreen workers and leaves the visible owner and history untouched.
        self.retire_smart_folder_transition(
            crate::ui_dialogs::epub_convert::EpubConvertExit::Abort,
        );
        let origin = self.smart_folder_open_origin.take();
        self.cancel_smart_folder_pending();
        self.restore_cancelled_smart_folder_origin(origin);
        self.reprepare_visible_smart_root_after_staged_terminal();
    }

    fn restore_pending_smart_folder_origin(&mut self) {
        let origin = self.smart_folder_open_origin.take();
        self.restore_cancelled_smart_folder_origin(origin);
    }

    fn restore_cancelled_smart_folder_origin(
        &mut self,
        origin: Option<Box<SmartFolderOpenOrigin>>,
    ) {
        let Some(origin) = origin else {
            return;
        };
        self.restore_cancelled_smart_folder_prior((*origin).into_prior());
    }

    fn restore_cancelled_smart_folder_prior(
        &mut self,
        origin: super::top_level_grid_view::TopLevelGridRestore,
    ) {
        if let super::top_level_grid_view::TopLevelGridRestore::SmartFolder(state) = &origin {
            // Direct switching and refresh leave the previous installed grid in memory until the
            // replacement succeeds. Restore that owner without starting another prepare/scan.
            if self.items_are_smart_folder_view
                && self.current_smart_folder_id == Some(state.definition_id)
            {
                self.top_level_grid_view.replace_surface(
                    super::top_level_grid_view::TopLevelGridSurface::SmartFolder(
                        state.state.clone(),
                    ),
                );
                self.smart_folder_saved_folder = state.saved_folder.clone();
                self.top_level_grid_view
                    .replace_return_origin(state.return_to.as_deref().cloned());
                return;
            }

            // A history/search restore can set the target SmartFolder surface before a cache-miss
            // scan starts. In that state the target itself can accidentally become its own cancel
            // origin. Calling the generic restore path would immediately start the same scan
            // again, making the modal impossible to escape.
            let can_restore_without_scan = self
                .settings
                .smart_folders
                .iter()
                .find(|definition| definition.id == state.definition_id)
                .and_then(|definition| {
                    self.top_level_grid_view
                        .smart_folder_session()
                        .and_then(SmartFolderSession::root_snapshot)
                        .filter(|snapshot| {
                            smart_folder_prepared_definition_matches(
                                &snapshot.definition,
                                definition,
                            )
                        })
                })
                .is_some();
            if !can_restore_without_scan {
                let fallback = self
                    .smart_folder_saved_folder
                    .clone()
                    .or_else(|| self.effective_folder())
                    .filter(|path| !is_synthetic_view_path(path));
                if let Some(path) = fallback {
                    // Retain the installed synthetic owner until the physical listing adopts.
                    self.load_folder_after_temporary_view_exit(path);
                } else {
                    self.enter_drive_list(None);
                }
                return;
            }
        }
        self.restore_view_return_context(origin);
    }

    /// A definition edit retires unadopted work for that definition. The visible session and
    /// delete tombstones remain owned by the old display until a refreshed result is adopted.
    fn invalidate_smart_folder_definition_state(&mut self, definition_id: uuid::Uuid) {
        if self
            .smart_folder_transition
            .as_ref()
            .is_some_and(|transition| match &transition.target {
                SmartFolderTransitionTarget::Root(state) => state.definition_id == definition_id,
                SmartFolderTransitionTarget::Child { state, .. } => {
                    state.definition_id == definition_id
                }
            })
        {
            self.retire_smart_folder_transition(
                crate::ui_dialogs::epub_convert::EpubConvertExit::Abort,
            );
        }
        let pending_matches = self
            .smart_folder_pending
            .as_ref()
            .is_some_and(|pending| pending.definition_id == definition_id)
            || self
                .smart_folder_prepare_pending
                .as_ref()
                .is_some_and(|pending| pending.definition_id == definition_id)
            || self
                .smart_folder_confirm_pending
                .as_ref()
                .is_some_and(|pending| pending.snapshot.definition.id == definition_id);
        if pending_matches {
            self.cancel_smart_folder_pending();
        }
    }

    pub(crate) fn invalidate_smart_folder_definition_without_reopen(
        &mut self,
        definition_id: uuid::Uuid,
    ) {
        self.invalidate_smart_folder_definition_state(definition_id);
    }

    pub(crate) fn invalidate_smart_folder_definition(&mut self, definition_id: uuid::Uuid) {
        let reopen_current = self.current_smart_folder_id == Some(definition_id)
            && self
                .settings
                .smart_folders
                .iter()
                .any(|definition| definition.id == definition_id);
        self.invalidate_smart_folder_definition_state(definition_id);
        if reopen_current {
            let _ = self.refresh_smart_folder_staged(definition_id);
        }
    }

    /// Retire a deleted definition immediately; keep its visible owner until return adoption.
    pub(crate) fn forget_smart_folder_definition(&mut self, definition_id: uuid::Uuid) {
        self.invalidate_smart_folder_definition(definition_id);
        self.smart_folder_removed_paths.remove(&definition_id);
        if self.current_smart_folder_id != Some(definition_id) {
            return;
        }
        let return_to = self.smart_folder_saved_folder.clone();
        if let Some(path) = return_to {
            // The destination's successful install retires this synthetic owner with its items.
            self.load_folder_after_temporary_view_exit(path);
        } else {
            self.enter_drive_list(None);
        }
    }

    pub(crate) fn clear_smart_folder_view_state(&mut self) {
        self.items_are_smart_folder_view = false;
        self.current_smart_folder_id = None;
        self.smart_folder_saved_folder = None;
        if self.top_level_grid_view.smart_folder().is_some() {
            self.top_level_grid_view
                .replace_surface(super::top_level_grid_view::TopLevelGridSurface::Folder);
        }
    }

    /// Consume the one typed authorization created by an in-session grid/parent/Ctrl-navigation
    /// action. An ordinary address/favourite/folder load has no authorization and therefore lets
    /// the `TopLevelGridView` owner discard the session at the common load boundary.
    pub(crate) fn smart_folder_session_owns_load(&self, path: &Path) -> bool {
        self.top_level_grid_view
            .smart_folder_session()
            .is_some_and(|session| session.owns_load(path, self.archive_source_override.as_deref()))
    }

    pub(crate) fn smart_folder_opening_pending(&self) -> bool {
        self.smart_folder_transition.is_some()
    }

    /// An explicit presentation edit may happen while a staged child leaves the old root on
    /// screen. If that request ends without adopting a child, bring that still-visible root up
    /// to date once the transition no longer owns its presentation.
    fn reprepare_visible_smart_root_after_staged_terminal(&mut self) {
        if self.smart_folder_transition.is_some() || !self.items_are_smart_folder_view {
            return;
        }
        let stale = self
            .top_level_grid_view
            .smart_folder_session()
            .filter(|session| matches!(session.phase, SmartFolderOpenPhase::Root))
            .and_then(|session| {
                self.settings
                    .smart_folders
                    .iter()
                    .find(|definition| definition.id == session.definition_id)
                    .map(|definition| {
                        session.presentation
                            != SmartFolderPresentation::current(self, definition.grouping)
                    })
            })
            .unwrap_or(false);
        if stale {
            self.reprepare_current_smart_folder_for_sort();
        }
    }

    pub(crate) fn abort_smart_archive_open_for_owner(
        &mut self,
        owner: &super::OpenRequestOwner,
    ) -> bool {
        let super::OpenRequestOwner::MainGridArchive(intent) = owner else {
            return false;
        };
        let super::SmartGridArchiveOwner::Transition(request_id) = intent.smart_folder_owner else {
            return false;
        };
        let staged = self.smart_folder_transition.as_ref().is_some_and(|transition| {
            transition.request_id == request_id
                &&
            matches!(&transition.target, SmartFolderTransitionTarget::Child { source, .. }
                if crate::folder_tree::path_eq(&source.logical_source, &intent.source_path))
        });
        if staged {
            self.retire_smart_folder_transition(
                crate::ui_dialogs::epub_convert::EpubConvertExit::Abort,
            );
            self.reprepare_visible_smart_root_after_staged_terminal();
        }
        staged
    }

    /// A same-child refresh keeps the settled Smart session. New child navigation enters through
    /// `SmartFolderTransition` and receives explicit visible-install authority at adoption.
    pub(crate) fn preserve_smart_folder_session_for_load(&self, path: &Path) -> bool {
        self.smart_folder_session_owns_load(path)
    }

    /// Move the currently displayed grid into one owner before replacing its item generation.
    /// The same payload is used for the resident Smart root and for a no-resident history
    /// continuation's prior view; neither path clones the potentially very large item list.
    fn take_visible_smart_folder_grid(&mut self) -> SmartFolderPreparedGrid {
        self.persist_pending_view_trim_state();
        let anchor_index = self
            .grid_click_selection_anchor
            .and_then(|anchor| anchor.index_for_generation(self.items_generation));
        let grid = SmartFolderPreparedGrid {
            items: std::mem::take(&mut self.items),
            page_identity_index: std::mem::take(&mut self.page_identity_index),
            thumbnails: std::mem::take(&mut self.thumbnails),
            image_metas: std::mem::take(&mut self.image_metas),
            video_thumb_overrides: std::mem::take(&mut self.video_thumb_overrides),
            selected: self.selected.take(),
            grid_click_selection_anchor_index: anchor_index,
            layout: SmartFolderPreparedGridLayout {
                grid_scroll: std::mem::take(&mut self.grid_scroll),
                auto_aspect: std::mem::take(&mut self.auto_aspect),
                mode: SmartFolderPreparedGridMode::current(&self.settings),
                window_inner_size: self.last_inner_size,
            },
            checked: std::mem::take(&mut self.checked),
            visible_indices: std::mem::take(&mut self.visible_indices),
            details_order: std::mem::take(&mut self.details_order),
            show_search_bar: std::mem::take(&mut self.show_search_bar),
            temporary_search_query: (!self.settings.show_toolbar_search_local)
                .then(|| std::mem::take(&mut self.search_query)),
            search_filter: self.search_filter.take(),
            search_filter_origin_folder: self.search_filter_origin_folder.take(),
            rating_cache: std::mem::take(&mut self.rating_cache),
            tags_cache: std::mem::take(&mut self.tags_cache),
            local_adjust_pages: std::mem::take(&mut self.local_adjust_pages),
            adjustment_page_params: std::mem::take(&mut self.adjustment_page_params),
            export_crop_page_settings: std::mem::take(&mut self.export_crop_page_settings),
            view_trim_page_overrides: std::mem::take(&mut self.view_trim_page_overrides),
            mask_pages: std::mem::take(&mut self.mask_pages),
            conceal_pages: std::mem::take(&mut self.conceal_pages),
            comic_pages: std::mem::take(&mut self.comic_pages),
            folder_pin_map: std::mem::take(&mut self.folder_pin_map),
            converted_archive_cache_paths: std::mem::take(&mut self.converted_archive_cache_paths),
            color_cache_map: self.current_color_cache_map.take(),
            color_catalog: self.current_color_catalog.take(),
        };
        self.invalidate_facet_name_cache();
        grid
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Retain the guarded Smart session restore lifecycle; current typed restore paths use explicit adopted root payloads"
        )
    )]
    fn restore_prepared_smart_folder_session(
        &mut self,
        definition_id: uuid::Uuid,
        returned_root_entry: Option<&Path>,
    ) -> bool {
        let Some(mut session) = self.top_level_grid_view.take_smart_folder_session() else {
            return false;
        };
        if session.definition_id != definition_id {
            self.top_level_grid_view
                .install_smart_folder_session(session);
            return false;
        }
        let Some(root) =
            std::mem::replace(&mut session.phase, SmartFolderOpenPhase::Root).into_parked_root()
        else {
            self.top_level_grid_view
                .install_smart_folder_session(session);
            return false;
        };
        match root {
            SmartFolderRootPayload::Offscreen(prepared) => {
                drop(session);
                self.set_smart_root_return_origin(definition_id, returned_root_entry);
                self.install_prepared_smart_folder(*prepared)
            }
            SmartFolderRootPayload::Visible(grid) => {
                self.install_adopted_smart_root_payload(
                    session,
                    SmartFolderRootPayload::Visible(grid),
                    definition_id,
                    returned_root_entry,
                );
                true
            }
        }
    }

    /// The resident-root prepare proved both this exact session and its parked
    /// payload before the facet reducer. Extraction here has no refusal path.
    fn restore_adopted_smart_folder_session(
        &mut self,
        definition_id: uuid::Uuid,
        returned_root_entry: Option<&Path>,
    ) {
        let mut session = self
            .top_level_grid_view
            .take_smart_folder_session()
            .expect("prepared resident Smart session");
        debug_assert_eq!(session.definition_id, definition_id);
        let root = std::mem::replace(&mut session.phase, SmartFolderOpenPhase::Root)
            .into_parked_root()
            .expect("prepared resident Smart root payload");
        self.install_adopted_smart_root_payload(session, root, definition_id, returned_root_entry);
    }

    fn set_smart_root_return_origin(
        &mut self,
        definition_id: uuid::Uuid,
        returned_root_entry: Option<&Path>,
    ) {
        self.smart_folder_open_origin = Some(Box::new(SmartFolderOpenOrigin::ReturnReprepare {
            prior: super::top_level_grid_view::TopLevelGridRestore::SmartFolder(
                self.smart_folder_restore_snapshot(
                    super::top_level_grid_view::SmartFolderViewState::root(
                        definition_id,
                        Vec::new(),
                    ),
                ),
            ),
            anchor: returned_root_entry.map(Path::to_path_buf),
        }));
    }

    fn install_adopted_smart_root_payload(
        &mut self,
        mut session: SmartFolderSession,
        root: SmartFolderRootPayload,
        definition_id: uuid::Uuid,
        returned_root_entry: Option<&Path>,
    ) {
        let grid = match root {
            SmartFolderRootPayload::Visible(grid) => grid,
            SmartFolderRootPayload::Offscreen(prepared) => {
                // No root grid was ever published on this history continuation. Materialize the
                // saved worker result once now, with the entered root row as the stable anchor.
                // `SmartFolderSession::Drop` retires its snapshot off the UI thread.
                drop(session);
                self.set_smart_root_return_origin(definition_id, returned_root_entry);
                self.install_current_prepared_smart_folder(*prepared);
                return;
            }
        };

        self.cancel_media_navigation_pending_for_current_context(
            "restore_prepared_smart_folder_session",
        );
        self.close_fullscreen_content();
        self.bump_full_context_for_load();
        self.cancel_pending_folder_nav();
        self.pdf_enumerate_pending = None;
        self.zip_enumerate_pending = None;
        self.fs_nav_after_pdf_enumerate = None;
        self.pdf_placeholder_count = None;
        self.virtual_folder_parent = None;
        self.pdf_prefetch_grace_until = None;
        self.zip_nav = None;
        self.archive_source_override = None;
        crate::zip_loader::clear_nested_cache();

        let SmartFolderPreparedGrid {
            items,
            page_identity_index,
            thumbnails,
            image_metas,
            video_thumb_overrides,
            selected,
            grid_click_selection_anchor_index,
            layout,
            checked,
            visible_indices,
            details_order,
            show_search_bar,
            temporary_search_query,
            search_filter,
            search_filter_origin_folder,
            rating_cache,
            tags_cache,
            local_adjust_pages,
            adjustment_page_params,
            export_crop_page_settings,
            view_trim_page_overrides,
            mask_pages,
            conceal_pages,
            comic_pages,
            folder_pin_map,
            converted_archive_cache_paths,
            color_cache_map,
            color_catalog,
        } = grid;
        let layout_changed = !layout.matches_current_layout(self);
        let SmartFolderPreparedGridLayout {
            grid_scroll,
            mut auto_aspect,
            ..
        } = layout;
        let synthetic = smart_folder_synthetic_path(definition_id);
        self.display_epub_source = None;
        self.current_folder = Some(synthetic.clone());
        self.current_folder_last_mtime = None;
        self.current_folder_signature = None;
        // The child's row order and loaded documents must not describe the returned rows.
        self.replace_item_rows(
            items,
            super::item_rows::RowPageEdits::Carry(Box::new(super::item_rows::CarriedPageEdits {
                projection: super::page_edit_snapshot::PageEditProjection {
                    adjustment: adjustment_page_params,
                    export_crop_pages: export_crop_page_settings.keys().copied().collect(),
                    export_crop: export_crop_page_settings,
                    view_trim: view_trim_page_overrides,
                    mask: mask_pages,
                    conceal: conceal_pages,
                    comic: comic_pages,
                    local_adjust: local_adjust_pages,
                },
                local_documents: std::collections::HashMap::new(),
                selected_layers: std::collections::HashMap::new(),
            })),
        );
        self.projection_recipe = super::book_materialization::ProjectionRecipe::ExtractedResult(
            super::book_materialization::ExtractedSurface::SmartFolder,
        );
        let retired_index = std::mem::replace(&mut self.page_identity_index, page_identity_index);
        self.retire_smart_folder_payloads([Box::new(retired_index) as RetiredSmartFolderPayload]);
        self.thumbnails = thumbnails;
        self.image_metas = image_metas;
        self.invalidate_idx_state_and_queues();
        // The restored samples still describe these moved items, but their installed App
        // generation is new so stale child work cannot publish into the root.
        auto_aspect.items_generation = self.items_generation;
        self.auto_aspect = auto_aspect;

        self.video_thumb_overrides = video_thumb_overrides;
        self.selected = selected;
        self.grid_click_selection_anchor = grid_click_selection_anchor_index
            .map(|index| super::GridClickSelectionAnchor::new(index, self.items_generation));
        self.grid_scroll = grid_scroll;
        self.grid_scroll.renew_session();
        if layout_changed {
            self.grid_scroll.set_reveal_requested(true);
        }
        self.checked = checked;
        self.visible_indices = visible_indices;
        self.details_order = details_order;
        self.show_search_bar = show_search_bar;
        if !self.settings.show_toolbar_search_local
            && let Some(query) = temporary_search_query
        {
            self.search_query = query;
        }
        self.search_filter = search_filter;
        self.search_filter_origin_folder = search_filter_origin_folder;
        self.rating_cache = rating_cache;
        self.replace_tags_cache(tags_cache);
        self.folder_pin_map = folder_pin_map;
        self.converted_archive_cache_paths = converted_archive_cache_paths;
        self.catch_up_converted_archive_sources();
        self.current_color_cache_map = color_cache_map;
        self.current_color_catalog = color_catalog;
        self.thumbnail_pool_catalog = super::ThumbnailPoolCatalog::View(synthetic);
        // Restore every source, memory map and aspect owner before freshness
        // reconciliation; no later assignment may resurrect a removed sample.
        self.reconcile_restored_cover_thumbnails();

        let (tx, rx) = mpsc::channel();
        self.tx = tx.clone();
        self.rx = rx;
        if let Some(cache_map) = self.current_color_cache_map.clone() {
            let reload_queue: Arc<NotifyQueue> =
                Arc::new((Mutex::new(Vec::new()), std::sync::Condvar::new()));
            let heavy_io_queue: Arc<NotifyQueue> =
                Arc::new((Mutex::new(Vec::new()), std::sync::Condvar::new()));
            self.reload_queue = Some(Arc::clone(&reload_queue));
            self.heavy_io_queue = Some(Arc::clone(&heavy_io_queue));
            self.spawn_thumbnail_workers(
                &tx,
                Arc::clone(&self.cancel_token),
                reload_queue,
                heavy_io_queue,
                cache_map,
                self.current_color_catalog.clone(),
                self.folder_thumb_pin_db.clone(),
            );
        } else {
            self.thumbnail_pool_catalog = super::ThumbnailPoolCatalog::None;
            self.reload_queue = None;
            self.heavy_io_queue = None;
        }
        let video_items =
            crate::filename_stack_ui::stack_video_items(&self.items, &self.image_metas);
        if !video_items.is_empty() {
            self.spawn_video_thread(
                tx,
                Arc::clone(&self.cancel_token),
                video_items,
                self.video_thumb_overrides.clone(),
                Arc::new(HashMap::new()),
            );
        }
        self.items_are_global_search_view = false;
        self.items_are_tag_view = false;
        self.items_are_reading_history_view = false;
        self.items_are_bookmark_view = false;
        self.items_are_rating_view = false;
        self.items_are_subfolder_expansion_view = false;
        self.items_are_drive_list = false;
        self.items_are_smart_folder_view = true;
        // prepared grid の復元は start_loading_items を通らないため、Rating 一覧だけで
        // 有効な ★設定時刻ソートをこの所有境界で解放して Toolbar 順を再構築する。
        self.reset_details_sort_if_hidden();
        self.current_smart_folder_id = Some(definition_id);
        self.smart_folder_progress = None;

        let definition_name = self
            .settings
            .smart_folders
            .iter()
            .find(|definition| definition.id == definition_id)
            .map(|definition| definition.name.as_str())
            .unwrap_or("?");
        self.address = format!("スマートフォルダ: {definition_name}");
        self.last_scroll_offset_y_tracked = self.grid_scroll.offset();
        if let Some(returned_root_entry) = returned_root_entry {
            let returned_index = self.items.iter().position(|item| {
                item.drag_source_path()
                    .is_some_and(|path| crate::folder_tree::path_eq(path, returned_root_entry))
            });
            match returned_index {
                Some(index)
                    if self.selected != Some(index)
                        || self.visible_indices.binary_search(&index).is_err() =>
                {
                    self.select_item_after_load(index);
                }
                Some(_) => {}
                None => {
                    // The active entry was deleted or ceased to belong to the frozen root.
                    // Match ordinary select-after-load's miss behavior: keep the prepared
                    // selection, repairing it only if that row is no longer visible.
                    self.redirect_selected_to_visible();
                }
            }
        }
        session.returned_to_root();
        let rating_generation = session.rating_membership_generation;
        self.top_level_grid_view
            .install_smart_folder_session(session);
        self.overlay_rating_session_writes_since(rating_generation);
        self.rebuild_visible_indices_after_rating_publication();
        self.schedule_smart_folder_rating_membership();
    }

    pub(crate) fn start_smart_folder_scope_nav(&mut self, forward: bool, fullscreen: bool) -> bool {
        self.start_smart_folder_scope_nav_with_admission(
            forward,
            fullscreen,
            &super::book_composition_permission::BookDfsAdmission::NewRequest,
        )
    }

    pub(crate) fn start_smart_folder_scope_nav_with_admission(
        &mut self,
        forward: bool,
        fullscreen: bool,
        admission: &super::book_composition_permission::BookDfsAdmission,
    ) -> bool {
        if !admission.allows(self) {
            return true;
        }
        let Some(state) = self.top_level_grid_view.smart_folder().cloned() else {
            return false;
        };
        let current = state
            .scoped_current()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| smart_folder_synthetic_path(state.definition_id));
        if fullscreen {
            self.mark_smart_folder_navigation_sequence();
        }
        self.start_folder_nav_with_admission(
            current,
            forward,
            super::FolderNavMode::SmartFolder { state, fullscreen },
            admission,
        );
        true
    }

    pub(crate) fn smart_folder_parent_nav_target(&self) -> Option<crate::ui_main::AddressBarNav> {
        let state = self.top_level_grid_view.smart_folder()?;
        let target = state.parent_target();
        if target.is_none()
            && self
                .top_level_grid_view
                .smart_folder_session()
                .is_some_and(SmartFolderSession::root_parent_target)
        {
            return Some(crate::ui_main::AddressBarNav::Direct(
                smart_folder_synthetic_path(state.definition_id),
                crate::app::StartupListIntent::ExplicitList,
            ));
        }
        match target? {
            super::top_level_grid_view::SmartFolderParentTarget::Root => {
                Some(crate::ui_main::AddressBarNav::Direct(
                    smart_folder_synthetic_path(state.definition_id),
                    crate::app::StartupListIntent::ExplicitList,
                ))
            }
            super::top_level_grid_view::SmartFolderParentTarget::Folder(path) => {
                Some(crate::ui_main::AddressBarNav::Direct(
                    path,
                    crate::app::StartupListIntent::ExplicitList,
                ))
            }
        }
    }

    pub(crate) fn update_smart_folder_scoped_address(&mut self) {
        let Some(state) = self.top_level_grid_view.smart_folder() else {
            return;
        };
        let Some(current) = state.scoped_current() else {
            return;
        };
        let Some(name) = self
            .settings
            .smart_folders
            .iter()
            .find(|definition| definition.id == state.definition_id)
            .map(|definition| definition.name.clone())
        else {
            return;
        };
        let entry_root = state.scoped_entry_root().unwrap_or(current);
        let relative = current.strip_prefix(entry_root).ok();
        let mut segments = vec![name];
        if let Some(entry_name) = entry_root.file_name().and_then(|value| value.to_str()) {
            segments.push(entry_name.to_string());
        } else {
            segments.push(entry_root.display().to_string());
        }
        if let Some(relative) = relative {
            segments.extend(
                relative
                    .components()
                    .filter_map(|component| component.as_os_str().to_str())
                    .map(str::to_string),
            );
        }
        self.address = segments.join(" > ");
    }

    #[cfg(test)]
    pub(crate) fn restore_smart_folder_for_synthetic_path(&mut self, path: &Path) -> bool {
        self.restore_smart_folder_for_synthetic_path_with_cause(
            path,
            super::AutoAspectResetCause::Reload,
        )
    }

    pub(crate) fn restore_smart_folder_for_synthetic_path_with_cause(
        &mut self,
        path: &Path,
        cause: super::AutoAspectResetCause,
    ) -> bool {
        if smart_folder_id_from_synthetic_path(path).is_none() {
            return false;
        }
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("smart_folder_restore_navigation");
            return true;
        }
        let navigation = self.capture_smart_list_navigation_with_cause(
            &SmartTransitionIntent::Direct { origin: None },
            cause,
        );
        self.restore_smart_folder_for_synthetic_path_with_navigation(path, navigation)
    }

    pub(super) fn restore_smart_folder_for_synthetic_path_with_navigation(
        &mut self,
        path: &Path,
        navigation: Option<super::MainListNavigation>,
    ) -> bool {
        let Some(definition_id) = smart_folder_id_from_synthetic_path(path) else {
            return false;
        };
        if self.archive_convert_dialog_visible()
            && self.archive_convert.as_ref().is_some_and(|archive| {
                archive.completion.context() == self.archive_convert_context_id()
            })
        {
            return true;
        }
        let Some(definition) = self
            .settings
            .smart_folders
            .iter()
            .find(|definition| definition.id == definition_id)
            .cloned()
        else {
            return false;
        };
        self.capture_main_list_restore_cursor();
        // BS/parent is Direct independently of resident/prepared cache availability.
        // Search exits and replay callers supply their already-captured operation.
        let navigation = navigation.or_else(|| {
            self.capture_smart_list_navigation(&SmartTransitionIntent::Direct { origin: None })
        });
        let Some(navigation) = navigation else {
            return false;
        };
        if self.main_list_navigation_is_current(&navigation) {
            // Finish against the old item space before inspecting the retained root.
            self.end_page_edit_tools_for_viewer_item_change("smart_root_restore");
        }
        let state = self
            .top_level_grid_view
            .smart_folder()
            .filter(|state| state.definition_id == definition_id);
        let returned_root_entry = state.and_then(|state| {
            self.top_level_grid_view
                .smart_folder_session()
                .and_then(|session| session.active_root_entry(state))
        });
        let navigation_entries = state
            .map(|state| state.navigation_entries.as_ref().clone())
            .unwrap_or_default();
        let root_state =
            super::top_level_grid_view::SmartFolderViewState::root_with_navigation_entries(
                definition_id,
                navigation_entries,
            );
        if !self.resident_smart_root_restore_is_exact(&definition) {
            let intent = if matches!(navigation.history, super::MainHistoryOperation::Replay(_)) {
                SmartTransitionIntent::History
            } else {
                SmartTransitionIntent::Return {
                    anchor: returned_root_entry,
                }
            };
            return self.begin_staged_smart_target_navigation(root_state, intent, Some(navigation));
        }
        let destination = self.smart_navigation_destination(&navigation, root_state.clone());
        let Some(adoption) = self.prepare_main_list_adoption(navigation, destination) else {
            return false;
        };
        self.adopt_main_list_navigation(
            adoption,
            super::MainListContextBoundaryPlan::None,
            |app, _boundary| {
                // Exact resident proof includes the parked root, definition, presentation and
                // metadata. No event can interleave proof with this non-fallible moved install.
                let synthetic = smart_folder_synthetic_path(definition_id);
                app.transition_favorite_view_for_path(Some(&synthetic));
                app.top_level_grid_view.replace_surface(
                    super::top_level_grid_view::TopLevelGridSurface::SmartFolder(root_state),
                );
                app.restore_adopted_smart_folder_session(
                    definition_id,
                    returned_root_entry.as_deref(),
                );
                None
            },
        )
    }

    pub(crate) fn poll_smart_folder(&mut self, ctx: &egui::Context) {
        self.poll_smart_folder_transition_root(ctx);
        self.poll_smart_folder_rating_membership(ctx);
        // Retain accepted scan/count/prepare results while the App-global sidecar coordinator owns
        // a load continuation. Normal polling consumes the same payload exactly once afterwards.
        if self.sidecar_restore_active() {
            return;
        }
        // Search/Snapshot may be entered while a scan is running (for example from a keyboard
        // shortcut before the modal is painted).  Definition id + generation alone cannot prove
        // that this worker still owns the top-level grid, so reject the whole generation here.
        if self.smart_folder_has_conflicting_top_level_view() {
            self.cancel_smart_folder_pending();
            return;
        }
        if self.smart_folder_pending.is_some() || self.smart_folder_prepare_pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        loop {
            let event = match self.smart_folder_pending.as_ref() {
                Some(pending) => pending.rx.try_recv(),
                None => break,
            };
            match event {
                Ok(SmartFolderScanEvent::Progress(progress)) => {
                    self.smart_folder_progress = Some(progress);
                }
                Ok(SmartFolderScanEvent::Done(mut result)) => {
                    let Some(pending) = self.smart_folder_pending.take() else {
                        self.retire_smart_folder_payloads(std::iter::once(
                            Box::new(result) as RetiredSmartFolderPayload
                        ));
                        break;
                    };
                    let current_definition =
                        self.settings.smart_folders.iter().find(|definition| {
                            definition.id == pending.definition_id
                                && smart_folder_scan_rules_match(
                                    definition,
                                    &result.snapshot.definition,
                                )
                        });
                    if pending.generation != self.smart_folder_generation
                        || current_definition.is_none()
                    {
                        self.smart_folder_progress = None;
                        self.retire_smart_folder_payloads([
                            Box::new(pending) as RetiredSmartFolderPayload,
                            Box::new(result) as RetiredSmartFolderPayload,
                        ]);
                        break;
                    }
                    adopt_smart_folder_presentation(
                        &mut result.snapshot.definition,
                        current_definition.expect("checked above"),
                    );
                    if result.snapshot.diag.source_failures
                        == active_rules(&result.snapshot.definition).len()
                    {
                        self.smart_folder_progress = None;
                        self.show_feedback_warning(
                            "スマートフォルダの検索元を1件も読み込めませんでした".into(),
                        );
                        self.restore_pending_smart_folder_origin();
                        self.retire_smart_folder_payloads([
                            Box::new(pending) as RetiredSmartFolderPayload,
                            Box::new(result) as RetiredSmartFolderPayload,
                        ]);
                    } else if result.snapshot.entries.len() >= SMART_FOLDER_CONFIRM_THRESHOLD
                        && smart_folder_definition_needs_result_count(&result.snapshot.definition)
                    {
                        self.start_smart_folder_result_count_after_scan(
                            result.snapshot,
                            pending.refresh,
                            pending.tombstones_at_start,
                        );
                    } else if result.snapshot.entries.len() >= SMART_FOLDER_CONFIRM_THRESHOLD {
                        let result_count = result.snapshot.entries.len();
                        let replaced = self.smart_folder_confirm_pending.replace(Box::new(
                            SmartFolderConfirmPending {
                                snapshot: result.snapshot,
                                result_count,
                                membership: None,
                                membership_revision: None,
                                generation: pending.generation,
                                refresh: pending.refresh,
                                tombstones_at_start: pending.tombstones_at_start,
                            },
                        ));
                        self.retire_smart_folder_payloads(
                            replaced.map(|confirm| confirm as RetiredSmartFolderPayload),
                        );
                    } else {
                        self.start_smart_folder_prepare_after_scan(
                            result.snapshot,
                            pending.refresh,
                            pending.tombstones_at_start,
                        );
                    }
                    break;
                }
                Ok(SmartFolderScanEvent::Cancelled) => {
                    let retired = cancelled_smart_folder_payloads(
                        self.smart_folder_pending.take(),
                        None,
                        None,
                    );
                    self.retire_smart_folder_payloads(retired);
                    self.smart_folder_progress = None;
                    self.restore_pending_smart_folder_origin();
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let retired = cancelled_smart_folder_payloads(
                        self.smart_folder_pending.take(),
                        None,
                        None,
                    );
                    self.retire_smart_folder_payloads(retired);
                    self.smart_folder_progress = None;
                    self.show_feedback_warning("スマートフォルダ走査が中断されました".into());
                    self.restore_pending_smart_folder_origin();
                    break;
                }
            }
        }

        loop {
            let event = match self.smart_folder_prepare_pending.as_ref() {
                Some(pending) => pending.rx.try_recv(),
                None => break,
            };
            match event {
                Ok(SmartFolderPrepareEvent::Progress(progress)) => {
                    self.smart_folder_progress = Some(progress);
                }
                Ok(SmartFolderPrepareEvent::Counted(counted)) => {
                    let mut counted = *counted;
                    let Some(pending) = self.smart_folder_prepare_pending.take() else {
                        self.retire_smart_folder_payloads(std::iter::once(
                            Box::new(counted) as RetiredSmartFolderPayload
                        ));
                        break;
                    };
                    let current_definition = self
                        .settings
                        .smart_folders
                        .iter()
                        .find(|definition| {
                            definition.id == pending.definition_id
                                && smart_folder_scan_rules_match(
                                    definition,
                                    &counted.snapshot.definition,
                                )
                        })
                        .cloned();
                    let Some(current_definition) = current_definition else {
                        self.smart_folder_progress = None;
                        self.retire_smart_folder_payloads([
                            Box::new(pending) as RetiredSmartFolderPayload,
                            Box::new(counted) as RetiredSmartFolderPayload,
                        ]);
                        break;
                    };
                    if pending.generation != self.smart_folder_generation
                        || pending.definition_id != counted.snapshot.definition.id
                    {
                        self.smart_folder_progress = None;
                        self.retire_smart_folder_payloads([
                            Box::new(pending) as RetiredSmartFolderPayload,
                            Box::new(counted) as RetiredSmartFolderPayload,
                        ]);
                        break;
                    }
                    adopt_smart_folder_presentation(
                        &mut counted.snapshot.definition,
                        &current_definition,
                    );
                    if counted.metadata_revision != self.smart_folder_metadata_revision {
                        self.start_smart_folder_result_count_after_scan(
                            counted.snapshot,
                            counted.refresh,
                            counted.tombstones_at_start,
                        );
                    } else if counted.result_count >= SMART_FOLDER_CONFIRM_THRESHOLD {
                        let replaced = self.smart_folder_confirm_pending.replace(Box::new(
                            SmartFolderConfirmPending {
                                snapshot: counted.snapshot,
                                result_count: counted.result_count,
                                membership: Some(counted.membership),
                                membership_revision: Some(counted.metadata_revision),
                                generation: pending.generation,
                                refresh: counted.refresh,
                                tombstones_at_start: counted.tombstones_at_start,
                            },
                        ));
                        self.retire_smart_folder_payloads(
                            replaced.map(|confirm| confirm as RetiredSmartFolderPayload),
                        );
                    } else {
                        self.start_smart_folder_prepare_after_count(
                            counted.snapshot,
                            counted.refresh,
                            counted.tombstones_at_start,
                            counted.membership,
                        );
                    }
                    break;
                }
                Ok(SmartFolderPrepareEvent::Done(prepared)) => {
                    let prepared = *prepared;
                    let Some(pending) = self.smart_folder_prepare_pending.take() else {
                        self.retire_prepared_smart_folder(prepared);
                        break;
                    };
                    let current_definition = self
                        .settings
                        .smart_folders
                        .iter()
                        .find(|definition| {
                            definition.id == pending.definition_id
                                && smart_folder_scan_rules_match(
                                    definition,
                                    &prepared.snapshot.definition,
                                )
                        })
                        .cloned();
                    let Some(current_definition) = current_definition else {
                        self.retire_prepared_smart_folder(prepared);
                        break;
                    };
                    if pending.generation != self.smart_folder_generation
                        || pending.definition_id != prepared.snapshot.definition.id
                    {
                        self.retire_prepared_smart_folder(prepared);
                        break;
                    }
                    if prepared.presentation
                        != SmartFolderPresentation::current(self, current_definition.grouping)
                    {
                        let PreparedSmartFolder {
                            mut snapshot,
                            presentation: _,
                            items,
                            image_metas,
                            video_items,
                            metadata,
                            resort_metadata,
                            metadata_revision: _,
                            refresh,
                            authoritative_rescan,
                            authoritative_ignored_tombstones,
                            applied_tombstones,
                            ..
                        } = prepared;
                        adopt_smart_folder_presentation(
                            &mut snapshot.definition,
                            &current_definition,
                        );
                        self.retire_prepared_smart_folder_install_payload(
                            items,
                            image_metas,
                            video_items,
                            metadata,
                            resort_metadata,
                            applied_tombstones,
                        );
                        self.start_smart_folder_prepare_inner(
                            snapshot,
                            refresh,
                            authoritative_rescan,
                            authoritative_ignored_tombstones,
                            None,
                            None,
                        );
                    } else {
                        let mut prepared = prepared;
                        adopt_smart_folder_presentation(
                            &mut prepared.snapshot.definition,
                            &current_definition,
                        );
                        if self.install_prepared_smart_folder(prepared) {
                            self.reapply_local_search_after_smart_folder_prepare(ctx);
                        }
                    }
                    break;
                }
                Ok(SmartFolderPrepareEvent::Cancelled) => {
                    let retired = cancelled_smart_folder_payloads(
                        None,
                        self.smart_folder_prepare_pending.take(),
                        None,
                    );
                    self.retire_smart_folder_payloads(retired);
                    self.smart_folder_progress = None;
                    break;
                }
                Ok(SmartFolderPrepareEvent::Error(message)) => {
                    let retired = cancelled_smart_folder_payloads(
                        None,
                        self.smart_folder_prepare_pending.take(),
                        None,
                    );
                    self.retire_smart_folder_payloads(retired);
                    self.smart_folder_progress = None;
                    self.show_feedback_warning(message);
                    self.restore_pending_smart_folder_origin();
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let retired = cancelled_smart_folder_payloads(
                        None,
                        self.smart_folder_prepare_pending.take(),
                        None,
                    );
                    self.retire_smart_folder_payloads(retired);
                    self.smart_folder_progress = None;
                    self.show_feedback_warning("スマートフォルダの表示準備が中断されました".into());
                    self.restore_pending_smart_folder_origin();
                    break;
                }
            }
        }
    }

    fn install_prepared_smart_folder(&mut self, prepared: PreparedSmartFolder) -> bool {
        if prepared.snapshot.file_type_visibility != self.settings.file_type_visibility {
            let id = prepared.snapshot.definition.id;
            self.retire_prepared_smart_folder(prepared);
            let _ = self.refresh_smart_folder_staged(id);
            return false;
        }
        if self.smart_folder_source_lease().is_some() {
            // Finish the outgoing draft before inspecting the candidate's metadata.
            self.end_page_edit_tools_for_viewer_item_change("smart_prepared_projection");
        }
        let PreparedSmartFolder {
            snapshot,
            presentation,
            items,
            image_metas,
            video_items,
            metadata,
            resort_metadata,
            item_rating_masks,
            metadata_revision,
            rating_write_generation,
            rating_sort_failed,
            refresh,
            authoritative_rescan,
            authoritative_ignored_tombstones,
            applied_tombstones,
        } = prepared;
        if metadata_revision != self.smart_folder_metadata_revision {
            // A metadata write raced this worker. Rebuild from the same filesystem snapshot with
            // fresh DB reads; never install a completed but stale metadata generation.
            self.retire_prepared_smart_folder_install_payload(
                items,
                image_metas,
                video_items,
                metadata,
                resort_metadata,
                applied_tombstones,
            );
            if authoritative_rescan
                && snapshot.entries.len() >= SMART_FOLDER_CONFIRM_THRESHOLD
                && smart_folder_definition_needs_result_count(&snapshot.definition)
            {
                self.start_smart_folder_result_count_after_scan(
                    snapshot,
                    refresh,
                    authoritative_ignored_tombstones,
                );
            } else {
                self.start_smart_folder_prepare_inner(
                    snapshot,
                    refresh,
                    authoritative_rescan,
                    authoritative_ignored_tombstones,
                    None,
                    None,
                );
            }
            return false;
        }
        let definition_id = snapshot.definition.id;
        if authoritative_rescan {
            let current_tombstones = self
                .smart_folder_removed_paths
                .get(&definition_id)
                .cloned()
                .unwrap_or_default();
            let current_after_scan_start = smart_folder_tombstones_after_scan_start(
                &current_tombstones,
                &authoritative_ignored_tombstones,
            );
            if !current_after_scan_start.is_subset(&applied_tombstones) {
                // A delete landed after this prepare worker captured its tombstones. Re-run the
                // cheap metadata/sort/build phase against the already scanned snapshot rather
                // than installing a row that was removed concurrently.
                self.retire_prepared_smart_folder_install_payload(
                    items,
                    image_metas,
                    video_items,
                    metadata,
                    resort_metadata,
                    applied_tombstones,
                );
                self.start_smart_folder_prepare_inner(
                    snapshot,
                    refresh,
                    true,
                    authoritative_ignored_tombstones,
                    None,
                    None,
                );
                return false;
            }
        }
        let prepared = PreparedSmartFolder {
            snapshot,
            presentation,
            items,
            image_metas,
            video_items,
            metadata,
            resort_metadata,
            item_rating_masks,
            metadata_revision,
            rating_write_generation,
            rating_sort_failed,
            refresh,
            authoritative_rescan,
            authoritative_ignored_tombstones,
            applied_tombstones,
        };
        let intent = match self.smart_folder_open_origin.as_deref() {
            Some(SmartFolderOpenOrigin::Direct(_)) => {
                SmartTransitionIntent::Direct { origin: None }
            }
            Some(SmartFolderOpenOrigin::ReturnReprepare { .. }) => {
                SmartTransitionIntent::Return { anchor: None }
            }
            None => SmartTransitionIntent::Refresh,
        };
        let Some(navigation) = self.capture_smart_list_navigation(&intent) else {
            self.retire_smart_folder_payloads([Box::new(prepared) as RetiredSmartFolderPayload]);
            return false;
        };
        let state = self
            .top_level_grid_view
            .smart_folder()
            .filter(|state| state.definition_id == definition_id)
            .cloned()
            .unwrap_or_else(|| {
                super::top_level_grid_view::SmartFolderViewState::root(definition_id, Vec::new())
            });
        let destination = self.smart_navigation_destination(&navigation, state);
        let Some(adoption) = self.prepare_main_list_adoption(navigation, destination) else {
            self.retire_smart_folder_payloads([Box::new(prepared) as RetiredSmartFolderPayload]);
            return false;
        };
        self.adopt_main_list_navigation(
            adoption,
            super::MainListContextBoundaryPlan::None,
            |app, boundary| {
                app.install_current_prepared_smart_folder_with_boundary(prepared, boundary);
                None
            },
        )
    }

    /// Freshness was checked by the prepare owner before adoption. No worker or
    /// other UI event can interleave this install with that admission boundary.
    fn install_current_prepared_smart_folder(&mut self, prepared: PreparedSmartFolder) {
        self.install_current_prepared_smart_folder_with_boundary(
            prepared,
            super::MainListInstallBoundary::UseInstallerBoundary,
        );
    }

    fn install_current_prepared_smart_folder_with_boundary(
        &mut self,
        prepared: PreparedSmartFolder,
        boundary: super::MainListInstallBoundary,
    ) {
        if self.items_are_smart_folder_view && self.show_search_bar {
            self.smart_folder_local_search_reapply = self.capture_local_search_replay();
        }
        self.save_departing_session_grid_positions();
        self.retire_rating_navigation_owner();
        let install_started = Instant::now();
        let PreparedSmartFolder {
            mut snapshot,
            presentation,
            items,
            image_metas,
            video_items,
            metadata,
            resort_metadata,
            item_rating_masks,
            metadata_revision,
            rating_write_generation,
            rating_sort_failed,
            refresh,
            authoritative_rescan,
            authoritative_ignored_tombstones: _,
            applied_tombstones: _,
        } = prepared;
        let definition_id = snapshot.definition.id;
        let open_origin = self.smart_folder_open_origin.take();
        let tombstones_compacted = if authoritative_rescan {
            false
        } else {
            self.smart_folder_removed_paths
                .get_mut(&definition_id)
                .is_some_and(|tombstones| {
                    compact_smart_folder_tombstones_if_unique(&mut snapshot, tombstones)
                })
        };
        if authoritative_rescan || tombstones_compacted {
            self.smart_folder_removed_paths.remove(&definition_id);
        }
        let definition_name = snapshot.definition.name.clone();
        let diag = snapshot.diag.clone();
        let item_count = items.len();
        let root_navigation_entries = smart_root_navigation_entries(&items);
        let synthetic_path = smart_folder_synthetic_path(definition_id);
        if let Some(restore) = open_origin
            .as_ref()
            .and_then(|origin| origin.prior().subfolder_restore())
        {
            self.folder_nav_subfolder_restore = Some(Box::new(restore));
        } else if self.items_are_subfolder_expansion_view {
            let subfolder_path = super::subfolder_expansion_synthetic_path();
            self.folder_nav_subfolder_restore = self
                .take_subfolder_expansion_restore_for_synthetic_path(Some(&subfolder_path))
                .map(Box::new);
        }
        // The common adoption reducer has already handled the facet lineage.
        if let Some((anchor, _)) = self.rating_filter_suppressed_at.as_mut() {
            *anchor = synthetic_path.clone();
        } else if self.rating_filter_active() {
            self.rating_filter_suppressed_at =
                Some((synthetic_path.clone(), self.settings.rating_filter));
        }
        self.video_thumb_overrides.clear();
        self.video_thumb_overrides
            .extend(snapshot.video_thumb_overrides.clone());
        self.start_loading_subfolder_items_with_boundary(
            super::book_materialization::ExtractedSurface::SmartFolder,
            synthetic_path,
            items,
            image_metas,
            video_items,
            metadata,
            boundary,
        );
        self.items_are_subfolder_expansion_view = false;
        self.items_are_smart_folder_view = true;
        self.current_smart_folder_id = Some(definition_id);
        let mut top_level_state = self
            .top_level_grid_view
            .smart_folder()
            .filter(|state| state.definition_id == definition_id)
            .cloned()
            .unwrap_or_else(|| {
                super::top_level_grid_view::SmartFolderViewState::root(definition_id, Vec::new())
            });
        let _ = top_level_state.refresh_navigation_entries(root_navigation_entries);
        self.top_level_grid_view.replace_surface(
            super::top_level_grid_view::TopLevelGridSurface::SmartFolder(top_level_state),
        );
        debug_assert!(
            item_rating_masks
                .as_ref()
                .is_none_or(|masks| masks.len() == self.items.len())
        );
        self.top_level_grid_view
            .install_smart_folder_session(SmartFolderSession::new(
                snapshot,
                resort_metadata,
                item_rating_masks,
                rating_write_generation,
                presentation,
                metadata_revision,
            ));
        self.overlay_rating_session_writes_since(rating_write_generation);
        self.rebuild_visible_indices_after_rating_publication();
        let qualifying_count = self.smart_folder_rule_total();
        self.schedule_smart_folder_rating_membership();
        self.smart_folder_progress = None;
        self.address = format!("スマートフォルダ: {definition_name}");
        if let Some(&index) = self.visible_indices.first() {
            self.move_grid_cursor(Some(index), crate::app::GridCursorIntent::Automatic);
            self.grid_scroll.set_reveal_requested(true);
        }
        if let Some(SmartFolderOpenOrigin::ReturnReprepare {
            anchor: Some(path), ..
        }) = open_origin.as_deref()
            && let Some(index) = self.items.iter().position(|item| {
                item.drag_source_path()
                    .is_some_and(|source| crate::folder_tree::path_eq(source, path))
            })
        {
            self.select_item_after_load(index);
        }
        let skipped = diag.source_failures
            + diag.read_dir_errors
            + diag.entry_errors
            + diag.file_type_errors
            + diag.metadata_errors
            + diag.depth_limit_hits;
        let prefix = if refresh { "更新" } else { "表示" };
        for (path, error) in &diag.source_failure_details {
            crate::logger::log(format!(
                "smart_folder: source failed path={} error={error}",
                path.display()
            ));
        }
        if skipped > 0 {
            let source_detail = diag
                .source_failure_details
                .first()
                .map(|(path, error)| format!(" / {}: {error}", path.display()))
                .unwrap_or_default();
            self.show_feedback_warning(format!(
                "スマートフォルダを{prefix}: {qualifying_count}件 (読めなかった項目 {skipped}件){source_detail}"
            ));
        } else {
            self.show_feedback_toast(format!("スマートフォルダを{prefix}: {qualifying_count}件"));
        }
        if rating_sort_failed {
            self.show_feedback_warning("評価順を読み込めなかったため名前順で表示しました".into());
        }
        if crate::perf::is_enabled() {
            crate::perf::event(
                "smart_folder",
                "install_end",
                None,
                self.smart_folder_generation,
                &[
                    ("items", serde_json::Value::from(item_count)),
                    ("skipped", serde_json::Value::from(skipped)),
                    (
                        "ms",
                        serde_json::Value::from(install_started.elapsed().as_secs_f64() * 1000.0),
                    ),
                ],
            );
        }
    }

    fn reapply_local_search_after_smart_folder_prepare(&mut self, ctx: &egui::Context) {
        let Some(replay) = self.smart_folder_local_search_reapply.take() else {
            return;
        };
        self.apply_local_search_replay(ctx, replay);
    }

    pub(crate) fn reprepare_current_smart_folder_for_sort(&mut self) -> bool {
        if !self.items_are_smart_folder_view {
            return false;
        }
        if self.smart_folder_opening_pending() {
            // The root is still visible while one physical child is being opened. Preserve that
            // request; its frozen presentation is compared with current settings at return, or
            // re-prepared after an unadopted abort.
            return true;
        }
        let Some(id) = self.current_smart_folder_id else {
            return true;
        };
        // 通常一覧と同じグローバルなソート順を使う。スマートフォルダ定義へは
        // 書き戻さず、保存済み snapshot を現在の設定で prepare し直すだけにする。
        if let Some((snapshot, reused_metadata)) = self
            .top_level_grid_view
            .smart_folder_session()
            .filter(|session| session.definition_id == id)
            .and_then(|session| {
                Some((
                    session.root_snapshot()?.clone(),
                    session.root_resort_metadata(),
                ))
            })
        {
            self.start_smart_folder_prepare_inner(
                snapshot,
                false,
                false,
                HashSet::new(),
                None,
                reused_metadata,
            );
        }
        true
    }

    /// 名前は snapshot identity ではなく表示情報、grouping は走査後の prepare 情報。
    /// rules が同じなら実フォルダ走査を捨てずに更新する。
    fn apply_smart_folder_presentation(
        &mut self,
        definition: &crate::settings::SmartFolderDefinition,
    ) -> bool {
        let grouping_changed = self
            .top_level_grid_view
            .smart_folder_session_mut()
            .filter(|session| session.definition_id == definition.id)
            .and_then(SmartFolderSession::root_snapshot_mut)
            .is_some_and(|snapshot| {
                let changed = snapshot.definition.grouping != definition.grouping;
                adopt_smart_folder_presentation(&mut snapshot.definition, definition);
                changed
            });
        if self.current_smart_folder_id == Some(definition.id) {
            self.address = format!("スマートフォルダ: {}", definition.name);
            self.update_smart_folder_scoped_address();
        }
        grouping_changed
    }

    pub(crate) fn update_smart_folder_presentation_without_reprepare(
        &mut self,
        definition: crate::settings::SmartFolderDefinition,
    ) {
        self.apply_smart_folder_presentation(&definition);
    }

    pub(crate) fn update_smart_folder_presentation(
        &mut self,
        definition: crate::settings::SmartFolderDefinition,
    ) {
        let grouping_changed = self.apply_smart_folder_presentation(&definition);
        if self.smart_folder_opening_pending() {
            return;
        }
        if self.current_smart_folder_id == Some(definition.id) && grouping_changed {
            if let Some(navigation_entries) = self
                .top_level_grid_view
                .smart_folder()
                .filter(|state| state.definition_id == definition.id)
                .map(|state| state.navigation_entries.as_ref().clone())
            {
                self.top_level_grid_view.replace_surface(
                    super::top_level_grid_view::TopLevelGridSurface::SmartFolder(
                        super::top_level_grid_view::SmartFolderViewState::root_with_navigation_entries(
                            definition.id,
                            navigation_entries,
                        ),
                    ),
                );
            }
            let prepared = self
                .top_level_grid_view
                .smart_folder_session()
                .and_then(|session| {
                    Some((
                        session.root_snapshot()?.clone(),
                        session.root_resort_metadata(),
                    ))
                });
            if let Some((snapshot, reused_metadata)) = prepared {
                self.start_smart_folder_prepare_inner(
                    snapshot,
                    false,
                    false,
                    HashSet::new(),
                    None,
                    reused_metadata,
                );
            } else {
                let _ = self.refresh_smart_folder_staged(definition.id);
            }
        }
    }

    /// Delete tombstones are part of the resident session. The prepared root grid is edited in
    /// place so an immediate return cannot resurrect an unusable cell; the scan snapshot keeps
    /// its indices stable for reusable metadata and applies the tombstone on later rebuilds.
    pub(crate) fn remove_paths_from_smart_folder_snapshots(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let removed: HashSet<String> = paths
            .iter()
            .map(|path| crate::path_key::normalize_keep_drive(path))
            .collect();
        if removed.is_empty() {
            return;
        }

        let resident_id = self
            .top_level_grid_view
            .smart_folder_session()
            .and_then(|session| {
                let snapshot = session.root_snapshot()?;
                snapshot
                    .entries
                    .iter()
                    .any(|entry| {
                        smart_folder_path_is_removed(
                            &crate::path_key::normalize_keep_drive(&entry.path),
                            &removed,
                        )
                    })
                    .then_some(session.definition_id)
            });
        if let Some(id) = resident_id {
            self.smart_folder_removed_paths
                .entry(id)
                .or_default()
                .extend(removed.iter().cloned());
            let mut retired_index = None;
            if let Some(session) = self.top_level_grid_view.smart_folder_session_mut() {
                let parked_removed = session
                    .phase
                    .parked_root_mut()
                    .map(|grid| {
                        grid.items
                            .iter()
                            .enumerate()
                            .filter_map(|(index, item)| {
                                let path = item.drag_source_path()?;
                                smart_folder_path_is_removed(
                                    &crate::path_key::normalize_keep_drive(path),
                                    &removed,
                                )
                                .then_some(index)
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if let Some(masks) = session.item_rating_masks.as_mut() {
                    for &index in parked_removed.iter().rev() {
                        if index < masks.len() {
                            masks.remove(index);
                        }
                    }
                }
                if let Some(grid) = session.phase.parked_root_mut() {
                    retired_index = grid.remove_paths(&removed);
                }
            }
            self.retire_smart_folder_payloads(
                retired_index.map(|index| Box::new(index) as RetiredSmartFolderPayload),
            );
        }

        let confirm_affected = self
            .smart_folder_confirm_pending
            .as_ref()
            .is_some_and(|confirm| {
                confirm.snapshot.entries.iter().any(|entry| {
                    smart_folder_path_is_removed(
                        &crate::path_key::normalize_keep_drive(&entry.path),
                        &removed,
                    )
                })
            });
        if let Some(confirm) = self.smart_folder_confirm_pending.as_mut()
            && confirm_affected
        {
            self.smart_folder_removed_paths
                .entry(confirm.snapshot.definition.id)
                .or_default()
                .extend(removed.iter().cloned());
            if remove_paths_from_smart_folder_snapshot(&mut confirm.snapshot, &removed) {
                // Entry indices in the exact-count membership belong to the pre-removal snapshot.
                // A confirmed continuation can safely re-evaluate the now-smaller candidate set.
                confirm.membership = None;
                confirm.membership_revision = None;
            }
            confirm.result_count = confirm.result_count.min(confirm.snapshot.entries.len());
        }
        let pending_affected = self
            .smart_folder_prepare_pending
            .as_ref()
            .is_some_and(|pending| Some(pending.definition_id) == resident_id);
        if pending_affected {
            let retired = cancelled_smart_folder_payloads(
                None,
                self.smart_folder_prepare_pending.take(),
                None,
            );
            self.retire_smart_folder_payloads(retired);
            let restart = self
                .top_level_grid_view
                .smart_folder_session()
                .and_then(|session| {
                    Some((
                        session.root_snapshot()?.clone(),
                        session.root_resort_metadata(),
                    ))
                });
            if let Some((snapshot, reused_metadata)) = restart {
                self.start_smart_folder_prepare_inner(
                    snapshot,
                    false,
                    false,
                    HashSet::new(),
                    None,
                    reused_metadata,
                );
            }
        }
    }

    /// リネーム移行完了後は全定義の snapshot を失効させる。旧 path の即時除外は
    /// tombstone で行い、新 path はメタデータ移行完了後の authoritative scan でだけ採用する。
    pub(crate) fn refresh_smart_folders_after_rename(&mut self) {
        let reopen = self.current_smart_folder_id;
        // Path facts in every offscreen scan are stale after a rename, including a target that
        // differs from the currently visible Smart definition. Retire that request without
        // touching the old visible session or its tombstones.
        let retired_transition = self.retire_smart_folder_transition(
            crate::ui_dialogs::epub_convert::EpubConvertExit::Abort,
        );
        self.cancel_smart_folder_pending();
        if let Some(id) = reopen {
            let _ = self.refresh_smart_folder_staged(id);
        } else if retired_transition {
            self.show_feedback_warning(
                "名前変更でスマートフォルダの読み込みを中止しました。開き直してください".into(),
            );
        }
    }

    pub(crate) fn render_smart_folder_overlay(&mut self, ctx: &egui::Context) {
        if let Some(transition) = self.smart_folder_transition.as_ref()
            && matches!(
                transition.phase,
                SmartFolderTransitionPhase::RootScan(_)
                    | SmartFolderTransitionPhase::RootCount(_)
                    | SmartFolderTransitionPhase::RootPrepare(_)
                    | SmartFolderTransitionPhase::RootReady(_)
            )
        {
            let request_id = transition.request_id;
            let progress = transition.progress.clone();
            let scanning = matches!(transition.phase, SmartFolderTransitionPhase::RootScan(_));
            let counting = matches!(transition.phase, SmartFolderTransitionPhase::RootCount(_));
            let mut cancel = false;
            let id = egui::Id::unique("smart_folder_transition_progress_modal");
            steady_modal(ctx, id).show(ctx, |ui| {
                ui.set_min_width(460.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.heading(if scanning {
                        "スマートフォルダを走査中..."
                    } else if counting {
                        "スマートフォルダの件数を確認中..."
                    } else {
                        "スマートフォルダの表示を準備中..."
                    });
                });
                ui.add_space(6.0);
                if scanning {
                    ui.label(format!("対象項目: {} 件", progress.containers_found));
                    ui.label(format!("確認済みフォルダ: {} 件", progress.dirs_scanned));
                    if let Some(current_dir) = progress.current_dir.as_ref() {
                        let full_path = current_dir.to_string_lossy().into_owned();
                        ui.label("現在のフォルダ:").on_hover_text(&full_path);
                        ui.add(
                            egui::Label::new(
                                current_dir
                                    .file_name()
                                    .and_then(|name| name.to_str())
                                    .unwrap_or(&full_path),
                            )
                            .truncate(),
                        )
                        .on_hover_text(full_path);
                    }
                } else if !counting {
                    ui.label(format!(
                        "{}: {} / {} 件",
                        progress.phase.label(),
                        progress.completed,
                        progress.total
                    ));
                    if progress.total > 0 {
                        ui.add(
                            egui::ProgressBar::new(
                                progress.completed as f32 / progress.total as f32,
                            )
                            .show_percentage(),
                        );
                    }
                }
                ui.add_space(8.0);
                cancel = ui.button("中止").clicked();
            });
            if cancel {
                self.cancel_staged_smart_root_modal_request(request_id);
            }
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        if let Some(transition) = self.smart_folder_transition.as_ref()
            && let SmartFolderTransitionPhase::RootConfirm(confirm) = &transition.phase
        {
            let request_id = transition.request_id;
            let count = confirm.result_count;
            let name = confirm.snapshot.definition.name.clone();
            let mut proceed = false;
            let mut cancel = false;
            let id = egui::Id::unique("smart_folder_transition_large_confirm");
            steady_modal(ctx, id).show(ctx, |ui| {
                ui.heading("スマートフォルダを表示");
                ui.label(format!("「{name}」の結果は {count} 件です。"));
                ui.label("一覧の準備に時間とメモリを使用する可能性があります。");
                ui.horizontal(|ui| {
                    proceed = ui.button("続行").clicked();
                    cancel = ui.button("中止").clicked();
                });
            });
            if cancel {
                self.cancel_staged_smart_root_modal_request(request_id);
            } else if proceed
                && self
                    .smart_folder_transition
                    .as_ref()
                    .is_some_and(|current| current.request_id == request_id)
                && let Some(mut transition) = self.smart_folder_transition.take()
            {
                let phase =
                    std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired);
                if let SmartFolderTransitionPhase::RootConfirm(confirm) = phase {
                    let membership = (confirm.membership_revision
                        == Some(self.smart_folder_metadata_revision))
                    .then_some(confirm.membership)
                    .flatten();
                    match self.spawn_smart_transition_prepare(
                        &transition,
                        confirm.snapshot,
                        confirm.refresh,
                        confirm.tombstones_at_start,
                        membership,
                    ) {
                        Ok(pending) => {
                            transition.phase = SmartFolderTransitionPhase::RootPrepare(pending);
                            self.smart_folder_transition = Some(transition);
                        }
                        Err(message) => self.show_feedback_warning(message),
                    }
                }
            }
        }
        if let Some(confirm) = self.smart_folder_confirm_pending.as_ref() {
            let count = confirm.result_count;
            let name = confirm.snapshot.definition.name.clone();
            let mut proceed = false;
            let mut cancel = false;
            steady_modal(ctx, egui::Id::unique("smart_folder_large_confirm")).show(ctx, |ui| {
                ui.heading("スマートフォルダを表示");
                ui.label(format!("「{name}」の結果は {count} 件です。"));
                ui.label("一覧の準備に時間とメモリを使用する可能性があります。");
                ui.horizontal(|ui| {
                    if ui.button("続行").clicked() {
                        proceed = true;
                    }
                    if ui.button("中止").clicked() {
                        cancel = true;
                    }
                });
            });
            if proceed {
                if let Some(confirm) = self.smart_folder_confirm_pending.take() {
                    if confirm.generation == self.smart_folder_generation {
                        let membership = (confirm.membership_revision
                            == Some(self.smart_folder_metadata_revision))
                        .then_some(confirm.membership)
                        .flatten();
                        if let Some(membership) = membership {
                            self.start_smart_folder_prepare_after_count(
                                confirm.snapshot,
                                confirm.refresh,
                                confirm.tombstones_at_start,
                                membership,
                            );
                        } else {
                            self.start_smart_folder_prepare_after_scan(
                                confirm.snapshot,
                                confirm.refresh,
                                confirm.tombstones_at_start,
                            );
                        }
                    } else {
                        self.retire_smart_folder_payloads(std::iter::once(
                            Box::new(confirm) as RetiredSmartFolderPayload
                        ));
                    }
                }
            } else if cancel {
                self.cancel_smart_folder_pending_and_restore_origin();
            }
            return;
        }
        let Some(progress) = self.smart_folder_progress.clone() else {
            return;
        };
        let mut cancel = false;
        steady_modal(ctx, egui::Id::unique("smart_folder_progress_modal")).show(ctx, |ui| {
            // サブ展開と同じ幅・構成にして、走査中は背面の一覧を操作できないことを
            // 見た目でも明示する。処理本体と cancel の所有境界は変更しない。
            ui.set_min_width(460.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.heading(if progress.phase == SmartFolderPhase::Scanning {
                    "スマートフォルダを走査中..."
                } else {
                    "スマートフォルダの表示を準備中..."
                });
            });
            ui.add_space(6.0);
            if progress.phase == SmartFolderPhase::Scanning {
                ui.label(format!("対象項目: {} 件", progress.containers_found));
                ui.label(format!("確認済みフォルダ: {} 件", progress.dirs_scanned));
                if let Some(current_dir) = progress.current_dir.as_ref() {
                    let full_path = current_dir.to_string_lossy().into_owned();
                    ui.label("現在のフォルダ:").on_hover_text(&full_path);
                    ui.add(
                        egui::Label::new(
                            current_dir
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or(&full_path),
                        )
                        .truncate(),
                    )
                    .on_hover_text(full_path);
                }
            } else {
                ui.add(
                    egui::Label::new(format!(
                        "{}: {} / {} 件",
                        progress.phase.label(),
                        progress.completed,
                        progress.total
                    ))
                    .wrap_mode(egui::TextWrapMode::Extend),
                );
                if progress.total > 0 {
                    ui.add(
                        egui::ProgressBar::new(progress.completed as f32 / progress.total as f32)
                            .show_percentage(),
                    );
                }
            }
            ui.add_space(8.0);
            if ui.button("中止").clicked() {
                cancel = true;
            }
        });
        if cancel {
            self.cancel_smart_folder_pending_and_restore_origin();
            self.show_feedback_warning("スマートフォルダ処理を中止しました".into());
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }
}

#[cfg(test)]
#[path = "page_edit_smart_tests.rs"]
mod page_edit_item_change_tests;

#[cfg(all(test, windows))]
#[path = "smart_folder_close_focus_tests.rs"]
mod close_focus_tests;

#[cfg(all(test, windows))]
#[path = "smart_folder_archive_dialog_1046_tests.rs"]
mod archive_dialog_1046_tests;

#[cfg(test)]
pub(crate) use tests::install_rating_rule_test_root;

#[cfg(test)]
mod tests {

    #[test]
    fn shuffle_smart_folder_producer_keeps_request_seed_and_uses_full_paths() {
        let entries = [
            smart_entry("c:/a/same.zip", 0, "a"),
            smart_entry("c:/b/same.zip", 0, "b"),
            smart_entry("c:/a/other.zip", 0, "a"),
        ];
        let request = crate::rating_sort::ListingOrderRequest::Shuffle { seed: 75 };
        let keys = build_smart_entry_sort_keys_for_request(
            &entries,
            &[0, 1, 2],
            request,
            None,
            &crate::settings::GridDisplayOrder::default(),
        );
        let mut actual = vec![0, 1, 2];
        actual.sort_by(|&a, &b| {
            compare_smart_entries_for_request(request, &entries[a], &keys[a], &entries[b], &keys[b])
        });
        let mut expected = vec![0, 1, 2];
        expected.sort_by_key(|&idx| {
            crate::slideshow_shuffle::path_rank(
                75,
                &crate::adjustment_db::normalize_path(&entries[idx].path),
            )
        });
        assert_eq!(actual, expected);
        assert_ne!(keys[0].name.shuffle_rank, keys[1].name.shuffle_rank);
    }

    // §1.898: 実ドライブのルートは判定だけに渡す。本物の Shell を実パスに呼ばせない。
    // 実行経路のテストは一時フォルダ内の偽パスと差し替えを使う。
    use super::*;

    #[cfg(windows)]
    #[test]
    fn section1078_smart_input_boundaries_record_modal_refusal_once() {
        use crate::perf::close_nav::{TestCapture, TestEvent};
        type SmartInputCase = (&'static str, fn(&mut App, PathBuf));
        let cases: &[SmartInputCase] = &[
            ("smart_grid_container_navigation", |app, path| {
                let outcome = app.begin_smart_grid_container_navigation_with_admission(
                    0,
                    path,
                    false,
                    crate::app::StartupListIntent::ExplicitList,
                );
                assert!(outcome.handled);
                assert_eq!(outcome.admission, crate::app::ActionAdmission::Rejected);
            }),
            ("smart_physical_navigation", |app, path| {
                assert!(
                    app.begin_smart_physical_navigation_with_backing_at_stage(
                        path.clone(),
                        path,
                        SmartChildKind::Zip,
                        false,
                        None,
                        Some(0),
                        crate::app::StartupListIntent::ExplicitList,
                        None,
                        MainListRequestStage::Admission,
                        None,
                    )
                    .is_err()
                );
            }),
        ];
        for &(entry, attempt) in cases {
            let mut app = crate::app::tests::phase_c_support::setup_app();
            let path = app.tmp.path().join("refused.zip");
            install_proof_grid_418(&mut app, GridItem::ZipFile(path.clone()));
            let cancel =
                crate::app::archive_modal_1078_tests::visible_archive_for_refusal_diagnostics(
                    &mut app,
                );
            let context = app.projected_viewer_context_id().serial();
            let items = app.items.clone();
            let generation = app.items_generation;
            let capture = TestCapture::begin(None);

            attempt(&mut app, path);

            assert_eq!(
                capture.events(),
                vec![TestEvent::ModalRefused {
                    entry,
                    reason: "archive_convert",
                    context,
                }],
                "{entry}"
            );
            assert_eq!(app.items, items);
            assert_eq!(app.items_generation, generation);
            assert!(app.smart_folder_transition.is_none());
            assert!(!cancel.load(Ordering::Relaxed));
        }
    }

    #[cfg(windows)]
    #[test]
    fn section1078_smart_accepted_continuations_do_not_record_new_input() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("waiting.zip");
        install_proof_grid_418(&mut app, GridItem::ZipFile(path.clone()));
        let definition_id = app
            .top_level_grid_view
            .smart_folder_session()
            .unwrap()
            .definition_id;
        let synthetic = smart_folder_synthetic_path(definition_id);
        let cancel =
            crate::app::archive_modal_1078_tests::visible_archive_for_refusal_diagnostics(&mut app);
        let capture = crate::perf::close_nav::TestCapture::begin(None);

        assert!(
            app.begin_smart_physical_navigation_with_backing_at_stage(
                path.clone(),
                path,
                SmartChildKind::Zip,
                false,
                None,
                Some(0),
                crate::app::StartupListIntent::ExplicitList,
                None,
                MainListRequestStage::Continuation,
                None,
            )
            .is_err()
        );
        assert!(app.restore_smart_folder_for_synthetic_path_with_navigation(&synthetic, None));

        assert!(capture.events().iter().all(|event| !matches!(
            event,
            crate::perf::close_nav::TestEvent::ModalRefused { .. }
        )));
        assert!(!cancel.load(Ordering::Relaxed));
    }

    #[cfg(windows)]
    fn install_proof_grid_418(app: &mut crate::app::App, item: GridItem) {
        let rows = vec![item, GridItem::Folder(PathBuf::from("other-proof-row"))];
        let id = install_smart_identity_test_root_with_items(app, Default::default(), rows.clone());
        let definition = app
            .top_level_grid_view
            .smart_folder_session()
            .unwrap()
            .root_snapshot()
            .unwrap()
            .definition
            .clone();
        app.settings.smart_folders.push(definition);
        app.top_level_grid_view.replace_surface(
            super::super::top_level_grid_view::TopLevelGridSurface::SmartFolder(
                super::super::top_level_grid_view::SmartFolderViewState::root_with_navigation_entries(
                    id, smart_root_navigation_entries(&rows),
                ),
            ),
        );
        app.settings.auto_fullscreen_zip_pdf = false;
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.follow_document_reading_direction = true;
    }

    #[cfg(windows)]
    fn assert_smart_pdf_grid_open_418(enter: bool) {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("grid.pdf");
        std::fs::write(&path, b"%PDF-1.4\n").unwrap();
        let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
        install_proof_grid_418(&mut app, GridItem::PdfFile(path.clone()));
        crate::app::tests::source_kind_open_418::drive_grid_open_418(&mut app, enter);
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        assert!(matches!(
            app.smart_folder_transition.as_ref().unwrap().phase,
            SmartFolderTransitionPhase::ChildPreflight {
                child: SmartPhysicalPreflight::Pdf { .. },
                ..
            }
        ));
        pool.take().complete(2);
    }

    #[cfg(windows)]
    #[test]
    fn smart_pdf_grid_enter_keeps_row_file_proof_418() {
        assert_smart_pdf_grid_open_418(true);
    }

    #[cfg(windows)]
    #[test]
    fn smart_pdf_grid_double_click_keeps_row_file_proof_418() {
        assert_smart_pdf_grid_open_418(false);
    }

    #[cfg(windows)]
    #[test]
    fn pdf_password_1230_smart_warm_and_pages_adopt_resolved_password_with_rows() {
        for warm in [true, false] {
            let mut app = crate::app::tests::phase_c_support::setup_app();
            let path = app.tmp.path().join("smart-password.pdf");
            std::fs::write(&path, b"%PDF-1.4\n").unwrap();
            let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
            install_proof_grid_418(&mut app, GridItem::PdfFile(path.clone()));
            app.pdf_current_password = Some("previous-session".into());
            app.pdf_passwords.set(&path, "smart-saved");
            assert!(app.begin_smart_grid_container_navigation_classified(
                0,
                path.clone(),
                false,
                super::super::OpenPathKind::PdfFile(super::super::PdfFileOpenProof {
                    warm: None,
                    want_direction: true,
                }),
                None,
                super::super::StartupListIntent::ExplicitList,
                None,
                MainListRequestStage::Admission,
            ));
            let transition = app.smart_folder_transition.as_mut().unwrap();
            let SmartFolderTransitionPhase::ChildPreflight {
                root,
                child:
                    SmartPhysicalPreflight::Pdf {
                        password, handle, ..
                    },
            } = std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired)
            else {
                panic!("PDF preflight fixture");
            };
            assert!(password.as_deref() == Some("smart-saved"));
            let child = if warm {
                SmartPhysicalReady::PdfWarm {
                    page_count: 2,
                    mtime: 1,
                    file_size: 10,
                    password,
                    handle,
                }
            } else {
                drop(handle);
                SmartPhysicalReady::PdfPages {
                    pages: (0..2)
                        .map(|page_num| crate::pdf_loader::PdfPageEntry {
                            page_num,
                            mtime: 1,
                            file_size: 10,
                        })
                        .collect(),
                    direction: None,
                    password,
                }
            };
            transition.phase = SmartFolderTransitionPhase::ChildReady { root, child };
            app.poll_smart_folder(&egui::Context::default());
            // Inspect immediately after row adoption, before sidecar/verification completion.
            assert!(app.pdf_current_password.as_deref() == Some("smart-saved"));
            assert!(
                matches!(&app.items[0], GridItem::PdfPage { pdf_path, .. } if pdf_path == &path)
            );
            assert!(
                app.folder_grid_request_for_test(0)
                    .unwrap()
                    .pdf_credential
                    .resolve()
                    .as_deref()
                    == Some("smart-saved")
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn smart_document_reload_keeps_adopted_file_proof_418() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("reload.pdf");
        std::fs::write(&path, b"%PDF-1.4\n").unwrap();
        let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
        install_proof_grid_418(&mut app, GridItem::PdfFile(path.clone()));
        // This fixture starts after type resolution, independently of the grid regression.
        assert!(app.begin_smart_grid_container_navigation_classified(
            0,
            path.clone(),
            false,
            super::super::OpenPathKind::PdfFile(super::super::PdfFileOpenProof {
                warm: None,
                want_direction: true,
            }),
            None,
            super::super::StartupListIntent::ExplicitList,
            None,
            MainListRequestStage::Admission,
        ));
        pool.take().complete(2);
        let transition = app.smart_folder_transition.as_mut().unwrap();
        let SmartFolderTransitionPhase::ChildPreflight { root, .. } =
            std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired)
        else {
            panic!("document preflight");
        };
        transition.phase = SmartFolderTransitionPhase::ChildReady {
            root,
            child: SmartPhysicalReady::PdfPages {
                pages: vec![crate::pdf_loader::PdfPageEntry {
                    page_num: 0,
                    mtime: 1,
                    file_size: 1,
                }],
                direction: None,
                password: None,
            },
        };
        app.poll_smart_folder(&egui::Context::default());
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&path));
        assert!(matches!(&app.projection_recipe,
            super::super::book_materialization::ProjectionRecipe::Book(
                super::super::book_materialization::BookScope::Document(key)
            ) if key == &path));
        assert!(
            app.spread_db
                .as_ref()
                .unwrap()
                .get_state_with_fallback(&path, None)
                .needs_document_direction(true)
        );
        app.reload_current_physical_list();
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        let transition = app.smart_folder_transition.as_ref().unwrap();
        assert!(matches!(
            transition.phase,
            SmartFolderTransitionPhase::ChildPreflight {
                child: SmartPhysicalPreflight::Pdf { .. },
                ..
            }
        ));
        assert_eq!(
            transition.navigation.auto_aspect_reset_cause,
            crate::app::AutoAspectResetCause::Reload
        );
        pool.take().complete(2);
    }

    #[cfg(windows)]
    fn assert_smart_pdf_named_folder_grid_and_reload_418(enter: bool) {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let path = app.tmp.path().join("grid.pdf");
        std::fs::create_dir(&path).unwrap();
        image::RgbImage::new(8, 16)
            .save(path.join("page.png"))
            .unwrap();
        install_proof_grid_418(&mut app, GridItem::Folder(path.clone()));
        crate::app::tests::source_kind_open_418::drive_grid_open_418(&mut app, enter);
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        let scan =
            super::super::folder_scan::scan_directory_with_settings(&path, &app.settings).unwrap();
        let transition = app.smart_folder_transition.as_mut().unwrap();
        assert!(matches!(
            transition.phase,
            SmartFolderTransitionPhase::ChildPreflight {
                child: SmartPhysicalPreflight::Folder { .. },
                ..
            }
        ));
        let SmartFolderTransitionPhase::ChildPreflight { root, .. } =
            std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired)
        else {
            unreachable!();
        };
        transition.phase = SmartFolderTransitionPhase::ChildReady {
            root,
            child: SmartPhysicalReady::Folder(scan),
        };
        app.poll_smart_folder(&egui::Context::default());
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&path));
        assert_eq!(
            app.current_physical_source_kind(),
            super::super::PhysicalSourceKind::Directory
        );
        app.reload_current_physical_list();
        assert!(matches!(
            app.smart_folder_transition.as_ref().unwrap().phase,
            SmartFolderTransitionPhase::ChildPreflight {
                child: SmartPhysicalPreflight::Folder { .. },
                ..
            }
        ));
        assert!(app.pdf_enumerate_pending.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn smart_pdf_named_folder_grid_enter_and_reload_keep_directory_proof_418() {
        assert_smart_pdf_named_folder_grid_and_reload_418(true);
    }

    #[cfg(windows)]
    #[test]
    fn smart_pdf_named_folder_grid_double_click_and_reload_keep_directory_proof_418() {
        assert_smart_pdf_named_folder_grid_and_reload_418(false);
    }

    #[cfg(windows)]
    #[test]
    fn smart_dfs_keeps_root_file_proof_and_classifies_unknown_descendant_418() {
        for known_root in [false, true] {
            let mut app = crate::app::tests::phase_c_support::setup_app();
            let scope = app.tmp.path().join("scope");
            std::fs::create_dir(&scope).unwrap();
            let pdf = scope.join("dfs.pdf");
            std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
            let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
            install_proof_grid_418(
                &mut app,
                if known_root {
                    GridItem::PdfFile(pdf.clone())
                } else {
                    GridItem::Folder(scope)
                },
            );
            let state = app.top_level_grid_view.smart_folder().unwrap().clone();
            assert!(
                app.begin_smart_folder_dfs_navigation(
                    pdf,
                    SmartChildKind::Pdf,
                    None,
                    0,
                    super::super::FolderNavMode::SmartFolder {
                        state,
                        fullscreen: false
                    },
                    crate::app::HistoryTrigger::UserChosen,
                    false,
                )
                .is_ok()
            );
            let child = match &app.smart_folder_transition.as_ref().unwrap().phase {
                SmartFolderTransitionPhase::ChildPreflight { child, .. } => child,
                _ => panic!("DFS child preflight"),
            };
            if known_root {
                assert!(matches!(child, SmartPhysicalPreflight::Pdf { .. }));
                pool.take().complete(2);
            } else {
                assert!(matches!(child, SmartPhysicalPreflight::PdfSource { .. }));
            }
        }
    }

    #[test]
    fn pdf_named_directory_smart_preflight_adopts_folder_navigation_kind_418() {
        use super::super::top_level_grid_view::{
            SmartFolderPosition, SmartFolderViewState, TopLevelGridSurface,
        };
        for follow_direction in [false, true] {
            for entry in ["smart", "raw", "scanned"] {
                let mut app = crate::app::tests::phase_c_support::setup_app();
                app.active_quick_folder_slot = None;
                app.settings.auto_fullscreen_image_folders = false;
                app.settings.follow_document_reading_direction = follow_direction;
                let path = app.tmp.path().join("a.pdf");
                std::fs::create_dir_all(&path).unwrap();
                let page = path.join("page.png");
                image::RgbImage::new(8, 16).save(&page).unwrap();
                let rows = vec![
                    GridItem::PdfFile(path.clone()),
                    GridItem::Folder(app.tmp.path().join("other")),
                ];
                let id = install_smart_identity_test_root_with_items(
                    &mut app,
                    Default::default(),
                    rows.clone(),
                );
                // Real child adoption checks the resident definition against settings.
                // The identity-only fixture deliberately installs just its snapshot.
                let definition = app
                    .top_level_grid_view
                    .smart_folder_session()
                    .unwrap()
                    .root_snapshot()
                    .unwrap()
                    .definition
                    .clone();
                app.settings.smart_folders.push(definition);
                let state = SmartFolderViewState::root_with_navigation_entries(
                    id,
                    smart_root_navigation_entries(&rows),
                );
                let original_entries = Arc::clone(&state.navigation_entries);
                app.top_level_grid_view
                    .replace_surface(TopLevelGridSurface::SmartFolder(state));
                match entry {
                    "smart" => assert!(
                        app.begin_smart_physical_navigation(
                            path.clone(),
                            SmartChildKind::Pdf,
                            false,
                            None,
                            None,
                            StartupListIntent::ExplicitList
                        )
                        .is_ok()
                    ),
                    "raw" => {
                        app.load_folder(path.clone());
                        app.settle_open_path_classification_for_test();
                    }
                    "scanned" => {
                        let scan = super::super::folder_scan::scan_directory_with_settings(
                            &path,
                            &app.settings,
                        )
                        .unwrap();
                        app.load_folder_with_scan(path.clone(), Some(scan));
                    }
                    _ => unreachable!(),
                }
                if follow_direction && entry == "smart" {
                    let transition = app.smart_folder_transition.as_mut().unwrap();
                    let SmartFolderTransitionPhase::ChildPreflight {
                        child: SmartPhysicalPreflight::PdfSource { rx, .. },
                        ..
                    } = &transition.phase
                    else {
                        panic!("worker source classification")
                    };
                    let resolved = rx.recv_timeout(Duration::from_secs(10)).unwrap();
                    // Reinsert the worker result for the ordinary owner consumer.
                    let (tx, ready_rx) = mpsc::channel();
                    tx.send(resolved).unwrap();
                    if let SmartFolderTransitionPhase::ChildPreflight {
                        child: SmartPhysicalPreflight::PdfSource { rx, .. },
                        ..
                    } = &mut transition.phase
                    {
                        *rx = ready_rx;
                    }
                    app.poll_smart_folder(&egui::Context::default());
                }
                let transition = app.smart_folder_transition.as_mut().unwrap();
                let SmartFolderTransitionTarget::Child { kind, state, .. } = &transition.target
                else {
                    panic!("child target")
                };
                assert_eq!(*kind, SmartChildKind::Folder);
                // Currentness still refers to the mounted root; only adoption may replace its entries.
                assert!(Arc::ptr_eq(&state.navigation_entries, &original_entries));
                match &transition.phase {
                    SmartFolderTransitionPhase::ChildPreflight {
                        child: SmartPhysicalPreflight::Folder { rx, .. },
                        ..
                    } => {
                        let scan = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
                        transition.phase = SmartFolderTransitionPhase::ChildReady {
                            root: SmartFolderTransitionRoot::Resident,
                            child: SmartPhysicalReady::Folder(scan),
                        };
                    }
                    SmartFolderTransitionPhase::ChildReady {
                        child: SmartPhysicalReady::Folder(_),
                        ..
                    } => {}
                    _ => panic!("directory scan, never native PDF enumeration"),
                }
                app.poll_smart_folder(&egui::Context::default());
                app.finish_page_identity_preparation_for_test();
                assert_eq!(app.current_folder.as_ref(), Some(&path));
                assert_eq!(app.items, [GridItem::Image(page)]);
                let adopted = app.top_level_grid_view.smart_folder().unwrap();
                assert_eq!(adopted.navigation_entries[0].kind, SmartChildKind::Folder);
                assert!(
                    matches!(&adopted.position, SmartFolderPosition::Scoped { current, current_kind: SmartChildKind::Folder, .. } if current == &path)
                );
                assert_eq!(original_entries[0].kind, SmartChildKind::Pdf);
            }
        }
    }

    fn assert_smart_folder_finishes_with_activity_gate(paused: bool) {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("activity-gate-smart-folder");
        let child = root.join("child");
        std::fs::create_dir_all(&child).unwrap();
        let image = root.join("one.png");
        let nested_image = child.join("two.png");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(&nested_image, b"image").unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("activity gate");
        let mut filter = crate::settings::SmartFolderFilter::default();
        filter.kinds.insert(crate::settings::FacetItemKind::Image);
        definition
            .rules
            .push(crate::settings::SmartFolderRule::new(root, true, filter));
        let id = definition.id;
        app.settings.smart_folders.push(definition);
        let quiet_threshold_ms = if paused { 0 } else { 60_000 };
        app.activity_gate = Arc::new(crate::activity_gate::ActivityGate::new(quiet_threshold_ms));
        if paused {
            app.activity_gate.set_paused(true);
        } else {
            app.activity_gate.bump();
        }
        assert!(!app.activity_gate.is_idle());

        app.open_smart_folder(id, false);
        let transition = app
            .smart_folder_transition
            .as_ref()
            .expect("normal App entry must start the transition");
        let SmartFolderTransitionPhase::RootScan(pending) = &transition.phase else {
            panic!("smart folder transition must start scanning");
        };
        // Receive the real worker's terminal event without sleeps or frame polling.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match pending
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect(
                    "foreground smart folder scan must finish while the activity gate is blocked",
                ) {
                SmartFolderScanEvent::Progress(_) => {}
                SmartFolderScanEvent::Done(result) => {
                    assert_eq!(result.snapshot.definition.id, id);
                    assert_eq!(result.snapshot.diag.dirs_scanned, 2);
                    assert_eq!(result.snapshot.entries.len(), 2);
                    assert!(
                        result
                            .snapshot
                            .entries
                            .iter()
                            .any(|entry| entry.path == image)
                    );
                    assert!(
                        result
                            .snapshot
                            .entries
                            .iter()
                            .any(|entry| entry.path == nested_image)
                    );
                    break;
                }
                SmartFolderScanEvent::Cancelled => panic!("smart folder scan was cancelled"),
            }
        }
        assert!(!app.activity_gate.is_idle());
        assert_eq!(app.activity_gate.is_paused(), paused);
    }

    #[test]
    fn smart_folder_finishes_while_activity_gate_is_busy() {
        assert_smart_folder_finishes_with_activity_gate(false);
    }

    #[test]
    fn smart_folder_finishes_while_activity_gate_is_paused() {
        assert_smart_folder_finishes_with_activity_gate(true);
    }

    #[test]
    fn folder_order_removed_smart_definition_keeps_owner_until_physical_adoption() {
        use crate::folder_order::{FolderOrderSave, physical_item_key};

        let mut app = crate::app::setup_app_for_test();
        app.active_quick_folder_slot = None;
        app.settings.auto_fullscreen_image_folders = false;
        let root = app.tmp.path().join("manual-smart-return");
        std::fs::create_dir_all(&root).unwrap();
        image::RgbImage::new(2, 3).save(root.join("a.png")).unwrap();
        app.load_folder(root.clone());
        app.finish_direct_navigation_scan_for_test();
        app.finish_page_identity_preparation_for_test();
        // Seed the physical return target to verify the common scan worker
        // reads its order before retiring the synthetic owner.
        let listing_order: Vec<_> = app.items.iter().filter_map(physical_item_key).collect();
        assert!(!listing_order.is_empty());
        let actor = app.folder_order_handle().unwrap();
        actor
            .save(
                &root,
                FolderOrderSave {
                    inventory: listing_order.iter().cloned().collect(),
                    listing_order,
                    revision: 71,
                },
            )
            .unwrap();
        assert!(
            actor
                .read(&root)
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap()
                .is_some()
        );
        let mut definition = crate::settings::SmartFolderDefinition::new("manual return");
        definition.rules.push(crate::settings::SmartFolderRule::new(
            root.clone(),
            true,
            Default::default(),
        ));
        let id = definition.id;
        app.settings.smart_folders.push(definition);
        app.open_smart_folder(id, false);
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !app.items_are_smart_folder_view || app.smart_folder_busy() {
            assert!(Instant::now() < deadline, "smart folder did not adopt");
            app.poll_smart_folder(&ctx);
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        app.finish_page_identity_preparation_for_test();
        let old_folder = app.current_folder.clone();
        let old_generation = app.items_generation;
        let old_items = app.items.clone();
        app.settings
            .smart_folders
            .retain(|definition| definition.id != id);
        app.forget_smart_folder_definition(id);
        assert!(app.items_are_smart_folder_view);
        assert_eq!(app.current_smart_folder_id, Some(id));
        assert_eq!(app.current_folder, old_folder);
        assert_eq!(app.items_generation, old_generation);
        assert_eq!(app.items, old_items);
        app.finish_direct_navigation_scan_for_test();
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.current_folder.as_deref(), Some(root.as_path()));
        assert!(!app.items_are_smart_folder_view);
        assert_eq!(app.current_smart_folder_id, None);
        assert_eq!(app.items_generation, old_generation + 1);
    }

    #[test]
    fn section1853_deleted_smart_return_wait_keeps_owner_and_rejects_deleted_definition() {
        for from_child in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.active_quick_folder_slot = None;
            let target = app.tmp.path().join("smart-return");
            let child = target.join("child");
            std::fs::create_dir_all(&child).unwrap();
            let id = install_smart_identity_test_root_with_items(
                &mut app,
                Default::default(),
                vec![
                    GridItem::Folder(target.clone()),
                    GridItem::Folder(child.clone()),
                ],
            );
            let definition = app
                .top_level_grid_view
                .smart_folder_session()
                .unwrap()
                .root_snapshot()
                .unwrap()
                .definition
                .clone();
            app.settings.smart_folders = vec![definition];
            let mut state = super::super::top_level_grid_view::SmartFolderViewState::root(
                id,
                vec![target.clone()],
            );
            if from_child {
                let grid = app.take_visible_smart_folder_grid();
                let mut session = app.top_level_grid_view.take_smart_folder_session().unwrap();
                session.phase = SmartFolderOpenPhase::Child {
                    logical_path: target.clone(),
                    parked_root: SmartFolderRootPayload::Visible(grid),
                };
                app.top_level_grid_view
                    .install_smart_folder_session(session);
                assert!(state.enter_containing_path(&target));
                app.current_folder = Some(target.clone());
                app.items_are_smart_folder_view = false;
                app.items = vec![GridItem::Folder(child.clone())];
                app.thumbnails = vec![ThumbnailState::Failed];
                app.image_metas = vec![None];
                app.visible_indices = vec![0];
                app.page_identity_index = Arc::new(
                    super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                        &app.items,
                        None,
                        Default::default(),
                    ),
                );
                assert!(app.preserve_smart_folder_session_for_load(&target));
            }
            app.top_level_grid_view.replace_surface(
                super::super::top_level_grid_view::TopLevelGridSurface::SmartFolder(state.clone()),
            );
            app.smart_folder_saved_folder = Some(target.clone());
            app.address = "Smart display before return".into();
            app.smart_folder_removed_paths
                .insert(id, HashSet::from(["old tombstone".into()]));
            let before_folder = app.current_folder.clone();
            let before_items = app.items.clone();
            let before_generation = app.items_generation;
            // A user deletes the definition before calling the existing forget boundary.
            app.settings.smart_folders.clear();
            let child_scan = scan_directory_with_settings(&target, &app.settings).unwrap();
            let scans = super::super::folder_scan::caller_scan_count_for_test();
            app.forget_smart_folder_definition(id);
            assert!(app.direct_navigation_scan_pending());
            assert!(
                app.folder_pane_open_pending
                    .as_ref()
                    .unwrap()
                    .navigation
                    .as_ref()
                    .unwrap()
                    .exits_temporary_view()
            );
            assert_eq!(app.current_folder, before_folder);
            assert_eq!(app.items, before_items);
            assert_eq!(app.current_smart_folder_id, Some(id));
            assert_eq!(app.smart_folder_saved_folder.as_ref(), Some(&target));
            assert_eq!(app.top_level_grid_view.smart_folder(), Some(&state));
            assert!(app.top_level_grid_view.smart_folder_session().is_some());
            assert!(!app.smart_folder_removed_paths.contains_key(&id));
            assert!(app.smart_folder_transition.is_none());
            app.cancel_folder_pane_open(PaneOpenRestoreExit::Abandoned);
            assert_eq!(app.items_generation, before_generation);
            assert_eq!(app.items, before_items);
            assert_eq!(app.address, "Smart display before return");
            assert!(app.top_level_grid_view.smart_folder_session().is_some());

            // The retained rows are safe to operate: existing refresh admission reports the
            // missing definition, and resident-child adoption rejects its invalidated root.
            assert!(app.refresh_smart_folder_staged(id).is_none());
            assert!(
                app.begin_smart_physical_navigation(
                    target.clone(),
                    SmartChildKind::Folder,
                    false,
                    Some(child_scan),
                    None,
                    StartupListIntent::ExplicitList,
                )
                .is_ok()
            );
            app.poll_smart_folder(&egui::Context::default());
            assert!(app.smart_folder_transition.is_none());
            assert_eq!(app.current_folder, before_folder);
            assert_eq!(app.items, before_items);
            assert!(app.top_level_grid_view.smart_folder_session().is_some());

            app.forget_smart_folder_definition(id);
            app.finish_direct_navigation_scan_for_test();
            assert_eq!(
                super::super::folder_scan::caller_scan_count_for_test(),
                scans
            );
            assert_eq!(app.current_folder.as_ref(), Some(&target));
            assert_eq!(app.address, target.to_string_lossy());
            assert!(app.items.contains(&GridItem::Folder(child)));
            assert!(!app.items_are_smart_folder_view);
            assert!(app.current_smart_folder_id.is_none());
            assert!(app.smart_folder_saved_folder.is_none());
            assert!(app.top_level_grid_view.smart_folder().is_none());
            assert!(app.top_level_grid_view.smart_folder_session().is_none());
        }
    }

    #[test]
    fn section1853_cancelled_smart_origin_fallback_keeps_visible_owner_until_install() {
        let mut app = crate::app::setup_app_for_test();
        app.active_quick_folder_slot = None;
        let target = app.tmp.path().join("smart-fallback");
        std::fs::create_dir_all(target.join("child")).unwrap();
        let id = install_smart_identity_test_root_with_items(
            &mut app,
            Default::default(),
            vec![
                GridItem::Folder(target.clone()),
                GridItem::Folder(target.join("child")),
            ],
        );
        app.top_level_grid_view.replace_surface(
            super::super::top_level_grid_view::TopLevelGridSurface::SmartFolder(
                super::super::top_level_grid_view::SmartFolderViewState::root(
                    id,
                    vec![target.clone()],
                ),
            ),
        );
        app.smart_folder_saved_folder = Some(target.clone());
        let before_items = app.items.clone();
        let before_folder = app.current_folder.clone();
        let origin = super::super::top_level_grid_view::TopLevelGridRestore::SmartFolder(
            super::super::top_level_grid_view::SmartFolderViewState::root(
                uuid::Uuid::new_v4(),
                Vec::new(),
            )
            .into(),
        );
        let scans = super::super::folder_scan::caller_scan_count_for_test();
        app.restore_cancelled_smart_folder_prior(origin.clone());
        assert!(app.direct_navigation_scan_pending());
        assert!(
            app.folder_pane_open_pending
                .as_ref()
                .unwrap()
                .navigation
                .as_ref()
                .unwrap()
                .exits_temporary_view()
        );
        app.cancel_folder_pane_open(PaneOpenRestoreExit::Abandoned);
        assert_eq!(app.current_folder, before_folder);
        assert_eq!(app.items, before_items);
        assert!(app.items_are_smart_folder_view);
        assert_eq!(app.current_smart_folder_id, Some(id));
        assert_eq!(app.smart_folder_saved_folder.as_ref(), Some(&target));
        assert!(app.top_level_grid_view.smart_folder_session().is_some());
        app.restore_cancelled_smart_folder_prior(origin);
        app.finish_direct_navigation_scan_for_test();
        assert_eq!(
            super::super::folder_scan::caller_scan_count_for_test(),
            scans
        );
        assert_eq!(app.current_folder.as_ref(), Some(&target));
        assert!(!app.items_are_smart_folder_view);
        assert!(app.current_smart_folder_id.is_none());
        assert!(app.smart_folder_saved_folder.is_none());
        assert!(app.top_level_grid_view.smart_folder().is_none());
        assert!(app.top_level_grid_view.smart_folder_session().is_none());
    }

    #[test]
    fn g1_smart_real_handler_reopen_restores_legacy_flow_and_book_return() {
        use crate::app::book_materialization::{ExtractedSurface, ProjectionRecipe};
        use crate::settings::{ReadingDirection, ReadingFlow, SpreadMode};
        for saved_flow in [None, Some(ReadingFlow::Vertical)] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let mut app = crate::app::setup_app_for_test();
            app.active_quick_folder_slot = None;
            app.settings.detached_viewer_open_images_in_window = false;
            app.settings.auto_fullscreen_image_folders = true;
            app.settings.auto_fullscreen_zip_pdf = true;
            app.settings.default_spread_mode = SpreadMode::RtlCover;
            app.settings.default_reading_flow = ReadingFlow::Vertical;
            app.settings.default_reading_direction = ReadingDirection::Rtl;
            let book = app.tmp.path().join("smart-a2-original-book");
            std::fs::create_dir_all(&book).unwrap();
            for name in ["01.png", "02.png"] {
                image::RgbImage::new(2, 3).save(book.join(name)).unwrap();
            }
            // §1.853: adopt the source directory scan before checking its Book presentation.
            app.load_folder_and_finish_for_test(book.clone());
            app.settle_open_path_classification_for_test();
            app.finish_page_identity_preparation_for_test();
            assert!(matches!(app.projection_recipe, ProjectionRecipe::Book(_)));
            assert_eq!(app.spread_mode, SpreadMode::RtlCover);
            assert_eq!(app.reading_flow, ReadingFlow::Vertical);
            let mut definition = crate::settings::SmartFolderDefinition::new("A2 flow");
            definition.rules.push(crate::settings::SmartFolderRule::new(
                book.clone(),
                true,
                Default::default(),
            ));
            let id = definition.id;
            let synthetic = smart_folder_synthetic_path(id);
            if let Some(flow) = saved_flow {
                let db = app.spread_db.as_ref().unwrap();
                db.set(
                    &synthetic,
                    SpreadMode::RtlCover,
                    SpreadMode::Single,
                    ReadingFlow::Paged,
                    ReadingDirection::Ltr,
                )
                .unwrap();
                db.set_flow(
                    &synthetic,
                    flow,
                    ReadingDirection::Rtl,
                    SpreadMode::Single,
                    ReadingFlow::Paged,
                    ReadingDirection::Ltr,
                )
                .unwrap();
            }
            let stored = app
                .spread_db
                .as_ref()
                .unwrap()
                .get_state_with_fallback(&synthetic, None);
            app.settings.smart_folders = vec![definition];
            app.open_smart_folder(id, false);
            let ctx = egui::Context::default();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !app.items_are_smart_folder_view || app.smart_folder_busy() {
                assert!(Instant::now() < deadline, "Smart A2 scan did not settle");
                app.poll_smart_folder(&ctx);
                app.poll_sidecar_restore(&ctx);
                std::thread::sleep(Duration::from_millis(5));
            }
            app.finish_page_identity_preparation_for_test();
            assert_eq!(
                app.extracted_result_surface(),
                Some(ExtractedSurface::SmartFolder)
            );
            // New Smart scans use the released synthetic-key NON_BOOK restore. A moved
            // root-session return bypasses it and preserves its already accepted flow.
            let expected_flow = saved_flow.unwrap_or(ReadingFlow::Paged);
            assert_eq!(app.reading_flow, expected_flow);
            let index = app
                .items
                .iter()
                .position(|item| matches!(item, GridItem::Image(_)))
                .unwrap();
            for _ in 0..2 {
                app.open_fullscreen(index, crate::app::HistoryTrigger::UserChosen);
                assert_eq!(app.fullscreen_idx, Some(index));
                assert_eq!(app.spread_mode, SpreadMode::Single);
                assert_eq!(app.reading_flow, expected_flow);
                app.apply_fullscreen_spread_mode(&ctx, index, SpreadMode::RtlCover);
                assert_eq!(app.spread_mode, SpreadMode::Rtl);
                assert_eq!(app.reading_flow, expected_flow);
                app.close_fullscreen();
            }
            assert_eq!(
                app.spread_db
                    .as_ref()
                    .unwrap()
                    .get_state_with_fallback(&synthetic, None),
                stored
            );
            assert!(matches!(app.folder_history_back_target(),
                Some(super::super::FolderNavHistoryTarget::Path(path)) if path == &book));
            app.dispatch_main_folder_history_input(super::super::FolderHistoryDirection::Back);
            app.settle_open_path_classification_for_test();
            app.finish_history_restore_preparation_for_test();
            assert_eq!(app.current_folder.as_deref(), Some(book.as_path()));
            assert!(matches!(app.projection_recipe, ProjectionRecipe::Book(_)));
            assert_eq!(app.spread_mode, SpreadMode::RtlCover);
            assert_eq!(app.reading_flow, ReadingFlow::Vertical);
            assert_eq!(app.reading_direction, ReadingDirection::Rtl);
        }
    }

    #[test]
    fn section1339_smart_grid_classification_row_removal_cannot_reinterpret_original_path() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.active_quick_folder_slot = None;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.skip_epub_if_pdf_exists = false;
        let source = app.tmp.path().join("smart-classification-row-owner");
        std::fs::create_dir_all(&source).unwrap();
        let before = source.join("00-before.zip");
        let target = source.join("01-target.epub");
        let after = source.join("02-after.zip");
        for path in [&before, &after] {
            let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
            writer
                .start_file("page.jpg", zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut writer, b"page").unwrap();
            writer.finish().unwrap();
        }
        std::fs::write(&target, b"EPUB classification candidate").unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("Row owner");
        definition.rules.push(crate::settings::SmartFolderRule::new(
            source,
            true,
            Default::default(),
        ));
        let id = definition.id;
        app.settings.smart_folders = vec![definition];
        let ctx = egui::Context::default();
        app.open_smart_folder(id, false);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !app.items_are_smart_folder_view || app.smart_folder_transition.is_some() {
            assert!(Instant::now() < deadline, "Smart root did not become ready");
            app.poll_smart_folder(&ctx);
            app.poll_search(&ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        app.finish_page_identity_preparation_for_test();
        assert!(matches!(app.items.as_slice(),
            [GridItem::ZipFile(first), GridItem::PdfFile(middle), GridItem::ZipFile(last)]
                if first == &before && middle == &target && last == &after));
        let source_folder = app.current_folder.clone();
        let facet = app.facet_navigation.clone();
        let history = app.folder_nav_history_snapshot();
        app.selected = Some(1);
        assert!(
            app.open_grid_container_with_mode(
                &ctx,
                1,
                super::super::GridContainerOpenMode::PageList,
                "section1339-row-classification",
            )
            .is_none()
        );
        let mut candidate = app
            .top_level_grid_view
            .take_open_path_classification()
            .expect("real Smart grid classification request");
        assert_eq!(candidate.path.as_path(), target.as_path());
        assert!(matches!(
            candidate.continuation.as_deref(),
            Some(super::super::ClassifiedOpenContinuation::SmartGrid { index: 1, .. })
        ));
        let (tx, rx) = mpsc::channel();
        candidate.rx = rx;
        app.top_level_grid_view
            .set_open_path_classification(Some(candidate));

        app.remove_items_batch(&[0]);
        assert!(matches!(app.items.as_slice(),
            [GridItem::PdfFile(original), GridItem::ZipFile(shifted)]
                if original == &target && shifted == &after));
        let remaining_rows = app.items.clone();
        tx.send(Ok(super::super::ClassifiedOpenPath {
            rar_volume_proof: None,
            kind: super::super::OpenPathKind::File,
            folder_scan: None,
        }))
        .unwrap();
        app.poll_open_path_classification(&ctx);

        assert!(app.top_level_grid_view.open_path_classification().is_none());
        assert!(
            app.smart_folder_transition.is_none(),
            "a removed preceding row must not lend its successor's ZIP kind to the original EPUB"
        );
        assert!(app.archive_convert.is_none());
        assert_eq!(app.current_folder, source_folder);
        assert_eq!(app.items, remaining_rows);
        assert_eq!(app.facet_navigation, facet);
        assert_eq!(
            app.folder_nav_history_snapshot().back_stack,
            history.back_stack
        );
        assert_eq!(
            app.folder_nav_history_snapshot().forward_stack,
            history.forward_stack
        );
        assert!(
            !app.begin_smart_grid_container_navigation_classified(
                1,
                target,
                false,
                super::super::OpenPathKind::File,
                None,
                super::super::StartupListIntent::ExplicitList,
                None,
                MainListRequestStage::Admission,
            ),
            "the native classified adapter must validate the captured row identity too"
        );
        assert!(app.smart_folder_transition.is_none());
    }

    fn stage_smart_epub_conversion(app: &mut App) -> (PathBuf, crate::app::OpenRequestOwner) {
        stage_smart_epub_conversion_at_path(app, PathBuf::from("C:/books/smart-book.epub"))
    }

    fn stage_smart_epub_conversion_at_path(
        app: &mut App,
        path: PathBuf,
    ) -> (PathBuf, crate::app::OpenRequestOwner) {
        use crate::app::{
            MainGridArchiveTransitionIntent, OpenRequestOwner, PdfOpenFailure, PdfOpenFailureRoute,
            SmartGridArchiveOwner,
        };
        let source = SmartChildSource::try_new(path.clone(), path.clone()).unwrap();
        let lease = app.smart_folder_source_lease().unwrap();
        let request_id = app.smart_folder_transition_sequence.wrapping_add(1);
        app.smart_folder_transition_sequence = request_id;
        app.smart_folder_transition = Some(Box::new(SmartFolderTransition {
            restore_intent: super::StartupListIntent::ExplicitList,

            request_id,
            navigation: app.capture_main_list_navigation(
                super::MainHistoryOperation::Direct(
                    crate::app::DirectNavigationPurpose::Navigation,
                ),
                super::MainListSourceProof::Surface(lease),
            ),
            intent: SmartTransitionIntent::Direct { origin: None },
            target: SmartFolderTransitionTarget::Child {
                state: super::super::top_level_grid_view::SmartFolderViewState::root(
                    uuid::Uuid::new_v4(),
                    vec![path.clone()],
                ),
                source,
                kind: SmartChildKind::Pdf,
                auto_fullscreen: false,
                effects: SmartPhysicalOpenEffects::default(),
                archive_commit: None,
            },
            progress: SmartFolderProgress::default(),
            phase: SmartFolderTransitionPhase::ChildPreflight {
                root: SmartFolderTransitionRoot::Resident,
                child: SmartPhysicalPreflight::EpubConvert,
            },
        }));
        let owner = OpenRequestOwner::MainGridArchive(MainGridArchiveTransitionIntent {
            source_path: path.clone(),
            reading_history_return_from: None,
            suppress_rating_filter: false,
            suppress_facet_filter: false,
            smart_folder_owner: SmartGridArchiveOwner::Transition(request_id),
            collection_grid_owner: None,
            rating_grid_owner: None,
        });
        app.settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
        assert_eq!(
            app.route_pdf_open_failure(
                owner.clone(),
                &path,
                PdfOpenFailure::NotConverted,
                crate::app::StartupListIntent::ExplicitList,
            ),
            PdfOpenFailureRoute::ConversionDialogOpened,
        );
        (path, owner)
    }

    fn smart_epub_waiting(app: &App) -> bool {
        app.smart_folder_transition
            .as_ref()
            .is_some_and(|transition| {
                matches!(
                    transition.phase,
                    SmartFolderTransitionPhase::ChildPreflight {
                        child: SmartPhysicalPreflight::EpubConvert,
                        ..
                    }
                )
            })
    }

    #[test]
    fn smart_epub_child_owns_read_lease_through_preflight_and_ready() {
        let mut app = crate::app::setup_app_for_test();
        let (source, _) = stage_smart_epub_conversion(&mut app);
        // The transition must protect the book independently of the conversion dialog.
        app.epub_convert = None;
        assert!(crate::pdf_loader::acquire_epub_delete_coverage(&source).is_err());
        app.smart_folder_transition.as_mut().unwrap().phase =
            SmartFolderTransitionPhase::ChildReady {
                root: SmartFolderTransitionRoot::Resident,
                child: SmartPhysicalReady::PdfPages {
                    pages: vec![crate::pdf_loader::PdfPageEntry {
                        page_num: 0,
                        mtime: 1,
                        file_size: 1,
                    }],
                    direction: None,
                    password: None,
                },
            };
        assert!(crate::pdf_loader::acquire_epub_delete_coverage(&source).is_err());
        app.smart_folder_transition = None;
        assert!(crate::pdf_loader::acquire_epub_delete_coverage(&source).is_ok());
    }

    #[test]
    fn epub_valid_smart_pdf_child_published_restarts_pdf_preflight() {
        let mut app = crate::app::setup_app_for_test();
        let (_path, _owner) = stage_smart_epub_conversion(&mut app);
        assert!(smart_epub_waiting(&app));
        app.epub_convert.as_mut().unwrap().deferred_fullscreen = Some(DeferredFsReopen {
            viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
            history_trigger: HistoryTrigger::UserChosen,
            resume_slideshow: false,
            target: DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation),
            position: (false).into(),
            from_explicit_open: false,
            preserve_after_password_prompt: false,
        });
        app.fs_nav_locked_gen = Some(7);
        let publish = app
            .epub_convert
            .as_mut()
            .unwrap()
            .fake_published_sender_for_test();
        publish();
        let ctx = egui::Context::default();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(app.epub_convert.is_none());
        assert_eq!(app.fs_nav_locked_gen, None);
        assert!(
            app.smart_folder_transition
                .as_ref()
                .is_some_and(|transition| matches!(
                    transition.phase,
                    SmartFolderTransitionPhase::ChildPreflight {
                        child: SmartPhysicalPreflight::Pdf { .. },
                        ..
                    }
                ))
        );
    }

    #[test]
    fn smart_saved_epub_pdf_adoption_does_not_write_pdf_favorite_view() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.active_quick_folder_slot = None;
        app.settings.remember_favorite_view_state = true;
        app.settings.skip_epub_if_pdf_exists = false;
        let source = app.tmp.path().join("smart-saved-epub-favorite");
        std::fs::create_dir_all(&source).unwrap();
        let epub = source.join("book.epub");
        let pdf = source.join("book.pdf");
        std::fs::write(&epub, b"EPUB awaiting Save PDF").unwrap();
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let pdf_favorite = crate::settings::FavoriteEntry::new("PDF alias".into(), pdf.clone());
        let pdf_favorite_id = pdf_favorite.id;
        app.settings.favorites.push(pdf_favorite);

        let mut definition = crate::settings::SmartFolderDefinition::new("Smart Saved EPUB");
        definition.rules.push(crate::settings::SmartFolderRule::new(
            source,
            true,
            Default::default(),
        ));
        let id = definition.id;
        app.settings.smart_folders = vec![definition];
        let ctx = egui::Context::default();
        app.open_smart_folder(id, false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !app.items_are_smart_folder_view
            || app.smart_folder_transition.is_some()
            || app.sidecar_restore_active()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "Smart root did not become idle"
            );
            app.poll_smart_folder(&ctx);
            app.poll_sidecar_restore(&ctx);
            app.poll_search(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!app.favorite_view_states.contains_key(&pdf_favorite_id));
        let index = app
            .items
            .iter()
            .position(|item| {
                item.drag_source_path()
                    .is_some_and(|path| crate::folder_tree::path_eq(path, &epub))
            })
            .expect("EPUB root row");
        app.selected = Some(index);
        assert!(app.begin_smart_grid_container_navigation_classified(
            index,
            epub.clone(),
            false,
            super::OpenPathKind::File,
            None,
            crate::app::StartupListIntent::ExplicitList,
            None,
            MainListRequestStage::Admission,
        ));
        let transition = app.smart_folder_transition.as_mut().unwrap();
        let request_id = transition.request_id;
        let root =
            match std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired) {
                SmartFolderTransitionPhase::ChildPreflight { root, .. } => root,
                _ => panic!("Smart EPUB child must be in preflight"),
            };
        transition.phase = SmartFolderTransitionPhase::ChildPreflight {
            root,
            child: SmartPhysicalPreflight::EpubConvert,
        };
        let owner =
            super::OpenRequestOwner::MainGridArchive(super::MainGridArchiveTransitionIntent {
                source_path: epub.clone(),
                reading_history_return_from: None,
                suppress_rating_filter: false,
                suppress_facet_filter: false,
                smart_folder_owner: super::SmartGridArchiveOwner::Transition(request_id),
                collection_grid_owner: None,
                rating_grid_owner: None,
            });
        assert!(app.supply_smart_saved_epub_pdf(&epub, &pdf, &owner));
        let transition = app.smart_folder_transition.as_mut().unwrap();
        let root =
            match std::mem::replace(&mut transition.phase, SmartFolderTransitionPhase::Retired) {
                SmartFolderTransitionPhase::ChildPreflight { root, .. } => root,
                _ => panic!("Save PDF must resume PDF preflight"),
            };
        transition.phase = SmartFolderTransitionPhase::ChildReady {
            root,
            child: SmartPhysicalReady::PdfPages {
                pages: vec![crate::pdf_loader::PdfPageEntry {
                    page_num: 0,
                    mtime: 1,
                    file_size: 1,
                }],
                direction: None,
                password: None,
            },
        };
        app.poll_smart_folder(&ctx);
        assert!(matches!(app.items.as_slice(), [GridItem::PdfPage { .. }]));
        assert!(app.smart_folder_session_owns_load(&epub));
        assert!(
            app.favorite_view_states.get(&pdf_favorite_id).is_none(),
            "the physical PDF alias must not acquire the Smart EPUB's favorite view"
        );
    }

    #[test]
    fn saved_epub_pdf_uses_pdf_load_path_and_preserves_smart_epub_parent() {
        let mut app = crate::app::setup_app_for_test();
        let (epub, owner) = stage_smart_epub_conversion(&mut app);
        let pdf = epub.with_extension("pdf");
        assert!(app.supply_smart_saved_epub_pdf(&epub, &pdf, &owner));
        let transition = app.smart_folder_transition.as_ref().unwrap();
        assert!(matches!(&transition.target,
            SmartFolderTransitionTarget::Child { source, kind: SmartChildKind::Pdf, .. }
                if source.logical_source == epub && source.load_path == pdf));
        assert!(matches!(
            transition.phase,
            SmartFolderTransitionPhase::ChildPreflight {
                child: SmartPhysicalPreflight::Pdf { .. },
                ..
            }
        ));
    }

    #[test]
    fn origin1345_smart_saved_pdf_removes_only_original_page_selection() {
        for recorded in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let (epub, owner) = stage_smart_epub_conversion(&mut app);
            let pdf = epub.with_extension("pdf");
            let cursor = crate::settings::ListCursorHint {
                name: "previous.jpg".into(),
                rows_above: Some(2),
            };
            let target = crate::settings::StartupListTarget::PhysicalList {
                logical_path: epub.clone(),
                zip_prefix: None,
            };
            app.smart_folder_transition.as_mut().unwrap().restore_intent =
                super::StartupListIntent::RestoreList {
                    target: target.clone(),
                    cursor: Some(cursor.clone()),
                    origin_page: recorded.then(|| super::startup_list_restore::OriginPageTarget {
                        request_id: 1345,
                        origin: crate::book_page_origin::PageOrigin::DocumentPage {
                            document: epub.clone(),
                            page: 8,
                        },
                    }),
                };
            assert!(app.supply_smart_saved_epub_pdf(&epub, &pdf, &owner));
            assert_eq!(
                app.smart_folder_transition.as_ref().unwrap().restore_intent,
                super::StartupListIntent::RestoreList {
                    target,
                    cursor: Some(cursor),
                    origin_page: None
                }
            );
        }
    }

    #[test]
    fn saved_epub_pdf_without_placeholders_keeps_pdf_preflight_418() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        let epub = app.tmp.path().join("saved-book.epub");
        let (epub, owner) = stage_smart_epub_conversion_at_path(&mut app, epub);
        let pdf = epub.with_extension("pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
        app.settings.follow_document_reading_direction = true;
        assert!(
            app.spread_db
                .as_ref()
                .unwrap()
                .get_state_with_fallback(&pdf, None)
                .needs_document_direction(true)
        );
        assert!(app.supply_smart_saved_epub_pdf(&epub, &pdf, &owner));
        let transition = app.smart_folder_transition.as_ref().unwrap();
        assert!(matches!(&transition.target,
            SmartFolderTransitionTarget::Child { source, kind: SmartChildKind::Pdf, .. }
                if source.logical_source == epub && source.load_path == pdf));
        assert!(matches!(&transition.phase,
            SmartFolderTransitionPhase::ChildPreflight {
                child: SmartPhysicalPreflight::Pdf { path, warm: None, .. }, ..
            } if path == &pdf));
        // Keep the fake pool registered until the asynchronous worker has selected it;
        // this also proves that the saved-file continuation reached PDF enumeration.
        pool.take().complete(1);
    }

    #[test]
    fn epub_smart_wait_ends_on_dialog_close() {
        let mut app = crate::app::setup_app_for_test();
        stage_smart_epub_conversion(&mut app);
        assert!(app.epub_conversion_owner_is_current(app.epub_convert.as_ref().unwrap()));
        app.epub_convert.as_mut().unwrap().phase =
            crate::ui_dialogs::epub_convert::EpubConvertPhase::Error("test".into());
        let ctx = egui::Context::default();
        let _ = ctx
            .run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(app.epub_convert.is_some());
        assert!(smart_epub_waiting(&app));
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx
            .run_pass(input, |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert!(app.epub_convert.is_none());
        assert!(app.smart_folder_transition.is_none());
    }

    #[test]
    fn epub_smart_abort_preserves_later_history_and_restores_address() {
        let mut app = crate::app::setup_app_for_test();
        app.active_quick_folder_slot = None;
        let previous = PathBuf::from("C:/books/previous");
        app.current_folder = Some(previous.clone());
        let (epub, _) = stage_smart_epub_conversion(&mut app);
        app.address = epub.to_string_lossy().into_owned();

        app.folder_nav_back_stack
            .push(super::super::FolderNavHistoryEntry::new(
                super::super::FolderNavHistoryTarget::Path(PathBuf::from("C:/books/intermediate")),
                super::super::FacetRoute::root(super::super::FacetScope::path(Path::new(
                    "C:/books/intermediate",
                ))),
            ));

        app.cancel_smart_folder_pending_and_restore_origin();
        assert!(app.epub_convert.is_none());
        assert!(app.smart_folder_transition.is_none());
        assert_eq!(app.folder_nav_back_stack.len(), 1);
        assert_eq!(app.address, previous.to_string_lossy());
    }

    #[test]
    fn epub_smart_wait_ends_on_replacement() {
        let mut app = crate::app::setup_app_for_test();
        stage_smart_epub_conversion(&mut app);
        let next = PathBuf::from("C:/books/next.epub");
        assert_eq!(
            app.route_pdf_open_failure(
                crate::app::OpenRequestOwner::Navigation,
                &next,
                crate::app::PdfOpenFailure::NotConverted,
                crate::app::StartupListIntent::ExplicitList,
            ),
            crate::app::PdfOpenFailureRoute::ConversionDialogOpened,
        );
        assert_eq!(app.epub_convert.as_ref().unwrap().src_path, next);
        assert!(!smart_epub_waiting(&app));
    }

    #[test]
    fn epub_smart_modal_blocks_superseding_open_until_cancel() {
        let mut app = crate::app::setup_app_for_test();
        stage_smart_epub_conversion(&mut app);
        let temp = tempfile::TempDir::new().unwrap();
        let next = temp.path().join("next-folder");
        std::fs::create_dir(&next).unwrap();
        let before = app.current_folder.clone();
        app.load_folder(next.clone());
        assert!(app.epub_convert.is_some());
        assert!(smart_epub_waiting(&app));
        assert_eq!(app.current_folder, before);
        app.finish_epub_convert(crate::ui_dialogs::epub_convert::EpubConvertExit::Abort);
        app.load_folder_and_finish_for_test(next.clone());
        assert_eq!(app.current_folder.as_deref(), Some(next.as_path()));
    }

    #[cfg(windows)]
    #[test]
    fn epub_smart_wait_ends_on_context_pause() {
        let mut app = crate::app::setup_app_for_test();
        stage_smart_epub_conversion(&mut app);
        app.pause_mounted_background_work_keep_current_frame();
        assert!(app.epub_convert.is_none());
        assert!(!smart_epub_waiting(&app));
    }

    #[test]
    fn pdf_password_1244_smart_preflight_preserves_credential_origin() {
        for origin in [
            super::super::PdfPasswordOrigin::Entered { save: false },
            super::super::PdfPasswordOrigin::Saved,
            super::super::PdfPasswordOrigin::Session,
        ] {
            let path = PathBuf::from("C:/books/password-origin.pdf");
            let handle = crate::pdf_loader::completed_enumerate_result_handle(
                &path,
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    crate::pdf_loader::PdfReadError::PasswordRequired,
                )),
            );
            let result = SmartPhysicalPreflight::Pdf {
                path: path.clone(),
                password: Some(super::super::PdfOpenPassword {
                    value: "redacted-test-value".into(),
                    origin,
                }),
                handle,
                warm: None,
            }
            .poll();
            assert!(matches!(
                result,
                SmartPhysicalPoll::PasswordRequired { path: actual, origin: Some(actual_origin) }
                    if actual == path && actual_origin == origin
            ));
        }
    }

    #[cfg(windows)]
    #[test]
    fn pdf_password_1244_smart_password_prompt_uses_attempt_origin() {
        for origin in [
            super::super::PdfPasswordOrigin::Entered { save: false },
            super::super::PdfPasswordOrigin::Saved,
            super::super::PdfPasswordOrigin::Session,
        ] {
            let mut app = crate::app::tests::phase_c_support::setup_app();
            let a = app.tmp.path().join("mounted.pdf");
            let path = app.tmp.path().join("smart-password.pdf");
            std::fs::write(&path, b"%PDF-1.4\n").unwrap();
            let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
            install_proof_grid_418(&mut app, GridItem::PdfFile(path.clone()));
            app.current_folder = Some(a);
            app.pdf_current_password = Some("mounted-session".into());
            if origin == super::super::PdfPasswordOrigin::Saved {
                app.pdf_passwords.set(&path, "saved-value");
            }
            assert!(app.begin_smart_grid_container_navigation_classified(
                0,
                path.clone(),
                false,
                super::super::OpenPathKind::PdfFile(super::super::PdfFileOpenProof {
                    warm: None,
                    want_direction: false,
                }),
                None,
                super::super::StartupListIntent::ExplicitList,
                None,
                MainListRequestStage::Admission,
            ));
            let fail = |app: &mut App| {
                assert!(app.replace_staged_pdf_enumeration_for_test(
                    &path,
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        crate::pdf_loader::PdfReadError::PasswordRequired,
                    )),
                ));
                app.poll_smart_folder(&egui::Context::default());
            };
            fail(&mut app);
            if origin == (super::super::PdfPasswordOrigin::Entered { save: false }) {
                assert!(app.retry_smart_pdf_password_request("entered-value".into(), false));
                fail(&mut app);
            }
            assert_eq!(app.pdf_password_error.is_some(), origin.reports_invalid());
            assert!(app.pdf_current_password.as_deref() == Some("mounted-session"));
            assert_eq!(
                app.pdf_passwords.get(&path).is_some(),
                origin == super::super::PdfPasswordOrigin::Saved
            );
            assert!(app.cancel_smart_pdf_password_request());
            assert!(app.pdf_current_password.as_deref() == Some("mounted-session"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn pdf_password_1244_smart_and_prepared_dfs_success_remove_stale_saved_value() {
        use crate::app::collection_navigation::PhysicalHistoryPreflightPayload as Payload;
        use crate::app::{
            FolderNavMode, HistoryTrigger, OpenPathKind, PdfFileOpenProof,
            PhysicalHistoryDfsContinuation, StartupListIntent,
        };
        for dfs in [false, true] {
            let mut app = crate::app::tests::phase_c_support::setup_app();
            let path = app.tmp.path().join("smart-stale.pdf");
            std::fs::write(&path, b"%PDF-1.4\n").unwrap();
            let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
            install_proof_grid_418(&mut app, GridItem::PdfFile(path.clone()));
            app.settings.follow_document_reading_direction = false;
            app.pdf_passwords.set(&path, "old-value");
            if dfs {
                assert!(app.adopt_prepared_smart_dfs(
                    path.clone(),
                    path.clone(),
                    SmartChildKind::Pdf,
                    Payload::PdfPasswordRequired,
                    None,
                    PhysicalHistoryDfsContinuation {
                        queued_steps: 0,
                        mode: FolderNavMode::Grid,
                        history_trigger: HistoryTrigger::UserChosen,
                        restore_video_tile: false,
                        resume_slideshow: false,
                        fullscreen: false,
                        target: None,
                    },
                    StartupListIntent::ExplicitList,
                ));
            } else {
                assert!(app.begin_smart_grid_container_navigation_classified(
                    0,
                    path.clone(),
                    false,
                    OpenPathKind::PdfFile(PdfFileOpenProof {
                        warm: None,
                        want_direction: false
                    }),
                    None,
                    StartupListIntent::ExplicitList,
                    None,
                    MainListRequestStage::Admission,
                ));
                assert!(app.replace_staged_pdf_enumeration_for_test(
                    &path,
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        crate::pdf_loader::PdfReadError::PasswordRequired
                    ))
                ));
            }
            let ctx = egui::Context::default();
            app.poll_smart_folder(&ctx);
            assert!(app.pdf_passwords.get(&path).as_deref() == Some("old-value"));
            assert!(app.retry_smart_pdf_password_request("new-value".into(), false));
            assert!(app.replace_staged_pdf_enumeration_for_test(
                &path,
                Ok(vec![crate::pdf_loader::PdfPageEntry {
                    page_num: 0,
                    mtime: 1,
                    file_size: 10
                },])
            ));
            // The first poll accepts the pages, the second one adopts the child.
            app.poll_smart_folder(&ctx);
            app.poll_smart_folder(&ctx);
            assert_eq!(app.current_folder.as_deref(), Some(path.as_path()));
            app.finish_page_identity_preparation_for_test();
            assert!(app.pdf_current_password.as_deref() == Some("new-value"));
            // Smart adoption hands the store change to the ordinary enumeration tail.
            app.poll_pdf_enumerate();
            assert!(app.pdf_enumerate_pending.is_none());
            assert!(app.pdf_current_password.as_deref() == Some("new-value"));
            assert!(app.pdf_passwords.get(&path).is_none());
            assert!(app.pdf_password_dialog_path().is_none());
        }
    }

    #[test]
    fn epub_pdf_preflight_preserves_typed_failures() {
        let path = PathBuf::from("C:/books/book.epub");
        for error in [
            crate::pdf_loader::PdfReadError::NotConverted,
            crate::pdf_loader::PdfReadError::EpubUnavailable {
                reason: "起動時の確認に失敗".into(),
            },
        ] {
            let io_error = std::io::Error::new(error.kind(), error);
            let handle = crate::pdf_loader::completed_enumerate_result_handle(&path, Err(io_error));
            let result = SmartPhysicalPreflight::Pdf {
                path: path.clone(),
                password: None,
                handle,
                warm: None,
            }
            .poll();
            assert!(matches!(
                result,
                SmartPhysicalPoll::OpenFailure { path: source, failure: crate::app::PdfOpenFailure::NotConverted | crate::app::PdfOpenFailure::EpubUnavailable(_) }
                    if source == path
            ));
        }
    }

    fn rule(
        id: uuid::Uuid,
        source: PathBuf,
        enabled: bool,
        include_descendants: bool,
        filter: crate::settings::SmartFolderFilter,
    ) -> crate::settings::SmartFolderRule {
        crate::settings::SmartFolderRule {
            id,
            source,
            enabled,
            include_descendants,
            filter,
        }
    }

    fn smart_entry(path: &str, source_order: usize, relative_parent: &str) -> SmartFolderEntry {
        SmartFolderEntry {
            source_id: uuid::Uuid::new_v4(),
            source_root: PathBuf::from(r"C:\Books"),
            source_order,
            relative_parent: PathBuf::from(relative_parent),
            path: PathBuf::from(path),
            kind: SmartFolderEntryKind::Zip,
            mtime: 0,
            file_size: Some(1),
            matching_rule_indices: vec![0],
        }
    }

    pub(crate) fn install_rating_rule_test_root(
        app: &mut crate::app::App,
        root: PathBuf,
        entries: &[(&str, SmartFolderEntryKind, u8)],
        allowed: [bool; 6],
        defer_video_result: bool,
    ) -> Vec<String> {
        std::fs::create_dir_all(&root).unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("test-rating-rule");
        let rule_id = uuid::Uuid::new_v4();
        let mut filter = crate::settings::SmartFolderFilter::default();
        filter.ratings = allowed;
        definition
            .rules
            .push(rule(rule_id, root.clone(), true, true, filter));
        let mut keys = Vec::new();
        let snapshot_entries = entries
            .iter()
            .map(|(name, kind, stars)| {
                let path = root.join(name);
                if *kind == SmartFolderEntryKind::Folder {
                    std::fs::create_dir_all(&path).unwrap();
                } else {
                    std::fs::write(&path, b"test").unwrap();
                }
                let key = crate::adjustment_db::normalize_path(&path);
                app.rating_db
                    .as_ref()
                    .unwrap()
                    .set_user_rating(&key, *stars, None)
                    .unwrap();
                keys.push(key);
                let mut entry = smart_entry(path.to_str().unwrap(), 0, "");
                entry.source_id = rule_id;
                entry.source_root = root.clone();
                entry.kind = *kind;
                entry
            })
            .collect::<Vec<_>>();
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(snapshot_entries),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let (tx, _rx) = mpsc::channel();
        let mut prepared = prepare_smart_folder(
            snapshot,
            crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::FileName),
            app.rating_session_write_generation,
            crate::settings::GridDisplayOrder::default(),
            false,
            false,
            HashSet::new(),
            HashSet::new(),
            true,
            false,
            false,
            None,
            None,
            SmartFolderPrepareResources::default(),
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap()
        .unwrap();
        if defer_video_result {
            prepared.video_items.clear();
        }
        assert!(app.install_prepared_smart_folder(prepared));
        keys
    }

    #[test]
    fn automatic_listing_requeries_smart_rating_entrant_without_advancing_generation() {
        let mut env = crate::app::setup_app_for_test();
        let root = env.tmp.path().join("auto-tag-smart-entrant");
        let keys = install_rating_rule_test_root(
            &mut env.app,
            root,
            &[
                ("a.jpg", SmartFolderEntryKind::Image, 5),
                ("b.jpg", SmartFolderEntryKind::Image, 4),
            ],
            [false, false, false, false, false, true],
            false,
        );
        let app = &mut env.app;
        app.auto_tag_dictionary = Some(Box::new(crate::auto_tags::AutoTagDisplayStartup::Ready {
            display: crate::auto_tags::AutoTagDisplaySettings::new(
                crate::auto_tags::AutoTagReadPolicy::from_settings(&app.settings),
                Arc::new(crate::tag_dictionary::TagDictionary::bundled(0)),
                app.settings.auto_tag_name_mode,
            ),
            warning: None,
        }));
        assert_eq!(app.items.len(), 1);
        app.seed_confirmed_unclassified_auto_tags_for_test();
        app.settings.content_category_filter[0] = false;
        app.rebuild_visible_indices();
        assert!(app.visible_indices.is_empty());
        let generation = app.items_generation;
        app.write_user_ratings_shared(&[(keys[1].clone(), 5, None)])
            .unwrap();
        wait_for_smart_rating_membership(app);
        assert_eq!(app.items.len(), 2);
        assert_eq!(app.items_generation, generation);
        assert!(!app.passes_content_category_filter(0));
        assert!(
            app.passes_content_category_filter(1),
            "only the new key is pending"
        );
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.poll_main_auto_tag_listing(&ctx);
            if !app.passes_content_category_filter(1) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "automatic listing read did not finish"
            );
            std::thread::yield_now();
        }
        assert!(app.visible_indices.is_empty());
        assert_eq!(app.items_generation, generation);
    }

    fn wait_for_smart_rating_membership(app: &mut crate::app::App) {
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.poll_sidecar_restore(&ctx);
            app.poll_smart_folder_rating_membership(&ctx);
            if !app.sidecar_restore_active()
                && app
                    .top_level_grid_view
                    .smart_folder_session()
                    .is_some_and(|session| session.rating_membership_pending.is_none())
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "smart rating membership timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            app.top_level_grid_view
                .smart_folder_session()
                .is_some_and(|session| session.rating_membership_pending.is_none())
        );
    }

    fn wait_for_local_search(app: &mut crate::app::App, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.search_pending.is_some() && Instant::now() < deadline {
            app.poll_search(ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.search_pending.is_none());
    }

    #[test]
    fn smart_folder_rating_keys_sort_rows_with_complete_facts() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().unwrap();
        let db = crate::rating_db::RatingDb::open_at(tmp.path().join("ratings.db")).unwrap();
        let entries = ["a.zip", "b.zip", "c.zip"]
            .map(|name| smart_entry(&format!(r"C:\Books\{name}"), 0, ""));
        let keys = entries
            .iter()
            .map(|entry| crate::adjustment_db::normalize_path(&entry.path))
            .collect::<Vec<_>>();
        db.set_user_rating(&keys[0], 1, None).unwrap();
        db.set_user_rating(&keys[1], 5, None).unwrap();
        let facts = db.get_many_complete(&keys, 11).unwrap();
        let request =
            crate::rating_sort::ListingOrderRequest::Rating(crate::rating_sort::RatingSortSpec {
                direction: crate::rating_sort::RatingSortDirection::Desc,
                unrated_position: Default::default(),
            });
        let sort_keys = build_smart_entry_sort_keys_for_request(
            &entries,
            &[0, 1, 2],
            request,
            Some(&facts),
            &crate::settings::GridDisplayOrder::default(),
        );
        let mut positions = [0, 1, 2];
        positions.sort_by(|a, b| {
            compare_smart_entries_for_request(
                request,
                &entries[*a],
                &sort_keys[*a],
                &entries[*b],
                &sort_keys[*b],
            )
        });
        assert_eq!(positions, [1, 2, 0]);
        assert_eq!(facts.write_generation(), 11);
    }

    #[test]
    fn remote_smart_folder_uses_complete_rating_order_for_two_rows() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let data_dir = crate::data_dir::TestDataDirGuard::new();
        let root = data_dir.path().join("remote-smart-rating");
        std::fs::create_dir_all(&root).unwrap();
        let a = root.join("a.jpg");
        let b = root.join("b.jpg");
        std::fs::write(&a, b"image-a").unwrap();
        std::fs::write(&b, b"image-b").unwrap();
        let db =
            crate::rating_db::RatingDb::open_at(crate::rating_db::RatingDb::db_path()).unwrap();
        db.set(&crate::adjustment_db::normalize_path(&a), 1)
            .unwrap();
        db.set(&crate::adjustment_db::normalize_path(&b), 5)
            .unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("remote rating");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root,
            true,
            false,
            Default::default(),
        ));
        let settings = crate::settings::Settings {
            sort_order: crate::settings::SortOrder::RatingDesc,
            ..Default::default()
        };
        let entries = build_remote_smart_folder_entries(&settings, definition).unwrap();
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.path.file_name().unwrap().to_string_lossy())
                .collect::<Vec<_>>(),
            ["b.jpg", "a.jpg"]
        );
        assert_eq!(
            entries.iter().map(|entry| entry.rating).collect::<Vec<_>>(),
            [Some(5), Some(1)]
        );
    }

    #[test]
    fn rating_smart_prepare_overlays_batch_write_after_read_without_reordering() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("r3-smart-race");
        std::fs::create_dir_all(&root).unwrap();
        let a = root.join("a.jpg");
        let b = root.join("b.jpg");
        for path in [&a, &b] {
            std::fs::write(path, b"image").unwrap();
        }
        let a_key = crate::adjustment_db::normalize_path(&a);
        let b_key = crate::adjustment_db::normalize_path(&b);
        app.rating_db
            .as_ref()
            .unwrap()
            .set_user_rating(&a_key, 1, None)
            .unwrap();
        app.rating_db
            .as_ref()
            .unwrap()
            .set_user_rating(&b_key, 5, None)
            .unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("r3-smart");
        let rule_id = uuid::Uuid::new_v4();
        definition
            .rules
            .push(rule(rule_id, root.clone(), true, true, Default::default()));
        let entries = [&a, &b]
            .into_iter()
            .map(|path| {
                let mut entry = smart_entry(path.to_str().unwrap(), 0, "");
                entry.source_id = rule_id;
                entry.source_root = root.clone();
                entry.kind = SmartFolderEntryKind::Image;
                entry
            })
            .collect();
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(entries),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let request =
            crate::rating_sort::ListingOrderRequest::Rating(crate::rating_sort::RatingSortSpec {
                direction: crate::rating_sort::RatingSortDirection::Desc,
                unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
            });
        let (tx, _rx) = mpsc::channel();
        let prepared = prepare_smart_folder(
            snapshot,
            request,
            app.rating_session_write_generation,
            crate::settings::GridDisplayOrder::default(),
            false,
            false,
            HashSet::new(),
            HashSet::new(),
            true,
            false,
            false,
            None,
            None,
            SmartFolderPrepareResources::default(),
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            prepared
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b.jpg", "a.jpg"]
        );
        app.write_user_ratings_shared(&[(a_key, 5, None), (b_key, 4, None)])
            .unwrap();
        assert!(app.install_prepared_smart_folder(prepared));
        assert_eq!(
            app.items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b.jpg", "a.jpg"]
        );
        assert_eq!(app.rating_cache.get(&0), Some(&4));
        assert_eq!(app.rating_cache.get(&1), Some(&5));
    }

    #[test]
    fn agent_rating_shared_publication_updates_smart_membership_once() {
        use crate::app::agent_rating_write::{PreparedRatingTarget, RatingTargetStatus};
        use crate::rating_db::{RatingItemKind, RatingMeta};
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("agent-smart-membership");
        let allowed = [false, false, false, false, false, true];
        let keys = install_rating_rule_test_root(
            &mut app,
            root.clone(),
            &[
                ("a.png", SmartFolderEntryKind::Image, 5),
                ("b.png", SmartFolderEntryKind::Image, 4),
            ],
            allowed,
            false,
        );
        wait_for_smart_rating_membership(&mut app);
        let target = |index: usize, name: &str| {
            let path = root.join(name);
            PreparedRatingTarget {
                key: keys[index].clone(),
                legacy_key: None,
                source: path.clone(),
                meta: RatingMeta::new(RatingItemKind::Image).with_source_path(&path),
                xmp_target: Some(path),
                compiled_book_page: false,
            }
        };
        let publications = app.rating_publication_count;
        let undo = app.meta_undo.undo_len();
        let result = app.apply_agent_rating_targets(&[target(0, "a.png"), target(1, "b.png")], 4);
        assert_eq!(result[0].status, RatingTargetStatus::Changed);
        assert_eq!(result[1].status, RatingTargetStatus::Unchanged);
        assert!(
            app.visible_indices.is_empty(),
            "departing member is excluded before paint"
        );
        assert_eq!(app.rating_publication_count, publications + 1);
        assert_eq!(app.meta_undo.undo_len(), undo);
        wait_for_smart_rating_membership(&mut app);
        app.apply_agent_rating_targets(&[target(1, "b.png")], 5);
        wait_for_smart_rating_membership(&mut app);
        let names = app
            .visible_indices
            .iter()
            .map(|&index| app.items[index].name().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, ["b.png"]);
        assert_eq!(app.rating_publication_count, publications + 2);
    }

    #[test]
    fn rating_smart_membership_drops_departure_before_paint_and_appends_entrant() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("r3-smart-membership");
        std::fs::create_dir_all(&root).unwrap();
        let paths = ["a.jpg", "b.jpg", "c.jpg", "d.jpg"].map(|name| root.join(name));
        for path in &paths {
            std::fs::write(path, b"image").unwrap();
        }
        let keys = paths
            .iter()
            .map(|path| crate::adjustment_db::normalize_path(path))
            .collect::<Vec<_>>();
        for (key, stars) in keys.iter().zip([5, 5, 4, 5]) {
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(key, stars, None)
                .unwrap();
        }
        let mut definition = crate::settings::SmartFolderDefinition::new("rating-membership");
        let rule_id = uuid::Uuid::new_v4();
        let mut filter = crate::settings::SmartFolderFilter::default();
        filter.ratings = [false; 6];
        filter.ratings[5] = true;
        definition
            .rules
            .push(rule(rule_id, root.clone(), true, true, filter));
        let entries = paths
            .iter()
            .map(|path| {
                let mut entry = smart_entry(path.to_str().unwrap(), 0, "");
                entry.source_id = rule_id;
                entry.source_root = root.clone();
                entry.kind = SmartFolderEntryKind::Image;
                entry
            })
            .collect();
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(entries),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let request =
            crate::rating_sort::ListingOrderRequest::Rating(crate::rating_sort::RatingSortSpec {
                direction: crate::rating_sort::RatingSortDirection::Desc,
                unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
            });
        let (tx, _rx) = mpsc::channel();
        let prepared = prepare_smart_folder(
            snapshot,
            request,
            app.rating_session_write_generation,
            crate::settings::GridDisplayOrder::default(),
            false,
            false,
            HashSet::new(),
            HashSet::new(),
            true,
            false,
            false,
            None,
            None,
            SmartFolderPrepareResources::default(),
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap()
        .unwrap();
        assert_eq!(prepared.items.len(), 3);
        app.write_user_ratings_shared(&[(keys[0].clone(), 4, None), (keys[2].clone(), 5, None)])
            .unwrap();
        assert!(app.install_prepared_smart_folder(prepared));
        let visible_names = |app: &crate::app::App| {
            app.visible_indices
                .iter()
                .map(|&index| app.items[index].name().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(visible_names(&app), ["b.jpg", "d.jpg"]);
        assert_eq!(app.smart_folder_rule_total(), 2);
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .is_some_and(|(message, _, _)| message.contains("2件"))
        );
        let installed_generation = app.items_generation;
        let ctx = egui::Context::default();
        let start = Instant::now();
        assert!(
            app.sidecar_restore_active(),
            "fresh install uses the existing hydration worker"
        );
        app.schedule_smart_folder_rating_membership();
        assert!(
            app.top_level_grid_view
                .smart_folder_session()
                .unwrap()
                .rating_membership_pending
                .is_none(),
            "rating append waits for the accepted initial identity map"
        );
        while app.sidecar_restore_active() {
            app.poll_sidecar_restore(&ctx);
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "initial smart hydration timed out"
            );
            std::thread::yield_now();
        }
        let initial_index = Arc::clone(&app.page_identity_index);
        let entrant_position = crate::book_resume_db::ReadingPosition {
            page: 2,
            identity: crate::book_resume_db::PageIdentity::for_item(
                &GridItem::Image(paths[2].clone()),
                None,
            ),
        };
        while visible_names(&app).len() != 3 && start.elapsed() < std::time::Duration::from_secs(10)
        {
            app.poll_smart_folder_rating_membership(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(visible_names(&app), ["b.jpg", "d.jpg", "c.jpg"]);
        assert_eq!(app.smart_folder_rule_total(), 3);
        assert_eq!(app.items_generation, installed_generation);
        assert_eq!(app.items.len(), 4);
        assert_eq!(
            app.page_identity_index.resolve(&entrant_position),
            super::super::file_type_resume::PositionResolution::Restored(3)
        );
        assert_eq!(
            initial_index.resolve(&entrant_position),
            super::super::file_type_resume::PositionResolution::HiddenIdentity
        );
        // The hidden departure kept its raw index, so re-qualification restores its old place.
        app.write_user_ratings_shared(&[(keys[0].clone(), 5, None)])
            .unwrap();
        assert_eq!(visible_names(&app), ["a.jpg", "b.jpg", "d.jpg", "c.jpg"]);
        assert_eq!(app.smart_folder_rule_total(), 4);
    }

    #[test]
    fn rating_smart_navigation_and_checks_follow_visible_containers() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let mut allowed = [false; 6];
        allowed[5] = true;
        let root = app.tmp.path().join("r3-smart-container-membership");
        let keys = install_rating_rule_test_root(
            &mut app,
            root,
            &[
                ("a", SmartFolderEntryKind::Folder, 5),
                ("b.zip", SmartFolderEntryKind::Zip, 5),
                ("c.zip", SmartFolderEntryKind::Zip, 4),
            ],
            allowed,
            false,
        );
        let visible_names = |app: &crate::app::App| {
            app.visible_indices
                .iter()
                .map(|&index| app.items[index].name().into_owned())
                .collect::<Vec<_>>()
        };
        let nav_names = |app: &crate::app::App| {
            app.top_level_grid_view
                .smart_folder()
                .unwrap()
                .navigation_entries
                .iter()
                .map(|entry| {
                    entry
                        .logical_path
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(nav_names(&app), ["a", "b.zip"]);
        let stale_state = app.top_level_grid_view.smart_folder().unwrap().clone();
        let generation = app.items_generation;
        app.checked.extend([0, 1]);
        app.write_user_ratings_shared(&[(keys[0].clone(), 4, None), (keys[2].clone(), 5, None)])
            .unwrap();
        assert_eq!(visible_names(&app), ["b.zip"]);
        assert_eq!(app.smart_folder_rule_total(), 1);
        assert_eq!(nav_names(&app), ["b.zip"]);
        assert!(!app.smart_folder_navigation_target_current(
            &stale_state,
            app.items[0].drag_source_path().unwrap(),
        ));
        assert_eq!(app.checked, HashSet::from([1]));
        wait_for_smart_rating_membership(&mut app);
        assert_eq!(visible_names(&app), ["b.zip", "c.zip"]);
        assert_eq!(app.smart_folder_rule_total(), 2);
        assert_eq!(nav_names(&app), ["b.zip", "c.zip"]);
        assert_eq!(
            app.top_level_grid_view
                .smart_folder()
                .unwrap()
                .navigation_entry_at_offset(true)
                .unwrap()
                .logical_path
                .file_name()
                .unwrap(),
            "b.zip"
        );
        assert_eq!(app.items_generation, generation);
        app.write_user_ratings_shared(&[(keys[0].clone(), 5, None)])
            .unwrap();
        assert_eq!(visible_names(&app), ["a", "b.zip", "c.zip"]);
        assert_eq!(nav_names(&app), ["a", "b.zip", "c.zip"]);
        assert_eq!(app.checked, HashSet::from([1]));
    }

    #[test]
    fn rating_smart_navigation_survives_write_during_temporary_search() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let mut allowed = [false; 6];
        allowed[5] = true;
        let root = app.tmp.path().join("r3-smart-search-navigation");
        let keys = install_rating_rule_test_root(
            &mut app,
            root,
            &[
                ("a", SmartFolderEntryKind::Folder, 5),
                ("b.zip", SmartFolderEntryKind::Zip, 5),
                ("c.zip", SmartFolderEntryKind::Zip, 4),
            ],
            allowed,
            false,
        );
        let names = |app: &crate::app::App| {
            app.top_level_grid_view
                .smart_folder()
                .unwrap()
                .navigation_entries
                .iter()
                .map(|entry| {
                    entry
                        .logical_path
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect::<Vec<_>>()
        };
        app.show_search_bar = true;
        app.search_query = "a".into();
        app.search_filter = Some(HashSet::from([0]).into());
        app.rebuild_visible_indices();
        assert_eq!(app.visible_indices, [0]);
        app.write_user_ratings_shared(&[(keys[1].clone(), 4, None), (keys[2].clone(), 5, None)])
            .unwrap();
        wait_for_smart_rating_membership(&mut app);
        assert_eq!(app.visible_indices, [0]);
        assert_eq!(app.smart_folder_rule_total(), 2);
        assert_eq!(names(&app), ["a", "c.zip"]);

        app.show_search_bar = false;
        app.clear_search_draft_on_end(crate::ui_pinned_search::PinnedSearchKind::Local);
        app.search_filter = None;
        app.rebuild_visible_indices();
        assert_eq!(
            app.visible_indices
                .iter()
                .map(|&index| app.items[index].name().into_owned())
                .collect::<Vec<_>>(),
            ["a", "c.zip"]
        );
        assert_eq!(names(&app), ["a", "c.zip"]);
        let c_path = app.items[*app.visible_indices.last().unwrap()]
            .drag_source_path()
            .unwrap();
        let state = app.top_level_grid_view.smart_folder().unwrap();
        assert!(app.smart_folder_navigation_target_current(state, c_path));
    }

    #[test]
    fn rating_smart_ctrl_f_search_counts_only_rule_qualified_rows() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let mut allowed = [false; 6];
        allowed[5] = true;
        let root = app.tmp.path().join("r3-smart-local-search-count");
        let keys = install_rating_rule_test_root(
            &mut app,
            root,
            &[
                ("a.jpg", SmartFolderEntryKind::Image, 5),
                ("b.jpg", SmartFolderEntryKind::Image, 5),
            ],
            allowed,
            false,
        );
        let ctx = egui::Context::default();
        app.search_target =
            crate::fts_index::SearchTarget::Only(vec![crate::fts_index::SourceKind::Filename]);
        app.show_search_bar = true;
        app.search_query = "b.jpg".into();
        app.execute_search(&ctx);
        assert_eq!(
            app.search_pending
                .as_ref()
                .unwrap()
                .progress_snapshot()
                .total,
            2
        );
        wait_for_local_search(&mut app, &ctx);
        assert_eq!(app.local_search_result_counts(), Some((1, 2)));
        assert_eq!(app.visible_indices.len(), 1);

        app.write_user_ratings_shared(&[(keys[1].clone(), 4, None)])
            .unwrap();
        assert_eq!(app.local_search_result_counts(), Some((0, 1)));
        assert!(app.visible_indices.is_empty());

        app.execute_search(&ctx);
        assert_eq!(
            app.search_pending
                .as_ref()
                .unwrap()
                .progress_snapshot()
                .total,
            1
        );
        wait_for_local_search(&mut app, &ctx);
        assert!(app.search_filter.as_ref().unwrap().is_empty());
        assert_eq!(app.local_search_result_counts(), Some((0, 1)));

        app.search_query = "a.jpg".into();
        app.execute_search(&ctx);
        wait_for_local_search(&mut app, &ctx);
        assert_eq!(app.local_search_result_counts(), Some((1, 1)));
        assert_eq!(app.visible_indices.len(), 1);
    }

    #[test]
    fn rating_smart_root_aggregates_skip_departed_rows() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let mut allowed = [false; 6];
        allowed[5] = true;
        let root = app.tmp.path().join("r3-smart-root-aggregates");
        let keys = install_rating_rule_test_root(
            &mut app,
            root,
            &[
                ("a.jpg", SmartFolderEntryKind::Image, 5),
                ("b.jpg", SmartFolderEntryKind::Image, 5),
            ],
            allowed,
            false,
        );
        let departed = app
            .items
            .iter()
            .position(|item| item.name() == "b.jpg")
            .unwrap();
        app.write_user_ratings_shared(&[(keys[1].clone(), 4, None)])
            .unwrap();
        assert!(!app.smart_folder_rule_qualifies_index(departed));
        assert_eq!(
            app.facet_candidate_indices(crate::app::FacetField::Kind),
            [0]
        );
        assert_eq!(app.collect_image_page_keys().0, [0]);
        assert_eq!(
            app.snapshot_inherited_default_params()
                .iter()
                .map(|(index, _)| *index)
                .collect::<Vec<_>>(),
            [0]
        );
        app.adjustment_page_params
            .insert(departed, crate::adjustment::AdjustParams::default());
        assert_eq!(app.remaining_page_override_count(&[]), 0);
        app.checked.insert(departed);
        app.selected = Some(departed);
        assert!(app.grid_selection_indices().is_empty());
        assert!(app.checked_real_file_paths().is_empty());

        let key = app.items[0].perf_key();
        let (mtime, file_size) = app.image_metas[0].unwrap_or((0, 0));
        let expected = crate::color_search::scan_scope_signature(
            "folder",
            std::iter::once((key.as_str(), mtime, file_size)),
        );
        assert_eq!(app.color_current_scope_signature(), Some(expected));
    }

    #[test]
    fn rating_smart_details_header_retains_survivor_order() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let mut allowed = [false; 6];
        allowed[4] = true;
        allowed[5] = true;
        let root = app.tmp.path().join("r3-smart-details-membership");
        let keys = install_rating_rule_test_root(
            &mut app,
            root,
            &[
                ("a.jpg", SmartFolderEntryKind::Image, 5),
                ("b.jpg", SmartFolderEntryKind::Image, 4),
                ("c.jpg", SmartFolderEntryKind::Image, 5),
                ("d.jpg", SmartFolderEntryKind::Image, 4),
            ],
            allowed,
            false,
        );
        app.settings.grid_view_mode = crate::settings::GridViewMode::Details;
        app.settings.details_sort_key = crate::settings::DetailsSortKey::Rating;
        app.rebuild_details_order();
        assert!(app.details_header_sort_active());
        let old_order = app.details_order.clone();
        let departed = app
            .items
            .iter()
            .position(|item| item.name() == "c.jpg")
            .unwrap();
        let expected = old_order
            .into_iter()
            .filter(|&index| index != departed)
            .collect::<Vec<_>>();
        app.write_user_ratings_shared(&[
            (keys[0].clone(), 4, None),
            (keys[1].clone(), 5, None),
            (keys[2].clone(), 3, None),
        ])
        .unwrap();
        assert_eq!(app.details_order, expected);
        wait_for_smart_rating_membership(&mut app);
        assert_eq!(app.details_order, expected);
    }

    #[test]
    fn rating_smart_append_keeps_surviving_video_result_current() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let mut allowed = [false; 6];
        allowed[5] = true;
        let root = app.tmp.path().join("r3-smart-video-membership");
        let keys = install_rating_rule_test_root(
            &mut app,
            root,
            &[
                ("a.jpg", SmartFolderEntryKind::Image, 5),
                ("b.mp4", SmartFolderEntryKind::Video, 5),
                ("c.jpg", SmartFolderEntryKind::Image, 4),
            ],
            allowed,
            true,
        );
        let video_index = app
            .items
            .iter()
            .position(|item| item.name() == "b.mp4")
            .unwrap();
        app.keep_set.insert(video_index);
        app.keep_range = (0, app.items.len());
        app.requested.insert(video_index, false);
        let generation = app.items_generation;
        send_thumbnail_for_test!(
            app,
            crate::thumb_loader::ThumbMsg::from_legacy_parts(
                video_index,
                Some(egui::ColorImage::from_rgba_unmultiplied(
                    [2, 2],
                    &[255u8; 16],
                )),
                crate::thumb_loader::ThumbLoadOrigin::UpgradeableCache,
                false,
                None,
                Some((2, 2)),
                None,
                false,
                false,
                0,
                generation,
            )
        )
        .unwrap();
        app.write_user_ratings_shared(&[(keys[0].clone(), 4, None), (keys[2].clone(), 5, None)])
            .unwrap();
        wait_for_smart_rating_membership(&mut app);
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.items[video_index].name(), "b.mp4");
        app.poll_thumbnails(&egui::Context::default(), ThumbnailConsumptionPolicy::Grid);
        assert!(matches!(
            app.thumbnails[video_index],
            ThumbnailState::Loaded { .. }
        ));
    }

    #[test]
    fn smart_folder_without_rating_rule_has_no_membership_masks() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("r3-smart-no-rating-rule");
        let keys = install_rating_rule_test_root(
            &mut app,
            root,
            &[("a.jpg", SmartFolderEntryKind::Image, 5)],
            [true; 6],
            false,
        );
        let navigation = Arc::clone(
            &app.top_level_grid_view
                .smart_folder()
                .unwrap()
                .navigation_entries,
        );
        let session = app.top_level_grid_view.smart_folder_session().unwrap();
        assert!(session.item_rating_masks.is_none());
        assert!(
            session
                .resort_metadata
                .as_ref()
                .is_some_and(|metadata| metadata.rating_masks.is_none())
        );
        assert!(app.smart_folder_rating_membership_flags().is_none());
        app.write_user_ratings_shared(&[(keys[0].clone(), 4, None)])
            .unwrap();
        assert!(Arc::ptr_eq(
            &navigation,
            &app.top_level_grid_view
                .smart_folder()
                .unwrap()
                .navigation_entries,
        ));
    }

    #[test]
    fn disabled_rating_rule_does_not_allocate_membership_masks() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("r3-smart-disabled-rating-rule");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("a.jpg");
        std::fs::write(&path, b"image").unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("disabled-rating");
        let active_id = uuid::Uuid::new_v4();
        definition.rules.push(rule(
            active_id,
            root.clone(),
            true,
            true,
            Default::default(),
        ));
        let mut disabled_filter = crate::settings::SmartFolderFilter::default();
        disabled_filter.ratings = [false, false, false, false, false, true];
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root.clone(),
            false,
            true,
            disabled_filter,
        ));
        assert!(!smart_folder_definition_uses_metadata(
            &definition,
            SmartFolderMetadataDependency::Rating
        ));
        let mut entry = smart_entry(path.to_str().unwrap(), 0, "");
        entry.source_id = active_id;
        entry.source_root = root;
        entry.kind = SmartFolderEntryKind::Image;
        entry.matching_rule_indices = vec![0, 1];
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(vec![entry]),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let (tx, _rx) = mpsc::channel();
        let prepared = prepare_smart_folder(
            snapshot,
            crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::FileName),
            app.rating_session_write_generation,
            crate::settings::GridDisplayOrder::default(),
            false,
            false,
            HashSet::new(),
            HashSet::new(),
            true,
            false,
            false,
            None,
            None,
            SmartFolderPrepareResources::default(),
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap()
        .unwrap();
        assert!(prepared.item_rating_masks.is_none());
        assert!(prepared.resort_metadata.rating_masks.is_none());
        assert!(app.install_prepared_smart_folder(prepared));
        assert_eq!(app.smart_folder_rule_total(), 1);
    }

    #[test]
    fn rating_smart_complete_read_failure_after_first_chunk_uses_name_fallback() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("r3-smart-read-failure");
        let mut definition = crate::settings::SmartFolderDefinition::new("read-failure");
        let rule_id = uuid::Uuid::new_v4();
        definition.rules.push(rule(
            rule_id,
            root.clone(),
            true,
            true,
            crate::settings::SmartFolderFilter::default(),
        ));
        let entries = (0..501)
            .map(|index| {
                let path = root.join(format!("{index:03}.jpg"));
                let mut entry = smart_entry(path.to_str().unwrap(), 0, "");
                entry.source_id = rule_id;
                entry.source_root = root.clone();
                entry.kind = SmartFolderEntryKind::Image;
                entry
            })
            .collect::<Vec<_>>();
        let rated_key = crate::adjustment_db::normalize_path(&entries[499].path);
        let bad_key = crate::adjustment_db::normalize_path(&entries[500].path);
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
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(entries),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let (tx, _rx) = mpsc::channel();
        let prepared = prepare_smart_folder(
            snapshot,
            crate::rating_sort::ListingOrderRequest::Rating(crate::rating_sort::RatingSortSpec {
                direction: crate::rating_sort::RatingSortDirection::Desc,
                unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
            }),
            app.rating_session_write_generation,
            crate::settings::GridDisplayOrder::default(),
            false,
            false,
            HashSet::new(),
            HashSet::new(),
            true,
            false,
            false,
            None,
            None,
            SmartFolderPrepareResources::default(),
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap()
        .unwrap();
        assert!(prepared.rating_sort_failed);
        assert_eq!(prepared.items[0].name(), "000.jpg");
        assert_eq!(prepared.metadata.rating_cache.get(&499), Some(&5));
        assert!(!prepared.metadata.rating_cache.contains_key(&500));
        assert!(app.install_prepared_smart_folder(prepared));
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .is_some_and(|(message, _, _)| message.contains("名前順"))
        );
    }

    fn unfiltered_scan_options() -> SmartFolderScanOptions {
        SmartFolderScanOptions {
            books_root: None,
            file_type_visibility: Default::default(),
            show_hidden_files: false,
            include_convertible_archives: true,
            include_epub: true,
            same_name_folder_book: crate::same_name_folder_book::SameNameFolderBookPolicy::ShowBoth,
            skip_archive_if_zip_exists: false,
            skip_epub_if_pdf_exists: false,
            skip_image_if_video_exists: false,
            skip_duplicate_images: false,
            video_thumb_use_sidecar_image: true,
            image_ext_priority: Vec::new(),
        }
    }

    fn smart_thumbnail_preferences_child_roundtrip(
        configure: impl FnOnce(&mut crate::settings::Settings),
        edit: impl FnOnce(&mut crate::settings::Settings),
        layout_choice: Option<crate::settings::FolderThumbLayout>,
    ) {
        use crate::ui_dialogs::preferences::PreferencesPage;
        use egui_kittest::kittest::Queryable;

        let mut app = crate::app::setup_app_for_test();
        app.indexer_init.mark_unavailable_if_not_ready();
        app.active_quick_folder_slot = None;
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.auto_fullscreen_zip_pdf = false;
        app.settings.detached_viewer_open_images_in_window = false;
        configure(&mut app.settings);
        let source = app.tmp.path().join("smart-thumbnail-preferences");
        let child = source.join("child");
        std::fs::create_dir_all(&child).unwrap();
        image::RgbImage::new(2, 3)
            .save(child.join("page.png"))
            .unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("thumbnail return");
        definition.rules.push(crate::settings::SmartFolderRule::new(
            source,
            false,
            Default::default(),
        ));
        let id = definition.id;
        app.settings.smart_folders.push(definition.clone());
        app.open_smart_folder(id, false);
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(30);
        while !app.items_are_smart_folder_view || app.smart_folder_busy() {
            assert!(Instant::now() < deadline, "thumbnail root did not adopt");
            app.poll_smart_folder(&ctx);
            app.poll_sidecar_restore(&ctx);
            std::thread::yield_now();
        }
        app.finish_page_identity_preparation_for_test();
        let index = app
            .items
            .iter()
            .position(|item| item.container_path() == Some(child.as_path()))
            .unwrap();
        let old_key = app
            .folder_grid_request_for_test(index)
            .unwrap()
            .cache_key_override
            .unwrap();
        // A retained, already displayed material must not survive the settings round trip.
        // This memory texture has no stale rotation or book-root proof that could mask the bug.
        let texture = ctx.load_texture(
            "parked-smart-thumbnail",
            egui::ColorImage::new([2, 3], vec![egui::Color32::WHITE; 6]),
            Default::default(),
        );
        let texture_id = texture.id();
        app.thumbnails[index] = ThumbnailState::loaded_raster(
            texture,
            crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
                evaluated_display_px: 3,
            },
            false,
            3,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((2, 3)),
            None,
        );
        app.selected = Some(index);
        assert!(app.begin_smart_grid_container_navigation(
            index,
            child.clone(),
            false,
            crate::app::StartupListIntent::ExplicitList,
        ));
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.effective_folder().as_deref() != Some(child.as_path())
            || app.smart_folder_busy()
            || app.sidecar_restore_active()
        {
            assert!(Instant::now() < deadline, "thumbnail child did not adopt");
            app.settle_open_path_classification_for_test();
            app.poll_smart_folder(&ctx);
            app.finish_page_identity_preparation_for_test();
            app.poll_sidecar_restore(&ctx);
            std::thread::yield_now();
        }
        assert!(app.resident_smart_root_restore_is_exact(&definition));
        let child_generation = app.items_generation;
        app.open_preferences_page(PreferencesPage::Folder);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 900.0))
            .build_ui_state(
                |ui, app| app.show_preferences_dialog(&ui.ctx().clone()),
                app,
            );
        harness.run_steps(3);
        if let Some(layout) = layout_choice {
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "表示する枚数")
                .scroll_to_me();
            harness.run_steps(3);
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "表示する枚数")
                .click();
            harness.run_steps(2);
            harness.get_by_label(layout.label()).click();
            harness.run_steps(2);
        }
        edit(&mut harness.state_mut().pref_state.as_mut().unwrap().settings);
        harness.run_steps(2);
        harness.get_by_label("  OK  ").click();
        harness.run_steps(3);
        assert!(!harness.state().show_preferences);
        let saved = crate::settings::Settings::load();
        assert_eq!(
            saved.folder_thumb_layout,
            harness.state().settings.folder_thumb_layout
        );
        assert_eq!(
            crate::cover_auto_crop::CoverAutoCropScope::from_settings(&saved),
            crate::cover_auto_crop::CoverAutoCropScope::from_settings(&harness.state().settings),
        );
        let ctx = harness.ctx.clone();
        assert!(
            harness.state().smart_folder_transition.is_some(),
            "child settings reload must use staged Smart navigation"
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        while harness.state().items_generation == child_generation
            || harness.state().smart_folder_busy()
            || harness.state().sidecar_restore_active()
        {
            assert!(
                Instant::now() < deadline,
                "thumbnail child settings reload did not adopt"
            );
            // A physical Smart child reload retains its Smart owner rather than
            // starting the ordinary folder's CurrentViewOrderRefresh scan.
            harness
                .state_mut()
                .settle_open_path_classification_for_test();
            harness.state_mut().poll_smart_folder(&ctx);
            harness
                .state_mut()
                .finish_page_identity_preparation_for_test();
            harness.state_mut().poll_sidecar_restore(&ctx);
            std::thread::yield_now();
        }
        assert_eq!(
            harness.state().effective_folder().as_deref(),
            Some(child.as_path())
        );
        assert!(!harness.state().items_are_smart_folder_view);
        assert!(
            !harness
                .state()
                .resident_smart_root_restore_is_exact(&definition)
        );
        let synthetic = smart_folder_synthetic_path(id);
        assert!(
            harness
                .state_mut()
                .restore_smart_folder_for_synthetic_path(&synthetic)
        );
        assert!(
            harness.state().smart_folder_transition.is_some(),
            "changed root must use staged reprepare"
        );
        let deadline = Instant::now() + Duration::from_secs(30);
        while !harness.state().items_are_smart_folder_view || harness.state().smart_folder_busy() {
            assert!(
                Instant::now() < deadline,
                "changed thumbnail root did not adopt"
            );
            harness.state_mut().poll_smart_folder(&ctx);
            harness.state_mut().poll_sidecar_restore(&ctx);
            std::thread::yield_now();
        }
        harness
            .state_mut()
            .finish_page_identity_preparation_for_test();
        let app = harness.state();
        assert_eq!(app.effective_folder(), Some(synthetic));
        let index = app
            .items
            .iter()
            .position(|item| item.container_path() == Some(child.as_path()))
            .unwrap();
        assert!(
            !matches!(&app.thumbnails[index], ThumbnailState::Loaded { tex, .. } if tex.id() == texture_id)
        );
        let current = SmartFolderPresentation::current(app, definition.grouping);
        assert_eq!(
            app.top_level_grid_view
                .smart_folder_session()
                .unwrap()
                .presentation,
            current
        );
        let request = app.folder_grid_request_for_test(index).unwrap();
        assert_ne!(
            request.cache_key_override.as_deref(),
            Some(old_key.as_str())
        );
        assert_eq!(
            request.folder_grid,
            app.settings.folder_thumb_layout == crate::settings::FolderThumbLayout::Grid4
        );
    }

    #[test]
    fn folder_grid_smart_root_child_preferences_ok_reprepares_both_layout_directions() {
        use crate::settings::FolderThumbLayout::{Grid4, Single};
        for (before, after) in [(Single, Grid4), (Grid4, Single)] {
            smart_thumbnail_preferences_child_roundtrip(
                |settings| settings.folder_thumb_layout = before,
                |_| {},
                Some(after),
            );
        }
    }

    #[test]
    fn folder_grid_smart_root_child_preferences_ok_reprepares_cover_crop_both_directions() {
        for enabled in [false, true] {
            smart_thumbnail_preferences_child_roundtrip(
                |settings| {
                    settings.thumb_cover_auto_crop = enabled;
                    settings.thumb_cover_auto_crop_folders = true;
                },
                |settings| settings.thumb_cover_auto_crop = !enabled,
                None,
            );
        }
    }

    #[test]
    fn folder_grid_smart_presentation_tracks_all_cover_crop_scope_inputs() {
        use crate::settings::{FavoriteCoverAutoCropPreference, FavoriteEntry, ReadingDirection};
        let mut app = crate::app::setup_app_for_test();
        app.settings.thumb_cover_auto_crop = true;
        let grouping = crate::settings::SubfolderExpansionOrder::default();
        let root = smart_folder_synthetic_path(uuid::Uuid::new_v4());
        let before = SmartFolderPresentation::current(&app, grouping);
        for settings in [
            {
                let mut s = (*app.settings).clone();
                s.thumb_cover_auto_crop = false;
                s
            },
            {
                let mut s = (*app.settings).clone();
                s.thumb_cover_auto_crop_folders = !s.thumb_cover_auto_crop_folders;
                s
            },
            {
                let mut s = (*app.settings).clone();
                s.thumb_cover_auto_crop_binding = ReadingDirection::Ltr;
                s
            },
            {
                let mut s = (*app.settings).clone();
                let mut favorite =
                    FavoriteEntry::new("crop off".into(), app.tmp.path().join("books"));
                favorite.cover_auto_crop = FavoriteCoverAutoCropPreference::Off;
                s.favorites.push(favorite);
                s
            },
        ] {
            *app.settings = settings;
            assert_ne!(before, SmartFolderPresentation::current(&app, grouping));
            assert_ne!(
                before,
                SmartFolderPresentation::for_location(&app, &root, grouping)
            );
        }
    }

    #[test]
    fn smart_root_presentation_preview_matches_favorite_transition_boundaries() {
        use crate::settings::{FavoriteEntry, FavoriteViewState, SortOrder};

        let mut app = crate::app::setup_app_for_test();
        let child = app.tmp.path().join("favorite-child");
        let root = smart_folder_synthetic_path(uuid::Uuid::new_v4());
        app.settings.remember_favorite_view_state = true;
        app.settings.sort_order = SortOrder::DateAsc;
        let favorite = FavoriteEntry::new("child".into(), child.clone());
        let mut child_state = FavoriteViewState::from_settings(&app.settings);
        child_state.sort_order = SortOrder::FileName;
        app.favorite_view_states.insert(favorite.id, child_state);
        app.settings.favorites.push(favorite);
        app.transition_favorite_view_for_path(Some(&child));
        assert_eq!(app.settings.sort_order, SortOrder::FileName);

        app.settings.remember_favorite_view_state = false;
        let expected = SmartFolderPresentation::for_location(
            &app,
            &root,
            crate::settings::SubfolderExpansionOrder::default(),
        );
        app.transition_favorite_view_for_path(Some(&root));
        assert_eq!(
            expected,
            SmartFolderPresentation::current(
                &app,
                crate::settings::SubfolderExpansionOrder::default(),
            )
        );
        assert_eq!(app.settings.sort_order, SortOrder::DateAsc);

        app.settings.remember_favorite_view_state = true;
        app.transition_favorite_view_for_path(Some(&child));
        assert_eq!(app.settings.sort_order, SortOrder::FileName);
        let fresh_root_favorite = FavoriteEntry::new("new root".into(), root.clone());
        let id = fresh_root_favorite.id;
        app.settings.favorites.push(fresh_root_favorite);
        assert!(!app.favorite_view_states.contains_key(&id));
        let expected = SmartFolderPresentation::for_location(
            &app,
            &root,
            crate::settings::SubfolderExpansionOrder::default(),
        );
        app.transition_favorite_view_for_path(Some(&root));
        assert_eq!(
            expected,
            SmartFolderPresentation::current(
                &app,
                crate::settings::SubfolderExpansionOrder::default(),
            )
        );
        assert_eq!(app.settings.sort_order, SortOrder::FileName);
        assert!(app.favorite_view_states.contains_key(&id));
    }

    #[test]
    fn saved_favorite_rating_sort_becomes_typed_smart_folder_transition_request() {
        use crate::rating_sort::{
            ListingOrderRequest, RatingSortDirection, RatingSortSpec, RatingSortUnratedPosition,
        };
        use crate::settings::{FavoriteEntry, FavoriteViewState, SortOrder};

        let mut app = crate::app::setup_app_for_test();
        let child = app.tmp.path().join("favorite-child");
        let smart_root = smart_folder_synthetic_path(uuid::Uuid::new_v4());
        app.settings.remember_favorite_view_state = true;
        app.settings.rating_sort_unrated_position = RatingSortUnratedPosition::BelowAll;
        let favorite = FavoriteEntry::new("smart root".into(), smart_root.clone());
        let mut state = FavoriteViewState::from_settings(&app.settings);
        state.sort_order = SortOrder::RatingAsc;
        app.favorite_view_states.insert(favorite.id, state);
        app.settings.favorites.push(favorite);
        app.transition_favorite_view_for_path(Some(&child));
        let preview = SmartFolderPresentation::for_location(
            &app,
            &smart_root,
            crate::settings::SubfolderExpansionOrder::default(),
        );
        assert_eq!(
            preview.order_request,
            ListingOrderRequest::Rating(RatingSortSpec {
                direction: RatingSortDirection::Asc,
                unrated_position: RatingSortUnratedPosition::BelowAll,
            })
        );
        app.transition_favorite_view_for_path(Some(&smart_root));
        assert_eq!(
            preview,
            SmartFolderPresentation::current(&app, preview.grouping)
        );
    }

    #[test]
    fn prepared_smart_folder_restore_releases_rating_only_details_sort() {
        let mut app = crate::app::setup_app_for_test();
        let definition_id = uuid::Uuid::new_v4();
        let mut definition = crate::settings::SmartFolderDefinition::new("復元テスト");
        definition.id = definition_id;
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(Vec::new()),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let state = super::super::top_level_grid_view::SmartFolderViewState::root(
            definition_id,
            Vec::new(),
        );
        app.top_level_grid_view.replace_surface(
            super::super::top_level_grid_view::TopLevelGridSurface::SmartFolder(state),
        );
        let presentation = SmartFolderPresentation::current(&app, snapshot.definition.grouping);
        let metadata_revision = app.smart_folder_metadata_revision;
        app.top_level_grid_view
            .install_smart_folder_session(SmartFolderSession::new(
                snapshot,
                Arc::new(ReusedSmartFolderMetadata::default()),
                Some(vec![[true; 6]; 2]),
                0,
                presentation,
                metadata_revision,
            ));

        app.items = vec![
            GridItem::Image(PathBuf::from(r"C:\Smart\a.jpg")),
            GridItem::Image(PathBuf::from(r"C:\Smart\b.jpg")),
        ];
        app.thumbnails = vec![ThumbnailState::Failed, ThumbnailState::Failed];
        app.image_metas = vec![Some((1, 10)), Some((2, 20))];
        app.visible_indices = vec![0, 1];
        app.details_order = vec![1, 0];
        app.items_are_smart_folder_view = true;
        app.settings.grid_view_mode = crate::settings::GridViewMode::Details;

        let child = PathBuf::from(r"C:\Smart\child");
        let parked_root = SmartFolderRootPayload::Visible(app.take_visible_smart_folder_grid());
        let mut session = app.top_level_grid_view.take_smart_folder_session().unwrap();
        session.phase = SmartFolderOpenPhase::Child {
            logical_path: child,
            parked_root,
        };
        app.top_level_grid_view
            .install_smart_folder_session(session);

        // Rating 一覧で専用列をソートした後、履歴から prepared root へ戻る経路を再現する。
        app.items_are_smart_folder_view = false;
        app.items_are_rating_view = true;
        app.settings.details_sort_key = crate::settings::DetailsSortKey::RatedAt;
        app.settings.details_sort_ascending = false;

        assert!(app.restore_prepared_smart_folder_session(definition_id, None));
        assert!(!app.items_are_rating_view);
        assert!(app.items_are_smart_folder_view);
        assert_eq!(
            app.settings.details_sort_key,
            crate::settings::DetailsSortKey::Toolbar
        );
        assert!(app.settings.details_sort_ascending);
        assert_eq!(app.details_order, vec![0, 1]);
        assert_eq!(app.grid_sort_lock_reason(), None);
    }

    fn install_smart_identity_test_root(
        app: &mut crate::app::App,
        policy: crate::file_type_visibility::FileTypeVisibility,
    ) -> uuid::Uuid {
        install_smart_identity_test_root_with_items(
            app,
            policy,
            [r"C:\Smart\a.jpg", r"C:\Smart\b.jpg"]
                .map(|path| GridItem::Image(path.into()))
                .to_vec(),
        )
    }

    pub(super) fn install_smart_identity_test_root_with_items(
        app: &mut crate::app::App,
        policy: crate::file_type_visibility::FileTypeVisibility,
        items: Vec<GridItem>,
    ) -> uuid::Uuid {
        let definition = crate::settings::SmartFolderDefinition::new("reading identities");
        let definition_id = definition.id;
        app.settings.file_type_visibility = policy.clone();
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: policy.clone(),
            definition,
            entries: Arc::new(Vec::new()),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        app.top_level_grid_view.replace_surface(
            super::super::top_level_grid_view::TopLevelGridSurface::SmartFolder(
                super::super::top_level_grid_view::SmartFolderViewState::root(
                    definition_id,
                    Vec::new(),
                ),
            ),
        );
        let presentation = SmartFolderPresentation::current(app, snapshot.definition.grouping);
        app.top_level_grid_view
            .install_smart_folder_session(SmartFolderSession::new(
                snapshot,
                Arc::new(ReusedSmartFolderMetadata::default()),
                None,
                0,
                presentation,
                app.smart_folder_metadata_revision,
            ));
        app.items = items;
        app.thumbnails = vec![ThumbnailState::Failed, ThumbnailState::Failed];
        app.image_metas = vec![None, None];
        app.visible_indices = vec![0, 1];
        app.items_are_smart_folder_view = true;
        app.current_smart_folder_id = Some(definition_id);
        app.current_folder = Some(smart_folder_synthetic_path(definition_id));
        app.page_identity_index = Arc::new(
            super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                &app.items, None, policy,
            ),
        );
        definition_id
    }

    #[cfg(windows)]
    #[test]
    fn drive_root_898_normalized_smart_path_restores_and_opens_resident_root() {
        // 911284580 は判定 true のパスから ID を取れず、復元 false／open Ignored になる。
        for through_open in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.indexer_init.mark_unavailable_if_not_ready();
            app.active_quick_folder_slot = None;
            let items = ["a.jpg", "b.jpg"]
                .map(|name| GridItem::Image(app.tmp.path().join(name)))
                .to_vec();
            let id =
                install_smart_identity_test_root_with_items(&mut app, Default::default(), items);
            let definition = app
                .top_level_grid_view
                .smart_folder_session()
                .unwrap()
                .root_snapshot()
                .unwrap()
                .definition
                .clone();
            app.settings.smart_folders = vec![definition.clone()];
            let grid = app.take_visible_smart_folder_grid();
            let mut session = app.top_level_grid_view.take_smart_folder_session().unwrap();
            let child = app.tmp.path().join("child");
            session.phase = SmartFolderOpenPhase::Child {
                logical_path: child.clone(),
                parked_root: SmartFolderRootPayload::Visible(grid),
            };
            app.top_level_grid_view
                .install_smart_folder_session(session);
            let mut state = super::super::top_level_grid_view::SmartFolderViewState::root(
                id,
                vec![child.clone()],
            );
            assert!(state.enter_containing_path(&child));
            app.top_level_grid_view.replace_surface(
                super::super::top_level_grid_view::TopLevelGridSurface::SmartFolder(state),
            );
            app.current_folder = Some(child);
            app.items_are_smart_folder_view = false;
            assert!(app.resident_smart_root_restore_is_exact(&definition));
            let path = crate::data_dir::get()
                .join("unused")
                .join("..")
                .join("__smart_folder__")
                .join(id.to_string());
            assert!(is_smart_folder_synthetic_path(&path));
            assert_eq!(smart_folder_id_from_synthetic_path(&path), Some(id));
            if through_open {
                let outcome = app.load_folder_or_convert_archive_with_auto_fullscreen_classified(
                    path,
                    false,
                    crate::app::OpenRequestOwner::Navigation,
                    Some(crate::app::OpenPathKind::Directory),
                    None,
                    crate::app::StartupListIntent::ExplicitList,
                );
                assert_eq!(outcome, crate::app::FolderOpenOutcome::Loaded);
            } else {
                assert!(app.restore_smart_folder_for_synthetic_path(&path));
            }
            assert_eq!(app.current_smart_folder_id, Some(id));
            assert!(app.items_are_smart_folder_view);
            assert_eq!(
                app.effective_folder(),
                Some(smart_folder_synthetic_path(id))
            );
            assert!(matches!(
                app.top_level_grid_view
                    .smart_folder_session()
                    .unwrap()
                    .phase,
                SmartFolderOpenPhase::Root
            ));
            assert!(app.smart_folder_pending.is_none());
            assert!(app.smart_folder_transition.is_none());
        }
    }

    fn park_smart_identity_test_root(app: &mut crate::app::App, grid: SmartFolderPreparedGrid) {
        let mut session = app.top_level_grid_view.take_smart_folder_session().unwrap();
        session.phase = SmartFolderOpenPhase::Child {
            logical_path: r"C:\Smart\child".into(),
            parked_root: SmartFolderRootPayload::Visible(grid),
        };
        app.top_level_grid_view
            .install_smart_folder_session(session);
        app.items_are_smart_folder_view = false;
        app.items = vec![GridItem::Image(r"C:\Smart\child\c.png".into())];
        app.settings.file_type_visibility = Default::default();
        app.settings
            .file_type_visibility
            .excluded_extensions
            .insert("jpg".into());
        app.page_identity_index = Arc::new(
            super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                &app.items,
                None,
                app.settings.file_type_visibility.clone(),
            ),
        );
    }

    #[test]
    fn smart_root_source_transfer_retains_revision_and_catches_changes_before_restore() {
        let mut app = crate::app::setup_app_for_test();
        let definition_id = install_smart_identity_test_root(&mut app, Default::default());
        let db = app.archive_cache_db.clone().unwrap();
        let files = tempfile::tempdir().unwrap();
        let source = files.path().join("book.rar");
        let key = crate::path_key::normalize_keep_drive(&source);
        let cached = files.path().join("book.zip");
        db.record(
            &source,
            1,
            2,
            crate::archive_converter::ArchiveFormat::Rar,
            &cached,
            3,
            1,
            false,
        )
        .unwrap();
        app.converted_archive_cache_paths = ConvertedArchiveSources::new(db.revision());
        app.converted_archive_cache_paths.insert(
            key.clone(),
            ConvertedArchiveSourceState::CachedZip {
                logical_source: source.clone(),
                path: cached,
            },
        );
        let retained = app.converted_archive_cache_paths.clone();
        let grid = app.take_visible_smart_folder_grid();
        assert_eq!(grid.converted_archive_cache_paths, retained);
        assert!(app.converted_archive_cache_paths.is_empty());
        park_smart_identity_test_root(&mut app, grid);
        db.delete_entry(&source).unwrap();

        assert!(app.restore_prepared_smart_folder_session(definition_id, None));
        assert_eq!(
            app.converted_archive_cache_paths.synced_revision(),
            db.revision()
        );
        assert_eq!(
            app.converted_archive_cache_paths.get(&key),
            Some(&ConvertedArchiveSourceState::Pending)
        );
    }

    #[test]
    fn cover_rotation_prepared_smart_root_rechecks_retained_legacy_materials_on_restore() {
        use crate::cover_source_scope::{CoverSourceScope, LoadedCoverIdentity};
        use crate::rotation_db::Rotation;

        let mut app = crate::app::setup_app_for_test();
        let definition_id = install_smart_identity_test_root(&mut app, Default::default());
        let ctx = egui::Context::default();
        let book = PathBuf::from("c:/smart/book.zip");
        let key = crate::adjustment_db::zip_entry_key(&book, "cover.png");
        let tex = ctx.load_texture(
            "retained-smart-cover",
            egui::ColorImage::filled([2, 1], egui::Color32::WHITE),
            Default::default(),
        );
        app.items = vec![GridItem::ZipFile(book.clone()); 4];
        app.thumbnails = [
            LoadedCoverIdentity::Legacy {
                scope: Some(CoverSourceScope::archive(&book)),
            },
            LoadedCoverIdentity::Page(key.clone()),
            LoadedCoverIdentity::Legacy { scope: None },
            LoadedCoverIdentity::Unknown,
        ]
        .into_iter()
        .map(|identity| {
            let mut state = ThumbnailState::loaded_raster(
                tex.clone(),
                crate::thumb_loader::ThumbLoadOrigin::FinalCache,
                false,
                2,
                crate::source_coverage::SourceCoverage::FullSource,
                Some((2, 1)),
                None,
            );
            if let ThumbnailState::Loaded { cover, .. } = &mut state {
                *cover = identity;
            }
            state
        })
        .collect();
        app.image_metas = vec![None; 4];
        app.visible_indices = vec![0, 1, 2, 3];
        let grid = app.take_visible_smart_folder_grid();
        park_smart_identity_test_root(&mut app, grid);
        app.update_rotation_page_owner([(key, Rotation::Cw90)]);

        assert!(app.restore_prepared_smart_folder_session(definition_id, None));
        assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
        for idx in 1..4 {
            assert!(
                matches!(&app.thumbnails[idx], ThumbnailState::Loaded { tex: restored, .. }
                if restored.id() == tex.id())
            );
        }
        assert_eq!(app.grid_tile_rotation(1), Rotation::Cw90);
        assert_eq!(app.grid_tile_rotation(2), Rotation::None);
        assert_eq!(app.grid_tile_rotation(3), Rotation::None);
    }

    #[test]
    fn smart_folder_cover_cache_restore_does_not_resurrect_stale_auto_aspect() {
        use crate::cover_auto_material::{AutoCropResults, AutoMaterial};
        use crate::cover_rotation_cache::{AutoCoverSlot, BookCoverId, InvalidationCompletion};
        use crate::cover_source_scope::LoadedCoverIdentity;

        let mut app = crate::app::setup_app_for_test();
        let definition_id = install_smart_identity_test_root(&mut app, Default::default());
        let ctx = egui::Context::default();
        let book = PathBuf::from("c:/smart/book.zip");
        let slot = AutoCoverSlot {
            logical_book: BookCoverId::from_grid_item(&GridItem::ZipFile(book.clone())).unwrap(),
            representative_page_key: crate::adjustment_db::zip_entry_key(&book, "cover.png"),
        };
        let old_stamp = app.cover_rotation_cache.stamp(slot.clone());
        let tex = ctx.load_texture(
            "smart-cover-cache-restore",
            egui::ColorImage::filled([2, 1], egui::Color32::WHITE),
            Default::default(),
        );
        let mut automatic = ThumbnailState::loaded_raster(
            tex.clone(),
            crate::thumb_loader::ThumbLoadOrigin::FinalCache,
            false,
            2,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((2, 1)),
            None,
        );
        if let ThumbnailState::Loaded {
            cover,
            auto_material,
            cover_cache_stamp,
            ..
        } = &mut automatic
        {
            *cover = LoadedCoverIdentity::Page(slot.representative_page_key.clone());
            *auto_material = AutoMaterial::Automatic(AutoCropResults::new([None; 4]));
            *cover_cache_stamp = old_stamp.clone();
        }
        let unchanged = ThumbnailState::loaded_raster(
            tex.clone(),
            crate::thumb_loader::ThumbLoadOrigin::FinalCache,
            false,
            2,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((2, 1)),
            None,
        );
        app.items = vec![
            GridItem::ZipFile(book),
            GridItem::Image(PathBuf::from("c:/smart/unchanged.png")),
        ];
        app.thumbnails = vec![automatic, unchanged];
        app.rebuild_auto_aspect_samples_from_loaded();
        assert_eq!(app.auto_aspect.samples.get(&0), Some(&0.5));
        assert_eq!(app.auto_aspect.samples.get(&1), Some(&0.5));
        let grid = app.take_visible_smart_folder_grid();
        assert_eq!(grid.layout.auto_aspect.samples.get(&0), Some(&0.5));
        park_smart_identity_test_root(&mut app, grid);

        // Invalidation completes while the root's pixels and samples are retained.
        app.cover_rotation_cache
            .complete_for_test(InvalidationCompletion {
                affected_slots: vec![slot],
                ..Default::default()
            });
        app.poll_cover_rotation_cache(&ctx);
        assert!(!app.cover_rotation_cache.is_current(&old_stamp));

        assert!(app.restore_prepared_smart_folder_session(definition_id, None));
        assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
        assert!(!app.auto_aspect.samples.contains_key(&0));
        assert_eq!(app.auto_aspect.samples.get(&1), Some(&0.5));
        assert_eq!(app.auto_aspect.samples.len(), 1);
        assert!(matches!(
            &app.thumbnails[1],
            ThumbnailState::Loaded { tex: restored, .. } if restored.id() == tex.id()
        ));
    }

    #[test]
    fn grid_scroll_smart_root_park_restore_keeps_own_row_anchor_and_request() {
        let mut app = crate::app::setup_app_for_test();
        let definition_id = install_smart_identity_test_root(&mut app, Default::default());
        app.selected = Some(1);
        app.grid_scroll.set_position(125.0);
        app.grid_scroll.set_row_anchor(Some(2));
        app.grid_scroll.set_reveal_requested(true);
        app.grid_scroll
            .request_edge(super::super::GridScrollIntent::Bottom);
        let root_scroll = app.grid_scroll.clone();
        let grid = app.take_visible_smart_folder_grid();
        assert_eq!(grid.layout.grid_scroll, root_scroll);
        assert_eq!(app.grid_scroll.offset(), 0.0);
        assert_eq!(app.grid_scroll.row_anchor(), None);
        assert!(!app.grid_scroll.reveal_requested());
        assert_eq!(app.grid_scroll.pending_edge(), None);
        park_smart_identity_test_root(&mut app, grid);
        app.grid_scroll.set_position(77.0);
        app.grid_scroll.set_row_anchor(Some(5));
        app.grid_scroll
            .request_edge(super::super::GridScrollIntent::Top);
        assert!(!app.grid_scroll.take_reveal());
        assert_eq!(
            app.grid_scroll.take_layout_request().edge(),
            Some(super::super::GridScrollIntent::Top)
        );
        assert_eq!(app.grid_scroll.row_anchor(), Some(5));
        assert!(app.restore_prepared_smart_folder_session(definition_id, None));
        assert_ne!(app.grid_scroll.session(), root_scroll.session());
        assert_eq!(app.grid_scroll.offset(), root_scroll.offset());
        assert_eq!(app.grid_scroll.geometry(), root_scroll.geometry());
        assert_eq!(app.grid_scroll.row_anchor(), Some(2));
        assert!(app.grid_scroll.reveal_requested());
        assert_eq!(
            app.grid_scroll.pending_edge(),
            Some(super::super::GridScrollIntent::Bottom)
        );
    }

    #[test]
    fn prepared_smart_root_restores_accepted_identity_policy_after_different_child() {
        use super::super::file_type_resume::PositionResolution;
        let mut app = crate::app::setup_app_for_test();
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        let definition_id = install_smart_identity_test_root(&mut app, policy.clone());
        let saved_root = Arc::clone(&app.page_identity_index);
        let position = crate::book_resume_db::ReadingPosition {
            page: 1,
            identity: crate::book_resume_db::PageIdentity::for_item(&app.items[1], None),
        };
        let grid = app.take_visible_smart_folder_grid();
        park_smart_identity_test_root(&mut app, grid);
        let saved_child = Arc::clone(&app.page_identity_index);
        assert_eq!(
            saved_child.resolve(&position),
            PositionResolution::HiddenIdentity
        );

        assert!(app.restore_prepared_smart_folder_session(definition_id, None));
        assert!(Arc::ptr_eq(&app.page_identity_index, &saved_root));
        assert_eq!(app.page_identity_index.policy, policy);
        assert_eq!(
            app.page_identity_index.resolve(&position),
            PositionResolution::Restored(1)
        );
        assert_eq!(
            saved_child.resolve(&position),
            PositionResolution::HiddenIdentity
        );
    }

    fn section1705_smart_root_filter_return(history: bool, pinned: bool) {
        use crate::app::{FolderHistoryDirection, StartupListIntent};
        let mut app = crate::app::setup_app_for_test();
        app.active_quick_folder_slot = None;
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.auto_fullscreen_zip_pdf = false;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.show_toolbar_search_local = pinned;
        let root = app.tmp.path().join("smart-history-local-filter");
        install_rating_rule_test_root(
            &mut app,
            root,
            &[
                ("alpha", SmartFolderEntryKind::Folder, 0),
                ("beta", SmartFolderEntryKind::Folder, 0),
            ],
            [true; 6],
            false,
        );
        let definition = app
            .top_level_grid_view
            .smart_folder_session()
            .unwrap()
            .root_snapshot()
            .unwrap()
            .definition
            .clone();
        let definition_id = definition.id;
        app.settings.smart_folders.push(definition);
        app.finish_page_identity_preparation_for_test();
        let ctx = egui::Context::default();
        app.search_target =
            crate::fts_index::SearchTarget::Only(vec![crate::fts_index::SourceKind::Filename]);
        app.show_search_bar = true;
        app.search_query = "alpha".into();
        app.execute_search(&ctx);
        wait_for_local_search(&mut app, &ctx);
        assert_eq!(app.visible_indices, [0]);
        let child = app.items[0].container_path().unwrap().to_owned();
        std::fs::write(child.join("child.jpg"), b"image").unwrap();
        app.selected = Some(0);
        assert!(app.modal_dialog_block_reason().is_none());
        assert!(app.begin_smart_grid_container_navigation(
            0,
            child.clone(),
            false,
            StartupListIntent::ExplicitList
        ));
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.effective_folder().as_deref() != Some(child.as_path())
            || app.smart_folder_busy()
            || app.sidecar_restore_active()
        {
            assert!(Instant::now() < deadline, "Smart child did not adopt");
            app.settle_open_path_classification_for_test();
            app.poll_smart_folder(&ctx);
            app.finish_page_identity_preparation_for_test();
            app.poll_sidecar_restore(&ctx);
            std::thread::yield_now();
        }
        assert!(app.resident_smart_root_restore_is_exact(&app.settings.smart_folders[0]));
        app.show_search_bar = true;
        app.search_query = "child draft".into();
        app.execute_search(&ctx);
        let cancel = Arc::clone(&app.search_pending.as_ref().unwrap().cancel);
        if !history {
            wait_for_local_search(&mut app, &ctx);
        }
        if history {
            assert!(app.history_nav_availability().is_ok());
            app.dispatch_main_folder_history_input(FolderHistoryDirection::Back);
        } else {
            assert!(
                app.restore_smart_folder_for_synthetic_path(&smart_folder_synthetic_path(
                    definition_id
                ))
            );
        }
        assert_eq!(
            app.effective_folder(),
            Some(smart_folder_synthetic_path(definition_id))
        );
        assert_eq!(app.items.len(), 2);
        if history {
            assert!(
                app.search_filter.is_none(),
                "history must not resurrect parked root filter"
            );
            assert!(app.search_pending.is_none());
            assert!(
                cancel.load(Ordering::Relaxed),
                "departing child's search must be retired"
            );
            assert!(!app.show_search_bar);
            assert_eq!(app.visible_indices, [0, 1]);
            assert_eq!(app.search_query, if pinned { "child draft" } else { "" });
        } else {
            assert!(app.show_search_bar);
            assert!(app.search_filter.is_some());
            assert_eq!(app.visible_indices, [0]);
            assert_eq!(
                app.search_query,
                if pinned { "child draft" } else { "alpha" }
            );
        }
    }

    #[test]
    fn section1705_smart_history_return_ends_parked_root_and_child_local_filters() {
        for pinned in [false, true] {
            section1705_smart_root_filter_return(true, pinned);
        }
    }

    #[test]
    fn section1705_smart_parent_return_preserves_parked_root_local_filter() {
        for pinned in [false, true] {
            section1705_smart_root_filter_return(false, pinned);
        }
    }

    #[test]
    fn section1409_smart_park_restore_keeps_pinned_local_draft_outside_listing_payload() {
        for (pin_at_park, pin_at_return) in
            [(false, false), (true, true), (false, true), (true, false)]
        {
            let mut app = crate::app::setup_app_for_test();
            let definition_id = install_smart_identity_test_root(&mut app, Default::default());
            app.settings.show_toolbar_search_local = pin_at_park;
            app.show_search_bar = true;
            app.search_query = "root draft".into();
            app.search_filter = Some(HashSet::from([0]).into());
            let grid = app.take_visible_smart_folder_grid();
            assert_eq!(
                app.search_query,
                if pin_at_park { "root draft" } else { "" }
            );
            assert_eq!(
                grid.temporary_search_query.as_deref(),
                (!pin_at_park).then_some("root draft")
            );
            park_smart_identity_test_root(&mut app, grid);
            app.search_query = "child draft".into();
            app.settings.show_toolbar_search_local = pin_at_return;
            assert!(app.restore_prepared_smart_folder_session(definition_id, None));
            assert_eq!(
                app.search_query,
                if !pin_at_park && !pin_at_return {
                    "root draft"
                } else {
                    "child draft"
                }
            );
            assert!(app.show_search_bar);
            assert!(app.search_filter.as_ref().unwrap().contains(&0));
        }
    }

    #[test]
    fn section1409_smart_reapply_keeps_current_pinned_draft_and_submitted_query_separate() {
        let mut app = crate::app::setup_app_for_test();
        install_smart_identity_test_root(&mut app, Default::default());
        app.settings.show_toolbar_search_local = true;
        app.search_query = "new child draft".into();
        app.smart_folder_local_search_reapply = Some(super::super::LocalSearchReplay {
            submitted: Some(Arc::new(super::super::LocalSearchSubmission {
                query: "root submission".into(),
                target: crate::fts_index::SearchTarget::Only(vec![
                    crate::fts_index::SourceKind::Filename,
                ]),
                or_mode: false,
            })),
            draft: "old root draft".into(),
        });
        app.search_target =
            crate::fts_index::SearchTarget::Only(vec![crate::fts_index::SourceKind::Filename]);
        let ctx = egui::Context::default();
        app.reapply_local_search_after_smart_folder_prepare(&ctx);
        assert_eq!(app.search_query, "new child draft");
        assert_eq!(
            app.search_pending.as_ref().unwrap().request.submitted.query,
            "root submission"
        );
    }

    #[test]
    fn prepared_smart_root_delete_remaps_identity_without_mutating_saved_arc() {
        use super::super::file_type_resume::PositionResolution;
        let mut app = crate::app::setup_app_for_test();
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        let definition_id = install_smart_identity_test_root(&mut app, policy.clone());
        let saved_root = Arc::clone(&app.page_identity_index);
        let first = app.items[0].drag_source_path().unwrap().to_path_buf();
        let position = crate::book_resume_db::ReadingPosition {
            page: 1,
            identity: crate::book_resume_db::PageIdentity::for_item(&app.items[1], None),
        };
        let mut grid = app.take_visible_smart_folder_grid();
        let retired = grid.remove_paths(&HashSet::from([crate::path_key::normalize_keep_drive(
            &first,
        )]));
        app.retire_smart_folder_payloads(
            retired.map(|index| Box::new(index) as RetiredSmartFolderPayload),
        );
        park_smart_identity_test_root(&mut app, grid);

        assert!(app.restore_prepared_smart_folder_session(definition_id, None));
        assert_eq!(app.items, [GridItem::Image(r"C:\Smart\b.jpg".into())]);
        assert_eq!(app.page_identity_index.policy, policy);
        assert_eq!(
            app.page_identity_index.resolve(&position),
            PositionResolution::Restored(0)
        );
        assert_eq!(
            saved_root.resolve(&position),
            PositionResolution::Restored(1)
        );
        assert!(!Arc::ptr_eq(&app.page_identity_index, &saved_root));
    }

    #[test]
    fn grid_cursor_saved_smart_root_deleted_cursor_rebases_before_restore() {
        let mut app = crate::app::setup_app_for_test();
        let definition_id = install_smart_identity_test_root(&mut app, Default::default());
        let mut grid = app.take_visible_smart_folder_grid();
        grid.items.extend([
            GridItem::Image(r"C:\Smart\c.jpg".into()),
            GridItem::Image(r"C:\Smart\d.jpg".into()),
        ]);
        grid.thumbnails
            .extend([ThumbnailState::Failed, ThumbnailState::Failed]);
        grid.image_metas.extend([None, None]);
        grid.visible_indices = vec![0, 1, 2, 3];
        // Shift extension from A to C, then C is removed in another context.
        grid.selected = Some(2);
        grid.grid_click_selection_anchor_index = Some(0);
        let removed = HashSet::from([crate::path_key::normalize_keep_drive(std::path::Path::new(
            r"C:\Smart\c.jpg",
        ))]);
        let retired = grid.remove_paths(&removed);
        app.retire_smart_folder_payloads(
            retired.map(|index| Box::new(index) as RetiredSmartFolderPayload),
        );
        assert_eq!(grid.selected, Some(2));
        assert_eq!(grid.grid_click_selection_anchor_index, Some(2));
        park_smart_identity_test_root(&mut app, grid);
        assert!(app.restore_prepared_smart_folder_session(definition_id, None));
        assert_eq!(app.selected, Some(2));
        assert_eq!(
            app.grid_click_selection_anchor
                .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
            Some(2)
        );
        let order = app.current_grid_order().to_vec();
        let generation = app.items_generation;
        let items = app.items.clone();
        let app = &mut *app;
        crate::ui_main::apply_grid_click_selection(
            crate::settings::GridClickSelectionMode::Explorer,
            &mut app.selected,
            &mut app.grid_click_selection_anchor,
            generation,
            &mut app.checked,
            &order,
            &items,
            false,
            1,
            false,
            true,
        );
        assert_eq!(app.checked, HashSet::from([1, 2]));
        let mut grid = app.take_visible_smart_folder_grid();
        let removed = grid
            .items
            .iter()
            .filter_map(GridItem::drag_source_path)
            .map(crate::path_key::normalize_keep_drive)
            .collect();
        let _ = grid.remove_paths(&removed);
        assert_eq!(grid.selected, None);
        assert_eq!(grid.grid_click_selection_anchor_index, None);
    }

    fn smart_membership_identity_test_result(
        app: &crate::app::App,
    ) -> (
        SmartFolderRatingMembershipPrepared,
        SmartFolderRatingMembershipPending,
    ) {
        let snapshot = app
            .top_level_grid_view
            .smart_folder_session()
            .unwrap()
            .root_snapshot()
            .unwrap()
            .clone();
        let definition_id = snapshot.definition.id;
        let source = SmartFolderRatingMembershipSource {
            context_id: app.projected_viewer_context_id(),
            items_generation: app.items_generation,
            item_count: app.items.len(),
            page_identity_index: Arc::clone(&app.page_identity_index),
        };
        let prepared = PreparedSmartFolder {
            presentation: SmartFolderPresentation::current(app, snapshot.definition.grouping),
            snapshot,
            items: [r"C:\Smart\b.jpg", r"C:\Smart\c.jpg", r"C:\Smart\d.jpg"]
                .map(|path| GridItem::Image(path.into()))
                .to_vec(),
            image_metas: vec![None; 3],
            video_items: Vec::new(),
            metadata: super::super::subfolder_expansion::PreparedSubfolderMetadata {
                rating_cache: HashMap::from([(0, 5), (1, 5), (2, 0)]),
                tags_cache: HashMap::new(),
                local_adjust_pages: HashSet::new(),
                page_edits: None,
                video_pin_blobs: HashMap::new(),
                folder_pin_map: None,
                aggregate: None,
            },
            resort_metadata: Arc::new(ReusedSmartFolderMetadata::default()),
            item_rating_masks: Some(vec![[false, false, false, false, false, true]; 3]),
            metadata_revision: app.smart_folder_metadata_revision,
            rating_write_generation: app.rating_session_write_generation,
            rating_sort_failed: false,
            refresh: false,
            authoritative_rescan: false,
            authoritative_ignored_tombstones: HashSet::new(),
            applied_tombstones: HashSet::new(),
        };
        let keys = app
            .items
            .iter()
            .filter_map(GridItem::drag_source_path)
            .map(crate::adjustment_db::normalize_path)
            .collect();
        let prepared =
            prepare_smart_rating_membership_index(prepared, source, keys, &HashMap::new());
        let (_, rx) = mpsc::channel();
        let pending = SmartFolderRatingMembershipPending {
            definition_id,
            write_generation: app.rating_session_write_generation,
            metadata_revision: app.smart_folder_metadata_revision,
            page_edit_revision: app.page_edit_revision,
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
        };
        (prepared, pending)
    }

    #[test]
    fn smart_membership_worker_maps_only_new_entrant_and_keeps_old_index_immutable() {
        use super::super::file_type_resume::PositionResolution;
        let mut app = crate::app::setup_app_for_test();
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        install_smart_identity_test_root(&mut app, policy.clone());
        app.top_level_grid_view
            .smart_folder_session_mut()
            .unwrap()
            .item_rating_masks = Some(vec![[true; 6]; 2]);
        let original = Arc::clone(&app.page_identity_index);
        let c = GridItem::Image(r"C:\Smart\c.jpg".into());
        let position = crate::book_resume_db::ReadingPosition {
            page: 1,
            identity: crate::book_resume_db::PageIdentity::for_item(&c, None),
        };
        let (prepared, pending) = smart_membership_identity_test_result(&app);
        assert_eq!(prepared.append_slots, [None, Some(2), None]);
        app.install_smart_folder_rating_membership(prepared, pending);
        assert_eq!(app.items.len(), 3);
        assert_eq!(app.items[2], c);
        assert_eq!(
            app.page_identity_index.resolve(&position),
            PositionResolution::Restored(2)
        );
        assert_eq!(app.page_identity_index.policy, policy);
        assert_eq!(
            original.resolve(&position),
            PositionResolution::HiddenIdentity
        );
        assert!(!Arc::ptr_eq(&app.page_identity_index, &original));
    }

    #[test]
    fn smart_membership_rejects_stale_base_arc_or_newer_rating_write_before_append() {
        for newer_rating in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            install_smart_identity_test_root(&mut app, Default::default());
            let (prepared, pending) = smart_membership_identity_test_result(&app);
            let original_items = app.items.clone();
            if newer_rating {
                app.record_rating_session_write("newer-rating".into(), 4, true);
            } else {
                app.page_identity_index = Arc::new((*app.page_identity_index).clone());
            }
            let current = Arc::clone(&app.page_identity_index);
            app.install_smart_folder_rating_membership(prepared, pending);
            assert_eq!(app.items, original_items);
            assert!(Arc::ptr_eq(&app.page_identity_index, &current));
        }
    }

    fn assert_smart_membership_reconciles_published_source(cached_zip: bool) {
        use crate::app::{ConvertedArchiveCachePathsMsg, ConvertedArchiveCachePathsPending};
        use crate::thumb_loader::ConvertedSourceBinding;

        let mut app = crate::app::setup_app_for_test();
        install_smart_identity_test_root(&mut app, Default::default());
        let source = PathBuf::from(r"C:\Smart\book.rar");
        let cached = PathBuf::from(r"C:\Cache\book.zip");
        let archive_key = crate::path_key::normalize_keep_drive(&source);
        let direct = ConvertedArchiveSourceState::Direct(source.clone());
        let converted = ConvertedArchiveSourceState::CachedZip {
            logical_source: source.clone(),
            path: cached.clone(),
        };
        let (previous, published, stale_read, matching_read) = if cached_zip {
            (direct, converted, &source, &cached)
        } else {
            (converted, direct, &cached, &source)
        };
        app.items = vec![
            GridItem::ConvertibleArchive {
                path: source.clone(),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            GridItem::ZipDir {
                zip_path: source.clone(),
                dir_prefix: "chapter/".into(),
                is_archive: false,
                representative: Some("chapter/cover.jpg".into()),
            },
        ];
        app.page_identity_index = Arc::new(
            super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                &app.items,
                None,
                Default::default(),
            ),
        );
        app.top_level_grid_view
            .smart_folder_session_mut()
            .unwrap()
            .item_rating_masks = Some(vec![[true; 6]; 2]);
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "smart-membership-source-publication",
            egui::ColorImage::filled([2, 1], egui::Color32::WHITE),
            Default::default(),
        );
        app.thumbnails = [stale_read, matching_read]
            .into_iter()
            .map(|read_archive| {
                let mut thumbnail = ThumbnailState::loaded_raster(
                    texture.clone(),
                    crate::thumb_loader::ThumbLoadOrigin::FinalCache,
                    false,
                    2,
                    crate::source_coverage::SourceCoverage::FullSource,
                    Some((2, 1)),
                    None,
                );
                if let ThumbnailState::Loaded {
                    converted_source_binding,
                    ..
                } = &mut thumbnail
                {
                    *converted_source_binding = Some(ConvertedSourceBinding {
                        archive_key: archive_key.clone(),
                        read_archive: crate::path_key::normalize_keep_drive(read_archive),
                    });
                }
                thumbnail
            })
            .collect();
        let revision = app.archive_cache_db.as_ref().unwrap().revision();
        app.converted_archive_cache_paths = ConvertedArchiveSources::new(revision);
        app.converted_archive_cache_paths
            .insert(archive_key.clone(), previous);
        let (mut prepared, pending) = smart_membership_identity_test_result(&app);
        let mut incoming = ConvertedArchiveSources::new(revision);
        incoming.insert(archive_key.clone(), published.clone());
        prepared.prepared.metadata.aggregate = Some(
            super::super::subfolder_expansion::PreparedAggregateMetadata {
                adjustment_page_params: HashMap::new(),
                export_crop_page_settings: HashMap::new(),
                view_trim_page_overrides: HashMap::new(),
                mask_pages: HashSet::new(),
                conceal_pages: HashSet::new(),
                comic_pages: HashSet::new(),
                folder_pin_map: HashMap::new(),
                converted_archive_cache_paths: incoming,
                catalog: None,
            },
        );

        app.install_smart_folder_rating_membership(prepared, pending);
        assert_eq!(
            app.converted_archive_cache_paths.get(&archive_key),
            Some(&published)
        );
        let evicted_at_publication = matches!(app.thumbnails[0], ThumbnailState::Evicted);
        assert!(
            matches!(&app.thumbnails[1], ThumbnailState::Loaded { tex, .. }
            if tex.id() == texture.id())
        );

        // A previously queued equivalent reply sees changed=false. Publication itself
        // must reconcile retained materials; this reply cannot repair a missed check.
        let (tx, rx) = mpsc::channel();
        tx.send(ConvertedArchiveCachePathsMsg::Resolved {
            archive_key,
            state: published,
            idx: 0,
            ordinal: 1,
            elapsed_ms: 0.0,
            input_seq: 0,
        })
        .unwrap();
        app.converted_archive_cache_paths_pending = Some(ConvertedArchiveCachePathsPending {
            generation: app.items_generation,
            cascade_depth: app.settings.folder_thumb_depth as usize,
            cancel: Arc::new(AtomicBool::new(false)),
            desired_indices: Arc::new(std::sync::RwLock::new(HashSet::from([0]))),
            rx,
            pin_archive_dependencies: HashMap::new(),
        });
        app.poll_converted_archive_cache_paths(&ctx);
        assert!(
            evicted_at_publication,
            "membership publication kept a stale Loaded material"
        );
        assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
        assert!(
            matches!(&app.thumbnails[1], ThumbnailState::Loaded { tex, .. }
            if tex.id() == texture.id())
        );
    }

    #[test]
    fn smart_membership_source_publication_reconciles_direct_to_cached_zip() {
        assert_smart_membership_reconciles_published_source(true);
    }

    #[test]
    fn smart_membership_source_publication_reconciles_cached_zip_to_direct() {
        assert_smart_membership_reconciles_published_source(false);
    }

    #[test]
    fn cancelling_pending_owners_moves_queued_results_and_confirm_snapshot_together() {
        struct DropProbe {
            tx: std::sync::mpsc::Sender<std::thread::ThreadId>,
        }
        impl Drop for DropProbe {
            fn drop(&mut self) {
                let _ = self.tx.send(std::thread::current().id());
            }
        }

        let mut definition = crate::settings::SmartFolderDefinition::new("queued-drop");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            PathBuf::from(r"C:\Books"),
            true,
            true,
            Default::default(),
        ));

        let queued_entries = Arc::new(vec![smart_entry(r"C:\Books\queued.zip", 0, "")]);
        let queued_entries_weak = Arc::downgrade(&queued_entries);
        let queued_snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition: definition.clone(),
            entries: Arc::clone(&queued_entries),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        drop(queued_entries);
        let (scan_tx, scan_rx) = mpsc::channel();
        scan_tx
            .send(SmartFolderScanEvent::Done(SmartFolderScanResult {
                snapshot: queued_snapshot,
            }))
            .unwrap();
        drop(scan_tx);
        let scan_cancel = Arc::new(AtomicBool::new(false));
        let scan_pending = SmartFolderPending {
            definition_id: definition.id,
            generation: 1,
            refresh: false,
            tombstones_at_start: HashSet::new(),
            cancel: Arc::clone(&scan_cancel),
            rx: scan_rx,
        };

        let (_prepare_tx, prepare_rx) = mpsc::channel();
        let prepare_cancel = Arc::new(AtomicBool::new(false));
        let prepare_pending = SmartFolderPreparePending {
            definition_id: definition.id,
            generation: 1,
            cancel: Arc::clone(&prepare_cancel),
            rx: prepare_rx,
        };

        let confirm_entries = Arc::new(vec![smart_entry(r"C:\Books\confirm.zip", 0, "")]);
        let confirm_entries_weak = Arc::downgrade(&confirm_entries);
        let confirm = SmartFolderConfirmPending {
            snapshot: SmartFolderSnapshot {
                file_type_visibility: Default::default(),
                definition,
                entries: Arc::clone(&confirm_entries),
                video_thumb_overrides: HashMap::new(),
                diag: SmartFolderDiag::default(),
            },
            result_count: 1,
            membership: None,
            membership_revision: None,
            generation: 1,
            refresh: false,
            tombstones_at_start: HashSet::new(),
        };
        drop(confirm_entries);

        let mut retired = cancelled_smart_folder_payloads(
            Some(scan_pending),
            Some(prepare_pending),
            Some(Box::new(confirm)),
        );
        assert!(scan_cancel.load(Ordering::Relaxed));
        assert!(prepare_cancel.load(Ordering::Relaxed));
        assert_eq!(retired.len(), 3);
        assert!(queued_entries_weak.upgrade().is_some());
        assert!(confirm_entries_weak.upgrade().is_some());

        let ui_thread = std::thread::current().id();
        let (drop_tx, drop_rx) = mpsc::channel();
        retired.push(Box::new(DropProbe { tx: drop_tx }) as RetiredSmartFolderPayload);
        std::thread::Builder::new()
            .name("smart-folder-cancel-drop-test".into())
            .spawn(move || drop(retired))
            .unwrap()
            .join()
            .unwrap();
        assert_ne!(drop_rx.recv().unwrap(), ui_thread);
        assert!(queued_entries_weak.upgrade().is_none());
        assert!(confirm_entries_weak.upgrade().is_none());
    }

    #[test]
    fn metadata_refresh_dependency_matches_only_saved_filter_inputs() {
        let mut definition = crate::settings::SmartFolderDefinition::new("books");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            PathBuf::from(r"C:\Books"),
            true,
            true,
            Default::default(),
        ));

        assert!(!smart_folder_definition_uses_metadata(
            &definition,
            SmartFolderMetadataDependency::Rating
        ));
        assert!(!smart_folder_definition_uses_metadata(
            &definition,
            SmartFolderMetadataDependency::Tags
        ));
        assert!(!smart_folder_definition_uses_metadata(
            &definition,
            SmartFolderMetadataDependency::Edits
        ));
        assert!(!smart_folder_definition_uses_metadata(
            &definition,
            SmartFolderMetadataDependency::Bookmarks
        ));

        definition.rules[0].filter.ratings[0] = false;
        assert!(smart_folder_definition_uses_metadata(
            &definition,
            SmartFolderMetadataDependency::Rating
        ));
        definition.rules[0].filter.ratings = [true; 6];

        definition.rules[0]
            .filter
            .tags
            .insert("favorite".to_owned());
        assert!(smart_folder_definition_uses_metadata(
            &definition,
            SmartFolderMetadataDependency::Tags
        ));
        definition.rules[0].filter.tags.clear();

        definition.rules[0]
            .filter
            .edits
            .insert(crate::settings::FacetEditFlag::Adjustment);
        assert!(smart_folder_definition_uses_metadata(
            &definition,
            SmartFolderMetadataDependency::Edits
        ));
        definition.rules[0].filter.edits.clear();
        definition.rules[0]
            .filter
            .edits
            .insert(crate::settings::FacetEditFlag::Bookmarked);
        assert!(smart_folder_definition_uses_metadata(
            &definition,
            SmartFolderMetadataDependency::Bookmarks
        ));
    }

    fn run_test_scan(
        definition: crate::settings::SmartFolderDefinition,
        options: SmartFolderScanOptions,
    ) -> SmartFolderScanResult {
        let cancel = AtomicBool::new(false);
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let (tx, _rx) = mpsc::channel();
        scan_smart_folder(definition, options, &cancel, &io_sem, &tx).unwrap()
    }

    #[test]
    fn smart_folder_never_descends_into_portable_metadata_bundle() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        let bundle = root.join(crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME);
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::write(root.join("visible.jpg"), b"v").unwrap();
        std::fs::write(bundle.join("internal.jpg"), b"i").unwrap();

        let mut definition = crate::settings::SmartFolderDefinition::new("internal-filter");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root.clone(),
            true,
            true,
            Default::default(),
        ));
        let result = run_test_scan(definition, unfiltered_scan_options());
        assert!(
            result
                .snapshot
                .entries
                .iter()
                .all(|entry| !entry.path.starts_with(&bundle))
        );
        assert!(result.snapshot.entries.iter().any(|entry| {
            entry.path.file_name().and_then(|name| name.to_str()) == Some("visible.jpg")
        }));
    }

    #[test]
    fn unique_rule_roots_put_specific_roots_first_and_ignore_disabled_rules() {
        let mut definition = crate::settings::SmartFolderDefinition::new("books");
        definition.rules = vec![
            rule(
                uuid::Uuid::new_v4(),
                PathBuf::from(r"C:\Books"),
                true,
                true,
                Default::default(),
            ),
            rule(
                uuid::Uuid::new_v4(),
                PathBuf::from(r"C:\Books\Done"),
                true,
                true,
                Default::default(),
            ),
            rule(
                uuid::Uuid::new_v4(),
                PathBuf::from(r"D:\Download"),
                false,
                true,
                Default::default(),
            ),
        ];
        let roots = unique_rule_roots(&active_rules(&definition));
        assert_eq!(
            roots,
            [PathBuf::from(r"C:\Books\Done"), PathBuf::from(r"C:\Books")]
        );
    }

    #[test]
    fn candidate_names_are_lowercased_only_when_an_applicable_rule_uses_name_filter() {
        let root = PathBuf::from(r"C:\Books");
        let mut definition = crate::settings::SmartFolderDefinition::new("books");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root.clone(),
            true,
            true,
            Default::default(),
        ));
        let active = active_rules(&definition);
        assert!(!applicable_rules_need_name_lower(&rules_for_directory(
            &active, &root
        )));

        definition.rules[0].filter.name_contains = "Sample".into();
        let active = active_rules(&definition);
        assert!(applicable_rules_need_name_lower(&rules_for_directory(
            &active, &root
        )));
    }

    #[test]
    fn cheap_filter_matches_kind_name_extension_date_and_size() {
        let now = now_unix_secs();
        let path = PathBuf::from(r"C:\Books\Sample.cbz");
        let mut filter = crate::settings::SmartFolderFilter::default();
        filter.name_contains = "sample".into();
        filter.kinds.insert(crate::settings::FacetItemKind::Zip);
        filter.extensions.insert("cbz".into());
        filter.date_preset = Some(crate::settings::FacetDatePreset::Last7Days);
        filter.size_preset = Some(crate::settings::FacetSizePreset::MiB1To10);
        assert!(passes_cheap_filter_values(
            SmartFolderEntryKind::Zip,
            &path,
            "sample.cbz",
            now,
            Some(2 * 1024 * 1024),
            &filter,
            "sample",
            now,
        ));
        filter.extensions.clear();
        filter.extensions.insert("pdf".into());
        assert!(!passes_cheap_filter_values(
            SmartFolderEntryKind::Zip,
            &path,
            "sample.cbz",
            now,
            Some(2 * 1024 * 1024),
            &filter,
            "sample",
            now,
        ));
    }

    #[test]
    fn cheap_size_filter_rejects_unknown_zero_size() {
        let mut filter = crate::settings::SmartFolderFilter {
            size_preset: Some(crate::settings::FacetSizePreset::Under1MiB),
            ..Default::default()
        };
        assert!(!passes_cheap_filter_values(
            SmartFolderEntryKind::Folder,
            Path::new(r"C:\Books\unknown"),
            "unknown",
            now_unix_secs(),
            None,
            &filter,
            "",
            now_unix_secs(),
        ));
        assert!(!passes_cheap_filter_values(
            SmartFolderEntryKind::Image,
            Path::new(r"C:\Books\empty.jpg"),
            "empty.jpg",
            now_unix_secs(),
            Some(0),
            &filter,
            "",
            now_unix_secs(),
        ));
        filter.size_preset = None;
        assert!(passes_cheap_filter_values(
            SmartFolderEntryKind::Folder,
            Path::new(r"C:\Books\unknown"),
            "unknown",
            now_unix_secs(),
            None,
            &filter,
            "",
            now_unix_secs(),
        ));
    }

    #[test]
    fn prepare_sort_keys_cover_only_included_entries_and_share_parent_keys() {
        let entries = vec![
            smart_entry(r"C:\Books\series\a.jpg", 0, "series"),
            smart_entry(r"C:\Books\excluded.jpg", 0, ""),
            smart_entry(r"C:\Books\series\b.jpg", 0, "series"),
        ];
        let keys = build_smart_entry_sort_keys(
            &entries,
            &[0, 2],
            crate::settings::SortOrder::FileName,
            &crate::settings::GridDisplayOrder::default(),
        );

        assert_eq!(
            keys.len(),
            2,
            "excluded snapshot rows must not own sort keys"
        );
        assert!(Arc::ptr_eq(
            &keys[0].relative_parent,
            &keys[1].relative_parent
        ));
    }

    #[test]
    fn smart_child_worker_keeps_hidden_video_in_ordinary_entrance_inventory() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("ordinary");
        std::fs::create_dir(&folder).unwrap();
        let image = folder.join("page.png");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(folder.join("clip.mp4"), b"video").unwrap();
        app.settings.book_root = Some(app.tmp.path().join("books"));
        app.settings
            .file_type_visibility
            .excluded_extensions
            .insert("mp4".into());
        let source = SmartChildSource::try_new(folder.clone(), folder.clone()).unwrap();
        let pending = app
            .begin_smart_child_preflight_with_source_kind(
                &source,
                SmartChildKind::Folder,
                Some(super::super::OpenPathKind::Directory),
            )
            .unwrap();
        let SmartPhysicalPreflight::Folder { rx, .. } = &pending else {
            panic!("folder worker")
        };
        let scan = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!(scan.all_media.len(), 2);
        assert!(!app.scanned_folder_is_image_book(&folder, &scan));
        let listing = super::super::folder_scan::materialize_local_folder_listing(
            &folder,
            scan,
            &app.settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert_eq!(listing.items, [GridItem::Image(image)]);
    }

    #[test]
    fn compiled_smart_child_worker_excludes_hidden_image_before_entrance() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("books").join("Book");
        std::fs::create_dir_all(&folder).unwrap();
        let image = folder.join("page.png");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(folder.join("clip.mp4"), b"video").unwrap();
        app.settings.book_root = Some(app.tmp.path().join("books"));
        app.settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        let source = SmartChildSource::try_new(folder.clone(), folder.clone()).unwrap();
        let pending = app
            .begin_smart_child_preflight_with_source_kind(
                &source,
                SmartChildKind::Folder,
                Some(super::super::OpenPathKind::Directory),
            )
            .unwrap();
        let SmartPhysicalPreflight::Folder { rx, .. } = &pending else {
            panic!("folder worker")
        };
        let scan = rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        assert_eq!(scan.all_media.len(), 1);
        assert!(!app.scanned_folder_is_image_book(&folder, &scan));
        let listing = super::super::folder_scan::materialize_local_folder_listing(
            &folder,
            scan,
            &app.settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert_eq!(listing.items, [GridItem::Video(folder.join("clip.mp4"))]);
    }

    #[test]
    fn compiled_smart_candidates_preserve_video_names_and_disable_sidecars() {
        let shelf = tempfile::tempdir().unwrap();
        let book = shelf.path().join("Book");
        let fixture = || {
            [
                ("page.jpg", SmartFolderEntryKind::Image),
                ("page.mp4", SmartFolderEntryKind::Video),
                ("page.miv.mkv", SmartFolderEntryKind::Video),
            ]
            .into_iter()
            .map(|(name, kind)| SmartFolderCandidate {
                path: book.join(name),
                kind,
                mtime: 1,
                file_size: Some(1),
            })
            .collect::<Vec<_>>()
        };
        let names = ["page.jpg", "page.mp4", "page.miv.mkv", "page.miv.json"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut options = unfiltered_scan_options();
        options.books_root = Some(shelf.path().to_path_buf());
        options.skip_image_if_video_exists = true;
        let mut candidates = fixture();
        let sidecars = normalize_smart_folder_candidates(&mut candidates, &names, &options);
        assert_eq!(candidates.len(), 3);
        assert!(sidecars.is_empty());
        options.books_root = Some(shelf.path().join("elsewhere"));
        let mut candidates = fixture();
        normalize_smart_folder_candidates(&mut candidates, &names, &options);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].path, book.join("page.miv.mkv"));
    }

    #[test]
    fn scan_collects_folders_images_videos_audio_and_supported_containers() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let child = root.join("child");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(root.join("cover.jpg"), b"image").unwrap();
        std::fs::write(root.join("movie.mp4"), b"video").unwrap();
        std::fs::write(root.join("track.mp3"), b"audio").unwrap();
        std::fs::write(root.join("book.zip"), b"zip").unwrap();
        std::fs::write(root.join("book.pdf"), b"pdf").unwrap();
        std::fs::write(root.join("book.7z"), b"archive").unwrap();
        std::fs::write(root.join("note.txt"), b"ignored").unwrap();
        std::fs::write(child.join("inside.webp"), b"image").unwrap();

        let mut definition = crate::settings::SmartFolderDefinition::new("books");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root,
            true,
            true,
            Default::default(),
        ));
        let cancel = AtomicBool::new(false);
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let (tx, _rx) = mpsc::channel();
        let result =
            scan_smart_folder(definition, unfiltered_scan_options(), &cancel, &io_sem, &tx)
                .unwrap();
        let names: HashSet<_> = result
            .snapshot
            .entries
            .iter()
            .filter_map(|entry| entry.path.file_name()?.to_str().map(str::to_owned))
            .collect();
        assert!(names.contains("child"));
        assert!(names.contains("cover.jpg"));
        assert!(names.contains("movie.mp4"));
        assert!(names.contains("track.mp3"));
        assert!(names.contains("book.zip"));
        assert!(names.contains("book.pdf"));
        assert!(names.contains("book.7z"));
        assert!(names.contains("inside.webp"));
        assert!(!names.contains("note.txt"));
    }

    #[test]
    fn smart_candidates_keep_selected_sidecar_in_each_explicit_candidate_order() {
        for extensions in [["jpg", "png"], ["png", "jpg"]] {
            for hide_adopted in [false, true] {
                let source = PathBuf::from("album/song.mp3");
                let adopted = source.with_extension(extensions[1]);
                let mut candidates = vec![SmartFolderCandidate {
                    path: source.clone(),
                    kind: SmartFolderEntryKind::Audio,
                    mtime: 1,
                    file_size: Some(5),
                }];
                candidates.extend(extensions.iter().map(|ext| SmartFolderCandidate {
                    path: source.with_extension(ext),
                    kind: SmartFolderEntryKind::Image,
                    mtime: 1,
                    file_size: Some(5),
                }));
                let mut options = unfiltered_scan_options();
                options.skip_image_if_video_exists = true;
                if hide_adopted {
                    options
                        .file_type_visibility
                        .excluded_extensions
                        .insert(extensions[1].into());
                }
                let sidecars =
                    normalize_smart_folder_candidates(&mut candidates, &HashSet::new(), &options);
                assert_eq!(
                    sidecars.get(&crate::path_key::normalize_keep_drive(&source)),
                    Some(&adopted)
                );
                assert_eq!(candidates.len(), 1);
                assert_eq!(candidates[0].path, source);
            }
        }
    }

    #[test]
    fn smart_folder_keeps_selected_sidecar_when_only_its_image_kind_is_hidden() {
        let temp = tempfile::tempdir().unwrap();
        for name in [
            "song.mp3",
            "song.jpg",
            "song.png",
            "movie.mp4",
            "movie.jpg",
            "movie.png",
        ] {
            std::fs::write(temp.path().join(name), b"fixture").unwrap();
        }
        let mut definition = crate::settings::SmartFolderDefinition::new("media");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            temp.path().to_path_buf(),
            true,
            false,
            Default::default(),
        ));
        let mut options = unfiltered_scan_options();
        options.skip_image_if_video_exists = true;
        let baseline = run_test_scan(definition.clone(), options.clone());
        for source_name in ["song.mp3", "movie.mp4"] {
            let source = temp.path().join(source_name);
            let adopted = baseline
                .snapshot
                .video_thumb_overrides
                .get(&crate::path_key::normalize_keep_drive(&source))
                .unwrap();
            assert!([source.with_extension("jpg"), source.with_extension("png")].contains(adopted));
            // read_dir order is intentionally preserved by this producer.
            let mut hidden_options = options.clone();
            hidden_options
                .file_type_visibility
                .excluded_extensions
                .insert(adopted.extension().unwrap().to_str().unwrap().to_owned());
            let hidden = run_test_scan(definition.clone(), hidden_options);
            assert_eq!(
                hidden.snapshot.video_thumb_overrides,
                baseline.snapshot.video_thumb_overrides
            );
        }
        assert_eq!(baseline.snapshot.entries.len(), 2);
        assert!(baseline.snapshot.entries.iter().all(|entry| {
            [temp.path().join("song.mp3"), temp.path().join("movie.mp4")].contains(&entry.path)
        }));
    }

    #[test]
    fn scan_hides_same_folder_video_sidecar_and_keeps_it_as_thumbnail_override() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        let video = root.join("movie.mp4");
        let sidecar = root.join("movie.jpg");
        std::fs::write(&video, b"video").unwrap();
        std::fs::write(&sidecar, b"image").unwrap();

        let mut definition = crate::settings::SmartFolderDefinition::new("videos");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root,
            true,
            false,
            Default::default(),
        ));
        let mut options = unfiltered_scan_options();
        options.skip_image_if_video_exists = true;
        let result = run_test_scan(definition, options);

        assert!(
            result
                .snapshot
                .entries
                .iter()
                .any(|entry| crate::folder_tree::path_eq(&entry.path, &video))
        );
        assert!(
            !result
                .snapshot
                .entries
                .iter()
                .any(|entry| crate::folder_tree::path_eq(&entry.path, &sidecar))
        );
        assert_eq!(
            result
                .snapshot
                .video_thumb_overrides
                .get(&crate::path_key::normalize_keep_drive(&video)),
            Some(&sidecar)
        );
    }

    #[test]
    fn scan_does_not_merge_same_stem_media_from_different_physical_folders() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let video_dir = root.join("videos");
        let image_dir = root.join("images");
        std::fs::create_dir_all(&video_dir).unwrap();
        std::fs::create_dir_all(&image_dir).unwrap();
        let video = video_dir.join("same.mp4");
        let image = image_dir.join("same.jpg");
        std::fs::write(&video, b"video").unwrap();
        std::fs::write(&image, b"image").unwrap();

        let mut definition = crate::settings::SmartFolderDefinition::new("media");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root,
            true,
            true,
            Default::default(),
        ));
        let mut options = unfiltered_scan_options();
        options.skip_image_if_video_exists = true;
        let result = run_test_scan(definition, options);

        assert!(
            result
                .snapshot
                .entries
                .iter()
                .any(|entry| crate::folder_tree::path_eq(&entry.path, &video))
        );
        assert!(
            result
                .snapshot
                .entries
                .iter()
                .any(|entry| crate::folder_tree::path_eq(&entry.path, &image))
        );
        assert!(result.snapshot.video_thumb_overrides.is_empty());
    }

    #[test]
    fn global_file_type_policy_precedes_smart_rule_and_same_name() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("movie.mp4"), b"video").unwrap();
        std::fs::write(temp.path().join("movie.jpg"), b"image").unwrap();
        let mut filter = crate::settings::SmartFolderFilter::default();
        filter.kinds.insert(crate::settings::FacetItemKind::Image);
        let mut definition = crate::settings::SmartFolderDefinition::new("images");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            temp.path().to_path_buf(),
            true,
            false,
            filter,
        ));
        let mut options = unfiltered_scan_options();
        options.skip_image_if_video_exists = true;
        options
            .file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Video);
        let result = run_test_scan(definition, options.clone());
        assert_eq!(result.snapshot.entries.len(), 1);
        assert_eq!(result.snapshot.entries[0].kind, SmartFolderEntryKind::Image);
        assert_eq!(
            result.snapshot.file_type_visibility,
            options.file_type_visibility
        );
    }

    #[test]
    fn smart_policy_excludes_image_row_but_preserves_video_sidecar() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("movie.mp4"), b"video").unwrap();
        std::fs::write(temp.path().join("movie.jpg"), b"image").unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("videos");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            temp.path().to_path_buf(),
            true,
            false,
            Default::default(),
        ));
        let mut options = unfiltered_scan_options();
        options.skip_image_if_video_exists = true;
        options.video_thumb_use_sidecar_image = true;
        options
            .file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Image);
        let result = run_test_scan(definition, options);
        assert_eq!(result.snapshot.entries.len(), 1);
        assert_eq!(result.snapshot.entries[0].kind, SmartFolderEntryKind::Video);
        assert_eq!(
            result
                .snapshot
                .video_thumb_overrides
                .get(&crate::path_key::normalize_keep_drive(
                    &temp.path().join("movie.mp4")
                )),
            Some(&temp.path().join("movie.jpg"))
        );
    }

    #[test]
    fn scan_applies_same_name_normalization_before_saved_kind_filter() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("movie.mp4"), b"video").unwrap();
        std::fs::write(root.join("movie.jpg"), b"image").unwrap();

        let mut filter = crate::settings::SmartFolderFilter::default();
        filter.kinds.insert(crate::settings::FacetItemKind::Image);
        let mut definition = crate::settings::SmartFolderDefinition::new("images");
        definition
            .rules
            .push(rule(uuid::Uuid::new_v4(), root, true, false, filter));
        let mut options = unfiltered_scan_options();
        options.skip_image_if_video_exists = true;
        let result = run_test_scan(definition, options);

        assert!(result.snapshot.entries.is_empty());
        assert!(result.snapshot.video_thumb_overrides.is_empty());
    }

    #[test]
    fn scan_keeps_video_and_same_name_image_when_duplicate_setting_is_disabled() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("movie.mp4"), b"video").unwrap();
        std::fs::write(root.join("movie.jpg"), b"image").unwrap();

        let mut definition = crate::settings::SmartFolderDefinition::new("media");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root,
            true,
            false,
            Default::default(),
        ));
        let result = run_test_scan(definition, unfiltered_scan_options());

        assert_eq!(result.snapshot.entries.len(), 2);
        assert!(result.snapshot.video_thumb_overrides.is_empty());
    }

    #[test]
    fn same_name_folder_book_recursive_smart_scan_keeps_descendant_images() {
        use crate::same_name_folder_book::SameNameFolderBookPolicy as Policy;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let child = root.join("book");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(child.join("page.jpg"), b"image").unwrap();
        std::fs::write(root.join("book.zip"), b"zip").unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("recursive");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root,
            true,
            true,
            Default::default(),
        ));
        for policy in [Policy::PreferBook, Policy::PreferFolder, Policy::ShowBoth] {
            let mut options = unfiltered_scan_options();
            options.same_name_folder_book = policy;
            let result = run_test_scan(definition.clone(), options);
            assert!(
                result
                    .snapshot
                    .entries
                    .iter()
                    .any(|entry| entry.path == child.join("page.jpg"))
            );
            assert_eq!(
                result
                    .snapshot
                    .entries
                    .iter()
                    .any(|entry| entry.path.file_name().is_some_and(|n| n == "book.zip")),
                policy != Policy::PreferFolder
            );
            assert_eq!(
                result
                    .snapshot
                    .entries
                    .iter()
                    .any(|entry| entry.path == child),
                policy != Policy::PreferBook
            );
        }
    }

    #[test]
    fn scan_applies_container_and_image_duplicate_settings_per_directory() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir_all(root.join("book.v1")).unwrap();
        std::fs::write(root.join("book.v1.zip"), b"zip").unwrap();
        std::fs::write(root.join("book.v1.pdf"), b"pdf").unwrap();
        std::fs::write(root.join("book.v1.7z"), b"archive").unwrap();
        std::fs::write(root.join("native.zip"), b"zip").unwrap();
        std::fs::write(root.join("native.rar"), b"archive").unwrap();
        std::fs::write(root.join("sibling.EPUB"), b"epub").unwrap();
        std::fs::write(root.join("SIBLING.pdf"), b"pdf").unwrap();
        std::fs::write(root.join("cover.jpg"), b"jpg").unwrap();
        std::fs::write(root.join("cover.png"), b"png").unwrap();

        let mut definition = crate::settings::SmartFolderDefinition::new("books");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root,
            true,
            false,
            Default::default(),
        ));
        let mut options = unfiltered_scan_options();
        options.same_name_folder_book =
            crate::same_name_folder_book::SameNameFolderBookPolicy::PreferFolder;
        options.skip_archive_if_zip_exists = true;
        options.skip_epub_if_pdf_exists = true;
        options.skip_duplicate_images = true;
        options.image_ext_priority = vec!["jpg".into(), "png".into()];
        let mut unfiltered_options = options.clone();
        unfiltered_options.skip_epub_if_pdf_exists = false;
        let unfiltered = run_test_scan(definition.clone(), unfiltered_options);
        let mut ignored_options = options.clone();
        ignored_options.include_epub = false;
        ignored_options.skip_epub_if_pdf_exists = false;
        let ignored = run_test_scan(definition.clone(), ignored_options);
        assert!(
            ignored
                .snapshot
                .entries
                .iter()
                .all(|entry| !entry.path.ends_with("sibling.EPUB"))
        );
        assert!(unfiltered.snapshot.entries.iter().any(|entry| {
            entry
                .path
                .file_name()
                .is_some_and(|name| name == "sibling.EPUB")
        }));
        let result = run_test_scan(definition, options);
        let names = result
            .snapshot
            .entries
            .iter()
            .filter_map(|entry| entry.path.file_name()?.to_str())
            .collect::<HashSet<_>>();

        assert!(names.contains("book.v1"));
        assert!(!names.contains("book.v1.zip"));
        assert!(!names.contains("book.v1.pdf"));
        assert!(!names.contains("book.v1.7z"));
        assert!(names.contains("native.zip"));
        assert!(!names.contains("native.rar"));
        assert!(names.contains("SIBLING.pdf"));
        assert!(!names.contains("sibling.EPUB"));
        assert!(names.contains("cover.jpg"));
        assert!(!names.contains("cover.png"));
    }

    #[test]
    fn non_recursive_rule_keeps_direct_items_but_does_not_scan_children() {
        let temp = tempfile::TempDir::new().unwrap();
        let root = temp.path().join("root");
        let child = root.join("child");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(root.join("direct.mp4"), b"video").unwrap();
        std::fs::write(child.join("nested.mp4"), b"video").unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("videos");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root,
            true,
            false,
            Default::default(),
        ));
        let cancel = AtomicBool::new(false);
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let (tx, _rx) = mpsc::channel();
        let result =
            scan_smart_folder(definition, unfiltered_scan_options(), &cancel, &io_sem, &tx)
                .unwrap();
        let names: HashSet<_> = result
            .snapshot
            .entries
            .iter()
            .filter_map(|entry| entry.path.file_name()?.to_str())
            .collect();
        assert!(names.contains("child"));
        assert!(names.contains("direct.mp4"));
        assert!(!names.contains("nested.mp4"));
    }

    #[test]
    fn scan_keeps_readable_sources_when_another_source_is_missing() {
        let temp = tempfile::TempDir::new().unwrap();
        let readable = temp.path().join("readable");
        std::fs::create_dir_all(&readable).unwrap();
        std::fs::write(readable.join("book.zip"), b"zip").unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("books");
        definition.rules = vec![
            rule(
                uuid::Uuid::new_v4(),
                temp.path().join("missing"),
                true,
                true,
                Default::default(),
            ),
            rule(
                uuid::Uuid::new_v4(),
                readable,
                true,
                true,
                Default::default(),
            ),
        ];
        let cancel = AtomicBool::new(false);
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let (tx, _rx) = mpsc::channel();
        let result =
            scan_smart_folder(definition, unfiltered_scan_options(), &cancel, &io_sem, &tx)
                .unwrap();
        assert_eq!(result.snapshot.diag.source_failures, 1);
        assert_eq!(result.snapshot.diag.source_failure_details.len(), 1);
        assert!(
            result.snapshot.diag.source_failure_details[0]
                .0
                .ends_with("missing")
        );
        assert!(!result.snapshot.diag.source_failure_details[0].1.is_empty());
        assert_eq!(result.snapshot.entries.len(), 1);
    }

    #[test]
    fn scan_deduplicates_overlapping_sources_and_keeps_specific_membership() {
        let temp = tempfile::TempDir::new().unwrap();
        let child = temp.path().join("child");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(child.join("001.jpg"), b"image").unwrap();
        let parent_id = uuid::Uuid::new_v4();
        let child_id = uuid::Uuid::new_v4();
        let mut definition = crate::settings::SmartFolderDefinition::new("books");
        definition.rules = vec![
            rule(
                parent_id,
                temp.path().to_path_buf(),
                true,
                true,
                Default::default(),
            ),
            rule(child_id, child.clone(), true, true, Default::default()),
        ];
        let cancel = AtomicBool::new(false);
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);
        let (tx, _rx) = mpsc::channel();
        let result =
            scan_smart_folder(definition, unfiltered_scan_options(), &cancel, &io_sem, &tx)
                .unwrap();
        let image = result
            .snapshot
            .entries
            .iter()
            .find(|entry| entry.path.ends_with("001.jpg"))
            .unwrap();
        assert_eq!(image.source_id, child_id);
        assert_eq!(image.matching_rule_indices, [1, 0]);
        assert_eq!(
            result
                .snapshot
                .entries
                .iter()
                .filter(|entry| entry.path.ends_with("001.jpg"))
                .count(),
            1
        );
    }

    #[test]
    fn metadata_filter_combines_rating_tag_and_untagged_conditions() {
        let key = "c:/books/sample.cbz".to_string();
        let ratings = HashMap::from([(key.clone(), 4)]);
        let tags = HashMap::from([(key.clone(), vec!["あとで読む".to_string()])]);
        let mut filter = crate::settings::SmartFolderFilter::default();
        filter.ratings = [false; 6];
        filter.ratings[4] = true;
        filter.tags.insert("あとで読む".into());
        let entry = smart_entry(r"C:\Books\sample.cbz", 0, "");
        let edits = SmartEditKeySets::default();
        let bookmarks = crate::bookmark_browser::BookmarkPresence::default();
        let converted = HashMap::new();
        assert!(metadata_filter_passes(
            &filter, &entry, &key, &ratings, &tags, &edits, &bookmarks, &converted,
        ));
        filter.tags.clear();
        filter.include_untagged = true;
        assert!(!metadata_filter_passes(
            &filter, &entry, &key, &ratings, &tags, &edits, &bookmarks, &converted,
        ));
    }

    #[test]
    fn large_result_count_applies_saved_rating_filter_before_confirmation() {
        let mut filter = crate::settings::SmartFolderFilter {
            ratings: [false; 6],
            ..Default::default()
        };
        filter.ratings[5] = true;
        let mut definition = crate::settings::SmartFolderDefinition::new("starred");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            PathBuf::from(r"C:\Books"),
            true,
            true,
            filter,
        ));
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(vec![
                smart_entry(r"C:\Books\a.zip", 0, ""),
                smart_entry(r"C:\Books\b.zip", 0, ""),
                smart_entry(r"C:\Books\c.zip", 0, ""),
            ]),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let (tx, _rx) = mpsc::channel();
        let counted = count_smart_folder_results(
            snapshot,
            false,
            7,
            0,
            false,
            HashSet::new(),
            HashSet::new(),
            false,
            false,
            false,
            None,
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap()
        .unwrap();

        assert_eq!(counted.snapshot.entries.len(), 3);
        assert_eq!(
            counted.result_count, 0,
            "confirmation must use the metadata-filtered result, not scan candidates"
        );
        assert_eq!(counted.metadata_revision, 7);
    }

    #[test]
    fn metadata_tag_filter_keeps_folder_rows_navigable() {
        let key = "c:/books/series".to_string();
        let mut filter = crate::settings::SmartFolderFilter::default();
        filter.tags.insert("あとで読む".into());
        let mut entry = smart_entry(r"C:\Books\series", 0, "");
        entry.kind = SmartFolderEntryKind::Folder;
        assert!(metadata_filter_passes(
            &filter,
            &entry,
            &key,
            &HashMap::new(),
            &HashMap::new(),
            &SmartEditKeySets::default(),
            &crate::bookmark_browser::BookmarkPresence::default(),
            &HashMap::new(),
        ));
    }

    #[test]
    fn metadata_edit_filter_checks_converted_archive_cache_pages() {
        use crate::settings::FacetEditFlag;

        let archive_path = PathBuf::from(r"C:\Books\sample.rar");
        let cache_path = PathBuf::from(r"C:\Cache\sample.zip");
        let key = crate::adjustment_db::normalize_path(&archive_path);
        let cache_key = crate::adjustment_db::normalize_path(&cache_path);
        let mut entry = smart_entry(r"C:\Books\sample.rar", 0, "");
        entry.kind = SmartFolderEntryKind::Archive;
        let mut filter = crate::settings::SmartFolderFilter::default();
        filter.edits.insert(FacetEditFlag::Adjustment);
        filter.edit_include_descendants = true;
        let mut edits = SmartEditKeySets::default();
        edits.adjustment.insert(format!("{cache_key}::page:0"));
        let converted = HashMap::from([(
            crate::path_key::normalize_keep_drive(&archive_path),
            ConvertedArchiveSourceState::CachedZip {
                logical_source: archive_path.clone(),
                path: cache_path,
            },
        )]);

        assert!(metadata_filter_passes(
            &filter,
            &entry,
            &key,
            &HashMap::new(),
            &HashMap::new(),
            &edits,
            &crate::bookmark_browser::BookmarkPresence::default(),
            &converted,
        ));
    }

    #[test]
    fn prepared_converted_rar_uses_cached_zip_before_direct_read() {
        let data = crate::data_dir::TestDataDirGuard::new();
        let source = data.path().join("direct.rar");
        let cached = data.path().join("converted.zip");
        std::fs::write(&source, crate::rar_loader::direct_read_test_fixture_bytes()).unwrap();
        std::fs::write(&cached, b"converted cache").unwrap();
        let meta = std::fs::metadata(&source).unwrap();
        let mtime = crate::ui_helpers::mtime_secs(&meta);
        let size = meta.len() as i64;
        let cancel = AtomicBool::new(false);
        let direct = prepared_converted_archive_path(&source, mtime, size, None, &cancel).unwrap();
        assert!(
            matches!(direct.read_source(), ConvertedArchiveSourceState::Direct(path) if path == &source)
        );

        let db = crate::archive_cache::ArchiveCacheDb::open().unwrap();
        db.record(
            &source,
            mtime,
            size,
            crate::archive_converter::ArchiveFormat::Rar,
            &cached,
            15,
            2,
            false,
        )
        .unwrap();
        let prepared =
            prepared_converted_archive_path(&source, mtime, size, Some(&db), &cancel).unwrap();
        assert!(matches!(
            prepared.read_source(),
            ConvertedArchiveSourceState::CachedZip { logical_source, path }
                if logical_source == &source && path == &cached
        ));
        cancel.store(true, Ordering::Relaxed);
        assert!(
            prepared_converted_archive_path(&source, mtime, size, Some(&db), &cancel).is_none()
        );
    }

    #[test]
    fn smart_membership_merge_catches_each_source_map_up_from_its_own_revision() {
        let _data = crate::data_dir::TestDataDirGuard::new();
        let db = crate::archive_cache::ArchiveCacheDb::open().unwrap();
        let first = PathBuf::from(r"C:\Books\first.rar");
        let second = PathBuf::from(r"C:\Books\second.7z");
        let first_key = crate::path_key::normalize_keep_drive(&first);
        let second_key = crate::path_key::normalize_keep_drive(&second);
        let cached = PathBuf::from(r"C:\Cache\first.zip");
        let mut displayed = ConvertedArchiveSources::new(db.revision());
        displayed.insert(
            first_key.clone(),
            ConvertedArchiveSourceState::Direct(first.clone()),
        );
        db.record(
            &first,
            1,
            2,
            crate::archive_converter::ArchiveFormat::Rar,
            &cached,
            3,
            1,
            false,
        )
        .unwrap();
        let resolved = ConvertedArchiveSourceState::CachedZip {
            logical_source: first.clone(),
            path: cached.clone(),
        };
        let mut prepared = ConvertedArchiveSources::new(db.revision());
        prepared.insert(first_key.clone(), resolved.clone());
        prepared.insert(
            second_key.clone(),
            ConvertedArchiveSourceState::Unavailable {
                logical_source: Some(second.clone()),
            },
        );
        db.record(
            &second,
            4,
            5,
            crate::archive_converter::ArchiveFormat::SevenZ,
            &cached,
            3,
            1,
            false,
        )
        .unwrap();

        assert!(displayed.merge_caught_up(prepared, Some(&db)));
        assert_eq!(displayed.synced_revision(), db.revision());
        assert_eq!(displayed.get(&first_key), Some(&resolved));
        assert_eq!(
            displayed.get(&second_key),
            Some(&ConvertedArchiveSourceState::Pending)
        );
        assert!(!displayed.catch_up(Some(&db)));
    }

    #[test]
    fn smart_full_prepare_video_seed_upgrades_identity_only_and_then_preserves_the_row() {
        use crate::cover_identity::CoverIdentity;
        use crate::folder_thumb_pins::{FileKind, FolderPinSource};
        let data = crate::data_dir::TestDataDirGuard::new();
        let root = data.path().join("sources");
        let folder = root.join("pinned");
        std::fs::create_dir_all(&folder).unwrap();
        let video = folder.join("clip.mp4");
        std::fs::write(&video, b"video metadata only").unwrap();
        let webp =
            crate::catalog::encode_thumb_webp(&image::DynamicImage::new_rgb8(8, 12), 32, 80.0)
                .unwrap()
                .0;
        let video_db = crate::video_pins::VideoPinDb::open().unwrap();
        video_db.set_pin(&video, 1.0, &webp).unwrap();
        let pins = Arc::new(
            crate::folder_thumb_pins::FolderThumbPinDb::open_at(&data.path().join("pins.db"))
                .unwrap(),
        );
        let source = FolderPinSource::File {
            rel: "clip.mp4".into(),
            kind: FileKind::Video,
        };
        pins.set(&folder, &source).unwrap();
        let mut definition = crate::settings::SmartFolderDefinition::new("video seed");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            root.clone(),
            true,
            true,
            Default::default(),
        ));
        let mut entry = smart_entry(folder.to_str().unwrap(), 0, "");
        entry.source_root = root;
        entry.source_id = definition.rules[0].id;
        entry.kind = SmartFolderEntryKind::Folder;
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(vec![entry]),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let cache = data.path().join("catalogs");
        let resources = SmartFolderPrepareResources {
            catalog_work: crate::catalog::CatalogWork::capture(&cache),
            prepare_catalog: true,
            load_video_pins: true,
            folder_thumb_sort: crate::settings::SortOrder::Numeric,
            folder_thumb_depth: 3,
            folder_pin_db: Some(pins),
            ..Default::default()
        };
        let resolved = crate::folder_thumb_pins::resolve_pin_target(&folder, &source).unwrap();
        let base = crate::thumb_loader::folder_thumb_cache_key_for_path(
            &folder,
            true,
            resources.folder_thumb_sort,
            resources.folder_thumb_depth,
            crate::catalog::FolderThumbProvenance::Seeded,
        )
        .unwrap();
        let key =
            resolved.pinned_cache_key(&base, crate::folder_thumb_pins::PinKeyMode::Exact, None);
        let catalog = crate::catalog::CatalogDb::open(
            &cache,
            &smart_folder_synthetic_path(snapshot.definition.id),
        )
        .unwrap();
        catalog
            .save_seeded_folder_bytes(
                &key,
                resolved.mtime,
                resolved.file_size,
                None,
                &webp,
                &CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let before = catalog.revision_state();
        let cancel = AtomicBool::new(false);
        let (tx, _rx) = mpsc::channel();
        let prepare = || {
            prepare_smart_folder(
                snapshot.clone(),
                crate::rating_sort::ListingOrderRequest::Standard(
                    crate::settings::SortOrder::FileName,
                ),
                0,
                Default::default(),
                false,
                false,
                HashSet::new(),
                HashSet::new(),
                false,
                false,
                false,
                None,
                None,
                resources.clone(),
                &cancel,
                &tx,
            )
            .unwrap()
            .unwrap()
        };
        let prepared = prepare();
        let aggregate = prepared.metadata.aggregate.as_ref().unwrap();
        let prepared_catalog = aggregate.catalog.as_ref().unwrap();
        let expected = CoverIdentity::Page(crate::adjustment_db::normalize_path(&video));
        assert_eq!(prepared_catalog.entries[&key].cover, expected);
        let row = prepared_catalog.db.load_one(&key).unwrap().unwrap();
        assert_eq!(row.cover, expected);
        assert_eq!(row.jpeg_data, webp);
        assert_eq!(
            (row.mtime, row.file_size),
            (resolved.mtime, resolved.file_size)
        );
        let upgraded = catalog.revision_state();
        assert_ne!(before, upgraded);
        drop(prepared);
        let prepared = prepare();
        assert_eq!(
            prepared
                .metadata
                .aggregate
                .as_ref()
                .unwrap()
                .catalog
                .as_ref()
                .unwrap()
                .entries[&key]
                .cover,
            expected
        );
        assert_eq!(catalog.revision_state(), upgraded);
    }

    #[test]
    fn flat_prepare_honors_custom_category_rows() {
        use crate::settings::{GridDisplayOrder, GridItemDisplayKind};
        let mut definition = crate::settings::SmartFolderDefinition::new("mixed");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            PathBuf::from(r"C:\Mixed"),
            true,
            true,
            Default::default(),
        ));
        let mut entries = vec![
            smart_entry(r"C:\Mixed\archive.zip", 0, ""),
            smart_entry(r"C:\Mixed\folder", 0, ""),
            smart_entry(r"C:\Mixed\image.jpg", 0, ""),
            smart_entry(r"C:\Mixed\video.mp4", 0, ""),
        ];
        entries[1].kind = SmartFolderEntryKind::Folder;
        entries[2].kind = SmartFolderEntryKind::Image;
        entries[3].kind = SmartFolderEntryKind::Video;
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(entries),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let display_order = GridDisplayOrder::from_rows([
            vec![GridItemDisplayKind::VideoAudio],
            vec![GridItemDisplayKind::Image],
            vec![GridItemDisplayKind::Archive],
            vec![GridItemDisplayKind::Folder],
        ]);
        let cancel = AtomicBool::new(false);
        let (tx, _rx) = mpsc::channel();
        let prepared = prepare_smart_folder(
            snapshot,
            crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::FileName),
            0,
            display_order,
            false,
            false,
            HashSet::new(),
            HashSet::new(),
            false,
            false,
            false,
            None,
            None,
            SmartFolderPrepareResources::default(),
            &cancel,
            &tx,
        )
        .unwrap()
        .unwrap();
        let names: Vec<_> = prepared
            .items
            .iter()
            .filter_map(|item| {
                item.drag_source_path()?
                    .file_name()?
                    .to_str()
                    .map(str::to_owned)
            })
            .collect();
        assert_eq!(
            names,
            ["video.mp4", "image.jpg", "archive.zip", "folder"].map(str::to_owned)
        );
    }

    #[test]
    fn folder_grouped_prepare_uses_active_sort_after_source_and_relative_folder() {
        let mut definition = crate::settings::SmartFolderDefinition::new("books");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            PathBuf::from(r"C:\Books"),
            true,
            true,
            Default::default(),
        ));
        definition.grouping = crate::settings::SubfolderExpansionOrder::FolderGrouped;
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(vec![
                smart_entry(r"D:\SourceB\A\a.zip", 1, "A"),
                smart_entry(r"C:\SourceA\B\z.zip", 0, "B"),
                smart_entry(r"C:\SourceA\A\m.zip", 0, "A"),
            ]),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let cancel = AtomicBool::new(false);
        let (tx, _rx) = mpsc::channel();
        let prepared = prepare_smart_folder(
            snapshot,
            crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::FileName),
            0,
            crate::settings::GridDisplayOrder::default(),
            false,
            false,
            HashSet::new(),
            HashSet::new(),
            false,
            false,
            false,
            None,
            None,
            SmartFolderPrepareResources::default(),
            &cancel,
            &tx,
        )
        .unwrap()
        .unwrap();
        let names: Vec<_> = prepared
            .items
            .iter()
            .filter_map(|item| match item {
                GridItem::Folder(path) | GridItem::ZipFile(path) | GridItem::PdfFile(path) => {
                    path.file_name()?.to_str()
                }
                GridItem::ConvertibleArchive { path, .. } => path.file_name()?.to_str(),
                _ => None,
            })
            .collect();
        assert_eq!(names, ["m.zip", "z.zip", "a.zip"]);
    }

    #[test]
    fn smart_size_sort_keeps_real_zero_known_and_unknown_last_for_local_and_remote_comparator() {
        let mut entries = vec![
            smart_entry(r"C:\Smart\unknown.jpg", 0, ""),
            smart_entry(r"C:\Smart\ten.jpg", 0, ""),
            smart_entry(r"C:\Smart\zero.jpg", 0, ""),
        ];
        for entry in &mut entries {
            entry.kind = SmartFolderEntryKind::Image;
        }
        entries[0].file_size = None;
        entries[1].file_size = Some(10);
        entries[2].file_size = Some(0);
        let included = [0, 1, 2];
        let names = |sort| {
            let keys = build_smart_entry_sort_keys(
                &entries,
                &included,
                sort,
                &crate::settings::GridDisplayOrder::default(),
            );
            let mut positions = [0, 1, 2];
            positions.sort_by(|&a, &b| {
                compare_smart_entries_within_group(
                    sort,
                    &entries[included[a]],
                    &keys[a],
                    &entries[included[b]],
                    &keys[b],
                )
            });
            positions.map(|position| {
                entries[included[position]]
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
        };
        assert_eq!(
            names(crate::settings::SortOrder::SizeAsc),
            ["zero.jpg", "ten.jpg", "unknown.jpg"]
        );
        assert_eq!(
            names(crate::settings::SortOrder::SizeDesc),
            ["ten.jpg", "zero.jpg", "unknown.jpg"]
        );
    }

    #[test]
    fn smart_sort_applies_name_and_numeric_desc_with_the_shared_comparator() {
        let mut entries = vec![
            smart_entry(r"C:\Smart\page2.jpg", 0, ""),
            smart_entry(r"C:\Smart\page10.jpg", 1, ""),
        ];
        for entry in &mut entries {
            entry.kind = SmartFolderEntryKind::Image;
        }
        let included = [0, 1];
        let names = |sort| {
            let keys = build_smart_entry_sort_keys(
                &entries,
                &included,
                sort,
                &crate::settings::GridDisplayOrder::default(),
            );
            let mut positions = [0, 1];
            positions.sort_by(|&a, &b| {
                compare_smart_entries_within_group(
                    sort,
                    &entries[included[a]],
                    &keys[a],
                    &entries[included[b]],
                    &keys[b],
                )
            });
            positions.map(|position| {
                entries[included[position]]
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
        };
        assert_eq!(
            names(crate::settings::SortOrder::FileNameDesc),
            ["page10.jpg", "page2.jpg"]
        );
        assert_eq!(
            names(crate::settings::SortOrder::NumericDesc),
            ["page10.jpg", "page2.jpg"]
        );
    }

    /// Manual release-gate benchmark. Run each size in a fresh test process so the external
    /// harness can sample WorkingSet independently:
    /// `MIV_SMART_FOLDER_BENCH_ITEMS=100000 cargo test --bin mimageviewer-core
    /// smart_folder_prepare_scale_benchmark -- --ignored --nocapture`
    #[test]
    #[ignore = "manual 100k/500k/2m smart-folder prepare measurement"]
    fn smart_folder_prepare_scale_benchmark() {
        let count = std::env::var("MIV_SMART_FOLDER_BENCH_ITEMS")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(100_000);
        let mut definition = crate::settings::SmartFolderDefinition::new("scale-benchmark");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            PathBuf::from(r"C:\SmartFolderBench"),
            true,
            true,
            Default::default(),
        ));
        let entries = (0..count)
            .map(|index| {
                let mut entry =
                    smart_entry(&format!(r"C:\SmartFolderBench\item-{index:07}.jpg"), 0, "");
                entry.kind = SmartFolderEntryKind::Image;
                entry
            })
            .collect();
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(entries),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let cancel = AtomicBool::new(false);
        let (tx, _rx) = mpsc::channel();
        let started = Instant::now();
        let prepared = prepare_smart_folder(
            snapshot,
            crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::FileName),
            0,
            crate::settings::GridDisplayOrder::default(),
            false,
            false,
            HashSet::new(),
            HashSet::new(),
            false,
            false,
            false,
            None,
            None,
            SmartFolderPrepareResources::default(),
            &cancel,
            &tx,
        )
        .unwrap()
        .unwrap();
        assert_eq!(prepared.items.len(), count);
        let initial_elapsed = started.elapsed();
        let resort_snapshot = prepared.snapshot.clone();
        let resort_metadata = Arc::clone(&prepared.resort_metadata);
        drop(prepared);
        let resort_started = Instant::now();
        let resort = prepare_smart_folder(
            resort_snapshot,
            crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::DateDesc),
            0,
            crate::settings::GridDisplayOrder::default(),
            false,
            false,
            HashSet::new(),
            HashSet::new(),
            true,
            true,
            true,
            None,
            Some(resort_metadata),
            SmartFolderPrepareResources::default(),
            &cancel,
            &tx,
        )
        .unwrap()
        .unwrap();
        assert_eq!(resort.items.len(), count);
        eprintln!(
            "smart_folder_prepare_scale items={count} initial_ms={:.1} sort_only_ms={:.1}",
            initial_elapsed.as_secs_f64() * 1000.0,
            resort_started.elapsed().as_secs_f64() * 1000.0
        );
    }

    #[test]
    fn sort_only_prepare_reuses_path_metadata_without_db_phases() {
        let definition_id = uuid::Uuid::new_v4();
        let mut definition = crate::settings::SmartFolderDefinition::new("再ソート");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            PathBuf::from(r"C:\Books"),
            true,
            true,
            crate::settings::SmartFolderFilter::default(),
        ));
        definition.id = definition_id;
        let a = PathBuf::from(r"C:\Books\a.zip");
        let b = PathBuf::from(r"C:\Books\b.zip");
        let a_key = crate::adjustment_db::normalize_path(&a);
        let b_key = crate::adjustment_db::normalize_path(&b);
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(vec![
                SmartFolderEntry {
                    path: b.clone(),
                    ..smart_entry(r"C:\Books\b.zip", 0, "")
                },
                SmartFolderEntry {
                    path: a.clone(),
                    ..smart_entry(r"C:\Books\a.zip", 0, "")
                },
            ]),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let reused = ReusedSmartFolderMetadata {
            normalized_keys: Arc::new(vec![b_key.clone(), a_key.clone()]),
            included_entry_indices: Arc::new(vec![0, 1]),
            ratings_by_path: HashMap::from([(a_key.clone(), 4)]),
            tags_by_path: HashMap::from([(b_key.clone(), vec!["本".into()])]),
            local_adjust_paths: HashSet::from([b_key.clone()]),
            converted_archive_cache_paths: {
                let mut sources = ConvertedArchiveSources::new(19);
                sources.insert(
                    "c:/books/hidden.rar".into(),
                    ConvertedArchiveSourceState::Pending,
                );
                sources
            },
            ..ReusedSmartFolderMetadata::default()
        };
        let reused = Arc::new(reused);
        let reused_identity = Arc::clone(&reused);
        let (tx, rx) = mpsc::channel();
        let prepared = prepare_smart_folder(
            snapshot,
            crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::FileName),
            0,
            crate::settings::GridDisplayOrder::default(),
            false,
            false,
            HashSet::new(),
            HashSet::new(),
            true,
            true,
            true,
            None,
            Some(reused),
            SmartFolderPrepareResources::default(),
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap()
        .unwrap();
        assert!(Arc::ptr_eq(&prepared.resort_metadata, &reused_identity));
        let filtered_sources = &prepared
            .metadata
            .aggregate
            .as_ref()
            .unwrap()
            .converted_archive_cache_paths;
        assert!(filtered_sources.is_empty());
        assert_eq!(filtered_sources.synced_revision(), 19);
        assert_eq!(reused_identity.converted_archive_cache_paths.len(), 1);
        assert_eq!(
            reused_identity
                .converted_archive_cache_paths
                .synced_revision(),
            19
        );

        assert!(matches!(
            prepared.items.as_slice(),
            [GridItem::ZipFile(first), GridItem::ZipFile(second)] if first == &a && second == &b
        ));
        assert_eq!(prepared.metadata.rating_cache, HashMap::from([(0, 4)]));
        assert_eq!(
            prepared.metadata.tags_cache,
            HashMap::from([(b_key, vec!["本".into()])])
        );
        assert_eq!(prepared.metadata.local_adjust_pages, HashSet::from([1]));
        let phases = rx
            .try_iter()
            .filter_map(|event| match event {
                SmartFolderPrepareEvent::Progress(progress) => Some(progress.phase),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(!phases.contains(&SmartFolderPhase::Ratings));
        assert!(!phases.contains(&SmartFolderPhase::Tags));
        assert!(!phases.contains(&SmartFolderPhase::Adjustments));
    }

    #[test]
    fn deleted_paths_are_removed_from_cached_smart_folder_snapshot() {
        let definition = crate::settings::SmartFolderDefinition::new("books");
        let mut snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(vec![
                smart_entry(r"C:\Books\keep.zip", 0, ""),
                smart_entry(r"C:\Books\deleted.zip", 0, ""),
            ]),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag {
                containers_found: 2,
                ..Default::default()
            },
        };
        let removed = [crate::path_key::normalize_keep_drive(Path::new(
            r"C:\Books\deleted.zip",
        ))]
        .into_iter()
        .collect();

        assert!(remove_paths_from_smart_folder_snapshot(
            &mut snapshot,
            &removed
        ));
        assert_eq!(snapshot.entries.len(), 1);
        assert_eq!(snapshot.diag.containers_found, 1);
        assert!(snapshot.entries[0].path.ends_with("keep.zip"));
    }

    #[test]
    fn removed_folder_tombstone_excludes_descendants() {
        let definition = crate::settings::SmartFolderDefinition::new("books");
        let mut snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(vec![
                smart_entry(r"C:\Books\keep.zip", 0, ""),
                smart_entry(r"C:\Books\renamed\child.zip", 0, "renamed"),
            ]),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let removed = [crate::path_key::normalize_keep_drive(Path::new(
            r"C:\Books\renamed",
        ))]
        .into_iter()
        .collect();
        assert!(remove_paths_from_smart_folder_snapshot(
            &mut snapshot,
            &removed
        ));
        assert_eq!(snapshot.entries.len(), 1);
        assert!(snapshot.entries[0].path.ends_with("keep.zip"));
    }

    #[test]
    fn authoritative_rescan_ignores_old_tombstones_but_keeps_concurrent_deletes() {
        let old = crate::path_key::normalize_keep_drive(Path::new(r"C:\Books\recreated.zip"));
        let late = crate::path_key::normalize_keep_drive(Path::new(r"C:\Books\deleted-late.zip"));
        let at_scan_start = HashSet::from([old.clone()]);
        let current = HashSet::from([old, late.clone()]);

        assert_eq!(
            smart_folder_tombstones_after_scan_start(&current, &at_scan_start),
            HashSet::from([late])
        );
    }

    #[test]
    fn prepare_applies_drive_preserving_concurrent_tombstone() {
        let mut definition = crate::settings::SmartFolderDefinition::new("books");
        definition.rules.push(rule(
            uuid::Uuid::new_v4(),
            PathBuf::from(r"C:\Books"),
            true,
            true,
            Default::default(),
        ));
        let deleted = PathBuf::from(r"C:\Books\deleted.zip");
        let snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(vec![smart_entry(deleted.to_string_lossy().as_ref(), 0, "")]),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let removed = HashSet::from([crate::path_key::normalize_keep_drive(&deleted)]);
        let cancel = AtomicBool::new(false);
        let (tx, _rx) = mpsc::channel();

        let prepared = prepare_smart_folder(
            snapshot,
            crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::FileName),
            0,
            crate::settings::GridDisplayOrder::default(),
            false,
            true,
            HashSet::new(),
            removed,
            false,
            false,
            false,
            None,
            None,
            SmartFolderPrepareResources::default(),
            &cancel,
            &tx,
        )
        .unwrap()
        .unwrap();

        assert!(prepared.items.is_empty());
    }

    #[test]
    fn smart_folder_tombstones_compact_and_clear_for_unique_snapshot() {
        let definition = crate::settings::SmartFolderDefinition::new("books");
        let mut snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(vec![
                smart_entry(r"C:\Books\keep.zip", 0, ""),
                smart_entry(r"C:\Books\deleted.zip", 0, ""),
            ]),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag {
                containers_found: 2,
                ..Default::default()
            },
        };
        let mut tombstones = [crate::path_key::normalize_keep_drive(Path::new(
            r"C:\Books\deleted.zip",
        ))]
        .into_iter()
        .collect();

        assert!(compact_smart_folder_tombstones_if_unique(
            &mut snapshot,
            &mut tombstones,
        ));
        assert!(tombstones.is_empty());
        assert_eq!(snapshot.entries.len(), 1);
        assert!(snapshot.entries[0].path.ends_with("keep.zip"));
    }

    #[test]
    fn smart_folder_tombstones_wait_for_shared_snapshot_then_compact() {
        let definition = crate::settings::SmartFolderDefinition::new("books");
        let mut snapshot = SmartFolderSnapshot {
            file_type_visibility: Default::default(),
            definition,
            entries: Arc::new(vec![
                smart_entry(r"C:\Books\keep.zip", 0, ""),
                smart_entry(r"C:\Books\deleted.zip", 0, ""),
            ]),
            video_thumb_overrides: HashMap::new(),
            diag: SmartFolderDiag::default(),
        };
        let shared_entries = Arc::clone(&snapshot.entries);
        let mut tombstones = [crate::path_key::normalize_keep_drive(Path::new(
            r"C:\Books\deleted.zip",
        ))]
        .into_iter()
        .collect();

        assert!(!compact_smart_folder_tombstones_if_unique(
            &mut snapshot,
            &mut tombstones,
        ));
        assert_eq!(snapshot.entries.len(), 2);
        assert_eq!(tombstones.len(), 1);

        drop(shared_entries);
        assert!(compact_smart_folder_tombstones_if_unique(
            &mut snapshot,
            &mut tombstones,
        ));
        assert!(tombstones.is_empty());
        assert_eq!(snapshot.entries.len(), 1);
    }

    #[test]
    fn display_name_and_grouping_do_not_change_scan_identity() {
        let mut left = crate::settings::SmartFolderDefinition::new("before");
        left.rules.push(rule(
            uuid::Uuid::new_v4(),
            PathBuf::from(r"C:\Books"),
            true,
            true,
            Default::default(),
        ));
        let mut right = left.clone();
        right.name = "after".into();
        right.grouping = crate::settings::SubfolderExpansionOrder::FolderGrouped;
        assert!(smart_folder_scan_rules_match(&left, &right));

        right.rules[0].include_descendants = false;
        assert!(!smart_folder_scan_rules_match(&left, &right));
    }

    #[test]
    fn synthetic_path_round_trips_definition_id() {
        let id = uuid::Uuid::new_v4();
        let path = smart_folder_synthetic_path(id);
        assert_eq!(smart_folder_id_from_synthetic_path(&path), Some(id));
        assert!(is_smart_folder_synthetic_path(&path));
    }

    #[cfg(windows)]
    #[test]
    fn drive_root_898_generated_synthetic_paths_accept_trailing_data_dir_separator() {
        // b5c324434 は verbatim data_dir の末尾区切りが残り、生成した合成パスを認識しない。
        // Pure generation/parsing only: no App, worker or Shell is created for these paths.
        let _guard = crate::data_dir::TestDataDirGuard::new();
        let id = uuid::Uuid::parse_str("01234567-89ab-cdef-0123-456789abcdef").unwrap();
        for data_dir in [r"\\?\C:\data\", r"\\?\C:\data", r"C:\data\", r"C:\data"] {
            crate::data_dir::set_test_override(Some(data_dir.into()));
            for path in [
                crate::app::drive_list_synthetic_path(),
                crate::app::search_results_synthetic_path(),
                crate::app::reading_history_synthetic_path(),
                crate::app::bookmark_view_synthetic_path(),
                crate::app::rating_view_synthetic_path(),
                crate::app::subfolder_expansion_synthetic_path(),
            ] {
                assert!(
                    crate::app::is_synthetic_view_path(&path),
                    "data_dir={data_dir}, path={path:?}"
                );
                assert_eq!(
                    crate::grid_item::structural_file_operation_path_refusal(&path),
                    Some(crate::grid_item::FileOperationRefusal::VirtualLocation)
                );
            }
            let path = smart_folder_synthetic_path(id);
            assert!(
                crate::app::is_synthetic_view_path(&path),
                "data_dir={data_dir}, path={path:?}"
            );
            assert!(is_smart_folder_synthetic_path(&path));
            assert_eq!(smart_folder_id_from_synthetic_path(&path), Some(id));
        }
    }

    #[cfg(windows)]
    #[test]
    fn drive_root_898_smart_folder_parser_and_predicate_normalize_both_sides() {
        // 911284580 は判定 true の別表記で ID を None にし、整合の検査が落ちる。
        let _guard = crate::data_dir::TestDataDirGuard::new();
        let id = uuid::Uuid::parse_str("01234567-89ab-cdef-0123-456789abcdef").unwrap();
        for (data, clean) in [(r"C:\x\..\data", r"C:\data"), (r".\data", "data")] {
            crate::data_dir::set_test_override(Some(data.into()));
            for base in [data, clean] {
                let path = Path::new(base)
                    .join("__smart_folder__")
                    .join(id.to_string());
                for path in [
                    path.clone(),
                    PathBuf::from(format!("{}\\", path.display())),
                    PathBuf::from(path.to_string_lossy().to_uppercase().replace('\\', "/")),
                ] {
                    assert_eq!(
                        smart_folder_id_from_synthetic_path(&path),
                        Some(id),
                        "{path:?}"
                    );
                    assert!(is_smart_folder_synthetic_path(&path));
                    assert!(super::super::is_synthetic_view_path(&path));
                }
            }
            for path in [
                Path::new(clean).join("__smart_folder__").join("invalid"),
                Path::new(clean).join("other").join(id.to_string()),
                Path::new(clean)
                    .join("__smart_folder__")
                    .join("child")
                    .join(id.to_string()),
            ] {
                assert_eq!(smart_folder_id_from_synthetic_path(&path), None);
                assert!(!is_smart_folder_synthetic_path(&path));
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn section1463_smart_pdf_preflight_and_reentry_foreground_once_for_each_main_state() {
        use crate::app::external_open::MainReturn;
        use crate::app::external_view_dialog::test_effects::Scope;
        for main_state in [MainReturn::Tray, MainReturn::Minimize, MainReturn::Keep] {
            for dedicated in [false, true] {
                let mut app = crate::app::tests::phase_c_support::setup_app();
                let path = app.tmp.path().join("smart-password.pdf");
                std::fs::write(&path, b"%PDF-1.4\n").unwrap();
                let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
                install_proof_grid_418(&mut app, GridItem::PdfFile(path.clone()));
                assert!(app.begin_smart_grid_container_navigation_classified(
                    0,
                    path.clone(),
                    false,
                    super::super::OpenPathKind::PdfFile(super::super::PdfFileOpenProof {
                        warm: None,
                        want_direction: true
                    }),
                    None,
                    super::super::StartupListIntent::ExplicitList,
                    None,
                    MainListRequestStage::Admission,
                ));
                if dedicated {
                    app.fullscreen_idx = Some(0);
                    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
                    app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
                        owner: app.projected_viewer_context_id(),
                        generation: app.fs_viewport_generation,
                        recreate_after_hide: false,
                    });
                }
                app.window_visible = main_state != MainReturn::Tray;
                let effects = Scope::new();
                let ctx = egui::Context::default();
                let mut raw = egui::RawInput::default();
                raw.viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .minimized = Some(main_state == MainReturn::Minimize);
                for attempt in 0..2 {
                    pool.take()
                        .fail(crate::pdf_loader::PdfReadError::PasswordRequired);
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while app.smart_pdf_password_dialog_path().is_none() {
                        assert!(
                            Instant::now() < deadline,
                            "Smart PDF did not enter password wait"
                        );
                        ctx.run_pass(raw.clone(), |ctx| app.poll_smart_folder(ctx))
                            .drop_without_applying_deltas();
                        std::thread::yield_now();
                    }
                    let events = effects.take();
                    assert_eq!(
                        events.len(),
                        usize::from(main_state != MainReturn::Keep),
                        "{main_state:?}/{dedicated}/{attempt}"
                    );
                    let destination = app
                        .main_context_dialog_viewport(super::super::MainContextDialog::Document)
                        .unwrap();
                    if let Some((state, viewport)) = events.first() {
                        assert_eq!((*state, *viewport), (main_state, destination));
                    }
                    assert!(
                        app.pdf_password_request.is_none(),
                        "Smart password has its own phase owner"
                    );
                    ctx.run_pass(raw.clone(), |ctx| app.poll_smart_folder(ctx))
                        .drop_without_applying_deltas();
                    assert!(effects.take().is_empty());
                    if attempt == 0 {
                        assert!(app.retry_pdf_password_dialog_request("wrong".into(), false));
                    }
                }
                if dedicated {
                    assert_eq!(app.fullscreen_idx, Some(0));
                }
            }
        }
    }
}
