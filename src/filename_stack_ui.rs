//! ファイル名 prefix スタック (v2.0.0、`docs/filename-stack-plan.md`) の App 側グルー。
//!
//! 純グループ化ロジックは [`crate::filename_stack`]。ここはそれを `App` の状態
//! (`stack_view` / `stack_mode_requested` / `stack_showing_flat`) とビュー (`self.items`) に橋渡しする。
//!
//! ビューは 2 段 (メンバーグリッドは設けない。1 枚スタックの割合が高く中間グリッドが煩雑なため):
//! - **集約グリッド** (`stack_showing_flat=false`): 1 グループ = 1 セル。複数枚画像はスタックセル +
//!   バッジ、単独は通常 Image/Video セル。コンテナ (フォルダ/ZIP/PDF) は先頭に素通し表示。
//! - **フラット読書フルスクリーン** (`stack_showing_flat=true`): セルを開くと `self.items` を全画像
//!   展開 (materialize_flat) に差し替えてフルスクリーンへ。`↓↑` は境界を越えて順送り、`Shift+↓↑` で
//!   次/前のスタック先頭へジャンプ、`Ctrl+↓↑` はフォルダ移動 (据え置き)。閉じると
//!   `stack_reconcile_after_fullscreen_close` が集約グリッドへ戻す。
//!
//! 集約グリッドの構築は `load_folder_with_scan` の hook 経由。入力は UI frame ごとに
//! 分割して収集し、grouping と集約/flat の materialize・ページ編集投影は worker で行う。
//! 受理時に bundle identity、items generation、request sequence、write stamps を照合する。

/// The owner which blocks grid item input. Physical scan waits also suppress legacy stack keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GridItemInputBlock {
    DetachedViewerEditing,
    BookStructuralOperation,
    ImageFolderZip,
    LocationNavigation,
    DirectNavigationScan,
    ViewOrderRefreshScan,
    StackRefresh,
}

pub(crate) const DETACHED_VIEWER_EDITING_GRID_NOTICE: &str =
    "別ウィンドウで編集中です。別ウィンドウで Esc を押して編集を終えると、一覧を使えます";

impl GridItemInputBlock {
    /// Refreshing the order keeps the current location's non-item controls usable.
    /// Other owners retain their existing restrictions.
    pub(crate) fn item_independent_controls_allowed(self) -> bool {
        matches!(self, Self::ViewOrderRefreshScan)
    }
}

pub(crate) const DIRECT_NAVIGATION_WAIT_GRACE: std::time::Duration =
    std::time::Duration::from_millis(500);

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use crate::filename_stack::{StackMember, StackView};
use crate::grid_item::GridItem;
use crate::settings::ListingSortMetadata;
#[cfg(test)]
use crate::settings::SortOrder;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StackSelectionTarget {
    /// A media member, or a physical passthrough row (folder/archive/document).
    MemberPath(PathBuf),
    #[cfg(test)]
    GroupKey(String),
    /// An explicit deselection, distinct from no pending selection request.
    Clear,
}

/// Why the caller is capturing the provisional cursor, independently of its value.
pub(crate) enum StackSelectionIntent {
    Current,
    ExplicitClear,
}

/// Selection resolved against the exact aggregate candidate being installed.
pub(crate) enum StackSelection {
    Select(usize),
    Clear,
}

/// ユーザー定義スクリプトによるグループ分けを **ワーカーで** 実行する際の保留状態
/// (`docs/filename-stack-scripting-plan.md`)。スクリプトは任意に重くなり得る (10 万件で
/// ~1 秒) ので UI スレッドで走らせず、通常フォルダを先に表示しつつ裏で計算し、完了後に
/// `poll_stack_script` が集約ビューへ差し替える。
pub(crate) enum StackPreparePending {
    Extracting(StackExtractPending),
    Grouping(StackScriptPending),
    Switching(StackSwitchPending),
    Retry(StackRetryPending),
}

pub(crate) enum InitialStackDeletionRestart {
    Physical,
    Subfolder(crate::app::StartupListIntent),
}

/// The accepted aggregate stays with the same bundle while fullscreen uses the flat order.
/// Refreshing owns the aggregate grid until the replacement projection is accepted.
pub(crate) enum StackReturnState {
    Ready {
        view: Arc<StackView>,
        prepared: Box<StackPreparedItems>,
    },
    Refreshing {
        view: Arc<StackView>,
    },
    /// The retained aggregate is interactive after sustained read failure. Its worker retry
    /// remains owned by this bundle until a fresh projection lands or the view changes.
    Recovering {
        view: Arc<StackView>,
    },
}

/// Immutable deletion input captured from the existing viewer owner. The delete
/// worker prepares it before its terminal message; it never owns a second pending job.
pub(crate) struct StackDeletionSource {
    view: Arc<StackView>,
    context_id: crate::app::ViewerContextId,
    generation: u64,
    retained: bool,
    available_edits: crate::app::page_edit_snapshot::PageEditAvailability,
    rating_available: bool,
    tags_available: bool,
    visibility: crate::file_type_visibility::FileTypeVisibility,
    logical_container: Option<PathBuf>,
    #[cfg(test)]
    test_epoch_scope: Option<crate::page_edit_write_epoch::TestEpochHandle>,
}

pub struct StackDeletionPrepared {
    source: StackDeletionSource,
    view: Arc<StackView>,
    retained: Option<StackReadOutcome>,
}

impl std::fmt::Debug for StackDeletionPrepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StackDeletionPrepared")
            .field("generation", &self.source.generation)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
impl StackDeletionPrepared {
    pub(crate) fn discard_retained_for_test(&mut self) {
        self.retained = None;
    }
}

impl StackDeletionSource {
    pub(crate) fn prepare(self, succeeded: &[PathBuf]) -> StackDeletionPrepared {
        #[cfg(test)]
        let _test_epoch_scope = self
            .test_epoch_scope
            .map(crate::page_edit_write_epoch::TestEpochScope::enter);
        let view = Arc::new(self.view.without_removed_paths(succeeded));
        let retained = self.retained.then(|| {
            let (items, metas) = view.materialize_aggregated();
            read_stack_candidate(
                StackCandidateOrder::new(items, metas),
                self.available_edits,
                self.rating_available,
                self.tags_available,
                &AtomicBool::new(false),
                self.visibility.clone(),
                self.logical_container.clone(),
            )
        });
        StackDeletionPrepared {
            source: self,
            view,
            retained,
        }
    }
}

impl StackPreparePending {
    /// Only a flat-reader switch owns a later fullscreen open. Grouping and
    /// rebuilding an already displayed aggregate are passive preparation.
    pub(crate) fn open_pending(&self) -> bool {
        match self {
            Self::Switching(pending) => matches!(pending.target, StackSwitchTarget::Flat { .. }),
            Self::Retry(pending) => matches!(
                &pending.source,
                StackRetrySource::SwitchReady(_, StackSwitchTarget::Flat { .. }, ..)
                    | StackRetrySource::SwitchFresh(_, StackSwitchTarget::Flat { .. })
            ),
            Self::Extracting(_) | Self::Grouping(_) => false,
        }
    }

    fn cancel(&self) {
        let token = match self {
            Self::Extracting(pending) => &pending.cancel,
            Self::Grouping(pending) => &pending.cancel,
            Self::Switching(pending) => &pending.cancel,
            Self::Retry(pending) => &pending.cancel,
        };
        token.store(true, Ordering::Relaxed);
    }
}

/// The request owns empty-result feedback across extraction, grouping and retries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StackGroupingOrigin {
    ExplicitToggle,
    ListingRefresh,
}

struct StackGroupingSource {
    origin: StackGroupingOrigin,
    hydration_intent: crate::app::StartupListIntent,
    visibility: crate::file_type_visibility::FileTypeVisibility,
    logical_container: Option<PathBuf>,
    folder: PathBuf,
    items: Vec<GridItem>,
    image_metas: Vec<Option<(i64, i64)>>,
    listing: StackListingSource,
    separator: char,
    order: crate::rating_sort::ListingOrderRequest,
    script_enabled: bool,
    group_per_parent: bool,
    display_order: crate::settings::GridDisplayOrder,
    available_edits: crate::app::page_edit_snapshot::PageEditAvailability,
    rating_available: bool,
    tags_available: bool,
    #[cfg(test)]
    group_runs: Option<Arc<std::sync::atomic::AtomicUsize>>,
    #[cfg(test)]
    read_failures: Option<Arc<std::sync::atomic::AtomicUsize>>,
}

#[derive(Clone)]
pub(crate) enum StackListingSource {
    Normal(Arc<Vec<ListingSortMetadata>>, StackRatingSource),
    Subfolder(
        Arc<Vec<crate::app::SubfolderExpansionEntry>>,
        StackRatingSource,
    ),
}

#[derive(Clone, Debug, Default)]
pub(crate) enum StackRatingSource {
    #[default]
    Standard,
    Prepared(Arc<std::collections::HashMap<String, crate::rating_sort::RatingSortKey>>),
    ReadFailed,
}

impl StackRatingSource {
    fn keys(
        &self,
    ) -> Option<&std::collections::HashMap<String, crate::rating_sort::RatingSortKey>> {
        match self {
            Self::Prepared(keys) => Some(keys),
            Self::Standard | Self::ReadFailed => None,
        }
    }
}

pub(crate) struct StackExtractPending {
    cancel: Arc<AtomicBool>,
    source: StackGroupingSource,
    existing_keys: std::collections::HashSet<String>,
    folder_signature: Option<crate::app::folder_scan::FolderScanSignature>,
    context_id: crate::app::ViewerContextId,
    items_generation: u64,
    item_count: usize,
    sequence: u64,
}

pub(crate) struct StackScriptPending {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Result<Option<StackGroupReady>, String>>,
    source: Arc<StackGroupingSource>,
    context_id: crate::app::ViewerContextId,
    items_generation: u64,
    item_count: usize,
    sequence: u64,
    existing_keys: std::collections::HashSet<String>,
    folder_signature: Option<crate::app::folder_scan::FolderScanSignature>,
    retry_attempt: u8,
}

struct StackGroupReady {
    view: Arc<StackView>,
    read: StackReadOutcome,
    rule: Option<String>,
    error: Option<String>,
}

struct StackCandidateOrder {
    items: Vec<GridItem>,
    metas: Vec<Option<(i64, i64)>>,
    videos: Vec<(usize, PathBuf, u64)>,
    #[cfg(test)]
    read_failures: Option<Arc<std::sync::atomic::AtomicUsize>>,
}

impl StackCandidateOrder {
    fn new(items: Vec<GridItem>, metas: Vec<Option<(i64, i64)>>) -> Self {
        let videos = stack_video_items(&items, &metas);
        Self {
            items,
            metas,
            videos,
            #[cfg(test)]
            read_failures: None,
        }
    }
}

struct StackReadData {
    page_identity_index: Arc<crate::app::file_type_resume::PreparedPageIdentityIndex>,
    edits: crate::app::page_edit_snapshot::StablePageEditProjection,
    rating_cache: std::collections::HashMap<usize, u8>,
    tags_cache: std::collections::HashMap<String, Vec<String>>,
    rating_stamp: crate::page_edit_write_epoch::WriteStamp,
    tag_stamp: crate::page_edit_write_epoch::WriteStamp,
}

struct StackReadOutcome {
    order: StackCandidateOrder,
    result: Result<Option<StackReadData>, String>,
}

struct StackSwitchReady {
    target: StackReadOutcome,
    retained_aggregate: Option<StackReadOutcome>,
}

pub(crate) struct StackPreparedItems {
    pub page_identity_index: Arc<crate::app::file_type_resume::PreparedPageIdentityIndex>,
    pub items: Vec<GridItem>,
    pub metas: Vec<Option<(i64, i64)>>,
    pub videos: Vec<(usize, PathBuf, u64)>,
    pub edits: crate::app::page_edit_snapshot::StablePageEditProjection,
    pub rating_cache: std::collections::HashMap<usize, u8>,
    pub tags_cache: std::collections::HashMap<String, Vec<String>>,
    pub rating_stamp: crate::page_edit_write_epoch::WriteStamp,
    pub tag_stamp: crate::page_edit_write_epoch::WriteStamp,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StackSwitchTarget {
    Flat { index: usize },
    Aggregated { select: Option<usize> },
}

pub(crate) struct StackSwitchPending {
    visibility: crate::file_type_visibility::FileTypeVisibility,
    cancel: Arc<AtomicBool>,
    rx: Receiver<StackSwitchReady>,
    view: Arc<StackView>,
    target: StackSwitchTarget,
    context_id: crate::app::ViewerContextId,
    items_generation: u64,
    item_count: usize,
    sequence: u64,
    retry_attempt: u8,
}

enum StackRetrySource {
    GroupFresh(
        Arc<StackGroupingSource>,
        std::collections::HashSet<String>,
        Option<crate::app::folder_scan::FolderScanSignature>,
    ),
    GroupReady(
        Arc<StackGroupingSource>,
        Arc<StackView>,
        StackCandidateOrder,
        Option<String>,
        Option<String>,
        std::collections::HashSet<String>,
        Option<crate::app::folder_scan::FolderScanSignature>,
    ),
    SwitchReady(
        Arc<StackView>,
        StackSwitchTarget,
        StackCandidateOrder,
        Option<StackCandidateOrder>,
    ),
    SwitchFresh(Arc<StackView>, StackSwitchTarget),
}

pub(crate) struct StackRetryPending {
    visibility: crate::file_type_visibility::FileTypeVisibility,
    cancel: Arc<AtomicBool>,
    source: StackRetrySource,
    context_id: crate::app::ViewerContextId,
    items_generation: u64,
    item_count: usize,
    sequence: u64,
    due: std::time::Instant,
    retry_attempt: u8,
}

/// 通常フォルダの items から、集約に必要な材料 (passthrough / passthrough_metas / media) を
/// **非破壊で** 取り出す (`build_stack_aggregated` の前半と同じだが items を消費しない。
/// ワーカー経路では items をそのまま通常表示に使うため)。
pub(crate) fn extract_stack_parts(
    items: &[GridItem],
    image_metas: &[Option<(i64, i64)>],
    listing_sort_metas: &[ListingSortMetadata],
) -> (
    Vec<GridItem>,
    Vec<Option<(i64, i64)>>,
    Vec<ListingSortMetadata>,
    Vec<StackMember>,
) {
    assert_eq!(items.len(), image_metas.len());
    assert_eq!(items.len(), listing_sort_metas.len());
    let mut passthrough: Vec<GridItem> = Vec::new();
    let mut passthrough_metas: Vec<Option<(i64, i64)>> = Vec::new();
    let mut passthrough_sort_metas: Vec<ListingSortMetadata> = Vec::new();
    let mut media: Vec<StackMember> = Vec::new();
    for index in 0..items.len() {
        let it = &items[index];
        let meta = &image_metas[index];
        let (mtime, _) = meta.unwrap_or((0, 0));
        let sort_meta = listing_sort_metas[index];
        let sort_meta = crate::grid_item::listing_sort_metadata_for_item(it, sort_meta);
        match it {
            GridItem::Image(path) => media.push(StackMember {
                path: path.clone(),
                mtime,
                size: sort_meta.file_size,
                sort_meta,
                is_video: false,
            }),
            GridItem::Video(path) => media.push(StackMember {
                path: path.clone(),
                mtime,
                size: sort_meta.file_size,
                sort_meta,
                is_video: true,
            }),
            // 想定外種別は素通し (build_stack_aggregated と同じ防御)。
            other => {
                passthrough.push(other.clone());
                passthrough_metas.push(*meta);
                passthrough_sort_metas.push(sort_meta);
            }
        }
    }
    (
        passthrough,
        passthrough_metas,
        passthrough_sort_metas,
        media,
    )
}

/// 集約 / メンバービューの items から動画セルの `(idx, path, size)` を集める
/// (`start_loading_items` の video サムネスレッド用、元の媒体ループと同形式)。
pub(crate) fn stack_video_items(
    items: &[GridItem],
    metas: &[Option<(i64, i64)>],
) -> Vec<(usize, PathBuf, u64)> {
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, it)| {
            if let GridItem::Video(p) = it {
                let size = metas
                    .get(idx)
                    .and_then(|m| *m)
                    .map(|(_, s)| s.max(0) as u64)
                    .unwrap_or(0);
                Some((idx, p.clone(), size))
            } else {
                None
            }
        })
        .collect()
}

fn stack_rating_key(item: &GridItem) -> Option<String> {
    if !item.accepts_rating() {
        return None;
    }
    match item {
        GridItem::Image(_) | GridItem::ZipImage { .. } | GridItem::PdfPage { .. } => {
            crate::edit_source::page_key_for_grid_item(item)
        }
        GridItem::Folder(path)
        | GridItem::ZipFile(path)
        | GridItem::PdfFile(path)
        | GridItem::Video(path)
        | GridItem::Audio(path) => Some(crate::adjustment_db::normalize_path(path)),
        GridItem::ConvertibleArchive { path, .. } => {
            Some(crate::adjustment_db::normalize_path(path))
        }
        _ => None,
    }
}

fn read_stack_candidate(
    order: StackCandidateOrder,
    available_edits: crate::app::page_edit_snapshot::PageEditAvailability,
    rating_available: bool,
    tags_available: bool,
    cancel: &AtomicBool,
    visibility: crate::file_type_visibility::FileTypeVisibility,
    logical_container: Option<PathBuf>,
) -> StackReadOutcome {
    let result = (|| -> Result<Option<StackReadData>, String> {
        #[cfg(test)]
        if order.read_failures.as_ref().is_some_and(|remaining| {
            remaining
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                    count.checked_sub(1)
                })
                .is_ok()
        }) {
            return Err("injected stack read failure".into());
        }
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let Some(edits) =
            crate::app::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
                &order.items,
                available_edits,
                cancel,
            )?
        else {
            return Ok(None);
        };
        let rating_before = crate::rating_db::RATING_WRITES.sample();
        if rating_before.active_writers != 0 {
            return Ok(None);
        }
        let idx_keys = order
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| stack_rating_key(item).map(|key| (index, key)))
            .collect::<Vec<_>>();
        let keys = idx_keys
            .iter()
            .map(|(_, key)| key.clone())
            .collect::<Vec<_>>();
        let ratings = if rating_available && !keys.is_empty() {
            crate::rating_db::RatingDb::open_readonly(crate::rating_db::RatingDb::db_path())
                .map_err(|error| format!("rating DB read failed: {error}"))?
                .get_many(&keys)
        } else {
            Default::default()
        };
        let rating_cache = idx_keys
            .into_iter()
            .map(|(index, key)| (index, ratings.get(&key).copied().unwrap_or(0)))
            .collect();
        let rating_stamp = crate::rating_db::RATING_WRITES.sample();
        if !crate::page_edit_write_epoch::EditWriteEpoch::read_is_stable(
            rating_before,
            rating_stamp,
        ) {
            return Ok(None);
        }
        let tag_before = crate::tags_db::TAG_WRITES.sample();
        if tag_before.active_writers != 0 {
            return Ok(None);
        }
        let tag_keys = order
            .items
            .iter()
            .filter_map(crate::app::tag_item_path)
            .map(crate::tags_db::item_key_for_path)
            .collect::<std::collections::HashSet<_>>();
        let mut loaded_tags = if tags_available && !tag_keys.is_empty() {
            crate::tags_db::TagsDb::open_readonly(&crate::tags_db::TagsDb::db_path())
                .map_err(|error| format!("tags DB read failed: {error}"))?
                .get_many_display_tags(&tag_keys.iter().cloned().collect::<Vec<_>>())
        } else {
            Default::default()
        };
        let tags_cache = tag_keys
            .into_iter()
            .map(|key| {
                let tags = loaded_tags.remove(&key).unwrap_or_default();
                (key, tags)
            })
            .collect();
        let tag_stamp = crate::tags_db::TAG_WRITES.sample();
        if !crate::page_edit_write_epoch::EditWriteEpoch::read_is_stable(tag_before, tag_stamp)
            || cancel.load(Ordering::Relaxed)
        {
            return Ok(None);
        }
        let page_identity_index = Arc::new(
            crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
                &order.items,
                logical_container.as_deref(),
                visibility,
            ),
        );
        Ok(Some(StackReadData {
            page_identity_index,
            edits,
            rating_cache,
            tags_cache,
            rating_stamp,
            tag_stamp,
        }))
    })();
    StackReadOutcome { order, result }
}

impl StackReadOutcome {
    fn into_prepared(self) -> Result<Option<StackPreparedItems>, String> {
        let data = match self.result? {
            Some(data) => data,
            None => return Ok(None),
        };
        let StackCandidateOrder {
            items,
            metas,
            videos,
            ..
        } = self.order;
        Ok(Some(StackPreparedItems {
            page_identity_index: data.page_identity_index,
            items,
            metas,
            videos,
            edits: data.edits,
            rating_cache: data.rating_cache,
            tags_cache: data.tags_cache,
            rating_stamp: data.rating_stamp,
            tag_stamp: data.tag_stamp,
        }))
    }
}

impl StackReadData {
    fn stamps_current(&self) -> bool {
        crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(self.edits.stamp)
            && crate::rating_db::RATING_WRITES.accepts(self.rating_stamp)
            && crate::tags_db::TAG_WRITES.accepts(self.tag_stamp)
    }
}

