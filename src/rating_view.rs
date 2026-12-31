//! レーティング一覧ビューの worker / 復元 / ソート。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use crate::grid_item::GridItem;
use crate::rating_db::{RatingItemKind, RatingRow};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum RatingViewSort {
    Normal(crate::settings::SortOrder),
    RatedAtDesc,
    RatedAtAsc,
}

/// Captured rating order, including the seed only for a shuffled normal listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RatingViewOrderRequest {
    Normal(crate::rating_sort::ListingOrderRequest),
    RatedAtDesc,
    RatedAtAsc,
}

impl Default for RatingViewOrderRequest {
    fn default() -> Self {
        Self::RatedAtDesc
    }
}

impl RatingViewOrderRequest {
    pub(crate) fn sort(self) -> RatingViewSort {
        match self {
            Self::Normal(order) => RatingViewSort::Normal(order.standard_fallback()),
            Self::RatedAtDesc => RatingViewSort::RatedAtDesc,
            Self::RatedAtAsc => RatingViewSort::RatedAtAsc,
        }
    }
}

impl Default for RatingViewSort {
    fn default() -> Self {
        Self::RatedAtDesc
    }
}

impl RatingViewSort {
    pub(crate) fn order_request(self, seed: u64) -> RatingViewOrderRequest {
        match self {
            Self::Normal(order) => RatingViewOrderRequest::Normal(
                crate::rating_sort::ListingOrderRequest::from_sort(order, Default::default(), seed),
            ),
            Self::RatedAtDesc => RatingViewOrderRequest::RatedAtDesc,
            Self::RatedAtAsc => RatingViewOrderRequest::RatedAtAsc,
        }
    }

    pub(crate) fn normalized_for_rating_view(self) -> Self {
        match self {
            Self::Normal(order) if order.is_rating() => {
                Self::Normal(crate::settings::SortOrder::FileName)
            }
            Self::Normal(order) => {
                Self::Normal(crate::app::listing_sort::without_lazy_metric_order(order))
            }
            _ => self,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal(order) => order.label(),
            Self::RatedAtDesc => "★設定時刻（新しい順）",
            Self::RatedAtAsc => "★設定時刻（古い順）",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Normal(order) => order.short_label(),
            Self::RatedAtDesc => "★時刻↓",
            Self::RatedAtAsc => "★時刻↑",
        }
    }

    /// カテゴリ再配置 (`grid_display_order`) を通すソートか。
    ///
    /// 時刻ソートは「★を付けた順に一列で見る」ことが要求そのものなので通さない。
    /// 通すとフォルダ / アーカイブが時刻に関係なく先頭へ出て、時刻順が壊れる
    /// (docs/next-release-backlog.md §1.142)。`Normal` はフォルダを先に見せる期待が
    /// 残るので従来どおり通す。
    pub fn arranges_by_category(self) -> bool {
        matches!(self, Self::Normal(_))
    }
}

#[derive(Clone)]
pub struct RatingViewRow {
    pub key: String,
    pub item: GridItem,
    pub image_meta: Option<(i64, i64)>,
    pub rated_at_ms: Option<i64>,
}

pub struct RatingViewBuildResult {
    pub stars: u8,
    pub rows: Vec<RatingViewRow>,
    pub skipped: usize,
    pub(crate) visibility_notice: Option<crate::archive_visibility::ArchiveVisibilityNotice>,
    pub(crate) prepared: Option<RatingViewPreparedItems>,
}

pub(crate) struct RatingViewPreparedItems {
    pub(crate) items: Vec<GridItem>,
    pub(crate) image_metas: Vec<Option<(i64, i64)>>,
    pub(crate) existing_keys: std::collections::HashSet<String>,
    pub(crate) pin_map: std::collections::HashMap<String, crate::folder_thumb_pins::FolderPin>,
    pub(crate) video_items: Vec<(usize, PathBuf, u64)>,
    pub(crate) video_thumb_overrides: std::collections::HashMap<String, PathBuf>,
    pub(crate) page_edits: crate::app::page_edit_snapshot::StablePageEditProjection,
    pub(crate) rating_stamp: crate::page_edit_write_epoch::WriteStamp,
    pub(crate) tag_stamp: crate::page_edit_write_epoch::WriteStamp,
    pub(crate) rating_cache: std::collections::HashMap<usize, u8>,
    pub(crate) tags_cache: std::collections::HashMap<String, Vec<String>>,
}

pub(crate) struct RatingViewPrepareOptions {
    pub(crate) listing_shuffle_seed: u64,
    pub(crate) rating_preview: crate::rating_membership::RatingPreviewRecipe,
    pub(crate) sort: RatingViewSort,
    pub(crate) visibility: crate::file_type_visibility::FileTypeVisibility,
    pub(crate) include_epub: bool,
    pub(crate) intent: RatingViewBuildIntent,
    pub(crate) display_order: crate::settings::GridDisplayOrder,
    pub(crate) pin_db: Option<Arc<crate::folder_thumb_pins::FolderThumbPinDb>>,
    pub(crate) folder_thumb_sort: crate::settings::SortOrder,
    pub(crate) folder_thumb_depth: u32,
    pub(crate) folder_thumb_layout: crate::settings::FolderThumbLayout,
    pub(crate) edits: crate::app::page_edit_snapshot::PageEditAvailability,
    pub(crate) tags_db_path: Option<PathBuf>,
    pub(crate) sidecar_settings: crate::settings::Settings,
    pub(crate) cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope,
}

/// A rating write changes membership without replacing the installed order.
/// Explicit open, sort and reload requests instead establish a new order.
pub(crate) enum RatingViewBuildIntent {
    Reorder,
    Membership { survivor_keys: Vec<String> },
}

pub struct RatingViewPending {
    pub stars: u8,
    pub sequence: u64,
    pub source_generation: u64,
    pub(crate) context: crate::app::ViewerContextId,
    pub rating_write_generation: u64,
    pub(crate) rating_preview: crate::rating_membership::RatingPreviewRecipe,
    pub(crate) rating_adoption: crate::rating_membership::RatingAdoptionIntent,
    pub(crate) sort: RatingViewOrderRequest,
    pub(crate) membership_only: bool,
    /// Direct/history entry keeps its outgoing grid mounted until prepared rows are adopted.
    /// Ordinary reorder and membership refreshes leave this empty.
    pub(crate) navigation: Option<crate::app::RatingNavigationTransition>,
    pub cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<Result<RatingViewBuildResult, String>>,
}

impl RatingViewPending {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn spawn_rating_view_build(
    db_path: PathBuf,
    stars: u8,
    sequence: u64,
    source_generation: u64,
    context: crate::app::ViewerContextId,
    rating_write_generation: u64,
    options: RatingViewPrepareOptions,
) -> RatingViewPending {
    let options_sort = options.sort.order_request(options.listing_shuffle_seed);
    let rating_preview = options.rating_preview.clone();
    let membership_only = matches!(options.intent, RatingViewBuildIntent::Membership { .. });
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);
    let (tx, rx) = mpsc::channel();
    #[cfg(test)]
    let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
    std::thread::Builder::new()
        .name("rating-view-build".to_string())
        .spawn(move || {
            #[cfg(test)]
            let _test_epoch_scope =
                test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
            let result = prepare_rating_view(db_path, stars, options, &cancel_worker);
            let _ = tx.send(result);
        })
        .ok();
    RatingViewPending {
        stars,
        sequence,
        source_generation,
        context,
        rating_write_generation,
        rating_preview,
        rating_adoption: crate::rating_membership::RatingAdoptionIntent::Reconcile,
        sort: options_sort,
        membership_only,
        navigation: None,
        cancel,
        rx,
    }
}

#[cfg(test)]
fn build_rating_view_rows(
    db_path: PathBuf,
    stars: u8,
    cancel: &AtomicBool,
) -> Result<RatingViewBuildResult, rusqlite::Error> {
    build_rating_view_rows_with_recipe(db_path, stars, cancel, &Default::default())
        .map(|(result, _)| result)
}

