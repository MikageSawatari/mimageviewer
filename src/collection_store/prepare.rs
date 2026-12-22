use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    CollectionEntryId, CollectionRegistration, CollectionResolvedKind, CollectionSnapshot,
    CollectionSortFacts, CollectionStoreError, effective_collection_order,
};
use crate::settings::{GridDisplayOrder, GridItemDisplayKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CollectionPreparedCategory {
    Display(GridItemDisplayKind),
    UnresolvedTail,
}

impl CollectionPreparedCategory {
    fn rank(self, display_order: &GridDisplayOrder) -> u8 {
        match self {
            Self::Display(kind) => display_order.row_for(kind) as u8,
            Self::UnresolvedTail => 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CollectionSourcePreparation {
    Available {
        kind: CollectionResolvedKind,
        mtime: i64,
        file_size: Option<i64>,
    },
    Missing,
    Unsupported,
    AccessError(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionPreparedRegistration {
    pub(crate) path: PathBuf,
    pub(crate) result: Result<CollectionRegistration, CollectionPrepareError>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionExportPreparation {
    pub(crate) collection_id: super::CollectionId,
    pub(crate) collection_revision: u64,
    pub(crate) ordered_paths: Arc<[PathBuf]>,
    pub(crate) source_states: Arc<[(CollectionEntryId, CollectionSourcePreparation)]>,
}

/// A removable reference, retaining its full source path for the confirmation dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionRemovableMissingEntry {
    pub(crate) entry_id: CollectionEntryId,
    pub(crate) source_path: PathBuf,
}

/// Immutable, fully classified collection listing shared by the Grid and text export. Every
/// source remains present even when it cannot currently be opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionPreparedSnapshot {
    pub(crate) collection_id: super::CollectionId,
    pub(crate) collection_revision: u64,
    pub(crate) collection_name: String,
    pub(crate) order_mode: super::CollectionOrderMode,
    pub(crate) standard_sort: crate::settings::SortOrder,
    /// UI-independent denominator for Collection-root automatic thumbnail aspect selection.
    /// Classification owns this once; presentation adoption can then read it in O(1).
    pub(crate) auto_aspect_eligible_total: usize,
    /// Full actor membership before the display policy projects rows.
    pub(crate) registered_total: usize,
    /// Missing sources with a reachable directory ancestor, in full effective order.
    /// Display projections retain this membership, including hidden file kinds.
    pub(crate) removable_missing: Arc<[CollectionRemovableMissingEntry]>,
    pub(crate) entries: Arc<[PreparedCollectionEntry]>,
}

/// A classified order is reusable only for this exact actor revision and display projection.
/// Callers add their own presentation or Remote policy keys before retaining it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionPrepareReuseKey {
    pub(crate) collection_id: super::CollectionId,
    pub(crate) revision: u64,
    pub(crate) display_order: crate::settings::GridDisplayOrder,
}

impl CollectionPrepareReuseKey {
    pub(crate) fn new(
        collection_id: super::CollectionId,
        revision: u64,
        display_order: &crate::settings::GridDisplayOrder,
    ) -> Self {
        Self {
            collection_id,
            revision,
            display_order: display_order.clone(),
        }
    }

    pub(crate) fn matches_prepared(&self, prepared: &CollectionPreparedSnapshot) -> bool {
        self.collection_id == prepared.collection_id
            && self.revision == prepared.collection_revision
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreparedCollectionEntry {
    pub(crate) entry_id: CollectionEntryId,
    pub(crate) source_key: super::CollectionSourcePathKey,
    pub(crate) source_path: PathBuf,
    pub(crate) availability: CollectionSourcePreparation,
    pub(crate) item: crate::grid_item::GridItem,
    /// Existing Grid display metadata. Availability is owned by `availability`, never inferred
    /// from the zero values used by legacy thumbnail/detail paths.
    pub(crate) display_meta: Option<(i64, i64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CollectionNavigationDirection {
    Forward,
    Backward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CollectionNavigationTargetKind {
    NavigableMedia,
    StillImage,
    Video,
    Audio,
    OuterContainer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CollectionNavigationTail {
    Stop,
    Loop,
    /// Manual wrapping must not replay either source in the current display unit.
    WrapExcludingCurrent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionNavigationEntryIdentity {
    pub(crate) entry_id: CollectionEntryId,
    pub(crate) source_key: super::CollectionSourcePathKey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionNavigationAnchor {
    pub(crate) primary: CollectionNavigationEntryIdentity,
    pub(crate) partner: Option<CollectionNavigationEntryIdentity>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CollectionNavigationAnchorResolution {
    EntryId,
    SourceKey,
    DisplayUnit,
    Head,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionPreparedNavigationTarget {
    pub(crate) shuffle_round: Option<crate::slideshow_shuffle::ShuffleRound>,
    pub(crate) entry_id: CollectionEntryId,
    pub(crate) source_key: super::CollectionSourcePathKey,
    pub(crate) source_path: PathBuf,
    pub(crate) resolved_kind: CollectionResolvedKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionPreparedNavigationCandidates {
    pub(crate) anchor_resolution: CollectionNavigationAnchorResolution,
    pub(crate) targets: Vec<CollectionPreparedNavigationTarget>,
}

/// Derived positions only; the prepared listing remains in its original order.
#[derive(Clone, Debug)]
pub(crate) struct CollectionNavigationShuffle {
    pub(crate) order: Arc<[usize]>,
    pub(crate) next: Option<(crate::slideshow_shuffle::ShuffleRound, Arc<[usize]>)>,
}

/// Resolve a collection traversal from one immutable, fully classified snapshot.
///
/// `entries` is already the current Manual or Standard effective order. This helper performs no
/// filesystem or UI-index access; callers may asynchronously preflight the returned paths and
/// record rejected IDs in `tried` before asking for the remaining candidates again.
pub(crate) fn resolve_prepared_collection_navigation(
    prepared: &CollectionPreparedSnapshot,
    anchor: Option<&CollectionNavigationAnchor>,
    direction: CollectionNavigationDirection,
    target_kind: CollectionNavigationTargetKind,
    tail: CollectionNavigationTail,
    tried: &std::collections::HashSet<CollectionEntryId>,
    shuffle: Option<&CollectionNavigationShuffle>,
) -> CollectionPreparedNavigationCandidates {
    let base_order;
    let order = if let Some(shuffle) = shuffle {
        shuffle.order.as_ref()
    } else {
        base_order = (0..prepared.entries.len()).collect::<Vec<_>>();
        &base_order
    };
    let resolve_identity = |identity: &CollectionNavigationEntryIdentity| {
        prepared
            .entries
            .iter()
            .position(|entry| entry.entry_id == identity.entry_id)
            .and_then(|index| order.iter().position(|candidate| *candidate == index))
            .map(|position| (position, CollectionNavigationAnchorResolution::EntryId))
            .or_else(|| {
                prepared
                    .entries
                    .iter()
                    .position(|entry| entry.source_key == identity.source_key)
                    .and_then(|index| order.iter().position(|candidate| *candidate == index))
                    .map(|position| (position, CollectionNavigationAnchorResolution::SourceKey))
            })
    };

    let resolved_anchor = anchor.and_then(|anchor| {
        let primary = resolve_identity(&anchor.primary);
        let partner = anchor.partner.as_ref().and_then(resolve_identity);
        let position = match direction {
            CollectionNavigationDirection::Forward => primary
                .map(|value| value.0)
                .into_iter()
                .chain(partner.map(|value| value.0))
                .max(),
            CollectionNavigationDirection::Backward => primary
                .map(|value| value.0)
                .into_iter()
                .chain(partner.map(|value| value.0))
                .min(),
        }?;
        let resolution = if anchor.partner.is_some() && primary.is_some() && partner.is_some() {
            CollectionNavigationAnchorResolution::DisplayUnit
        } else {
            primary.or(partner).unwrap().1
        };
        Some((
            position,
            resolution,
            primary.map(|value| value.0),
            partner.map(|value| value.0),
        ))
    });

    let (indices, anchor_resolution): (Vec<usize>, _) = match resolved_anchor {
        None => (
            (0..order.len()).collect(),
            CollectionNavigationAnchorResolution::Head,
        ),
        Some((position, resolution, primary, partner)) => {
            let mut indices = match direction {
                CollectionNavigationDirection::Forward => {
                    ((position + 1)..order.len()).collect::<Vec<_>>()
                }
                CollectionNavigationDirection::Backward => (0..position).rev().collect::<Vec<_>>(),
            };
            if tail != CollectionNavigationTail::Stop
                && !(shuffle.is_some() && tail == CollectionNavigationTail::Loop)
            {
                match direction {
                    CollectionNavigationDirection::Forward => {
                        indices.extend((0..=position).filter(|index| {
                            tail == CollectionNavigationTail::Loop
                                || (Some(*index) != primary && Some(*index) != partner)
                        }))
                    }
                    CollectionNavigationDirection::Backward => {
                        indices.extend(((position + 1)..order.len()).rev().filter(|index| {
                            tail == CollectionNavigationTail::Loop
                                || (Some(*index) != primary && Some(*index) != partner)
                        }))
                    }
                }
            }
            (indices, resolution)
        }
    };

    let matches_target = |kind| match target_kind {
        CollectionNavigationTargetKind::NavigableMedia => matches!(
            kind,
            CollectionResolvedKind::Image
                | CollectionResolvedKind::Video
                | CollectionResolvedKind::Audio
        ),
        CollectionNavigationTargetKind::StillImage => kind == CollectionResolvedKind::Image,
        CollectionNavigationTargetKind::Video => kind == CollectionResolvedKind::Video,
        CollectionNavigationTargetKind::Audio => kind == CollectionResolvedKind::Audio,
        CollectionNavigationTargetKind::OuterContainer => matches!(
            kind,
            CollectionResolvedKind::Folder
                | CollectionResolvedKind::Zip
                | CollectionResolvedKind::Pdf
                | CollectionResolvedKind::ConvertibleArchive
        ),
    };

    let mut visits = indices
        .into_iter()
        .map(|position| (order[position], None))
        .collect::<Vec<_>>();
    if tail == CollectionNavigationTail::Loop
        && let Some((round, next)) = shuffle.and_then(|shuffle| shuffle.next.as_ref())
    {
        visits.extend(next.iter().map(|index| (*index, Some(*round))));
    }
    let targets = visits
        .into_iter()
        .filter_map(|(index, shuffle_round)| {
            let entry = prepared.entries.get(index)?;
            if tried.contains(&entry.entry_id) {
                return None;
            }
            let CollectionSourcePreparation::Available { kind, .. } = &entry.availability else {
                return None;
            };
            matches_target(*kind).then(|| CollectionPreparedNavigationTarget {
                shuffle_round,
                entry_id: entry.entry_id,
                source_key: entry.source_key.clone(),
                source_path: entry.source_path.clone(),
                resolved_kind: *kind,
            })
        })
        .collect();

    CollectionPreparedNavigationCandidates {
        anchor_resolution,
        targets,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CollectionPrepareError {
    Cancelled,
    Unsupported(PathBuf),
    Access { path: PathBuf, message: String },
    Store(CollectionStoreError),
    Io(String),
}

impl std::fmt::Display for CollectionPrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("collection operation was cancelled"),
            Self::Unsupported(path) => {
                write!(f, "unsupported collection source: {}", path.display())
            }
            Self::Access { path, message } => {
                write!(
                    f,
                    "cannot inspect collection source {}: {message}",
                    path.display()
                )
            }
            Self::Store(error) => error.fmt(f),
            Self::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for CollectionPrepareError {}

impl From<CollectionStoreError> for CollectionPrepareError {
    fn from(value: CollectionStoreError) -> Self {
        Self::Store(value)
    }
}

/// Confirm 後のworker用。pathごとのI/Oはここだけが行い、UIは結果を受け取る。
pub(crate) fn prepare_collection_registrations(
    paths: &[PathBuf],
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize, usize),
) -> Vec<CollectionPreparedRegistration> {
    let perf_start = crate::perf::is_enabled().then(std::time::Instant::now);
    let total = paths.len();
    let mut prepared = Vec::with_capacity(total);
    for (index, path) in paths.iter().enumerate() {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        let result = match inspect_collection_source(path) {
            CollectionSourcePreparation::Available { kind, .. } => {
                CollectionRegistration::from_trusted_path(path, kind)
                    .map_err(CollectionPrepareError::Store)
            }
            CollectionSourcePreparation::Missing => {
                CollectionRegistration::from_trusted_path(path, CollectionResolvedKind::Unresolved)
                    .map_err(CollectionPrepareError::Store)
            }
            CollectionSourcePreparation::Unsupported => {
                Err(CollectionPrepareError::Unsupported(path.clone()))
            }
            CollectionSourcePreparation::AccessError(message) => {
                Err(CollectionPrepareError::Access {
                    path: path.clone(),
                    message,
                })
            }
        };
        prepared.push(CollectionPreparedRegistration {
            path: path.clone(),
            result,
        });
        progress(index + 1, total);
    }
    if let Some(start) = perf_start {
        crate::perf::event(
            "collection",
            "classify",
            None,
            0,
            &[
                (
                    "ms",
                    serde_json::Value::from(start.elapsed().as_secs_f64() * 1000.0),
                ),
                ("candidates", serde_json::Value::from(total)),
                ("completed", serde_json::Value::from(prepared.len())),
                (
                    "outcome",
                    serde_json::Value::from(if cancel.load(Ordering::Acquire) {
                        "cancelled"
                    } else {
                        "ok"
                    }),
                ),
            ],
        );
    }
    prepared
}

/// 最新DB snapshotからStandard/Manualの全件export順をworker内で解決する。
pub(crate) fn prepare_collection_export(
    snapshot: &CollectionSnapshot,
    display_order: &GridDisplayOrder,
    cancel: &AtomicBool,
    progress: impl FnMut(usize, usize),
) -> Result<CollectionExportPreparation, CollectionPrepareError> {
    let perf_start = crate::perf::is_enabled().then(std::time::Instant::now);
    let result = (|| {
        let prepared = prepare_collection_snapshot(snapshot, display_order, cancel, progress)?;
        Ok(CollectionExportPreparation {
            collection_id: prepared.collection_id,
            collection_revision: prepared.collection_revision,
            ordered_paths: Arc::from(
                prepared
                    .entries
                    .iter()
                    .map(|entry| entry.source_path.clone())
                    .collect::<Vec<_>>(),
            ),
            source_states: Arc::from(
                prepared
                    .entries
                    .iter()
                    .map(|entry| (entry.entry_id, entry.availability.clone()))
                    .collect::<Vec<_>>(),
            ),
        })
    })();
    if let Some(start) = perf_start {
        crate::perf::event(
            "collection",
            "export_prepare",
            None,
            0,
            &[
                (
                    "collection_id",
                    serde_json::Value::from(snapshot.collection_id().as_uuid().to_string()),
                ),
                ("revision", serde_json::Value::from(snapshot.revision())),
                ("entries", serde_json::Value::from(snapshot.entries.len())),
                (
                    "ms",
                    serde_json::Value::from(start.elapsed().as_secs_f64() * 1000.0),
                ),
                (
                    "outcome",
                    serde_json::Value::from(match &result {
                        Ok(_) => "ok",
                        Err(CollectionPrepareError::Cancelled) => "cancelled",
                        Err(_) => "error",
                    }),
                ),
            ],
        );
    }
    result
}

/// Inspect and order one actor snapshot without consulting UI state. This is the single
/// filesystem classification/order owner used by both the Phase 3 Grid and export.
pub(crate) fn prepare_collection_snapshot(
    snapshot: &CollectionSnapshot,
    display_order: &GridDisplayOrder,
    cancel: &AtomicBool,
    progress: impl FnMut(usize, usize),
) -> Result<CollectionPreparedSnapshot, CollectionPrepareError> {
    prepare_collection_snapshot_while(
        snapshot,
        display_order,
        || !cancel.load(Ordering::Acquire),
        progress,
    )
}

/// Remote requests combine their session and producer lifetimes without creating a polling
/// thread. Keep the ordering/classification implementation here and let the caller provide the
/// current predicate checked between filesystem entries.
pub(crate) fn prepare_collection_snapshot_while(
    snapshot: &CollectionSnapshot,
    display_order: &GridDisplayOrder,
    keep_running: impl FnMut() -> bool,
    progress: impl FnMut(usize, usize),
) -> Result<CollectionPreparedSnapshot, CollectionPrepareError> {
    prepare_collection_snapshot_with_io(
        snapshot,
        display_order,
        keep_running,
        progress,
        inspect_collection_source,
        missing_source_metadata,
    )
}

fn prepare_collection_snapshot_with_io(
    snapshot: &CollectionSnapshot,
    display_order: &GridDisplayOrder,
    mut keep_running: impl FnMut() -> bool,
    mut progress: impl FnMut(usize, usize),
    mut inspect_source: impl FnMut(&Path) -> CollectionSourcePreparation,
    mut probe: impl FnMut(&Path, MissingSourceProbe) -> Result<bool, std::io::ErrorKind>,
) -> Result<CollectionPreparedSnapshot, CollectionPrepareError> {
    let total = snapshot.entries.len();
    let mut facts = Vec::with_capacity(total);
    let mut prepared_by_id = std::collections::HashMap::with_capacity(total);
    let mut missing_cache = HashMap::new();
    let mut removable_missing_ids = HashSet::new();
    for (index, entry) in snapshot.entries.iter().enumerate() {
        if !keep_running() {
            return Err(CollectionPrepareError::Cancelled);
        }
        let state = inspect_source(&entry.source_path);
        if state == CollectionSourcePreparation::Missing
            && missing_source_is_removable(
                &entry.source_path,
                &mut missing_cache,
                &mut keep_running,
                &mut probe,
            )?
        {
            removable_missing_ids.insert(entry.id);
        }
        let (category, mtime, file_size) = match &state {
            CollectionSourcePreparation::Available {
                kind,
                mtime,
                file_size,
            } => (category_for_kind(*kind), *mtime, *file_size),
            CollectionSourcePreparation::Missing
            | CollectionSourcePreparation::Unsupported
            | CollectionSourcePreparation::AccessError(_) => {
                (category_for_kind(entry.resolved_kind), 0, None)
            }
        };
        facts.push(CollectionSortFacts {
            entry_id: entry.id,
            category_rank: category.rank(display_order),
            name: entry
                .source_path
                .file_name()
                .unwrap_or_else(|| entry.source_path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            mtime,
            file_size,
        });
        let item = grid_item_for_prepared_source(&entry.source_path, entry.resolved_kind, &state);
        let display_meta = match &state {
            CollectionSourcePreparation::Available {
                kind: CollectionResolvedKind::Folder,
                mtime,
                ..
            } => Some((*mtime, 0)),
            CollectionSourcePreparation::Available {
                mtime, file_size, ..
            } => Some((*mtime, file_size.unwrap_or(0))),
            CollectionSourcePreparation::Missing
            | CollectionSourcePreparation::Unsupported
            | CollectionSourcePreparation::AccessError(_) => Some((0, 0)),
        };
        prepared_by_id.insert(
            entry.id,
            PreparedCollectionEntry {
                entry_id: entry.id,
                source_key: entry.source_key.clone(),
                source_path: entry.source_path.clone(),
                availability: state,
                item,
                display_meta,
            },
        );
        progress(index + 1, total);
    }
    let order = effective_collection_order(snapshot, &facts)?;
    let entries = order
        .into_iter()
        .map(|id| {
            prepared_by_id
                .remove(&id)
                .ok_or(CollectionStoreError::InvalidOrder)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if !prepared_by_id.is_empty() {
        return Err(CollectionStoreError::InvalidOrder.into());
    }
    let auto_aspect_eligible_total = entries
        .iter()
        .filter(|entry| {
            !matches!(
                &entry.item,
                crate::grid_item::GridItem::CollectionPlaceholder { .. }
            )
        })
        .count();
    let removable_missing = entries
        .iter()
        .filter(|entry| removable_missing_ids.contains(&entry.entry_id))
        .map(|entry| CollectionRemovableMissingEntry {
            entry_id: entry.entry_id,
            source_path: entry.source_path.clone(),
        })
        .collect::<Vec<_>>();
    Ok(CollectionPreparedSnapshot {
        registered_total: snapshot.entries.len(),
        collection_id: snapshot.collection_id(),
        collection_revision: snapshot.revision(),
        collection_name: snapshot.definition.name.clone(),
        order_mode: snapshot.definition.order_mode,
        standard_sort: snapshot.definition.standard_sort,
        auto_aspect_eligible_total,
        removable_missing: Arc::from(removable_missing),
        entries: Arc::from(entries),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum MissingSourceProbe {
    SymlinkMetadata,
    Metadata,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MissingSourcePathState {
    Missing,
    Unavailable,
    Present { is_directory: bool },
}

fn missing_source_metadata(
    path: &Path,
    probe: MissingSourceProbe,
) -> Result<bool, std::io::ErrorKind> {
    match probe {
        MissingSourceProbe::SymlinkMetadata => std::fs::symlink_metadata(path),
        MissingSourceProbe::Metadata => std::fs::metadata(path),
    }
    .map(|metadata| metadata.is_dir())
    .map_err(|error| error.kind())
}

/// Walk from the root so an unreachable drive/share/link stops all sibling paths from
/// issuing further probes. This cache belongs to exactly one classification pass.
fn missing_source_is_removable(
    path: &Path,
    cache: &mut HashMap<PathBuf, MissingSourcePathState>,
    keep_running: &mut impl FnMut() -> bool,
    probe: &mut impl FnMut(&Path, MissingSourceProbe) -> Result<bool, std::io::ErrorKind>,
) -> Result<bool, CollectionPrepareError> {
    let mut components = path.components();
    if !matches!(components.next(), Some(Component::Prefix(_)))
        || components.next() != Some(Component::RootDir)
    {
        return Ok(false);
    }
    let mut current = PathBuf::new();
    let mut has_directory_ancestor = false;
    for component in path.components() {
        current.push(component.as_os_str());
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        let state = if let Some(state) = cache.get(&current) {
            *state
        } else {
            if !keep_running() {
                return Err(CollectionPrepareError::Cancelled);
            }
            let state = match probe(&current, MissingSourceProbe::SymlinkMetadata) {
                Ok(_) => {
                    if !keep_running() {
                        return Err(CollectionPrepareError::Cancelled);
                    }
                    MissingSourcePathState::Present {
                        is_directory: probe(&current, MissingSourceProbe::Metadata)
                            .unwrap_or(false),
                    }
                }
                Err(std::io::ErrorKind::NotFound) => MissingSourcePathState::Missing,
                Err(_) => MissingSourcePathState::Unavailable,
            };
            cache.insert(current.clone(), state);
            state
        };
        match state {
            MissingSourcePathState::Missing => return Ok(has_directory_ancestor),
            MissingSourcePathState::Unavailable
            | MissingSourcePathState::Present {
                is_directory: false,
            } => return Ok(false),
            MissingSourcePathState::Present { is_directory: true } => {
                has_directory_ancestor = true;
            }
        }
    }
    // Every component, including the registered source itself, exists now: the source came back
    // after classification. Only a proven missing component below a reachable directory qualifies.
    Ok(false)
}

fn grid_item_for_prepared_source(
    path: &Path,
    last_known_kind: CollectionResolvedKind,
    state: &CollectionSourcePreparation,
) -> crate::grid_item::GridItem {
    use crate::grid_item::GridItem;
    let CollectionSourcePreparation::Available { kind, .. } = state else {
        return GridItem::CollectionPlaceholder {
            path: path.to_path_buf(),
            last_known_kind,
            reason: match state {
                CollectionSourcePreparation::Missing => {
                    crate::grid_item::CollectionPlaceholderReason::Missing
                }
                CollectionSourcePreparation::Unsupported => {
                    crate::grid_item::CollectionPlaceholderReason::Unsupported
                }
                CollectionSourcePreparation::AccessError(_) => {
                    crate::grid_item::CollectionPlaceholderReason::AccessError
                }
                CollectionSourcePreparation::Available { .. } => unreachable!(),
            },
        };
    };
    match kind {
        CollectionResolvedKind::Image => GridItem::Image(path.to_path_buf()),
        CollectionResolvedKind::Video => GridItem::Video(path.to_path_buf()),
        CollectionResolvedKind::Audio => GridItem::Audio(path.to_path_buf()),
        CollectionResolvedKind::Folder => GridItem::Folder(path.to_path_buf()),
        CollectionResolvedKind::Zip => GridItem::ZipFile(path.to_path_buf()),
        CollectionResolvedKind::Pdf => GridItem::PdfFile(path.to_path_buf()),
        CollectionResolvedKind::ConvertibleArchive => {
            let format = path
                .extension()
                .and_then(|extension| extension.to_str())
                .and_then(crate::archive_converter::ArchiveFormat::from_extension)
                .expect("available convertible source was classified from its extension");
            GridItem::ConvertibleArchive {
                path: path.to_path_buf(),
                format,
            }
        }
        CollectionResolvedKind::Unresolved => GridItem::CollectionPlaceholder {
            path: path.to_path_buf(),
            last_known_kind,
            reason: crate::grid_item::CollectionPlaceholderReason::Unsupported,
        },
    }
}

pub(crate) fn write_collection_export_atomic(
    destination: &Path,
    contents: &[u8],
    cancel: &AtomicBool,
) -> Result<(), CollectionPrepareError> {
    write_collection_export_atomic_with(destination, contents, cancel, replace_file_atomic)
}

fn write_collection_export_atomic_with(
    destination: &Path,
    contents: &[u8],
    cancel: &AtomicBool,
    replace: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), CollectionPrepareError> {
    if cancel.load(Ordering::Acquire) {
        return Err(CollectionPrepareError::Cancelled);
    }
    let parent = destination.parent().ok_or_else(|| {
        CollectionPrepareError::Io("export destination has no parent directory".into())
    })?;
    let file_name = destination
        .file_name()
        .ok_or_else(|| CollectionPrepareError::Io("export destination has no file name".into()))?;
    let temp_name = format!(
        ".{}.miv-collection-{}.tmp",
        file_name.to_string_lossy(),
        uuid::Uuid::new_v4()
    );
    let temp_path = parent.join(temp_name);
    let mut cleanup = TempExportFile(Some(temp_path.clone()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)
        .map_err(|error| CollectionPrepareError::Io(error.to_string()))?;
    file.write_all(contents)
        .and_then(|_| file.flush())
        .and_then(|_| file.sync_all())
        .map_err(|error| CollectionPrepareError::Io(error.to_string()))?;
    drop(file);
    if cancel.load(Ordering::Acquire) {
        return Err(CollectionPrepareError::Cancelled);
    }
    replace(&temp_path, destination)
        .map_err(|error| CollectionPrepareError::Io(error.to_string()))?;
    cleanup.0 = None;
    Ok(())
}

pub(crate) fn inspect_collection_source(path: &Path) -> CollectionSourcePreparation {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return CollectionSourcePreparation::Missing;
        }
        Err(error) => return CollectionSourcePreparation::AccessError(error.to_string()),
    };
    let mtime = crate::ui_helpers::mtime_secs(&metadata);
    if metadata.is_dir() {
        return CollectionSourcePreparation::Available {
            kind: CollectionResolvedKind::Folder,
            mtime,
            file_size: None,
        };
    }
    if !metadata.is_file() {
        return CollectionSourcePreparation::Unsupported;
    }
    let Some(extension) = path.extension().and_then(|value| value.to_str()) else {
        return CollectionSourcePreparation::Unsupported;
    };
    let extension = extension.to_ascii_lowercase();
    let kind = if crate::folder_tree::is_recognized_image_ext(&extension) {
        CollectionResolvedKind::Image
    } else if crate::folder_tree::SUPPORTED_VIDEO_EXTENSIONS.contains(&extension.as_str()) {
        CollectionResolvedKind::Video
    } else if crate::folder_tree::is_audio_ext(&extension) {
        CollectionResolvedKind::Audio
    } else if crate::folder_tree::is_zip_extension(&extension) {
        CollectionResolvedKind::Zip
    } else if crate::folder_tree::is_paged_document_path(path) {
        CollectionResolvedKind::Pdf
    } else if crate::archive_converter::ArchiveFormat::from_extension(&extension).is_some() {
        CollectionResolvedKind::ConvertibleArchive
    } else {
        return CollectionSourcePreparation::Unsupported;
    };
    CollectionSourcePreparation::Available {
        kind,
        mtime,
        file_size: Some(metadata.len().min(i64::MAX as u64) as i64),
    }
}

fn category_for_kind(kind: CollectionResolvedKind) -> CollectionPreparedCategory {
    match kind {
        CollectionResolvedKind::Folder => {
            CollectionPreparedCategory::Display(GridItemDisplayKind::Folder)
        }
        CollectionResolvedKind::Zip
        | CollectionResolvedKind::Pdf
        | CollectionResolvedKind::ConvertibleArchive => {
            CollectionPreparedCategory::Display(GridItemDisplayKind::Archive)
        }
        CollectionResolvedKind::Image => {
            CollectionPreparedCategory::Display(GridItemDisplayKind::Image)
        }
        CollectionResolvedKind::Video | CollectionResolvedKind::Audio => {
            CollectionPreparedCategory::Display(GridItemDisplayKind::VideoAudio)
        }
        CollectionResolvedKind::Unresolved => CollectionPreparedCategory::UnresolvedTail,
    }
}

struct TempExportFile(Option<PathBuf>);

impl Drop for TempExportFile {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(windows)]
fn replace_file_atomic(temp: &Path, destination: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::PCWSTR;
    let temp: Vec<u16> = temp.as_os_str().encode_wide().chain([0]).collect();
    let destination: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        MoveFileExW(
            PCWSTR(temp.as_ptr()),
            PCWSTR(destination.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|error| std::io::Error::other(error.to_string()))
}

#[cfg(not(windows))]
fn replace_file_atomic(temp: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::rename(temp, destination)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::collection_store::{
        CollectionDefinition, CollectionEntry, CollectionId, CollectionOrderMode,
        CollectionResolvedKind, CollectionSourcePath,
    };
    use crate::settings::SortOrder;

    fn entry(path: &Path, kind: CollectionResolvedKind, position: u64) -> CollectionEntry {
        let source = CollectionSourcePath::from_trusted(path).unwrap();
        CollectionEntry {
            id: CollectionEntryId::new(),
            collection_id: CollectionId::new(),
            source_path: source.path().to_path_buf(),
            source_key: source.key().clone(),
            resolved_kind: kind,
            manual_position: position,
        }
    }

    fn snapshot(
        entries: Vec<CollectionEntry>,
        mode: CollectionOrderMode,
        sort: SortOrder,
    ) -> CollectionSnapshot {
        let collection_id = CollectionId::new();
        let entries = entries
            .into_iter()
            .enumerate()
            .map(|(index, mut entry)| {
                entry.collection_id = collection_id;
                entry.manual_position = index as u64;
                entry
            })
            .collect::<Vec<_>>();
        CollectionSnapshot {
            catalog_revision: 4,
            definition: CollectionDefinition {
                id: collection_id,
                name: "Export".into(),
                order_mode: mode,
                standard_sort: sort,
                shuffle_seed: 0,
                revision: 7,
            },
            entries: Arc::from(entries),
        }
    }

    fn prepared_entry(path: &Path, kind: CollectionResolvedKind) -> PreparedCollectionEntry {
        let source = CollectionSourcePath::from_trusted(path).unwrap();
        let availability = CollectionSourcePreparation::Available {
            kind,
            mtime: 1,
            file_size: Some(1),
        };
        PreparedCollectionEntry {
            entry_id: CollectionEntryId::new(),
            source_key: source.key().clone(),
            source_path: path.to_path_buf(),
            item: grid_item_for_prepared_source(path, kind, &availability),
            availability,
            display_meta: Some((1, 1)),
        }
    }

    fn navigation_snapshot(entries: Vec<PreparedCollectionEntry>) -> CollectionPreparedSnapshot {
        CollectionPreparedSnapshot {
            registered_total: entries.len(),
            collection_id: CollectionId::new(),
            collection_revision: 9,
            collection_name: "Navigation".into(),
            order_mode: CollectionOrderMode::Manual,
            standard_sort: SortOrder::FileName,
            auto_aspect_eligible_total: entries
                .iter()
                .filter(|entry| {
                    !matches!(
                        &entry.item,
                        crate::grid_item::GridItem::CollectionPlaceholder { .. }
                    )
                })
                .count(),
            removable_missing: Arc::from([]),
            entries: Arc::from(entries),
        }
    }

    fn identity(entry: &PreparedCollectionEntry) -> CollectionNavigationEntryIdentity {
        CollectionNavigationEntryIdentity {
            entry_id: entry.entry_id,
            source_key: entry.source_key.clone(),
        }
    }

    #[test]
    fn shuffled_collection_navigation_uses_positions_and_preserves_listing() {
        let prepared = navigation_snapshot(
            (0..5)
                .map(|index| {
                    prepared_entry(
                        &PathBuf::from(format!("C:/shuffle/{index}.jpg")),
                        if index == 1 {
                            CollectionResolvedKind::Video
                        } else {
                            CollectionResolvedKind::Image
                        },
                    )
                })
                .collect(),
        );
        let anchor = CollectionNavigationAnchor {
            primary: identity(&prepared.entries[3]),
            partner: Some(identity(&prepared.entries[0])),
        };
        let shuffle = CollectionNavigationShuffle {
            order: Arc::from([3, 0, 4, 2]),
            next: None,
        };
        for (direction, tail, expected) in [
            (
                CollectionNavigationDirection::Forward,
                CollectionNavigationTail::Stop,
                vec![4, 2],
            ),
            (
                CollectionNavigationDirection::Backward,
                CollectionNavigationTail::WrapExcludingCurrent,
                vec![2, 4],
            ),
        ] {
            let result = resolve_prepared_collection_navigation(
                &prepared,
                Some(&anchor),
                direction,
                CollectionNavigationTargetKind::NavigableMedia,
                tail,
                &HashSet::new(),
                Some(&shuffle),
            );
            assert_eq!(
                result
                    .targets
                    .iter()
                    .map(|target| target.entry_id)
                    .collect::<Vec<_>>(),
                expected
                    .into_iter()
                    .map(|index| prepared.entries[index].entry_id)
                    .collect::<Vec<_>>()
            );
        }
        assert!(prepared.entries[0].source_path.ends_with("0.jpg"));
    }

    #[test]
    fn shuffled_collection_loop_carries_round_after_remaining_candidates() {
        let prepared = navigation_snapshot(
            (0..4)
                .map(|index| {
                    prepared_entry(
                        &PathBuf::from(format!("C:/shuffle/{index}.jpg")),
                        CollectionResolvedKind::Image,
                    )
                })
                .collect(),
        );
        let anchor = CollectionNavigationAnchor {
            primary: identity(&prepared.entries[0]),
            partner: None,
        };
        let round = crate::slideshow_shuffle::ShuffleRound {
            from_seed: 10,
            seed: 20,
            last: [None; 2],
        };
        let shuffle = CollectionNavigationShuffle {
            order: Arc::from([3, 0, 2, 1]),
            next: Some((round, Arc::from([1, 3, 0, 2]))),
        };
        let tried = HashSet::from([prepared.entries[2].entry_id]);
        let result = resolve_prepared_collection_navigation(
            &prepared,
            Some(&anchor),
            CollectionNavigationDirection::Forward,
            CollectionNavigationTargetKind::StillImage,
            CollectionNavigationTail::Loop,
            &tried,
            Some(&shuffle),
        );
        assert_eq!(
            result
                .targets
                .iter()
                .map(|target| target.entry_id)
                .collect::<Vec<_>>(),
            [1, 1, 3, 0].map(|index| prepared.entries[index].entry_id)
        );
        assert_eq!(result.targets[0].shuffle_round, None);
        assert!(
            result.targets[1..]
                .iter()
                .all(|target| target.shuffle_round == Some(round))
        );
    }

    #[derive(Default)]
    struct MissingSourceIo {
        results: HashMap<(PathBuf, MissingSourceProbe), Result<bool, std::io::ErrorKind>>,
        calls: Vec<(PathBuf, MissingSourceProbe)>,
    }

    impl MissingSourceIo {
        fn set(
            &mut self,
            path: &str,
            probe: MissingSourceProbe,
            result: Result<bool, std::io::ErrorKind>,
        ) {
            self.results.insert((PathBuf::from(path), probe), result);
        }

        fn probe(
            &mut self,
            path: &Path,
            probe: MissingSourceProbe,
        ) -> Result<bool, std::io::ErrorKind> {
            let key = (path.to_path_buf(), probe);
            self.calls.push(key.clone());
            self.results.get(&key).copied().unwrap_or(Ok(true))
        }
    }

    #[test]
    fn removable_missing_accepts_nearest_reachable_directory() {
        use std::io::ErrorKind::NotFound;
        for (missing, path) in [
            (r"C:\parent\a.jpg", r"C:\parent\a.jpg"),
            (r"C:\parent\gone", r"C:\parent\gone\nested\a.jpg"),
            (r"C:\live-junction\gone", r"C:\live-junction\gone\a.jpg"),
        ] {
            let mut io = MissingSourceIo::default();
            io.set(missing, MissingSourceProbe::SymlinkMetadata, Err(NotFound));
            assert!(
                missing_source_is_removable(
                    Path::new(path),
                    &mut HashMap::new(),
                    &mut || true,
                    &mut |path, probe| io.probe(path, probe),
                )
                .unwrap()
            );
            assert_eq!(io.calls.last().unwrap().0, Path::new(missing));
            assert!(
                !io.calls
                    .contains(&(PathBuf::from(missing), MissingSourceProbe::Metadata))
            );
        }
    }

    #[test]
    fn removable_missing_rejects_sources_that_reappeared_after_classification() {
        // Classified Missing, but by the time the ancestors are probed the source exists again
        // (as a folder or as a file). Neither may be offered for bulk removal.
        for leaf_is_directory in [true, false] {
            let mut io = MissingSourceIo::default();
            io.set(
                r"C:\parent\back",
                MissingSourceProbe::SymlinkMetadata,
                Ok(leaf_is_directory),
            );
            io.set(
                r"C:\parent\back",
                MissingSourceProbe::Metadata,
                Ok(leaf_is_directory),
            );
            assert!(
                !missing_source_is_removable(
                    Path::new(r"C:\parent\back"),
                    &mut HashMap::new(),
                    &mut || true,
                    &mut |path, probe| io.probe(path, probe),
                )
                .unwrap(),
                "leaf_is_directory={leaf_is_directory}"
            );
        }
    }

    #[test]
    fn removable_missing_rejects_unreachable_roots_and_links_without_sibling_io() {
        use std::io::ErrorKind::{NotFound, PermissionDenied};
        for (boundary, probe, error, first, second) in [
            (
                r"Q:\",
                MissingSourceProbe::SymlinkMetadata,
                NotFound,
                r"Q:\album\a.jpg",
                r"Q:\other\b.jpg",
            ),
            (
                r"\\server\share\",
                MissingSourceProbe::SymlinkMetadata,
                NotFound,
                r"\\server\share\album\a.jpg",
                r"\\server\share\other\b.jpg",
            ),
            (
                r"C:\parent\junction",
                MissingSourceProbe::Metadata,
                NotFound,
                r"C:\parent\junction\a.jpg",
                r"C:\parent\junction\b.jpg",
            ),
            (
                r"C:\parent",
                MissingSourceProbe::SymlinkMetadata,
                PermissionDenied,
                r"C:\parent\a.jpg",
                r"C:\parent\b.jpg",
            ),
            (
                r"C:\parent",
                MissingSourceProbe::Metadata,
                PermissionDenied,
                r"C:\parent\a.jpg",
                r"C:\parent\b.jpg",
            ),
        ] {
            let mut io = MissingSourceIo::default();
            io.set(boundary, probe, Err(error));
            let mut cache = HashMap::new();
            for path in [first, second, boundary] {
                let calls_before = io.calls.len();
                assert!(
                    !missing_source_is_removable(
                        Path::new(path),
                        &mut cache,
                        &mut || true,
                        &mut |path, probe| io.probe(path, probe),
                    )
                    .unwrap(),
                    "{path}"
                );
                if path != first {
                    assert_eq!(io.calls.len(), calls_before, "{path}");
                }
            }
            assert!(io.calls.iter().all(|(path, _)| path != Path::new(first)));
        }
    }

    #[test]
    fn removable_missing_rejects_non_directory_ancestor_and_non_absolute_paths() {
        let mut io = MissingSourceIo::default();
        io.set(r"C:\parent", MissingSourceProbe::Metadata, Ok(false));
        assert!(
            !missing_source_is_removable(
                Path::new(r"C:\parent\a.jpg"),
                &mut HashMap::new(),
                &mut || true,
                &mut |path, probe| io.probe(path, probe),
            )
            .unwrap()
        );
        for path in [r"parent\a.jpg", r"C:parent\a.jpg", r"\parent\a.jpg"] {
            assert!(
                !missing_source_is_removable(
                    Path::new(path),
                    &mut HashMap::new(),
                    &mut || panic!("relative paths must not check I/O cancellation"),
                    &mut |_, _| panic!("relative paths must not issue I/O"),
                )
                .unwrap()
            );
        }
    }

    #[test]
    fn removable_missing_checks_cancellation_before_every_probe() {
        let path = Path::new(r"C:\parent\a.jpg");
        // Root, parent and leaf each have a non-following and following probe.
        for allowed_probes in 0..6 {
            let calls = std::cell::Cell::new(0);
            let mut cache = HashMap::new();
            assert_eq!(
                missing_source_is_removable(
                    path,
                    &mut cache,
                    &mut || calls.get() < allowed_probes,
                    &mut |_, _| {
                        calls.set(calls.get() + 1);
                        Ok(true)
                    },
                ),
                Err(CollectionPrepareError::Cancelled)
            );
            assert_eq!(calls.get(), allowed_probes);
        }
    }

    #[test]
    fn prepared_removable_missing_is_missing_only_and_in_effective_order() {
        let entries = vec![
            entry(
                Path::new(r"C:\parent\z.jpg"),
                CollectionResolvedKind::Image,
                0,
            ),
            entry(
                Path::new(r"C:\parent\denied.jpg"),
                CollectionResolvedKind::Image,
                1,
            ),
            entry(
                Path::new(r"C:\parent\unsupported.txt"),
                CollectionResolvedKind::Image,
                2,
            ),
            entry(
                Path::new(r"C:\parent\a.jpg"),
                CollectionResolvedKind::Image,
                3,
            ),
        ];
        for mode in [CollectionOrderMode::Manual, CollectionOrderMode::Standard] {
            let snapshot = snapshot(entries.clone(), mode, SortOrder::FileName);
            let mut io = MissingSourceIo::default();
            for path in [r"C:\parent\z.jpg", r"C:\parent\a.jpg"] {
                io.set(
                    path,
                    MissingSourceProbe::SymlinkMetadata,
                    Err(std::io::ErrorKind::NotFound),
                );
            }
            let prepared = prepare_collection_snapshot_with_io(
                &snapshot,
                &GridDisplayOrder::default(),
                || true,
                |_, _| {},
                |path| match path.file_name().unwrap().to_str().unwrap() {
                    "denied.jpg" => CollectionSourcePreparation::AccessError("denied".into()),
                    "unsupported.txt" => CollectionSourcePreparation::Unsupported,
                    _ => CollectionSourcePreparation::Missing,
                },
                |path, probe| io.probe(path, probe),
            )
            .unwrap();
            let order = if mode == CollectionOrderMode::Manual {
                [0, 3]
            } else {
                [3, 0]
            };
            assert_eq!(
                prepared.removable_missing.as_ref(),
                order.map(|index| CollectionRemovableMissingEntry {
                    entry_id: entries[index].id,
                    source_path: entries[index].source_path.clone(),
                })
            );
            assert!(io.calls.iter().all(|(path, _)| {
                path != &entries[1].source_path && path != &entries[2].source_path
            }));
        }
    }

    #[test]
    fn prepared_removable_missing_cache_is_shared_only_within_one_prepare() {
        let snapshot = snapshot(
            vec![
                entry(
                    Path::new(r"C:\parent\gone\a.jpg"),
                    CollectionResolvedKind::Image,
                    0,
                ),
                entry(
                    Path::new(r"C:\parent\gone\b.jpg"),
                    CollectionResolvedKind::Image,
                    1,
                ),
            ],
            CollectionOrderMode::Manual,
            SortOrder::FileName,
        );
        let mut io = MissingSourceIo::default();
        io.set(
            r"C:\parent\gone",
            MissingSourceProbe::SymlinkMetadata,
            Err(std::io::ErrorKind::NotFound),
        );
        for pass in 1..=2 {
            let prepared = prepare_collection_snapshot_with_io(
                &snapshot,
                &GridDisplayOrder::default(),
                || true,
                |_, _| {},
                |_| CollectionSourcePreparation::Missing,
                |path, probe| io.probe(path, probe),
            )
            .unwrap();
            assert_eq!(prepared.removable_missing.len(), 2);
            assert_eq!(io.calls.len(), pass * 5);
            let unique = io.calls.iter().collect::<HashSet<_>>();
            assert_eq!(unique.len(), 5);
            for probe in unique {
                assert_eq!(io.calls.iter().filter(|call| *call == probe).count(), pass);
            }
        }
    }

    #[test]
    fn prepared_removable_missing_cancellation_does_not_publish_partial_snapshot() {
        let snapshot = snapshot(
            vec![entry(
                Path::new(r"C:\parent\a.jpg"),
                CollectionResolvedKind::Image,
                0,
            )],
            CollectionOrderMode::Manual,
            SortOrder::FileName,
        );
        let calls = std::cell::Cell::new(0);
        let result = prepare_collection_snapshot_with_io(
            &snapshot,
            &GridDisplayOrder::default(),
            || calls.get() == 0,
            |_, _| panic!("cancelled classification must not publish progress"),
            |_| CollectionSourcePreparation::Missing,
            |_, _| {
                calls.set(calls.get() + 1);
                Ok(true)
            },
        );
        assert_eq!(result, Err(CollectionPrepareError::Cancelled));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn prepared_removable_missing_includes_sources_under_renamed_directory() {
        let temp = tempfile::tempdir().unwrap();
        let original = temp.path().join("original");
        let renamed = temp.path().join("renamed");
        std::fs::create_dir(&original).unwrap();
        std::fs::write(original.join("page.jpg"), b"source").unwrap();
        let missing = original.join("page.jpg");
        let snapshot = snapshot(
            vec![entry(&missing, CollectionResolvedKind::Image, 0)],
            CollectionOrderMode::Manual,
            SortOrder::FileName,
        );
        std::fs::rename(original, &renamed).unwrap();
        let prepared = prepare_collection_snapshot(
            &snapshot,
            &GridDisplayOrder::default(),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        assert_eq!(prepared.removable_missing.len(), 1);
        assert_eq!(prepared.removable_missing[0].source_path, missing);
        assert_eq!(std::fs::read(renamed.join("page.jpg")).unwrap(), b"source");
    }

    #[test]
    fn prepared_removable_missing_survives_archive_and_display_projection() {
        use crate::file_type_visibility::FileTypeVisibility;
        let temp = tempfile::tempdir().unwrap();
        let hidden_image = temp.path().join("missing.png");
        let hidden_archive = temp.path().join("missing.zip");
        let snapshot = snapshot(
            vec![
                entry(&hidden_image, CollectionResolvedKind::Image, 0),
                entry(&hidden_archive, CollectionResolvedKind::Zip, 1),
            ],
            CollectionOrderMode::Manual,
            SortOrder::FileName,
        );
        let cancel = AtomicBool::new(false);
        let mut prepared = prepare_collection_snapshot(
            &snapshot,
            &GridDisplayOrder::default(),
            &cancel,
            |_, _| {},
        )
        .unwrap();
        let original = Arc::clone(&prepared.removable_missing);
        assert_eq!(original.len(), 2);
        let policy = FileTypeVisibility {
            excluded_extensions: ["png".to_owned(), "zip".to_owned()].into_iter().collect(),
            ..Default::default()
        };
        let display_only = crate::app::collection_grid::project_collection_display_snapshot(
            prepared.clone(),
            &policy,
        );
        assert!(display_only.entries.is_empty());
        assert!(Arc::ptr_eq(&original, &display_only.removable_missing));
        let mut archive_projection =
            crate::archive_visibility::ArchiveVisibilityProjection::new(&policy, &cancel);
        prepared.entries = Arc::from(
            prepared
                .entries
                .iter()
                .filter(|entry| archive_projection.allows_item(&entry.item))
                .cloned()
                .collect::<Vec<_>>(),
        );
        assert!(prepared.entries.is_empty());
        assert!(Arc::ptr_eq(&original, &prepared.removable_missing));
        let projected =
            crate::app::collection_grid::project_collection_display_snapshot(prepared, &policy);
        assert!(projected.entries.is_empty());
        assert!(Arc::ptr_eq(&original, &projected.removable_missing));
        assert_eq!(projected.removable_missing[0].source_path, hidden_image);
        assert_eq!(projected.removable_missing[1].source_path, hidden_archive);
    }

    #[test]
    fn prepared_manual_wrap_follows_latest_order_and_excludes_the_display_unit() {
        let original = navigation_snapshot(vec![
            prepared_entry(Path::new(r"C:\wrap\a.jpg"), CollectionResolvedKind::Image),
            prepared_entry(Path::new(r"C:\wrap\b.jpg"), CollectionResolvedKind::Image),
            prepared_entry(Path::new(r"C:\wrap\c.mp4"), CollectionResolvedKind::Video),
            prepared_entry(Path::new(r"C:\wrap\d.mp3"), CollectionResolvedKind::Audio),
        ]);
        let latest = navigation_snapshot(vec![
            original.entries[2].clone(),
            original.entries[0].clone(),
            original.entries[3].clone(),
            original.entries[1].clone(),
        ]);
        for (position, direction, expected) in [
            (3, CollectionNavigationDirection::Forward, vec![0, 1, 2]),
            (0, CollectionNavigationDirection::Backward, vec![3, 2, 1]),
        ] {
            let anchor = CollectionNavigationAnchor {
                primary: identity(&latest.entries[position]),
                partner: None,
            };
            let result = resolve_prepared_collection_navigation(
                &latest,
                Some(&anchor),
                direction,
                CollectionNavigationTargetKind::NavigableMedia,
                CollectionNavigationTail::WrapExcludingCurrent,
                &std::collections::HashSet::new(),
                None,
            );
            assert_eq!(
                result
                    .targets
                    .iter()
                    .map(|target| target.entry_id)
                    .collect::<Vec<_>>(),
                expected
                    .into_iter()
                    .map(|index| latest.entries[index].entry_id)
                    .collect::<Vec<_>>()
            );
        }
        // Source-key fallback for a re-registered partner must exclude it just like an ID match.
        let anchor = CollectionNavigationAnchor {
            primary: identity(&latest.entries[3]),
            partner: Some(CollectionNavigationEntryIdentity {
                entry_id: CollectionEntryId::new(),
                source_key: latest.entries[0].source_key.clone(),
            }),
        };
        for (direction, expected) in [
            (CollectionNavigationDirection::Forward, vec![1, 2]),
            (CollectionNavigationDirection::Backward, vec![2, 1]),
        ] {
            let result = resolve_prepared_collection_navigation(
                &latest,
                Some(&anchor),
                direction,
                CollectionNavigationTargetKind::NavigableMedia,
                CollectionNavigationTail::WrapExcludingCurrent,
                &std::collections::HashSet::new(),
                None,
            );
            assert_eq!(
                result
                    .targets
                    .iter()
                    .map(|target| target.entry_id)
                    .collect::<Vec<_>>(),
                expected
                    .into_iter()
                    .map(|index| latest.entries[index].entry_id)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn prepared_manual_wrap_cannot_revisit_single_media_or_a_single_spread() {
        for kinds in [
            vec![CollectionResolvedKind::Image],
            vec![CollectionResolvedKind::Video],
            vec![CollectionResolvedKind::Audio],
            vec![CollectionResolvedKind::Image, CollectionResolvedKind::Image],
        ] {
            let prepared = navigation_snapshot(
                kinds
                    .iter()
                    .enumerate()
                    .map(|(index, kind)| {
                        prepared_entry(&PathBuf::from(format!(r"C:\wrap\{index}.jpg")), *kind)
                    })
                    .collect(),
            );
            let anchor = CollectionNavigationAnchor {
                primary: identity(&prepared.entries[0]),
                partner: prepared.entries.get(1).map(identity),
            };
            for direction in [
                CollectionNavigationDirection::Forward,
                CollectionNavigationDirection::Backward,
            ] {
                let result = resolve_prepared_collection_navigation(
                    &prepared,
                    Some(&anchor),
                    direction,
                    CollectionNavigationTargetKind::NavigableMedia,
                    CollectionNavigationTail::WrapExcludingCurrent,
                    &std::collections::HashSet::new(),
                    None,
                );
                assert!(result.targets.is_empty(), "{kinds:?}, {direction:?}");
            }
            // Automatic forward looping retains its existing replay-current contract.
            assert!(
                !resolve_prepared_collection_navigation(
                    &prepared,
                    Some(&anchor),
                    CollectionNavigationDirection::Forward,
                    CollectionNavigationTargetKind::NavigableMedia,
                    CollectionNavigationTail::Loop,
                    &std::collections::HashSet::new(),
                    None,
                )
                .targets
                .is_empty()
            );
        }
    }

    #[test]
    fn prepared_manual_wrap_exhausts_missing_and_rejected_candidates_without_revisiting_current() {
        let mut unavailable = prepared_entry(
            Path::new(r"C:\wrap\missing.jpg"),
            CollectionResolvedKind::Image,
        );
        unavailable.availability = CollectionSourcePreparation::Missing;
        let prepared = navigation_snapshot(vec![
            unavailable,
            prepared_entry(
                Path::new(r"C:\wrap\current.jpg"),
                CollectionResolvedKind::Image,
            ),
            prepared_entry(
                Path::new(r"C:\wrap\rejected.mp4"),
                CollectionResolvedKind::Video,
            ),
        ]);
        let anchor = CollectionNavigationAnchor {
            primary: identity(&prepared.entries[1]),
            partner: None,
        };
        let tried = std::collections::HashSet::from([prepared.entries[2].entry_id]);
        for direction in [
            CollectionNavigationDirection::Forward,
            CollectionNavigationDirection::Backward,
        ] {
            let result = resolve_prepared_collection_navigation(
                &prepared,
                Some(&anchor),
                direction,
                CollectionNavigationTargetKind::NavigableMedia,
                CollectionNavigationTail::WrapExcludingCurrent,
                &tried,
                None,
            );
            assert!(result.targets.is_empty());
        }
    }

    #[test]
    fn prepared_navigation_uses_media_filter_direction_tail_and_tried_ids() {
        let entries = vec![
            prepared_entry(Path::new(r"C:\nav\a.jpg"), CollectionResolvedKind::Image),
            prepared_entry(Path::new(r"C:\nav\folder"), CollectionResolvedKind::Folder),
            prepared_entry(Path::new(r"C:\nav\b.mp4"), CollectionResolvedKind::Video),
            prepared_entry(Path::new(r"C:\nav\c.mp3"), CollectionResolvedKind::Audio),
        ];
        let anchor = CollectionNavigationAnchor {
            primary: identity(&entries[0]),
            partner: None,
        };
        let prepared = navigation_snapshot(entries);
        let mut tried = std::collections::HashSet::new();
        let forward = resolve_prepared_collection_navigation(
            &prepared,
            Some(&anchor),
            CollectionNavigationDirection::Forward,
            CollectionNavigationTargetKind::NavigableMedia,
            CollectionNavigationTail::Stop,
            &tried,
            None,
        );
        assert_eq!(
            forward
                .targets
                .iter()
                .map(|target| target.resolved_kind)
                .collect::<Vec<_>>(),
            [CollectionResolvedKind::Video, CollectionResolvedKind::Audio]
        );
        tried.insert(forward.targets[0].entry_id);
        let after_failure = resolve_prepared_collection_navigation(
            &prepared,
            Some(&anchor),
            CollectionNavigationDirection::Forward,
            CollectionNavigationTargetKind::NavigableMedia,
            CollectionNavigationTail::Stop,
            &tried,
            None,
        );
        assert_eq!(after_failure.targets.len(), 1);
        assert_eq!(
            after_failure.targets[0].resolved_kind,
            CollectionResolvedKind::Audio
        );

        let tail_anchor = CollectionNavigationAnchor {
            primary: identity(prepared.entries.last().unwrap()),
            partner: None,
        };
        assert!(
            resolve_prepared_collection_navigation(
                &prepared,
                Some(&tail_anchor),
                CollectionNavigationDirection::Forward,
                CollectionNavigationTargetKind::Audio,
                CollectionNavigationTail::Stop,
                &std::collections::HashSet::new(),
                None,
            )
            .targets
            .is_empty()
        );
        assert_eq!(
            resolve_prepared_collection_navigation(
                &prepared,
                Some(&tail_anchor),
                CollectionNavigationDirection::Forward,
                CollectionNavigationTargetKind::StillImage,
                CollectionNavigationTail::Loop,
                &std::collections::HashSet::new(),
                None,
            )
            .targets[0]
                .resolved_kind,
            CollectionResolvedKind::Image
        );
    }

    #[test]
    fn prepared_navigation_resolves_id_then_source_then_head_and_spread_edges() {
        let entries = vec![
            prepared_entry(Path::new(r"C:\spread\a.jpg"), CollectionResolvedKind::Image),
            prepared_entry(Path::new(r"C:\spread\b.jpg"), CollectionResolvedKind::Image),
            prepared_entry(Path::new(r"C:\spread\c.jpg"), CollectionResolvedKind::Image),
            prepared_entry(Path::new(r"C:\spread\d.jpg"), CollectionResolvedKind::Image),
        ];
        let spread = CollectionNavigationAnchor {
            primary: identity(&entries[1]),
            partner: Some(identity(&entries[2])),
        };
        let prepared = navigation_snapshot(entries);
        let forward = resolve_prepared_collection_navigation(
            &prepared,
            Some(&spread),
            CollectionNavigationDirection::Forward,
            CollectionNavigationTargetKind::StillImage,
            CollectionNavigationTail::Stop,
            &std::collections::HashSet::new(),
            None,
        );
        assert_eq!(
            forward.anchor_resolution,
            CollectionNavigationAnchorResolution::DisplayUnit
        );
        assert_eq!(forward.targets[0].entry_id, prepared.entries[3].entry_id);
        let backward = resolve_prepared_collection_navigation(
            &prepared,
            Some(&spread),
            CollectionNavigationDirection::Backward,
            CollectionNavigationTargetKind::StillImage,
            CollectionNavigationTail::Stop,
            &std::collections::HashSet::new(),
            None,
        );
        assert_eq!(backward.targets[0].entry_id, prepared.entries[0].entry_id);

        let reordered = navigation_snapshot(vec![
            prepared.entries[1].clone(),
            prepared.entries[2].clone(),
            prepared.entries[3].clone(),
            prepared.entries[0].clone(),
        ]);
        let latest_forward = resolve_prepared_collection_navigation(
            &reordered,
            Some(&spread),
            CollectionNavigationDirection::Forward,
            CollectionNavigationTargetKind::StillImage,
            CollectionNavigationTail::Stop,
            &std::collections::HashSet::new(),
            None,
        );
        assert_eq!(
            latest_forward.targets[0].entry_id, reordered.entries[2].entry_id,
            "the same display-unit identities must anchor in the latest prepared order"
        );

        let removed_id = CollectionNavigationAnchor {
            primary: CollectionNavigationEntryIdentity {
                entry_id: CollectionEntryId::new(),
                source_key: prepared.entries[1].source_key.clone(),
            },
            partner: None,
        };
        assert_eq!(
            resolve_prepared_collection_navigation(
                &prepared,
                Some(&removed_id),
                CollectionNavigationDirection::Forward,
                CollectionNavigationTargetKind::StillImage,
                CollectionNavigationTail::Stop,
                &std::collections::HashSet::new(),
                None,
            )
            .anchor_resolution,
            CollectionNavigationAnchorResolution::SourceKey
        );

        let absent = CollectionNavigationAnchor {
            primary: CollectionNavigationEntryIdentity {
                entry_id: CollectionEntryId::new(),
                source_key: CollectionSourcePath::from_trusted(Path::new(r"C:\gone\x.jpg"))
                    .unwrap()
                    .key()
                    .clone(),
            },
            partner: None,
        };
        let head = resolve_prepared_collection_navigation(
            &prepared,
            Some(&absent),
            CollectionNavigationDirection::Backward,
            CollectionNavigationTargetKind::StillImage,
            CollectionNavigationTail::Stop,
            &std::collections::HashSet::new(),
            None,
        );
        assert_eq!(
            head.anchor_resolution,
            CollectionNavigationAnchorResolution::Head
        );
        assert_eq!(head.targets[0].entry_id, prepared.entries[0].entry_id);
    }

    #[test]
    fn classifier_preserves_sources_and_distinguishes_missing_and_unsupported() {
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("image.png");
        let unsupported = temp.path().join("notes.txt");
        let epub = temp.path().join("book.EPUB");
        let folder = temp.path().join("folder");
        let missing = temp.path().join("missing.jpg");
        std::fs::write(&image, b"source-bytes").unwrap();
        std::fs::write(&unsupported, b"not-media").unwrap();
        std::fs::write(&epub, b"epub").unwrap();
        std::fs::create_dir(&folder).unwrap();

        let cancel = AtomicBool::new(false);
        let mut progress = Vec::new();
        let prepared = prepare_collection_registrations(
            &[
                image.clone(),
                folder.clone(),
                missing.clone(),
                unsupported.clone(),
                epub.clone(),
            ],
            &cancel,
            |done, total| progress.push((done, total)),
        );

        assert_eq!(progress, vec![(1, 5), (2, 5), (3, 5), (4, 5), (5, 5)]);
        assert_eq!(std::fs::read(&image).unwrap(), b"source-bytes");
        assert_eq!(std::fs::read(&unsupported).unwrap(), b"not-media");
        assert_eq!(
            prepared[0].result.as_ref().unwrap().resolved_kind(),
            CollectionResolvedKind::Image
        );
        assert_eq!(
            prepared[1].result.as_ref().unwrap().resolved_kind(),
            CollectionResolvedKind::Folder
        );
        assert_eq!(
            prepared[2].result.as_ref().unwrap().resolved_kind(),
            CollectionResolvedKind::Unresolved
        );
        assert!(matches!(
            prepared[3].result,
            Err(CollectionPrepareError::Unsupported(ref path)) if path == &unsupported
        ));
        assert_eq!(
            prepared[4].result.as_ref().unwrap().resolved_kind(),
            CollectionResolvedKind::Pdf
        );
    }

    #[test]
    fn classifier_cancel_never_publishes_unvisited_paths() {
        let cancel = AtomicBool::new(true);
        let mut progress_called = false;
        let prepared = prepare_collection_registrations(
            &[PathBuf::from(r"C:\never\visited.jpg")],
            &cancel,
            |_, _| progress_called = true,
        );
        assert!(prepared.is_empty());
        assert!(!progress_called);
    }

    #[test]
    fn unavailable_grid_projection_keeps_the_typed_display_reason() {
        let path = Path::new(r"C:\missing\source.dat");
        for (state, expected) in [
            (
                CollectionSourcePreparation::Missing,
                crate::grid_item::CollectionPlaceholderReason::Missing,
            ),
            (
                CollectionSourcePreparation::Unsupported,
                crate::grid_item::CollectionPlaceholderReason::Unsupported,
            ),
            (
                CollectionSourcePreparation::AccessError("denied".into()),
                crate::grid_item::CollectionPlaceholderReason::AccessError,
            ),
        ] {
            assert!(matches!(
                grid_item_for_prepared_source(path, CollectionResolvedKind::Unresolved, &state),
                crate::grid_item::GridItem::CollectionPlaceholder { reason, .. }
                    if reason == expected
            ));
        }
    }

    #[test]
    fn standard_export_keeps_all_missing_and_uses_last_known_category_then_unresolved_tail() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("folder");
        let image = temp.path().join("z-image.png");
        let known_missing = temp.path().join("a-missing.mp4");
        let unresolved = temp.path().join("0-unresolved.bin");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&image, b"image").unwrap();
        let snapshot = snapshot(
            vec![
                entry(&unresolved, CollectionResolvedKind::Unresolved, 0),
                entry(&image, CollectionResolvedKind::Image, 1),
                entry(&known_missing, CollectionResolvedKind::Video, 2),
                entry(&folder, CollectionResolvedKind::Folder, 3),
            ],
            CollectionOrderMode::Standard,
            SortOrder::FileName,
        );

        let prepared = prepare_collection_export(
            &snapshot,
            &GridDisplayOrder::default(),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        assert_eq!(prepared.collection_id, snapshot.collection_id());
        assert_eq!(prepared.collection_revision, snapshot.revision());
        assert_eq!(prepared.ordered_paths.len(), 4);
        assert_eq!(prepared.ordered_paths[0], folder);
        assert_eq!(prepared.ordered_paths[1], known_missing);
        assert_eq!(prepared.ordered_paths[2], image);
        assert_eq!(prepared.ordered_paths[3], unresolved);
        assert!(matches!(
            prepared.source_states[1].1,
            CollectionSourcePreparation::Missing
        ));

        let custom_rows = GridDisplayOrder::from_rows([
            vec![GridItemDisplayKind::Image],
            vec![GridItemDisplayKind::VideoAudio],
            vec![GridItemDisplayKind::Folder],
            vec![GridItemDisplayKind::Archive],
        ]);
        let custom =
            prepare_collection_export(&snapshot, &custom_rows, &AtomicBool::new(false), |_, _| {})
                .unwrap();
        assert_eq!(
            custom.ordered_paths.as_ref(),
            [image, known_missing, folder, unresolved]
        );
    }

    #[test]
    fn standard_export_retains_every_entry_for_every_sort_and_manual_keeps_saved_order() {
        let temp = tempfile::tempdir().unwrap();
        let paths = [
            temp.path().join("missing-b.mp4"),
            temp.path().join("missing-a.png"),
            temp.path().join("missing-c.bin"),
        ];
        let base_entries = vec![
            entry(&paths[0], CollectionResolvedKind::Video, 0),
            entry(&paths[1], CollectionResolvedKind::Image, 1),
            entry(&paths[2], CollectionResolvedKind::Unresolved, 2),
        ];
        for &sort in SortOrder::collection_options() {
            let snapshot = snapshot(base_entries.clone(), CollectionOrderMode::Standard, sort);
            let prepared = prepare_collection_export(
                &snapshot,
                &GridDisplayOrder::default(),
                &AtomicBool::new(false),
                |_, _| {},
            )
            .unwrap();
            let actual = prepared
                .ordered_paths
                .iter()
                .collect::<std::collections::HashSet<_>>();
            assert_eq!(actual.len(), paths.len(), "{sort:?}");
            assert!(paths.iter().all(|path| actual.contains(path)), "{sort:?}");
        }

        let snapshot = snapshot(
            base_entries,
            CollectionOrderMode::Manual,
            SortOrder::SizeDesc,
        );
        let prepared = prepare_collection_export(
            &snapshot,
            &GridDisplayOrder::default(),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
        assert_eq!(prepared.ordered_paths.as_ref(), paths.as_slice());
    }

    #[test]
    fn atomic_export_replaces_only_after_success_and_cancel_preserves_destination() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("collection.txt");
        std::fs::write(&destination, b"old").unwrap();

        let cancel = AtomicBool::new(true);
        assert_eq!(
            write_collection_export_atomic(&destination, b"cancelled", &cancel),
            Err(CollectionPrepareError::Cancelled)
        );
        assert_eq!(std::fs::read(&destination).unwrap(), b"old");
        assert!(temp.path().read_dir().unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp")
        }));

        let failure = write_collection_export_atomic_with(
            &destination,
            b"must-not-replace",
            &AtomicBool::new(false),
            |_, _| Err(std::io::Error::other("injected replace failure")),
        );
        assert!(matches!(failure, Err(CollectionPrepareError::Io(_))));
        assert_eq!(std::fs::read(&destination).unwrap(), b"old");
        assert!(temp.path().read_dir().unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp")
        }));

        write_collection_export_atomic(&destination, b"new\r\n", &AtomicBool::new(false)).unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"new\r\n");
    }
}