fn stack_script_keys_for_images(
    images: &[StackMember],
    source: &str,
    cancel: Arc<AtomicBool>,
    group_per_parent: bool,
) -> Result<(Vec<String>, Option<String>), String> {
    if !group_per_parent {
        return crate::filename_stack_script::group_keys_cancellable(images, source, cancel)
            .map(|r| (r.keys, r.rule));
    }

    let script =
        crate::filename_stack_script::CompiledStackScript::compile(source, Arc::clone(&cancel))?;
    let mut order: Vec<String> = Vec::new();
    let mut buckets: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, image) in images.iter().enumerate() {
        let parent_key = image
            .path
            .parent()
            .map(crate::adjustment_db::normalize_path)
            .unwrap_or_default();
        if !buckets.contains_key(&parent_key) {
            order.push(parent_key.clone());
        }
        buckets.entry(parent_key).or_default().push(idx);
    }

    let mut keys = vec![String::new(); images.len()];
    let mut rule: Option<String> = None;
    let mut mixed_rule = false;
    for parent_key in order {
        if cancel.load(Ordering::Relaxed) {
            return Err("キャンセルされました".to_string());
        }
        let Some(indices) = buckets.get(&parent_key) else {
            continue;
        };
        let scoped_images: Vec<StackMember> =
            indices.iter().map(|&idx| images[idx].clone()).collect();
        let result = script.group_keys(&scoped_images)?;
        match result.rule {
            Some(next) => match rule.as_ref() {
                None => rule = Some(next),
                Some(current) if current == &next => {}
                Some(_) => mixed_rule = true,
            },
            None => {}
        }
        for (&image_idx, key) in indices.iter().zip(result.keys.into_iter()) {
            if let Some(slot) = keys.get_mut(image_idx) {
                *slot = crate::filename_stack::parent_scoped_key_for_path(
                    &images[image_idx].path,
                    &key,
                );
            }
        }
    }

    let rule = if mixed_rule {
        Some("親フォルダ別".to_string())
    } else {
        rule
    };
    Ok((keys, rule))
}

impl crate::app::App {
    /// A successful visible removal invalidates an unfinished grouping's input,
    /// even when the underlying physical row comparison will otherwise be Equal.
    pub(crate) fn retire_initial_stack_for_deletion(
        &mut self,
    ) -> Option<InitialStackDeletionRestart> {
        if !self.stack_mode_requested || self.stack_showing_flat || self.stack_view.is_some() {
            return None;
        }
        let pending = self.stack_script_pending.as_ref()?;
        let (source, context, generation, count, sequence) = match pending {
            StackPreparePending::Extracting(p) => (
                &p.source,
                p.context_id,
                p.items_generation,
                p.item_count,
                p.sequence,
            ),
            StackPreparePending::Grouping(p) => (
                p.source.as_ref(),
                p.context_id,
                p.items_generation,
                p.item_count,
                p.sequence,
            ),
            StackPreparePending::Retry(p) => match &p.source {
                StackRetrySource::GroupFresh(source, ..)
                | StackRetrySource::GroupReady(source, ..) => (
                    source.as_ref(),
                    p.context_id,
                    p.items_generation,
                    p.item_count,
                    p.sequence,
                ),
                _ => return None,
            },
            _ => return None,
        };
        if context != self.virtual_list_context_id()
            || generation != self.items_generation
            || count != self.items.len()
            || sequence != self.stack_request_sequence
            || !self
                .current_folder
                .as_ref()
                .is_some_and(|folder| crate::folder_tree::path_eq(folder, &source.folder))
        {
            return None;
        }
        let restart = match &source.listing {
            StackListingSource::Normal(..) => InitialStackDeletionRestart::Physical,
            StackListingSource::Subfolder(entries, _) => {
                if !self
                    .subfolder_expansion_snapshot
                    .as_ref()
                    .is_some_and(|snapshot| Arc::ptr_eq(entries, &snapshot.entries))
                {
                    return None;
                }
                InitialStackDeletionRestart::Subfolder(source.hydration_intent.clone())
            }
        };
        let pending = self.stack_script_pending.take().unwrap();
        pending.cancel();
        self.stack_request_sequence = self.stack_request_sequence.wrapping_add(1);
        self.retire_smart_folder_payloads([
            Box::new(pending) as crate::app::smart_folder::RetiredSmartFolderPayload
        ]);
        if matches!(restart, InitialStackDeletionRestart::Physical) {
            let previous = self.folder_observation.take();
            self.retire_smart_folder_payloads([
                Box::new(previous) as crate::app::smart_folder::RetiredSmartFolderPayload
            ]);
        }
        Some(restart)
    }

    pub(crate) fn resume_initial_stack_after_deletion(
        &mut self,
        restart: InitialStackDeletionRestart,
    ) {
        if let InitialStackDeletionRestart::Subfolder(intent) = restart {
            self.start_subfolder_stack_grouping(
                self.current_selected_representative_path()
                    .map(StackSelectionTarget::MemberPath),
                intent,
            );
        }
        // Physical input is rebuilt by the existing delete-terminal rescan.
    }

    pub(crate) fn capture_stack_deletion(&self) -> Option<StackDeletionSource> {
        Some(StackDeletionSource {
            view: self.stack_view.as_ref()?.clone(),
            context_id: self.virtual_list_context_id(),
            generation: self.items_generation,
            retained: matches!(
                self.stack_return_state,
                Some(StackReturnState::Ready { .. })
            ),
            available_edits: crate::app::page_edit_snapshot::PageEditAvailability::for_app(self),
            rating_available: self.rating_db.is_some(),
            tags_available: self.tags_db.is_some(),
            visibility: self.listing_file_type_visibility().clone(),
            logical_container: self.archive_source_override.clone(),
            #[cfg(test)]
            test_epoch_scope: crate::page_edit_write_epoch::TestEpochScope::capture(),
        })
    }