fn build_rating_view_rows_with_recipe(
    db_path: PathBuf,
    stars: u8,
    cancel: &AtomicBool,
    recipe: &crate::rating_membership::RatingPreviewRecipe,
) -> Result<(RatingViewBuildResult, std::collections::HashMap<String, u8>), rusqlite::Error> {
    // 既存 DB を読み取り専用で開く (マイグレーション DDL を再実行せず、main 接続と
    // 競合しない)。ファイルが無い等で失敗したら作成込みの open_at にフォールバックする。
    let db = match crate::rating_db::RatingDb::open_readonly(&db_path) {
        Ok(db) => db,
        Err(_) => crate::rating_db::RatingDb::open_at(&db_path)?,
    };
    let rows = db.list_by_stars(stars)?;
    let mut ratings = rows
        .iter()
        .map(|row| (row.key.clone(), row.stars))
        .collect::<std::collections::HashMap<_, _>>();
    let mut out = Vec::with_capacity(rows.len());
    let mut skipped = 0usize;
    let mut path_casing = crate::path_key::ExistingPathCasingCache::default();
    for row in rows {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match rating_row_to_view_row_with_cache(&row, &mut path_casing) {
            Some(view_row) => out.push(view_row),
            None => skipped += 1,
        }
    }
    // Fixed-star SQL filtering would otherwise erase this ring's departed row.
    // Resolve its canonical descriptor at the candidate boundary, validating its
    // present source and ordinary visibility before sorting/materialization.
    let mut fixed_filter = [false; 6];
    fixed_filter[stars.clamp(1, 5) as usize] = true;
    for leave in &recipe.entries {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if ratings.contains_key(&leave.key) {
            continue;
        }
        let stored = db.row_for_key(&leave.key)?;
        let current = stored.as_ref().map(|row| row.stars).unwrap_or(0);
        if !recipe.allows(&leave.key, current, &fixed_filter) {
            continue;
        }
        let row = if let Some(stored) = stored {
            rating_row_to_view_row_with_cache(&stored, &mut path_casing)
        } else {
            source_path_for_item(&leave.item)
                .and_then(|path| std::fs::metadata(path).ok())
                .map(|meta| RatingViewRow {
                    key: leave.key.clone(),
                    item: leave.item.clone(),
                    image_meta: Some((mtime_secs(&meta), meta.len().min(i64::MAX as u64) as i64)),
                    rated_at_ms: None,
                })
        };
        if let Some(row) = row {
            ratings.insert(row.key.clone(), current);
            out.push(row);
        }
    }
    Ok((
        RatingViewBuildResult {
            stars,
            rows: out,
            skipped,
            visibility_notice: None,
            prepared: None,
        },
        ratings,
    ))
}

fn prepare_rating_view(
    db_path: PathBuf,
    stars: u8,
    options: RatingViewPrepareOptions,
    cancel: &AtomicBool,
) -> Result<RatingViewBuildResult, String> {
    let rating_before = crate::rating_db::RATING_WRITES.sample();
    let (mut result, rating_values) =
        match build_rating_view_rows_with_recipe(db_path, stars, cancel, &options.rating_preview) {
            Ok(result) => result,
            Err(error) => return Err(error.to_string()),
        };
    if !options.include_epub {
        result.rows.retain(|row| {
            !matches!(&row.item, GridItem::PdfFile(path) if path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("epub")))
        });
    }
    // Project whole rows before sorting/materialization so source keys, rating times and
    // display metadata stay aligned. The rating database remains the full stored catalog.
    let mut visibility =
        crate::archive_visibility::ArchiveVisibilityProjection::new(&options.visibility, cancel);
    result.rows.retain(|row| visibility.allows_item(&row.item));
    result.visibility_notice = visibility.notice();
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    let (mut items, mut image_metas) = sort_and_materialize_rows(
        &mut result.rows,
        options.sort.normalized_for_rating_view(),
        &options.display_order,
        options.listing_shuffle_seed,
    );
    if let RatingViewBuildIntent::Membership { survivor_keys } = options.intent {
        retain_rating_view_survivors_and_append_candidates(&mut result.rows, &survivor_keys);
        (items, image_metas) = crate::grid_item::materialize_view_rows(
            &mut result.rows,
            &options.display_order,
            false,
            |row| &row.item,
            |row| row.image_meta,
        );
    }
    let video_items = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let GridItem::Video(path) = item else {
                return None;
            };
            let size = image_metas[index]
                .map(|(_, size)| size.max(0) as u64)
                .unwrap_or(0);
            Some((index, path.clone(), size))
        })
        .collect();
    let media_paths = items
        .iter()
        .filter_map(|item| match item {
            GridItem::Video(path) | GridItem::Audio(path) => Some(path.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let sidecars = crate::app::folder_scan::discover_aggregate_video_sidecars_while(
        &options.sidecar_settings,
        &media_paths,
        64,
        || !cancel.load(Ordering::Relaxed),
    )
    .ok_or_else(|| "cancelled".to_string())?;
    if sidecars.skipped_parents > 0 {
        crate::logger::log(format!(
            "rating sidecar discovery capped: scanned={} skipped={}",
            sidecars.scanned_parents, sidecars.skipped_parents
        ));
    }
    for (parent, error) in &sidecars.scan_errors {
        crate::logger::log(format!(
            "rating sidecar discovery failed {}: {error}",
            parent.display()
        ));
    }
    let video_thumb_overrides = sidecars.by_video_path;
    let pin_map = if let Some(db) = options.pin_db.as_ref() {
        let containers = items
            .iter()
            .filter_map(GridItem::container_path)
            .collect::<Vec<_>>();
        db.lookup_many(containers)
    } else {
        Default::default()
    };
    let existing_keys = items
        .iter()
        .zip(image_metas.iter())
        .flat_map(|(item, meta)| {
            crate::app::folder_thumb_existing_keys_for_with_layout(
                item,
                *meta,
                &pin_map,
                options.pin_db.as_deref(),
                Some(options.folder_thumb_sort),
                options.folder_thumb_depth,
                true,
                &options.visibility,
                crate::app::cover_auto_crop_for_item(
                    &options.cover_auto_crop_scope,
                    item,
                    None,
                    None,
                ),
                options.folder_thumb_layout,
                None,
                false,
            )
        })
        .collect();
    let page_edits = crate::app::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
        &items,
        options.edits,
        cancel,
    )?
    .ok_or_else(|| "page-edit read changed during rating prepare".to_string())?;
    let rating_cache = items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.accepts_rating())
        .map(|(index, _)| (index, rating_values[&result.rows[index].key]))
        .collect();
    let tag_keys = items
        .iter()
        .filter_map(crate::app::tag_item_path)
        .map(crate::tags_db::item_key_for_path)
        .collect::<std::collections::HashSet<_>>();
    let tag_before = crate::tags_db::TAG_WRITES.sample();
    if tag_before.active_writers != 0 {
        return Err("tag read changed during rating prepare".into());
    }
    let mut loaded_tags = options
        .tags_db_path
        .as_deref()
        .and_then(|path| crate::tags_db::TagsDb::open_readonly(path).ok())
        .map(|db| db.get_many_display_tags(&tag_keys.iter().cloned().collect::<Vec<_>>()))
        .unwrap_or_default();
    let tags_cache = tag_keys
        .into_iter()
        .map(|key| {
            let tags = loaded_tags.remove(&key).unwrap_or_default();
            (key, tags)
        })
        .collect();
    let tag_stamp = crate::tags_db::TAG_WRITES.sample();
    if !crate::page_edit_write_epoch::EditWriteEpoch::read_is_stable(tag_before, tag_stamp) {
        return Err("tag read changed during rating prepare".into());
    }
    let rating_stamp = crate::rating_db::RATING_WRITES.sample();
    if !crate::page_edit_write_epoch::EditWriteEpoch::read_is_stable(rating_before, rating_stamp) {
        return Err("rating read changed during rating prepare".into());
    }
    result.prepared = Some(RatingViewPreparedItems {
        items,
        image_metas,
        existing_keys,
        pin_map,
        video_items,
        video_thumb_overrides,
        page_edits,
        rating_stamp,
        tag_stamp,
        rating_cache,
        tags_cache,
    });
    Ok(result)
}

fn retain_rating_view_survivors_and_append_candidates(
    rows: &mut Vec<RatingViewRow>,
    survivor_keys: &[String],
) {
    let candidates = std::mem::take(rows);
    let mut by_key = candidates
        .iter()
        .cloned()
        .map(|row| (row.key.clone(), row))
        .collect::<std::collections::HashMap<_, _>>();
    for key in survivor_keys {
        if let Some(row) = by_key.remove(key) {
            rows.push(row);
        }
    }
    for candidate in candidates {
        if let Some(row) = by_key.remove(&candidate.key) {
            rows.push(row);
        }
    }
}

