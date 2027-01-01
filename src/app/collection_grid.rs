//! Context-owned collection Grid lifecycle.
//!
//! The collection actor supplies an immutable logical snapshot. Filesystem classification runs on
//! a separate worker, and only the exact viewer-context/surface/revision owner may install it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::top_level_grid_view::{
    CollectionGridIdentity, CollectionGridInstalledPresentation,
    CollectionGridLiveThumbnailSources, CollectionGridLoadState, CollectionGridPhysicalLoadIntent,
    CollectionGridPhysicalLoadOrigin, CollectionGridPhysicalLoadOwner,
    CollectionGridPhysicalRestore, CollectionGridPosition, CollectionGridPrepareReuseKey,
    CollectionGridPreparedInstall, CollectionGridPreparedThumbnailDelivery,
    CollectionGridPreparedThumbnailSources, CollectionGridPresentationSources,
    CollectionGridRequestStamp, CollectionGridRestore, CollectionGridSession,
    CollectionGridSourceOpenOwner, CollectionGridThumbnailSourceIdentity,
    CollectionGridThumbnailSources, CollectionGridViewportAnchor, TopLevelGridOrigin,
    TopLevelGridRestore, TopLevelGridSurface,
};
use super::{App, CollectionMainContextChange, GridItem, GridSortLockReason, ViewerContextId};
use crate::auto_aspect::AutoAspectResetCause;
use crate::collection_store::{
    CollectionEntryId, CollectionId, CollectionOrderMode, CollectionPrepareError,
    CollectionPreparedSnapshot, CollectionRemovableMissingEntry, CollectionStoreError,
    prepare_collection_snapshot,
};

#[cfg(test)]
thread_local! {
    static GRID_CONTAINER_OPEN_ACCEPT_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Offscreen Collection history preparation. The currently mounted surface and rows are owned
/// by the caller until `Ready` has been validated and explicitly adopted.
pub(crate) struct CollectionHistoryPrepare {
    target: CollectionGridRestore,
    minimum_revision: u64,
    client: crate::collection_store::CollectionStoreClient,
    watch: crate::collection_store::CollectionRevisionWatch,
    phase: CollectionHistoryPreparePhase,
}

enum CollectionHistoryPreparePhase {
    Snapshot(
        crossbeam_channel::Receiver<
            Result<crate::collection_store::CollectionSnapshot, CollectionStoreError>,
        >,
    ),
    Preparing {
        exact_revision: u64,
        cancel: Arc<AtomicBool>,
        receiver: std::sync::mpsc::Receiver<
            Result<CollectionGridPreparedInstall, CollectionPrepareError>,
        >,
    },
    Finished,
}

impl Drop for CollectionHistoryPrepare {
    fn drop(&mut self) {
        if let CollectionHistoryPreparePhase::Preparing { cancel, .. } = &self.phase {
            cancel.store(true, Ordering::Release);
        }
    }
}

pub(crate) enum CollectionHistoryPreparePoll {
    Pending,
    Ready(CollectionGridPreparedInstall),
    Failed(String),
}

#[derive(Clone, Debug)]
pub(crate) struct CollectionHistoryChildTarget {
    pub(crate) root: CollectionGridRestore,
    pub(crate) root_source_path: std::path::PathBuf,
    pub(crate) visible_path: std::path::PathBuf,
    pub(crate) kind: crate::collection_store::CollectionResolvedKind,
}

/// Native Collection identity/revision proof and materialized presentation retained until the
/// common success boundary. It owns the fresh watch used for admission; installation cannot fail.
struct PreparedCollectionHistoryChildSession {
    identity: CollectionGridIdentity,
    anchor: CollectionGridViewportAnchor,
    root_source_path: std::path::PathBuf,
    revision: u64,
    presentation: Arc<CollectionGridInstalledPresentation>,
    watch: crate::collection_store::CollectionRevisionWatch,
    return_to: Option<TopLevelGridOrigin>,
}

/// Resolve a saved child against the latest prepared entry. A stale entry or a path that no
/// longer belongs to that entry cannot silently fall through to an ordinary physical open.
pub(crate) fn resolve_collection_history_child(
    saved: &CollectionGridPhysicalRestore,
    install: &CollectionGridPreparedInstall,
) -> Option<CollectionHistoryChildTarget> {
    let prepared = &install.prepared;
    if prepared.collection_id != saved.root.identity.collection_id
        || prepared.collection_revision < saved.root.revision_at_open
    {
        return None;
    }
    let anchor = saved.root.viewport_anchor.as_ref()?;
    let entry = prepared
        .entries
        .iter()
        .find(|entry| entry.entry_id == anchor.entry_id)
        .or_else(|| {
            prepared
                .entries
                .iter()
                .find(|entry| entry.source_key == anchor.source_key)
        })?;
    let crate::collection_store::CollectionSourcePreparation::Available { kind, .. } =
        &entry.availability
    else {
        return None;
    };
    if !matches!(
        kind,
        crate::collection_store::CollectionResolvedKind::Folder
            | crate::collection_store::CollectionResolvedKind::Zip
            | crate::collection_store::CollectionResolvedKind::Pdf
            | crate::collection_store::CollectionResolvedKind::ConvertibleArchive
    ) || !crate::folder_tree::path_eq(&saved.root_source_path, &entry.source_path)
        || !saved
            .visible_path
            .ancestors()
            .any(|ancestor| crate::folder_tree::path_eq(ancestor, &entry.source_path))
    {
        return None;
    }
    Some(CollectionHistoryChildTarget {
        root: CollectionGridRestore {
            identity: saved.root.identity,
            revision_at_open: prepared.collection_revision,
            viewport_anchor: Some(CollectionGridViewportAnchor {
                entry_id: entry.entry_id,
                source_key: entry.source_key.clone(),
            }),
            return_to: None,
        },
        root_source_path: entry.source_path.clone(),
        visible_path: saved.visible_path.clone(),
        kind: *kind,
    })
}

#[derive(Clone, Debug)]
pub(crate) struct CollectionGridRemoveTarget {
    pub(crate) stamp: CollectionGridRequestStamp,
    pub(crate) expected_revision: u64,
    pub(crate) entry_ids: Vec<CollectionEntryId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CollectionGridContentTarget {
    pub(crate) stamp: CollectionGridRequestStamp,
    pub(crate) expected_revision: u64,
    pub(crate) selected_entry_id: Option<CollectionEntryId>,
}

/// The immutable preparation owns both the count and the exact entries offered by either menu.
#[derive(Clone, Debug)]
pub(crate) enum CollectionMissingRemovalAvailability {
    NotOffered,
    Unavailable {
        count: Option<usize>,
        reason: &'static str,
    },
    Ready {
        target: CollectionGridContentTarget,
        entries: Arc<[CollectionRemovableMissingEntry]>,
    },
}

impl CollectionMissingRemovalAvailability {
    pub(crate) fn count(&self) -> Option<usize> {
        match self {
            Self::NotOffered => None,
            Self::Unavailable { count, .. } => *count,
            Self::Ready { entries, .. } => Some(entries.len()),
        }
    }

    pub(crate) fn disabled_reason(&self) -> Option<&'static str> {
        match self {
            Self::NotOffered => Some("コレクション直下を開くと使用できます"),
            Self::Unavailable { reason, .. } => Some(reason),
            Self::Ready { .. } => None,
        }
    }
}

/// Shared read-only proof for mounted App and parked ContextRef. No reconciliation or polling.
pub(in crate::app) fn collection_grid_request_stamp_matches(
    context_id: ViewerContextId,
    view: &super::top_level_grid_view::TopLevelGridView,
    items_generation: u64,
    stamp: CollectionGridRequestStamp,
) -> bool {
    context_id == stamp.context_id
        && view.generation() == stamp.surface_generation
        && matches!(view.surface(), TopLevelGridSurface::Collection(identity)
            if identity.collection_id == stamp.collection_id)
        && view.collection_session().is_some_and(|session| {
            matches!(session.position, CollectionGridPosition::Root)
                && session.installed_items_generation == Some(items_generation)
        })
}

/// The visible order is read from the exact installed root, never from the independently
/// refreshed catalog or the global folder sort setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CollectionGridOrderTarget {
    pub(crate) content: CollectionGridContentTarget,
    pub(crate) mode: CollectionOrderMode,
    pub(crate) standard_sort: crate::settings::SortOrder,
}

/// コレクション順の変更要求。要求時点の表示 owner と revision を mode / sort と一体で持つ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CollectionGridSetOrderIntent {
    pub(crate) content: CollectionGridContentTarget,
    pub(crate) mode: CollectionOrderMode,
    pub(crate) sort: crate::settings::SortOrder,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CollectionGridSetOrderResolution {
    NoOp,
    LocalHeaderReset,
    Mutation(CollectionGridSetOrderIntent),
}

/// 上部 Collection メニューだけが、列ヘッダ所有中の同値 Standard を解除要求にできる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CollectionGridSetOrderRoute {
    StandardControl,
    CollectionMenu,
}

/// Delete-key/context-menu resolution for the mounted collection surface. Root is fail-closed:
/// an unavailable immutable binding must never fall through to a source-file deletion.
#[derive(Clone, Debug)]
pub(crate) enum CollectionRootDeleteResolution {
    Ready(CollectionGridRemoveTarget),
    Unavailable(&'static str),
    NotCollectionRoot,
}

impl CollectionRootDeleteResolution {
    pub(crate) fn is_collection_root(&self) -> bool {
        !matches!(self, Self::NotCollectionRoot)
    }

    pub(crate) fn ready_target(&self) -> Option<&CollectionGridRemoveTarget> {
        match self {
            Self::Ready(target) => Some(target),
            Self::Unavailable(_) | Self::NotCollectionRoot => None,
        }
    }
}

fn hash_collection_thumbnail_identity_part(digest: &mut sha2::Sha256, bytes: &[u8]) {
    use sha2::Digest as _;

    digest.update((bytes.len() as u64).to_le_bytes());
    digest.update(bytes);
}

pub(in crate::app) fn prepare_collection_grid_thumbnail_sources(
    sources: CollectionGridThumbnailSources,
    cancel: &AtomicBool,
) -> Result<CollectionGridPreparedThumbnailDelivery, CollectionPrepareError> {
    use sha2::Digest as _;

    if sources.cover_auto_crop_scope == Default::default()
        && sources.video_sidecars.is_empty()
        && sources.video_pin_blobs.is_empty()
        && sources.folder_pin_map.is_empty()
        && sources.video_folder_pin_seeds.is_empty()
    {
        return Ok(CollectionGridPreparedThumbnailDelivery::default());
    }
    let mut digest = sha2::Sha256::new();
    digest.update(b"miv.collection-thumbnail-sources.v2\0");
    hash_collection_thumbnail_identity_part(
        &mut digest,
        &sources.cover_auto_crop_scope.digest_bytes(),
    );

    let mut sidecars = sources.video_sidecars.iter().collect::<Vec<_>>();
    sidecars.sort_unstable_by(|left, right| left.0.cmp(right.0));
    digest.update((sidecars.len() as u64).to_le_bytes());
    for (video_key, sidecar_path) in sidecars {
        if cancel.load(Ordering::Acquire) {
            return Err(CollectionPrepareError::Cancelled);
        }
        digest.update(b"sidecar\0");
        hash_collection_thumbnail_identity_part(&mut digest, video_key.as_bytes());
        let sidecar_key = crate::path_key::normalize_keep_drive(sidecar_path);
        hash_collection_thumbnail_identity_part(&mut digest, sidecar_key.as_bytes());
        match std::fs::metadata(sidecar_path) {
            Ok(metadata) => {
                digest.update([1, u8::from(metadata.is_file())]);
                digest.update(metadata.len().to_le_bytes());
                match metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                {
                    Some(modified) => {
                        digest.update([1]);
                        digest.update(modified.as_secs().to_le_bytes());
                        digest.update(modified.subsec_nanos().to_le_bytes());
                    }
                    None => digest.update([0]),
                }
            }
            Err(_) => digest.update([0]),
        }
    }

    let mut pins = sources.video_pin_blobs.iter().collect::<Vec<_>>();
    pins.sort_unstable_by_key(|(path, _)| crate::path_key::normalize_keep_drive(path));
    digest.update((pins.len() as u64).to_le_bytes());
    for (video_path, webp) in pins {
        if cancel.load(Ordering::Acquire) {
            return Err(CollectionPrepareError::Cancelled);
        }
        digest.update(b"pin\0");
        let video_key = crate::path_key::normalize_keep_drive(video_path);
        hash_collection_thumbnail_identity_part(&mut digest, video_key.as_bytes());
        digest.update(sha2::Sha256::digest(webp));
    }

    let mut container_pins = sources.folder_pin_map.iter().collect::<Vec<_>>();
    container_pins.sort_unstable_by_key(|(key, _)| *key);
    digest.update((container_pins.len() as u64).to_le_bytes());
    for (key, source) in container_pins {
        if cancel.load(Ordering::Acquire) {
            return Err(CollectionPrepareError::Cancelled);
        }
        digest.update(b"container-pin\0");
        hash_collection_thumbnail_identity_part(&mut digest, key.as_bytes());
        hash_collection_thumbnail_identity_part(&mut digest, source.db_kind().as_bytes());
        hash_collection_thumbnail_identity_part(&mut digest, source.rel().as_bytes());
        use crate::folder_thumb_pins::FolderPinSource;
        if let Some(crop) = source.cover_crop {
            digest.update(b"cover-crop\0");
            for value in crop.values() {
                digest.update(value.to_le_bytes());
            }
        }
        match &source.source {
            FolderPinSource::ZipEntry { entry, .. } => {
                hash_collection_thumbnail_identity_part(&mut digest, entry.as_bytes())
            }
            FolderPinSource::ZipDir { dir_prefix, .. } => {
                hash_collection_thumbnail_identity_part(&mut digest, dir_prefix.as_bytes())
            }
            FolderPinSource::PdfPage { page, .. } => digest.update(page.to_le_bytes()),
            FolderPinSource::File { .. } => {}
        }
    }
    digest.update((sources.video_folder_pin_seeds.len() as u64).to_le_bytes());
    for (seed, webp) in sources.video_folder_pin_seeds.iter() {
        if cancel.load(Ordering::Acquire) {
            return Err(CollectionPrepareError::Cancelled);
        }
        digest.update(b"container-video-seed\0");
        hash_collection_thumbnail_identity_part(&mut digest, seed.cache_key.as_bytes());
        hash_collection_thumbnail_identity_part(
            &mut digest,
            crate::path_key::normalize_keep_drive(&seed.video_path).as_bytes(),
        );
        digest.update(seed.mtime.to_le_bytes());
        digest.update(seed.file_size.to_le_bytes());
        match webp {
            Some(webp) => {
                digest.update([1]);
                digest.update(sha2::Sha256::digest(webp));
            }
            None => digest.update([0]),
        }
    }
    let identity = CollectionGridThumbnailSourceIdentity(digest.finalize().into());
    let presentation = if super::top_level_grid_view::collection_pin_blob_sizes_fit_retention_budget(
        sources.video_pin_blobs.values().map(Vec::len).chain(
            sources
                .video_folder_pin_seeds
                .iter()
                .filter_map(|(_, webp)| webp.as_ref().map(Vec::len)),
        ),
    ) {
        CollectionGridPresentationSources::Retained(Arc::new(
            CollectionGridPreparedThumbnailSources {
                identity,
                payload: sources.clone(),
            },
        ))
    } else {
        CollectionGridPresentationSources::Oversized(identity)
    };
    Ok(CollectionGridPreparedThumbnailDelivery {
        presentation,
        live: prepare_collection_grid_live_thumbnail_sources(sources, cancel)?,
    })
}

/// Both cold prepare and retained-source preflight build the install map off the UI thread.
pub(in crate::app) fn prepare_collection_grid_live_thumbnail_sources(
    mut sources: CollectionGridThumbnailSources,
    cancel: &AtomicBool,
) -> Result<CollectionGridLiveThumbnailSources, CollectionPrepareError> {
    let mut folder_pin_cache = std::collections::HashMap::new();
    for (seed, webp) in sources.video_folder_pin_seeds.iter() {
        if cancel.load(Ordering::Acquire) {
            return Err(CollectionPrepareError::Cancelled);
        }
        let Some(webp) = webp else { continue };
        folder_pin_cache.insert(
            seed.cache_key.clone(),
            crate::catalog::CacheEntry {
                auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                cover: crate::cover_identity::CoverIdentity::Page(
                    crate::adjustment_db::normalize_path(&seed.video_path),
                ),
                mtime: seed.mtime,
                file_size: seed.file_size,
                jpeg_data: webp.clone(),
                source_dims: None,
                layout_dims: None,
                folder_provenance: Some(crate::catalog::FolderThumbProvenance::Seeded),
                selection_proof: None,
            },
        );
    }
    // The UI installs only the derived map. Drop the live raw seeds on this worker; retained
    // presentations keep their own Arc, while oversized blobs must not be freed on the UI.
    sources.video_folder_pin_seeds = Arc::new(Vec::new());
    Ok(CollectionGridLiveThumbnailSources {
        sources,
        folder_pin_cache,
    })
}

pub(in crate::app) fn prepare_collection_grid_install(
    snapshot: &crate::collection_store::CollectionSnapshot,
    display_order: &crate::settings::GridDisplayOrder,
    settings: &crate::settings::Settings,
    cancel: &AtomicBool,
    auto_aspect_client: Option<&crate::auto_aspect_cache::CollectionAutoAspectCacheClient>,
    pin_stamp: Option<crate::video_pins::VideoPinMutationStamp>,
    folder_pin_stamp: Option<crate::folder_thumb_pins::FolderPinMutationStamp>,
    thumbnail_source_epoch: u64,
    page_edit_availability: super::page_edit_snapshot::PageEditAvailability,
    page_edit_revision: u64,
) -> Result<CollectionGridPreparedInstall, CollectionPrepareError> {
    let perf_start = crate::perf::is_enabled().then(Instant::now);
    let classify_start = crate::perf::is_enabled().then(Instant::now);
    let classified = prepare_collection_snapshot(snapshot, display_order, cancel, |_, _| {});
    collection_prepare_stage_event(
        snapshot,
        "classify",
        classify_start,
        snapshot.entries.len(),
        0,
        &classified,
    );
    let mut archive_projection = crate::archive_visibility::ArchiveVisibilityProjection::new(
        &settings.file_type_visibility,
        cancel,
    );
    let mut classified = classified?;
    let projected_entries: Vec<_> = classified
        .entries
        .iter()
        .filter(|entry| archive_projection.allows_item(&entry.item))
        .cloned()
        .collect();
    if cancel.load(Ordering::Acquire) {
        return Err(CollectionPrepareError::Cancelled);
    }
    classified.entries = Arc::from(projected_entries);
    let prepared = project_collection_display_snapshot(classified, &settings.file_type_visibility);
    let videos = prepared
        .entries
        .iter()
        .filter_map(|entry| match &entry.item {
            GridItem::Video(path) | GridItem::Audio(path) => Some(path.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let sidecar_start = crate::perf::is_enabled().then(Instant::now);
    let sidecars =
        super::folder_scan::discover_aggregate_video_sidecars_while(settings, &videos, 64, || {
            !cancel.load(Ordering::Acquire)
        });
    if let Some(start) = sidecar_start {
        collection_prepare_stage_event(
            snapshot,
            "sidecar_scan",
            Some(start),
            videos.len(),
            sidecars.as_ref().map_or(0, |value| value.scanned_parents),
            &sidecars.as_ref().ok_or(CollectionPrepareError::Cancelled),
        );
    }
    let Some(sidecars) = sidecars else {
        return Err(CollectionPrepareError::Cancelled);
    };
    if sidecars.skipped_parents > 0 {
        crate::log!(
            "collection grid: aggregate sidecar parent scan capped limit=64 scanned={} skipped_parents={}",
            sidecars.scanned_parents,
            sidecars.skipped_parents,
        );
    }
    for (parent, error) in sidecars.scan_errors {
        crate::log!(
            "collection grid: aggregate sidecar scan failed parent={} error={error}",
            parent.display()
        );
    }
    if cancel.load(Ordering::Acquire) {
        return Err(CollectionPrepareError::Cancelled);
    }
    let edit_items = prepared
        .entries
        .iter()
        .map(|entry| entry.item.clone())
        .collect::<Vec<_>>();
    let page_edits = super::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
        &edit_items,
        page_edit_availability,
        cancel,
    )
    .map_err(CollectionPrepareError::Io)?
    .ok_or(CollectionPrepareError::Cancelled)?;
    let page_edits = (page_edits.snapshot, page_edits.projection);
    let retained_page_edits = Some(Arc::new(page_edits.0.clone()));
    let pin_start = crate::perf::is_enabled().then(Instant::now);
    let pin_db =
        crate::video_pins::VideoPinDb::open_readonly(&crate::video_pins::VideoPinDb::db_path());
    let folder_pin_db = crate::folder_thumb_pins::FolderThumbPinDb::open_readonly(
        &crate::folder_thumb_pins::FolderThumbPinDb::db_path(),
    )
    .ok();
    let folder_pin_map = folder_pin_db
        .as_ref()
        .map(|db| db.lookup_many(edit_items.iter().filter_map(GridItem::container_path)))
        .unwrap_or_default();
    let mut video_folder_pin_seeds = super::smart_folder::prepare_video_folder_pin_seeds(
        &edit_items,
        &folder_pin_map,
        folder_pin_db.as_ref(),
        settings.folder_thumb_sort,
        settings.folder_thumb_depth,
        pin_db.as_ref().ok(),
        cancel,
    );
    // Match the aggregate catalog writer: invalid WebP must never become a cache hit.
    for (_, webp) in &mut video_folder_pin_seeds {
        if webp
            .as_ref()
            .is_some_and(|bytes| crate::catalog::decode_thumb_dims(bytes).is_none())
        {
            *webp = None;
        }
    }
    let pin_db_available = pin_db.is_ok();
    let video_pin_blobs = pin_db
        .ok()
        .map(|db| db.lookup_webps_many(videos.iter()))
        .unwrap_or_default();
    if let Some(start) = pin_start {
        crate::perf_event!(
            "collection",
            "prepare",
            seq = 0,
            {
                "collection_id": snapshot.collection_id().as_uuid(),
                "revision": snapshot.revision(),
                "stage": "pin_db",
                "entries": videos.len(),
                "ms": start.elapsed().as_secs_f64() * 1000.0,
                "outcome": if pin_db_available { crate::safe_format!("ok") } else { crate::safe_format!("fallback") },
            },
        );
    }
    if cancel.load(Ordering::Acquire) {
        return Err(CollectionPrepareError::Cancelled);
    }
    let identity_start = crate::perf::is_enabled().then(Instant::now);
    let thumbnail_sources = prepare_collection_grid_thumbnail_sources(
        CollectionGridThumbnailSources {
            cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::from_settings(
                settings,
            ),
            video_sidecars: sidecars.by_video_path,
            video_pin_blobs: Arc::new(video_pin_blobs),
            folder_pin_map,
            video_folder_pin_seeds: Arc::new(video_folder_pin_seeds),
        },
        cancel,
    );
    collection_prepare_stage_event(
        snapshot,
        "identity",
        identity_start,
        videos.len(),
        0,
        &thumbnail_sources,
    );
    let thumbnail_sources = thumbnail_sources?;
    let auto_aspect_lookup = auto_aspect_client.and_then(|client| {
        client.get_bounded(
            snapshot.collection_id(),
            cancel,
            std::time::Duration::from_millis(100),
        )
    });
    if cancel.load(Ordering::Acquire) {
        return Err(CollectionPrepareError::Cancelled);
    }
    if let Some(start) = perf_start {
        crate::perf_event!(
            "collection",
            "prepare",
            seq = 0,
            {
                "collection_id": snapshot.collection_id().as_uuid(),
                "revision": snapshot.revision(),
                "entries": snapshot.entries.len(),
                "videos": videos.len(),
                "ms": start.elapsed().as_secs_f64() * 1000.0,
                "outcome": crate::safe_format!("ok"),
            },
        );
    }
    let page_identity_index =
        prepare_collection_page_identity_index(&prepared, settings.file_type_visibility.clone());
    Ok(CollectionGridPreparedInstall {
        page_identity_index,
        prepared,
        page_edits: Some(page_edits),
        retained_page_edits,
        page_edit_revision,
        thumbnail_sources,
        auto_aspect_lookup,
        reuse_key: CollectionGridPrepareReuseKey::new(
            snapshot.collection_id(),
            snapshot.revision(),
            settings,
            pin_stamp,
            folder_pin_stamp,
            thumbnail_source_epoch,
        ),
    })
}

/// Prepared on the same worker, from the final projected order used by every binding.
pub(in crate::app) fn prepare_collection_page_identity_index(
    prepared: &CollectionPreparedSnapshot,
    policy: crate::file_type_visibility::FileTypeVisibility,
) -> Arc<super::file_type_resume::PreparedPageIdentityIndex> {
    let items: Vec<_> = prepared
        .entries
        .iter()
        .map(|entry| entry.item.clone())
        .collect();
    Arc::new(super::file_type_resume::PreparedPageIdentityIndex::prepare(
        &items, None, policy,
    ))
}

/// Display-only projection after source resolution. Export/backup preparation keeps the full
/// classified snapshot; every display binding and thumbnail consumer sees this same row set.
pub(crate) fn project_collection_display_snapshot(
    mut prepared: CollectionPreparedSnapshot,
    visibility: &crate::file_type_visibility::FileTypeVisibility,
) -> CollectionPreparedSnapshot {
    if visibility.is_all_visible() {
        return prepared;
    }
    let entries = prepared
        .entries
        .iter()
        .filter(|entry| visibility.allows_grid_item(&entry.item))
        .cloned()
        .collect::<Vec<_>>();
    prepared.auto_aspect_eligible_total = entries
        .iter()
        .filter(|entry| {
            !matches!(
                entry.item,
                GridItem::CollectionPlaceholder { .. } | GridItem::Audio(_)
            )
        })
        .count();
    prepared.entries = Arc::from(entries);
    prepared
}

fn collection_prepare_stage_event<T>(
    snapshot: &crate::collection_store::CollectionSnapshot,
    stage: &'static str,
    start: Option<Instant>,
    entries: usize,
    parents: usize,
    result: &Result<T, CollectionPrepareError>,
) {
    let Some(start) = start else { return };
    crate::perf_event!(
        "collection",
        "prepare",
        seq = 0,
        {
            "collection_id": snapshot.collection_id().as_uuid(),
            "revision": snapshot.revision(),
            "stage": stage,
            "entries": entries,
            "parents": parents,
            "ms": start.elapsed().as_secs_f64() * 1000.0,
            "outcome": match result {
                    Ok(_) => crate::safe_format!("ok"),
                    Err(CollectionPrepareError::Cancelled) => crate::safe_format!("cancelled"),
                    Err(_) => crate::safe_format!("error"),
                },
        },
    );
}

impl App {
    pub(crate) fn collection_registered_total(&self) -> Option<usize> {
        let session = self.top_level_grid_view.collection_session()?;
        if !matches!(session.position, CollectionGridPosition::Root) {
            return None;
        }
        session
            .load
            .installed()
            .map(|prepared| prepared.registered_total)
    }

    pub(crate) fn collection_grid_context_id(&self) -> ViewerContextId {
        self.projected_viewer_context_id()
    }

    pub(crate) fn show_collection_jump_feedback_in_origin(
        &mut self,
        origin: &CollectionGridPhysicalLoadOwner,
        message: String,
    ) {
        let origin_context = origin.stamp.context_id;
        if self.collection_grid_context_id() == origin_context {
            self.show_feedback_warning(message);
            return;
        }
        if self
            .with_viewer_context(origin_context, |app| app.show_feedback_warning(message))
            .is_err()
        {
            crate::log!(
                "collection physical jump feedback dropped because origin context is gone context_id={}",
                origin_context.serial()
            );
        }
    }

    fn collection_grid_stamp(&self) -> Option<CollectionGridRequestStamp> {
        let TopLevelGridSurface::Collection(identity) = self.top_level_grid_view.surface() else {
            return None;
        };
        Some(CollectionGridRequestStamp {
            context_id: self.collection_grid_context_id(),
            surface_generation: self.top_level_grid_view.generation(),
            collection_id: identity.collection_id,
        })
    }

    fn collection_grid_stamp_is_current(&self, stamp: CollectionGridRequestStamp) -> bool {
        self.collection_grid_stamp() == Some(stamp)
    }

    pub(crate) fn collection_grid_request_stamp_is_current(
        &self,
        stamp: CollectionGridRequestStamp,
    ) -> bool {
        collection_grid_request_stamp_matches(
            self.collection_grid_context_id(),
            &self.top_level_grid_view,
            self.items_generation,
            stamp,
        )
    }

    /// Validate in the origin's residence without mounting it or consuming any pending updates.
    pub(crate) fn collection_grid_origin_stamp_is_current(
        &self,
        stamp: CollectionGridRequestStamp,
    ) -> bool {
        #[cfg(windows)]
        {
            self.with_viewer_context_ref(stamp.context_id, |context| {
                context.collection_grid_request_stamp_is_current(stamp.context_id, stamp)
            })
            .unwrap_or(false)
        }
        #[cfg(not(windows))]
        self.collection_grid_request_stamp_is_current(stamp)
    }

    pub(crate) fn collection_grid_content_target(
        &self,
    ) -> Result<CollectionGridContentTarget, &'static str> {
        let Some(stamp) = self.collection_grid_stamp() else {
            return Err("現在の一覧はコレクション直下ではありません");
        };
        let Some(session) = self.top_level_grid_view.collection_session() else {
            return Err("コレクション一覧を更新中です");
        };
        if !matches!(session.position, CollectionGridPosition::Root)
            || session.installed_items_generation != Some(self.items_generation)
        {
            return Err("コレクション直下を開くと使用できます");
        }
        let Some(prepared) = session.prepared() else {
            return Err("コレクション一覧を更新中です");
        };
        if prepared.collection_revision != session.accepted_revision
            || prepared.entries.len() != self.items.len()
        {
            return Err("コレクション一覧を更新中です");
        }
        let selected_entry_id = self
            .selected
            .and_then(|index| prepared.entries.get(index))
            .map(|entry| entry.entry_id);
        Ok(CollectionGridContentTarget {
            stamp,
            expected_revision: prepared.collection_revision,
            selected_entry_id,
        })
    }

    pub(crate) fn collection_grid_root_order(
        &self,
    ) -> Option<Result<CollectionGridOrderTarget, GridSortLockReason>> {
        let session = self.top_level_grid_view.collection_session()?;
        if !matches!(session.position, CollectionGridPosition::Root) {
            return None;
        }
        match session.load {
            CollectionGridLoadState::Deleted { .. } => {
                return Some(Err(GridSortLockReason::CollectionDeleted));
            }
            CollectionGridLoadState::Failed { .. } => {
                return Some(Err(GridSortLockReason::CollectionFailed));
            }
            _ => {}
        }
        if self.collection_grid_refresh_waits_for_viewer() {
            return Some(Err(GridSortLockReason::CollectionViewerDeferred));
        }
        if !matches!(
            session.load,
            CollectionGridLoadState::Ready(_) | CollectionGridLoadState::Empty(_)
        ) {
            return Some(Err(GridSortLockReason::CollectionLoading));
        }
        if session.wanted_revision > session.accepted_revision {
            return Some(Err(GridSortLockReason::CollectionStale));
        }
        let content = match self.collection_grid_content_target() {
            Ok(target) => target,
            Err(_) => return Some(Err(GridSortLockReason::CollectionStale)),
        };
        let Some(prepared) = session.prepared() else {
            return Some(Err(GridSortLockReason::CollectionStale));
        };
        if prepared.collection_id != content.stamp.collection_id {
            return Some(Err(GridSortLockReason::CollectionStale));
        }
        Some(Ok(CollectionGridOrderTarget {
            content,
            mode: prepared.order_mode,
            standard_sort: prepared.standard_sort,
        }))
    }

    pub(crate) fn collection_grid_missing_removal(&self) -> CollectionMissingRemovalAvailability {
        let order = match self.collection_grid_root_order() {
            None => return CollectionMissingRemovalAvailability::NotOffered,
            Some(Err(reason)) => {
                return CollectionMissingRemovalAvailability::Unavailable {
                    count: None,
                    reason: reason.tooltip(),
                };
            }
            Some(Ok(order)) => order,
        };
        // Count only the exact installed preparation proven current by root_order.
        let prepared = self
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .prepared()
            .unwrap();
        let count = prepared.removable_missing.len();
        if !self.grid_item_input_allowed() {
            return CollectionMissingRemovalAvailability::Unavailable {
                count: Some(count),
                reason: "処理中…",
            };
        }
        if !self.collection_ui_missing_removal_editable() {
            return CollectionMissingRemovalAvailability::Unavailable {
                count: Some(count),
                reason: "コレクションを現在編集できません",
            };
        }
        if count == 0 {
            return CollectionMissingRemovalAvailability::Unavailable {
                count: Some(0),
                reason: "見つからない項目はありません",
            };
        }
        CollectionMissingRemovalAvailability::Ready {
            target: order.content,
            entries: Arc::clone(&prepared.removable_missing),
        }
    }

    /// すべての UI / ring のコレクション順要求を同じ no-op・lock 規則へ通す。
    pub(crate) fn request_collection_grid_set_order(
        &mut self,
        captured: CollectionGridOrderTarget,
        mode: CollectionOrderMode,
        sort: crate::settings::SortOrder,
        route: CollectionGridSetOrderRoute,
    ) -> bool {
        match self.resolve_collection_grid_set_order(captured, mode, sort, route) {
            CollectionGridSetOrderResolution::NoOp => false,
            CollectionGridSetOrderResolution::LocalHeaderReset => {
                self.reset_details_sort_to_toolbar();
                true
            }
            CollectionGridSetOrderResolution::Mutation(intent) => {
                self.start_collection_grid_content_action(
                    intent.content,
                    crate::ui_dialogs::collections::CollectionGridSnapshotAction::SetOrder(intent),
                );
                true
            }
        }
    }

    fn resolve_collection_grid_set_order(
        &self,
        captured: CollectionGridOrderTarget,
        mode: CollectionOrderMode,
        sort: crate::settings::SortOrder,
        route: CollectionGridSetOrderRoute,
    ) -> CollectionGridSetOrderResolution {
        let Some(Ok(current)) = self.collection_grid_root_order() else {
            return CollectionGridSetOrderResolution::NoOp;
        };
        if current.content.stamp != captured.content.stamp
            || current.content.expected_revision != captured.content.expected_revision
        {
            return CollectionGridSetOrderResolution::NoOp;
        }
        if matches!(route, CollectionGridSetOrderRoute::StandardControl)
            && self.grid_sort_lock_reason().is_some()
        {
            return CollectionGridSetOrderResolution::NoOp;
        }

        let same_order = current.mode == mode
            && (mode != CollectionOrderMode::Standard || current.standard_sort == sort);
        if same_order
            && mode == CollectionOrderMode::Standard
            && matches!(route, CollectionGridSetOrderRoute::CollectionMenu)
            && self.details_header_sort_active()
        {
            return CollectionGridSetOrderResolution::LocalHeaderReset;
        }
        if same_order && mode != CollectionOrderMode::Shuffle {
            return CollectionGridSetOrderResolution::NoOp;
        }

        CollectionGridSetOrderResolution::Mutation(CollectionGridSetOrderIntent {
            content: captured.content,
            mode,
            sort,
        })
    }

    pub(crate) fn apply_collection_grid_remove_success(
        &mut self,
        stamp: CollectionGridRequestStamp,
        removed: &[CollectionEntryId],
    ) {
        #[cfg(windows)]
        if stamp.context_id != self.projected_viewer_context_id() {
            let _ = self.with_viewer_context(stamp.context_id, |owner| {
                owner.apply_collection_grid_remove_success_in_current_context(stamp, removed);
            });
            return;
        }
        self.apply_collection_grid_remove_success_in_current_context(stamp, removed);
    }

    fn apply_collection_grid_remove_success_in_current_context(
        &mut self,
        stamp: CollectionGridRequestStamp,
        removed: &[CollectionEntryId],
    ) {
        if !self.collection_grid_stamp_is_current(stamp) {
            return;
        }
        let Some(session) = self.top_level_grid_view.collection_session() else {
            return;
        };
        if !matches!(session.position, CollectionGridPosition::Root)
            || session.installed_items_generation != Some(self.items_generation)
        {
            return;
        }
        let Some(prepared) = session.prepared() else {
            return;
        };
        let removed: std::collections::HashSet<_> = removed.iter().copied().collect();
        let removed_indices = prepared
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| removed.contains(&entry.entry_id).then_some(index))
            .collect::<std::collections::HashSet<_>>();
        self.checked
            .retain(|index| !removed_indices.contains(index));
        if self
            .selected
            .is_some_and(|index| removed_indices.contains(&index))
        {
            self.move_grid_cursor(None, crate::app::GridCursorIntent::Automatic);
        }
    }

    fn invalidate_current_collection_grid_sources(
        &mut self,
        scopes: &[crate::delete_worker::DeleteSourceScope],
    ) {
        let Some(session) = self.top_level_grid_view.collection_session_mut() else {
            return;
        };
        let affected = session.prepared().is_some_and(|prepared| {
            prepared.entries.iter().any(|entry| {
                scopes
                    .iter()
                    .any(|scope| source_scope_contains(scope, &entry.source_path))
            })
        });
        if affected {
            // accepted_revision remains the actor revision. Clearing the filesystem preparation
            // makes the next mounted poll request the same logical snapshot and reclassify it.
            session.cancel_pending();
            session.installed_items_generation = None;
        }
    }

    pub(crate) fn invalidate_collection_grid_sources(
        &mut self,
        scopes: &[crate::delete_worker::DeleteSourceScope],
    ) {
        if scopes.is_empty() {
            return;
        }
        #[cfg(windows)]
        {
            let ids = self.viewer_context_ids();
            for id in ids {
                let _ = self.with_viewer_context(id, |app| {
                    app.invalidate_current_collection_grid_sources(scopes);
                });
            }
        }
        #[cfg(not(windows))]
        self.invalidate_current_collection_grid_sources(scopes);
    }

    fn invalidate_current_collection_thumbnail_presentation(
        &mut self,
    ) -> Option<Arc<CollectionGridInstalledPresentation>> {
        self.top_level_grid_view
            .collection_session_mut()?
            .invalidate_thumbnail_presentation()
    }

    /// Import and content restore write through separate SQLite connections, so
    /// the UI-owned pin DB mutation stamps cannot observe the commit.  Move
    /// every context to a presentation-only retry and bind future preparation to
    /// this app-global epoch.  Item bindings, root/child position and navigation
    /// ownership stay intact.
    pub(crate) fn advance_collection_thumbnail_source_epoch_for_pin_commit(
        &mut self,
        committed_thumbnail_pin_changes: usize,
        source: &str,
    ) {
        if committed_thumbnail_pin_changes == 0 {
            return;
        }
        self.collection_thumbnail_source_epoch =
            self.collection_thumbnail_source_epoch.wrapping_add(1);
        let mut retired = Vec::<super::smart_folder::RetiredSmartFolderPayload>::new();
        let mut invalidated_contexts = 0usize;
        #[cfg(windows)]
        {
            for id in self.viewer_context_ids() {
                if let Ok(Some(presentation)) = self.with_viewer_context(id, |app| {
                    app.invalidate_current_collection_thumbnail_presentation()
                }) {
                    invalidated_contexts = invalidated_contexts.saturating_add(1);
                    retired.push(Box::new(presentation));
                }
            }
        }
        #[cfg(not(windows))]
        if let Some(presentation) = self.invalidate_current_collection_thumbnail_presentation() {
            invalidated_contexts = 1;
            retired.push(Box::new(presentation));
        }
        self.retire_smart_folder_payloads(retired);
        crate::log!(
            "{source}: collection thumbnail sources invalidated changes={} epoch={} contexts={invalidated_contexts}",
            committed_thumbnail_pin_changes,
            self.collection_thumbnail_source_epoch,
        );
        if crate::perf::is_enabled() {
            crate::perf_event!(
                source,
                "collection_thumbnail_sources_invalidated",
                seq = 0,
                {
                    "changes": committed_thumbnail_pin_changes as u64,
                    "epoch": self.collection_thumbnail_source_epoch,
                    "contexts": invalidated_contexts as u64,
                },
            );
        }
    }

    /// Resolves a context-menu cell/checked selection through the currently installed immutable
    /// binding. A stale generation or a child physical view yields no target rather than mapping
    /// indices through another surface's items.
    #[cfg(test)]
    pub(crate) fn collection_grid_remove_target(
        &self,
        item_index: Option<usize>,
        has_checked: bool,
    ) -> Option<CollectionGridRemoveTarget> {
        match self.collection_root_delete_resolution(item_index, has_checked) {
            CollectionRootDeleteResolution::Ready(target) => Some(target),
            CollectionRootDeleteResolution::Unavailable(_)
            | CollectionRootDeleteResolution::NotCollectionRoot => None,
        }
    }

    pub(crate) fn collection_root_delete_resolution(
        &self,
        item_index: Option<usize>,
        has_checked: bool,
    ) -> CollectionRootDeleteResolution {
        let TopLevelGridSurface::Collection(_) = self.top_level_grid_view.surface() else {
            return CollectionRootDeleteResolution::NotCollectionRoot;
        };
        let Some(session) = self.top_level_grid_view.collection_session() else {
            return CollectionRootDeleteResolution::Unavailable(
                "コレクション一覧を更新中のため、登録解除できません",
            );
        };
        if !matches!(session.position, CollectionGridPosition::Root) {
            return CollectionRootDeleteResolution::NotCollectionRoot;
        }
        let Some(stamp) = self.collection_grid_stamp() else {
            return CollectionRootDeleteResolution::Unavailable(
                "コレクション一覧を更新中のため、登録解除できません",
            );
        };
        if !matches!(session.position, CollectionGridPosition::Root)
            || session.installed_items_generation != Some(self.items_generation)
        {
            return CollectionRootDeleteResolution::Unavailable(
                "コレクション一覧を更新中のため、登録解除できません",
            );
        }
        let Some(prepared) = session.prepared() else {
            return CollectionRootDeleteResolution::Unavailable(
                "コレクション一覧を更新中のため、登録解除できません",
            );
        };
        if prepared.collection_revision != session.accepted_revision
            || prepared.entries.len() != self.items.len()
        {
            return CollectionRootDeleteResolution::Unavailable(
                "コレクション一覧を更新中のため、登録解除できません",
            );
        }
        let mut indices: Vec<usize> = if has_checked {
            self.checked.iter().copied().collect()
        } else {
            let Some(item_index) = item_index else {
                return CollectionRootDeleteResolution::Unavailable(
                    "登録解除する項目を選択してください",
                );
            };
            vec![item_index]
        };
        indices.sort_unstable();
        indices.dedup();
        if indices.is_empty() {
            return CollectionRootDeleteResolution::Unavailable(
                "登録解除する項目を選択してください",
            );
        }
        let Some(entry_ids) = indices
            .into_iter()
            .map(|index| prepared.entries.get(index).map(|entry| entry.entry_id))
            .collect::<Option<Vec<_>>>()
        else {
            return CollectionRootDeleteResolution::Unavailable(
                "コレクション一覧を更新中のため、登録解除できません",
            );
        };
        CollectionRootDeleteResolution::Ready(CollectionGridRemoveTarget {
            stamp,
            expected_revision: prepared.collection_revision,
            entry_ids,
        })
    }

    pub(crate) fn collection_grid_restore_snapshot(&self) -> Option<TopLevelGridRestore> {
        let session = self.top_level_grid_view.collection_session()?;
        let viewport_anchor = match &session.position {
            CollectionGridPosition::Root => session
                .installed_items_generation
                .filter(|generation| *generation == self.items_generation)
                .and_then(|_| self.selected)
                .and_then(|index| session.prepared()?.entries.get(index))
                .map(|entry| CollectionGridViewportAnchor {
                    entry_id: entry.entry_id,
                    source_key: entry.source_key.clone(),
                })
                .or_else(|| session.restore_anchor.clone()),
            CollectionGridPosition::PhysicalSource {
                entry_id,
                source_key,
                ..
            } => Some(CollectionGridViewportAnchor {
                entry_id: *entry_id,
                source_key: source_key.clone(),
            }),
        };
        Some(TopLevelGridRestore::Collection(CollectionGridRestore {
            identity: session.identity,
            revision_at_open: session.accepted_revision.max(session.wanted_revision),
            viewport_anchor,
            return_to: self
                .top_level_grid_view
                .return_origin()
                .cloned()
                .map(Box::new),
        }))
    }

    /// The visible location is distinct from its Collection root return. A deleted definition
    /// leaves the physical rows visible, but that path is now an ordinary physical location.
    pub(crate) fn collection_grid_current_restore_snapshot(&self) -> Option<TopLevelGridRestore> {
        let session = self.top_level_grid_view.collection_session()?;
        let CollectionGridPosition::PhysicalSource { path, .. } = &session.position else {
            return self.collection_grid_restore_snapshot();
        };
        let visible_path = self.effective_folder()?;
        if matches!(session.load, CollectionGridLoadState::Deleted { .. }) {
            return Some(TopLevelGridRestore::Folder(visible_path));
        }
        let TopLevelGridRestore::Collection(root) = self.collection_grid_restore_snapshot()? else {
            return None;
        };
        Some(TopLevelGridRestore::CollectionPhysical(
            CollectionGridPhysicalRestore {
                root,
                root_source_path: path.clone(),
                visible_path,
            },
        ))
    }

    #[cfg(test)]
    pub(crate) fn collection_grid_parent_nav(&self) -> Option<crate::ui_main::AddressBarNav> {
        self.collection_grid_parent_navigation().map(|(nav, _)| nav)
    }

    /// Resolve the destination and child selection together for every parent/close entry point.
    /// Descendants keep the mounted Collection owner; only its registered source returns to root.
    pub(crate) fn collection_grid_parent_navigation(
        &self,
    ) -> Option<(crate::ui_main::AddressBarNav, Option<String>)> {
        let session = self.top_level_grid_view.collection_session()?;
        if matches!(session.load, CollectionGridLoadState::Deleted { .. }) {
            return None;
        }
        let CollectionGridPosition::PhysicalSource {
            entry_id,
            source_key,
            path,
        } = &session.position
        else {
            return None;
        };
        if let Some(current) = self.effective_folder()
            && crate::path_key::physical_path_is_strict_descendant(&current, path)
        {
            let parent = current.parent()?.to_path_buf();
            let owner =
                self.collection_grid_physical_load_owner(self.selected.unwrap_or(0), &parent)?;
            return Some((
                crate::ui_main::AddressBarNav::CollectionSource {
                    path: parent,
                    owner,
                    restore_intent: super::StartupListIntent::ExplicitList,
                },
                current
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_owned),
            ));
        }
        Some((
            crate::ui_main::AddressBarNav::Collection(CollectionGridRestore {
                identity: session.identity,
                revision_at_open: session.accepted_revision.max(session.wanted_revision),
                viewport_anchor: Some(CollectionGridViewportAnchor {
                    entry_id: *entry_id,
                    source_key: source_key.clone(),
                }),
                return_to: self
                    .top_level_grid_view
                    .return_origin()
                    .cloned()
                    .map(Box::new),
            }),
            None,
        ))
    }

    /// Captures the stable collection origin before a physical container begins loading. Leaf
    /// media remain at the collection root and use the same immutable item binding in fullscreen.
    pub(crate) fn collection_grid_source_anchor(
        &self,
        index: usize,
        path: &std::path::Path,
    ) -> Option<CollectionGridViewportAnchor> {
        let generation = self.items_generation;
        self.top_level_grid_view
            .collection_session()
            .filter(|session| {
                matches!(session.position, CollectionGridPosition::Root)
                    && session.installed_items_generation == Some(generation)
            })
            .and_then(CollectionGridSession::prepared)
            .and_then(|prepared| prepared.entries.get(index))
            .filter(|entry| crate::folder_tree::path_eq(&entry.source_path, path))
            .map(|entry| CollectionGridViewportAnchor {
                entry_id: entry.entry_id,
                source_key: entry.source_key.clone(),
            })
    }

    /// Captures the complete owner for an asynchronous archive probe/conversion initiated by a
    /// collection cell. A later completion may mutate the collection position only while this
    /// exact context, surface generation, collection, and revision pair is still current.
    pub(crate) fn collection_grid_source_open_owner(
        &self,
        index: usize,
        path: &std::path::Path,
    ) -> Option<CollectionGridSourceOpenOwner> {
        Some(CollectionGridSourceOpenOwner {
            physical: self.collection_grid_physical_load_owner(index, path)?,
        })
    }

    /// Capture the exact collection-owned physical load represented by a grid item.
    ///
    /// At the root the item must still be the immutable prepared entry selected by `index`.
    /// Inside a physical source the root anchor remains stable while `target_path` identifies the
    /// descendant requested by this one interaction. Callers must carry the returned owner through
    /// scan/conversion and may not reconstruct it from the later selection.
    pub(crate) fn collection_grid_physical_load_owner(
        &self,
        index: usize,
        target_path: &std::path::Path,
    ) -> Option<CollectionGridPhysicalLoadOwner> {
        let stamp = self.collection_grid_stamp()?;
        let session = self.top_level_grid_view.collection_session()?;
        if matches!(session.load, CollectionGridLoadState::Deleted { .. }) {
            return None;
        }
        match &session.position {
            CollectionGridPosition::Root => {
                let anchor = self.collection_grid_source_anchor(index, target_path)?;
                Some(CollectionGridPhysicalLoadOwner {
                    stamp,
                    accepted_revision: session.accepted_revision,
                    wanted_revision: session.wanted_revision,
                    anchor,
                    root_source_path: target_path.to_path_buf(),
                    target_path: target_path.to_path_buf(),
                    origin: CollectionGridPhysicalLoadOrigin::Root {
                        items_generation: self.items_generation,
                    },
                    intent: CollectionGridPhysicalLoadIntent::Explicit,
                })
            }
            CollectionGridPosition::PhysicalSource {
                entry_id,
                source_key,
                path,
            } => Some(CollectionGridPhysicalLoadOwner {
                stamp,
                accepted_revision: session.accepted_revision,
                wanted_revision: session.wanted_revision,
                anchor: CollectionGridViewportAnchor {
                    entry_id: *entry_id,
                    source_key: source_key.clone(),
                },
                root_source_path: path.clone(),
                target_path: target_path.to_path_buf(),
                origin: CollectionGridPhysicalLoadOrigin::PhysicalSource {
                    current_path: self.effective_folder()?,
                },
                intent: CollectionGridPhysicalLoadIntent::Explicit,
            }),
        }
    }

    pub(crate) fn collection_grid_playback_physical_load_owner(
        &self,
        index: usize,
        target_path: &std::path::Path,
    ) -> Option<CollectionGridPhysicalLoadOwner> {
        let mut owner = self.collection_grid_physical_load_owner(index, target_path)?;
        owner.intent = CollectionGridPhysicalLoadIntent::Playback;
        Some(owner)
    }

    /// Capture a collection-owned in-place reload. Only a mounted physical descendant can own
    /// this route; root materialization has its own actor/prepare lifecycle.
    pub(crate) fn collection_grid_physical_reload_owner(
        &self,
        target_path: &std::path::Path,
    ) -> Option<CollectionGridPhysicalLoadOwner> {
        self.collection_grid_physical_load_owner(self.selected.unwrap_or(0), target_path)
            .filter(|owner| {
                matches!(
                    owner.origin,
                    CollectionGridPhysicalLoadOrigin::PhysicalSource { .. }
                )
            })
    }

    /// Enter and pointer activation share the main-grid container admission effects.
    /// Callers retain their input guards, stack/detached-book routing and pointer-only drill-in.
    /// Folder and ZIP/PDF effects stay with their navigation and commit at visible adoption.
    pub(crate) fn accept_grid_container_open(
        &mut self,
        ctx: &egui::Context,
        index: usize,
    ) -> Option<crate::ui_main::AddressBarNav> {
        self.accept_grid_container_open_with_admission(ctx, index).0
    }

    pub(crate) fn accept_grid_container_open_with_admission(
        &mut self,
        ctx: &egui::Context,
        index: usize,
    ) -> (
        Option<crate::ui_main::AddressBarNav>,
        super::ActionAdmission,
    ) {
        let path = match self.items.get(index) {
            Some(GridItem::Folder(path) | GridItem::ZipFile(path) | GridItem::PdfFile(path)) => {
                path.clone()
            }
            _ => return (None, super::ActionAdmission::Rejected),
        };
        #[cfg(test)]
        GRID_CONTAINER_OPEN_ACCEPT_COUNT.with(|count| count.set(count.get() + 1));
        let auto_fullscreen = self.should_auto_fullscreen_grid_container(index);
        #[cfg(windows)]
        if auto_fullscreen && !self.park_active_detached_context_for_new_grid_open(ctx, index) {
            return (None, super::ActionAdmission::Rejected);
        }
        let route = self.begin_smart_grid_container_navigation_with_admission(
            index,
            path.clone(),
            auto_fullscreen,
            super::StartupListIntent::container_open(auto_fullscreen),
        );
        if route.handled {
            return (None, route.admission);
        }
        (
            Some(self.grid_physical_navigation(index, path, auto_fullscreen)),
            super::ActionAdmission::Accepted,
        )
    }

    /// Capture source-grid decisions without changing the still-visible list.
    /// Folders retain physical facet scope; only ZIP/PDF grid opens suppress facets.
    fn capture_grid_folder_open_effects(
        &mut self,
        index: usize,
        path: &std::path::Path,
        auto_fullscreen: bool,
    ) -> super::GridVirtualOpenEffects {
        super::GridVirtualOpenEffects {
            reading_history_return_from: self
                .capture_reading_history_book_return(path)
                .map(Box::new),
            suppress_rating_filter: false,
            rating_suppression: self
                .capture_rating_filter_suppression_for_opened_container(index)
                .map(Box::new),
            suppress_facet_filter: false,
            auto_fullscreen,
        }
    }

    #[cfg(test)]
    pub(crate) fn take_grid_container_open_accept_count_for_test(&self) -> usize {
        GRID_CONTAINER_OPEN_ACCEPT_COUNT.with(|count| count.replace(0))
    }

    pub(crate) fn grid_physical_navigation(
        &mut self,
        index: usize,
        path: std::path::PathBuf,
        auto_fullscreen: bool,
    ) -> crate::ui_main::AddressBarNav {
        self.capture_main_folder_list_order(index);
        let virtual_container = self.items.get(index).is_some_and(|item| match item {
            GridItem::ZipFile(item_path) | GridItem::PdfFile(item_path) => {
                crate::folder_tree::path_eq(item_path, &path)
            }
            _ => false,
        });
        if virtual_container {
            return crate::ui_main::AddressBarNav::GridVirtual(
                self.capture_grid_virtual_open_intent(index, path, auto_fullscreen),
            );
        }
        let source = match self.collection_grid_physical_load_owner(index, &path) {
            Some(owner) => super::GridVirtualOpenSource::Collection(owner),
            None => match self.rating_view_physical_load_owner(&path) {
                Some(owner) => super::GridVirtualOpenSource::Rating(owner),
                None => super::GridVirtualOpenSource::Direct,
            },
        };
        let effects = self.capture_grid_folder_open_effects(index, &path, auto_fullscreen);
        crate::ui_main::AddressBarNav::GridFolder(super::GridVirtualOpenIntent {
            path,
            source,
            effects,
        })
    }

    pub(super) fn capture_grid_virtual_open_intent(
        &self,
        index: usize,
        path: std::path::PathBuf,
        auto_fullscreen: bool,
    ) -> super::GridVirtualOpenIntent {
        let source = match self.collection_grid_physical_load_owner(index, &path) {
            Some(owner) => super::GridVirtualOpenSource::Collection(owner),
            None => match self.rating_view_physical_load_owner(&path) {
                Some(owner) => super::GridVirtualOpenSource::Rating(owner),
                None => super::GridVirtualOpenSource::Direct,
            },
        };
        super::GridVirtualOpenIntent {
            effects: super::GridVirtualOpenEffects {
                reading_history_return_from: self
                    .capture_reading_history_book_return(&path)
                    .map(Box::new),
                suppress_rating_filter: true,
                rating_suppression: None,
                suppress_facet_filter: self.facet_filter_active(),
                auto_fullscreen,
            },
            path,
            source,
        }
    }

    pub(crate) fn collection_grid_physical_load_owner_is_current(
        &self,
        owner: &CollectionGridPhysicalLoadOwner,
        target_path: &std::path::Path,
    ) -> bool {
        if !crate::folder_tree::path_eq(&owner.target_path, target_path)
            || !self.collection_grid_stamp_is_current(owner.stamp)
        {
            return false;
        }
        let Some(session) = self.top_level_grid_view.collection_session() else {
            return false;
        };
        if matches!(session.load, CollectionGridLoadState::Deleted { .. }) {
            return false;
        }
        if session.accepted_revision != owner.accepted_revision {
            return false;
        }
        match &owner.origin {
            CollectionGridPhysicalLoadOrigin::Root { items_generation } => {
                let root_entry_is_current = session.prepared().is_some_and(|prepared| {
                    prepared.entries.iter().any(|entry| {
                        entry.entry_id == owner.anchor.entry_id
                            && entry.source_key == owner.anchor.source_key
                            && crate::folder_tree::path_eq(
                                &entry.source_path,
                                &owner.root_source_path,
                            )
                    })
                });
                root_entry_is_current
                    && matches!(session.position, CollectionGridPosition::Root)
                    && session.wanted_revision == owner.wanted_revision
                    && session.installed_items_generation == Some(*items_generation)
                    && self.items_generation == *items_generation
                    && (crate::folder_tree::path_eq(&owner.root_source_path, target_path)
                        || (owner
                            .root_source_path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
                            && crate::folder_tree::path_eq(
                                &owner.root_source_path.with_extension("pdf"),
                                target_path,
                            )))
            }
            CollectionGridPhysicalLoadOrigin::PhysicalSource { current_path } => {
                matches!(
                    &session.position,
                    CollectionGridPosition::PhysicalSource {
                        entry_id,
                        source_key,
                        path,
                    } if *entry_id == owner.anchor.entry_id
                        && *source_key == owner.anchor.source_key
                        && crate::folder_tree::path_eq(path, &owner.root_source_path)
                ) && self
                    .effective_folder()
                    .as_deref()
                    .is_some_and(|current| crate::folder_tree::path_eq(current, current_path))
            }
        }
    }

    /// Commit one already-adopted physical load. Root opens advance to PhysicalSource; descendant
    /// loads and same-folder reloads keep the original collection entry as their parent anchor.
    pub(crate) fn commit_collection_grid_physical_load(
        &mut self,
        owner: &CollectionGridPhysicalLoadOwner,
        target_path: &std::path::Path,
    ) -> bool {
        if !self.collection_grid_physical_load_owner_is_current(owner, target_path) {
            return false;
        }
        let root = owner.restore(
            self.top_level_grid_view
                .collection_session()
                .map_or(owner.wanted_revision, |session| session.wanted_revision),
        );
        let from = match &owner.origin {
            CollectionGridPhysicalLoadOrigin::Root { .. } => {
                Some(TopLevelGridRestore::Collection(root.clone()))
            }
            CollectionGridPhysicalLoadOrigin::PhysicalSource { current_path }
                if !crate::folder_tree::path_eq(current_path, target_path) =>
            {
                Some(TopLevelGridRestore::CollectionPhysical(
                    CollectionGridPhysicalRestore {
                        root: root.clone(),
                        root_source_path: owner.root_source_path.clone(),
                        visible_path: current_path.clone(),
                    },
                ))
            }
            CollectionGridPhysicalLoadOrigin::PhysicalSource { .. } => None,
        };
        if let Some(from) =
            from.filter(|_| owner.intent == CollectionGridPhysicalLoadIntent::Explicit)
        {
            self.record_collection_physical_nav_transition(
                from,
                CollectionGridPhysicalRestore {
                    root,
                    root_source_path: owner.root_source_path.clone(),
                    visible_path: target_path.to_path_buf(),
                },
            );
        }
        self.install_collection_grid_physical_load(owner, target_path);
        true
    }

    /// Memory-only tail for a native owner validated before main-list adoption.
    pub(crate) fn install_collection_grid_physical_load(
        &mut self,
        owner: &CollectionGridPhysicalLoadOwner,
        _target_path: &std::path::Path,
    ) {
        if matches!(owner.origin, CollectionGridPhysicalLoadOrigin::Root { .. }) {
            // Root thumbnails are generation-owned presentation work. Once the physical child
            // is adopted, that root is no longer visible, including for ZIP/PDF children whose
            // collection session remains mounted for parent navigation. The shared image pool
            // remains owned by ViewerContextBundle and is intentionally not cancelled here.
            if let Some(session) = self.top_level_grid_view.collection_session_mut()
                && let Some(cancel) = session.video_worker_cancel.take()
            {
                cancel.store(true, Ordering::Release);
            }
            self.commit_collection_grid_source_open(
                owner.anchor.clone(),
                owner.root_source_path.clone(),
            );
        }
    }

    pub(crate) fn collection_grid_source_open_owner_is_current(
        &self,
        owner: &CollectionGridSourceOpenOwner,
        path: &std::path::Path,
    ) -> bool {
        self.collection_grid_physical_load_owner_is_current(&owner.physical, path)
    }

    pub(crate) fn commit_collection_grid_source_open_owned(
        &mut self,
        owner: &CollectionGridSourceOpenOwner,
        path: std::path::PathBuf,
    ) -> bool {
        self.commit_collection_grid_physical_load(&owner.physical, &path)
    }

    /// Infallible presentation install; validation and history belong to the caller's adopter.
    pub(crate) fn install_collection_grid_source_open_owned(
        &mut self,
        owner: &CollectionGridSourceOpenOwner,
        path: std::path::PathBuf,
    ) {
        self.install_collection_grid_physical_load(&owner.physical, &path);
    }

    pub(crate) fn collection_grid_source_open_owner_landed_is_current(
        &self,
        owner: &CollectionGridSourceOpenOwner,
        path: &std::path::Path,
    ) -> bool {
        self.collection_grid_source_open_owner_is_current(owner, path)
    }

    pub(crate) fn commit_collection_grid_source_open(
        &mut self,
        anchor: CollectionGridViewportAnchor,
        path: std::path::PathBuf,
    ) {
        if let Some(session) = self.top_level_grid_view.collection_session_mut() {
            session.restore_anchor = Some(anchor.clone());
            session.position = CollectionGridPosition::PhysicalSource {
                entry_id: anchor.entry_id,
                source_key: anchor.source_key,
                path,
            };
        }
    }

    /// Captures a collection return owner for a new physical viewer context without mutating the
    /// still-mounted collection root. Detached folder/archive classification may finish later, so
    /// the complete owner must travel with that request rather than be reconstructed from App.
    pub(crate) fn collection_grid_restore_for_source(
        &self,
        index: usize,
        path: &std::path::Path,
    ) -> Option<CollectionGridRestore> {
        let anchor = self.collection_grid_source_anchor(index, path)?;
        let session = self.top_level_grid_view.collection_session()?;
        Some(CollectionGridRestore {
            identity: session.identity,
            revision_at_open: session.accepted_revision.max(session.wanted_revision),
            viewport_anchor: Some(anchor),
            return_to: None,
        })
    }

    fn retire_transient_views_for_collection(&mut self) {
        let _ = self.dismiss_snapshot_without_restore();
        if self.favsearch.active {
            self.dismiss_favsearch_without_restore();
        }
        if self.global_search.active {
            self.dismiss_global_search_without_restore();
        }
        if self.tag_view.active {
            self.dismiss_tag_view_without_restore();
        }
        if self.show_search_bar {
            self.show_search_bar = false;
            self.clear_search_draft_on_end(crate::ui_pinned_search::PinnedSearchKind::Local);
            self.search_filter = None;
            self.search_filter_origin_folder = None;
            self.search_has_focus = false;
            self.search_tag_bridge.clear();
            self.cancel_search_pending();
        }
        self.cancel_pending_folder_nav();
    }

    pub(crate) fn collection_root_installed_binding_matches(
        &self,
        collection_id: CollectionId,
    ) -> bool {
        let Some(index) = self.fullscreen_idx else {
            return false;
        };
        let Some(stamp) = self.collection_grid_stamp() else {
            return false;
        };
        let Some(session) = self.top_level_grid_view.collection_session() else {
            return false;
        };
        let Some(prepared) = session.prepared() else {
            return false;
        };
        stamp.collection_id == collection_id
            && matches!(session.position, CollectionGridPosition::Root)
            && session.installed_items_generation == Some(self.items_generation)
            && prepared.collection_id == stamp.collection_id
            && prepared.collection_revision == session.accepted_revision
            && prepared.entries.len() == self.items.len()
            && index < self.items.len()
    }

    pub(crate) fn collection_open_return_to(
        &self,
        collection_id: CollectionId,
        restoring: bool,
    ) -> Option<TopLevelGridRestore> {
        if restoring {
            None
        } else if matches!(
            self.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(identity) if identity.collection_id == collection_id
        ) {
            self.top_level_grid_view.return_to().cloned()
        } else {
            // Simulate the retirement order without mutation. The first active transient consumes
            // the canonical return_to, so a later one must use its own fallback.
            let mut origin = self.snapshot_return_context_without_restore();
            let mut canonical_return_to = self
                .snapshot
                .is_none()
                .then(|| self.top_level_grid_view.return_to())
                .flatten();
            if self.favsearch.active {
                origin = Some(self.favsearch_return_context_without_restore(canonical_return_to));
                canonical_return_to = None;
            }
            if self.global_search.active {
                origin =
                    Some(self.global_search_return_context_without_restore(canonical_return_to));
                canonical_return_to = None;
            }
            if self.tag_view.active {
                origin = Some(self.tag_view_return_context_without_restore(canonical_return_to));
            }
            origin.or_else(|| self.current_top_level_restore_snapshot())
        }
    }

    /// Opens the collection root. `restore` carries a minimum revision hint and a stable entry
    /// anchor; neither value is treated as an exact actor reply revision.
    pub(crate) fn open_collection_grid(
        &mut self,
        collection_id: CollectionId,
        restore: Option<CollectionGridRestore>,
    ) {
        self.open_collection_grid_for_cause(
            collection_id,
            restore,
            AutoAspectResetCause::Navigation,
        );
    }

    pub(crate) fn open_collection_grid_for_cause(
        &mut self,
        collection_id: CollectionId,
        restore: Option<CollectionGridRestore>,
        cause: AutoAspectResetCause,
    ) {
        let return_to = self.collection_open_return_to(collection_id, restore.is_some());
        if let CollectionMainContextChange::Blocked(reason) =
            self.prepare_collection_main_context_change(collection_id)
        {
            crate::log!("collection open blocked: {reason}");
            return;
        }
        self.open_collection_grid_after_context_change(collection_id, restore, return_to, cause);
    }

    pub(crate) fn open_collection_grid_after_context_change(
        &mut self,
        collection_id: CollectionId,
        restore: Option<CollectionGridRestore>,
        return_to: Option<TopLevelGridRestore>,
        cause: AutoAspectResetCause,
    ) {
        self.note_session_grid_positions();
        let perf_start = crate::perf::is_enabled().then(Instant::now);
        let restoring = restore.is_some();
        let retaining_binding = self.collection_root_installed_binding_matches(collection_id);
        if !retaining_binding
            && !restoring
            && !matches!(
                self.top_level_grid_view.surface(),
                TopLevelGridSurface::Collection(identity) if identity.collection_id == collection_id
            )
        {
            self.retire_transient_views_for_collection();
        }
        let identity = CollectionGridIdentity { collection_id };
        if !retaining_binding {
            self.top_level_grid_view
                .begin(TopLevelGridSurface::Collection(identity), return_to);
        }
        let watch = self
            .collection_store_client_for_read()
            .ok()
            .flatten()
            .and_then(|client| client.subscribe().ok());
        if let Some(session) = self.top_level_grid_view.collection_session_mut() {
            if retaining_binding {
                session.cancel_pending();
            }
            session.wanted_revision = restore
                .as_ref()
                .map_or(0, |state| state.revision_at_open)
                .max(session.accepted_revision);
            session.restore_anchor = restore.and_then(|state| state.viewport_anchor);
            session.watch = watch;
        }

        // Do not leave a prior physical/search grid interactive while the actor and classifier are
        // resolving this collection. The empty install performs no filesystem/database access.
        if !retaining_binding {
            let collection_seed = self
                .collection_auto_aspect_cache
                .as_ref()
                .and_then(|cache| cache.cached(collection_id));
            self.install_collection_grid_items_for_cause(
                Vec::new(),
                Vec::new(),
                None,
                collection_seed,
                cause,
            );
            self.grid_scroll.renew_session();
        }
        // A header choice belongs to the prior root. A collection open, including history and
        // same-root reopen, starts from its installed collection order.
        if !retaining_binding {
            self.reset_details_sort_to_toolbar();
            self.address = "コレクションを読み込み中…".into();
        }
        self.schedule_collection_grid_snapshot();
        if let Some(start) = perf_start {
            {
                let fields = crate::perf_fields!(    "collection_id": collection_id.as_uuid(),
    "context": self.collection_grid_context_id().serial(),
    "restore": restoring,
    "ms": start.elapsed().as_secs_f64() * 1000.0);
                crate::perf_event!("collection", "open", seq = 0, fields)
            };
        }
    }

    /// Explicit user navigation into a collection participates in the same Back/Forward history
    /// as physical folders. Actor refreshes, toolbar Add, and collection-owned child navigation
    /// continue to call `open_collection_grid` directly and therefore do not create entries.
    pub(crate) fn collection_open_return_origin(
        &self,
        collection_id: CollectionId,
        restoring: bool,
    ) -> Option<super::top_level_grid_view::TopLevelGridOrigin> {
        let restore = self.collection_open_return_to(collection_id, restoring)?;
        let route = self
            .top_level_grid_view
            .return_origin()
            .filter(|origin| {
                super::FolderNavHistoryTarget::from_restore(&origin.restore)
                    == super::FolderNavHistoryTarget::from_restore(&restore)
            })
            .map(|origin| origin.route.clone())
            .unwrap_or_else(|| self.facet_navigation.route().clone());
        Some(super::top_level_grid_view::TopLevelGridOrigin { restore, route })
    }

    pub(crate) fn open_collection_grid_from_navigation(&mut self, collection_id: CollectionId) {
        // Snapshot is the owning surface and already closed the live searches.
        // Preserve its existing retirement order even for legacy leftover search flags.
        if !self.is_snapshot_active()
            && (self.global_search.active || self.favsearch.active || self.tag_view.active)
        {
            if self.location_jump_admission_blocked() {
                return;
            }
            self.start_search_collection_navigation(collection_id);
            return;
        }
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("collection_grid_navigation");
            return;
        }
        let cause = if matches!(
            self.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(identity) if identity.collection_id == collection_id
        ) && self
            .top_level_grid_view
            .collection_session()
            .is_some_and(|session| {
                session.identity.collection_id == collection_id
                    && matches!(session.position, CollectionGridPosition::Root)
            }) {
            AutoAspectResetCause::Reload
        } else {
            AutoAspectResetCause::Navigation
        };
        self.retire_replaced_main_list_requests(None);
        let origin = self.collection_open_return_origin(collection_id, false);
        let nav = self
            .capture_main_list_navigation(
                super::MainHistoryOperation::Direct(
                    crate::app::DirectNavigationPurpose::Navigation,
                ),
                self.copied_destination_source_proof(),
            )
            .with_auto_aspect_reset_cause(cause);
        self.adopt_direct_collection_shell(collection_id, None, origin, nav, false);
    }

    /// A manager button has already been admitted by its owning dialog. Its own modal
    /// must not reject the navigation it initiated; document operations still exclude opens.
    pub(crate) fn open_collection_grid_from_manager(&mut self, collection_id: CollectionId) {
        if !self.is_snapshot_active()
            && (self.global_search.active || self.favsearch.active || self.tag_view.active)
        {
            if self.location_jump_snapshot_blocked() || self.document_open_modal_admission_blocked()
            {
                if self.document_open_modal_admission_blocked() {
                    self.record_document_open_modal_refusal("collection_grid_manager");
                }
                return;
            }
            self.start_search_collection_navigation(collection_id);
        } else {
            self.open_collection_grid_from_navigation(collection_id);
        }
    }

    fn start_search_collection_navigation(&mut self, collection_id: CollectionId) {
        let navigation = self
            .capture_main_list_navigation(
                super::MainHistoryOperation::Direct(
                    super::DirectNavigationPurpose::ExitTemporaryView {
                        selection: crate::ui_dialogs::context_menu::JumpToFolderSelection::None,
                    },
                ),
                self.copied_destination_source_proof(),
            )
            .with_auto_aspect_navigation();
        self.open_collection_grid_with_search_navigation(collection_id, navigation);
    }

    pub(super) fn open_collection_grid_with_search_navigation(
        &mut self,
        collection_id: CollectionId,
        navigation: super::MainListNavigation,
    ) {
        // Keep the search mounted while the existing history worker prepares a usable
        // collection. Only its admitted install retires the temporary view and records Back.
        let origin = self.collection_open_return_origin(collection_id, false);
        let target = super::FolderNavHistoryTarget::Collection(CollectionGridRestore {
            identity: CollectionGridIdentity { collection_id },
            revision_at_open: self.collection_catalog_revision(collection_id).unwrap_or(0),
            viewport_anchor: None,
            return_to: origin.clone().map(Box::new),
        });
        if !self.start_collection_history_transition_owned(
            target,
            super::CollectionHistoryIntent::Restore,
            origin,
            navigation,
        ) {
            self.show_feedback_warning("コレクションを開けませんでした".into());
        }
    }

    pub(crate) fn adopt_direct_collection_shell(
        &mut self,
        collection_id: CollectionId,
        restore: Option<CollectionGridRestore>,
        origin: Option<super::top_level_grid_view::TopLevelGridOrigin>,
        navigation: super::MainListNavigation,
        fullscreen_close_origin: bool,
    ) -> bool {
        if !self.collection_main_context_change_allowed(collection_id) {
            return false;
        }
        let location = super::FolderNavHistoryTarget::Collection(restore.clone().unwrap_or(
            CollectionGridRestore {
                identity: CollectionGridIdentity { collection_id },
                revision_at_open: self.collection_catalog_revision(collection_id).unwrap_or(0),
                viewport_anchor: None,
                return_to: origin.clone().map(Box::new),
            },
        ));
        let destination =
            self.main_list_destination_entry(location, navigation.source_location.as_ref(), None);
        let Some(adoption) = self.prepare_main_list_adoption(navigation, destination) else {
            return false;
        };
        self.adopt_main_list_navigation(
            adoption,
            super::MainListContextBoundaryPlan::Collection(collection_id),
            move |app, boundary| {
                if boundary.uses_installer_boundary() {
                    app.prepare_collection_main_context_change(collection_id);
                }
                if fullscreen_close_origin {
                    app.close_fullscreen();
                }
                app.open_collection_grid_after_context_change(
                    collection_id,
                    restore,
                    origin.as_ref().map(|origin| origin.restore.clone()),
                    boundary.auto_aspect_reset_cause(),
                );
                if let Some(origin) = origin {
                    app.top_level_grid_view.install_return_origin(origin);
                }
                None
            },
        )
    }

    pub(crate) fn start_collection_history_prepare(
        &self,
        target: CollectionGridRestore,
    ) -> Result<CollectionHistoryPrepare, CollectionStoreError> {
        let client = self
            .collection_store_client_for_read()?
            .ok_or(CollectionStoreError::Unavailable)?;
        let watch = client.subscribe()?;
        let receiver = client.load_collection(target.identity.collection_id)?;
        Ok(CollectionHistoryPrepare {
            minimum_revision: target.revision_at_open,
            target,
            client,
            watch,
            phase: CollectionHistoryPreparePhase::Snapshot(receiver),
        })
    }

    /// Polls the actor and worker without publishing a Collection surface or modifying rows.
    /// A revision notice restarts the offscreen read, so Ready always reflects a current catalog.
    pub(crate) fn poll_collection_history_prepare(
        &self,
        request: &mut CollectionHistoryPrepare,
    ) -> CollectionHistoryPreparePoll {
        if !self.collection_catalog_contains(request.target.identity.collection_id) {
            return CollectionHistoryPreparePoll::Failed("コレクションは削除されました".into());
        }
        if let Some(notice) = request.watch.take_latest() {
            let Some((_, revision)) = notice
                .collection_revisions
                .iter()
                .find(|(id, _)| *id == request.target.identity.collection_id)
            else {
                return CollectionHistoryPreparePoll::Failed("コレクションは削除されました".into());
            };
            request.minimum_revision = request.minimum_revision.max(*revision);
        }
        let phase = std::mem::replace(&mut request.phase, CollectionHistoryPreparePhase::Finished);
        match phase {
            CollectionHistoryPreparePhase::Snapshot(receiver) => match receiver.try_recv() {
                Ok(Ok(snapshot)) => {
                    if snapshot.collection_id() != request.target.identity.collection_id
                        || snapshot.revision() < request.minimum_revision
                    {
                        return self.restart_collection_history_snapshot(request);
                    }
                    let exact_revision = snapshot.revision();
                    let display_order = self.settings.grid_display_order.clone();
                    let settings = (*self.settings).clone();
                    let pin_stamp = self.video_pin_db.as_ref().map(|db| db.mutation_stamp());
                    let folder_pin_stamp = self
                        .folder_thumb_pin_db
                        .as_ref()
                        .map(|db| db.mutation_stamp());
                    let thumbnail_source_epoch = self.collection_thumbnail_source_epoch;
                    let page_edit_availability =
                        super::page_edit_snapshot::PageEditAvailability::for_app(self);
                    let page_edit_revision = self.page_edit_revision;
                    let auto_aspect_client = self
                        .collection_auto_aspect_cache
                        .as_ref()
                        .map(|cache| cache.client());
                    let cancel = Arc::new(AtomicBool::new(false));
                    let worker_cancel = Arc::clone(&cancel);
                    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
                    #[cfg(test)]
                    let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
                    let spawn = std::thread::Builder::new()
                        .name("collection-history-prepare".into())
                        .spawn(move || {
                            #[cfg(test)]
                            let _test_epoch_scope = test_epoch_scope
                                .map(crate::page_edit_write_epoch::TestEpochScope::enter);
                            let result = prepare_collection_grid_install(
                                &snapshot,
                                &display_order,
                                &settings,
                                &worker_cancel,
                                auto_aspect_client.as_ref(),
                                pin_stamp,
                                folder_pin_stamp,
                                thumbnail_source_epoch,
                                page_edit_availability,
                                page_edit_revision,
                            );
                            let _ = sender.send(result);
                        });
                    match spawn {
                        Ok(_) => {
                            request.phase = CollectionHistoryPreparePhase::Preparing {
                                exact_revision,
                                cancel,
                                receiver,
                            };
                            CollectionHistoryPreparePoll::Pending
                        }
                        Err(error) => CollectionHistoryPreparePoll::Failed(format!(
                            "コレクション一覧を準備できません: {error}"
                        )),
                    }
                }
                Ok(Err(error)) if error.is_read_retryable() => {
                    self.restart_collection_history_snapshot(request)
                }
                Ok(Err(error)) => {
                    CollectionHistoryPreparePoll::Failed(collection_grid_error(&error))
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {
                    request.phase = CollectionHistoryPreparePhase::Snapshot(receiver);
                    CollectionHistoryPreparePoll::Pending
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    CollectionHistoryPreparePoll::Failed(
                        "コレクション一覧の応答が失われました".into(),
                    )
                }
            },
            CollectionHistoryPreparePhase::Preparing {
                exact_revision,
                cancel,
                receiver,
            } => match receiver.try_recv() {
                Ok(Ok(prepared)) => {
                    if exact_revision < request.minimum_revision
                        || prepared.prepared.collection_id != request.target.identity.collection_id
                        || prepared.prepared.collection_revision != exact_revision
                        || prepared.page_edit_revision != self.page_edit_revision
                        || prepared.reuse_key
                            != self.collection_grid_prepare_reuse_key(
                                request.target.identity.collection_id,
                                exact_revision,
                            )
                    {
                        return self.restart_collection_history_snapshot(request);
                    }
                    CollectionHistoryPreparePoll::Ready(prepared)
                }
                Ok(Err(error)) => CollectionHistoryPreparePoll::Failed(error.to_string()),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    request.phase = CollectionHistoryPreparePhase::Preparing {
                        exact_revision,
                        cancel,
                        receiver,
                    };
                    CollectionHistoryPreparePoll::Pending
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    CollectionHistoryPreparePoll::Failed(
                        "コレクション一覧の準備結果が失われました".into(),
                    )
                }
            },
            CollectionHistoryPreparePhase::Finished => CollectionHistoryPreparePoll::Failed(
                "コレクション一覧の準備は終了しています".into(),
            ),
        }
    }

    fn restart_collection_history_snapshot(
        &self,
        request: &mut CollectionHistoryPrepare,
    ) -> CollectionHistoryPreparePoll {
        match request
            .client
            .load_collection(request.target.identity.collection_id)
        {
            Ok(receiver) => {
                request.phase = CollectionHistoryPreparePhase::Snapshot(receiver);
                CollectionHistoryPreparePoll::Pending
            }
            Err(error) => CollectionHistoryPreparePoll::Failed(collection_grid_error(&error)),
        }
    }

    /// Adopt a prepared root only after its native Collection proof and the common source
    /// proof have both succeeded. Context transfer, rows and history then share one boundary.
    pub(crate) fn adopt_collection_history_root(
        &mut self,
        restore: CollectionGridRestore,
        prepared: CollectionGridPreparedInstall,
        return_to: Option<TopLevelGridOrigin>,
        navigation: super::MainListNavigation,
    ) -> bool {
        let identity = restore.identity;
        let revision = prepared.prepared.collection_revision;
        if !self.collection_catalog_contains(identity.collection_id)
            || prepared.prepared.collection_id != identity.collection_id
            || revision < restore.revision_at_open
            || prepared.page_edit_revision != self.page_edit_revision
            || prepared.reuse_key
                != self.collection_grid_prepare_reuse_key(identity.collection_id, revision)
            || !self.collection_main_context_change_allowed(identity.collection_id)
        {
            return false;
        }
        let retaining_binding =
            self.collection_root_installed_binding_matches(identity.collection_id);
        let watch = self
            .collection_store_client_for_read()
            .ok()
            .flatten()
            .and_then(|client| client.subscribe().ok());
        if self
            .collection_catalog_revision(identity.collection_id)
            .is_some_and(|current| current > revision)
            || watch
                .as_ref()
                .and_then(|watch| watch.take_latest())
                .is_some_and(|notice| {
                    notice
                        .collection_revisions
                        .iter()
                        .find(|(id, _)| *id == identity.collection_id)
                        .is_none_or(|(_, current)| *current != revision)
                })
        {
            return false;
        }
        let destination = self.collection_history_destination(
            &navigation,
            super::FolderNavHistoryTarget::Collection(restore.clone()),
            None,
        );
        let Some(adoption) = self.prepare_main_list_adoption(navigation, destination) else {
            return false;
        };
        self.adopt_main_list_navigation(
            adoption,
            super::MainListContextBoundaryPlan::Collection(identity.collection_id),
            |app, boundary| {
                // The read-only admission above makes this native transfer non-rejecting.
                if boundary.uses_installer_boundary() {
                    let _ = app.prepare_collection_main_context_change(identity.collection_id);
                }
                app.save_departing_session_grid_positions();
                if !retaining_binding {
                    app.top_level_grid_view
                        .begin_with_origin(TopLevelGridSurface::Collection(identity), return_to);
                }
                if let Some(session) = app.top_level_grid_view.collection_session_mut() {
                    if retaining_binding {
                        session.cancel_pending();
                    }
                    session.wanted_revision =
                        restore.revision_at_open.max(session.accepted_revision);
                    session.restore_anchor = restore.viewport_anchor;
                    session.watch = watch;
                }
                if retaining_binding {
                    app.schedule_collection_grid_snapshot();
                } else {
                    app.reset_details_sort_to_toolbar();
                    app.apply_collection_grid_prepared_install_for_cause(
                        prepared,
                        None,
                        boundary.auto_aspect_reset_cause(),
                    );
                }
                None
            },
        )
    }

    /// Keep the replay/restore lineage while refreshing only the native destination payload.
    fn collection_history_destination(
        &self,
        navigation: &super::MainListNavigation,
        location: super::FolderNavHistoryTarget,
        book_prefix: Option<&str>,
    ) -> super::FolderNavHistoryEntry {
        self.main_list_requested_destination(navigation, location, book_prefix)
    }

    /// Close the long child-preflight revision gap before changing any displayed state.
    fn prepare_collection_history_child_session(
        &mut self,
        target: &CollectionHistoryChildTarget,
        install: CollectionGridPreparedInstall,
        return_to: Option<TopLevelGridOrigin>,
    ) -> Option<PreparedCollectionHistoryChildSession> {
        if !self.collection_catalog_contains(target.root.identity.collection_id)
            || install.prepared.collection_id != target.root.identity.collection_id
            || install.prepared.collection_revision < target.root.revision_at_open
            || install.page_edit_revision != self.page_edit_revision
            || install.reuse_key
                != self.collection_grid_prepare_reuse_key(
                    target.root.identity.collection_id,
                    install.prepared.collection_revision,
                )
            || !self.collection_main_context_change_allowed(target.root.identity.collection_id)
        {
            return None;
        }
        let anchor = target.root.viewport_anchor.clone()?;
        let watch = self
            .collection_store_client_for_read()
            .ok()
            .flatten()
            .and_then(|client| client.subscribe().ok())?;
        if self
            .collection_catalog_revision(target.root.identity.collection_id)
            .is_some_and(|revision| revision > install.prepared.collection_revision)
            || watch.take_latest().is_some_and(|notice| {
                notice
                    .collection_revisions
                    .iter()
                    .find(|(id, _)| *id == target.root.identity.collection_id)
                    .is_none_or(|(_, revision)| *revision != install.prepared.collection_revision)
            })
        {
            return None;
        }
        let CollectionGridPreparedInstall {
            prepared,
            retained_page_edits,
            page_edit_revision,
            thumbnail_sources,
            reuse_key,
            page_identity_index,
            ..
        } = install;
        let revision = prepared.collection_revision;
        let mut presentation = CollectionGridInstalledPresentation::new(
            Arc::new(prepared),
            thumbnail_sources.presentation,
            reuse_key,
            page_identity_index,
        );
        presentation.page_edit_snapshot = retained_page_edits;
        presentation.page_edit_revision = page_edit_revision;
        Some(PreparedCollectionHistoryChildSession {
            identity: target.root.identity,
            anchor,
            root_source_path: target.root_source_path.clone(),
            revision,
            presentation: Arc::new(presentation),
            watch,
            return_to,
        })
    }

    fn install_collection_history_child_session(
        &mut self,
        prepared: PreparedCollectionHistoryChildSession,
    ) {
        let PreparedCollectionHistoryChildSession {
            identity,
            anchor,
            root_source_path,
            revision,
            presentation,
            watch,
            return_to,
        } = prepared;
        self.top_level_grid_view
            .begin_with_origin(TopLevelGridSurface::Collection(identity), return_to);
        let session = self
            .top_level_grid_view
            .collection_session_mut()
            .expect("installed Collection session");
        session.position = CollectionGridPosition::PhysicalSource {
            entry_id: anchor.entry_id,
            source_key: anchor.source_key.clone(),
            path: root_source_path,
        };
        session.restore_anchor = Some(anchor);
        session.accepted_revision = revision;
        session.wanted_revision = revision;
        session.watch = Some(watch);
        session.installed_items_generation = None;
        session.load = if presentation.prepared.entries.is_empty() {
            CollectionGridLoadState::Empty(presentation)
        } else {
            CollectionGridLoadState::Ready(presentation)
        };
    }

    /// The enumerated backing is an implementation alias. All native admission and EPUB
    /// lease acquisition precede the common reducer; sidecar starts only after cursor commit.
    pub(crate) fn adopt_collection_history_child_with_backing(
        &mut self,
        target: &CollectionHistoryChildTarget,
        prepared: CollectionGridPreparedInstall,
        payload: super::collection_navigation::PhysicalHistoryPreflightPayload,
        return_to: Option<TopLevelGridOrigin>,
        backing_path: Option<std::path::PathBuf>,
        pdf_password_override: Option<super::PdfOpenPassword>,
        navigation: super::MainListNavigation,
    ) -> bool {
        use super::collection_navigation::PhysicalHistoryPreflightPayload;
        if self.sidecar_restore_active()
            || !matches!(
                &payload,
                PhysicalHistoryPreflightPayload::Folder(_)
                    | PhysicalHistoryPreflightPayload::Zip(_)
                    | PhysicalHistoryPreflightPayload::ZipCached { .. }
                    | PhysicalHistoryPreflightPayload::PdfPages(_)
            )
            || backing_path.is_some()
                && !matches!(&payload, PhysicalHistoryPreflightPayload::Zip(_))
            || pdf_password_override.is_some()
                && !matches!(&payload, PhysicalHistoryPreflightPayload::PdfPages(_))
            || !target
                .visible_path
                .ancestors()
                .any(|ancestor| crate::folder_tree::path_eq(ancestor, &target.root_source_path))
        {
            return false;
        }
        if matches!(&payload, PhysicalHistoryPreflightPayload::PdfPages(_))
            && self.pdf_open_refusal(&target.visible_path).is_some()
        {
            return false;
        }
        let path = target.visible_path.clone();
        let (payload, backing) = match payload {
            PhysicalHistoryPreflightPayload::ZipCached {
                enumeration,
                backing_path,
            } => (
                PhysicalHistoryPreflightPayload::Zip(enumeration),
                backing_path,
            ),
            payload => (payload, backing_path.unwrap_or_else(|| path.clone())),
        };
        let zip = matches!(&payload, PhysicalHistoryPreflightPayload::Zip(_));
        let folder = matches!(&payload, PhysicalHistoryPreflightPayload::Folder(_));
        let aliased = zip && !crate::folder_tree::path_eq(&backing, &path);
        let load_path = if zip { &backing } else { &path };
        let folder_changes = self
            .current_folder
            .as_ref()
            .is_none_or(|current| !crate::folder_tree::path_eq(current, load_path));
        let restore_reading_history = self
            .reading_history_return_from
            .as_ref()
            .filter(|from| aliased && crate::folder_tree::path_eq(&from.container, &path))
            .cloned();
        let restore_bookmark_view = aliased
            .then(|| {
                self.bookmark_view_state
                    .as_ref()
                    .filter(|state| {
                        state
                            .target()
                            .is_some_and(|target| target.matches_loaded_container(&path))
                    })
                    .cloned()
            })
            .flatten();
        let Some(session) =
            self.prepare_collection_history_child_session(target, prepared, return_to)
        else {
            return false;
        };
        let display_policy =
            crate::app::external_open::ViewerOpenDisplayPolicy::preferences(&self.settings);
        let Some(listing) = self.prepare_physical_listing(
            path.clone(),
            payload,
            zip.then_some(backing.as_path()),
            pdf_password_override,
            super::StartupListIntent::ExplicitList,
            false,
            super::use_full_path_cache_keys_for_folder(&path),
            TopLevelGridSurface::Collection(target.root.identity),
            display_policy,
        ) else {
            return false;
        };
        let token =
            match self.prepare_visible_install(listing.source_path(), listing.items(), Some(&path))
            {
                Ok(token) => token,
                Err(reason) => {
                    self.show_open_admission_refusal(reason);
                    return false;
                }
            };
        let mut root = target.root.clone();
        root.revision_at_open = session.revision;
        let prefix = listing.book_prefix();
        let destination = self.collection_history_destination(
            &navigation,
            super::FolderNavHistoryTarget::CollectionPhysical(CollectionGridPhysicalRestore {
                root,
                root_source_path: target.root_source_path.clone(),
                visible_path: path.clone(),
            }),
            prefix.as_deref(),
        );
        let Some(mut adoption) = self.prepare_main_list_adoption(navigation, destination) else {
            return false;
        };
        if let super::PreparedPhysicalListing::Zip { prepared, .. } = &listing {
            self.reconcile_zip_refresh_adoption(&mut adoption, prepared);
        }
        self.adopt_main_list_navigation(
            adoption,
            super::MainListContextBoundaryPlan::Collection(session.identity.collection_id),
            |app, boundary| {
                if boundary.uses_installer_boundary() {
                    let _ =
                        app.prepare_collection_main_context_change(session.identity.collection_id);
                }
                app.save_departing_session_grid_positions();
                app.install_collection_history_child_session(session);
                app.pending_auto_fs_open = false;
                app.cancel_folder_pane_open(super::PaneOpenRestoreExit::Adopted);
                app.reset_details_sort_to_toolbar();
                app.reconcile_bookmark_return_target_for_folder_load(&path);
                if app
                    .reading_history_return_from
                    .as_ref()
                    .is_some_and(|from| !crate::folder_tree::path_eq(&from.container, &path))
                {
                    app.reading_history_return_from = None;
                }
                if folder_changes {
                    if !app.navigation_scope.is_detached_physical() {
                        crate::thumb_loader::bump_catchup_epoch();
                    }
                    app.bump_render_epoch_only();
                }
                if folder {
                    app.transition_favorite_view_for_path(Some(&path));
                    app.clear_meta_undo();
                    crate::zip_loader::clear_nested_cache();
                    app.zip_nav = None;
                }
                let authority = if aliased {
                    super::VisibleInstallAuthority::StagedArchive {
                        logical_source: &path,
                    }
                } else {
                    super::VisibleInstallAuthority::Ordinary
                };
                let hydration = app.install_prepared_physical_listing(
                    listing,
                    authority,
                    super::StartupListIntent::ExplicitList,
                    token.with_install_boundary(boundary),
                );
                if aliased {
                    app.address = path.to_string_lossy().to_string();
                    if !(app.global_search.active || app.favsearch.active) {
                        app.forget_recent_folder(&backing);
                        app.remember_recent_folder(&path);
                    }
                    app.update_active_quick_folder_target(&path);
                    app.archive_source_override = Some(path.clone());
                    app.transition_favorite_view_for_path(Some(&path));
                    if let Some(return_to) = restore_reading_history {
                        app.reading_history_return_from = Some(return_to);
                    }
                    if let Some(state) = restore_bookmark_view {
                        app.bookmark_view_state = Some(state);
                    }
                }
                hydration
            },
        )
    }

    fn schedule_collection_grid_snapshot(&mut self) {
        #[cfg(test)]
        use crate::collection_store::TestReadClock as Instant;

        if !self.collection_grid_root_materialize_active() {
            return;
        }

        // Pin writes may originate in a physical child or another mounted context. Observe
        // shared stamps lazily here, but replace only this context's presentation. Existing
        // root/fullscreen admission and receive/landing checks own the asynchronous retry.
        let stale_thumbnail_sources = self
            .top_level_grid_view
            .collection_session()
            .filter(|session| {
                matches!(
                    session.load,
                    CollectionGridLoadState::Ready(_) | CollectionGridLoadState::Empty(_)
                )
            })
            .and_then(CollectionGridSession::installed_presentation)
            .is_some_and(|installed| {
                installed.reuse_key
                    != self.collection_grid_prepare_reuse_key(
                        installed.prepared.collection_id,
                        installed.prepared.collection_revision,
                    )
            });
        if stale_thumbnail_sources
            && let Some(retired) = self.invalidate_current_collection_thumbnail_presentation()
        {
            let retired: super::smart_folder::RetiredSmartFolderPayload = Box::new(retired);
            self.retire_smart_folder_payloads(vec![retired]);
        }
        let Some(stamp) = self.collection_grid_stamp() else {
            return;
        };
        let Some(session) = self.top_level_grid_view.collection_session() else {
            return;
        };
        let CollectionGridLoadState::RequestNeeded { .. } = &session.load else {
            return;
        };
        let now = Instant::now();
        let minimum_revision = session.wanted_revision.max(session.accepted_revision);
        let installed = session.load.installed().cloned();
        let deferred = if let Some(session) = self.top_level_grid_view.collection_session_mut()
            && let CollectionGridLoadState::RequestNeeded { lease, .. } = &mut session.load
        {
            lease.bind_viewer(stamp.context_id.serial(), stamp.surface_generation);
            lease.activate(now, "admission");
            !lease.is_due(now)
        } else {
            true
        };
        if deferred {
            return;
        }
        let client = match self.collection_store_client_for_read() {
            Ok(Some(client)) => client,
            Err(error) if error.is_read_retryable() => {
                if let Some(session) = self.top_level_grid_view.collection_session_mut()
                    && let CollectionGridLoadState::RequestNeeded { lease, .. } = &mut session.load
                {
                    lease.defer(now, "admission");
                }
                return;
            }
            Ok(None) | Err(_) => {
                if let Some(session) = self.top_level_grid_view.collection_session_mut() {
                    if let CollectionGridLoadState::RequestNeeded { lease, .. } = &mut session.load
                    {
                        lease.finish(now, "unavailable");
                    }
                    session.load = CollectionGridLoadState::Failed {
                        message: "コレクションを利用できません".into(),
                        installed,
                    };
                }
                return;
            }
        };
        let queued_at = crate::perf::is_enabled().then(Instant::now);
        match client.load_collection(stamp.collection_id) {
            Ok(receiver) => {
                if let Some(session) = self.top_level_grid_view.collection_session_mut() {
                    let previous = std::mem::replace(
                        &mut session.load,
                        CollectionGridLoadState::Deleted { installed: None },
                    );
                    let CollectionGridLoadState::RequestNeeded {
                        installed,
                        mut lease,
                    } = previous
                    else {
                        session.load = previous;
                        return;
                    };
                    lease.phase_progress(now, "snapshot");
                    session.load = CollectionGridLoadState::Snapshot {
                        stamp,
                        minimum_revision,
                        lease,
                        queued_at,
                        installed,
                        receiver,
                    };
                }
            }
            Err(error) if error.is_read_retryable() => {
                if let Some(session) = self.top_level_grid_view.collection_session_mut()
                    && let CollectionGridLoadState::RequestNeeded { lease, .. } = &mut session.load
                {
                    lease.defer(now, "admission");
                }
            }
            Err(error) => {
                if let Some(session) = self.top_level_grid_view.collection_session_mut() {
                    if let CollectionGridLoadState::RequestNeeded { lease, .. } = &mut session.load
                    {
                        lease.finish(now, "error");
                    }
                    session.load = CollectionGridLoadState::Failed {
                        message: collection_grid_error(&error),
                        installed,
                    };
                }
            }
        }
    }

    fn spawn_collection_grid_prepare(
        &mut self,
        stamp: CollectionGridRequestStamp,
        snapshot: crate::collection_store::CollectionSnapshot,
        installed: Option<Arc<CollectionPreparedSnapshot>>,
        mut lease: crate::collection_store::CollectionReadLease,
    ) {
        #[cfg(test)]
        use crate::collection_store::TestReadClock as Instant;

        let exact_revision = snapshot.revision();
        let display_order = self.settings.grid_display_order.clone();
        let settings = (*self.settings).clone();
        let pin_stamp = self.video_pin_db.as_ref().map(|db| db.mutation_stamp());
        let folder_pin_stamp = self
            .folder_thumb_pin_db
            .as_ref()
            .map(|db| db.mutation_stamp());
        let thumbnail_source_epoch = self.collection_thumbnail_source_epoch;
        let page_edit_availability = super::page_edit_snapshot::PageEditAvailability::for_app(self);
        let page_edit_revision = self.page_edit_revision;
        let auto_aspect_client = self
            .collection_auto_aspect_cache
            .as_ref()
            .map(|cache| cache.client());
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        #[cfg(test)]
        let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
        let spawn = std::thread::Builder::new()
            .name("collection-grid-prepare".into())
            .spawn(move || {
                #[cfg(test)]
                let _test_epoch_scope =
                    test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
                let result = prepare_collection_grid_install(
                    &snapshot,
                    &display_order,
                    &settings,
                    &worker_cancel,
                    auto_aspect_client.as_ref(),
                    pin_stamp,
                    folder_pin_stamp,
                    thumbnail_source_epoch,
                    page_edit_availability,
                    page_edit_revision,
                );
                let _ = sender.send(result);
            });
        match spawn {
            Ok(_) => {
                lease.phase_progress(Instant::now(), "prepare");
                if let Some(session) = self.top_level_grid_view.collection_session_mut() {
                    session.load = CollectionGridLoadState::Preparing {
                        stamp,
                        exact_revision,
                        lease,
                        installed,
                        cancel,
                        receiver,
                    };
                }
            }
            Err(error) => {
                lease.finish(Instant::now(), "worker_spawn_error");
                if let Some(session) = self.top_level_grid_view.collection_session_mut() {
                    session.load = CollectionGridLoadState::Failed {
                        message: format!("コレクション一覧を準備できません: {error}"),
                        installed,
                    };
                }
            }
        }
    }

    fn collection_grid_root_materialize_active(&self) -> bool {
        self.fullscreen_idx.is_none()
            && self
                .top_level_grid_view
                .collection_session()
                .is_some_and(|session| matches!(session.position, CollectionGridPosition::Root))
    }

    /// Delayed polling only for the mounted root. A parked child/fullscreen leaf may keep a
    /// request owner, but it must not keep the UI awake while its presentation is protected.
    pub(crate) fn collection_grid_poll_delay(&self) -> Option<Duration> {
        #[cfg(test)]
        use crate::collection_store::TestReadClock as Instant;

        if !self.collection_grid_root_materialize_active() || self.collection_grid_stamp().is_none()
        {
            return None;
        }
        let session = self.top_level_grid_view.collection_session()?;
        match &session.load {
            CollectionGridLoadState::RequestNeeded { lease, .. } => {
                lease.poll_delay(Instant::now())
            }
            CollectionGridLoadState::Snapshot { lease, .. }
            | CollectionGridLoadState::Preparing { lease, .. } => lease.completion_poll_delay(),
            _ => None,
        }
    }

    /// A newer root is waiting for the fullscreen leaf to release the installed item indices.
    /// This is a display reason only: the existing poll/navigation owners decide when to install.
    pub(crate) fn collection_grid_refresh_waits_for_viewer(&self) -> bool {
        let Some(session) = self.top_level_grid_view.collection_session() else {
            return false;
        };
        let Some(stamp) = self.collection_grid_stamp() else {
            return false;
        };
        self.collection_root_installed_binding_matches(stamp.collection_id)
            && (session.wanted_revision > session.accepted_revision
                || matches!(session.load, CollectionGridLoadState::RequestNeeded { .. }))
    }

    pub(crate) fn collection_grid_empty_message(&self) -> Option<String> {
        let session = self.top_level_grid_view.collection_session()?;
        if !matches!(session.position, CollectionGridPosition::Root) {
            return None;
        }
        match &session.load {
            CollectionGridLoadState::RequestNeeded {
                installed: None, ..
            }
            | CollectionGridLoadState::Snapshot { .. }
            | CollectionGridLoadState::Preparing { .. } => Some("コレクションを読み込み中…".into()),
            CollectionGridLoadState::RequestNeeded {
                installed: Some(_), ..
            } => None,
            CollectionGridLoadState::Empty(_) => Some("コレクションに項目はありません".into()),
            CollectionGridLoadState::Failed {
                message,
                installed: None,
            } => Some(message.clone()),
            CollectionGridLoadState::Failed {
                installed: Some(_), ..
            } => None,
            CollectionGridLoadState::Deleted { .. } => Some("コレクションは削除されました".into()),
            CollectionGridLoadState::Ready(_) => None,
        }
    }

    pub(crate) fn collection_grid_stale_error_message(&self) -> Option<&str> {
        let session = self.top_level_grid_view.collection_session()?;
        if !matches!(session.position, CollectionGridPosition::Root) {
            return None;
        }
        match &session.load {
            CollectionGridLoadState::Failed {
                message,
                installed: Some(_),
            } => Some(message),
            _ => None,
        }
    }

    /// Drained before viewport/fullscreen early returns. No branch blocks the UI thread.
    pub(crate) fn poll_collection_grid(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        use crate::collection_store::TestReadClock as Instant;

        // A duplicated/parked viewer context carries the immutable prepared result, but each
        // context needs its own fan-out receiver. Reattach lazily after the context becomes
        // current instead of copying a single-consumer receiver across viewports.
        let needs_watch = self
            .top_level_grid_view
            .collection_session()
            .is_some_and(|session| session.watch.is_none());
        if needs_watch
            && let Some(watch) = self
                .collection_store_client_for_read()
                .ok()
                .flatten()
                .and_then(|client| client.subscribe().ok())
            && let Some(session) = self.top_level_grid_view.collection_session_mut()
        {
            session.watch = Some(watch);
        }
        let notice = self
            .top_level_grid_view
            .collection_session()
            .and_then(|session| session.watch.as_ref())
            .and_then(crate::collection_store::CollectionRevisionWatch::take_latest);
        let mut deleted_current_root = false;
        if let Some(notice) = notice
            && let Some(stamp) = self.collection_grid_stamp()
            && let Some(session) = self.top_level_grid_view.collection_session_mut()
            && notice.catalog_revision > session.observed_catalog_revision
        {
            session.observed_catalog_revision = notice.catalog_revision;
            if let Some((_, revision)) = notice
                .collection_revisions
                .iter()
                .find(|(id, _)| *id == stamp.collection_id)
            {
                if *revision > session.wanted_revision {
                    session.wanted_revision = *revision;
                    if matches!(session.position, CollectionGridPosition::Root) {
                        session.cancel_pending();
                    }
                }
            } else {
                session.cancel_pending();
                let installed = session.prepared().cloned();
                session.load = CollectionGridLoadState::Deleted { installed };
                deleted_current_root = matches!(session.position, CollectionGridPosition::Root)
                    && self.fullscreen_idx.is_none();
            }
        }
        if deleted_current_root {
            self.install_collection_grid_items(Vec::new(), Vec::new(), None, None);
            if let Some(session) = self.top_level_grid_view.collection_session_mut() {
                session.installed_items_generation = None;
                session.load = CollectionGridLoadState::Deleted { installed: None };
            }
            self.address = "コレクションは削除されました".into();
            ctx.request_repaint();
        }

        // A physical child and a fullscreen leaf retain the exact installed binding. Revision
        // notices only advance wanted_revision until the owning context returns to its root Grid.
        if !self.collection_grid_root_materialize_active() {
            return;
        }

        // A delete notice may have arrived while a leaf was fullscreen. The notice owns the
        // terminal state immediately, while presentation replacement waits until the root Grid
        // can be changed without rebinding the fullscreen index.
        let presents_deleted_rows =
            self.top_level_grid_view
                .collection_session()
                .is_some_and(|session| {
                    matches!(session.load, CollectionGridLoadState::Deleted { .. })
                        && session.installed_items_generation == Some(self.items_generation)
                });
        if presents_deleted_rows {
            self.install_collection_grid_items(Vec::new(), Vec::new(), None, None);
            if let Some(session) = self.top_level_grid_view.collection_session_mut() {
                session.installed_items_generation = None;
            }
            self.address = "コレクションは削除されました".into();
            ctx.request_repaint();
        }

        let pending = self
            .top_level_grid_view
            .collection_session_mut()
            .and_then(|session| {
                if matches!(
                    session.load,
                    CollectionGridLoadState::Snapshot { .. }
                        | CollectionGridLoadState::Preparing { .. }
                ) {
                    Some(std::mem::replace(
                        &mut session.load,
                        CollectionGridLoadState::RequestNeeded {
                            installed: None,
                            lease: crate::collection_store::CollectionReadLease::dormant(
                                crate::collection_store::CollectionReadScope::app_global("grid"),
                            ),
                        },
                    ))
                } else {
                    None
                }
            });
        match pending {
            Some(CollectionGridLoadState::Snapshot {
                stamp,
                minimum_revision,
                mut lease,
                queued_at,
                installed,
                receiver,
            }) => {
                let reply = receiver.try_recv();
                if let Some(start) = queued_at
                    && !matches!(&reply, Err(crossbeam_channel::TryRecvError::Empty))
                {
                    let (outcome, entries) = match &reply {
                        Ok(Ok(snapshot))
                            if !self.collection_grid_stamp_is_current(stamp)
                                || snapshot.collection_id() != stamp.collection_id
                                || snapshot.revision() < minimum_revision
                                || self.top_level_grid_view.collection_session().is_some_and(
                                    |session| snapshot.revision() < session.wanted_revision,
                                ) =>
                        {
                            ("stale", snapshot.entries.len())
                        }
                        Ok(Ok(snapshot)) => ("ok", snapshot.entries.len()),
                        Ok(Err(_)) => ("error", 0),
                        Err(_) => ("disconnected", 0),
                    };
                    crate::perf_event!(
                        "collection",
                        "actor_rtt",
                        seq = 0,
                        {
                            "operation": "load_collection",
                            "collection_id": stamp.collection_id.as_uuid(),
                            "request_generation": stamp.surface_generation,
                            "context": stamp.context_id.serial(),
                            "entries": entries,
                            "ms": start.elapsed().as_secs_f64() * 1000.0,
                            "outcome": if outcome == "ok" { crate::safe_format!("ok") } else { crate::safe_format!("{outcome}") },
                        },
                    );
                }
                match reply {
                    Ok(Ok(snapshot)) => {
                        if self.collection_grid_stamp_is_current(stamp) {
                            let wanted = self
                                .top_level_grid_view
                                .collection_session()
                                .map_or(minimum_revision, |session| session.wanted_revision);
                            if snapshot.collection_id() == stamp.collection_id
                                && snapshot.revision() >= minimum_revision
                                && snapshot.revision() >= wanted
                            {
                                if let Some(session) =
                                    self.top_level_grid_view.collection_session_mut()
                                {
                                    session.observed_catalog_revision = session
                                        .observed_catalog_revision
                                        .max(snapshot.catalog_revision);
                                }
                                self.spawn_collection_grid_prepare(
                                    stamp, snapshot, installed, lease,
                                );
                            } else if let Some(session) =
                                self.top_level_grid_view.collection_session_mut()
                            {
                                lease.defer(Instant::now(), "revision");
                                session.load =
                                    CollectionGridLoadState::RequestNeeded { installed, lease };
                            }
                        }
                    }
                    Ok(Err(error)) if error.is_read_retryable() => {
                        if self.collection_grid_stamp_is_current(stamp)
                            && let Some(session) = self.top_level_grid_view.collection_session_mut()
                        {
                            lease.defer(Instant::now(), "actor_retry");
                            session.load =
                                CollectionGridLoadState::RequestNeeded { installed, lease };
                        }
                    }
                    Ok(Err(error)) => {
                        if self.collection_grid_stamp_is_current(stamp)
                            && let Some(session) = self.top_level_grid_view.collection_session_mut()
                        {
                            lease.finish(Instant::now(), "error");
                            session.load = if matches!(error, CollectionStoreError::NotFound) {
                                CollectionGridLoadState::Deleted { installed }
                            } else {
                                CollectionGridLoadState::Failed {
                                    message: collection_grid_error(&error),
                                    installed,
                                }
                            };
                        }
                    }
                    Err(crossbeam_channel::TryRecvError::Empty) => {
                        if self.collection_grid_stamp_is_current(stamp)
                            && let Some(session) = self.top_level_grid_view.collection_session_mut()
                        {
                            session.load = CollectionGridLoadState::Snapshot {
                                stamp,
                                minimum_revision,
                                lease,
                                queued_at,
                                installed,
                                receiver,
                            };
                        }
                    }
                    Err(crossbeam_channel::TryRecvError::Disconnected) => {
                        if self.collection_grid_stamp_is_current(stamp)
                            && let Some(session) = self.top_level_grid_view.collection_session_mut()
                        {
                            lease.finish(Instant::now(), "disconnected");
                            session.load = CollectionGridLoadState::Failed {
                                message: "コレクション一覧の応答が失われました".into(),
                                installed,
                            };
                        }
                    }
                }
            }
            Some(CollectionGridLoadState::Preparing {
                stamp,
                exact_revision,
                mut lease,
                installed,
                cancel,
                receiver,
            }) => match receiver.try_recv() {
                Ok(Ok(prepared)) => {
                    let accepts = self.collection_grid_stamp_is_current(stamp)
                        && prepared.prepared.collection_id == stamp.collection_id
                        && prepared.prepared.collection_revision == exact_revision
                        && prepared.page_edit_revision == self.page_edit_revision
                        && prepared
                            .page_edits
                            .as_ref()
                            .and_then(|(snapshot, _)| snapshot.stamp)
                            .is_some_and(|stamp| {
                                crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(stamp)
                            })
                        && prepared.reuse_key
                            == self.collection_grid_prepare_reuse_key(
                                stamp.collection_id,
                                exact_revision,
                            )
                        && self
                            .top_level_grid_view
                            .collection_session()
                            .is_some_and(|session| session.wanted_revision <= exact_revision);
                    if !accepts && crate::perf::is_enabled() {
                        crate::perf_event!(
                            "collection",
                            "prepare_result",
                            seq = 0,
                            {
                                "collection_id": stamp.collection_id.as_uuid(),
                                "request_generation": stamp.surface_generation,
                                "revision": exact_revision,
                                "entries": prepared.prepared.entries.len(),
                                "outcome": "stale",
                            },
                        );
                    }
                    if accepts {
                        lease.finish(Instant::now(), "ready");
                        self.apply_collection_grid_prepared_install(prepared, installed);
                        ctx.request_repaint();
                    } else if self.collection_grid_stamp_is_current(stamp)
                        && let Some(session) = self.top_level_grid_view.collection_session_mut()
                    {
                        lease.defer(Instant::now(), "reprepare");
                        session.load = CollectionGridLoadState::RequestNeeded { installed, lease };
                    }
                }
                Ok(Err(CollectionPrepareError::Cancelled)) => {
                    collection_grid_prepare_result_event(stamp, exact_revision, "cancelled");
                    if self.collection_grid_stamp_is_current(stamp)
                        && let Some(session) = self.top_level_grid_view.collection_session_mut()
                    {
                        lease.defer(Instant::now(), "cancelled_reprepare");
                        session.load = CollectionGridLoadState::RequestNeeded { installed, lease };
                    }
                }
                Ok(Err(error)) => {
                    collection_grid_prepare_result_event(stamp, exact_revision, "error");
                    if self.collection_grid_stamp_is_current(stamp)
                        && let Some(session) = self.top_level_grid_view.collection_session_mut()
                    {
                        lease.finish(Instant::now(), "prepare_error");
                        session.load = CollectionGridLoadState::Failed {
                            message: error.to_string(),
                            installed,
                        };
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if self.collection_grid_stamp_is_current(stamp) {
                        if let Some(session) = self.top_level_grid_view.collection_session_mut() {
                            session.load = CollectionGridLoadState::Preparing {
                                stamp,
                                exact_revision,
                                lease,
                                installed,
                                cancel,
                                receiver,
                            };
                        }
                    } else {
                        cancel.store(true, Ordering::Release);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    collection_grid_prepare_result_event(stamp, exact_revision, "disconnected");
                    if self.collection_grid_stamp_is_current(stamp)
                        && let Some(session) = self.top_level_grid_view.collection_session_mut()
                    {
                        lease.finish(Instant::now(), "disconnected");
                        session.load = CollectionGridLoadState::Failed {
                            message: "コレクション準備workerが終了しました".into(),
                            installed,
                        };
                    }
                }
            },
            Some(
                CollectionGridLoadState::RequestNeeded { .. }
                | CollectionGridLoadState::Ready(_)
                | CollectionGridLoadState::Empty(_)
                | CollectionGridLoadState::Failed { .. }
                | CollectionGridLoadState::Deleted { .. },
            )
            | None => {}
        }
        self.schedule_collection_grid_snapshot();
        if let Some(delay) = self.collection_grid_poll_delay() {
            ctx.request_repaint_after(delay);
        }
    }

    pub(in crate::app) fn collection_grid_prepare_reuse_key(
        &self,
        collection_id: crate::collection_store::CollectionId,
        revision: u64,
    ) -> CollectionGridPrepareReuseKey {
        CollectionGridPrepareReuseKey::new(
            collection_id,
            revision,
            &self.settings,
            self.video_pin_db.as_ref().map(|db| db.mutation_stamp()),
            self.folder_thumb_pin_db
                .as_ref()
                .map(|db| db.mutation_stamp()),
            self.collection_thumbnail_source_epoch,
        )
    }

    pub(in crate::app) fn apply_collection_grid_prepared_install(
        &mut self,
        install: CollectionGridPreparedInstall,
        previous: Option<Arc<CollectionPreparedSnapshot>>,
    ) {
        self.apply_collection_grid_prepared_install_for_cause(
            install,
            previous,
            AutoAspectResetCause::Reload,
        );
    }

    pub(in crate::app) fn apply_collection_grid_prepared_install_for_cause(
        &mut self,
        install: CollectionGridPreparedInstall,
        previous: Option<Arc<CollectionPreparedSnapshot>>,
        cause: AutoAspectResetCause,
    ) {
        let perf_start = crate::perf::is_enabled().then(Instant::now);
        let CollectionGridPreparedInstall {
            prepared,
            page_edits,
            retained_page_edits,
            page_edit_revision,
            thumbnail_sources,
            auto_aspect_lookup,
            reuse_key,
            page_identity_index,
        } = install;
        let CollectionGridPreparedThumbnailDelivery {
            presentation: presentation_sources,
            live:
                CollectionGridLiveThumbnailSources {
                    sources:
                        CollectionGridThumbnailSources {
                            video_sidecars,
                            video_pin_blobs,
                            folder_pin_map,
                            ..
                        },
                    folder_pin_cache,
                },
        } = thumbnail_sources;
        let prepared = Arc::new(prepared);
        if previous.as_ref().is_some_and(|old| {
            old.order_mode != prepared.order_mode || old.standard_sort != prepared.standard_sort
        }) && self.settings.details_sort_key != crate::settings::DetailsSortKey::Toolbar
        {
            self.settings.details_sort_key = crate::settings::DetailsSortKey::Toolbar;
            self.settings.details_sort_ascending = true;
            self.settings.save();
        }
        let old_binding_is_current =
            self.top_level_grid_view
                .collection_session()
                .is_some_and(|session| {
                    session.installed_items_generation == Some(self.items_generation)
                });
        let old_selected = old_binding_is_current
            .then_some(self.selected)
            .flatten()
            .and_then(|index| previous.as_ref()?.entries.get(index))
            .map(|entry| CollectionGridViewportAnchor {
                entry_id: entry.entry_id,
                source_key: entry.source_key.clone(),
            });
        let old_checked = if old_binding_is_current {
            self.checked
                .iter()
                .filter_map(|index| previous.as_ref()?.entries.get(*index))
                .map(|entry| CollectionGridViewportAnchor {
                    entry_id: entry.entry_id,
                    source_key: entry.source_key.clone(),
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let old_search_anchors = if old_binding_is_current {
            self.search_filter.as_ref().map(|filter| {
                filter
                    .iter()
                    .filter_map(|index| previous.as_ref()?.entries.get(*index))
                    .map(|entry| CollectionGridViewportAnchor {
                        entry_id: entry.entry_id,
                        source_key: entry.source_key.clone(),
                    })
                    .collect::<Vec<_>>()
            })
        } else {
            None
        };
        let old_search_submission = self
            .search_filter
            .as_ref()
            .map(|filter| filter.submitted.clone());
        let pending_submission = self
            .search_pending
            .as_ref()
            .filter(|pending| {
                old_binding_is_current
                    && pending.request.list_identity == self.local_search_list_identity()
            })
            .map(|pending| pending.request.submitted.clone());
        let old_search_query = old_binding_is_current.then(|| self.search_query.clone());
        let old_search_origin = old_binding_is_current
            .then(|| self.search_filter_origin_folder.clone())
            .flatten();
        let restore_anchor = self
            .top_level_grid_view
            .collection_session_mut()
            .and_then(|session| session.restore_anchor.take());
        let items = prepared
            .entries
            .iter()
            .map(|entry| entry.item.clone())
            .collect();
        let image_metas = prepared
            .entries
            .iter()
            .map(|entry| entry.display_meta)
            .collect();
        let selected = restore_anchor
            .as_ref()
            .or(old_selected.as_ref())
            .and_then(|anchor| {
                prepared
                    .entries
                    .iter()
                    .position(|entry| entry.entry_id == anchor.entry_id)
                    .or_else(|| {
                        prepared
                            .entries
                            .iter()
                            .position(|entry| entry.source_key == anchor.source_key)
                    })
            });
        let mut checked = old_checked
            .iter()
            .filter_map(|anchor| {
                prepared
                    .entries
                    .iter()
                    .position(|entry| entry.entry_id == anchor.entry_id)
            })
            .collect::<std::collections::HashSet<_>>();
        let collection_seed = self
            .collection_auto_aspect_cache
            .as_mut()
            .and_then(|cache| cache.adopt_lookup(prepared.collection_id, auto_aspect_lookup));
        let presentation_page_identity_index = Arc::clone(&page_identity_index);
        self.install_collection_grid_items_with_thumbnail_sources_for_cause(
            items,
            image_metas,
            selected,
            video_sidecars,
            video_pin_blobs,
            folder_pin_map,
            folder_pin_cache,
            collection_seed,
            prepared.auto_aspect_eligible_total,
            page_edits,
            page_identity_index,
            cause,
        );
        // Without a local search replay, the installer has already built the final
        // visibility projection. A replay prunes the restored checks in its own rebuild.
        if old_search_anchors.is_none() {
            checked.retain(|&index| self.idx_visible(index));
        }
        self.checked = checked;
        if let Some(query) = old_search_query {
            self.search_query = query;
            self.search_filter_origin_folder = old_search_origin;
        }
        if let Some(anchors) = old_search_anchors {
            self.search_filter = Some(super::LocalSearchFilter {
                matches: anchors
                    .iter()
                    .filter_map(|anchor| {
                        prepared
                            .entries
                            .iter()
                            .position(|entry| entry.entry_id == anchor.entry_id)
                            .or_else(|| {
                                prepared
                                    .entries
                                    .iter()
                                    .position(|entry| entry.source_key == anchor.source_key)
                            })
                    })
                    .collect(),
                submitted: old_search_submission
                    .expect("search anchors carry their submitted conditions"),
            });
            self.rebuild_visible_indices();
        }
        self.address = format!("コレクション: {}", prepared.collection_name);
        let installed_generation = self.items_generation;
        if let Some(session) = self.top_level_grid_view.collection_session_mut() {
            session.position = CollectionGridPosition::Root;
            session.accepted_revision = prepared.collection_revision;
            session.wanted_revision = session.wanted_revision.max(prepared.collection_revision);
            session.installed_items_generation = Some(installed_generation);
            let mut presentation = CollectionGridInstalledPresentation::new(
                prepared,
                presentation_sources,
                reuse_key,
                presentation_page_identity_index,
            );
            presentation.page_edit_snapshot = retained_page_edits;
            presentation.page_edit_revision = page_edit_revision;
            let presentation = Arc::new(presentation);
            session.load = if presentation.prepared.entries.is_empty() {
                CollectionGridLoadState::Empty(presentation)
            } else {
                CollectionGridLoadState::Ready(presentation)
            };
        }
        // install_collection_grid_items rebuilds details while the old load is still Preparing.
        // Rebuild once the exact new order is published so Standard's display-only header choice
        // can resume without leaking an old Standard choice into Manual or Shuffle.
        if self.settings.details_sort_key != crate::settings::DetailsSortKey::Toolbar {
            self.rebuild_details_order();
        }
        if let Some(submitted) = pending_submission {
            self.start_submitted_local_search(submitted);
        }
        if let Some(start) = perf_start {
            {
                let fields = crate::perf_fields!(    "collection_id": self.top_level_grid_view
                                .collection_session()
                                .map(|session| {
                                    session.identity.collection_id.as_uuid()
                                }),
    "request_generation": self.top_level_grid_view.generation(),
    "entries": self.items.len(),
    "ms": start.elapsed().as_secs_f64() * 1000.0,
    "reused": false);
                crate::perf_event!("collection", "install", seq = 0, fields)
            };
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn apply_collection_grid_prepared(
        &mut self,
        prepared: Arc<CollectionPreparedSnapshot>,
        previous: Option<Arc<CollectionPreparedSnapshot>>,
    ) {
        let items = prepared
            .entries
            .iter()
            .map(|entry| entry.item.clone())
            .collect::<Vec<_>>();
        let edits = super::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
            &items,
            super::page_edit_snapshot::PageEditAvailability::default(),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
        let retained_edits = Some(Arc::new(edits.snapshot.clone()));
        let reuse_key = self.collection_grid_prepare_reuse_key(
            prepared.collection_id,
            prepared.collection_revision,
        );
        self.apply_collection_grid_prepared_install(
            CollectionGridPreparedInstall {
                page_identity_index: prepare_collection_page_identity_index(
                    &prepared,
                    self.settings.file_type_visibility.clone(),
                ),
                prepared: (*prepared).clone(),
                page_edits: Some((edits.snapshot, edits.projection)),
                retained_page_edits: retained_edits,
                page_edit_revision: self.page_edit_revision,
                thumbnail_sources: CollectionGridPreparedThumbnailDelivery::default(),
                auto_aspect_lookup: None,
                reuse_key,
            },
            previous,
        );
    }

    fn install_collection_grid_items(
        &mut self,
        items: Vec<GridItem>,
        image_metas: Vec<Option<(i64, i64)>>,
        selected: Option<usize>,
        collection_seed: Option<crate::auto_aspect_cache::AutoAspectCacheEntry>,
    ) {
        self.install_collection_grid_items_for_cause(
            items,
            image_metas,
            selected,
            collection_seed,
            AutoAspectResetCause::Reload,
        );
    }

    fn install_collection_grid_items_for_cause(
        &mut self,
        items: Vec<GridItem>,
        image_metas: Vec<Option<(i64, i64)>>,
        selected: Option<usize>,
        collection_seed: Option<crate::auto_aspect_cache::AutoAspectCacheEntry>,
        cause: AutoAspectResetCause,
    ) {
        let auto_aspect_eligible_total = items
            .iter()
            .filter(|item| !matches!(item, GridItem::CollectionPlaceholder { .. }))
            .count();
        self.install_collection_grid_items_with_thumbnail_sources_for_cause(
            items,
            image_metas,
            selected,
            std::collections::HashMap::new(),
            Arc::new(std::collections::HashMap::new()),
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
            collection_seed,
            auto_aspect_eligible_total,
            None,
            Arc::new(super::file_type_resume::PreparedPageIdentityIndex::empty(
                self.settings.file_type_visibility.clone(),
            )),
            cause,
        );
    }

    #[cfg(test)]
    fn install_collection_grid_items_with_thumbnail_sources(
        &mut self,
        items: Vec<GridItem>,
        image_metas: Vec<Option<(i64, i64)>>,
        selected: Option<usize>,
        video_sidecars: std::collections::HashMap<String, std::path::PathBuf>,
        video_pin_blobs: Arc<std::collections::HashMap<std::path::PathBuf, Vec<u8>>>,
        folder_pin_map: std::collections::HashMap<String, crate::folder_thumb_pins::FolderPin>,
        folder_pin_cache: std::collections::HashMap<String, crate::catalog::CacheEntry>,
        collection_seed: Option<crate::auto_aspect_cache::AutoAspectCacheEntry>,
        auto_aspect_eligible_total: usize,
        page_edits: Option<(
            super::page_edit_snapshot::PageEditSnapshot,
            super::page_edit_snapshot::PageEditProjection,
        )>,
        page_identity_index: Arc<super::file_type_resume::PreparedPageIdentityIndex>,
    ) {
        self.install_collection_grid_items_with_thumbnail_sources_for_cause(
            items,
            image_metas,
            selected,
            video_sidecars,
            video_pin_blobs,
            folder_pin_map,
            folder_pin_cache,
            collection_seed,
            auto_aspect_eligible_total,
            page_edits,
            page_identity_index,
            AutoAspectResetCause::Reload,
        );
    }

    fn install_collection_grid_items_with_thumbnail_sources_for_cause(
        &mut self,
        items: Vec<GridItem>,
        image_metas: Vec<Option<(i64, i64)>>,
        selected: Option<usize>,
        video_sidecars: std::collections::HashMap<String, std::path::PathBuf>,
        video_pin_blobs: Arc<std::collections::HashMap<std::path::PathBuf, Vec<u8>>>,
        folder_pin_map: std::collections::HashMap<String, crate::folder_thumb_pins::FolderPin>,
        folder_pin_cache: std::collections::HashMap<String, crate::catalog::CacheEntry>,
        collection_seed: Option<crate::auto_aspect_cache::AutoAspectCacheEntry>,
        auto_aspect_eligible_total: usize,
        page_edits: Option<(
            super::page_edit_snapshot::PageEditSnapshot,
            super::page_edit_snapshot::PageEditProjection,
        )>,
        page_identity_index: Arc<super::file_type_resume::PreparedPageIdentityIndex>,
        cause: AutoAspectResetCause,
    ) {
        self.save_departing_session_grid_positions();
        self.retire_rating_navigation_owner();
        // A grid menu owns the old item generation. Do not let its saved row index operate on
        // the newly installed collection; a menu owned by another viewer context is untouched.
        if self
            .context_menu_idx
            .is_some_and(|owner| self.grid_context_menu_owner_is_current(owner))
        {
            self.context_menu_idx = None;
        }
        if let Some(session) = self.top_level_grid_view.collection_session_mut()
            && let Some(cancel) = session.video_worker_cancel.take()
        {
            cancel.store(true, Ordering::Release);
        }
        // The regular thumbnail pool belongs to this ViewerContextBundle. Rebuild it for the new
        // aggregate generation, but do not transfer ownership to the collection session: another
        // synthetic surface may intentionally reuse this pool after the collection is retired.
        self.bump_full_context_for_load();
        let image_worker_cancel = Arc::clone(&self.cancel_token);
        let (tx, rx) = std::sync::mpsc::channel();
        self.tx = tx.clone();
        self.rx = rx;
        self.display_epub_source = None;
        self.current_folder = None;
        self.archive_source_override = None;
        self.zip_nav = None;
        self.stack_view = None;
        self.stack_return_state = None;
        self.stack_mode_requested = false;
        self.stack_showing_flat = false;
        self.cancel_stack_script_pending();
        self.install_prepared_aggregate_items(
            crate::app::book_materialization::ProjectionRecipe::ExtractedResult(
                crate::app::book_materialization::ExtractedSurface::Collection,
            ),
            items,
            image_metas,
            page_identity_index,
        );
        self.invalidate_idx_state_and_queues();
        if let Some((snapshot, mut projection)) = page_edits {
            self.adopt_read_page_edit_presence(&snapshot);
            self.page_edit_snapshot = Some(Box::new(snapshot));
            self.adjustment_page_params = std::mem::take(&mut projection.adjustment);
            self.export_crop_page_settings = std::mem::take(&mut projection.export_crop);
            self.export_crop_pages = std::mem::take(&mut projection.export_crop_pages);
            self.view_trim_page_overrides = std::mem::take(&mut projection.view_trim);
            self.mask_pages = std::mem::take(&mut projection.mask);
            self.conceal_pages = std::mem::take(&mut projection.conceal);
            self.comic_pages = std::mem::take(&mut projection.comic);
            self.local_adjust_pages = std::mem::take(&mut projection.local_adjust);
        }
        self.reproject_page_edit_owners();
        self.metadata_cache.clear();
        self.caption_display.clear();
        self.auto_tag_display.clear();
        self.exif_cache.clear();
        self.xmp_cache.clear();
        self.clear_tags_cache();
        self.folder_pin_map = folder_pin_map;
        self.initialize_converted_archive_cache_paths();
        self.video_thumb_overrides = video_sidecars;
        self.cancel_search_pending();
        self.search_filter = None;
        self.clear_search_draft_on_end(crate::ui_pinned_search::PinnedSearchKind::Local);

        self.move_grid_cursor(selected, crate::app::GridCursorIntent::Automatic);
        self.grid_scroll.set_reveal_requested(selected.is_some());
        if selected.is_none() {
            self.grid_scroll.set_position(0.0);
        }
        self.rebuild_visible_indices();
        self.prewarm_grid_tags();

        // Prepared WebP uses the same full-path Seeded#pin key as search/smart-folder rows.
        // No catalog open/write or image decoding is performed during UI installation.
        let cache_map = Arc::new(std::sync::RwLock::new(folder_pin_cache));
        self.current_color_cache_map = Some(Arc::clone(&cache_map));
        self.current_color_catalog = None;
        self.reset_and_seed_auto_aspect_with_seed_for_cause(
            &cache_map,
            collection_seed,
            Some(auto_aspect_eligible_total),
            cause,
        );
        self.cache_gen_total = 0;
        self.cache_gen_done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let initial_display_px = super::compute_display_px(
            self.last_cell_size,
            self.last_cell_h,
            self.last_pixels_per_point,
        );
        self.display_px_shared
            .store(initial_display_px, Ordering::Relaxed);

        if self.items.is_empty() {
            self.thumbnail_pool_catalog = super::ThumbnailPoolCatalog::None;
            self.reload_queue = None;
            self.heavy_io_queue = None;
            return;
        }

        let reload_queue: Arc<super::NotifyQueue> =
            Arc::new((std::sync::Mutex::new(Vec::new()), std::sync::Condvar::new()));
        let heavy_io_queue: Arc<super::NotifyQueue> =
            Arc::new((std::sync::Mutex::new(Vec::new()), std::sync::Condvar::new()));
        self.thumbnail_pool_catalog = super::ThumbnailPoolCatalog::Collection;
        self.reload_queue = Some(Arc::clone(&reload_queue));
        self.heavy_io_queue = Some(Arc::clone(&heavy_io_queue));
        self.spawn_thumbnail_workers(
            &tx,
            image_worker_cancel,
            reload_queue,
            heavy_io_queue,
            cache_map,
            None,
            self.folder_thumb_pin_db.clone(),
        );

        let video_items = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| match item {
                GridItem::Video(path) => Some((
                    index,
                    path.clone(),
                    self.image_metas
                        .get(index)
                        .and_then(|meta| *meta)
                        .map_or(0, |(_, size)| size.max(0) as u64),
                )),
                _ => None,
            })
            .collect::<Vec<_>>();
        if !video_items.is_empty() {
            let video_worker_cancel = Arc::new(AtomicBool::new(false));
            self.spawn_video_thread(
                tx,
                Arc::clone(&video_worker_cancel),
                video_items,
                self.video_thumb_overrides.clone(),
                video_pin_blobs,
            );
            if let Some(session) = self.top_level_grid_view.collection_session_mut() {
                session.video_worker_cancel = Some(video_worker_cancel);
            }
        }
    }
}

fn source_scope_contains(
    scope: &crate::delete_worker::DeleteSourceScope,
    source: &std::path::Path,
) -> bool {
    let source_key = crate::path_key::normalize_keep_drive(source);
    let (root, tree) = match scope {
        crate::delete_worker::DeleteSourceScope::Exact(path) => {
            (crate::path_key::normalize_keep_drive(path), false)
        }
        crate::delete_worker::DeleteSourceScope::Tree(path) => {
            (crate::path_key::normalize_keep_drive(path), true)
        }
    };
    source_key == root
        || tree
            && source_key
                .strip_prefix(root.trim_end_matches('/'))
                .is_some_and(|suffix| suffix.starts_with('/'))
}

fn collection_grid_prepare_result_event(
    stamp: CollectionGridRequestStamp,
    revision: u64,
    outcome: &'static str,
) {
    if !crate::perf::is_enabled() {
        return;
    }
    crate::perf_event!(
        "collection",
        "prepare_result",
        seq = 0,
        {
            "collection_id": stamp.collection_id.as_uuid(),
            "request_generation": stamp.surface_generation,
            "revision": revision,
            "outcome": if outcome == "ok" { crate::safe_format!("ok") } else { crate::safe_format!("{outcome}") },
        },
    );
}

fn collection_grid_error(error: &CollectionStoreError) -> String {
    error.user_message()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::collection_store::{
        CollectionRegistration, CollectionResolvedKind, CollectionStoreRuntime,
    };
    use crate::grid_item::ThumbnailState;

    #[test]
    fn grid_folder_enter_and_gamepad_defer_visible_effects_until_adoption() {
        for gamepad in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().join("history-folder");
            std::fs::create_dir(&folder).unwrap();
            app.settings.detached_viewer_open_images_in_window = false;
            // Image-folder auto-open also requires the master container auto-open setting.
            app.settings.auto_fullscreen_zip_pdf = true;
            app.settings.auto_fullscreen_image_folders = true;
            app.install_new_items(vec![GridItem::Folder(folder.clone())], vec![None]);
            app.visible_indices = vec![0];
            app.selected = Some(0);
            crate::app::tests::install_reading_history_surface_for_test(&mut app);
            let previous = crate::app::tests::reading_history_return_for_test(
                app.tmp.path().join("previous-book.zip"),
            );
            app.reading_history_return_from = Some(previous.clone());
            app.settings.rating_filter = [false, false, false, false, false, true];
            app.rating_cache.insert(0, 5);
            app.settings.facet_filter.exts.insert("jpg".into());
            let expected_return = app.capture_reading_history_book_return(&folder);
            let facet = app.settings.facet_filter.clone();
            let route = app.facet_navigation.clone();
            let history = app.folder_nav_history_snapshot();
            let ctx = egui::Context::default();

            let nav = if gamepad {
                app.handle_gamepad_grid_accept(&ctx)
            } else {
                app.accept_grid_container_open(&ctx, 0)
            };
            let Some(crate::ui_main::AddressBarNav::GridFolder(intent)) = nav else {
                panic!("folder activation must carry deferred effects (gamepad={gamepad})");
            };
            assert_eq!(intent.path, folder);
            assert!(matches!(
                intent.source,
                super::super::GridVirtualOpenSource::Direct
            ));
            assert_eq!(
                intent
                    .effects
                    .reading_history_return_from
                    .as_deref()
                    .cloned(),
                expected_return
            );
            assert_eq!(
                intent.effects.rating_suppression.as_deref().cloned(),
                Some((folder, app.settings.rating_filter))
            );
            assert!(!intent.effects.suppress_rating_filter);
            assert!(!intent.effects.suppress_facet_filter);
            assert!(intent.effects.auto_fullscreen);
            // Dropping a losing candidate must leave the still-visible surface intact.
            drop(intent);
            assert_eq!(app.reading_history_return_from, Some(previous));
            assert!(app.rating_filter_suppressed_at.is_none());
            assert!(!app.pending_auto_fs_open);
            assert_eq!(app.settings.facet_filter, facet);
            assert_eq!(app.facet_navigation, route);
            assert_eq!(app.folder_nav_back_stack, history.back_stack);
            assert_eq!(app.folder_nav_forward_stack, history.forward_stack);
        }
    }

    #[test]
    fn grid_folder_rating_suppression_uses_admitted_session_value_at_commit() {
        for (admitted, later) in [(5, 0), (0, 5)] {
            let mut app = crate::app::setup_app_for_test();
            let folder = app.tmp.path().join("session-rated-folder");
            app.install_new_items(vec![GridItem::Folder(folder.clone())], vec![None]);
            app.settings.rating_filter = [false, false, false, false, false, true];
            // Session writes override both the mounted cache and the shared DB.
            let key = app.rating_path_key(0).unwrap();
            app.rating_db.as_ref().unwrap().set(&key, later).unwrap();
            app.rating_cache.insert(0, later);
            app.record_rating_session_write(key.clone(), admitted, true);
            let effects = app.capture_grid_folder_open_effects(0, &folder, false);
            assert_eq!(
                effects.rating_suppression.as_deref().cloned(),
                (admitted == 5).then(|| (folder.clone(), app.settings.rating_filter))
            );
            app.record_rating_session_write(key.clone(), later, true);
            app.rating_db.as_ref().unwrap().set(&key, later).unwrap();
            app.rating_cache.insert(0, later);
            app.commit_grid_virtual_open_effects(&folder, effects);
            assert_eq!(
                app.rating_filter_suppressed_at,
                (admitted == 5).then(|| (folder.clone(), app.settings.rating_filter)),
                "adoption must not repeat the path/DB or session rating decision"
            );
        }
    }

    #[test]
    fn grid_collection_folder_carries_owner_without_applying_effects() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("registered-folder");
        std::fs::create_dir(&folder).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        app.settings.detached_viewer_open_images_in_window = false;
        let collection =
            collection_with_sources(&client, &[(folder.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());
        app.settings.rating_filter = [false, false, false, false, false, true];
        app.rating_cache.insert(0, 5);
        let previous = crate::app::tests::reading_history_return_for_test(
            temp.path().join("previous-book.zip"),
        );
        app.reading_history_return_from = Some(previous.clone());
        let expected_owner = app.collection_grid_physical_load_owner(0, &folder).unwrap();

        let crate::ui_main::AddressBarNav::GridFolder(intent) =
            app.grid_physical_navigation(0, folder.clone(), false)
        else {
            panic!("Collection folder must carry deferred effects");
        };
        let super::super::GridVirtualOpenSource::Collection(owner) = intent.source else {
            panic!("Collection folder must keep its physical load owner");
        };
        assert_eq!(owner.stamp, expected_owner.stamp);
        assert_eq!(owner.anchor, expected_owner.anchor);
        assert!(app.collection_grid_physical_load_owner_is_current(&owner, &folder));
        assert!(intent.effects.reading_history_return_from.is_none());
        assert!(!intent.effects.suppress_facet_filter);
        assert_eq!(app.reading_history_return_from, Some(previous));
        assert!(app.rating_filter_suppressed_at.is_none());
        app.commit_grid_virtual_open_effects(&folder, intent.effects);
        assert!(app.reading_history_return_from.is_none());
        assert_eq!(
            app.rating_filter_suppressed_at,
            Some((folder, app.settings.rating_filter))
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn g1_collection_real_handler_reopen_preserves_vertical_flow_and_book_return() {
        use crate::app::book_materialization::{ExtractedSurface, ProjectionRecipe};
        use crate::settings::{ReadingDirection, ReadingFlow, SpreadMode};
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.auto_fullscreen_image_folders = true;
        app.settings.auto_fullscreen_zip_pdf = true;
        app.settings.default_spread_mode = SpreadMode::RtlCover;
        app.settings.default_reading_flow = ReadingFlow::Vertical;
        app.settings.default_reading_direction = ReadingDirection::Rtl;
        let book = temp.path().join("collection-a2-original-book");
        std::fs::create_dir_all(&book).unwrap();
        let pages = [book.join("01.png"), book.join("02.png")];
        for page in &pages {
            image::RgbImage::new(2, 3).save(page).unwrap();
        }
        app.load_folder_and_finish_for_test(book.clone());
        app.settle_open_path_classification_for_test();
        app.finish_page_identity_preparation_for_test();
        assert!(matches!(app.projection_recipe, ProjectionRecipe::Book(_)));
        assert_eq!(app.spread_mode, SpreadMode::RtlCover);
        assert_eq!(app.reading_flow, ReadingFlow::Vertical);
        let collection = collection_with_sources(
            &client,
            &pages.map(|page| (page, CollectionResolvedKind::Image)),
        );
        app.open_collection_grid_from_navigation(collection.collection_id());
        wait_for_grid(&mut app, collection.collection_id());
        assert_eq!(
            app.extracted_result_surface(),
            Some(ExtractedSurface::Collection)
        );
        // Released Collection root installation retains the mounted reader's flow.
        assert_eq!(app.reading_flow, ReadingFlow::Vertical);
        let ctx = egui::Context::default();
        for _ in 0..2 {
            app.open_fullscreen(0, crate::app::HistoryTrigger::UserChosen);
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.spread_mode, SpreadMode::Single);
            assert_eq!(app.reading_flow, ReadingFlow::Vertical);
            app.apply_fullscreen_spread_mode(&ctx, 0, SpreadMode::RtlCover);
            assert_eq!(app.spread_mode, SpreadMode::Rtl);
            assert_eq!(app.reading_flow, ReadingFlow::Vertical);
            app.close_fullscreen();
        }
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
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn audit_collection_grid_readers_with_foreign_writers() {
        crate::page_edit_write_epoch::with_foreign_scoped_writers(|| {
            phase_a_collection_mask_is_projected_for_accepted_revision();
            phase_a_collection_install_projects_zip_page_key();
            phase_a2_collection_prepare_rejects_external_edit_after_worker_read();
        });
    }

    fn recv<T>(receiver: crossbeam_channel::Receiver<Result<T, CollectionStoreError>>) -> T {
        receiver
            .recv_timeout(Duration::from_secs(3))
            .expect("collection actor reply")
            .expect("collection actor operation")
    }

    fn start_ready_app(
        db_path: &Path,
    ) -> (
        crate::app::AppTestEnvForTest,
        crate::collection_store::CollectionStoreClient,
    ) {
        let runtime =
            CollectionStoreRuntime::start_at(db_path.to_path_buf()).expect("collection runtime");
        let client = runtime.client();
        let mut app = crate::app::setup_app_for_test();
        app.install_collection_runtime(runtime);
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !matches!(app.collection_store_client_for_read(), Ok(Some(_))) {
            assert!(
                Instant::now() < deadline,
                "collection runtime did not become ready"
            );
            app.poll_collection_ui(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        (app, client)
    }

    fn wait_for_grid(app: &mut App, collection_id: CollectionId) {
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.poll_collection_ui(&ctx);
            app.poll_collection_grid(&ctx);
            app.poll_collection_history_transition(&ctx);
            app.poll_sidecar_restore(&ctx);
            let ready = app
                .top_level_grid_view
                .collection_session()
                .is_some_and(|session| {
                    session.identity.collection_id == collection_id
                        && matches!(
                            session.load,
                            CollectionGridLoadState::Ready(_) | CollectionGridLoadState::Empty(_)
                        )
                        && session.installed_items_generation == Some(app.items_generation)
                });
            if ready && !app.sidecar_restore_active() {
                return;
            }
            assert!(Instant::now() < deadline, "collection Grid did not settle");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn collection_auto_aspect_reload_preserves_origin_and_other_collection_renews_it() {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("page.png");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.settings.thumb_aspect_auto = true;
        let snapshot =
            collection_with_sources(&client, &[(image.clone(), CollectionResolvedKind::Image)]);
        let open_input = Instant::now();
        app.last_input_at = Some(open_input);
        app.open_collection_grid_from_navigation(snapshot.collection_id());
        let opened_at = app.auto_aspect.generation_started_at;
        assert!(opened_at.unwrap() >= open_input);
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_eq!(
            app.auto_aspect.generation_started_at, opened_at,
            "arrival must retain the origin established by the empty root install"
        );

        let old_start = Instant::now() - Duration::from_secs(2);
        app.auto_aspect.generation_started_at = Some(old_start);
        app.last_input_at = Some(Instant::now());
        let ctx = egui::Context::default();
        app.reload_top_level_grid(&ctx);
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_eq!(app.auto_aspect.generation_started_at, Some(old_start));
        app.last_input_at = Some(Instant::now());
        app.auto_aspect.current = None;
        app.auto_aspect.samples.insert(0, 1.5);
        app.thumbnails
            .fill(crate::grid_item::ThumbnailState::Failed);
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, None);
        assert!(app.auto_aspect.streak.is_none());

        app.invalidate_current_collection_grid_sources(&[
            crate::delete_worker::DeleteSourceScope::Exact(image),
        ]);
        assert_eq!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .installed_items_generation,
            None
        );
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_eq!(app.auto_aspect.generation_started_at, Some(old_start));

        let other = recv(
            client
                .create_collection("Other aspect listing".into())
                .unwrap(),
        );
        let input = Instant::now();
        app.last_input_at = Some(input);
        app.open_collection_grid_from_navigation(other.collection_id());
        let other_opened_at = app.auto_aspect.generation_started_at;
        assert!(other_opened_at.unwrap() >= input);
        wait_for_grid(&mut app, other.collection_id());
        assert_eq!(app.auto_aspect.generation_started_at, other_opened_at);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_auto_aspect_root_selection_keeps_guard_and_other_collection_navigates() {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("page.png");
        image::RgbImage::new(2, 3).save(&image).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.settings.thumb_aspect_auto = true;
        app.auto_aspect_cache_db = None;
        app.collection_auto_aspect_cache = None;
        let first =
            collection_with_sources(&client, &[(image.clone(), CollectionResolvedKind::Image)]);
        let second = collection_with_sources(&client, &[(image, CollectionResolvedKind::Image)]);
        app.open_collection_grid_from_navigation(first.collection_id());
        wait_for_grid(&mut app, first.collection_id());
        let started = Instant::now() - Duration::from_secs(2);
        app.auto_aspect.generation_started_at = Some(started);
        app.last_input_at = Some(Instant::now());
        let generation = app.items_generation;
        // Same request entry used by mouse menu, toolbar, manager and keyboard selection.
        app.open_collection_grid_from_navigation(first.collection_id());
        assert_eq!(app.auto_aspect.generation_started_at, Some(started));
        wait_for_grid(&mut app, first.collection_id());
        assert_ne!(app.items_generation, generation);
        assert_eq!(app.auto_aspect.generation_started_at, Some(started));
        app.auto_aspect.reset_decision_only();
        app.auto_aspect.samples.clear();
        app.auto_aspect.samples.insert(0, 1.5);
        app.thumbnails.fill(ThumbnailState::Failed);
        app.last_input_at = Some(Instant::now());
        app.maybe_apply_auto_aspect(false);
        assert_eq!(app.auto_aspect.current, None);
        assert!(app.auto_aspect.streak.is_none());
        app.last_input_at = Some(Instant::now() - Duration::from_millis(510));
        app.maybe_apply_auto_aspect(false);
        assert_eq!(
            app.auto_aspect.current,
            Some(crate::settings::ThumbAspect::Portrait2x3)
        );

        let input = Instant::now();
        app.last_input_at = Some(input);
        app.open_collection_grid_from_navigation(second.collection_id());
        assert!(app.auto_aspect.generation_started_at.unwrap() >= input);
        wait_for_grid(&mut app, second.collection_id());
        app.auto_aspect.reset_decision_only();
        app.auto_aspect.samples.clear();
        app.auto_aspect.samples.insert(0, 1.5);
        app.thumbnails.fill(ThumbnailState::Failed);
        app.maybe_apply_auto_aspect(false);
        assert_eq!(
            app.auto_aspect.current,
            Some(crate::settings::ThumbAspect::Portrait2x3)
        );
        app.shutdown_collection_runtime_for_exit();
    }

    /// §1.851 follow-up: the File menu "最新の情報に更新" (`reload_top_level_grid`) on the
    /// collection root reclassifies sources in both directions, even though the actor revision
    /// does not change, and the "remove all missing" count follows it.
    #[test]
    fn collection_reload_reclassifies_missing_and_restored_sources_at_same_revision() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let folder = temp.path().join("album");
        let renamed = temp.path().join("album-renamed");
        std::fs::create_dir(&folder).unwrap();
        let image = folder.join("a.png");
        std::fs::write(&image, b"png").unwrap();
        let snapshot =
            collection_with_sources(&client, &[(image.clone(), CollectionResolvedKind::Image)]);
        let revision = snapshot.revision();
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_eq!(app.items, vec![GridItem::Image(image.clone())]);
        assert_eq!(app.collection_grid_missing_removal().count(), Some(0));

        let ctx = egui::Context::default();
        let assert_revision = |app: &App| {
            assert_eq!(
                app.top_level_grid_view
                    .collection_session()
                    .unwrap()
                    .prepared()
                    .unwrap()
                    .collection_revision,
                revision
            );
        };

        std::fs::rename(&folder, &renamed).unwrap();
        let generation = app.items_generation;
        app.reload_top_level_grid(&ctx);
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_ne!(app.items_generation, generation);
        assert_revision(&app);
        assert!(matches!(
            app.items.as_slice(),
            [GridItem::CollectionPlaceholder {
                reason: crate::grid_item::CollectionPlaceholderReason::Missing,
                ..
            }]
        ));
        assert_eq!(app.collection_grid_missing_removal().count(), Some(1));

        std::fs::rename(&renamed, &folder).unwrap();
        let generation = app.items_generation;
        app.reload_top_level_grid(&ctx);
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_ne!(app.items_generation, generation);
        assert_revision(&app);
        assert_eq!(app.items, vec![GridItem::Image(image)]);
        assert_eq!(app.collection_grid_missing_removal().count(), Some(0));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn section1182_collection_reload_restores_only_visible_selection() {
        for local_search in [false, true] {
            let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            let first = temp.path().join("a.png");
            let second = temp.path().join("b.png");
            let older = temp.path().join("c.png");
            for path in [&first, &second, &older] {
                std::fs::write(path, b"png").unwrap();
            }
            let old = std::time::SystemTime::now() - Duration::from_secs(10 * 86_400);
            let set_old_date = |path: &Path| {
                std::fs::File::options()
                    .write(true)
                    .open(path)
                    .unwrap()
                    .set_modified(old)
                    .unwrap();
            };
            set_old_date(&older);
            let snapshot = collection_with_sources(
                &client,
                &[
                    (first.clone(), CollectionResolvedKind::Image),
                    (second.clone(), CollectionResolvedKind::Image),
                    (older, CollectionResolvedKind::Image),
                ],
            );
            app.open_collection_grid(snapshot.collection_id(), None);
            wait_for_grid(&mut app, snapshot.collection_id());

            let source_index = |app: &App, source: &Path| {
                app.items
                    .iter()
                    .position(
                        |item| matches!(item, GridItem::Image(path) if path.as_path() == source),
                    )
                    .unwrap()
            };
            let first_index = source_index(&app, &first);
            let second_index = source_index(&app, &second);
            app.settings.facet_filter.date_preset =
                Some(crate::settings::FacetDatePreset::Last3Days);
            if local_search {
                app.search_filter = Some([first_index, second_index].into_iter().collect());
            }
            app.rebuild_visible_indices();
            assert_eq!(app.visible_indices.len(), 2);
            assert!(app.idx_visible(first_index));
            assert!(app.idx_visible(second_index));
            app.checked = [first_index, second_index].into_iter().collect();
            app.move_grid_cursor(Some(second_index), crate::app::GridCursorIntent::Automatic);

            // The currently installed projection still contains both rows. The new
            // prepare reads b's older timestamp and excludes it from the date filter.
            set_old_date(&second);
            let generation = app.items_generation;
            let reordered = recv(
                client
                    .reorder_manual(
                        snapshot.collection_id(),
                        snapshot.revision(),
                        snapshot
                            .entries
                            .iter()
                            .rev()
                            .map(|entry| entry.id)
                            .collect(),
                    )
                    .expect("reorder request"),
            );
            poll_until(&mut app, "collection reorder did not refresh", |app| {
                app.top_level_grid_view
                    .collection_session()
                    .is_some_and(|session| session.accepted_revision == reordered.revision())
            });
            assert_ne!(app.items_generation, generation);
            let kept = source_index(&app, &first);
            let hidden = source_index(&app, &second);
            assert_eq!(app.items.len(), 3);
            assert_eq!(app.visible_indices, vec![kept]);
            assert_eq!(app.checked, std::collections::HashSet::from([kept]));
            assert_eq!(app.selected, Some(kept));
            assert_eq!(app.grid_selection_indices(), vec![kept]);
            let targets = app.collect_checked_delete_targets();
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0].path(), first.as_path());
            assert_eq!(
                app.search_filter
                    .as_ref()
                    .map(|filter| filter.matches.clone()),
                local_search.then(|| [kept, hidden].into_iter().collect())
            );
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    fn section1182_collection_reload_operations_only_target_visible_adjustments() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let first = temp.path().join("a.png");
        let hidden = temp.path().join("b.png");
        let third = temp.path().join("c.png");
        for path in [&first, &hidden, &third] {
            image::RgbImage::from_pixel(8, 8, image::Rgb([255, 0, 0]))
                .save(path)
                .unwrap();
        }
        let snapshot = collection_with_sources(
            &client,
            &[
                (first.clone(), CollectionResolvedKind::Image),
                (hidden.clone(), CollectionResolvedKind::Image),
                (third.clone(), CollectionResolvedKind::Image),
            ],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let source_index = |app: &App, source: &Path| {
            app.items
                .iter()
                .position(|item| matches!(item, GridItem::Image(path) if path.as_path() == source))
                .unwrap()
        };
        let params = crate::adjustment::AdjustParams {
            brightness: 31.0,
            ..Default::default()
        };
        for idx in 0..app.items.len() {
            app.set_page_params(idx, params.clone());
        }
        app.settings
            .facet_filter
            .edits
            .insert(crate::settings::FacetEditFlag::Adjustment);
        app.rebuild_visible_indices();
        assert_eq!(app.visible_indices, [0, 1, 2]);
        app.checked = [0, 1, 2].into_iter().collect();
        let hidden_index = source_index(&app, &hidden);
        app.move_grid_cursor(Some(hidden_index), crate::app::GridCursorIntent::Automatic);
        app.clear_page_params(hidden_index);
        assert!(!app.grid_edit_badges(hidden_index).page_override);
        assert_eq!(app.visible_indices, [0, 1, 2]);
        assert_eq!(app.checked.len(), 3);

        let generation = app.items_generation;
        // A collection revision refresh retains the old binding and its checks.
        let reordered = recv(
            client
                .reorder_manual(
                    snapshot.collection_id(),
                    snapshot.revision(),
                    snapshot
                        .entries
                        .iter()
                        .rev()
                        .map(|entry| entry.id)
                        .collect(),
                )
                .expect("reorder request"),
        );
        poll_until(&mut app, "collection reload did not install", |app| {
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| session.accepted_revision == reordered.revision())
        });
        assert_ne!(app.items_generation, generation);
        assert_eq!(app.items.len(), 3);
        let kept = std::collections::HashSet::from([
            source_index(&app, &first),
            source_index(&app, &third),
        ]);
        assert_eq!(
            app.visible_indices
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>(),
            kept
        );
        assert_eq!(app.checked, kept);
        assert_eq!(app.checked.len(), 2);
        assert!(app.selected.is_some_and(|idx| app.idx_visible(idx)));
        let mut targets: Vec<_> = app
            .collect_checked_delete_targets()
            .into_iter()
            .map(|target| target.into_path())
            .collect();
        targets.sort();
        let mut clipboard = app.collect_shell_clipboard_paths().unwrap();
        clipboard.sort();
        assert_eq!(targets, vec![first.clone(), third.clone()]);
        assert_eq!(clipboard, vec![first, third]);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_missing_removal_availability_rejects_retained_stale_and_busy_listings() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        assert!(matches!(
            app.collection_grid_missing_removal(),
            CollectionMissingRemovalAvailability::NotOffered
        ));
        let snapshot = collection_with_sources(
            &client,
            &[(
                temp.path().join("missing.png"),
                CollectionResolvedKind::Image,
            )],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let target = app.collection_grid_content_target().unwrap();
        let prepared = Arc::clone(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .prepared()
                .unwrap(),
        );
        let CollectionMissingRemovalAvailability::Ready {
            target: ready,
            entries,
        } = app.collection_grid_missing_removal()
        else {
            panic!("ready missing references")
        };
        assert_eq!(target, ready);
        assert_eq!(entries.len(), 1);
        assert!(Arc::ptr_eq(&entries, &prepared.removable_missing));
        let unavailable = |app: &App, reason: GridSortLockReason| {
            assert!(
                matches!(app.collection_grid_missing_removal(), CollectionMissingRemovalAvailability::Unavailable { count: None, reason: actual } if actual == reason.tooltip())
            );
        };
        let lease = || {
            crate::collection_store::CollectionReadLease::dormant(
                crate::collection_store::CollectionReadScope::app_global("grid"),
            )
        };
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::RequestNeeded {
            installed: Some(Arc::clone(&prepared)),
            lease: lease(),
        };
        unavailable(&app, GridSortLockReason::CollectionLoading);
        let (_snapshot_tx, snapshot_rx) = crossbeam_channel::unbounded();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Snapshot {
            stamp: target.stamp,
            minimum_revision: target.expected_revision,
            lease: lease(),
            queued_at: None,
            installed: Some(Arc::clone(&prepared)),
            receiver: snapshot_rx,
        };
        unavailable(&app, GridSortLockReason::CollectionLoading);
        let (_prepare_tx, prepare_rx) = std::sync::mpsc::channel();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Preparing {
            stamp: target.stamp,
            exact_revision: target.expected_revision,
            lease: lease(),
            installed: Some(Arc::clone(&prepared)),
            cancel: Arc::new(AtomicBool::new(false)),
            receiver: prepare_rx,
        };
        unavailable(&app, GridSortLockReason::CollectionLoading);
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Failed {
            message: "failure".into(),
            installed: Some(Arc::clone(&prepared)),
        };
        unavailable(&app, GridSortLockReason::CollectionFailed);
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Deleted {
            installed: Some(Arc::clone(&prepared)),
        };
        unavailable(&app, GridSortLockReason::CollectionDeleted);
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Ready(
            CollectionGridInstalledPresentation::without_thumbnail_sources(Arc::clone(&prepared)),
        );
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .wanted_revision += 1;
        unavailable(&app, GridSortLockReason::CollectionStale);
        app.fullscreen_idx = Some(0);
        unavailable(&app, GridSortLockReason::CollectionViewerDeferred);
        app.fullscreen_idx = None;
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .wanted_revision = prepared.collection_revision;
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .installed_items_generation = None;
        unavailable(&app, GridSortLockReason::CollectionStale);
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .installed_items_generation = Some(app.items_generation);
        let mut wrong = (*prepared).clone();
        wrong.collection_id = CollectionId::new();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Ready(
            CollectionGridInstalledPresentation::without_thumbnail_sources(Arc::new(wrong)),
        );
        unavailable(&app, GridSortLockReason::CollectionStale);
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Ready(
            CollectionGridInstalledPresentation::without_thumbnail_sources(Arc::clone(&prepared)),
        );
        app.collection_ui.set_read_phase_for_test(true);
        assert!(matches!(
            app.collection_grid_missing_removal(),
            CollectionMissingRemovalAvailability::Unavailable {
                count: Some(1),
                reason: "コレクションを現在編集できません"
            }
        ));
        app.collection_ui.set_read_phase_for_test(false);
        let view = Arc::new(crate::filename_stack::StackView::build(
            temp.path().to_path_buf(),
            vec![],
            vec![],
            vec![],
            '_',
            crate::settings::SortOrder::FileName,
        ));
        app.stack_view = Some(Arc::clone(&view));
        app.stack_return_state =
            Some(crate::filename_stack_ui::StackReturnState::Refreshing { view });
        assert!(!app.grid_item_input_allowed());
        assert!(matches!(
            app.collection_grid_missing_removal(),
            CollectionMissingRemovalAvailability::Unavailable {
                count: Some(1),
                reason: "処理中…"
            }
        ));
        app.stack_view = None;
        app.stack_return_state = None;
        let mut empty = (*prepared).clone();
        empty.removable_missing = Arc::from([]);
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Empty(
            CollectionGridInstalledPresentation::without_thumbnail_sources(Arc::new(empty)),
        );
        assert!(matches!(
            app.collection_grid_missing_removal(),
            CollectionMissingRemovalAvailability::Unavailable {
                count: Some(0),
                reason: "見つからない項目はありません"
            }
        ));
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Ready(
            CollectionGridInstalledPresentation::without_thumbnail_sources(Arc::clone(&prepared)),
        );
        app.request_collection_grid_remove(CollectionGridRemoveTarget {
            stamp: target.stamp,
            expected_revision: target.expected_revision,
            entry_ids: vec![prepared.entries[0].entry_id],
        });
        assert!(matches!(
            app.collection_grid_missing_removal(),
            CollectionMissingRemovalAvailability::Unavailable {
                count: Some(1),
                reason: "コレクションを現在編集できません"
            }
        ));
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .position = CollectionGridPosition::PhysicalSource {
            entry_id: prepared.entries[0].entry_id,
            source_key: prepared.entries[0].source_key.clone(),
            path: temp.path().to_path_buf(),
        };
        assert!(matches!(
            app.collection_grid_missing_removal(),
            CollectionMissingRemovalAvailability::NotOffered
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_missing_removal_counts_hidden_types_after_worker_install() {
        use crate::file_type_visibility::FileTypeCategory;
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(
            &client,
            &[
                (
                    temp.path().join("hidden.png"),
                    CollectionResolvedKind::Image,
                ),
                (temp.path().join("hidden.zip"), CollectionResolvedKind::Zip),
                (
                    temp.path().join("visible.jpg"),
                    CollectionResolvedKind::Image,
                ),
            ],
        );
        app.settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        app.settings
            .file_type_visibility
            .excluded_categories
            .insert(FileTypeCategory::Zip);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_eq!(app.items.len(), 1);
        let CollectionMissingRemovalAvailability::Ready { entries, .. } =
            app.collection_grid_missing_removal()
        else {
            panic!("hidden Missing references must still be offered")
        };
        assert_eq!(entries.len(), 3);
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.entry_id)
                .collect::<Vec<_>>(),
            snapshot
                .entries
                .iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>()
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn collection_remove_large_success_preserves_survivors_and_sibling_context() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let keep = temp.path().join("keep.png");
        std::fs::write(&keep, b"keep").unwrap();
        let snapshot = collection_with_sources(&client, &[(keep, CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let mut prepared = (**app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .prepared()
            .unwrap())
        .clone();
        let keep = prepared.entries[0].clone();
        let mut entries = vec![keep.clone()];
        let mut removed = Vec::with_capacity(10_001);
        for index in 0..10_000 {
            let path = temp.path().join(format!("missing-{index}.png"));
            let mut entry = keep.clone();
            entry.entry_id = CollectionEntryId::new();
            entry.source_key =
                crate::collection_store::CollectionSourcePath::from_trusted(path.clone())
                    .unwrap()
                    .key()
                    .clone();
            entry.source_path = path.clone();
            entry.availability = crate::collection_store::CollectionSourcePreparation::Missing;
            entry.item = GridItem::CollectionPlaceholder {
                path,
                last_known_kind: CollectionResolvedKind::Image,
                reason: crate::grid_item::CollectionPlaceholderReason::Missing,
            };
            removed.push(entry.entry_id);
            entries.push(entry);
        }
        // A removed registration may be hidden by the display policy and have no row index.
        removed.push(CollectionEntryId::new());
        prepared.entries = entries.into();
        prepared.registered_total = prepared.entries.len() + 1;
        let prepared = Arc::new(prepared);
        app.items = prepared
            .entries
            .iter()
            .map(|entry| entry.item.clone())
            .collect();
        app.image_metas = vec![None; app.items.len()];
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Ready(
            CollectionGridInstalledPresentation::without_thumbnail_sources(Arc::clone(&prepared)),
        );
        app.selected = Some(0);
        app.checked = [0, 1, 10_000].into_iter().collect();
        let stamp = app.collection_grid_content_target().unwrap().stamp;
        let sibling = app.build_window_context_for_test(1853, |owner| {
            owner.items = vec![keep.item.clone()];
            owner.visible_indices = vec![0];
            owner.selected = Some(0);
            owner.checked.insert(0);
        });
        let sibling_state = |owner: &App| {
            (
                owner.items.clone(),
                owner.visible_indices.clone(),
                owner.items_generation,
                owner.selected,
                owner.checked.clone(),
            )
        };
        let before = app
            .with_viewer_context_state(sibling, |owner| sibling_state(owner))
            .unwrap();
        app.apply_collection_grid_remove_success(stamp, &removed);
        assert_eq!(app.selected, Some(0));
        assert_eq!(app.checked, [0].into_iter().collect());
        assert_eq!(
            app.with_viewer_context_state(sibling, |owner| sibling_state(owner))
                .unwrap(),
            before
        );
        app.selected = Some(10_000);
        app.apply_collection_grid_remove_success(stamp, &removed);
        assert_eq!(app.selected, None);
        assert_eq!(app.checked, [0].into_iter().collect());
        assert_eq!(
            app.with_viewer_context_state(sibling, |owner| sibling_state(owner))
                .unwrap(),
            before
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn collection_missing_remove_revision_watch_reprepares_each_context_independently() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let keep = temp.path().join("keep.png");
        std::fs::write(&keep, b"keep").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(
            &client,
            &[
                (keep.clone(), CollectionResolvedKind::Image),
                (
                    temp.path().join("missing.png"),
                    CollectionResolvedKind::Image,
                ),
            ],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let prepared = Arc::clone(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .prepared()
                .unwrap(),
        );
        let items = app.items.clone();
        let sibling = app.build_window_context_for_test(1854, |owner| {
            owner.top_level_grid_view.begin(
                TopLevelGridSurface::Collection(CollectionGridIdentity {
                    collection_id: prepared.collection_id,
                }),
                None,
            );
            owner.items = items;
            owner.image_metas = vec![None; owner.items.len()];
            owner.visible_indices = vec![0, 1];
            owner.selected = Some(0);
            owner.checked.insert(0);
            let generation = owner.items_generation;
            let session = owner.top_level_grid_view.collection_session_mut().unwrap();
            session.accepted_revision = prepared.collection_revision;
            session.wanted_revision = prepared.collection_revision;
            session.installed_items_generation = Some(generation);
            session.watch = Some(client.subscribe().unwrap());
            session.load = CollectionGridLoadState::Ready(
                CollectionGridInstalledPresentation::without_thumbnail_sources(Arc::clone(
                    &prepared,
                )),
            );
        });
        let CollectionMissingRemovalAvailability::Ready { target, entries } =
            app.collection_grid_missing_removal()
        else {
            panic!("one removable Missing")
        };
        let ids = entries
            .iter()
            .map(|entry| entry.entry_id)
            .collect::<Vec<_>>();
        app.checked.insert(0);
        app.selected = Some(0);
        let result = recv(
            client
                .remove_entries(
                    snapshot.collection_id(),
                    target.expected_revision,
                    ids.clone(),
                )
                .unwrap(),
        );
        app.apply_collection_grid_remove_success(target.stamp, &ids);
        assert_eq!(app.selected, Some(0));
        assert_eq!(app.checked, [0].into_iter().collect());
        app.with_viewer_context_state(sibling, |owner| {
            assert_eq!(
                owner.items.len(),
                2,
                "success in A must not replace B's rows"
            );
            assert_eq!(owner.selected, Some(0));
            assert_eq!(owner.checked, [0].into_iter().collect());
            assert_eq!(
                owner
                    .top_level_grid_view
                    .collection_session()
                    .unwrap()
                    .accepted_revision,
                target.expected_revision
            );
            poll_until(
                owner,
                "sibling did not independently adopt remove revision",
                |owner| {
                    owner
                        .top_level_grid_view
                        .collection_session()
                        .is_some_and(|session| session.accepted_revision == result.revision())
                },
            );
            assert_eq!(owner.items.len(), 1);
            assert_eq!(owner.collection_grid_missing_removal().count(), Some(0));
        })
        .unwrap();
        poll_until(
            &mut app,
            "main did not independently adopt remove revision",
            |owner| {
                owner
                    .top_level_grid_view
                    .collection_session()
                    .is_some_and(|session| session.accepted_revision == result.revision())
            },
        );
        assert_eq!(app.items.len(), 1);
        assert_eq!(app.collection_grid_missing_removal().count(), Some(0));
        assert_eq!(std::fs::read(keep).unwrap(), b"keep");
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn collection_remove_origin_stamp_is_read_only_for_parked_pending_context_and_siblings() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(
            &client,
            &[(
                temp.path().join("missing.png"),
                CollectionResolvedKind::Image,
            )],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let prepared = Arc::clone(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .prepared()
                .unwrap(),
        );
        let items = app.items.clone();
        let origin = app.build_window_context_for_test(1851, |owner| {
            owner.top_level_grid_view.begin(
                TopLevelGridSurface::Collection(CollectionGridIdentity {
                    collection_id: prepared.collection_id,
                }),
                None,
            );
            owner.items = items;
            owner.visible_indices = vec![0];
            let generation = owner.items_generation;
            let session = owner.top_level_grid_view.collection_session_mut().unwrap();
            session.accepted_revision = prepared.collection_revision;
            session.wanted_revision = prepared.collection_revision;
            session.installed_items_generation = Some(generation);
            session.load = CollectionGridLoadState::Ready(
                CollectionGridInstalledPresentation::without_thumbnail_sources(Arc::clone(
                    &prepared,
                )),
            );
        });
        let sibling = app.build_window_context_for_test(1852, |owner| {
            owner.items = vec![GridItem::Image(temp.path().join("sibling.jpg"))];
            owner.visible_indices = vec![0];
        });
        let target = app
            .with_viewer_context_state(origin, |owner| {
                owner.collection_grid_content_target().unwrap()
            })
            .unwrap();
        let main = app.collection_grid_context_id();
        for context in [main, origin, sibling] {
            app.with_viewer_context_state(context, |owner| {
                owner.mark_metadata_import_display_reconciliation();
                owner.page_edit_reconcile_pending =
                    Some(super::super::page_edit_snapshot::ReconcileStatus::Failed {
                        context_id: context,
                        items_generation: owner.items_generation,
                        page_edit_revision: owner.page_edit_revision,
                        completed_writes: 17,
                        retry_attempt: 1,
                        retry_at: Instant::now() + Duration::from_secs(60),
                    });
                // Deliberately keep a visible projection that pending display work would rebuild.
                owner.visible_indices.clear();
                owner.rating_session_write_seen_generation = 0;
            })
            .unwrap();
        }
        let state = |owner: &App| {
            (
                owner.items.clone(),
                owner.visible_indices.clone(),
                owner.items_generation,
                owner.top_level_grid_view.generation(),
                owner.selected,
                owner.checked.clone(),
                match owner.metadata_import_refresh_index.as_ref() {
                    Some(super::super::MetadataImportRefreshState::DisplayReconciliation {
                        items_generation,
                    }) => Some(*items_generation),
                    _ => None,
                },
                match owner.page_edit_reconcile_pending.as_ref() {
                    Some(super::super::page_edit_snapshot::ReconcileStatus::Failed {
                        context_id,
                        items_generation,
                        page_edit_revision,
                        completed_writes,
                        retry_attempt,
                        retry_at,
                    }) => Some((
                        *context_id,
                        *items_generation,
                        *page_edit_revision,
                        *completed_writes,
                        *retry_attempt,
                        *retry_at,
                    )),
                    _ => None,
                },
                owner.rating_session_write_seen_generation,
                owner.rating_session_write_generation,
                owner.rating_publication_count,
            )
        };
        let before = [main, origin, sibling].map(|id| {
            app.with_viewer_context_state(id, |owner| state(owner))
                .unwrap()
        });
        assert!(
            !app.collection_grid_request_stamp_is_current(target.stamp),
            "the mounted context is different"
        );
        assert!(app.collection_grid_origin_stamp_is_current(target.stamp));
        app.with_viewer_context_state(origin, |owner| {
            owner
                .top_level_grid_view
                .collection_session_mut()
                .unwrap()
                .installed_items_generation = None;
        })
        .unwrap();
        assert!(!app.collection_grid_origin_stamp_is_current(target.stamp));
        app.with_viewer_context_state(origin, |owner| {
            owner
                .top_level_grid_view
                .collection_session_mut()
                .unwrap()
                .installed_items_generation = Some(owner.items_generation);
            owner
                .top_level_grid_view
                .collection_session_mut()
                .unwrap()
                .position = CollectionGridPosition::PhysicalSource {
                entry_id: prepared.entries[0].entry_id,
                source_key: prepared.entries[0].source_key.clone(),
                path: temp.path().to_path_buf(),
            };
        })
        .unwrap();
        assert!(!app.collection_grid_origin_stamp_is_current(target.stamp));
        app.with_viewer_context_state(origin, |owner| {
            owner
                .top_level_grid_view
                .collection_session_mut()
                .unwrap()
                .position = CollectionGridPosition::Root;
        })
        .unwrap();
        let mut stale = target.stamp;
        stale.surface_generation = stale.surface_generation.wrapping_add(1);
        assert!(!app.collection_grid_origin_stamp_is_current(stale));
        let mut absent = target.stamp;
        absent.context_id = ViewerContextId::for_test(u64::MAX);
        assert!(!app.collection_grid_origin_stamp_is_current(absent));
        let mut wrong_context = target.stamp;
        wrong_context.context_id = sibling;
        assert!(!app.collection_grid_origin_stamp_is_current(wrong_context));
        app.request_collection_grid_remove(CollectionGridRemoveTarget {
            stamp: target.stamp,
            expected_revision: target.expected_revision,
            entry_ids: vec![prepared.entries[0].entry_id],
        });
        assert!(
            app.collection_operation_modal_visible(),
            "a current parked origin can request confirmation"
        );
        let after = [main, origin, sibling].map(|id| {
            app.with_viewer_context_state(id, |owner| state(owner))
                .unwrap()
        });
        assert_eq!(
            before, after,
            "read-only validation must preserve pending work and every projection"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn caption_collection_reload_invalidates_continuously_displayed_sibling_signature() {
        use crate::ai_caption_db::{
            CaptionDb, CaptionResult, FileSignature, SaveOutcome, SaveRequest,
        };

        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let page = app.tmp.path().join("caption-collection.jpg");
        // Only metadata/stat are needed: no thumbnail request or decode is sent.
        std::fs::write(&page, b"original").unwrap();
        let key = CaptionDb::normalize_path(&page);
        let original = FileSignature::from_metadata(&std::fs::metadata(&page).unwrap()).unwrap();
        let db = CaptionDb::open_at(app.tmp.path().join("ai_caption.db")).unwrap();
        assert_eq!(
            db.save(&SaveRequest {
                rotation: crate::rotation_db::Rotation::None,
                item_path: page.clone(),
                signature_path: page.clone(),
                signature: original,
                cover_ref: String::new(),
                model_id: "test-model".into(),
                prompt_version: 1,
                lang: "ja".into(),
                result: CaptionResult::Ok {
                    caption: "original caption".into(),
                    text: String::new(),
                    keywords: Vec::new(),
                },
            })
            .unwrap(),
            SaveOutcome::Written,
        );
        drop(db);
        let collection =
            collection_with_sources(&client, &[(page.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());
        assert_eq!(app.items, vec![GridItem::Image(page.clone())]);
        let main = app.projected_viewer_context_id();
        let sibling = app.build_window_context_for_test(97421, |owner| {
            owner.items = vec![GridItem::Image(page.clone())];
            owner.image_metas = vec![None];
            owner.thumbnails = vec![ThumbnailState::Failed];
            owner.fullscreen_idx = Some(0);
        });
        assert_ne!(sibling, main);
        assert_eq!(app.projected_viewer_context_id(), main);
        let ctx = egui::Context::default();
        let sibling_generation = app.with_window_context_for_test(sibling, |owner| {
            assert_eq!(owner.projected_viewer_context_id(), sibling);
            assert!(
                owner
                    .caption_display
                    .request(&ctx, &key, &page, true)
                    .unwrap()
            );
            owner.items_generation
        });
        let wait_for_caption = |app: &mut App| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                app.caption_display.poll();
                if app.caption_display.get(&key).is_some() {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "caption display read did not finish"
                );
                std::thread::yield_now();
            }
        };
        wait_for_caption(&mut app);
        assert_eq!(
            app.caption_display.get(&key).unwrap().current,
            Some(crate::caption_display_cache::CurrentCaptionSource::Image(
                original
            ))
        );
        assert_eq!(
            app.caption_display
                .get(&key)
                .unwrap()
                .row
                .as_ref()
                .unwrap()
                .caption,
            "original caption",
        );
        assert!(!app.caption_display.get(&key).unwrap().is_stale());
        let epoch = app.caption_display.epoch_for_test();
        app.caption_display.seed_for_test("d:/other/caption.jpg");

        std::fs::write(&page, b"externally replaced image with a different size").unwrap();
        app.with_window_context_for_test(sibling, |owner| {
            assert_eq!(owner.items, vec![GridItem::Image(page.clone())]);
            assert_eq!(owner.fullscreen_idx, Some(0));
            assert!(
                !owner
                    .caption_display
                    .request(&ctx, &key, &page, false)
                    .unwrap()
            );
            assert!(!owner.caption_display.get(&key).unwrap().is_stale());
        });
        assert_eq!(app.projected_viewer_context_id(), main);
        assert_eq!(app.caption_display.epoch_for_test(), epoch);
        let main_generation = app.items_generation;

        // Reload through the real collection request/prepare/poll adoption while
        // the independent sibling retains its displayed key and item generation.
        app.reload_top_level_grid(&ctx);
        wait_for_grid(&mut app, collection.collection_id());

        assert_ne!(app.items_generation, main_generation);
        assert_eq!(app.items, vec![GridItem::Image(page.clone())]);
        assert!(!app.caption_display.contains_for_test(&key));
        assert!(
            !app.caption_display
                .contains_for_test("d:/other/caption.jpg")
        );
        assert_ne!(app.caption_display.epoch_for_test(), epoch);
        app.with_window_context_for_test(sibling, |owner| {
            assert_eq!(owner.projected_viewer_context_id(), sibling);
            assert_eq!(owner.items_generation, sibling_generation);
            assert_eq!(owner.items, vec![GridItem::Image(page.clone())]);
            assert_eq!(owner.fullscreen_idx, Some(0));
            // A continuously displayed panel still passes refresh=false. The
            // process-wide invalidation must turn this into a new worker read.
            assert!(
                owner
                    .caption_display
                    .request(&ctx, &key, &page, false)
                    .unwrap()
            );
        });
        assert_eq!(app.projected_viewer_context_id(), main);
        wait_for_caption(&mut app);
        app.with_window_context_for_test(sibling, |owner| {
            let value = owner.caption_display.get(&key).unwrap();
            assert!(value.is_stale());
            assert_eq!(value.row.as_ref().unwrap().caption, "original caption");
            assert_ne!(
                value.current,
                Some(crate::caption_display_cache::CurrentCaptionSource::Image(
                    original
                ))
            );
            assert!(
                !owner
                    .caption_display
                    .request(&ctx, &key, &page, false)
                    .unwrap()
            );
        });
        let epoch = app.caption_display.epoch_for_test();
        app.retire_context(sibling, "caption_collection_reload_test", |_| ())
            .unwrap();
        assert_eq!(app.caption_display.epoch_for_test(), epoch);
        assert!(app.caption_display.get(&key).unwrap().is_stale());
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn collection_grid_snapshot_is_terminal_when_its_viewer_is_parked() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collections.db"));
        let created = recv(client.create_collection("Parked grid".into()).unwrap());
        let ctx = egui::Context::default();
        app.open_collection_grid(created.collection_id(), None);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !app
            .top_level_grid_view
            .collection_session()
            .is_some_and(|session| {
                matches!(
                    session.load,
                    CollectionGridLoadState::Snapshot { .. }
                        | CollectionGridLoadState::Preparing { .. }
                )
            })
        {
            assert!(
                Instant::now() < deadline,
                "collection snapshot did not start"
            );
            app.poll_collection_ui(&ctx);
            app.poll_collection_grid(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| {
                    matches!(
                        session.load,
                        CollectionGridLoadState::Snapshot { .. }
                            | CollectionGridLoadState::Preparing { .. }
                    )
                })
        );
        let address = app.address.clone();
        let rows = app.items.clone();
        let back = app.folder_nav_back_stack.clone();
        let forward = app.folder_nav_forward_stack.clone();
        app.pause_mounted_background_work_keep_current_frame();
        assert!(
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| {
                    !matches!(
                        session.load,
                        CollectionGridLoadState::Snapshot { .. }
                            | CollectionGridLoadState::Preparing { .. }
                    )
                })
        );
        assert_eq!(app.address, address);
        assert_eq!(app.items, rows);
        assert_eq!(app.folder_nav_back_stack, back);
        assert_eq!(app.folder_nav_forward_stack, forward);
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn direct_navigation_worker_preserves_collection_physical_owner() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let child = temp.path().join("child");
        std::fs::create_dir(&child).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(child.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let owner = app.collection_grid_physical_load_owner(0, &child).unwrap();
        let before = super::super::folder_scan::caller_scan_count_for_test();
        app.open_direct_navigation_target(
            child.clone(),
            None,
            super::super::OpenRequestOwner::CollectionGridPhysical(owner.clone()),
            None,
            None,
            crate::app::StartupListIntent::ExplicitList,
        );
        // §6.6(11b): this previously unmarked Collection route now scans on the
        // worker; the adopted owner, rows and Collection identity remain unchanged.
        assert_eq!(
            super::super::folder_scan::caller_scan_count_for_test(),
            before
        );
        assert!(app.direct_navigation_scan_pending());
        app.finish_direct_navigation_scan_for_test();
        assert_eq!(
            super::super::folder_scan::caller_scan_count_for_test(),
            before
        );
        assert!(app.folder_pane_open_pending.is_none());
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&child));
        assert_eq!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .identity
                .collection_id,
            snapshot.collection_id()
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn direct_navigation_worker_rejects_collection_owner_staled_after_admission() {
        let temp = tempfile::tempdir().unwrap();
        let child = temp.path().join("child");
        std::fs::create_dir(&child).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(child.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let owner = app.collection_grid_physical_load_owner(0, &child).unwrap();
        let rows = app.items.clone();
        let generation = app.items_generation;
        app.pending_auto_fs_open = true;
        app.select_after_load = Some("stale-request-selection".into());
        let before = super::super::folder_scan::caller_scan_count_for_test();
        app.open_direct_navigation_target(
            child.clone(),
            None,
            super::super::OpenRequestOwner::CollectionGridPhysical(owner.clone()),
            None,
            None,
            crate::app::StartupListIntent::ExplicitList,
        );
        assert!(app.direct_navigation_scan_pending());
        assert!(!app.pending_auto_fs_open);
        assert!(app.select_after_load.is_none());
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .wanted_revision += 1;
        assert!(!app.collection_grid_physical_load_owner_is_current(&owner, &child));
        app.finish_direct_navigation_scan_for_test();
        assert_eq!(
            super::super::folder_scan::caller_scan_count_for_test(),
            before
        );
        assert_eq!(app.items, rows);
        assert_eq!(app.items_generation, generation);
        assert!(app.current_folder.is_none());
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::Root
        ));
        let unrelated = temp.path().join("unrelated");
        std::fs::create_dir(&unrelated).unwrap();
        std::fs::write(unrelated.join("page.jpg"), b"fixture").unwrap();
        app.load_folder_and_finish_for_test(unrelated.clone());
        assert_eq!(app.current_folder.as_ref(), Some(&unrelated));
        assert!(app.fullscreen_idx.is_none());
        assert!(app.select_after_load.is_none());
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn deleted_collection_child_stays_physical_through_park_resume_and_backspace() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let child = temp.path().join("child");
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("page.jpg"), b"page").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let collection =
            collection_with_sources(&client, &[(child.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());
        let owner = app
            .collection_grid_physical_load_owner(0, &child)
            .expect("Collection child owner");
        let scan =
            super::super::folder_scan::scan_directory_with_settings(&child, &app.settings).unwrap();
        assert!(app.load_folder_with_scan_owned(
            child.clone(),
            Some(scan),
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert!(matches!(
            app.collection_grid_parent_nav(),
            Some(crate::ui_main::AddressBarNav::Collection(_))
        ));

        let deleted = recv(
            client
                .delete_collection(collection.collection_id(), collection.revision())
                .unwrap(),
        );
        poll_until(&mut app, "child deletion did not settle", |app| {
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| {
                    session.observed_catalog_revision >= deleted.catalog_revision
                        && matches!(session.load, CollectionGridLoadState::Deleted { .. })
                })
                // The deleted surface and the ready catalog arrive independently.
                // Snapshot history only after its legitimate deletion notice has applied.
                && app
                    .folder_nav_back_stack
                    .iter()
                    .chain(&app.folder_nav_forward_stack)
                    .all(|entry| entry.collection_id() != Some(collection.collection_id()))
        });
        let ctx = egui::Context::default();
        // The physical child has an asynchronous page-identity preparation phase.
        // Complete that accepted listing before parking it and testing keyboard navigation.
        let preparation_deadline = Instant::now() + Duration::from_secs(5);
        while app.sidecar_restore_active() {
            assert!(
                Instant::now() < preparation_deadline,
                "physical child listing preparation did not finish"
            );
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        let rows = app.items.clone();
        let address = app.address.clone();
        let selected = app.selected;
        let before_back = app.folder_nav_back_stack.clone();
        let before_forward = app.folder_nav_forward_stack.clone();
        app.pause_mounted_background_work_keep_current_frame();
        let parked = app.stash_mounted_and_start_fresh("deleted_collection_child_park");
        app.with_viewer_context(parked, |resumed| {
            let ctx = egui::Context::default();
            resumed.poll_collection_ui(&ctx);
            resumed.poll_collection_grid(&ctx);
            assert!(
                resumed
                    .top_level_grid_view
                    .collection_session()
                    .is_some_and(|session| matches!(
                        session.load,
                        CollectionGridLoadState::Deleted { .. }
                    ))
            );
            assert_eq!(resumed.current_folder.as_deref(), Some(child.as_path()));
            assert_eq!(resumed.items, rows);
            assert_eq!(resumed.address, address);
            assert_eq!(resumed.selected, selected);
            assert_eq!(resumed.folder_nav_back_stack, before_back);
            assert_eq!(resumed.folder_nav_forward_stack, before_forward);
            assert!(resumed.collection_grid_parent_nav().is_none());
            assert!(matches!(
                resumed.collection_grid_current_restore_snapshot(),
                Some(TopLevelGridRestore::Folder(path))
                    if crate::folder_tree::path_eq(&path, &child)
            ));
            let parent = temp.path().to_path_buf();
            assert!(matches!(
                history_grid_key(resumed, egui::Key::Backspace),
                Some(crate::ui_main::AddressBarNav::Direct(path, _))
                    if crate::folder_tree::path_eq(&path, &parent)
            ));
            let scan =
                super::super::folder_scan::scan_directory_with_settings(&parent, &resumed.settings)
                    .unwrap();
            assert!(resumed.load_folder_with_scan_owned(
                parent.clone(),
                Some(scan),
                super::super::OpenRequestOwner::Navigation,
                crate::app::StartupListIntent::ExplicitList,
            ));
            assert_eq!(resumed.current_folder.as_deref(), Some(parent.as_path()));
            assert!(matches!(
                resumed.top_level_grid_view.surface(),
                TopLevelGridSurface::Folder
            ));
            assert!(
                resumed
                    .folder_nav_back_stack
                    .iter()
                    .all(|target| target.collection_id() != Some(collection.collection_id()))
            );
        })
        .unwrap();
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn park_keeps_other_settled_collection_load_states() {
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let empty = recv(client.create_collection("Empty".into()).unwrap());
        app.open_collection_grid(empty.collection_id(), None);
        wait_for_grid(&mut app, empty.collection_id());
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Empty(_)
        ));
        app.pause_mounted_background_work_keep_current_frame();
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Empty(_)
        ));

        let session = app.top_level_grid_view.collection_session_mut().unwrap();
        session.load = CollectionGridLoadState::Failed {
            message: "settled failure".into(),
            installed: None,
        };
        app.pause_mounted_background_work_keep_current_frame();
        assert!(matches!(
            &app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Failed { message, .. } if message == "settled failure"
        ));

        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .cancel_pending();
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::RequestNeeded { .. }
        ));
        app.pause_mounted_background_work_keep_current_frame();
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::RequestNeeded { .. }
        ));

        let image = temp.path().join("image.png");
        std::fs::write(&image, b"image").unwrap();
        let ready = collection_with_sources(&client, &[(image, CollectionResolvedKind::Image)]);
        app.open_collection_grid(ready.collection_id(), None);
        wait_for_grid(&mut app, ready.collection_id());
        let before = match &app.top_level_grid_view.collection_session().unwrap().load {
            CollectionGridLoadState::Ready(presentation) => Arc::clone(presentation),
            _ => panic!("nonempty collection should be ready"),
        };
        app.pause_mounted_background_work_keep_current_frame();
        assert!(matches!(
            &app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Ready(presentation) if Arc::ptr_eq(presentation, &before)
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(all(windows, feature = "test-script"))]
    #[test]
    fn seeded_collection_smoke_action_opens_python_seeded_root_after_startup() {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let target = repo.join("target");
        std::fs::create_dir_all(&target).unwrap();
        let temp = tempfile::Builder::new()
            .prefix("rating-sort-collection-lib-")
            .tempdir_in(target)
            .unwrap();
        std::fs::write(
            temp.path().join(".disposable-smoke-data"),
            "mimageviewer-disposable-smoke-v1;test-script=true",
        )
        .unwrap();
        let fixture = temp.path().join("rating-sort-collection").join("fixture");
        std::fs::create_dir_all(&fixture).unwrap();
        let names = ["01-one.png", "02-unrated.png", "03-two.png"];
        for name in names {
            std::fs::copy(
                repo.join("testdata/rating-sort").join(name),
                fixture.join(name),
            )
            .unwrap();
        }
        let seed_script = repo.join("scripts/ui-smoke/seed_rating_sort_collection.py");
        let seed = std::process::Command::new("python")
            .args([&seed_script, &fixture])
            .arg("--seed-db")
            .arg(temp.path())
            .output()
            .expect("Python Collection smoke seeder");
        assert!(
            seed.status.success(),
            "seed failed: {}",
            String::from_utf8_lossy(&seed.stderr)
        );

        let (mut app, _client) = start_ready_app(&temp.path().join("collection.db"));
        assert_eq!(
            app.open_seeded_collection_for_smoke().unwrap_err(),
            "startup folder open is still pending"
        );
        app.initialized = true;
        app.set_startup_open_path(fixture.clone());
        assert_eq!(
            app.open_seeded_collection_for_smoke().unwrap_err(),
            "startup folder open is still pending"
        );
        app.startup_open_path = None;
        app.open_seeded_collection_for_smoke().unwrap();
        let id = crate::test_script::seeded_collection_smoke_id();
        wait_for_grid(&mut app, id);
        let root = app.collection_grid_root_order().unwrap().unwrap();
        assert_eq!(root.content.stamp.collection_id, id);
        assert_eq!(format!("{:?}", root.mode), "Manual");
        assert_eq!(format!("{:?}", root.standard_sort), "FileName");
        assert_eq!(root.content.expected_revision, 1);
        assert_eq!(
            app.items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            names.map(str::to_owned).to_vec()
        );
        let verify = std::process::Command::new("python")
            .args([&seed_script, &fixture])
            .arg("--verify-db")
            .arg(temp.path())
            .output()
            .expect("Python Collection smoke verifier");
        assert!(
            verify.status.success(),
            "verify failed: {}",
            String::from_utf8_lossy(&verify.stderr)
        );
    }

    fn poll_until(app: &mut App, message: &str, mut condition: impl FnMut(&App) -> bool) {
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition(app) || app.sidecar_restore_active() {
            assert!(Instant::now() < deadline, "{message}");
            app.settle_open_path_classification_for_test();
            app.poll_collection_ui(&ctx);
            app.poll_collection_grid(&ctx);
            app.poll_collection_history_transition(&ctx);
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn write_single_page_zip(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("page.jpg", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, b"page").unwrap();
        zip.finish().unwrap();
    }

    fn write_nested_history_zip(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        for entry in ["root.png", "chapter/first.png", "chapter/second.png"] {
            zip.start_file(entry, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zip, b"page").unwrap();
        }
        zip.finish().unwrap();
    }

    fn write_two_page_history_pdf(path: &Path) {
        // A valid two-page PDF lets the normal PDFium worker enumerate the file.
        let objects: [&[u8]; 6] = [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >>",
            b"<< /Length 0 >>\nstream\nendstream",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 3 0 R >>",
            b"<< /Length 0 >>\nstream\nendstream",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 5 0 R >>",
        ];
        let mut bytes = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![0usize];
        for (index, object) in objects.iter().enumerate() {
            offsets.push(bytes.len());
            bytes.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
            bytes.extend_from_slice(object);
            bytes.extend_from_slice(b"\nendobj\n");
        }
        let xref = bytes.len();
        bytes.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len()).as_bytes(),
        );
        for offset in offsets.into_iter().skip(1) {
            bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        bytes.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        std::fs::write(path, bytes).unwrap();
    }

    fn write_small_history_epub(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut epub = zip::ZipWriter::new(file);
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        epub.start_file("mimetype", stored).unwrap();
        std::io::Write::write_all(&mut epub, b"application/epub+zip").unwrap();
        let options = zip::write::SimpleFileOptions::default();
        for (name, bytes) in [
            ("META-INF/container.xml", b"<?xml version=\"1.0\"?><container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>".as_slice()),
            ("OEBPS/content.opf", b"<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier id=\"id\">history-fixture</dc:identifier><dc:title>History fixture</dc:title><dc:language>en</dc:language></metadata><manifest><item id=\"chapter\" href=\"chapter.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine><itemref idref=\"chapter\"/></spine></package>".as_slice()),
            ("OEBPS/chapter.xhtml", b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>Page</title></head><body><p>History fixture</p></body></html>".as_slice()),
        ] {
            epub.start_file(name, options).unwrap();
            std::io::Write::write_all(&mut epub, bytes).unwrap();
        }
        epub.finish().unwrap();
        let mut parsed = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        assert_eq!(parsed.by_name("mimetype").unwrap().size(), 20);
        assert!(parsed.by_name("OEBPS/content.opf").is_ok());
    }

    fn read_real_pdf_pages_for_history(path: &Path) -> Vec<crate::pdf_loader::PdfPageEntry> {
        use pdfium_render::prelude::Pdfium;

        // The lib-test executable cannot act as the application's --pdf-worker child.
        // Bind PDFium in-process for this test and feed the real file's enumerated pages
        // into the same staged adoption boundary that the worker normally feeds.
        let dll_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium/bin");
        let bindings = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(
            dll_dir.to_str().unwrap(),
        ))
        .expect("PDFium DLL binding");
        let pdfium = Pdfium::new(bindings);
        let document = pdfium
            .load_pdf_from_file(path, None)
            .expect("valid real PDF");
        let metadata = std::fs::metadata(path).unwrap();
        let pages = (0..document.pages().len())
            .map(|page_num| crate::pdf_loader::PdfPageEntry {
                page_num: u32::from(page_num),
                mtime: crate::ui_helpers::mtime_secs(&metadata),
                file_size: metadata.len(),
            })
            .collect::<Vec<_>>();
        assert_eq!(pages.len(), 2);
        pages
    }

    fn real_cached_epub_history_fixture(
        source: &Path,
        data_dir: &Path,
    ) -> (
        crate::pdf_loader::TestEpubPin,
        crate::pdf_loader::RemotePdfTestBackend,
        crate::pdf_loader::DocumentStamp,
    ) {
        use crate::epub_cache::{EpubCache, GenerationRow, WriteDenyingSource};

        write_small_history_epub(source);
        let mut cache = EpubCache::open_at(data_dir).unwrap();
        let reserved = cache.reserve_output(source).unwrap();
        let generated = reserved.final_path().to_path_buf();
        std::fs::create_dir_all(generated.parent().unwrap()).unwrap();
        write_two_page_history_pdf(&generated);
        let size = std::fs::metadata(&generated).unwrap().len();
        let row = GenerationRow {
            generation_id: reserved.generation_id(),
            src_path_key: crate::epub_cache::src_key(source),
            src_path: source.to_path_buf(),
            src_state: crate::epub_cache::source_state(&std::fs::metadata(source).unwrap()),
            src_sha256: "history-fixture-full".into(),
            src_head_hash: "history-fixture-head".into(),
            pdf_file: generated,
            pdf_size: size,
            page_count: 2,
            direction: "rtl".into(),
            profile: "reflow-v1".into(),
            created_at: 1,
            output_version: crate::epub_cache::CONVERTER_OUTPUT_VERSION,
        };
        let source_guard = WriteDenyingSource::open(source).unwrap();
        assert!(matches!(
            cache.publish(&row, &source_guard),
            Ok(crate::epub_cache::PublishOutcome::Published)
        ));
        let (pin, target) = crate::pdf_loader::pin_cached_epub_for_test(source, data_dir).unwrap();
        assert_eq!(target.read_path.as_path(), row.pdf_file);
        assert_eq!(
            target.epub_direction,
            Some(crate::pdf_loader::PdfReadingDirection::R2L)
        );
        let backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&row.pdf_file);
        (pin, backend, target.stamp.clone())
    }

    fn assert_cached_epub_worker_adoption(
        app: &mut App,
        source: &Path,
        stamp: &crate::pdf_loader::DocumentStamp,
    ) {
        assert_eq!(
            app.reading_direction,
            crate::settings::ReadingDirection::Rtl
        );
        assert_eq!(app.items.len(), 2);
        let (id, size) = stamp.generation_catalog_pair().unwrap();
        let catalog = app.get_or_open_catalog(source.parent().unwrap()).unwrap();
        let name = source.file_name().unwrap().to_str().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while catalog.get_pdf_meta(name, id, size).unwrap() != Some((2, false)) {
            assert!(
                Instant::now() < deadline,
                "EPUB worker generation stamp was not adopted"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn history_grid_key_with_modifiers(
        app: &mut App,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) -> Option<crate::ui_main::AddressBarNav> {
        let ctx = egui::Context::default();
        // These history/input fixtures exercise a ready listing. Let the real index and
        // metadata continuation finish before injecting the next user operation.
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.sidecar_restore_active() {
            assert!(
                Instant::now() < deadline,
                "listing preparation did not finish"
            );
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        });
        let nav = app.handle_keyboard(&ctx);
        ctx.end_pass().drop_without_applying_deltas();
        nav
    }

    fn history_grid_key(app: &mut App, key: egui::Key) -> Option<crate::ui_main::AddressBarNav> {
        history_grid_key_with_modifiers(app, key, egui::Modifiers::NONE)
    }

    #[cfg(windows)]
    #[test]
    fn collection_child_backspace_back_forward_round_trip_uses_keyboard_history() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let child = temp.path().join("B");
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("page.jpg"), b"page").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let collection =
            collection_with_sources(&client, &[(child.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());
        app.selected = Some(0);
        let Some(nav) = history_grid_key(&mut app, egui::Key::Enter) else {
            panic!("Enter must route the Collection root row to its physical child");
        };
        assert!(matches!(
            &nav,
            crate::ui_main::AddressBarNav::GridFolder(intent)
                if matches!(intent.source, super::super::GridVirtualOpenSource::Collection(_))
        ));
        assert!(app.apply_fullscreen_close_nav_immediate(nav));
        poll_real_history_load(&mut app, Some(&child), None);
        let child_target = app.folder_nav_current_target().expect("adopted child");
        let root_target = app
            .folder_history_back_target()
            .cloned()
            .expect("root back target");

        let Some(crate::ui_main::AddressBarNav::Collection(restore)) =
            history_grid_key(&mut app, egui::Key::Backspace)
        else {
            panic!("Backspace must route to the Collection root");
        };
        app.apply_collection_input_nav(restore, false);
        poll_real_history_load(&mut app, None, None);
        wait_for_grid(&mut app, collection.collection_id());
        assert_eq!(app.folder_nav_current_target(), Some(root_target.clone()));
        assert_eq!(app.folder_history_back_target(), Some(&child_target));

        let alt = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        assert!(matches!(
            history_grid_key_with_modifiers(&mut app, egui::Key::ArrowLeft, alt),
            Some(crate::ui_main::AddressBarNav::HistoryBack)
        ));
        assert!(
            app.dispatch_main_folder_history_input(super::super::FolderHistoryDirection::Back)
                .is_none()
        );
        poll_real_history_load(&mut app, Some(&child), None);
        assert_eq!(app.folder_nav_current_target(), Some(child_target));
        assert_eq!(app.folder_history_forward_target(), Some(&root_target));
        assert!(matches!(
            history_grid_key_with_modifiers(&mut app, egui::Key::ArrowRight, alt),
            Some(crate::ui_main::AddressBarNav::HistoryForward)
        ));
        assert!(
            app.dispatch_main_folder_history_input(super::super::FolderHistoryDirection::Forward)
                .is_none()
        );
        poll_real_history_load(&mut app, None, None);
        assert_eq!(app.folder_nav_current_target(), Some(root_target));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn section1339_rating_restore_crosses_real_collection_revision_without_source_hint_proof() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("rated.zip");
        write_single_page_zip(&book);
        let (mut app, client) = start_ready_app(&temp.path().join("collections.db"));
        app.active_quick_folder_slot = None;
        app.settings.sidecar_backup_enabled = false;
        app.settings.auto_fullscreen_zip_pdf = false;
        let key = crate::adjustment_db::normalize_path(&book);
        let meta = crate::rating_db::RatingMeta::new(crate::rating_db::RatingItemKind::ZipFile)
            .with_source_path(&book);
        app.rating_db
            .as_ref()
            .unwrap()
            .set_user_rating(&key, 3, Some(&meta))
            .unwrap();
        app.current_folder = Some(temp.path().to_path_buf());
        app.enter_rating_view(3);
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.rating_view_pending.is_some() || app.sidecar_restore_active() {
            assert!(Instant::now() < deadline, "Rating source did not settle");
            app.poll_rating_view();
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        let owner = app.rating_view_physical_load_owner(&book).unwrap();
        assert!(
            app.start_rating_physical_open(owner, super::super::StartupListIntent::ExplicitList)
        );
        poll_real_history_load(&mut app, Some(&book), None);
        let destination = app.folder_nav_current_target().unwrap();
        let created = recv(client.create_collection("Restore source".into()).unwrap());
        let id = created.collection_id();
        app.open_collection_grid_from_navigation(id);
        wait_for_grid(&mut app, id);
        let source = app.folder_nav_current_target().unwrap();
        let generation = app.items_generation;
        let history = app.folder_nav_history_snapshot();
        let facet = app.facet_navigation.clone();
        app.dispatch_main_folder_history_input(super::super::FolderHistoryDirection::Back);
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_some()
        );
        let child = temp.path().join("new-child");
        std::fs::create_dir_all(&child).unwrap();
        let changed = recv(
            client
                .add_batch(
                    id,
                    created.revision(),
                    vec![
                        CollectionRegistration::from_trusted_path(
                            &child,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let revision = changed.snapshot.revision();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            // Only poll the real source actor/prepare owners here; the destination ZIP reply
            // may already be buffered. Do not replace/remove its navigation request.
            app.poll_collection_ui(&ctx);
            app.poll_collection_grid(&ctx);
            if app
                .top_level_grid_view
                .collection_session()
                .is_some_and(|session| {
                    session.accepted_revision >= revision
                        && session.installed_items_generation == Some(app.items_generation)
                })
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "source collection revision did not settle"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(app.items_generation > generation);
        assert_ne!(app.folder_nav_current_target(), Some(source));
        assert_eq!(app.folder_nav_back_stack, history.back_stack);
        assert_eq!(app.folder_nav_forward_stack, history.forward_stack);
        assert_eq!(app.facet_navigation, facet);
        poll_real_history_load(&mut app, Some(&book), None);
        assert_eq!(app.folder_nav_current_target(), Some(destination));
        assert!(matches!(app.folder_history_forward_target(),
            Some(super::super::FolderNavHistoryTarget::Collection(root))
                if root.identity.collection_id == id));
        assert_eq!(
            app.folder_nav_back_stack.len() + 1,
            history.back_stack.len()
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn rating_child_backspace_back_forward_round_trip_uses_keyboard_history() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let child = temp.path().join("B");
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("page.jpg"), b"page").unwrap();
        let (mut app, _) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let key = crate::adjustment_db::normalize_path(&child);
        app.rating_db.as_ref().unwrap().set(&key, 1).unwrap();
        app.enter_rating_view_from_menu(1);
        let preparation_ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(15);
        while app.rating_view_pending.is_some() || app.sidecar_restore_active() {
            assert!(Instant::now() < deadline, "Rating root did not settle");
            app.poll_rating_view();
            app.poll_sidecar_restore(&preparation_ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        let rating_root = app.current_folder.clone();
        assert!(app.items_are_rating_view);
        let root_target = app.folder_nav_current_target().expect("Rating root");
        let row = app
            .items
            .iter()
            .position(|item| {
                item.drag_source_path().is_some_and(|path| {
                    crate::adjustment_db::normalize_path(path)
                        == crate::adjustment_db::normalize_path(&child)
                })
            })
            .expect("Rating child row");
        let rated_child = app.items[row].drag_source_path().unwrap().to_path_buf();
        app.selected = Some(row);
        let Some(nav) = history_grid_key(&mut app, egui::Key::Enter) else {
            panic!("Enter must route the Rating row to its physical child");
        };
        assert!(matches!(
            &nav,
            crate::ui_main::AddressBarNav::GridFolder(intent)
                if matches!(intent.source, super::super::GridVirtualOpenSource::Rating(_))
        ));
        assert!(app.apply_fullscreen_close_nav_immediate(nav));
        poll_real_history_load(&mut app, Some(&rated_child), None);
        let child_target = app.folder_nav_current_target().expect("Rating child");
        assert_eq!(app.folder_history_back_target(), Some(&root_target));

        assert!(history_grid_key(&mut app, egui::Key::Backspace).is_none());
        poll_real_history_load(&mut app, rating_root.as_deref(), None);
        assert_eq!(app.folder_nav_current_target(), Some(root_target.clone()));
        assert_eq!(app.folder_history_back_target(), Some(&child_target));

        let alt = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        assert!(matches!(
            history_grid_key_with_modifiers(&mut app, egui::Key::ArrowLeft, alt),
            Some(crate::ui_main::AddressBarNav::HistoryBack)
        ));
        replay_real_history(&mut app, true, Some(&rated_child), None);
        assert_eq!(app.folder_history_forward_target(), Some(&root_target));
        assert!(matches!(
            history_grid_key_with_modifiers(&mut app, egui::Key::ArrowRight, alt),
            Some(crate::ui_main::AddressBarNav::HistoryForward)
        ));
        replay_real_history(&mut app, false, rating_root.as_deref(), None);
        assert_eq!(app.folder_nav_current_target(), Some(root_target));
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn physical_folder_backspace_back_forward_round_trip_uses_keyboard_history() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("A");
        let child = parent.join("B");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(child.join("page.jpg"), b"page").unwrap();
        let (mut app, _) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        for path in [&parent, &child] {
            let scan = super::super::folder_scan::scan_directory_with_settings(path, &app.settings)
                .unwrap();
            assert!(app.load_folder_with_scan_owned(
                path.clone(),
                Some(scan),
                super::super::OpenRequestOwner::Navigation,
                crate::app::StartupListIntent::ExplicitList,
            ));
            poll_until(
                &mut app,
                "physical fixture hydration did not finish",
                |_| true,
            );
        }
        let child_target = app.folder_nav_current_target().expect("physical child");
        let parent_target = app.folder_history_back_target().cloned().expect("parent");
        let Some(crate::ui_main::AddressBarNav::Direct(path, _)) =
            history_grid_key(&mut app, egui::Key::Backspace)
        else {
            panic!("Backspace must route to the physical parent");
        };
        assert!(crate::folder_tree::path_eq(&path, &parent));
        let scan =
            super::super::folder_scan::scan_directory_with_settings(&path, &app.settings).unwrap();
        assert!(app.load_folder_with_scan_owned(
            path,
            Some(scan),
            super::super::OpenRequestOwner::Navigation,
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert_eq!(app.folder_nav_current_target(), Some(parent_target.clone()));
        assert_eq!(app.folder_history_back_target(), Some(&child_target));

        let alt = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        for (key, direction, expected, forward) in [
            (
                egui::Key::ArrowLeft,
                super::super::FolderHistoryDirection::Back,
                &child,
                Some(&parent_target),
            ),
            (
                egui::Key::ArrowRight,
                super::super::FolderHistoryDirection::Forward,
                &parent,
                None,
            ),
        ] {
            assert!(history_grid_key_with_modifiers(&mut app, key, alt).is_some());
            assert!(
                app.dispatch_main_folder_history_input(direction).is_none(),
                "typed physical history consumes the command without a Direct fallback"
            );
            poll_real_history_load(&mut app, Some(expected), None);
            assert!(
                app.current_folder
                    .as_ref()
                    .is_some_and(|path| { crate::folder_tree::path_eq(path, expected) })
            );
            assert_eq!(app.folder_history_forward_target(), forward);
        }
        assert_eq!(app.folder_nav_current_target(), Some(parent_target));
        app.shutdown_collection_runtime_for_exit();
    }

    fn seed_real_pdf_preflight_if_ready(
        app: &mut App,
        pages: Option<&crate::pdf_loader::PdfEnumerateResult>,
        seeded: &mut bool,
    ) {
        if *seeded {
            return;
        }
        let Some(pages) = pages else {
            return;
        };
        if let Some(pending) = app.pdf_enumerate_pending.as_deref_mut() {
            pending.2 =
                crate::pdf_loader::completed_enumerate_result_handle(&pending.0, Ok(pages.clone()));
            *seeded = true;
            return;
        }
        if matches!(
            app.top_level_grid_view.history_navigation_transition(),
            Some(super::super::HistoryNavigationTransition::Physical(_))
        ) {
            seed_physical_history_preflight(
                app,
                super::super::collection_navigation::PhysicalHistoryPreflightPayload::PdfPages(
                    pages.clone(),
                ),
            );
            *seeded = true;
            return;
        }
        let child_preflighting = matches!(
            app.top_level_grid_view.history_navigation_transition(),
            Some(super::super::HistoryNavigationTransition::Collection(request))
                if matches!(&request.phase, super::super::CollectionHistoryPhase::ChildPreflighting { .. })
        );
        if child_preflighting {
            let Some(super::super::HistoryNavigationTransition::Collection(mut request)) =
                app.top_level_grid_view.take_history_navigation_transition()
            else {
                unreachable!()
            };
            let super::super::CollectionHistoryPhase::ChildPreflighting { preflight, .. } =
                &mut request.phase
            else {
                unreachable!()
            };
            *preflight =
                super::super::collection_navigation::PhysicalHistoryPreflight::ready_for_test(
                    super::super::collection_navigation::PhysicalHistoryPreflightPayload::PdfPages(
                        pages.clone(),
                    ),
                );
            app.top_level_grid_view
                .set_history_navigation_transition(Some(
                    super::super::HistoryNavigationTransition::Collection(request),
                ));
            *seeded = true;
        }
    }

    fn poll_real_history_load(
        app: &mut App,
        expected: Option<&Path>,
        pdf_pages: Option<&crate::pdf_loader::PdfEnumerateResult>,
    ) {
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut seeded = false;
        loop {
            app.settle_open_path_classification_for_test();
            app.poll_main_navigation_without_input_for_test(&ctx);
            seed_real_pdf_preflight_if_ready(app, pdf_pages, &mut seeded);
            app.poll_collection_ui(&ctx);
            seed_real_pdf_preflight_if_ready(app, pdf_pages, &mut seeded);
            app.poll_collection_grid(&ctx);
            seed_real_pdf_preflight_if_ready(app, pdf_pages, &mut seeded);
            app.poll_rating_view();
            seed_real_pdf_preflight_if_ready(app, pdf_pages, &mut seeded);
            app.poll_collection_history_transition(&ctx);
            seed_real_pdf_preflight_if_ready(app, pdf_pages, &mut seeded);
            app.poll_pdf_enumerate();
            app.poll_sidecar_restore(&ctx);
            if app
                .current_folder
                .as_deref()
                .zip(expected)
                .is_some_and(|(path, expected)| crate::folder_tree::path_eq(path, expected))
                || app.current_folder.is_none() && expected.is_none()
            {
                if app
                    .top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
                    && app.rating_view_pending.is_none()
                    && app.pdf_enumerate_pending.is_none()
                    && !app.sidecar_restore_active()
                    && !app.direct_navigation_scan_pending()
                {
                    assert!(
                        pdf_pages.is_none() || seeded,
                        "PDF preflight was not adopted"
                    );
                    return;
                }
            }
            assert!(
                Instant::now() < deadline,
                "real history load did not settle: expected={expected:?} current={:?} seeded={seeded} transition={} pdf_pending={} position={:?} items={:?}",
                app.current_folder,
                app.top_level_grid_view
                    .history_navigation_transition()
                    .is_some(),
                app.pdf_enumerate_pending.is_some(),
                app.top_level_grid_view
                    .collection_session()
                    .map(|session| &session.position),
                app.items
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn replay_real_history(
        app: &mut App,
        back: bool,
        expected: Option<&Path>,
        pdf_pages: Option<&crate::pdf_loader::PdfEnumerateResult>,
    ) {
        let target = if back {
            app.folder_history_back_target()
        } else {
            app.folder_history_forward_target()
        }
        .cloned()
        .expect("history target");
        let direction = if back {
            super::super::FolderHistoryDirection::Back
        } else {
            super::super::FolderHistoryDirection::Forward
        };
        assert!(
            app.dispatch_main_folder_history_input(direction).is_none(),
            "typed history consumes the command without a Direct fallback: {target:?}"
        );
        poll_real_history_load(app, expected, pdf_pages);
        assert_eq!(app.folder_nav_current_target(), Some(target));
    }

    fn seed_physical_history_preflight(
        app: &mut App,
        payload: super::super::collection_navigation::PhysicalHistoryPreflightPayload,
    ) {
        let Some(super::super::HistoryNavigationTransition::Physical(mut request)) =
            app.top_level_grid_view.take_history_navigation_transition()
        else {
            panic!("physical preflight must own the pending request")
        };
        request.phase = super::super::PhysicalHistoryPhase::Preflighting {
            preflight:
                super::super::collection_navigation::PhysicalHistoryPreflight::ready_for_test(
                    payload,
                ),
            pdf_password_submission: None,
        };
        app.top_level_grid_view
            .set_history_navigation_transition(Some(
                super::super::HistoryNavigationTransition::Physical(request),
            ));
    }

    fn collection_with_sources(
        client: &crate::collection_store::CollectionStoreClient,
        sources: &[(PathBuf, CollectionResolvedKind)],
    ) -> crate::collection_store::CollectionSnapshot {
        let created = recv(
            client
                .create_collection("Grid integration".into())
                .expect("create request"),
        );
        let registrations = sources
            .iter()
            .map(|(path, kind)| {
                CollectionRegistration::from_trusted_path(path, *kind).expect("registration")
            })
            .collect();
        recv(
            client
                .add_batch(created.collection_id(), created.revision(), registrations)
                .expect("add request"),
        )
        .snapshot
    }

    #[test]
    fn display_projection_preserves_full_snapshot_and_aligned_source_bindings() {
        use crate::collection_store::{
            CollectionDefinition, CollectionEntry, CollectionSourcePath,
        };
        use crate::file_type_visibility::{FileTypeCategory, FileTypeVisibility};
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("visible.jpg");
        let hidden = temp.path().join("hidden.png");
        let missing = temp.path().join("missing.png");
        let directory = temp.path().join("directory.zip");
        let unknown = temp.path().join("missing.unknown");
        std::fs::write(&image, b"visible").unwrap();
        std::fs::write(&hidden, b"hidden").unwrap();
        std::fs::create_dir(&directory).unwrap();
        let collection_id = CollectionId::new();
        let entries = [
            (image, CollectionResolvedKind::Image),
            (hidden, CollectionResolvedKind::Image),
            (missing, CollectionResolvedKind::Image),
            (directory, CollectionResolvedKind::Zip),
            (unknown, CollectionResolvedKind::Unresolved),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (source_path, resolved_kind))| CollectionEntry {
            id: CollectionEntryId::new(),
            collection_id,
            source_key: CollectionSourcePath::from_trusted(source_path.clone())
                .unwrap()
                .key()
                .clone(),
            source_path,
            resolved_kind,
            manual_position: index as u64,
        })
        .collect::<Vec<_>>();
        let snapshot = crate::collection_store::CollectionSnapshot {
            catalog_revision: 1,
            definition: CollectionDefinition {
                id: collection_id,
                name: "Projection".into(),
                order_mode: CollectionOrderMode::Manual,
                standard_sort: crate::settings::SortOrder::FileName,
                shuffle_seed: 0,
                revision: 1,
            },
            entries: Arc::from(entries),
        };
        let full = prepare_collection_snapshot(
            &snapshot,
            &Default::default(),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        let mut policy = FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        policy.excluded_categories.insert(FileTypeCategory::Zip);
        let projected = project_collection_display_snapshot(full.clone(), &policy);
        assert_eq!(full.removable_missing.len(), 2);
        assert!(Arc::ptr_eq(
            &full.removable_missing,
            &projected.removable_missing
        ));
        assert_eq!(full.entries.len(), 5);
        assert_eq!(projected.entries.len(), 3);
        for (actual, expected_index) in projected.entries.iter().zip([0, 3, 4]) {
            assert_eq!(actual, &full.entries[expected_index]);
            assert_eq!(
                actual.source_key,
                snapshot.entries[expected_index].source_key
            );
            assert_eq!(actual.entry_id, snapshot.entries[expected_index].id);
        }
        assert_eq!(projected.auto_aspect_eligible_total, 2);
        assert_eq!(full.auto_aspect_eligible_total, 3);
    }

    #[test]
    fn visibility_collection_adoption_pairs_final_worker_map_and_policy() {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("visible.jpg");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collections.db"));
        let mut old_policy = crate::file_type_visibility::FileTypeVisibility::default();
        old_policy.excluded_extensions.insert("jpg".into());
        let old_map =
            Arc::new(super::super::file_type_resume::PreparedPageIdentityIndex::empty(old_policy));
        app.page_identity_index = Arc::clone(&old_map);
        let mut policy = crate::file_type_visibility::FileTypeVisibility::default();
        policy.excluded_extensions.insert("png".into());
        app.settings.file_type_visibility = policy.clone();
        let snapshot =
            collection_with_sources(&client, &[(image.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let accepted = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .installed_presentation()
            .unwrap();
        assert!(Arc::ptr_eq(
            &accepted.page_identity_index,
            &app.page_identity_index
        ));
        assert_eq!(app.page_identity_index.policy, policy);
        let position = crate::book_resume_db::ReadingPosition {
            page: 99,
            identity: crate::book_resume_db::PageIdentity::for_item(&GridItem::Image(image), None),
        };
        assert_eq!(
            app.page_identity_index.resolve(&position),
            super::super::file_type_resume::PositionResolution::Restored(0)
        );
        assert!(!Arc::ptr_eq(&old_map, &app.page_identity_index));
        app.shutdown_collection_runtime_for_exit();
    }

    fn seed_search_or_snapshot_without_return_to(
        app: &mut App,
        source: PathBuf,
        saved_folder: PathBuf,
        snapshot: bool,
    ) {
        app.current_folder = Some(source.parent().unwrap().join("search-results"));
        app.items = vec![GridItem::Video(source)];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.global_search.active = true;
        app.global_search.saved_folder = Some(saved_folder);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Search(
                super::super::top_level_grid_view::TopLevelSearchView::Global,
            ),
            None,
        );
        if snapshot {
            app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::GlobalSearch {
                query: "collection return".into(),
            });
            assert!(app.snapshot.is_some());
            // Exercise the pre-canonical fallback retained for older Snapshot states.
            app.top_level_grid_view
                .replace_surface(TopLevelGridSurface::Snapshot);
        }
        assert!(app.top_level_grid_view.return_to().is_none());
        assert!(app.current_top_level_restore_snapshot().is_none());
    }

    fn assert_collection_return_folder(app: &App, saved_folder: &Path) {
        assert!(
            matches!(
                app.top_level_grid_view.return_to(),
                Some(TopLevelGridRestore::Folder(path))
                    if crate::folder_tree::path_eq(path, saved_folder)
            ),
            "collection return_to={:?}, expected folder={saved_folder:?}",
            app.top_level_grid_view.return_to()
        );
    }

    #[test]
    fn dismiss_global_search_moves_subfolder_restore_without_cloning_large_state() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _) = start_ready_app(&temp.path().join("collection.db"));
        let removed_path = "removed-video-path".repeat(32);
        let removed_path_ptr = removed_path.as_ptr();
        app.global_search_subfolder_restore = Some(Box::new(
            super::super::subfolder_expansion::SubfolderExpansionRestoreState {
                root: None,
                roots: Vec::new(),
                saved_folder: None,
                snapshot: None,
                removed_paths: std::iter::once(removed_path).collect(),
            },
        ));
        app.global_search.active = true;
        app.global_search.saved_folder = Some(super::super::subfolder_expansion_synthetic_path());
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Search(
                super::super::top_level_grid_view::TopLevelSearchView::Global,
            ),
            None,
        );

        let returned = app.dismiss_global_search_without_restore();
        let TopLevelGridRestore::SubfolderExpansion(state) = returned else {
            panic!("subfolder expansion restore was not returned");
        };
        assert_eq!(
            state.removed_paths.iter().next().unwrap().as_ptr(),
            removed_path_ptr
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_open_from_transient_search_or_snapshot_keeps_fallback_return_folder() {
        for snapshot in [true, false] {
            let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("movie.mp4");
            let saved_folder = temp.path().join("before-search");
            std::fs::write(&source, b"media").unwrap();
            std::fs::create_dir(&saved_folder).unwrap();
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            let target = recv(client.create_collection("Target".into()).unwrap());
            poll_until(&mut app, "target was not cataloged", |app| {
                app.collection_catalog_revision(target.collection_id())
                    .is_some()
            });
            seed_search_or_snapshot_without_return_to(
                &mut app,
                source,
                saved_folder.clone(),
                snapshot,
            );

            let source_generation = app.items_generation;
            let source_keys: Vec<_> = app.items.iter().map(GridItem::perf_key).collect();
            app.open_collection_grid_from_navigation(target.collection_id());
            if snapshot {
                assert_collection_return_folder(&app, &saved_folder);
            } else {
                assert!(app.global_search.active);
                assert_eq!(app.items_generation, source_generation);
                assert_eq!(
                    app.items.iter().map(GridItem::perf_key).collect::<Vec<_>>(),
                    source_keys
                );
                assert!(app.top_level_grid_view.return_to().is_none());
                assert!(
                    app.top_level_grid_view
                        .history_navigation_transition()
                        .is_some()
                );
            }
            wait_for_grid(&mut app, target.collection_id());
            assert_collection_return_folder(&app, &saved_folder);
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    fn collection_open_uses_last_transient_fallback_after_snapshot_consumes_return_to() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("movie.mp4");
        let search_folder = temp.path().join("before-search");
        let tag_folder = temp.path().join("before-tag");
        std::fs::write(&source, b"media").unwrap();
        std::fs::create_dir(&search_folder).unwrap();
        std::fs::create_dir(&tag_folder).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let target = recv(client.create_collection("Target".into()).unwrap());
        poll_until(&mut app, "target was not cataloged", |app| {
            app.collection_catalog_revision(target.collection_id())
                .is_some()
        });
        seed_search_or_snapshot_without_return_to(&mut app, source, search_folder.clone(), true);
        app.top_level_grid_view
            .install_return_to(TopLevelGridRestore::Folder(search_folder));
        app.tag_view.active = true;
        app.tag_view.saved_folder = Some(tag_folder.clone());

        app.open_collection_grid_from_navigation(target.collection_id());
        assert_collection_return_folder(&app, &tag_folder);
        assert!(app.snapshot.is_none());
        assert!(!app.tag_view.active);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    #[cfg(windows)]
    fn collection_open_from_detached_transient_video_keeps_fallback_return_folder() {
        for snapshot in [true, false] {
            let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("movie.mp4");
            let saved_folder = temp.path().join("before-search");
            std::fs::write(&source, b"media").unwrap();
            std::fs::create_dir(&saved_folder).unwrap();
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            let target = recv(client.create_collection("Target".into()).unwrap());
            poll_until(&mut app, "target was not cataloged", |app| {
                app.collection_catalog_revision(target.collection_id())
                    .is_some()
            });
            seed_search_or_snapshot_without_return_to(
                &mut app,
                source.clone(),
                saved_folder.clone(),
                snapshot,
            );
            let generation = mount_detached_collection_media(&mut app, source, 1_314, false);

            app.open_collection_grid_from_navigation(target.collection_id());
            if snapshot {
                assert_collection_return_folder(&app, &saved_folder);
            } else {
                assert!(app.global_search.active);
                assert_eq!(app.items_generation, generation);
                assert!(app.top_level_grid_view.return_to().is_none());
                assert!(
                    app.top_level_grid_view
                        .history_navigation_transition()
                        .is_some()
                );
            }
            let assert_source_window = |app: &mut App| {
                app.with_window_viewer_context(1_314, |window| {
                    assert_eq!(window.fullscreen_idx, Some(0));
                    assert_eq!(window.items_generation, generation);
                    assert!(matches!(window.items.as_slice(), [GridItem::Video(_)]));
                    assert!(matches!(
                        window.fs_cache.get(&0),
                        Some(super::super::FsCacheEntry::Video { .. })
                    ));
                    assert!(matches!(
                        window.top_level_grid_view.surface(),
                        TopLevelGridSurface::Snapshot | TopLevelGridSurface::Search(_)
                    ));
                })
                .unwrap();
            };
            assert_source_window(&mut app);
            wait_for_grid(&mut app, target.collection_id());
            assert_collection_return_folder(&app, &saved_folder);
            assert_source_window(&mut app);
            app.shutdown_collection_runtime_for_exit();
        }
    }

    fn collection_pin_request(app: &App, index: usize) -> crate::thumb_loader::LoadRequest {
        let (mtime, size) = app.image_metas[index].unwrap_or_default();
        let mut req = super::super::make_load_request(
            &app.items[index],
            index,
            mtime,
            size,
            false,
            None,
            Some(app.settings.folder_thumb_sort),
            app.settings.folder_thumb_depth,
            &app.folder_pin_map,
            &app.converted_archive_cache_paths,
            None,
            app.current_folder.as_deref(),
            app.folder_thumb_pin_db.as_deref(),
            app.video_pin_db.as_ref(),
            app.use_full_path_cache_keys(),
        )
        .unwrap();
        app.attach_viewer_thumbnail_context(&mut req);
        let crate::thumb_loader::RequestCatalog::CollectionSourceParent { identity, .. } =
            &req.catalog_target
        else {
            panic!("Collection request must retain its logical parent");
        };
        assert_eq!(
            Some(identity.clone()),
            app.items[index]
                .drag_source_path()
                .and_then(Path::parent)
                .and_then(crate::catalog::collection_source_parent_identity)
        );
        req
    }

    #[test]
    fn collection_container_pins_prepare_and_install_folder_zip_pdf_archive_epub() {
        use crate::folder_thumb_pins::{FileKind, FolderPinSource, FolderThumbPinDb};
        let _scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("album");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("cover.png"), b"image").unwrap();
        let zip = temp.path().join("book.zip");
        let pdf = temp.path().join("book.pdf");
        let archive = temp.path().join("book.7z");
        let epub = temp.path().join("book.epub");
        for path in [&zip, &pdf, &archive, &epub] {
            std::fs::write(path, b"container").unwrap();
        }
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.folder_thumb_pin_db = Some(Arc::new(
            FolderThumbPinDb::open_at(&FolderThumbPinDb::db_path()).unwrap(),
        ));
        let expected = std::collections::HashMap::from([
            (
                crate::path_key::normalize_keep_drive(&folder),
                FolderPinSource::File {
                    rel: "cover.png".into(),
                    kind: FileKind::Image,
                },
            ),
            (
                crate::path_key::normalize_keep_drive(&zip),
                FolderPinSource::ZipEntry {
                    zip_rel: String::new(),
                    entry: "chosen.png".into(),
                },
            ),
            (
                crate::path_key::normalize_keep_drive(&pdf),
                FolderPinSource::PdfPage {
                    pdf_rel: String::new(),
                    page: 4,
                },
            ),
            (
                crate::path_key::normalize_keep_drive(&archive),
                FolderPinSource::ZipEntry {
                    zip_rel: String::new(),
                    entry: "chosen.png".into(),
                },
            ),
            (
                crate::path_key::normalize_keep_drive(&epub),
                FolderPinSource::PdfPage {
                    pdf_rel: String::new(),
                    page: 2,
                },
            ),
        ]);
        let expected: std::collections::HashMap<String, crate::folder_thumb_pins::FolderPin> =
            expected
                .into_iter()
                .map(|(key, source)| (key, source.into()))
                .collect();
        for path in [&folder, &zip, &pdf, &archive, &epub] {
            app.folder_thumb_pin_db
                .as_ref()
                .unwrap()
                .set(
                    path,
                    &expected[&crate::path_key::normalize_keep_drive(path)],
                )
                .unwrap();
        }
        let snapshot = collection_with_sources(
            &client,
            &[
                (folder.clone(), CollectionResolvedKind::Folder),
                (zip.clone(), CollectionResolvedKind::Zip),
                (pdf.clone(), CollectionResolvedKind::Pdf),
                (archive.clone(), CollectionResolvedKind::ConvertibleArchive),
                (epub.clone(), CollectionResolvedKind::Pdf),
            ],
        );
        let install = prepare_collection_grid_install(
            &snapshot,
            &app.settings.grid_display_order,
            &app.settings,
            &AtomicBool::new(false),
            None,
            app.video_pin_db.as_ref().map(|db| db.mutation_stamp()),
            app.folder_thumb_pin_db
                .as_ref()
                .map(|db| db.mutation_stamp()),
            app.collection_thumbnail_source_epoch,
            super::super::page_edit_snapshot::PageEditAvailability::for_app(&app),
            app.page_edit_revision,
        )
        .unwrap();
        assert_eq!(
            install.thumbnail_sources.live.sources.folder_pin_map,
            expected
        );
        assert_eq!(
            install
                .thumbnail_sources
                .presentation
                .retained()
                .unwrap()
                .payload
                .folder_pin_map,
            expected
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_eq!(app.folder_pin_map, expected);
        assert!(app.use_full_path_cache_keys());
        for (index, item) in app.items.iter().enumerate() {
            let request = collection_pin_request(&app, index);
            let key = request.cache_key_override.as_ref().unwrap();
            assert!(
                key.contains(crate::thumb_loader::CACHE_KEY_PIN_SUFFIX),
                "{item:?}: {key}"
            );
            match item {
                GridItem::Folder(_) => assert_eq!(request.path, folder.join("cover.png")),
                GridItem::ZipFile(_) | GridItem::ConvertibleArchive { .. } => {
                    assert_eq!(request.zip_entry.as_deref(), Some("chosen.png"))
                }
                GridItem::PdfFile(path) => {
                    assert_eq!(request.pdf_page, Some(if path == &pdf { 4 } else { 2 }))
                }
                _ => panic!("unexpected item {item:?}"),
            }
        }
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    #[cfg(windows)]
    fn collection_nested_video_pin_seeds_match_requests_and_preserve_sibling_map() {
        use crate::folder_thumb_pins::{FileKind, FolderPinSource, FolderThumbPinDb};
        let _scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let outer = temp.path().join("Outer");
        let inner = outer.join("Inner");
        std::fs::create_dir_all(&inner).unwrap();
        let video = inner.join("Clip.mp4");
        std::fs::write(&video, b"video").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.folder_thumb_pin_db = Some(Arc::new(
            FolderThumbPinDb::open_at(&FolderThumbPinDb::db_path()).unwrap(),
        ));
        app.folder_thumb_pin_db
            .as_ref()
            .unwrap()
            .set(
                &outer,
                &FolderPinSource::File {
                    rel: "Inner".into(),
                    kind: FileKind::Folder,
                },
            )
            .unwrap();
        app.folder_thumb_pin_db
            .as_ref()
            .unwrap()
            .set(
                &inner,
                &FolderPinSource::File {
                    rel: "Clip.mp4".into(),
                    kind: FileKind::Video,
                },
            )
            .unwrap();
        app.video_pin_db = Some(
            crate::video_pins::VideoPinDb::open_at(&crate::video_pins::VideoPinDb::db_path())
                .unwrap(),
        );
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
            .encode(&[255, 0, 0, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        app.video_pin_db
            .as_ref()
            .unwrap()
            .set_pin(&video, 1.0, &webp)
            .unwrap();
        let sibling_map = std::collections::HashMap::from([(
            "sibling".into(),
            FolderPinSource::PdfPage {
                pdf_rel: String::new(),
                page: 7,
            },
        )]);
        let sibling_map: std::collections::HashMap<String, crate::folder_thumb_pins::FolderPin> =
            sibling_map
                .into_iter()
                .map(|(key, source)| (key, source.into()))
                .collect();
        let expected_sibling = sibling_map.clone();
        let sibling = app.build_window_context_for_test(1307, move |context| {
            context.folder_pin_map = sibling_map;
        });
        // Distinct spelling reaches the same normalized video key through both containers.
        let snapshot = collection_with_sources(
            &client,
            &[
                (outer.clone(), CollectionResolvedKind::Folder),
                (
                    PathBuf::from(inner.to_string_lossy().to_lowercase()),
                    CollectionResolvedKind::Folder,
                ),
            ],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let retained = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .installed_presentation()
            .unwrap()
            .sources
            .retained()
            .unwrap();
        assert_eq!(retained.payload.video_folder_pin_seeds.len(), 2);
        assert!(
            retained
                .payload
                .video_folder_pin_seeds
                .iter()
                .all(|(_, bytes)| bytes.as_ref() == Some(&webp))
        );
        for index in 0..2 {
            let request = collection_pin_request(&app, index);
            let key = request.cache_key_override.unwrap();
            let cache = app
                .current_color_cache_map
                .as_ref()
                .unwrap()
                .read()
                .unwrap();
            assert_eq!(cache[&key].jpeg_data, webp);
            assert_eq!(
                cache[&key].folder_provenance,
                Some(crate::catalog::FolderThumbProvenance::Seeded)
            );
            assert_eq!(cache[&key].mtime, request.mtime);
            assert_eq!(cache[&key].file_size, request.file_size);
        }
        app.with_viewer_context(sibling, |context| {
            assert_eq!(context.folder_pin_map, expected_sibling)
        })
        .unwrap();
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_container_pin_mutation_refreshes_root_and_rejects_stale_delivery() {
        use crate::folder_thumb_pins::{FileKind, FolderPinSource, FolderThumbPinDb};
        let _scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("album");
        std::fs::create_dir(&folder).unwrap();
        for name in ["old.png", "new.png"] {
            std::fs::write(folder.join(name), b"image").unwrap();
        }
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.folder_thumb_pin_db = Some(Arc::new(
            FolderThumbPinDb::open_at(&FolderThumbPinDb::db_path()).unwrap(),
        ));
        let pin = |name: &str| FolderPinSource::File {
            rel: name.into(),
            kind: FileKind::Image,
        };
        app.folder_thumb_pin_db
            .as_ref()
            .unwrap()
            .set(&folder, &pin("old.png"))
            .unwrap();
        let snapshot =
            collection_with_sources(&client, &[(folder.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let installed = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .installed_presentation()
            .unwrap()
            .clone();
        let old_key = installed.reuse_key.clone();
        let stale_install = prepare_collection_grid_install(
            &snapshot,
            &app.settings.grid_display_order,
            &app.settings,
            &AtomicBool::new(false),
            None,
            app.video_pin_db.as_ref().map(|db| db.mutation_stamp()),
            app.folder_thumb_pin_db
                .as_ref()
                .map(|db| db.mutation_stamp()),
            app.collection_thumbnail_source_epoch,
            super::super::page_edit_snapshot::PageEditAvailability::for_app(&app),
            app.page_edit_revision,
        )
        .unwrap();
        assert!(
            stale_install
                .page_edits
                .as_ref()
                .unwrap()
                .0
                .stamp
                .is_some_and(|stamp| crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(stamp))
        );
        assert!(app.set_folder_thumb_pin(&folder, pin("new.png")));
        assert_ne!(
            old_key,
            app.collection_grid_prepare_reuse_key(snapshot.collection_id(), snapshot.revision())
        );
        // A completion racing a pin write must not be installed under the old stamp.
        let (sender, receiver) = std::sync::mpsc::channel();
        sender.send(Ok(stale_install)).unwrap();
        let stamp = app.collection_grid_stamp().unwrap();
        let generation = app.items_generation;
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Preparing {
            stamp,
            exact_revision: snapshot.revision(),
            installed: Some(Arc::clone(&installed.prepared)),
            lease: crate::collection_store::CollectionReadLease::new(
                crate::collection_store::CollectionReadScope::app_global("grid-test"),
                Instant::now(),
                "prepare",
            ),
            cancel: Arc::new(AtomicBool::new(false)),
            receiver,
        };
        app.poll_collection_grid(&egui::Context::default());
        assert_eq!(app.items_generation, generation);
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_eq!(collection_pin_request(&app, 0).path, folder.join("new.png"));
        assert!(app.remove_folder_thumb_pin(&folder));
        app.consume_folder_thumb_pin_dirty();
        app.poll_collection_grid(&egui::Context::default());
        wait_for_grid(&mut app, snapshot.collection_id());
        assert!(app.folder_pin_map.is_empty());
        assert!(
            !collection_pin_request(&app, 0)
                .cache_key_override
                .unwrap()
                .contains(crate::thumb_loader::CACHE_KEY_PIN_SUFFIX)
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_container_pin_identity_and_seed_retention_cover_all_sources() {
        use crate::folder_thumb_pins::FolderPinSource;
        let prepare = |sources| {
            prepare_collection_grid_thumbnail_sources(sources, &AtomicBool::new(false)).unwrap()
        };
        let empty = prepare(CollectionGridThumbnailSources::default())
            .presentation
            .identity();
        let mut sources = CollectionGridThumbnailSources::default();
        sources.folder_pin_map.insert(
            "container".into(),
            FolderPinSource::PdfPage {
                pdf_rel: String::new(),
                page: 1,
            }
            .into(),
        );
        let pinned = prepare(sources.clone()).presentation.identity();
        assert_ne!(pinned, empty);
        sources.folder_pin_map.insert(
            "container".into(),
            FolderPinSource::PdfPage {
                pdf_rel: String::new(),
                page: 2,
            }
            .into(),
        );
        assert_ne!(prepare(sources.clone()).presentation.identity(), pinned);
        let uncropped = prepare(sources.clone()).presentation.identity();
        sources
            .folder_pin_map
            .get_mut("container")
            .unwrap()
            .cover_crop =
            crate::folder_thumb_pins::CoverCrop::new([0, 0, 500_000, 1_000_000]).unwrap();
        let cropped = prepare(sources.clone()).presentation.identity();
        assert_ne!(
            cropped, uncropped,
            "crop changes must retire the accepted source identity"
        );
        sources
            .folder_pin_map
            .get_mut("container")
            .unwrap()
            .cover_crop =
            crate::folder_thumb_pins::CoverCrop::new([500_000, 0, 1_000_000, 1_000_000]).unwrap();
        assert_ne!(prepare(sources.clone()).presentation.identity(), cropped);
        sources
            .folder_pin_map
            .get_mut("container")
            .unwrap()
            .cover_crop = None;
        assert_eq!(prepare(sources.clone()).presentation.identity(), uncropped);
        let seed = super::super::smart_folder::PreparedVideoFolderPinSeed {
            cache_key: "seed#pin:key".into(),
            video_path: PathBuf::from("clip.mp4"),
            mtime: 1,
            file_size: 5,
        };
        sources.video_folder_pin_seeds = Arc::new(vec![(seed.clone(), None)]);
        let missing = prepare(sources.clone()).presentation.identity();
        sources.video_folder_pin_seeds = Arc::new(vec![(
            seed,
            Some(vec![
                1;
                super::super::top_level_grid_view::MAX_RETAINED_COLLECTION_PIN_BLOB_BYTES
                    + 1
            ]),
        )]);
        let oversized = prepare(sources);
        assert!(matches!(
            oversized.presentation,
            CollectionGridPresentationSources::Oversized(_)
        ));
        assert_ne!(oversized.presentation.identity(), missing);
        assert!(oversized.live.folder_pin_cache.contains_key("seed#pin:key"));
        assert!(oversized.live.sources.video_folder_pin_seeds.is_empty());
    }

    #[test]
    fn phase_a_collection_mask_is_projected_for_accepted_revision() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("masked.png");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let key = crate::adjustment_db::normalize_path(&image);
        app.mask_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        app.conceal_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        let snapshot =
            collection_with_sources(&client, &[(image.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_eq!(app.page_path_key(0).as_deref(), Some(key.as_str()));
        assert!(
            app.mask_pages.contains(&0),
            "paint path must apply the saved mask"
        );
        assert!(
            app.conceal_pages.contains(&0),
            "paint path must apply the saved conceal edit"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn section1328_followup4_aspect_fixup_uses_only_its_own_layout() {
        use crate::settings::{GridViewMode, ThumbAspect};
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _) = start_ready_app(&temp.path().join("collection.db"));
        app.settings.grid_cols = 4;
        app.settings.thumb_aspect_auto = false;
        app.settings.thumb_aspect = ThumbAspect::Square;
        app.install_new_items(
            (0..120)
                .map(|i| GridItem::Image(temp.path().join(format!("image-{i}.png"))))
                .collect(),
            vec![None; 120],
        );
        app.rebuild_visible_indices();
        app.selected = Some(104);
        app.grid_scroll.set_reveal_requested(true);
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let draw = |app: &mut App| {
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100.0, 350.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    assert!(ctx.root_ui(|ui| app.render_grid(ui)).is_none());
                },
            )
            .drop_without_applying_deltas();
        };
        draw(&mut app);
        draw(&mut app);
        let expected = (app.grid_scroll.offset() / app.last_cell_h).floor()
            * (app.last_cell_size * ThumbAspect::Portrait3x4.height_ratio()).round();
        app.fixup_scroll_for_aspect_change(ThumbAspect::Portrait3x4);
        assert_eq!(app.grid_scroll.offset(), expected);
        app.fixup_scroll_for_aspect_change(ThumbAspect::Portrait3x4);
        assert_eq!(
            app.grid_scroll.offset(),
            expected,
            "same-frame double fixup is idempotent"
        );
        app.settings.grid_cols += 1;
        app.fixup_scroll_for_aspect_change(ThumbAspect::Square);
        assert_eq!(
            app.grid_scroll.offset(),
            expected,
            "different columns do not own the old rows"
        );
        app.settings.grid_cols -= 1;
        let owner = app.projected_viewer_context_id();
        if let super::super::GridAspectLayout::Thumbnail { context_id, .. } =
            app.grid_scroll.aspect_layout_mut_for_test()
        {
            *context_id = super::super::ViewerContextId::for_test(u64::MAX);
        }
        app.fixup_scroll_for_aspect_change(ThumbAspect::Square);
        assert_eq!(
            app.grid_scroll.offset(),
            expected,
            "another context does not own this anchor"
        );
        if let super::super::GridAspectLayout::Thumbnail { context_id, .. } =
            app.grid_scroll.aspect_layout_mut_for_test()
        {
            *context_id = owner;
        }
        app.bump_items_generation();
        app.fixup_scroll_for_aspect_change(ThumbAspect::Square);
        assert_eq!(
            app.grid_scroll.offset(),
            expected,
            "different generation has not been laid out"
        );
        app.settings.grid_view_mode = GridViewMode::Details;
        draw(&mut app);
        let details_offset = app.grid_scroll.offset();
        app.settings.grid_view_mode = GridViewMode::Thumbnail;
        app.fixup_scroll_for_aspect_change(ThumbAspect::Portrait3x4);
        assert_eq!(
            app.grid_scroll.offset(),
            details_offset,
            "Details is not thumbnail geometry"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn section1328_followup4_warm_install_does_not_reanchor_previous_grid() {
        use crate::settings::ThumbAspect;
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _client) = start_ready_app(&temp.path().join("collection.db"));
        app.settings.grid_cols = 4;
        app.settings.thumb_aspect_auto = false;
        app.settings.thumb_aspect = ThumbAspect::Portrait2x3;
        app.install_new_items(
            (0..120)
                .map(|i| GridItem::Image(temp.path().join(format!("old-{i}.png"))))
                .collect(),
            vec![None; 120],
        );
        app.rebuild_visible_indices();
        app.selected = Some(104);
        app.grid_scroll.set_reveal_requested(true);
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let draw = |app: &mut App| {
            ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100.0, 350.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    assert!(ctx.root_ui(|ui| app.render_grid(ui)).is_none());
                },
            )
            .drop_without_applying_deltas();
        };
        draw(&mut app);
        draw(&mut app);
        let offset = app.grid_scroll.offset();
        assert!(offset > 0.0);
        let old_generation = app.items_generation;
        app.settings.grid_cols = 10;
        app.settings.thumb_aspect_auto = true;
        let items: Vec<_> = (0..120)
            .map(|i| GridItem::Image(temp.path().join(format!("new-{i}.png"))))
            .collect();
        let mut warm = std::collections::HashMap::new();
        for (index, item) in items.iter().enumerate().take(24) {
            let request = crate::app::make_load_request(
                item,
                index,
                1,
                5,
                false,
                None,
                None,
                0,
                &Default::default(),
                &Default::default(),
                None,
                None,
                None,
                None,
                false,
            )
            .unwrap();
            warm.insert(
                crate::thumb_loader::cache_key_for_request(&request)
                    .unwrap()
                    .into_owned(),
                crate::catalog::CacheEntry {
                    auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                    cover: crate::cover_identity::CoverIdentity::Legacy,
                    mtime: 1,
                    file_size: 5,
                    jpeg_data: Vec::new(),
                    source_dims: Some((96, 128)),
                    layout_dims: None,
                    folder_provenance: None,
                    selection_proof: None,
                },
            );
        }
        // Exercise the shared seed/fixup owner with a new, unpainted item generation.
        // No Collection session is bound: its denominator is published after installation.
        // Catalog entries must actually cause an immediate switch, not a mocked fixup.
        let page_identity_index = Arc::new(
            super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                &items,
                None,
                app.settings.file_type_visibility.clone(),
            ),
        );
        app.install_collection_grid_items_with_thumbnail_sources(
            items,
            vec![Some((1, 5)); 120],
            Some(104),
            Default::default(),
            Arc::new(Default::default()),
            Default::default(),
            warm,
            None,
            120,
            None,
            page_identity_index,
        );
        app.cancel_token.store(true, Ordering::Relaxed);
        assert_ne!(app.items_generation, old_generation);
        assert_eq!(app.auto_aspect.samples.len(), 24);
        assert_eq!(app.effective_thumb_aspect(), ThumbAspect::Portrait3x4);
        assert_eq!(
            app.auto_aspect.switches_done, 1,
            "warm seed must actually switch"
        );
        assert!(app.grid_scroll.reveal_requested());
        assert_eq!(
            app.grid_scroll.offset(),
            offset,
            "unpainted list borrowed the prior grid's row height"
        );
        draw(&mut app);
        draw(&mut app);
        assert_eq!(app.selected, Some(104));
        let center = (104 / 10) as f32 * app.last_cell_h + app.last_cell_h / 2.0;
        assert!(
            center >= app.grid_scroll.offset()
                && center <= app.grid_scroll.offset() + app.last_viewport_h
        );
        let settled = app.grid_scroll.offset();
        app.maybe_apply_auto_aspect(true);
        draw(&mut app);
        assert_eq!(app.grid_scroll.offset(), settled);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn phase_a_collection_install_projects_zip_page_key() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let zip = temp.path().join("pages.zip");
        std::fs::write(&zip, b"zip").unwrap();
        let (mut app, _client) = start_ready_app(&temp.path().join("collection.db"));
        let item = GridItem::ZipImage {
            zip_path: zip.clone(),
            entry_name: "page.png".into(),
        };
        let key = crate::adjustment_db::zip_entry_key(&zip, "page.png");
        app.mask_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        let prepared = super::super::page_edit_snapshot::PageEditSnapshot::load_and_project(
            std::slice::from_ref(&item),
            super::super::page_edit_snapshot::PageEditAvailability {
                mask: true,
                ..Default::default()
            },
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
        let page_identity_index = Arc::new(
            super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                std::slice::from_ref(&item),
                None,
                app.settings.file_type_visibility.clone(),
            ),
        );
        app.install_collection_grid_items_with_thumbnail_sources(
            vec![item],
            vec![Some((1, 5))],
            None,
            std::collections::HashMap::new(),
            Arc::new(std::collections::HashMap::new()),
            Default::default(),
            Default::default(),
            None,
            0,
            Some(prepared),
            page_identity_index,
        );
        assert_eq!(app.page_path_key(0).as_deref(), Some(key.as_str()));
        assert!(
            app.mask_pages.contains(&0),
            "ZIP member uses its exact page key"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn phase_a2_collection_prepare_rejects_external_edit_after_worker_read() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("stale.png");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let key = crate::adjustment_db::normalize_path(&image);
        app.mask_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        let snapshot = collection_with_sources(&client, &[(image, CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let installed = app
            .top_level_grid_view
            .collection_session()
            .and_then(|session| session.prepared().cloned())
            .unwrap();
        let old_snapshot = app.page_edit_snapshot.as_deref().unwrap().clone();
        let old_projection = old_snapshot.project(&app.items);
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(Ok(CollectionGridPreparedInstall {
                page_identity_index: prepare_collection_page_identity_index(
                    &installed,
                    app.settings.file_type_visibility.clone(),
                ),
                prepared: (*installed).clone(),
                page_edits: Some((old_snapshot.clone(), old_projection)),
                retained_page_edits: Some(Arc::new(old_snapshot)),
                page_edit_revision: app.page_edit_revision,
                thumbnail_sources: prepare_collection_grid_thumbnail_sources(
                    CollectionGridThumbnailSources::default(),
                    &AtomicBool::new(false),
                )
                .unwrap(),
                auto_aspect_lookup: None,
                reuse_key: app.collection_grid_prepare_reuse_key(
                    installed.collection_id,
                    installed.collection_revision,
                ),
            }))
            .unwrap();
        app.mask_db.as_ref().unwrap().delete(&key).unwrap();
        let stamp = app.collection_grid_stamp().unwrap();
        let generation = app.items_generation;
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Preparing {
            stamp,
            exact_revision: installed.collection_revision,
            lease: crate::collection_store::CollectionReadLease::new(
                crate::collection_store::CollectionReadScope::app_global("edit-stamp-test"),
                Instant::now(),
                "prepare",
            ),
            installed: Some(Arc::clone(&installed)),
            cancel: Arc::new(AtomicBool::new(false)),
            receiver,
        };
        app.poll_collection_grid(&egui::Context::default());
        assert_eq!(app.items_generation, generation, "stale edit was installed");
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::RequestNeeded { .. }
        ));
        wait_for_grid(&mut app, snapshot.collection_id());
        assert!(!app.mask_pages.contains(&0));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn thumb_container_icon_kinds_preferences_preserve_collection_root_and_denominator() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("folder");
        let other_folder = temp.path().join("other-folder");
        let image = temp.path().join("picture.png");
        std::fs::create_dir(&folder).unwrap();
        std::fs::create_dir(&other_folder).unwrap();
        image::RgbImage::new(2, 3).save(&image).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = collection_with_sources(
            &client,
            &[
                (folder, CollectionResolvedKind::Folder),
                (other_folder, CollectionResolvedKind::Folder),
                (image, CollectionResolvedKind::Image),
            ],
        );
        app.settings.thumb_container_icon_kinds = crate::grid_item::ContainerIconKinds::ALL;
        app.settings.thumb_aspect_auto = true;
        app.open_collection_grid(created.collection_id(), None);
        wait_for_grid(&mut app, created.collection_id());
        let presentation = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .installed_presentation()
            .unwrap()
            .clone();
        assert_eq!(presentation.prepared.auto_aspect_eligible_total, 3);
        assert_eq!(app.auto_aspect_eligible_total(), 1);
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
        app.apply_preferences_dialog(&egui::Context::default());
        assert_eq!(
            app.settings.thumb_container_icon_kinds,
            crate::grid_item::ContainerIconKinds::NONE
        );
        assert_eq!(app.auto_aspect_eligible_total(), 3);
        assert_eq!(app.items, items);
        assert_eq!(app.current_folder, folder);
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.selected, Some(1));
        assert_eq!(app.grid_scroll, scroll);
        assert_eq!(app.top_level_grid_view.surface(), &surface);
        assert!(Arc::ptr_eq(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .installed_presentation()
                .unwrap(),
            &presentation,
        ));
        for (item, thumb) in app.items.iter().zip(&app.thumbnails) {
            if crate::grid_item::container_icon_only(
                item,
                crate::grid_item::ContainerIconKinds::ALL,
            ) {
                assert!(matches!(thumb, ThumbnailState::Pending));
            }
        }
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn root_auto_aspect_restores_before_real_rows_and_excludes_unsampleable_items() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        use crate::auto_aspect_cache::CollectionAutoAspectCache;
        use crate::settings::ThumbAspect;

        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("cover.png");
        let audio = temp.path().join("song.mp3");
        let missing = temp.path().join("missing.png");
        std::fs::write(&image, b"test image").unwrap();
        std::fs::write(&audio, b"test audio").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = collection_with_sources(
            &client,
            &[
                (image, CollectionResolvedKind::Image),
                (audio, CollectionResolvedKind::Audio),
                (missing, CollectionResolvedKind::Image),
            ],
        );
        let cache_path = temp.path().join("auto_aspect_cache.db");
        let mut writer = CollectionAutoAspectCache::spawn_at(cache_path.clone()).unwrap();
        writer
            .record(created.collection_id(), ThumbAspect::Landscape16x9, 7, 9)
            .unwrap();
        drop(writer); // Process restart: only the SQLite row survives.
        app.collection_auto_aspect_cache =
            Some(CollectionAutoAspectCache::spawn_at(cache_path).unwrap());
        app.settings.thumb_aspect_auto = true;

        app.open_collection_grid(created.collection_id(), None);
        assert!(app.items.is_empty());
        assert_eq!(app.auto_aspect.current, None);
        wait_for_grid(&mut app, created.collection_id());
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Landscape16x9));
        assert_eq!(app.auto_aspect_eligible_total(), 2);
        let installed = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::installed_presentation)
            .unwrap()
            .clone();
        assert_eq!(installed.prepared.auto_aspect_eligible_total, 2);
        let original_generation = app.items_generation;
        app.items_generation = app.items_generation.wrapping_add(1);
        assert_eq!(
            app.auto_aspect_eligible_total(),
            0,
            "a stale items-generation binding must not expose the prepared denominator"
        );
        app.items_generation = original_generation;
        let mut wrong_context = (*installed.prepared).clone();
        wrong_context.collection_id = CollectionId::new();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load =
            CollectionGridLoadState::Ready(Arc::new(CollectionGridInstalledPresentation::new(
                Arc::new(wrong_context),
                installed.sources.clone(),
                installed.reuse_key.clone(),
                Arc::clone(&installed.page_identity_index),
            )));
        assert_eq!(
            app.auto_aspect_eligible_total(),
            0,
            "a prepared snapshot from another Collection context must fail closed"
        );
        let mut wrong_revision = (*installed.prepared).clone();
        wrong_revision.collection_revision = wrong_revision.collection_revision.wrapping_add(1);
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load =
            CollectionGridLoadState::Ready(Arc::new(CollectionGridInstalledPresentation::new(
                Arc::new(wrong_revision),
                installed.sources.clone(),
                installed.reuse_key.clone(),
                Arc::clone(&installed.page_identity_index),
            )));
        assert_eq!(app.auto_aspect_eligible_total(), 0);
        let mut wrong_length = (*installed.prepared).clone();
        wrong_length.entries = Arc::from(Vec::new());
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load =
            CollectionGridLoadState::Ready(Arc::new(CollectionGridInstalledPresentation::new(
                Arc::new(wrong_length),
                installed.sources.clone(),
                installed.reuse_key.clone(),
                Arc::clone(&installed.page_identity_index),
            )));
        assert_eq!(app.auto_aspect_eligible_total(), 0);
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Ready(installed);
        assert_eq!(app.auto_aspect_eligible_total(), 2);
        assert!(matches!(app.auto_aspect_cache_target(),
            Some(super::super::AutoAspectCacheTarget::CollectionRoot(id)) if id == created.collection_id()));

        app.save_auto_aspect_cache(ThumbAspect::Portrait3x4, 1, 1);
        app.open_collection_grid(created.collection_id(), None);
        assert!(app.items.is_empty());
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait3x4));
        wait_for_grid(&mut app, created.collection_id());
        assert_eq!(app.auto_aspect.current, Some(ThumbAspect::Portrait3x4));

        let entry = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .prepared()
            .unwrap()
            .entries[0]
            .clone();
        let session = app.top_level_grid_view.collection_session_mut().unwrap();
        session.wanted_revision += 1;
        assert!(app.auto_aspect_cache_target().is_none());
        app.save_auto_aspect_cache(ThumbAspect::Square, 1, 1);
        assert_eq!(
            app.collection_auto_aspect_cache
                .as_ref()
                .unwrap()
                .cached(created.collection_id())
                .unwrap()
                .aspect,
            ThumbAspect::Portrait3x4
        );
        let session = app.top_level_grid_view.collection_session_mut().unwrap();
        session.wanted_revision = session.accepted_revision;
        session.position = CollectionGridPosition::PhysicalSource {
            entry_id: entry.entry_id,
            source_key: entry.source_key,
            path: temp.path().join("child"),
        };
        assert!(app.auto_aspect_cache_target().is_none());
        let session = app.top_level_grid_view.collection_session_mut().unwrap();
        session.position = CollectionGridPosition::Root;
        session.load = CollectionGridLoadState::Failed {
            message: "test".into(),
            installed: None,
        };
        assert!(app.auto_aspect_cache_target().is_none());
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Deleted { installed: None };
        assert!(app.auto_aspect_cache_target().is_none());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn root_order_controls_use_installed_revision_and_preserve_global_sort_and_header_contract() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        use crate::collection_store::CollectionOrderMode;
        use crate::settings::{DetailsSortKey, GridViewMode, SortOrder};

        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.png");
        std::fs::write(&source, b"source").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = collection_with_sources(&client, &[(source, CollectionResolvedKind::Image)]);
        app.settings.grid_view_mode = GridViewMode::Details;
        app.settings.sort_order = SortOrder::DateDesc;
        app.settings.details_sort_key = DetailsSortKey::Name;
        app.open_collection_grid(created.collection_id(), None);
        assert_eq!(app.settings.details_sort_key, DetailsSortKey::Toolbar);
        assert!(app.collection_grid_root_order().unwrap().is_err());
        assert_eq!(
            app.grid_sort_lock_reason(),
            Some(super::super::GridSortLockReason::CollectionLoading)
        );
        wait_for_grid(&mut app, created.collection_id());
        let manual = app.collection_grid_root_order().unwrap().unwrap();
        assert_eq!(manual.mode, CollectionOrderMode::Manual);
        assert!(app.details_header_sort_locked());
        assert_eq!(app.grid_sort_lock_reason(), None);

        assert!(app.request_collection_grid_set_order(
            manual,
            CollectionOrderMode::Standard,
            SortOrder::FileName,
            CollectionGridSetOrderRoute::StandardControl,
        ));
        poll_until(
            &mut app,
            "Standard order did not install",
            |app| matches!(app.collection_grid_root_order(), Some(Ok(order)) if order.mode == CollectionOrderMode::Standard && order.content.expected_revision > manual.content.expected_revision),
        );
        assert_eq!(app.settings.sort_order, SortOrder::DateDesc);
        assert!(!app.details_header_sort_locked());
        app.settings.details_sort_key = DetailsSortKey::Name;
        app.rebuild_details_order();
        assert!(app.details_header_sort_active());
        assert_eq!(
            app.grid_sort_lock_reason(),
            Some(super::super::GridSortLockReason::DetailsHeaderSort)
        );

        let standard = app.collection_grid_root_order().unwrap().unwrap();
        assert!(!app.request_collection_grid_set_order(
            standard,
            CollectionOrderMode::Standard,
            standard.standard_sort,
            CollectionGridSetOrderRoute::StandardControl,
        ));
        assert_eq!(app.settings.details_sort_key, DetailsSortKey::Name);
        assert!(app.request_collection_grid_set_order(
            standard,
            CollectionOrderMode::Standard,
            standard.standard_sort,
            CollectionGridSetOrderRoute::CollectionMenu,
        ));
        assert_eq!(app.settings.details_sort_key, DetailsSortKey::Toolbar);
        assert!(
            app.collection_export_all_available(),
            "local header reset must not enqueue an actor operation"
        );
        app.set_details_sort_key(DetailsSortKey::Modified);
        app.set_details_sort_key(DetailsSortKey::Name);
        assert_eq!(app.settings.details_sort_key, DetailsSortKey::Name);
        assert!(app.settings.details_sort_ascending);
        assert_eq!(
            app.settings.details_sort_key,
            DetailsSortKey::Name,
            "a later header selection must have no pending no-op reply to overwrite it"
        );
        assert!(app.request_collection_grid_set_order(
            standard,
            CollectionOrderMode::Standard,
            standard.standard_sort,
            CollectionGridSetOrderRoute::CollectionMenu,
        ));
        assert_eq!(app.settings.details_sort_key, DetailsSortKey::Toolbar);
        let unchanged_standard = app.collection_grid_root_order().unwrap().unwrap();
        assert_eq!(
            unchanged_standard.content.expected_revision,
            standard.content.expected_revision
        );
        assert_eq!(app.settings.sort_order, SortOrder::DateDesc);

        app.settings.details_sort_key = DetailsSortKey::Name;
        app.rebuild_details_order();
        let standard = app.collection_grid_root_order().unwrap().unwrap();
        assert!(app.request_collection_grid_set_order(
            standard,
            CollectionOrderMode::Shuffle,
            standard.standard_sort,
            CollectionGridSetOrderRoute::CollectionMenu,
        ));
        poll_until(
            &mut app,
            "Shuffle order did not install",
            |app| matches!(app.collection_grid_root_order(), Some(Ok(order)) if order.mode == CollectionOrderMode::Shuffle && order.content.expected_revision > standard.content.expected_revision),
        );
        assert_eq!(app.settings.details_sort_key, DetailsSortKey::Toolbar);
        assert!(app.details_header_sort_locked());
        assert_eq!(app.grid_sort_lock_reason(), None);
        assert_eq!(app.settings.sort_order, SortOrder::DateDesc);

        let shuffle = app.collection_grid_root_order().unwrap().unwrap();
        let first_shuffle_seed = recv(
            client
                .load_collection(created.collection_id())
                .expect("load first shuffle"),
        )
        .definition
        .shuffle_seed;
        assert!(app.request_collection_grid_set_order(
            shuffle,
            CollectionOrderMode::Shuffle,
            shuffle.standard_sort,
            CollectionGridSetOrderRoute::StandardControl,
        ));
        poll_until(
            &mut app,
            "Shuffle reselection did not install",
            |app| matches!(app.collection_grid_root_order(), Some(Ok(order)) if order.mode == CollectionOrderMode::Shuffle && order.content.expected_revision > shuffle.content.expected_revision),
        );
        assert_eq!(app.settings.sort_order, SortOrder::DateDesc);
        let second_shuffle_seed = recv(
            client
                .load_collection(created.collection_id())
                .expect("load second shuffle"),
        )
        .definition
        .shuffle_seed;
        assert_ne!(first_shuffle_seed, second_shuffle_seed);

        let anchor = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .prepared()
            .unwrap()
            .entries[0]
            .clone();
        let child = temp.path().join("child.zip");
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .position = CollectionGridPosition::PhysicalSource {
            entry_id: anchor.entry_id,
            source_key: anchor.source_key,
            path: child.clone(),
        };
        app.current_folder = Some(child.clone());
        app.items = vec![
            GridItem::Image(temp.path().join("b.jpg")),
            GridItem::Image(temp.path().join("a.jpg")),
        ];
        // Physical source adoption replaces the root's extracted recipe together with rows.
        // This fixture represents a ZIP book, not a directory with a ZIP suffix.
        app.projection_recipe = super::super::book_materialization::ProjectionRecipe::for_physical(
            &app.settings,
            &child,
            &child,
            crate::app::PhysicalSourceKind::ContainerFile,
            &app.items,
        );
        assert!(matches!(
            app.projection_recipe,
            super::super::book_materialization::ProjectionRecipe::Book(_)
        ));
        app.visible_indices = vec![0, 1];
        app.settings.details_sort_key = DetailsSortKey::Name;
        app.rebuild_details_order();
        assert!(app.collection_grid_root_order().is_none());
        assert!(app.page_order_locked_for_current_view());
        assert!(!app.details_header_sort_active());
        assert_eq!(app.details_order, vec![0, 1]);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn standard_root_header_sort_only_reorders_rows_not_reader_or_spread() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        use crate::collection_store::CollectionOrderMode;
        use crate::settings::{DetailsSortKey, GridViewMode, SortOrder, SpreadMode};
        use crate::ui_fullscreen::SpreadPair;

        let temp = tempfile::tempdir().unwrap();
        let sources = ["c.png", "a.png", "b.png"]
            .into_iter()
            .map(|name| {
                let source = temp.path().join(name);
                std::fs::write(&source, b"source").unwrap();
                (source, CollectionResolvedKind::Image)
            })
            .collect::<Vec<_>>();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = collection_with_sources(&client, &sources);
        app.settings.grid_view_mode = GridViewMode::Details;
        app.open_collection_grid(created.collection_id(), None);
        wait_for_grid(&mut app, created.collection_id());

        let manual = app.collection_grid_root_order().unwrap().unwrap();
        assert!(app.request_collection_grid_set_order(
            manual,
            CollectionOrderMode::Standard,
            SortOrder::FileName,
            CollectionGridSetOrderRoute::StandardControl,
        ));
        poll_until(&mut app, "Standard order did not install", |app| {
            matches!(
                app.collection_grid_root_order(),
                Some(Ok(order)) if order.mode == CollectionOrderMode::Standard
                    && order.content.expected_revision > manual.content.expected_revision
            )
        });
        assert_eq!(
            app.items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["a.png", "b.png", "c.png"]
        );

        app.settings.details_sort_key = DetailsSortKey::Name;
        app.settings.details_sort_ascending = false;
        app.rebuild_details_order();
        assert_eq!(app.current_grid_order(), &[2, 1, 0]);
        assert_eq!(app.current_reader_order(), &[0, 1, 2]);
        assert_eq!(app.get_still_image_indices().as_ref(), &[0, 1, 2]);
        assert_eq!(app.fullscreen_boundary_jump_target(0, true), Some(2));
        app.spread_mode = SpreadMode::Ltr;
        assert_eq!(
            app.resolve_spread_pair(0),
            SpreadPair::Double { left: 0, right: 1 }
        );

        // A watch notice may make the root stale while fullscreen still owns the installed rows.
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .wanted_revision += 1;
        assert!(app.collection_grid_root_order().unwrap().is_err());
        assert_eq!(app.current_reader_order(), &[0, 1, 2]);

        // A physical child keeps its existing details/navigation order.
        let entry = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .prepared()
            .unwrap()
            .entries[0]
            .clone();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .position = CollectionGridPosition::PhysicalSource {
            entry_id: entry.entry_id,
            source_key: entry.source_key,
            path: temp.path().join("child"),
        };
        assert_eq!(app.current_reader_order(), app.current_grid_order());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn explicit_collection_open_participates_in_typed_back_forward_history() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let physical_a = temp.path().join("physical-a");
        let physical_b = temp.path().join("physical-b");
        std::fs::create_dir(&physical_a).unwrap();
        std::fs::create_dir(&physical_b).unwrap();
        std::fs::write(physical_b.join("page.jpg"), b"page").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        app.current_folder = Some(physical_a.clone());

        let first = recv(
            client
                .create_collection("First".into())
                .expect("create first"),
        );
        let second = recv(
            client
                .create_collection("Second".into())
                .expect("create second"),
        );
        app.open_collection_grid_from_navigation(first.collection_id());
        wait_for_grid(&mut app, first.collection_id());
        assert!(matches!(
            app.folder_history_back_target(),
            Some(super::super::FolderNavHistoryTarget::Path(path))
                if crate::folder_tree::path_eq(path, &physical_a)
        ));

        app.open_collection_grid_from_navigation(second.collection_id());
        wait_for_grid(&mut app, second.collection_id());
        assert!(
            matches!(
                app.folder_history_back_target(),
                Some(super::super::FolderNavHistoryTarget::Collection(restore))
                    if restore.identity.collection_id == first.collection_id()
            ),
            "back={:?}, current={:?}",
            app.folder_history_back_target(),
            app.folder_nav_current_target()
        );

        let renamed_first = recv(
            client
                .rename_collection(
                    first.collection_id(),
                    first.revision(),
                    "First renamed".into(),
                )
                .expect("rename first while its history entry is parked"),
        );

        let back = app
            .folder_history_back_target()
            .cloned()
            .expect("back to first");
        assert!(
            app.dispatch_main_folder_history_input(super::super::FolderHistoryDirection::Back,)
                .is_none()
        );
        wait_for_grid(&mut app, first.collection_id());
        let expected_return_to = match &back {
            super::super::FolderNavHistoryTarget::Collection(root) => root.return_to.clone(),
            _ => unreachable!(),
        };
        assert_eq!(
            app.top_level_grid_view.return_origin(),
            expected_return_to.as_deref(),
        );
        assert_eq!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .accepted_revision,
            renamed_first.revision(),
            "history owns the stable collection id and reloads its latest revision",
        );
        assert_eq!(app.address, "コレクション: First renamed");
        assert!(matches!(
            app.folder_history_forward_target(),
            Some(super::super::FolderNavHistoryTarget::Collection(restore))
                if restore.identity.collection_id == second.collection_id()
        ));

        let scan =
            super::super::folder_scan::scan_directory_with_settings(&physical_b, &app.settings)
                .unwrap();
        assert!(app.load_folder_with_scan_owned(
            physical_b.clone(),
            Some(scan),
            super::super::OpenRequestOwner::Navigation,
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert!(
            matches!(
                app.folder_history_back_target(),
                Some(super::super::FolderNavHistoryTarget::Collection(restore))
                    if restore.identity.collection_id == first.collection_id()
            ),
            "back={:?}, current={:?}",
            app.folder_history_back_target(),
            app.folder_nav_current_target()
        );
        let back = app
            .folder_history_back_target()
            .cloned()
            .expect("back to first again");
        assert!(
            app.dispatch_main_folder_history_input(super::super::FolderHistoryDirection::Back,)
                .is_none()
        );
        wait_for_grid(&mut app, first.collection_id());
        let expected_return_to = match &back {
            super::super::FolderNavHistoryTarget::Collection(root) => root.return_to.clone(),
            _ => unreachable!(),
        };
        assert_eq!(
            app.top_level_grid_view.return_origin(),
            expected_return_to.as_deref(),
        );
        assert!(matches!(
            app.folder_history_forward_target(),
            Some(super::super::FolderNavHistoryTarget::Path(path))
                if crate::folder_tree::path_eq(path, &physical_b)
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn section1473_collection_native_outer_retains_complete_temporary_origin() {
        assert_collection_native_outer_complete_temporary_origin(false, false);
    }

    #[test]
    fn section1473_collection_native_rar_transfer_retains_complete_temporary_origin() {
        assert_collection_native_outer_complete_temporary_origin(true, false);
    }

    #[test]
    fn section1473_collection_native_outer_from_physical_preserves_complete_origin() {
        assert_collection_native_outer_complete_temporary_origin(false, true);
    }

    fn assert_collection_native_outer_complete_temporary_origin(
        direct_rar: bool,
        physical_source: bool,
    ) {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let origin = temp.path().join("before-collection");
        std::fs::create_dir(&origin).unwrap();
        let sources = [
            temp.path().join("first"),
            temp.path()
                .join(if direct_rar { "second.rar" } else { "second" }),
        ];
        for (index, source) in sources.iter().enumerate() {
            if direct_rar && index == 1 {
                std::fs::copy(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("testdata/archives/multiwindow-rar-nav/01-direct.rar"),
                    source,
                )
                .unwrap();
            } else {
                std::fs::create_dir(source).unwrap();
                image::RgbImage::from_pixel(2, 2, image::Rgb([255, 0, 0]))
                    .save(source.join("page.png"))
                    .unwrap();
            }
        }
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        app.load_folder_and_finish_for_test(origin.clone());
        poll_real_history_load(&mut app, Some(&origin), None);
        let entrance = app.capture_top_level_origin().unwrap();
        let collection = collection_with_sources(
            &client,
            &sources
                .iter()
                .cloned()
                .enumerate()
                .map(|(index, path)| {
                    (
                        path,
                        if direct_rar && index == 1 {
                            CollectionResolvedKind::ConvertibleArchive
                        } else {
                            CollectionResolvedKind::Folder
                        },
                    )
                })
                .collect::<Vec<_>>(),
        );
        app.open_collection_grid_from_navigation(collection.collection_id());
        wait_for_grid(&mut app, collection.collection_id());
        app.selected = Some(0);
        let root = app.current_top_level_restore_snapshot().unwrap();
        assert_eq!(app.top_level_grid_view.return_origin(), Some(&entrance));

        // The ordinary typed return installs the complete Collection payload after native
        // preparation. Check that path before exercising the independent native outer route.
        app.open_global_search();
        app.replace_search_view_items(Vec::new(), Vec::new());
        assert_eq!(app.capture_top_level_origin().unwrap().restore, root);
        app.close_global_search();
        wait_for_grid(&mut app, collection.collection_id());
        assert_eq!(app.current_top_level_restore_snapshot().unwrap(), root);
        assert_eq!(app.top_level_grid_view.return_origin(), Some(&entrance));

        if physical_source {
            let owner = app
                .collection_grid_physical_load_owner(0, &sources[0])
                .unwrap();
            assert!(app.load_folder_with_scan_owned(
                sources[0].clone(),
                None,
                super::super::OpenRequestOwner::CollectionGridPhysical(owner),
                super::super::StartupListIntent::ExplicitList,
            ));
            poll_real_history_load(&mut app, Some(&sources[0]), None);
            let physical = app.current_top_level_restore_snapshot().unwrap();
            app.open_global_search();
            app.replace_search_view_items(Vec::new(), Vec::new());
            app.close_global_search();
            poll_real_history_load(&mut app, Some(&sources[0]), None);
            assert_eq!(app.current_top_level_restore_snapshot().unwrap(), physical);
            assert_eq!(app.top_level_grid_view.return_origin(), Some(&entrance));
        } else {
            app.open_global_search();
            app.replace_search_view_items(
                vec![GridItem::Image(sources[0].join("page.png"))],
                vec![None],
            );
            app.finish_page_identity_preparation_for_test();
            assert!(app.top_level_grid_view.collection_session().is_none());
            let Some(TopLevelGridRestore::Collection(saved)) = app.top_level_grid_view.return_to()
            else {
                panic!("temporary view must own its complete Collection origin");
            };
            assert_eq!(saved.return_to.as_deref(), Some(&entrance));
        }
        app.open_fullscreen(0, super::super::HistoryTrigger::UserChosen);
        assert_eq!(app.fullscreen_idx, Some(0));
        let ctx = egui::Context::default();
        app.handle_fullscreen_ctrl_nav_context(&ctx, 0, true, false);
        assert!(
            app.top_level_grid_view.collection_navigation_pending(),
            "the production fullscreen caller must enter the native Collection route"
        );
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            app.settle_open_path_classification_for_test();
            app.poll_collection_ui(&ctx);
            app.poll_collection_navigation(&ctx);
            app.poll_collection_grid(&ctx);
            app.poll_collection_history_transition(&ctx);
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                app.service_and_show_archive_convert_for_test(ctx)
            })
            .drop_without_applying_deltas();
            if let Some(state) = &app.archive_convert {
                assert!(
                    !matches!(
                        state.phase,
                        crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Confirm { .. }
                            | crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Error { .. }
                    ),
                    "direct RAR fixture unexpectedly needs confirmation or failed"
                );
            }
            app.poll_zip_enumerate();
            app.poll_sidecar_restore(&ctx);
            if app.effective_folder().as_ref() == Some(&sources[1])
                && !app.top_level_grid_view.collection_navigation_pending()
                && app
                    .top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
                && app.archive_convert.is_none()
                && app.zip_enumerate_pending.is_none()
                && !app.sidecar_restore_active()
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "native outer destination did not adopt"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            app.top_level_grid_view.return_origin(),
            Some(&entrance),
            "native session reconstruction must retain the captured Collection entrance"
        );
        let TopLevelGridRestore::CollectionPhysical(physical) =
            app.current_top_level_restore_snapshot().unwrap()
        else {
            panic!("native outer must publish the actual Collection physical destination");
        };
        assert_eq!(physical.root.return_to.as_deref(), Some(&entrance));
        assert_eq!(physical.root.revision_at_open, collection.revision());
        assert_eq!(
            physical.root.viewport_anchor.as_ref().unwrap().entry_id,
            collection.entries[1].id
        );
        assert_eq!(physical.root_source_path, sources[1]);
        assert_eq!(physical.visible_path, sources[1]);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn failed_independent_folder_load_keeps_collection_surface_and_history_unchanged() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.png");
        std::fs::write(&source, b"source").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(source, CollectionResolvedKind::Image)]);
        app.open_collection_grid_from_navigation(snapshot.collection_id());
        wait_for_grid(&mut app, snapshot.collection_id());
        let before = app.folder_nav_history_snapshot();

        // §6.3(1): main accepts the request before its worker can discover a missing path.
        // The bool wrapper also accepts Classifying; failure is a completion outcome.
        assert!(matches!(
            app.load_folder_with_scan_owned_outcome(
                temp.path().join("missing-folder"),
                None,
                super::super::OpenRequestOwner::Navigation,
                crate::app::StartupListIntent::ExplicitList,
            ),
            crate::app::FolderOpenOutcome::Classifying
        ));
        app.finish_direct_navigation_scan_for_test();
        assert!(app.fs_feedback_toast.as_ref().is_some_and(|(text, _, _)| {
            text.contains("フォルダを読み取れませんでした")
        }));
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(identity)
                if identity.collection_id == snapshot.collection_id()
        ));
        assert_eq!(app.folder_nav_back_stack, before.back_stack);
        assert_eq!(app.folder_nav_forward_stack, before.forward_stack);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn deleted_mounted_root_is_not_recaptured_by_back_or_physical_navigation() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let physical_a = temp.path().join("physical-a");
        let physical_b = temp.path().join("physical-b");
        std::fs::create_dir(&physical_a).unwrap();
        std::fs::create_dir(&physical_b).unwrap();
        std::fs::write(physical_b.join("page.jpg"), b"page").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        app.current_folder = Some(physical_a.clone());
        let snapshot = recv(
            client
                .create_collection("Deleted while mounted".into())
                .expect("create collection"),
        );
        app.open_collection_grid_from_navigation(snapshot.collection_id());
        wait_for_grid(&mut app, snapshot.collection_id());
        assert!(matches!(
            app.folder_history_back_target(),
            Some(super::super::FolderNavHistoryTarget::Path(path))
                if crate::folder_tree::path_eq(path, &physical_a)
        ));

        recv(
            client
                .delete_collection(snapshot.collection_id(), snapshot.revision())
                .expect("delete collection"),
        );
        poll_until(&mut app, "deleted root did not settle", |app| {
            !app.collection_catalog_contains(snapshot.collection_id())
                && app
                    .top_level_grid_view
                    .collection_session()
                    .is_some_and(|session| {
                        matches!(session.load, CollectionGridLoadState::Deleted { .. })
                    })
        });

        let back = app
            .folder_history_back_entry()
            .cloned()
            .expect("physical A remains the valid Back target");
        assert!(matches!(
            back.location,
            super::super::FolderNavHistoryTarget::Path(ref path)
                if crate::folder_tree::path_eq(path, &physical_a)
        ));
        assert!(
            app.folder_nav_forward_stack
                .iter()
                .all(|target| target.collection_id() != Some(snapshot.collection_id())),
            "the mounted Deleted presentation is feedback, not a Forward destination",
        );

        // The Back target is only selected above; until dispatch, the Deleted root remains the
        // visible surface. Recreate that valid physical target and verify a successful independent
        // load cannot capture the deleted collection as its origin either.
        app.set_active_folder_nav_suppress_record_once(false);
        app.folder_nav_back_stack =
            vec![super::super::FolderNavHistoryTarget::Path(physical_a.clone()).into()];
        let scan =
            super::super::folder_scan::scan_directory_with_settings(&physical_b, &app.settings)
                .unwrap();
        assert!(app.load_folder_with_scan_owned(
            physical_b.clone(),
            Some(scan),
            super::super::OpenRequestOwner::Navigation,
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert_eq!(app.current_folder.as_deref(), Some(physical_b.as_path()));
        assert!(
            app.folder_nav_back_stack
                .iter()
                .all(|target| target.collection_id() != Some(snapshot.collection_id())),
            "successful physical adoption must not reinsert an authoritatively deleted ID",
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn root_delete_resolution_is_checked_first_fail_closed_and_child_physical() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.png");
        let second = temp.path().join("second.png");
        let folder = temp.path().join("folder");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        std::fs::create_dir(&folder).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(
            &client,
            &[
                (first.clone(), CollectionResolvedKind::Image),
                (second.clone(), CollectionResolvedKind::Image),
                (folder.clone(), CollectionResolvedKind::Folder),
            ],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .unwrap()
            .clone();
        let first_index = prepared
            .entries
            .iter()
            .position(|entry| entry.source_path == first)
            .unwrap();
        let second_index = prepared
            .entries
            .iter()
            .position(|entry| entry.source_path == second)
            .unwrap();
        let folder_index = prepared
            .entries
            .iter()
            .position(|entry| entry.source_path == folder)
            .unwrap();
        app.selected = Some(first_index);
        app.checked.insert(second_index);
        let CollectionRootDeleteResolution::Ready(target) =
            app.collection_root_delete_resolution(app.selected, true)
        else {
            panic!("installed root binding must resolve")
        };
        assert_eq!(
            target.entry_ids,
            vec![prepared.entries[second_index].entry_id]
        );
        assert_eq!(std::fs::read(&first).unwrap(), b"first");
        assert_eq!(std::fs::read(&second).unwrap(), b"second");

        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .installed_items_generation = None;
        assert!(matches!(
            app.collection_root_delete_resolution(Some(first_index), false),
            CollectionRootDeleteResolution::Unavailable(_)
        ));
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .installed_items_generation = Some(app.items_generation);
        let owner = app
            .collection_grid_physical_load_owner(folder_index, &folder)
            .expect("folder owner");
        assert!(app.commit_collection_grid_physical_load(&owner, &folder));
        assert!(matches!(
            app.collection_root_delete_resolution(Some(folder_index), false),
            CollectionRootDeleteResolution::NotCollectionRoot
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn review_a_collection_reorder_retires_pending_search_and_reapplies_submission() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("a.png");
        let second = temp.path().join("b.png");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(
            &client,
            &[
                (first.clone(), CollectionResolvedKind::Image),
                (second, CollectionResolvedKind::Image),
            ],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let previous = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .cloned()
            .unwrap();
        let submitted = Arc::new(super::super::LocalSearchSubmission {
            query: "a.png".into(),
            target: crate::fts_index::SearchTarget::Only(vec![
                crate::fts_index::SourceKind::Filename,
            ]),
            or_mode: false,
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        app.search_query = "unsubmitted draft".into();
        let request = Arc::new(super::super::LocalSearchRequest {
            cursor_policy: crate::app::LocalSearchCursorPolicy::Reset,
            submitted,
            list_identity: app.local_search_list_identity(),
        });
        app.search_pending = Some(super::super::SearchPending {
            request: request.clone(),
            cancel: cancel.clone(),
            progress: Arc::new(super::super::SearchProgressShared::new(2)),
            rx,
        });
        let mut reordered = (*previous).clone();
        let mut entries = previous.entries.to_vec();
        entries.reverse();
        reordered.entries = Arc::from(entries.into_boxed_slice());
        reordered.collection_revision += 1;
        app.apply_collection_grid_prepared(Arc::new(reordered), Some(previous));
        assert!(
            cancel.load(Ordering::Relaxed),
            "old request must be retired"
        );
        let obsolete = super::super::LocalSearchCompletion {
            request,
            result: super::super::SearchThreadResult::Done {
                matches: [0].into_iter().collect(),
                xmp_additions: Default::default(),
            },
        };
        assert!(
            tx.send(obsolete).is_err(),
            "old receiver must be gone before result delivery"
        );
        assert_eq!(app.search_query, "unsubmitted draft");
        assert_eq!(app.submitted_local_search().unwrap().query, "a.png");
        let ctx = egui::Context::default();
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while app.search_pending.is_some() && Instant::now() < deadline {
            app.poll_search(&ctx);
            std::thread::yield_now();
        }
        let expected = app
            .items
            .iter()
            .position(|item| matches!(item, GridItem::Image(path) if path == &first))
            .unwrap();
        assert_eq!(
            app.search_filter
                .as_ref()
                .map(|filter| filter.matches.clone()),
            Some([expected].into_iter().collect())
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn navigation_materialization_preserves_and_remaps_local_search_filter() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("a.png");
        let second = temp.path().join("b.png");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(
            &client,
            &[
                (first, CollectionResolvedKind::Image),
                (second, CollectionResolvedKind::Image),
            ],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let previous = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .cloned()
            .unwrap();
        let filtered_identity = previous.entries[0].entry_id;
        app.search_query = "a".into();
        app.search_filter_origin_folder = Some(temp.path().to_path_buf());
        app.search_filter = Some([0].into_iter().collect());
        app.rebuild_visible_indices();

        let mut entries = previous.entries.to_vec();
        entries.reverse();
        let reordered = Arc::new(CollectionPreparedSnapshot {
            removable_missing: Arc::from([]),
            collection_id: previous.collection_id,
            collection_revision: previous.collection_revision + 1,
            collection_name: previous.collection_name.clone(),
            order_mode: previous.order_mode,
            standard_sort: previous.standard_sort,
            auto_aspect_eligible_total: previous.auto_aspect_eligible_total,
            registered_total: previous.registered_total,
            entries: Arc::from(entries.into_boxed_slice()),
        });
        app.apply_collection_grid_prepared(Arc::clone(&reordered), Some(previous));

        assert_eq!(app.search_query, "a");
        assert_eq!(
            app.search_filter_origin_folder.as_deref(),
            Some(temp.path())
        );
        assert_eq!(
            app.search_filter
                .as_ref()
                .map(|filter| filter.matches.clone()),
            Some(
                [reordered
                    .entries
                    .iter()
                    .position(|entry| entry.entry_id == filtered_identity)
                    .unwrap()]
                .into_iter()
                .collect()
            )
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn prepared_grid_keeps_missing_and_restores_entry_by_source_when_entry_id_is_recreated() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("visible.png");
        let folder = temp.path().join("book");
        let missing = temp.path().join("missing.png");
        std::fs::write(&image, b"not decoded by collection preparation").unwrap();
        std::fs::create_dir(&folder).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(
            &client,
            &[
                (image.clone(), CollectionResolvedKind::Image),
                (folder.clone(), CollectionResolvedKind::Folder),
                (missing.clone(), CollectionResolvedKind::Image),
            ],
        );

        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let missing_index = app
            .items
            .iter()
            .position(|item| matches!(item, GridItem::CollectionPlaceholder { path, .. } if path == &missing))
            .expect("missing reference remains visible");
        let folder_index = app
            .items
            .iter()
            .position(|item| matches!(item, GridItem::Folder(path) if path == &folder))
            .expect("physical folder remains openable");
        assert_ne!(missing_index, folder_index);

        let anchor = app
            .collection_grid_source_anchor(folder_index, &folder)
            .expect("stable physical-source anchor");
        app.commit_collection_grid_source_open(anchor.clone(), folder.clone());
        let mut restore = match app.collection_grid_parent_nav().expect("collection parent") {
            crate::ui_main::AddressBarNav::Collection(restore) => restore,
            _ => panic!("physical source must return to its collection"),
        };
        restore
            .viewport_anchor
            .as_mut()
            .expect("source anchor")
            .entry_id = CollectionEntryId::new();
        app.open_collection_grid(snapshot.collection_id(), Some(restore));
        wait_for_grid(&mut app, snapshot.collection_id());

        let selected = app.selected.expect("opened entry selection restored");
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .expect("prepared collection");
        assert_eq!(prepared.entries[selected].source_key, anchor.source_key);
        assert!(
            app.grid_scroll.reveal_requested(),
            "restored entry must be scrolled into view"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_grid_loading_empty_failure_and_deleted_are_terminal_presentations() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let empty = recv(
            client
                .create_collection("Empty".into())
                .expect("create request"),
        );
        app.open_collection_grid(empty.collection_id(), None);
        assert_eq!(
            app.collection_grid_empty_message().as_deref(),
            Some("コレクションを読み込み中…")
        );
        wait_for_grid(&mut app, empty.collection_id());
        assert_eq!(
            app.collection_grid_empty_message().as_deref(),
            Some("コレクションに項目はありません")
        );

        app.shutdown_collection_runtime_for_exit();
        app.open_collection_grid(empty.collection_id(), None);
        let failure = app
            .collection_grid_empty_message()
            .expect("terminal unavailable message");
        assert_eq!(failure, "コレクションを利用できません");
        let generation = app.top_level_grid_view.generation();
        for _ in 0..4 {
            app.poll_collection_grid(&egui::Context::default());
            assert_eq!(app.top_level_grid_view.generation(), generation);
            assert!(matches!(
                app.top_level_grid_view.collection_session().unwrap().load,
                CollectionGridLoadState::Failed {
                    installed: None,
                    ..
                }
            ));
        }
    }

    #[test]
    fn revision_refresh_remaps_selected_and_checked_entry_identity() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.png");
        let second = temp.path().join("second.png");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(
            &client,
            &[
                (first.clone(), CollectionResolvedKind::Image),
                (second, CollectionResolvedKind::Image),
            ],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let selected_id = snapshot.entries[0].id;
        let selected_index = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .unwrap()
            .entries
            .iter()
            .position(|entry| entry.entry_id == selected_id)
            .unwrap();
        app.selected = Some(selected_index);
        app.checked.insert(selected_index);

        let reordered = recv(
            client
                .reorder_manual(
                    snapshot.collection_id(),
                    snapshot.revision(),
                    snapshot
                        .entries
                        .iter()
                        .rev()
                        .map(|entry| entry.id)
                        .collect(),
                )
                .expect("reorder request"),
        );
        poll_until(&mut app, "collection reorder did not refresh", |app| {
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| session.accepted_revision == reordered.revision())
        });
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .unwrap();
        let remapped = prepared
            .entries
            .iter()
            .position(|entry| entry.entry_id == selected_id)
            .unwrap();
        assert_eq!(app.selected, Some(remapped));
        assert_eq!(app.checked, std::collections::HashSet::from([remapped]));
        assert!(app.grid_scroll.reveal_requested());

        let removed = recv(
            client
                .remove_entries(
                    snapshot.collection_id(),
                    reordered.revision(),
                    vec![selected_id],
                )
                .expect("remove request"),
        );
        let readded = recv(
            client
                .add_batch(
                    snapshot.collection_id(),
                    removed.revision(),
                    vec![
                        CollectionRegistration::from_trusted_path(
                            &first,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                    ],
                )
                .expect("re-add request"),
        )
        .snapshot;
        poll_until(&mut app, "re-added source did not refresh", |app| {
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| session.accepted_revision == readded.revision())
        });
        let new_entry = readded
            .entries
            .iter()
            .find(|entry| entry.source_path == first)
            .unwrap();
        assert_ne!(new_entry.id, selected_id);
        assert!(
            app.checked.is_empty(),
            "checks never transfer to a new entry ID"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn physical_child_defers_revision_install_until_typed_collection_return() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("book");
        let child = folder.join("child.png");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&child, b"child").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(folder.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let anchor = app
            .collection_grid_source_anchor(0, &folder)
            .expect("collection source anchor");
        app.commit_collection_grid_source_open(anchor.clone(), folder.clone());
        app.items = vec![GridItem::Image(child.clone())];
        app.image_metas = vec![Some((0, 5))];
        app.items_generation = app.items_generation.wrapping_add(1);
        let child_generation = app.items_generation;

        let renamed = recv(
            client
                .rename_collection(
                    snapshot.collection_id(),
                    snapshot.revision(),
                    "Renamed while in child".into(),
                )
                .expect("rename request"),
        );
        poll_until(&mut app, "child did not observe latest revision", |app| {
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| session.wanted_revision >= renamed.revision())
        });
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::PhysicalSource { .. }
        ));
        assert!(matches!(
            app.items.as_slice(),
            [GridItem::Image(path)] if path == &child
        ));
        assert_eq!(app.items_generation, child_generation);

        let restore = match app.collection_grid_parent_nav().expect("collection return") {
            crate::ui_main::AddressBarNav::Collection(restore) => restore,
            _ => panic!("physical source must return to collection"),
        };
        app.open_collection_grid(snapshot.collection_id(), Some(restore));
        poll_until(
            &mut app,
            "returned root did not reach latest revision",
            |app| {
                app.top_level_grid_view
                    .collection_session()
                    .is_some_and(|session| session.accepted_revision == renamed.revision())
            },
        );
        let selected = app.selected.expect("opened source restored");
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .unwrap();
        assert_eq!(prepared.entries[selected].entry_id, anchor.entry_id);
        assert_eq!(app.address, "コレクション: Renamed while in child");
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn direct_page_close_from_collection_pdf_and_zip_restores_root_anchor() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let pdf = temp.path().join("book.pdf");
        let zip = temp.path().join("book.zip");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        std::fs::write(&zip, b"collection return fixture").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(
            &client,
            &[
                (pdf.clone(), CollectionResolvedKind::Pdf),
                (zip.clone(), CollectionResolvedKind::Zip),
            ],
        );
        app.settings.auto_fullscreen_zip_pdf = true;
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let expected_order: Vec<_> = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .unwrap()
            .entries
            .iter()
            .map(|entry| entry.entry_id)
            .collect();

        for source in [&pdf, &zip] {
            let source_index = app
                .items
                .iter()
                .position(|item| item.drag_source_path() == Some(source.as_path()))
                .expect("collection container row");
            app.selected = Some(source_index);
            app.grid_scroll.set_position(360.0);
            app.grid_scroll.set_reveal_requested(false);
            let anchor = app
                .collection_grid_source_anchor(source_index, source)
                .expect("stable collection source anchor");
            app.commit_collection_grid_source_open(anchor.clone(), source.clone());
            app.current_folder = Some(source.clone());
            app.items = if source == &pdf {
                vec![GridItem::PdfPage {
                    pdf_path: source.clone(),
                    page_num: 0,
                    content_type: None,
                }]
            } else {
                vec![GridItem::ZipImage {
                    zip_path: source.clone(),
                    entry_name: "page.jpg".into(),
                }]
            };
            app.thumbnails = vec![ThumbnailState::Pending];
            app.image_metas = vec![None];
            app.visible_indices = vec![0];
            app.items_generation = app.items_generation.wrapping_add(1);
            app.fullscreen_idx = Some(0);
            app.pending_return_to_parent.clear();

            app.handle_fullscreen_close_request();
            assert!(app.pending_return_to_parent.is_pending());
            assert_eq!(app.fullscreen_idx, Some(0));
            let close_consumed_before_render = source == &pdf;
            let nav = if close_consumed_before_render {
                let ctx = egui::Context::default();
                ctx.begin_pass(egui::RawInput::default());
                let nav = app.handle_keyboard(&ctx);
                ctx.end_pass().drop_without_applying_deltas();
                nav.expect("frame-start keyboard handling must consume the close request")
            } else {
                app.take_pending_return_to_parent_nav()
                    .expect("post-render close handling must consume the close request")
            };
            let crate::ui_main::AddressBarNav::Collection(restore) = &nav else {
                panic!("collection-owned book must not fall through to its physical parent")
            };
            assert_eq!(restore.identity.collection_id, snapshot.collection_id());
            assert_eq!(restore.revision_at_open, snapshot.revision());
            assert_eq!(restore.viewport_anchor.as_ref(), Some(&anchor));
            assert!(app.select_after_load.is_none());

            if close_consumed_before_render {
                let crate::ui_main::AddressBarNav::Collection(restore) = nav else {
                    unreachable!("the collection route was checked above")
                };
                app.apply_collection_input_nav(restore, true);
            } else {
                assert!(app.apply_fullscreen_close_nav_immediate(nav));
            }
            wait_for_grid(&mut app, snapshot.collection_id());
            assert_eq!(app.fullscreen_idx, None);
            assert!(matches!(
                app.top_level_grid_view
                    .collection_session()
                    .unwrap()
                    .position,
                CollectionGridPosition::Root
            ));
            let prepared = app
                .top_level_grid_view
                .collection_session()
                .and_then(CollectionGridSession::prepared)
                .unwrap();
            assert_eq!(
                prepared
                    .entries
                    .iter()
                    .map(|entry| entry.entry_id)
                    .collect::<Vec<_>>(),
                expected_order,
                "return must preserve collection order"
            );
            assert_eq!(
                prepared.entries[app.selected.expect("restored selection")].entry_id,
                anchor.entry_id
            );
            assert!(app.grid_scroll.reveal_requested());
        }
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn ordinary_collection_navigation_does_not_close_fullscreen() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("page.png");
        std::fs::write(&source, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(source, CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let TopLevelGridRestore::Collection(restore) = app
            .collection_grid_restore_snapshot()
            .expect("mounted collection restore")
        else {
            panic!("mounted collection must expose its typed restore")
        };

        app.fullscreen_idx = Some(0);
        app.apply_collection_input_nav(restore, false);

        assert_eq!(
            app.fullscreen_idx,
            Some(0),
            "ordinary collection navigation must not inherit direct-page close semantics"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    fn mount_detached_collection_media(
        app: &mut App,
        source: PathBuf,
        window_id: u64,
        audio: bool,
    ) -> u64 {
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = super::super::ViewerPresentation::DetachedWindow;
        app.set_detached_window_binding_for_test(Some(window_id));
        app.begin_mounted_detached_session_for_test(
            window_id,
            if audio {
                super::super::DetachedSource::Audio
            } else {
                super::super::DetachedSource::Video
            },
        );
        app.fs_cache.insert(
            0,
            super::super::FsCacheEntry::Video {
                player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                    source, 12.0,
                )),
                load_seq: 0,
            },
        );
        app.items_generation
    }

    #[cfg(windows)]
    fn assert_detached_collection_media_binding(
        app: &mut App,
        window_id: u64,
        collection_id: CollectionId,
        items_generation: u64,
    ) {
        app.with_window_viewer_context(window_id, |window| {
            assert_eq!(window.fullscreen_idx, Some(0));
            assert_eq!(window.items_generation, items_generation);
            assert_eq!(window.items.len(), 1);
            assert!(matches!(
                window.top_level_grid_view.surface(),
                TopLevelGridSurface::Collection(identity) if identity.collection_id == collection_id
            ));
            assert_eq!(
                window
                    .top_level_grid_view
                    .collection_session()
                    .unwrap()
                    .installed_items_generation,
                Some(items_generation)
            );
            assert!(matches!(
                window.fs_cache.get(&0),
                Some(super::super::FsCacheEntry::Video { .. })
            ));
        })
        .expect("detached media window must retain its old viewer context");
    }

    #[test]
    #[cfg(windows)]
    fn collection_open_transfers_video_and_audio_with_their_old_binding() {
        for audio in [false, true] {
            let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let source = temp
                .path()
                .join(if audio { "song.flac" } else { "movie.mp4" });
            std::fs::write(&source, b"media").unwrap();
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            app.active_quick_folder_slot = None;
            let old = collection_with_sources(
                &client,
                &[(
                    source.clone(),
                    if audio {
                        CollectionResolvedKind::Audio
                    } else {
                        CollectionResolvedKind::Video
                    },
                )],
            );
            let next = recv(client.create_collection("Next".into()).unwrap());
            app.open_collection_grid(old.collection_id(), None);
            wait_for_grid(&mut app, old.collection_id());
            let generation = mount_detached_collection_media(&mut app, source, 1_304, audio);
            let sibling_path = temp.path().join("sibling.mp4");
            let sibling = app.build_window_context_for_test(1_310, move |window| {
                window.items.push(GridItem::Video(sibling_path.clone()));
                window.fullscreen_idx = Some(0);
                window.fs_cache.insert(
                    0,
                    super::super::FsCacheEntry::Video {
                        player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                            sibling_path,
                            7.0,
                        )),
                        load_seq: 0,
                    },
                );
            });
            let sibling_generation = app
                .with_viewer_context(sibling, |window| window.items_generation)
                .unwrap();

            app.open_collection_grid_from_navigation(next.collection_id());
            assert!(app.fullscreen_idx.is_none());
            assert_eq!(app.address, "コレクションを読み込み中…");
            assert!(
                matches!(app.folder_history_back_target(), Some(super::super::FolderNavHistoryTarget::Collection(restore)) if restore.identity.collection_id == old.collection_id())
            );
            assert_detached_collection_media_binding(
                &mut app,
                1_304,
                old.collection_id(),
                generation,
            );
            wait_for_grid(&mut app, next.collection_id());
            assert_detached_collection_media_binding(
                &mut app,
                1_304,
                old.collection_id(),
                generation,
            );
            app.with_viewer_context(sibling, |window| {
                assert_eq!(window.items_generation, sibling_generation);
                assert_eq!(window.fullscreen_idx, Some(0));
                assert!(matches!(
                    window.fs_cache.get(&0),
                    Some(super::super::FsCacheEntry::Video { .. })
                ));
            })
            .unwrap();
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    #[cfg(windows)]
    fn collection_parent_return_transfers_detached_video_before_loading_root() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("movie.mp4");
        std::fs::write(&source, b"media").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let root =
            collection_with_sources(&client, &[(source.clone(), CollectionResolvedKind::Video)]);
        app.open_collection_grid(root.collection_id(), None);
        wait_for_grid(&mut app, root.collection_id());
        let TopLevelGridRestore::Collection(restore) =
            app.collection_grid_restore_snapshot().unwrap()
        else {
            panic!("root restore")
        };
        let anchor = restore.viewport_anchor.clone().unwrap_or_else(|| {
            let entry = &app
                .top_level_grid_view
                .collection_session()
                .unwrap()
                .prepared()
                .unwrap()
                .entries[0];
            CollectionGridViewportAnchor {
                entry_id: entry.entry_id,
                source_key: entry.source_key.clone(),
            }
        });
        app.commit_collection_grid_source_open(anchor, temp.path().to_path_buf());
        app.current_folder = Some(temp.path().to_path_buf());
        let generation = mount_detached_collection_media(&mut app, source, 1_307, false);

        app.apply_collection_input_nav(restore, false);
        assert!(app.fullscreen_idx.is_none());
        assert!(matches!(
            app.folder_history_back_target(),
            Some(super::super::FolderNavHistoryTarget::CollectionPhysical(_))
        ));
        assert_detached_collection_media_binding(&mut app, 1_307, root.collection_id(), generation);
        wait_for_grid(&mut app, root.collection_id());
        assert_detached_collection_media_binding(&mut app, 1_307, root.collection_id(), generation);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    #[cfg(windows)]
    fn collection_history_root_adoption_transfers_detached_video_only_after_prepare() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("movie.mp4");
        std::fs::write(&source, b"media").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let old =
            collection_with_sources(&client, &[(source.clone(), CollectionResolvedKind::Video)]);
        let next = recv(client.create_collection("History target".into()).unwrap());
        app.open_collection_grid(old.collection_id(), None);
        wait_for_grid(&mut app, old.collection_id());
        let generation = mount_detached_collection_media(&mut app, source, 1_308, false);
        let restore = CollectionGridRestore {
            identity: CollectionGridIdentity {
                collection_id: next.collection_id(),
            },
            revision_at_open: next.revision(),
            viewport_anchor: None,
            return_to: None,
        };
        let mut pending = app
            .start_collection_history_prepare(restore.clone())
            .unwrap();
        let prepared = loop {
            match app.poll_collection_history_prepare(&mut pending) {
                CollectionHistoryPreparePoll::Pending => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                CollectionHistoryPreparePoll::Ready(prepared) => break prepared,
                CollectionHistoryPreparePoll::Failed(error) => panic!("{error}"),
            }
        };
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(matches!(
            app.fs_cache.get(&0),
            Some(super::super::FsCacheEntry::Video { .. })
        ));
        let navigation = app.capture_main_list_navigation(
            super::super::MainHistoryOperation::Restore { route: None },
            super::super::MainListSourceProof::Row,
        );
        assert!(app.adopt_collection_history_root(restore, prepared, None, navigation));
        assert!(app.fullscreen_idx.is_none());
        assert_detached_collection_media_binding(&mut app, 1_308, old.collection_id(), generation);
        assert!(
            matches!(app.top_level_grid_view.surface(), TopLevelGridSurface::Collection(identity) if identity.collection_id == next.collection_id())
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    #[cfg(windows)]
    fn failed_or_cancelled_history_prepare_does_not_transfer_detached_media() {
        for fail in [false, true] {
            let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("movie.mp4");
            std::fs::write(&source, b"media").unwrap();
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            app.active_quick_folder_slot = None;
            let old = collection_with_sources(
                &client,
                &[(source.clone(), CollectionResolvedKind::Video)],
            );
            let target = recv(client.create_collection("History target".into()).unwrap());
            poll_until(&mut app, "target was not cataloged", |app| {
                app.collection_catalog_contains(target.collection_id())
            });
            app.open_collection_grid(old.collection_id(), None);
            wait_for_grid(&mut app, old.collection_id());
            let generation = mount_detached_collection_media(&mut app, source, 1_311, false);
            let restore = CollectionGridRestore {
                identity: CollectionGridIdentity {
                    collection_id: target.collection_id(),
                },
                revision_at_open: target.revision(),
                viewport_anchor: None,
                return_to: None,
            };
            let history_target = super::super::FolderNavHistoryTarget::Collection(restore);
            app.folder_nav_back_stack
                .push(history_target.clone().into());
            let history = app.folder_nav_history_snapshot();
            let surface_generation = app.top_level_grid_view.generation();
            assert!(app.start_collection_history_transition(
                history_target.clone(),
                super::super::CollectionHistoryIntent::Replay {
                    direction: super::super::FolderHistoryDirection::Back,
                    target: history_target,
                },
                None,
            ));
            if fail {
                let mut transition = app
                    .top_level_grid_view
                    .take_history_navigation_transition()
                    .unwrap();
                let super::super::HistoryNavigationTransition::Collection(request) =
                    &mut transition
                else {
                    panic!("collection request")
                };
                let super::super::CollectionHistoryPhase::Preparing(prepare) = &mut request.phase
                else {
                    panic!("prepare phase")
                };
                prepare.phase = CollectionHistoryPreparePhase::Finished;
                app.top_level_grid_view
                    .set_history_navigation_transition(Some(transition));
                app.poll_collection_history_transition(&egui::Context::default());
            } else {
                app.replace_history_navigation_transition(None);
            }
            assert_eq!(app.top_level_grid_view.generation(), surface_generation);
            assert_eq!(app.items_generation, generation);
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(matches!(
                app.fs_cache.get(&0),
                Some(super::super::FsCacheEntry::Video { .. })
            ));
            assert_eq!(
                app.folder_nav_history_snapshot().back_stack,
                history.back_stack
            );
            assert_eq!(
                app.folder_nav_history_snapshot().forward_stack,
                history.forward_stack
            );
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    #[cfg(windows)]
    fn collection_open_from_global_search_does_not_record_back_after_media_transfer() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("movie.mp4");
        std::fs::write(&source, b"media").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let old =
            collection_with_sources(&client, &[(source.clone(), CollectionResolvedKind::Video)]);
        let next = recv(client.create_collection("Next".into()).unwrap());
        app.open_collection_grid(old.collection_id(), None);
        wait_for_grid(&mut app, old.collection_id());
        let generation = mount_detached_collection_media(&mut app, source, 1_309, false);
        app.global_search.active = true;
        let history = app.folder_nav_history_snapshot();

        app.open_collection_grid_from_navigation(next.collection_id());
        assert_eq!(
            app.folder_nav_history_snapshot().back_stack,
            history.back_stack
        );
        assert_eq!(
            app.folder_nav_history_snapshot().forward_stack,
            history.forward_stack
        );
        assert_detached_collection_media_binding(&mut app, 1_309, old.collection_id(), generation);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    #[cfg(windows)]
    fn collection_open_uses_existing_still_pdf_park_and_linked_close_policy() {
        for (pdf, independent) in [(false, true), (true, true), (false, false)] {
            let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join(if pdf { "book.pdf" } else { "page.png" });
            std::fs::write(&source, b"source").unwrap();
            std::fs::write(temp.path().join("page.png"), b"image").unwrap();
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            let old = collection_with_sources(
                &client,
                &[(temp.path().join("page.png"), CollectionResolvedKind::Image)],
            );
            let next = recv(client.create_collection("Next".into()).unwrap());
            app.open_collection_grid(old.collection_id(), None);
            wait_for_grid(&mut app, old.collection_id());
            if pdf {
                app.items[0] = GridItem::PdfPage {
                    pdf_path: source.clone(),
                    page_num: 0,
                    content_type: None,
                };
            }
            let ctx = egui::Context::default();
            let pixels = egui::ColorImage::new([2, 1], vec![egui::Color32::WHITE; 2]);
            let tex = ctx.load_texture(
                "collection_still_park",
                pixels.clone(),
                egui::TextureOptions::LINEAR,
            );
            app.fs_cache.insert(
                0,
                super::super::FsCacheEntry::Static {
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    pdf_metadata: None,
                    tex,
                    pixels: Arc::new(pixels),
                    source_dims: Some([2, 1]),
                    load_seq: 0,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
            app.settings.detached_viewer_open_images_in_window = independent;
            app.fullscreen_idx = Some(0);
            app.viewer_presentation = super::super::ViewerPresentation::DetachedWindow;
            app.set_detached_window_binding_for_test(Some(1_312));
            app.begin_mounted_detached_session_for_test(
                1_312,
                if pdf {
                    super::super::DetachedSource::Book
                } else {
                    super::super::DetachedSource::Image
                },
            );

            app.open_collection_grid_from_navigation(next.collection_id());
            assert!(app.fullscreen_idx.is_none());
            assert_eq!(app.detached_image_windows.len(), usize::from(independent));
            if independent {
                assert_eq!(app.detached_image_windows[0].id, 1_312);
                assert_eq!(
                    app.detached_window_state(1_312),
                    Some(super::super::DetachedWindowState::Parked)
                );
            }
            wait_for_grid(&mut app, next.collection_id());
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    #[cfg(windows)]
    fn failed_explicit_collection_open_keeps_detached_media_and_committed_history() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("movie.mp4");
        std::fs::write(&source, b"media").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let old =
            collection_with_sources(&client, &[(source.clone(), CollectionResolvedKind::Video)]);
        app.open_collection_grid(old.collection_id(), None);
        wait_for_grid(&mut app, old.collection_id());
        let generation = mount_detached_collection_media(&mut app, source, 1_305, false);

        // An unavailable actor is a terminal Failed presentation; an unknown UUID is Deleted.
        app.shutdown_collection_runtime_for_exit();
        app.open_collection_grid_from_navigation(CollectionId::new());
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Failed {
                installed: None,
                ..
            }
        ));
        assert!(app.collection_grid_empty_message().is_some());
        assert!(
            matches!(app.folder_history_back_target(), Some(super::super::FolderNavHistoryTarget::Collection(restore)) if restore.identity.collection_id == old.collection_id())
        );
        assert_detached_collection_media_binding(&mut app, 1_305, old.collection_id(), generation);
    }

    #[test]
    #[cfg(windows)]
    fn blocked_collection_open_leaves_history_and_old_context_unchanged() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("movie.mp4");
        std::fs::write(&source, b"media").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let old =
            collection_with_sources(&client, &[(source.clone(), CollectionResolvedKind::Video)]);
        let next = recv(client.create_collection("Next".into()).unwrap());
        app.open_collection_grid(old.collection_id(), None);
        wait_for_grid(&mut app, old.collection_id());
        let generation = mount_detached_collection_media(&mut app, source, 1_306, false);
        app.fs_nav_locked_gen = Some(generation);
        let history = app.folder_nav_history_snapshot();
        let surface_generation = app.top_level_grid_view.generation();
        let old_items = app.items.clone();

        app.open_collection_grid_from_navigation(next.collection_id());
        assert_eq!(app.top_level_grid_view.generation(), surface_generation);
        assert_eq!(app.items, old_items);
        assert_eq!(
            app.folder_nav_history_snapshot().back_stack,
            history.back_stack
        );
        assert_eq!(
            app.folder_nav_history_snapshot().forward_stack,
            history.forward_stack
        );
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(matches!(
            app.fs_cache.get(&0),
            Some(super::super::FsCacheEntry::Video { .. })
        ));
        app.fs_nav_locked_gen = None;
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn same_root_open_retains_installed_items_while_fullscreen_owns_their_indices() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("page.png");
        std::fs::write(&source, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(source, CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let generation = app.items_generation;
        let surface_generation = app.top_level_grid_view.generation();
        let rows = app.items.clone();
        app.fullscreen_idx = Some(0);

        app.open_collection_grid(snapshot.collection_id(), None);
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.top_level_grid_view.generation(), surface_generation);
        assert_eq!(app.items, rows);
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::RequestNeeded {
                installed: Some(_),
                ..
            }
        ));
        assert!(app.collection_grid_refresh_waits_for_viewer());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn history_prepare_keeps_old_grid_until_root_adoption() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("page.png");
        std::fs::write(&source, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(source, CollectionResolvedKind::Image)]);
        poll_until(&mut app, "new Collection was not cataloged", |app| {
            app.collection_catalog_revision(snapshot.collection_id()) == Some(snapshot.revision())
        });
        let restore = CollectionGridRestore {
            identity: CollectionGridIdentity {
                collection_id: snapshot.collection_id(),
            },
            revision_at_open: snapshot.revision(),
            viewport_anchor: None,
            return_to: None,
        };
        let old_surface = app.top_level_grid_view.surface().clone();
        let old_items = app.items.clone();
        let mut pending = app
            .start_collection_history_prepare(restore.clone())
            .expect("offscreen collection read");
        let install = loop {
            match app.poll_collection_history_prepare(&mut pending) {
                CollectionHistoryPreparePoll::Pending => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                CollectionHistoryPreparePoll::Ready(install) => break install,
                CollectionHistoryPreparePoll::Failed(message) => panic!("{message}"),
            }
        };
        assert_eq!(app.top_level_grid_view.surface(), &old_surface);
        assert_eq!(app.items, old_items);
        let navigation = app.capture_main_list_navigation(
            super::super::MainHistoryOperation::Restore { route: None },
            super::super::MainListSourceProof::Row,
        );
        app.adopt_collection_history_root(restore, install, None, navigation);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));
        assert_eq!(app.items.len(), 1);
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn section1328_followup4_rating_history_collection_adoption_saves_latest_position() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("page.png");
        std::fs::write(&source, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(source, CollectionResolvedKind::Image)]);
        poll_until(&mut app, "new Collection was not cataloged", |app| {
            app.collection_catalog_revision(snapshot.collection_id()) == Some(snapshot.revision())
        });
        app.items = (0..6)
            .map(|i| GridItem::Folder(temp.path().join(format!("rated-{i}"))))
            .collect();
        app.items_are_rating_view = true;
        app.top_level_grid_view
            .replace_surface(TopLevelGridSurface::Rating { stars: 3 });
        app.selected = Some(0);
        app.note_session_grid_positions();
        app.selected = Some(4);
        app.grid_scroll.set_position(700.0);
        let selected_key = app.rating_path_key(4).unwrap();
        let restore = CollectionGridRestore {
            identity: CollectionGridIdentity {
                collection_id: snapshot.collection_id(),
            },
            revision_at_open: snapshot.revision(),
            viewport_anchor: None,
            return_to: None,
        };
        let mut pending = app
            .start_collection_history_prepare(restore.clone())
            .unwrap();
        let install = loop {
            match app.poll_collection_history_prepare(&mut pending) {
                CollectionHistoryPreparePoll::Pending => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                CollectionHistoryPreparePoll::Ready(install) => break install,
                CollectionHistoryPreparePoll::Failed(message) => panic!("{message}"),
            }
        };
        let navigation = app.capture_main_list_navigation(
            super::super::MainHistoryOperation::Restore { route: None },
            super::super::MainListSourceProof::Row,
        );
        assert!(app.adopt_collection_history_root(restore, install, None, navigation));
        assert!(!app.items_are_rating_view);
        let saved = app.top_level_grid_view.rating_grid_position(3).unwrap();
        assert_eq!(saved.selected_key, Some(selected_key));
        assert_eq!(saved.scroll_offset_y, 700.0);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn explicit_collection_child_and_descendant_commit_distinct_history_locations() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("book");
        let descendant = root.join("chapter");
        std::fs::create_dir_all(&descendant).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        let snapshot =
            collection_with_sources(&client, &[(root.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());

        let owner = app
            .collection_grid_physical_load_owner(0, &root)
            .expect("root cell owner");
        let scan =
            super::super::folder_scan::scan_directory_with_settings(&root, &app.settings).unwrap();
        assert!(app.load_folder_with_scan_owned(
            root.clone(),
            Some(scan),
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        poll_until(
            &mut app,
            "collection root child hydration did not finish",
            |_| true,
        );
        assert!(matches!(
            app.folder_history_back_target(),
            Some(super::super::FolderNavHistoryTarget::Collection(restore))
                if restore.identity.collection_id == snapshot.collection_id()
        ));

        let index = app
            .items
            .iter()
            .position(|item| matches!(item, GridItem::Folder(path) if path == &descendant))
            .expect("child row");
        let owner = app
            .collection_grid_physical_load_owner(index, &descendant)
            .expect("descendant owner");
        let scan =
            super::super::folder_scan::scan_directory_with_settings(&descendant, &app.settings)
                .unwrap();
        assert!(app.load_folder_with_scan_owned(
            descendant.clone(),
            Some(scan),
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert!(matches!(
            app.folder_history_back_target(),
            Some(super::super::FolderNavHistoryTarget::CollectionPhysical(restore))
                if crate::folder_tree::path_eq(&restore.visible_path, &root)
                    && restore.root.identity.collection_id == snapshot.collection_id()
        ));
        assert!(matches!(
            app.collection_grid_current_restore_snapshot(),
            Some(TopLevelGridRestore::CollectionPhysical(restore))
                if crate::folder_tree::path_eq(&restore.visible_path, &descendant)
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn direct_collection_zip_waits_for_preflight_before_child_and_history_commit() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("book.zip");
        let cached = temp.path().join("book-cached.zip");
        write_single_page_zip(&zip_path);
        write_single_page_zip(&cached);
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let metadata = std::fs::metadata(&zip_path).unwrap();
        app.archive_cache_db
            .as_ref()
            .expect("archive cache DB")
            .record(
                &zip_path,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                crate::archive_converter::ArchiveFormat::Zip,
                &cached,
                std::fs::metadata(&cached).unwrap().len() as i64,
                1,
                false,
            )
            .unwrap();
        let logical_pin = crate::folder_thumb_pins::FolderPinSource::ZipEntry {
            zip_rel: String::new(),
            entry: "page.jpg".into(),
        };
        app.folder_thumb_pin_db
            .as_ref()
            .expect("folder thumbnail pin DB")
            .set(&zip_path, &logical_pin)
            .unwrap();
        let collection =
            collection_with_sources(&client, &[(zip_path.clone(), CollectionResolvedKind::Zip)]);
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());

        let before_items = app.items.clone();
        let before_history = app.folder_nav_history_snapshot();
        let owner = app
            .collection_grid_physical_load_owner(0, &zip_path)
            .expect("Collection ZIP owner");
        assert!(app.load_folder_with_scan_owned(
            zip_path.clone(),
            None,
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::Root
        ));
        assert_eq!(app.items, before_items);
        assert_eq!(app.folder_nav_back_stack, before_history.back_stack);
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_some()
        );

        poll_until(&mut app, "Collection ZIP did not adopt", |app| {
            app.archive_source_override
                .as_deref()
                .is_some_and(|path| crate::folder_tree::path_eq(path, &zip_path))
                && app
                    .top_level_grid_view
                    .collection_session()
                    .is_some_and(|session| {
                        matches!(
                            session.position,
                            CollectionGridPosition::PhysicalSource { .. }
                        )
                    })
        });
        assert_eq!(app.current_folder.as_deref(), Some(cached.as_path()));
        assert_eq!(app.address, zip_path.to_string_lossy());
        assert_eq!(app.pin_container_key().as_deref(), Some(zip_path.as_path()));
        assert_eq!(
            app.folder_thumb_pin_for(&zip_path).map(|pin| &pin.source),
            Some(&logical_pin)
        );
        assert_eq!(
            app.folder_thumb_pin_for(&zip_path).unwrap().cover_crop,
            None
        );
        assert!(matches!(
            app.folder_history_back_target(),
            Some(super::super::FolderNavHistoryTarget::Collection(restore))
                if restore.identity.collection_id == collection.collection_id()
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    fn assert_real_virtual_history(zip: bool, collection: bool, epub: bool) {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let saved = temp.path().join("before-book");
        std::fs::create_dir(&saved).unwrap();
        let source = temp.path().join(if zip {
            "book.zip"
        } else if epub {
            "book.epub"
        } else {
            "book.pdf"
        });
        let mut epub_pin = None;
        let mut epub_worker = None;
        let mut epub_stamp = None;
        let pdf_pages: Option<crate::pdf_loader::PdfEnumerateResult> = if zip {
            write_nested_history_zip(&source);
            None
        } else if epub {
            let (pin, worker, stamp) = real_cached_epub_history_fixture(&source, temp.path());
            epub_pin = Some(pin);
            epub_worker = Some(worker);
            epub_stamp = Some(stamp);
            None
        } else {
            write_two_page_history_pdf(&source);
            Some(read_real_pdf_pages_for_history(&source).into())
        };
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        app.settings.follow_document_reading_direction = epub;
        app.current_folder = Some(saved);

        let root = if collection {
            let snapshot = collection_with_sources(
                &client,
                &[(
                    source.clone(),
                    if zip {
                        CollectionResolvedKind::Zip
                    } else {
                        CollectionResolvedKind::Pdf
                    },
                )],
            );
            app.open_collection_grid_from_navigation(snapshot.collection_id());
            wait_for_grid(&mut app, snapshot.collection_id());
            poll_until(
                &mut app,
                "Collection root transition did not settle",
                |app| {
                    app.top_level_grid_view
                        .history_navigation_transition()
                        .is_none()
                },
            );
            app.current_folder.clone()
        } else {
            let key = crate::adjustment_db::normalize_path(&source);
            app.rating_db.as_ref().unwrap().set(&key, 1).unwrap();
            app.enter_rating_view_from_menu(1);
            let preparation_ctx = egui::Context::default();
            let deadline = Instant::now() + Duration::from_secs(15);
            while app.rating_view_pending.is_some() || app.sidecar_restore_active() {
                assert!(Instant::now() < deadline, "Rating root did not settle");
                app.poll_rating_view();
                app.poll_sidecar_restore(&preparation_ctx);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(app.items_are_rating_view);
            assert!(
                app.items.iter().any(|item| item
                    .drag_source_path()
                    .is_some_and(|path| crate::adjustment_db::normalize_path(path)
                        == crate::adjustment_db::normalize_path(&source))),
                "Rating source row missing: {:?}",
                app.items
            );
            app.current_folder.clone()
        };
        let root_target = app.folder_nav_current_target().expect("root location");

        if collection {
            let index = app
                .items
                .iter()
                .position(|item| {
                    item.drag_source_path()
                        .is_some_and(|path| crate::folder_tree::path_eq(path, &source))
                })
                .unwrap();
            let owner = app
                .collection_grid_physical_load_owner(index, &source)
                .unwrap();
            assert!(
                app.main_folder_history_available(),
                "Collection root must own main history"
            );
            assert!(app.load_folder_with_scan_owned(
                source.clone(),
                None,
                super::super::OpenRequestOwner::CollectionGridPhysical(owner),
                crate::app::StartupListIntent::ExplicitList,
            ));
            app.settle_open_path_classification_for_test();
            assert!(
                matches!(
                    app.top_level_grid_view.history_navigation_transition(),
                    Some(super::super::HistoryNavigationTransition::Physical(_))
                ) || app.pdf_enumerate_pending.as_deref().is_some_and(|pending| {
                    matches!(
                        pending.3.as_ref(),
                        super::super::OpenRequestOwner::CollectionGridPhysical(_)
                    ) && pending
                        .4
                        .as_ref()
                        .is_some_and(|restore| restore.adoption.is_some())
                }),
                "Collection open must retain its original typed native PDF or physical request: source={source:?} items={:?} surface={:?}",
                app.items,
                app.top_level_grid_view.surface()
            );
        } else {
            let owner = app.rating_view_physical_load_owner(&source).unwrap();
            assert!(
                app.start_rating_physical_open(owner, crate::app::StartupListIntent::ExplicitList)
            );
        }
        poll_real_history_load(&mut app, Some(&source), pdf_pages.as_ref());
        assert!(
            app.pdf_enumerate_pending.is_none(),
            "staged PDF/EPUB adoption has no second owner"
        );
        if epub {
            assert_cached_epub_worker_adoption(&mut app, &source, epub_stamp.as_ref().unwrap());
            assert_eq!(
                epub_worker.as_ref().unwrap().direction_requests(),
                vec![false]
            );
        }
        let source_target = app
            .folder_nav_current_target()
            .expect("adopted book location");
        assert_ne!(source_target, root_target);
        assert_eq!(app.folder_history_back_target(), Some(&root_target));
        let outer_back = app.folder_nav_back_stack.clone();
        let outer_forward = app.folder_nav_forward_stack.clone();

        if zip {
            assert!(app.items.iter().any(|item| matches!(item, GridItem::ZipDir { dir_prefix, .. } if dir_prefix == "chapter/")));
            app.zip_nav_enter("chapter/");
            let refresh_route = app.facet_navigation.route().clone();
            app.keymap = crate::keymap::Keymap::from_ini_str("[Grid]\nGridReload = F13\n");
            assert!(history_grid_key(&mut app, egui::Key::F13).is_none());
            poll_real_history_load(&mut app, Some(&source), None);
            assert_eq!(app.zip_nav.as_ref().unwrap().current().join("/"), "chapter");
            assert_eq!(app.facet_navigation.route(), &refresh_route);
            assert_eq!(app.folder_nav_back_stack, outer_back);
            assert_eq!(app.folder_nav_forward_stack, outer_forward);
            assert!(app.items.iter().any(|item| matches!(item, GridItem::ZipImage { entry_name, .. } if entry_name == "chapter/second.png")));
            assert_eq!(app.folder_nav_current_target(), Some(source_target.clone()));
            assert_eq!(app.folder_nav_back_stack, outer_back);
            assert_eq!(app.folder_nav_forward_stack, outer_forward);
            assert!(history_grid_key(&mut app, egui::Key::Backspace).is_none());
            assert!(app.zip_nav.as_ref().is_some_and(|nav| nav.at_root()));
            assert_eq!(app.folder_nav_current_target(), Some(source_target.clone()));
            app.zip_nav_enter("chapter/");
        } else {
            assert_eq!(
                app.items.len(),
                2,
                "PDFium must enumerate the real two-page file"
            );
            assert!(matches!(
                app.items[0],
                GridItem::PdfPage { page_num: 0, .. }
            ));
            assert!(matches!(
                app.items[1],
                GridItem::PdfPage { page_num: 1, .. }
            ));
            app.selected = Some(0);
            assert!(history_grid_key(&mut app, egui::Key::ArrowRight).is_none());
            assert_eq!(
                app.selected,
                Some(1),
                "page selection should move within the PDF"
            );
            assert_eq!(app.folder_nav_current_target(), Some(source_target.clone()));
            assert_eq!(app.folder_nav_back_stack, outer_back);
            assert_eq!(app.folder_nav_forward_stack, outer_forward);
        }

        replay_real_history(&mut app, true, root.as_deref(), None);
        assert_eq!(app.folder_history_forward_target(), Some(&source_target));
        replay_real_history(&mut app, false, Some(&source), pdf_pages.as_ref());
        if epub {
            assert_eq!(
                epub_worker.as_ref().unwrap().direction_requests(),
                vec![false, false],
                "both initial and replay opens must use the worker result"
            );
        }
        assert_eq!(app.folder_nav_current_target(), Some(source_target.clone()));
        assert_eq!(app.folder_history_back_target(), Some(&root_target));

        let parent_nav = history_grid_key(&mut app, egui::Key::Backspace);
        if collection {
            let Some(crate::ui_main::AddressBarNav::Collection(restore)) = parent_nav else {
                panic!("Collection BS must restore its root anchor: {parent_nav:?}");
            };
            app.apply_collection_input_nav(restore, false);
        } else {
            assert!(
                parent_nav.is_none(),
                "Rating BS is handled by its parent router"
            );
        }
        poll_real_history_load(&mut app, root.as_deref(), None);
        if collection {
            let super::super::FolderNavHistoryTarget::Collection(restore) = &root_target else {
                unreachable!();
            };
            wait_for_grid(&mut app, restore.identity.collection_id);
        }
        assert_eq!(app.folder_nav_current_target(), Some(root_target.clone()));
        assert_eq!(app.folder_history_back_target(), Some(&source_target));
        replay_real_history(&mut app, true, Some(&source), pdf_pages.as_ref());
        assert_eq!(app.folder_nav_current_target(), Some(source_target));
        assert_eq!(app.folder_history_forward_target(), Some(&root_target));
        replay_real_history(&mut app, false, root.as_deref(), None);
        assert_eq!(app.folder_nav_current_target(), Some(root_target));
        app.shutdown_collection_runtime_for_exit();
        drop(epub_pin);
    }

    #[test]
    fn real_zip_internal_and_outer_history_from_rating() {
        assert_real_virtual_history(true, false, false);
    }

    #[test]
    fn real_zip_internal_and_outer_history_from_collection() {
        assert_real_virtual_history(true, true, false);
    }

    #[test]
    #[cfg(windows)]
    fn real_pdf_pages_and_outer_history_from_rating() {
        assert_real_virtual_history(false, false, false);
    }

    #[test]
    #[cfg(windows)]
    fn real_pdf_pages_and_outer_history_from_collection() {
        assert_real_virtual_history(false, true, false);
    }

    #[test]
    #[cfg(windows)]
    fn real_epub_pages_and_outer_history_from_rating() {
        assert_real_virtual_history(false, false, true);
    }

    #[test]
    #[cfg(windows)]
    fn real_epub_pages_and_outer_history_from_collection() {
        assert_real_virtual_history(false, true, true);
    }

    #[test]
    #[cfg(windows)]
    fn real_cached_epub_direct_warm_placeholder_commits_before_worker_result() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let epub = temp.path().join("warm-book.epub");
        let (_pin, _backend, stamp) = real_cached_epub_history_fixture(&epub, temp.path());
        let target = crate::pdf_loader::pinned_epub_target(&epub).unwrap();
        let pages = read_real_pdf_pages_for_history(target.read_path.as_path());
        let (generation_id, generation_size) = stamp.generation_catalog_pair().unwrap();
        let mut app = crate::app::setup_app_for_test();
        app.get_or_open_catalog(temp.path())
            .unwrap()
            .set_pdf_meta("warm-book.epub", generation_id, generation_size, 2, false)
            .unwrap();
        app.load_folder_and_finish_for_test(temp.path().to_path_buf());
        poll_until(&mut app, "EPUB parent hydration did not finish", |_| true);
        let source = app.folder_nav_current_target();
        assert!(app.peek_pdf_meta_cache(&epub, false).is_some());
        assert_eq!(
            app.load_pdf_as_folder_with_prepared_pages(
                epub.clone(),
                None,
                super::super::OpenRequestOwner::Navigation,
                None,
                None,
                crate::app::StartupListIntent::ExplicitList,
                Some(super::super::OpenPathKind::File),
            ),
            super::super::FolderOpenOutcome::Loaded
        );
        assert!(matches!(
            app.pdf_enumerate_pending
                .as_deref()
                .map(|pending| &pending.5),
            Some(super::super::PdfOpenPhase::CommittedVerification {
                placeholder_count: 2
            })
        ));
        assert!(matches!(
            app.items.as_slice(),
            [GridItem::PdfPage { .. }, GridItem::PdfPage { .. }]
        ));
        assert_eq!(app.current_folder.as_deref(), Some(epub.as_path()));
        assert_eq!(app.folder_history_back_target(), source.as_ref());
        let placeholder_generation = app.items_generation;
        let placeholder_workers = Arc::clone(&app.cancel_token);
        assert!(!placeholder_workers.load(Ordering::Relaxed));
        app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
            crate::pdf_loader::completed_enumerate_result_handle(
                &epub,
                Ok(crate::pdf_loader::PdfEnumerateResult {
                    pages,
                    direction: Some(crate::pdf_loader::PdfReadingDirection::R2L),
                    stamp: Some(stamp),
                }),
            );
        poll_until(
            &mut app,
            "warm placeholder hydration did not finish",
            |_| true,
        );
        app.poll_pdf_enumerate();
        assert_eq!(app.items_generation, placeholder_generation);
        assert!(Arc::ptr_eq(&app.cancel_token, &placeholder_workers));
        assert!(!placeholder_workers.load(Ordering::Relaxed));
        assert_eq!(
            app.reading_direction,
            crate::settings::ReadingDirection::Ltr
        );
        assert_eq!(app.folder_history_back_target(), source.as_ref());
    }

    #[test]
    #[cfg(windows)]
    fn real_epub_ordinary_back_and_forward_replay_adopts_one_outer_point() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("ordinary-before-epub");
        std::fs::create_dir(&old).unwrap();
        let source = temp.path().join("ordinary.epub");
        let (_pin, worker, stamp) = real_cached_epub_history_fixture(&source, temp.path());
        assert!(stamp.generation_catalog_pair().is_some());
        let target = super::super::FolderNavHistoryTarget::Path(source.clone());
        for back in [true, false] {
            let (mut app, _) = start_ready_app(&temp.path().join(if back {
                "ordinary-back.db"
            } else {
                "ordinary-forward.db"
            }));
            app.active_quick_folder_slot = None;
            app.settings.follow_document_reading_direction = true;
            app.load_folder_and_finish_for_test(old.clone());
            poll_until(
                &mut app,
                "ordinary EPUB parent hydration did not finish",
                |_| true,
            );
            app.folder_nav_back_stack.clear();
            app.folder_nav_forward_stack.clear();
            if back {
                app.folder_nav_back_stack.push(target.clone().into());
            } else {
                app.folder_nav_forward_stack.push(target.clone().into());
            }
            let direction = if back {
                super::super::FolderHistoryDirection::Back
            } else {
                super::super::FolderHistoryDirection::Forward
            };
            assert!(app.start_ordinary_archive_history_replay(direction, target.clone()));
            poll_real_history_load(&mut app, Some(&source), None);
            assert_cached_epub_worker_adoption(&mut app, &source, &stamp);
            assert_eq!(app.folder_nav_current_target(), Some(target.clone()));
            assert_eq!(app.items.len(), 2);
            assert!(app.pdf_enumerate_pending.is_none());
            let opposite = if back {
                &app.folder_nav_forward_stack
            } else {
                &app.folder_nav_back_stack
            };
            assert_eq!(
                opposite,
                &vec![super::super::FolderNavHistoryTarget::Path(old.clone())]
            );
            app.shutdown_collection_runtime_for_exit();
        }
        assert_eq!(worker.direction_requests(), vec![false, false]);
    }

    #[test]
    #[cfg(windows)]
    fn real_epub_ab_switch_changes_slot_only_after_prepared_adoption() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("slot-a");
        std::fs::create_dir(&old).unwrap();
        let source = temp.path().join("slot-b.epub");
        let (_pin, worker, stamp) = real_cached_epub_history_fixture(&source, temp.path());
        assert!(stamp.generation_catalog_pair().is_some());
        let (mut app, _) = start_ready_app(&temp.path().join("collection.db"));
        app.settings.follow_document_reading_direction = true;
        app.load_folder_and_finish_for_test(old.clone());
        poll_until(&mut app, "EPUB slot A hydration did not finish", |_| true);
        app.set_quick_folder_slot_target(super::super::QuickFolderSlotId::A, old.clone());
        app.set_quick_folder_slot_target(super::super::QuickFolderSlotId::B, source.clone());
        app.active_quick_folder_slot = Some(super::super::QuickFolderSlotId::A);
        let a_history = app.quick_folder_workspaces[0].history.clone();
        let b_history = app.quick_folder_workspaces[1].history.clone();
        assert_eq!(
            app.activate_quick_folder_slot(super::super::QuickFolderSlotId::B),
            super::super::QuickFolderSwitchTarget::Folder(source.clone())
        );
        assert_eq!(
            app.active_quick_folder_slot,
            Some(super::super::QuickFolderSlotId::A)
        );
        assert!(
            app.start_quick_folder_slot_switch(super::super::QuickFolderSlotId::B, source.clone())
        );
        assert_eq!(app.current_folder.as_deref(), Some(old.as_path()));
        assert_eq!(
            app.active_quick_folder_slot,
            Some(super::super::QuickFolderSlotId::A)
        );
        poll_real_history_load(&mut app, Some(&source), None);
        assert_cached_epub_worker_adoption(&mut app, &source, &stamp);
        assert_eq!(worker.direction_requests(), vec![false]);
        assert_eq!(
            app.active_quick_folder_slot,
            Some(super::super::QuickFolderSlotId::B)
        );
        assert_eq!(app.quick_folder_workspaces[0].history, a_history);
        assert_eq!(app.quick_folder_workspaces[1].history, b_history);
        assert_eq!(
            app.folder_nav_current_target(),
            Some(super::super::FolderNavHistoryTarget::Path(source))
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn real_unconverted_collection_epub_cancel_and_save_pdf_preserve_root_owner() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let epub = temp.path().join("unconverted.epub");
        write_small_history_epub(&epub);
        // The lib test executable has no PDF worker entry point. Keep the real EPUB on disk
        // and return its typed unresolved result at the worker boundary.
        let _failure = crate::pdf_loader::fail_epub_for_test(
            &epub,
            crate::pdf_loader::PdfReadError::NotConverted,
        );
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        app.settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
        let collection =
            collection_with_sources(&client, &[(epub.clone(), CollectionResolvedKind::Pdf)]);
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());
        let root = app.folder_nav_current_target();
        let before_rows = app.items.clone();
        let before_address = app.address.clone();
        let before_history = app.folder_nav_history_snapshot();
        let owner = app
            .collection_grid_physical_load_owner(0, &epub)
            .expect("Collection EPUB owner");
        assert!(app.load_folder_with_scan_owned(
            epub.clone(),
            None,
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        poll_until(
            &mut app,
            "unconverted EPUB did not open its dialog",
            |app| {
                matches!(
                    app.top_level_grid_view.history_navigation_transition(),
                    Some(super::super::HistoryNavigationTransition::Physical(request))
                        if matches!(request.phase, super::super::PhysicalHistoryPhase::EpubConverting)
                )
            },
        );
        assert_eq!(app.folder_nav_current_target(), root);
        assert_eq!(app.items, before_rows);
        assert_eq!(app.address, before_address);
        assert_eq!(app.folder_nav_back_stack, before_history.back_stack);
        assert_eq!(app.folder_nav_forward_stack, before_history.forward_stack);
        assert!(matches!(
            app.epub_convert.as_ref().map(|state| &state.continuation),
            Some(crate::ui_dialogs::epub_convert::EpubOpenContinuation::StagedHistory { .. })
        ));
        app.finish_epub_convert(crate::ui_dialogs::epub_convert::EpubConvertExit::Abort);
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        assert_eq!(app.folder_nav_current_target(), root);
        assert_eq!(app.items, before_rows);
        assert_eq!(app.folder_nav_back_stack, before_history.back_stack);

        let pdf = epub.with_extension("pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let owner = app.collection_grid_physical_load_owner(0, &epub).unwrap();
        assert!(app.load_folder_with_scan_owned(
            epub.clone(),
            None,
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        poll_until(
            &mut app,
            "second EPUB request did not open its dialog",
            |app| app.epub_convert.is_some(),
        );
        let original = app.epub_convert.take().unwrap();
        let mut saved = crate::ui_dialogs::epub_convert::EpubConvertState::saved_for_test(
            epub.clone(),
            super::super::OpenRequestOwner::Navigation,
            crate::epub_convert::SavedPdf {
                path: pdf.clone(),
                reused_cache: false,
                user_data_errors: Vec::new(),
                metadata: Default::default(),
            },
            original.surface_generation,
            original.smart_transition_sequence,
            crate::app::StartupListIntent::ExplicitList,
        );
        saved.continuation = original.continuation.clone();
        app.epub_convert = Some(saved);
        drop(original);
        let ctx = egui::Context::default();
        ctx.run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
            .drop_without_applying_deltas();
        assert_eq!(app.folder_nav_current_target(), root);
        assert_eq!(app.items, before_rows);
        let Some(mut transition) = app.top_level_grid_view.take_history_navigation_transition()
        else {
            panic!("saved sibling needs staged PDF preflight");
        };
        let super::super::HistoryNavigationTransition::Physical(request) = &mut transition else {
            panic!("Collection root Save PDF keeps a physical child owner");
        };
        assert_eq!(request.path, pdf);
        assert!(matches!(&request.intent,
            super::super::PhysicalHistoryIntent::CollectionGrid { owner }
                if owner.target_path == pdf));
        let super::super::PhysicalHistoryPhase::Preflighting { preflight, .. } = &mut request.phase
        else {
            panic!("saved sibling preflight phase");
        };
        *preflight = super::super::collection_navigation::PhysicalHistoryPreflight::ready_for_test(
            super::super::collection_navigation::PhysicalHistoryPreflightPayload::PdfPages(
                vec![crate::pdf_loader::PdfPageEntry {
                    page_num: 0,
                    mtime: 1,
                    file_size: 1,
                }]
                .into(),
            ),
        );
        app.top_level_grid_view
            .set_history_navigation_transition(Some(transition));
        app.poll_collection_history_transition(&ctx);
        assert_eq!(app.current_folder.as_deref(), Some(pdf.as_path()));
        assert!(matches!(
            &app.top_level_grid_view.collection_session().unwrap().position,
            CollectionGridPosition::PhysicalSource { path, .. }
                if crate::folder_tree::path_eq(path, &epub)
        ));
        assert_eq!(app.folder_history_back_target(), root.as_ref());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn stale_convertible_collection_tile_folder_result_commits_source_position() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("archive-became-folder.7z");
        std::fs::write(&source, b"old archive tile").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let collection = collection_with_sources(
            &client,
            &[(source.clone(), CollectionResolvedKind::ConvertibleArchive)],
        );
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());
        assert!(matches!(
            app.items.first(),
            Some(GridItem::ConvertibleArchive { .. })
        ));

        std::fs::remove_file(&source).unwrap();
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("001.png"), b"dummy").unwrap();
        app.settings
            .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ignore);
        let owner = app.main_grid_archive_open_owner(0, &source);
        assert!(matches!(
            owner,
            super::super::OpenRequestOwner::MainGridArchive(ref intent)
                if intent.collection_grid_owner.is_some()
        ));
        let _ = app.load_folder_or_convert_archive_with_auto_fullscreen_owned(
            source.clone(),
            false,
            owner,
            crate::app::StartupListIntent::ExplicitList,
        );
        app.settle_open_path_classification_for_test();
        poll_until(&mut app, "stale Collection tile did not settle", |app| {
            app.current_folder.as_deref() == Some(source.as_path())
                && app
                    .top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
        });

        assert_eq!(app.current_folder.as_deref(), Some(source.as_path()));
        assert!(matches!(app.items.first(), Some(GridItem::Image(_))));
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .map(|session| &session.position),
            Some(CollectionGridPosition::PhysicalSource { .. })
        ));
        assert!(matches!(
            app.folder_history_back_target(),
            Some(super::super::FolderNavHistoryTarget::Collection(restore))
                if restore.identity.collection_id == collection.collection_id()
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn failed_collection_zip_preflight_keeps_root_rows_and_history() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("broken.zip");
        std::fs::write(&zip_path, b"not a ZIP").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let collection =
            collection_with_sources(&client, &[(zip_path.clone(), CollectionResolvedKind::Zip)]);
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());

        let before_items = app.items.clone();
        let before_history = app.folder_nav_history_snapshot();
        let owner = app
            .collection_grid_physical_load_owner(0, &zip_path)
            .unwrap();
        assert!(app.load_folder_with_scan_owned(
            zip_path,
            None,
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        poll_until(&mut app, "failed ZIP preflight did not finish", |app| {
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        });
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::Root
        ));
        assert_eq!(app.items, before_items);
        assert_eq!(app.folder_nav_back_stack, before_history.back_stack);
        assert_eq!(app.folder_nav_forward_stack, before_history.forward_stack);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_pdf_password_cancel_keeps_root_and_retry_commits_once() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let pdf_path = temp.path().join("protected.pdf");
        std::fs::write(&pdf_path, b"PDF fixture; enumeration is seeded").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let collection =
            collection_with_sources(&client, &[(pdf_path.clone(), CollectionResolvedKind::Pdf)]);
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());
        let before_items = app.items.clone();
        let before_history = app.folder_nav_history_snapshot();

        for cancel in [true, false] {
            let owner = app
                .collection_grid_physical_load_owner(0, &pdf_path)
                .unwrap();
            assert!(app.load_folder_with_scan_owned(
                pdf_path.clone(),
                None,
                super::super::OpenRequestOwner::CollectionGridPhysical(owner),
                crate::app::StartupListIntent::ExplicitList,
            ));
            app.settle_open_path_classification_for_test();
            let pending = app
                .pdf_enumerate_pending
                .as_deref_mut()
                .expect("direct Collection PDF retains the released native cold/warm owner");
            assert!(matches!(
                pending.3.as_ref(),
                super::super::OpenRequestOwner::CollectionGridPhysical(_)
            ));
            assert!(
                pending
                    .4
                    .as_ref()
                    .is_some_and(|restore| restore.adoption.is_some())
            );
            pending.2 = crate::pdf_loader::completed_enumerate_result_handle(
                &pdf_path,
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    crate::pdf_loader::PdfReadError::PasswordRequired,
                )),
            );
            app.poll_pdf_enumerate();
            assert!(matches!(
                app.pdf_password_request
                    .as_ref()
                    .map(|request| &request.owner),
                Some(super::super::PdfPasswordRequestOwner::Direct(_))
            ));
            assert_eq!(app.items, before_items);
            assert_eq!(app.folder_nav_back_stack, before_history.back_stack);
            assert!(matches!(
                app.top_level_grid_view
                    .collection_session()
                    .unwrap()
                    .position,
                CollectionGridPosition::Root
            ));
            if cancel {
                assert!(app.cancel_pdf_password_dialog_request());
                assert!(
                    app.top_level_grid_view
                        .history_navigation_transition()
                        .is_none()
                );
                continue;
            }
            assert!(app.retry_pdf_password_dialog_request("secret".into(), false));
            let pending = app
                .pdf_enumerate_pending
                .as_deref_mut()
                .expect("Retry continues the original native Collection PDF owner");
            assert!(
                pending
                    .4
                    .as_ref()
                    .is_some_and(|restore| restore.adoption.is_some())
            );
            pending.2 = crate::pdf_loader::completed_enumerate_result_handle(
                &pdf_path,
                Ok(vec![crate::pdf_loader::PdfPageEntry {
                    page_num: 0,
                    mtime: 1,
                    file_size: 1,
                }]
                .into()),
            );
            app.poll_pdf_enumerate();
        }
        assert_eq!(app.current_folder.as_deref(), Some(pdf_path.as_path()));
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::PhysicalSource { .. }
        ));
        assert!(matches!(
            app.folder_history_back_target(),
            Some(super::super::FolderNavHistoryTarget::Collection(restore))
                if restore.identity.collection_id == collection.collection_id()
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn descendant_collection_zip_commits_child_history_and_stale_owner_cannot_reopen() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let zip_path = root.join("chapter.zip");
        write_single_page_zip(&zip_path);
        let other = temp.path().join("other");
        std::fs::create_dir(&other).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        let collection =
            collection_with_sources(&client, &[(root.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());
        let owner = app.collection_grid_physical_load_owner(0, &root).unwrap();
        let scan =
            super::super::folder_scan::scan_directory_with_settings(&root, &app.settings).unwrap();
        assert!(app.load_folder_with_scan_owned(
            root.clone(),
            Some(scan),
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        let index = app.items.iter().position(|item| {
            matches!(item, GridItem::ZipFile(path) if crate::folder_tree::path_eq(path, &zip_path))
        }).expect("ZIP descendant row");
        let owner = app
            .collection_grid_physical_load_owner(index, &zip_path)
            .unwrap();
        let before_items = app.items.clone();
        let before_back = app.folder_nav_back_stack.clone();
        assert!(app.load_folder_with_scan_owned(
            zip_path.clone(),
            None,
            super::super::OpenRequestOwner::CollectionGridPhysical(owner.clone()),
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert_eq!(app.items, before_items);
        assert_eq!(app.folder_nav_back_stack, before_back);
        poll_until(&mut app, "descendant ZIP did not adopt", |app| {
            app.current_folder
                .as_deref()
                .is_some_and(|path| crate::folder_tree::path_eq(path, &zip_path))
        });
        assert!(matches!(
            app.folder_history_back_target(),
            Some(super::super::FolderNavHistoryTarget::CollectionPhysical(restore))
                if crate::folder_tree::path_eq(&restore.visible_path, &root)
        ));

        // A queued owner from the former descendant must never overwrite the winner.
        let stale_owner = owner;
        assert!(!app.collection_grid_physical_load_owner_is_current(&stale_owner, &zip_path));
        let scan =
            super::super::folder_scan::scan_directory_with_settings(&other, &app.settings).unwrap();
        assert!(app.load_folder_with_scan_owned(
            other.clone(),
            Some(scan),
            super::super::OpenRequestOwner::Navigation,
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert!(!app.load_folder_with_scan_owned(
            zip_path,
            None,
            super::super::OpenRequestOwner::CollectionGridPhysical(stale_owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert_eq!(app.current_folder.as_deref(), Some(other.as_path()));
        app.shutdown_collection_runtime_for_exit();
    }

    fn assert_collection_mutation_refresh(refresh: impl FnOnce(&mut App, &Path)) {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("pin-refresh-child");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("page.png"), b"page").unwrap();
        let video = folder.join("movie.mp4");
        std::fs::write(&video, b"movie").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        app.active_quick_folder_slot = None;
        let snapshot =
            collection_with_sources(&client, &[(folder.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let owner = app.collection_grid_physical_load_owner(0, &folder).unwrap();
        let scan = super::super::folder_scan::scan_directory_with_settings(&folder, &app.settings)
            .unwrap();
        assert!(app.load_folder_with_scan_owned(
            folder.clone(),
            Some(scan),
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        poll_until(&mut app, "mutation child hydration did not finish", |_| {
            true
        });
        app.selected = app
            .items
            .iter()
            .position(|it| matches!(it, GridItem::Image(_)));
        app.grid_scroll.set_position(125.0);
        let selected_item = app.items[app.selected.unwrap()].clone();
        let location = app.folder_nav_current_target();
        let before = app.folder_nav_history_snapshot();
        // A parked viewer has its own rows, pending work and parent target.
        let sibling = app.build_window_context_for_test(9_902, |sibling| {
            sibling.current_folder = Some(temp.path().join("sibling"));
            sibling.selected = Some(0);
            sibling.grid_scroll.set_position(77.0);
            sibling.items = vec![GridItem::Image(temp.path().join("sibling.png"))];
        });
        let sibling_state = app
            .with_viewer_context(sibling, |sibling| {
                (
                    sibling.items.clone(),
                    sibling.items_generation,
                    sibling.cancel_token.clone(),
                    sibling.folder_nav_current_target(),
                    sibling.selected,
                    sibling.grid_scroll.offset(),
                )
            })
            .unwrap();
        refresh(&mut app, &folder);
        poll_until(
            &mut app,
            "mutation refresh hydration did not finish",
            |_| true,
        );
        assert_eq!(app.folder_nav_current_target(), location);
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::PhysicalSource { .. }
        ));
        assert_eq!(app.current_folder.as_deref(), Some(folder.as_path()));
        assert_eq!(
            app.folder_nav_history_snapshot().back_stack,
            before.back_stack
        );
        assert_eq!(
            app.folder_nav_history_snapshot().forward_stack,
            before.forward_stack
        );
        assert_eq!(app.items[app.selected.unwrap()], selected_item);
        assert_eq!(app.grid_scroll.offset(), 125.0);
        let Some(crate::ui_main::AddressBarNav::Collection(parent)) =
            app.resolve_return_to_parent_nav()
        else {
            panic!("BS must return to the collection root");
        };
        assert_eq!(parent.identity.collection_id, snapshot.collection_id());
        app.with_viewer_context(sibling, |sibling| {
            assert_eq!(sibling.items, sibling_state.0);
            assert_eq!(sibling.items_generation, sibling_state.1);
            assert!(Arc::ptr_eq(&sibling.cancel_token, &sibling_state.2));
            assert!(!sibling.cancel_token.load(Ordering::Relaxed));
            assert_eq!(sibling.folder_nav_current_target(), sibling_state.3);
            assert_eq!(sibling.selected, sibling_state.4);
            assert_eq!(sibling.grid_scroll.offset(), sibling_state.5);
        })
        .unwrap();
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn mutation_refresh_collection_pin_preserves_location_history_and_sibling() {
        assert_collection_mutation_refresh(|app, _| {
            app.toggle_folder_pin_for_idx(app.selected.unwrap());
            assert!(!app.folder_thumb_pin_dirty.is_empty());
            app.consume_folder_thumb_pin_dirty();
            assert!(app.folder_thumb_pin_dirty.is_empty());
        });
    }

    #[test]
    fn mutation_refresh_collection_unpin_preserves_location_history_and_sibling() {
        assert_collection_mutation_refresh(|app, folder| {
            app.toggle_folder_pin_for_idx(app.selected.unwrap());
            app.consume_folder_thumb_pin_dirty();
            assert!(app.remove_folder_thumb_pin(folder));
            app.consume_folder_thumb_pin_dirty();
            assert!(app.folder_thumb_pin_for(folder).is_none());
        });
    }

    #[test]
    fn mutation_refresh_collection_video_pin_preserves_location_history_and_sibling() {
        assert_collection_mutation_refresh(|app, folder| {
            app.video_thumb_overrides_dirty_paths
                .insert(folder.join("movie.mp4"));
            app.consume_video_thumb_overrides_dirty();
            assert!(app.video_thumb_overrides_dirty_paths.is_empty());
        });
    }

    #[test]
    fn mutation_refresh_collection_deferred_export_preserves_location_history_and_sibling() {
        assert_collection_mutation_refresh(|app, folder| {
            app.note_exported_file_for_folder_refresh(&folder.join("export.png"));
            assert!(app.folder_refresh_pending.is_some());
            app.consume_folder_refresh_pending(&egui::Context::default());
            assert!(app.folder_refresh_pending.is_none());
        });
    }

    #[test]
    fn mutation_refresh_collection_external_rescan_preserves_location_history_and_sibling() {
        assert_collection_mutation_refresh(|app, folder| {
            std::fs::write(folder.join("new.png"), b"new").unwrap();
            let scan =
                super::super::folder_scan::scan_directory_with_settings(folder, &app.settings)
                    .unwrap();
            let signature = super::super::folder_scan::signature_from_scan(&scan);
            app.apply_external_rescan(
                folder.to_path_buf(),
                std::time::SystemTime::now(),
                scan,
                signature,
            );
            assert!(
                app.items
                    .iter()
                    .any(|it| matches!(it, GridItem::Image(p) if p.ends_with("new.png")))
            );
        });
    }

    #[test]
    fn mutation_refresh_collection_stack_toggle_preserves_location_history_and_sibling() {
        assert_collection_mutation_refresh(|app, _| {
            app.settings.stack_script_enabled = false;
            app.toggle_stack_mode();
            assert!(app.stack_mode_requested);
            poll_until(
                app,
                "Stack toggle first list hydration did not settle",
                |_| true,
            );
            app.toggle_stack_mode();
            assert!(!app.stack_mode_requested);
        });
    }

    #[test]
    fn mutation_refresh_collection_f5_preserves_location_history_and_sibling() {
        assert_collection_mutation_refresh(|app, _| {
            app.reload_current_folder_preserving_override()
        });
    }

    #[test]
    fn mutation_refresh_ordinary_cached_archive_f5_keeps_logical_history() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.7z");
        let cache = temp.path().join("cache.zip");
        write_single_page_zip(&cache);
        let (mut app, _) = start_ready_app(&temp.path().join("collection.db"));
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        app.active_quick_folder_slot = None;
        app.current_folder = Some(cache.clone());
        app.archive_source_override = Some(source.clone());
        app.folder_nav_back_stack
            .push(super::super::FolderNavHistoryTarget::Path(temp.path().join("previous")).into());
        app.folder_nav_forward_stack
            .push(super::super::FolderNavHistoryTarget::Path(temp.path().join("next")).into());
        let before = app.folder_nav_history_snapshot();
        let location = app.folder_nav_current_target();
        app.reload_current_folder_preserving_override();
        app.settle_open_path_classification_for_test();
        poll_real_history_load(&mut app, Some(&cache), None);
        assert_eq!(app.folder_nav_current_target(), location);
        assert_eq!(app.archive_source_override.as_ref(), Some(&source));
        assert_eq!(
            app.folder_nav_history_snapshot().back_stack,
            before.back_stack
        );
        assert_eq!(
            app.folder_nav_history_snapshot().forward_stack,
            before.forward_stack
        );
        assert!(app.zip_nav.is_some());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn mutation_refresh_collection_cached_archive_f5_does_not_record_cache_location() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.7z");
        let cache = temp.path().join("cache.zip");
        std::fs::write(&source, b"source").unwrap();
        write_single_page_zip(&cache);
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        app.active_quick_folder_slot = None;
        let snapshot = collection_with_sources(
            &client,
            &[(source.clone(), CollectionResolvedKind::ConvertibleArchive)],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        // Model the already accepted conversion: logical source and physical cache are distinct.
        let anchor = app.collection_grid_source_anchor(0, &source).unwrap();
        app.commit_collection_grid_source_open(anchor, source.clone());
        app.current_folder = Some(cache.clone());
        app.archive_source_override = Some(source.clone());
        let before = app.folder_nav_history_snapshot();
        let location = app.folder_nav_current_target();
        app.reload_current_folder_preserving_override();
        app.settle_open_path_classification_for_test();
        poll_real_history_load(&mut app, Some(&cache), None);
        assert_eq!(app.current_folder.as_ref(), Some(&cache));
        assert_eq!(app.archive_source_override.as_ref(), Some(&source));
        assert_eq!(app.folder_nav_current_target(), location);
        assert_eq!(
            app.folder_nav_history_snapshot().back_stack,
            before.back_stack
        );
        assert_eq!(
            app.folder_nav_history_snapshot().forward_stack,
            before.forward_stack
        );
        assert!(
            app.zip_nav.is_some(),
            "F5 must really re-enumerate the backing archive"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[derive(Clone, Copy)]
    enum CollectionOpenInput {
        Enter,
        Gamepad,
        ContextList,
        GamepadTree,
    }

    fn assert_collection_descendant_parent_round_trip(kind: &str, auto_fullscreen: bool) {
        assert_collection_descendant_open_round_trip(
            kind,
            auto_fullscreen,
            CollectionOpenInput::Enter,
            crate::settings::ArchiveFileHandling::Ask,
            true,
            false,
        );
    }

    fn assert_collection_descendant_open_round_trip(
        kind: &str,
        auto_fullscreen: bool,
        input: CollectionOpenInput,
        handling: crate::settings::ArchiveFileHandling,
        cached: bool,
        cancel_once: bool,
    ) {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let shelf = temp.path().join("shelf");
        std::fs::create_dir(&shelf).unwrap();
        let direct_rar = kind == "direct-rar";
        let converted = kind.starts_with("converted") || direct_rar;
        let archive_extension = if direct_rar {
            "rar"
        } else {
            kind.strip_prefix("converted-").unwrap_or("7z")
        };
        let child = shelf.join(if converted {
            format!("book.{archive_extension}")
        } else {
            (match kind {
                "folder" => "chapter",
                "pdf" => "book.pdf",
                "converted" => "book.7z",
                "epub" => "book.epub",
                _ => "book.zip",
            })
            .to_owned()
        });
        let mut epub_fixture = None;
        let pdf_pages = match kind {
            "folder" => {
                std::fs::create_dir(&child).unwrap();
                std::fs::write(child.join("page.png"), b"page").unwrap();
                None
            }
            "pdf" => {
                write_two_page_history_pdf(&child);
                Some(read_real_pdf_pages_for_history(&child).into())
            }
            _ if converted => {
                if matches!(archive_extension, "rar" | "cbr") {
                    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("testdata/archives/multiwindow-rar-nav")
                        .join(if direct_rar {
                            "01-direct.rar"
                        } else {
                            "02-solid.rar"
                        });
                    std::fs::copy(fixture, &child).unwrap();
                } else if !cached {
                    let mut archive = sevenz_rust2::ArchiveWriter::create(&child).unwrap();
                    archive
                        .push_archive_entry(
                            sevenz_rust2::ArchiveEntry::new_file("page.jpg"),
                            Some(std::io::Cursor::new(b"page".to_vec())),
                        )
                        .unwrap();
                    archive.finish().unwrap();
                } else {
                    std::fs::write(&child, b"cache source").unwrap();
                }
                None
            }
            "epub" => {
                epub_fixture = Some(real_cached_epub_history_fixture(&child, temp.path()));
                None
            }
            "zipdir" => {
                write_nested_history_zip(&child);
                None
            }
            "nested" => {
                let inner = temp.path().join("inner.zip");
                write_single_page_zip(&inner);
                let mut zip = zip::ZipWriter::new(std::fs::File::create(&child).unwrap());
                zip.start_file("root.png", zip::write::SimpleFileOptions::default())
                    .unwrap();
                std::io::Write::write_all(&mut zip, b"page").unwrap();
                zip.start_file("inner.zip", zip::write::SimpleFileOptions::default())
                    .unwrap();
                std::io::Write::write_all(&mut zip, &std::fs::read(inner).unwrap()).unwrap();
                zip.finish().unwrap();
                None
            }
            _ => {
                write_single_page_zip(&child);
                None
            }
        };
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        app.settings.auto_fullscreen_zip_pdf = false;
        app.settings.detached_viewer_open_images_in_window = false;
        let collection =
            collection_with_sources(&client, &[(shelf.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(collection.collection_id(), None);
        wait_for_grid(&mut app, collection.collection_id());
        app.selected = Some(0);
        app.grid_scroll.set_reveal_requested(false);
        let anchor = app.collection_grid_source_anchor(0, &shelf).unwrap();
        let order: Vec<_> = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .prepared()
            .unwrap()
            .entries
            .iter()
            .map(|entry| entry.entry_id)
            .collect();
        let owner = app.collection_grid_physical_load_owner(0, &shelf).unwrap();
        let scan =
            super::super::folder_scan::scan_directory_with_settings(&shelf, &app.settings).unwrap();
        assert!(app.load_folder_with_scan_owned(
            shelf.clone(),
            Some(scan),
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        poll_until(&mut app, "shelf hydration", |_| true);
        let child_index = app
            .items
            .iter()
            .position(|item| item.drag_source_path() == Some(child.as_path()))
            .unwrap();
        app.selected = Some(child_index);
        if matches!(input, CollectionOpenInput::GamepadTree) {
            let before_sequence = app.top_level_grid_view.collection_navigation_sequence();
            app.handle_gamepad_folder_nav_for_test(&egui::Context::default(), true);
            assert!(
                app.folder_nav_pending.is_none(),
                "Collection shoulder input must use collection navigation, not filesystem DFS"
            );
            // A one-entry Collection can finish synchronously at its boundary.
            assert_ne!(
                app.top_level_grid_view.collection_navigation_sequence(),
                before_sequence
            );
            assert_eq!(app.effective_folder().as_deref(), Some(shelf.as_path()));
            app.cancel_collection_navigation_intent();
        }
        if converted {
            let cache = temp.path().join("archive-cache.zip");
            if cached && !direct_rar {
                write_single_page_zip(&cache);
                let meta = std::fs::metadata(&child).unwrap();
                let format =
                    crate::archive_converter::ArchiveFormat::from_extension(archive_extension)
                        .unwrap();
                app.archive_cache_db
                    .as_ref()
                    .unwrap()
                    .record(
                        &child,
                        crate::ui_helpers::mtime_secs(&meta),
                        meta.len() as i64,
                        format,
                        &cache,
                        std::fs::metadata(&cache).unwrap().len() as i64,
                        1,
                        false,
                    )
                    .unwrap();
            }
            app.settings.set_archive_file_handling(handling);
            let ctx = egui::Context::default();
            let open = |app: &mut App| {
                let nav = match input {
                    CollectionOpenInput::Gamepad => app.handle_gamepad_grid_accept(&ctx),
                    CollectionOpenInput::ContextList => app.open_grid_container_with_mode(
                        &ctx,
                        child_index,
                        crate::app::GridContainerOpenMode::PageList,
                        "collection-archive-regression",
                    ),
                    _ => history_grid_key(app, egui::Key::Enter),
                };
                if let Some(nav) = nav {
                    assert!(app.apply_fullscreen_close_nav_immediate(nav));
                }
            };
            open(&mut app);
            let mut confirmed = false;
            let mut cancelled = false;
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                app.settle_open_path_classification_for_test();
                app.poll_collection_history_transition(&ctx);
                ctx.run_pass(egui::RawInput::default(), |ctx| {
                    app.service_and_show_archive_convert_for_test(ctx)
                })
                .drop_without_applying_deltas();
                if app.archive_convert.as_ref().is_some_and(|state| {
                    matches!(
                        state.phase,
                        crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Confirm { .. }
                    )
                }) {
                    assert_eq!(app.current_folder.as_deref(), Some(shelf.as_path()));
                    assert!(
                        matches!(app.collection_grid_restore_snapshot(), Some(TopLevelGridRestore::Collection(ref root)) if root.viewport_anchor.as_ref() == Some(&anchor))
                    );
                    if cancel_once && !cancelled {
                        assert!(
                            app.cancel_archive_convert_for_navigation(
                                "collection regression cancel"
                            )
                        );
                        assert_eq!(app.current_folder.as_deref(), Some(shelf.as_path()));
                        assert!(app.top_level_grid_view.collection_session().is_some());
                        cancelled = true;
                        // The next UI frame retires the cancelled modal request before accepting input.
                        app.poll_collection_history_transition(&ctx);
                        assert!(
                            app.top_level_grid_view
                                .history_navigation_transition()
                                .is_none()
                        );
                        open(&mut app);
                    } else {
                        app.confirm_archive_convert_for_test();
                        confirmed = true;
                    }
                }
                if let Some(state) = &app.archive_convert {
                    if let crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Error {
                        message,
                    } = &state.phase
                    {
                        panic!("archive handler failed: {message}");
                    }
                }
                app.poll_zip_enumerate();
                app.poll_sidecar_restore(&ctx);
                if app.effective_folder().as_deref() == Some(child.as_path())
                    && app.archive_convert.is_none()
                    && !app.sidecar_restore_active()
                    && app
                        .top_level_grid_view
                        .history_navigation_transition()
                        .is_none()
                    && app.zip_enumerate_pending.is_none()
                {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "archive handler did not adopt: current={:?} logical={:?}",
                    app.current_folder,
                    app.archive_source_override
                );
                std::thread::yield_now();
            }
            if !cached && !direct_rar && handling == crate::settings::ArchiveFileHandling::Ask {
                assert!(confirmed);
            }
            assert_eq!(cancelled, cancel_once);
            if direct_rar {
                assert_eq!(app.current_folder.as_deref(), Some(child.as_path()));
            } else {
                if cached {
                    assert_eq!(app.current_folder.as_deref(), Some(cache.as_path()));
                }
                assert_ne!(app.current_folder.as_deref(), Some(child.as_path()));
                assert_eq!(
                    app.archive_source_override.as_deref(),
                    Some(child.as_path())
                );
            }
        } else {
            if matches!(input, CollectionOpenInput::Gamepad) {
                let nav = app
                    .handle_gamepad_grid_accept(&egui::Context::default())
                    .unwrap();
                assert!(matches!(
                    &nav,
                    crate::ui_main::AddressBarNav::GridFolder(intent)
                    | crate::ui_main::AddressBarNav::GridVirtual(intent)
                        if matches!(intent.source, super::super::GridVirtualOpenSource::Collection(_))
                ));
                assert!(app.apply_fullscreen_close_nav_immediate(nav));
            } else {
                let owner = app
                    .collection_grid_physical_load_owner(child_index, &child)
                    .unwrap();
                let scan = (kind == "folder").then(|| {
                    super::super::folder_scan::scan_directory_with_settings(&child, &app.settings)
                        .unwrap()
                });
                assert!(app.load_folder_with_scan_owned(
                    child.clone(),
                    scan,
                    super::super::OpenRequestOwner::CollectionGridPhysical(owner),
                    crate::app::StartupListIntent::ExplicitList
                ));
            }
            poll_real_history_load(&mut app, Some(&child), pdf_pages.as_ref());
        }
        if matches!(kind, "nested" | "zipdir") {
            let prefix = if kind == "nested" {
                "inner.zip/"
            } else {
                "chapter/"
            };
            app.zip_nav_enter(prefix);
            assert!(!app.zip_nav.as_ref().unwrap().at_root());
            assert!(history_grid_key(&mut app, egui::Key::Backspace).is_none());
            assert!(app.zip_nav.as_ref().unwrap().at_root());
            assert!(
                matches!(&app.items[app.selected.unwrap()], GridItem::ZipDir { dir_prefix, .. } if dir_prefix == prefix)
            );
            assert!(
                matches!(app.collection_grid_restore_snapshot(), Some(TopLevelGridRestore::Collection(restore)) if restore.viewport_anchor.as_ref() == Some(&anchor))
            );
        }
        if kind == "zip" && !auto_fullscreen {
            let child_location = app.folder_nav_current_target();
            let alt = egui::Modifiers {
                alt: true,
                ..Default::default()
            };
            assert!(matches!(
                history_grid_key_with_modifiers(&mut app, egui::Key::ArrowLeft, alt),
                Some(crate::ui_main::AddressBarNav::HistoryBack)
            ));
            assert!(
                app.dispatch_main_folder_history_input(super::super::FolderHistoryDirection::Back)
                    .is_none()
            );
            poll_real_history_load(&mut app, Some(&shelf), None);
            replay_real_history(&mut app, false, Some(&child), None);
            assert_eq!(app.folder_nav_current_target(), child_location);
        }
        // The toolbar's read-only target, BS and fullscreen-close resolve the same owned parent.
        let assert_parent = |nav: &crate::ui_main::AddressBarNav| {
            let crate::ui_main::AddressBarNav::CollectionSource { path, owner, .. } = nav else {
                panic!("descendant must return to its physical parent with Collection ownership");
            };
            assert_eq!(path, &shelf);
            assert_eq!(owner.root_source_path, shelf);
            assert_eq!(owner.anchor, anchor);
            assert_eq!(owner.stamp.collection_id, collection.collection_id());
        };
        assert_parent(&app.grid_parent_nav_target().unwrap());
        let super::super::close_return::CloseReturnTarget::Navigation {
            nav: close_nav,
            select_after_load: selection,
        } = app.resolve_close_return_navigation().unwrap()
        else {
            panic!("descendant must retain its Collection parent navigation");
        };
        assert_parent(&close_nav);
        assert_eq!(
            selection.as_deref(),
            child.file_name().and_then(|name| name.to_str())
        );
        let nav = if auto_fullscreen {
            app.settings.auto_fullscreen_zip_pdf = true;
            app.fullscreen_idx = Some(0);
            app.pending_return_to_parent.clear();
            // Esc/Enter/right click share this close request and continuation.
            app.handle_fullscreen_close_request();
            assert!(app.pending_return_to_parent.is_pending());
            app.take_pending_return_to_parent_nav().unwrap()
        } else {
            history_grid_key(&mut app, egui::Key::Backspace).unwrap()
        };
        assert_parent(&nav);
        assert!(app.apply_fullscreen_close_nav_immediate(nav));
        poll_real_history_load(&mut app, Some(&shelf), None);
        assert!(app.archive_source_override.is_none());
        assert_eq!(
            app.items[app.selected.unwrap()].drag_source_path(),
            Some(child.as_path())
        );
        let Some(crate::ui_main::AddressBarNav::Collection(restore)) =
            history_grid_key(&mut app, egui::Key::Backspace)
        else {
            panic!("registered source must return to Collection root");
        };
        assert_eq!(restore.viewport_anchor.as_ref(), Some(&anchor));
        app.apply_collection_input_nav(restore, false);
        poll_real_history_load(&mut app, None, None);
        wait_for_grid(&mut app, collection.collection_id());
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .prepared()
            .unwrap();
        assert_eq!(
            prepared.entries[app.selected.unwrap()].entry_id,
            anchor.entry_id
        );
        assert_eq!(
            prepared
                .entries
                .iter()
                .map(|entry| entry.entry_id)
                .collect::<Vec<_>>(),
            order
        );
        assert!(
            app.grid_scroll.reveal_requested(),
            "root return must keep the existing ensure-visible restoration"
        );
        app.shutdown_collection_runtime_for_exit();
        drop(epub_fixture);
    }

    #[test]
    fn collection_descendant_zip_parent_round_trip_and_history() {
        assert_collection_descendant_parent_round_trip("zip", false);
    }

    #[test]
    fn collection_descendant_subfolder_parent_round_trip() {
        assert_collection_descendant_parent_round_trip("folder", false);
    }

    #[test]
    fn collection_descendant_pdf_parent_round_trip() {
        assert_collection_descendant_parent_round_trip("pdf", false);
    }

    #[test]
    fn collection_descendant_converted_parent_uses_logical_source() {
        assert_collection_descendant_parent_round_trip("converted", false);
    }

    #[test]
    fn collection_descendant_epub_parent_round_trip() {
        assert_collection_descendant_parent_round_trip("epub", false);
    }

    #[test]
    fn collection_descendant_auto_fullscreen_close_returns_to_shelf() {
        assert_collection_descendant_parent_round_trip("zip", true);
    }

    #[test]
    fn collection_descendant_nested_zip_keeps_internal_parent_and_root_return() {
        assert_collection_descendant_parent_round_trip("nested", false);
    }

    #[test]
    fn collection_descendant_zip_subfolder_keeps_internal_parent_and_root_return() {
        assert_collection_descendant_parent_round_trip("zipdir", false);
    }

    #[test]
    fn collection_descendant_archive_cache_handlers_keep_registered_root_for_all_formats() {
        for ext in ["rar", "cbr", "7z", "cb7", "lzh"] {
            for handling in [
                crate::settings::ArchiveFileHandling::Ask,
                crate::settings::ArchiveFileHandling::Convert,
            ] {
                assert_collection_descendant_open_round_trip(
                    &format!("converted-{ext}"),
                    false,
                    CollectionOpenInput::Enter,
                    handling,
                    true,
                    false,
                );
            }
        }
    }

    #[test]
    fn collection_descendant_archive_ask_confirm_and_conversion_keep_registered_root() {
        assert_collection_descendant_open_round_trip(
            "converted-7z",
            false,
            CollectionOpenInput::Enter,
            crate::settings::ArchiveFileHandling::Ask,
            false,
            false,
        );
    }

    #[test]
    fn collection_descendant_archive_automatic_conversion_keeps_registered_root() {
        assert_collection_descendant_open_round_trip(
            "converted-cb7",
            false,
            CollectionOpenInput::Gamepad,
            crate::settings::ArchiveFileHandling::Convert,
            false,
            false,
        );
    }

    #[test]
    fn collection_descendant_archive_confirmation_cancel_preserves_owner_for_reopen() {
        assert_collection_descendant_open_round_trip(
            "converted-7z",
            false,
            CollectionOpenInput::Enter,
            crate::settings::ArchiveFileHandling::Ask,
            false,
            true,
        );
    }

    #[test]
    fn collection_descendant_archive_context_open_and_gamepad_open_keep_registered_root() {
        for input in [
            CollectionOpenInput::ContextList,
            CollectionOpenInput::Gamepad,
        ] {
            assert_collection_descendant_open_round_trip(
                "converted-7z",
                false,
                input,
                crate::settings::ArchiveFileHandling::Ask,
                true,
                false,
            );
        }
    }

    #[test]
    fn collection_descendant_direct_rar_handler_keeps_registered_root() {
        assert_collection_descendant_open_round_trip(
            "direct-rar",
            false,
            CollectionOpenInput::Enter,
            crate::settings::ArchiveFileHandling::Ask,
            false,
            false,
        );
    }

    #[test]
    fn collection_descendant_gamepad_folder_open_keeps_registered_root() {
        assert_collection_descendant_open_round_trip(
            "folder",
            false,
            CollectionOpenInput::Gamepad,
            crate::settings::ArchiveFileHandling::Ask,
            true,
            false,
        );
    }

    #[test]
    fn collection_descendant_gamepad_tree_navigation_uses_collection_owner() {
        assert_collection_descendant_open_round_trip(
            "folder",
            false,
            CollectionOpenInput::GamepadTree,
            crate::settings::ArchiveFileHandling::Ask,
            true,
            false,
        );
    }

    #[test]
    fn collection_parent_resolution_is_owned_by_the_mounted_viewer_context() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("book");
        let nested = folder.join("chapter");
        std::fs::create_dir_all(&nested).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(folder.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let anchor = app
            .collection_grid_source_anchor(0, &folder)
            .expect("collection source anchor");
        app.commit_collection_grid_source_open(anchor.clone(), folder.clone());
        app.current_folder = Some(nested.clone());

        let TopLevelGridRestore::CollectionPhysical(current) = app
            .collection_grid_current_restore_snapshot()
            .expect("physical current location")
        else {
            panic!("collection child must be a distinct current location")
        };
        assert!(crate::folder_tree::path_eq(
            &current.root_source_path,
            &folder
        ));
        assert!(crate::folder_tree::path_eq(&current.visible_path, &nested));
        assert_eq!(current.root.viewport_anchor.as_ref(), Some(&anchor));
        assert!(matches!(
            app.collection_grid_restore_snapshot(),
            Some(TopLevelGridRestore::Collection(_))
        ));

        let crate::ui_main::AddressBarNav::CollectionSource { path, owner, .. } = app
            .resolve_return_to_parent_nav()
            .expect("collection descendant keeps its source owner")
        else {
            panic!("collection descendant must return through its physical owner")
        };
        assert_eq!(path, folder);
        assert_eq!(owner.anchor, anchor);
        assert_eq!(
            app.select_after_load
                .as_ref()
                .and_then(crate::app::AfterLoadSelection::name),
            Some("chapter")
        );

        let sibling_book = temp.path().join("sibling").join("other.pdf");
        let sibling_parent = sibling_book.parent().unwrap().to_path_buf();
        let sibling = app.build_window_context_for_test(9_901, |sibling| {
            sibling.current_folder = Some(sibling_book.clone());
            sibling.select_after_load = None;
        });
        app.with_viewer_context(sibling, |sibling| {
            assert!(matches!(
                sibling.resolve_return_to_parent_nav(),
                Some(crate::ui_main::AddressBarNav::Direct(path, _)) if path == sibling_parent
            ));
            assert_eq!(
                sibling
                    .select_after_load
                    .as_ref()
                    .and_then(crate::app::AfterLoadSelection::name),
                Some("other.pdf")
            );
        })
        .expect("mount sibling context");

        let crate::ui_main::AddressBarNav::CollectionSource { path, owner, .. } = app
            .resolve_return_to_parent_nav()
            .expect("mounted collection context owns its parent")
        else {
            panic!("mounted collection context must resolve independently of its sibling")
        };
        assert_eq!(path, folder);
        assert_eq!(owner.stamp.collection_id, snapshot.collection_id());
        assert_eq!(owner.anchor, anchor);
        assert_eq!(
            app.select_after_load
                .as_ref()
                .and_then(crate::app::AfterLoadSelection::name),
            Some("chapter")
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn independent_physical_load_retires_root_watch_before_later_collection_revision() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.png");
        let physical = temp.path().join("physical");
        let added = temp.path().join("later.png");
        std::fs::write(&source, b"source").unwrap();
        std::fs::write(&added, b"later").unwrap();
        std::fs::create_dir(&physical).unwrap();
        std::fs::write(physical.join("visible.png"), b"visible").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(source, CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());

        let scan =
            super::super::folder_scan::scan_directory_with_settings(&physical, &app.settings)
                .unwrap();
        assert!(app.load_folder_with_scan_owned(
            physical.clone(),
            Some(scan),
            crate::app::OpenRequestOwner::Navigation,
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Folder
        ));
        assert!(app.top_level_grid_view.collection_session().is_none());
        let held_generation = app.items_generation;
        let held_address = app.address.clone();
        let held_items = app
            .items
            .iter()
            .map(|item| item.drag_source_path().map(Path::to_path_buf))
            .collect::<Vec<_>>();
        let held_selected = app.selected;
        let held_checked = app.checked.clone();
        let held_scroll = app.grid_scroll.offset();

        let updated = recv(
            client
                .add_batch(
                    snapshot.collection_id(),
                    snapshot.revision(),
                    vec![
                        CollectionRegistration::from_trusted_path(
                            &added,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                    ],
                )
                .expect("add request"),
        );
        for _ in 0..4 {
            app.poll_collection_grid(&egui::Context::default());
        }
        assert_eq!(updated.snapshot.revision(), snapshot.revision() + 1);
        assert_eq!(app.items_generation, held_generation);
        assert_eq!(app.address, held_address);
        assert_eq!(
            app.items
                .iter()
                .map(|item| item.drag_source_path().map(Path::to_path_buf))
                .collect::<Vec<_>>(),
            held_items
        );
        assert_eq!(app.selected, held_selected);
        assert_eq!(app.checked, held_checked);
        assert_eq!(app.grid_scroll.offset(), held_scroll);
        assert_eq!(app.current_folder.as_deref(), Some(physical.as_path()));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn failed_independent_scan_keeps_collection_root_surface_and_items_atomic() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.png");
        std::fs::write(&source, b"source").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(source, CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let held_generation = app.items_generation;
        let held_address = app.address.clone();
        let held_source = app.items[0].drag_source_path().unwrap().to_path_buf();

        // §6.3(1): admission succeeds without synchronous I/O; the missing path
        // fails only when the worker completes, leaving the installed root intact.
        assert!(matches!(
            app.load_folder_with_scan_owned_outcome(
                temp.path().join("missing"),
                None,
                crate::app::OpenRequestOwner::Navigation,
                crate::app::StartupListIntent::ExplicitList,
            ),
            crate::app::FolderOpenOutcome::Classifying
        ));
        app.finish_direct_navigation_scan_for_test();
        assert!(app.fs_feedback_toast.as_ref().is_some_and(|(text, _, _)| {
            text.contains("フォルダを読み取れませんでした")
        }));
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(identity)
                if identity.collection_id == snapshot.collection_id()
        ));
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::Root
        ));
        assert_eq!(app.items_generation, held_generation);
        assert_eq!(app.address, held_address);
        assert_eq!(
            app.items[0].drag_source_path().map(Path::to_path_buf),
            Some(held_source)
        );
        assert!(app.current_folder.is_none());
        app.shutdown_collection_runtime_for_exit();
    }

    fn collection_jump_request(
        app: &App,
        source: &Path,
    ) -> crate::ui_dialogs::context_menu::JumpToFolderRequest {
        use crate::ui_dialogs::context_menu::{
            JumpToFolderDestination, JumpToFolderRequest, JumpToFolderSelection,
        };
        JumpToFolderRequest {
            destination: JumpToFolderDestination::PhysicalDirectory(
                source.parent().unwrap().to_path_buf(),
            ),
            selection: JumpToFolderSelection::ExactPath(source.to_path_buf()),
            origin: Some(
                app.collection_grid_physical_load_owner(0, source)
                    .expect("mounted collection source"),
            ),
        }
    }

    #[test]
    fn collection_location_jump_preserves_root_until_success_and_selects_exact_source() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("source-folder");
        std::fs::create_dir(&parent).unwrap();
        let source = parent.join("image.png");
        std::fs::write(&source, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(source.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let sibling = super::super::QuickFolderSlotId::B;
        let sibling_history = vec![super::super::FolderNavHistoryTarget::Path(
            temp.path().join("sibling-location"),
        )];
        app.quick_folder_workspaces[sibling.index()]
            .history
            .back_stack = sibling_history.iter().cloned().map(Into::into).collect();
        app.selected = Some(0);
        app.grid_scroll.set_position(107.0);
        let generation = app.items_generation;
        let address = app.address.clone();
        let request = collection_jump_request(&app, &source);
        assert!(app.begin_context_jump_to_folder(request).is_none());
        assert!(app.context_folder_jump_pending());
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.selected, Some(0));
        assert_eq!(app.grid_scroll.offset(), 107.0);
        assert_eq!(app.address, address);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));

        let pending = app.folder_pane_open_pending.as_ref().unwrap();
        assert!(matches!(
            pending.purpose,
            super::super::FolderOpenScanPurpose::JumpToPhysicalFolder { .. }
        ));
        app.cancel_folder_pane_open(crate::app::PaneOpenRestoreExit::Abandoned);
        assert!(app.folder_pane_open_pending.is_none());
        assert_eq!(
            app.items_generation, generation,
            "cancellation keeps the source root"
        );

        let request = collection_jump_request(&app, &source);
        assert!(app.begin_context_jump_to_folder(request.clone()).is_none());
        let replaced_cancel = Arc::clone(&app.folder_pane_open_pending.as_ref().unwrap().cancel);
        assert!(app.begin_context_jump_to_folder(request.clone()).is_none());
        assert!(replaced_cancel.load(Ordering::Relaxed));
        assert_eq!(app.items_generation, generation);
        let pending = app.folder_pane_open_pending.take().unwrap();
        pending.cancel.store(true, Ordering::Relaxed);
        let scan = super::super::folder_scan::scan_directory_with_settings(&parent, &app.settings)
            .unwrap();
        app.apply_jump_to_physical_folder_ready(
            parent.clone(),
            scan,
            request.selection,
            request.origin,
        );
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Folder
        ));
        assert_eq!(app.current_folder.as_deref(), Some(parent.as_path()));
        assert!(app.selected.is_some_and(|index| {
            app.items[index]
                .drag_source_path()
                .is_some_and(|path| crate::folder_tree::path_eq(path, &source))
        }));
        assert!(app.grid_scroll.reveal_requested());
        assert!(matches!(
            app.folder_history_back_target(),
            Some(super::super::FolderNavHistoryTarget::Collection(restore))
                if restore.identity.collection_id == snapshot.collection_id()
        ));
        assert_eq!(
            app.quick_folder_workspaces[sibling.index()]
                .history
                .back_stack,
            sibling_history
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_location_jump_rejects_stale_revision_items_and_context() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("image.png");
        std::fs::write(&source, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(source.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let request = collection_jump_request(&app, &source);
        let held_generation = app.items_generation;
        let origin = request.origin.clone().unwrap();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .wanted_revision += 1;
        assert!(app.begin_context_jump_to_folder(request.clone()).is_none());
        assert!(app.folder_pane_open_pending.is_none());
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .is_some_and(|toast| { toast.0.contains("もう一度選択してください") })
        );
        let scan =
            super::super::folder_scan::scan_directory_with_settings(temp.path(), &app.settings)
                .unwrap();
        app.apply_jump_to_physical_folder_ready(
            temp.path().to_path_buf(),
            scan,
            request.selection.clone(),
            Some(origin.clone()),
        );
        assert_eq!(app.items_generation, held_generation);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));

        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .wanted_revision = origin.wanted_revision;
        app.items_generation += 1;
        let scan =
            super::super::folder_scan::scan_directory_with_settings(temp.path(), &app.settings)
                .unwrap();
        app.apply_jump_to_physical_folder_ready(
            temp.path().to_path_buf(),
            scan,
            request.selection.clone(),
            Some(origin.clone()),
        );
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));

        app.items_generation = held_generation;
        let mut wrong_context = origin;
        wrong_context.stamp.context_id = ViewerContextId::for_test(999);
        let scan =
            super::super::folder_scan::scan_directory_with_settings(temp.path(), &app.settings)
                .unwrap();
        app.apply_jump_to_physical_folder_ready(
            temp.path().to_path_buf(),
            scan,
            request.selection,
            Some(wrong_context),
        );
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    fn origin1345_poll_missing_collection_scan(app: &mut App) {
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let ready = loop {
            assert!(
                std::time::Instant::now() < deadline,
                "missing origin scan stalled"
            );
            if let Some(ready) = app.poll_folder_pane_open(&ctx) {
                break ready;
            }
            std::thread::yield_now();
        };
        assert!(app.resolve_main_folder_open_ready(&ctx, ready).is_none());
    }

    fn origin1345_finish_missing_collection_scan(app: &mut App) {
        let pending = app.folder_pane_open_pending.take().unwrap();
        let result = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap();
        pending.cancel.store(true, Ordering::Relaxed);
        let ready = super::super::FolderPaneOpenReady {
            navigation: pending.navigation,
            epub_restore: pending.epub_restore,
            path: pending.path,
            purpose: pending.purpose,
            scan: result.scan,
        };
        #[cfg(windows)]
        assert!(
            app.resolve_main_folder_open_ready(&egui::Context::default(), ready)
                .is_none()
        );
        #[cfg(not(windows))]
        assert!(app.consume_missing_origin_scan(&ready.path, &ready.purpose, &ready.scan));
    }

    #[test]
    fn origin1345_collection_missing_probe_reports_modal_interruption_without_navigation() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing.png");
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(missing.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let request = collection_jump_request(&app, &missing);
        assert!(app.begin_context_jump_to_folder(request).is_none());
        let before = (
            app.current_folder.clone(),
            app.items_generation,
            app.selected,
            app.folder_nav_history_snapshot(),
        );
        app.show_operation_customize = true;
        origin1345_finish_missing_collection_scan(&mut app);
        assert!(app.origin_missing_prompt.is_none());
        assert_eq!(
            app.fs_feedback_toast.as_ref().unwrap().0,
            super::super::book_origin_jump::ORIGIN_JUMP_INTERRUPTED_MESSAGE
        );
        assert_eq!(
            (
                app.current_folder.clone(),
                app.items_generation,
                app.selected,
                app.folder_nav_history_snapshot()
            ),
            before
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn origin1345_collection_stale_missing_request_keeps_root_without_dialog() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing.png");
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(missing.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let request = collection_jump_request(&app, &missing);
        assert!(app.begin_context_jump_to_folder(request).is_none());
        app.items_generation += 1;
        let generation = app.items_generation;
        origin1345_finish_missing_collection_scan(&mut app);
        assert!(app.origin_missing_prompt.is_none());
        assert_eq!(app.items_generation, generation);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .is_some_and(|toast| { toast.0.contains("もう一度選択してください") })
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn origin1345_collection_missing_reply_after_surface_switch_is_silently_discarded() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing.png");
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(missing.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let request = collection_jump_request(&app, &missing);
        assert!(app.begin_context_jump_to_folder(request).is_none());
        let pending = app.folder_pane_open_pending.take().unwrap();
        let result = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap();
        pending.cancel.store(true, Ordering::Relaxed);
        let ready = super::super::FolderPaneOpenReady {
            navigation: pending.navigation,
            epub_restore: pending.epub_restore,
            path: pending.path,
            purpose: pending.purpose,
            scan: result.scan,
        };

        // Preserve the outstanding worker reply while another list takes ownership.
        // A late reply must neither describe nor replace this new surface.
        let replacement = temp.path().join("replacement-folder");
        app.top_level_grid_view
            .replace_surface(TopLevelGridSurface::Folder);
        app.current_folder = Some(replacement.clone());
        app.install_new_items(Vec::new(), Vec::new());
        app.fs_feedback_toast = None;
        let generation = app.items_generation;
        let surface_generation = app.top_level_grid_view.generation();
        #[cfg(windows)]
        assert!(
            app.resolve_main_folder_open_ready(&egui::Context::default(), ready)
                .is_none()
        );
        #[cfg(not(windows))]
        assert!(app.consume_missing_origin_scan(&ready.path, &ready.purpose, &ready.scan));
        assert!(app.origin_missing_prompt.is_none());
        assert!(app.fs_feedback_toast.is_none());
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.top_level_grid_view.generation(), surface_generation);
        assert_eq!(app.current_folder, Some(replacement));
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Folder
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn collection_location_jump_scan_failure_keeps_root_and_missing_leaf_reports_exact_miss() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("image.png");
        std::fs::write(&source, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(source.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let generation = app.items_generation;
        let request = collection_jump_request(&app, &source);
        assert!(app.begin_context_jump_to_folder(request).is_none());
        let pending = app.folder_pane_open_pending.take().unwrap();
        pending.cancel.store(true, Ordering::Relaxed);
        let ready = super::super::FolderPaneOpenReady {
            navigation: pending.navigation,
            epub_restore: None,
            path: pending.path,
            scan: Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "denied",
            )),
            purpose: pending.purpose,
        };
        assert!(
            app.resolve_main_folder_open_ready(&egui::Context::default(), ready)
                .is_none()
        );
        assert_eq!(app.items_generation, generation);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));

        let request = collection_jump_request(&app, &source);
        std::fs::remove_file(&source).unwrap();
        assert!(app.begin_context_jump_to_folder(request).is_none());
        origin1345_poll_missing_collection_scan(&mut app);
        assert_eq!(app.items_generation, generation);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));
        let prompt = app.origin_missing_prompt.as_ref().unwrap();
        assert_eq!(prompt.path, source);
        assert!(prompt.parent_exists);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn missing_placeholder_location_jump_uses_registered_exact_path_without_physical_capability() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("source-folder");
        std::fs::create_dir(&parent).unwrap();
        let missing = parent.join("missing.png");
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(missing.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        assert!(matches!(
            &app.items[0],
            GridItem::CollectionPlaceholder { path, .. }
                if crate::folder_tree::path_eq(path, &missing)
        ));
        assert!(app.items[0].drag_source_path().is_none());

        let request = collection_jump_request(&app, &missing);
        assert!(app.begin_context_jump_to_folder(request.clone()).is_none());
        assert!(app.context_folder_jump_pending());
        #[cfg(windows)]
        origin1345_poll_missing_collection_scan(&mut app);
        #[cfg(not(windows))]
        origin1345_finish_missing_collection_scan(&mut app);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));
        assert!(app.current_folder.is_none());
        let prompt = app.origin_missing_prompt.as_ref().unwrap();
        assert_eq!(prompt.path, missing);
        assert!(prompt.parent_exists);
        assert_eq!(
            prompt.kind,
            crate::ui_dialogs::origin_missing::OriginMissingKind::Collection
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_location_jump_rejected_by_restore_keeps_root_and_notifies_origin() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().join("source-folder");
        std::fs::create_dir(&parent).unwrap();
        let source = parent.join("image.png");
        std::fs::write(&source, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(source.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let held_generation = app.items_generation;
        let held_address = app.address.clone();
        let request = collection_jump_request(&app, &source);
        assert!(app.begin_context_jump_to_folder(request.clone()).is_none());
        let pending = app.folder_pane_open_pending.take().unwrap();
        pending.cancel.store(true, Ordering::Relaxed);
        let scan = super::super::folder_scan::scan_directory_with_settings(&parent, &app.settings)
            .unwrap();

        // The restore began after the parent scan. The completed scan must be discarded without
        // replacing the source Collection root, and the reason belongs to that origin context.
        app.activate_sidecar_restore_modal_for_test(parent.clone());
        app.apply_jump_to_physical_folder_ready(
            parent.clone(),
            scan,
            request.selection.clone(),
            request.origin.clone(),
        );
        assert_eq!(app.items_generation, held_generation);
        assert_eq!(app.address, held_address);
        assert!(app.current_folder.is_none());
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));
        assert!(app.fs_feedback_toast.as_ref().is_some_and(|toast| {
            toast.0.contains("サイドカー復元中") && toast.0.contains("もう一度選択")
        }));

        // The same rejection at admission also leaves no hidden scan to replay later.
        assert!(app.begin_context_jump_to_folder(request).is_none());
        assert!(app.folder_pane_open_pending.is_none());
        app.sidecar_restore = None;
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn normal_folder_rescan_preserves_menu_on_identical_content_and_retires_it_on_change() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("a.png"), b"a").unwrap();
        let mut app = crate::app::setup_app_for_test();
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        let initial =
            super::super::folder_scan::scan_directory_with_settings(&folder, &app.settings)
                .unwrap();
        app.load_folder_with_scan(folder.clone(), Some(initial));
        poll_until(&mut app, "normal folder hydration did not finish", |_| true);
        let generation = app.items_generation;
        let menu_owner = app.capture_grid_context_menu_owner(0);
        app.context_menu_idx = Some(menu_owner);

        let unchanged =
            super::super::folder_scan::scan_directory_with_settings(&folder, &app.settings)
                .unwrap();
        let signature = super::super::folder_scan::signature_from_scan(&unchanged);
        app.apply_external_rescan(
            folder.clone(),
            std::time::SystemTime::now(),
            unchanged,
            signature,
        );
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.context_menu_idx, Some(menu_owner));

        std::fs::write(folder.join("b.png"), b"b").unwrap();
        let changed =
            super::super::folder_scan::scan_directory_with_settings(&folder, &app.settings)
                .unwrap();
        let signature = super::super::folder_scan::signature_from_scan(&changed);
        app.apply_external_rescan(folder, std::time::SystemTime::now(), changed, signature);
        assert_ne!(app.items_generation, generation);
        assert!(app.context_menu_idx.is_none());
    }

    #[test]
    fn grid_menu_owner_rejects_replaced_items_and_collection_install_preserves_sibling_menu() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = crate::app::setup_app_for_test();
        let current = app.capture_grid_context_menu_owner(0);
        app.context_menu_idx = Some(current);
        app.install_collection_grid_items(Vec::new(), Vec::new(), None, None);
        assert!(app.context_menu_idx.is_none());

        let current = app.capture_grid_context_menu_owner(0);
        let sibling = crate::ui_dialogs::context_menu::GridContextMenuOwner {
            context_id: ViewerContextId::for_test(current.context_id.serial() + 100),
            ..current
        };
        app.context_menu_idx = Some(sibling);
        app.install_collection_grid_items(Vec::new(), Vec::new(), None, None);
        assert_eq!(app.context_menu_idx, Some(sibling));

        app.context_menu_idx = Some(current);
        assert!(app.show_context_menu(&egui::Context::default()).is_none());
        assert!(app.context_menu_idx.is_none());
    }

    #[test]
    fn saved_epub_sibling_pdf_keeps_collection_root_owner() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let epub = temp.path().join("book.epub");
        let pdf = epub.with_extension("pdf");
        std::fs::write(&epub, b"epub").unwrap();
        std::fs::write(&pdf, b"%PDF-1.4").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(epub.clone(), CollectionResolvedKind::Pdf)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let mut owner = app.collection_grid_physical_load_owner(0, &epub).unwrap();
        owner.target_path = pdf.clone();
        assert!(app.collection_grid_physical_load_owner_is_current(&owner, &pdf));
        assert!(!app.collection_grid_physical_load_owner_is_current(
            &owner,
            &temp.path().join("other.pdf")
        ));
        assert!(app.commit_collection_grid_physical_load(&owner, &pdf));
        assert!(
            matches!(&app.top_level_grid_view.collection_session().unwrap().position,
            CollectionGridPosition::PhysicalSource { path, .. } if crate::folder_tree::path_eq(path, &epub))
        );
        app.shutdown_collection_runtime_for_exit();
    }

    fn thumbnail_request_keys(app: &App) -> std::collections::HashSet<String> {
        app.items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let (mtime, size) = app.image_metas[index].unwrap_or_default();
                let mut request = super::super::make_load_request(
                    item,
                    index,
                    mtime,
                    size,
                    false,
                    None,
                    Some(app.settings.folder_thumb_sort),
                    app.settings.folder_thumb_depth,
                    &app.folder_pin_map,
                    &app.converted_archive_cache_paths,
                    None,
                    app.current_folder.as_deref(),
                    app.folder_thumb_pin_db.as_deref(),
                    app.video_pin_db.as_ref(),
                    app.use_full_path_cache_keys(),
                )
                .expect("thumbnail request");
                app.attach_viewer_thumbnail_context(&mut request);
                if matches!(
                    app.thumb_storage_scope(),
                    super::super::ThumbStorageScope::SingleFolder { .. }
                ) {
                    assert!(
                        matches!(
                            request.catalog_target,
                            crate::thumb_loader::RequestCatalog::Fixed { .. }
                        ),
                        "ordinary and Collection PhysicalSource requests stay Fixed"
                    );
                }
                crate::thumb_loader::cache_key_for_request(&request)
                    .unwrap()
                    .into_owned()
            })
            .collect()
    }

    fn physical_folder_thumbnail_keys(
        app: &mut App,
        folder: &Path,
    ) -> (
        std::collections::HashSet<String>,
        std::collections::HashSet<String>,
    ) {
        let scan =
            super::super::folder_scan::scan_directory_with_settings(folder, &app.settings).unwrap();
        let now = Instant::now();
        let auto_fullscreen = app.pending_auto_fs_open;
        let display_policy =
            crate::app::external_open::ViewerOpenDisplayPolicy::preferences(&app.settings);
        let prepared = app.prepare_scanned_folder_listing_with_cache_keys(
            folder.to_path_buf(),
            scan,
            super::super::FolderListingMetrics {
                seq: 0,
                started: now,
                scan_started: now,
                pre_scanned: true,
                path_display: folder.display().to_string(),
            },
            crate::app::StartupListIntent::ExplicitList,
            app.use_full_path_cache_keys(),
            app.top_level_grid_view.surface().clone(),
            auto_fullscreen,
            display_policy,
        );
        (thumbnail_request_keys(app), prepared.existing_keys)
    }

    fn load_thumbnail_test_folder(
        app: &mut App,
        folder: &Path,
        owner: super::super::OpenRequestOwner,
    ) {
        let scan =
            super::super::folder_scan::scan_directory_with_settings(folder, &app.settings).unwrap();
        assert!(app.load_folder_with_scan_owned(
            folder.to_path_buf(),
            Some(scan),
            owner,
            crate::app::StartupListIntent::ExplicitList,
        ));
        poll_until(app, "physical thumbnail hydration did not finish", |_| true);
    }

    fn assert_collection_physical_thumbnail_cache(normal_first: bool, compare_keys: bool) {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("album");
        std::fs::create_dir(&folder).unwrap();
        // Invalid image payloads keep background decoders from producing replacement rows.
        std::fs::write(folder.join("page.png"), b"image").unwrap();
        write_single_page_zip(&folder.join("book.zip"));
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(folder.clone(), CollectionResolvedKind::Folder)]);
        let open = |app: &mut App, collection: bool| {
            let owner = if collection {
                app.open_collection_grid(snapshot.collection_id(), None);
                wait_for_grid(app, snapshot.collection_id());
                assert!(app.use_full_path_cache_keys(), "root keeps full-path keys");
                assert_eq!(
                    app.thumb_storage_scope(),
                    super::super::ThumbStorageScope::CollectionRoot
                );
                super::super::OpenRequestOwner::CollectionGridPhysical(
                    app.collection_grid_physical_load_owner(0, &folder).unwrap(),
                )
            } else {
                super::super::OpenRequestOwner::Navigation
            };
            load_thumbnail_test_folder(app, &folder, owner);
            assert_eq!(
                app.thumb_storage_scope(),
                super::super::ThumbStorageScope::SingleFolder {
                    full_path_keys: false
                }
            );
            assert_eq!(
                matches!(
                    app.top_level_grid_view.surface(),
                    TopLevelGridSurface::Collection(_)
                ),
                collection
            );
        };
        open(&mut app, !normal_first);
        let before = physical_folder_thumbnail_keys(&mut app, &folder);
        assert_eq!(before.0.len(), 2);
        assert!(before.0.is_subset(&before.1));
        let catalog = app.get_or_open_catalog(&folder).unwrap();
        for key in &before.0 {
            catalog
                .save(
                    key,
                    1,
                    1,
                    1,
                    1,
                    None,
                    b"thumb",
                    &crate::cover_identity::CoverIdentity::Legacy,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap();
        }
        catalog
            .save(
                "removed.png",
                1,
                1,
                1,
                1,
                None,
                b"removed",
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        open(&mut app, normal_first);
        let after = physical_folder_thumbnail_keys(&mut app, &folder);
        if compare_keys {
            assert_eq!(
                before, after,
                "ordinary and collection physical request/prune keys must agree"
            );
        }
        // The production load above must run start_loading_items/delete_missing on this DB.
        let retained = catalog.load_all().unwrap();
        assert!(
            !retained.contains_key("removed.png"),
            "production prune must have run"
        );
        assert!(
            before.0.iter().all(|key| retained.contains_key(key)),
            "switching routes deleted saved thumbnail rows: saved={:?}, retained={:?}",
            before.0,
            retained.keys().collect::<Vec<_>>()
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_physical_thumbnail_keys_match_ordinary_folder() {
        assert_collection_physical_thumbnail_cache(true, true);
    }

    #[test]
    fn collection_physical_load_preserves_ordinary_thumbnail_rows() {
        assert_collection_physical_thumbnail_cache(true, false);
    }

    #[test]
    fn ordinary_load_preserves_collection_physical_thumbnail_rows() {
        assert_collection_physical_thumbnail_cache(false, false);
    }

    fn assert_physical_thumbnail_rows(
        app: &mut App,
        folder: &Path,
        expected: &std::collections::HashSet<String>,
    ) {
        assert!(!app.use_full_path_cache_keys());
        let (requests, existing) = physical_folder_thumbnail_keys(app, folder);
        assert_eq!(&requests, expected);
        assert!(requests.is_subset(&existing));
        for item in &app.items {
            if let GridItem::Image(path) = item {
                let (catalog, key) = app.details_catalog_lookup_for_item(item);
                assert_eq!(catalog.as_deref(), Some(folder));
                assert_eq!(
                    key.as_deref(),
                    path.file_name().and_then(|name| name.to_str())
                );
            }
        }
        let retained = app.get_or_open_catalog(folder).unwrap().load_all().unwrap();
        assert!(
            expected.iter().all(|key| retained.contains_key(key)),
            "physical rows lost: {expected:?}"
        );
    }

    #[test]
    fn collection_physical_history_and_outer_navigation_share_thumbnail_keys() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("album");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("page.png"), b"page").unwrap();
        write_single_page_zip(&folder.join("book.zip"));
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.active_quick_folder_slot = None;
        load_thumbnail_test_folder(
            &mut app,
            &folder,
            super::super::OpenRequestOwner::Navigation,
        );
        let expected = thumbnail_request_keys(&app);
        let catalog = app.get_or_open_catalog(&folder).unwrap();
        for key in &expected {
            catalog
                .save(
                    key,
                    1,
                    1,
                    1,
                    1,
                    None,
                    b"thumb",
                    &crate::cover_identity::CoverIdentity::Legacy,
                    crate::cover_auto_material::AutoMaterial::NotAutomatic,
                )
                .unwrap();
        }
        let legacy_key = super::super::image_full_path_cache_key(&folder.join("page.png"));
        catalog
            .save(
                &legacy_key,
                1,
                1,
                1,
                1,
                None,
                b"legacy",
                &crate::cover_identity::CoverIdentity::Legacy,
                crate::cover_auto_material::AutoMaterial::NotAutomatic,
            )
            .unwrap();
        let snapshot =
            collection_with_sources(&client, &[(folder.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let owner = app.collection_grid_physical_load_owner(0, &folder).unwrap();
        load_thumbnail_test_folder(
            &mut app,
            &folder,
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
        );
        assert_physical_thumbnail_rows(&mut app, &folder, &expected);
        assert!(
            !catalog.load_all().unwrap().contains_key(&legacy_key),
            "obsolete full-path row is pruned without migration"
        );

        replay_real_history(&mut app, true, None, None);
        assert!(app.use_full_path_cache_keys());
        assert!(app.current_color_catalog.is_none());
        let root_request = collection_pin_request(&app, 0);
        assert!(
            crate::thumb_loader::cache_key_for_request(&root_request)
                .unwrap()
                .contains(folder.to_string_lossy().as_ref())
        );
        replay_real_history(&mut app, false, Some(&folder), None);
        assert_physical_thumbnail_rows(&mut app, &folder, &expected);
        replay_real_history(&mut app, true, None, None);

        // The native Ctrl+down outer-grid entry uses its own prepared physical adopter.
        app.selected = None;
        let ctx = egui::Context::default();
        assert!(app.start_collection_outer_grid_navigation(&ctx, true));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.poll_collection_ui(&ctx);
            app.poll_collection_navigation(&ctx);
            app.poll_collection_history_transition(&ctx);
            app.poll_sidecar_restore(&ctx);
            if app.current_folder.as_deref() == Some(folder.as_path())
                && !app.top_level_grid_view.collection_navigation_pending()
                && !app.sidecar_restore_active()
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "outer navigation did not install physical folder"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_physical_thumbnail_rows(&mut app, &folder, &expected);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_physical_archive_pages_share_ordinary_thumbnail_keys() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for pdf in [false, true] {
            for descendant in [false, true] {
                let temp = tempfile::tempdir().unwrap();
                let folder = temp.path().join("album");
                std::fs::create_dir(&folder).unwrap();
                let book = folder.join(if pdf { "book.pdf" } else { "book.zip" });
                let pages: Option<crate::pdf_loader::PdfEnumerateResult> = if pdf {
                    write_two_page_history_pdf(&book);
                    Some(read_real_pdf_pages_for_history(&book).into())
                } else {
                    write_single_page_zip(&book);
                    None
                };
                let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
                app.active_quick_folder_slot = None;
                assert!(app.load_folder_with_scan_owned(
                    book.clone(),
                    None,
                    super::super::OpenRequestOwner::Navigation,
                    crate::app::StartupListIntent::ExplicitList
                ));
                poll_real_history_load(&mut app, Some(&book), pages.as_ref());
                let expected = thumbnail_request_keys(&app);
                assert_eq!(
                    expected,
                    if pdf {
                        [
                            crate::grid_item::pdf_page_cache_key(0),
                            crate::grid_item::pdf_page_cache_key(1),
                        ]
                        .into_iter()
                        .collect()
                    } else {
                        ["page.jpg".to_owned()].into_iter().collect()
                    }
                );
                let snapshot = collection_with_sources(
                    &client,
                    &[(
                        if descendant {
                            folder.clone()
                        } else {
                            book.clone()
                        },
                        if descendant {
                            CollectionResolvedKind::Folder
                        } else if pdf {
                            CollectionResolvedKind::Pdf
                        } else {
                            CollectionResolvedKind::Zip
                        },
                    )],
                );
                app.open_collection_grid(snapshot.collection_id(), None);
                wait_for_grid(&mut app, snapshot.collection_id());
                if descendant {
                    let owner = app.collection_grid_physical_load_owner(0, &folder).unwrap();
                    load_thumbnail_test_folder(
                        &mut app,
                        &folder,
                        super::super::OpenRequestOwner::CollectionGridPhysical(owner),
                    );
                }
                let index = app
                    .items
                    .iter()
                    .position(|item| item.drag_source_path() == Some(book.as_path()))
                    .unwrap();
                let owner = if descendant {
                    // Cover the archive continuation carrying the Collection return owner too.
                    let owner = app.collection_grid_source_open_owner(index, &book).unwrap();
                    super::super::OpenRequestOwner::MainGridArchive(
                        super::super::MainGridArchiveTransitionIntent {
                            source_path: book.clone(),
                            reading_history_return_from: None,
                            suppress_rating_filter: false,
                            suppress_facet_filter: false,
                            smart_folder_owner: super::super::SmartGridArchiveOwner::None,
                            rating_grid_owner: None,
                            collection_grid_owner: Some(owner),
                        },
                    )
                } else {
                    super::super::OpenRequestOwner::CollectionGridPhysical(
                        app.collection_grid_physical_load_owner(index, &book)
                            .unwrap(),
                    )
                };
                assert!(app.load_folder_with_scan_owned(
                    book.clone(),
                    None,
                    owner,
                    crate::app::StartupListIntent::ExplicitList
                ));
                poll_real_history_load(&mut app, Some(&book), pages.as_ref());
                assert!(!app.use_full_path_cache_keys());
                assert_eq!(thumbnail_request_keys(&app), expected);
                for item in &app.items {
                    let (catalog, key) = app.details_catalog_lookup_for_item(item);
                    assert_eq!(catalog.as_deref(), Some(book.as_path()));
                    assert!(expected.contains(&key.unwrap()));
                }
                app.shutdown_collection_runtime_for_exit();
            }
        }
    }

    #[test]
    fn collection_physical_stack_and_expansion_use_destination_key_policy() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("album");
        let nested = folder.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        for path in [
            folder.join("scan_001.jpg"),
            folder.join("scan_002.jpg"),
            folder.join("other_001.jpg"),
            folder.join("other_002.jpg"),
            nested.join("scan_001.jpg"),
            nested.join("scan_002.jpg"),
            nested.join("other_001.jpg"),
            nested.join("other_002.jpg"),
        ] {
            std::fs::write(path, b"page").unwrap();
        }
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(folder.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let owner = app.collection_grid_physical_load_owner(0, &folder).unwrap();
        load_thumbnail_test_folder(
            &mut app,
            &folder,
            super::super::OpenRequestOwner::CollectionGridPhysical(owner),
        );
        app.settings.stack_script_enabled = false;
        let ctx = egui::Context::default();
        app.toggle_stack_mode();
        let settle = |app: &mut App| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                app.settle_open_path_classification_for_test();
                app.poll_collection_history_transition(&ctx);
                app.poll_sidecar_restore(&ctx);
                app.poll_subfolder_expansion(&ctx);
                app.poll_stack_script(&ctx);
                if !app.sidecar_restore_active()
                    && app
                        .top_level_grid_view
                        .history_navigation_transition()
                        .is_none()
                    && !app.subfolder_expansion_busy()
                    && app.stack_script_pending.is_none()
                {
                    break;
                }
                assert!(Instant::now() < deadline, "stack/expansion did not settle");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        settle(&mut app);
        assert!(!app.use_full_path_cache_keys());
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));
        assert!(
            app.items
                .iter()
                .any(|item| matches!(item, GridItem::Stack { .. }))
        );
        assert!(
            thumbnail_request_keys(&app)
                .iter()
                .any(|key| key == "scan_001.jpg")
        );
        app.toggle_stack_mode();
        settle(&mut app);
        app.settings.auto_fullscreen_image_folders = false;
        app.toggle_subfolder_expansion_view();
        settle(&mut app);
        assert!(app.items_are_subfolder_expansion_view);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::SubfolderExpansion
        ));
        assert_eq!(
            app.current_folder,
            Some(super::super::subfolder_expansion_synthetic_path())
        );
        assert!(app.use_full_path_cache_keys());
        assert!(
            thumbnail_request_keys(&app).contains(&super::super::image_full_path_cache_key(
                &nested.join("scan_001.jpg")
            ))
        );
        app.toggle_stack_mode();
        settle(&mut app);
        assert!(app.use_full_path_cache_keys());
        assert!(
            app.items
                .iter()
                .any(|item| matches!(item, GridItem::Stack { .. }))
        );
        assert!(
            thumbnail_request_keys(&app)
                .iter()
                .all(|key| key.starts_with("imgthumb:"))
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_thumbnail_key_policy_is_owned_by_each_viewer_context() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("album");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("page.png"), b"page").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(folder.clone(), CollectionResolvedKind::Folder)]);
        load_thumbnail_test_folder(
            &mut app,
            &folder,
            super::super::OpenRequestOwner::Navigation,
        );
        let main_keys = thumbnail_request_keys(&app);
        let generation = app.items_generation;
        let window = app.build_window_context_for_test(1731, |_| {});
        app.with_viewer_context(window, |app| {
            app.open_collection_grid(snapshot.collection_id(), None);
            wait_for_grid(app, snapshot.collection_id());
            assert!(app.use_full_path_cache_keys());
        })
        .unwrap();
        assert!(!app.use_full_path_cache_keys());
        assert_eq!(app.items_generation, generation);
        app.with_viewer_context(window, |app| {
            let owner = app.collection_grid_physical_load_owner(0, &folder).unwrap();
            load_thumbnail_test_folder(
                app,
                &folder,
                super::super::OpenRequestOwner::CollectionGridPhysical(owner),
            );
            assert!(!app.use_full_path_cache_keys());
            assert_eq!(thumbnail_request_keys(app), main_keys);
        })
        .unwrap();
        assert!(!app.use_full_path_cache_keys());
        assert_eq!(app.items_generation, generation);
        assert_eq!(thumbnail_request_keys(&app), main_keys);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn root_load_owner_stales_on_wanted_revision_but_physical_continuation_does_not() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("book");
        let nested = root.join("nested");
        let deeper = nested.join("deeper");
        std::fs::create_dir_all(&deeper).unwrap();
        std::fs::write(root.join("page.png"), b"page").unwrap();
        std::fs::write(root.join("same.jpg"), b"root same").unwrap();
        std::fs::write(nested.join("nested.png"), b"nested").unwrap();
        std::fs::write(deeper.join("deep.png"), b"deep").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        // This test exercises two immediate accepted loads. A sidecar restore deliberately blocks
        // sibling loads until its continuation finishes, which is an orthogonal lifecycle.
        app.settings.sidecar_backup_enabled = false;
        app.settings.tag_sidecar_backup_enabled = false;
        let snapshot =
            collection_with_sources(&client, &[(root.clone(), CollectionResolvedKind::Folder)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());

        let stale_root = app
            .collection_grid_physical_load_owner(0, &root)
            .expect("root owner");
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .wanted_revision += 1;
        assert!(!app.collection_grid_physical_load_owner_is_current(&stale_root, &root));
        let scan =
            super::super::folder_scan::scan_directory_with_settings(&root, &app.settings).unwrap();
        assert!(!app.load_folder_with_scan_owned(
            root.clone(),
            Some(scan),
            crate::app::OpenRequestOwner::CollectionGridPhysical(stale_root.clone()),
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::Root
        ));
        assert!(app.current_folder.is_none());
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .wanted_revision = stale_root.wanted_revision;

        let scan =
            super::super::folder_scan::scan_directory_with_settings(&root, &app.settings).unwrap();
        assert!(app.load_folder_with_scan_owned(
            root.clone(),
            Some(scan),
            crate::app::OpenRequestOwner::CollectionGridPhysical(stale_root),
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::PhysicalSource { .. }
        ));

        // One physical folder has one inventory, regardless of its Collection return owner.
        assert!(!app.use_full_path_cache_keys());
        let (requested_keys, existing_keys) = physical_folder_thumbnail_keys(&mut app, &root);
        assert!(requested_keys.contains("same.jpg"));
        assert!(requested_keys.is_subset(&existing_keys));

        let renamed = recv(
            client
                .rename_collection(
                    snapshot.collection_id(),
                    snapshot.revision(),
                    "newer".into(),
                )
                .expect("rename request"),
        );
        poll_until(&mut app, "physical child did not observe revision", |app| {
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| session.wanted_revision >= renamed.revision())
        });
        let nested_index = app
            .items
            .iter()
            .position(|item| matches!(item, GridItem::Folder(path) if path == &nested))
            .unwrap();
        let continuation = app
            .collection_grid_physical_load_owner(nested_index, &nested)
            .expect("physical continuation");
        assert!(app.collection_grid_physical_load_owner_is_current(&continuation, &nested));
        let scan = super::super::folder_scan::scan_directory_with_settings(&nested, &app.settings)
            .unwrap();
        assert!(app.load_folder_with_scan_owned(
            nested.clone(),
            Some(scan),
            crate::app::OpenRequestOwner::CollectionGridPhysical(continuation),
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert_eq!(app.current_folder.as_deref(), Some(nested.as_path()));
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Collection(_)
        ));
        assert!(!app.use_full_path_cache_keys());
        let (requested, existing) = physical_folder_thumbnail_keys(&mut app, &nested);
        assert!(requested.contains("nested.png"));
        assert!(requested.is_subset(&existing));
        poll_until(&mut app, "nested child hydration did not finish", |_| true);
        assert!(matches!(
            app.collection_grid_parent_nav(),
            Some(crate::ui_main::AddressBarNav::CollectionSource { .. })
        ));
        let reload_owner = app
            .collection_grid_physical_reload_owner(&nested)
            .expect("physical same-folder reload owner");
        let scan = super::super::folder_scan::scan_directory_with_settings(&nested, &app.settings)
            .unwrap();
        assert!(app.load_folder_with_scan_owned(
            nested.clone(),
            Some(scan),
            crate::app::OpenRequestOwner::CollectionGridPhysical(reload_owner),
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert_eq!(app.current_folder.as_deref(), Some(nested.as_path()));

        let deleted = recv(
            client
                .delete_collection(snapshot.collection_id(), renamed.revision())
                .expect("delete request"),
        );
        poll_until(&mut app, "physical child did not observe deletion", |app| {
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| {
                    session.observed_catalog_revision >= deleted.catalog_revision
                        && matches!(session.load, CollectionGridLoadState::Deleted { .. })
                })
        });
        let deeper_index = app
            .items
            .iter()
            .position(|item| matches!(item, GridItem::Folder(path) if path == &deeper))
            .unwrap();
        assert!(app.collection_grid_parent_nav().is_none());
        assert!(matches!(
            app.collection_grid_current_restore_snapshot(),
            Some(TopLevelGridRestore::Folder(path)) if crate::folder_tree::path_eq(&path, &nested)
        ));
        assert!(
            app.collection_grid_physical_load_owner(deeper_index, &deeper)
                .is_none(),
            "deleted collection cannot authorize another owned child open"
        );
        let scan = super::super::folder_scan::scan_directory_with_settings(&deeper, &app.settings)
            .unwrap();
        assert!(app.load_folder_with_scan_owned(
            deeper.clone(),
            Some(scan),
            crate::app::OpenRequestOwner::Navigation,
            crate::app::StartupListIntent::ExplicitList,
        ));
        assert_eq!(app.current_folder.as_deref(), Some(deeper.as_path()));
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Folder
        ));
        assert!(app.top_level_grid_view.collection_session().is_none());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_video_workers_use_generation_owned_full_path_sidecars_and_cancel_on_refresh() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let left = temp.path().join("left");
        let right = temp.path().join("right");
        let child_folder = temp.path().join("child-folder");
        let child_zip = temp.path().join("child.zip");
        let child_pdf = temp.path().join("child.pdf");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        std::fs::create_dir(&child_folder).unwrap();
        std::fs::write(&child_zip, b"zip fixture").unwrap();
        std::fs::write(&child_pdf, b"pdf fixture").unwrap();
        let left_video = left.join("same.mp4");
        let right_video = right.join("same.mp4");
        let left_image = left.join("same.jpg");
        let right_image = right.join("same.jpg");
        std::fs::write(&left_video, b"left video").unwrap();
        std::fs::write(&right_video, b"right video").unwrap();
        image::RgbImage::from_pixel(2, 2, image::Rgb([255, 0, 0]))
            .save(&left_image)
            .unwrap();
        image::RgbImage::from_pixel(2, 2, image::Rgb([0, 255, 0]))
            .save(&right_image)
            .unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.settings.skip_image_if_video_exists = true;
        app.settings.video_thumb_use_sidecar_image = true;
        let snapshot = collection_with_sources(
            &client,
            &[
                (left_video.clone(), CollectionResolvedKind::Video),
                (right_video.clone(), CollectionResolvedKind::Video),
                (child_folder.clone(), CollectionResolvedKind::Folder),
                (child_zip.clone(), CollectionResolvedKind::Zip),
                (child_pdf.clone(), CollectionResolvedKind::Pdf),
            ],
        );
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());

        assert!(app.use_full_path_cache_keys());
        assert_eq!(
            app.video_thumb_overrides
                .get(&crate::path_key::normalize_keep_drive(&left_video)),
            Some(&left_image)
        );
        assert_eq!(
            app.video_thumb_overrides
                .get(&crate::path_key::normalize_keep_drive(&right_video)),
            Some(&right_image)
        );
        assert!(!app.video_thumb_overrides.contains_key("same"));
        assert!(app.reload_queue.is_some() && app.heavy_io_queue.is_some());
        assert!(app.current_color_catalog.is_none());
        let old_video_cancel = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .video_worker_cancel
            .as_ref()
            .cloned()
            .expect("video worker cancel");
        let old_shared_pool_cancel = Arc::clone(&app.cancel_token);

        let renamed = recv(
            client
                .rename_collection(
                    snapshot.collection_id(),
                    snapshot.revision(),
                    "refreshed".into(),
                )
                .expect("rename request"),
        );
        poll_until(&mut app, "collection refresh did not install", |app| {
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| session.accepted_revision == renamed.revision())
        });
        assert!(old_video_cancel.load(Ordering::Acquire));
        assert!(
            !app.top_level_grid_view
                .collection_session()
                .unwrap()
                .video_worker_cancel
                .as_ref()
                .unwrap()
                .load(Ordering::Acquire)
        );
        assert!(old_shared_pool_cancel.load(Ordering::Acquire));

        for child in [&child_folder, &child_zip, &child_pdf] {
            let index = app
                .items
                .iter()
                .position(|item| item.drag_source_path() == Some(child.as_path()))
                .unwrap();
            let owner = app
                .collection_grid_physical_load_owner(index, child)
                .expect("root physical owner");
            let root_video_cancel = app
                .top_level_grid_view
                .collection_session()
                .and_then(|session| session.video_worker_cancel.as_ref())
                .cloned()
                .expect("root video worker");
            let physical_shared_pool_cancel = Arc::clone(&app.cancel_token);
            assert!(app.commit_collection_grid_physical_load(&owner, child));
            assert!(root_video_cancel.load(Ordering::Acquire));
            assert!(
                app.top_level_grid_view
                    .collection_session()
                    .unwrap()
                    .video_worker_cancel
                    .is_none()
            );
            assert!(
                !physical_shared_pool_cancel.load(Ordering::Acquire),
                "root Folder/ZIP/PDF transition must leave the bundle pool alive"
            );
            app.open_collection_grid(snapshot.collection_id(), None);
            wait_for_grid(&mut app, snapshot.collection_id());
        }

        let exit_video_cancel = app
            .top_level_grid_view
            .collection_session()
            .and_then(|session| session.video_worker_cancel.as_ref())
            .cloned()
            .expect("reopened root video worker");
        let exit_shared_pool_cancel = Arc::clone(&app.cancel_token);
        app.top_level_grid_view
            .replace_surface(TopLevelGridSurface::Search(
                super::super::top_level_grid_view::TopLevelSearchView::Global,
            ));
        assert!(exit_video_cancel.load(Ordering::Acquire));
        assert!(
            !exit_shared_pool_cancel.load(Ordering::Acquire),
            "collection session drop must not cancel the bundle-owned image/container pool"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn fullscreen_root_order_change_reports_viewer_deferred_until_close() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        use crate::collection_store::CollectionOrderMode;
        use crate::settings::SortOrder;

        let temp = tempfile::tempdir().unwrap();
        let sources = ["first.mp4", "second.mp4"]
            .into_iter()
            .map(|name| {
                let path = temp.path().join(name);
                std::fs::write(&path, b"video").unwrap();
                (path, CollectionResolvedKind::Video)
            })
            .collect::<Vec<_>>();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &sources);
        app.open_collection_grid(snapshot.collection_id(), None);
        assert_eq!(
            app.grid_sort_lock_reason(),
            Some(super::super::GridSortLockReason::CollectionLoading)
        );
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_eq!(app.grid_sort_lock_reason(), None);
        let original_generation = app.items_generation;
        app.fullscreen_idx = Some(0);

        let shuffled = recv(
            client
                .set_order(
                    snapshot.collection_id(),
                    snapshot.revision(),
                    CollectionOrderMode::Shuffle,
                    SortOrder::FileName,
                )
                .expect("set order request"),
        );
        poll_until(&mut app, "fullscreen missed Shuffle notice", |app| {
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| session.wanted_revision == shuffled.revision())
        });
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::RequestNeeded {
                installed: Some(_),
                ..
            }
        ));
        assert_eq!(app.items_generation, original_generation);
        let deferred = super::super::GridSortLockReason::CollectionViewerDeferred;
        assert_eq!(app.grid_sort_lock_reason(), Some(deferred));
        assert_eq!(deferred.short_label(), "反映待ち");
        assert!(
            deferred
                .tooltip()
                .contains("次の項目への移動が成功した場合")
        );

        // The label follows the current installed binding; a stale generation cannot claim
        // that the active viewer is what prevents an unrelated Grid refresh.
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .installed_items_generation = Some(original_generation + 1);
        assert_eq!(
            app.grid_sort_lock_reason(),
            Some(super::super::GridSortLockReason::CollectionLoading)
        );
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .installed_items_generation = Some(original_generation);

        app.fullscreen_idx = None;
        poll_until(
            &mut app,
            "Shuffle order did not install after closing viewer",
            |app| {
                matches!(
                    app.collection_grid_root_order(),
                    Some(Ok(root)) if root.mode == CollectionOrderMode::Shuffle
                        && root.content.expected_revision == shuffled.revision()
                )
            },
        );
        assert_eq!(app.grid_sort_lock_reason(), None);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn fullscreen_leaf_defers_refresh_and_delete_presentation_until_close() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("visible.png");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(image, CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        app.fullscreen_idx = Some(0);
        let held_source = app.items[0].drag_source_path().unwrap().to_path_buf();
        let held_generation = app.items_generation;

        let deleted = recv(
            client
                .delete_collection(snapshot.collection_id(), snapshot.revision())
                .expect("delete request"),
        );
        poll_until(
            &mut app,
            "fullscreen did not observe delete notice",
            |app| {
                app.top_level_grid_view
                    .collection_session()
                    .is_some_and(|session| {
                        session.observed_catalog_revision >= deleted.catalog_revision
                            && matches!(session.load, CollectionGridLoadState::Deleted { .. })
                    })
            },
        );
        assert!(matches!(
            app.items.as_slice(),
            [item] if item.drag_source_path().is_some_and(|path| path == held_source)
        ));
        assert_eq!(app.items_generation, held_generation);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(
            app.grid_sort_lock_reason(),
            Some(super::super::GridSortLockReason::CollectionDeleted)
        );

        app.fullscreen_idx = None;
        app.poll_collection_grid(&egui::Context::default());
        assert!(app.items.is_empty());
        assert_eq!(
            app.collection_grid_empty_message().as_deref(),
            Some("コレクションは削除されました")
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn deleting_another_collection_does_not_retire_current_grid() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let current_path = temp.path().join("current.png");
        let other_path = temp.path().join("other.png");
        std::fs::write(&current_path, b"current").unwrap();
        std::fs::write(&other_path, b"other").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let current =
            collection_with_sources(&client, &[(current_path, CollectionResolvedKind::Image)]);
        let other =
            collection_with_sources(&client, &[(other_path, CollectionResolvedKind::Image)]);
        app.open_collection_grid(current.collection_id(), None);
        wait_for_grid(&mut app, current.collection_id());
        let held_source = app.items[0].drag_source_path().unwrap().to_path_buf();
        let deleted = recv(
            client
                .delete_collection(other.collection_id(), other.revision())
                .expect("delete request"),
        );
        poll_until(&mut app, "catalog notice was not observed", |app| {
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| {
                    session.observed_catalog_revision >= deleted.catalog_revision
                })
        });
        assert!(matches!(
            app.items.as_slice(),
            [item] if item.drag_source_path().is_some_and(|path| path == held_source)
        ));
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Ready(_)
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn source_delete_during_prepare_cancels_and_keeps_installed_binding_for_reclassification() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("visible.png");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(image.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let installed = app
            .top_level_grid_view
            .collection_session()
            .and_then(|session| session.prepared().cloned())
            .unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let (_tx, rx) = std::sync::mpsc::sync_channel(1);
        let stamp = app.collection_grid_stamp().unwrap();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Preparing {
            stamp,
            exact_revision: snapshot.revision(),
            lease: crate::collection_store::CollectionReadLease::new(
                crate::collection_store::CollectionReadScope::app_global("grid-test"),
                Instant::now(),
                "prepare",
            ),
            installed: Some(Arc::clone(&installed)),
            cancel: Arc::clone(&cancel),
            receiver: rx,
        };

        app.invalidate_current_collection_grid_sources(&[
            crate::delete_worker::DeleteSourceScope::Exact(image),
        ]);
        assert!(cancel.load(Ordering::Acquire));
        let session = app.top_level_grid_view.collection_session().unwrap();
        assert!(matches!(
            session.load,
            CollectionGridLoadState::RequestNeeded {
                installed: Some(_),
                ..
            }
        ));
        assert_eq!(
            session.prepared().unwrap().collection_revision,
            snapshot.revision()
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    #[cfg(windows)]
    fn metadata_import_pin_epoch_refreshes_all_context_presentations_without_rebinding_items() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let video = temp.path().join("clip.mp4");
        std::fs::write(&video, b"video").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let pin_path = crate::video_pins::VideoPinDb::db_path();
        app.video_pin_db = Some(crate::video_pins::VideoPinDb::open_at(&pin_path).unwrap());
        app.video_pin_db
            .as_ref()
            .unwrap()
            .set_pin(&video, 1.0, b"old-webp")
            .unwrap();
        let snapshot =
            collection_with_sources(&client, &[(video.clone(), CollectionResolvedKind::Video)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let installed = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::installed_presentation)
            .unwrap()
            .clone();
        assert_eq!(
            installed
                .sources
                .retained()
                .unwrap()
                .payload
                .video_pin_blobs
                .get(&video)
                .map(Vec::as_slice),
            Some(b"old-webp".as_slice())
        );
        let prepared = Arc::clone(&installed.prepared);
        let entry = prepared.entries[0].clone();
        let parked_items = app.items.clone();
        let parked_metas = app.image_metas.clone();
        let parked_video = video.clone();
        let parked = app.build_window_context_for_test(709, move |context| {
            context.top_level_grid_view.begin(
                TopLevelGridSurface::Collection(CollectionGridIdentity {
                    collection_id: prepared.collection_id,
                }),
                None,
            );
            context.items = parked_items;
            context.image_metas = parked_metas;
            context.fullscreen_idx = Some(0);
            let generation = context.items_generation;
            let session = context
                .top_level_grid_view
                .collection_session_mut()
                .unwrap();
            session.accepted_revision = prepared.collection_revision;
            session.wanted_revision = prepared.collection_revision;
            session.position = CollectionGridPosition::PhysicalSource {
                entry_id: entry.entry_id,
                source_key: entry.source_key,
                path: parked_video,
            };
            session.load = CollectionGridLoadState::Ready(Arc::clone(&installed));
            session.installed_items_generation = Some(generation);
            context.top_level_grid_view.set_collection_navigation_pending(Some(
                super::super::collection_navigation::CollectionNavigationPending::AwaitingOuterContinuation {
                    steps: 1,
                    fullscreen: true,
                    resume_slideshow: false,
                    native_toast: false,
                },
            ));
        });

        // The import writer is an independent connection.  Drop the App handle to
        // prove that committed-change observation does not depend on its stamp.
        app.video_pin_db = None;
        let conn = rusqlite::Connection::open(&pin_path).unwrap();
        conn.execute(
            "UPDATE video_pins SET thumb_webp = ?2, thumb_pts_secs = 2.0 WHERE path = ?1",
            rusqlite::params![
                crate::path_key::normalize_keep_drive(&video),
                b"new-webp".as_slice()
            ],
        )
        .unwrap();
        drop(conn);
        let root_generation = app.items_generation;
        let root_items = app.items.clone();
        app.fullscreen_idx = Some(0);
        let old_epoch = app.collection_thumbnail_source_epoch;
        let video_worker_cancel = Arc::new(AtomicBool::new(false));
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .video_worker_cancel = Some(Arc::clone(&video_worker_cancel));

        app.advance_collection_thumbnail_source_epoch_for_pin_commit(0, "metadata_import");
        assert_eq!(app.collection_thumbnail_source_epoch, old_epoch);
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Ready(_)
        ));
        assert!(!video_worker_cancel.load(Ordering::Acquire));

        app.advance_collection_thumbnail_source_epoch_for_pin_commit(1, "metadata_import");

        assert_eq!(
            app.collection_thumbnail_source_epoch,
            old_epoch.wrapping_add(1)
        );
        let root_session = app.top_level_grid_view.collection_session().unwrap();
        assert!(matches!(
            root_session.load,
            CollectionGridLoadState::RequestNeeded {
                installed: Some(_),
                ..
            }
        ));
        assert_eq!(
            root_session.installed_items_generation,
            Some(root_generation)
        );
        assert_eq!(app.items, root_items);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(video_worker_cancel.load(Ordering::Acquire));
        app.with_viewer_context(parked, |context| {
            let session = context.top_level_grid_view.collection_session().unwrap();
            assert!(matches!(
                session.position,
                CollectionGridPosition::PhysicalSource { .. }
            ));
            assert!(matches!(
                session.load,
                CollectionGridLoadState::RequestNeeded {
                    installed: Some(_),
                    ..
                }
            ));
            assert_eq!(
                session.installed_items_generation,
                Some(context.items_generation)
            );
            assert_eq!(context.fullscreen_idx, Some(0));
            assert!(context.top_level_grid_view.collection_navigation_pending());
            assert!(
                context
                    .top_level_grid_view
                    .collection_navigation_owns_fs_lock()
            );
        })
        .unwrap();

        app.fullscreen_idx = None;
        wait_for_grid(&mut app, snapshot.collection_id());
        let refreshed = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::installed_presentation)
            .unwrap();
        assert_eq!(refreshed.reuse_key.thumbnail_source_epoch, old_epoch + 1);
        assert_eq!(
            refreshed
                .sources
                .retained()
                .unwrap()
                .payload
                .video_pin_blobs
                .get(&video)
                .map(Vec::as_slice),
            Some(b"new-webp".as_slice())
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn prepare_result_from_a_previous_thumbnail_source_epoch_is_not_installed() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("image.png");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(image, CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        let installed = app
            .top_level_grid_view
            .collection_session()
            .and_then(|session| session.prepared().cloned())
            .unwrap();
        let old_reuse_key = app.collection_grid_prepare_reuse_key(
            installed.collection_id,
            installed.collection_revision,
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(Ok(CollectionGridPreparedInstall {
                page_identity_index: prepare_collection_page_identity_index(
                    &installed,
                    app.settings.file_type_visibility.clone(),
                ),
                prepared: (*installed).clone(),
                page_edits: None,
                retained_page_edits: None,
                page_edit_revision: app.page_edit_revision,
                thumbnail_sources: prepare_collection_grid_thumbnail_sources(
                    CollectionGridThumbnailSources::default(),
                    &AtomicBool::new(false),
                )
                .unwrap(),
                auto_aspect_lookup: None,
                reuse_key: old_reuse_key,
            }))
            .unwrap();
        app.collection_thumbnail_source_epoch =
            app.collection_thumbnail_source_epoch.wrapping_add(1);
        let stamp = app.collection_grid_stamp().unwrap();
        let generation = app.items_generation;
        let items = app.items.clone();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Preparing {
            stamp,
            exact_revision: installed.collection_revision,
            lease: crate::collection_store::CollectionReadLease::new(
                crate::collection_store::CollectionReadScope::app_global("grid-test"),
                Instant::now(),
                "prepare",
            ),
            installed: Some(Arc::clone(&installed)),
            cancel: Arc::new(AtomicBool::new(false)),
            receiver,
        };

        app.poll_collection_grid(&egui::Context::default());

        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::RequestNeeded {
                installed: Some(_),
                ..
            }
        ));
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.items, items);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn cloned_collection_session_reattaches_an_independent_revision_watch() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("visible.png");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(image, CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        app.fullscreen_idx = Some(0);
        let renamed = recv(
            client
                .rename_collection(
                    snapshot.collection_id(),
                    snapshot.revision(),
                    "Renamed while copied".into(),
                )
                .expect("rename request"),
        );
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app
            .top_level_grid_view
            .collection_session()
            .is_none_or(|session| session.wanted_revision != renamed.revision())
        {
            assert!(Instant::now() < deadline, "source context missed revision");
            app.poll_collection_ui(&ctx);
            app.poll_collection_grid(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .accepted_revision,
            snapshot.revision(),
            "fullscreen source keeps its accepted binding"
        );

        app.top_level_grid_view = app.top_level_grid_view.clone();
        let copied = app.top_level_grid_view.collection_session().unwrap();
        assert!(
            copied.watch.is_none(),
            "a copied context owns no source receiver"
        );
        assert_eq!(copied.wanted_revision, renamed.revision());
        assert!(copied.observed_catalog_revision >= renamed.catalog_revision);
        app.fullscreen_idx = None;
        let deadline = Instant::now() + Duration::from_secs(5);
        while app
            .top_level_grid_view
            .collection_session()
            .is_none_or(|session| session.accepted_revision != renamed.revision())
        {
            assert!(Instant::now() < deadline, "copied context stayed stale");
            app.poll_collection_ui(&ctx);
            app.poll_collection_grid(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        let session = app
            .top_level_grid_view
            .collection_session()
            .expect("collection session");
        assert_eq!(session.accepted_revision, renamed.revision());
        assert_eq!(app.address, "コレクション: Renamed while copied");
        assert!(
            session.watch.is_some(),
            "copied context must own a new watch"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn assigned_grid_collection_delete_resolves_the_same_targets() {
        use crate::keymap::{KeyAction, Keymap};
        use crate::ring_shortcut::{RingActionId, RingShortcutContext};
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let child = temp.path().join("child.png");
        std::fs::write(&child, b"child").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(child, CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        app.keymap = Keymap::from_ini_str("[Grid]\nGridDelete = F13\n");
        let ctx = egui::Context::default();
        for checked in [false, true] {
            for selected in [false, true] {
                app.checked.clear();
                if checked {
                    app.checked.insert(0);
                }
                app.selected = selected.then_some(0);
                ctx.begin_pass(egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::F13,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                });
                crate::keyboard_input::cache_keyboard_owner(
                    &ctx,
                    crate::keyboard_input::KeyboardOwner::ApplicationShortcut {
                        scope: crate::keyboard_input::ShortcutScope {
                            viewport: ctx.viewport_id(),
                            surface: crate::keyboard_input::ShortcutSurface::Main,
                        },
                    },
                );
                let (_, key) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                    app.handle_delete_key(&ctx)
                });
                let (_, assigned) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                    app.apply_ring_action(
                        &ctx,
                        RingShortcutContext::Grid,
                        RingActionId::Key(KeyAction::GridDelete),
                        "collection-parity",
                    )
                });
                assert_eq!(key, assigned);
                assert_eq!(key.is_empty(), !checked && !selected);
                assert!(!app.show_delete_confirm);
                ctx.end_pass().drop_without_applying_deltas();
            }
        }
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn d2_collection_folder_jump_returns_same_owner_and_selection_before_arbitration() {
        use crate::keymap::{KeyAction, Keymap};
        use crate::ring_shortcut::{RingActionId, RingShortcutContext};
        let _serial = crate::key_input::lock_test_input();
        struct Cleanup;
        impl Drop for Cleanup {
            fn drop(&mut self) {
                crate::key_input::clear_test_frame();
            }
        }
        let _cleanup = Cleanup;
        let temp = tempfile::tempdir().unwrap();
        let child = temp.path().join("child.png");
        std::fs::write(&child, b"child").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(child.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        app.selected = Some(0);
        app.checked.clear();
        app.select_after_load = None;
        app.keymap = Keymap::from_ini_str("[Grid]\nGridJumpToFolder = F16\n");
        let ctx = egui::Context::default();
        crate::key_input::install_operation_input_plugin(&ctx);
        let before = app.current_folder.clone();
        let mut requests = Vec::new();
        let mut failures = Vec::new();
        for entry in 0..3 {
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::F16,
                        physical_key: None,
                        pressed: false,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |_| {},
            )
            .drop_without_applying_deltas();
            crate::test_ui::run_1212_pass(&ctx, egui::RawInput {focused:true,events:if entry==1 {vec![egui::Event::Key {key:egui::Key::F16,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers::NONE}]} else {vec![]},..Default::default()},|ctx| {
                let request=match entry {
                    0=>match app.d2_menu_dispatch_for_test(ctx,0,crate::context_menu_model::ContextMenuSurface::Grid,crate::context_menu_model::MenuCommand::JumpToFolder) {Some(crate::ui_dialogs::context_menu::ContextMenuAction::JumpToFolder(request))=>Some(request),_=>None},
                    _=>{let nav=if entry==1 {app.handle_keyboard(ctx)} else {app.apply_ring_action(ctx,RingShortcutContext::Grid,RingActionId::Key(KeyAction::GridJumpToFolder),"d2-collection").navigation};match nav {Some(crate::ui_main::AddressBarNav::ContextJump(request))=>Some(*request),_=>None}}
                };
                if let Some(request)=request {
                    if request.destination.path()!=temp.path() || request.selection!=crate::ui_dialogs::context_menu::JumpToFolderSelection::ExactPath(child.clone()) || request.origin.is_none() {failures.push(format!("entry={entry}: wrong resolved request {request:?}"));}
                    requests.push(request);
                } else {failures.push(format!("entry={entry}: no collection request"));}
            }).drop_without_applying_deltas();
            if app.current_folder != before || app.select_after_load.is_some() {
                failures.push(format!(
                    "entry={entry}: navigation started before arbitration"
                ));
            }
            crate::key_input::clear_test_frame();
        }
        if requests.windows(2).any(|pair| pair[0] != pair[1]) {
            failures.push(format!(
                "collection owner or selection changed: {requests:?}"
            ));
        }
        app.shutdown_collection_runtime_for_exit();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stamped_remove_and_delete_invalidation_stay_with_the_owning_collection_surface() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("folder");
        let child = folder.join("child.png");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&child, b"child").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(child.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        app.selected = Some(0);
        app.checked.insert(0);
        let target = app
            .collection_grid_remove_target(Some(0), true)
            .expect("context-owned remove target");
        assert_eq!(target.entry_ids.len(), 1);

        // A new surface generation must not let an old successful response clear its selection.
        app.open_collection_grid(snapshot.collection_id(), None);
        app.selected = Some(0);
        app.checked.insert(0);
        app.apply_collection_grid_remove_success(target.stamp, &target.entry_ids);
        assert_eq!(app.selected, Some(0));
        assert!(app.checked.contains(&0));
        wait_for_grid(&mut app, snapshot.collection_id());

        app.invalidate_current_collection_grid_sources(&[
            crate::delete_worker::DeleteSourceScope::Exact(temp.path().join("other.png")),
        ]);
        assert!(
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| session.prepared().is_some()),
            "unrelated exact delete must not invalidate the collection"
        );
        app.invalidate_current_collection_grid_sources(&[
            crate::delete_worker::DeleteSourceScope::Tree(folder.clone()),
        ]);
        assert!(
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| matches!(
                    session.load,
                    CollectionGridLoadState::RequestNeeded { .. }
                )),
            "tree delete must schedule fresh classification without post-delete stat"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    #[cfg(windows)]
    fn remove_completion_routes_to_its_parked_viewer_context_only() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("shared.png");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(image.clone(), CollectionResolvedKind::Image)]);
        app.open_collection_grid(snapshot.collection_id(), None);
        wait_for_grid(&mut app, snapshot.collection_id());
        app.selected = Some(0);
        app.checked.insert(0);

        let prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(|session| session.prepared().cloned())
            .unwrap();
        let items = app.items.clone();
        let image_metas = app.image_metas.clone();
        let identity = CollectionGridIdentity {
            collection_id: snapshot.collection_id(),
        };
        let parked = app.build_window_context_for_test(707, move |context| {
            context
                .top_level_grid_view
                .begin(TopLevelGridSurface::Collection(identity), None);
            context.items = items;
            context.image_metas = image_metas;
            context.selected = Some(0);
            context.checked.insert(0);
            let generation = context.items_generation;
            let session = context
                .top_level_grid_view
                .collection_session_mut()
                .unwrap();
            session.accepted_revision = prepared.collection_revision;
            session.wanted_revision = prepared.collection_revision;
            session.load = CollectionGridLoadState::Ready(
                CollectionGridInstalledPresentation::without_thumbnail_sources(prepared),
            );
            session.installed_items_generation = Some(generation);
        });
        let target = app
            .with_viewer_context(parked, |context| {
                context.collection_grid_remove_target(Some(0), true)
            })
            .unwrap()
            .expect("parked context target");

        app.apply_collection_grid_remove_success(target.stamp, &target.entry_ids);
        assert_eq!(
            app.selected,
            Some(0),
            "main selection belongs to another context"
        );
        assert!(app.checked.contains(&0));
        app.with_viewer_context(parked, |context| {
            assert_eq!(context.selected, None);
            assert!(context.checked.is_empty());
        })
        .unwrap();
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    #[cfg(windows)]
    fn source_invalidation_reaches_matching_parked_context_and_skips_sibling_collection() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let parked_image = temp.path().join("parked.png");
        let sibling_image = temp.path().join("sibling.png");
        std::fs::write(&parked_image, b"parked").unwrap();
        std::fs::write(&sibling_image, b"sibling").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let parked_snapshot = collection_with_sources(
            &client,
            &[(parked_image.clone(), CollectionResolvedKind::Image)],
        );
        app.open_collection_grid(parked_snapshot.collection_id(), None);
        wait_for_grid(&mut app, parked_snapshot.collection_id());
        let parked_prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(|session| session.prepared().cloned())
            .unwrap();
        let parked_items = app.items.clone();
        let parked_metas = app.image_metas.clone();

        let sibling_snapshot =
            collection_with_sources(&client, &[(sibling_image, CollectionResolvedKind::Image)]);
        app.open_collection_grid(sibling_snapshot.collection_id(), None);
        wait_for_grid(&mut app, sibling_snapshot.collection_id());

        let identity = CollectionGridIdentity {
            collection_id: parked_snapshot.collection_id(),
        };
        let parked = app.build_window_context_for_test(708, move |context| {
            context
                .top_level_grid_view
                .begin(TopLevelGridSurface::Collection(identity), None);
            context.items = parked_items;
            context.image_metas = parked_metas;
            let generation = context.items_generation;
            let session = context
                .top_level_grid_view
                .collection_session_mut()
                .unwrap();
            session.accepted_revision = parked_prepared.collection_revision;
            session.wanted_revision = parked_prepared.collection_revision;
            session.load = CollectionGridLoadState::Ready(
                CollectionGridInstalledPresentation::without_thumbnail_sources(parked_prepared),
            );
            session.installed_items_generation = Some(generation);
        });

        app.invalidate_collection_grid_sources(&[crate::delete_worker::DeleteSourceScope::Exact(
            parked_image,
        )]);
        assert!(
            app.top_level_grid_view
                .collection_session()
                .is_some_and(|session| session.prepared().is_some()),
            "unrelated mounted collection must keep its prepared binding"
        );
        app.with_viewer_context(parked, |context| {
            assert!(
                context
                    .top_level_grid_view
                    .collection_session()
                    .is_some_and(|session| matches!(
                        session.load,
                        CollectionGridLoadState::RequestNeeded { .. }
                    )),
                "matching parked collection must request reclassification"
            );
        })
        .unwrap();
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn root_read_waits_for_starting_and_busy_without_losing_its_watch_or_spinning() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[]);
        let ctx = egui::Context::default();
        app.collection_ui.set_read_phase_for_test(true);
        app.open_collection_grid(snapshot.collection_id(), None);
        let first_deadline = match &app.top_level_grid_view.collection_session().unwrap().load {
            CollectionGridLoadState::RequestNeeded { lease, .. } => {
                lease.next_poll_at_for_test().unwrap()
            }
            _ => panic!("Starting must retain read demand"),
        };
        assert!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .watch
                .is_none()
        );
        assert!(app.collection_grid_poll_delay().unwrap() > Duration::ZERO);
        app.poll_collection_grid(&ctx);
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::RequestNeeded { ref lease, .. }
                if lease.next_poll_at_for_test() == Some(first_deadline)
        ));

        app.collection_ui.set_read_phase_for_test(false);
        let (barrier_reply, entered, release) = client.test_barrier().unwrap();
        entered.recv_timeout(Duration::from_secs(3)).unwrap();
        let mut queued = Vec::new();
        loop {
            match client.list_catalog() {
                Ok(reply) => queued.push(reply),
                Err(CollectionStoreError::Busy) => break,
                other => panic!("unexpected actor admission: {other:?}"),
            }
        }
        if let CollectionGridLoadState::RequestNeeded { lease, .. } = &mut app
            .top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load
        {
            lease.force_due_for_test(Instant::now());
        }
        app.poll_collection_grid(&ctx);
        assert!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .watch
                .is_some()
        );
        let busy_deadline = match &app.top_level_grid_view.collection_session().unwrap().load {
            CollectionGridLoadState::RequestNeeded { lease, .. } => {
                lease.next_poll_at_for_test().unwrap()
            }
            _ => panic!("Busy must retain read demand"),
        };
        app.poll_collection_grid(&ctx);
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::RequestNeeded { ref lease, .. }
                if lease.next_poll_at_for_test() == Some(busy_deadline)
        ));
        release.send(()).unwrap();
        barrier_reply
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        drop(queued);
        if let CollectionGridLoadState::RequestNeeded { lease, .. } = &mut app
            .top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load
        {
            lease.force_due_for_test(Instant::now());
        }
        wait_for_grid(&mut app, snapshot.collection_id());
        assert_eq!(app.collection_grid_poll_delay(), None);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn long_running_grid_reads_keep_installed_content_adopt_exact_replies_and_honor_cancel() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("page.png");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot = collection_with_sources(&client, &[(image, CollectionResolvedKind::Image)]);
        let collection_id = snapshot.collection_id();
        app.open_collection_grid(collection_id, None);
        wait_for_grid(&mut app, collection_id);
        let installed_prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .unwrap()
            .clone();
        let installed_generation = app.items_generation;
        let stamp = app.collection_grid_stamp().unwrap();
        let started = Instant::now();
        let _clock = crate::collection_store::TestReadClock::long_elapsed_since(started);

        let (snapshot_sender, snapshot_receiver) = crossbeam_channel::bounded(1);
        let snapshot_lease = crate::collection_store::CollectionReadLease::new(
            crate::collection_store::CollectionReadScope::app_global("grid"),
            started,
            "snapshot",
        );
        let snapshot_request_id = snapshot_lease.request_id();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Snapshot {
            stamp,
            minimum_revision: installed_prepared.collection_revision,
            lease: snapshot_lease,
            queued_at: None,
            installed: Some(Arc::clone(&installed_prepared)),
            receiver: snapshot_receiver,
        };
        app.poll_collection_grid(&egui::Context::default());
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Snapshot { ref lease, ref installed, .. }
                if lease.request_id() == snapshot_request_id
                    && installed.as_ref().is_some_and(|value| Arc::ptr_eq(value, &installed_prepared))
        ));
        assert_eq!(app.items_generation, installed_generation);
        snapshot_sender.send(Ok(snapshot.clone())).unwrap();
        wait_for_grid(&mut app, collection_id);
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Ready(_) | CollectionGridLoadState::Empty(_)
        ));
        let generation_before_prepare = app.items_generation;

        let (prepare_sender, prepare_receiver) = std::sync::mpsc::channel();
        let prepared_sources = prepare_collection_grid_thumbnail_sources(
            CollectionGridThumbnailSources::default(),
            &AtomicBool::new(false),
        )
        .unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let prepare_lease = crate::collection_store::CollectionReadLease::new(
            crate::collection_store::CollectionReadScope::app_global("grid"),
            started,
            "prepare",
        );
        let prepare_request_id = prepare_lease.request_id();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Preparing {
            stamp,
            exact_revision: installed_prepared.collection_revision,
            lease: prepare_lease,
            installed: Some(Arc::clone(&installed_prepared)),
            cancel: Arc::clone(&cancel),
            receiver: prepare_receiver,
        };
        app.poll_collection_grid(&egui::Context::default());
        assert!(!cancel.load(Ordering::Acquire));
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Preparing { ref lease, ref installed, .. }
                if lease.request_id() == prepare_request_id
                    && installed.as_ref().is_some_and(|value| Arc::ptr_eq(value, &installed_prepared))
        ));
        assert_eq!(app.items_generation, generation_before_prepare);

        let edits = super::super::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
            &app.items,
            super::super::page_edit_snapshot::PageEditAvailability::default(),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
        let retained_edits = Some(Arc::new(edits.snapshot.clone()));

        prepare_sender
            .send(Ok(CollectionGridPreparedInstall {
                page_identity_index: prepare_collection_page_identity_index(
                    &installed_prepared,
                    app.settings.file_type_visibility.clone(),
                ),
                prepared: (*installed_prepared).clone(),
                page_edits: Some((edits.snapshot, edits.projection)),
                retained_page_edits: retained_edits,
                page_edit_revision: app.page_edit_revision,
                thumbnail_sources: prepared_sources,
                auto_aspect_lookup: None,
                reuse_key: app.collection_grid_prepare_reuse_key(
                    installed_prepared.collection_id,
                    installed_prepared.collection_revision,
                ),
            }))
            .unwrap();
        app.poll_collection_grid(&egui::Context::default());
        assert!(!cancel.load(Ordering::Acquire));
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::Ready(_) | CollectionGridLoadState::Empty(_)
        ));

        let (late_sender, late_receiver) = std::sync::mpsc::channel();
        let late_cancel = Arc::new(AtomicBool::new(false));
        let late_lease = crate::collection_store::CollectionReadLease::new(
            crate::collection_store::CollectionReadScope::app_global("grid"),
            started,
            "prepare",
        );
        let generation_before_cancel = app.items_generation;
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Preparing {
            stamp,
            exact_revision: installed_prepared.collection_revision,
            lease: late_lease,
            installed: Some(Arc::clone(&installed_prepared)),
            cancel: Arc::clone(&late_cancel),
            receiver: late_receiver,
        };
        late_sender
            .send(Ok(CollectionGridPreparedInstall {
                page_identity_index: prepare_collection_page_identity_index(
                    &installed_prepared,
                    app.settings.file_type_visibility.clone(),
                ),
                prepared: (*installed_prepared).clone(),
                page_edits: None,
                retained_page_edits: None,
                page_edit_revision: app.page_edit_revision,
                thumbnail_sources: prepare_collection_grid_thumbnail_sources(
                    CollectionGridThumbnailSources::default(),
                    &AtomicBool::new(false),
                )
                .unwrap(),
                auto_aspect_lookup: None,
                reuse_key: app.collection_grid_prepare_reuse_key(
                    installed_prepared.collection_id,
                    installed_prepared.collection_revision,
                ),
            }))
            .unwrap();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .cancel_pending();
        assert!(late_cancel.load(Ordering::Acquire));
        app.collection_ui.set_read_phase_for_test(true);
        app.poll_collection_grid(&egui::Context::default());
        assert_eq!(app.items_generation, generation_before_cancel);
        assert!(matches!(
            app.top_level_grid_view.collection_session().unwrap().load,
            CollectionGridLoadState::RequestNeeded { .. }
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    #[ignore = "optimized 10,000-entry collection read pipeline benchmark"]
    fn benchmark_collection_actor_and_root_prepare_with_10000_entries() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        const COUNT: usize = crate::collection_store::MAX_COLLECTION_ENTRIES;
        let temp = tempfile::tempdir().unwrap();
        let present_root = temp.path().join("present");
        let missing_root = temp.path().join("missing");
        std::fs::create_dir(&present_root).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));

        let mut present = Vec::with_capacity(COUNT);
        let file_creation_started = Instant::now();
        for index in 0..COUNT {
            let path = present_root.join(format!("image-{index:05}.png"));
            std::fs::write(&path, []).unwrap();
            present.push(
                CollectionRegistration::from_trusted_path(&path, CollectionResolvedKind::Image)
                    .unwrap(),
            );
        }
        let file_creation_elapsed = file_creation_started.elapsed();

        let present_created = recv(client.create_collection("10k present".into()).unwrap());
        let actor_write_started = Instant::now();
        let present_snapshot = client
            .add_batch(
                present_created.collection_id(),
                present_created.revision(),
                present,
            )
            .unwrap()
            .recv_timeout(Duration::from_secs(120))
            .expect("10k actor reply")
            .expect("10k actor write")
            .snapshot;
        let actor_write_elapsed = actor_write_started.elapsed();

        let catalog_started = Instant::now();
        let catalog = client
            .list_catalog()
            .unwrap()
            .recv_timeout(Duration::from_secs(120))
            .expect("catalog reply")
            .expect("catalog read");
        let catalog_elapsed = catalog_started.elapsed();
        let snapshot_started = Instant::now();
        let reloaded_present = client
            .load_collection(present_snapshot.collection_id())
            .unwrap()
            .recv_timeout(Duration::from_secs(120))
            .expect("snapshot reply")
            .expect("snapshot read");
        let snapshot_elapsed = snapshot_started.elapsed();
        let prepare_present_started = Instant::now();
        let prepared_present = crate::collection_store::prepare_collection_snapshot(
            &reloaded_present,
            &crate::settings::GridDisplayOrder::default(),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .expect("prepare present roots");
        let prepare_present_elapsed = prepare_present_started.elapsed();

        let mut missing = Vec::with_capacity(COUNT);
        for index in 0..COUNT {
            let path = missing_root.join(format!("image-{index:05}.png"));
            missing.push(
                CollectionRegistration::from_trusted_path(&path, CollectionResolvedKind::Image)
                    .unwrap(),
            );
        }
        let missing_created = recv(client.create_collection("10k missing".into()).unwrap());
        let missing_snapshot = client
            .add_batch(
                missing_created.collection_id(),
                missing_created.revision(),
                missing,
            )
            .unwrap()
            .recv_timeout(Duration::from_secs(120))
            .expect("10k missing actor reply")
            .expect("10k missing actor write")
            .snapshot;
        let prepare_missing_started = Instant::now();
        let prepared_missing = crate::collection_store::prepare_collection_snapshot(
            &missing_snapshot,
            &crate::settings::GridDisplayOrder::default(),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .expect("prepare missing roots");
        let prepare_missing_elapsed = prepare_missing_started.elapsed();

        assert_eq!(catalog.definitions.len(), 1);
        assert_eq!(prepared_present.entries.len(), COUNT);
        assert_eq!(prepared_missing.entries.len(), COUNT);
        println!(
            "collection-10k file_create_ms={:.3} actor_write_ms={:.3} catalog_ms={:.3} snapshot_ms={:.3} prepare_present_ms={:.3} prepare_all_missing_ms={:.3}",
            file_creation_elapsed.as_secs_f64() * 1000.0,
            actor_write_elapsed.as_secs_f64() * 1000.0,
            catalog_elapsed.as_secs_f64() * 1000.0,
            snapshot_elapsed.as_secs_f64() * 1000.0,
            prepare_present_elapsed.as_secs_f64() * 1000.0,
            prepare_missing_elapsed.as_secs_f64() * 1000.0,
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn source_scope_exact_and_tree_use_component_boundaries() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let exact = crate::delete_worker::DeleteSourceScope::Exact(PathBuf::from(r"C:\A\B"));
        assert!(source_scope_contains(&exact, Path::new(r"c:/a/b")));
        assert!(!source_scope_contains(&exact, Path::new(r"c:/a/b/c.png")));
        let tree = crate::delete_worker::DeleteSourceScope::Tree(PathBuf::from(r"C:\A\B"));
        assert!(source_scope_contains(&tree, Path::new(r"c:/a/b/c.png")));
        assert!(!source_scope_contains(&tree, Path::new(r"c:/a/b2/c.png")));
    }

    #[test]
    fn durable_source_migration_is_retired_only_after_actor_ack() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("before.png");
        let new = temp.path().join("after.png");
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let snapshot =
            collection_with_sources(&client, &[(old.clone(), CollectionResolvedKind::Image)]);
        app.rename_migration_data_dir_override = Some(temp.path().to_path_buf());

        app.enqueue_collection_source_migration_batch(vec![
            crate::rename_key_migration::PathMigrationMapping {
                old_path: old,
                new_path: new.clone(),
                tree: false,
            },
        ]);
        app.flush_rename_migration_journal().unwrap();
        assert_eq!(
            crate::rename_key_migration::journal_load(temp.path())
                .unwrap()
                .len(),
            1,
            "admitted actor command remains durable until its result is consumed"
        );

        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.rename_migration_in_flight.is_some() || !app.rename_migration_queue.is_empty() {
            assert!(
                Instant::now() < deadline,
                "collection migration did not settle"
            );
            app.poll_rename_migration_pending(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        app.flush_rename_migration_journal().unwrap();
        assert!(app.rename_migration_boot_retry.is_empty());
        assert!(
            crate::rename_key_migration::journal_load(temp.path())
                .unwrap()
                .is_empty(),
            "exact actor acknowledgement retires the durable stage"
        );
        let migrated = recv(
            client
                .load_collection(snapshot.collection_id())
                .expect("load migrated collection"),
        );
        assert_eq!(migrated.entries[0].source_path, new);
        assert_eq!(migrated.entries[0].id, snapshot.entries[0].id);
        assert!(
            app.fs_feedback_toast.is_none(),
            "no merge means no merge notification"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    const RENAME_MERGE_1228_NOTICE: &str =
        "名前を変えた先と同じ参照だったコレクションの項目を 1 つにまとめました (1 件)";
    const RENAME_REPLAY_1228_WARNING: &str = "名前の変更を、コレクションに反映できませんでした。「見つかりません」の項目があれば、登録し直してください";

    fn settle_rename_merge_1228(app: &mut App, data_dir: &Path, expected_notice: Option<&str>) {
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        // Poll at least once: boot recovery starts with an empty in-memory queue.
        loop {
            assert!(
                Instant::now() < deadline,
                "collection migration did not settle"
            );
            app.poll_rename_migration_pending(&ctx);
            assert!(
                app.fs_feedback_toast.as_ref().is_none_or(|(text, _, _)| {
                    !text.contains("失敗") && !text.contains("次回起動")
                }),
                "merge must not emit a migration failure: {:?}",
                app.fs_feedback_toast
            );
            if app.rename_migration_in_flight.is_none() && app.rename_migration_queue.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        app.flush_rename_migration_journal().unwrap();
        assert!(app.rename_migration_queue.is_empty());
        assert!(app.rename_migration_in_flight.is_none());
        assert!(app.rename_migration_boot_retry.is_empty());
        assert!(
            crate::rename_key_migration::journal_load(data_dir)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            app.fs_feedback_toast
                .as_ref()
                .map(|(text, _, _)| text.as_str()),
            expected_notice
        );
    }

    #[test]
    fn rename_merge_1228_collection_only_overlap_retires_journal_and_write_blockers() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("002.jpg");
        let new = temp.path().join("001.jpg");
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let before = collection_with_sources(
            &client,
            &[
                (new.clone(), CollectionResolvedKind::Unresolved),
                (old.clone(), CollectionResolvedKind::Image),
            ],
        );
        app.rename_migration_data_dir_override = Some(temp.path().to_path_buf());
        app.enqueue_collection_source_migration_batch(vec![
            crate::rename_key_migration::PathMigrationMapping {
                old_path: old,
                new_path: new.clone(),
                tree: false,
            },
        ]);
        app.flush_rename_migration_journal().unwrap();
        let pending = crate::rename_key_migration::journal_load(temp.path()).unwrap();
        assert_eq!(pending.len(), 1);
        assert!(!pending[0].generic_pending);

        settle_rename_merge_1228(&mut app, temp.path(), Some(RENAME_MERGE_1228_NOTICE));
        let after = recv(client.load_collection(before.collection_id()).unwrap());
        assert_eq!(after.revision(), before.revision() + 1);
        assert_eq!(after.entries.len(), 1);
        assert_eq!(after.entries[0].id, before.entries[1].id);
        assert_eq!(after.entries[0].source_path, new);
        assert_eq!(
            after.entries[0].resolved_kind,
            CollectionResolvedKind::Image
        );
        assert_eq!(after.entries[0].manual_position, 0);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn rename_merge_1228_boot_recovery_drains_three_legacy_collection_only_jobs() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (1..=4)
            .map(|index| temp.path().join(format!("{index:03}.jpg")))
            .collect();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let before = collection_with_sources(
            &client,
            &paths
                .iter()
                .map(|path| (path.clone(), CollectionResolvedKind::Image))
                .collect::<Vec<_>>(),
        );
        app.rename_migration_data_dir_override = Some(temp.path().to_path_buf());
        let jobs: Vec<_> = (1..4)
            .map(|index| {
                crate::rename_key_migration::PathMigrationJob::collection_only(vec![
                    crate::rename_key_migration::PathMigrationMapping {
                        old_path: paths[index].clone(),
                        new_path: paths[index - 1].clone(),
                        tree: false,
                    },
                ])
                .unwrap()
            })
            .collect();
        assert!(jobs.iter().all(|job| !job.generic_pending));
        crate::rename_key_migration::journal_save(temp.path(), &jobs).unwrap();
        assert_eq!(
            crate::rename_key_migration::journal_load(temp.path()).unwrap(),
            jobs
        );
        app.rename_migration_journal_admission =
            crate::app::RenameMigrationJournalAdmission::Unloaded;

        settle_rename_merge_1228(&mut app, temp.path(), Some(RENAME_REPLAY_1228_WARNING));
        let after = recv(client.load_collection(before.collection_id()).unwrap());
        assert_eq!(after, before);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn rename_merge_1228_shell_rename_merges_after_generic_stage() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        // Use the fixture's initialized stores for the real generic migration worker.
        let data_dir = app.tmp.path().to_path_buf();
        let old = data_dir.join("002.jpg");
        let new = data_dir.join("001.jpg");
        let middle = data_dir.join("A.jpg");
        std::fs::write(&old, b"renamed image").unwrap();
        std::fs::write(&middle, b"unrelated image").unwrap();
        let before = collection_with_sources(
            &client,
            &[
                (new.clone(), CollectionResolvedKind::Unresolved),
                (middle.clone(), CollectionResolvedKind::Image),
                (old.clone(), CollectionResolvedKind::Image),
            ],
        );
        std::fs::rename(&old, &new).unwrap();
        app.rename_migration_data_dir_override = Some(data_dir.clone());
        app.spawn_rename_key_migration_with_memory_adoption(
            old,
            new.clone(),
            crate::collection_store::CollectionSourceMigrationScope::Exact,
            Vec::new(),
            true,
            false,
        );
        let admitted_job = app
            .rename_migration_queue
            .front()
            .or_else(|| match &app.rename_migration_in_flight {
                Some(crate::app::RenameMigrationInFlight::Generic { job, .. }) => Some(job),
                _ => None,
            })
            .expect("Shell rename starts with a generic job");
        assert!(admitted_job.generic_pending);
        assert!(admitted_job.enqueued_at_ms.is_some());
        let admitted_at = admitted_job.enqueued_at_ms;
        assert!(admitted_job.shell_memory_adopted);

        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(
                Instant::now() < deadline,
                "generic migration did not finish"
            );
            app.poll_rename_migration_pending(&ctx);
            assert!(app.fs_feedback_toast.as_ref().is_none_or(|(text, _, _)| {
                !text.contains("失敗") && !text.contains("次回起動")
            }));
            let collection_job = match &app.rename_migration_in_flight {
                Some(crate::app::RenameMigrationInFlight::Collection { job, .. }) => Some(job),
                _ => app
                    .rename_migration_queue
                    .front()
                    .filter(|job| !job.generic_pending),
            };
            if let Some(job) = collection_job {
                assert!(!job.generic_pending);
                assert_eq!(
                    job.enqueued_at_ms, admitted_at,
                    "generic completion must preserve provenance"
                );
                assert!(job.shell_memory_adopted);
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }

        settle_rename_merge_1228(&mut app, &data_dir, Some(RENAME_MERGE_1228_NOTICE));
        let after = recv(client.load_collection(before.collection_id()).unwrap());
        assert_eq!(after.revision(), before.revision() + 1);
        assert_eq!(after.entries.len(), 2);
        assert_eq!(after.entries[0].id, before.entries[1].id);
        assert_eq!(after.entries[0].source_path, middle);
        assert_eq!(
            after.entries[0].resolved_kind,
            CollectionResolvedKind::Image
        );
        assert_eq!(after.entries[0].manual_position, 0);
        assert_eq!(after.entries[1].id, before.entries[2].id);
        assert_eq!(after.entries[1].source_path, new);
        assert_eq!(
            after.entries[1].resolved_kind,
            CollectionResolvedKind::Image
        );
        assert_eq!(after.entries[1].manual_position, 1);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn rename_merge_1228_exit_drain_merges_without_showing_notification() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("002.jpg");
        let new = temp.path().join("001.jpg");
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let before = collection_with_sources(
            &client,
            &[
                (new.clone(), CollectionResolvedKind::Unresolved),
                (old.clone(), CollectionResolvedKind::Image),
            ],
        );
        app.rename_migration_data_dir_override = Some(temp.path().to_path_buf());
        app.enqueue_collection_source_migration_batch(vec![
            crate::rename_key_migration::PathMigrationMapping {
                old_path: old,
                new_path: new.clone(),
                tree: false,
            },
        ]);
        app.flush_rename_migration_journal().unwrap();
        app.try_start_next_rename_migration();
        assert!(matches!(
            app.rename_migration_in_flight,
            Some(crate::app::RenameMigrationInFlight::Collection { .. })
        ));
        // The bounded FIFO read ensures the migration reply is ready before the exit drain.
        let after = recv(client.load_collection(before.collection_id()).unwrap());
        app.resolve_collection_migration_for_exit();
        assert!(app.rename_migration_in_flight.is_none());
        assert!(app.rename_migration_queue.is_empty());
        assert!(app.rename_migration_boot_retry.is_empty());
        assert!(app.fs_feedback_toast.is_none());
        assert!(
            crate::rename_key_migration::journal_load(temp.path())
                .unwrap()
                .is_empty()
        );
        assert_eq!(after.entries.len(), 1);
        assert_eq!(after.entries[0].id, before.entries[1].id);
        assert_eq!(after.entries[0].source_path, new);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn rename_merge_1228_recovery_keeps_registrations_after_later_operations() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let cases: &[(&[&str], &[(&str, &str)])] = &[
            (
                &["0002.jpg", "0001.jpg", "0003.jpg"],
                &[("0003.jpg", "0001.jpg")],
            ),
            (
                &["001.jpg", "002.jpg", "003.jpg"],
                &[("003.jpg", "002.jpg"), ("002.jpg", "001.jpg")],
            ),
            (&["A.jpg", "B.jpg"], &[("B.jpg", "A.jpg")]),
        ];
        for (names, mappings) in cases {
            let temp = tempfile::tempdir().unwrap();
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            let sources: Vec<_> = names
                .iter()
                .map(|name| (temp.path().join(name), CollectionResolvedKind::Image))
                .collect();
            let before = collection_with_sources(&client, &sources);
            let jobs: Vec<_> = mappings
                .iter()
                .map(|(old, new)| {
                    crate::rename_key_migration::PathMigrationJob::collection_only(vec![
                        crate::rename_key_migration::PathMigrationMapping {
                            old_path: temp.path().join(old),
                            new_path: temp.path().join(new),
                            tree: false,
                        },
                    ])
                    .unwrap()
                })
                .collect();
            app.rename_migration_data_dir_override = Some(temp.path().to_path_buf());
            crate::rename_key_migration::journal_save(temp.path(), &jobs).unwrap();
            app.rename_migration_journal_admission =
                crate::app::RenameMigrationJournalAdmission::Unloaded;
            settle_rename_merge_1228(&mut app, temp.path(), Some(RENAME_REPLAY_1228_WARNING));
            assert_eq!(
                recv(client.load_collection(before.collection_id()).unwrap()),
                before
            );
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    fn rename_merge_1228_replay_overlap_preserves_other_collection_too() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let x = collection_with_sources(
            &client,
            &[
                (temp.path().join("A.jpg"), CollectionResolvedKind::Image),
                (temp.path().join("B.jpg"), CollectionResolvedKind::Image),
            ],
        );
        let y = collection_with_sources(
            &client,
            &[(temp.path().join("B.jpg"), CollectionResolvedKind::Image)],
        );
        let x = recv(client.load_collection(x.collection_id()).unwrap());
        let job = crate::rename_key_migration::PathMigrationJob::collection_only(vec![
            crate::rename_key_migration::PathMigrationMapping {
                old_path: temp.path().join("B.jpg"),
                new_path: temp.path().join("A.jpg"),
                tree: false,
            },
        ])
        .unwrap();
        app.rename_migration_data_dir_override = Some(temp.path().to_path_buf());
        crate::rename_key_migration::journal_save(temp.path(), &[job]).unwrap();
        app.rename_migration_journal_admission =
            crate::app::RenameMigrationJournalAdmission::Unloaded;
        settle_rename_merge_1228(&mut app, temp.path(), Some(RENAME_REPLAY_1228_WARNING));
        assert_eq!(recv(client.load_collection(x.collection_id()).unwrap()), x);
        assert_eq!(recv(client.load_collection(y.collection_id()).unwrap()), y);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn rename_merge_1228_overlap_with_registration_after_enqueue_keeps_everything() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.rename_migration_data_dir_override = Some(temp.path().to_path_buf());
        // Hold admission as in the rename memory tests while a later registration arrives.
        let (_hold_tx, hold_rx) = std::sync::mpsc::channel();
        app.rename_migration_in_flight = Some(crate::app::RenameMigrationInFlight::Generic {
            job: crate::rename_key_migration::PathMigrationJob::shell_rename(
                temp.path().join("hold-old"),
                temp.path().join("hold-new"),
                false,
            ),
            rx: hold_rx,
        });
        app.enqueue_collection_source_migration_batch(vec![
            crate::rename_key_migration::PathMigrationMapping {
                old_path: temp.path().join("B.jpg"),
                new_path: temp.path().join("A.jpg"),
                tree: false,
            },
        ]);
        let job = app.rename_migration_queue.front_mut().unwrap();
        assert!(job.enqueued_at_ms.is_some());
        job.enqueued_at_ms = Some(0);
        let before = collection_with_sources(
            &client,
            &[
                (temp.path().join("A.jpg"), CollectionResolvedKind::Image),
                (temp.path().join("B.jpg"), CollectionResolvedKind::Image),
            ],
        );
        app.rename_migration_in_flight = None;
        app.persist_rename_migration_journal();
        settle_rename_merge_1228(&mut app, temp.path(), Some(RENAME_REPLAY_1228_WARNING));
        assert_eq!(
            recv(client.load_collection(before.collection_id()).unwrap()),
            before
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn rename_merge_1228_current_job_is_replay_while_prior_boot_retry_remains() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.rename_migration_data_dir_override = Some(temp.path().to_path_buf());
        app.rename_migration_journal_admission =
            crate::app::RenameMigrationJournalAdmission::Durable;
        let before = collection_with_sources(
            &client,
            &[
                (temp.path().join("A.jpg"), CollectionResolvedKind::Image),
                (temp.path().join("B.jpg"), CollectionResolvedKind::Image),
            ],
        );
        let prior = crate::rename_key_migration::PathMigrationJob::collection_only(vec![
            crate::rename_key_migration::PathMigrationMapping {
                old_path: temp.path().join("prior-old.jpg"),
                new_path: temp.path().join("prior-new.jpg"),
                tree: false,
            },
        ])
        .unwrap();
        app.rename_migration_boot_retry.push(prior.clone());
        app.enqueue_collection_source_migration_batch(vec![
            crate::rename_key_migration::PathMigrationMapping {
                old_path: temp.path().join("B.jpg"),
                new_path: temp.path().join("A.jpg"),
                tree: false,
            },
        ]);
        app.flush_rename_migration_journal().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.rename_migration_in_flight.is_some() || !app.rename_migration_queue.is_empty() {
            assert!(Instant::now() < deadline, "migration did not settle");
            app.poll_rename_migration_pending(&egui::Context::default());
            std::thread::sleep(Duration::from_millis(2));
        }
        app.flush_rename_migration_journal().unwrap();
        assert_eq!(app.rename_migration_boot_retry, vec![prior.clone()]);
        assert_eq!(
            crate::rename_key_migration::journal_load(temp.path()).unwrap(),
            vec![prior]
        );
        assert_eq!(
            recv(client.load_collection(before.collection_id()).unwrap()),
            before
        );
        assert_eq!(
            app.fs_feedback_toast
                .as_ref()
                .map(|(text, _, _)| text.as_str()),
            Some(RENAME_REPLAY_1228_WARNING)
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn rename_merge_1228_kept_migration_clears_waiting_times_and_preserves_next_destination() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let db_path = temp.path().join("collection.db");
        let (mut app, client) = start_ready_app(&db_path);
        let a = temp.path().join("A.jpg");
        let b = temp.path().join("B.jpg");
        let c = temp.path().join("C.jpg");
        let before = collection_with_sources(
            &client,
            &[
                (a.clone(), CollectionResolvedKind::Unresolved),
                (b.clone(), CollectionResolvedKind::Image),
                (c.clone(), CollectionResolvedKind::Image),
            ],
        );
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute("UPDATE collection_entries SET created_at_ms = 100", [])
            .unwrap();
        conn.execute(
            "UPDATE collection_entries SET created_at_ms = 200 WHERE id = ?1",
            [before.entries[1].id.to_string()],
        )
        .unwrap();
        drop(conn);
        app.rename_migration_data_dir_override = Some(temp.path().to_path_buf());
        // Hold admission using the rename memory test fixture until all jobs are queued.
        let (_hold_tx, hold_rx) = std::sync::mpsc::channel();
        app.rename_migration_in_flight = Some(crate::app::RenameMigrationInFlight::Generic {
            job: crate::rename_key_migration::PathMigrationJob::shell_rename(
                temp.path().join("hold-old"),
                temp.path().join("hold-new"),
                false,
            ),
            rx: hold_rx,
        });
        for (old_path, new_path, at) in [
            (b, a, 150),
            (c.clone(), temp.path().join("B.jpg"), i64::MAX),
            (
                temp.path().join("unused-old"),
                temp.path().join("unused-new"),
                i64::MAX,
            ),
        ] {
            app.enqueue_collection_source_migration_batch(vec![
                crate::rename_key_migration::PathMigrationMapping {
                    old_path,
                    new_path,
                    tree: false,
                },
            ]);
            app.rename_migration_queue
                .back_mut()
                .unwrap()
                .enqueued_at_ms = Some(at);
        }
        assert_eq!(app.rename_migration_queue.len(), 3);
        assert!(
            app.rename_migration_queue
                .iter()
                .all(|job| job.enqueued_at_ms.is_some())
        );
        app.rename_migration_in_flight = None;
        app.persist_rename_migration_journal();
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < deadline, "first migration did not settle");
            app.poll_rename_migration_pending(&ctx);
            if app
                .fs_feedback_toast
                .as_ref()
                .map(|(text, _, _)| text.as_str())
                == Some(RENAME_REPLAY_1228_WARNING)
            {
                assert!(
                    app.rename_migration_queue
                        .iter()
                        .all(|job| job.enqueued_at_ms.is_none())
                );
                let next = match &app.rename_migration_in_flight {
                    Some(crate::app::RenameMigrationInFlight::Collection { job, .. }) => job,
                    _ => app
                        .rename_migration_queue
                        .front()
                        .expect("C to B is still waiting"),
                };
                assert_eq!(next.mappings[0].old_path, c);
                assert!(next.enqueued_at_ms.is_none());
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        settle_rename_merge_1228(&mut app, temp.path(), Some(RENAME_REPLAY_1228_WARNING));
        assert_eq!(
            recv(client.load_collection(before.collection_id()).unwrap()),
            before
        );
        app.shutdown_collection_runtime_for_exit();
    }
}