    pub(crate) fn adopt_stack_deletion(&mut self, prepared: StackDeletionPrepared) {
        let StackDeletionPrepared {
            source,
            view,
            retained,
        } = prepared;
        if self.virtual_list_context_id() != source.context_id
            || self.items_generation != source.generation
            || !self
                .stack_view
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &source.view))
        {
            // A replacement list cannot inherit a projection from the old delete owner.
            // Its own successful row removals need ordinary preparation, not Equal.
            if self.stack_view.is_some()
                && self
                    .current_folder
                    .as_ref()
                    .is_some_and(|folder| crate::folder_tree::path_eq(folder, &source.view.folder))
            {
                let previous = self.folder_observation.take();
                self.retire_smart_folder_payloads([
                    Box::new(previous) as crate::app::smart_folder::RetiredSmartFolderPayload
                ]);
            }
            self.retire_smart_folder_payloads([Box::new((source, view, retained))
                as crate::app::smart_folder::RetiredSmartFolderPayload]);
            return;
        }
        let previous = self.stack_view.replace(view.clone());
        let previous_return = match self.stack_return_state.take() {
            Some(StackReturnState::Ready {
                view: old,
                prepared: old_prepared,
            }) => {
                match retained.and_then(|read| read.into_prepared().ok().flatten()) {
                    Some(prepared) => {
                        self.stack_return_state = Some(StackReturnState::Ready {
                            view,
                            prepared: Box::new(prepared),
                        })
                    }
                    None => {
                        crate::logger::log(
                            "stack deletion: retained projection could not be prepared",
                        );
                        self.show_feedback_warning("スタックの保存情報を読み取れませんでした。最新の情報に更新してください".into());
                        // There is no accepted aggregate to expose. Keep the survivor flat
                        // order until the ordinary deferred reload prepares a new list.
                        let previous = self.folder_observation.take();
                        self.retire_smart_folder_payloads([Box::new(previous)
                            as crate::app::smart_folder::RetiredSmartFolderPayload]);
                        self.retain_folder_refresh(
                            crate::app::book_append_refresh::FolderRefreshRequest {
                                folder: view.folder.clone(),
                                cause:
                                    crate::app::book_append_refresh::FolderRefreshCause::Operation,
                            },
                        );
                    }
                }
                Some(StackReturnState::Ready {
                    view: old,
                    prepared: old_prepared,
                })
            }
            Some(StackReturnState::Refreshing { view: old }) => {
                self.stack_return_state = Some(StackReturnState::Refreshing { view });
                Some(StackReturnState::Refreshing { view: old })
            }
            Some(StackReturnState::Recovering { view: old }) => {
                self.stack_return_state = Some(StackReturnState::Refreshing { view });
                Some(StackReturnState::Recovering { view: old })
            }
            None => None,
        };
        self.retire_smart_folder_payloads([Box::new((previous, previous_return, source))
            as crate::app::smart_folder::RetiredSmartFolderPayload]);
    }

    /// 進行中のスタックスクリプトワーカーをキャンセルして破棄する。
    pub(crate) fn cancel_stack_script_pending(&mut self) {
        if let Some(p) = self.stack_script_pending.take() {
            p.cancel();
        }
        self.stack_request_sequence = self.stack_request_sequence.wrapping_add(1);
    }

    /// ユーザー定義スクリプトによるグループ分けをワーカーで開始する。通常フォルダは既に
    /// 表示済みで、完了後 `poll_stack_script` が集約ビューへ差し替える。
    ///
    /// `script_enabled` = 「分類ルールをスクリプトで行う」設定。true ならユーザーの
    /// `stack_rules.rhai` (無ければ内蔵既定)、false なら内蔵 `DEFAULT_SCRIPT` を使う。
    /// **ソースの読み込み (ファイル I/O) はワーカースレッド内で行う** (= UI スレッドに
    /// `read_to_string` を乗せない)。
    #[cfg(test)]
    pub(crate) fn spawn_stack_script_worker(
        &mut self,
        folder: PathBuf,
        listing: StackListingSource,
        separator: char,
        order: crate::rating_sort::ListingOrderRequest,
        existing_keys: std::collections::HashSet<String>,
        folder_signature: Option<crate::app::folder_scan::FolderScanSignature>,
        script_enabled: bool,
        group_per_parent: bool,
    ) {
        self.spawn_stack_script_worker_with_intent(
            folder,
            listing,
            separator,
            order,
            existing_keys,
            folder_signature,
            script_enabled,
            group_per_parent,
            crate::app::StartupListIntent::InternalInstall,
            StackGroupingOrigin::ListingRefresh,
        );
    }

    pub(crate) fn spawn_stack_script_worker_with_intent(
        &mut self,
        folder: PathBuf,
        listing: StackListingSource,
        separator: char,
        order: crate::rating_sort::ListingOrderRequest,
        existing_keys: std::collections::HashSet<String>,
        folder_signature: Option<crate::app::folder_scan::FolderScanSignature>,
        script_enabled: bool,
        group_per_parent: bool,
        hydration_intent: crate::app::StartupListIntent,
        origin: StackGroupingOrigin,
    ) {
        self.cancel_stack_script_pending();
        debug_assert!(
            matches!(order, crate::rating_sort::ListingOrderRequest::Standard(sort) if !sort.is_rating())
                || matches!(
                    order,
                    crate::rating_sort::ListingOrderRequest::Shuffle { .. }
                )
                || matches!(
                    &listing,
                    StackListingSource::Normal(_, StackRatingSource::Prepared(_))
                        | StackListingSource::Subfolder(_, StackRatingSource::Prepared(_))
                )
        );
        let source = StackGroupingSource {
            origin,
            hydration_intent,
            visibility: self.settings.file_type_visibility.clone(),
            logical_container: self.archive_source_override.clone(),
            folder,
            items: Vec::new(),
            image_metas: Vec::new(),
            listing,
            separator,
            order,
            script_enabled,
            group_per_parent,
            display_order: self.settings.grid_display_order.clone(),
            available_edits: crate::app::page_edit_snapshot::PageEditAvailability::for_app(self),
            rating_available: self.rating_db.is_some(),
            tags_available: self.tags_db.is_some(),
            #[cfg(test)]
            group_runs: None,
            #[cfg(test)]
            read_failures: None,
        };
        self.stack_script_pending = Some(StackPreparePending::Extracting(StackExtractPending {
            cancel: Arc::new(AtomicBool::new(false)),
            source,
            existing_keys,
            folder_signature,
            context_id: self.virtual_list_context_id(),
            items_generation: self.items_generation,
            item_count: self.items.len(),
            sequence: self.stack_request_sequence,
        }));
    }

    fn spawn_stack_grouping_source(
        &mut self,
        source: Arc<StackGroupingSource>,
        existing_keys: std::collections::HashSet<String>,
        folder_signature: Option<crate::app::folder_scan::FolderScanSignature>,
        retry_attempt: u8,
    ) {
        self.cancel_stack_script_pending();
        let sequence = self.stack_request_sequence;
        let context_id = self.virtual_list_context_id();
        let items_generation = self.items_generation;
        let item_count = self.items.len();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_w = Arc::clone(&cancel);
        let (tx, rx) = std::sync::mpsc::channel();
        let worker_source = Arc::clone(&source);
        let repaint = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.repaint_context();
        #[cfg(test)]
        let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
        let spawned = std::thread::Builder::new()
            .name("stack-script".into())
            .spawn(move || {
                #[cfg(test)]
                let _test_epoch_scope =
                    test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
                #[cfg(test)]
                if let Some(runs) = &worker_source.group_runs {
                    runs.fetch_add(1, Ordering::Relaxed);
                }
                let listing_sort_metas = match &worker_source.listing {
                    StackListingSource::Normal(metas, _) => metas.as_ref().clone(),
                    StackListingSource::Subfolder(entries, _) => {
                        crate::app::listing_sort_metas_for_entries(entries, &worker_source.items)
                    }
                };
                let (passthrough, passthrough_metas, passthrough_sort_metas, media) =
                    extract_stack_parts(
                        &worker_source.items,
                        &worker_source.image_metas,
                        &listing_sort_metas,
                    );
                let source_text = if worker_source.script_enabled {
                    crate::filename_stack_script::active_script_source()
                } else {
                    crate::filename_stack_script::DEFAULT_SCRIPT.to_string()
                };
                let image_indices = media
                    .iter()
                    .enumerate()
                    .filter(|(_, member)| !member.is_video)
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                let images = image_indices
                    .iter()
                    .map(|&index| media[index].clone())
                    .collect::<Vec<_>>();
                let grouping = stack_script_keys_for_images(
                    &images,
                    &source_text,
                    Arc::clone(&cancel_w),
                    worker_source.group_per_parent,
                );
                if cancel_w.load(Ordering::Relaxed) {
                    return;
                }
                let rating_keys = match &worker_source.listing {
                    StackListingSource::Normal(_, rating) => rating.keys(),
                    StackListingSource::Subfolder(_, rating) => rating.keys(),
                };
                let (groups, rule, error) = match grouping {
                    Ok((keys, rule)) => {
                        let mut full = vec![String::new(); media.len()];
                        for (key, &index) in keys.into_iter().zip(&image_indices) {
                            full[index] = key;
                        }
                        (
                            crate::filename_stack::group_by_keys_with_order(
                                media.clone(),
                                &full,
                                worker_source.order,
                                rating_keys,
                            ),
                            rule,
                            None,
                        )
                    }
                    Err(error) => {
                        crate::logger::log(format!(
                            "stack script failed (async), fallback to builtin: {error}"
                        ));
                        let groups = if worker_source.group_per_parent {
                            let keys = crate::filename_stack::parent_scoped_group_keys(
                                &media,
                                worker_source.separator,
                            );
                            crate::filename_stack::group_by_keys_with_order(
                                media.clone(),
                                &keys,
                                worker_source.order,
                                rating_keys,
                            )
                        } else {
                            {
                                let keys = media
                                    .iter()
                                    .map(|member| {
                                        let stem = member
                                            .path
                                            .file_stem()
                                            .and_then(|s| s.to_str())
                                            .unwrap_or("");
                                        crate::filename_stack::prefix_of(
                                            stem,
                                            worker_source.separator,
                                        )
                                        .to_owned()
                                    })
                                    .collect::<Vec<_>>();
                                crate::filename_stack::group_by_keys_with_order(
                                    media.clone(),
                                    &keys,
                                    worker_source.order,
                                    rating_keys,
                                )
                            }
                        };
                        (groups, None, Some(error))
                    }
                };
                let mut view = StackView::from_groups_in_listing_order(
                    worker_source.folder.clone(),
                    passthrough,
                    passthrough_metas,
                    passthrough_sort_metas,
                    worker_source.separator,
                    groups,
                    crate::filename_stack::StackListingOrder::from_items(&worker_source.items),
                );
                if let crate::rating_sort::ListingOrderRequest::Rating(spec) = worker_source.order {
                    let keys = match &worker_source.listing {
                        StackListingSource::Normal(_, StackRatingSource::Prepared(keys))
                        | StackListingSource::Subfolder(_, StackRatingSource::Prepared(keys)) => {
                            keys
                        }
                        _ => unreachable!("rating stack view requires complete keys"),
                    };
                    view.set_rating_order(spec, Arc::clone(keys));
                }
                let view = Arc::new(view);
                let (items, metas) = view.materialize_aggregated();
                let order = StackCandidateOrder::new(items, metas);
                #[cfg(test)]
                let order = {
                    let mut order = order;
                    order.read_failures = worker_source.read_failures.clone();
                    order
                };
                let read = read_stack_candidate(
                    order,
                    worker_source.available_edits,
                    worker_source.rating_available,
                    worker_source.tags_available,
                    &cancel_w,
                    worker_source.visibility.clone(),
                    worker_source.logical_container.clone(),
                );
                let _ = tx.send(Ok(Some(StackGroupReady {
                    view,
                    read,
                    rule,
                    error,
                })));
                if let Some(ctx) = repaint {
                    ctx.request_repaint();
                }
            });
        if spawned.is_err() {
            self.stack_script_error =
                Some("スタックスクリプトのワーカーを起動できませんでした".into());
            return;
        }
        self.stack_script_pending = Some(StackPreparePending::Grouping(StackScriptPending {
            cancel,
            rx,
            source,
            context_id,
            items_generation,
            item_count,
            sequence,
            existing_keys,
            folder_signature,
            retry_attempt,
        }));
    }

    fn spawn_stack_group_read(
        &mut self,
        ctx: &egui::Context,
        source: Arc<StackGroupingSource>,
        view: Arc<StackView>,
        order: StackCandidateOrder,
        rule: Option<String>,
        error: Option<String>,
        existing_keys: std::collections::HashSet<String>,
        folder_signature: Option<crate::app::folder_scan::FolderScanSignature>,
        retry_attempt: u8,
    ) {
        self.cancel_stack_script_pending();
        let sequence = self.stack_request_sequence;
        let context_id = self.virtual_list_context_id();
        let items_generation = self.items_generation;
        let item_count = self.items.len();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let repaint = ctx.clone();
        let availability = source.available_edits;
        let rating_available = source.rating_available;
        let tags_available = source.tags_available;
        let visibility = source.visibility.clone();
        let logical_container = source.logical_container.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        #[cfg(test)]
        let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
        let spawned = std::thread::Builder::new()
            .name("stack-group-read".into())
            .spawn(move || {
                #[cfg(test)]
                let _test_epoch_scope =
                    test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
                let read = read_stack_candidate(
                    order,
                    availability,
                    rating_available,
                    tags_available,
                    &worker_cancel,
                    visibility.clone(),
                    logical_container,
                );
                let _ = tx.send(Ok(Some(StackGroupReady {
                    view,
                    read,
                    rule,
                    error,
                })));
                repaint.request_repaint();
            });
        if spawned.is_err() {
            self.schedule_stack_retry(
                ctx,
                StackRetrySource::GroupFresh(source, existing_keys, folder_signature),
                true,
                retry_attempt,
            );
            return;
        }
        self.stack_script_pending = Some(StackPreparePending::Grouping(StackScriptPending {
            cancel,
            rx,
            source,
            context_id,
            items_generation,
            item_count,
            sequence,
            existing_keys,
            folder_signature,
            retry_attempt,
        }));
    }

    /// Accept only a candidate prepared for the mounted bundle and its exact source order.
    pub(crate) fn poll_stack_script(&mut self, ctx: &egui::Context) {
        if self.delete_pending.is_some() || self.subfolder_stack_sort_adoption_pending() {
            return;
        }
        let Some(pending) = self.stack_script_pending.take() else {
            return;
        };
        match pending {
            StackPreparePending::Extracting(pending) => self.poll_stack_extracting(ctx, pending),
            StackPreparePending::Grouping(pending) => self.poll_stack_grouping(ctx, pending),
            StackPreparePending::Switching(pending) => self.poll_stack_switch(ctx, pending),
            StackPreparePending::Retry(pending) => self.poll_stack_retry(ctx, pending),
        }
    }

    fn poll_stack_extracting(&mut self, ctx: &egui::Context, mut pending: StackExtractPending) {
        let current = !pending.cancel.load(Ordering::Relaxed)
            && self.stack_mode_requested
            && !self.stack_showing_flat
            && self.stack_view.is_none()
            && self.virtual_list_context_id() == pending.context_id
            && self.items_generation == pending.items_generation
            && self.items.len() == pending.item_count
            && self.stack_request_sequence == pending.sequence
            && self
                .current_folder
                .as_ref()
                .is_some_and(|folder| crate::folder_tree::path_eq(folder, &pending.source.folder))
            && match &pending.source.listing {
                StackListingSource::Normal(_, _) => true,
                StackListingSource::Subfolder(entries, _) => self
                    .subfolder_expansion_snapshot
                    .as_ref()
                    .is_some_and(|snapshot| Arc::ptr_eq(&snapshot.entries, entries)),
            };
        if !current {
            return;
        }
        if !self.stack_group_config_current(&pending.source) {
            self.rebase_stack_group_source(
                ctx,
                &pending.source,
                pending.existing_keys,
                pending.folder_signature,
            );
            ctx.request_repaint();
            return;
        }
        let start = pending.source.items.len();
        let end = (start + 2048).min(pending.item_count);
        pending
            .source
            .items
            .extend(self.items[start..end].iter().cloned());
        pending
            .source
            .image_metas
            .extend_from_slice(&self.image_metas[start..end]);
        if end < pending.item_count {
            self.stack_script_pending = Some(StackPreparePending::Extracting(pending));
            ctx.request_repaint();
        } else {
            self.spawn_stack_grouping_source(
                Arc::new(pending.source),
                pending.existing_keys,
                pending.folder_signature,
                0,
            );
        }
    }

    fn stack_prepared_stamps_current(prepared: &StackPreparedItems) -> bool {
        crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(prepared.edits.stamp)
            && crate::rating_db::RATING_WRITES.accepts(prepared.rating_stamp)
            && crate::tags_db::TAG_WRITES.accepts(prepared.tag_stamp)
    }

    fn stack_group_config_current(&self, source: &StackGroupingSource) -> bool {
        source.visibility == self.settings.file_type_visibility
            && source.separator == self.settings.stack_separator
            && source.script_enabled == self.settings.stack_script_enabled
            && source.display_order == self.settings.grid_display_order
    }

    fn rebase_stack_group_source(
        &mut self,
        ctx: &egui::Context,
        source: &StackGroupingSource,
        existing_keys: std::collections::HashSet<String>,
        folder_signature: Option<crate::app::folder_scan::FolderScanSignature>,
    ) {
        if source.visibility != self.settings.file_type_visibility {
            self.apply_file_type_visibility_change(ctx);
            return;
        }
        // Separator, script and display-order changes re-group the same listing. Its captured
        // sort request remains valid until an explicit listing preparation replaces it.
        self.spawn_stack_script_worker_with_intent(
            source.folder.clone(),
            source.listing.clone(),
            self.settings.stack_separator,
            source.order,
            existing_keys,
            folder_signature,
            self.settings.stack_script_enabled,
            source.group_per_parent,
            source.hydration_intent.clone(),
            source.origin,
        );
    }

    fn poll_stack_grouping(&mut self, ctx: &egui::Context, pending: StackScriptPending) {
        let current = self.stack_mode_requested
            && !self.stack_showing_flat
            && self.stack_view.is_none()
            && self.virtual_list_context_id() == pending.context_id
            && self.items_generation == pending.items_generation
            && self.items.len() == pending.item_count
            && self.stack_request_sequence == pending.sequence
            && match &pending.source.listing {
                StackListingSource::Normal(_, _) => true,
                StackListingSource::Subfolder(entries, _) => self
                    .subfolder_expansion_snapshot
                    .as_ref()
                    .is_some_and(|snapshot| Arc::ptr_eq(&snapshot.entries, entries)),
            }
            && self
                .current_folder
                .as_ref()
                .is_some_and(|folder| crate::folder_tree::path_eq(folder, &pending.source.folder));
        if !current {
            pending.cancel.store(true, Ordering::Relaxed);
            return;
        }
        if !self.stack_group_config_current(&pending.source) {
            pending.cancel.store(true, Ordering::Relaxed);
            self.rebase_stack_group_source(
                ctx,
                &pending.source,
                pending.existing_keys,
                pending.folder_signature,
            );
            ctx.request_repaint();
            return;
        }
        // Main fullscreen retains the old list. A detached window is parked only when the
        // complete candidate is accepted, preserving the existing park timing.
        if self.fullscreen_idx.is_some() && !self.viewer_session_is_detached() {
            self.stack_script_pending = Some(StackPreparePending::Grouping(pending));
            return;
        }
        let received = match pending.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                self.stack_script_pending = Some(StackPreparePending::Grouping(pending));
                return;
            }
            Err(TryRecvError::Disconnected) => Err("stack worker disconnected".into()),
        };
        let ready = match received {
            Ok(Some(ready)) => ready,
            outcome => {
                if let Err(error) = outcome {
                    crate::logger::log(format!("stack grouping failed: {error}"));
                }
                self.schedule_stack_retry(
                    ctx,
                    StackRetrySource::GroupFresh(
                        pending.source,
                        pending.existing_keys,
                        pending.folder_signature,
                    ),
                    true,
                    pending.retry_attempt,
                );
                return;
            }
        };
        let StackGroupReady {
            view,
            read,
            rule,
            error,
        } = ready;
        // Finishing an outgoing draft advances page-edit stamps. Do this before
        // validating the candidate, so a pre-save projection is prepared again.
        self.end_page_edit_tools_for_viewer_item_change("stack_grouping");
        let valid = read
            .result
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .is_some_and(StackReadData::stamps_current);
        if !valid {
            let failed = read.result.is_err();
            if let Err(problem) = &read.result {
                crate::logger::log(format!("stack prepare failed: {problem}"));
            }
            self.schedule_stack_retry(
                ctx,
                StackRetrySource::GroupReady(
                    pending.source,
                    view,
                    read.order,
                    rule,
                    error,
                    pending.existing_keys,
                    pending.folder_signature,
                ),
                failed,
                pending.retry_attempt,
            );
            return;
        }
        let prepared = read.into_prepared().unwrap().unwrap();
        #[cfg(windows)]
        if self.fullscreen_idx.is_some() {
            self.park_detached_session_for_stack_aggregation(ctx);
        }
        // Accepting a background aggregate is a viewer end only when this
        // context owns a session; a cold list-only PDF keeps its prompt.
        if self.projected_viewer_session_open() {
            self.close_fullscreen();
        }
        self.apply_stack_group_ready(
            pending.source.folder.clone(),
            match &pending.source.listing {
                StackListingSource::Normal(_, _) => {
                    crate::app::book_materialization::ProjectionRecipe::OrdinaryList
                }
                StackListingSource::Subfolder(_, _) => {
                    crate::app::book_materialization::ProjectionRecipe::ExtractedResult(
                        crate::app::book_materialization::ExtractedSurface::SubfolderExpansion,
                    )
                }
            },
            pending.source.hydration_intent.clone(),
            pending.source.origin,
            pending.existing_keys,
            pending.folder_signature,
            view,
            prepared,
            rule,
            error,
            matches!(
                &pending.source.listing,
                StackListingSource::Normal(_, StackRatingSource::ReadFailed)
            ),
        );
    }

    fn apply_stack_group_ready(
        &mut self,
        folder: PathBuf,
        recipe: crate::app::book_materialization::ProjectionRecipe,
        hydration_intent: crate::app::StartupListIntent,
        origin: StackGroupingOrigin,
        existing_keys: std::collections::HashSet<String>,
        folder_signature: Option<crate::app::folder_scan::FolderScanSignature>,
        view: Arc<StackView>,
        prepared: StackPreparedItems,
        rule: Option<String>,
        error: Option<String>,
        rating_read_failed: bool,
    ) {
        let collapsible = view.has_collapsible_stack();
        let is_subfolder_expansion_stack =
            crate::folder_tree::path_eq(&folder, &crate::app::subfolder_expansion_synthetic_path());
        let pin_map = std::mem::take(&mut self.folder_pin_map);
        // Resolve against this exact candidate order; script groups and subfolder members
        // can share display names. The accepted hydration owns this final cursor tail.
        let select = self
            .stack_selection_target
            .take()
            .and_then(|target| match target {
                StackSelectionTarget::MemberPath(path) => view
                    .aggregated_index_for_member_path(&path)
                    .or_else(|| {
                        prepared.items.iter().position(|item| {
                            item.drag_source_path().is_some_and(|candidate| {
                                crate::folder_tree::path_eq(candidate, &path)
                            })
                        })
                    })
                    .map(StackSelection::Select),
                #[cfg(test)]
                StackSelectionTarget::GroupKey(key) => view
                    .aggregated_index_for_group_key(&key)
                    .map(StackSelection::Select),
                StackSelectionTarget::Clear => Some(StackSelection::Clear),
            });
        self.start_loading_stack_items(
            folder,
            recipe,
            prepared,
            existing_keys,
            folder_signature,
            pin_map,
            select,
            hydration_intent,
        );
        if is_subfolder_expansion_stack {
            self.restore_subfolder_expansion_view_state_after_items_install();
        }
        self.stack_mode_requested = true;
        self.stack_view = Some(view);
        self.stack_active_rule = rule.clone();
        self.stack_script_error = error.clone();
        let stack_notice = if error.is_some() {
            Some(
                "スタックのスクリプトでエラー。既定ルールで表示します (詳細はヘルプ参照)"
                    .to_owned(),
            )
        } else if !collapsible && origin == StackGroupingOrigin::ExplicitToggle {
            Some("まとめられるスタックがありませんでした (分類ルールはヘルプ参照)".to_owned())
        } else if let Some(rule) = rule.filter(|_| collapsible) {
            Some(format!("スタック: 「{rule}」でまとめました"))
        } else {
            None
        };
        if rating_read_failed {
            let mut notice = "評価順を読み取れなかったため、名前順で表示しました".to_owned();
            if let Some(stack_notice) = stack_notice {
                notice.push('\n');
                notice.push_str(&stack_notice);
            }
            self.show_feedback_warning(notice);
        } else if let Some(stack_notice) = stack_notice {
            self.show_feedback_warning(stack_notice);
        }
    }

    fn start_stack_switch(
        &mut self,
        ctx: &egui::Context,
        view: Arc<StackView>,
        target: StackSwitchTarget,
    ) {
        self.start_stack_switch_with_order(ctx, view, target, None, 0);
    }

    fn start_stack_switch_with_order(
        &mut self,
        ctx: &egui::Context,
        view: Arc<StackView>,
        target: StackSwitchTarget,
        orders: Option<(StackCandidateOrder, Option<StackCandidateOrder>)>,
        retry_attempt: u8,
    ) {
        self.cancel_stack_script_pending();
        let sequence = self.stack_request_sequence;
        let context_id = self.virtual_list_context_id();
        let items_generation = self.items_generation;
        let item_count = self.items.len();
        let available_edits = crate::app::page_edit_snapshot::PageEditAvailability::for_app(self);
        let rating_available = self.rating_db.is_some();
        let tags_available = self.tags_db.is_some();
        let visibility = self.listing_file_type_visibility().clone();
        let worker_visibility = visibility.clone();
        let logical_container = self.archive_source_override.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let worker_view = Arc::clone(&view);
        let repaint = ctx.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        #[cfg(test)]
        let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
        let spawned = std::thread::Builder::new()
            .name("stack-view-prepare".into())
            .spawn(move || {
                #[cfg(test)]
                let _test_epoch_scope =
                    test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
                let (target_order, retained_order) = match orders {
                    Some(orders) => orders,
                    None => {
                        let (items, metas) = match target {
                            StackSwitchTarget::Flat { .. } => worker_view.materialize_flat(),
                            StackSwitchTarget::Aggregated { .. } => {
                                worker_view.materialize_aggregated()
                            }
                        };
                        let retained =
                            matches!(target, StackSwitchTarget::Flat { .. }).then(|| {
                                let (items, metas) = worker_view.materialize_aggregated();
                                StackCandidateOrder::new(items, metas)
                            });
                        (StackCandidateOrder::new(items, metas), retained)
                    }
                };
                let target_read = read_stack_candidate(
                    target_order,
                    available_edits,
                    rating_available,
                    tags_available,
                    &worker_cancel,
                    worker_visibility.clone(),
                    logical_container.clone(),
                );
                let retained_aggregate = retained_order.map(|order| {
                    read_stack_candidate(
                        order,
                        available_edits,
                        rating_available,
                        tags_available,
                        &worker_cancel,
                        worker_visibility.clone(),
                        logical_container.clone(),
                    )
                });
                let _ = tx.send(StackSwitchReady {
                    target: target_read,
                    retained_aggregate,
                });
                repaint.request_repaint();
            });
        if spawned.is_err() {
            self.schedule_stack_retry(
                ctx,
                StackRetrySource::SwitchFresh(view, target),
                true,
                retry_attempt,
            );
            return;
        }
        self.stack_script_pending = Some(StackPreparePending::Switching(StackSwitchPending {
            visibility,
            cancel,
            rx,
            view,
            target,
            context_id,
            items_generation,
            item_count,
            sequence,
            retry_attempt,
        }));
    }

    fn poll_stack_switch(&mut self, ctx: &egui::Context, pending: StackSwitchPending) {
        let current = pending.visibility == *self.listing_file_type_visibility()
            && self.stack_mode_requested
            && self.virtual_list_context_id() == pending.context_id
            && self.items_generation == pending.items_generation
            && self.items.len() == pending.item_count
            && self.stack_request_sequence == pending.sequence
            && self
                .stack_view
                .as_ref()
                .is_some_and(|view| Arc::ptr_eq(view, &pending.view))
            && self
                .current_folder
                .as_ref()
                .is_some_and(|folder| crate::folder_tree::path_eq(folder, &pending.view.folder))
            && match pending.target {
                StackSwitchTarget::Flat { .. } => {
                    !self.stack_showing_flat && self.fullscreen_idx.is_none()
                }
                StackSwitchTarget::Aggregated { .. } => {
                    !self.stack_showing_flat
                        && self.fullscreen_idx.is_none()
                        && matches!(self.stack_return_state.as_ref(),
                            Some(StackReturnState::Refreshing { view } | StackReturnState::Recovering { view })
                                if Arc::ptr_eq(view, &pending.view))
                }
            };
        if !current {
            pending.cancel.store(true, Ordering::Relaxed);
            return;
        }
        let received = match pending.rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                self.stack_script_pending = Some(StackPreparePending::Switching(pending));
                return;
            }
            Err(TryRecvError::Disconnected) => {
                self.schedule_stack_retry(
                    ctx,
                    StackRetrySource::SwitchFresh(pending.view, pending.target),
                    true,
                    pending.retry_attempt,
                );
                return;
            }
        };
        let StackSwitchReady {
            target,
            retained_aggregate,
        } = received;
        let target_valid = target
            .result
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .is_some_and(StackReadData::stamps_current);
        let retained_valid = match retained_aggregate.as_ref() {
            Some(read) => read
                .result
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .is_some_and(StackReadData::stamps_current),
            None => matches!(pending.target, StackSwitchTarget::Aggregated { .. }),
        };
        if target_valid && retained_valid {
            let prepared = target.into_prepared().unwrap().unwrap();
            let retained = retained_aggregate.map(|read| read.into_prepared().unwrap().unwrap());
            self.apply_stack_switch_ready(prepared, retained, pending.view, pending.target);
            return;
        }
        let failed = target.result.is_err()
            || retained_aggregate
                .as_ref()
                .is_some_and(|read| read.result.is_err());
        for error in [
            target.result.as_ref().err(),
            retained_aggregate
                .as_ref()
                .and_then(|read| read.result.as_ref().err()),
        ]
        .into_iter()
        .flatten()
        {
            crate::logger::log(format!("stack view prepare failed: {error}"));
        }
        self.schedule_stack_retry(
            ctx,
            StackRetrySource::SwitchReady(
                pending.view,
                pending.target,
                target.order,
                retained_aggregate.map(|read| read.order),
            ),
            failed,
            pending.retry_attempt,
        );
    }

    fn apply_stack_switch_ready(
        &mut self,
        prepared: StackPreparedItems,
        retained_aggregate: Option<StackPreparedItems>,
        view: Arc<StackView>,
        target: StackSwitchTarget,
    ) {
        let select = match target {
            StackSwitchTarget::Flat { index } => Some(index),
            StackSwitchTarget::Aggregated { select } => select,
        };
        self.swap_stack_view_items(prepared, &view.folder, select);
        match target {
            StackSwitchTarget::Flat { index } => {
                self.stack_return_state = Some(StackReturnState::Ready {
                    view,
                    prepared: Box::new(
                        retained_aggregate.expect("flat switch has accepted aggregate"),
                    ),
                });
                self.stack_showing_flat = true;
                self.fs_open_intent_from_grid = true.into();
                self.open_fullscreen(index, crate::app::HistoryTrigger::UserChosen);
            }
            StackSwitchTarget::Aggregated { .. } => {
                self.stack_showing_flat = false;
                self.stack_return_state = None;
            }
        }
    }

    fn stack_writers_active() -> bool {
        crate::page_edit_write_epoch::PAGE_EDIT_WRITES
            .sample()
            .active_writers
            != 0
            || crate::rating_db::RATING_WRITES.sample().active_writers != 0
            || crate::tags_db::TAG_WRITES.sample().active_writers != 0
    }

    fn schedule_stack_retry(
        &mut self,
        ctx: &egui::Context,
        source: StackRetrySource,
        failed_read: bool,
        prior_attempt: u8,
    ) {
        let retry_attempt = if failed_read {
            prior_attempt.saturating_add(1)
        } else {
            0
        };
        let delay = if failed_read {
            crate::app::page_edit_snapshot::reconcile_retry_delay(retry_attempt)
        } else {
            std::time::Duration::ZERO
        };
        // Two failures at the 4 s cap (attempts 7 and 8) distinguish a transient lock from a
        // sustained outage. Release item input once, then keep the same capped retry alive.
        const STACK_RETURN_UNBLOCK_ATTEMPT: u8 = 8;
        if failed_read && retry_attempt >= STACK_RETURN_UNBLOCK_ATTEMPT {
            let returning_view = match &source {
                StackRetrySource::SwitchReady(view, StackSwitchTarget::Aggregated { .. }, ..)
                | StackRetrySource::SwitchFresh(view, StackSwitchTarget::Aggregated { .. }) => {
                    Some(Arc::clone(view))
                }
                _ => None,
            };
            if let Some(view) = returning_view
                && matches!(self.stack_return_state.as_ref(),
                    Some(StackReturnState::Refreshing { view: current }) if Arc::ptr_eq(current, &view))
            {
                self.stack_return_state = Some(StackReturnState::Recovering { view });
                self.show_feedback_warning(
                    "編集情報を更新できませんでした。自動で再試行します。".into(),
                );
            }
        }
        self.stack_script_pending = Some(StackPreparePending::Retry(StackRetryPending {
            visibility: self.settings.file_type_visibility.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
            source,
            context_id: self.virtual_list_context_id(),
            items_generation: self.items_generation,
            item_count: self.items.len(),
            sequence: self.stack_request_sequence,
            due: std::time::Instant::now() + delay,
            retry_attempt,
        }));
        if Self::stack_writers_active() {
            // Guard completion wakes the UI. One immediate repaint closes the race with a
            // writer that completes between the active sample and pending installation.
            ctx.request_repaint();
        } else if delay.is_zero() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(delay);
        }
    }

    fn poll_stack_retry(&mut self, ctx: &egui::Context, pending: StackRetryPending) {
        if pending.cancel.load(Ordering::Relaxed)
            || pending.visibility != self.settings.file_type_visibility
            || self.virtual_list_context_id() != pending.context_id
            || self.items_generation != pending.items_generation
            || self.items.len() != pending.item_count
            || self.stack_request_sequence != pending.sequence
            || !self.stack_mode_requested
        {
            return;
        }
        if Self::stack_writers_active() {
            self.stack_script_pending = Some(StackPreparePending::Retry(pending));
            return;
        }
        if std::time::Instant::now() < pending.due {
            ctx.request_repaint_after(
                pending
                    .due
                    .saturating_duration_since(std::time::Instant::now()),
            );
            self.stack_script_pending = Some(StackPreparePending::Retry(pending));
            return;
        }
        match pending.source {
            StackRetrySource::GroupFresh(source, existing_keys, folder_signature)
                if self.stack_view.is_none() && !self.stack_showing_flat =>
            {
                if self.stack_group_config_current(&source) {
                    self.spawn_stack_grouping_source(
                        source,
                        existing_keys,
                        folder_signature,
                        pending.retry_attempt,
                    );
                } else {
                    self.rebase_stack_group_source(ctx, &source, existing_keys, folder_signature);
                }
            }
            StackRetrySource::GroupReady(
                source,
                view,
                order,
                rule,
                error,
                existing_keys,
                folder_signature,
            ) if self.stack_view.is_none() && !self.stack_showing_flat => {
                if self.stack_group_config_current(&source) {
                    self.spawn_stack_group_read(
                        ctx,
                        source,
                        view,
                        order,
                        rule,
                        error,
                        existing_keys,
                        folder_signature,
                        pending.retry_attempt,
                    );
                } else {
                    self.rebase_stack_group_source(ctx, &source, existing_keys, folder_signature);
                }
            }
            StackRetrySource::SwitchReady(view, target, order, retained)
                if self
                    .stack_view
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &view)) =>
            {
                self.start_stack_switch_with_order(
                    ctx,
                    view,
                    target,
                    Some((order, retained)),
                    pending.retry_attempt,
                );
            }
            StackRetrySource::SwitchFresh(view, target)
                if self
                    .stack_view
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &view)) =>
            {
                self.start_stack_switch_with_order(ctx, view, target, None, pending.retry_attempt);
            }
            _ => {}
        }
    }

    /// スタックモードのトグルが使える状況か。
    /// 通常フォルダ、またはサブ展開スナップショット表示で有効。ZIP ツリー / PDF ページ一覧 /
    /// 検索 / タグ / 閲覧履歴 / ドライブ一覧などの特殊・仮想ビューでは無効。
    pub(crate) fn stack_mode_available(&self) -> bool {
        let regular_folder = self.current_folder_last_mtime.is_some();
        let subfolder_expansion = self.items_are_subfolder_expansion_view
            && self.subfolder_expansion_snapshot.is_some()
            && self.subfolder_expansion_pending.is_none()
            && self.subfolder_expansion_install_pending.is_none();
        self.current_folder.is_some()
            && (regular_folder || subfolder_expansion)
            && self.zip_nav.is_none()
            && !self.items_are_global_search_view
            && !self.items_are_tag_view
            && !self.items_are_reading_history_view
            && !self.items_are_drive_list
            && !self.global_search.active
            && !self.favsearch.active
            && !self.tag_view.active
            // Ctrl+F (現在地フィルタ) 中はトグル不可: トグルは load_folder 経由なので
            // search_filter / search_query が消えてしまうため。
            && !self.show_search_bar
            && self.search_filter.is_none()
            && self.search_pending.is_none()
    }

    /// スタックモードが ON か。トグルボタンの選択状態表示に使う。
    pub(crate) fn stack_mode_on(&self) -> bool {
        self.stack_mode_requested
    }

    /// 集約グリッドを表示中か (= スタックモード ON かつフラット読書フルスクリーン中でない)。
    /// グリッドのセルクリック → フラットフルスクリーンへ入れる状態かの判定に使う。
    pub(crate) fn stack_mode_aggregated(&self) -> bool {
        self.stack_view.is_some() && !self.stack_showing_flat
    }

    /// An explicit cursor or load hint on provisional rows supersedes entry positioning.
    /// Keep identity, never a raw index: grouping can remove rows before this item.
    pub(crate) fn remember_pending_stack_selection(&mut self, intent: StackSelectionIntent) {
        if !self.stack_mode_requested
            || self.stack_view.is_some()
            || self.stack_script_pending.is_none()
        {
            return;
        }
        self.stack_selection_target = match intent {
            StackSelectionIntent::ExplicitClear => Some(StackSelectionTarget::Clear),
            // Empty visibility or a hidden load hint can leave no cursor without a
            // deselection request. Only the caller's explicit intent can create Clear.
            StackSelectionIntent::Current => self.selected.and_then(|index| {
                self.items
                    .get(index)
                    .and_then(GridItem::drag_source_path)
                    .map(|path| StackSelectionTarget::MemberPath(path.to_path_buf()))
            }),
        };
    }

    /// Only an unfinished, current grouping owns selection and feedback intent.
    /// The target's None is that request's deliberate lack of a selection hint.
    pub(crate) fn pending_subfolder_stack_selection_request(
        &self,
    ) -> Option<(Option<StackSelectionTarget>, StackGroupingOrigin)> {
        if !self.items_are_subfolder_expansion_view
            || !self.stack_mode_requested
            || self.stack_showing_flat
            || self.stack_view.is_some()
        {
            return None;
        }
        let (source, cancel, context, generation, count, sequence) =
            match self.stack_script_pending.as_ref()? {
                StackPreparePending::Extracting(p) => (
                    &p.source,
                    &p.cancel,
                    p.context_id,
                    p.items_generation,
                    p.item_count,
                    p.sequence,
                ),
                StackPreparePending::Grouping(p) => (
                    p.source.as_ref(),
                    &p.cancel,
                    p.context_id,
                    p.items_generation,
                    p.item_count,
                    p.sequence,
                ),
                StackPreparePending::Retry(p) => match &p.source {
                    StackRetrySource::GroupFresh(source, ..)
                    | StackRetrySource::GroupReady(source, ..) => (
                        source.as_ref(),
                        &p.cancel,
                        p.context_id,
                        p.items_generation,
                        p.item_count,
                        p.sequence,
                    ),
                    _ => return None,
                },
                _ => return None,
            };
        let StackListingSource::Subfolder(entries, _) = &source.listing else {
            return None;
        };
        if cancel.load(Ordering::Relaxed)
            || context != self.virtual_list_context_id()
            || generation != self.items_generation
            || count != self.items.len()
            || sequence != self.stack_request_sequence
            || !self
                .current_folder
                .as_ref()
                .is_some_and(|folder| crate::folder_tree::path_eq(folder, &source.folder))
            || !self
                .subfolder_expansion_snapshot
                .as_ref()
                .is_some_and(|snapshot| Arc::ptr_eq(&snapshot.entries, entries))
        {
            return None;
        }
        Some((self.stack_selection_target.clone(), source.origin))
    }

    /// 現在カーソル位置 (selected) のセルの代表画像/動画パス。スタックトグルで被写体を保つため。
    /// 通常セル (Image/Video) はそのパス、スタックセルは代表画像、コンテナは `None`。
    pub(crate) fn current_selected_representative_path(&self) -> Option<std::path::PathBuf> {
        let idx = self.selected?;
        match self.items.get(idx)? {
            GridItem::Image(p) | GridItem::Video(p) => Some(p.clone()),
            GridItem::Stack { representative, .. } => Some(representative.clone()),
            _ => None,
        }
    }

    /// スタックモードを切り替える。同一フォルダを再読込して集約 / 通常を作り直す
    /// (folder_changes=false なので `stack_mode_requested` は維持される)。
    pub(crate) fn toggle_stack_mode(&mut self) {
        if !self.stack_mode_available() {
            self.show_feedback_warning("スタック表示は通常フォルダまたはサブ展開で使えます".into());
            return;
        }
        if self.items_are_subfolder_expansion_view {
            self.toggle_subfolder_stack_mode();
            return;
        }
        if self.current_folder.is_none() {
            return;
        }
        self.prepare_stack_mode_for_reload(!self.stack_mode_requested);
        self.reload_current_folder_for_stack_toggle();
        self.show_stack_toggle_feedback();
    }

    /// Shared by the stack toggle and manual-order entry. The caller owns the
    /// reload, so a sort transition does not start a second listing replacement.
    pub(crate) fn prepare_stack_mode_for_reload(&mut self, requested: bool) {
        // トグル前のカーソル画像 (代表パス) を捕まえ、トグル後も同じ被写体に留まるようにする。
        let target = self.current_selected_representative_path();
        // 通常フォルダでの選択は名前ベースの select_after_load で復元する (ON 時の計算中の
        // 通常表示 / OFF 時の最終表示の両方で効く)。ON 時の最終的な集約ビューでは、その画像を
        // 含むスタックセルへ apply_stack_script_result が選択し直す。
        if let Some(name) = target
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
        {
            self.select_after_load = Some(name.to_string().into());
        }
        self.stack_mode_requested = requested;
        self.stack_selection_target = if self.stack_mode_requested {
            target.map(StackSelectionTarget::MemberPath)
        } else {
            None
        };
    }

    fn show_stack_toggle_feedback(&mut self) {
        // スクリプトをワーカーで計算中 (async) のときは、ここではトーストしない。完了時に
        // poll_stack_script が採用ルール / 失敗 / 非該当のトーストを出す。
        if self.stack_mode_requested && self.stack_script_pending.is_none() {
            // スクリプトが失敗して既定ルールへフォールバックした場合は最優先で知らせる。
            if self.stack_script_error.is_some() {
                self.show_feedback_error(
                    "スタックのスクリプトでエラー。既定ルールで表示します (詳細はヘルプ参照)"
                        .into(),
                );
            } else if self
                .stack_view
                .as_ref()
                .is_some_and(|sv| !sv.has_collapsible_stack())
            {
                self.show_feedback_warning(
                    "まとめられるスタックがありませんでした (分類ルールはヘルプ参照)".into(),
                );
            } else if let Some(rule) = self.stack_active_rule.clone() {
                // 採用された分類ルール名をトーストで知らせる (どのルールが当たったか可視化)。
                self.show_feedback_toast(format!("スタック: 「{rule}」でまとめました"));
            }
        }
    }

    /// サブ展開ビュー上でスタック表示を切り替える。
    ///
    /// ON: 現在のサブ展開一覧を親フォルダ単位で分類し、同じ合成ビューに集約セルを表示する。
    /// OFF: 保持済みスナップショットを再インストールして、サブ展開のフラット一覧へ戻す。
    pub(crate) fn toggle_subfolder_stack_mode(&mut self) {
        let target = self.current_selected_representative_path();
        self.cancel_stack_script_pending();
        self.stack_active_rule = None;
        self.stack_script_error = None;

        if self.stack_mode_requested {
            self.stack_mode_requested = false;
            self.stack_selection_target = None;
            self.stack_view = None;
            self.stack_return_state = None;
            self.stack_showing_flat = false;
            if self.reinstall_subfolder_expansion_snapshot() {
                if let Some(target) = target
                    && let Some(idx) = self.items.iter().position(|item| match item {
                        GridItem::Image(path) | GridItem::Video(path) => {
                            crate::folder_tree::path_eq(path, &target)
                        }
                        _ => false,
                    })
                {
                    self.move_grid_cursor(Some(idx), crate::app::GridCursorIntent::Automatic);
                    self.grid_scroll.set_reveal_requested(true);
                }
            } else if let Some(root) = self.subfolder_expansion_root.clone() {
                let roots = if self.subfolder_expansion_roots.is_empty() {
                    vec![root.clone()]
                } else {
                    self.subfolder_expansion_roots.clone()
                };
                self.start_subfolder_expansion_scan_roots_with_cause(
                    root,
                    roots,
                    crate::auto_aspect::AutoAspectResetCause::Reload,
                );
            }
            return;
        }

        if self.subfolder_expansion_snapshot.is_none() {
            self.show_feedback_warning("サブ展開のスナップショットがありません".into());
            return;
        }

        self.start_subfolder_stack_grouping_with_origin(
            target.map(StackSelectionTarget::MemberPath),
            crate::app::StartupListIntent::InternalInstall,
            StackGroupingOrigin::ExplicitToggle,
        );
    }

    pub(crate) fn start_subfolder_stack_grouping(
        &mut self,
        target: Option<StackSelectionTarget>,
        intent: crate::app::StartupListIntent,
    ) {
        self.start_subfolder_stack_grouping_with_origin(
            target,
            intent,
            StackGroupingOrigin::ListingRefresh,
        );
    }

    pub(crate) fn start_subfolder_stack_grouping_with_origin(
        &mut self,
        target: Option<StackSelectionTarget>,
        intent: crate::app::StartupListIntent,
        origin: StackGroupingOrigin,
    ) {
        let Some(snapshot) = self.subfolder_expansion_snapshot.as_ref() else {
            return;
        };
        let listing = StackListingSource::Subfolder(
            Arc::clone(&snapshot.entries),
            snapshot.stack_rating_source.clone(),
        );
        self.stack_mode_requested = true;
        self.stack_selection_target = target;
        self.stack_showing_flat = false;
        self.stack_view = None;
        self.stack_return_state = None;
        let order = snapshot.stack_order_request;
        self.spawn_stack_script_worker_with_intent(
            crate::app::subfolder_expansion_synthetic_path(),
            listing,
            self.settings.stack_separator,
            order,
            std::collections::HashSet::new(),
            None,
            self.settings.stack_script_enabled,
            true,
            intent,
            origin,
        );
    }

    /// 集約グリッドでメディアセル (スタック / 単独画像 / 動画) を開いたとき、フラット読書
    /// フルスクリーンへ入る。`agg_idx` は集約 `self.items` の index。コンテナ (passthrough) は
    /// `false` を返して通常ナビ (フォルダ/ZIP/PDF を開く) に委ねる。戻り値 true = ここで処理した。
    ///
    /// `from_double_click` = ダブルクリック経由か (動画の場合に 2 打目の play/pause トグルを
    /// 抑制するため)。通常の grid→fullscreen 経路と同じ開幕ガードをここで張る。
    pub(crate) fn stack_try_open_from_grid(
        &mut self,
        ctx: &egui::Context,
        agg_idx: usize,
        from_double_click: bool,
    ) -> bool {
        self.stack_try_open_from_grid_with_admission(ctx, agg_idx, from_double_click)
            .handled
    }

    pub(crate) fn stack_try_open_from_grid_with_admission(
        &mut self,
        ctx: &egui::Context,
        agg_idx: usize,
        from_double_click: bool,
    ) -> crate::app::ActionRouteResult {
        if !self.grid_item_input_allowed() {
            return crate::app::ActionRouteResult::new(true, crate::app::ActionAdmission::Rejected);
        }
        if !self.stack_mode_aggregated() {
            return crate::app::ActionRouteResult::new(
                false,
                crate::app::ActionAdmission::Rejected,
            );
        }
        let flat_idx = self
            .stack_view
            .as_ref()
            .and_then(|sv| sv.flat_index_for_aggregated(agg_idx));
        let Some(flat_idx) = flat_idx else {
            // passthrough コンテナ → フルスクリーンでなく通常ナビへ。
            return crate::app::ActionRouteResult::new(
                false,
                crate::app::ActionAdmission::Rejected,
            );
        };
        #[cfg(not(windows))]
        let _ = ctx;
        // items をフラット配列へ差し替える前に、集約セルの path で same-media 前面化を
        // 判定する。別 media/still のときだけ現 active context を先に park する。
        // (review-v2.3.0 追補4: stack flat grid open)
        #[cfg(windows)]
        if let std::ops::ControlFlow::Break(admission) = self
            .prepare_detached_context_for_grid_open_with_admission(
                ctx,
                agg_idx,
                crate::app::GridOpenListChange::Replace,
            )
        {
            return crate::app::ActionRouteResult::new(true, admission);
        }
        // 開幕ガード (通常の grid open 経路と同じ):
        // - Enter で開いた同フレームに fullscreen 側が同じ Enter を拾って即 close するのを防ぐ
        //   (Enter が押下されていなければ fullscreen 側初フレームで自動リセットされるので、
        //    click/gamepad 経由で立てても無害)。
        self.fs_suppress_enter_close_until_release = true;
        // - ダブルクリックで動画を開いたとき、2 打目クリックが fullscreen の動画 play/pause を
        //   トグルしないよう抑制する (静止画は open_fullscreen の focus-regain グレースで足りる)。
        if from_double_click && matches!(self.items.get(agg_idx), Some(GridItem::Video(_))) {
            let _ = self.arm_fs_primary_suppression(
                ctx,
                crate::ui_fullscreen::FullscreenPrimarySuppressionReason::Other,
            );
        }
        self.capture_main_list_restore_cursor();
        self.stack_enter_flat_fullscreen(ctx, flat_idx);
        crate::app::ActionRouteResult::new(true, crate::app::ActionAdmission::Accepted)
    }

    /// フラット読書ビュー (全画像を展開した並び) へ `self.items` を差し替え、`flat_idx` を
    /// フルスクリーンで開く。
    ///
    /// Worker が prepared items と exact-key 投影を返した後、軽量ビュー切替の
    /// 後始末 (idx 状態 + キュー破棄 / visible_indices 再構築) を必ず行う。これを怠ると旧 (集約) ビューの stale な
    /// `visible_indices` が範囲外参照 panic を起こす (Codex P1)。
    fn stack_enter_flat_fullscreen(&mut self, ctx: &egui::Context, flat_idx: usize) {
        let Some(view) = self.stack_view.as_ref().map(Arc::clone) else {
            return;
        };
        self.start_stack_switch(ctx, view, StackSwitchTarget::Flat { index: flat_idx });
    }

    /// フルスクリーン中の `Shift+↓↑`: 次/前のスタックの先頭画像へジャンプする。
    /// フラット読書ビューでないときは `false` (= 呼び出し側が通常のページ送りに委ねる)。
    /// 端では stack ジャンプ可能位置が無いので `true` (消費) のまま no-op にする。
    pub(crate) fn stack_jump(&mut self, ctx: &egui::Context, forward: bool) -> bool {
        if !self.stack_showing_flat {
            return false;
        }
        let Some(cur) = self.fullscreen_idx else {
            return false;
        };
        let target = self
            .stack_view
            .as_ref()
            .and_then(|sv| sv.stack_jump_target(cur, forward));
        if let Some(t) = target {
            self.open_fullscreen_from_fs_navigation(ctx, t, crate::app::HistoryTrigger::UserChosen);
        }
        true
    }

    /// フラットフルスクリーンが閉じたら集約グリッドへ戻す (毎フレーム reconcile、
    /// `render_grid` の直前で呼ぶ)。スタックモードが解除済み (フォルダナビ等) なら何もしない。
    pub(crate) fn stack_reconcile_after_fullscreen_close(&mut self, ctx: &egui::Context) {
        if self.delete_pending.is_some() {
            return;
        }
        if self.fullscreen_idx.is_some() {
            return;
        }
        let state = self.stack_return_state.take();
        if let Some(StackReturnState::Ready { view, prepared }) = state {
            if !self.stack_showing_flat
                || !self
                    .stack_view
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &view))
            {
                return;
            }
            let select = self
                .selected
                .and_then(|flat| view.group_of_flat_index(flat))
                .map(|group| view.aggregated_index_of_group(group));
            let current = Self::stack_prepared_stamps_current(&prepared);
            self.swap_stack_view_items(*prepared, &view.folder, select);
            self.stack_showing_flat = false;
            if !current {
                self.stack_return_state = Some(StackReturnState::Refreshing {
                    view: Arc::clone(&view),
                });
                self.start_stack_switch(ctx, view, StackSwitchTarget::Aggregated { select });
            }
            return;
        }
        let (view, recovering) = match state {
            Some(StackReturnState::Refreshing { view }) => (view, false),
            Some(StackReturnState::Recovering { view }) => (view, true),
            _ => return,
        };
        if !self
            .stack_view
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &view))
        {
            return;
        }
        self.stack_return_state = Some(if recovering {
            StackReturnState::Recovering {
                view: Arc::clone(&view),
            }
        } else {
            StackReturnState::Refreshing {
                view: Arc::clone(&view),
            }
        });
        if self.stack_script_pending.is_none() {
            self.start_stack_switch(
                ctx,
                view,
                StackSwitchTarget::Aggregated {
                    select: self.selected,
                },
            );
        }
    }

    fn other_location_navigation_pending(&self) -> bool {
        self.rating_view_pending
            .as_ref()
            .is_some_and(|pending| pending.navigation.is_some())
            || self
                .top_level_grid_view
                .history_navigation_transition()
                .is_some()
    }

    pub(crate) fn location_navigation_pending(&self) -> bool {
        self.other_location_navigation_pending()
            || self.direct_navigation_scan_pending()
            || self.drive_jump_pending()
            || self.main_startup_scan_elapsed().is_some()
    }

    /// Grace is visual only: item input is blocked immediately. Existing history/rating
    /// waits keep their immediate indicator, even if a physical scan is also pending.
    #[cfg(test)]
    pub(crate) fn direct_navigation_wait_overlay_delay(&self) -> Option<std::time::Duration> {
        self.direct_navigation_wait_overlay_delay_at(std::time::Instant::now())
    }

    pub(crate) fn direct_navigation_wait_overlay_delay_at(
        &self,
        now: std::time::Instant,
    ) -> Option<std::time::Duration> {
        if self.other_location_navigation_pending() {
            return None;
        }
        let elapsed = self
            .direct_navigation_scan_elapsed_at(now)
            .or_else(|| self.drive_jump_elapsed())
            .or_else(|| self.main_startup_scan_elapsed_at(now))
            .or_else(|| self.view_order_refresh_scan_elapsed_at(now))?;
        (elapsed < DIRECT_NAVIGATION_WAIT_GRACE).then(|| DIRECT_NAVIGATION_WAIT_GRACE - elapsed)
    }

    pub(crate) fn grid_item_input_block(&self) -> Option<GridItemInputBlock> {
        if self.direct_navigation_scan_pending()
            || self.drive_jump_pending()
            || self.main_startup_scan_elapsed().is_some()
        {
            Some(GridItemInputBlock::DirectNavigationScan)
        } else if self.view_order_refresh_scan_pending() {
            Some(GridItemInputBlock::ViewOrderRefreshScan)
        } else if self.book_structural_op.is_some() {
            Some(GridItemInputBlock::BookStructuralOperation)
        } else if self.image_folder_zip_operation.is_some() {
            Some(GridItemInputBlock::ImageFolderZip)
        } else if self.location_navigation_pending() {
            Some(GridItemInputBlock::LocationNavigation)
        } else if matches!(self.stack_return_state.as_ref(), Some(StackReturnState::Refreshing { view })
            if self.stack_view.as_ref().is_some_and(|current| Arc::ptr_eq(current, view)))
        {
            Some(GridItemInputBlock::StackRefresh)
        } else if self.detached_viewer_editing_blocks_grid_input() {
            // The open boundary exempts only this reason. Existing ownership
            // barriers must keep precedence when editing overlaps their wait.
            Some(GridItemInputBlock::DetachedViewerEditing)
        } else {
            None
        }
    }

    /// All item input (key, pointer, touch, ring, gamepad and menu) shares this gate.
    pub(crate) fn grid_item_input_allowed(&self) -> bool {
        self.grid_item_input_block().is_none()
    }

    /// The App-wide draft belongs to the foreground context, never a temporarily mounted sibling.
    pub(crate) fn detached_viewer_editing_blocks_grid_input(&self) -> bool {
        #[cfg(windows)]
        {
            self.page_edit_tools_owned_by_projected_context()
                && self.current_viewer_session_is_detached_or_switching()
                && !self.detached_viewer_independent_active
                && self.is_overlay_edit_mode_active()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// Called only when an input was rejected. Merely querying the gate must stay silent.
    pub(crate) fn notify_detached_viewer_editing_grid_input_blocked(
        &mut self,
        ctx: &eframe::egui::Context,
    ) {
        let frame = ctx.cumulative_frame_nr();
        let already_notified = ctx.data_mut(|data| {
            let id = eframe::egui::Id::unique("detached_viewer_editing_grid_notice_frame");
            let already = data.get_temp::<u64>(id) == Some(frame);
            data.insert_temp(id, frame);
            already
        });
        if already_notified {
            return;
        }
        self.show_feedback_toast_on(
            DETACHED_VIEWER_EDITING_GRID_NOTICE.to_owned(),
            crate::app::ActionSurface::MainWindow,
        );
    }

    pub(crate) fn notify_detached_viewer_editing_grid_key_input(
        &mut self,
        ctx: &eframe::egui::Context,
    ) {
        if !self.shortcuts_blocked_by_text_input(ctx)
            && !self.ime_input_active(ctx)
            && ctx.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event,
                        eframe::egui::Event::Key {
                            pressed: true,
                            repeat: false,
                            ..
                        }
                    )
                })
            })
        {
            self.notify_detached_viewer_editing_grid_input_blocked(ctx);
        }
    }

    fn swap_stack_view_items(
        &mut self,
        prepared: StackPreparedItems,
        folder: &std::path::Path,
        select: Option<usize>,
    ) {
        // 旧ビューの in-flight 検索 / 詳細メタ pending を停止 (idx が付け替わる)。
        if let Some(pending) = self.search_pending.take() {
            pending.cancel();
        }
        if let Some(pending) = self.metadata_pending.take() {
            pending.cancel();
        }
        let StackPreparedItems {
            items,
            metas,
            edits,
            rating_cache,
            tags_cache,
            page_identity_index,
            ..
        } = prepared;
        let retained_physical_record =
            !crate::folder_tree::path_eq(folder, &crate::app::subfolder_expansion_synthetic_path())
                && self.stack_mode_requested
                && self
                    .stack_view
                    .as_ref()
                    .is_some_and(|view| view.folder == folder)
                && self.current_folder.as_deref() == Some(folder)
                && self.folder_observation.as_ref().is_some_and(|record| {
                    record.source == folder && record.generation == self.items_generation
                });
        let recipe = match self.projection_recipe.extracted_surface() {
            Some(surface) => {
                crate::app::book_materialization::ProjectionRecipe::ExtractedResult(surface)
            }
            None => crate::app::book_materialization::ProjectionRecipe::OrdinaryList,
        };
        // Aggregate/flat projection replaces rows within the same accepted source.
        // Keep its directory proof with the rows, just as the recipe is retained.
        let presentation_source = self.spread_presentation_source.clone();
        self.install_prepared_aggregate_items(recipe, items, metas, page_identity_index);
        self.spread_presentation_source = presentation_source;
        if retained_physical_record {
            self.folder_observation.as_mut().unwrap().generation = self.items_generation;
        }
        if crate::folder_tree::path_eq(folder, &crate::app::subfolder_expansion_synthetic_path()) {
            self.restore_subfolder_expansion_view_state_after_items_install();
        }
        self.invalidate_idx_state_and_queues();
        self.container_rating_state = crate::app::container_rating::ContainerRatingState::Empty;
        // The worker's exact page-key snapshot owns this new order, including real members of
        // a synthetic sub-folder expansion. Never hydrate by the synthetic folder prefix.
        // The common row boundary has already discarded positional documents.
        self.install_prepared_page_edits(edits);
        self.local_adjust_generation.clear();
        self.local_adjust_cache.clear();
        self.metadata_cache.clear();
        self.caption_display.clear();
        self.auto_tag_display.clear();
        self.exif_cache.clear();
        self.xmp_cache.clear();
        self.clear_tags_cache();
        self.search_filter = None;
        self.clear_search_draft_on_end(crate::ui_pinned_search::PinnedSearchKind::Local);
        self.move_grid_cursor(select, crate::app::GridCursorIntent::Automatic);
        self.grid_scroll.set_position(0.0);
        self.grid_scroll.set_reveal_requested(select.is_some());
        self.scroll_hint
            .store(0, std::sync::atomic::Ordering::Relaxed);
        self.rating_cache = rating_cache;
        // The worker's rating stamp was checked at acceptance, so this cache already includes
        // every committed session write. Mark the context current without rescanning all items.
        self.rating_session_write_seen_generation = self.rating_session_write_generation;
        self.mark_color_filter_scope_dirty();
        // ★ visible_indices 再構築。stale index による範囲外参照 panic を防ぐ (Codex P1)。
        self.rebuild_visible_indices();
        self.replace_tags_cache(tags_cache);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_projection_keeps_extension_named_directory_kind_418() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("a.zip");
        std::fs::create_dir(&folder).unwrap();
        let page = folder.join("page_01.png");
        image::RgbaImage::new(8, 16).save(&page).unwrap();
        app.settings.auto_fullscreen_zip_pdf = true;
        app.settings.auto_fullscreen_image_folders = false;
        app.load_folder(folder.clone());
        app.finish_physical_navigation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        let source = app.spread_presentation_source.clone();
        assert!(
            matches!(&source, crate::app::SpreadPresentationSource::PhysicalDirectory { key, .. } if key == &folder)
        );
        for item in [
            GridItem::Stack {
                key: "group".into(),
                representative: page.clone(),
                count: 2,
            },
            GridItem::Image(page),
        ] {
            let prepared = read_stack_candidate(
                StackCandidateOrder::new(vec![item], vec![None]),
                Default::default(),
                false,
                false,
                &AtomicBool::new(false),
                Default::default(),
                None,
            )
            .into_prepared()
            .unwrap()
            .unwrap();
            app.swap_stack_view_items(prepared, &folder, Some(0));
            assert_eq!(app.spread_presentation_source, source);
            assert!(!app.page_order_locked_for_current_view());
            assert_eq!(
                app.projection_recipe,
                crate::app::book_materialization::ProjectionRecipe::OrdinaryList
            );
        }
    }

    #[test]
    fn stale_context_edit_1321_stack_switch_drops_positional_documents() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("stale-context-stack");
        let page = folder.join("page_01.jpg");
        let prepared = read_stack_candidate(
            StackCandidateOrder::new(vec![GridItem::Image(page.clone())], vec![None]),
            Default::default(),
            false,
            false,
            &AtomicBool::new(false),
            Default::default(),
            None,
        )
        .into_prepared()
        .unwrap()
        .unwrap();
        // Position 0 held another page before the switch.
        app.local_adjust_page_layers.insert(
            0,
            local_adjust_core::LocalAdjustmentLayers::new(vec![
                local_adjust_core::LocalAdjustmentLayer::new(
                    "previous page",
                    local_adjust_core::LocalMask::Full,
                    local_adjust_core::LocalEffect::None,
                ),
            ]),
        );

        app.swap_stack_view_items(prepared, &folder, Some(0));

        assert_eq!(app.items, vec![GridItem::Image(page)]);
        assert!(app.local_adjust_page_layers.is_empty());
        let order = &app.page_edit_snapshot.as_ref().unwrap().order;
        assert_eq!(order.key_at(0), app.page_path_key(0).as_deref());
    }

    #[test]
    fn caption_stack_view_adoption_clears_shared_display() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("caption-stack");
        let page = folder.join("page_01.jpg");
        let key = crate::ai_caption_db::CaptionDb::normalize_path(&page);
        let prepared = read_stack_candidate(
            StackCandidateOrder::new(vec![GridItem::Image(page.clone())], vec![None]),
            Default::default(),
            false,
            false,
            &AtomicBool::new(false),
            Default::default(),
            None,
        )
        .into_prepared()
        .unwrap()
        .unwrap();
        app.caption_display.seed_for_test(&key);
        app.caption_display.seed_for_test("d:/other/caption.jpg");
        let epoch = app.caption_display.epoch_for_test();

        app.swap_stack_view_items(prepared, &folder, Some(0));

        assert_eq!(app.items, vec![GridItem::Image(page)]);
        assert!(!app.caption_display.contains_for_test(&key));
        assert!(
            !app.caption_display
                .contains_for_test("d:/other/caption.jpg")
        );
        assert_ne!(app.caption_display.epoch_for_test(), epoch);
    }

    #[test]
    fn visibility_settings_ok_retires_extracting_and_grouping_on_worker_scan_path() {
        for grouping in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().join("preparing-policy");
            std::fs::create_dir(&folder).unwrap();
            image::RgbImage::new(1, 1)
                .save(folder.join("a_1.png"))
                .unwrap();
            image::RgbImage::new(1, 1)
                .save(folder.join("b_1.jpg"))
                .unwrap();
            app.load_folder_and_finish_for_test(folder.clone());
            app.finish_page_identity_preparation_for_test();
            app.stack_mode_requested = true;
            app.spawn_stack_script_worker(
                folder,
                StackListingSource::Normal(Arc::new(Vec::new()), StackRatingSource::Standard),
                '_',
                crate::rating_sort::ListingOrderRequest::Standard(SortOrder::FileName),
                Default::default(),
                None,
                false,
                false,
            );
            let Some(StackPreparePending::Extracting(extracting)) = app.stack_script_pending.take()
            else {
                panic!("extracting owner expected");
            };
            let cancel = Arc::clone(&extracting.cancel);
            // A held channel models a worker still preparing when settings OK arrives.
            let (_held_tx, rx) = std::sync::mpsc::channel();
            app.stack_script_pending = Some(if grouping {
                StackPreparePending::Grouping(StackScriptPending {
                    cancel: extracting.cancel,
                    rx,
                    source: Arc::new(extracting.source),
                    context_id: extracting.context_id,
                    items_generation: extracting.items_generation,
                    item_count: extracting.item_count,
                    sequence: extracting.sequence,
                    existing_keys: extracting.existing_keys,
                    folder_signature: extracting.folder_signature,
                    retry_attempt: 0,
                })
            } else {
                StackPreparePending::Extracting(extracting)
            });
            let before = crate::app::folder_scan::caller_scan_count_for_test();
            let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
            policy.excluded_extensions.insert("png".into());
            app.set_visibility_preferences_for_test(policy);
            let ctx = egui::Context::default();
            app.apply_preferences_dialog(&ctx);
            assert!(cancel.load(Ordering::Relaxed));
            assert!(app.stack_script_pending.is_none());
            assert!(app.folder_order_refresh_pending_for_test());
            app.poll_stack_script(&ctx); // Frame order: stack poll precedes scan collection.
            assert!(app.folder_order_refresh_pending_for_test());
            assert_eq!(
                crate::app::folder_scan::caller_scan_count_for_test(),
                before,
                "settings OK and the next stack poll must not scan on this thread"
            );
        }
    }

    fn settle_stack_1206(app: &mut crate::app::App, ctx: &egui::Context) {
        // Toggle reloads use staged physical history, in addition to direct navigation.
        app.finish_physical_navigation_for_test();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            app.poll_main_navigation_without_input_for_test(ctx);
            app.poll_sidecar_restore(ctx);
            if !app.sidecar_restore_active() {
                app.poll_stack_script(ctx);
            }
            if app.stack_view.is_some() && !app.sidecar_restore_active() {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "stack did not settle");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn single_image_folder_1206(root: &std::path::Path, name: &str) -> PathBuf {
        let folder = root.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        image::RgbaImage::new(1, 1)
            .save(folder.join("solo.png"))
            .unwrap();
        folder
    }

    #[test]
    fn stack_1206_explicit_on_reports_empty_stack() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = single_image_folder_1206(app.tmp.path(), "explicit");
        app.load_folder_and_finish_for_test(folder);
        finish_list_hydration_for_test(&mut app, &ctx);
        app.fs_feedback_toast = None;
        app.toggle_stack_mode();
        settle_stack_1206(&mut app, &ctx);
        assert!(app.stack_mode_requested);
        assert!(!app.stack_view.as_ref().unwrap().has_collapsible_stack());
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("まとめられるスタックがありません")
        );
    }

    #[test]
    fn stack_1206_folder_navigation_keeps_on_without_empty_notice() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let first = single_image_folder_1206(app.tmp.path(), "first");
        let second = single_image_folder_1206(app.tmp.path(), "second");
        app.load_folder_and_finish_for_test(first);
        finish_list_hydration_for_test(&mut app, &ctx);
        app.toggle_stack_mode();
        settle_stack_1206(&mut app, &ctx);
        app.fs_feedback_toast = None;
        app.load_folder_and_finish_for_test(second.clone());
        settle_stack_1206(&mut app, &ctx);
        assert_eq!(app.current_folder.as_ref(), Some(&second));
        assert!(app.stack_mode_requested);
        assert!(!app.stack_view.as_ref().unwrap().has_collapsible_stack());
        assert!(app.fs_feedback_toast.is_none());
    }

    #[test]
    fn stack_1206_navigation_during_explicit_calculation_retires_notice_owner() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let first = single_image_folder_1206(app.tmp.path(), "calculating");
        let second = single_image_folder_1206(app.tmp.path(), "destination");
        app.load_folder_and_finish_for_test(first);
        finish_list_hydration_for_test(&mut app, &ctx);
        app.toggle_stack_mode();
        // Complete listing adoption without polling grouping: extraction must still own ON.
        app.finish_physical_navigation_for_test();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let cancel = loop {
            app.poll_main_navigation_without_input_for_test(&ctx);
            app.poll_sidecar_restore(&ctx);
            match app.stack_script_pending.as_ref() {
                Some(StackPreparePending::Extracting(pending)) => {
                    assert_eq!(pending.source.origin, StackGroupingOrigin::ExplicitToggle);
                    break Arc::clone(&pending.cancel);
                }
                _ => {}
            }
            assert!(
                std::time::Instant::now() < deadline,
                "extraction did not start"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        app.fs_feedback_toast = None;
        app.load_folder_and_finish_for_test(second);
        settle_stack_1206(&mut app, &ctx);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.stack_mode_requested);
        assert!(app.fs_feedback_toast.is_none());
    }

    #[test]
    fn stack_1206_subfolder_explicit_on_reports_empty_stack() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = single_image_folder_1206(app.tmp.path(), "subfolder");
        app.start_subfolder_expansion_scan_roots(folder.clone(), vec![folder]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.items_are_subfolder_expansion_view {
            app.poll_subfolder_expansion(&ctx);
            app.poll_sidecar_restore(&ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "subfolder scan did not settle"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        finish_list_hydration_for_test(&mut app, &ctx);
        app.fs_feedback_toast = None;
        app.toggle_stack_mode();
        settle_stack_1206(&mut app, &ctx);
        assert!(app.items_are_subfolder_expansion_view);
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("まとめられるスタックがありません")
        );
    }

    fn assert_subfolder_sort_empty_feedback_1206(sort_while_pending: bool) {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = single_image_folder_1206(app.tmp.path(), "subfolder-sort");
        app.settings.stack_script_enabled = false;
        app.start_subfolder_expansion_scan_roots(folder.clone(), vec![folder]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.items_are_subfolder_expansion_view {
            app.poll_subfolder_expansion(&ctx);
            app.poll_sidecar_restore(&ctx);
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        finish_list_hydration_for_test(&mut app, &ctx);
        app.toggle_stack_mode();
        assert!(app.stack_script_pending.is_some());
        if !sort_while_pending {
            settle_stack_1206(&mut app, &ctx);
        }
        app.fs_feedback_toast = None;
        app.settings.sort_order = SortOrder::FileNameDesc;
        app.apply_sort_change_reload();
        // Supersede the prepare owner too, before either sort has installed its rows.
        app.settings.sort_order = SortOrder::FileName;
        app.apply_sort_change_reload();
        app.finish_subfolder_expansion_prepare_for_test();
        assert!(app.stack_view.is_none());
        assert!(app.fs_feedback_toast.is_none());
        settle_stack_1206(&mut app, &ctx);
        assert!(!app.stack_view.as_ref().unwrap().has_collapsible_stack());
        if sort_while_pending {
            assert!(
                app.fs_feedback_toast
                    .as_ref()
                    .unwrap()
                    .0
                    .contains("まとめられるスタックがありません")
            );
        } else {
            assert!(app.fs_feedback_toast.is_none());
        }
    }

    #[test]
    fn stack_1206_subfolder_pending_on_sort_preserves_empty_notice() {
        assert_subfolder_sort_empty_feedback_1206(true);
    }

    #[test]
    fn stack_1206_subfolder_completed_on_sort_has_no_empty_notice() {
        assert_subfolder_sort_empty_feedback_1206(false);
    }

    #[test]
    fn stack_1206_navigation_still_reports_script_failure() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = single_image_folder_1206(app.tmp.path(), "script-error");
        let (mut ready, deliver) = hold_stack_grouping_completion(&mut app, &ctx, folder);
        let Some(StackPreparePending::Grouping(pending)) = app.stack_script_pending.as_ref() else {
            panic!("held grouping owns the navigation completion");
        };
        assert_eq!(pending.source.origin, StackGroupingOrigin::ListingRefresh);
        // Inject the worker's fallback outcome without touching the user's script file.
        ready.error = Some("test script error".into());
        app.fs_feedback_toast = None;
        deliver.send(Ok(Some(ready))).unwrap();
        settle_stack_1206(&mut app, &ctx);
        assert_eq!(app.stack_script_error.as_deref(), Some("test script error"));
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("スクリプトでエラー")
        );
    }

    #[test]
    fn stack_1206_explicit_origin_survives_retry_reextract_and_grouping() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = single_image_folder_1206(app.tmp.path(), "retry-origin");
        app.current_folder = Some(folder.clone());
        app.items = vec![GridItem::Image(folder.join("solo.png"))];
        app.image_metas = vec![Some((0, 1))];
        app.stack_mode_requested = true;
        app.settings.stack_script_enabled = false;
        let separator = app.settings.stack_separator;
        app.spawn_stack_script_worker_with_intent(
            folder,
            StackListingSource::Normal(
                Arc::new(vec![ListingSortMetadata::new(0, Some(1))]),
                StackRatingSource::Standard,
            ),
            separator,
            crate::rating_sort::ListingOrderRequest::Standard(SortOrder::FileName),
            Default::default(),
            None,
            false,
            false,
            crate::app::StartupListIntent::InternalInstall,
            StackGroupingOrigin::ExplicitToggle,
        );
        let write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            app.poll_stack_script(&ctx);
            if let Some(StackPreparePending::Retry(pending)) = app.stack_script_pending.as_ref() {
                let source = match &pending.source {
                    StackRetrySource::GroupFresh(source, ..)
                    | StackRetrySource::GroupReady(source, ..) => source,
                    _ => panic!("initial grouping owns the retry"),
                };
                assert_eq!(source.origin, StackGroupingOrigin::ExplicitToggle);
                break;
            }
            assert!(std::time::Instant::now() < deadline, "retry did not start");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        drop(write);
        app.settings.stack_separator = '-';
        if let Some(StackPreparePending::Retry(pending)) = app.stack_script_pending.as_mut() {
            pending.due = std::time::Instant::now();
        }
        app.poll_stack_script(&ctx);
        let Some(StackPreparePending::Extracting(pending)) = app.stack_script_pending.as_ref()
        else {
            panic!("changed configuration must re-extract the retry source");
        };
        assert_eq!(pending.source.origin, StackGroupingOrigin::ExplicitToggle);
        app.poll_stack_script(&ctx);
        let Some(StackPreparePending::Grouping(pending)) = app.stack_script_pending.as_ref() else {
            panic!("one image must complete extraction in one slice");
        };
        assert_eq!(pending.source.origin, StackGroupingOrigin::ExplicitToggle);
        settle_stack_1206(&mut app, &ctx);
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("まとめられるスタックがありません")
        );
    }

    fn finish_list_hydration_for_test(app: &mut crate::app::App, ctx: &egui::Context) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.sidecar_restore_active() {
            assert!(
                std::time::Instant::now() < deadline,
                "stack list hydration did not settle"
            );
            app.poll_sidecar_restore(ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    // Produce a real candidate, but hold delivery until after the competing PDF
    // open. This fixes the ordering without sleeps or a synthetic grouping result.
    fn hold_stack_grouping_completion(
        app: &mut crate::app::App,
        ctx: &egui::Context,
        folder: PathBuf,
    ) -> (
        StackGroupReady,
        std::sync::mpsc::Sender<Result<Option<StackGroupReady>, String>>,
    ) {
        app.load_folder_and_finish_for_test(folder.clone());
        finish_list_hydration_for_test(app, ctx);
        app.stack_mode_requested = true;
        app.load_folder_and_finish_for_test(folder);
        finish_list_hydration_for_test(app, ctx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !matches!(
            app.stack_script_pending,
            Some(StackPreparePending::Grouping(_))
        ) {
            assert!(
                std::time::Instant::now() < deadline,
                "grouping did not start"
            );
            app.poll_stack_script(ctx);
            std::thread::yield_now();
        }
        let Some(StackPreparePending::Grouping(mut pending)) = app.stack_script_pending.take()
        else {
            unreachable!();
        };
        let ready = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap()
            .expect("collapsible stack candidate");
        let (deliver, rx) = std::sync::mpsc::channel();
        pending.rx = rx;
        app.stack_script_pending = Some(StackPreparePending::Grouping(pending));
        (ready, deliver)
    }

    #[cfg(windows)]
    #[test]
    fn page_edit_920_stack_grouping_saves_old_key_before_stamp_check_and_same_index_replacement() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("page-edit-stack-group");
        std::fs::create_dir(&folder).unwrap();
        for name in ["111_p0.png", "111_p1.png", "222_p0.png", "222_p1.png"] {
            image::RgbImage::new(2, 2).save(folder.join(name)).unwrap();
        }
        app.settings.stack_separator = '_';
        app.settings.stack_script_enabled = false;
        let (ready, deliver) = hold_stack_grouping_completion(&mut app, &ctx, folder);
        let old_item = app.items[0].clone();
        let old_key = app.page_path_key(0).unwrap();
        assert_ne!(
            ready.read.order.items[0], old_item,
            "the producer replaces the same index"
        );
        assert!(
            ready
                .read
                .result
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .stamps_current()
        );
        app.fullscreen_idx = Some(0);
        app.selected = Some(0);
        app.viewer_presentation = crate::app::ViewerPresentation::DetachedWindow;
        app.detached_viewer_independent_active = false;
        app.conceal_mode = true;
        app.conceal_mask_size = [2, 2];
        app.conceal_mask = Some(vec![true, false, true, false]);
        app.conceal_shapes.clear();
        deliver.send(Ok(Some(ready))).unwrap();
        app.poll_stack_script(&ctx);
        assert!(!app.conceal_mode);
        assert_eq!(
            app.items[0], old_item,
            "stale pre-save edits must not be installed"
        );
        assert!(matches!(
            app.stack_script_pending,
            Some(StackPreparePending::Retry(_))
        ));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.stack_script_pending.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "saved stack projection did not settle"
            );
            app.poll_stack_script(&ctx);
            std::thread::yield_now();
        }
        assert!(app.stack_view.is_some());
        assert_ne!(app.items[0], old_item);
        let (mask, _, dimensions) = app
            .conceal_db
            .as_ref()
            .unwrap()
            .get_full_checked(&old_key)
            .unwrap()
            .expect("old item owns the saved draft");
        assert_eq!(dimensions, [2, 2]);
        assert_eq!(mask, vec![true, false, true, false]);
        assert!(!app.conceal_mode);
    }

    /// The panel drag of a detached viewer is saved by the park, after the stamp check.
    #[cfg(windows)]
    #[test]
    fn stack_grouping_1367_drag_saved_by_detached_park_rereads_edits_on_worker() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("page-edit-stack-drag");
        std::fs::create_dir(&folder).unwrap();
        for name in ["111_p0.png", "111_p1.png", "solo.png"] {
            image::RgbImage::new(2, 2).save(folder.join(name)).unwrap();
        }
        app.settings.stack_separator = '_';
        app.settings.stack_script_enabled = false;
        let key = crate::adjustment_db::normalize_path(&folder.join("solo.png"));
        let trim = crate::view_trim::ViewTrimPageOverride::from_margins(
            crate::view_trim::ViewTrimMargins {
                left: 0.125,
                ..Default::default()
            },
        );
        app.view_trim_db
            .as_ref()
            .unwrap()
            .set_page_override(&key, trim)
            .unwrap();
        let (ready, deliver) = hold_stack_grouping_completion(&mut app, &ctx, folder.clone());
        let index_of = |app: &crate::app::App| {
            (0..app.items.len())
                .find(|&idx| app.page_path_key(idx).as_deref() == Some(key.as_str()))
                .expect("the unstacked image stays in the list")
        };
        let idx = index_of(&app);
        app.fullscreen_idx = Some(idx);
        app.selected = Some(idx);
        app.viewer_presentation = crate::app::ViewerPresentation::DetachedWindow;
        app.detached_viewer_independent_active = false;
        let original = app.effective_params(idx).clone();
        let mut dragged = original.clone();
        dragged.brightness = 48.0;
        app.apply_adjustment_panel_edit_frame(
            idx,
            crate::app::AdjustScopeSelection::Page,
            original,
            dragged.clone(),
            true,
            true,
            false,
        );
        assert!(app.adjustment_dragging);
        assert!(
            ready
                .read
                .result
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .stamps_current(),
            "the unfinished drag has not been saved yet"
        );
        // Any trim read on the UI thread would now come back empty.
        app.view_trim_db = None;

        assert!(deliver.send(Ok(Some(ready))).is_ok());
        app.poll_stack_script(&ctx);
        finish_list_hydration_for_test(&mut app, &ctx);

        assert!(app.stack_view.is_some());
        assert!(!app.adjustment_dragging);
        assert!(app.page_edit_snapshot.is_none());
        assert!(
            app.page_edit_reconcile_pending.is_some(),
            "the outdated edits are read again on the worker"
        );
        assert!(
            app.adjustment_page_params.is_empty(),
            "no saved edit is read on the UI thread"
        );
        assert_eq!(
            app.view_trim_page_overrides.get(&index_of(&app)),
            Some(&trim),
            "the prepared trim serves until the worker read lands"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.page_edit_reconcile_pending.is_some() {
            assert!(std::time::Instant::now() < deadline);
            app.poll_page_edit_reconciliation(&ctx);
            std::thread::yield_now();
        }
        let idx = index_of(&app);
        assert_eq!(app.adjustment_page_params.get(&idx), Some(&dragged));
    }

    #[test]
    fn stack_grouping_completion_preserves_cold_list_pdf_password_request_and_input() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("stack-list-password");
        std::fs::create_dir(&folder).unwrap();
        for name in ["111_p0.png", "111_p1.png", "222_p0.png", "222_p1.png"] {
            image::RgbImage::new(1, 1).save(folder.join(name)).unwrap();
        }
        let pdf = folder.join("password.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        app.settings.auto_fullscreen_zip_pdf = false;
        let (ready, deliver) = hold_stack_grouping_completion(&mut app, &ctx, folder.clone());
        assert!(
            ready.view.has_collapsible_stack(),
            "real grouping candidate: flat={:?}, items={:?}, separator={:?}, script={}",
            ready.view.materialize_flat().0,
            app.items,
            app.settings.stack_separator,
            app.settings.stack_script_enabled
        );
        let generation = app.items_generation;
        let count = app.items.len();
        app.load_pdf_as_folder(pdf.clone());
        app.pdf_enumerate_pending
            .as_deref_mut()
            .expect("cold PDF open")
            .2 = crate::pdf_loader::completed_enumerate_result_handle(
            &pdf,
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                crate::pdf_loader::PdfReadError::PasswordRequired,
            )),
        );
        app.poll_pdf_enumerate();
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.items.len(), count);
        assert_eq!(app.pdf_password_dialog_path().as_ref(), Some(&pdf));
        assert!(!app.projected_viewer_session_open());
        assert!(app.common_modal_dialog_open());
        assert!(app.stack_mode_requested);
        assert!(matches!(
            app.stack_script_pending,
            Some(StackPreparePending::Grouping(_))
        ));
        app.pdf_password_input = "typed password".into();
        assert!(deliver.send(Ok(Some(ready))).is_ok());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        // Drive adoption and hydration, checking prompt ownership at every poll.
        while app.stack_view.is_none() || app.sidecar_restore_active() {
            assert!(
                std::time::Instant::now() < deadline,
                "aggregate did not settle: requested={} pending={} folder={:?}",
                app.stack_mode_requested,
                app.stack_script_pending.is_some(),
                app.current_folder
            );
            if !app.sidecar_restore_active() {
                app.poll_stack_script(&ctx);
            }
            app.poll_sidecar_restore(&ctx);
            assert_eq!(app.pdf_password_dialog_path().as_ref(), Some(&pdf));
            assert_eq!(app.pdf_password_input, "typed password");
            std::thread::yield_now();
        }
        assert!(
            app.stack_view
                .as_ref()
                .is_some_and(|view| view.has_collapsible_stack())
        );
        assert!(app.pdf_password_request.is_some());
        assert_eq!(app.pdf_password_dialog_path().as_ref(), Some(&pdf));
        assert_eq!(app.pdf_password_input, "typed password");
        assert!(!app.projected_viewer_session_open());
    }

    #[test]
    fn stack_grouping_completion_ends_waiting_viewer_before_late_pdf_success() {
        use crate::app::{DeferredFsReopen, DeferredFsTarget, HistoryTrigger, ViewerPresentation};
        for presentation in [
            ViewerPresentation::Fullscreen,
            ViewerPresentation::MainWindow,
            ViewerPresentation::DetachedWindow,
        ] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let folder = app.tmp.path().join("stack-reader-wait");
            std::fs::create_dir(&folder).unwrap();
            for name in ["111_p0.png", "111_p1.png", "222_p0.png", "222_p1.png"] {
                image::RgbImage::new(1, 1).save(folder.join(name)).unwrap();
            }
            let pdf = folder.join("late.pdf");
            std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
            app.settings.auto_fullscreen_zip_pdf = false;
            let (ready, deliver) = hold_stack_grouping_completion(&mut app, &ctx, folder);
            app.load_pdf_as_folder(pdf.clone());
            let (handle, complete) = crate::pdf_loader::pending_enumerate_handle_for_test(&pdf);
            let cancel = Arc::clone(&handle.cancel);
            app.pdf_enumerate_pending
                .as_deref_mut()
                .expect("cold PDF open")
                .2 = handle;
            app.fs_nav_after_pdf_enumerate = Some(DeferredFsReopen {
                viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                history_trigger: HistoryTrigger::UserChosen,
                resume_slideshow: false,
                target: DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation),
                position: (false).into(),
                from_explicit_open: false,
                preserve_after_password_prompt: false,
            });
            app.viewer_presentation = presentation;
            #[cfg(windows)]
            {
                app.native_video_in_window_active = presentation == ViewerPresentation::MainWindow;
            }
            app.show_whats_new = true;
            app.show_mouse_nav_migration_prompt = false;
            assert!(app.fullscreen_idx.is_none());
            assert!(app.projected_viewer_session_open());
            assert!(!app.whats_new_visible());
            assert!(deliver.send(Ok(Some(ready))).is_ok());
            app.poll_stack_script(&ctx);
            assert!(app.stack_view.is_some(), "{presentation:?}");
            assert!(cancel.load(Ordering::Relaxed));
            assert!(app.pdf_enumerate_pending.is_none());
            assert!(app.fs_nav_after_pdf_enumerate.is_none());
            complete(Ok(vec![crate::pdf_loader::PdfPageEntry {
                page_num: 0,
                mtime: 1,
                file_size: 4,
            }]));
            app.poll_pdf_enumerate();
            finish_list_hydration_for_test(&mut app, &ctx);
            assert!(app.fullscreen_idx.is_none());
            assert!(!app.projected_viewer_session_open());
            assert!(app.whats_new_visible(), "{presentation:?}");
        }
    }

    #[test]
    fn rating_subfolder_stack_toggle_keeps_prepared_order_in_aggregate_and_flat_views() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("rating-subfolder-stack");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, stars) in [
            ("a_1.jpg", 1),
            ("a_2.jpg", 2),
            ("b_1.jpg", 5),
            ("b_2.jpg", 4),
        ] {
            let path = folder.join(name);
            image::RgbImage::new(1, 1).save(&path).unwrap();
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(&crate::adjustment_db::normalize_path(&path), stars, None)
                .unwrap();
        }
        app.settings.sort_order = SortOrder::RatingDesc;
        app.start_subfolder_expansion_scan_roots(folder.clone(), vec![folder]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.items_are_subfolder_expansion_view && std::time::Instant::now() < deadline {
            app.poll_subfolder_expansion(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.items_are_subfolder_expansion_view);
        assert!(matches!(
            app.subfolder_expansion_snapshot
                .as_ref()
                .unwrap()
                .stack_rating_source,
            StackRatingSource::Prepared(_)
        ));
        app.toggle_subfolder_stack_mode();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.stack_view.is_none() && std::time::Instant::now() < deadline {
            app.poll_stack_script(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let view = app.stack_view.as_ref().expect("subfolder stack prepared");
        assert_eq!(
            app.projection_recipe,
            crate::app::book_materialization::ProjectionRecipe::ExtractedResult(
                crate::app::book_materialization::ExtractedSurface::SubfolderExpansion
            )
        );
        assert_eq!(
            view.groups
                .iter()
                .map(|group| group
                    .representative()
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy())
                .collect::<Vec<_>>(),
            ["b_1.jpg", "a_2.jpg"]
        );
        assert_eq!(
            view.materialize_flat()
                .0
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b_1.jpg", "b_2.jpg", "a_2.jpg", "a_1.jpg"]
        );
        app.stack_enter_flat_fullscreen(&ctx, 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.stack_showing_flat && std::time::Instant::now() < deadline {
            app.poll_stack_script(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.stack_showing_flat);
        assert!(app.extracted_result_surface().is_some());
        assert_eq!(app.items[1].name(), "b_2.jpg");
    }

    #[test]
    fn g1_subfolder_stack_book_reopen_preserves_vertical_flow_and_original_book() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let books_root = app.tmp.path().join("books");
        let folder = books_root.join("subfolder-stack-book");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, stars) in [
            ("a_1.jpg", 1),
            ("a_2.jpg", 2),
            ("b_1.jpg", 5),
            ("b_2.jpg", 4),
        ] {
            let path = folder.join(name);
            image::RgbImage::new(1, 1).save(&path).unwrap();
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(&crate::adjustment_db::normalize_path(&path), stars, None)
                .unwrap();
        }
        app.settings.sort_order = SortOrder::RatingDesc;
        app.active_quick_folder_slot = None;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.auto_fullscreen_zip_pdf = true;
        // A compiled Book supplies the source/return flow without causing the
        // subfolder scan to collapse these pages into a Folder row.
        app.settings.book_root = Some(books_root);
        app.settings.default_spread_mode = crate::settings::SpreadMode::RtlCover;
        app.settings.default_reading_flow = crate::settings::ReadingFlow::Vertical;
        app.settings.default_reading_direction = crate::settings::ReadingDirection::Rtl;
        app.load_folder_and_finish_for_test(folder.clone());
        app.settle_open_path_classification_for_test();
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.reading_flow, crate::settings::ReadingFlow::Vertical);
        let synthetic = crate::app::subfolder_expansion_synthetic_path();
        app.spread_db
            .as_ref()
            .unwrap()
            .set_flow(
                &synthetic,
                crate::settings::ReadingFlow::Vertical,
                crate::settings::ReadingDirection::Rtl,
                crate::settings::SpreadMode::Single,
                crate::settings::ReadingFlow::Paged,
                crate::settings::ReadingDirection::Ltr,
            )
            .unwrap();
        let stored = app
            .spread_db
            .as_ref()
            .unwrap()
            .get_state_with_fallback(&synthetic, None);
        app.start_subfolder_expansion_scan_roots(folder.clone(), vec![folder.clone()]);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.items_are_subfolder_expansion_view && std::time::Instant::now() < deadline {
            app.poll_subfolder_expansion(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.items_are_subfolder_expansion_view);
        finish_list_hydration_for_test(&mut app, &ctx);
        assert_eq!(
            app.subfolder_expansion_snapshot
                .as_ref()
                .unwrap()
                .stack_order_request,
            crate::rating_sort::ListingOrderRequest::Standard(SortOrder::Numeric)
        );
        app.toggle_subfolder_stack_mode();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.stack_view.is_none() && std::time::Instant::now() < deadline {
            app.poll_stack_script(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // Publishing stack_view precedes the installed listing's hydration terminal.
        // A flat open during that modal would remain deferred until the terminal is pumped.
        finish_list_hydration_for_test(&mut app, &ctx);
        let view = app.stack_view.as_ref().expect("subfolder stack prepared");
        assert_eq!(
            app.projection_recipe,
            crate::app::book_materialization::ProjectionRecipe::ExtractedResult(
                crate::app::book_materialization::ExtractedSurface::SubfolderExpansion
            )
        );
        assert_eq!(
            view.groups
                .iter()
                .map(|group| group
                    .representative()
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy())
                .collect::<Vec<_>>(),
            ["a_1.jpg", "b_1.jpg"]
        );
        assert_eq!(
            view.materialize_flat()
                .0
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["a_1.jpg", "a_2.jpg", "b_1.jpg", "b_2.jpg"]
        );
        app.stack_enter_flat_fullscreen(&ctx, 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.stack_showing_flat && std::time::Instant::now() < deadline {
            app.poll_stack_script(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.stack_showing_flat);
        finish_list_hydration_for_test(&mut app, &ctx);
        assert!(!app.sidecar_restore_active());
        assert_eq!(app.fullscreen_idx, Some(1));
        assert!(app.extracted_result_surface().is_some());
        assert_eq!(app.items[1].name(), "a_2.jpg");
        assert_eq!(app.spread_mode, crate::settings::SpreadMode::Single);
        assert_eq!(app.reading_flow, crate::settings::ReadingFlow::Vertical);
        app.apply_fullscreen_spread_mode(&ctx, 1, crate::settings::SpreadMode::RtlCover);
        assert_eq!(app.spread_mode, crate::settings::SpreadMode::Rtl);
        app.close_fullscreen();
        assert_eq!(app.fullscreen_idx, None);
        app.stack_reconcile_after_fullscreen_close(&ctx);
        assert!(!app.stack_showing_flat);
        app.stack_enter_flat_fullscreen(&ctx, 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.stack_showing_flat {
            assert!(
                std::time::Instant::now() < deadline,
                "stack reopen did not settle"
            );
            app.poll_stack_script(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        finish_list_hydration_for_test(&mut app, &ctx);
        assert!(!app.sidecar_restore_active());
        assert_eq!(app.fullscreen_idx, Some(1));
        assert_eq!(app.spread_mode, crate::settings::SpreadMode::Single);
        assert_eq!(app.reading_flow, crate::settings::ReadingFlow::Vertical);
        assert_eq!(app.items[1].name(), "a_2.jpg");
        assert_eq!(
            app.spread_db
                .as_ref()
                .unwrap()
                .get_state_with_fallback(&synthetic, None),
            stored
        );
        app.close_fullscreen();
        app.stack_reconcile_after_fullscreen_close(&ctx);
        app.exit_subfolder_expansion_view();
        app.settle_open_path_classification_for_test();
        // §1.853 D3: the original Book returns only when its directory scan is adopted.
        app.finish_direct_navigation_scan_for_test();
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.current_folder.as_deref(), Some(folder.as_path()));
        assert!(app.extracted_result_surface().is_none());
        assert_eq!(app.spread_mode, crate::settings::SpreadMode::RtlCover);
        assert_eq!(app.reading_flow, crate::settings::ReadingFlow::Vertical);
    }

    #[test]
    fn subfolder_stack_toggle_keeps_prepared_sort_across_global_sort_changes() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let ctx = egui::Context::default();
        for (initial, changed, expected) in [
            (
                SortOrder::FileName,
                SortOrder::RatingDesc,
                ["a_1.jpg", "a_2.jpg", "b_1.jpg", "b_2.jpg"],
            ),
            (
                SortOrder::RatingDesc,
                SortOrder::FileName,
                ["b_1.jpg", "b_2.jpg", "a_2.jpg", "a_1.jpg"],
            ),
        ] {
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().join(format!("subfolder-sort-{initial:?}"));
            std::fs::create_dir_all(&folder).unwrap();
            for (name, stars) in [
                ("a_1.jpg", 1),
                ("a_2.jpg", 2),
                ("b_1.jpg", 5),
                ("b_2.jpg", 4),
            ] {
                let path = folder.join(name);
                image::RgbImage::new(1, 1).save(&path).unwrap();
                app.rating_db
                    .as_ref()
                    .unwrap()
                    .set_user_rating(&crate::adjustment_db::normalize_path(&path), stars, None)
                    .unwrap();
            }
            app.settings.sort_order = initial;
            app.start_subfolder_expansion_scan_roots(folder.clone(), vec![folder]);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while !app.items_are_subfolder_expansion_view && std::time::Instant::now() < deadline {
                app.poll_subfolder_expansion(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(app.items_are_subfolder_expansion_view, "{initial:?}");
            let captured = app
                .subfolder_expansion_snapshot
                .as_ref()
                .unwrap()
                .stack_order_request;
            assert_eq!(
                captured,
                crate::rating_sort::ListingOrderRequest::from_sort(
                    initial,
                    app.settings.rating_sort_unrated_position,
                    app.settings.listing_shuffle_seed,
                )
            );
            app.settings.sort_order = changed;
            app.toggle_subfolder_stack_mode();
            let Some(StackPreparePending::Extracting(pending)) = app.stack_script_pending.as_ref()
            else {
                panic!("stack toggle must capture prepared source: {initial:?}");
            };
            assert_eq!(pending.source.order, captured);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while app.stack_view.is_none() && std::time::Instant::now() < deadline {
                app.poll_stack_script(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let view = app.stack_view.as_ref().expect("subfolder stack grouping");
            assert_eq!(
                view.materialize_flat()
                    .0
                    .iter()
                    .map(|item| item.name().into_owned())
                    .collect::<Vec<_>>(),
                expected,
                "{initial:?} -> {changed:?}"
            );
        }
    }

    #[test]
    fn pending_stack_rebase_keeps_prepared_sort_across_global_sort_changes() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let ctx = egui::Context::default();
        for (initial, changed, expected) in [
            (
                SortOrder::FileName,
                SortOrder::RatingDesc,
                ["a_1.jpg", "a_2.jpg", "b_1.jpg", "b_2.jpg"],
            ),
            (
                SortOrder::RatingDesc,
                SortOrder::FileName,
                ["b_1.jpg", "b_2.jpg", "a_2.jpg", "a_1.jpg"],
            ),
        ] {
            let mut app = crate::app::setup_app_for_test();
            let folder = app
                .tmp
                .path()
                .join(format!("pending-stack-sort-{initial:?}"));
            std::fs::create_dir_all(&folder).unwrap();
            for (name, stars) in [
                ("a_1.jpg", 1),
                ("a_2.jpg", 2),
                ("b_1.jpg", 5),
                ("b_2.jpg", 4),
            ] {
                let path = folder.join(name);
                image::RgbImage::new(1, 1).save(&path).unwrap();
                app.rating_db
                    .as_ref()
                    .unwrap()
                    .set_user_rating(&crate::adjustment_db::normalize_path(&path), stars, None)
                    .unwrap();
            }
            app.settings.sort_order = initial;
            app.load_folder_and_finish_for_test(folder.clone());
            finish_list_hydration_for_test(&mut app, &ctx);
            app.stack_mode_requested = true;
            app.load_folder_and_finish_for_test(folder);
            finish_list_hydration_for_test(&mut app, &ctx);
            let Some(StackPreparePending::Extracting(pending)) = app.stack_script_pending.as_ref()
            else {
                panic!("physical listing must start stack extraction: {initial:?}");
            };
            let captured = pending.source.order;
            app.settings.sort_order = changed;
            let Some(StackPreparePending::Extracting(pending)) = app.stack_script_pending.as_ref()
            else {
                unreachable!()
            };
            assert!(app.stack_group_config_current(&pending.source));
            app.settings
                .grid_display_order
                .assign(crate::settings::GridItemDisplayKind::Image, 2);
            app.poll_stack_script(&ctx);
            let Some(StackPreparePending::Extracting(rebased)) = app.stack_script_pending.as_ref()
            else {
                panic!("display-order change must rebase stack extraction: {initial:?}");
            };
            assert_eq!(rebased.source.order, captured);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while (app.stack_view.is_none() || app.sidecar_restore_active())
                && std::time::Instant::now() < deadline
            {
                if !app.sidecar_restore_active() {
                    app.poll_stack_script(&ctx);
                }
                app.poll_sidecar_restore(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(
                !app.sidecar_restore_active(),
                "stack hydration did not settle"
            );
            let view = app.stack_view.as_ref().expect("rebased stack grouping");
            assert_eq!(
                view.materialize_flat()
                    .0
                    .iter()
                    .map(|item| item.name().into_owned())
                    .collect::<Vec<_>>(),
                expected,
                "{initial:?} -> {changed:?}"
            );
        }
    }

    #[test]
    fn physical_rating_request_reaches_async_stack_grouping_without_re_reading_sort_keys() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("rating-stack-r2");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, stars) in [
            ("a_1.jpg", 4),
            ("a_2.jpg", 1),
            ("b_1.jpg", 5),
            ("b_2.jpg", 3),
        ] {
            let path = folder.join(name);
            image::RgbImage::new(1, 1).save(&path).unwrap();
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(&crate::adjustment_db::normalize_path(&path), stars, None)
                .unwrap();
        }
        app.load_folder_and_finish_for_test(folder.clone());
        finish_list_hydration_for_test(&mut app, &ctx);
        app.stack_mode_requested = true;
        let spec = crate::rating_sort::RatingSortSpec {
            direction: crate::rating_sort::RatingSortDirection::Desc,
            unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
        };
        crate::rating_sort::with_test_rating_order(spec, || {
            app.load_folder_and_finish_for_test(folder.clone())
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while (app.stack_view.is_none() || app.sidecar_restore_active())
            && std::time::Instant::now() < deadline
        {
            if !app.sidecar_restore_active() {
                app.poll_stack_script(&ctx);
            }
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            !app.sidecar_restore_active(),
            "stack hydration did not settle"
        );
        let pending = match app.stack_script_pending.as_ref() {
            Some(StackPreparePending::Extracting(_)) => "extracting",
            Some(StackPreparePending::Grouping(_)) => "grouping",
            Some(StackPreparePending::Switching(_)) => "switching",
            Some(StackPreparePending::Retry(_)) => "retry",
            None => "none",
        };
        let view = app.stack_view.as_ref().unwrap_or_else(|| panic!(
            "rating stack grouping incomplete: pending={pending} requested={} items={} folder={:?} toast={:?}",
            app.stack_mode_requested, app.items.len(), app.current_folder,
            app.fs_feedback_toast.as_ref().map(|toast| &toast.0)
        ));
        assert_eq!(view.groups.len(), 2);
        assert_eq!(
            app.projection_recipe,
            crate::app::book_materialization::ProjectionRecipe::OrdinaryList
        );
        assert_eq!(
            view.index_map_builds, 1,
            "Rating facts do not change the captured listing order"
        );
        assert_eq!(
            view.groups[0].representative().path.file_name().unwrap(),
            "b_1.jpg"
        );
        assert_eq!(
            view.groups[1].representative().path.file_name().unwrap(),
            "a_1.jpg"
        );
        assert_eq!(
            view.materialize_flat()
                .0
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b_1.jpg", "b_2.jpg", "a_1.jpg", "a_2.jpg"]
        );
        app.selected = Some(0);
        app.stack_enter_flat_fullscreen(&ctx, 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.stack_showing_flat && std::time::Instant::now() < deadline {
            app.poll_stack_script(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.stack_showing_flat);
        assert_eq!(app.selected, Some(1));
        assert_eq!(
            app.stack_view.as_ref().unwrap().group_key_at_flat_index(1),
            Some("b")
        );

        for (name, stars) in [("a_1.jpg", 1), ("a_2.jpg", 5), ("b_1.jpg", 2)] {
            let key = crate::adjustment_db::normalize_path(&folder.join(name));
            app.rating_db
                .as_ref()
                .unwrap()
                .set_user_rating(&key, stars, None)
                .unwrap();
            app.record_rating_session_write(key, stars, true);
        }
        app.publish_current_context_rating_writes();
        assert_eq!(app.stack_view.as_ref().unwrap().groups[0].key, "b");
        assert_eq!(
            app.stack_view.as_ref().unwrap().groups[0]
                .representative()
                .path
                .file_name()
                .unwrap(),
            "b_1.jpg"
        );
        assert_eq!(
            app.items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b_1.jpg", "b_2.jpg", "a_1.jpg", "a_2.jpg"]
        );

        crate::rating_sort::with_test_rating_order(spec, || {
            app.load_folder_and_finish_for_test(folder)
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while (app.stack_view.is_none() || app.sidecar_restore_active())
            && std::time::Instant::now() < deadline
        {
            if !app.sidecar_restore_active() {
                app.poll_stack_script(&ctx);
            }
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            !app.sidecar_restore_active(),
            "stack hydration did not settle"
        );
        let view = app.stack_view.as_ref().expect("reloaded stack view");
        assert_eq!(view.groups[0].key, "a");
        assert_eq!(
            view.groups[0].representative().path.file_name().unwrap(),
            "a_2.jpg"
        );
        assert_eq!(app.selected, view.aggregated_index_for_group_key("b"));
    }

    #[test]
    fn rating_read_failure_notice_survives_successful_async_stack_grouping() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("rating-stack-fallback");
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["a_1.jpg", "a_2.jpg", "b_1.jpg", "b_2.jpg"] {
            std::fs::write(folder.join(name), b"image").unwrap();
        }
        app.load_folder_and_finish_for_test(folder.clone());
        finish_list_hydration_for_test(&mut app, &ctx);
        let db_path = app.tmp.path().join("stack-failed-rating.db");
        app.rating_db = Some(crate::rating_db::RatingDb::open_at(&db_path).unwrap());
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute_batch("DROP TABLE ratings;")
            .unwrap();
        app.stack_mode_requested = true;
        let spec = crate::rating_sort::RatingSortSpec {
            direction: crate::rating_sort::RatingSortDirection::Desc,
            unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
        };
        crate::rating_sort::with_test_rating_order(spec, || {
            app.load_folder_and_finish_for_test(folder)
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while (app.stack_view.is_none() || app.sidecar_restore_active())
            && std::time::Instant::now() < deadline
        {
            if !app.sidecar_restore_active() {
                app.poll_stack_script(&ctx);
            }
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            !app.sidecar_restore_active(),
            "stack hydration did not settle"
        );
        assert_eq!(app.stack_view.as_ref().unwrap().groups.len(), 2);
        assert_eq!(
            app.stack_view.as_ref().unwrap().index_map_builds,
            1,
            "Standard fallback builds each index map once"
        );
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("評価順を読み取れなかった")
        );
    }

    #[test]
    fn failed_rating_stack_keeps_name_order_across_saved_sort_and_rebase() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("rating-stack-name-fallback");
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["a_1.jpg", "a_2.jpg", "b_1.jpg", "b_2.jpg"] {
            std::fs::write(folder.join(name), b"image").unwrap();
        }
        app.settings.sort_order = SortOrder::FileNameDesc;
        app.load_folder_and_finish_for_test(folder.clone());
        finish_list_hydration_for_test(&mut app, &ctx);
        let db_path = app.tmp.path().join("rating-stack-name-fallback.db");
        app.rating_db = Some(crate::rating_db::RatingDb::open_at(&db_path).unwrap());
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute_batch("DROP TABLE ratings;")
            .unwrap();
        app.stack_mode_requested = true;
        let spec = crate::rating_sort::RatingSortSpec {
            direction: crate::rating_sort::RatingSortDirection::Desc,
            unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
        };
        crate::rating_sort::with_test_rating_order(spec, || {
            app.load_folder_and_finish_for_test(folder)
        });
        finish_list_hydration_for_test(&mut app, &ctx);
        let names = |items: &[GridItem]| {
            items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&app.items),
            ["a_1.jpg", "a_2.jpg", "b_1.jpg", "b_2.jpg"]
        );
        let Some(StackPreparePending::Extracting(pending)) = app.stack_script_pending.as_ref()
        else {
            panic!("fallback must start stack extraction");
        };
        let initial_order = pending.source.order;
        let initial_config_current = app.stack_group_config_current(&pending.source);

        // A different stack setting still requires a rebase; the failed Rating
        // request's name order remains pinned across that transition.
        app.settings.stack_separator = '-';
        app.poll_stack_script(&ctx);
        let Some(StackPreparePending::Extracting(pending)) = app.stack_script_pending.as_ref()
        else {
            panic!("changed separator must rebase stack extraction");
        };
        let rebased_order = pending.source.order;
        let rebased_config_current = app.stack_group_config_current(&pending.source);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while (app.stack_view.is_none() || app.sidecar_restore_active())
            && std::time::Instant::now() < deadline
        {
            if !app.sidecar_restore_active() {
                app.poll_stack_script(&ctx);
            }
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            !app.sidecar_restore_active(),
            "stack hydration did not settle"
        );
        let view = app.stack_view.as_ref().expect("fallback stack grouping");
        assert_eq!(
            names(&view.materialize_flat().0),
            ["a_1.jpg", "a_2.jpg", "b_1.jpg", "b_2.jpg"]
        );
        assert_eq!(
            initial_order,
            crate::rating_sort::ListingOrderRequest::Standard(SortOrder::FileName)
        );
        assert!(initial_config_current);
        assert_eq!(
            rebased_order,
            crate::rating_sort::ListingOrderRequest::Standard(SortOrder::FileName)
        );
        assert!(rebased_config_current);
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .unwrap()
                .0
                .contains("評価順を読み取れなかった")
        );
    }

    fn stack_page_edit_fixture(app: &mut crate::app::App, folder: PathBuf, pages: &[PathBuf]) {
        let media = pages
            .iter()
            .map(|path| StackMember {
                path: path.clone(),
                mtime: 0,
                size: Some(1),
                sort_meta: crate::settings::ListingSortMetadata::new(0, Some(1)),
                is_video: false,
            })
            .collect();
        let view = StackView::build(
            folder.clone(),
            Vec::new(),
            Vec::new(),
            media,
            '_',
            SortOrder::FileName,
        );
        let (items, metas) = view.materialize_aggregated();
        app.current_folder = Some(folder);
        app.items = items;
        app.image_metas = metas;
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; app.items.len()];
        app.stack_view = Some(Arc::new(view));
        app.stack_mode_requested = true;
        app.rebuild_visible_indices();
    }

    #[test]
    fn a2_stack_subfolder_flat_uses_exact_page_key_for_fullscreen() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let dir = app.tmp.path().join("nested");
        std::fs::create_dir(&dir).unwrap();
        let first = dir.join("post_0.png");
        let second = dir.join("post_1.png");
        for path in [&first, &second] {
            image::RgbaImage::new(1, 1).save(path).unwrap();
        }
        let key = crate::adjustment_db::normalize_path(&second);
        app.mask_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        stack_page_edit_fixture(
            &mut app,
            crate::app::subfolder_expansion_synthetic_path(),
            &[first, second],
        );
        let ctx = egui::Context::default();
        app.stack_enter_flat_fullscreen(&ctx, 0);
        for _ in 0..200 {
            app.poll_stack_script(&ctx);
            if app.stack_showing_flat {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.stack_showing_flat);
        assert!(
            app.mask_pages.contains(&1),
            "flat subfolder member must select its saved mask"
        );
    }

    #[test]
    fn a2_stack_subfolder_aggregate_flat_round_trip_preserves_mask() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let dir = app.tmp.path().join("round-trip");
        std::fs::create_dir(&dir).unwrap();
        let first = dir.join("post_0.png");
        let second = dir.join("post_1.png");
        for path in [&first, &second] {
            image::RgbaImage::new(1, 1).save(path).unwrap();
        }
        let key = crate::adjustment_db::normalize_path(&second);
        app.mask_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        stack_page_edit_fixture(
            &mut app,
            crate::app::subfolder_expansion_synthetic_path(),
            &[first, second],
        );
        let ctx = egui::Context::default();
        app.stack_enter_flat_fullscreen(&ctx, 0);
        for _ in 0..200 {
            app.poll_stack_script(&ctx);
            if app.stack_showing_flat {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        app.close_fullscreen();
        app.stack_reconcile_after_fullscreen_close(&ctx);
        assert!(
            !app.stack_showing_flat,
            "closing restores the aggregate immediately"
        );
        assert!(matches!(app.items.first(), Some(GridItem::Stack { .. })));
        assert!(
            app.stack_script_pending.is_none(),
            "unchanged stamps need no worker on close"
        );
        app.stack_enter_flat_fullscreen(&ctx, 0);
        for _ in 0..200 {
            app.poll_stack_script(&ctx);
            if app.stack_showing_flat {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            app.mask_pages.contains(&1),
            "reopened flat member must keep its saved mask"
        );
    }

    #[test]
    fn a2_stack_stale_return_shows_aggregate_and_blocks_grid_until_refresh() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let dir = app.tmp.path().join("stale-return");
        std::fs::create_dir(&dir).unwrap();
        let pages = [
            dir.join("post_0.png"),
            dir.join("post_1.png"),
            dir.join("solo_0.png"),
        ];
        for page in &pages {
            image::RgbaImage::new(1, 1).save(page).unwrap();
        }
        stack_page_edit_fixture(&mut app, dir, &pages);
        let ctx = egui::Context::default();
        app.stack_enter_flat_fullscreen(&ctx, 0);
        for _ in 0..200 {
            app.poll_stack_script(&ctx);
            if app.stack_showing_flat {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.stack_showing_flat);
        let key = crate::adjustment_db::normalize_path(&pages[2]);
        app.mask_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        app.close_fullscreen();
        app.stack_reconcile_after_fullscreen_close(&ctx);
        assert!(!app.stack_showing_flat);
        assert!(!app.grid_item_input_allowed());
        assert!(matches!(app.items.first(), Some(GridItem::Stack { .. })));
        assert!(app.stack_try_open_from_grid(&ctx, 0, false));
        assert!(app.fullscreen_idx.is_none());
        for _ in 0..200 {
            app.poll_stack_script(&ctx);
            if app.grid_item_input_allowed() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.grid_item_input_allowed());
        let solo = app
            .items
            .iter()
            .position(|item| matches!(item, GridItem::Image(path) if path == &pages[2]))
            .unwrap();
        assert!(app.mask_pages.contains(&solo));
    }

    #[test]
    fn a2_stack_normal_folder_flat_mask_control() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let dir = app.tmp.path().join("normal");
        std::fs::create_dir(&dir).unwrap();
        let first = dir.join("post_0.png");
        let second = dir.join("post_1.png");
        for path in [&first, &second] {
            image::RgbaImage::new(1, 1).save(path).unwrap();
        }
        let key = crate::adjustment_db::normalize_path(&second);
        app.mask_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        stack_page_edit_fixture(&mut app, dir, &[first, second]);
        let ctx = egui::Context::default();
        app.stack_enter_flat_fullscreen(&ctx, 0);
        for _ in 0..200 {
            app.poll_stack_script(&ctx);
            if app.stack_showing_flat {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            app.mask_pages.contains(&1),
            "normal folder control retains its mask"
        );
    }

    #[test]
    fn book_structure_rejects_flat_stack_open_until_its_accepted_fullscreen_is_adopted() {
        let mut app = crate::app::setup_app_for_test();
        let dir = app.tmp.path().join("stack-open");
        std::fs::create_dir(&dir).unwrap();
        let paths = [dir.join("post_0.png"), dir.join("post_1.png")];
        for path in &paths {
            image::RgbaImage::new(1, 1).save(path).unwrap();
        }
        stack_page_edit_fixture(&mut app, dir, &paths);
        let books = app.tmp.path().join("books");
        std::fs::create_dir_all(books.join("Old")).unwrap();
        app.settings.book_root = Some(books.clone());
        let ctx = egui::Context::default();
        app.stack_enter_flat_fullscreen(&ctx, 0);
        assert!(app.stack_script_pending.as_ref().unwrap().open_pending());
        app.start_book_rename(&ctx, "Old".into(), "New".into());
        assert!(app.book_structural_op.is_none());
        assert!(books.join("Old").exists());
        assert!(!books.join("New").exists());
        assert!(app.stack_script_pending.as_ref().unwrap().open_pending());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.stack_showing_flat {
            app.poll_stack_script(&ctx);
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(
            app.fullscreen_idx,
            Some(0),
            "refusal preserves the accepted fullscreen tail"
        );
        app.start_book_rename(&ctx, "Old".into(), "New".into());
        assert!(app.book_structural_op.is_some());
    }

    #[test]
    fn visibility_stack_preparation_pairs_final_order_policy_and_logical_identity() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        let logical = PathBuf::from("book.cbr");
        let rows = vec![
            GridItem::Image(PathBuf::from("later.jpg")),
            GridItem::ZipImage {
                zip_path: PathBuf::from("converted-cache.zip"),
                entry_name: "chapter/page.jpg".into(),
            },
            GridItem::Image(PathBuf::from("first.jpg")),
        ];
        let expected = rows
            .iter()
            .map(|item| crate::book_resume_db::PageIdentity::for_item(item, Some(&logical)))
            .collect::<Vec<_>>();
        let prepared = read_stack_candidate(
            StackCandidateOrder::new(rows, vec![None; 3]),
            Default::default(),
            false,
            false,
            &AtomicBool::new(false),
            policy.clone(),
            Some(logical),
        )
        .into_prepared()
        .unwrap()
        .unwrap();
        assert_eq!(prepared.page_identity_index.policy, policy);
        for (index, identity) in expected.into_iter().enumerate() {
            assert_eq!(
                prepared
                    .page_identity_index
                    .resolve(&crate::book_resume_db::ReadingPosition { page: 99, identity }),
                crate::app::file_type_resume::PositionResolution::Restored(index)
            );
        }
        assert_eq!(
            prepared
                .page_identity_index
                .resolve(&crate::book_resume_db::ReadingPosition {
                    page: 0,
                    identity: None,
                }),
            crate::app::file_type_resume::PositionResolution::LegacyWithExclusions
        );
    }

    fn pending_group_for_test(
        app: &mut crate::app::App,
        view: Arc<StackView>,
        ctx: &egui::Context,
    ) -> StackScriptPending {
        let (items, metas) = view.materialize_aggregated();
        let read = read_stack_candidate(
            StackCandidateOrder::new(items, metas),
            crate::app::page_edit_snapshot::PageEditAvailability::for_app(app),
            app.rating_db.is_some(),
            app.tags_db.is_some(),
            &AtomicBool::new(false),
            Default::default(),
            None,
        );
        match &read.result {
            Ok(Some(_)) => {}
            Ok(None) => panic!("the isolated stack candidate unexpectedly became stale"),
            Err(error) => panic!("stack candidate read failed: {error}"),
        }
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(Ok(Some(StackGroupReady {
            view: Arc::clone(&view),
            read,
            rule: None,
            error: None,
        })))
        .unwrap();
        let folder = view.folder.clone();
        app.items = vec![GridItem::Image(folder.join("post_0.png"))];
        app.image_metas = vec![None];
        app.stack_view = None;
        app.stack_mode_requested = true;
        let source = Arc::new(StackGroupingSource {
            origin: StackGroupingOrigin::ListingRefresh,
            hydration_intent: crate::app::StartupListIntent::InternalInstall,
            visibility: app.settings.file_type_visibility.clone(),
            logical_container: app.archive_source_override.clone(),
            folder,
            items: Vec::new(),
            image_metas: Vec::new(),
            listing: StackListingSource::Normal(Arc::new(Vec::new()), StackRatingSource::Standard),
            separator: '_',
            order: crate::rating_sort::ListingOrderRequest::Standard(SortOrder::FileName),
            script_enabled: false,
            group_per_parent: false,
            display_order: app.settings.grid_display_order.clone(),
            available_edits: crate::app::page_edit_snapshot::PageEditAvailability::for_app(app),
            rating_available: app.rating_db.is_some(),
            tags_available: app.tags_db.is_some(),
            group_runs: None,
            read_failures: None,
        });
        let _ = ctx;
        StackScriptPending {
            cancel: Arc::new(AtomicBool::new(false)),
            rx,
            source,
            context_id: app.virtual_list_context_id(),
            items_generation: app.items_generation,
            item_count: app.items.len(),
            sequence: app.stack_request_sequence,
            existing_keys: Default::default(),
            folder_signature: None,
            retry_attempt: 0,
        }
    }

    #[test]
    fn stack_group_selection_survives_list_hydration_after_raw_indices_change() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for use_group_key in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let folder = app.tmp.path().join("group-selection-hydration");
            let same_name_folder = folder.join("a");
            std::fs::create_dir_all(&same_name_folder).unwrap();
            let pages = ["a_1.png", "a_2.png", "b_1.png", "b_2.png"].map(|name| folder.join(name));
            for page in &pages {
                image::RgbaImage::new(1, 1).save(page).unwrap();
            }
            app.settings.sidecar_backup_enabled = false;
            app.settings.tag_sidecar_backup_enabled = false;
            app.settings.stack_separator = '_';
            app.settings.stack_script_enabled = false;
            app.current_folder = Some(folder.clone());
            let view = Arc::new(StackView::build(
                folder.clone(),
                vec![GridItem::Folder(same_name_folder.clone())],
                vec![None],
                pages
                    .iter()
                    .map(|path| StackMember {
                        path: path.clone(),
                        mtime: 0,
                        size: Some(1),
                        sort_meta: crate::settings::ListingSortMetadata::new(0, Some(1)),
                        is_video: false,
                    })
                    .collect(),
                '_',
                SortOrder::FileName,
            ));
            let target_index = view.aggregated_index_for_member_path(&pages[1]).unwrap();
            let mut pending = pending_group_for_test(&mut app, view, &ctx);
            app.items = std::iter::once(GridItem::Folder(same_name_folder))
                .chain(pages.iter().cloned().map(GridItem::Image))
                .collect();
            app.image_metas = vec![None; app.items.len()];
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; app.items.len()];
            let raw_selected = 2;
            assert_eq!(app.items[raw_selected], GridItem::Image(pages[1].clone()));
            assert_ne!(target_index, raw_selected);
            app.selected = Some(raw_selected);
            app.grid_scroll.set_position(125.0);
            app.folder_history
                .insert(folder.clone(), (125.0, Some(raw_selected)));
            app.select_after_load = None;
            app.stack_selection_target = Some(if use_group_key {
                StackSelectionTarget::GroupKey("a".into())
            } else {
                StackSelectionTarget::MemberPath(pages[1].clone())
            });
            pending.item_count = app.items.len();
            app.stack_script_pending = Some(StackPreparePending::Grouping(pending));

            app.poll_stack_script(&ctx);
            assert!(app.stack_view.is_some(), "grouping must be accepted");
            assert!(app.sidecar_restore_active(), "drain the actual map worker");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while app.sidecar_restore_active() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "stack hydration did not settle"
                );
                app.poll_sidecar_restore(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }

            assert_eq!(app.items[0].name(), "a");
            assert_eq!(app.items[target_index].name(), "a");
            assert!(matches!(&app.items[raw_selected], GridItem::Stack { key, .. } if key == "b"));
            assert_eq!(app.selected, Some(target_index), "target={use_group_key}");
            assert_eq!(app.grid_scroll.offset(), 125.0);
            assert!(app.grid_scroll.reveal_requested());
            assert_eq!(app.current_folder.as_ref(), Some(&folder));
            assert_eq!(app.folder_history[&folder], (125.0, Some(raw_selected)));
        }
    }

    #[test]
    fn a2_stack_stale_grouping_after_write_rebases() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("stale-group-write");
        std::fs::create_dir(&folder).unwrap();
        let page = folder.join("post_0.png");
        image::RgbaImage::new(1, 1).save(&page).unwrap();
        stack_page_edit_fixture(&mut app, folder, &[page.clone()]);
        let view = Arc::clone(app.stack_view.as_ref().unwrap());
        let pending = pending_group_for_test(&mut app, view, &ctx);
        app.mask_db
            .as_ref()
            .unwrap()
            .set(
                &crate::adjustment_db::normalize_path(&page),
                &[true],
                &[],
                1,
                1,
            )
            .unwrap();
        app.stack_script_pending = Some(StackPreparePending::Grouping(pending));
        app.poll_stack_script(&ctx);
        assert!(matches!(
            app.stack_script_pending,
            Some(StackPreparePending::Retry(_))
        ));
        assert!(
            app.stack_view.is_none(),
            "stale worker order must not be installed"
        );
    }

    #[test]
    fn a2_stack_stale_grouping_after_new_request_is_rejected() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("stale-group-sequence");
        std::fs::create_dir(&folder).unwrap();
        let page = folder.join("post_0.png");
        image::RgbaImage::new(1, 1).save(&page).unwrap();
        stack_page_edit_fixture(&mut app, folder, &[page]);
        let view = Arc::clone(app.stack_view.as_ref().unwrap());
        let pending = pending_group_for_test(&mut app, view, &ctx);
        app.stack_request_sequence = app.stack_request_sequence.wrapping_add(1);
        app.stack_script_pending = Some(StackPreparePending::Grouping(pending));
        app.poll_stack_script(&ctx);
        assert!(app.stack_script_pending.is_none());
        assert!(
            app.stack_view.is_none(),
            "older switch must not install its grouping"
        );
    }

    #[test]
    fn a2_stack_grouping_rebases_when_non_sort_settings_change() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for changed in 0..3 {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            let folder = app.tmp.path().join(format!("config-{changed}"));
            std::fs::create_dir(&folder).unwrap();
            let page = folder.join("post_0.png");
            image::RgbaImage::new(1, 1).save(&page).unwrap();
            stack_page_edit_fixture(&mut app, folder, &[page]);
            let view = Arc::clone(app.stack_view.as_ref().unwrap());
            let pending = pending_group_for_test(&mut app, view, &ctx);
            match changed {
                0 => app.settings.stack_separator = '-',
                1 => app.settings.stack_script_enabled = true,
                2 => app
                    .settings
                    .grid_display_order
                    .assign(crate::settings::GridItemDisplayKind::Image, 2),
                _ => unreachable!(),
            }
            app.stack_script_pending = Some(StackPreparePending::Grouping(pending));
            app.poll_stack_script(&ctx);
            let Some(StackPreparePending::Extracting(next)) = app.stack_script_pending.as_ref()
            else {
                panic!("changed setting {changed} must rebase, not accept old grouping");
            };
            assert!(app.stack_view.is_none());
            assert!(app.stack_group_config_current(&next.source));
            app.cancel_stack_script_pending();
        }
    }

    #[test]
    fn a2_stack_large_extract_is_sliced_before_worker_grouping() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("large-extract");
        app.current_folder = Some(folder.clone());
        app.stack_mode_requested = true;
        app.items = (0..100_000)
            .map(|index| GridItem::Image(folder.join(format!("post_{index:06}.png"))))
            .collect();
        app.image_metas = vec![None; app.items.len()];
        let metas = vec![ListingSortMetadata::new(0, None); app.items.len()];
        app.spawn_stack_script_worker(
            folder.clone(),
            StackListingSource::Normal(Arc::new(metas), StackRatingSource::Standard),
            '_',
            crate::rating_sort::ListingOrderRequest::Standard(SortOrder::FileName),
            Default::default(),
            None,
            false,
            false,
        );
        let started = std::time::Instant::now();
        app.poll_stack_script(&ctx);
        let elapsed = started.elapsed();
        let copied = match app.stack_script_pending.as_ref() {
            Some(StackPreparePending::Extracting(pending)) => pending.source.items.len(),
            _ => panic!("large source must still be in sliced extraction"),
        };
        assert_eq!(copied, 2048);
        assert!(
            elapsed < std::time::Duration::from_millis(100),
            "single UI slice: {elapsed:?}"
        );
        app.cancel_stack_script_pending();
    }

    #[test]
    fn a2_stack_failed_reads_reuse_grouping_with_bounded_wakes() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("retry-grouping");
        app.current_folder = Some(folder.clone());
        app.stack_mode_requested = true;
        app.items = vec![
            GridItem::Image(folder.join("post_0.png")),
            GridItem::Image(folder.join("post_1.png")),
        ];
        app.image_metas = vec![None; 2];
        let separator = app.settings.stack_separator;
        let sort = app.settings.sort_order;
        let script_enabled = app.settings.stack_script_enabled;
        app.spawn_stack_script_worker(
            folder.clone(),
            StackListingSource::Normal(
                Arc::new(vec![ListingSortMetadata::new(0, None); 2]),
                StackRatingSource::Standard,
            ),
            separator,
            crate::rating_sort::ListingOrderRequest::Standard(sort),
            Default::default(),
            None,
            script_enabled,
            false,
        );
        let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let failures = Arc::new(std::sync::atomic::AtomicUsize::new(3));
        let Some(StackPreparePending::Extracting(pending)) = app.stack_script_pending.as_mut()
        else {
            panic!("extracting")
        };
        pending.source.group_runs = Some(Arc::clone(&runs));
        pending.source.read_failures = Some(Arc::clone(&failures));
        let mut observed_delays = Vec::new();
        for expected_failure in 1..=3 {
            for _ in 0..200 {
                app.poll_stack_script(&ctx);
                if matches!(
                    app.stack_script_pending,
                    Some(StackPreparePending::Retry(_))
                ) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let Some(StackPreparePending::Retry(pending)) = app.stack_script_pending.as_mut()
            else {
                panic!("retry after failure")
            };
            assert_eq!(pending.retry_attempt, expected_failure);
            let remaining = pending
                .due
                .saturating_duration_since(std::time::Instant::now());
            observed_delays.push(remaining);
            assert!(remaining >= std::time::Duration::from_millis(50));
            assert!(remaining <= std::time::Duration::from_secs(4));
            assert_eq!(
                runs.load(Ordering::Relaxed),
                1,
                "read failure must not rerun grouping"
            );
            if expected_failure == 1 {
                let guard = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
                pending.due = std::time::Instant::now();
                app.poll_stack_script(&ctx);
                assert!(matches!(
                    app.stack_script_pending,
                    Some(StackPreparePending::Retry(_))
                ));
                assert_eq!(runs.load(Ordering::Relaxed), 1);
                drop(guard);
            } else {
                pending.due = std::time::Instant::now();
            }
        }
        assert!(observed_delays[1] > observed_delays[0]);
        assert!(observed_delays[2] > observed_delays[1]);
        for _ in 0..200 {
            app.poll_stack_script(&ctx);
            if app.stack_view.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            app.stack_view.is_some(),
            "a later successful read converges without another write"
        );
        assert_eq!(runs.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a2_stack_stale_return_unblocks_after_sustained_failure_and_later_recovers() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("stale-return-failure");
        std::fs::create_dir(&folder).unwrap();
        let page = folder.join("solo_0.png");
        image::RgbaImage::new(1, 1).save(&page).unwrap();
        app.mask_db
            .as_ref()
            .unwrap()
            .set(
                &crate::adjustment_db::normalize_path(&page),
                &[true],
                &[],
                1,
                1,
            )
            .unwrap();
        stack_page_edit_fixture(&mut app, folder.clone(), &[page]);
        let view = Arc::clone(app.stack_view.as_ref().unwrap());
        let (items, metas) = view.materialize_aggregated();
        let accepted = read_stack_candidate(
            StackCandidateOrder::new(items, metas),
            crate::app::page_edit_snapshot::PageEditAvailability::for_app(&app),
            app.rating_db.is_some(),
            app.tags_db.is_some(),
            &AtomicBool::new(false),
            Default::default(),
            None,
        )
        .into_prepared()
        .unwrap()
        .unwrap();
        app.swap_stack_view_items(accepted, &folder, Some(0));
        assert!(
            app.mask_pages.contains(&0),
            "accepted edit is retained during failure"
        );
        app.stack_return_state = Some(StackReturnState::Refreshing {
            view: Arc::clone(&view),
        });
        let (items, metas) = view.materialize_aggregated();
        let mut order = StackCandidateOrder::new(items, metas);
        let failures = Arc::new(std::sync::atomic::AtomicUsize::new(9));
        order.read_failures = Some(Arc::clone(&failures));
        app.start_stack_switch_with_order(
            &ctx,
            view,
            StackSwitchTarget::Aggregated { select: Some(0) },
            Some((order, None)),
            0,
        );
        for attempt in 1..=9 {
            for _ in 0..200 {
                app.poll_stack_script(&ctx);
                if matches!(
                    app.stack_script_pending,
                    Some(StackPreparePending::Retry(_))
                ) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let Some(StackPreparePending::Retry(retry)) = app.stack_script_pending.as_ref() else {
                panic!("failure {attempt} must retain the background retry");
            };
            assert_eq!(retry.retry_attempt, attempt);
            let delay = retry
                .due
                .saturating_duration_since(std::time::Instant::now());
            assert!(delay <= std::time::Duration::from_secs(4));
            if attempt >= 7 {
                assert!(delay >= std::time::Duration::from_millis(3_900));
            }
            assert_eq!(!app.grid_item_input_allowed(), attempt < 8);
            assert!(app.mask_pages.contains(&0));
            if attempt == 8 {
                assert!(matches!(
                    app.stack_return_state,
                    Some(StackReturnState::Recovering { .. })
                ));
                assert_eq!(
                    app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
                    Some("編集情報を更新できませんでした。自動で再試行します。")
                );
            }
            if let Some(StackPreparePending::Retry(retry)) = app.stack_script_pending.as_mut() {
                retry.due = std::time::Instant::now();
            }
        }
        assert_eq!(failures.load(Ordering::Relaxed), 0);
        for _ in 0..200 {
            app.poll_stack_script(&ctx);
            if app.stack_return_state.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            app.stack_return_state.is_none(),
            "successful reread converges without a write"
        );
        assert!(app.stack_script_pending.is_none());
        assert!(app.mask_pages.contains(&0));
    }

    fn with_foreign_epoch_writers(body: impl FnOnce()) {
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
        let writer = std::thread::spawn(move || {
            let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let _page = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
            let _rating = crate::rating_db::RATING_WRITES.begin();
            let _tag = crate::tags_db::TAG_WRITES.begin();
            crate::mask_db::MaskDb::open_at(&temp.path().join("mask.db"))
                .unwrap()
                .set("foreign-page", &[true], &[], 1, 1)
                .unwrap();
            crate::rating_db::RatingDb::open_at(temp.path().join("rating.db"))
                .unwrap()
                .set("foreign-rating", 1)
                .unwrap();
            crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db"))
                .unwrap()
                .set_item_tags("foreign-tag", ["writer"], "test")
                .unwrap();
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        entered_rx.recv().unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
        release_tx.send(()).unwrap();
        writer.join().unwrap();
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    }

    #[test]
    fn audit_a2_stack_subfolder_round_trip_with_foreign_edit_rating_tag_writes() {
        with_foreign_epoch_writers(a2_stack_subfolder_aggregate_flat_round_trip_preserves_mask);
    }

    #[test]
    fn audit_a2_stack_stale_return_with_foreign_edit_rating_tag_writes() {
        with_foreign_epoch_writers(
            a2_stack_stale_return_unblocks_after_sustained_failure_and_later_recovers,
        );
    }

    #[test]
    fn audit_a2_stack_grouping_rebase_with_foreign_edit_rating_tag_writes() {
        with_foreign_epoch_writers(a2_stack_grouping_rebases_when_non_sort_settings_change);
    }

    fn image(path: &str) -> StackMember {
        StackMember {
            path: PathBuf::from(path),
            mtime: 0,
            size: Some(0),
            sort_meta: crate::settings::ListingSortMetadata::new(0, Some(0)),
            is_video: false,
        }
    }

    #[test]
    fn stack_order_1045_image_folder_book_uses_page_order_despite_date_desc_request() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("stack-book-order-1045");
        std::fs::create_dir(&folder).unwrap();
        // The built-in trailing-number rule requires at least two distinct keys.
        for name in ["post_p0.png", "post_p1.png", "solo_p0.png"] {
            image::RgbaImage::new(1, 1).save(folder.join(name)).unwrap();
        }
        app.settings.auto_fullscreen_zip_pdf = true;
        app.settings.auto_fullscreen_image_folders = true;
        app.settings.sort_order = SortOrder::DateDesc;
        let mut scan =
            crate::app::folder_scan::scan_directory_with_settings(&folder, &app.settings).unwrap();
        for member in &mut scan.all_media {
            let mtime = if member.path.file_name().unwrap() == "post_p0.png" {
                100
            } else {
                200
            };
            member.mtime = mtime;
            member.sort_meta.mtime = mtime;
        }
        let listing = crate::app::folder_scan::materialize_local_folder_listing(
            &folder,
            scan,
            &app.settings,
            crate::folder_order::FolderOrderListingInput::from_read(Ok(None)),
        );
        assert_eq!(listing.folder_sort, SortOrder::DateDesc);
        assert_eq!(
            listing
                .items
                .iter()
                .map(|it| it.name().into_owned())
                .collect::<Vec<_>>(),
            ["post_p0.png", "post_p1.png", "solo_p0.png"]
        );
        app.current_folder = Some(folder.clone());
        app.stack_mode_requested = true;
        app.items = listing.items;
        app.image_metas = listing.metas;
        app.spawn_stack_script_worker(
            folder,
            StackListingSource::Normal(Arc::new(listing.sort_metas), StackRatingSource::Standard),
            '_',
            crate::rating_sort::ListingOrderRequest::Standard(SortOrder::DateDesc),
            Default::default(),
            None,
            false,
            false,
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while (app.stack_view.is_none() || app.sidecar_restore_active())
            && std::time::Instant::now() < deadline
        {
            if !app.sidecar_restore_active() {
                app.poll_stack_script(&ctx);
            }
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let view = app
            .stack_view
            .as_ref()
            .expect("book order stack worker completed");
        assert_eq!(view.groups.len(), 2);
        assert_eq!(view.groups[0].members.len(), 2);
        assert_eq!(
            view.groups[0].representative().path.file_name().unwrap(),
            "post_p0.png"
        );
        assert_eq!(
            view.materialize_flat()
                .0
                .iter()
                .map(|it| it.name().into_owned())
                .collect::<Vec<_>>(),
            ["post_p0.png", "post_p1.png", "solo_p0.png"]
        );
    }

    #[test]
    fn stack_order_1045_cross_folder_projection_keeps_mask_and_close_selection() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let root = app.tmp.path().join("stack-projection-1045");
        for parent in ["A", "B"] {
            std::fs::create_dir_all(root.join(parent)).unwrap();
        }
        // Date-desc listing: B/a0, A/b0, B/a1, A/b1. Each cell expands contiguously.
        let paths = [
            root.join("B/a_p0.png"),
            root.join("A/b_p0.png"),
            root.join("B/a_p1.png"),
            root.join("A/b_p1.png"),
        ];
        for path in &paths {
            image::RgbaImage::new(1, 1).save(path).unwrap();
        }
        app.mask_db
            .as_ref()
            .unwrap()
            .set(
                &crate::adjustment_db::normalize_path(&paths[2]),
                &[true],
                &[],
                1,
                1,
            )
            .unwrap();
        let listing = paths
            .iter()
            .cloned()
            .map(GridItem::Image)
            .collect::<Vec<_>>();
        let metas = vec![
            Some((400, 1)),
            Some((300, 1)),
            Some((200, 1)),
            Some((100, 1)),
        ];
        let sort_metas = metas
            .iter()
            .map(|meta| ListingSortMetadata::new(meta.unwrap().0, Some(1)))
            .collect::<Vec<_>>();
        let (passthrough, pass_metas, pass_sort_metas, media) =
            extract_stack_parts(&listing, &metas, &sort_metas);
        let groups = crate::filename_stack::group_media_by_parent(media, '_', SortOrder::DateDesc);
        let view = Arc::new(StackView::from_groups_in_listing_order(
            crate::app::subfolder_expansion_synthetic_path(),
            passthrough,
            pass_metas,
            pass_sort_metas,
            '_',
            groups,
            crate::filename_stack::StackListingOrder::from_items(&listing),
        ));
        app.current_folder = Some(crate::app::subfolder_expansion_synthetic_path());
        (app.items, app.image_metas) = view.materialize_aggregated();
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; app.items.len()];
        app.stack_view = Some(Arc::clone(&view));
        app.stack_mode_requested = true;
        app.rebuild_visible_indices();
        app.stack_enter_flat_fullscreen(&ctx, 1);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.stack_showing_flat && std::time::Instant::now() < deadline {
            app.poll_stack_script(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(app.stack_showing_flat);
        assert_eq!(
            app.items
                .iter()
                .map(|it| it.drag_source_path().unwrap().to_owned())
                .collect::<Vec<_>>(),
            [
                paths[0].clone(),
                paths[2].clone(),
                paths[1].clone(),
                paths[3].clone()
            ]
        );
        assert!(app.mask_pages.contains(&1));
        assert_eq!(app.selected, Some(1));
        app.close_fullscreen();
        app.stack_reconcile_after_fullscreen_close(&ctx);
        assert!(!app.stack_showing_flat);
        assert_eq!(app.selected, Some(0));
        assert_eq!(app.items, view.materialize_aggregated().0);
    }

    #[test]
    #[should_panic]
    fn extract_stack_parts_rejects_misaligned_sort_metadata() {
        let items = vec![GridItem::Image(PathBuf::from(r"C:\root\a.jpg"))];
        let image_metas = vec![Some((1, 1))];
        let listing_sort_metas = Vec::new();
        let _ = extract_stack_parts(&items, &image_metas, &listing_sort_metas);
    }

    #[test]
    fn extract_stack_parts_preserves_video_and_audio_duration_snapshots() {
        use crate::settings::ListingDuration;
        let items = vec![
            GridItem::Video(PathBuf::from(r"C:\root\movie.mp4")),
            GridItem::Audio(PathBuf::from(r"C:\root\song.mp3")),
        ];
        let mut video_meta = ListingSortMetadata::new(7, Some(10));
        video_meta.duration = ListingDuration::Known(1234);
        let mut audio_meta = ListingSortMetadata::new(8, Some(11));
        audio_meta.duration = ListingDuration::Unavailable;
        let (passthrough, _, passthrough_metas, media) = extract_stack_parts(
            &items,
            &[Some((7, 10)), Some((8, 11))],
            &[video_meta, audio_meta],
        );
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].sort_meta, video_meta);
        assert!(media[0].is_video);
        assert!(matches!(passthrough[0], GridItem::Audio(_)));
        assert_eq!(passthrough_metas, [audio_meta]);
    }

    #[test]
    fn page_sort_883_extract_stack_parts_preserves_book_page_counts_and_folder_size() {
        use crate::settings::ListingPageCount;
        let items = vec![
            GridItem::Folder(PathBuf::from(r"C:\root\photos")),
            GridItem::ZipFile(PathBuf::from(r"C:\root\book.zip")),
            GridItem::Image(PathBuf::from(r"C:\root\post_1.jpg")),
        ];
        let mut folder = ListingSortMetadata::new(7, None);
        folder.page_count = ListingPageCount::Known(12);
        let mut book = ListingSortMetadata::new(8, Some(30));
        book.page_count = ListingPageCount::Known(24);
        let image = ListingSortMetadata::new(9, Some(40));
        let (passthrough, metas, sort_metas, media) = extract_stack_parts(
            &items,
            &[Some((7, 0)), Some((8, 30)), Some((9, 40))],
            &[folder, book, image],
        );
        assert_eq!(passthrough.len(), 2);
        assert_eq!(metas, [Some((7, 0)), Some((8, 30))]);
        assert_eq!(sort_metas, [folder, book]);
        assert_eq!(media[0].sort_meta, image);
        assert_eq!(media[0].sort_meta.page_count, ListingPageCount::Missing);
    }

    #[test]
    fn script_grouping_scopes_keys_by_parent_for_subfolder_stack() {
        let images = vec![
            image(r"C:\root\a\scan_001.jpg"),
            image(r"C:\root\a\scan_002.jpg"),
            image(r"C:\root\a\other_001.jpg"),
            image(r"C:\root\a\other_002.jpg"),
            image(r"C:\root\b\scan_001.jpg"),
            image(r"C:\root\b\scan_002.jpg"),
            image(r"C:\root\b\other_001.jpg"),
            image(r"C:\root\b\other_002.jpg"),
        ];
        let (keys, _rule) = stack_script_keys_for_images(
            &images,
            crate::filename_stack_script::DEFAULT_SCRIPT,
            Arc::new(AtomicBool::new(false)),
            true,
        )
        .expect("default script groups per parent");
        assert_eq!(keys.len(), images.len());
        assert_eq!(keys[0], keys[1]);
        assert_eq!(keys[2], keys[3]);
        assert_eq!(keys[4], keys[5]);
        assert_eq!(keys[6], keys[7]);
        assert_ne!(keys[0], keys[2]);
        assert_ne!(keys[0], keys[4]);
        assert_ne!(keys[2], keys[6]);
    }
}

#[cfg(test)]
mod item_rows_1321_tests {
    use super::*;

    #[test]
    fn stale_context_edit_1321_stack_switch_projects_pending_after_prepared_adoption() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("rows-stack");
        app.current_folder = Some(folder.clone());
        let old = GridItem::Image(folder.join("a.png"));
        let other = GridItem::Image(folder.join("b.png"));
        app.items = vec![old.clone(), other.clone()];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 2];
        app.image_metas = vec![None; 2];
        let target = app.page_adjustment_target_for_idx(0).unwrap();
        app.set_local_adjust_layers_for_target(
            &target,
            local_adjust_core::LocalAdjustmentLayers::new(vec![
                local_adjust_core::LocalAdjustmentLayer::new(
                    "pending",
                    local_adjust_core::LocalMask::Full,
                    local_adjust_core::LocalEffect::None,
                ),
            ]),
        );
        let items = vec![other, old];
        let stamp = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample();
        let snapshot = crate::app::page_edit_snapshot::PageEditSnapshot {
            order: Arc::new(
                crate::app::page_edit_snapshot::PageKeyOrder::from_items(&items).unwrap(),
            ),
            stamp: Some(stamp),
            ..Default::default()
        };
        let page_identity_index = Arc::new(
            crate::app::file_type_resume::PreparedPageIdentityIndex::prepare(
                &items,
                None,
                app.settings.file_type_visibility.clone(),
            ),
        );
        app.swap_stack_view_items(
            StackPreparedItems {
                page_identity_index,
                items,
                metas: vec![None; 2],
                videos: Vec::new(),
                edits: crate::app::page_edit_snapshot::StablePageEditProjection {
                    snapshot,
                    projection: Default::default(),
                    stamp,
                },
                rating_cache: Default::default(),
                tags_cache: Default::default(),
                rating_stamp: stamp,
                tag_stamp: stamp,
            },
            &folder,
            None,
        );
        assert!(!app.local_adjust_page_layers.contains_key(&0));
        assert_eq!(app.local_adjust_page_layers[&1][0].name, "pending");
        app.finish_local_adjust_writes();
    }
}
