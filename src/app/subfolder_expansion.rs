//! サブフォルダ展開ビュー (snapshot flat view) の App グルーと走査ワーカー。
//!
//! 現在フォルダ以下の画像/動画と ZIP/PDF 本体を、その時点のスナップショットとして
//! synthetic path に流し込む。設定で有効な場合は画像だけのフォルダも本として 1 項目に
//! 集約する。ZIP/PDF/変換アーカイブの内部展開や watcher 追従は扱わない。

use super::*;
use crate::app::listing_sort::without_lazy_metric_request;
use crate::ui_dialogs::steady_modal;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const MAX_SUBFOLDER_EXPANSION_DEPTH: u32 = crate::settings::SUBFOLDER_EXPANSION_MAX_DEPTH_DEFAULT;

pub(crate) fn relative_place_label(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    if relative.as_os_str().is_empty() {
        Some("(直下)".to_string())
    } else {
        Some(relative.display().to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubfolderExpansionDepthChoice {
    RootOnly,
    One,
    Two,
    Three,
    Four,
    Five,
    Ten,
    Unlimited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubfolderExpansionButtonAction {
    OpenDialog,
    ExitImmediately,
    Disabled,
}

impl SubfolderExpansionButtonAction {
    pub(crate) fn for_state(is_on: bool, is_busy: bool) -> Self {
        if is_busy {
            Self::Disabled
        } else if is_on {
            Self::ExitImmediately
        } else {
            Self::OpenDialog
        }
    }
}

impl SubfolderExpansionDepthChoice {
    // 浅い側は 1 刻みで並べる。5 階層あたりまでは「ちょうどこの深さ」を指定したい
    // ことがあるため (実機確認での要望)。それより深い側は刻みを粗くする。
    pub(crate) const ALL: [Self; 8] = [
        Self::RootOnly,
        Self::One,
        Self::Two,
        Self::Three,
        Self::Four,
        Self::Five,
        Self::Ten,
        Self::Unlimited,
    ];

    pub(crate) fn from_setting(value: u32) -> Self {
        match value {
            0 => Self::RootOnly,
            1 => Self::One,
            2 => Self::Two,
            3 => Self::Three,
            4 => Self::Four,
            5 => Self::Five,
            10 => Self::Ten,
            MAX_SUBFOLDER_EXPANSION_DEPTH => Self::Unlimited,
            _ => Self::Unlimited,
        }
    }

    pub(crate) fn setting_value(self) -> u32 {
        self.max_depth()
    }

    /// The walker pushes every selected root at depth 0 and skips only when
    /// depth is greater than max_depth. Thus 0 reads the roots themselves,
    /// while N includes exactly N directory levels below each root.
    /// “Unlimited” keeps the old effective safety limit of 40.
    pub(crate) fn max_depth(self) -> u32 {
        match self {
            Self::RootOnly => 0,
            Self::One => 1,
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
            Self::Five => 5,
            Self::Ten => 10,
            Self::Unlimited => MAX_SUBFOLDER_EXPANSION_DEPTH,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::RootOnly => "起点のみ",
            Self::One => "1 階層",
            Self::Two => "2 階層",
            Self::Three => "3 階層",
            Self::Four => "4 階層",
            Self::Five => "5 階層",
            Self::Ten => "10 階層",
            Self::Unlimited => "無制限",
        }
    }
}

pub(crate) const SUBFOLDER_EXPANSION_FILTER_KINDS: [crate::settings::FacetItemKind; 5] = [
    crate::settings::FacetItemKind::Folder,
    crate::settings::FacetItemKind::Image,
    crate::settings::FacetItemKind::Video,
    crate::settings::FacetItemKind::Zip,
    crate::settings::FacetItemKind::Pdf,
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SubfolderExpansionScanFilter {
    pub(crate) kinds: BTreeSet<crate::settings::FacetItemKind>,
    pub(crate) date_preset: Option<crate::settings::FacetDatePreset>,
    pub(crate) size_preset: Option<crate::settings::FacetSizePreset>,
}

impl SubfolderExpansionScanFilter {
    pub(crate) fn from_settings(settings: &crate::settings::Settings) -> Self {
        Self {
            kinds: settings.subfolder_expansion_filter_kinds.clone(),
            date_preset: settings.subfolder_expansion_filter_date_preset,
            size_preset: settings.subfolder_expansion_filter_size_preset,
        }
    }

    pub(crate) fn apply_to_settings(&self, settings: &mut crate::settings::Settings) {
        settings.subfolder_expansion_filter_kinds = self.kinds.clone();
        settings.subfolder_expansion_filter_date_preset = self.date_preset;
        settings.subfolder_expansion_filter_size_preset = self.size_preset;
    }

    pub(crate) fn active_summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        if !self.kinds.is_empty() {
            let labels = SUBFOLDER_EXPANSION_FILTER_KINDS
                .iter()
                .filter(|kind| self.kinds.contains(kind))
                .map(|kind| kind.label())
                .collect::<Vec<_>>()
                .join("、");
            parts.push(format!("種類: {labels}"));
        }
        if let Some(size) = self.size_preset.filter(|size| size.is_effective()) {
            parts.push(format!("サイズ: {}", size.label()));
        }
        if let Some(date) = self.date_preset {
            parts.push(format!("更新日: {}", date.label()));
        }
        (!parts.is_empty()).then(|| parts.join(" / "))
    }

    fn kind_matches(&self, kind: crate::settings::FacetItemKind) -> bool {
        self.kinds.is_empty() || self.kinds.contains(&kind)
    }

    fn file_matches(
        &self,
        kind: crate::settings::FacetItemKind,
        mtime: i64,
        file_size: i64,
        now: i64,
    ) -> bool {
        if !self.kind_matches(kind) {
            return false;
        }
        if let Some(size) = self.size_preset {
            let file_size = file_size.max(0) as u64;
            let (min, max) = size.range_bytes();
            if file_size < min || max.is_some_and(|max| file_size >= max) {
                return false;
            }
        }
        self.date_preset
            .is_none_or(|date| date.matches_mtime(mtime, now))
    }

    fn entry_matches(
        &self,
        kind: SubfolderExpansionEntryKind,
        mtime: i64,
        file_size: i64,
        now: i64,
    ) -> bool {
        let facet_kind = kind.facet_kind();
        if kind == SubfolderExpansionEntryKind::Folder {
            // 画像フォルダ本にはファイル同様のサイズや代表更新日時を定義しない。
            // 種類だけを適用し、サイズ・日付条件では除外しない。
            self.kind_matches(facet_kind)
        } else {
            self.file_matches(facet_kind, mtime, file_size, now)
        }
    }
}
pub(crate) const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const PREPARE_CONFIRM_ITEM_THRESHOLD: usize = 100_000;
/// `sort_unstable_by` の比較関数を途中で変えずにキャンセルへ応答するためのソート単位。
const SUBFOLDER_SORT_CHUNK_SIZE: usize = 16_384;
/// キー生成 / マージ中に cancel と進捗を確認する間隔。
const SUBFOLDER_SORT_PROGRESS_INTERVAL: usize = 16_384;

#[derive(Clone)]
pub(crate) struct SubfolderExpansionOptions {
    books_root: Option<PathBuf>,
    pub(crate) file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    skip_image_if_video_exists: bool,
    skip_duplicate_images: bool,
    same_name_folder_book: crate::same_name_folder_book::SameNameFolderBookPolicy,
    video_thumb_use_sidecar_image: bool,
    image_folder_books: bool,
    include_convertible_archives: bool,
    include_epub: bool,
    show_hidden_files: bool,
    image_ext_priority: Vec<String>,
    pub(crate) scan_filter: SubfolderExpansionScanFilter,
}

impl From<&crate::settings::Settings> for SubfolderExpansionOptions {
    fn from(settings: &crate::settings::Settings) -> Self {
        Self {
            books_root: settings.book_root.clone(),
            file_type_visibility: settings.file_type_visibility.clone(),
            skip_image_if_video_exists: settings.skip_image_if_video_exists,
            skip_duplicate_images: settings.skip_duplicate_images,
            same_name_folder_book: settings.same_name_folder_book,
            video_thumb_use_sidecar_image: settings.video_thumb_use_sidecar_image,
            image_folder_books: settings.auto_fullscreen_image_folders_enabled(),
            include_convertible_archives: !settings.archive_file_handling_ignores_convertible(),
            include_epub: !settings.epub_file_handling_ignores_epub(),
            show_hidden_files: settings.show_hidden_files,
            image_ext_priority: settings.image_ext_priority.clone(),
            scan_filter: SubfolderExpansionScanFilter::from_settings(settings),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SubfolderExpansionDiag {
    pub(crate) dirs_scanned: usize,
    pub(crate) items_found: usize,
    pub(crate) read_dir_errors: usize,
    pub(crate) entry_errors: usize,
    pub(crate) file_type_errors: usize,
    pub(crate) metadata_errors: usize,
    pub(crate) depth_limit_hits: usize,
    pub(crate) visited_skips: usize,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SubfolderExpansionProgress {
    pub(crate) dirs_scanned: usize,
    pub(crate) items_found: usize,
    pub(crate) current_dir: Option<PathBuf>,
}

impl SubfolderExpansionProgress {
    fn from_diag(diag: &SubfolderExpansionDiag, current_dir: Option<PathBuf>) -> Self {
        Self {
            dirs_scanned: diag.dirs_scanned,
            items_found: diag.items_found,
            current_dir,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SubfolderExpansionEntryKind {
    Folder,
    Zip,
    Pdf,
    Image,
    Video,
}

impl SubfolderExpansionEntryKind {
    fn facet_kind(self) -> crate::settings::FacetItemKind {
        match self {
            Self::Folder => crate::settings::FacetItemKind::Folder,
            Self::Zip => crate::settings::FacetItemKind::Zip,
            Self::Pdf => crate::settings::FacetItemKind::Pdf,
            Self::Image => crate::settings::FacetItemKind::Image,
            Self::Video => crate::settings::FacetItemKind::Video,
        }
    }

    fn to_grid_item(self, path: PathBuf) -> GridItem {
        match self {
            Self::Folder => GridItem::Folder(path),
            Self::Zip => GridItem::ZipFile(path),
            Self::Pdf => GridItem::PdfFile(path),
            Self::Image => GridItem::Image(path),
            Self::Video => GridItem::Video(path),
        }
    }

    fn display_kind(self) -> crate::settings::GridItemDisplayKind {
        match self {
            Self::Folder => crate::settings::GridItemDisplayKind::Folder,
            Self::Zip | Self::Pdf => crate::settings::GridItemDisplayKind::Archive,
            Self::Image => crate::settings::GridItemDisplayKind::Image,
            Self::Video => crate::settings::GridItemDisplayKind::VideoAudio,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SubfolderExpansionEntry {
    pub(crate) path: PathBuf,
    pub(crate) kind: SubfolderExpansionEntryKind,
    pub(crate) mtime: i64,
    pub(crate) file_size: i64,
}

#[derive(Debug)]
pub(crate) struct SubfolderExpansionResult {
    pub(crate) file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    pub(crate) root: PathBuf,
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) scan_filter: SubfolderExpansionScanFilter,
    pub(crate) entries: Vec<SubfolderExpansionEntry>,
    /// 動画パスの正規化キー -> 同名 sidecar 画像パス。
    ///
    /// 通常フォルダの動画 override は stem キーだが、サブ展開は複数フォルダが混在するため
    /// full-path キーにする。動画ワーカー側は full-path キーを優先して参照する。
    pub(crate) video_thumb_overrides: HashMap<String, PathBuf>,
    pub(crate) diag: SubfolderExpansionDiag,
}

#[derive(Clone, Debug)]
pub(crate) struct SubfolderExpansionSnapshot {
    pub(crate) file_type_visibility: crate::file_type_visibility::FileTypeVisibility,
    pub(crate) root: PathBuf,
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) scan_filter: SubfolderExpansionScanFilter,
    /// 再ソート準備 worker と UI が巨大な走査結果を複製せず共有する。
    pub(crate) entries: Arc<Vec<SubfolderExpansionEntry>>,
    pub(crate) video_thumb_overrides: HashMap<String, PathBuf>,
    pub(crate) diag: SubfolderExpansionDiag,
    /// Immutable rating keys captured with the currently installed order, for a later stack toggle.
    pub(crate) stack_rating_source: crate::filename_stack_ui::StackRatingSource,
    /// Effective order installed with these entries; later global settings changes do not
    /// reinterpret the existing snapshot when stacks are toggled on.
    pub(crate) stack_order_request: crate::rating_sort::ListingOrderRequest,
}

pub(crate) fn listing_sort_metas_for_entries(
    entries: &[SubfolderExpansionEntry],
    items: &[GridItem],
) -> Vec<crate::settings::ListingSortMetadata> {
    let by_path: HashMap<String, crate::settings::ListingSortMetadata> = entries
        .iter()
        .map(|entry| {
            (
                crate::adjustment_db::normalize_path(&entry.path),
                crate::settings::ListingSortMetadata::new(
                    entry.mtime,
                    (entry.kind != SubfolderExpansionEntryKind::Folder).then_some(entry.file_size),
                ),
            )
        })
        .collect();
    items
        .iter()
        .map(|item| {
            item.drag_source_path()
                .and_then(|path| by_path.get(&crate::adjustment_db::normalize_path(path)))
                .copied()
                .map(|metadata| crate::grid_item::listing_sort_metadata_for_item(item, metadata))
                .unwrap_or_else(|| crate::settings::ListingSortMetadata::new(0, None))
        })
        .collect()
}

#[derive(Clone, Debug)]
pub(crate) struct SubfolderExpansionRestoreState {
    pub(crate) root: Option<PathBuf>,
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) saved_folder: Option<PathBuf>,
    pub(crate) snapshot: Option<SubfolderExpansionSnapshot>,
    pub(crate) removed_paths: HashSet<String>,
}

pub(crate) enum SubfolderExpansionEvent {
    Progress(SubfolderExpansionProgress),
    Done(SubfolderExpansionResult),
    Cancelled,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum SubfolderInstallPurpose {
    New,
    Return,
    /// Only sort refreshes retain stack intent, with the lifetime of this adoption.
    SortRefreshStack {
        target: Option<crate::filename_stack_ui::StackSelectionTarget>,
        origin: crate::filename_stack_ui::StackGroupingOrigin,
    },
}

pub(crate) struct SubfolderExpansionAdoption {
    purpose: SubfolderInstallPurpose,
    navigation: MainListNavigation,
    removed_paths: HashSet<String>,
}

pub(crate) struct SubfolderExpansionPending {
    pub(crate) navigation: Option<SubfolderExpansionAdoption>,
    pub(crate) root: PathBuf,
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) rx: mpsc::Receiver<SubfolderExpansionEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubfolderExpansionPreparePhase {
    Sorting,
    Building,
    Ratings,
    Tags,
    Adjustments,
    VideoPins,
}

impl SubfolderExpansionPreparePhase {
    fn label(self) -> &'static str {
        match self {
            Self::Sorting => "並び順を計算中",
            Self::Building => "一覧を構築中",
            Self::Ratings => "レーティングを読み込み中",
            Self::Tags => "タグを読み込み中",
            Self::Adjustments => "補正レイヤーを確認中",
            Self::VideoPins => "動画サムネイルを確認中",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SubfolderExpansionPrepareProgress {
    pub(crate) phase: SubfolderExpansionPreparePhase,
    pub(crate) completed: usize,
    pub(crate) total: usize,
}

pub(crate) struct PreparedSubfolderMetadata {
    pub(crate) rating_cache: HashMap<usize, u8>,
    pub(crate) tags_cache: HashMap<String, Vec<String>>,
    pub(crate) local_adjust_pages: HashSet<usize>,
    pub(crate) page_edits: Option<(
        super::page_edit_snapshot::PageEditSnapshot,
        super::page_edit_snapshot::PageEditProjection,
    )>,
    pub(crate) video_pin_blobs: HashMap<PathBuf, Vec<u8>>,
    /// サブ展開は synthetic path のため、通常フォルダの同期 lookup を使わず prepare
    /// worker でコンテナ項目だけを一括照会する。スマートフォルダは aggregate 側に持つ。
    pub(crate) folder_pin_map: Option<HashMap<String, crate::folder_thumb_pins::FolderPin>>,
    /// Additional exact-key metadata for aggregate views whose items come from unrelated real
    /// folders.  A normal folder can hydrate by one path prefix; a smart folder cannot, so its
    /// prepare worker supplies the finished sparse maps instead of making the UI thread query
    /// databases with a synthetic prefix.
    pub(crate) aggregate: Option<PreparedAggregateMetadata>,
}

pub(crate) struct PreparedAggregateCatalog {
    pub(crate) db: Arc<crate::catalog::CatalogDb>,
    pub(crate) entries: HashMap<String, crate::catalog::CacheEntry>,
    /// A sort-only rebuild can keep using the already loaded generation cache.  This avoids a
    /// second catalog `load_all` and, more importantly, keeps thumbnail workers and the rebuilt
    /// grid on the same in-memory cache rather than creating divergent copies.
    pub(crate) shared_entries:
        Option<Arc<std::sync::RwLock<HashMap<String, crate::catalog::CacheEntry>>>>,
}

pub(crate) struct PreparedAggregateMetadata {
    pub(crate) adjustment_page_params: HashMap<usize, crate::adjustment::AdjustParams>,
    pub(crate) export_crop_page_settings: HashMap<usize, crate::export_crop::CropSettings>,
    pub(crate) view_trim_page_overrides: HashMap<usize, crate::view_trim::ViewTrimPageOverride>,
    pub(crate) mask_pages: HashSet<usize>,
    pub(crate) conceal_pages: HashSet<usize>,
    pub(crate) comic_pages: HashSet<usize>,
    pub(crate) folder_pin_map: HashMap<String, crate::folder_thumb_pins::FolderPin>,
    pub(crate) converted_archive_cache_paths: super::ConvertedArchiveSources,
    pub(crate) catalog: Option<PreparedAggregateCatalog>,
}

#[derive(Clone)]
struct ReusedSubfolderMetadata {
    /// 並び替え前の idx に依存しないよう、パスキーで保持する。
    ratings_by_path: HashMap<String, u8>,
    tags_by_path: HashMap<String, Vec<String>>,
    local_adjust_paths: HashSet<String>,
}

pub(crate) struct PreparedSubfolderExpansion {
    pub(crate) snapshot: SubfolderExpansionSnapshot,
    pub(crate) show_toast: bool,
    pub(crate) items: Vec<GridItem>,
    pub(crate) image_metas: Vec<Option<(i64, i64)>>,
    pub(crate) video_items: Vec<(usize, PathBuf, u64)>,
    pub(crate) metadata: PreparedSubfolderMetadata,
    page_edit_revision: u64,
    rating_write_generation: Option<u64>,
}

pub(crate) enum SubfolderExpansionPrepareEvent {
    Progress(SubfolderExpansionPrepareProgress),
    Done(Box<PreparedSubfolderExpansion>),
    Cancelled,
    Error(String),
}

pub(crate) struct SubfolderExpansionInstallPending {
    pub(crate) navigation: Option<SubfolderExpansionAdoption>,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) rx: mpsc::Receiver<SubfolderExpansionPrepareEvent>,
    pub(crate) progress: SubfolderExpansionPrepareProgress,
}

pub(crate) struct SubfolderExpansionConfirmPending {
    pub(crate) navigation: Option<SubfolderExpansionAdoption>,
    pub(crate) snapshot: SubfolderExpansionSnapshot,
    pub(crate) show_toast: bool,
}

impl SubfolderExpansionPending {
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl SubfolderExpansionInstallPending {
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn spawn_subfolder_expansion_worker(
    root: PathBuf,
    roots: Vec<PathBuf>,
    options: SubfolderExpansionOptions,
    max_depth: u32,
    io_sem: Arc<crate::io_semaphore::GlobalIoSemaphore>,
) -> Result<SubfolderExpansionPending, String> {
    let roots = normalize_expansion_roots(&root, roots);
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_w = Arc::clone(&cancel);
    let root_w = root.clone();
    let roots_w = roots.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("subfolder-expansion".into())
        .spawn(move || {
            let event = match scan_subfolder_expansion(
                root_w,
                roots_w,
                options,
                max_depth,
                Arc::clone(&cancel_w),
                &io_sem,
                &tx,
            ) {
                Some(_result) if cancel_w.load(Ordering::Relaxed) => {
                    SubfolderExpansionEvent::Cancelled
                }
                Some(result) => SubfolderExpansionEvent::Done(result),
                None => SubfolderExpansionEvent::Cancelled,
            };
            let _ = tx.send(event);
        })
        .map_err(|e| format!("サブ展開ワーカーを起動できませんでした: {e}"))?;

    Ok(SubfolderExpansionPending {
        navigation: None,
        root,
        roots,
        cancel,
        rx,
    })
}

fn scan_subfolder_expansion(
    root: PathBuf,
    roots: Vec<PathBuf>,
    options: SubfolderExpansionOptions,
    max_depth: u32,
    cancel: Arc<AtomicBool>,
    io_sem: &crate::io_semaphore::GlobalIoSemaphore,
    tx: &mpsc::Sender<SubfolderExpansionEvent>,
) -> Option<SubfolderExpansionResult> {
    let mut options = options;
    if options.books_root.is_none() {
        options.books_root = Some(crate::books::default_books_root());
    }
    let roots = normalize_expansion_roots(&root, roots);
    let mut result = SubfolderExpansionResult {
        file_type_visibility: options.file_type_visibility.clone(),
        root: root.clone(),
        roots: roots.clone(),
        scan_filter: options.scan_filter.clone(),
        entries: Vec::new(),
        video_thumb_overrides: HashMap::new(),
        diag: SubfolderExpansionDiag::default(),
    };
    let items_found = std::cell::Cell::new(0usize);
    let last_progress = std::cell::Cell::new(Instant::now());
    let filter_now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0);
    // This foreground scan must not wait for background-indexer idle.
    let walk_diag = super::recursive_snapshot_scan::walk_snapshot_roots(
        &roots,
        max_depth,
        &cancel,
        Some(io_sem),
        |_, dir, entries, cancel| {
            let mut subdirs = Vec::new();
            scan_one_directory(
                dir,
                entries,
                &options,
                filter_now,
                cancel,
                &mut result,
                &mut subdirs,
            );
            items_found.set(result.diag.items_found);
            subdirs
        },
        |diag, current_dir| {
            if current_dir.is_none() || last_progress.get().elapsed() >= PROGRESS_INTERVAL {
                let _ = tx.send(SubfolderExpansionEvent::Progress(
                    SubfolderExpansionProgress {
                        dirs_scanned: diag.dirs_scanned,
                        items_found: items_found.get(),
                        current_dir: current_dir.map(Path::to_path_buf),
                    },
                ));
                last_progress.set(Instant::now());
            }
        },
    );
    result.diag.dirs_scanned = walk_diag.dirs_scanned;
    result.diag.read_dir_errors = walk_diag.read_dir_errors;
    result.diag.depth_limit_hits = walk_diag.depth_limit_hits;
    result.diag.visited_skips = walk_diag.visited_skips;
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let _ = tx.send(SubfolderExpansionEvent::Progress(
        SubfolderExpansionProgress::from_diag(&result.diag, None),
    ));
    Some(result)
}

fn normalize_expansion_roots(root: &Path, roots: Vec<PathBuf>) -> Vec<PathBuf> {
    let source = if roots.is_empty() {
        vec![root.to_path_buf()]
    } else {
        roots
    };
    let mut normalized: Vec<PathBuf> = Vec::new();
    for path in source {
        if normalized
            .iter()
            .any(|existing| crate::folder_tree::path_eq(existing, &path))
        {
            continue;
        }
        normalized.push(path);
    }
    if normalized.is_empty() {
        normalized.push(root.to_path_buf());
    }
    normalized
}

/// Shared physical classification. Scan filters remain an explicit option; callers
/// that collect AI targets use an empty filter. All filesystem work is worker-only.
#[derive(Default)]
pub(crate) struct ClassifiedSnapshotDirectory {
    pub(crate) entries: Vec<SubfolderExpansionEntry>,
    pub(crate) video_thumb_overrides: HashMap<String, PathBuf>,
    pub(crate) diag: SubfolderExpansionDiag,
    pub(crate) subdirs: Vec<PathBuf>,
    pub(crate) image_only_book: bool,
}

pub(crate) fn classify_snapshot_directory(
    dir: &Path,
    read_dir: std::fs::ReadDir,
    options: &SubfolderExpansionOptions,
    filter_now: i64,
    cancel: &AtomicBool,
) -> ClassifiedSnapshotDirectory {
    let mut result = ClassifiedSnapshotDirectory::default();
    let mut subdirs = Vec::new();
    classify_snapshot_directory_into(
        dir,
        read_dir,
        options,
        filter_now,
        cancel,
        &mut result,
        &mut subdirs,
    );
    result.subdirs = subdirs;
    result
}

fn scan_one_directory(
    dir: &Path,
    read_dir: std::fs::ReadDir,
    options: &SubfolderExpansionOptions,
    filter_now: i64,
    cancel: &AtomicBool,
    result: &mut SubfolderExpansionResult,
    subdirs: &mut Vec<PathBuf>,
) {
    let classified = classify_snapshot_directory(dir, read_dir, options, filter_now, cancel);
    result.entries.extend(classified.entries);
    result
        .video_thumb_overrides
        .extend(classified.video_thumb_overrides);
    result.diag.items_found += classified.diag.items_found;
    result.diag.entry_errors += classified.diag.entry_errors;
    result.diag.file_type_errors += classified.diag.file_type_errors;
    result.diag.metadata_errors += classified.diag.metadata_errors;
    subdirs.extend(classified.subdirs);
}

fn classify_snapshot_directory_into(
    dir: &Path,
    read_dir: std::fs::ReadDir,
    options: &SubfolderExpansionOptions,
    filter_now: i64,
    cancel: &AtomicBool,
    result: &mut ClassifiedSnapshotDirectory,
    subdirs: &mut Vec<PathBuf>,
) {
    let mut media: Vec<super::folder_scan::ScannedMediaEntry> = Vec::new();
    let mut containers: Vec<SubfolderExpansionEntry> = Vec::new();
    let mut real_folder_names = HashSet::new();
    let mut has_book_container = false;
    let mut entry_file_names_ci = HashSet::new();

    for entry_result in read_dir {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let entry = match entry_result {
            Ok(entry) => entry,
            Err(_) => {
                result.diag.entry_errors += 1;
                continue;
            }
        };
        if crate::fs_entry::is_internal_app_entry_name(&entry.file_name()) {
            continue;
        }
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => {
                result.diag.file_type_errors += 1;
                continue;
            }
        };
        let kind = crate::fs_entry::classify_dir_entry(&entry, &file_type);
        if options
            .file_type_visibility
            .allows_physical_file(&entry.path())
        {
            entry_file_names_ci.insert(entry.file_name().to_string_lossy().to_lowercase());
        }
        if crate::fs_entry::should_hide_fs_entry(&entry, options.show_hidden_files) {
            continue;
        }
        let path = entry.path();

        if kind.is_directory() {
            if !crate::video::upscale::paths::has_work_dir_suffix(&path) {
                has_book_container = true;
                if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                    real_folder_names.insert(name.to_lowercase());
                }
                subdirs.push(path);
            }
            continue;
        }
        if crate::folder_tree::is_apple_double(&path) || !kind.is_file() {
            continue;
        }

        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        let ext_lower = ext.to_ascii_lowercase();
        let media_kind = if crate::folder_tree::is_recognized_image_ext(&ext_lower) {
            Some(super::folder_scan::ScanMediaKind::Image)
        } else if crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&ext_lower.as_str()) {
            Some(super::folder_scan::ScanMediaKind::Video)
        } else if crate::folder_tree::is_audio_ext(&ext_lower) {
            // 音声はサブ展開の表示対象外だが、画像だけの本ではないという判定には使う。
            Some(super::folder_scan::ScanMediaKind::Audio)
        } else {
            None
        };

        let entry_kind = if crate::folder_tree::is_zip_extension(&ext_lower) {
            Some(SubfolderExpansionEntryKind::Zip)
        } else if crate::folder_tree::is_paged_document_path(&path)
            && (options.include_epub || ext_lower != "epub")
        {
            Some(SubfolderExpansionEntryKind::Pdf)
        } else {
            None
        };
        if options.file_type_visibility.allows_physical_file(&path)
            && (entry_kind.is_some()
                || (options.include_convertible_archives
                    && crate::archive_converter::ArchiveFormat::from_extension(&ext_lower)
                        .is_some()))
        {
            has_book_container = true;
        }
        if media_kind.is_none() && entry_kind.is_none() {
            continue;
        }

        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(_) => {
                result.diag.metadata_errors += 1;
                continue;
            }
        };
        let mtime = crate::ui_helpers::mtime_secs(&metadata);
        let file_size = metadata.len() as i64;
        if let Some(kind) = media_kind {
            media.push(super::folder_scan::ScannedMediaEntry {
                path,
                kind,
                mtime,
                file_size,
                sort_meta: crate::settings::ListingSortMetadata::new(mtime, Some(file_size)),
            });
        } else if let Some(kind) = entry_kind
            && options.file_type_visibility.allows_physical_file(&path)
        {
            containers.push(SubfolderExpansionEntry {
                path,
                kind,
                mtime,
                file_size,
            });
        }
    }

    // Audio is absent from this view and cannot own an image sidecar or suppress an
    // image row. Its visible presence still prevents image-folder book folding.
    let has_visible_audio = media.iter().any(|entry| {
        entry.kind == super::folder_scan::ScanMediaKind::Audio
            && options
                .file_type_visibility
                .allows_physical_file(&entry.path)
    });
    media.retain(|entry| entry.kind != super::folder_scan::ScanMediaKind::Audio);
    let books_root = options
        .books_root
        .clone()
        .unwrap_or_else(crate::books::default_books_root);
    let filename_conventions =
        super::folder_scan::FolderFilenamePolicy::with_root(dir, &books_root)
            .allow_upscale_derivatives();
    if filename_conventions
        && options.skip_image_if_video_exists
        && options.video_thumb_use_sidecar_image
    {
        for (video, image) in super::folder_scan::AuxiliaryMediaCandidates::capture(
            &media,
            &options.file_type_visibility,
            &entry_file_names_ci,
        )
        .sidecars()
        {
            if options.file_type_visibility.allows_physical_file(&video) {
                result
                    .video_thumb_overrides
                    .insert(crate::path_key::normalize_keep_drive(&video), image);
            }
        }
    }
    media.retain(|entry| {
        options
            .file_type_visibility
            .allows_physical_file(&entry.path)
    });
    if filename_conventions {
        super::folder_scan::filter_upscaled_video_pairs_fast(&mut media, &entry_file_names_ci);
    }
    apply_duplicate_filters_to_media(&mut media, options, filename_conventions);
    result.image_only_book = super::folder_scan::is_image_only_book_contents(
        has_book_container || has_visible_audio,
        &media,
    );
    if options.image_folder_books && result.image_only_book {
        let metadata = std::fs::metadata(dir).ok();
        if metadata.is_none() {
            result.diag.metadata_errors += 1;
        }
        let mtime = metadata.as_ref().map_or(0, crate::ui_helpers::mtime_secs);
        if options.scan_filter.entry_matches(
            SubfolderExpansionEntryKind::Folder,
            mtime,
            0,
            filter_now,
        ) {
            result.entries.push(SubfolderExpansionEntry {
                path: dir.to_path_buf(),
                kind: SubfolderExpansionEntryKind::Folder,
                mtime,
                file_size: 0,
            });
            result.diag.items_found += 1;
        }
        return;
    }

    // Traversal and child book cells retain the existing recursive scope.
    let folders: Vec<_> = real_folder_names
        .iter()
        .map(|name| dir.join(name))
        .collect();
    let mask = crate::same_name_folder_book::keep_mask(
        options.same_name_folder_book,
        folders
            .iter()
            .map(|path| (path.as_path(), true))
            .chain(containers.iter().map(|entry| (entry.path.as_path(), false))),
    );
    let mut mask = mask.into_iter().skip(folders.len());
    containers.retain(|_| mask.next().unwrap());
    containers.retain(|entry| {
        options
            .scan_filter
            .entry_matches(entry.kind, entry.mtime, entry.file_size, filter_now)
    });
    media.retain(|entry| {
        let entry_kind = match entry.kind {
            super::folder_scan::ScanMediaKind::Image => SubfolderExpansionEntryKind::Image,
            super::folder_scan::ScanMediaKind::Video => SubfolderExpansionEntryKind::Video,
            super::folder_scan::ScanMediaKind::Audio => return false,
        };
        options
            .scan_filter
            .entry_matches(entry_kind, entry.mtime, entry.file_size, filter_now)
    });
    result.diag.items_found += media.len() + containers.len();
    result.entries.extend(containers);
    result
        .entries
        .extend(media.into_iter().map(|entry| SubfolderExpansionEntry {
            path: entry.path,
            kind: match entry.kind {
                super::folder_scan::ScanMediaKind::Image => SubfolderExpansionEntryKind::Image,
                super::folder_scan::ScanMediaKind::Video => SubfolderExpansionEntryKind::Video,
                super::folder_scan::ScanMediaKind::Audio => {
                    unreachable!("audio entries are excluded from subfolder expansion output")
                }
            },
            mtime: entry.mtime,
            file_size: entry.file_size,
        }));
}

fn apply_duplicate_filters_to_media(
    media: &mut Vec<super::folder_scan::ScannedMediaEntry>,
    options: &SubfolderExpansionOptions,
    filename_conventions: bool,
) {
    if filename_conventions && options.skip_image_if_video_exists {
        super::folder_scan::filter_video_image_duplicates(media, false);
    }
    if options.skip_duplicate_images {
        super::folder_scan::filter_image_ext_duplicates(media, &options.image_ext_priority);
    }
}

struct SubfolderEntrySortKey {
    name: crate::settings::ListingRowKey,
    parent: crate::filename_sort::SortNameKey,
    row: usize,
    rating: Option<crate::rating_sort::RatingSortKey>,
}

fn compare_subfolder_entry_indices(
    ai: usize,
    bi: usize,
    entries: &[SubfolderExpansionEntry],
    keys: &[SubfolderEntrySortKey],
    request: crate::rating_sort::ListingOrderRequest,
    order: crate::settings::SubfolderExpansionOrder,
) -> std::cmp::Ordering {
    use crate::settings::SubfolderExpansionOrder;

    let a = &entries[ai];
    let b = &entries[bi];
    let ak = &keys[ai];
    let bk = &keys[bi];
    let within_folder = || {
        let a_meta = crate::settings::ListingSortMetadata::new(
            a.mtime,
            (a.kind != SubfolderExpansionEntryKind::Folder).then_some(a.file_size),
        );
        let b_meta = crate::settings::ListingSortMetadata::new(
            b.mtime,
            (b.kind != SubfolderExpansionEntryKind::Folder).then_some(b.file_size),
        );
        ak.row
            .cmp(&bk.row)
            .then_with(|| match request {
                crate::rating_sort::ListingOrderRequest::Standard(_)
                | crate::rating_sort::ListingOrderRequest::Shuffle { .. } => request
                    .standard_fallback()
                    .compare_listing_keys(&ak.name, a_meta, &bk.name, b_meta),
                crate::rating_sort::ListingOrderRequest::Rating(spec) => spec.compare(
                    ak.rating.expect("complete rating facts for subfolder row"),
                    &ak.name.name,
                    bk.rating.expect("complete rating facts for subfolder row"),
                    &bk.name.name,
                ),
            })
            .then_with(|| a.path.cmp(&b.path))
    };
    match order {
        SubfolderExpansionOrder::Flat => within_folder()
            .then_with(|| ak.parent.compare_file_name(&bk.parent))
            .then_with(|| a.path.cmp(&b.path)),
        SubfolderExpansionOrder::FolderGrouped => ak
            .parent
            .compare_file_name(&bk.parent)
            .then_with(within_folder)
            .then_with(|| a.path.cmp(&b.path)),
    }
}

fn scaled_subfolder_sort_progress(
    stage_start: usize,
    stage_span: usize,
    completed: usize,
    work_total: usize,
) -> usize {
    if work_total == 0 {
        return stage_start.saturating_add(stage_span);
    }
    let scaled = (completed.min(work_total) as u128 * stage_span as u128) / work_total as u128;
    stage_start.saturating_add(scaled as usize)
}

fn report_subfolder_sort_progress(progress: &mut Option<&mut dyn FnMut(usize)>, completed: usize) {
    if let Some(report) = progress.as_deref_mut() {
        report(completed);
    }
}

/// `source` 内の `run_width` ごとのソート済み run を 2 本ずつ `target` へマージする。
/// cancel は比較関数の外でだけ確認し、ソートの全順序契約を維持する。
fn merge_subfolder_sort_runs(
    source: &[usize],
    target: &mut [usize],
    run_width: usize,
    compare: &impl Fn(usize, usize) -> std::cmp::Ordering,
    cancel: Option<&AtomicBool>,
    on_progress: &mut impl FnMut(usize),
) -> bool {
    let len = source.len();
    let pair_width = run_width.saturating_mul(2).max(1);
    let mut written = 0usize;
    for start in (0..len).step_by(pair_width) {
        if cancel.is_some_and(cancelled) {
            return false;
        }
        let mid = start.saturating_add(run_width).min(len);
        let end = start.saturating_add(pair_width).min(len);
        let (mut left, mut right, mut out) = (start, mid, start);
        while left < mid || right < end {
            let take_left = right >= end
                || (left < mid
                    && compare(source[left], source[right]) != std::cmp::Ordering::Greater);
            target[out] = if take_left {
                let value = source[left];
                left += 1;
                value
            } else {
                let value = source[right];
                right += 1;
                value
            };
            out += 1;
            written += 1;
            if written.is_multiple_of(SUBFOLDER_SORT_PROGRESS_INTERVAL) {
                if cancel.is_some_and(cancelled) {
                    return false;
                }
                on_progress(written);
                if cancel.is_some_and(cancelled) {
                    return false;
                }
            }
        }
    }
    on_progress(written);
    !cancel.is_some_and(cancelled)
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn sorted_entry_indices_for_view(
    entries: &[SubfolderExpansionEntry],
    sort: crate::settings::SortOrder,
    order: crate::settings::SubfolderExpansionOrder,
    display_order: &crate::settings::GridDisplayOrder,
    root: &Path,
    cancel: Option<&AtomicBool>,
    progress: Option<&mut dyn FnMut(usize)>,
    chunk_size: usize,
) -> Option<Vec<usize>> {
    sorted_entry_indices_for_request(
        entries,
        crate::rating_sort::ListingOrderRequest::Standard(sort),
        None,
        order,
        display_order,
        root,
        cancel,
        progress,
        chunk_size,
    )
}

#[allow(clippy::too_many_arguments)]
fn sorted_entry_indices_for_request(
    entries: &[SubfolderExpansionEntry],
    request: crate::rating_sort::ListingOrderRequest,
    facts: Option<&crate::rating_db::CompleteRatingFacts>,
    order: crate::settings::SubfolderExpansionOrder,
    display_order: &crate::settings::GridDisplayOrder,
    root: &Path,
    cancel: Option<&AtomicBool>,
    mut progress: Option<&mut dyn FnMut(usize)>,
    chunk_size: usize,
) -> Option<Vec<usize>> {
    let request = without_lazy_metric_request(request);
    let total = entries.len();
    if total == 0 {
        report_subfolder_sort_progress(&mut progress, 0);
        return Some(Vec::new());
    }
    let key_stage_end = total / 3;
    let chunk_stage_end = total.saturating_mul(2) / 3;

    let mut keys = Vec::with_capacity(total);
    for (idx, entry) in entries.iter().enumerate() {
        if idx.is_multiple_of(SUBFOLDER_SORT_PROGRESS_INTERVAL) {
            if cancel.is_some_and(cancelled) {
                return None;
            }
            report_subfolder_sort_progress(
                &mut progress,
                scaled_subfolder_sort_progress(0, key_stage_end, idx, total),
            );
        }
        let name = entry
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let parent = entry
            .path
            .parent()
            .and_then(|parent| parent.strip_prefix(root).ok())
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let kind = entry.kind.display_kind();
        let rating = match request {
            crate::rating_sort::ListingOrderRequest::Standard(_)
            | crate::rating_sort::ListingOrderRequest::Shuffle { .. } => None,
            crate::rating_sort::ListingOrderRequest::Rating(_) => {
                let key = crate::adjustment_db::normalize_path(&entry.path);
                Some(
                    facts
                        .expect("rating request needs complete facts")
                        .key_for_requested(&key),
                )
            }
        };
        keys.push(SubfolderEntrySortKey {
            name: request.row_key(name, &entry.path),
            parent: crate::filename_sort::SortNameKey::file_name(&parent),
            row: display_order.row_for(kind),
            rating,
        });
    }
    report_subfolder_sort_progress(&mut progress, key_stage_end);
    if cancel.is_some_and(cancelled) {
        return None;
    }

    let chunk_size = chunk_size.max(1);
    let chunk_count = total.div_ceil(chunk_size);
    let mut indices: Vec<usize> = (0..total).collect();
    let compare = |ai, bi| compare_subfolder_entry_indices(ai, bi, entries, &keys, request, order);
    for (chunk_index, chunk) in indices.chunks_mut(chunk_size).enumerate() {
        if cancel.is_some_and(cancelled) {
            return None;
        }
        chunk.sort_unstable_by(|ai, bi| compare(*ai, *bi));
        let processed = ((chunk_index + 1) * chunk_size).min(total);
        let completed = if chunk_count == 1 {
            total
        } else {
            scaled_subfolder_sort_progress(
                key_stage_end,
                chunk_stage_end.saturating_sub(key_stage_end),
                processed,
                total,
            )
        };
        report_subfolder_sort_progress(&mut progress, completed);
        if cancel.is_some_and(cancelled) {
            return None;
        }
    }
    if chunk_count == 1 {
        return Some(indices);
    }

    let mut merge_levels = 0usize;
    let mut level_width = chunk_size;
    while level_width < total {
        merge_levels += 1;
        level_width = level_width.saturating_mul(2);
    }
    let merge_work_total = total.saturating_mul(merge_levels);
    let merge_stage_span = total.saturating_sub(chunk_stage_end);
    let mut merge_work_done = 0usize;
    let mut scratch = vec![0usize; total];
    let mut source_in_indices = true;
    let mut run_width = chunk_size;
    while run_width < total {
        let work_before_pass = merge_work_done;
        let mut report_merge = |pass_written: usize| {
            report_subfolder_sort_progress(
                &mut progress,
                scaled_subfolder_sort_progress(
                    chunk_stage_end,
                    merge_stage_span,
                    work_before_pass.saturating_add(pass_written),
                    merge_work_total,
                ),
            );
        };
        let completed = if source_in_indices {
            merge_subfolder_sort_runs(
                &indices,
                &mut scratch,
                run_width,
                &compare,
                cancel,
                &mut report_merge,
            )
        } else {
            merge_subfolder_sort_runs(
                &scratch,
                &mut indices,
                run_width,
                &compare,
                cancel,
                &mut report_merge,
            )
        };
        if !completed {
            return None;
        }
        merge_work_done = merge_work_done.saturating_add(total);
        source_in_indices = !source_in_indices;
        run_width = run_width.saturating_mul(2);
    }
    report_subfolder_sort_progress(&mut progress, total);
    if cancel.is_some_and(cancelled) {
        return None;
    }
    Some(if source_in_indices { indices } else { scratch })
}

#[cfg(test)]
pub(crate) fn sort_entries_for_view(
    entries: Vec<SubfolderExpansionEntry>,
    sort: crate::settings::SortOrder,
    root: &Path,
) -> Vec<SubfolderExpansionEntry> {
    let indices = sorted_entry_indices_for_view(
        &entries,
        sort,
        crate::settings::SubfolderExpansionOrder::Flat,
        &crate::settings::GridDisplayOrder::default(),
        root,
        None,
        None,
        SUBFOLDER_SORT_CHUNK_SIZE,
    )
    .expect("test sort is not cancelled");
    indices
        .into_iter()
        .map(|idx| entries[idx].clone())
        .collect()
}

#[derive(Clone)]
struct SubfolderExpansionPrepareOptions {
    request: crate::rating_sort::ListingOrderRequest,
    rating_write_generation: u64,
    order: crate::settings::SubfolderExpansionOrder,
    display_order: crate::settings::GridDisplayOrder,
    load_ratings: bool,
    load_tags: bool,
    load_local_adjust: bool,
    page_edit_availability: super::page_edit_snapshot::PageEditAvailability,
    page_edit_revision: u64,
    load_video_pins: bool,
    folder_pin_db: Option<Arc<crate::folder_thumb_pins::FolderThumbPinDb>>,
    removed_paths: HashSet<String>,
    /// 表示中のサブ展開を並び替える場合は、DB を再読込せず現在の
    /// sparse cache を新しい idx へ割り当て直す。
    reused_metadata: Option<ReusedSubfolderMetadata>,
}

fn prepare_progress(
    tx: &mpsc::Sender<SubfolderExpansionPrepareEvent>,
    phase: SubfolderExpansionPreparePhase,
    completed: usize,
    total: usize,
) {
    let _ = tx.send(SubfolderExpansionPrepareEvent::Progress(
        SubfolderExpansionPrepareProgress {
            phase,
            completed,
            total,
        },
    ));
}

fn cancelled(cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Relaxed)
}

fn prepare_subfolder_expansion(
    mut snapshot: SubfolderExpansionSnapshot,
    show_toast: bool,
    mut options: SubfolderExpansionPrepareOptions,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<SubfolderExpansionPrepareEvent>,
) -> Result<Option<PreparedSubfolderExpansion>, String> {
    options.request = without_lazy_metric_request(options.request);
    let reused_metadata = options.reused_metadata.as_ref();
    let total = snapshot.entries.len();
    let rating_order = matches!(
        options.request,
        crate::rating_sort::ListingOrderRequest::Rating(_)
    );
    let needs_fresh_ratings = rating_order;
    let rating_keys = needs_fresh_ratings
        .then(|| {
            snapshot
                .entries
                .iter()
                .map(|entry| crate::adjustment_db::normalize_path(&entry.path))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let rating_db = (needs_fresh_ratings && options.load_ratings)
        .then(|| crate::rating_db::RatingDb::open_readonly(crate::rating_db::RatingDb::db_path()))
        .transpose();
    let rating_facts = rating_db
        .as_ref()
        .ok()
        .and_then(|db| db.as_ref())
        .and_then(|db| {
            db.get_many_complete(&rating_keys, options.rating_write_generation)
                .ok()
        });
    let rating_sort_failed = matches!(
        options.request,
        crate::rating_sort::ListingOrderRequest::Rating(_)
    ) && rating_facts.is_none();
    snapshot.stack_rating_source = match (rating_order, rating_facts.as_ref()) {
        (false, _) => crate::filename_stack_ui::StackRatingSource::Standard,
        (true, None) => crate::filename_stack_ui::StackRatingSource::ReadFailed,
        (true, Some(facts)) => crate::filename_stack_ui::StackRatingSource::Prepared(Arc::new(
            facts
                .iter_requested_ratings()
                .map(|(key, stars)| {
                    (
                        key.to_owned(),
                        crate::rating_sort::RatingSortKey::supported(stars)
                            .expect("database ratings are clamped to 0..=5"),
                    )
                })
                .collect(),
        )),
    };
    let effective_request = if rating_sort_failed {
        crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::FileName)
    } else {
        options.request
    };
    snapshot.stack_order_request = effective_request;
    let fallback_ratings = if rating_order && rating_facts.is_none() {
        rating_db
            .ok()
            .flatten()
            .map(|db| db.get_many(&rating_keys))
            .unwrap_or_default()
    } else {
        HashMap::new()
    };
    prepare_progress(tx, SubfolderExpansionPreparePhase::Sorting, 0, total);
    let mut report_sort_progress = |completed| {
        prepare_progress(
            tx,
            SubfolderExpansionPreparePhase::Sorting,
            completed,
            total,
        );
    };
    let Some(indices) = sorted_entry_indices_for_request(
        snapshot.entries.as_slice(),
        effective_request,
        rating_facts.as_ref(),
        options.order,
        &options.display_order,
        &snapshot.root,
        Some(cancel),
        Some(&mut report_sort_progress),
        SUBFOLDER_SORT_CHUNK_SIZE,
    ) else {
        return Ok(None);
    };

    prepare_progress(tx, SubfolderExpansionPreparePhase::Building, 0, total);
    let mut items = Vec::with_capacity(total);
    let mut image_metas = Vec::with_capacity(total);
    // DB 読み込みが必要な初回表示だけ、全件分の正規化キーを
    // 保持する。再ソート時はこの数百万件バッファ自体も不要にする。
    let mut key_by_idx = if reused_metadata.is_none() {
        Vec::with_capacity(total)
    } else {
        Vec::new()
    };
    let mut rating_cache = HashMap::new();
    let mut local_adjust_pages = HashSet::new();
    for (position, entry_idx) in indices.into_iter().enumerate() {
        if position % 16_384 == 0 {
            if cancelled(cancel) {
                return Ok(None);
            }
            prepare_progress(
                tx,
                SubfolderExpansionPreparePhase::Building,
                position,
                total,
            );
        }
        let entry = &snapshot.entries[entry_idx];
        let path_key = crate::adjustment_db::normalize_path(&entry.path);
        if options.removed_paths.contains(&path_key) {
            continue;
        }
        let display_idx = items.len();
        let item = entry.kind.to_grid_item(entry.path.clone());
        items.push(item);
        image_metas.push(Some((entry.mtime, entry.file_size)));
        if let Some(facts) = rating_facts.as_ref() {
            let stars = facts.value_for_requested(&path_key);
            if stars > 0 {
                rating_cache.insert(display_idx, stars);
            }
        } else if let Some(reused) = reused_metadata {
            if let Some(stars) = reused.ratings_by_path.get(&path_key) {
                rating_cache.insert(display_idx, *stars);
            }
        } else if let Some(stars) = fallback_ratings
            .get(&path_key)
            .copied()
            .filter(|stars| *stars > 0)
        {
            rating_cache.insert(display_idx, stars);
        }
        if let Some(reused) = reused_metadata {
            if reused.local_adjust_paths.contains(&path_key) {
                local_adjust_pages.insert(display_idx);
            }
        } else {
            key_by_idx.push((display_idx, path_key));
        }
    }
    let video_items = crate::filename_stack_ui::stack_video_items(&items, &image_metas);

    // Ordinary opens keep the previous bounded read, cancellation, progress,
    // and DB-open failure behavior. Complete facts are needed only by Rating order.
    if reused_metadata.is_none() && options.load_ratings && !rating_order {
        prepare_progress(tx, SubfolderExpansionPreparePhase::Ratings, 0, total);
        let db = crate::rating_db::RatingDb::open_readonly(crate::rating_db::RatingDb::db_path())
            .map_err(|e| format!("レーティング DB を読み込めませんでした: {e}"))?;
        for (chunk_no, chunk) in key_by_idx.chunks(10_000).enumerate() {
            if cancelled(cancel) {
                return Ok(None);
            }
            let keys = chunk.iter().map(|(_, key)| key.clone()).collect::<Vec<_>>();
            let loaded = db.get_many(&keys);
            for (idx, key) in chunk {
                if let Some(stars) = loaded.get(key).copied().filter(|stars| *stars > 0) {
                    rating_cache.insert(*idx, stars);
                }
            }
            prepare_progress(
                tx,
                SubfolderExpansionPreparePhase::Ratings,
                ((chunk_no + 1) * 10_000).min(total),
                total,
            );
        }
    }

    let mut tags_cache = reused_metadata
        .map(|reused| reused.tags_by_path.clone())
        .unwrap_or_default();
    if reused_metadata.is_none() && options.load_tags {
        prepare_progress(tx, SubfolderExpansionPreparePhase::Tags, 0, total);
        let db = crate::tags_db::TagsDb::open_readonly(&crate::tags_db::TagsDb::db_path())
            .map_err(|e| format!("タグ DB を読み込めませんでした: {e}"))?;
        for (chunk_no, chunk) in key_by_idx.chunks(10_000).enumerate() {
            if cancelled(cancel) {
                return Ok(None);
            }
            let keys = chunk.iter().map(|(_, key)| key.clone()).collect::<Vec<_>>();
            for (key, tags) in db.get_many_display_tags(&keys) {
                if !tags.is_empty() {
                    tags_cache.insert(key, tags);
                }
            }
            prepare_progress(
                tx,
                SubfolderExpansionPreparePhase::Tags,
                ((chunk_no + 1) * 10_000).min(total),
                total,
            );
        }
    }

    if reused_metadata.is_none()
        && options.load_local_adjust
        && !options.page_edit_availability.local_adjust
    {
        prepare_progress(tx, SubfolderExpansionPreparePhase::Adjustments, 0, total);
        let db = crate::local_adjust_db::LocalAdjustDb::open_readonly(
            &crate::local_adjust_db::LocalAdjustDb::db_path(),
        )
        .map_err(|e| format!("補正レイヤー DB を読み込めませんでした: {e}"))?;
        for (chunk_no, chunk) in key_by_idx.chunks(10_000).enumerate() {
            if cancelled(cancel) {
                return Ok(None);
            }
            let keys = chunk.iter().map(|(_, key)| key.clone()).collect::<Vec<_>>();
            let existing = db.load_existing_layer_keys(&keys);
            for (idx, key) in chunk {
                if existing.contains(key) {
                    local_adjust_pages.insert(*idx);
                }
            }
            prepare_progress(
                tx,
                SubfolderExpansionPreparePhase::Adjustments,
                ((chunk_no + 1) * 10_000).min(total),
                total,
            );
        }
    }

    // A resort replaces the projection in its worker as well. Reading exact keys again avoids
    // cloning a potentially million-entry keyed snapshot on the UI thread.
    let page_edits = super::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
        &items,
        options.page_edit_availability,
        cancel,
    )?;
    let Some(page_edits) = page_edits else {
        return Ok(None);
    };
    let page_edits = (page_edits.snapshot, page_edits.projection);
    if options.page_edit_availability.local_adjust {
        local_adjust_pages = page_edits.1.local_adjust.clone();
    }

    let mut video_pin_blobs = HashMap::new();
    if options.load_video_pins && !video_items.is_empty() {
        prepare_progress(
            tx,
            SubfolderExpansionPreparePhase::VideoPins,
            0,
            video_items.len(),
        );
        let db =
            crate::video_pins::VideoPinDb::open_readonly(&crate::video_pins::VideoPinDb::db_path())
                .map_err(|e| format!("動画ピン DB を読み込めませんでした: {e}"))?;
        video_pin_blobs = db.lookup_webps_many(video_items.iter().map(|(_, path, _)| path));
    }
    if cancelled(cancel) {
        return Ok(None);
    }

    let folder_pin_map = options
        .folder_pin_db
        .as_ref()
        .map(|db| db.lookup_many(items.iter().filter_map(GridItem::container_path)))
        .unwrap_or_default();
    if cancelled(cancel) {
        return Ok(None);
    }

    drop(key_by_idx);
    Ok(Some(PreparedSubfolderExpansion {
        snapshot,
        show_toast,
        items,
        image_metas,
        video_items,
        metadata: PreparedSubfolderMetadata {
            rating_cache,
            tags_cache,
            local_adjust_pages,
            page_edits: Some(page_edits),
            video_pin_blobs,
            folder_pin_map: Some(folder_pin_map),
            aggregate: None,
        },
        page_edit_revision: options.page_edit_revision,
        rating_write_generation: Some(options.rating_write_generation),
    }))
}

fn spawn_subfolder_expansion_prepare(
    snapshot: SubfolderExpansionSnapshot,
    show_toast: bool,
    options: SubfolderExpansionPrepareOptions,
) -> Result<SubfolderExpansionInstallPending, String> {
    let total = snapshot.entries.len();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_w = Arc::clone(&cancel);
    let (tx, rx) = mpsc::channel();
    #[cfg(test)]
    let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
    std::thread::Builder::new()
        .name("subfolder-view-prepare".into())
        .spawn(move || {
            #[cfg(test)]
            let _test_epoch_scope =
                test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
            let event =
                match prepare_subfolder_expansion(snapshot, show_toast, options, &cancel_w, &tx) {
                    Ok(Some(prepared)) => SubfolderExpansionPrepareEvent::Done(Box::new(prepared)),
                    Ok(None) => SubfolderExpansionPrepareEvent::Cancelled,
                    Err(message) => SubfolderExpansionPrepareEvent::Error(message),
                };
            let _ = tx.send(event);
        })
        .map_err(|e| format!("サブ展開の表示準備を開始できませんでした: {e}"))?;
    Ok(SubfolderExpansionInstallPending {
        navigation: None,
        cancel,
        rx,
        progress: SubfolderExpansionPrepareProgress {
            phase: SubfolderExpansionPreparePhase::Sorting,
            completed: 0,
            total,
        },
    })
}

impl App {
    pub(crate) fn grid_folders_checkable(&self) -> bool {
        !self.items_are_drive_list
    }

    pub(crate) fn grid_item_can_be_checked(&self, idx: usize) -> bool {
        let Some(item) = self.items.get(idx) else {
            return false;
        };
        crate::grid_item::grid_item_checkable(item, self.grid_folders_checkable())
    }

    pub(crate) fn selected_subfolder_expansion_roots(&self) -> Vec<PathBuf> {
        if !self.subfolder_expansion_available() || self.checked.is_empty() {
            return Vec::new();
        }
        let mut indices: Vec<_> = self.checked.iter().copied().collect();
        indices.sort_unstable();
        indices
            .into_iter()
            .filter_map(|idx| match self.items.get(idx) {
                Some(GridItem::Folder(path)) => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn subfolder_expansion_action_tooltip(&self) -> String {
        let roots = self.selected_subfolder_expansion_roots();
        let action = if roots.is_empty() {
            "現在のフォルダ以下の画像・動画・ZIP・PDFを一覧表示\n「画像のみのフォルダを本として扱う」がオンなら、そのフォルダは1項目にまとめます\nフォルダを Space / Ctrl+クリックで選ぶと、選んだフォルダだけをまとめて展開できます".to_string()
        } else {
            format!(
                "チェックした {} 個のフォルダ以下の画像・動画・ZIP・PDFをまとめて一覧表示",
                roots.len()
            )
        };
        let depth = SubfolderExpansionDepthChoice::from_setting(
            self.settings.subfolder_expansion_max_depth,
        );
        let mut tooltip = format!("{action}\n走査階層: {}", depth.label());
        if let Some(summary) =
            SubfolderExpansionScanFilter::from_settings(&self.settings).active_summary()
        {
            tooltip.push_str(&format!("\n走査時の絞り込み: {summary}"));
        }
        tooltip
    }

    pub(crate) fn subfolder_expansion_available(&self) -> bool {
        self.current_folder_last_mtime.is_some()
            && self.current_folder.is_some()
            && self.zip_nav.is_none()
            && !self.items_are_global_search_view
            && !self.items_are_tag_view
            && !self.items_are_reading_history_view
            && !self.items_are_rating_view
            && !self.items_are_drive_list
            && !self.global_search.active
            && !self.favsearch.active
            && !self.tag_view.active
            && !self.show_search_bar
            && self.search_filter.is_none()
            && self.search_pending.is_none()
            && !self.is_snapshot_active()
    }

    pub(crate) fn subfolder_expansion_on(&self) -> bool {
        self.items_are_subfolder_expansion_view
    }

    pub(crate) fn subfolder_expansion_busy(&self) -> bool {
        self.subfolder_expansion_pending.is_some()
            || self.subfolder_expansion_install_pending.is_some()
            || self.subfolder_expansion_confirm_pending.is_some()
    }

    pub(crate) fn subfolder_expansion_pending_tooltip(&self) -> Option<String> {
        if let Some(pending) = self.subfolder_expansion_install_pending.as_ref() {
            return Some(format!(
                "サブ展開の表示を準備中: {}\n{} / {}件\n中止ボタンでキャンセル",
                pending.progress.phase.label(),
                pending.progress.completed,
                pending.progress.total
            ));
        }
        if let Some(pending) = self.subfolder_expansion_confirm_pending.as_ref() {
            return Some(format!(
                "{}件の表示準備を開始するか確認待ちです",
                pending.snapshot.entries.len()
            ));
        }
        let pending = self.subfolder_expansion_pending.as_ref()?;
        let progress = self.subfolder_expansion_progress.as_ref();
        Some(match progress {
            Some(progress) => {
                let current = progress
                    .current_dir
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .and_then(|name| name.to_str())
                    .unwrap_or("");
                if current.is_empty() {
                    format!(
                        "サブフォルダを走査中\n{}件 / {}フォルダ\n中止ボタンでキャンセル",
                        progress.items_found, progress.dirs_scanned
                    )
                } else {
                    format!(
                        "サブフォルダを走査中\n{}件 / {}フォルダ\n現在: {current}\n中止ボタンでキャンセル",
                        progress.items_found, progress.dirs_scanned
                    )
                }
            }
            None => {
                if pending.roots.len() > 1 {
                    format!(
                        "サブ展開中: {}\n起点: {}フォルダ",
                        pending.root.display(),
                        pending.roots.len()
                    )
                } else {
                    format!("サブ展開中: {}", pending.root.display())
                }
            }
        })
    }

    pub(crate) fn activate_subfolder_expansion_button(&mut self) {
        match SubfolderExpansionButtonAction::for_state(
            self.subfolder_expansion_on(),
            self.subfolder_expansion_busy(),
        ) {
            SubfolderExpansionButtonAction::OpenDialog => {
                self.show_subfolder_expansion_dialog = true;
            }
            SubfolderExpansionButtonAction::ExitImmediately => {
                self.show_subfolder_expansion_dialog = false;
                self.exit_subfolder_expansion_view();
            }
            SubfolderExpansionButtonAction::Disabled => {}
        }
    }

    pub(crate) fn toggle_subfolder_expansion_view(&mut self) {
        if self.subfolder_expansion_pending.is_some()
            || self.subfolder_expansion_install_pending.is_some()
            || self.subfolder_expansion_confirm_pending.is_some()
        {
            let should_return_to_root = self.items_are_subfolder_expansion_view
                || self.current_folder.as_ref().is_some_and(|cur| {
                    crate::folder_tree::path_eq(cur, &subfolder_expansion_synthetic_path())
                });
            let return_target = self
                .subfolder_expansion_saved_folder
                .clone()
                .or_else(|| self.subfolder_expansion_root.clone());
            self.cancel_subfolder_expansion_pending();
            if should_return_to_root {
                if let Some(target) = return_target {
                    // Keep the installed expansion owner until the physical listing adopts.
                    self.load_folder_after_temporary_view_exit(target);
                }
            }
            self.show_feedback_toast("サブ展開をキャンセルしました".into());
            return;
        }
        if self.items_are_subfolder_expansion_view {
            self.exit_subfolder_expansion_view();
            return;
        }
        let Some(root) = self.current_folder.clone() else {
            self.show_feedback_warning("サブ展開は通常フォルダでのみ使えます".into());
            return;
        };
        if !self.subfolder_expansion_available() {
            self.show_feedback_warning("サブ展開は通常フォルダでのみ使えます".into());
            return;
        }
        let selected_roots = self.selected_subfolder_expansion_roots();
        let roots = if selected_roots.is_empty() {
            vec![root.clone()]
        } else {
            selected_roots
        };
        self.start_subfolder_expansion_scan_roots_with_cause(
            root,
            roots,
            super::AutoAspectResetCause::Navigation,
        );
    }

    #[cfg(test)]
    pub(crate) fn start_subfolder_expansion_scan_roots(
        &mut self,
        root: PathBuf,
        roots: Vec<PathBuf>,
    ) {
        self.start_subfolder_expansion_scan_roots_with_cause(
            root,
            roots,
            super::AutoAspectResetCause::Reload,
        );
    }

    pub(crate) fn start_subfolder_expansion_scan_roots_with_cause(
        &mut self,
        root: PathBuf,
        roots: Vec<PathBuf>,
        cause: super::AutoAspectResetCause,
    ) {
        let navigation = self.capture_subfolder_expansion_adoption(
            MainHistoryOperation::Direct(crate::app::DirectNavigationPurpose::Navigation),
            SubfolderInstallPurpose::New,
            HashSet::new(),
            self.copied_destination_source_proof(),
            cause,
        );
        self.retire_replaced_main_list_requests_with_startup_intent(
            Some(super::MainListRequestOwner::Subfolder),
            navigation.as_ref().is_some_and(|adoption| {
                matches!(
                    adoption.navigation.history,
                    MainHistoryOperation::Direct(_) | MainHistoryOperation::Replay(_)
                )
            }),
        );
        self.cancel_pending_folder_nav();
        self.start_subfolder_expansion_scan_roots_owned(root, roots, navigation);
    }

    fn capture_subfolder_expansion_adoption(
        &mut self,
        history: MainHistoryOperation,
        purpose: SubfolderInstallPurpose,
        removed_paths: HashSet<String>,
        proof: MainListSourceProof,
        cause: super::AutoAspectResetCause,
    ) -> Option<SubfolderExpansionAdoption> {
        self.main_folder_history_available()
            .then(|| SubfolderExpansionAdoption {
                purpose,
                navigation: self
                    .capture_main_list_navigation(history, proof)
                    .with_auto_aspect_reset_cause(cause),
                removed_paths,
            })
    }

    fn start_subfolder_expansion_scan_roots_owned(
        &mut self,
        root: PathBuf,
        roots: Vec<PathBuf>,
        navigation: Option<SubfolderExpansionAdoption>,
    ) {
        let roots = normalize_expansion_roots(&root, roots);
        // Policy changes can restart an accepted scan. Its retained history operation does
        // not make that continuation a new navigation which may retire newer requests.
        self.cancel_subfolder_expansion_pending();
        self.subfolder_expansion_progress = Some(SubfolderExpansionProgress::default());
        self.subfolder_expansion_diag = None;
        let options = SubfolderExpansionOptions::from(&*self.settings);
        self.address =
            subfolder_expansion_view_label("サブ展開中", &root, &roots, Some(&options.scan_filter));

        let io_sem = self
            .indexer_init
            .as_ref()
            .map(|manager| manager.io_sem())
            .unwrap_or_else(|| {
                Arc::new(crate::io_semaphore::GlobalIoSemaphore::new(
                    self.settings.indexer_speed_profile.io_permits().max(1),
                ))
            });

        let max_depth = SubfolderExpansionDepthChoice::from_setting(
            self.settings.subfolder_expansion_max_depth,
        )
        .max_depth();
        match spawn_subfolder_expansion_worker(root.clone(), roots, options, max_depth, io_sem) {
            Ok(mut pending) => {
                pending.navigation = navigation;
                self.subfolder_expansion_pending = Some(Box::new(pending));
            }
            Err(message) => {
                self.subfolder_expansion_progress = None;
                self.show_feedback_warning(message);
            }
        }
    }

    /// Return owners predate C5 and keep their entry-frame Focus. Cloned tokens
    /// live only across dispatch, keeping identity comparison free of address reuse.
    pub(super) fn subfolder_close_return_focus_owners(&self) -> Vec<Arc<AtomicBool>> {
        let scan = self
            .subfolder_expansion_pending
            .as_ref()
            .map(|pending| (&pending.navigation, &pending.cancel));
        let prepare = self
            .subfolder_expansion_install_pending
            .as_ref()
            .map(|pending| (&pending.navigation, &pending.cancel));
        scan.into_iter()
            .chain(prepare)
            .filter_map(|(navigation, cancel)| {
                navigation
                    .as_ref()
                    .filter(|owner| {
                        owner.purpose == SubfolderInstallPurpose::Return
                            && !cancel.load(Ordering::Acquire)
                            && self.main_list_navigation_is_current(&owner.navigation)
                    })
                    .map(|_| Arc::clone(cancel))
            })
            .collect()
    }

    pub(crate) fn cancel_subfolder_expansion_pending(&mut self) {
        if let Some(pending) = self.subfolder_expansion_pending.take() {
            pending.cancel();
        }
        if let Some(pending) = self.subfolder_expansion_install_pending.take() {
            pending.cancel();
        }
        self.subfolder_expansion_confirm_pending = None;
        self.subfolder_expansion_progress = None;
    }

    pub(crate) fn clear_subfolder_expansion_view_state(&mut self) {
        self.items_are_subfolder_expansion_view = false;
        self.subfolder_expansion_root = None;
        self.subfolder_expansion_roots.clear();
        self.subfolder_expansion_saved_folder = None;
        self.subfolder_expansion_snapshot = None;
        self.subfolder_expansion_removed_paths.clear();
        if let Some(pending) = self.subfolder_expansion_install_pending.take() {
            pending.cancel();
        }
        self.subfolder_expansion_confirm_pending = None;
        self.subfolder_expansion_progress = None;
        self.subfolder_expansion_diag = None;
        if matches!(
            self.top_level_grid_view.surface(),
            super::top_level_grid_view::TopLevelGridSurface::SubfolderExpansion
        ) {
            self.top_level_grid_view
                .replace_surface(super::top_level_grid_view::TopLevelGridSurface::Folder);
        }
    }

    pub(crate) fn restore_subfolder_expansion_view_state_after_items_install(&mut self) {
        let Some(snapshot) = self.subfolder_expansion_snapshot.as_deref().cloned() else {
            return;
        };
        let root = self
            .subfolder_expansion_root
            .clone()
            .unwrap_or_else(|| snapshot.root.clone());
        let roots = if self.subfolder_expansion_roots.is_empty() {
            snapshot.roots.clone()
        } else {
            self.subfolder_expansion_roots.clone()
        };
        self.items_are_subfolder_expansion_view = true;
        self.top_level_grid_view
            .replace_surface(super::top_level_grid_view::TopLevelGridSurface::SubfolderExpansion);
        self.subfolder_expansion_root = Some(root.clone());
        self.subfolder_expansion_roots = roots.clone();
        self.subfolder_expansion_saved_folder
            .get_or_insert_with(|| root.clone());
        self.subfolder_expansion_progress = None;
        self.subfolder_expansion_install_pending = None;
        self.address =
            subfolder_expansion_view_label("サブ展開", &root, &roots, Some(&snapshot.scan_filter));
    }

    pub(crate) fn exit_subfolder_expansion_view(&mut self) {
        let target = self
            .subfolder_expansion_saved_folder
            .clone()
            .or_else(|| self.subfolder_expansion_root.clone());
        self.cancel_subfolder_expansion_pending();
        if let Some(target) = target {
            // The successful install retires the expansion owner with its items.
            self.load_folder_after_temporary_view_exit(target);
        }
    }

    pub(crate) fn subfolder_expansion_back_nav(&self) -> Option<crate::ui_main::AddressBarNav> {
        if !self.items_are_subfolder_expansion_view {
            return None;
        }
        self.subfolder_expansion_saved_folder
            .clone()
            .or_else(|| self.subfolder_expansion_root.clone())
            .map(|path| {
                crate::ui_main::AddressBarNav::Direct(path, super::StartupListIntent::ExplicitList)
            })
    }

    pub(crate) fn poll_subfolder_expansion(&mut self, ctx: &egui::Context) {
        // The scan/prepare was accepted before the sidecar modal. Keep its receiver, prepared
        // payload, and install tail intact until restore terminal instead of replacing the owned
        // item generation underneath the restore coordinator.
        if self.sidecar_restore_active() {
            return;
        }
        if self.poll_subfolder_expansion_install(ctx) {
            return;
        }
        if self.subfolder_expansion_pending.is_none() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(50));

        loop {
            let event = {
                let Some(pending) = self.subfolder_expansion_pending.as_ref() else {
                    return;
                };
                pending.rx.try_recv()
            };
            match event {
                Ok(SubfolderExpansionEvent::Progress(progress)) => {
                    self.subfolder_expansion_progress = Some(progress);
                }
                Ok(SubfolderExpansionEvent::Done(result)) => {
                    let Some(pending) = self.subfolder_expansion_pending.take() else {
                        return;
                    };
                    if crate::folder_tree::path_eq(&pending.root, &result.root)
                        && expansion_roots_eq(&pending.roots, &result.roots)
                    {
                        if pending.navigation.as_ref().is_none_or(|owned| {
                            self.main_list_navigation_is_current(&owned.navigation)
                        }) {
                            self.apply_subfolder_expansion_result_owned(
                                result,
                                ctx,
                                pending.navigation,
                            );
                        }
                    }
                    return;
                }
                Ok(SubfolderExpansionEvent::Cancelled) => {
                    self.subfolder_expansion_pending = None;
                    self.subfolder_expansion_progress = None;
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.subfolder_expansion_pending = None;
                    self.subfolder_expansion_progress = None;
                    self.show_feedback_warning("サブ展開の走査が中断されました".into());
                    return;
                }
            }
        }
    }

    fn poll_subfolder_expansion_install(&mut self, ctx: &egui::Context) -> bool {
        if self.subfolder_expansion_install_pending.is_none() {
            return false;
        }
        ctx.request_repaint_after(Duration::from_millis(50));
        loop {
            let event = {
                let Some(pending) = self.subfolder_expansion_install_pending.as_ref() else {
                    return true;
                };
                pending.rx.try_recv()
            };
            match event {
                Ok(SubfolderExpansionPrepareEvent::Progress(progress)) => {
                    if let Some(pending) = self.subfolder_expansion_install_pending.as_mut() {
                        pending.progress = progress;
                    }
                }
                Ok(SubfolderExpansionPrepareEvent::Done(prepared)) => {
                    let pending = self
                        .subfolder_expansion_install_pending
                        .take()
                        .expect("owned prepare reply");
                    self.install_prepared_subfolder_expansion_owned(
                        *prepared,
                        Some(ctx),
                        pending.navigation,
                    );
                    return true;
                }
                Ok(SubfolderExpansionPrepareEvent::Cancelled) => {
                    self.subfolder_expansion_install_pending = None;
                    self.subfolder_expansion_progress = None;
                    return true;
                }
                Ok(SubfolderExpansionPrepareEvent::Error(message)) => {
                    self.subfolder_expansion_install_pending = None;
                    self.subfolder_expansion_progress = None;
                    self.show_feedback_warning(message);
                    return true;
                }
                Err(mpsc::TryRecvError::Empty) => return true,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.subfolder_expansion_install_pending = None;
                    self.subfolder_expansion_progress = None;
                    self.show_feedback_warning("サブ展開の表示準備が中断されました".into());
                    return true;
                }
            }
        }
    }

    fn apply_subfolder_expansion_result_owned(
        &mut self,
        result: SubfolderExpansionResult,
        ctx: &egui::Context,
        navigation: Option<SubfolderExpansionAdoption>,
    ) {
        let SubfolderExpansionResult {
            file_type_visibility,
            root,
            roots,
            scan_filter,
            entries,
            video_thumb_overrides,
            diag,
        } = result;
        let snapshot = SubfolderExpansionSnapshot {
            file_type_visibility,
            root,
            roots,
            scan_filter,
            entries: Arc::new(entries),
            video_thumb_overrides,
            diag,
            stack_rating_source: Default::default(),
            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
        };
        self.queue_or_install_subfolder_expansion_snapshot_owned(snapshot, true, ctx, navigation);
    }

    fn queue_or_install_subfolder_expansion_snapshot_owned(
        &mut self,
        snapshot: SubfolderExpansionSnapshot,
        show_toast: bool,
        ctx: &egui::Context,
        navigation: Option<SubfolderExpansionAdoption>,
    ) {
        let item_count = snapshot.entries.len();
        if item_count >= PREPARE_CONFIRM_ITEM_THRESHOLD {
            self.subfolder_expansion_progress =
                Some(SubfolderExpansionProgress::from_diag(&snapshot.diag, None));
            self.address = subfolder_expansion_view_label(
                "サブ展開確認待ち",
                &snapshot.root,
                &snapshot.roots,
                Some(&snapshot.scan_filter),
            );
            self.subfolder_expansion_confirm_pending =
                Some(Box::new(SubfolderExpansionConfirmPending {
                    snapshot,
                    show_toast,
                    navigation,
                }));
            ctx.request_repaint();
            return;
        }
        self.start_subfolder_expansion_prepare_owned(snapshot, show_toast, None, navigation);
        ctx.request_repaint();
    }

    fn start_subfolder_expansion_prepare(
        &mut self,
        snapshot: SubfolderExpansionSnapshot,
        show_toast: bool,
    ) {
        self.start_subfolder_expansion_prepare_with_metadata(
            snapshot,
            show_toast,
            None,
            SubfolderInstallPurpose::New,
        );
    }

    fn start_subfolder_expansion_prepare_with_metadata(
        &mut self,
        snapshot: SubfolderExpansionSnapshot,
        show_toast: bool,
        reused_metadata: Option<ReusedSubfolderMetadata>,
        purpose: SubfolderInstallPurpose,
    ) {
        let operation = if self.items_are_subfolder_expansion_view {
            MainHistoryOperation::SameLocation
        } else {
            MainHistoryOperation::Restore { route: None }
        };
        let navigation = self.capture_subfolder_expansion_adoption(
            operation,
            purpose,
            self.subfolder_expansion_removed_paths.clone(),
            MainListSourceProof::Row,
            super::AutoAspectResetCause::Reload,
        );
        self.start_subfolder_expansion_prepare_owned(
            snapshot,
            show_toast,
            reused_metadata,
            navigation,
        );
    }

    fn start_subfolder_expansion_prepare_owned(
        &mut self,
        snapshot: SubfolderExpansionSnapshot,
        show_toast: bool,
        reused_metadata: Option<ReusedSubfolderMetadata>,
        navigation: Option<SubfolderExpansionAdoption>,
    ) {
        if snapshot.file_type_visibility != self.settings.file_type_visibility {
            self.start_subfolder_expansion_scan_roots_owned(
                snapshot.root,
                snapshot.roots,
                navigation,
            );
            return;
        }
        // Scan completion, confirmation and reprepare keep the original accepted owner.
        // Only the input admission may retire competing navigation requests.
        if let Some(pending) = self.subfolder_expansion_install_pending.take() {
            pending.cancel();
        }
        self.subfolder_expansion_progress =
            Some(SubfolderExpansionProgress::from_diag(&snapshot.diag, None));
        self.address = subfolder_expansion_view_label(
            "サブ展開準備中",
            &snapshot.root,
            &snapshot.roots,
            Some(&snapshot.scan_filter),
        );
        let destination_view =
            self.favorite_view_state_for_path(&subfolder_expansion_synthetic_path());
        let mut listing_settings = (*self.settings).clone();
        listing_settings.sort_order = destination_view.sort_order;
        let request = if crate::books::is_direct_book_folder(&self.book_root_path(), &snapshot.root)
        {
            crate::rating_sort::ListingOrderRequest::Standard(crate::settings::SortOrder::Numeric)
        } else {
            without_lazy_metric_request(crate::rating_sort::ListingOrderRequest::from_settings(
                &listing_settings,
            ))
        };
        let options = SubfolderExpansionPrepareOptions {
            request,
            rating_write_generation: self.rating_session_write_generation,
            order: self.settings.subfolder_expansion_order,
            display_order: destination_view.grid_display_order,
            load_ratings: self.rating_db.is_some(),
            load_tags: self.tags_db.is_some(),
            load_local_adjust: self.local_adjust_db.is_some(),
            page_edit_availability: super::page_edit_snapshot::PageEditAvailability::for_app(self),
            page_edit_revision: self.page_edit_revision,
            load_video_pins: self.video_pin_db.is_some(),
            folder_pin_db: self.folder_thumb_pin_db.clone(),
            removed_paths: navigation
                .as_ref()
                .map(|owned| owned.removed_paths.clone())
                .unwrap_or_else(|| self.subfolder_expansion_removed_paths.clone()),
            reused_metadata,
        };
        match spawn_subfolder_expansion_prepare(snapshot, show_toast, options) {
            Ok(mut pending) => {
                pending.navigation = navigation;
                self.subfolder_expansion_install_pending = Some(Box::new(pending));
            }
            Err(message) => {
                self.subfolder_expansion_progress = None;
                self.show_feedback_warning(message);
            }
        }
    }

    fn current_subfolder_metadata_for_resort(&self) -> Option<ReusedSubfolderMetadata> {
        if !self.items_are_subfolder_expansion_view {
            return None;
        }

        let ratings_by_path = self
            .rating_cache
            .iter()
            .filter_map(|(&idx, &stars)| {
                if stars == 0 {
                    return None;
                }
                let item = self.items.get(idx)?;
                let path = item.drag_source_path().or_else(|| item.container_path())?;
                Some((crate::adjustment_db::normalize_path(path), stars))
            })
            .collect();
        let tags_by_path = self
            .tags_cache
            .iter()
            .filter(|(_, tags)| !tags.is_empty())
            .map(|(key, tags)| (key.clone(), tags.clone()))
            .collect();
        let local_adjust_paths = self
            .local_adjust_pages
            .iter()
            .filter_map(|&idx| match self.items.get(idx)? {
                GridItem::Image(path) | GridItem::Video(path) => {
                    Some(crate::adjustment_db::normalize_path(path))
                }
                _ => None,
            })
            .collect();

        Some(ReusedSubfolderMetadata {
            ratings_by_path,
            tags_by_path,
            local_adjust_paths,
        })
    }

    pub(crate) fn reinstall_subfolder_expansion_snapshot(&mut self) -> bool {
        self.reinstall_subfolder_expansion_snapshot_with_purpose(SubfolderInstallPurpose::New)
    }

    pub(crate) fn resort_subfolder_expansion_snapshot(&mut self) -> bool {
        let purpose = if self.stack_mode_requested {
            // Provisional rows have an automatic cursor of their own. Preserve the
            // current request's target (including explicit Clear/None) across supersession.
            let (target, origin) =
                if let Some(request) = self.pending_subfolder_stack_selection_request() {
                    request
                } else if let Some(SubfolderInstallPurpose::SortRefreshStack { target, origin }) =
                    self.pending_subfolder_stack_sort_purpose()
                {
                    (target.clone(), *origin)
                } else {
                    (
                        self.current_selected_representative_path()
                            .map(crate::filename_stack_ui::StackSelectionTarget::MemberPath),
                        crate::filename_stack_ui::StackGroupingOrigin::ListingRefresh,
                    )
                };
            SubfolderInstallPurpose::SortRefreshStack { target, origin }
        } else {
            SubfolderInstallPurpose::New
        };
        self.reinstall_subfolder_expansion_snapshot_with_purpose(purpose)
    }

    pub(crate) fn subfolder_stack_sort_adoption_pending(&self) -> bool {
        self.pending_subfolder_stack_sort_purpose().is_some()
    }

    fn pending_subfolder_stack_sort_purpose(&self) -> Option<&SubfolderInstallPurpose> {
        // Keep the previous grouping attached to its unchanged source until the sort
        // adopts or is cancelled. Publishing it now would invalidate the sort's Row
        // proof; cancelling it now would lose the old grouping when the sort is cancelled.
        [
            self.subfolder_expansion_pending
                .as_ref()
                .and_then(|p| p.navigation.as_ref()),
            self.subfolder_expansion_confirm_pending
                .as_ref()
                .and_then(|p| p.navigation.as_ref()),
            self.subfolder_expansion_install_pending
                .as_ref()
                .and_then(|p| p.navigation.as_ref()),
        ]
        .into_iter()
        .flatten()
        .find(|owned| {
            matches!(
                owned.purpose,
                SubfolderInstallPurpose::SortRefreshStack { .. }
            ) && self.main_list_navigation_is_current(&owned.navigation)
        })
        .map(|owned| &owned.purpose)
    }

    fn reinstall_subfolder_expansion_snapshot_with_purpose(
        &mut self,
        purpose: SubfolderInstallPurpose,
    ) -> bool {
        let Some(snapshot) = self.subfolder_expansion_snapshot.as_deref().cloned() else {
            return false;
        };
        let reused_metadata = self.current_subfolder_metadata_for_resort();
        self.start_subfolder_expansion_prepare_with_metadata(
            snapshot,
            false,
            reused_metadata,
            purpose,
        );
        true
    }

    pub(crate) fn remove_paths_from_subfolder_expansion_snapshot(&mut self, paths: &[PathBuf]) {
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

        self.subfolder_expansion_removed_paths
            .extend(removed.iter().cloned());

        let mut active_changed = false;
        if let Some(snapshot) = self.subfolder_expansion_snapshot.as_mut() {
            // prepare worker が同じ Arc を保持中なら Arc::make_mut は数百万件を UI
            // スレッドで複製する。tombstone だけを残し、共有が無い時だけ compact する。
            if Arc::strong_count(&snapshot.entries) == 1 {
                active_changed = remove_paths_from_snapshot(snapshot, &removed);
            }
        }
        if active_changed {
            self.subfolder_expansion_diag = self
                .subfolder_expansion_snapshot
                .as_ref()
                .map(|s| s.diag.clone());
        }
        if let Some(confirm) = self.subfolder_expansion_confirm_pending.as_mut() {
            remove_paths_from_snapshot(&mut confirm.snapshot, &removed);
        }
        if self.subfolder_expansion_install_pending.is_some() {
            if let Some(pending) = self.subfolder_expansion_install_pending.take() {
                pending.cancel();
            }
            if let Some(snapshot) = self.subfolder_expansion_snapshot.as_deref().cloned() {
                self.start_subfolder_expansion_prepare(snapshot, false);
            }
        }
    }

    fn has_subfolder_expansion_restore_for_synthetic_path(&self, path: Option<&Path>) -> bool {
        let Some(path) = path else {
            return false;
        };
        if !crate::folder_tree::path_eq(path, &subfolder_expansion_synthetic_path()) {
            return false;
        }
        self.subfolder_expansion_snapshot.is_some()
            || self.subfolder_expansion_root.is_some()
            || self.subfolder_expansion_saved_folder.is_some()
    }

    pub(crate) fn subfolder_expansion_restore_for_synthetic_path(
        &self,
        path: Option<&Path>,
    ) -> Option<SubfolderExpansionRestoreState> {
        if !self.has_subfolder_expansion_restore_for_synthetic_path(path) {
            return None;
        }
        Some(SubfolderExpansionRestoreState {
            root: self.subfolder_expansion_root.clone(),
            roots: self.subfolder_expansion_roots.clone(),
            saved_folder: self.subfolder_expansion_saved_folder.clone(),
            snapshot: self.subfolder_expansion_snapshot.as_deref().cloned(),
            removed_paths: self.subfolder_expansion_removed_paths.clone(),
        })
    }

    pub(crate) fn take_subfolder_expansion_restore_for_synthetic_path(
        &mut self,
        path: Option<&Path>,
    ) -> Option<SubfolderExpansionRestoreState> {
        if !self.has_subfolder_expansion_restore_for_synthetic_path(path) {
            return None;
        }
        Some(SubfolderExpansionRestoreState {
            root: self.subfolder_expansion_root.clone(),
            roots: self.subfolder_expansion_roots.clone(),
            saved_folder: self.subfolder_expansion_saved_folder.clone(),
            snapshot: self
                .subfolder_expansion_snapshot
                .take()
                .map(|snapshot| *snapshot),
            removed_paths: std::mem::take(&mut self.subfolder_expansion_removed_paths),
        })
    }

    pub(crate) fn restore_subfolder_expansion_navigation(
        &mut self,
        target: PathBuf,
        navigation: MainListNavigation,
    ) -> bool {
        if !crate::folder_tree::path_eq(&target, &subfolder_expansion_synthetic_path()) {
            return false;
        }
        let state = self
            .folder_nav_subfolder_restore
            .as_deref()
            .cloned()
            .unwrap_or_else(|| SubfolderExpansionRestoreState {
                root: self.subfolder_expansion_root.clone(),
                roots: self.subfolder_expansion_roots.clone(),
                saved_folder: self.subfolder_expansion_saved_folder.clone(),
                snapshot: self.subfolder_expansion_snapshot.as_deref().cloned(),
                removed_paths: self.subfolder_expansion_removed_paths.clone(),
            });
        self.restore_subfolder_expansion_navigation_with_state(state, navigation)
    }

    /// Complete entrance state is an explicit native prepare argument, independent of the last
    /// expansion's compatibility restore slot. The common navigation owns its adoption lifetime.
    pub(crate) fn restore_subfolder_expansion_navigation_with_state(
        &mut self,
        state: SubfolderExpansionRestoreState,
        navigation: MainListNavigation,
    ) -> bool {
        if !self.main_list_navigation_is_current(&navigation) {
            return false;
        }
        let root = state.root.clone().or_else(|| state.saved_folder.clone());
        if state.snapshot.is_none() && root.is_none() {
            return false;
        }
        self.retire_replaced_main_list_requests_with_startup_intent(
            Some(super::MainListRequestOwner::Subfolder),
            matches!(
                navigation.history,
                MainHistoryOperation::Direct(_) | MainHistoryOperation::Replay(_)
            ),
        );
        self.cancel_pending_folder_nav();
        let owned = Some(SubfolderExpansionAdoption {
            purpose: SubfolderInstallPurpose::Return,
            navigation,
            removed_paths: state.removed_paths,
        });
        if let Some(snapshot) = state.snapshot {
            self.start_subfolder_expansion_prepare_owned(snapshot, false, None, owned);
            true
        } else if let Some(root) = root {
            let roots = if state.roots.is_empty() {
                vec![root.clone()]
            } else {
                state.roots
            };
            self.start_subfolder_expansion_scan_roots_owned(root, roots, owned);
            true
        } else {
            false
        }
    }

    pub(crate) fn restore_subfolder_expansion_for_synthetic_path_with_state(
        &mut self,
        path: &Path,
        state: Option<SubfolderExpansionRestoreState>,
    ) -> bool {
        if !crate::folder_tree::path_eq(path, &subfolder_expansion_synthetic_path()) {
            return false;
        }
        if let Some(state) = state {
            let owned = self.capture_subfolder_expansion_adoption(
                MainHistoryOperation::Restore { route: None },
                SubfolderInstallPurpose::Return,
                state.removed_paths,
                if state.snapshot.is_some() {
                    MainListSourceProof::Row
                } else {
                    self.copied_destination_source_proof()
                },
                super::AutoAspectResetCause::Navigation,
            );
            if let Some(snapshot) = state.snapshot {
                self.start_subfolder_expansion_prepare_owned(snapshot, false, None, owned);
                return true;
            }
            if let Some(root) = state.root.or(state.saved_folder) {
                let roots = if state.roots.is_empty() {
                    vec![root.clone()]
                } else {
                    state.roots
                };
                self.start_subfolder_expansion_scan_roots_owned(root, roots, owned);
                return true;
            }
        }
        self.restore_subfolder_expansion_for_synthetic_path_with_cause(
            path,
            super::AutoAspectResetCause::Navigation,
        )
    }

    pub(crate) fn restore_subfolder_expansion_for_synthetic_path_with_cause(
        &mut self,
        path: &Path,
        cause: super::AutoAspectResetCause,
    ) -> bool {
        if !crate::folder_tree::path_eq(path, &subfolder_expansion_synthetic_path()) {
            return false;
        }
        if let Some(snapshot) = self.subfolder_expansion_snapshot.as_deref().cloned() {
            let owned = self.capture_subfolder_expansion_adoption(
                MainHistoryOperation::Restore { route: None },
                SubfolderInstallPurpose::Return,
                self.subfolder_expansion_removed_paths.clone(),
                MainListSourceProof::Row,
                cause,
            );
            self.start_subfolder_expansion_prepare_owned(snapshot, false, None, owned);
            return true;
        }
        if let Some(root) = self
            .subfolder_expansion_root
            .clone()
            .or_else(|| self.subfolder_expansion_saved_folder.clone())
        {
            let roots = if self.subfolder_expansion_roots.is_empty() {
                vec![root.clone()]
            } else {
                self.subfolder_expansion_roots.clone()
            };
            let navigation = self.capture_subfolder_expansion_adoption(
                MainHistoryOperation::Restore { route: None },
                SubfolderInstallPurpose::Return,
                self.subfolder_expansion_removed_paths.clone(),
                self.copied_destination_source_proof(),
                cause,
            );
            self.start_subfolder_expansion_scan_roots_owned(root, roots, navigation);
            return true;
        }
        self.show_feedback_warning("サブ展開ビューを復元できませんでした".into());
        true
    }

    #[cfg(test)]
    fn install_prepared_subfolder_expansion(
        &mut self,
        prepared: PreparedSubfolderExpansion,
        ctx: Option<&egui::Context>,
    ) {
        self.install_prepared_subfolder_expansion_owned(prepared, ctx, None);
    }

    fn install_prepared_subfolder_expansion_owned(
        &mut self,
        prepared: PreparedSubfolderExpansion,
        ctx: Option<&egui::Context>,
        navigation: Option<SubfolderExpansionAdoption>,
    ) {
        if navigation
            .as_ref()
            .is_some_and(|owned| !self.main_list_navigation_is_current(&owned.navigation))
        {
            return;
        }
        if prepared.snapshot.file_type_visibility != self.settings.file_type_visibility {
            self.start_subfolder_expansion_scan_roots_owned(
                prepared.snapshot.root,
                prepared.snapshot.roots,
                navigation,
            );
            return;
        }
        if prepared.page_edit_revision != self.page_edit_revision
            || prepared
                .metadata
                .page_edits
                .as_ref()
                .and_then(|(snapshot, _)| snapshot.stamp)
                .is_none_or(|stamp| !crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(stamp))
        {
            self.start_subfolder_expansion_prepare_owned(
                prepared.snapshot,
                prepared.show_toast,
                None,
                navigation,
            );
            return;
        }
        let token = match self.prepare_visible_install(
            &subfolder_expansion_synthetic_path(),
            &prepared.items,
            None,
        ) {
            Ok(token) => token,
            Err(reason) => {
                self.show_open_admission_refusal(reason);
                return;
            }
        };
        if let Some(owned) = navigation {
            let purpose = owned.purpose.clone();
            let destination = self.main_list_requested_destination(
                &owned.navigation,
                FolderNavHistoryTarget::Path(subfolder_expansion_synthetic_path()),
                None,
            );
            let Some(adoption) = self.prepare_main_list_adoption(owned.navigation, destination)
            else {
                return;
            };
            let boundary_plan = self.physical_main_list_boundary_plan(&token);
            let adopted =
                self.adopt_main_list_navigation(adoption, boundary_plan, |app, boundary| {
                    app.folder_nav_subfolder_restore = None;
                    app.subfolder_expansion_removed_paths = owned.removed_paths;
                    app.cancel_stack_script_pending();
                    app.stack_mode_requested = false;
                    app.stack_view = None;
                    app.stack_return_state = None;
                    app.stack_showing_flat = false;
                    app.install_prepared_subfolder_expansion_memory(
                        prepared,
                        ctx,
                        token.with_install_boundary(boundary),
                        owned.purpose,
                    )
                });
            if adopted && let SubfolderInstallPurpose::SortRefreshStack { target, origin } = purpose
            {
                self.start_subfolder_stack_grouping_with_origin(
                    target,
                    crate::app::StartupListIntent::InternalInstall,
                    origin,
                );
            }
        } else {
            let hydration = self.install_prepared_subfolder_expansion_memory(
                prepared,
                ctx,
                token,
                SubfolderInstallPurpose::New,
            );
            self.hydrate_installed_main_list(hydration);
        }
    }

    fn install_prepared_subfolder_expansion_memory(
        &mut self,
        prepared: PreparedSubfolderExpansion,
        ctx: Option<&egui::Context>,
        token: PreparedVisibleInstall,
        purpose: SubfolderInstallPurpose,
    ) -> MainListHydration {
        self.capture_main_list_restore_cursor();
        self.save_departing_session_grid_positions();
        self.retire_rating_navigation_owner();
        let install_t0 = Instant::now();
        let perf_on = crate::perf::is_enabled();
        let seq = self.input_seq;
        let PreparedSubfolderExpansion {
            snapshot,
            show_toast,
            items,
            image_metas,
            video_items,
            metadata,
            page_edit_revision: _,
            rating_write_generation,
        } = prepared;
        let entry_count = items.len();
        if perf_on {
            crate::perf::event(
                "subfolder",
                "install_begin",
                None,
                seq,
                &[
                    ("items", serde_json::Value::from(entry_count)),
                    ("roots", serde_json::Value::from(snapshot.roots.len())),
                    ("show_toast", serde_json::Value::from(show_toast)),
                ],
            );
        }
        let root = snapshot.root.clone();
        let roots = snapshot.roots.clone();
        let scan_filter = snapshot.scan_filter.clone();
        let diag = snapshot.diag.clone();
        let video_thumb_overrides = snapshot.video_thumb_overrides.clone();
        self.video_thumb_overrides.clear();
        self.video_thumb_overrides.extend(video_thumb_overrides);

        let item_count = items.len();
        let start_loading_t0 = Instant::now();
        let local_search = ctx.and_then(|_| self.capture_local_search_replay());
        let mut hydration = self.install_loading_items_inner(
            subfolder_expansion_synthetic_path(),
            items,
            image_metas,
            HashSet::new(),
            video_items,
            None,
            Some(metadata),
            None,
            None,
            None,
            None,
            VisibleInstallAuthority::Projection {
                recipe: super::book_materialization::ProjectionRecipe::ExtractedResult(
                    super::book_materialization::ExtractedSurface::SubfolderExpansion,
                ),
            },
            token,
            None,
            crate::app::MainListFilterPolicy::Clear,
        );
        let position_key =
            super::top_level_grid_view::SubfolderExpansionPositionKey::new(&root, &roots);
        let position = (purpose == SubfolderInstallPurpose::Return)
            .then(|| {
                self.top_level_grid_view
                    .subfolder_expansion_position(&position_key)
                    .cloned()
            })
            .flatten();
        if let Some((continuation, _)) = hydration.as_mut() {
            continuation.auto_aspect_seed =
                position.as_ref().and_then(|position| position.aspect_seed);
        }
        if let Some(generation) = rating_write_generation {
            self.overlay_rating_session_writes_since(generation);
            self.rebuild_visible_indices_after_rating_publication();
        }
        if matches!(
            snapshot.stack_rating_source,
            crate::filename_stack_ui::StackRatingSource::ReadFailed
        ) {
            self.show_feedback_warning("評価順を読み込めなかったため名前順で表示しました".into());
        }
        if perf_on {
            crate::perf::event(
                "subfolder",
                "install_start_loading",
                None,
                seq,
                &[
                    (
                        "ms",
                        serde_json::Value::from(start_loading_t0.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("items", serde_json::Value::from(item_count)),
                ],
            );
        }
        let state_t0 = Instant::now();
        self.items_are_subfolder_expansion_view = true;
        self.top_level_grid_view
            .replace_surface(super::top_level_grid_view::TopLevelGridSurface::SubfolderExpansion);
        self.subfolder_expansion_root = Some(root.clone());
        self.subfolder_expansion_roots = roots.clone();
        self.subfolder_expansion_saved_folder = Some(root.clone());
        self.subfolder_expansion_snapshot = Some(Box::new(snapshot));
        self.subfolder_expansion_progress = None;
        self.subfolder_expansion_diag = Some(diag.clone());
        self.address =
            subfolder_expansion_view_label("サブ展開", &root, &roots, Some(&scan_filter));
        if let (Some(ctx), Some(replay)) = (ctx, local_search) {
            self.apply_local_search_replay(ctx, replay);
        }
        if perf_on {
            crate::perf::event(
                "subfolder",
                "install_state",
                None,
                seq,
                &[(
                    "ms",
                    serde_json::Value::from(state_t0.elapsed().as_secs_f64() * 1000.0),
                )],
            );
        }
        let restored = position
            .as_ref()
            .and_then(|position| position.selected_key.as_deref())
            .and_then(|key| {
                self.visible_indices
                    .iter()
                    .copied()
                    .find(|&index| self.rating_path_key(index).as_deref() == Some(key))
            });
        if restored.is_some() {
            self.grid_scroll
                .set_position(position.as_ref().unwrap().scroll_offset_y);
        }
        let selected = restored.or_else(|| self.visible_indices.first().copied());
        self.move_grid_cursor(selected, crate::app::GridCursorIntent::Automatic);
        self.grid_scroll.set_reveal_requested(selected.is_some());
        if perf_on {
            crate::perf::event(
                "subfolder",
                "install_end",
                None,
                seq,
                &[
                    (
                        "ms",
                        serde_json::Value::from(install_t0.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("items", serde_json::Value::from(item_count)),
                ],
            );
        }

        let skipped = diag.read_dir_errors
            + diag.entry_errors
            + diag.file_type_errors
            + diag.metadata_errors
            + diag.depth_limit_hits;
        if !show_toast {
            return hydration;
        }
        if skipped > 0 {
            self.show_feedback_warning(format!(
                "サブ展開: {item_count}件 (読めなかった項目 {skipped}件)"
            ));
        } else if roots.len() > 1 {
            self.show_feedback_toast(format!(
                "サブ展開: {item_count}件 ({}フォルダ)",
                roots.len()
            ));
        } else {
            self.show_feedback_toast(format!("サブ展開: {item_count}件"));
        }
        hydration
    }

    pub(crate) fn render_subfolder_expansion_install_overlay(&mut self, ctx: &egui::Context) {
        if self.subfolder_expansion_pending.is_some() {
            let progress = self
                .subfolder_expansion_progress
                .clone()
                .unwrap_or_default();
            let current_dir = progress
                .current_dir
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned());
            let mut cancel = false;
            steady_modal(ctx, egui::Id::unique("subfolder_expansion_scan_modal")).show(ctx, |ui| {
                ui.set_min_width(460.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.heading("サブフォルダを走査中...");
                });
                ui.add_space(6.0);
                ui.label(format!("表示項目: {} 件", progress.items_found));
                ui.label(format!("確認済みフォルダ: {} 件", progress.dirs_scanned));
                if let Some(current_dir) = current_dir.as_deref() {
                    ui.label("現在のフォルダ:").on_hover_text(current_dir);
                    ui.add(
                        egui::Label::new(
                            std::path::Path::new(current_dir)
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or(current_dir),
                        )
                        .truncate(),
                    )
                    .on_hover_text(current_dir);
                }
                ui.add_space(8.0);
                if ui.button("中止").clicked() {
                    cancel = true;
                }
            });
            if cancel {
                self.cancel_subfolder_expansion_pending();
                if let Some(current) = self.current_folder.clone() {
                    self.address = self
                        .book_address_label_for_path(&current)
                        .unwrap_or_else(|| current.to_string_lossy().to_string());
                }
                self.show_feedback_toast("サブ展開をキャンセルしました".into());
            }
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }

        if let Some(confirm) = self.subfolder_expansion_confirm_pending.as_ref() {
            let item_count = confirm.snapshot.entries.len();
            let mut proceed = false;
            let mut cancel = false;
            steady_modal(ctx, egui::Id::unique("subfolder_expansion_confirm")).show(ctx, |ui| {
                ui.set_min_width(420.0);
                ui.heading("大量の項目をサブ展開");
                ui.add_space(8.0);
                ui.label(format!("{item_count} 件の表示項目が見つかりました。"));
                ui.label("一覧の準備には時間がかかることがあります。");
                ui.label("準備中は「中止」以外の操作はできません。");
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("続ける").clicked() {
                        proceed = true;
                    }
                    if ui.button("キャンセル").clicked() {
                        cancel = true;
                    }
                });
            });
            if proceed {
                if let Some(confirm) = self.subfolder_expansion_confirm_pending.take() {
                    self.start_subfolder_expansion_prepare_owned(
                        confirm.snapshot,
                        confirm.show_toast,
                        None,
                        confirm.navigation,
                    );
                }
            } else if cancel {
                self.subfolder_expansion_confirm_pending = None;
                self.subfolder_expansion_progress = None;
                if let Some(current) = self.current_folder.clone() {
                    self.address = self
                        .book_address_label_for_path(&current)
                        .unwrap_or_else(|| current.to_string_lossy().to_string());
                }
                self.show_feedback_toast("サブ展開をキャンセルしました".into());
            }
            return;
        }

        let Some(pending) = self.subfolder_expansion_install_pending.as_ref() else {
            return;
        };
        let progress = pending.progress.clone();
        let mut cancel = false;
        steady_modal(ctx, egui::Id::unique("subfolder_expansion_install_modal")).show(ctx, |ui| {
            // 数百万件の進捗でも件数行が折り返されない幅を確保する。
            ui.set_min_width(460.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.heading("サブ展開の表示を準備中...");
            });
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(format!(
                    "{}: {} / {} 件",
                    progress.phase.label(),
                    progress.completed,
                    progress.total
                ))
                .wrap_mode(egui::TextWrapMode::Extend),
            );
            ui.add_space(8.0);
            if ui.button("中止").clicked() {
                cancel = true;
            }
        });
        if cancel {
            if let Some(pending) = self.subfolder_expansion_install_pending.take() {
                pending.cancel();
            }
            self.subfolder_expansion_progress = None;
            if self.items_are_subfolder_expansion_view {
                if let (Some(root), roots) = (
                    self.subfolder_expansion_root.clone(),
                    self.subfolder_expansion_roots.clone(),
                ) {
                    let scan_filter = self
                        .subfolder_expansion_snapshot
                        .as_ref()
                        .map(|snapshot| &snapshot.scan_filter);
                    self.address =
                        subfolder_expansion_view_label("サブ展開", &root, &roots, scan_filter);
                }
            } else if let Some(current) = self.current_folder.clone() {
                self.address = self
                    .book_address_label_for_path(&current)
                    .unwrap_or_else(|| current.to_string_lossy().to_string());
            }
            self.show_feedback_warning("サブ展開の表示準備を中止しました".into());
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    #[cfg(test)]
    pub(crate) fn finish_subfolder_expansion_prepare_for_test(&mut self) {
        loop {
            let event = {
                let Some(pending) = self.subfolder_expansion_install_pending.as_ref() else {
                    return;
                };
                pending.rx.recv_timeout(Duration::from_secs(5))
            };
            match event {
                Ok(SubfolderExpansionPrepareEvent::Progress(progress)) => {
                    if let Some(pending) = self.subfolder_expansion_install_pending.as_mut() {
                        pending.progress = progress;
                    }
                }
                Ok(SubfolderExpansionPrepareEvent::Done(prepared)) => {
                    let pending = self
                        .subfolder_expansion_install_pending
                        .take()
                        .expect("owned prepare reply");
                    self.install_prepared_subfolder_expansion_owned(
                        *prepared,
                        None,
                        pending.navigation,
                    );
                    return;
                }
                Ok(SubfolderExpansionPrepareEvent::Cancelled) => {
                    self.subfolder_expansion_install_pending = None;
                    return;
                }
                Ok(SubfolderExpansionPrepareEvent::Error(message)) => panic!("{message}"),
                Err(error) => panic!("subfolder prepare did not finish: {error}"),
            }
        }
    }
}

fn subfolder_expansion_view_label(
    prefix: &str,
    root: &Path,
    roots: &[PathBuf],
    scan_filter: Option<&SubfolderExpansionScanFilter>,
) -> String {
    let mut label = if roots.len() > 1 {
        format!("{prefix}: {} ({}フォルダ)", root.display(), roots.len())
    } else {
        format!("{prefix}: {}", root.display())
    };
    if let Some(summary) = scan_filter.and_then(SubfolderExpansionScanFilter::active_summary) {
        label.push_str(&format!(" [{}]", summary));
    }
    label
}

fn expansion_roots_eq(a: &[PathBuf], b: &[PathBuf]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(left, right)| crate::folder_tree::path_eq(left, right))
}

fn remove_paths_from_snapshot(
    snapshot: &mut SubfolderExpansionSnapshot,
    removed: &HashSet<String>,
) -> bool {
    let before = snapshot.entries.len();
    Arc::make_mut(&mut snapshot.entries)
        .retain(|entry| !removed.contains(&crate::path_key::normalize_keep_drive(&entry.path)));
    snapshot
        .video_thumb_overrides
        .retain(|video_key, image_path| {
            !removed.contains(video_key)
                && !removed.contains(&crate::path_key::normalize_keep_drive(image_path))
        });
    let changed = snapshot.entries.len() != before;
    if changed {
        snapshot.diag.items_found = snapshot.entries.len();
    }
    changed
}

#[cfg(test)]
mod tests {

    #[test]
    fn shuffle_subfolder_producer_uses_paths_and_retains_folder_grouping() {
        use crate::settings::{GridDisplayOrder, SubfolderExpansionOrder};
        let root = PathBuf::from("c:/root");
        let entries = ["b/same.jpg", "a/other.jpg", "a/same.jpg", "b/other.jpg"].map(|name| {
            SubfolderExpansionEntry {
                path: root.join(name),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 0,
                file_size: 1,
            }
        });
        let request = crate::rating_sort::ListingOrderRequest::Shuffle { seed: 65 };
        for grouping in [
            SubfolderExpansionOrder::Flat,
            SubfolderExpansionOrder::FolderGrouped,
        ] {
            let actual = sorted_entry_indices_for_request(
                &entries,
                request,
                None,
                grouping,
                &GridDisplayOrder::default(),
                &root,
                None,
                None,
                2,
            )
            .unwrap();
            let mut expected: Vec<_> = (0..entries.len()).collect();
            expected.sort_by_key(|&idx| {
                let path = &entries[idx].path;
                let parent = if grouping == SubfolderExpansionOrder::FolderGrouped {
                    path.parent()
                } else {
                    None
                };
                (
                    parent,
                    crate::slideshow_shuffle::path_rank(
                        65,
                        &crate::adjustment_db::normalize_path(path),
                    ),
                )
            });
            assert_eq!(actual, expected);
        }
    }

    use super::*;

    fn pending_stack_followup_fixture() -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("stack-followup-1045");
        let mut entries = Vec::new();
        // The default trailing-number rule needs two distinct keys in each parent.
        // Keep the added singletons older than both members of their parent's stack.
        for (relative, mtime) in [
            ("B/a_1.png", 10),
            ("B/a_2.png", 40),
            ("B/c_1.png", 5),
            ("A/z_1.png", 30),
            ("A/z_2.png", 20),
            ("A/y_1.png", 15),
        ] {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            image::RgbaImage::new(1, 1).save(&path).unwrap();
            entries.push(SubfolderExpansionEntry {
                path,
                kind: SubfolderExpansionEntryKind::Image,
                mtime,
                file_size: 1,
            });
        }
        app.settings.sort_order = crate::settings::SortOrder::FileName;
        app.settings.subfolder_expansion_order = crate::settings::SubfolderExpansionOrder::Flat;
        app.settings.stack_script_enabled = false;
        let snapshot = SubfolderExpansionSnapshot {
            file_type_visibility: app.settings.file_type_visibility.clone(),
            root: root.clone(),
            roots: vec![root],
            scan_filter: Default::default(),
            entries: Arc::new(entries),
            video_thumb_overrides: Default::default(),
            diag: Default::default(),
            stack_rating_source: Default::default(),
            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
        };
        app.start_subfolder_expansion_prepare(snapshot, false);
        app.finish_subfolder_expansion_prepare_for_test();
        finish_list_hydration_for_test(&mut app);
        app.toggle_stack_mode();
        assert!(app.stack_script_pending.is_some());
        app
    }

    fn stack_followup_fixture() -> crate::app::AppTestEnvForTest {
        let mut app = pending_stack_followup_fixture();
        finish_followup_stack(&mut app);
        let view = app.stack_view.as_ref().unwrap();
        // Single-image groups remain in groups, but materialize as ordinary Image cells.
        assert_eq!(view.groups.len(), 4);
        assert_eq!(
            view.groups.iter().filter(|group| group.is_stack()).count(),
            2
        );
        assert_eq!(app.stack_active_rule.as_deref(), Some("末尾連番"));
        assert_eq!(
            app.items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["a", "c_1.png", "y_1.png", "z"]
        );
        app
    }

    fn finish_followup_stack(app: &mut App) {
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.stack_script_pending.is_some() || app.sidecar_restore_active() {
            assert!(Instant::now() < deadline, "stack followup did not settle");
            app.poll_sidecar_restore(&ctx);
            if !app.sidecar_restore_active() {
                app.poll_stack_script(&ctx);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(app.stack_mode_requested);
        assert!(app.stack_view.is_some());
    }

    fn followup_flat_paths(app: &App) -> Vec<PathBuf> {
        app.stack_view
            .as_ref()
            .unwrap()
            .materialize_flat()
            .0
            .iter()
            .map(|item| item.drag_source_path().unwrap().to_path_buf())
            .collect()
    }

    fn take_followup_prepared(
        app: &mut App,
    ) -> (
        PreparedSubfolderExpansion,
        Option<SubfolderExpansionAdoption>,
    ) {
        let pending = app.subfolder_expansion_install_pending.take().unwrap();
        loop {
            match pending.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                SubfolderExpansionPrepareEvent::Progress(_) => {}
                SubfolderExpansionPrepareEvent::Done(prepared) => {
                    return (*prepared, pending.navigation);
                }
                _ => panic!("sort preparation did not complete"),
            }
        }
    }

    #[test]
    fn stack_followup_1045_by_folder_sort_rebuilds_stack_and_selection() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = stack_followup_fixture();
        let root = app.subfolder_expansion_root.clone().unwrap();
        let selected_path = root.join("B/a_1.png");
        let selected = app
            .stack_view
            .as_ref()
            .unwrap()
            .aggregated_index_for_member_path(&selected_path)
            .unwrap();
        app.move_grid_cursor(Some(selected), crate::app::GridCursorIntent::Automatic);
        app.settings.subfolder_expansion_order =
            crate::settings::SubfolderExpansionOrder::FolderGrouped;
        app.apply_sort_change_reload();
        app.finish_subfolder_expansion_prepare_for_test();
        assert!(app.stack_mode_requested);
        assert!(app.stack_view.is_none(), "old grouping must be retired");
        finish_followup_stack(&mut app);
        assert_eq!(
            followup_flat_paths(&app),
            [
                root.join("A/y_1.png"),
                root.join("A/z_1.png"),
                root.join("A/z_2.png"),
                root.join("B/a_1.png"),
                root.join("B/a_2.png"),
                root.join("B/c_1.png"),
            ]
        );
        assert_eq!(
            app.selected,
            app.stack_view
                .as_ref()
                .unwrap()
                .aggregated_index_for_member_path(&selected_path)
        );
        assert_eq!(app.selected, Some(2));
    }

    fn assert_repeated_sort_selection(
        explicit: Option<crate::filename_stack_ui::StackSelectionTarget>,
    ) {
        use crate::filename_stack_ui::StackSelectionTarget;
        let mut app = stack_followup_fixture();
        let root = app.subfolder_expansion_root.clone().unwrap();
        let original = root.join("B/a_1.png");
        let selected = app
            .stack_view
            .as_ref()
            .unwrap()
            .aggregated_index_for_member_path(&original)
            .unwrap();
        app.move_grid_cursor(Some(selected), crate::app::GridCursorIntent::Automatic);
        app.settings.subfolder_expansion_order =
            crate::settings::SubfolderExpansionOrder::FolderGrouped;
        app.apply_sort_change_reload();
        app.finish_subfolder_expansion_prepare_for_test();
        finish_list_hydration_for_test(&mut app);
        assert!(app.stack_view.is_none());
        assert!(app.stack_script_pending.is_some());
        assert_eq!(
            app.items[app.selected.unwrap()].drag_source_path(),
            Some(root.join("A/y_1.png").as_path())
        );
        assert_eq!(
            app.stack_selection_target,
            Some(StackSelectionTarget::MemberPath(original.clone()))
        );

        let expected = match explicit {
            Some(StackSelectionTarget::MemberPath(relative)) => {
                let path = root.join(relative);
                let index = app
                    .items
                    .iter()
                    .position(|item| item.drag_source_path() == Some(path.as_path()))
                    .unwrap();
                app.move_grid_cursor(
                    Some(index),
                    crate::app::GridCursorIntent::Explicit(crate::app::GridCursorMove::Move),
                );
                Some(StackSelectionTarget::MemberPath(path))
            }
            Some(StackSelectionTarget::Clear) => {
                app.move_grid_cursor(
                    None,
                    crate::app::GridCursorIntent::Explicit(crate::app::GridCursorMove::Move),
                );
                Some(StackSelectionTarget::Clear)
            }
            None => Some(StackSelectionTarget::MemberPath(original)),
            Some(StackSelectionTarget::GroupKey(_)) => unreachable!(),
        };
        assert_eq!(app.stack_selection_target, expected);
        // A second sort arrives before the first regrouping has published any rows.
        app.settings.sort_order = crate::settings::SortOrder::DateDesc;
        app.apply_sort_change_reload();
        assert!(matches!(app.pending_subfolder_stack_sort_purpose(),
            Some(SubfolderInstallPurpose::SortRefreshStack { target, .. }) if target == &expected));
        app.finish_subfolder_expansion_prepare_for_test();
        finish_followup_stack(&mut app);
        assert_eq!(
            followup_flat_paths(&app),
            [
                root.join("A/z_1.png"),
                root.join("A/z_2.png"),
                root.join("A/y_1.png"),
                root.join("B/a_2.png"),
                root.join("B/a_1.png"),
                root.join("B/c_1.png"),
            ]
        );
        let selected = match expected.unwrap() {
            StackSelectionTarget::MemberPath(path) => {
                let index = app
                    .stack_view
                    .as_ref()
                    .unwrap()
                    .aggregated_index_for_member_path(&path);
                // Folder/date order: A/z stack, A/y image, B/a stack, B/c image.
                assert_eq!(
                    index,
                    Some(if path == root.join("B/a_1.png") { 2 } else { 0 })
                );
                index
            }
            StackSelectionTarget::Clear => None,
            StackSelectionTarget::GroupKey(_) => unreachable!(),
        };
        assert_eq!(app.selected, selected);
    }

    #[test]
    fn stack_followup_1045_repeated_sort_preserves_pending_selection() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        assert_repeated_sort_selection(None);
    }

    #[test]
    fn stack_followup_1045_repeated_sort_uses_explicit_cursor() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        assert_repeated_sort_selection(Some(
            crate::filename_stack_ui::StackSelectionTarget::MemberPath("A/z_2.png".into()),
        ));
    }

    #[test]
    fn stack_followup_1045_repeated_sort_preserves_explicit_clear() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        assert_repeated_sort_selection(Some(crate::filename_stack_ui::StackSelectionTarget::Clear));
    }

    #[test]
    fn stack_followup_1045_repeated_sort_prepare_preserves_owned_target() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = stack_followup_fixture();
        let root = app.subfolder_expansion_root.clone().unwrap();
        let path = root.join("B/a_1.png");
        let selected = app
            .stack_view
            .as_ref()
            .unwrap()
            .aggregated_index_for_member_path(&path)
            .unwrap();
        app.move_grid_cursor(Some(selected), crate::app::GridCursorIntent::Automatic);
        app.settings.subfolder_expansion_order =
            crate::settings::SubfolderExpansionOrder::FolderGrouped;
        app.apply_sort_change_reload();
        assert!(app.stack_script_pending.is_none());
        // An automatic cursor update must not replace the owned request's target.
        let other = app
            .stack_view
            .as_ref()
            .unwrap()
            .aggregated_index_for_member_path(&root.join("A/z_1.png"))
            .unwrap();
        app.move_grid_cursor(Some(other), crate::app::GridCursorIntent::Automatic);
        app.settings.sort_order = crate::settings::SortOrder::DateDesc;
        app.apply_sort_change_reload();
        app.finish_subfolder_expansion_prepare_for_test();
        finish_followup_stack(&mut app);
        assert_eq!(
            app.selected,
            app.stack_view
                .as_ref()
                .unwrap()
                .aggregated_index_for_member_path(&path)
        );
        assert_eq!(app.selected, Some(2));
    }

    #[test]
    fn stack_followup_1045_date_sort_rebuilds_stack_from_new_listing() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = stack_followup_fixture();
        let root = app.subfolder_expansion_root.clone().unwrap();
        app.settings.sort_order = crate::settings::SortOrder::DateDesc;
        app.apply_sort_change_reload();
        app.finish_subfolder_expansion_prepare_for_test();
        finish_followup_stack(&mut app);
        assert_eq!(
            followup_flat_paths(&app),
            [
                root.join("B/a_2.png"),
                root.join("B/a_1.png"),
                root.join("A/z_1.png"),
                root.join("A/z_2.png"),
                root.join("A/y_1.png"),
                root.join("B/c_1.png"),
            ]
        );
    }

    #[test]
    fn stack_followup_1045_off_replaces_pending_sort_without_restoring_stack() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = stack_followup_fixture();
        app.settings.sort_order = crate::settings::SortOrder::DateDesc;
        app.apply_sort_change_reload();
        let old_cancel = Arc::clone(
            &app.subfolder_expansion_install_pending
                .as_ref()
                .unwrap()
                .cancel,
        );
        // The prepare modal disables public UI admission. Exercise the existing OFF
        // transition directly to verify that a later OFF request owns the replacement.
        app.toggle_subfolder_stack_mode();
        assert!(old_cancel.load(Ordering::Relaxed));
        app.finish_subfolder_expansion_prepare_for_test();
        finish_list_hydration_for_test(&mut app);
        assert!(!app.stack_mode_requested);
        assert!(app.stack_view.is_none());
        assert!(app.stack_script_pending.is_none());
        assert_eq!(app.items.len(), 6);
    }

    #[test]
    fn stack_followup_1045_off_toggle_and_sort_while_off_do_not_group() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = stack_followup_fixture();
        app.toggle_stack_mode();
        app.finish_subfolder_expansion_prepare_for_test();
        finish_list_hydration_for_test(&mut app);
        assert!(!app.stack_mode_requested);
        assert!(app.stack_view.is_none());
        assert_eq!(app.items.len(), 6);
        app.settings.sort_order = crate::settings::SortOrder::DateDesc;
        app.apply_sort_change_reload();
        app.finish_subfolder_expansion_prepare_for_test();
        finish_list_hydration_for_test(&mut app);
        assert!(!app.stack_mode_requested);
        assert!(app.stack_view.is_none());
        assert!(app.stack_script_pending.is_none());
        assert_eq!(app.items.len(), 6);
    }

    #[test]
    fn stack_followup_1045_cancelled_sort_keeps_old_stack_and_drops_intent() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = stack_followup_fixture();
        let old_view = Arc::clone(app.stack_view.as_ref().unwrap());
        app.apply_sort_change_reload();
        app.cancel_subfolder_expansion_pending();
        assert!(Arc::ptr_eq(app.stack_view.as_ref().unwrap(), &old_view));
        assert!(app.subfolder_expansion_install_pending.is_none());
        // An ordinary reinstall must not inherit the cancelled sort's intent.
        assert!(app.reinstall_subfolder_expansion_snapshot());
        app.finish_subfolder_expansion_prepare_for_test();
        finish_list_hydration_for_test(&mut app);
        assert!(!app.stack_mode_requested);
        assert!(app.stack_script_pending.is_none());
        assert_eq!(app.items.len(), 6);
    }

    #[test]
    fn stack_followup_1045_folder_navigation_rejects_held_sort_completion() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = stack_followup_fixture();
        app.apply_sort_change_reload();
        let (prepared, owner) = take_followup_prepared(&mut app);
        assert!(owner.is_some());
        let other = app.tmp.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        app.load_folder_and_finish_for_test(other.clone());
        finish_list_hydration_for_test(&mut app);
        // Ordinary folder navigation keeps the user's stack toggle (released
        // behavior). The held sort completion must leave the navigated
        // folder's state exactly as navigation produced it.
        let stack_requested_after_navigation = app.stack_mode_requested;
        let stack_view_after_navigation = app.stack_view.clone();
        let stack_pending_after_navigation = app.stack_script_pending.is_some();
        let items_after_navigation = app.items.len();
        app.install_prepared_subfolder_expansion_owned(prepared, None, owner);
        assert_eq!(app.current_folder.as_deref(), Some(other.as_path()));
        assert_eq!(app.stack_mode_requested, stack_requested_after_navigation);
        match (&app.stack_view, &stack_view_after_navigation) {
            (None, None) => {}
            (Some(now), Some(before)) => assert!(Arc::ptr_eq(now, before)),
            _ => panic!("held sort completion changed the navigated stack view"),
        }
        assert_eq!(
            app.stack_script_pending.is_some(),
            stack_pending_after_navigation
        );
        assert_eq!(app.items.len(), items_after_navigation);
        assert!(app.subfolder_expansion_install_pending.is_none());
    }

    #[test]
    fn stack_followup_1045_reprepare_retains_sort_stack_intent() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = stack_followup_fixture();
        app.apply_sort_change_reload();
        let (prepared, owner) = take_followup_prepared(&mut app);
        app.page_edit_revision = app.page_edit_revision.wrapping_add(1);
        app.install_prepared_subfolder_expansion_owned(prepared, None, owner);
        assert!(app.subfolder_expansion_install_pending.is_some());
        app.finish_subfolder_expansion_prepare_for_test();
        finish_followup_stack(&mut app);
        assert_eq!(app.stack_view.as_ref().unwrap().groups.len(), 4);
        assert_eq!(app.items.len(), 4);
    }

    #[test]
    fn stack_followup_1045_sort_owns_adoption_until_install_or_cancel() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let ctx = egui::Context::default();
        for cancel_sort in [false, true] {
            let mut app = pending_stack_followup_fixture();
            let root = app.subfolder_expansion_root.clone().unwrap();
            let sequence = app.stack_request_sequence;
            app.settings.subfolder_expansion_order =
                crate::settings::SubfolderExpansionOrder::FolderGrouped;
            app.apply_sort_change_reload();
            assert!(app.subfolder_stack_sort_adoption_pending());
            // Stack polling precedes subfolder polling in the real update loop.
            app.poll_stack_script(&ctx);
            assert_eq!(app.stack_request_sequence, sequence);
            assert!(app.stack_script_pending.is_some());
            assert!(app.stack_view.is_none());
            if cancel_sort {
                app.cancel_subfolder_expansion_pending();
            } else {
                app.finish_subfolder_expansion_prepare_for_test();
            }
            assert!(!app.subfolder_stack_sort_adoption_pending());
            finish_followup_stack(&mut app);
            let expected = if cancel_sort {
                [
                    "B/a_1.png",
                    "B/a_2.png",
                    "B/c_1.png",
                    "A/y_1.png",
                    "A/z_1.png",
                    "A/z_2.png",
                ]
            } else {
                [
                    "A/y_1.png",
                    "A/z_1.png",
                    "A/z_2.png",
                    "B/a_1.png",
                    "B/a_2.png",
                    "B/c_1.png",
                ]
            };
            assert_eq!(
                followup_flat_paths(&app),
                expected.map(|path| root.join(path))
            );
        }
    }

    fn assert_subfolder_expansion_finishes_with_activity_gate(paused: bool) {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("activity-gate-subfolder");
        let child = root.join("child");
        std::fs::create_dir_all(&child).unwrap();
        let image = root.join("one.png");
        let nested_image = child.join("two.png");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(&nested_image, b"image").unwrap();
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.subfolder_expansion_max_depth = 1;
        app.current_folder = Some(root.clone());
        let quiet_threshold_ms = if paused { 0 } else { 60_000 };
        app.activity_gate = Arc::new(crate::activity_gate::ActivityGate::new(quiet_threshold_ms));
        if paused {
            app.activity_gate.set_paused(true);
        } else {
            app.activity_gate.bump();
        }
        assert!(!app.activity_gate.is_idle());

        app.start_subfolder_expansion_scan_roots(root.clone(), vec![root.clone()]);
        let pending = app
            .subfolder_expansion_pending
            .as_ref()
            .expect("normal App entry must start the scan");
        // Receive the real worker's terminal event without sleeps or frame polling.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match pending
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("foreground subfolder scan must finish while the activity gate is blocked")
            {
                SubfolderExpansionEvent::Progress(_) => {}
                SubfolderExpansionEvent::Done(result) => {
                    assert_eq!(result.root, root);
                    assert_eq!(result.diag.dirs_scanned, 2);
                    assert_eq!(result.entries.len(), 2);
                    assert!(result.entries.iter().any(|entry| entry.path == image));
                    assert!(
                        result
                            .entries
                            .iter()
                            .any(|entry| entry.path == nested_image)
                    );
                    break;
                }
                SubfolderExpansionEvent::Cancelled => panic!("subfolder scan was cancelled"),
            }
        }
        assert!(!app.activity_gate.is_idle());
        assert_eq!(app.activity_gate.is_paused(), paused);
    }

    #[test]
    fn subfolder_expansion_finishes_while_activity_gate_is_busy() {
        assert_subfolder_expansion_finishes_with_activity_gate(false);
    }

    #[test]
    fn subfolder_expansion_finishes_while_activity_gate_is_paused() {
        assert_subfolder_expansion_finishes_with_activity_gate(true);
    }

    #[test]
    fn folder_order_expansion_exit_keeps_installed_owner_until_read_adoption() {
        use crate::folder_order::{FolderOrderSave, physical_item_key};

        for cancel_rebuild in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.active_quick_folder_slot = None;
            app.settings.auto_fullscreen_image_folders = false;
            let root = app.tmp.path().join("manual-expansion-return");
            let child = root.join("child");
            std::fs::create_dir_all(&child).unwrap();
            image::RgbImage::new(2, 3)
                .save(child.join("a.png"))
                .unwrap();
            app.load_folder(root.clone());
            app.finish_direct_navigation_scan_for_test();
            app.finish_page_identity_preparation_for_test();
            // The shared scan worker must read the recorded return target
            // before the physical listing replaces the expansion owner.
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
            app.start_subfolder_expansion_scan_roots(root.clone(), vec![root.clone()]);
            let ctx = egui::Context::default();
            let deadline = Instant::now() + Duration::from_secs(10);
            while !app.items_are_subfolder_expansion_view {
                assert!(Instant::now() < deadline, "expansion did not adopt");
                app.poll_subfolder_expansion(&ctx);
                app.poll_sidecar_restore(&ctx);
                std::thread::sleep(Duration::from_millis(2));
            }
            finish_list_hydration_for_test(&mut app);
            let old_folder = app.current_folder.clone();
            let old_generation = app.items_generation;
            let old_items = app.items.clone();
            if cancel_rebuild {
                app.start_subfolder_expansion_scan_roots(root.clone(), vec![root.clone()]);
                app.toggle_subfolder_expansion_view();
            } else {
                app.exit_subfolder_expansion_view();
            }
            assert!(app.items_are_subfolder_expansion_view);
            assert!(app.subfolder_expansion_snapshot.is_some());
            assert_eq!(app.current_folder, old_folder);
            assert_eq!(app.items_generation, old_generation);
            assert_eq!(app.items, old_items);
            app.finish_direct_navigation_scan_for_test();
            app.finish_page_identity_preparation_for_test();
            assert_eq!(app.current_folder.as_deref(), Some(root.as_path()));
            assert!(!app.items_are_subfolder_expansion_view);
            assert!(app.subfolder_expansion_snapshot.is_none());
            assert_eq!(app.items_generation, old_generation + 1);
        }
    }

    #[test]
    fn section1853_subfolder_exit_and_toggle_keep_visible_state_until_return_install() {
        for action in ["exit", "toggle", "cancel-refresh"] {
            let mut app = crate::app::setup_app_for_test();
            app.active_quick_folder_slot = None;
            let root = app.tmp.path().join("subfolder-return");
            let child = root.join("child");
            std::fs::create_dir_all(&child).unwrap();
            let snapshot = SubfolderExpansionSnapshot {
                file_type_visibility: app.settings.file_type_visibility.clone(),
                root: root.clone(),
                roots: vec![root.clone()],
                scan_filter: Default::default(),
                entries: Arc::new(Vec::new()),
                video_thumb_overrides: HashMap::new(),
                diag: Default::default(),
                stack_rating_source: Default::default(),
                stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                    crate::settings::SortOrder::FileName,
                ),
            };
            app.current_folder = Some(subfolder_expansion_synthetic_path());
            app.items = vec![GridItem::Folder(child.clone())];
            app.thumbnails = vec![ThumbnailState::Failed];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            app.items_are_subfolder_expansion_view = true;
            app.top_level_grid_view.replace_surface(
                super::super::top_level_grid_view::TopLevelGridSurface::SubfolderExpansion,
            );
            app.subfolder_expansion_root = Some(root.clone());
            app.subfolder_expansion_roots = vec![root.clone()];
            app.subfolder_expansion_saved_folder = Some(root.clone());
            app.subfolder_expansion_snapshot = Some(Box::new(snapshot.clone()));
            app.subfolder_expansion_removed_paths = HashSet::from(["old tombstone".into()]);
            app.subfolder_expansion_diag = Some(Default::default());
            app.address = "Subfolder display before return".into();
            let refresh_cancel = Arc::new(AtomicBool::new(false));
            let (refresh_tx, refresh_rx) = mpsc::channel();
            if action == "cancel-refresh" {
                app.subfolder_expansion_pending = Some(Box::new(SubfolderExpansionPending {
                    navigation: None,
                    root: root.clone(),
                    roots: vec![root.clone()],
                    cancel: Arc::clone(&refresh_cancel),
                    rx: refresh_rx,
                }));
                app.subfolder_expansion_progress = Some(Default::default());
            }
            let scans = super::super::folder_scan::caller_scan_count_for_test();
            if action == "exit" {
                app.exit_subfolder_expansion_view();
            } else {
                app.toggle_subfolder_expansion_view();
            }
            assert!(app.direct_navigation_scan_pending(), "{action}");
            assert!(
                app.folder_pane_open_pending
                    .as_ref()
                    .unwrap()
                    .navigation
                    .as_ref()
                    .unwrap()
                    .exits_temporary_view()
            );
            assert!(app.subfolder_expansion_pending.is_none());
            assert!(app.subfolder_expansion_progress.is_none());
            if action == "cancel-refresh" {
                assert!(refresh_cancel.load(Ordering::Relaxed));
                assert!(refresh_tx.send(SubfolderExpansionEvent::Cancelled).is_err());
            }
            app.cancel_folder_pane_open(PaneOpenRestoreExit::Abandoned);
            assert!(app.items_are_subfolder_expansion_view);
            assert_eq!(
                app.current_folder,
                Some(subfolder_expansion_synthetic_path())
            );
            assert_eq!(app.items, vec![GridItem::Folder(child.clone())]);
            assert_eq!(app.address, "Subfolder display before return");
            assert_eq!(app.subfolder_expansion_root.as_ref(), Some(&root));
            assert_eq!(app.subfolder_expansion_roots, vec![root.clone()]);
            assert_eq!(app.subfolder_expansion_saved_folder.as_ref(), Some(&root));
            assert!(Arc::ptr_eq(
                &app.subfolder_expansion_snapshot.as_ref().unwrap().entries,
                &snapshot.entries,
            ));
            assert_eq!(
                app.subfolder_expansion_removed_paths,
                HashSet::from(["old tombstone".into()])
            );
            assert!(app.subfolder_expansion_diag.is_some());
            assert!(matches!(
                app.top_level_grid_view.surface(),
                super::super::top_level_grid_view::TopLevelGridSurface::SubfolderExpansion
            ));

            app.exit_subfolder_expansion_view();
            app.finish_direct_navigation_scan_for_test();
            assert_eq!(
                super::super::folder_scan::caller_scan_count_for_test(),
                scans
            );
            assert_eq!(app.current_folder.as_ref(), Some(&root));
            assert_eq!(app.address, root.to_string_lossy());
            assert!(app.items.contains(&GridItem::Folder(child)));
            assert!(!app.items_are_subfolder_expansion_view);
            assert!(app.subfolder_expansion_root.is_none());
            assert!(app.subfolder_expansion_roots.is_empty());
            assert!(app.subfolder_expansion_saved_folder.is_none());
            assert!(app.subfolder_expansion_snapshot.is_none());
            assert!(app.subfolder_expansion_removed_paths.is_empty());
            assert!(app.subfolder_expansion_install_pending.is_none());
            assert!(app.subfolder_expansion_confirm_pending.is_none());
            assert!(app.subfolder_expansion_progress.is_none());
            assert!(app.subfolder_expansion_diag.is_none());
            assert!(matches!(
                app.top_level_grid_view.surface(),
                super::super::top_level_grid_view::TopLevelGridSurface::Folder
            ));
        }
    }

    #[test]
    fn section1285_subfolder_scan_handoff_preserves_later_activation() {
        for restart_scan in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.active_quick_folder_slot = None;
            let root = app.tmp.path().join("expansion");
            std::fs::create_dir(&root).unwrap();
            app.current_folder = Some(root.clone());
            let initial = app.tmp.path().join("initial");
            let (initial_tx, initial_cancel) = section1285_pending_resolver(
                &mut app,
                StartupOpenPathOwner::InitialStartup(crate::app::ViewerOpenRequest::preferences()),
                initial,
            );

            // A is accepted before B. Acceptance retires the old resolver exactly once.
            app.start_subfolder_expansion_scan_roots(root.clone(), vec![root.clone()]);
            assert!(initial_cancel.load(Ordering::Relaxed));
            assert!(initial_tx.send(section1285_resolver_result(&root)).is_err());
            let activation = app.tmp.path().join("later-activation");
            let (activation_tx, activation_cancel) = section1285_pending_resolver(
                &mut app,
                StartupOpenPathOwner::Activation(crate::app::ViewerOpenRequest::preferences()),
                activation.clone(),
            );

            // Publish A's scan deterministically after B starts resolving. A policy change
            // exercises the scan restart through the same accepted navigation owner.
            let (scan_tx, scan_rx) = mpsc::channel();
            app.subfolder_expansion_pending.as_mut().unwrap().rx = scan_rx;
            let file_type_visibility = app.settings.file_type_visibility.clone();
            if restart_scan {
                app.settings
                    .file_type_visibility
                    .excluded_extensions
                    .insert("png".into());
            }
            scan_tx
                .send(SubfolderExpansionEvent::Done(SubfolderExpansionResult {
                    file_type_visibility,
                    root: root.clone(),
                    roots: vec![root],
                    scan_filter: Default::default(),
                    entries: Vec::new(),
                    video_thumb_overrides: HashMap::new(),
                    diag: Default::default(),
                }))
                .unwrap();
            app.poll_subfolder_expansion(&egui::Context::default());

            assert!(!activation_cancel.load(Ordering::Relaxed));
            let pending = app.startup_open_path_resolve_pending.as_ref().unwrap();
            assert_eq!(pending.requested.as_path(), activation.as_path());
            assert!(matches!(pending.owner, StartupOpenPathOwner::Activation(_)));
            assert!(Arc::ptr_eq(&pending.cancel, &activation_cancel));
            assert!(
                activation_tx
                    .send(section1285_resolver_result(&activation))
                    .is_ok()
            );
            if restart_scan {
                assert!(app.subfolder_expansion_pending.is_some());
            } else {
                assert!(app.subfolder_expansion_install_pending.is_some());
            }
            app.cancel_subfolder_expansion_pending();
        }
    }

    fn section1285_pending_resolver(
        app: &mut App,
        owner: StartupOpenPathOwner,
        requested: PathBuf,
    ) -> (mpsc::Sender<StartupOpenPathResolveResult>, Arc<AtomicBool>) {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        app.startup_open_path_resolve_pending = Some(Box::new(StartupOpenPathResolvePending {
            requested: crate::pdf_loader::LeasedEpubPath::try_new(requested).unwrap(),
            owner,
            navigation: None,
            cancel: Arc::clone(&cancel),
            rx,
            started_at: Instant::now(),
            toast_shown: false,
            scan_phase: std::sync::Arc::new(crate::app::startup_ops::StartupScanPhase::new()),
            input_kind: crate::app::startup_ops::StartupResolveInputKind::Explicit(
                StartupOpenPathSource::InitialStartup,
            ),
            held_resolve_for_activation_admission: None,
            diagnostic: None,
        }));
        (tx, cancel)
    }

    fn section1285_resolver_result(requested: &Path) -> StartupOpenPathResolveResult {
        StartupOpenPathResolveResult {
            requested: requested.to_path_buf(),
            resolved: None,
            rar_volume_proof: None,
            bookmark_relative_page_openable: None,
            elapsed_ms: 1.0,
            direct_media: None,
            folder_scan: None,
            scan_policy: None,
            scan_policy_mixed: false,
            default_target: None,
        }
    }

    #[test]
    fn g1_subfolder_real_handler_reopen_restores_legacy_flow_and_book_return() {
        use crate::app::book_materialization::ExtractedSurface;
        use crate::settings::{ReadingDirection, ReadingFlow, SpreadMode};
        let ctx = egui::Context::default();
        for saved_flow in [None, Some(ReadingFlow::Vertical)] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let mut app = crate::app::setup_app_for_test();
            app.active_quick_folder_slot = None;
            app.settings.detached_viewer_open_images_in_window = false;
            // Explicit compiled Books remain Books without making the extraction scan
            // collapse every image-only directory into a Folder row.
            app.settings.auto_fullscreen_image_folders = false;
            app.settings.auto_fullscreen_zip_pdf = true;
            app.settings.default_spread_mode = SpreadMode::RtlCover;
            app.settings.default_reading_flow = ReadingFlow::Vertical;
            app.settings.default_reading_direction = ReadingDirection::Rtl;
            let books_root = app.tmp.path().join("books");
            let book = books_root.join("subfolder-a2-original-book");
            app.settings.book_root = Some(books_root);
            std::fs::create_dir_all(&book).unwrap();
            for name in ["a_1.png", "a_2.png"] {
                image::RgbImage::new(2, 3).save(book.join(name)).unwrap();
            }
            let synthetic = subfolder_expansion_synthetic_path();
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
            // §1.853: adopt the source directory before reading its stored Book presentation.
            app.load_folder_and_finish_for_test(book.clone());
            app.settle_open_path_classification_for_test();
            app.finish_page_identity_preparation_for_test();
            assert_eq!(app.spread_mode, SpreadMode::RtlCover);
            assert_eq!(app.reading_flow, ReadingFlow::Vertical);
            app.start_subfolder_expansion_scan_roots(book.clone(), vec![book.clone()]);
            let deadline = Instant::now() + Duration::from_secs(10);
            while !app.items_are_subfolder_expansion_view {
                assert!(
                    Instant::now() < deadline,
                    "Subfolder A2 scan did not settle"
                );
                app.poll_subfolder_expansion(&ctx);
                app.poll_sidecar_restore(&ctx);
                std::thread::sleep(Duration::from_millis(5));
            }
            finish_list_hydration_for_test(&mut app);
            assert_eq!(
                app.extracted_result_surface(),
                Some(ExtractedSurface::SubfolderExpansion)
            );
            // Like a new Smart root, this producer uses the legacy synthetic-key
            // NON_BOOK restore: no saved flow means Paged after a Vertical Book.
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
            app.exit_subfolder_expansion_view();
            app.settle_open_path_classification_for_test();
            app.finish_direct_navigation_scan_for_test();
            app.finish_page_identity_preparation_for_test();
            assert_eq!(app.current_folder.as_deref(), Some(book.as_path()));
            assert!(app.extracted_result_surface().is_none());
            assert_eq!(app.spread_mode, SpreadMode::RtlCover);
            assert_eq!(app.reading_flow, ReadingFlow::Vertical);
            assert_eq!(app.reading_direction, ReadingDirection::Rtl);
        }
    }

    fn finish_list_hydration_for_test(app: &mut App) {
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.sidecar_restore_active() {
            assert!(
                Instant::now() < deadline,
                "subfolder hydration did not settle"
            );
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn audit_subfolder_readers_with_foreign_writers() {
        crate::page_edit_write_epoch::with_foreign_scoped_writers(|| {
            phase_a_subfolder_mask_is_projected_after_accepted_prepare();
            phase_a2_subfolder_external_write_rejects_stale_projection_and_reprepares();
            prepare_materializes_folder_zip_pdf_image_and_video_grid_items();
            prepare_excludes_removed_path_without_mutating_shared_snapshot();
            resort_reuses_loaded_metadata_and_remaps_indexed_caches();
        });
    }

    #[test]
    fn phase_a_subfolder_mask_is_projected_after_accepted_prepare() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("subfolder-root");
        let child = root.join("child");
        std::fs::create_dir_all(&child).unwrap();
        let image = child.join("masked.png");
        std::fs::write(&image, b"image").unwrap();
        let key = crate::adjustment_db::normalize_path(&image);
        app.mask_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        let snapshot = SubfolderExpansionSnapshot {
            file_type_visibility: Default::default(),
            root: root.clone(),
            roots: vec![root],
            scan_filter: SubfolderExpansionScanFilter::default(),
            entries: Arc::new(vec![SubfolderExpansionEntry {
                path: image.clone(),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 5,
            }]),
            video_thumb_overrides: HashMap::new(),
            diag: SubfolderExpansionDiag::default(),
            stack_rating_source: Default::default(),
            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
        };
        app.start_subfolder_expansion_prepare(snapshot, false);
        app.finish_subfolder_expansion_prepare_for_test();
        finish_list_hydration_for_test(&mut app);
        assert_eq!(app.page_path_key(0).as_deref(), Some(key.as_str()));
        assert!(
            app.mask_pages.contains(&0),
            "paint path must apply the saved mask"
        );
    }

    #[test]
    fn phase_a2_subfolder_external_write_rejects_stale_projection_and_reprepares() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("stale-subfolder-root");
        let image = root.join("masked.png");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&image, b"image").unwrap();
        let key = crate::adjustment_db::normalize_path(&image);
        app.mask_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        let snapshot = SubfolderExpansionSnapshot {
            file_type_visibility: Default::default(),
            root: root.clone(),
            roots: vec![root],
            scan_filter: SubfolderExpansionScanFilter::default(),
            entries: Arc::new(vec![SubfolderExpansionEntry {
                path: image,
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 5,
            }]),
            video_thumb_overrides: HashMap::new(),
            diag: SubfolderExpansionDiag::default(),
            stack_rating_source: Default::default(),
            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
        };
        app.start_subfolder_expansion_prepare(snapshot, false);
        let pending = app.subfolder_expansion_install_pending.take().unwrap();
        let prepared = loop {
            match pending.rx.recv_timeout(Duration::from_secs(5)).unwrap() {
                SubfolderExpansionPrepareEvent::Progress(_) => {}
                SubfolderExpansionPrepareEvent::Done(prepared) => break *prepared,
                SubfolderExpansionPrepareEvent::Cancelled => panic!("prepare was cancelled"),
                SubfolderExpansionPrepareEvent::Error(message) => panic!("{message}"),
            }
        };
        assert!(
            prepared
                .metadata
                .page_edits
                .as_ref()
                .unwrap()
                .1
                .mask
                .contains(&0)
        );
        app.mask_db.as_ref().unwrap().delete(&key).unwrap();

        let generation_before_rejection = app.items_generation;
        app.install_prepared_subfolder_expansion(prepared, None);
        assert_eq!(app.items_generation, generation_before_rejection);
        assert!(app.subfolder_expansion_install_pending.is_some());
        app.finish_subfolder_expansion_prepare_for_test();
        finish_list_hydration_for_test(&mut app);
        assert_eq!(app.page_path_key(0).as_deref(), Some(key.as_str()));
        assert!(
            !app.mask_pages.contains(&0),
            "stale mask must not be installed"
        );
    }

    #[test]
    fn relative_place_labels_use_the_pressed_root() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\library");
        assert_eq!(
            relative_place_label(&root, &root).as_deref(),
            Some("(直下)")
        );

        let deep = root.join("ID203").join("thumb");
        assert_eq!(
            relative_place_label(&root, &deep),
            Some(Path::new("ID203").join("thumb").display().to_string())
        );

        // 複数起点から走査しても、表示基準は各起点ではなくボタンを押した root のまま。
        let selected_root = root.join("ID203");
        assert_eq!(
            relative_place_label(&root, &selected_root),
            Some("ID203".to_string())
        );
        assert_eq!(relative_place_label(&root, Path::new(r"D:\outside")), None);
    }

    fn test_scan_options(image_folder_books: bool) -> SubfolderExpansionOptions {
        SubfolderExpansionOptions {
            books_root: None,
            file_type_visibility: Default::default(),
            skip_image_if_video_exists: false,
            skip_duplicate_images: false,
            same_name_folder_book: crate::same_name_folder_book::SameNameFolderBookPolicy::ShowBoth,
            video_thumb_use_sidecar_image: true,
            image_folder_books,
            include_convertible_archives: false,
            include_epub: true,
            show_hidden_files: true,
            image_ext_priority: Vec::new(),
            scan_filter: SubfolderExpansionScanFilter::default(),
        }
    }

    fn scan_test_root_with_max_depth(
        root: &Path,
        options: SubfolderExpansionOptions,
        max_depth: u32,
    ) -> SubfolderExpansionResult {
        let (tx, _rx) = mpsc::channel();
        scan_subfolder_expansion(
            root.to_path_buf(),
            vec![root.to_path_buf()],
            options,
            max_depth,
            Arc::new(AtomicBool::new(false)),
            &crate::io_semaphore::GlobalIoSemaphore::new(1),
            &tx,
        )
        .expect("scan should finish")
    }

    fn scan_test_root(root: &Path, options: SubfolderExpansionOptions) -> SubfolderExpansionResult {
        scan_test_root_with_max_depth(
            root,
            options,
            SubfolderExpansionDepthChoice::Unlimited.max_depth(),
        )
    }

    #[test]
    fn compiled_expansion_preserves_named_video_pages_and_disables_sidecars() {
        let shelf = tempfile::tempdir().unwrap();
        let book = shelf.path().join("Book");
        std::fs::create_dir(&book).unwrap();
        for name in ["page.jpg", "page.mp4", "page.miv.mkv", "page.miv.json"] {
            std::fs::write(book.join(name), b"fixture").unwrap();
        }
        let mut options = test_scan_options(false);
        options.books_root = Some(shelf.path().to_path_buf());
        options.skip_image_if_video_exists = true;
        let result = scan_test_root(&book, options.clone());
        assert_eq!(result.entries.len(), 3);
        assert!(result.video_thumb_overrides.is_empty());
        options.books_root = Some(shelf.path().join("elsewhere"));
        let result = scan_test_root(&book, options);
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].path, book.join("page.miv.mkv"));
    }

    #[test]
    fn file_type_policy_runs_before_image_book_folding_and_same_name() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("movie.jpg"), b"image").unwrap();
        std::fs::write(temp.path().join("movie.mp4"), b"video").unwrap();
        std::fs::write(temp.path().join("book.zip"), b"zip").unwrap();
        let mut options = test_scan_options(true);
        options.file_type_visibility.excluded_categories.extend([
            crate::file_type_visibility::FileTypeCategory::Video,
            crate::file_type_visibility::FileTypeCategory::Zip,
        ]);
        let result = scan_test_root(temp.path(), options.clone());
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].kind, SubfolderExpansionEntryKind::Folder);
        assert_eq!(result.file_type_visibility, options.file_type_visibility);
        options.image_folder_books = false;
        let result = scan_test_root(temp.path(), options.clone());
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].kind, SubfolderExpansionEntryKind::Image);
        options
            .file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Image);
        options.image_folder_books = true;
        assert!(scan_test_root(temp.path(), options).entries.is_empty());
    }

    #[test]
    fn subfolder_keeps_selected_video_sidecar_when_only_its_image_kind_is_hidden() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("movie.mp4");
        for path in [
            &source,
            &source.with_extension("jpg"),
            &source.with_extension("png"),
        ] {
            std::fs::write(path, b"fixture").unwrap();
        }
        let mut options = test_scan_options(false);
        options.skip_image_if_video_exists = true;
        let baseline = scan_test_root(temp.path(), options.clone());
        let key = crate::path_key::normalize_keep_drive(&source);
        let adopted = baseline.video_thumb_overrides.get(&key).unwrap();
        assert!([source.with_extension("jpg"), source.with_extension("png")].contains(adopted));
        options
            .file_type_visibility
            .excluded_extensions
            .insert(adopted.extension().unwrap().to_str().unwrap().to_owned());
        let hidden = scan_test_root(temp.path(), options);
        assert_eq!(hidden.video_thumb_overrides, baseline.video_thumb_overrides);
        assert_eq!(hidden.entries.len(), 1);
        assert_eq!(hidden.entries[0].kind, SubfolderExpansionEntryKind::Video);
    }

    #[test]
    fn file_type_policy_keeps_hidden_image_as_video_sidecar() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("movie.jpg"), b"image").unwrap();
        std::fs::write(temp.path().join("movie.mp4"), b"video").unwrap();
        let mut options = test_scan_options(false);
        options.skip_image_if_video_exists = true;
        options.video_thumb_use_sidecar_image = true;
        options
            .file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Image);
        let result = scan_test_root(temp.path(), options);
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].kind, SubfolderExpansionEntryKind::Video);
        assert_eq!(
            result
                .video_thumb_overrides
                .get(&crate::path_key::normalize_keep_drive(
                    &temp.path().join("movie.mp4")
                )),
            Some(&temp.path().join("movie.jpg"))
        );
    }

    #[test]
    fn synthetic_path_is_registered_as_synthetic_view() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        assert!(is_synthetic_view_path(&subfolder_expansion_synthetic_path()));
    }

    #[test]
    fn depth_choice_maps_root_only_and_unlimited_to_walker_max_depth() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        assert_eq!(SubfolderExpansionDepthChoice::RootOnly.max_depth(), 0);
        assert_eq!(
            SubfolderExpansionDepthChoice::Unlimited.max_depth(),
            MAX_SUBFOLDER_EXPANSION_DEPTH
        );
        assert_eq!(
            SubfolderExpansionDepthChoice::from_setting(0),
            SubfolderExpansionDepthChoice::RootOnly
        );
        assert_eq!(
            SubfolderExpansionDepthChoice::from_setting(
                crate::settings::SUBFOLDER_EXPANSION_MAX_DEPTH_DEFAULT
            ),
            SubfolderExpansionDepthChoice::Unlimited
        );
        assert_eq!(
            SubfolderExpansionDepthChoice::from_setting(4),
            SubfolderExpansionDepthChoice::Four
        );
        // 選択肢に無い値は「無制限」へ寄せる。浅くする方向へ倒すと、保存値の解釈が
        // ずれたときに項目が見えなくなるため。
        assert_eq!(
            SubfolderExpansionDepthChoice::from_setting(7),
            SubfolderExpansionDepthChoice::Unlimited
        );
    }

    #[test]
    fn subfolder_expansion_button_action_matches_off_on_and_busy_states() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        assert_eq!(
            SubfolderExpansionButtonAction::for_state(false, false),
            SubfolderExpansionButtonAction::OpenDialog
        );
        assert_eq!(
            SubfolderExpansionButtonAction::for_state(true, false),
            SubfolderExpansionButtonAction::ExitImmediately
        );
        assert_eq!(
            SubfolderExpansionButtonAction::for_state(false, true),
            SubfolderExpansionButtonAction::Disabled
        );
        assert_eq!(
            SubfolderExpansionButtonAction::for_state(true, true),
            SubfolderExpansionButtonAction::Disabled
        );
    }

    #[test]
    fn subfolder_expansion_view_label_shows_the_applied_scan_filter() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut filter = SubfolderExpansionScanFilter::default();
        filter.kinds.insert(crate::settings::FacetItemKind::Image);
        filter.size_preset = Some(crate::settings::FacetSizePreset::Range {
            min: Some(crate::settings::FacetSizeValue::new(
                100,
                crate::settings::FacetSizeUnit::KB,
            )),
            max: Some(crate::settings::FacetSizeValue::new(
                2,
                crate::settings::FacetSizeUnit::MB,
            )),
        });
        filter.date_preset = Some(crate::settings::FacetDatePreset::Last7Days);

        let label = subfolder_expansion_view_label(
            "サブ展開",
            Path::new("C:\\root"),
            &[PathBuf::from("C:\\root")],
            Some(&filter),
        );

        assert!(label.contains("種類: 画像"));
        assert!(label.contains("サイズ: 100KB〜2MB未満"));
        assert!(label.contains("更新日: 7日以内"));
        assert_eq!(
            subfolder_expansion_view_label(
                "サブ展開",
                Path::new("C:\\root"),
                &[PathBuf::from("C:\\root")],
                Some(&SubfolderExpansionScanFilter::default()),
            ),
            "サブ展開: C:\\root"
        );
    }

    #[test]
    fn scan_depth_limit_changes_how_many_tree_levels_are_collected() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        let child = root.join("child");
        let grandchild = child.join("grandchild");
        std::fs::create_dir_all(&grandchild).unwrap();
        std::fs::write(root.join("root.jpg"), b"root").unwrap();
        std::fs::write(child.join("child.jpg"), b"child").unwrap();
        std::fs::write(grandchild.join("grandchild.jpg"), b"grandchild").unwrap();
        let options = test_scan_options(false);

        let root_only = scan_test_root_with_max_depth(&root, options.clone(), 0);
        let one_level = scan_test_root_with_max_depth(&root, options.clone(), 1);
        let two_levels = scan_test_root_with_max_depth(&root, options, 2);

        assert_eq!(root_only.entries.len(), 1);
        assert_eq!(one_level.entries.len(), 2);
        assert_eq!(two_levels.entries.len(), 3);
        assert_eq!(root_only.diag.depth_limit_hits, 1);
        assert_eq!(one_level.diag.depth_limit_hits, 1);
        assert_eq!(two_levels.diag.depth_limit_hits, 0);
    }

    #[test]
    fn scan_kind_filter_excludes_non_matching_entries() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("page.jpg"), b"image").unwrap();
        std::fs::write(root.join("clip.mp4"), b"video").unwrap();
        std::fs::write(root.join("book.zip"), b"zip").unwrap();
        std::fs::write(root.join("document.pdf"), b"pdf").unwrap();
        let mut options = test_scan_options(false);
        options
            .scan_filter
            .kinds
            .insert(crate::settings::FacetItemKind::Image);
        options
            .scan_filter
            .kinds
            .insert(crate::settings::FacetItemKind::Pdf);

        let result = scan_test_root(&root, options);
        let kinds = result
            .entries
            .iter()
            .map(|entry| entry.kind)
            .collect::<HashSet<_>>();

        assert_eq!(result.entries.len(), 2);
        assert!(kinds.contains(&SubfolderExpansionEntryKind::Image));
        assert!(kinds.contains(&SubfolderExpansionEntryKind::Pdf));
    }

    #[test]
    fn scan_size_filter_excludes_non_matching_files() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("small.jpg"), vec![0; 512]).unwrap();
        std::fs::write(root.join("large.jpg"), vec![0; 2 * 1024 * 1024]).unwrap();
        let mut options = test_scan_options(false);
        options.scan_filter.size_preset = Some(crate::settings::FacetSizePreset::Under1MiB);

        let result = scan_test_root(&root, options);

        assert_eq!(result.entries.len(), 1);
        assert_eq!(
            result.entries[0]
                .path
                .file_name()
                .and_then(|name| name.to_str()),
            Some("small.jpg")
        );
    }

    #[test]
    fn scan_size_range_filter_excludes_files_outside_the_range() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("small.jpg"), vec![0; 50 * 1024]).unwrap();
        std::fs::write(root.join("inside.jpg"), vec![0; 150 * 1024]).unwrap();
        std::fs::write(root.join("large.jpg"), vec![0; 300 * 1024]).unwrap();
        let mut options = test_scan_options(false);
        options.scan_filter.size_preset = Some(crate::settings::FacetSizePreset::Range {
            min: Some(crate::settings::FacetSizeValue::new(
                100,
                crate::settings::FacetSizeUnit::KB,
            )),
            max: Some(crate::settings::FacetSizeValue::new(
                200,
                crate::settings::FacetSizeUnit::KB,
            )),
        });

        let result = scan_test_root(&root, options);

        assert_eq!(result.entries.len(), 1);
        assert_eq!(
            result.entries[0]
                .path
                .file_name()
                .and_then(|name| name.to_str()),
            Some("inside.jpg")
        );
    }

    #[test]
    fn scan_date_filter_excludes_non_matching_files() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        let recent = root.join("recent.jpg");
        let old = root.join("old.jpg");
        std::fs::write(&recent, b"recent").unwrap();
        std::fs::write(&old, b"old").unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(946_684_800))
            .unwrap();
        let mut options = test_scan_options(false);
        options.scan_filter.date_preset = Some(crate::settings::FacetDatePreset::Today);

        let result = scan_test_root(&root, options);

        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].path, recent);
    }

    #[test]
    fn image_folder_book_ignores_size_and_date_filters() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let filter = SubfolderExpansionScanFilter {
            kinds: BTreeSet::new(),
            date_preset: Some(crate::settings::FacetDatePreset::Today),
            size_preset: Some(crate::settings::FacetSizePreset::Over100MiB),
        };
        assert!(filter.entry_matches(SubfolderExpansionEntryKind::Folder, 1, 0, 2_000_000_000));

        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        let book = root.join("book");
        std::fs::create_dir_all(&book).unwrap();
        std::fs::write(book.join("001.jpg"), b"first").unwrap();
        let mut options = test_scan_options(true);
        options.scan_filter = filter;

        let result = scan_test_root(&root, options);

        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].kind, SubfolderExpansionEntryKind::Folder);
        assert_eq!(result.entries[0].path, book);
    }

    #[test]
    fn no_scan_filter_keeps_the_previous_entry_set() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("page.jpg"), b"image").unwrap();
        std::fs::write(root.join("clip.mp4"), b"video").unwrap();
        std::fs::write(root.join("book.zip"), b"zip").unwrap();
        std::fs::write(root.join("document.pdf"), b"pdf").unwrap();

        let result = scan_test_root(&root, test_scan_options(false));
        let kinds = result
            .entries
            .iter()
            .map(|entry| entry.kind)
            .collect::<HashSet<_>>();

        assert_eq!(result.entries.len(), 4);
        assert_eq!(
            kinds,
            HashSet::from([
                SubfolderExpansionEntryKind::Image,
                SubfolderExpansionEntryKind::Video,
                SubfolderExpansionEntryKind::Zip,
                SubfolderExpansionEntryKind::Pdf,
            ])
        );
    }

    #[test]
    fn scan_option_uses_the_existing_effective_image_folder_book_setting() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut settings = crate::settings::Settings::default();
        settings.detached_viewer_open_images_in_window = false;
        settings.auto_fullscreen_zip_pdf = true;
        settings.auto_fullscreen_image_folders = false;
        assert!(!SubfolderExpansionOptions::from(&settings).image_folder_books);

        settings.auto_fullscreen_image_folders = true;
        assert!(SubfolderExpansionOptions::from(&settings).image_folder_books);

        settings.auto_fullscreen_zip_pdf = false;
        assert!(!SubfolderExpansionOptions::from(&settings).image_folder_books);
    }

    #[test]
    fn scan_never_descends_into_portable_metadata_bundle() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        let bundle = root.join(crate::fs_entry::PORTABLE_METADATA_BUNDLE_DIRNAME);
        std::fs::create_dir_all(&bundle).unwrap();
        std::fs::write(root.join("visible.jpg"), b"v").unwrap();
        std::fs::write(bundle.join("internal.jpg"), b"i").unwrap();

        let result = scan_test_root(&root, test_scan_options(false));
        assert!(result.entries.iter().any(|entry| {
            entry.path.file_name().and_then(|name| name.to_str()) == Some("visible.jpg")
        }));
        assert!(
            result
                .entries
                .iter()
                .all(|entry| !entry.path.starts_with(&bundle))
        );
    }

    #[test]
    fn scan_uses_checked_roots_only_when_multiple_roots_are_supplied() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        let a = root.join("a");
        let b = root.join("b");
        let c = root.join("c");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(&c).unwrap();
        std::fs::write(a.join("a.jpg"), b"a").unwrap();
        std::fs::write(b.join("b.png"), b"b").unwrap();
        std::fs::write(c.join("c.jpg"), b"c").unwrap();
        let (tx, _rx) = mpsc::channel();
        let io_sem = crate::io_semaphore::GlobalIoSemaphore::new(1);

        let result = scan_subfolder_expansion(
            root.clone(),
            vec![a.clone(), b.clone()],
            SubfolderExpansionOptions {
                books_root: None,
                file_type_visibility: Default::default(),
                skip_image_if_video_exists: false,
                skip_duplicate_images: false,
                same_name_folder_book:
                    crate::same_name_folder_book::SameNameFolderBookPolicy::ShowBoth,
                video_thumb_use_sidecar_image: true,
                image_folder_books: false,
                include_convertible_archives: false,
                include_epub: true,
                show_hidden_files: true,
                image_ext_priority: Vec::new(),
                scan_filter: SubfolderExpansionScanFilter::default(),
            },
            SubfolderExpansionDepthChoice::Unlimited.max_depth(),
            Arc::new(AtomicBool::new(false)),
            &io_sem,
            &tx,
        )
        .expect("scan should finish");

        let mut names: Vec<_> = result
            .entries
            .iter()
            .filter_map(|entry| entry.path.file_name()?.to_str().map(str::to_owned))
            .collect();
        names.sort();
        assert_eq!(result.root, root);
        assert_eq!(result.roots, vec![a, b]);
        assert_eq!(names, vec!["a.jpg", "b.png"]);
    }

    #[test]
    fn image_only_folder_is_expanded_to_individual_images_when_setting_is_off() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        let book = root.join("book");
        std::fs::create_dir_all(&book).unwrap();
        std::fs::write(book.join("001.jpg"), b"first").unwrap();
        std::fs::write(book.join("002.png"), b"second").unwrap();

        let result = scan_test_root(&root, test_scan_options(false));

        assert_eq!(result.entries.len(), 2);
        assert!(
            result
                .entries
                .iter()
                .all(|entry| entry.kind == SubfolderExpansionEntryKind::Image)
        );
    }

    #[test]
    fn image_only_folder_is_one_book_item_when_setting_is_on() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        let book = root.join("book");
        std::fs::create_dir_all(&book).unwrap();
        std::fs::write(book.join("001.jpg"), b"first").unwrap();
        std::fs::write(book.join("002.png"), b"second").unwrap();

        let result = scan_test_root(&root, test_scan_options(true));

        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].path, book);
        assert_eq!(result.entries[0].kind, SubfolderExpansionEntryKind::Folder);
    }

    #[test]
    fn zip_and_pdf_are_each_listed_once_without_enumerating_their_contents() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("book.zip"), b"not opened by scan").unwrap();
        std::fs::write(root.join("comic.cbz"), b"not opened by scan").unwrap();
        std::fs::write(root.join("document.pdf"), b"not opened by scan").unwrap();
        std::fs::write(root.join("book.epub"), b"not opened by scan").unwrap();

        let result = scan_test_root(&root, test_scan_options(true));
        let kinds = result
            .entries
            .iter()
            .map(|entry| entry.kind)
            .collect::<Vec<_>>();

        assert_eq!(result.entries.len(), 4);
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == SubfolderExpansionEntryKind::Zip)
                .count(),
            2
        );
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == SubfolderExpansionEntryKind::Pdf)
                .count(),
            2
        );
        let mut ignored = test_scan_options(true);
        ignored.include_epub = false;
        let result = scan_test_root(&root, ignored);
        assert_eq!(
            result
                .entries
                .iter()
                .filter(|entry| entry.kind == SubfolderExpansionEntryKind::Pdf)
                .count(),
            1
        );
    }

    #[test]
    fn prepare_materializes_folder_zip_pdf_image_and_video_grid_items() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let entries = [
            (SubfolderExpansionEntryKind::Folder, "folder"),
            (SubfolderExpansionEntryKind::Zip, "book.zip"),
            (SubfolderExpansionEntryKind::Pdf, "document.pdf"),
            (SubfolderExpansionEntryKind::Image, "image.jpg"),
            (SubfolderExpansionEntryKind::Video, "video.mp4"),
        ]
        .into_iter()
        .map(|(kind, name)| SubfolderExpansionEntry {
            path: root.join(name),
            kind,
            mtime: 1,
            file_size: 1,
        })
        .collect::<Vec<_>>();
        let snapshot = SubfolderExpansionSnapshot {
            file_type_visibility: Default::default(),
            root: root.clone(),
            roots: vec![root],
            scan_filter: SubfolderExpansionScanFilter::default(),
            entries: Arc::new(entries),
            video_thumb_overrides: HashMap::new(),
            diag: SubfolderExpansionDiag::default(),
            stack_rating_source: Default::default(),
            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
        };
        let options = SubfolderExpansionPrepareOptions {
            request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
            rating_write_generation: 0,
            order: crate::settings::SubfolderExpansionOrder::Flat,
            display_order: crate::settings::GridDisplayOrder::default(),
            load_ratings: false,
            load_tags: false,
            load_local_adjust: false,
            page_edit_availability: Default::default(),
            page_edit_revision: 0,
            load_video_pins: false,
            folder_pin_db: None,
            removed_paths: HashSet::new(),
            reused_metadata: None,
        };
        let (tx, _rx) = mpsc::channel();

        let prepared =
            prepare_subfolder_expansion(snapshot, false, options, &AtomicBool::new(false), &tx)
                .unwrap()
                .unwrap();

        assert!(
            prepared
                .items
                .iter()
                .any(|item| matches!(item, GridItem::Folder(_)))
        );
        assert!(
            prepared
                .items
                .iter()
                .any(|item| matches!(item, GridItem::ZipFile(_)))
        );
        assert!(
            prepared
                .items
                .iter()
                .any(|item| matches!(item, GridItem::PdfFile(_)))
        );
        assert!(
            prepared
                .items
                .iter()
                .any(|item| matches!(item, GridItem::Image(_)))
        );
        assert!(
            prepared
                .items
                .iter()
                .any(|item| matches!(item, GridItem::Video(_)))
        );
    }

    #[test]
    fn image_folder_with_video_or_container_is_not_collapsed_as_a_book() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        let mixed = root.join("mixed");
        let with_pdf = root.join("with-pdf");
        std::fs::create_dir_all(&mixed).unwrap();
        std::fs::create_dir_all(&with_pdf).unwrap();
        std::fs::write(mixed.join("still.jpg"), b"image").unwrap();
        std::fs::write(mixed.join("movie.mp4"), b"video").unwrap();
        std::fs::write(with_pdf.join("still.jpg"), b"image").unwrap();
        std::fs::write(with_pdf.join("document.pdf"), b"pdf").unwrap();

        let result = scan_test_root(&root, test_scan_options(true));

        assert_eq!(result.entries.len(), 4);
        assert!(
            !result
                .entries
                .iter()
                .any(|entry| entry.kind == SubfolderExpansionEntryKind::Folder)
        );
        assert!(
            result
                .entries
                .iter()
                .any(|entry| entry.kind == SubfolderExpansionEntryKind::Video)
        );
        assert!(
            result
                .entries
                .iter()
                .any(|entry| entry.kind == SubfolderExpansionEntryKind::Pdf)
        );
    }

    #[test]
    fn same_name_folder_book_subfolder_expansion_preserves_child_book_cells() {
        use crate::same_name_folder_book::SameNameFolderBookPolicy as Policy;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let book = root.join("book");
        std::fs::create_dir_all(&book).unwrap();
        std::fs::write(book.join("page.jpg"), b"image").unwrap();
        std::fs::write(root.join("book.zip"), b"zip").unwrap();
        for policy in [Policy::PreferBook, Policy::PreferFolder, Policy::ShowBoth] {
            let mut options = test_scan_options(true);
            options.same_name_folder_book = policy;
            let result = scan_test_root(&root, options);
            assert!(result.entries.iter().any(
                |entry| entry.path == book && entry.kind == SubfolderExpansionEntryKind::Folder
            ));
            assert_eq!(
                result
                    .entries
                    .iter()
                    .any(|entry| entry.path == root.join("book.zip")),
                policy != Policy::PreferFolder
            );
        }
    }

    #[test]
    fn same_name_zip_is_hidden_in_favor_of_image_folder_book_when_configured() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let root = tmp.path().join("root");
        let book = root.join("volume");
        std::fs::create_dir_all(&book).unwrap();
        std::fs::write(book.join("001.jpg"), b"image").unwrap();
        std::fs::write(root.join("volume.zip"), b"zip").unwrap();
        let mut options = test_scan_options(true);
        options.same_name_folder_book =
            crate::same_name_folder_book::SameNameFolderBookPolicy::PreferFolder;

        let result = scan_test_root(&root, options);

        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].path, book);
        assert_eq!(result.entries[0].kind, SubfolderExpansionEntryKind::Folder);
    }

    #[test]
    fn visible_audio_keeps_image_folder_unfolded_without_suppressing_its_image() {
        let tmp = tempfile::tempdir().unwrap();
        let audio = tmp.path().join("song.mp3");
        let image = tmp.path().join("song.jpg");
        std::fs::write(&audio, b"audio").unwrap();
        std::fs::write(&image, b"image").unwrap();
        let mut options = test_scan_options(true);
        options.skip_image_if_video_exists = true;
        options.video_thumb_use_sidecar_image = true;

        let result = scan_test_root(tmp.path(), options.clone());
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].path, image);
        assert_eq!(result.entries[0].kind, SubfolderExpansionEntryKind::Image);
        assert!(result.video_thumb_overrides.is_empty());

        options
            .file_type_visibility
            .excluded_categories
            .insert(crate::file_type_visibility::FileTypeCategory::Audio);
        let result = scan_test_root(tmp.path(), options);
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].path, tmp.path());
        assert_eq!(result.entries[0].kind, SubfolderExpansionEntryKind::Folder);
        assert!(result.video_thumb_overrides.is_empty());
    }

    #[test]
    fn audio_sidecar_images_remain_in_subfolder_expansion_while_video_sidecars_stay_suppressed() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let audio = root.join("song.mp3");
        let audio_image = root.join("song.jpg");
        let video = root.join("movie.mp4");
        let video_image = root.join("movie.jpg");
        let mut mp3 = crate::audio_album_art::tests::tag(&[], 4, 0);
        mp3.extend([0xff, 0xfb, 0x90, 0x00]);
        std::fs::write(&audio, mp3).unwrap();
        std::fs::write(&video, b"video").unwrap();
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            2,
            2,
            image::Rgb([30, 120, 200]),
        ))
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
        for path in [&audio_image, &video_image] {
            std::fs::write(path, jpeg.get_ref()).unwrap();
        }
        for use_sidecar in [false, true] {
            let mut options = test_scan_options(false);
            options.skip_image_if_video_exists = true;
            options.video_thumb_use_sidecar_image = use_sidecar;
            let result = scan_test_root(&root, options);
            assert_eq!(result.entries.len(), 2);
            assert!(
                result
                    .entries
                    .iter()
                    .any(|entry| entry.kind == SubfolderExpansionEntryKind::Image
                        && entry.path == audio_image)
            );
            assert!(result.entries.iter().any(|entry| entry.kind
                == SubfolderExpansionEntryKind::Video
                && entry.path == video));
            assert!(
                !result
                    .entries
                    .iter()
                    .any(|entry| entry.path == audio || entry.path == video_image)
            );
            assert!(
                !result
                    .video_thumb_overrides
                    .contains_key(&crate::path_key::normalize_keep_drive(&audio))
            );
            assert_eq!(
                result
                    .video_thumb_overrides
                    .get(&crate::path_key::normalize_keep_drive(&video)),
                use_sidecar.then_some(&video_image),
            );
        }
    }
    #[test]
    fn duplicate_filter_is_scoped_to_one_parent() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        use crate::app::folder_scan::ScanMediaKind;
        let a = PathBuf::from(r"C:\root\a\same.jpg");
        let b = PathBuf::from(r"C:\root\b\same.png");
        let entry =
            |path: PathBuf, mtime: i64, file_size: i64| super::folder_scan::ScannedMediaEntry {
                path,
                kind: ScanMediaKind::Image,
                mtime,
                file_size,
                sort_meta: crate::settings::ListingSortMetadata::new(mtime, Some(file_size)),
            };
        let mut media = vec![entry(a.clone(), 1, 10), entry(b.clone(), 2, 20)];
        let options = SubfolderExpansionOptions {
            books_root: None,
            file_type_visibility: Default::default(),
            skip_image_if_video_exists: false,
            skip_duplicate_images: true,
            same_name_folder_book: crate::same_name_folder_book::SameNameFolderBookPolicy::ShowBoth,
            video_thumb_use_sidecar_image: true,
            image_folder_books: false,
            include_convertible_archives: false,
            include_epub: true,
            show_hidden_files: true,
            image_ext_priority: vec!["jpg".into(), "png".into()],
            scan_filter: SubfolderExpansionScanFilter::default(),
        };
        apply_duplicate_filters_to_media(&mut media, &options, true);

        assert_eq!(media.len(), 1);
        assert_eq!(media[0].path, a);

        let mut parent_a = vec![entry(a.clone(), 1, 10)];
        let mut parent_b = vec![entry(b.clone(), 2, 20)];
        apply_duplicate_filters_to_media(&mut parent_a, &options, true);
        apply_duplicate_filters_to_media(&mut parent_b, &options, true);
        assert_eq!(parent_a[0].path, a);
        assert_eq!(parent_b[0].path, b);
    }

    #[test]
    fn sort_entries_tiebreaks_same_name_by_relative_parent() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let entries = vec![
            SubfolderExpansionEntry {
                path: root.join("b").join("same.jpg"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
            SubfolderExpansionEntry {
                path: root.join("a").join("same.jpg"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
        ];
        let sorted = sort_entries_for_view(entries, crate::settings::SortOrder::FileName, &root);
        assert!(sorted[0].path.ends_with(Path::new("a").join("same.jpg")));
        assert!(sorted[1].path.ends_with(Path::new("b").join("same.jpg")));
    }

    #[test]
    fn subfolder_size_sort_uses_physical_sizes_and_keeps_synthetic_folders_separate() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let entries = vec![
            SubfolderExpansionEntry {
                path: root.join("unknown-container"),
                kind: SubfolderExpansionEntryKind::Folder,
                mtime: 1,
                file_size: 0,
            },
            SubfolderExpansionEntry {
                path: root.join("ten.jpg"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 10,
            },
            SubfolderExpansionEntry {
                path: root.join("zero.jpg"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 0,
            },
        ];
        let sorted = sort_entries_for_view(entries, crate::settings::SortOrder::SizeAsc, &root);
        let media = sorted
            .iter()
            .filter(|entry| entry.kind == SubfolderExpansionEntryKind::Image)
            .map(|entry| {
                entry
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        assert_eq!(media, ["zero.jpg", "ten.jpg"]);
        assert_eq!(
            sorted
                .iter()
                .find(|entry| entry.kind == SubfolderExpansionEntryKind::Folder)
                .unwrap()
                .file_size,
            0,
            "synthetic folder keeps its display placeholder; its sort size is Unknown"
        );
    }

    #[test]
    fn subfolder_sort_applies_name_and_numeric_desc() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let entries = vec![
            SubfolderExpansionEntry {
                path: root.join("page2.jpg"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
            SubfolderExpansionEntry {
                path: root.join("page10.jpg"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
        ];
        for order in [
            crate::settings::SortOrder::FileNameDesc,
            crate::settings::SortOrder::NumericDesc,
        ] {
            let sorted = sort_entries_for_view(entries.clone(), order, &root);
            let names = sorted
                .iter()
                .map(|entry| entry.path.file_name().unwrap().to_string_lossy())
                .collect::<Vec<_>>();
            assert_eq!(names, ["page10.jpg", "page2.jpg"], "{order:?}");
        }
    }

    #[test]
    fn folder_grouped_order_keeps_each_relative_folder_together() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let entries = vec![
            SubfolderExpansionEntry {
                path: root.join("b").join("1.png"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
            SubfolderExpansionEntry {
                path: root.join("a").join("2.png"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
            SubfolderExpansionEntry {
                path: root.join("a").join("1.png"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
        ];
        let indices = sorted_entry_indices_for_view(
            &entries,
            crate::settings::SortOrder::FileName,
            crate::settings::SubfolderExpansionOrder::FolderGrouped,
            &crate::settings::GridDisplayOrder::default(),
            &root,
            None,
            None,
            SUBFOLDER_SORT_CHUNK_SIZE,
        )
        .unwrap();
        let relative = indices
            .into_iter()
            .map(|idx| entries[idx].path.strip_prefix(&root).unwrap().to_path_buf())
            .collect::<Vec<_>>();
        assert_eq!(
            relative,
            vec![
                Path::new("a").join("1.png"),
                Path::new("a").join("2.png"),
                Path::new("b").join("1.png"),
            ]
        );
    }

    #[test]
    fn flat_order_preserves_legacy_cross_folder_name_sort() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let entries = vec![
            SubfolderExpansionEntry {
                path: root.join("a").join("2.png"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
            SubfolderExpansionEntry {
                path: root.join("b").join("1.png"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
            SubfolderExpansionEntry {
                path: root.join("a").join("1.png"),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
        ];
        let indices = sorted_entry_indices_for_view(
            &entries,
            crate::settings::SortOrder::FileName,
            crate::settings::SubfolderExpansionOrder::Flat,
            &crate::settings::GridDisplayOrder::default(),
            &root,
            None,
            None,
            SUBFOLDER_SORT_CHUNK_SIZE,
        )
        .unwrap();
        let relative = indices
            .into_iter()
            .map(|idx| entries[idx].path.strip_prefix(&root).unwrap().to_path_buf())
            .collect::<Vec<_>>();
        assert_eq!(
            relative,
            vec![
                Path::new("a").join("1.png"),
                Path::new("b").join("1.png"),
                Path::new("a").join("2.png"),
            ]
        );
    }

    #[test]
    fn prepare_excludes_removed_path_without_mutating_shared_snapshot() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let removed_path = root.join("a").join("removed.png");
        let kept_path = root.join("a").join("kept.png");
        let entries = Arc::new(vec![
            SubfolderExpansionEntry {
                path: removed_path.clone(),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
            SubfolderExpansionEntry {
                path: kept_path.clone(),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 2,
                file_size: 2,
            },
        ]);
        let snapshot = SubfolderExpansionSnapshot {
            file_type_visibility: Default::default(),
            root: root.clone(),
            roots: vec![root],
            scan_filter: SubfolderExpansionScanFilter::default(),
            entries: Arc::clone(&entries),
            video_thumb_overrides: HashMap::new(),
            diag: SubfolderExpansionDiag::default(),
            stack_rating_source: Default::default(),
            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
        };
        let options = SubfolderExpansionPrepareOptions {
            request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
            rating_write_generation: 0,
            order: crate::settings::SubfolderExpansionOrder::FolderGrouped,
            display_order: crate::settings::GridDisplayOrder::default(),
            load_ratings: false,
            load_tags: false,
            load_local_adjust: false,
            page_edit_availability: Default::default(),
            page_edit_revision: 0,
            load_video_pins: false,
            folder_pin_db: None,
            removed_paths: HashSet::from([crate::adjustment_db::normalize_path(&removed_path)]),
            reused_metadata: None,
        };
        let (tx, _rx) = mpsc::channel();
        let prepared =
            prepare_subfolder_expansion(snapshot, false, options, &AtomicBool::new(false), &tx)
                .unwrap()
                .unwrap();

        assert_eq!(
            entries.len(),
            2,
            "shared scan snapshot is not copied/mutated"
        );
        assert_eq!(prepared.items.len(), 1);
        assert!(matches!(
            prepared.items.as_slice(),
            [GridItem::Image(path)] if path == &kept_path
        ));
    }

    #[test]
    fn resort_reuses_loaded_metadata_and_remaps_indexed_caches() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let a1 = root.join("a").join("1.png");
        let a2 = root.join("a").join("2.png");
        let b1 = root.join("b").join("1.png");
        let entries = Arc::new(vec![
            SubfolderExpansionEntry {
                path: b1.clone(),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 1,
                file_size: 1,
            },
            SubfolderExpansionEntry {
                path: a2.clone(),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 2,
                file_size: 2,
            },
            SubfolderExpansionEntry {
                path: a1.clone(),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 3,
                file_size: 3,
            },
        ]);
        let a1_key = crate::adjustment_db::normalize_path(&a1);
        let a2_key = crate::adjustment_db::normalize_path(&a2);
        let b1_key = crate::adjustment_db::normalize_path(&b1);
        let snapshot = SubfolderExpansionSnapshot {
            file_type_visibility: Default::default(),
            root: root.clone(),
            roots: vec![root],
            scan_filter: SubfolderExpansionScanFilter::default(),
            entries,
            video_thumb_overrides: HashMap::new(),
            diag: SubfolderExpansionDiag::default(),
            stack_rating_source: Default::default(),
            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
        };
        let options = SubfolderExpansionPrepareOptions {
            request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
            rating_write_generation: 0,
            order: crate::settings::SubfolderExpansionOrder::FolderGrouped,
            display_order: crate::settings::GridDisplayOrder::default(),
            // reuse が効いていれば DB を open せずに完了する。
            load_ratings: true,
            load_tags: true,
            load_local_adjust: true,
            page_edit_availability: Default::default(),
            page_edit_revision: 0,
            load_video_pins: false,
            folder_pin_db: None,
            removed_paths: HashSet::new(),
            reused_metadata: Some(ReusedSubfolderMetadata {
                ratings_by_path: HashMap::from([(b1_key, 4)]),
                tags_by_path: HashMap::from([(a1_key.clone(), vec!["タグ".into()])]),
                local_adjust_paths: HashSet::from([a2_key]),
            }),
        };
        let (tx, rx) = mpsc::channel();
        let prepared =
            prepare_subfolder_expansion(snapshot, false, options, &AtomicBool::new(false), &tx)
                .unwrap()
                .unwrap();

        assert!(matches!(
            prepared.items.as_slice(),
            [GridItem::Image(first), GridItem::Image(second), GridItem::Image(third)]
                if first == &a1 && second == &a2 && third == &b1
        ));
        assert_eq!(prepared.metadata.rating_cache, HashMap::from([(2, 4)]));
        assert_eq!(
            prepared.metadata.tags_cache,
            HashMap::from([(a1_key, vec!["タグ".into()])])
        );
        assert_eq!(prepared.metadata.local_adjust_pages, HashSet::from([1]));
        let phases = rx
            .try_iter()
            .filter_map(|event| match event {
                SubfolderExpansionPrepareEvent::Progress(progress) => Some(progress.phase),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(!phases.contains(&SubfolderExpansionPreparePhase::Ratings));
        assert!(!phases.contains(&SubfolderExpansionPreparePhase::Tags));
        assert!(!phases.contains(&SubfolderExpansionPreparePhase::Adjustments));
    }

    #[test]
    fn sort_stops_when_prepare_is_cancelled() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let entries = vec![SubfolderExpansionEntry {
            path: root.join("a").join("1.png"),
            kind: SubfolderExpansionEntryKind::Image,
            mtime: 1,
            file_size: 1,
        }];
        let cancel = AtomicBool::new(true);
        assert!(
            sorted_entry_indices_for_view(
                &entries,
                crate::settings::SortOrder::FileName,
                crate::settings::SubfolderExpansionOrder::FolderGrouped,
                &crate::settings::GridDisplayOrder::default(),
                &root,
                Some(&cancel),
                None,
                SUBFOLDER_SORT_CHUNK_SIZE,
            )
            .is_none()
        );
    }

    #[test]
    fn rating_sort_uses_complete_facts_before_subfolder_ordering() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::TempDir::new().unwrap();
        let db = crate::rating_db::RatingDb::open_at(tmp.path().join("ratings.db")).unwrap();
        let root = tmp.path().join("root");
        let entries = ["a.jpg", "b.jpg", "c.jpg"].map(|name| SubfolderExpansionEntry {
            path: root.join(name),
            kind: SubfolderExpansionEntryKind::Image,
            mtime: 0,
            file_size: 0,
        });
        let keys = entries
            .iter()
            .map(|entry| crate::adjustment_db::normalize_path(&entry.path))
            .collect::<Vec<_>>();
        db.set_user_rating(&keys[0], 1, None).unwrap();
        db.set_user_rating(&keys[1], 5, None).unwrap();
        let facts = db.get_many_complete(&keys, 7).unwrap();
        let spec = crate::rating_sort::RatingSortSpec {
            direction: crate::rating_sort::RatingSortDirection::Desc,
            unrated_position: Default::default(),
        };
        let indices = sorted_entry_indices_for_request(
            &entries,
            crate::rating_sort::ListingOrderRequest::Rating(spec),
            Some(&facts),
            crate::settings::SubfolderExpansionOrder::Flat,
            &crate::settings::GridDisplayOrder::default(),
            &root,
            None,
            None,
            SUBFOLDER_SORT_CHUNK_SIZE,
        )
        .unwrap();
        assert_eq!(indices, [1, 2, 0]);
        assert_eq!(facts.write_generation(), 7);
    }

    #[test]
    fn review2_a_subfolder_install_reuses_submission_and_keeps_unsubmitted_draft() {
        for pinned in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let root = app.tmp.path().join("search-handoff");
            std::fs::create_dir(&root).unwrap();
            let paths = [root.join("cat.jpg"), root.join("dog.jpg")];
            for path in &paths {
                std::fs::write(path, b"image").unwrap();
            }
            app.items = paths.iter().cloned().map(GridItem::Image).collect();
            app.rebuild_visible_indices();
            app.settings.show_toolbar_search_local = pinned;
            app.show_search_bar = true;
            app.search_query = "cat".into();
            app.search_target =
                crate::fts_index::SearchTarget::Only(vec![crate::fts_index::SourceKind::Filename]);
            app.execute_search(&ctx);
            let submitted = app.submitted_local_search().unwrap();
            app.search_query = "dog".into();
            let snapshot = SubfolderExpansionSnapshot {
                file_type_visibility: Default::default(),
                root: root.clone(),
                roots: vec![root],
                scan_filter: Default::default(),
                entries: Arc::new(
                    paths
                        .into_iter()
                        .rev()
                        .map(|path| SubfolderExpansionEntry {
                            path,
                            kind: SubfolderExpansionEntryKind::Image,
                            mtime: 1,
                            file_size: 5,
                        })
                        .collect(),
                ),
                video_thumb_overrides: Default::default(),
                diag: Default::default(),
                stack_rating_source: Default::default(),
                stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                    crate::settings::SortOrder::FileName,
                ),
            };
            app.start_subfolder_expansion_prepare(snapshot, false);
            let pending = app.subfolder_expansion_install_pending.take().unwrap();
            let prepared = loop {
                match pending.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                    SubfolderExpansionPrepareEvent::Progress(_) => {}
                    SubfolderExpansionPrepareEvent::Done(prepared) => break *prepared,
                    other => panic!(
                        "unexpected preparation event: {}",
                        match other {
                            SubfolderExpansionPrepareEvent::Cancelled => "cancelled",
                            SubfolderExpansionPrepareEvent::Error(_) => "error",
                            _ => unreachable!(),
                        }
                    ),
                }
            };
            app.install_prepared_subfolder_expansion(prepared, Some(&ctx));
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.search_pending.is_some() {
                assert!(Instant::now() < deadline);
                app.poll_search(&ctx);
                std::thread::yield_now();
            }
            assert_eq!(app.search_query, "dog");
            assert_eq!(
                app.submitted_local_search().as_deref(),
                Some(submitted.as_ref())
            );
            assert_eq!(app.visible_indices.len(), 1);
            assert_eq!(app.items[app.visible_indices[0]].name(), "cat.jpg");
        }
    }

    #[test]
    fn rating_subfolder_prepare_overlays_batch_write_after_read_without_reordering() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("r3-subfolder-race");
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
        let snapshot = SubfolderExpansionSnapshot {
            file_type_visibility: Default::default(),
            root: root.clone(),
            roots: vec![root],
            scan_filter: SubfolderExpansionScanFilter::default(),
            entries: Arc::new(
                vec![a, b]
                    .into_iter()
                    .map(|path| SubfolderExpansionEntry {
                        path,
                        kind: SubfolderExpansionEntryKind::Image,
                        mtime: 1,
                        file_size: 5,
                    })
                    .collect(),
            ),
            video_thumb_overrides: HashMap::new(),
            diag: SubfolderExpansionDiag::default(),
            stack_rating_source: Default::default(),
            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
        };
        let spec = crate::rating_sort::RatingSortSpec {
            direction: crate::rating_sort::RatingSortDirection::Desc,
            unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
        };
        crate::rating_sort::with_test_rating_order(spec, || {
            app.start_subfolder_expansion_prepare(snapshot, false);
        });
        let pending = app.subfolder_expansion_install_pending.take().unwrap();
        let prepared = loop {
            match pending.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                SubfolderExpansionPrepareEvent::Progress(_) => {}
                SubfolderExpansionPrepareEvent::Done(prepared) => break *prepared,
                SubfolderExpansionPrepareEvent::Cancelled => panic!("prepare cancelled"),
                SubfolderExpansionPrepareEvent::Error(message) => panic!("{message}"),
            }
        };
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
        let generation = app.items_generation;
        app.install_prepared_subfolder_expansion(prepared, None);
        assert!(app.items_generation > generation);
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
    fn rating_subfolder_complete_read_failure_after_first_chunk_uses_name_fallback() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("r3-subfolder-read-failure");
        let entries = (0..501)
            .map(|index| SubfolderExpansionEntry {
                path: root.join(format!("{index:03}.jpg")),
                kind: SubfolderExpansionEntryKind::Image,
                mtime: 0,
                file_size: 0,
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
        let snapshot = SubfolderExpansionSnapshot {
            file_type_visibility: Default::default(),
            root: root.clone(),
            roots: vec![root],
            scan_filter: SubfolderExpansionScanFilter::default(),
            entries: Arc::new(entries),
            video_thumb_overrides: HashMap::new(),
            diag: SubfolderExpansionDiag::default(),
            stack_rating_source: Default::default(),
            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
        };
        let spec = crate::rating_sort::RatingSortSpec {
            direction: crate::rating_sort::RatingSortDirection::Desc,
            unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
        };
        crate::rating_sort::with_test_rating_order(spec, || {
            app.start_subfolder_expansion_prepare(snapshot, false);
        });
        let pending = app.subfolder_expansion_install_pending.take().unwrap();
        let prepared = loop {
            match pending.rx.recv_timeout(Duration::from_secs(10)).unwrap() {
                SubfolderExpansionPrepareEvent::Progress(_) => {}
                SubfolderExpansionPrepareEvent::Done(prepared) => break *prepared,
                SubfolderExpansionPrepareEvent::Cancelled => panic!("prepare cancelled"),
                SubfolderExpansionPrepareEvent::Error(message) => panic!("{message}"),
            }
        };
        assert!(matches!(
            prepared.snapshot.stack_rating_source,
            crate::filename_stack_ui::StackRatingSource::ReadFailed
        ));
        assert_eq!(prepared.items[0].name(), "000.jpg");
        assert_eq!(prepared.metadata.rating_cache.get(&499), Some(&5));
        assert!(!prepared.metadata.rating_cache.contains_key(&500));
        app.install_prepared_subfolder_expansion(prepared, None);
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .is_some_and(|(message, _, _)| message.contains("名前順"))
        );
    }

    fn chunked_sort_test_entries(root: &Path, count: usize) -> Vec<SubfolderExpansionEntry> {
        (0..count)
            .rev()
            .map(|i| SubfolderExpansionEntry {
                path: root
                    .join(format!("folder_{:02}", i % 11))
                    .join(format!("image_{:04}.png", (i * 37) % count)),
                kind: if i % 5 == 0 {
                    SubfolderExpansionEntryKind::Video
                } else {
                    SubfolderExpansionEntryKind::Image
                },
                mtime: (i % 13) as i64,
                file_size: i as i64,
            })
            .collect()
    }

    fn sort_keys_for_test(
        entries: &[SubfolderExpansionEntry],
        sort: crate::settings::SortOrder,
        display_order: &crate::settings::GridDisplayOrder,
        root: &Path,
    ) -> Vec<SubfolderEntrySortKey> {
        entries
            .iter()
            .map(|entry| {
                let name = entry
                    .path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("");
                let parent = entry
                    .path
                    .parent()
                    .and_then(|parent| parent.strip_prefix(root).ok())
                    .map(|parent| parent.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let kind = entry.kind.display_kind();
                SubfolderEntrySortKey {
                    name: sort.row_key_without_shuffle(name),
                    parent: crate::filename_sort::SortNameKey::file_name(&parent),
                    row: display_order.row_for(kind),
                    rating: None,
                }
            })
            .collect()
    }

    #[test]
    fn chunked_sort_matches_single_total_order_sort_and_reports_monotonic_progress() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let entries = chunked_sort_test_entries(&root, 257);
        let display_order = crate::settings::GridDisplayOrder::default();
        for (sort, order) in [
            (
                crate::settings::SortOrder::FileName,
                crate::settings::SubfolderExpansionOrder::Flat,
            ),
            (
                crate::settings::SortOrder::DateDesc,
                crate::settings::SubfolderExpansionOrder::FolderGrouped,
            ),
        ] {
            let mut progress = Vec::new();
            let mut report = |completed| progress.push(completed);
            let actual = sorted_entry_indices_for_view(
                &entries,
                sort,
                order,
                &display_order,
                &root,
                None,
                Some(&mut report),
                17,
            )
            .unwrap();

            let keys = sort_keys_for_test(&entries, sort, &display_order, &root);
            let mut expected: Vec<usize> = (0..entries.len()).collect();
            expected.sort_unstable_by(|ai, bi| {
                compare_subfolder_entry_indices(
                    *ai,
                    *bi,
                    &entries,
                    &keys,
                    crate::rating_sort::ListingOrderRequest::Standard(sort),
                    order,
                )
            });
            assert_eq!(actual, expected);
            assert_eq!(progress.last(), Some(&entries.len()));
            assert!(progress.windows(2).all(|window| window[0] <= window[1]));
        }
    }

    #[test]
    fn chunked_sort_cancels_between_chunks_without_changing_comparator() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let entries = chunked_sort_test_entries(&root, 96);
        let cancel = AtomicBool::new(false);
        let key_stage_end = entries.len() / 3;
        let mut progress = Vec::new();
        let mut report = |completed| {
            progress.push(completed);
            if completed > key_stage_end {
                cancel.store(true, Ordering::Relaxed);
            }
        };
        let result = sorted_entry_indices_for_view(
            &entries,
            crate::settings::SortOrder::FileName,
            crate::settings::SubfolderExpansionOrder::FolderGrouped,
            &crate::settings::GridDisplayOrder::default(),
            &root,
            Some(&cancel),
            Some(&mut report),
            8,
        );
        assert!(result.is_none());
        assert!(progress.iter().any(|completed| *completed > key_stage_end));
    }

    #[test]
    fn chunked_sort_cancels_during_merge_without_panicking() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let entries = chunked_sort_test_entries(&root, 96);
        let cancel = AtomicBool::new(false);
        let chunk_stage_end = entries.len() * 2 / 3;
        let mut progress = Vec::new();
        let mut report = |completed| {
            progress.push(completed);
            if completed > chunk_stage_end {
                cancel.store(true, Ordering::Relaxed);
            }
        };
        let result = sorted_entry_indices_for_view(
            &entries,
            crate::settings::SortOrder::FileName,
            crate::settings::SubfolderExpansionOrder::FolderGrouped,
            &crate::settings::GridDisplayOrder::default(),
            &root,
            Some(&cancel),
            Some(&mut report),
            8,
        );
        assert!(result.is_none());
        assert!(
            progress
                .iter()
                .any(|completed| *completed > chunk_stage_end)
        );
        assert!(progress.windows(2).all(|window| window[0] <= window[1]));
    }

    #[test]
    fn snapshot_removal_drops_deleted_entries_and_video_overrides() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let root = PathBuf::from(r"C:\root");
        let kept_video = root.join("kept.mp4");
        let removed_video = root.join("removed.mp4");
        let removed_image = root.join("removed.jpg");
        let kept_image = root.join("kept.jpg");
        let mut snapshot = SubfolderExpansionSnapshot {
            file_type_visibility: Default::default(),
            root: root.clone(),
            roots: vec![root],
            scan_filter: SubfolderExpansionScanFilter::default(),
            entries: Arc::new(vec![
                SubfolderExpansionEntry {
                    path: kept_video.clone(),
                    kind: SubfolderExpansionEntryKind::Video,
                    mtime: 1,
                    file_size: 10,
                },
                SubfolderExpansionEntry {
                    path: removed_video.clone(),
                    kind: SubfolderExpansionEntryKind::Video,
                    mtime: 2,
                    file_size: 20,
                },
                SubfolderExpansionEntry {
                    path: kept_image.clone(),
                    kind: SubfolderExpansionEntryKind::Image,
                    mtime: 3,
                    file_size: 30,
                },
            ]),
            video_thumb_overrides: HashMap::from([
                (
                    crate::path_key::normalize_keep_drive(&kept_video),
                    kept_image.clone(),
                ),
                (
                    crate::path_key::normalize_keep_drive(&removed_video),
                    removed_image,
                ),
            ]),
            diag: SubfolderExpansionDiag {
                items_found: 3,
                ..Default::default()
            },
            stack_rating_source: Default::default(),
            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                crate::settings::SortOrder::FileName,
            ),
        };
        let removed = HashSet::from([crate::path_key::normalize_keep_drive(&removed_video)]);

        assert!(remove_paths_from_snapshot(&mut snapshot, &removed));
        assert_eq!(snapshot.entries.len(), 2);
        assert!(
            snapshot
                .entries
                .iter()
                .all(|entry| entry.path != removed_video)
        );
        assert_eq!(snapshot.video_thumb_overrides.len(), 1);
        assert!(
            snapshot
                .video_thumb_overrides
                .contains_key(&crate::path_key::normalize_keep_drive(&kept_video))
        );
        assert_eq!(snapshot.diag.items_found, 2);
    }
}

#[cfg(test)]
mod numeric_1031_scan_tests {
    use super::*;

    #[test]
    fn scan_filter_uses_normalized_imported_date_and_size_ranges() {
        use crate::settings::{
            FacetCalendarDate, FacetDatePreset, FacetItemKind, FacetSizePreset, FacetSizeUnit,
            FacetSizeValue,
        };
        let filter = SubfolderExpansionScanFilter {
            kinds: BTreeSet::new(),
            date_preset: Some(FacetDatePreset::Range {
                start: Some(FacetCalendarDate::new(2030, 1, 1)),
                end: Some(FacetCalendarDate::new(2020, 1, 1)),
            }),
            size_preset: Some(FacetSizePreset::Range {
                min: Some(FacetSizeValue::new(2, FacetSizeUnit::MB)),
                max: Some(FacetSizeValue::new(1, FacetSizeUnit::MB)),
            }),
        };
        let now = 1_767_268_800;
        assert!(filter.file_matches(FacetItemKind::Image, now, 1_500_000, now));
        assert!(!filter.file_matches(FacetItemKind::Image, now, 500_000, now));
    }
}
