//! Shared page-row projection with the existing visibility policy and duplicate removal.
//! Enumeration, cancellation, leases and adoption remain with the existing source owners.
//! Child-container positions are surface policy; only the direct page block is a book order.
use super::file_type_resume::LegacyResumeSource;
use crate::{
    grid_item::GridItem,
    settings::{GridDisplayOrder, SortOrder},
    zip_loader::entry_basename,
    zip_tree::{ZipTree, representative_image, segment_is_archive},
};
use std::path::Path;

pub(crate) type PageRows = (Vec<GridItem>, Vec<Option<(i64, i64)>>);

/// The worker publishes rows, resume identities and explicit topology together.
#[derive(Clone, Debug)]
pub(crate) struct MaterializedBookRows {
    pub(crate) items: Vec<GridItem>,
    pub(crate) metas: Vec<Option<(i64, i64)>>,
    pub(crate) composition: crate::book_composition::CompositionProjectionOutcome,
    pub(crate) page_identities: std::sync::Arc<super::file_type_resume::PreparedPageIdentityIndex>,
}

/// Semantic classification delegates key normalization to E's shared constructor.
/// Image/compiled folders remain outside composition adoption until G4F.
pub(crate) fn composition_scope_domain(
    book: &BookScope,
) -> Result<
    Option<(
        crate::book_scope::BookScopeKey,
        crate::book_composition::PageDomain,
    )>,
    String,
> {
    use crate::{book_composition::PageDomain, book_scope::BookScopeKey};
    Ok(match book {
        BookScope::Archive {
            logical_root,
            prefix,
        } => {
            let scope = BookScopeKey::archive(logical_root, prefix)?;
            let domain = PageDomain::ArchiveLevel {
                prefix: scope.level_prefix.clone(),
            };
            Some((scope, domain))
        }
        BookScope::Document(root) => Some((BookScopeKey::document(root)?, PageDomain::Document)),
        BookScope::ImageFolder(_) | BookScope::CompiledFolder(_) => None,
    })
}

/// Collapse the original structure before consulting display policy. This result is the
/// book's semantic scope and the prefix to materialize, even when its page block is empty.
pub(crate) fn raw_archive_book_prefix(tree: &ZipTree, requested: &[String]) -> Vec<String> {
    tree.raw_source().collapse_redundant(requested)
}

fn finish_book_rows(
    logical: &Path,
    rows: PageRows,
    policy: crate::file_type_visibility::FileTypeVisibility,
    resume_source: LegacyResumeSource,
    prepared: crate::book_composition::PreparedCompositionProjection,
) -> crate::book_composition::CompositionResult<MaterializedBookRows> {
    let (items, metas) = rows;
    if items.len() != metas.len() {
        return Err(crate::book_composition::CompositionError::Invalid(
            "book rows and metadata differ",
        ));
    }
    // Passthrough retains the original allocations and every legacy row exactly.
    let (items, metas) = if prepared.output_to_input.iter().copied().eq(0..items.len()) {
        (items, metas)
    } else {
        let mut rows = items.into_iter().zip(metas).map(Some).collect::<Vec<_>>();
        let mut items = Vec::with_capacity(prepared.output_to_input.len());
        let mut metas = Vec::with_capacity(prepared.output_to_input.len());
        for input in prepared.output_to_input {
            let (item, meta) = rows.get_mut(input).and_then(Option::take).ok_or(
                crate::book_composition::CompositionError::Invalid("invalid book row permutation"),
            )?;
            items.push(item);
            metas.push(meta);
        }
        (items, metas)
    };
    let page_identities = std::sync::Arc::new(
        super::file_type_resume::PreparedPageIdentityIndex::prepare_for_source(
            &items,
            Some(logical),
            policy,
            resume_source,
        ),
    );
    Ok(MaterializedBookRows {
        items,
        metas,
        composition: prepared.outcome,
        page_identities,
    })
}