pub fn sort_rows(rows: &mut [RatingViewRow], sort: RatingViewSort, seed: u64) {
    match sort {
        RatingViewSort::RatedAtDesc => rows.sort_by(|a, b| {
            cmp_optional_i64_none_last(a.rated_at_ms, b.rated_at_ms, false)
                .then_with(|| compare_row_names(a, b, crate::settings::SortOrder::FileName))
        }),
        RatingViewSort::RatedAtAsc => rows.sort_by(|a, b| {
            cmp_optional_i64_none_last(a.rated_at_ms, b.rated_at_ms, true)
                .then_with(|| compare_row_names(a, b, crate::settings::SortOrder::FileName))
        }),
        RatingViewSort::Normal(order) => {
            let order = crate::app::listing_sort::without_lazy_metric_order(order);
            if order == crate::settings::SortOrder::Shuffle {
                let request = crate::rating_sort::ListingOrderRequest::Shuffle { seed };
                let keys = rows
                    .iter()
                    .map(|row| {
                        (
                            row.key.clone(),
                            request.row_key(row.item.name().as_ref(), Path::new(&row.key)),
                        )
                    })
                    .collect::<std::collections::HashMap<_, _>>();
                rows.sort_by(|a, b| {
                    order
                        .compare_listing_keys(
                            &keys[&a.key],
                            crate::settings::ListingSortMetadata::new(0, None),
                            &keys[&b.key],
                            crate::settings::ListingSortMetadata::new(0, None),
                        )
                        .then_with(|| a.key.cmp(&b.key))
                });
            } else {
                rows.sort_by(|a, b| compare_row_names(a, b, order));
            }
        }
    }
}

/// 行をソートし、そのまま grid の items と同位置メタデータへ落とす。
///
/// 時刻ソートの間はカテゴリ再配置を通さないので、返る items の順序は [`sort_rows`] の
/// 結果と一致する (§1.142)。`Normal` のときだけ再配置を通し、`rows` も再配置後の順序へ
/// 並べ直す。
pub fn sort_and_materialize_rows(
    rows: &mut Vec<RatingViewRow>,
    sort: RatingViewSort,
    display_order: &crate::settings::GridDisplayOrder,
    seed: u64,
) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
    sort_and_materialize_rows_with_visibility(rows, sort, display_order, &Default::default(), seed)
}

pub fn sort_and_materialize_rows_with_visibility(
    rows: &mut Vec<RatingViewRow>,
    sort: RatingViewSort,
    display_order: &crate::settings::GridDisplayOrder,
    visibility: &crate::file_type_visibility::FileTypeVisibility,
    seed: u64,
) -> (Vec<GridItem>, Vec<Option<(i64, i64)>>) {
    rows.retain(|row| visibility.allows_grid_item(&row.item));
    sort_rows(rows, sort, seed);
    crate::grid_item::materialize_view_rows(
        rows,
        display_order,
        sort.arranges_by_category(),
        |row| &row.item,
        |row| row.image_meta,
    )
}

fn compare_row_names(
    a: &RatingViewRow,
    b: &RatingViewRow,
    order: crate::settings::SortOrder,
) -> std::cmp::Ordering {
    let name_a = a.item.name();
    let name_b = b.item.name();
    let key_a = order.row_key_without_shuffle(name_a.as_ref());
    let key_b = order.row_key_without_shuffle(name_b.as_ref());
    let meta_a = crate::grid_item::listing_sort_metadata_for_item(
        &a.item,
        crate::settings::ListingSortMetadata::new(
            a.image_meta.map(|(mtime, _)| mtime).unwrap_or(0),
            a.image_meta.map(|(_, size)| size),
        ),
    );
    let meta_b = crate::grid_item::listing_sort_metadata_for_item(
        &b.item,
        crate::settings::ListingSortMetadata::new(
            b.image_meta.map(|(mtime, _)| mtime).unwrap_or(0),
            b.image_meta.map(|(_, size)| size),
        ),
    );
    order.compare_listing_keys(&key_a, meta_a, &key_b, meta_b)
}

fn cmp_optional_i64_none_last(
    a: Option<i64>,
    b: Option<i64>,
    ascending: bool,
) -> std::cmp::Ordering {
    match (a, b) {
        (Some(av), Some(bv)) if ascending => av.cmp(&bv),
        (Some(av), Some(bv)) => bv.cmp(&av),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

pub fn rating_row_to_view_row(row: &RatingRow) -> Option<RatingViewRow> {
    rating_row_to_view_row_with_cache(
        row,
        &mut crate::path_key::ExistingPathCasingCache::default(),
    )
}

fn rating_row_to_view_row_with_cache(
    row: &RatingRow,
    path_casing: &mut crate::path_key::ExistingPathCasingCache,
) -> Option<RatingViewRow> {
    let item = match row.kind {
        Some(kind) => item_from_kind(row, kind, path_casing)
            .or_else(|| item_from_legacy_key(row, path_casing))?,
        None => item_from_legacy_key(row, path_casing)?,
    };
    let meta_path = source_path_for_item(&item)?;
    let fs_meta = std::fs::metadata(meta_path).ok()?;
    let image_meta = Some((
        mtime_secs(&fs_meta),
        fs_meta.len().min(i64::MAX as u64) as i64,
    ));
    Some(RatingViewRow {
        key: row.key.clone(),
        item,
        image_meta,
        rated_at_ms: row.rated_at_ms,
    })
}

fn item_from_kind(
    row: &RatingRow,
    kind: RatingItemKind,
    path_casing: &mut crate::path_key::ExistingPathCasingCache,
) -> Option<GridItem> {
    match kind {
        RatingItemKind::Image => Some(GridItem::Image(existing_source_or_key_path(
            row,
            path_casing,
        )?)),
        RatingItemKind::Video => Some(GridItem::Video(existing_source_or_key_path(
            row,
            path_casing,
        )?)),
        RatingItemKind::Audio => Some(GridItem::Audio(existing_source_or_key_path(
            row,
            path_casing,
        )?)),
        RatingItemKind::Folder => Some(GridItem::Folder(existing_source_or_key_path(
            row,
            path_casing,
        )?)),
        RatingItemKind::ZipFile => Some(GridItem::ZipFile(existing_source_or_key_path(
            row,
            path_casing,
        )?)),
        RatingItemKind::PdfFile => Some(GridItem::PdfFile(existing_source_or_key_path(
            row,
            path_casing,
        )?)),
        RatingItemKind::ConvertibleArchive => {
            let path = existing_source_or_key_path(row, path_casing)?;
            let format = row
                .archive_format
                .as_deref()
                .and_then(crate::reading_history_db::archive_format_from_str)
                .or_else(|| archive_format_for_path(&path))?;
            Some(GridItem::ConvertibleArchive { path, format })
        }
        RatingItemKind::ZipImage => {
            let zip_path = existing_source_or_key_path(row, path_casing)?;
            let entry_name = row.entry_name.clone().or_else(|| {
                legacy_entry_from_key(&row.key)
                    .and_then(|entry| resolve_legacy_zip_entry_name(&zip_path, &entry))
            })?;
            Some(GridItem::ZipImage {
                zip_path,
                entry_name,
            })
        }
        RatingItemKind::PdfPage => {
            let pdf_path = existing_source_or_key_path(row, path_casing)?;
            let page_num = row
                .page_num
                .or_else(|| legacy_pdf_page_from_key(&row.key))?;
            Some(GridItem::PdfPage {
                pdf_path,
                page_num,
                content_type: None,
            })
        }
        RatingItemKind::ZipDir => {
            let zip_path = existing_source_or_key_path(row, path_casing)?;
            let dir_prefix = row.dir_prefix.clone()?;
            let is_archive = row
                .zipdir_is_archive
                .unwrap_or_else(|| zipdir_prefix_is_archive(&dir_prefix));
            Some(GridItem::ZipDir {
                zip_path,
                dir_prefix,
                is_archive,
                representative: row.zipdir_representative.clone(),
            })
        }
    }
}

fn item_from_legacy_key(
    row: &RatingRow,
    path_casing: &mut crate::path_key::ExistingPathCasingCache,
) -> Option<GridItem> {
    let Some((left, right)) = row.key.split_once("::") else {
        return item_from_plain_path(&existing_path(PathBuf::from(&row.key), path_casing)?);
    };
    let container = existing_path(PathBuf::from(left), path_casing)?;
    if crate::folder_tree::is_paged_document_path(&container)
        && let Some(page_num) = parse_page_key(right)
    {
        return Some(GridItem::PdfPage {
            pdf_path: container,
            page_num,
            content_type: None,
        });
    }
    if entry_is_image(right) {
        let entry_name = resolve_legacy_zip_entry_name(&container, right)?;
        return Some(GridItem::ZipImage {
            zip_path: container,
            entry_name,
        });
    }
    None
}

fn item_from_plain_path(path: &Path) -> Option<GridItem> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.is_dir() {
        return Some(GridItem::Folder(path.to_path_buf()));
    }
    if !meta.is_file() {
        return None;
    }
    let ext = ext_lower(path);
    if crate::folder_tree::is_recognized_image_ext(&ext) {
        Some(GridItem::Image(path.to_path_buf()))
    } else if crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        Some(GridItem::Video(path.to_path_buf()))
    } else if crate::folder_tree::SUPPORTED_AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        Some(GridItem::Audio(path.to_path_buf()))
    } else if crate::folder_tree::is_zip_extension(&ext) {
        Some(GridItem::ZipFile(path.to_path_buf()))
    } else if crate::folder_tree::is_paged_document_path(path) {
        Some(GridItem::PdfFile(path.to_path_buf()))
    } else if let Some(format) = crate::archive_converter::ArchiveFormat::from_extension(&ext) {
        Some(GridItem::ConvertibleArchive {
            path: path.to_path_buf(),
            format,
        })
    } else {
        None
    }
}