/// Pure worker adapter. `prefix` is the canonical raw effective level, not a newly
/// collapsed policy-tree prefix. Legacy child blocks and their metadata remain intact.
#[allow(clippy::too_many_arguments)]
pub(crate) fn project_archive_composition(
    tree: &ZipTree,
    logical: &Path,
    prefix: &[String],
    rows: PageRows,
    sort: SortOrder,
    placement: Option<&GridDisplayOrder>,
    policy: crate::file_type_visibility::FileTypeVisibility,
    token: crate::book_composition::CompositionToken,
    record: Option<&crate::book_composition::BookComposition>,
) -> crate::book_composition::CompositionResult<MaterializedBookRows> {
    use crate::book_composition::*;
    let mut source_node = &tree.raw_source().root;
    for segment in prefix {
        let normalized = crate::book_bookmarks::normalize_page_path(segment);
        if source_node
            .dirs
            .keys()
            .filter(|name| crate::book_bookmarks::normalize_page_path(name) == normalized)
            .count()
            > 1
        {
            let row_count = rows.0.len();
            return finish_book_rows(
                logical,
                rows,
                policy,
                LegacyResumeSource::General,
                PreparedCompositionProjection {
                    output_to_input: (0..row_count).collect(),
                    outcome: CompositionProjectionOutcome::Unsupported {
                        reason: "ambiguous normalized archive level".into(),
                    },
                },
            );
        }
        let Some(next) = source_node.dirs.get(segment) else {
            break;
        };
        source_node = next;
    }
    let scope = match crate::book_scope::BookScopeKey::archive(logical, prefix) {
        Ok(scope) => scope,
        Err(reason) => {
            let prepared = PreparedCompositionProjection {
                output_to_input: (0..rows.0.len()).collect(),
                outcome: CompositionProjectionOutcome::Unsupported { reason },
            };
            return finish_book_rows(logical, rows, policy, LegacyResumeSource::General, prepared);
        }
    };
    let domain = PageDomain::ArchiveLevel {
        prefix: scope.level_prefix.clone(),
    };
    let raw = tree.raw_source();
    let (raw_items, _) = materialize_archive_level(raw, prefix, sort, placement);
    // Exact spelling map is important: normalized aliases are refused by the pure owner,
    // while the unchanged legacy projection must retain every aliased source row.
    let present = rows
        .0
        .iter()
        .enumerate()
        .filter_map(|(item_index, item)| match item {
            GridItem::ZipImage { entry_name, .. } => Some((entry_name.as_str(), item_index)),
            _ => None,
        })
        .collect::<std::collections::HashMap<_, _>>();
    let mut raw_pages = Vec::new();
    let mut manifest = Vec::new();
    let allowed_entries = raw
        .node_at(prefix)
        .into_iter()
        .flat_map(|node| node.images.iter())
        .map(|entry| {
            (
                entry.entry_name.as_str(),
                policy.allows_physical_file(Path::new(&entry.entry_name))
                    && entry
                        .container_ancestry
                        .iter()
                        .all(|origin| origin.allows(&policy)),
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    for (raw_index, item) in raw_items.iter().enumerate() {
        let GridItem::ZipImage { entry_name, .. } = item else {
            continue;
        };
        let page = CompositionPageRef::ArchiveEntry {
            entry_name: entry_name.clone(),
        };
        raw_pages.push(CanonicalRawPage {
            page: page.clone(),
            raw_index,
        });
        let allowed = allowed_entries
            .get(entry_name.as_str())
            .copied()
            .unwrap_or(false);
        let availability = if let Some(item_index) = present.get(entry_name.as_str()) {
            ManifestAvailability::Present {
                item_index: *item_index,
            }
        } else if !allowed {
            ManifestAvailability::ExcludedByPolicy
        } else {
            ManifestAvailability::FilteredOut
        };
        manifest.push(ManifestPage { page, availability });
    }
    let prepared = project_composition(
        scope,
        &domain,
        token,
        record,
        &raw_pages,
        &manifest,
        rows.0.len(),
    )?;
    finish_book_rows(logical, rows, policy, LegacyResumeSource::General, prepared)
}

pub(crate) fn project_document_composition(
    logical: &Path,
    raw_page_count: u32,
    rows: PageRows,
    policy: crate::file_type_visibility::FileTypeVisibility,
    token: crate::book_composition::CompositionToken,
    record: Option<&crate::book_composition::BookComposition>,
) -> crate::book_composition::CompositionResult<MaterializedBookRows> {
    use crate::book_composition::*;
    if raw_page_count as usize > MAX_PAGES {
        let row_count = rows.0.len();
        return finish_book_rows(
            logical,
            rows,
            policy,
            LegacyResumeSource::Document(std::sync::Arc::from(logical)),
            PreparedCompositionProjection {
                output_to_input: (0..row_count).collect(),
                outcome: CompositionProjectionOutcome::Unsupported {
                    reason: "composition exceeds manifest pages limit".into(),
                },
            },
        );
    }
    let scope =
        crate::book_scope::BookScopeKey::document(logical).map_err(CompositionError::Json)?;
    let present = rows
        .0
        .iter()
        .enumerate()
        .filter_map(|(item_index, item)| match item {
            GridItem::PdfPage { page_num, .. } => Some((*page_num, item_index)),
            _ => None,
        })
        .collect::<std::collections::HashMap<_, _>>();
    let allowed = policy.allows_physical_file(logical);
    let raw_pages = (0..raw_page_count)
        .map(|page_num| CanonicalRawPage {
            page: CompositionPageRef::PdfPage { page_num },
            raw_index: page_num as usize,
        })
        .collect::<Vec<_>>();
    let manifest = raw_pages
        .iter()
        .map(|raw| {
            let CompositionPageRef::PdfPage { page_num } = raw.page else {
                unreachable!()
            };
            ManifestPage {
                page: raw.page.clone(),
                availability: match present.get(&page_num) {
                    Some(item_index) => ManifestAvailability::Present {
                        item_index: *item_index,
                    },
                    None if !allowed => ManifestAvailability::ExcludedByPolicy,
                    None => ManifestAvailability::FilteredOut,
                },
            }
        })
        .collect::<Vec<_>>();
    let prepared = project_composition(
        scope,
        &PageDomain::Document,
        token,
        record,
        &raw_pages,
        &manifest,
        rows.0.len(),
    )?;
    finish_book_rows(
        logical,
        rows,
        policy,
        LegacyResumeSource::Document(std::sync::Arc::from(logical)),
        prepared,
    )
}

/// `None` preserves the legacy child-first order used by `ZipTree::materialize_level`,
/// including rating-history ZIP directory restores. Main and Remote normal lists
/// pass their configured category placement.
pub(crate) fn materialize_archive_level(
    tree: &ZipTree,
    prefix: &[String],
    sort: SortOrder,
    placement: Option<&GridDisplayOrder>,
) -> PageRows {
    let mut items: Vec<GridItem> = Vec::new();
    let mut metas: Vec<Option<(i64, i64)>> = Vec::new();
    let Some(node) = tree.node_at(prefix) else {
        return (items, metas);
    };

    // 現在階層までの prefix 文字列 ("chapters/" や ""、末尾 '/' 付き)。
    let prefix_str = if prefix.is_empty() {
        String::new()
    } else {
        format!("{}/", prefix.join("/"))
    };

    // 1) 子コンテナ (ZipDir)。セグメント名で sort。
    let mut dirs: Vec<_> = node
        .dirs
        .iter()
        .map(|(seg, child)| (seg, child, sort.name_key(seg)))
        .collect();
    dirs.sort_by(|(_, _, ak), (_, _, bk)| sort.compare_name_keys(ak, 0, bk, 0));
    for (seg, child, _) in dirs {
        // 代表画像。build() は画像エントリの経路上にしかノードを作らないので、
        // 任意の子ノードは部分木に必ず 1 枚以上画像を持つ → rep は実質的に常に Some。
        let rep = representative_image(child, sort);
        items.push(GridItem::ZipDir {
            zip_path: tree.zip_path.clone(),
            dir_prefix: format!("{prefix_str}{seg}/"),
            is_archive: segment_is_archive(seg),
            representative: rep.map(|e| e.entry_name.clone()),
        });
        // 代表画像の mtime/size を meta に載せる。これがないと enqueue 経路
        // (image_metas[i]==None を skip) が ZipDir のサムネ要求を出さず、セルが
        // 永久 Pending → 毎フレーム repaint になる (Phase 2 Codex P2)。size 列に
        // 代表画像サイズが出るのは許容 (date 列は details_created_time_path で None)。
        metas.push(rep.map(|e| (e.mtime, e.uncompressed_size as i64)));
    }

    // 2) 直下画像 (ZipImage)。basename + mtime で sort。
    let mut imgs: Vec<_> = node
        .images
        .iter()
        .map(|entry| {
            let key = sort.name_key(entry_basename(&entry.entry_name));
            (entry, key)
        })
        .collect();
    imgs.sort_by(|(a, ak), (b, bk)| sort.compare_name_keys(ak, a.mtime, bk, b.mtime));
    for (e, _) in imgs {
        items.push(GridItem::ZipImage {
            zip_path: tree.zip_path.clone(),
            entry_name: e.entry_name.clone(),
        });
        metas.push(Some((e.mtime, e.uncompressed_size as i64)));
    }

    if let Some(placement) = placement {
        crate::grid_item::arrange_grid_items(&mut items, &mut metas, placement, Some(sort));
    }
    (items, metas)
}

pub(crate) fn materialize_cached_document_rows(
    pdf_path: &Path,
    page_count: u32,
    mtime: i64,
    file_size: u64,
) -> (
    Vec<GridItem>,
    Vec<Option<(i64, i64)>>,
    std::collections::HashSet<String>,
) {
    let mut items: Vec<GridItem> = Vec::with_capacity(page_count as usize);
    let mut image_metas: Vec<Option<(i64, i64)>> = Vec::with_capacity(page_count as usize);
    let mut existing_keys: std::collections::HashSet<String> =
        std::collections::HashSet::with_capacity(page_count as usize);
    for i in 0..page_count {
        items.push(document_page_item(pdf_path, i));
        image_metas.push(Some((mtime, file_size as i64)));
        existing_keys.insert(crate::grid_item::pdf_page_cache_key(i));
    }
    (items, image_metas, existing_keys)
}

pub(crate) fn materialize_document_rows(
    pdf_path: &Path,
    pages: &[crate::pdf_loader::PdfPageEntry],
) -> (
    Vec<GridItem>,
    Vec<Option<(i64, i64)>>,
    std::collections::HashSet<String>,
) {
    let mut items = Vec::with_capacity(pages.len());
    let mut image_metas = Vec::with_capacity(pages.len());
    let mut existing_keys = std::collections::HashSet::with_capacity(pages.len());
    for page in pages {
        existing_keys.insert(crate::grid_item::pdf_page_cache_key(page.page_num));
        items.push(document_page_item(pdf_path, page.page_num));
        image_metas.push(Some((page.mtime, page.file_size as i64)));
    }
    (items, image_metas, existing_keys)
}

use super::folder_scan::{
    FolderFilenamePolicy, FolderRatingOrder, FolderRowRecord, MaterializedFolderListing,
    ScanMediaKind, ScannedDir, filter_convertible_archive_duplicates_with_sort_metadata,
    filter_epub_pdf_duplicates_with_sort_metadata, filter_image_ext_duplicates,
    filter_video_image_duplicates, filter_virtual_folder_duplicates_with_sort_metadata,
    project_scanned_directory,
};

/// A compiled book has one numbered page sequence, independent of category rows.
pub(crate) fn physical_grid_display_order(
    settings: &crate::settings::Settings,
    path: &Path,
) -> GridDisplayOrder {
    grid_display_order_for_compiled(
        settings,
        crate::books::is_direct_book_folder(&settings.books_root_path(), path),
    )
}

fn grid_display_order_for_compiled(
    settings: &crate::settings::Settings,
    compiled: bool,
) -> GridDisplayOrder {
    if compiled {
        use crate::settings::GridItemDisplayKind::{Archive, Folder, Image, VideoAudio};
        GridDisplayOrder::from_rows([
            vec![Folder, Archive, Image, VideoAudio],
            vec![],
            vec![],
            vec![],
        ])
    } else {
        settings.grid_display_order.clone()
    }
}

pub(crate) fn materialize_local_folder_listing(
    path: &std::path::Path,
    scan: ScannedDir,
    settings: &crate::settings::Settings,
    folder_order: crate::folder_order::FolderOrderListingInput,
) -> MaterializedFolderListing {
    materialize_local_folder_listing_with_order(
        path,
        scan,
        settings,
        folder_order,
        crate::rating_sort::ListingOrderRequest::from_settings(settings),
        |keys| {
            crate::rating_db::RatingDb::open_readonly(crate::rating_db::RatingDb::db_path())
                .map_err(|error| error.to_string())?
                .get_many_complete(keys, 0)
                .map_err(|error| error.to_string())
        },
    )
}

pub(crate) fn materialize_local_folder_listing_with_order(
    path: &std::path::Path,
    scan: ScannedDir,
    settings: &crate::settings::Settings,
    folder_order: crate::folder_order::FolderOrderListingInput,
    request: crate::rating_sort::ListingOrderRequest,
    read_rating: impl FnOnce(&[String]) -> Result<crate::rating_db::CompleteRatingFacts, String>,
) -> MaterializedFolderListing {
    materialize_local_folder_listing_with_order_and_duration(
        path,
        scan,
        settings,
        folder_order,
        request,
        read_rating,
        |_, _| None,
    )
}

/// Materialization only reads the provided memory/catalog snapshots; no duration I/O.
/// The memory reader must match the supplied source stamp before returning a value.
pub(crate) fn materialize_local_folder_listing_with_order_and_duration(
    path: &std::path::Path,
    scan: ScannedDir,
    settings: &crate::settings::Settings,
    folder_order: crate::folder_order::FolderOrderListingInput,
    request: crate::rating_sort::ListingOrderRequest,
    read_rating: impl FnOnce(&[String]) -> Result<crate::rating_db::CompleteRatingFacts, String>,
    read_duration: impl FnMut(
        &std::path::Path,
        crate::settings::ListingSortMetadata,
    ) -> Option<crate::settings::ListingDuration>,
) -> MaterializedFolderListing {
    let fingerprint = scan
        .page_count_facts
        .as_ref()
        .map_or(0, |facts| facts.fingerprint());
    materialize_local_folder_listing_with_order_and_metadata(
        path,
        scan,
        settings,
        folder_order,
        request,
        read_rating,
        read_duration,
        fingerprint,
        |_, _| None,
    )
}

/// Materialization reads memory and worker facts only. Page-count memory must
/// validate the display stamp and current recognition fingerprint.
pub(crate) fn materialize_local_folder_listing_with_order_and_metadata(
    path: &std::path::Path,
    scan: ScannedDir,
    settings: &crate::settings::Settings,
    folder_order: crate::folder_order::FolderOrderListingInput,
    request: crate::rating_sort::ListingOrderRequest,
    read_rating: impl FnOnce(&[String]) -> Result<crate::rating_db::CompleteRatingFacts, String>,
    mut read_duration: impl FnMut(
        &std::path::Path,
        crate::settings::ListingSortMetadata,
    ) -> Option<crate::settings::ListingDuration>,
    page_count_fingerprint: i64,
    mut read_page_count: impl FnMut(&GridItem, (i64, i64)) -> Option<crate::settings::ListingPageCount>,
) -> MaterializedFolderListing {
    let mut scan = scan;
    let inventory = std::mem::take(&mut scan.folder_order_inventory);
    let precise_stamps = std::mem::take(&mut scan.precise_stamps);
    project_scanned_directory(&mut scan, &settings.file_type_visibility);
    let duration_facts = scan.duration_facts;
    let page_count_facts = scan
        .page_count_facts
        .filter(|facts| facts.fingerprint() == page_count_fingerprint);
    let mut auxiliary_media = scan.auxiliary_media;
    let mut omitted = scan.omitted;
    let mut folders = Vec::with_capacity(scan.folders.len());
    let mut metas = Vec::with_capacity(scan.folders.len());
    let mut sort_metas = Vec::with_capacity(scan.folders.len() + scan.all_media.len());
    let filename_policy = FolderFilenamePolicy::for_path(path, settings);
    let compiled = filename_policy.is_compiled();
    let display_order = grid_display_order_for_compiled(settings, compiled);
    let page_count_sort = !compiled
        && matches!(request, crate::rating_sort::ListingOrderRequest::Standard(sort)
            if sort.lazy_metric() == Some(crate::settings::LazyMetric::PageCount));
    for mut entry in scan.folders {
        entry.sort_meta.page_count = crate::settings::ListingPageCount::Missing;
        if page_count_sort
            && super::folder_scan::listing_page_count_path(&entry.item).is_some()
            && let Some(stamp) = entry.display_meta
        {
            entry.sort_meta.page_count = read_page_count(&entry.item, stamp)
                .filter(|value| *value != crate::settings::ListingPageCount::Missing)
                .or_else(|| {
                    page_count_facts
                        .as_ref()?
                        .page_count_for(&entry.item, stamp)
                })
                .unwrap_or(crate::settings::ListingPageCount::Missing);
        }
        folders.push(entry.item);
        metas.push(entry.display_meta);
        sort_metas.push(entry.sort_meta);
    }
    let mut all_media = scan.all_media;
    if compiled {
        folders.clear();
        metas.clear();
        sort_metas.clear();
        all_media.retain(|entry| matches!(entry.kind, ScanMediaKind::Image | ScanMediaKind::Video));
    }
    let folder_count = folders.len();
    let media_count = all_media.len();

    let sort_started = std::time::Instant::now();
    let folder_sort = if compiled {
        crate::settings::SortOrder::Numeric
    } else {
        request.standard_fallback()
    };
    let media_sort = super::folder_media_sort_order(
        folder_sort,
        compiled,
        folders.is_empty(),
        all_media
            .iter()
            .all(|entry| entry.kind == ScanMediaKind::Image),
        settings.auto_fullscreen_image_folders_enabled(),
    );
    if media_sort.is_duration() {
        for entry in &mut all_media {
            entry.sort_meta.duration = crate::settings::ListingDuration::Missing;
            if matches!(entry.kind, ScanMediaKind::Video | ScanMediaKind::Audio)
                && entry.sort_meta.file_size.is_some()
            {
                entry.sort_meta.duration = read_duration(&entry.path, entry.sort_meta)
                    .filter(|value| *value != crate::settings::ListingDuration::Missing)
                    .or_else(|| {
                        duration_facts
                            .as_ref()?
                            .duration_for(&entry.path, entry.sort_meta)
                    })
                    .unwrap_or(crate::settings::ListingDuration::Missing);
            }
        }
    }
    crate::grid_item::sort_folder_block_with_metadata(
        &mut folders,
        &mut metas,
        &mut sort_metas,
        folder_sort,
        request.shuffle_seed(),
    );
    let mut keyed_media = all_media
        .into_iter()
        .map(|entry| {
            let name = entry
                .path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            let key = if media_sort == crate::settings::SortOrder::Shuffle {
                request.row_key(name, &entry.path)
            } else {
                media_sort.row_key_without_shuffle(name)
            };
            (entry, key)
        })
        .collect::<Vec<_>>();
    keyed_media.sort_by(|(left, left_key), (right, right_key)| {
        media_sort
            .compare_listing_keys(left_key, left.sort_meta, right_key, right.sort_meta)
            .then_with(|| {
                if media_sort == crate::settings::SortOrder::Shuffle {
                    left.path.cmp(&right.path)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
    });
    let mut all_media = keyed_media
        .into_iter()
        .map(|(entry, _)| entry)
        .collect::<Vec<_>>();
    let mut keyed_auxiliary = auxiliary_media
        .entries
        .into_iter()
        .map(|entry| {
            let name = entry
                .path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("");
            let key = if media_sort == crate::settings::SortOrder::Shuffle {
                request.row_key(name, &entry.path)
            } else {
                media_sort.row_key_without_shuffle(name)
            };
            (entry, key)
        })
        .collect::<Vec<_>>();
    keyed_auxiliary.sort_by(|(left, left_key), (right, right_key)| {
        media_sort
            .compare_listing_keys(left_key, left.sort_meta, right_key, right.sort_meta)
            .then_with(|| {
                if media_sort == crate::settings::SortOrder::Shuffle {
                    left.path.cmp(&right.path)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
    });
    auxiliary_media.entries = keyed_auxiliary
        .into_iter()
        .map(|(entry, _)| entry)
        .collect();
    let sort_ms = sort_started.elapsed().as_secs_f64() * 1000.0;

    let duplicate_started = std::time::Instant::now();
    omitted.reset_same_name();
    {
        omitted.record_removed(filter_virtual_folder_duplicates_with_sort_metadata(
            settings.same_name_folder_book,
            &mut folders,
            &mut metas,
            &mut sort_metas,
        ));
    }
    if settings.skip_archive_if_zip_exists {
        omitted.record_removed(filter_convertible_archive_duplicates_with_sort_metadata(
            &mut folders,
            &mut metas,
            &mut sort_metas,
        ));
    }
    if settings.skip_epub_if_pdf_exists {
        omitted.record_removed(filter_epub_pdf_duplicates_with_sort_metadata(
            &mut folders,
            &mut metas,
            &mut sort_metas,
        ));
    }
    let video_thumb_overrides = if filename_policy.video_sidecar_images(settings) {
        let surviving_sources = all_media
            .iter()
            .filter(|entry| matches!(entry.kind, ScanMediaKind::Video | ScanMediaKind::Audio))
            .map(|entry| &entry.path)
            .collect::<std::collections::HashSet<_>>();
        auxiliary_media
            .sidecars()
            .into_iter()
            .filter(|(source, _)| surviving_sources.contains(source))
            .collect()
    } else {
        Vec::new()
    };
    if filename_policy.skip_image_if_video_exists(settings) {
        let filtered = filter_video_image_duplicates(&mut all_media, false);
        omitted.record_removed(filtered.omitted);
    }
    if settings.skip_duplicate_images {
        omitted.record_removed(filter_image_ext_duplicates(
            &mut all_media,
            &settings.image_ext_priority,
        ));
    }
    let duplicate_filter_ms = duplicate_started.elapsed().as_secs_f64() * 1000.0;

    let mut items = folders;
    for entry in all_media {
        items.push(match entry.kind {
            ScanMediaKind::Image => GridItem::Image(entry.path),
            ScanMediaKind::Video => GridItem::Video(entry.path),
            ScanMediaKind::Audio => GridItem::Audio(entry.path),
        });
        metas.push(Some((entry.mtime, entry.file_size)));
        sort_metas.push(entry.sort_meta);
    }
    // Candidate exclusion is complete. Rating facts are read once here, before
    // the final arrangement and before any index (including video indices) is derived.
    let mut rating_order = if let crate::rating_sort::ListingOrderRequest::Rating(spec) = request {
        if compiled || media_sort != folder_sort {
            crate::grid_item::arrange_grid_items_with_sort_metadata(
                &mut items,
                &mut metas,
                &mut sort_metas,
                &display_order,
                Some(media_sort),
                request.shuffle_seed(),
            );
            FolderRatingOrder::Standard
        } else {
            let item_keys = items
                .iter()
                .map(crate::rating_sort::physical_item_key)
                .collect::<Vec<_>>();
            let requested = item_keys
                .iter()
                .filter_map(Clone::clone)
                .collect::<Vec<_>>();
            let read_started = std::time::Instant::now();
            let read_result = read_rating(&requested);
            let read_ms = read_started.elapsed().as_secs_f64() * 1000.0;
            match read_result {
                Ok(facts) => {
                    let mut rating_keys = item_keys
                        .iter()
                        .map(|key| match key {
                            Some(key) => facts.key_for_requested(key),
                            None => crate::rating_sort::RatingSortKey::Unsupported,
                        })
                        .collect::<Vec<_>>();
                    crate::grid_item::arrange_grid_items_with_rating_keys(
                        &mut items,
                        &mut metas,
                        &mut sort_metas,
                        &mut rating_keys,
                        &display_order,
                        spec,
                    );
                    let values = facts
                        .iter_requested_ratings()
                        .map(|(key, stars)| (key.to_owned(), stars))
                        .collect::<std::collections::HashMap<_, _>>();
                    let cache = items
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, item)| {
                            crate::rating_sort::physical_item_key(item)
                                .map(|key| (idx, values[&key]))
                        })
                        .collect();
                    FolderRatingOrder::Prepared {
                        cache,
                        write_generation: facts.write_generation(),
                        requested_count: requested.len(),
                        read_ms,
                    }
                }
                Err(_) => {
                    crate::grid_item::arrange_grid_items_with_sort_metadata(
                        &mut items,
                        &mut metas,
                        &mut sort_metas,
                        &display_order,
                        Some(crate::settings::SortOrder::FileName),
                        request.shuffle_seed(),
                    );
                    FolderRatingOrder::Failed
                }
            }
        }
    } else {
        crate::grid_item::arrange_grid_items_with_sort_metadata(
            &mut items,
            &mut metas,
            &mut sort_metas,
            &display_order,
            Some(media_sort),
            request.shuffle_seed(),
        );
        FolderRatingOrder::Standard
    };

    // Apply one flat permutation only after the legacy base arrangement. Keep all
    // index-aligned metadata and the prepared rating cache aligned with the rows.
    let eligible = crate::folder_order::physical_folder_order_eligible(settings, path, &items);
    if eligible && folder_order.active_record().is_some() {
        let keys = items
            .iter()
            .map(crate::folder_order::physical_item_key)
            .collect::<Vec<_>>();
        let permutation =
            crate::folder_order::resolve_listing_order(&keys, &folder_order, eligible);
        if !permutation.iter().copied().eq(0..items.len()) {
            fn permute<T>(rows: &mut Vec<T>, permutation: &[usize]) {
                let mut old = std::mem::take(rows)
                    .into_iter()
                    .map(Some)
                    .collect::<Vec<_>>();
                *rows = permutation
                    .iter()
                    .map(|index| old[*index].take().unwrap())
                    .collect();
            }
            permute(&mut items, &permutation);
            permute(&mut metas, &permutation);
            permute(&mut sort_metas, &permutation);
            if let FolderRatingOrder::Prepared { cache, .. } = &mut rating_order {
                let previous = std::mem::take(cache);
                *cache = permutation
                    .iter()
                    .enumerate()
                    .filter_map(|(new, old)| previous.get(old).map(|value| (new, *value)))
                    .collect();
            }
        }
    }
    let folder_order =
        crate::folder_order::FolderOrderState::from_listing(path, folder_order, inventory);

    let row_record = std::sync::Arc::new(FolderRowRecord::from_projection(
        path,
        &items,
        &metas,
        &precise_stamps,
        &video_thumb_overrides,
    ));
    MaterializedFolderListing {
        folder_order,
        row_record,
        items,
        metas,
        sort_metas,
        omitted,
        video_thumb_overrides,
        folder_count,
        media_count,
        folder_sort,
        sort_ms,
        duplicate_filter_ms,
        rating_order,
    }
}

/// A source's accepted semantic surface, independent of its current anchor or path spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExtractedSurface {
    Search(super::top_level_grid_view::TopLevelSearchView),
    Rating,
    SmartFolder,
    Collection,
    Snapshot,
    SubfolderExpansion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BookScope {
    Archive {
        logical_root: std::path::PathBuf,
        prefix: Vec<String>,
    },
    Document(std::path::PathBuf),
    ImageFolder(std::path::PathBuf),
    CompiledFolder(std::path::PathBuf),
}

/// One accepted classification travels with items, snapshots and viewer-context bundles.
/// Membership/order and raw manifests retain their existing owners; no duplicate row copy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum ProjectionRecipe {
    Book(BookScope),
    #[default]
    OrdinaryList,
    ExtractedResult(ExtractedSurface),
}

impl ProjectionRecipe {
    pub(crate) fn for_physical(
        settings: &crate::settings::Settings,
        path: &Path,
        logical: &Path,
        source_kind: super::PhysicalSourceKind,
        items: &[GridItem],
    ) -> Self {
        if !source_kind.is_container(path)
            && crate::books::is_direct_book_folder(&settings.books_root_path(), path)
        {
            return Self::Book(BookScope::CompiledFolder(path.to_path_buf()));
        }
        if !super::physical_page_order_locked(settings, path, source_kind, items)
            || items
                .iter()
                .any(|item| matches!(item, GridItem::Video(_) | GridItem::Audio(_)))
        {
            return Self::OrdinaryList;
        }
        let scope = if source_kind != super::PhysicalSourceKind::Directory
            && crate::folder_tree::is_paged_document_path(logical)
        {
            BookScope::Document(logical.to_path_buf())
        } else if source_kind.is_container(path) {
            BookScope::Archive {
                logical_root: logical.to_path_buf(),
                prefix: Vec::new(),
            }
        } else {
            BookScope::ImageFolder(path.to_path_buf())
        };
        Self::Book(scope)
    }

    pub(crate) fn extracted_surface(&self) -> Option<ExtractedSurface> {
        match self {
            Self::ExtractedResult(surface) => Some(*surface),
            _ => None,
        }
    }
}

pub(crate) fn document_page_item(logical_path: &Path, page_num: u32) -> GridItem {
    GridItem::PdfPage {
        pdf_path: logical_path.to_path_buf(),
        page_num,
        content_type: None,
    }
}

impl super::App {
    pub(crate) fn extracted_result_surface(&self) -> Option<ExtractedSurface> {
        self.projection_recipe.extracted_surface()
    }

    pub(crate) fn adopt_archive_recipe(&mut self) {
        if let Some(nav) = self.zip_nav.as_ref() {
            self.projection_recipe = ProjectionRecipe::Book(BookScope::Archive {
                logical_root: self
                    .archive_source_override
                    .as_deref()
                    .unwrap_or(&nav.tree.zip_path)
                    .to_path_buf(),
                prefix: nav.current().to_vec(),
            });
        }
    }

    /// New result-list viewing uses a session snapshot of the global direction. A fork of
    /// an already open viewer retains its presentation through the existing context bundle.
    pub(crate) fn begin_extracted_result_view(&mut self) {
        self.spread_mode = crate::settings::SpreadMode::Single;
        self.reading_direction = self.settings.default_reading_direction;
        // Detach the preceding book's session without issuing a durable Clear.
        self.spread_shift = Default::default();
        self.book_composition = Default::default();
    }
}

/// Existing direction/cover-specific shortcuts select a view kind on extracted lists.
/// Their binding bits never become result-session settings.
pub(crate) fn extracted_view_mode(
    mode: crate::settings::SpreadMode,
    direction: crate::settings::ReadingDirection,
) -> crate::settings::SpreadMode {
    use crate::settings::SpreadMode;
    if mode.is_spread() {
        SpreadMode::Ltr.with_reading_direction(direction)
    } else if mode.is_split() {
        SpreadMode::SplitLtr.with_reading_direction(direction)
    } else {
        SpreadMode::Single
    }
}

pub(crate) fn resolve_archive_target_index(
    tree: &ZipTree,
    target: &crate::book_bookmarks::ResolvedArchiveBookmarkTarget,
    placement: &GridDisplayOrder,
) -> Option<usize> {
    let prefix = target
        .effective_prefix
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let (items, _) = materialize_archive_level(
        tree,
        &prefix,
        super::BOOK_READING_PAGE_ORDER,
        Some(placement),
    );
    // Preserve the bookmark resolver's existing case/separator equivalence, including
    // the first materialized match when an archive contains case-distinct aliases.
    let wanted = crate::book_bookmarks::normalize_page_path(&target.entry_name);
    items.iter().position(|item| {
        matches!(item, GridItem::ZipImage { entry_name, .. }
        if crate::book_bookmarks::normalize_page_path(entry_name) == wanted)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{GridItemDisplayKind, ReadingDirection, SpreadMode};
    use std::path::PathBuf;

    fn local_listing(
        path: &Path,
        settings: &crate::settings::Settings,
    ) -> MaterializedFolderListing {
        let scan = super::super::folder_scan::scan_directory_with_settings(path, settings).unwrap();
        materialize_local_folder_listing_with_order(
            path,
            scan,
            settings,
            Default::default(),
            crate::rating_sort::ListingOrderRequest::from_settings(settings),
            |_| panic!("compiled books must not request rating facts"),
        )
    }

    fn listing_names(listing: &MaterializedFolderListing) -> Vec<String> {
        listing
            .items
            .iter()
            .map(|item| item.name().into_owned())
            .collect()
    }

    #[test]
    fn compiled_book_mixes_numeric_pages_across_display_rows_and_ignores_audio_containers() {
        use crate::settings::GridItemDisplayKind::{Archive, Folder, Image, VideoAudio};
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book");
        std::fs::create_dir_all(book.join("child")).unwrap();
        for name in [
            "10_page.jpg",
            "2_page.mp4",
            "1_page.png",
            "bonus.mov",
            "audio.mp3",
            "scan.pdf",
            "archive.zip",
        ] {
            std::fs::write(book.join(name), b"fixture").unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        settings.book_root = Some(temp.path().to_owned());
        for rows in [
            [vec![Folder], vec![Archive], vec![Image], vec![VideoAudio]],
            [vec![VideoAudio], vec![Image], vec![Archive], vec![Folder]],
        ] {
            settings.grid_display_order = GridDisplayOrder::from_rows(rows);
            for sort in [SortOrder::DateDesc, SortOrder::RatingDesc] {
                settings.sort_order = sort;
                let listing = local_listing(&book, &settings);
                assert_eq!(
                    listing_names(&listing),
                    ["bonus.mov", "1_page.png", "2_page.mp4", "10_page.jpg"]
                );
                assert_eq!(listing.folder_count, 0);
                assert_eq!(listing.media_count, 4);
                assert_eq!(listing.folder_sort, SortOrder::Numeric);
                assert_eq!(listing.items.len(), listing.metas.len());
                assert_eq!(listing.items.len(), listing.sort_metas.len());
                assert!(matches!(listing.items[2], GridItem::Video(_)));
                assert_eq!(
                    ProjectionRecipe::for_physical(
                        &settings,
                        &book,
                        &book,
                        super::super::PhysicalSourceKind::Directory,
                        &listing.items
                    ),
                    ProjectionRecipe::Book(BookScope::CompiledFolder(book.clone()))
                );
            }
        }
    }

    #[test]
    fn compiled_video_only_and_empty_books_keep_location_classification() {
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book");
        std::fs::create_dir(&book).unwrap();
        std::fs::write(book.join("2_clip.mp4"), b"fixture").unwrap();
        std::fs::write(book.join("10_clip.mkv"), b"fixture").unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.book_root = Some(temp.path().to_owned());
        settings.auto_fullscreen_image_folders = false;
        let listing = local_listing(&book, &settings);
        assert_eq!(listing_names(&listing), ["2_clip.mp4", "10_clip.mkv"]);
        for rows in [&listing.items[..], &[][..]] {
            assert_eq!(
                ProjectionRecipe::for_physical(
                    &settings,
                    &book,
                    &book,
                    super::super::PhysicalSourceKind::Directory,
                    rows
                ),
                ProjectionRecipe::Book(BookScope::CompiledFolder(book.clone()))
            );
        }
        for ordinary in [
            temp.path().to_owned(),
            book.join("child"),
            temp.path().join("..").join("outside"),
        ] {
            assert_eq!(
                ProjectionRecipe::for_physical(
                    &settings,
                    &ordinary,
                    &ordinary,
                    super::super::PhysicalSourceKind::Directory,
                    &listing.items
                ),
                ProjectionRecipe::OrdinaryList
            );
            assert_eq!(
                physical_grid_display_order(&settings, &ordinary),
                settings.grid_display_order
            );
        }
    }

    #[test]
    fn container_files_directly_under_bookshelf_keep_container_classification() {
        let root = Path::new("C:/books");
        let mut settings = crate::settings::Settings::default();
        settings.book_root = Some(root.to_path_buf());
        for name in ["comic.zip", "comic.pdf"] {
            let path = root.join(name);
            let rows = vec![GridItem::Image(root.join("page.png"))];
            let recipe = ProjectionRecipe::for_physical(
                &settings,
                &path,
                &path,
                super::super::PhysicalSourceKind::ContainerFile,
                &rows,
            );
            if name.ends_with(".pdf") {
                assert!(matches!(
                    recipe,
                    ProjectionRecipe::Book(BookScope::Document(_))
                ));
            } else {
                assert!(matches!(
                    recipe,
                    ProjectionRecipe::Book(BookScope::Archive { .. })
                ));
            }
        }
    }

    #[test]
    fn compiled_pages_preserve_video_image_pairs_and_filename_upscale_results() {
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book");
        std::fs::create_dir(&book).unwrap();
        for name in [
            "0001_page.jpg",
            "0001_page.png",
            "0001_page.mp4",
            "0001_page.miv.mkv",
            "0001_page.miv.json",
        ] {
            std::fs::write(book.join(name), b"fixture").unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        settings.book_root = Some(temp.path().to_owned());
        settings.skip_image_if_video_exists = true;
        settings.video_thumb_use_sidecar_image = true;
        settings.image_ext_priority = vec!["png".into(), "jpg".into()];
        for skip_duplicates in [false, true] {
            settings.skip_duplicate_images = skip_duplicates;
            let listing = local_listing(&book, &settings);
            let names = listing_names(&listing);
            assert!(names.contains(&"0001_page.png".into()));
            assert_eq!(names.contains(&"0001_page.jpg".into()), !skip_duplicates);
            assert!(names.contains(&"0001_page.mp4".into()));
            assert!(names.contains(&"0001_page.miv.mkv".into()));
            assert_eq!(names.len(), if skip_duplicates { 3 } else { 4 });
            assert!(listing.video_thumb_overrides.is_empty());
            assert_eq!(
                listing.omitted.counts.same_name,
                usize::from(skip_duplicates)
            );
        }
        // The same physical files outside the books root retain the ordinary
        // derivative-pair suppression and image-extension selection behavior.
        settings.book_root = Some(temp.path().join("elsewhere"));
        settings.sort_order = SortOrder::FileName;
        let ordinary = local_listing(&book, &settings);
        assert_eq!(listing_names(&ordinary), ["0001_page.miv.mkv"]);
        assert_eq!(
            ProjectionRecipe::for_physical(
                &settings,
                &book,
                &book,
                super::super::PhysicalSourceKind::Directory,
                &ordinary.items
            ),
            ProjectionRecipe::OrdinaryList
        );
    }

    #[test]
    fn ordinary_folder_keeps_video_sidecars_and_separate_category_rows() {
        use crate::settings::GridItemDisplayKind::{Archive, Folder, Image, VideoAudio};
        let temp = tempfile::tempdir().unwrap();
        for name in ["1_clip.mp4", "1_clip.png", "2_page.jpg"] {
            std::fs::write(temp.path().join(name), b"fixture").unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        settings.book_root = Some(temp.path().join("books"));
        settings.sort_order = SortOrder::Numeric;
        settings.skip_image_if_video_exists = true;
        settings.video_thumb_use_sidecar_image = true;
        settings.grid_display_order = GridDisplayOrder::from_rows([
            vec![Image],
            vec![VideoAudio],
            vec![Folder],
            vec![Archive],
        ]);
        let listing = local_listing(temp.path(), &settings);
        assert_eq!(listing_names(&listing), ["2_page.jpg", "1_clip.mp4"]);
        assert_eq!(
            listing.video_thumb_overrides,
            [(
                temp.path().join("1_clip.mp4"),
                temp.path().join("1_clip.png")
            )]
        );
        assert_eq!(listing.omitted.counts.same_name, 1);
    }

    #[test]
    fn compiled_page_visibility_still_respects_explicit_extension_exclusions() {
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book");
        std::fs::create_dir(&book).unwrap();
        for name in ["1_page.png", "2_clip.mp4", "3_clip.mkv"] {
            std::fs::write(book.join(name), b"fixture").unwrap();
        }
        let mut settings = crate::settings::Settings::default();
        settings.book_root = Some(temp.path().to_owned());
        settings
            .file_type_visibility
            .excluded_extensions
            .insert("mp4".into());
        let listing = local_listing(&book, &settings);
        assert_eq!(listing_names(&listing), ["1_page.png", "3_clip.mkv"]);
        assert_eq!(listing.omitted.counts.file_type, 1);
        assert_eq!(
            ProjectionRecipe::for_physical(
                &settings,
                &book,
                &book,
                super::super::PhysicalSourceKind::Directory,
                &listing.items
            ),
            ProjectionRecipe::Book(BookScope::CompiledFolder(book))
        );
    }

    fn archive() -> ZipTree {
        ZipTree::build(
            PathBuf::from("C:/converted/book.zip"),
            [
                "wrapper/20.jpg",
                "wrapper/02.jpg",
                "wrapper/child/01.jpg",
                "wrapper/nested.zip/03.jpg",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, name)| crate::zip_loader::ZipImageEntry {
                entry_name: name.to_owned(),
                mtime: (10 - i) as i64,
                uncompressed_size: i as u64 + 100,
                container_ancestry: Vec::new(),
            })
            .collect(),
        )
    }

    #[test]
    fn g1_page_block_matches_while_surface_child_positions_remain_distinct() {
        let tree = archive();
        let scope = vec!["wrapper".to_owned()];
        let mut placement = GridDisplayOrder::default();
        placement.assign(GridItemDisplayKind::Image, 0);
        placement.assign(GridItemDisplayKind::Archive, 1);
        let (legacy, legacy_metas) =
            materialize_archive_level(&tree, &scope, super::super::BOOK_READING_PAGE_ORDER, None);
        let (pc, pc_metas) = materialize_archive_level(
            &tree,
            &scope,
            super::super::BOOK_READING_PAGE_ORDER,
            Some(&placement),
        );
        assert!(matches!(legacy[0], GridItem::ZipDir { .. }));
        assert!(matches!(pc[0], GridItem::ZipImage { .. }));
        let pages = |items: Vec<GridItem>, metas: Vec<Option<(i64, i64)>>| {
            items
                .into_iter()
                .zip(metas)
                .filter(|(item, _)| matches!(item, GridItem::ZipImage { .. }))
                .collect::<Vec<_>>()
        };
        let expected = pages(legacy, legacy_metas);
        assert_eq!(pages(pc, pc_metas), expected);
        assert!(
            matches!(&expected[0].0, GridItem::ZipImage { entry_name, .. } if entry_name == "wrapper/02.jpg")
        );
        assert_eq!(expected[0].1, Some((9, 101)));
        let mut nav = crate::zip_tree::ZipNavState::new(std::sync::Arc::new(tree));
        assert_eq!(nav.current(), scope);
        nav.enter("wrapper/nested.zip/");
        let (nested, metas) = nav.materialize_current(super::super::BOOK_READING_PAGE_ORDER);
        assert_eq!(nested.len(), metas.len());
        assert!(
            matches!(&nested[0], GridItem::ZipImage { entry_name, .. } if entry_name == "wrapper/nested.zip/03.jpg")
        );
    }

    #[test]
    fn g1_bookmark_index_preserves_legacy_case_alias_selection_after_sort() {
        let tree = ZipTree::build(
            PathBuf::from("C:/book.zip"),
            ["page.jpg", "PAGE.JPG"]
                .into_iter()
                .map(|name| crate::zip_loader::ZipImageEntry {
                    entry_name: name.to_owned(),
                    mtime: 1,
                    uncompressed_size: 10,
                    container_ancestry: Vec::new(),
                })
                .collect(),
        );
        let target =
            crate::book_bookmarks::resolve_archive_bookmark_target(&tree, "PAGE.JPG").unwrap();
        assert_eq!(target.entry_name, "page.jpg"); // Original enumeration lookup.
        let placement = GridDisplayOrder::default();
        let (rows, _) = materialize_archive_level(
            &tree,
            &[],
            super::super::BOOK_READING_PAGE_ORDER,
            Some(&placement),
        );
        assert!(
            matches!(&rows[0], GridItem::ZipImage { entry_name, .. } if entry_name == "PAGE.JPG")
        );
        // Released lookup chooses the first normalized match in the displayed order.
        assert_eq!(
            resolve_archive_target_index(&tree, &target, &placement),
            Some(0)
        );
    }

    #[test]
    fn g1_document_cached_and_completed_rows_keep_logical_epub_identity() {
        let logical = Path::new("C:/source/book.epub");
        let pages = (0..4)
            .map(|page_num| crate::pdf_loader::PdfPageEntry {
                page_num,
                mtime: 17,
                file_size: 41,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            materialize_cached_document_rows(logical, 4, 17, 41),
            materialize_document_rows(logical, &pages)
        );
        for (i, item) in materialize_document_rows(logical, &pages)
            .0
            .iter()
            .enumerate()
        {
            assert!(
                matches!(item, GridItem::PdfPage { pdf_path, page_num, .. } if pdf_path == logical && *page_num == i as u32)
            );
        }
    }

    #[test]
    fn physical_extension_named_directories_use_folder_scope_418() {
        let mut settings = crate::settings::Settings::default();
        for auto_book in [false, true] {
            settings.auto_fullscreen_zip_pdf = true;
            settings.auto_fullscreen_image_folders = auto_book;
            for name in ["plain", "a.zip", "a.cbz", "a.pdf", "a.epub", "a.rar"] {
                let path = Path::new("C:/source").join(name);
                let rows = [GridItem::Image(path.join("01.png"))];
                let recipe = ProjectionRecipe::for_physical(
                    &settings,
                    &path,
                    &path,
                    crate::app::PhysicalSourceKind::Directory,
                    &rows,
                );
                assert_eq!(
                    recipe,
                    if auto_book {
                        ProjectionRecipe::Book(BookScope::ImageFolder(path.clone()))
                    } else {
                        ProjectionRecipe::OrdinaryList
                    }
                );
            }
        }
        for name in ["a.zip", "a.pdf", "a.epub"] {
            let path = Path::new("C:/source").join(name);
            assert!(super::super::physical_page_order_locked(
                &settings,
                &path,
                super::super::PhysicalSourceKind::ContainerFile,
                &[]
            ));
            let recipe = ProjectionRecipe::for_physical(
                &settings,
                &path,
                &path,
                super::super::PhysicalSourceKind::ContainerFile,
                &[],
            );
            assert!(matches!(
                recipe,
                ProjectionRecipe::Book(BookScope::Archive { .. } | BookScope::Document(_))
            ));
        }
    }

    #[test]
    fn g1_physical_classification_uses_accepted_policy_rows_and_keeps_mixed_ordinary() {
        let mut settings = crate::settings::Settings::default();
        let folder = Path::new("C:/images");
        let mut rows = vec![GridItem::Image(folder.join("02.jpg"))];
        assert_eq!(
            ProjectionRecipe::for_physical(
                &settings,
                folder,
                folder,
                crate::app::PhysicalSourceKind::Directory,
                &rows
            ),
            ProjectionRecipe::OrdinaryList
        );
        settings.auto_fullscreen_zip_pdf = true;
        settings.auto_fullscreen_image_folders = true;
        assert_eq!(
            ProjectionRecipe::for_physical(
                &settings,
                folder,
                folder,
                crate::app::PhysicalSourceKind::Directory,
                &rows
            ),
            ProjectionRecipe::Book(BookScope::ImageFolder(folder.to_owned()))
        );
        rows.push(GridItem::Video(folder.join("clip.mp4")));
        assert_eq!(
            ProjectionRecipe::for_physical(
                &settings,
                folder,
                folder,
                crate::app::PhysicalSourceKind::Directory,
                &rows
            ),
            ProjectionRecipe::OrdinaryList
        );
        rows.pop(); // a policy-projected result can qualify, without reintroducing the excluded video
        assert!(matches!(
            ProjectionRecipe::for_physical(
                &settings,
                folder,
                folder,
                crate::app::PhysicalSourceKind::Directory,
                &rows
            ),
            ProjectionRecipe::Book(_)
        ));
        let compiled = settings.books_root_path().join("compiled");
        settings.auto_fullscreen_zip_pdf = false;
        assert_eq!(
            ProjectionRecipe::for_physical(
                &settings,
                &compiled,
                &compiled,
                crate::app::PhysicalSourceKind::Directory,
                &rows
            ),
            ProjectionRecipe::Book(BookScope::CompiledFolder(compiled))
        );
    }

    #[test]
    fn g1_all_extracted_surfaces_remain_extracted_even_for_one_book_or_mixed_rows() {
        for surface in [
            ExtractedSurface::Search(super::super::top_level_grid_view::TopLevelSearchView::Global),
            ExtractedSurface::Search(super::super::top_level_grid_view::TopLevelSearchView::Tag),
            ExtractedSurface::Search(
                super::super::top_level_grid_view::TopLevelSearchView::Favorite,
            ),
            ExtractedSurface::Rating,
            ExtractedSurface::SmartFolder,
            ExtractedSurface::Collection,
            ExtractedSurface::Snapshot,
            ExtractedSurface::SubfolderExpansion,
        ] {
            // Accepted provenance wins over the rows: one physical book and a mixed
            // cross-book result both remain A2, with aligned metadata and initial Single.
            let mut app = crate::app::setup_app_for_test();
            app.settings.default_spread_mode = SpreadMode::RtlCover;
            app.settings.default_reading_direction = ReadingDirection::Rtl;
            for rows in [
                vec![GridItem::Image(PathBuf::from("C:/book/01.jpg"))],
                vec![
                    GridItem::Image(PathBuf::from("C:/book/01.jpg")),
                    GridItem::Video(PathBuf::from("C:/other/video.mp4")),
                    document_page_item(Path::new("C:/other.pdf"), 8),
                ],
            ] {
                app.spread_mode = SpreadMode::LtrCover;
                let metas = vec![Some((7, 11)); rows.len()];
                app.install_prepared_aggregate_items(
                    ProjectionRecipe::ExtractedResult(surface),
                    rows.clone(),
                    metas.clone(),
                    Default::default(),
                );
                let defaults = super::super::SpreadRestoreDefaults::for_book(&app.settings);
                app.apply_spread_for_key_with_fallback(Path::new("C:/book"), None, defaults)
                    .unwrap();
                assert_eq!(app.extracted_result_surface(), Some(surface));
                assert_eq!(app.items, rows);
                assert_eq!(app.image_metas, metas);
                assert_eq!(app.spread_mode, SpreadMode::Single);
                assert_eq!(app.reading_direction, ReadingDirection::Rtl);
            }
        }
        for direction in [ReadingDirection::Ltr, ReadingDirection::Rtl] {
            for mode in SpreadMode::all() {
                let actual = extracted_view_mode(*mode, direction);
                assert!(!actual.has_cover());
                assert_eq!(actual.reading_direction().unwrap_or(direction), direction);
                assert_eq!(actual.is_spread(), mode.is_spread());
                assert_eq!(actual.is_split(), mode.is_split());
            }
        }
    }
}