fn existing_source_or_key_path(
    row: &RatingRow,
    path_casing: &mut crate::path_key::ExistingPathCasingCache,
) -> Option<PathBuf> {
    row.source_path
        .as_ref()
        .map(PathBuf::from)
        .and_then(|path| existing_path(path, path_casing))
        .or_else(|| key_source_path(&row.key).and_then(|path| existing_path(path, path_casing)))
}

fn key_source_path(key: &str) -> Option<PathBuf> {
    let left = key.split_once("::").map(|(left, _)| left).unwrap_or(key);
    (!left.is_empty()).then(|| PathBuf::from(left))
}

fn existing_path(
    path: PathBuf,
    path_casing: &mut crate::path_key::ExistingPathCasingCache,
) -> Option<PathBuf> {
    let existing = if matches!(path.try_exists(), Ok(true)) {
        path
    } else {
        find_case_insensitive_sibling(&path)?
    };
    Some(path_casing.restore(&existing).unwrap_or(existing))
}

fn find_case_insensitive_sibling(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    let wanted = path.file_name()?.to_string_lossy().to_lowercase();
    for entry in std::fs::read_dir(parent).ok()? {
        let Ok(entry) = entry else {
            continue;
        };
        if entry.file_name().to_string_lossy().to_lowercase() == wanted {
            return Some(entry.path());
        }
    }
    None
}

fn source_path_for_item(item: &GridItem) -> Option<&Path> {
    match item {
        GridItem::Folder(p)
        | GridItem::Image(p)
        | GridItem::Video(p)
        | GridItem::Audio(p)
        | GridItem::ZipFile(p)
        | GridItem::PdfFile(p) => Some(p),
        GridItem::ConvertibleArchive { path, .. } => Some(path),
        GridItem::ZipImage { zip_path, .. } => Some(zip_path),
        GridItem::PdfPage { pdf_path, .. } => Some(pdf_path),
        GridItem::ZipDir { zip_path, .. } => Some(zip_path),
        _ => None,
    }
}

fn legacy_entry_from_key(key: &str) -> Option<String> {
    key.split_once("::")
        .map(|(_, right)| right.to_string())
        .filter(|right| !right.is_empty())
}

fn resolve_legacy_zip_entry_name(zip_path: &Path, legacy_entry: &str) -> Option<String> {
    let wanted = normalize_legacy_zip_entry_name(legacy_entry);
    let entries = crate::zip_loader::enumerate_image_entries(zip_path).ok()?;
    let mut matches = entries
        .into_iter()
        .filter(|entry| normalize_legacy_zip_entry_name(&entry.entry_name) == wanted);
    let first = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(first.entry_name)
}

fn normalize_legacy_zip_entry_name(entry: &str) -> String {
    entry.replace('\\', "/").to_lowercase()
}

fn legacy_pdf_page_from_key(key: &str) -> Option<u32> {
    key.split_once("::")
        .and_then(|(_, right)| parse_page_key(right))
}

fn parse_page_key(raw: &str) -> Option<u32> {
    raw.strip_prefix("page_")?.parse::<u32>().ok()
}

fn entry_is_image(entry: &str) -> bool {
    let ext = entry
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    crate::folder_tree::is_member_image_ext(&ext)
}

fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn archive_format_for_path(path: &Path) -> Option<crate::archive_converter::ArchiveFormat> {
    path.extension()
        .and_then(|e| e.to_str())
        .and_then(crate::archive_converter::ArchiveFormat::from_extension)
}

fn zipdir_prefix_is_archive(prefix: &str) -> bool {
    let trimmed = prefix.trim_end_matches('/');
    let last = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let ext = last
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    crate::folder_tree::is_zip_extension(&ext)
        || crate::archive_converter::ArchiveFormat::from_extension(&ext).is_some()
}

fn mtime_secs(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #[test]
    fn normal_rating_sort_keeps_equal_names_in_input_order() {
        let mut rows = ["c:/z/same.jpg", "c:/a/same.jpg"].map(|path| RatingViewRow {
            key: path.to_owned(),
            item: GridItem::Image(path.into()),
            image_meta: None,
            rated_at_ms: None,
        });
        let expected = rows.iter().map(|row| row.key.clone()).collect::<Vec<_>>();
        sort_rows(
            &mut rows,
            RatingViewSort::Normal(crate::settings::SortOrder::FileName),
            17,
        );
        assert_eq!(
            rows.iter().map(|row| row.key.clone()).collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn shuffle_rating_rows_keeps_survivor_order_and_uses_seed() {
        let base = (0..30)
            .map(|i| RatingViewRow {
                key: format!("c:/rating/{i}.jpg"),
                item: GridItem::Image(PathBuf::from(format!("c:/rating/{i}.jpg"))),
                image_meta: None,
                rated_at_ms: None,
            })
            .collect::<Vec<_>>();
        let sort = RatingViewSort::Normal(crate::settings::SortOrder::Shuffle);
        let mut a = base.clone();
        sort_rows(&mut a, sort, 17);
        let mut b = base.clone();
        b.reverse();
        sort_rows(&mut b, sort, 17);
        assert_eq!(keys(&a), keys(&b));
        sort_rows(&mut b, sort, 23);
        assert_ne!(keys(&a), keys(&b));
        let removed = a[4].key.clone();
        b = base;
        b.retain(|row| row.key != removed);
        sort_rows(&mut b, sort, 17);
        a.retain(|row| row.key != removed);
        assert_eq!(keys(&a), keys(&b));
    }

    use super::*;
    use crate::rating_db::{RatingItemKind, RatingRow};
    use std::io::Write;

    fn membership_options(
        recipe: crate::rating_membership::RatingPreviewRecipe,
    ) -> RatingViewPrepareOptions {
        RatingViewPrepareOptions {
            listing_shuffle_seed: 0,
            rating_preview: recipe,
            sort: RatingViewSort::default(),
            visibility: Default::default(),
            include_epub: true,
            intent: RatingViewBuildIntent::Reorder,
            display_order: Default::default(),
            pin_db: None,
            folder_thumb_sort: crate::settings::SortOrder::FileName,
            folder_thumb_depth: 0,
            folder_thumb_layout: crate::settings::FolderThumbLayout::Single,
            edits: Default::default(),
            tags_db_path: None,
            sidecar_settings: Default::default(),
            cover_auto_crop_scope: Default::default(),
        }
    }

    #[test]
    fn favorite_cover_auto_crop_rating_prepare_uses_item_location() {
        use crate::cover_auto_crop::{AutoCropIdentity, CoverAutoCropScope};
        use crate::settings::{FavoriteCoverAutoCropPreference, FavoriteEntry, ReadingDirection};

        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let favorite_root = temp.path().join("photos");
        std::fs::create_dir(&favorite_root).unwrap();
        let inside = favorite_root.join("inside.zip");
        let outside = temp.path().join("outside.zip");
        let db_path = temp.path().join("rating.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        for path in [&inside, &outside] {
            write_zip_entries(path, &["cover.jpg"]);
            db.set_user_rating(
                &crate::path_key::normalize_keep_drive(path),
                3,
                Some(
                    &crate::rating_db::RatingMeta::new(RatingItemKind::ZipFile)
                        .with_source_path(path),
                ),
            )
            .unwrap();
        }
        drop(db);
        let mut favorite = FavoriteEntry::new("photos".into(), favorite_root);
        favorite.cover_auto_crop = FavoriteCoverAutoCropPreference::Off;
        let settings = crate::settings::Settings {
            thumb_cover_auto_crop: true,
            thumb_cover_auto_crop_binding: ReadingDirection::Ltr,
            favorites: vec![favorite],
            ..Default::default()
        };
        let mut options = membership_options(Default::default());
        options.cover_auto_crop_scope = CoverAutoCropScope::from_settings(&settings);
        options.sidecar_settings = settings.thumbnail_source_discovery_snapshot();
        assert!(options.sidecar_settings.favorites.is_empty());
        let prepared = prepare_rating_view(db_path, 3, options, &AtomicBool::new(false))
            .unwrap()
            .prepared
            .unwrap();
        assert_eq!(prepared.items.len(), 2);
        let identity = AutoCropIdentity::new(ReadingDirection::Ltr);
        for (path, automatic) in [(&inside, None), (&outside, Some(identity))] {
            assert!(prepared.items.contains(&GridItem::ZipFile(path.clone())));
            let base = format!("zipthumb:{}", path.display());
            let mut request = crate::thumb_loader::LoadRequest {
                path: path.clone(),
                cache_key_override: Some(base.clone()),
                ..Default::default()
            };
            request.set_auto_cover_crop(automatic);
            let expected = crate::thumb_loader::cache_key_for_request(&request).unwrap();
            assert!(
                prepared.existing_keys.contains(expected.as_ref()),
                "{expected}"
            );
            let automatic_key = crate::thumb_loader::representative_cache_key_for_policy_with_auto(
                &base,
                &settings.file_type_visibility,
                Some(identity),
            );
            assert_eq!(
                prepared.existing_keys.contains(&automatic_key),
                automatic.is_some()
            );
        }
    }

    #[test]
    fn cover_auto_rating_rar_survival_uses_current_v4r_key() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let rar = temp.path().join("book.cbr");
        std::fs::write(&rar, b"metadata only").unwrap();
        let db_path = temp.path().join("rating.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        let mut meta = crate::rating_db::RatingMeta::new(RatingItemKind::ConvertibleArchive)
            .with_source_path(&rar);
        meta.archive_format = Some("rar".into());
        db.set_user_rating(&crate::path_key::normalize_keep_drive(&rar), 3, Some(&meta))
            .unwrap();
        drop(db);
        for binding in [
            crate::settings::ReadingDirection::Rtl,
            crate::settings::ReadingDirection::Ltr,
        ] {
            let mut options = membership_options(Default::default());
            let settings = crate::settings::Settings {
                thumb_cover_auto_crop: true,
                thumb_cover_auto_crop_binding: binding,
                ..Default::default()
            };
            options.cover_auto_crop_scope =
                crate::cover_auto_crop::CoverAutoCropScope::from_settings(&settings);
            options.sidecar_settings = settings.thumbnail_source_discovery_snapshot();
            let prepared =
                prepare_rating_view(db_path.clone(), 3, options, &AtomicBool::new(false))
                    .unwrap()
                    .prepared
                    .unwrap();
            let base = crate::app::convertible_archive_cache_base_key(
                &rar,
                crate::archive_converter::ArchiveFormat::Rar,
                true,
            )
            .unwrap();
            let expected = crate::thumb_loader::representative_cache_key_for_policy_with_auto(
                &base,
                &Default::default(),
                Some(crate::cover_auto_crop::AutoCropIdentity::new(binding)),
            );
            assert!(expected.contains("|autocrop:v4r:"));
            assert!(prepared.existing_keys.contains(&expected));
            assert!(
                !prepared
                    .existing_keys
                    .iter()
                    .any(|key| key.contains("|autocrop:v4:"))
            );
        }
    }

    #[test]
    fn cover_auto_rating_prepare_uses_binding_snapshot_and_ignores_reading_direction() {
        use crate::settings::ReadingDirection::{Ltr, Rtl};
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let zip = temp.path().join("book.zip");
        write_zip_entries(&zip, &["cover.jpg"]);
        let db_path = temp.path().join("rating.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        let key = crate::path_key::normalize_keep_drive(&zip);
        db.set_user_rating(
            &key,
            3,
            Some(
                &crate::rating_db::RatingMeta::new(RatingItemKind::ZipFile).with_source_path(&zip),
            ),
        )
        .unwrap();
        drop(db);
        for binding in [Rtl, Ltr] {
            let mut previous = None;
            for reading in [Ltr, Rtl] {
                let settings = crate::settings::Settings {
                    thumb_cover_auto_crop: true,
                    thumb_cover_auto_crop_binding: binding,
                    default_reading_direction: reading,
                    ..Default::default()
                };
                let mut options = membership_options(Default::default());
                // Match App's capture at the rating worker boundary, rather
                // than passing the live Settings directly.
                options.cover_auto_crop_scope =
                    crate::cover_auto_crop::CoverAutoCropScope::from_settings(&settings);
                options.sidecar_settings = settings.thumbnail_source_discovery_snapshot();
                let prepared =
                    prepare_rating_view(db_path.clone(), 3, options, &AtomicBool::new(false))
                        .unwrap()
                        .prepared
                        .unwrap();
                let expected = format!(
                    "zipthumb:{}|autocrop:{}",
                    zip.display(),
                    crate::cover_auto_crop::AutoCropIdentity::new(binding).suffix()
                );
                assert!(
                    prepared.existing_keys.contains(&expected),
                    "missing {expected}: {:?}",
                    prepared.existing_keys
                );
                let other = if binding == Rtl { Ltr } else { Rtl };
                let stale = format!(
                    "zipthumb:{}|autocrop:{}",
                    zip.display(),
                    crate::cover_auto_crop::AutoCropIdentity::new(other).suffix()
                );
                assert!(!prepared.existing_keys.contains(&stale));
                if let Some(previous) = previous {
                    assert_eq!(prepared.existing_keys, previous);
                }
                previous = Some(prepared.existing_keys);
            }
        }
    }

    #[test]
    fn cover_auto_rating_folder_switch_uses_v4f_from_settings_snapshot() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("book");
        std::fs::create_dir(&folder).unwrap();
        let db_path = temp.path().join("ratings.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        db.set_user_rating(
            &crate::path_key::normalize_keep_drive(&folder),
            3,
            Some(
                &crate::rating_db::RatingMeta::new(RatingItemKind::Folder)
                    .with_source_path(&folder),
            ),
        )
        .unwrap();
        drop(db);
        for folders in [false, true] {
            for binding in [
                crate::settings::ReadingDirection::Rtl,
                crate::settings::ReadingDirection::Ltr,
            ] {
                let settings = crate::settings::Settings {
                    thumb_cover_auto_crop: true,
                    thumb_cover_auto_crop_folders: folders,
                    thumb_cover_auto_crop_binding: binding,
                    ..Default::default()
                };
                let mut options = membership_options(Default::default());
                options.cover_auto_crop_scope =
                    crate::cover_auto_crop::CoverAutoCropScope::from_settings(&settings);
                options.sidecar_settings = settings.thumbnail_source_discovery_snapshot();
                let prepared =
                    prepare_rating_view(db_path.clone(), 3, options, &AtomicBool::new(false))
                        .unwrap()
                        .prepared
                        .unwrap();
                let expected = format!(
                    "|autocrop:{}:{}",
                    if folders { "v4f" } else { "v4" },
                    if binding == crate::settings::ReadingDirection::Rtl {
                        "rtl"
                    } else {
                        "ltr"
                    }
                );
                let keys: Vec<_> = prepared
                    .existing_keys
                    .iter()
                    .filter(|key| key.starts_with("folderthumb:"))
                    .collect();
                assert!(!keys.is_empty());
                assert!(
                    keys.iter().any(|key| key.contains(&expected)),
                    "{keys:?} expected {expected}"
                );
                assert!(!keys.iter().any(|key| key.contains(if folders {
                    "|autocrop:v4:"
                } else {
                    "|autocrop:v4f:"
                })));
            }
        }
    }

    #[test]
    fn rating_membership_prepare_rejects_active_write_and_old_ready_after_restore() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("rating.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        let a = tmp.path().join("a.jpg");
        let b = tmp.path().join("b.jpg");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        let key = crate::adjustment_db::normalize_path(&a);
        db.set_user_rating(&key, 0, None).unwrap();
        db.set_user_rating(&crate::adjustment_db::normalize_path(&b), 3, None)
            .unwrap();
        let old = prepare_rating_view(
            db_path.clone(),
            3,
            membership_options(Default::default()),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(old.rows.len(), 1);
        let stamp = old.prepared.unwrap().rating_stamp;
        db.set_user_rating(&key, 3, None).unwrap();
        assert!(!crate::rating_db::RATING_WRITES.accepts(stamp));
        let restored = prepare_rating_view(
            db_path.clone(),
            3,
            membership_options(Default::default()),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(restored.rows.len(), 2);
        let writing = crate::rating_db::RATING_WRITES.begin();
        assert_eq!(
            prepare_rating_view(
                db_path,
                3,
                membership_options(Default::default()),
                &AtomicBool::new(false)
            )
            .err()
            .as_deref(),
            Some("rating read changed during rating prepare")
        );
        drop(writing);
    }

    #[test]
    fn rating_membership_ring_candidate_merges_current_hits_and_true_rating_values() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("rating.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        let a = tmp.path().join("a.jpg");
        let b = tmp.path().join("b.jpg");
        let c = tmp.path().join("c.jpg");
        for path in [&a, &b, &c] {
            std::fs::write(path, b"image").unwrap();
        }
        let key = crate::adjustment_db::normalize_path(&a);
        db.set_user_rating(&key, 0, None).unwrap();
        for path in [&b, &c] {
            db.set_user_rating(&crate::adjustment_db::normalize_path(path), 3, None)
                .unwrap();
        }
        let recipe = crate::rating_membership::RatingPreviewRecipe {
            entries: vec![crate::rating_membership::RatingPreviewLeave {
                key: key.clone(),
                item: GridItem::Image(a.clone()),
                before: 3,
                after: 0,
                write_generation: 1,
            }],
        };
        let held = prepare_rating_view(
            db_path.clone(),
            3,
            membership_options(recipe.clone()),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(held.rows.len(), 3);
        let a_index = held.rows.iter().position(|row| row.key == key).unwrap();
        assert_eq!(held.prepared.unwrap().rating_cache[&a_index], 0);
        let closed = prepare_rating_view(
            db_path.clone(),
            3,
            membership_options(Default::default()),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(closed.rows.len(), 2);
        std::fs::remove_file(a).unwrap();
        let deleted = prepare_rating_view(
            db_path,
            3,
            membership_options(recipe),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            deleted.rows.len(),
            2,
            "recipe cannot revive a missing source"
        );
    }

    #[test]
    fn visibility_rating_worker_preserves_cache_proof_and_ratings_without_current_source() {
        for missing_source in [false, true] {
            let _epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let guard = crate::data_dir::TestDataDirGuard::new();
            let (source, cached) =
                crate::archive_visibility::legacy_conversion_fixture(guard.path());
            let source_bytes = std::fs::read(&source).unwrap();
            let db_path = guard.path().join("rating.db");
            let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
            for member in [
                "root.jpg",
                "chapter.zip/page.jpg",
                "notes.zip/page.jpg",
                "missing.jpg",
            ] {
                let mut meta =
                    crate::rating_db::RatingMeta::new(crate::rating_db::RatingItemKind::ZipImage)
                        .with_source_path(&cached);
                meta.entry_name = Some(member.into());
                db.set_user_rating(
                    &format!("{}::{member}", cached.to_string_lossy()),
                    4,
                    Some(&meta),
                )
                .unwrap();
            }
            let stored = db.list_by_stars(4).unwrap();
            let invalidate_source = || {
                if missing_source {
                    std::fs::remove_file(&source).unwrap();
                } else {
                    std::fs::write(&source, b"changed original archive").unwrap();
                }
            };
            let options = || RatingViewPrepareOptions {
                listing_shuffle_seed: 0,
                rating_preview: Default::default(),
                sort: RatingViewSort::default(),
                include_epub: true,
                intent: RatingViewBuildIntent::Reorder,
                visibility: crate::file_type_visibility::FileTypeVisibility {
                    excluded_categories: [crate::file_type_visibility::FileTypeCategory::Zip]
                        .into_iter()
                        .collect(),
                    ..Default::default()
                },
                display_order: Default::default(),
                pin_db: None,
                folder_thumb_sort: crate::settings::SortOrder::FileName,
                folder_thumb_depth: 0,
                folder_thumb_layout: crate::settings::FolderThumbLayout::Single,
                edits: Default::default(),
                tags_db_path: None,
                sidecar_settings: crate::settings::Settings::default(),
                cover_auto_crop_scope: Default::default(),
            };
            invalidate_source();
            let legacy =
                prepare_rating_view(db_path.clone(), 4, options(), &AtomicBool::new(false))
                    .unwrap();
            assert_eq!(legacy.rows.len(), 1);
            assert!(
                matches!(&legacy.rows[0].item, GridItem::ZipImage { entry_name, .. } if entry_name == "missing.jpg")
            );
            assert_eq!(legacy.prepared.unwrap().items.len(), 1);
            assert_eq!(
                legacy.visibility_notice,
                Some(crate::archive_visibility::ArchiveVisibilityNotice::LegacyConvertedCache)
            );
            assert_eq!(stored, db.list_by_stars(4).unwrap());
            std::fs::write(&source, &source_bytes).unwrap();
            crate::archive_visibility::regenerate_conversion_fixture(&source, &cached);
            let restored =
                prepare_rating_view(db_path.clone(), 4, options(), &AtomicBool::new(false))
                    .unwrap();
            assert_eq!(restored.rows.len(), 3);
            assert_eq!(restored.prepared.unwrap().items.len(), 3);
            assert_eq!(restored.visibility_notice, None);
            invalidate_source();
            let direct =
                prepare_rating_view(db_path, 4, options(), &AtomicBool::new(false)).unwrap();
            assert_eq!(direct.rows.len(), 3);
            assert!(direct.rows.iter().all(|row| !matches!(&row.item, GridItem::ZipImage { entry_name, .. } if entry_name == "chapter.zip/page.jpg")));
            assert_eq!(direct.prepared.unwrap().items.len(), 3);
            assert_eq!(direct.visibility_notice, None);
            assert_eq!(stored, db.list_by_stars(4).unwrap());
        }
    }

    #[test]
    fn rating_view_normalizes_unsupported_rating_and_duration_sorts() {
        let mut rows = vec![
            RatingViewRow {
                key: "b".into(),
                item: GridItem::Image(PathBuf::from(r"C:\rating\b.jpg")),
                image_meta: Some((20, 1)),
                rated_at_ms: Some(20),
            },
            RatingViewRow {
                key: "a".into(),
                item: GridItem::Image(PathBuf::from(r"C:\rating\a.jpg")),
                image_meta: Some((10, 1)),
                rated_at_ms: Some(10),
            },
        ];
        sort_rows(
            &mut rows,
            RatingViewSort::Normal(crate::settings::SortOrder::DateDesc)
                .normalized_for_rating_view(),
            0,
        );
        assert_eq!(
            rows.iter().map(|row| row.key.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
        sort_rows(
            &mut rows,
            RatingViewSort::Normal(crate::settings::SortOrder::RatingDesc)
                .normalized_for_rating_view(),
            0,
        );
        assert_eq!(
            rows.iter().map(|row| row.key.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        for order in [
            crate::settings::SortOrder::DurationAsc,
            crate::settings::SortOrder::DurationDesc,
            crate::settings::SortOrder::PageCountAsc,
            crate::settings::SortOrder::PageCountDesc,
        ] {
            assert_eq!(
                RatingViewSort::Normal(order).normalized_for_rating_view(),
                RatingViewSort::Normal(crate::settings::SortOrder::FileName)
            );
            rows.reverse();
            sort_rows(&mut rows, RatingViewSort::Normal(order), 0);
            assert_eq!(
                rows.iter().map(|row| row.key.as_str()).collect::<Vec<_>>(),
                ["a", "b"]
            );
        }
        sort_rows(
            &mut rows,
            RatingViewSort::RatedAtDesc.normalized_for_rating_view(),
            0,
        );
        assert_eq!(
            rows.iter().map(|row| row.key.as_str()).collect::<Vec<_>>(),
            ["b", "a"]
        );
    }

    #[test]
    fn rating_membership_keeps_survivors_and_appends_newcomers() {
        let make = |key: &str| RatingViewRow {
            key: key.into(),
            item: GridItem::Image(PathBuf::from(format!(r"C:\rating\{key}.jpg"))),
            image_meta: None,
            rated_at_ms: None,
        };
        let mut candidates = vec![make("a"), make("c"), make("d")];
        retain_rating_view_survivors_and_append_candidates(
            &mut candidates,
            &["b".into(), "c".into(), "a".into()],
        );
        assert_eq!(
            candidates
                .iter()
                .map(|row| row.key.as_str())
                .collect::<Vec<_>>(),
            ["c", "a", "d"]
        );
    }

    fn row(key: String, kind: Option<RatingItemKind>, source_path: Option<String>) -> RatingRow {
        RatingRow {
            key,
            stars: 4,
            rated_at_ms: Some(100),
            source_path,
            kind,
            entry_name: None,
            page_num: None,
            dir_prefix: None,
            archive_format: None,
            zipdir_is_archive: None,
            zipdir_representative: None,
        }
    }

    /// §1.142 用: フォルダ / アーカイブ / 画像を混ぜ、時刻 NULL を 1 件含む行集合。
    ///
    /// 既定の `GridDisplayOrder` は 1 行目がフォルダ + アーカイブなので、カテゴリ再配置を
    /// 通すと時刻の新しい画像より前へフォルダ / アーカイブが繰り上がる。
    fn mixed_rows() -> Vec<RatingViewRow> {
        fn view_row(name: &str, item: GridItem, rated_at_ms: Option<i64>) -> RatingViewRow {
            RatingViewRow {
                key: name.to_string(),
                item,
                image_meta: Some((0, 0)),
                rated_at_ms,
            }
        }
        vec![
            view_row(
                "img-new",
                GridItem::Image(PathBuf::from(r"C:\x\img-new.jpg")),
                Some(500),
            ),
            view_row(
                "dir-old",
                GridItem::Folder(PathBuf::from(r"C:\x\dir-old")),
                Some(100),
            ),
            view_row(
                "zip-mid",
                GridItem::ZipFile(PathBuf::from(r"C:\x\zip-mid.zip")),
                Some(300),
            ),
            view_row(
                "img-old",
                GridItem::Image(PathBuf::from(r"C:\x\img-old.jpg")),
                Some(200),
            ),
            view_row(
                "zip-null",
                GridItem::ZipFile(PathBuf::from(r"C:\x\zip-null.zip")),
                None,
            ),
        ]
    }

    fn keys(rows: &[RatingViewRow]) -> Vec<String> {
        rows.iter().map(|row| row.key.clone()).collect()
    }

    fn item_keys(items: &[GridItem], rows: &[RatingViewRow]) -> Vec<String> {
        items
            .iter()
            .map(|item| {
                rows.iter()
                    .find(|row| row.item.perf_key() == item.perf_key())
                    .expect("materialized item must come from a source row")
                    .key
                    .clone()
            })
            .collect()
    }

    /// §1.142: ★時刻順の間はカテゴリ再配置を通さず、`sort_rows` の結果がそのまま出る。
    #[test]
    fn rated_at_sort_is_not_regrouped_by_category() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let display_order = crate::settings::GridDisplayOrder::default();
        let mut expected = mixed_rows();
        sort_rows(&mut expected, RatingViewSort::RatedAtDesc, 0);
        assert_eq!(
            keys(&expected),
            vec!["img-new", "zip-mid", "img-old", "dir-old", "zip-null"],
            "前提: 時刻降順・NULL 末尾"
        );

        let mut rows = mixed_rows();
        let (items, metas) =
            sort_and_materialize_rows(&mut rows, RatingViewSort::RatedAtDesc, &display_order, 0);

        assert_eq!(keys(&rows), keys(&expected));
        assert_eq!(item_keys(&items, &rows), keys(&expected));
        assert_eq!(metas.len(), items.len());
    }

    /// 昇順でも同じ。NULL は昇順でも末尾に残る。
    #[test]
    fn rated_at_ascending_sort_is_not_regrouped_by_category() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let display_order = crate::settings::GridDisplayOrder::default();
        let mut expected = mixed_rows();
        sort_rows(&mut expected, RatingViewSort::RatedAtAsc, 0);
        assert_eq!(
            keys(&expected),
            vec!["dir-old", "img-old", "zip-mid", "img-new", "zip-null"]
        );

        let mut rows = mixed_rows();
        let (items, _) =
            sort_and_materialize_rows(&mut rows, RatingViewSort::RatedAtAsc, &display_order, 0);
        assert_eq!(item_keys(&items, &rows), keys(&expected));
    }

    /// `Normal` は従来どおりカテゴリ順 (1 行目 = フォルダ + アーカイブ)。
    #[test]
    fn normal_sort_still_groups_by_category() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let display_order = crate::settings::GridDisplayOrder::default();
        let mut rows = mixed_rows();
        let (items, _) = sort_and_materialize_rows(
            &mut rows,
            RatingViewSort::Normal(crate::settings::SortOrder::FileName),
            &display_order,
            0,
        );

        assert_eq!(
            item_keys(&items, &rows),
            vec!["dir-old", "zip-mid", "zip-null", "img-new", "img-old"]
        );
        // 行も再配置後の順序へ揃っている (idx が items と 1 対 1 で対応する)。
        assert_eq!(keys(&rows), item_keys(&items, &rows));
    }

    #[test]
    fn normal_size_sort_distinguishes_real_zero_and_virtual_unknown() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut rows = vec![
            RatingViewRow {
                key: "virtual".into(),
                item: GridItem::PdfPage {
                    pdf_path: PathBuf::from(r"C:\x\book.pdf"),
                    page_num: 1,
                    content_type: None,
                },
                image_meta: Some((1, 1)),
                rated_at_ms: Some(1),
            },
            RatingViewRow {
                key: "ten".into(),
                item: GridItem::Image(PathBuf::from(r"C:\x\ten.jpg")),
                image_meta: Some((1, 10)),
                rated_at_ms: Some(1),
            },
            RatingViewRow {
                key: "zero".into(),
                item: GridItem::Image(PathBuf::from(r"C:\x\zero.jpg")),
                image_meta: Some((1, 0)),
                rated_at_ms: Some(1),
            },
        ];
        sort_rows(
            &mut rows,
            RatingViewSort::Normal(crate::settings::SortOrder::SizeAsc),
            0,
        );
        assert_eq!(keys(&rows), ["zero", "ten", "virtual"]);
    }

    #[test]
    fn normal_sort_applies_name_and_numeric_desc() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let base = vec![
            RatingViewRow {
                key: "two".into(),
                item: GridItem::Image(PathBuf::from(r"C:\x\page2.jpg")),
                image_meta: Some((1, 1)),
                rated_at_ms: Some(1),
            },
            RatingViewRow {
                key: "ten".into(),
                item: GridItem::Image(PathBuf::from(r"C:\x\page10.jpg")),
                image_meta: Some((1, 1)),
                rated_at_ms: Some(1),
            },
        ];
        for order in [
            crate::settings::SortOrder::FileNameDesc,
            crate::settings::SortOrder::NumericDesc,
        ] {
            let mut rows = base.clone();
            sort_rows(&mut rows, RatingViewSort::Normal(order), 0);
            assert_eq!(keys(&rows), ["ten", "two"], "{order:?}");
        }
    }

    fn write_zip_entries(zip_path: &Path, entries: &[&str]) {
        let file = std::fs::File::create(zip_path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for entry in entries {
            zip.start_file(entry, options).unwrap();
            zip.write_all(b"image bytes").unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn restores_explicit_pdf_page_without_index_conversion() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let pdf = temp.path().join("Book.pdf");
        std::fs::write(&pdf, b"pdf").unwrap();
        let mut r = row(
            "ignored".to_string(),
            Some(RatingItemKind::PdfPage),
            Some(pdf.to_string_lossy().to_string()),
        );
        r.page_num = Some(0);

        let restored = rating_row_to_view_row(&r).unwrap();
        match restored.item {
            GridItem::PdfPage { page_num, .. } => assert_eq!(page_num, 0),
            _ => panic!("expected PdfPage"),
        }
        let epub = temp.path().join("Book.EPUB");
        std::fs::write(&epub, b"epub").unwrap();
        let mut rated_page = row(
            "ignored".to_string(),
            Some(RatingItemKind::PdfPage),
            Some(epub.to_string_lossy().to_string()),
        );
        rated_page.page_num = Some(0);
        assert!(
            matches!(rating_row_to_view_row(&rated_page).unwrap().item, GridItem::PdfPage { pdf_path, page_num: 0, .. } if pdf_path == epub)
        );
        let rated_book = row(epub.to_string_lossy().to_string(), None, None);
        assert!(
            matches!(rating_row_to_view_row(&rated_book).unwrap().item, GridItem::PdfFile(path) if path == epub)
        );
    }

    #[cfg(windows)]
    #[test]
    fn rated_folder_uses_physical_name_and_path_instead_of_normalized_store_key() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("MiXeDParent").join("AlbumF");
        std::fs::create_dir_all(&folder).unwrap();
        let db_path = temp.path().join("rating.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        let key = crate::path_key::normalize_keep_drive(&folder);
        let meta = crate::rating_db::RatingMeta::new(RatingItemKind::Folder)
            .with_source_path(Path::new(&key));
        db.set_user_rating(&key, 1, Some(&meta)).unwrap();

        let result = build_rating_view_rows(db_path, 1, &AtomicBool::new(false)).unwrap();
        assert_eq!(result.skipped, 0);
        assert_eq!(result.rows.len(), 1);
        assert_eq!(result.rows[0].key, key, "rating.db key stays normalized");
        assert_eq!(result.rows[0].item.name(), "AlbumF");
        assert!(
            matches!(&result.rows[0].item, GridItem::Folder(path) if path.to_string_lossy() == folder.to_string_lossy())
        );

        let legacy = row(key, None, None);
        let restored = rating_row_to_view_row(&legacy).unwrap();
        assert_eq!(restored.item.name(), "AlbumF");
        assert!(
            matches!(&restored.item, GridItem::Folder(path) if path.to_string_lossy() == folder.to_string_lossy())
        );
    }

    #[test]
    fn restores_legacy_zip_image_key() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let zip = temp.path().join("Book.zip");
        write_zip_entries(&zip, &["Dir/Page.JPG"]);
        let key = format!("{}::dir/page.jpg", zip.to_string_lossy());
        let r = row(key, None, None);

        let restored = rating_row_to_view_row(&r).unwrap();
        match restored.item {
            GridItem::ZipImage { entry_name, .. } => assert_eq!(entry_name, "Dir/Page.JPG"),
            _ => panic!("expected ZipImage"),
        }
    }

    #[test]
    fn skips_ambiguous_legacy_zip_image_key() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let zip = temp.path().join("Book.zip");
        write_zip_entries(&zip, &["Dir/Page.JPG", "dir/page.jpg"]);
        let key = format!("{}::dir/page.jpg", zip.to_string_lossy());
        let r = row(key, None, None);

        assert!(rating_row_to_view_row(&r).is_none());
    }

    #[test]
    fn rated_at_sort_keeps_null_last() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a.jpg");
        let b = temp.path().join("b.jpg");
        let c = temp.path().join("c.jpg");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        std::fs::write(&c, b"c").unwrap();
        let mut rows = vec![
            RatingViewRow {
                key: "a".to_string(),
                item: GridItem::Image(a),
                image_meta: Some((0, 1)),
                rated_at_ms: None,
            },
            RatingViewRow {
                key: "b".to_string(),
                item: GridItem::Image(b),
                image_meta: Some((0, 1)),
                rated_at_ms: Some(20),
            },
            RatingViewRow {
                key: "c".to_string(),
                item: GridItem::Image(c),
                image_meta: Some((0, 1)),
                rated_at_ms: Some(10),
            },
        ];

        sort_rows(&mut rows, RatingViewSort::RatedAtDesc, 0);
        assert_eq!(rows[0].rated_at_ms, Some(20));
        assert_eq!(rows[1].rated_at_ms, Some(10));
        assert_eq!(rows[2].rated_at_ms, None);

        sort_rows(&mut rows, RatingViewSort::RatedAtAsc, 0);
        assert_eq!(rows[0].rated_at_ms, Some(10));
        assert_eq!(rows[1].rated_at_ms, Some(20));
        assert_eq!(rows[2].rated_at_ms, None);
    }
    #[test]
    fn rating_visibility_projects_rows_metadata_and_preserves_database_membership() {
        let temp = tempfile::tempdir().unwrap();
        let hidden = temp.path().join("hidden.png");
        let visible = temp.path().join("visible.jpg");
        std::fs::write(&hidden, b"png").unwrap();
        std::fs::write(&visible, b"jpeg").unwrap();
        let db_path = temp.path().join("rating.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        db.set(&hidden.to_string_lossy(), 4).unwrap();
        db.set(&visible.to_string_lossy(), 4).unwrap();
        drop(db);
        let mut result =
            build_rating_view_rows(db_path.clone(), 4, &AtomicBool::new(false)).unwrap();
        assert_eq!(result.rows.len(), 2);
        let mut visibility = crate::file_type_visibility::FileTypeVisibility::default();
        visibility.excluded_extensions.insert("png".into());
        let (items, metadata) = sort_and_materialize_rows_with_visibility(
            &mut result.rows,
            RatingViewSort::RatedAtDesc,
            &Default::default(),
            &visibility,
            0,
        );
        assert_eq!(result.rows.len(), 1);
        assert_eq!(items, vec![result.rows[0].item.clone()]);
        assert_eq!(metadata, vec![result.rows[0].image_meta]);
        assert_eq!(metadata[0].unwrap().1, 4);
        assert_eq!(
            crate::rating_db::RatingDb::open_readonly(&db_path)
                .unwrap()
                .list_by_stars(4)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn rating_worker_keeps_selected_sidecar_when_only_its_image_kind_is_hidden() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let audio = temp.path().join("song.mp3");
        let png = audio.with_extension("png");
        for path in [&audio, &audio.with_extension("jpg"), &png] {
            std::fs::write(path, b"fixture").unwrap();
        }
        let db_path = temp.path().join("rating.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        let key = crate::path_key::normalize_keep_drive(&audio);
        let meta =
            crate::rating_db::RatingMeta::new(RatingItemKind::Audio).with_source_path(&audio);
        db.set_user_rating(&key, 3, Some(&meta)).unwrap();
        drop(db);
        let mut adopted: Option<PathBuf> = None;
        for hide_adopted in [false, true] {
            let mut settings = crate::settings::Settings::default();
            settings.sort_order = crate::settings::SortOrder::FileName;
            settings.skip_image_if_video_exists = true;
            settings.video_thumb_use_sidecar_image = true;
            if hide_adopted {
                settings.file_type_visibility.excluded_extensions.insert(
                    adopted
                        .as_ref()
                        .unwrap()
                        .extension()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned(),
                );
            }
            let result = prepare_rating_view(
                db_path.clone(),
                3,
                RatingViewPrepareOptions {
                    listing_shuffle_seed: 0,
                    rating_preview: Default::default(),
                    sort: RatingViewSort::default(),
                    visibility: settings.file_type_visibility.clone(),
                    include_epub: true,
                    intent: RatingViewBuildIntent::Reorder,
                    display_order: settings.grid_display_order.clone(),
                    pin_db: None,
                    folder_thumb_sort: settings.folder_thumb_sort,
                    folder_thumb_depth: settings.folder_thumb_depth,
                    folder_thumb_layout: settings.folder_thumb_layout,
                    edits: Default::default(),
                    tags_db_path: None,
                    sidecar_settings: settings.thumbnail_source_discovery_snapshot(),
                    cover_auto_crop_scope:
                        crate::cover_auto_crop::CoverAutoCropScope::from_settings(&settings),
                },
                &AtomicBool::new(false),
            )
            .unwrap();
            let prepared = result.prepared.unwrap();
            assert_eq!(prepared.items, vec![GridItem::Audio(audio.clone())]);
            let selected = prepared.video_thumb_overrides.get(&key).unwrap();
            if let Some(adopted) = &adopted {
                assert_eq!(selected, adopted);
            } else {
                assert!([audio.with_extension("jpg"), png.clone()].contains(selected));
                adopted = Some(selected.clone());
            }
        }
    }

    #[test]
    fn audio_sidecar_is_prepared_by_rating_worker_with_released_setting_off_preserved() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let audio = temp.path().join("song.flac");
        let cover = temp.path().join("song.png");
        std::fs::write(&audio, b"flac").unwrap();
        std::fs::write(&cover, b"image").unwrap();
        let db_path = temp.path().join("rating.db");
        let db = crate::rating_db::RatingDb::open_at(&db_path).unwrap();
        let key = crate::path_key::normalize_keep_drive(&audio);
        let meta =
            crate::rating_db::RatingMeta::new(RatingItemKind::Audio).with_source_path(&audio);
        db.set_user_rating(&key, 3, Some(&meta)).unwrap();
        drop(db);
        for (enabled, hide_audio) in [(true, false), (false, false), (true, true)] {
            let mut settings = crate::settings::Settings::default();
            settings.video_thumb_use_sidecar_image = enabled;
            // Sidecar images are metadata resources even when ordinary images are excluded.
            settings
                .file_type_visibility
                .excluded_categories
                .insert(crate::file_type_visibility::FileTypeCategory::Image);
            if hide_audio {
                settings
                    .file_type_visibility
                    .excluded_categories
                    .insert(crate::file_type_visibility::FileTypeCategory::Audio);
            }
            let result = prepare_rating_view(
                db_path.clone(),
                3,
                RatingViewPrepareOptions {
                    listing_shuffle_seed: 0,
                    rating_preview: Default::default(),
                    sort: RatingViewSort::default(),
                    visibility: settings.file_type_visibility.clone(),
                    include_epub: true,
                    intent: RatingViewBuildIntent::Reorder,
                    display_order: settings.grid_display_order.clone(),
                    pin_db: None,
                    folder_thumb_sort: settings.folder_thumb_sort,
                    folder_thumb_depth: settings.folder_thumb_depth,
                    folder_thumb_layout: settings.folder_thumb_layout,
                    edits: Default::default(),
                    tags_db_path: None,
                    sidecar_settings: settings.thumbnail_source_discovery_snapshot(),
                    cover_auto_crop_scope:
                        crate::cover_auto_crop::CoverAutoCropScope::from_settings(&settings),
                },
                &AtomicBool::new(false),
            )
            .unwrap();
            let prepared = result.prepared.unwrap();
            if hide_audio {
                assert!(prepared.items.is_empty());
                assert!(prepared.image_metas.is_empty());
                assert!(result.rows.is_empty());
            } else {
                assert!(matches!(&prepared.items[..], [GridItem::Audio(path)] if path == &audio));
            }
            assert_eq!(
                prepared.video_thumb_overrides.get(&key),
                (enabled && !hide_audio).then_some(&cover)
            );
        }
    }
}

#[cfg(test)]
#[test]
fn editor_archive_rating_view_support() {
    for supported in [false, true] {
        crate::susie_loader::with_editor_test_support(supported, || {
            assert_eq!(entry_is_image("x.psd"), supported)
        });
    }
}
