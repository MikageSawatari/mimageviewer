//! Viewer-context-owned collection playback navigation.
//!
//! A request observes the collection actor before enqueueing its load, prepares one exact
//! immutable revision away from the UI thread, resolves against that prepared order, and
//! preflights the finite candidate set before replacing the current presentation.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(windows)]
use super::FsCacheEntry;
use super::book_composition_permission::BookDfsAdmission;
use super::folder_scan::ScannedDir;
use super::top_level_grid_view::{
    CollectionGridIdentity, CollectionGridLoadState, CollectionGridNavigationSources,
    CollectionGridPosition, CollectionGridPreparedInstall, CollectionGridPresentationSources,
    CollectionGridSession, CollectionGridViewportAnchor, TopLevelGridRestore, TopLevelGridSurface,
};
#[cfg(test)]
use super::top_level_grid_view::{
    CollectionGridPreparedThumbnailDelivery, CollectionGridThumbnailSources,
};
use super::{App, FolderOpenOutcome, HistoryTrigger, ManualMediaNavigationLanding};
use crate::collection_store::{
    CollectionEntryId, CollectionId, CollectionNavigationAnchor, CollectionNavigationDirection,
    CollectionNavigationEntryIdentity, CollectionNavigationTail, CollectionNavigationTargetKind,
    CollectionPrepareError, CollectionPreparedNavigationTarget, CollectionPreparedSnapshot,
    CollectionResolvedKind, CollectionRevisionWatch, CollectionSnapshot, CollectionStoreError,
    resolve_prepared_collection_navigation,
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct CollectionNavigationOrigin {
    context_id: super::ViewerContextId,
    collection_id: CollectionId,
    surface_generation: u64,
    items_generation: u64,
    intent_sequence: u64,
    anchor: Option<CollectionNavigationAnchor>,
    grid_source: CollectionNavigationGridSource,
}

/// Grid roots validate the selected row; physical book lists keep their accepted
/// source owner through asynchronous traversal, independently of row refreshes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum CollectionNavigationGridSource {
    Root,
    PhysicalSource(Box<super::top_level_grid_view::CollectionGridPhysicalLoadOwner>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CollectionNavigationAction {
    Manual {
        fs_idx: usize,
        delta: i32,
        queued_steps: i32,
        display_unit_step: bool,
        landing: ManualMediaNavigationLanding,
        page_landing: Option<crate::ui_fullscreen::FsPageLanding>,
        still_only: bool,
        wrap: bool,
    },
    Slideshow {
        fs_idx: usize,
        end_action: crate::settings::SlideshowEndAction,
        outer: bool,
    },
    OuterGrid {
        forward: bool,
        queued_steps: i32,
    },
    OuterFullscreen {
        fs_idx: usize,
        forward: bool,
        resume_slideshow: bool,
        native_toast: bool,
        queued_steps: i32,
    },
    VideoContinuousEof {
        fs_idx: usize,
        seek_serial: u64,
        player_identity: u64,
        wraps: bool,
    },
    #[cfg(windows)]
    VideoAudioModeContinuousEof {
        fs_idx: usize,
        seek_serial: u64,
        player_identity: u64,
        wraps: bool,
    },
    MusicContinuousEof {
        fs_idx: usize,
        seek_serial: u64,
        player_identity: u64,
        wraps: bool,
    },
}

#[derive(Clone, Debug)]
pub(in crate::app) struct CollectionShuffleCache {
    prepared: Arc<CollectionPreparedSnapshot>,
    input: CollectionShuffleInput,
    keyed: Arc<[(usize, crate::slideshow_shuffle::Key)]>,
    order: Arc<[usize]>,
}

/// Ranking inputs of the currently active playback, shared by its derived cache.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CollectionShuffleInput {
    seed: u64,
    first: Option<crate::slideshow_shuffle::Key>,
    last: Option<crate::slideshow_shuffle::Key>,
    /// None is an unmounted root; Some(empty) is a mounted root with no visible rows.
    visible_entries: Option<Vec<CollectionEntryId>>,
}

impl CollectionNavigationAction {
    fn reopens_fullscreen(&self) -> bool {
        matches!(self, Self::OuterFullscreen { .. } | Self::Slideshow { .. })
    }

    fn defers_pdf_fullscreen(&self, kind: CollectionResolvedKind) -> bool {
        kind == CollectionResolvedKind::Pdf && self.reopens_fullscreen()
    }

    fn owns_fs_navigation_lock(&self) -> bool {
        matches!(
            self,
            Self::OuterFullscreen { .. } | Self::Slideshow { outer: true, .. }
        )
    }

    fn resume_slideshow(&self) -> bool {
        matches!(
            self,
            Self::Slideshow { .. }
                | Self::OuterFullscreen {
                    resume_slideshow: true,
                    ..
                }
        )
    }

    fn startup_list_intent(&self) -> super::StartupListIntent {
        match self {
            Self::OuterGrid { .. } => super::StartupListIntent::ExplicitList,
            _ => super::StartupListIntent::PageContinuation,
        }
    }

    fn direction(&self) -> CollectionNavigationDirection {
        match self {
            Self::Manual { delta, .. } => direction(*delta > 0),
            Self::OuterGrid { forward, .. } | Self::OuterFullscreen { forward, .. } => {
                direction(*forward)
            }
            Self::Slideshow { .. }
            | Self::VideoContinuousEof { .. }
            | Self::MusicContinuousEof { .. } => CollectionNavigationDirection::Forward,
            #[cfg(windows)]
            Self::VideoAudioModeContinuousEof { .. } => CollectionNavigationDirection::Forward,
        }
    }

    fn target_kind(&self) -> CollectionNavigationTargetKind {
        match self {
            Self::Manual {
                still_only: true, ..
            } => CollectionNavigationTargetKind::StillImage,
            Self::Manual { .. } => CollectionNavigationTargetKind::NavigableMedia,
            Self::Slideshow { .. } => CollectionNavigationTargetKind::StillImage,
            Self::OuterGrid { .. } | Self::OuterFullscreen { .. } => {
                CollectionNavigationTargetKind::OuterContainer
            }
            Self::VideoContinuousEof { .. } => CollectionNavigationTargetKind::Video,
            #[cfg(windows)]
            Self::VideoAudioModeContinuousEof { .. } => CollectionNavigationTargetKind::Video,
            Self::MusicContinuousEof { .. } => CollectionNavigationTargetKind::Audio,
        }
    }

    fn tail(&self) -> CollectionNavigationTail {
        match self {
            Self::Slideshow { end_action, .. } => match end_action {
                crate::settings::SlideshowEndAction::LoopFolder => CollectionNavigationTail::Loop,
                crate::settings::SlideshowEndAction::NextFolder
                | crate::settings::SlideshowEndAction::Stop => CollectionNavigationTail::Stop,
            },
            Self::VideoContinuousEof { wraps, .. } | Self::MusicContinuousEof { wraps, .. } => {
                if *wraps {
                    CollectionNavigationTail::Loop
                } else {
                    CollectionNavigationTail::Stop
                }
            }
            #[cfg(windows)]
            Self::VideoAudioModeContinuousEof { wraps, .. } => {
                if *wraps {
                    CollectionNavigationTail::Loop
                } else {
                    CollectionNavigationTail::Stop
                }
            }
            Self::Manual { wrap: true, .. } => CollectionNavigationTail::WrapExcludingCurrent,
            Self::Manual { wrap: false, .. }
            | Self::OuterGrid { .. }
            | Self::OuterFullscreen { .. } => CollectionNavigationTail::Stop,
        }
    }

    fn required_matches(&self) -> usize {
        match self {
            Self::Manual { delta, .. } => delta.unsigned_abs().max(1) as usize,
            _ => 1,
        }
    }

    fn is_media_eof(&self) -> bool {
        match self {
            Self::VideoContinuousEof { .. } | Self::MusicContinuousEof { .. } => true,
            #[cfg(windows)]
            Self::VideoAudioModeContinuousEof { .. } => true,
            _ => false,
        }
    }

    fn history_trigger(&self) -> HistoryTrigger {
        match self {
            Self::Manual { .. } | Self::OuterGrid { .. } | Self::OuterFullscreen { .. } => {
                HistoryTrigger::UserChosen
            }
            Self::Slideshow { .. }
            | Self::VideoContinuousEof { .. }
            | Self::MusicContinuousEof { .. } => HistoryTrigger::AutoAdvance,
            #[cfg(windows)]
            Self::VideoAudioModeContinuousEof { .. } => HistoryTrigger::AutoAdvance,
        }
    }
}

impl CollectionNavigationRequest {
    fn is_slideshow(&self) -> bool {
        matches!(self.action, CollectionNavigationAction::Slideshow { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app) struct CollectionNavigationRequest {
    origin: CollectionNavigationOrigin,
    action: CollectionNavigationAction,
    /// Automatic preflight may land only while its visible population is unchanged.
    slideshow_visible_entries: Option<Vec<CollectionEntryId>>,
    pub(in crate::app) root_thumbnail_sources: Option<Arc<CollectionGridNavigationSources>>,
    perf_started_at: Option<std::time::Instant>,
    lease: crate::collection_store::CollectionReadLease,
    /// Chosen physical book, acquired by the preflight worker before it resolves a generation.
    book_owner: Option<crate::pdf_loader::LeasedEpubPath>,
    navigation: Option<super::MainListNavigation>,
}

/// Native Collection request transferred intact into the ordinary physical/EPUB phases.
/// A transparent return-origin has the same native proof even before a Collection session exists.
pub(crate) struct PreparedCollectionPhysicalNavigation {
    request: CollectionNavigationRequest,
    watch: CollectionRevisionWatch,
    root: Arc<CollectionPreparedSnapshot>,
    target: CollectionPreparedNavigationTarget,
    presentation: PreparedCollectionPresentation,
}

/// The source request remains intact for origin/revision validation. Only this
/// phase grants its automatic reopen and queued-navigation authority.
enum PreparedCollectionPresentation {
    Continuing { restore_video_tile: bool },
    Retired,
}

/// A viewer can end its presentation while its accepted target still owns list adoption.
#[derive(Clone, Copy)]
pub(in crate::app) enum CollectionNavigationEnd {
    CancelRequest,
    PresentationClosed,
}

impl PreparedCollectionPhysicalNavigation {
    pub(crate) fn context(&self) -> super::ViewerContextId {
        self.request.origin.context_id
    }

    pub(crate) fn cancel(&self, app: &mut App) {
        if matches!(
            self.presentation,
            PreparedCollectionPresentation::Continuing { .. }
        ) {
            app.finish_collection_navigation_without_target_no_context(&self.request.action);
        }
    }

    /// Retire automatic presentation once (response wait or viewer close),
    /// retaining every source proof needed for the accepted list adoption.
    pub(crate) fn retire_fullscreen_reopen(&mut self) -> bool {
        let owned_lock = self.owns_fs_navigation_lock();
        self.presentation = PreparedCollectionPresentation::Retired;
        owned_lock
    }
    pub(in crate::app) fn reopens_fullscreen(&self) -> bool {
        matches!(
            self.presentation,
            PreparedCollectionPresentation::Continuing { .. }
        ) && self.request.action.reopens_fullscreen()
    }

    pub(in crate::app) fn owns_fs_navigation_lock(&self) -> bool {
        matches!(
            self.presentation,
            PreparedCollectionPresentation::Continuing { .. }
        ) && self.request.action.owns_fs_navigation_lock()
    }

    pub(in crate::app) fn path(&self) -> &std::path::Path {
        &self.target.source_path
    }

    pub(crate) fn is_current(&self, app: &App) -> bool {
        // Transfer accepted an exact target, so its continuation no longer
        // depends on the old player's fullscreen_idx/slideshow presentation.
        // Request cancellation/supersession still invalidates the origin sequence.
        app.collection_navigation_prepared_target_is_current(
            &self.request,
            &self.root,
            &self.target,
            &self.presentation,
        ) && match observe_revision(&self.watch, self.request.origin.collection_id) {
            RevisionObservation::Unchanged => true,
            RevisionObservation::Revision(revision) => revision <= self.root.collection_revision,
            RevisionObservation::Deleted => false,
        } && self
            .request
            .root_thumbnail_sources
            .as_ref()
            .is_none_or(|sources| {
                sources.page_edit_revision == app.page_edit_revision
                    && sources.reuse_key
                        == app.collection_grid_prepare_reuse_key(
                            self.request.origin.collection_id,
                            self.root.collection_revision,
                        )
                    && (sources.retained_edit_snapshot.is_none()
                        || sources.page_edit_stamp_is_current())
            })
    }

    pub(in crate::app) fn destination(
        &self,
        navigation: &super::MainListNavigation,
    ) -> super::top_level_grid_view::CollectionGridPhysicalRestore {
        super::top_level_grid_view::CollectionGridPhysicalRestore {
            root: super::top_level_grid_view::CollectionGridRestore {
                identity: CollectionGridIdentity {
                    collection_id: self.request.origin.collection_id,
                },
                revision_at_open: self.root.collection_revision,
                viewport_anchor: Some(CollectionGridViewportAnchor {
                    entry_id: self.target.entry_id,
                    source_key: self.target.source_key.clone(),
                }),
                return_to: collection_navigation_return_origin(navigation).map(Box::new),
            },
            root_source_path: self.target.source_path.clone(),
            visible_path: self.target.source_path.clone(),
        }
    }

    pub(in crate::app) fn install(
        &mut self,
        app: &mut App,
        return_to: Option<super::top_level_grid_view::TopLevelGridOrigin>,
    ) -> bool {
        let close_fullscreen = !matches!(
            self.request.action,
            CollectionNavigationAction::OuterGrid { .. }
        );
        let resume_slideshow = self.resume_slideshow();
        if app
            .install_collection_navigation_root_with_origin(
                &mut self.request,
                Arc::clone(&self.root),
                &self.target,
                false,
                return_to,
                |app, _| {
                    if close_fullscreen {
                        app.notify_depth_slideshow_folder_nav_exit(resume_slideshow);
                        app.close_fullscreen_for_folder_nav_reopen();
                    }
                },
            )
            .is_none()
        {
            return false;
        }
        app.commit_collection_grid_source_open(
            CollectionGridViewportAnchor {
                entry_id: self.target.entry_id,
                source_key: self.target.source_key.clone(),
            },
            self.target.source_path.clone(),
        );
        if matches!(
            self.presentation,
            PreparedCollectionPresentation::Continuing { .. }
        ) && let Some(deferred) = app.collection_pdf_fullscreen_reopen(
            &self.request.action,
            self.target.resolved_kind,
            self.continuation(),
        ) {
            app.fs_nav_after_pdf_enumerate = Some(deferred);
        }
        true
    }

    /// Preparation is optional while resolving a request, but is mandatory at
    /// physical adoption. Refuse before the caller commits history or presentation.
    pub(crate) fn root_install_ready(&self) -> bool {
        self.request.root_thumbnail_sources.is_some()
            && collection_navigation_root_target_index(&self.root, &self.target).is_some()
    }

    pub(in crate::app) fn finish(&self, app: &mut App, ctx: &egui::Context) {
        let PreparedCollectionPresentation::Continuing { restore_video_tile } = &self.presentation
        else {
            ctx.request_repaint();
            return;
        };
        app.finish_collection_fullscreen_navigation(
            ctx,
            &self.request.action,
            self.target.resolved_kind,
            FolderOpenOutcome::Loaded,
            *restore_video_tile,
        );
        if !self.deferred_pdf()
            && let Some(continuation) = self.continuation()
        {
            app.resume_collection_archive_navigation(continuation);
        }
        ctx.request_repaint();
    }

    fn deferred_pdf(&self) -> bool {
        matches!(
            self.presentation,
            PreparedCollectionPresentation::Continuing { .. }
        ) && self
            .request
            .action
            .defers_pdf_fullscreen(self.target.resolved_kind)
    }

    fn resume_slideshow(&self) -> bool {
        matches!(
            self.presentation,
            PreparedCollectionPresentation::Continuing { .. }
        ) && self.request.action.resume_slideshow()
    }

    fn continuation(&self) -> Option<super::CollectionArchiveNavigationContinuation> {
        if matches!(self.presentation, PreparedCollectionPresentation::Retired) {
            return None;
        }
        match &self.request.action {
            CollectionNavigationAction::OuterGrid { queued_steps, .. } if *queued_steps != 0 => {
                Some(super::CollectionArchiveNavigationContinuation {
                    steps: *queued_steps,
                    fullscreen: false,
                    resume_slideshow: false,
                    native_toast: false,
                })
            }
            CollectionNavigationAction::OuterFullscreen {
                queued_steps,
                resume_slideshow,
                native_toast,
                ..
            } if *queued_steps != 0 => Some(super::CollectionArchiveNavigationContinuation {
                steps: *queued_steps,
                fullscreen: true,
                resume_slideshow: *resume_slideshow,
                native_toast: *native_toast,
            }),
            _ => None,
        }
    }
}

struct PreparedCollectionOuterAdoption {
    listing: super::PreparedPhysicalListing,
    token: super::PreparedVisibleInstall,
    adoption: super::MainListAdoption,
}

/// The common request captured this native owner's complete entrance before work began.
/// Only its return payload is inherited; destination revision and anchor come from preparation.
fn collection_navigation_return_origin(
    navigation: &super::MainListNavigation,
) -> Option<super::top_level_grid_view::TopLevelGridOrigin> {
    match &navigation.source_location.as_ref()?.location {
        super::FolderNavHistoryTarget::Collection(root) => root.return_to.as_deref().cloned(),
        super::FolderNavHistoryTarget::CollectionPhysical(child) => {
            child.root.return_to.as_deref().cloned()
        }
        _ => None,
    }
}

enum CollectionNavigationPreflightPayload {
    InspectedArchive(Box<PhysicalHistoryPreflightPayload>),
    Media,
    Folder(ScannedDir),
    Zip(crate::zip_loader::PreparedZipEnumeration),
    PdfPages(
        crate::pdf_loader::PdfEnumerateResult,
        Option<super::PdfOpenPassword>,
    ),
    PdfPasswordRequired,
    PdfOpenFailure(super::PdfOpenFailure),
    ConvertibleArchive(crate::archive_converter::ArchiveImageSummary),
    ConvertiblePasswordRequired,
    RarOpen,
}

/// Offscreen physical destination probe shared by Collection child replay, Rating child replay,
/// and A/B switches. The result still requires a caller-owned visible adoption transaction.
pub(crate) enum PhysicalHistoryPreflightPayload {
    /// Positive proof from the shared archive scan, retained by the accepted owner.
    InspectedArchive(Box<PhysicalHistoryPreflightPayload>),
    Folder(ScannedDir),
    Zip(crate::zip_loader::PreparedZipEnumeration),
    ZipCached {
        enumeration: crate::zip_loader::PreparedZipEnumeration,
        backing_path: std::path::PathBuf,
    },
    PdfPages(crate::pdf_loader::PdfEnumerateResult),
    PdfPasswordRequired,
    PdfOpenFailure(super::PdfOpenFailure),
    ConvertibleArchive(crate::archive_converter::ArchiveImageSummary),
    ConvertiblePasswordRequired,
    RarOpen,
}

pub(crate) enum PhysicalHistoryPreflightPoll {
    Pending,
    Ready(PhysicalHistoryPreflightPayload),
    Failed(String),
}

pub(crate) struct PhysicalHistoryPreflight {
    source: PhysicalHistoryPreflightSource,
}

enum PhysicalHistoryPreflightSource {
    Enumerating {
        cancel: Arc<crate::pdf_loader::NavigationPreflightCancel>,
        receiver: std::sync::mpsc::Receiver<Result<PhysicalHistoryPreflightPayload, String>>,
    },
    InspectingAcceptedArchive {
        cancel: Arc<AtomicBool>,
        receiver: std::sync::mpsc::Receiver<crate::ui_dialogs::archive_convert::ArchiveConvertMsg>,
        visibility: crate::file_type_visibility::FileTypeVisibility,
    },
}

impl PhysicalHistoryPreflight {
    /// A classification worker can transfer its completed scan without scanning twice.
    pub(crate) fn prepared(payload: PhysicalHistoryPreflightPayload) -> Self {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        sender.send(Ok(payload)).expect("seed physical preflight");
        Self {
            source: PhysicalHistoryPreflightSource::Enumerating {
                cancel: Arc::new(crate::pdf_loader::NavigationPreflightCancel::new()),
                receiver,
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn ready_for_test(payload: PhysicalHistoryPreflightPayload) -> Self {
        Self::prepared(payload)
    }

    #[cfg(test)]
    pub(crate) fn controlled_for_test() -> (
        Self,
        std::sync::mpsc::Sender<Result<PhysicalHistoryPreflightPayload, String>>,
    ) {
        let (sender, receiver) = std::sync::mpsc::channel();
        (
            Self {
                source: PhysicalHistoryPreflightSource::Enumerating {
                    cancel: Arc::new(crate::pdf_loader::NavigationPreflightCancel::new()),
                    receiver,
                },
            },
            sender,
        )
    }

    #[cfg(test)]
    fn controlled_archive_inspection_for_test(
        visibility: crate::file_type_visibility::FileTypeVisibility,
    ) -> (
        Self,
        std::sync::mpsc::Sender<crate::ui_dialogs::archive_convert::ArchiveConvertMsg>,
        Arc<AtomicBool>,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = std::sync::mpsc::channel();
        (
            Self {
                source: PhysicalHistoryPreflightSource::InspectingAcceptedArchive {
                    cancel: Arc::clone(&cancel),
                    receiver,
                    visibility,
                },
            },
            sender,
            cancel,
        )
    }

    #[cfg(test)]
    fn enumeration_cancel_for_test(&self) -> &Arc<crate::pdf_loader::NavigationPreflightCancel> {
        match &self.source {
            PhysicalHistoryPreflightSource::Enumerating { cancel, .. } => cancel,
            _ => panic!("expected enumeration owner"),
        }
    }

    pub(crate) fn poll(&mut self) -> PhysicalHistoryPreflightPoll {
        use crate::ui_dialogs::archive_convert::{ArchiveConvertMsg, ArchiveScanOutcome};
        if let PhysicalHistoryPreflightSource::InspectingAcceptedArchive {
            receiver,
            visibility,
            ..
        } = &self.source
        {
            let payload = match receiver.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    return PhysicalHistoryPreflightPoll::Pending;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return PhysicalHistoryPreflightPoll::Failed(
                        "書庫の準備結果が失われました".into(),
                    );
                }
                Ok(ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::Direct { source }))) => {
                    self.source = Self::enumerate_inspected_archive(source, visibility.clone());
                    return PhysicalHistoryPreflightPoll::Pending;
                }
                Ok(ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::CachedZip {
                    path, ..
                }))) => {
                    self.source = Self::enumerate_inspected_archive(path, visibility.clone());
                    return PhysicalHistoryPreflightPoll::Pending;
                }
                Ok(ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::NeedsConversion {
                    summary,
                    ..
                }))) => PhysicalHistoryPreflightPayload::ConvertibleArchive(summary),
                Ok(ArchiveConvertMsg::ScanDone(Ok(ArchiveScanOutcome::Rejected { message }))) => {
                    return PhysicalHistoryPreflightPoll::Failed(message);
                }
                Ok(ArchiveConvertMsg::ScanDone(Err(
                    crate::archive_converter::ConvertError::PasswordRequired,
                ))) => PhysicalHistoryPreflightPayload::ConvertiblePasswordRequired,
                Ok(ArchiveConvertMsg::ScanDone(Err(error))) => {
                    return PhysicalHistoryPreflightPoll::Failed(error.to_string());
                }
                Ok(_) => {
                    return PhysicalHistoryPreflightPoll::Failed(
                        "書庫の準備結果が一致しません".into(),
                    );
                }
            };
            return PhysicalHistoryPreflightPoll::Ready(
                PhysicalHistoryPreflightPayload::InspectedArchive(Box::new(payload)),
            );
        }
        let PhysicalHistoryPreflightSource::Enumerating { receiver, .. } = &self.source else {
            unreachable!()
        };
        match receiver.try_recv() {
            Ok(Ok(payload)) => PhysicalHistoryPreflightPoll::Ready(payload),
            Ok(Err(message)) => PhysicalHistoryPreflightPoll::Failed(message),
            Err(std::sync::mpsc::TryRecvError::Empty) => PhysicalHistoryPreflightPoll::Pending,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                PhysicalHistoryPreflightPoll::Failed("移動先の準備結果が失われました".into())
            }
        }
    }

    fn enumerate_inspected_archive(
        path: PathBuf,
        visibility: crate::file_type_visibility::FileTypeVisibility,
    ) -> PhysicalHistoryPreflightSource {
        let cancel = Arc::new(crate::pdf_loader::NavigationPreflightCancel::new());
        let worker_cancel = Arc::clone(&cancel);
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let payload = crate::zip_loader::enumerate_image_entries_detailed_with_cancel(
                &path,
                Some(worker_cancel.flag()),
            )
            .map(|raw| {
                PhysicalHistoryPreflightPayload::InspectedArchive(Box::new(
                    PhysicalHistoryPreflightPayload::ZipCached {
                        enumeration: crate::zip_loader::PreparedZipEnumeration::prepare(
                            path.clone(),
                            raw,
                            visibility,
                        ),
                        backing_path: path,
                    },
                ))
            })
            .map_err(|error| format!("書庫を読み込めません: {error}"));
            let _ = sender.send(payload);
        });
        PhysicalHistoryPreflightSource::Enumerating { cancel, receiver }
    }

    pub(crate) fn inspect_accepted_archive(app: &App, path: PathBuf) -> Option<Self> {
        use crate::ui_dialogs::archive_convert::{ArchiveScanPurpose, spawn_archive_scan};
        let format = path
            .extension()
            .and_then(|ext| ext.to_str())
            .and_then(crate::archive_converter::ArchiveFormat::from_extension)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let visibility = app.settings.file_type_visibility.clone();
        let receiver = spawn_archive_scan(
            path,
            format,
            None,
            ArchiveScanPurpose::Open {
                cache_db: app.archive_cache_db.clone(),
                visibility: visibility.clone(),
            },
            app.input_seq,
            Arc::clone(&cancel),
        );
        Some(Self {
            source: PhysicalHistoryPreflightSource::InspectingAcceptedArchive {
                cancel,
                receiver,
                visibility,
            },
        })
    }

    pub(crate) fn cancel(&self) {
        match &self.source {
            PhysicalHistoryPreflightSource::Enumerating { cancel, .. } => cancel.cancel(),
            PhysicalHistoryPreflightSource::InspectingAcceptedArchive { cancel, .. } => {
                cancel.store(true, Ordering::Release)
            }
        }
    }
}

impl Drop for PhysicalHistoryPreflight {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
pub(crate) type CollectionHistoryChildPreflightPoll = PhysicalHistoryPreflightPoll;
#[cfg(test)]
pub(crate) type CollectionHistoryChildPreflightPayload = PhysicalHistoryPreflightPayload;

fn physical_history_file_kind(extension: &str) -> Option<CollectionResolvedKind> {
    let extension = extension.to_ascii_lowercase();
    if crate::folder_tree::is_zip_extension(&extension) {
        Some(CollectionResolvedKind::Zip)
    } else if crate::folder_tree::is_pdf_extension(&extension) || extension == "epub" {
        Some(CollectionResolvedKind::Pdf)
    } else if crate::archive_converter::ArchiveFormat::from_extension(&extension).is_some() {
        Some(CollectionResolvedKind::ConvertibleArchive)
    } else {
        None
    }
}

pub(in crate::app) struct CollectionNavigationPreflightReady {
    target: CollectionPreparedNavigationTarget,
    owner: crate::pdf_loader::LeasedEpubPath,
    payload: CollectionNavigationPreflightPayload,
    rejected: Vec<CollectionEntryId>,
}

struct CollectionNavigationPreflightCandidate {
    target: CollectionPreparedNavigationTarget,
    pdf_password: Option<String>,
    want_direction: bool,
}

struct CollectionNavigationRootLanding {
    target_idx: usize,
    remapped_origin_idx: Option<usize>,
    transient_origin: bool,
}

fn collection_navigation_root_target_index(
    prepared: &CollectionPreparedSnapshot,
    target: &CollectionPreparedNavigationTarget,
) -> Option<usize> {
    prepared
        .entries
        .iter()
        .position(|entry| entry.entry_id == target.entry_id)
        .or_else(|| {
            prepared
                .entries
                .iter()
                .position(|entry| entry.source_key == target.source_key)
        })
}

/// Wakes the UI for revision notices while the navigation lease is paused for password input.
/// The worker owns no collection state; dropping it cancels the wait promptly.
pub(in crate::app) struct CollectionRevisionWake {
    cancel: crossbeam_channel::Sender<()>,
}

impl CollectionRevisionWake {
    fn spawn(ctx: &egui::Context, watch: &CollectionRevisionWatch) -> Self {
        let wake = watch.wake_receiver();
        let (cancel, cancelled) = crossbeam_channel::bounded(1);
        let repaint = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("collection-revision-wake".into())
            .spawn(move || {
                loop {
                    crossbeam_channel::select! {
                        recv(cancelled) -> _ => break,
                        recv(wake) -> notice => {
                            if notice.is_err() {
                                break;
                            }
                            repaint.request_repaint();
                        }
                    }
                }
            });
        Self { cancel }
    }
}

impl Drop for CollectionRevisionWake {
    fn drop(&mut self) {
        let _ = self.cancel.try_send(());
    }
}

/// Whether a prepared root is the exact Grid presentation already installed in this viewer
/// context. The actor revision alone is not enough: filesystem classification and display facts
/// may change without a collection mutation.
fn collection_root_presentation_is_identical(
    installed: &CollectionPreparedSnapshot,
    prepared: &CollectionPreparedSnapshot,
) -> bool {
    installed == prepared
}

#[derive(Clone, Debug)]
pub(in crate::app) struct CollectionNavigationContinuationStamp {
    context_id: super::ViewerContextId,
    collection_id: CollectionId,
    surface_generation: u64,
    items_generation: u64,
    intent_sequence: u64,
    target_idx: usize,
    target: CollectionNavigationEntryIdentity,
}

pub(in crate::app) enum CollectionNavigationPending {
    RequestNeeded {
        request: CollectionNavigationRequest,
        /// Keep the subscription if load admission was Busy.
        watch: Option<CollectionRevisionWatch>,
    },
    Snapshot {
        request: CollectionNavigationRequest,
        watch: CollectionRevisionWatch,
        receiver: crossbeam_channel::Receiver<Result<CollectionSnapshot, CollectionStoreError>>,
    },
    Preparing {
        request: CollectionNavigationRequest,
        watch: CollectionRevisionWatch,
        exact_revision: u64,
        cancel: Arc<AtomicBool>,
        receiver: std::sync::mpsc::Receiver<
            Result<CollectionGridPreparedInstall, CollectionPrepareError>,
        >,
    },
    Preflighting {
        request: CollectionNavigationRequest,
        watch: CollectionRevisionWatch,
        prepared: Arc<CollectionPreparedSnapshot>,
        target_kind: CollectionNavigationTargetKind,
        cancel: Arc<crate::pdf_loader::NavigationPreflightCancel>,
        receiver: std::sync::mpsc::Receiver<
            Result<Option<CollectionNavigationPreflightReady>, CollectionPrepareError>,
        >,
    },
    InspectingAcceptedArchive {
        request: CollectionNavigationRequest,
        watch: CollectionRevisionWatch,
        prepared: Arc<CollectionPreparedSnapshot>,
        ready: CollectionNavigationPreflightReady,
        preflight: PhysicalHistoryPreflight,
    },
    AwaitingPdfPassword {
        request: CollectionNavigationRequest,
        watch: CollectionRevisionWatch,
        revision_wake: CollectionRevisionWake,
        prepared: Arc<CollectionPreparedSnapshot>,
        target: CollectionPreparedNavigationTarget,
    },
    PdfPasswordPreflighting {
        request: CollectionNavigationRequest,
        watch: CollectionRevisionWatch,
        prepared: Arc<CollectionPreparedSnapshot>,
        target: CollectionPreparedNavigationTarget,
        password: String,
        save: bool,
        cancel: Arc<crate::pdf_loader::NavigationPreflightCancel>,
        receiver: std::sync::mpsc::Receiver<std::io::Result<crate::pdf_loader::PdfEnumerateResult>>,
    },
    AwaitingOuterContinuation {
        steps: i32,
        fullscreen: bool,
        resume_slideshow: bool,
        native_toast: bool,
    },
    AwaitingManualContinuation {
        steps: i32,
        landing: ManualMediaNavigationLanding,
        page_landing: Option<crate::ui_fullscreen::FsPageLanding>,
        display_unit_step: bool,
        still_only: bool,
        wrap: bool,
        stamp: CollectionNavigationContinuationStamp,
    },
}

impl CollectionNavigationPending {
    fn manual_in_context(&self, context: crate::app::ViewerContextId) -> bool {
        match self {
            Self::AwaitingManualContinuation { stamp, .. } => stamp.context_id == context,
            _ => self.request().is_some_and(|request| {
                request.origin.context_id == context
                    && matches!(request.action, CollectionNavigationAction::Manual { .. })
            }),
        }
    }

    fn request(&self) -> Option<&CollectionNavigationRequest> {
        match self {
            Self::RequestNeeded { request, .. }
            | Self::Snapshot { request, .. }
            | Self::Preparing { request, .. }
            | Self::Preflighting { request, .. }
            | Self::InspectingAcceptedArchive { request, .. }
            | Self::AwaitingPdfPassword { request, .. }
            | Self::PdfPasswordPreflighting { request, .. } => Some(request),
            Self::AwaitingOuterContinuation { .. } | Self::AwaitingManualContinuation { .. } => {
                None
            }
        }
    }

    fn matches_automatic_intent(
        &self,
        origin: &CollectionNavigationOrigin,
        action: &CollectionNavigationAction,
    ) -> bool {
        self.request()
            .is_some_and(|request| &request.origin == origin && &request.action == action)
    }

    pub(crate) fn poll_delay(&self) -> Option<Duration> {
        #[cfg(test)]
        use crate::collection_store::TestReadClock as Instant;

        match self {
            Self::RequestNeeded { request, .. } => request.lease.poll_delay(Instant::now()),
            Self::Snapshot { request, .. }
            | Self::Preparing { request, .. }
            | Self::Preflighting { request, .. }
            | Self::InspectingAcceptedArchive { request, .. }
            | Self::PdfPasswordPreflighting { request, .. } => {
                request.lease.completion_poll_delay()
            }
            Self::AwaitingPdfPassword { .. } => None,
            Self::AwaitingOuterContinuation { .. } | Self::AwaitingManualContinuation { .. } => {
                Some(Duration::from_millis(50))
            }
        }
    }

    fn action(&self) -> Option<&CollectionNavigationAction> {
        match self {
            Self::RequestNeeded { request, .. }
            | Self::Snapshot { request, .. }
            | Self::Preparing { request, .. }
            | Self::Preflighting { request, .. }
            | Self::InspectingAcceptedArchive { request, .. }
            | Self::AwaitingPdfPassword { request, .. }
            | Self::PdfPasswordPreflighting { request, .. } => Some(&request.action),
            Self::AwaitingOuterContinuation { .. } | Self::AwaitingManualContinuation { .. } => {
                None
            }
        }
    }

    pub(crate) fn is_slideshow(&self) -> bool {
        self.action()
            .is_some_and(|action| matches!(action, CollectionNavigationAction::Slideshow { .. }))
    }

    pub(crate) fn is_media_eof(&self) -> bool {
        self.action()
            .is_some_and(CollectionNavigationAction::is_media_eof)
    }

    pub(crate) fn is_pdf_password(&self) -> bool {
        matches!(
            self,
            Self::AwaitingPdfPassword { .. } | Self::PdfPasswordPreflighting { .. }
        )
    }

    pub(crate) fn cancel(&self) {
        match self {
            Self::InspectingAcceptedArchive { preflight, .. } => preflight.cancel(),
            Self::Preparing { cancel, .. } => {
                cancel.store(true, Ordering::Release);
            }
            Self::Preflighting { cancel, .. } | Self::PdfPasswordPreflighting { cancel, .. } => {
                cancel.cancel()
            }
            Self::RequestNeeded { .. } | Self::Snapshot { .. } => {}
            Self::AwaitingPdfPassword { .. } => {}
            Self::AwaitingOuterContinuation { .. } => {}
            Self::AwaitingManualContinuation { .. } => {}
        }
    }

    pub(crate) fn owns_fs_navigation_lock(&self) -> bool {
        let action = match self {
            Self::RequestNeeded { request, .. }
            | Self::Snapshot { request, .. }
            | Self::Preparing { request, .. }
            | Self::Preflighting { request, .. }
            | Self::InspectingAcceptedArchive { request, .. }
            | Self::AwaitingPdfPassword { request, .. }
            | Self::PdfPasswordPreflighting { request, .. } => &request.action,
            Self::AwaitingOuterContinuation { fullscreen, .. } => return *fullscreen,
            Self::AwaitingManualContinuation { .. } => return false,
        };
        action.owns_fs_navigation_lock()
    }

    #[cfg(test)]
    pub(crate) fn accumulate_manual(
        &mut self,
        delta: i32,
        landing: ManualMediaNavigationLanding,
        still_only: bool,
        display_unit_step: bool,
        wrap: bool,
    ) -> bool {
        self.accumulate_manual_with_landing(
            delta,
            landing,
            still_only,
            display_unit_step,
            wrap,
            None,
        )
    }

    pub(crate) fn accumulate_manual_with_landing(
        &mut self,
        delta: i32,
        landing: ManualMediaNavigationLanding,
        still_only: bool,
        display_unit_step: bool,
        wrap: bool,
        page_landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> bool {
        if let Self::AwaitingManualContinuation {
            steps,
            landing: active_landing,
            page_landing: active_page_landing,
            display_unit_step: active_display_unit_step,
            still_only: active_still_only,
            wrap: active_wrap,
            ..
        } = self
        {
            if *active_landing != landing
                || *active_page_landing != page_landing
                || *active_still_only != still_only
                || *active_display_unit_step != display_unit_step
                || *active_wrap != wrap
                || (*steps != 0 && steps.signum() != delta.signum())
            {
                return false;
            }
            *steps = (*steps + delta).clamp(-32, 32);
            return true;
        }
        let action = match self {
            Self::RequestNeeded { request, .. }
            | Self::Snapshot { request, .. }
            | Self::Preparing { request, .. }
            | Self::Preflighting { request, .. }
            | Self::InspectingAcceptedArchive { request, .. }
            | Self::AwaitingPdfPassword { request, .. }
            | Self::PdfPasswordPreflighting { request, .. } => &mut request.action,
            _ => return false,
        };
        let CollectionNavigationAction::Manual {
            delta: active,
            queued_steps,
            landing: active_landing,
            page_landing: active_page_landing,
            still_only: active_still_only,
            display_unit_step: active_display_unit_step,
            wrap: active_wrap,
            ..
        } = action
        else {
            return false;
        };
        if *active_landing != landing
            || *active_page_landing != page_landing
            || *active_still_only != still_only
            || *active_display_unit_step != display_unit_step
            || *active_wrap != wrap
            || active.signum() != delta.signum()
        {
            return false;
        }
        *queued_steps = (*queued_steps + delta).clamp(-32, 32);
        true
    }

    pub(in crate::app) fn set_intent_sequence(&mut self, sequence: u64) {
        match self {
            Self::RequestNeeded { request, .. }
            | Self::Snapshot { request, .. }
            | Self::Preparing { request, .. }
            | Self::Preflighting { request, .. }
            | Self::InspectingAcceptedArchive { request, .. }
            | Self::AwaitingPdfPassword { request, .. }
            | Self::PdfPasswordPreflighting { request, .. } => {
                request.origin.intent_sequence = sequence;
            }
            Self::AwaitingManualContinuation { stamp, .. } => {
                stamp.intent_sequence = sequence;
            }
            _ => {}
        }
    }

    pub(crate) fn accumulate_outer(&mut self, fullscreen: bool, forward: bool) -> bool {
        if !self.accepts_outer(fullscreen) {
            return false;
        }
        let delta = if forward { 1 } else { -1 };
        let action = match self {
            Self::RequestNeeded { request, .. }
            | Self::Snapshot { request, .. }
            | Self::Preparing { request, .. }
            | Self::Preflighting { request, .. }
            | Self::InspectingAcceptedArchive { request, .. }
            | Self::AwaitingPdfPassword { request, .. }
            | Self::PdfPasswordPreflighting { request, .. } => &mut request.action,
            Self::AwaitingOuterContinuation {
                steps,
                fullscreen: pending_fullscreen,
                ..
            } if *pending_fullscreen == fullscreen => {
                *steps = (*steps + delta).clamp(-32, 32);
                return true;
            }
            Self::AwaitingOuterContinuation { .. } => return false,
            Self::AwaitingManualContinuation { .. } => return false,
        };
        match action {
            CollectionNavigationAction::OuterGrid { queued_steps, .. } if !fullscreen => {
                *queued_steps = (*queued_steps + delta).clamp(-32, 32);
                true
            }
            CollectionNavigationAction::OuterFullscreen { queued_steps, .. } if fullscreen => {
                *queued_steps = (*queued_steps + delta).clamp(-32, 32);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn accepts_outer(&self, fullscreen: bool) -> bool {
        let action = match self {
            Self::RequestNeeded { request, .. }
            | Self::Snapshot { request, .. }
            | Self::Preparing { request, .. }
            | Self::Preflighting { request, .. }
            | Self::InspectingAcceptedArchive { request, .. }
            | Self::AwaitingPdfPassword { request, .. }
            | Self::PdfPasswordPreflighting { request, .. } => &request.action,
            Self::AwaitingOuterContinuation {
                fullscreen: pending_fullscreen,
                ..
            } => return *pending_fullscreen == fullscreen,
            Self::AwaitingManualContinuation { .. } => return false,
        };
        matches!(action, CollectionNavigationAction::OuterGrid { .. } if !fullscreen)
            || matches!(action, CollectionNavigationAction::OuterFullscreen { .. } if fullscreen)
    }

    pub(in crate::app) fn set_outer_queued_steps(&mut self, steps: i32) {
        let action = match self {
            Self::RequestNeeded { request, .. }
            | Self::Snapshot { request, .. }
            | Self::Preparing { request, .. }
            | Self::Preflighting { request, .. }
            | Self::InspectingAcceptedArchive { request, .. }
            | Self::AwaitingPdfPassword { request, .. }
            | Self::PdfPasswordPreflighting { request, .. } => &mut request.action,
            Self::AwaitingOuterContinuation { steps: pending, .. } => {
                *pending = steps;
                return;
            }
            Self::AwaitingManualContinuation { .. } => return,
        };
        match action {
            CollectionNavigationAction::OuterGrid { queued_steps, .. }
            | CollectionNavigationAction::OuterFullscreen { queued_steps, .. } => {
                *queued_steps = steps;
            }
            _ => {}
        }
    }
}

enum RevisionObservation {
    Unchanged,
    Revision(u64),
    Deleted,
}

fn direction(forward: bool) -> CollectionNavigationDirection {
    if forward {
        CollectionNavigationDirection::Forward
    } else {
        CollectionNavigationDirection::Backward
    }
}

fn observe_revision(watch: &CollectionRevisionWatch, id: CollectionId) -> RevisionObservation {
    let Some(notice) = watch.take_latest() else {
        return RevisionObservation::Unchanged;
    };
    notice
        .collection_revisions
        .iter()
        .find_map(|(candidate, revision)| (*candidate == id).then_some(*revision))
        .map(RevisionObservation::Revision)
        .unwrap_or(RevisionObservation::Deleted)
}

fn preflight_candidates(
    candidates: Vec<CollectionNavigationPreflightCandidate>,
    required_matches: usize,
    still_only: bool,
    tree_options: crate::folder_tree::FolderTreeOptions,
    show_hidden_files: bool,
    books_root: Option<PathBuf>,
    cancel: &Arc<crate::pdf_loader::NavigationPreflightCancel>,
    collection_id: CollectionId,
    request_sequence: u64,
    round_boundary: Option<(crate::slideshow_shuffle::Key, CollectionEntryId)>,
) -> Result<Option<CollectionNavigationPreflightReady>, CollectionPrepareError> {
    let perf_start = crate::perf::is_enabled().then(std::time::Instant::now);
    let books_root = books_root.unwrap_or_else(crate::books::default_books_root);
    let candidates_count = candidates.len();
    let mut inspected = 0usize;
    let result = (|| {
        let mut accepted = 0usize;
        let mut rejected = Vec::new();
        let mut deferred_boundary: Option<CollectionNavigationPreflightReady> = None;
        for mut candidate in candidates {
            if cancel.load(Ordering::Acquire) {
                return Err(CollectionPrepareError::Cancelled);
            }
            if rejected.contains(&candidate.target.entry_id) {
                continue;
            }
            if let Some(deferred) = &deferred_boundary
                && let Some(round) = &mut candidate.target.shuffle_round
            {
                round.last = deferred.target.shuffle_round.and_then(|round| round.last);
            }
            inspected += 1;
            let path = &candidate.target.source_path;
            let candidate_owner =
                crate::pdf_loader::LeasedEpubPath::acquire_on_worker(path.clone());
            let payload = match candidate.target.resolved_kind {
                CollectionResolvedKind::Image
                | CollectionResolvedKind::Video
                | CollectionResolvedKind::Audio => std::fs::metadata(path)
                    .ok()
                    .filter(std::fs::Metadata::is_file)
                    .map(|_| CollectionNavigationPreflightPayload::Media),
                CollectionResolvedKind::Folder => {
                    let qualifies = if still_only {
                        crate::folder_tree::folder_has_still_image_with_options(
                            path,
                            Some(cancel.flag()),
                            tree_options.clone(),
                        )
                    } else {
                        crate::folder_tree::folder_should_stop_with_options(
                            path,
                            Some(cancel.flag()),
                            tree_options.clone(),
                        )
                    };
                    if qualifies && !cancel.load(Ordering::Acquire) {
                        super::folder_scan::scan_directory_with_filename_policy_cancel(
                            path,
                            tree_options
                                .archive_policy
                                .includes_convertible_in_directory_scan(),
                            tree_options.include_epub,
                            show_hidden_files,
                            &tree_options.file_type_visibility,
                            super::folder_scan::FolderFilenamePolicy::with_root(path, &books_root),
                            Some(cancel.flag()),
                        )
                        .ok()
                        .filter(|scan| {
                            scan.all_media.iter().any(|entry| {
                                if still_only {
                                    entry.kind == super::folder_scan::ScanMediaKind::Image
                                } else {
                                    matches!(
                                        entry.kind,
                                        super::folder_scan::ScanMediaKind::Image
                                            | super::folder_scan::ScanMediaKind::Video
                                            | super::folder_scan::ScanMediaKind::Audio
                                    )
                                }
                            })
                        })
                        .map(CollectionNavigationPreflightPayload::Folder)
                    } else {
                        None
                    }
                }
                CollectionResolvedKind::Zip => {
                    crate::zip_loader::enumerate_image_entries_detailed_with_cancel(
                        path,
                        Some(cancel.flag()),
                    )
                    .ok()
                    .filter(|enumeration| !enumeration.entries.is_empty())
                    .inspect(|enumeration| {
                        crate::zip_key_migration::migrate_if_needed(
                            path,
                            &enumeration.legacy_renames,
                        );
                    })
                    .map(|raw| {
                        crate::zip_loader::PreparedZipEnumeration::prepare(
                            path.to_path_buf(),
                            raw,
                            tree_options.file_type_visibility.clone(),
                        )
                    })
                    .filter(|prepared| !prepared.tree.all_cache_keys().is_empty())
                    .map(CollectionNavigationPreflightPayload::Zip)
                }
                CollectionResolvedKind::Pdf => {
                    if !tree_options.include_epub
                        && path
                            .extension()
                            .and_then(|ext| ext.to_str())
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
                    {
                        None
                    } else {
                        match crate::pdf_loader::enumerate_pages_for_navigation(
                            path,
                            candidate.pdf_password.as_deref(),
                            cancel,
                            crate::pdf_loader::EnumerateOptions {
                                want_direction: candidate.want_direction,
                            },
                        ) {
                            Ok(pages) if !pages.pages.is_empty() => {
                                Some(CollectionNavigationPreflightPayload::PdfPages(pages, None))
                            }
                            Err(error) if crate::pdf_loader::is_password_required_error(&error) => {
                                Some(CollectionNavigationPreflightPayload::PdfPasswordRequired)
                            }
                            Err(error)
                                if matches!(
                                    crate::pdf_loader::typed_read_error(&error),
                                    Some(
                                        crate::pdf_loader::PdfReadError::NotConverted
                                            | crate::pdf_loader::PdfReadError::EpubUnavailable { .. }
                                    )
                                ) =>
                            {
                                Some(CollectionNavigationPreflightPayload::PdfOpenFailure(
                                    crate::pdf_loader::typed_read_error(&error).unwrap().into(),
                                ))
                            }
                            _ => None,
                        }
                    }
                }
                CollectionResolvedKind::ConvertibleArchive => {
                    if !tree_options
                        .archive_policy
                        .includes_convertible_in_directory_scan()
                    {
                        rejected.push(candidate.target.entry_id);
                        continue;
                    }
                    let format = path
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .and_then(crate::archive_converter::ArchiveFormat::from_extension);
                    format.and_then(|format| {
                        // Keep empty/invalid candidate skipping for first/single archives, but
                        // leave later-volume refusal to the shared scan without reading entries.
                        if format == crate::archive_converter::ArchiveFormat::Rar
                            && crate::rar_loader::resolved_volume_path(path).is_ok_and(
                                |(_, kind)| kind == crate::rar_loader::RarVolumeKind::Subsequent,
                            )
                        {
                            return Some(CollectionNavigationPreflightPayload::RarOpen);
                        }
                        match crate::archive_converter::scan_summary_with_password_cancelable(
                            path,
                            format,
                            None,
                            cancel.flag(),
                        ) {
                            Ok(summary)
                                if summary.image_count != 0
                                    || summary.nested_archive_count != 0 =>
                            {
                                Some(CollectionNavigationPreflightPayload::ConvertibleArchive(
                                    summary,
                                ))
                            }
                            Err(crate::archive_converter::ConvertError::PasswordRequired) => Some(
                                CollectionNavigationPreflightPayload::ConvertiblePasswordRequired,
                            ),
                            _ => None,
                        }
                    })
                }
                CollectionResolvedKind::Unresolved => None,
            };
            let Some(payload) = payload else {
                rejected.push(candidate.target.entry_id);
                continue;
            };
            if accepted == 0
                && let Some((key, entry_id)) = round_boundary
                && candidate.target.entry_id == entry_id
                && let Some(round) = &mut candidate.target.shuffle_round
                && round.last.is_none()
            {
                round.last = Some(key);
                deferred_boundary = Some(CollectionNavigationPreflightReady {
                    target: candidate.target,
                    owner: candidate_owner,
                    payload,
                    rejected: Vec::new(),
                });
                continue;
            }
            accepted += 1;
            if accepted >= required_matches {
                return Ok(Some(CollectionNavigationPreflightReady {
                    target: candidate.target,
                    owner: candidate_owner,
                    payload,
                    rejected,
                }));
            }
        }
        Ok(deferred_boundary.map(|mut ready| {
            ready.rejected = rejected;
            ready
        }))
    })();
    if let Some(start) = perf_start {
        crate::perf::event(
            "collection",
            "preflight",
            None,
            0,
            &[
                (
                    "collection_id",
                    serde_json::Value::from(collection_id.as_uuid().to_string()),
                ),
                (
                    "request_sequence",
                    serde_json::Value::from(request_sequence),
                ),
                ("candidates", serde_json::Value::from(candidates_count)),
                ("inspected", serde_json::Value::from(inspected)),
                ("required", serde_json::Value::from(required_matches)),
                (
                    "ms",
                    serde_json::Value::from(start.elapsed().as_secs_f64() * 1000.0),
                ),
                (
                    "outcome",
                    serde_json::Value::from(match &result {
                        Ok(Some(_)) => "ready",
                        Ok(None) => "exhausted",
                        Err(CollectionPrepareError::Cancelled) => "cancelled",
                        Err(_) => "error",
                    }),
                ),
            ],
        );
    }
    result
}

/// A local handoff result, never an additional navigation lifetime state.
enum CollectionFullscreenCompletion {
    Reopened,
    Deferred,
    Finished,
}

impl App {
    pub(crate) fn adopt_collection_archive_navigation(
        &mut self,
        mut owner: Box<PreparedCollectionPhysicalNavigation>,
        backing: PathBuf,
        payload: PhysicalHistoryPreflightPayload,
        ctx: &egui::Context,
    ) {
        if !owner.is_current(self) || !owner.root_install_ready() {
            owner.cancel(self);
            self.show_open_admission_refusal(super::OpenAdmissionRefusal::DocumentOpenBusy);
            return;
        }
        let source = owner.path().to_path_buf();
        let intent = owner.request.action.startup_list_intent().for_book();
        let policy = super::external_open::ViewerOpenDisplayPolicy::preferences(&self.settings);
        let Some(listing) = self.prepare_physical_listing(
            source.clone(),
            payload,
            Some(&backing),
            None,
            intent.clone(),
            false,
            false,
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: owner.request.origin.collection_id,
            }),
            policy,
        ) else {
            owner.cancel(self);
            return;
        };
        let token = match self.prepare_visible_install(
            listing.source_path(),
            listing.items(),
            Some(&source),
        ) {
            Ok(token) => token,
            Err(reason) => {
                self.show_open_admission_refusal(reason);
                owner.cancel(self);
                return;
            }
        };
        // All current-source / revision / item-generation checks and preparation precede close.
        if !owner.is_current(self) {
            owner.cancel(self);
            return;
        }
        if !owner.install(self, None) {
            owner.cancel(self);
            self.show_open_admission_refusal(super::OpenAdmissionRefusal::DocumentOpenBusy);
            return;
        }
        let mut hydration = self.install_prepared_physical_listing(
            listing,
            super::VisibleInstallAuthority::StagedArchive {
                logical_source: &source,
            },
            intent,
            token,
        );
        if let Some((continuation, _)) = hydration.as_mut() {
            continuation.navigation_after_hydration =
                Some(super::MainListAfterHydration::CollectionNavigation {
                    owner,
                    ctx: ctx.clone(),
                });
        } else {
            owner.finish(self, ctx);
        }
        self.hydrate_installed_main_list(hydration);
    }
    fn collection_pdf_fullscreen_reopen(
        &self,
        action: &CollectionNavigationAction,
        kind: CollectionResolvedKind,
        continuation: Option<super::CollectionArchiveNavigationContinuation>,
    ) -> Option<super::DeferredFsReopen> {
        action
            .defers_pdf_fullscreen(kind)
            .then(|| super::DeferredFsReopen {
                history_trigger: action.history_trigger(),
                resume_slideshow: action.resume_slideshow(),
                target: continuation
                    .map(super::DeferredFsTarget::CollectionNavigation)
                    .unwrap_or(super::DeferredFsTarget::First(
                        crate::app::ArchiveBookEntry::Activation,
                    )),
                position: (self.settings.book_nav_resume.resumes()).into(),
                from_explicit_open: false,
                viewer_adoption: super::ViewerOpenAdoption::ContextContinuation,
                preserve_after_password_prompt: false,
            })
    }

    fn finish_collection_fullscreen_navigation(
        &mut self,
        ctx: &egui::Context,
        action: &CollectionNavigationAction,
        kind: CollectionResolvedKind,
        outcome: FolderOpenOutcome,
        restore_video_tile: bool,
    ) {
        if !action.reopens_fullscreen() {
            return;
        }
        let completion = match outcome {
            // Loaded PDF paths handed their reopen to enumeration/first-display before
            // reaching this tail. The owner may already have consumed it, so absence
            // from the slot is not permission to release its display holdover.
            FolderOpenOutcome::Loaded if action.defers_pdf_fullscreen(kind) => {
                CollectionFullscreenCompletion::Deferred
            }
            FolderOpenOutcome::Loaded => {
                let _ = self.reopen_fullscreen_after_folder_nav_load_with_adoption(
                    ctx,
                    restore_video_tile,
                    action.resume_slideshow(),
                    action.history_trigger(),
                    super::ViewerOpenAdoption::ContextContinuation,
                );
                CollectionFullscreenCompletion::Reopened
            }
            FolderOpenOutcome::ConversionDialogOpened => {
                let attached = if let Some(state) = self.epub_convert.as_ref() {
                    state.deferred_fullscreen.is_some()
                } else {
                    self.attach_archive_convert_deferred_fullscreen(
                        restore_video_tile,
                        action.resume_slideshow(),
                        action.history_trigger(),
                    )
                };
                if attached {
                    CollectionFullscreenCompletion::Deferred
                } else {
                    CollectionFullscreenCompletion::Finished
                }
            }
            _ => CollectionFullscreenCompletion::Finished,
        };
        if matches!(completion, CollectionFullscreenCompletion::Finished) {
            self.release_fs_nav_lock();
        }
    }

    pub(crate) fn start_collection_history_child_preflight(
        &self,
        target: &super::collection_grid::CollectionHistoryChildTarget,
    ) -> Result<PhysicalHistoryPreflight, String> {
        self.start_collection_history_child_preflight_with_password(target, None)
    }

    pub(crate) fn start_collection_history_child_preflight_with_password(
        &self,
        target: &super::collection_grid::CollectionHistoryChildTarget,
        password: Option<String>,
    ) -> Result<PhysicalHistoryPreflight, String> {
        // The prepared kind belongs to the Collection entry. A saved descendant may be a
        // different container (for example a ZIP inside a Folder entry).
        let kind = crate::folder_tree::path_eq(&target.visible_path, &target.root_source_path)
            .then_some(target.kind);
        self.start_physical_history_preflight_with_password(
            target.visible_path.clone(),
            kind,
            password,
        )
    }

    /// Probe a physical destination on a worker while the old grid remains mounted. `kind` is
    /// authoritative for a prepared Collection entry; Rating and A/B callers pass None and let
    /// the worker classify the path. No result is visible until the caller adopts it.
    pub(crate) fn start_physical_history_preflight(
        &self,
        path: std::path::PathBuf,
        kind: Option<CollectionResolvedKind>,
    ) -> Result<PhysicalHistoryPreflight, String> {
        self.start_physical_history_preflight_with_password(path, kind, None)
    }

    pub(crate) fn start_physical_history_preflight_with_password(
        &self,
        path: std::path::PathBuf,
        kind: Option<CollectionResolvedKind>,
        password: Option<String>,
    ) -> Result<PhysicalHistoryPreflight, String> {
        let folder_order_handle = self.folder_order_handle();
        let duration_wanted = self.listing_may_sort_by_duration();
        let page_count_fingerprint = self.listing_page_count_facts_fingerprint();
        let duration_cache_dir = crate::catalog::default_cache_dir();
        let tree_options = crate::folder_tree::FolderTreeOptions::from_settings(&self.settings);
        let show_hidden_files = self.settings.show_hidden_files;
        let books_root = self.settings.book_root.clone();
        let archive_cache_db = self.archive_cache_db.clone();
        let use_archive_cache = !self.settings.archive_file_handling_ignores_convertible();
        let pdf_password = password.clone().or_else(|| self.pdf_open_password(&path));
        let (want_direction, _) = super::pdf_open_direction_policy(
            &path,
            self.settings.follow_document_reading_direction,
            || {
                self.spread_db.as_ref().is_ok_and(|db| {
                    let stored = db.get_state_with_fallback(&path, None);
                    !stored.needs_document_direction(true)
                })
            },
        );
        let cancel = Arc::new(crate::pdf_loader::NavigationPreflightCancel::new());
        let worker_cancel = Arc::clone(&cancel);
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let repaint = self.edit_preview_repaint_ctx.clone();
        let spawn = std::thread::Builder::new()
            .name("physical-history-preflight".into())
            .spawn(move || {
                let result = (|| {
                    if worker_cancel.load(Ordering::Acquire) {
                        return Err("移動先の準備を取り消しました".to_string());
                    }
                    let books_root = books_root.unwrap_or_else(crate::books::default_books_root);
                    // A prepared item kind is a hint about a file, never authority over the
                    // filesystem's file-versus-directory result. In particular book.epub may
                    // be a real directory and must remain a Folder destination.
                    let metadata = std::fs::metadata(&path)
                        .map_err(|error| format!("移動先を確認できません: {error}"))?;
                    let resolved_kind = if metadata.is_dir() {
                        CollectionResolvedKind::Folder
                    } else if metadata.is_file() {
                        match kind {
                            Some(kind) => kind,
                            None => {
                                let extension = path
                                    .extension()
                                    .and_then(|value| value.to_str())
                                    .unwrap_or_default();
                                physical_history_file_kind(extension).ok_or_else(|| {
                                    "移動先は物理コンテナではありません".to_string()
                                })?
                            }
                        }
                    } else {
                        return Err("移動先は物理コンテナではありません".to_string());
                    };
                    match resolved_kind {
                        CollectionResolvedKind::Folder => {
                            super::folder_scan::scan_directory_with_filename_policy_cancel(
                                &path,
                                tree_options
                                    .archive_policy
                                    .includes_convertible_in_directory_scan(),
                                tree_options.include_epub,
                                show_hidden_files,
                                &tree_options.file_type_visibility,
                                super::folder_scan::FolderFilenamePolicy::with_root(&path, &books_root),
                                Some(worker_cancel.flag()),
                            )
                            .map(|mut scan| {
                                super::folder_scan::collect_folder_listing_metadata_facts(&path, &mut scan, &duration_cache_dir, duration_wanted, page_count_fingerprint);
                                scan.folder_order_input = crate::folder_order::FolderOrderListingInput::read_worker(folder_order_handle.as_ref(), &path);
                                PhysicalHistoryPreflightPayload::Folder(scan)
                            })
                            .map_err(|error| format!("フォルダを読み込めません: {error}"))
                        }
                        CollectionResolvedKind::Zip => {
                            // A ZIP with converted nested archives can have a cached ZIP backing.
                            // Keep DB and filesystem work off the UI thread; if the cache became
                            // unreadable, the original ZIP remains a valid destination. A native
                            // RAR backing already passed the shared Direct/cache decision.
                            if use_archive_cache
                                && !crate::rar_loader::is_rar_path(&path)
                                && let Some(db) = archive_cache_db.as_ref()
                                && let Ok(metadata) = std::fs::metadata(&path)
                                && let Some(backing_path) = db.lookup_with_visibility(
                                    &path,
                                    crate::ui_helpers::mtime_secs(&metadata),
                                    metadata.len() as i64,
                                    &tree_options.file_type_visibility,
                                )
                                && !crate::folder_tree::path_eq(&backing_path, &path)
                                && let Ok(enumeration) =
                                    crate::zip_loader::enumerate_image_entries_detailed_with_cancel(
                                        &backing_path,
                                        Some(worker_cancel.flag()),
                                    )
                            {
                                return Ok(PhysicalHistoryPreflightPayload::ZipCached {
                                    enumeration: crate::zip_loader::PreparedZipEnumeration::prepare(backing_path.clone(), enumeration, tree_options.file_type_visibility.clone()),
                                    backing_path,
                                });
                            }
                            crate::zip_loader::enumerate_image_entries_detailed_with_cancel(
                                &path,
                                Some(worker_cancel.flag()),
                            )
                            .map(|raw| crate::zip_loader::PreparedZipEnumeration::prepare(path.clone(), raw, tree_options.file_type_visibility.clone()))
                            .map(PhysicalHistoryPreflightPayload::Zip)
                            .map_err(|error| format!("書庫を読み込めません: {error}"))
                        }
                        CollectionResolvedKind::Pdf => {
                            match crate::pdf_loader::enumerate_pages_for_navigation(
                                &path,
                                pdf_password.as_deref(),
                                &worker_cancel,
                                crate::pdf_loader::EnumerateOptions { want_direction },
                            ) {
                                Ok(pages) if !pages.pages.is_empty() => {
                                    Ok(PhysicalHistoryPreflightPayload::PdfPages(pages))
                                }
                                Ok(_) => Err("PDF に表示できるページがありません".into()),
                                Err(error)
                                    if crate::pdf_loader::is_password_required_error(&error) =>
                                {
                                    Ok(PhysicalHistoryPreflightPayload::PdfPasswordRequired)
                                }
                                Err(error) => match crate::pdf_loader::typed_read_error(&error) {
                                    Some(
                                        failure @ (crate::pdf_loader::PdfReadError::NotConverted
                                        | crate::pdf_loader::PdfReadError::EpubUnavailable { .. }),
                                    ) => Ok(PhysicalHistoryPreflightPayload::PdfOpenFailure(
                                        failure.into(),
                                    )),
                                    _ => Err(format!("PDF を読み込めません: {error}")),
                                },
                            }
                        }
                        CollectionResolvedKind::ConvertibleArchive => {
                            // RAR source selection belongs to the shared scan worker, including
                            // a first-volume cache hit. Preparation must not bypass Direct-first.
                            let extension = path
                                .extension()
                                .and_then(|value| value.to_str())
                                .unwrap_or_default()
                                .to_ascii_lowercase();
                            let format =
                                crate::archive_converter::ArchiveFormat::from_extension(&extension)
                                    .ok_or_else(|| "対応していない書庫です".to_string())?;
                            // RAR content/cache decisions (including later-volume refusal) have
                            // one owner. Do not scan entries during physical preparation.
                            if format == crate::archive_converter::ArchiveFormat::Rar {
                                return Ok(PhysicalHistoryPreflightPayload::RarOpen);
                            }
                            // A valid converted backing is already the prepared destination.
                            // Check it on this worker before probing the original archive; a
                            // source may no longer be readable even though its stamped cache is.
                            if use_archive_cache
                                && format != crate::archive_converter::ArchiveFormat::Rar
                                && let Some(db) = archive_cache_db.as_ref()
                                && let Ok(metadata) = std::fs::metadata(&path)
                                && let Some(backing_path) = db.lookup_with_visibility(
                                    &path,
                                    crate::ui_helpers::mtime_secs(&metadata),
                                    metadata.len() as i64,
                                    &tree_options.file_type_visibility,
                                )
                                && !crate::folder_tree::path_eq(&backing_path, &path)
                                && let Ok(enumeration) =
                                    crate::zip_loader::enumerate_image_entries_detailed_with_cancel(
                                        &backing_path,
                                        Some(worker_cancel.flag()),
                                    )
                            {
                                return Ok(PhysicalHistoryPreflightPayload::ZipCached {
                                    enumeration: crate::zip_loader::PreparedZipEnumeration::prepare(backing_path.clone(), enumeration, tree_options.file_type_visibility.clone()),
                                    backing_path,
                                });
                            }
                            match crate::archive_converter::scan_summary_with_password_cancelable(
                                &path,
                                format,
                                password.as_deref(),
                                worker_cancel.flag(),
                            ) {
                                Ok(summary) => {
                                    Ok(PhysicalHistoryPreflightPayload::ConvertibleArchive(summary))
                                }
                                Err(crate::archive_converter::ConvertError::PasswordRequired) => {
                                    Ok(PhysicalHistoryPreflightPayload::ConvertiblePasswordRequired)
                                }
                                Err(error) => Err(format!("書庫を読み込めません: {error}")),
                            }
                        }
                        _ => Err("移動先は物理コンテナではありません".to_string()),
                    }
                })();
                if sender.send(result).is_ok()
                    && let Some(ctx) = repaint
                {
                    // The root update polls the mounted navigation owners. Wake
                    // it once at publication, independent of the active viewport.
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
            });
        match spawn {
            Ok(_) => Ok(PhysicalHistoryPreflight {
                source: PhysicalHistoryPreflightSource::Enumerating { cancel, receiver },
            }),
            Err(error) => Err(format!("移動先の準備を開始できません: {error}")),
        }
    }

    pub(crate) fn cancel_collection_navigation_intent(&mut self) {
        self.finish_collection_navigation_intent(CollectionNavigationEnd::CancelRequest);
    }

    pub(in crate::app) fn finish_collection_navigation_intent(
        &mut self,
        end: CollectionNavigationEnd,
    ) {
        let context = self.collection_grid_context_id();
        if let CollectionNavigationEnd::PresentationClosed = end {
            // The physical request and its native sequence are the accepted adoption proof.
            // Closing pixels must not invalidate that proof or disconnect its worker.
            let physical = match self.top_level_grid_view.history_navigation_transition_mut() {
                Some(super::HistoryNavigationTransition::Physical(request)) => {
                    match &mut request.intent {
                        super::PhysicalHistoryIntent::CollectionNavigation { owner }
                            if owner.context() == context
                                && owner.target.resolved_kind
                                    == CollectionResolvedKind::ConvertibleArchive =>
                        {
                            owner.retire_fullscreen_reopen();
                            true
                        }
                        _ => false,
                    }
                }
                _ => false,
            };
            let transferred = self.archive_convert.as_ref().is_some_and(|state| {
                matches!(&state.completion,
                    crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy::CollectionNavigation(owner)
                        if owner.context() == context)
            });
            self.retire_archive_convert_viewer_reopen_for_context(context);
            if physical || transferred {
                return;
            }
        }
        self.cancel_transferred_collection_archive_navigation("collection_navigation_cancelled");
        // A transferred request has no Collection pending left. End that unique physical
        // owner before advancing the native sequence or admitting a replacement lock.
        if matches!(self.top_level_grid_view.history_navigation_transition(),
            Some(super::HistoryNavigationTransition::Physical(request))
                if matches!(&request.intent, super::PhysicalHistoryIntent::CollectionNavigation { owner }
                    if owner.request.origin.context_id == self.collection_grid_context_id()))
        {
            self.replace_history_navigation_transition(None);
            self.discard_stale_staged_history_archive_conversion();
        }
        self.top_level_grid_view
            .advance_collection_navigation_sequence();
        let Some(pending) = self
            .top_level_grid_view
            .take_collection_navigation_pending()
        else {
            return;
        };
        if pending.is_pdf_password() {
            self.pdf_password_request = None;
        }
        pending.cancel();
        if pending.owns_fs_navigation_lock() {
            self.finish_fs_navigation_sequence(super::FsNavigationSequenceFinish::RequestFailed);
        }
        if let Some(action) = pending.action() {
            let action = action.clone();
            self.finish_collection_navigation_without_target_no_context(&action);
        }
    }

    fn cancel_transferred_collection_archive_navigation(&mut self, reason: &'static str) -> bool {
        let context_id = self.collection_grid_context_id();
        let transferred = self.archive_convert.as_ref().is_some_and(|state| {
            matches!(&state.completion,
                crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy::CollectionNavigation(owner)
                    if owner.context() == context_id)
        });
        transferred && self.cancel_archive_convert_for_navigation(reason)
    }

    pub(crate) fn has_collection_manual_shuffle_navigation(&self) -> bool {
        self.top_level_grid_view
            .collection_navigation_pending_ref()
            .is_some_and(|pending| pending.manual_in_context(self.collection_grid_context_id()))
    }

    pub(crate) fn has_collection_slideshow_navigation_intent(&self) -> bool {
        let context = self.collection_grid_context_id();
        self.archive_convert.as_ref().is_some_and(|state| {
            matches!(&state.completion,
                crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy::CollectionNavigation(owner)
                    if owner.context() == context && owner.request.is_slideshow())
        }) || self.top_level_grid_view.collection_navigation_pending_ref()
            .is_some_and(CollectionNavigationPending::is_slideshow)
    }

    /// Cancel only accepted page moves in this Collection; outer transfers retain ownership.
    pub(crate) fn cancel_collection_manual_shuffle_navigation(&mut self) -> Option<usize> {
        let Some(pending) = self
            .top_level_grid_view
            .take_collection_navigation_pending()
        else {
            return None;
        };
        let context = self.collection_grid_context_id();
        if pending.manual_in_context(context) {
            let target = match &pending {
                CollectionNavigationPending::AwaitingManualContinuation { stamp, .. }
                    if stamp.items_generation == self.items_generation =>
                {
                    Some(stamp.target_idx)
                }
                _ => None,
            };
            pending.cancel();
            self.top_level_grid_view
                .advance_collection_navigation_sequence();
            target
        } else {
            self.top_level_grid_view
                .set_collection_navigation_pending(Some(pending));
            None
        }
    }

    pub(crate) fn cancel_collection_slideshow_navigation_intent(&mut self) {
        if self.has_collection_slideshow_navigation_intent() {
            self.cancel_collection_navigation_intent();
        }
    }

    pub(crate) fn cancel_collection_media_eof_navigation_intent(&mut self) {
        let transferred = self.archive_convert.as_ref().is_some_and(|state|
            matches!(&state.completion,
                crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy::CollectionNavigation(owner)
                    if owner.context() == self.collection_grid_context_id() && owner.request.action.is_media_eof()));
        if transferred {
            self.cancel_collection_navigation_intent();
            return;
        }

        let is_media_eof = self
            .top_level_grid_view
            .take_collection_navigation_pending()
            .map(|pending| {
                let is_media_eof = pending.is_media_eof();
                self.top_level_grid_view
                    .set_collection_navigation_pending(Some(pending));
                is_media_eof
            })
            .unwrap_or(false);
        if is_media_eof {
            self.cancel_collection_navigation_intent();
        }
    }

    fn collection_navigation_identity_at(
        prepared: &CollectionPreparedSnapshot,
        index: usize,
    ) -> Option<CollectionNavigationEntryIdentity> {
        prepared
            .entries
            .get(index)
            .map(|entry| CollectionNavigationEntryIdentity {
                entry_id: entry.entry_id,
                source_key: entry.source_key.clone(),
            })
    }

    fn collection_root_navigation_origin(
        &mut self,
        fs_idx: usize,
        capture_spread: bool,
    ) -> Option<CollectionNavigationOrigin> {
        let partner_idx = if capture_spread {
            match self.resolve_visible_spread_pair(fs_idx) {
                crate::ui_fullscreen::SpreadPair::Single => None,
                crate::ui_fullscreen::SpreadPair::Double { left, right } => (left != fs_idx)
                    .then_some(left)
                    .or_else(|| (right != fs_idx).then_some(right)),
            }
        } else {
            None
        };
        let session = self.top_level_grid_view.collection_session()?;
        if matches!(session.load, CollectionGridLoadState::Deleted { .. }) {
            return None;
        }
        if !matches!(session.position, CollectionGridPosition::Root)
            || session.installed_items_generation != Some(self.items_generation)
        {
            return None;
        }
        let prepared = session.prepared()?;
        let primary = Self::collection_navigation_identity_at(prepared, fs_idx)?;
        let entry = prepared.entries.get(fs_idx)?;
        if !matches!(
            entry.availability,
            crate::collection_store::CollectionSourcePreparation::Available {
                kind: CollectionResolvedKind::Image
                    | CollectionResolvedKind::Video
                    | CollectionResolvedKind::Audio,
                ..
            }
        ) {
            return None;
        }
        let partner =
            partner_idx.and_then(|index| Self::collection_navigation_identity_at(prepared, index));
        Some(CollectionNavigationOrigin {
            grid_source: CollectionNavigationGridSource::Root,
            context_id: self.collection_grid_context_id(),
            collection_id: session.identity.collection_id,
            surface_generation: self.top_level_grid_view.generation(),
            items_generation: self.items_generation,
            intent_sequence: self.top_level_grid_view.collection_navigation_sequence(),
            anchor: Some(CollectionNavigationAnchor { primary, partner }),
        })
    }

    fn collection_outer_navigation_origin(
        &self,
        current_idx: Option<usize>,
    ) -> Option<CollectionNavigationOrigin> {
        if let Some(session) = self.top_level_grid_view.collection_session() {
            if matches!(session.load, CollectionGridLoadState::Deleted { .. }) {
                return None;
            }
            let anchor = match &session.position {
                CollectionGridPosition::PhysicalSource {
                    entry_id,
                    source_key,
                    ..
                } => Some(CollectionNavigationAnchor {
                    primary: CollectionNavigationEntryIdentity {
                        entry_id: *entry_id,
                        source_key: source_key.clone(),
                    },
                    partner: None,
                }),
                CollectionGridPosition::Root
                    if session.installed_items_generation == Some(self.items_generation) =>
                {
                    current_idx
                        .or(self.selected)
                        .and_then(|index| session.prepared()?.entries.get(index))
                        .map(|entry| CollectionNavigationAnchor {
                            primary: CollectionNavigationEntryIdentity {
                                entry_id: entry.entry_id,
                                source_key: entry.source_key.clone(),
                            },
                            partner: None,
                        })
                }
                CollectionGridPosition::Root => None,
            };
            let grid_source = if current_idx.is_none()
                && matches!(
                    session.position,
                    CollectionGridPosition::PhysicalSource { .. }
                ) {
                CollectionNavigationGridSource::PhysicalSource(Box::new(
                    self.collection_grid_physical_reload_owner(&self.effective_folder()?)?,
                ))
            } else {
                CollectionNavigationGridSource::Root
            };
            return Some(CollectionNavigationOrigin {
                grid_source,
                context_id: self.collection_grid_context_id(),
                collection_id: session.identity.collection_id,
                surface_generation: self.top_level_grid_view.generation(),
                items_generation: self.items_generation,
                intent_sequence: self.top_level_grid_view.collection_navigation_sequence(),
                anchor,
            });
        }
        let TopLevelGridRestore::Collection(restore) = self.top_level_grid_view.return_to()? else {
            return None;
        };
        let anchor = restore
            .viewport_anchor
            .as_ref()
            .map(|anchor| CollectionNavigationAnchor {
                primary: CollectionNavigationEntryIdentity {
                    entry_id: anchor.entry_id,
                    source_key: anchor.source_key.clone(),
                },
                partner: None,
            });
        Some(CollectionNavigationOrigin {
            grid_source: CollectionNavigationGridSource::Root,
            context_id: self.collection_grid_context_id(),
            collection_id: restore.identity.collection_id,
            surface_generation: self.top_level_grid_view.generation(),
            items_generation: self.items_generation,
            intent_sequence: self.top_level_grid_view.collection_navigation_sequence(),
            anchor,
        })
    }

    fn enqueue_collection_navigation(
        &mut self,
        ctx: &egui::Context,
        origin: CollectionNavigationOrigin,
        action: CollectionNavigationAction,
    ) -> bool {
        let scope = crate::collection_store::CollectionReadScope::viewer(
            "navigation",
            origin.context_id.serial(),
            origin.surface_generation,
        );
        let navigation = self.main_folder_history_available().then(|| {
            let proof = self
                .smart_folder_source_lease()
                .map(super::MainListSourceProof::Surface)
                .unwrap_or(super::MainListSourceProof::Row);
            self.capture_main_list_navigation(
                super::MainHistoryOperation::Restore { route: None },
                proof,
            )
            .with_auto_aspect_navigation()
        });
        let slideshow_visible_entries =
            matches!(action, CollectionNavigationAction::Slideshow { .. })
                .then(|| self.collection_shuffle_input(origin.collection_id))
                .flatten()
                .and_then(|input| input.visible_entries);
        let request = CollectionNavigationRequest {
            origin,
            action,
            slideshow_visible_entries,
            root_thumbnail_sources: None,
            perf_started_at: crate::perf::is_enabled().then(std::time::Instant::now),
            lease: crate::collection_store::CollectionReadLease::new(
                scope,
                Instant::now(),
                "admission",
            ),
            book_owner: None,
            navigation,
        };
        if request.navigation.is_some() {
            self.retire_replaced_main_list_requests(Some(super::MainListRequestOwner::Collection));
        }
        // Retire the previous physical owner before acquiring this request's lock,
        // even when both requests start from the same unchanged item generation.
        if let CollectionNavigationAction::OuterFullscreen {
            fs_idx,
            resume_slideshow,
            ..
        } = &request.action
        {
            if *resume_slideshow {
                self.capture_fs_nav_holdover(*fs_idx);
            } else {
                self.begin_fs_folder_navigation_sequence(ctx, *fs_idx);
            }
        }
        self.top_level_grid_view
            .set_collection_navigation_pending(None);
        self.start_or_defer_collection_navigation(ctx, request, None);
        true
    }

    fn start_or_defer_collection_navigation(
        &mut self,
        ctx: &egui::Context,
        mut request: CollectionNavigationRequest,
        watch: Option<CollectionRevisionWatch>,
    ) {
        let now = Instant::now();
        request.lease.activate(now, "admission");
        if !self.collection_navigation_request_is_current(&request) {
            request.lease.finish(now, "replaced");
            self.finish_collection_navigation_rejected_request(ctx, &request);
            return;
        }
        if !request.lease.is_due(now) {
            self.top_level_grid_view
                .set_collection_navigation_pending(Some(
                    CollectionNavigationPending::RequestNeeded { request, watch },
                ));
            if let Some(delay) = self.top_level_grid_view.collection_navigation_poll_delay() {
                ctx.request_repaint_after(delay);
            }
            return;
        }
        let client = match self.collection_store_client_for_read() {
            Ok(Some(client)) => client,
            Ok(None) => {
                self.finish_collection_navigation_read_error(
                    ctx,
                    &request,
                    "保存先が利用できません",
                );
                return;
            }
            Err(error) if error.is_read_retryable() => {
                self.defer_collection_navigation_read(ctx, request, watch);
                return;
            }
            Err(error) => {
                self.finish_collection_navigation_store_error(ctx, &request, &error);
                return;
            }
        };
        // Establish the revision watch before enqueueing the actor load. The load reply is the
        // decision linearization point; a later notice causes an exact-revision restart.
        let watch = match watch {
            Some(watch) => watch,
            None => match client.subscribe() {
                Ok(watch) => watch,
                Err(error) if error.is_read_retryable() => {
                    self.defer_collection_navigation_read(ctx, request, None);
                    return;
                }
                Err(error) => {
                    self.finish_collection_navigation_store_error(ctx, &request, &error);
                    return;
                }
            },
        };
        let receiver = match client.load_collection(request.origin.collection_id) {
            Ok(receiver) => receiver,
            Err(error) if error.is_read_retryable() => {
                self.defer_collection_navigation_read(ctx, request, Some(watch));
                return;
            }
            Err(error) => {
                self.finish_collection_navigation_store_error(ctx, &request, &error);
                return;
            }
        };
        if crate::perf::is_enabled() {
            crate::perf::event(
                "collection",
                "navigation_begin",
                None,
                0,
                &[
                    (
                        "collection_id",
                        serde_json::Value::from(request.origin.collection_id.as_uuid().to_string()),
                    ),
                    (
                        "request_sequence",
                        serde_json::Value::from(request.origin.intent_sequence),
                    ),
                    (
                        "request_id",
                        serde_json::Value::from(request.lease.request_id()),
                    ),
                    (
                        "surface_generation",
                        serde_json::Value::from(request.origin.surface_generation),
                    ),
                ],
            );
        }
        request.lease.phase_progress(now, "snapshot");
        self.top_level_grid_view
            .set_collection_navigation_pending(Some(CollectionNavigationPending::Snapshot {
                request,
                watch,
                receiver,
            }));
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    }

    fn defer_collection_navigation_read(
        &mut self,
        ctx: &egui::Context,
        mut request: CollectionNavigationRequest,
        watch: Option<CollectionRevisionWatch>,
    ) {
        let now = Instant::now();
        request.lease.defer(now, "admission");
        self.top_level_grid_view
            .set_collection_navigation_pending(Some(CollectionNavigationPending::RequestNeeded {
                request,
                watch,
            }));
        if let Some(delay) = self.top_level_grid_view.collection_navigation_poll_delay() {
            ctx.request_repaint_after(delay);
        }
    }

    fn finish_collection_navigation_read_error(
        &mut self,
        ctx: &egui::Context,
        request: &CollectionNavigationRequest,
        reason: &str,
    ) {
        if !self.collection_navigation_request_owner_is_current(request) {
            self.finish_collection_navigation_without_target_no_context(&request.action);
            return;
        }
        // A terminal failure consumes this EOF claim. Rolling it back would silently retry
        // the same EOF and could resume an internal loop after its metadata was cleared.
        if !self.finish_collection_navigation_eof(&request.action) {
            self.finish_collection_navigation_without_target_no_context(&request.action);
        }
        if request.is_slideshow() {
            self.stop_slideshow_playback();
        }
        self.show_feedback_warning(format!("コレクションを読み込めませんでした: {reason}"));
        ctx.request_repaint();
    }

    fn finish_collection_navigation_store_error(
        &mut self,
        ctx: &egui::Context,
        request: &CollectionNavigationRequest,
        error: &CollectionStoreError,
    ) {
        crate::logger::log(format!(
            "[collection-nav] terminal store read failed: {error}"
        ));
        self.finish_collection_navigation_read_error(ctx, request, &error.user_message());
    }

    pub(crate) fn start_collection_manual_navigation(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        delta: i32,
        landing: ManualMediaNavigationLanding,
        wrap: bool,
    ) -> bool {
        self.start_collection_manual_navigation_with_landing(
            ctx, fs_idx, delta, landing, wrap, None,
        )
    }

    pub(crate) fn start_collection_manual_navigation_with_landing(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        delta: i32,
        landing: ManualMediaNavigationLanding,
        wrap: bool,
        page_landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> bool {
        self.start_collection_manual_navigation_inner(
            ctx,
            fs_idx,
            delta,
            landing,
            false,
            wrap,
            page_landing,
        )
    }

    pub(crate) fn start_collection_manual_display_unit_navigation_with_landing(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        delta: i32,
        landing: ManualMediaNavigationLanding,
        wrap: bool,
        page_landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> bool {
        self.start_collection_manual_navigation_inner(
            ctx,
            fs_idx,
            delta,
            landing,
            true,
            wrap,
            page_landing,
        )
    }

    fn start_collection_manual_navigation_inner(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        delta: i32,
        landing: ManualMediaNavigationLanding,
        display_unit_step: bool,
        wrap: bool,
        page_landing: Option<crate::ui_fullscreen::FsPageLanding>,
    ) -> bool {
        if self.document_open_modal_admission_blocked() {
            if delta != 0 {
                self.record_document_open_modal_refusal("collection_manual_navigation");
            }
            return false;
        }
        if delta == 0 {
            return false;
        }
        let still_only = self.continuous_reading_active_for_idx(fs_idx);
        // A native source swap can still report its old presenter index after the latest
        // collection root has been installed. The continuation stamp, rather than that transient
        // index, owns inputs until the landing completes, so admit queued steps before trying to
        // reconstruct a fresh origin from `fs_idx`.
        if let Some(mut pending) = self
            .top_level_grid_view
            .take_collection_navigation_pending()
        {
            let continuation_is_current = matches!(
                &pending,
                CollectionNavigationPending::AwaitingManualContinuation {
                    stamp,
                    landing: active_landing,
                    ..
                } if *active_landing == landing
                    && self.collection_navigation_manual_continuation_is_current(stamp, landing)
            );
            if continuation_is_current {
                let accepted = match &mut pending {
                    CollectionNavigationPending::AwaitingManualContinuation {
                        steps,
                        page_landing: active_page_landing,
                        display_unit_step: active_display_unit_step,
                        still_only: active_still_only,
                        wrap: active_wrap,
                        ..
                    } if *active_wrap != wrap => {
                        // A changed wrap policy starts a new intent, discarding the old queued
                        // inputs. Keep the landing owner until its native swap completes: the
                        // caller's presenter index may still belong to the previous root order.
                        *steps = delta.clamp(-32, 32);
                        *active_display_unit_step = display_unit_step;
                        *active_still_only = still_only;
                        *active_wrap = wrap;
                        *active_page_landing = page_landing;
                        true
                    }
                    _ => pending.accumulate_manual_with_landing(
                        delta,
                        landing,
                        still_only,
                        display_unit_step,
                        wrap,
                        page_landing,
                    ),
                };
                if accepted {
                    let sequence = self
                        .top_level_grid_view
                        .advance_collection_navigation_sequence();
                    pending.set_intent_sequence(sequence);
                    self.top_level_grid_view
                        .set_collection_navigation_pending(Some(pending));
                    return true;
                }
            }
            self.top_level_grid_view
                .set_collection_navigation_pending(Some(pending));
        }
        let Some(mut origin) = self.collection_root_navigation_origin(fs_idx, true) else {
            return false;
        };
        let delta = if display_unit_step
            && origin
                .anchor
                .as_ref()
                .is_some_and(|anchor| anchor.partner.is_some())
        {
            delta.signum()
        } else {
            delta
        };
        let sequence = self
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        if self
            .top_level_grid_view
            .accumulate_collection_manual_navigation_with_landing(
                delta,
                landing,
                still_only,
                display_unit_step,
                wrap,
                page_landing,
            )
        {
            if let Some(pending) = self
                .top_level_grid_view
                .take_collection_navigation_pending()
            {
                let mut pending = pending;
                pending.set_intent_sequence(sequence);
                self.top_level_grid_view
                    .set_collection_navigation_pending(Some(pending));
            }
            return true;
        }
        origin.intent_sequence = sequence;
        self.enqueue_collection_navigation(
            ctx,
            origin,
            CollectionNavigationAction::Manual {
                fs_idx,
                delta,
                queued_steps: 0,
                display_unit_step,
                landing,
                page_landing,
                still_only,
                wrap,
            },
        )
    }

    fn enqueue_or_reuse_collection_automatic_navigation(
        &mut self,
        ctx: &egui::Context,
        mut origin: CollectionNavigationOrigin,
        action: CollectionNavigationAction,
    ) -> bool {
        if self.document_open_modal_admission_blocked() {
            return false;
        }
        if let Some(pending) = self
            .top_level_grid_view
            .take_collection_navigation_pending()
        {
            let same = pending.matches_automatic_intent(&origin, &action);
            self.top_level_grid_view
                .set_collection_navigation_pending(Some(pending));
            if same {
                return true;
            }
        }
        origin.intent_sequence = self
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        self.enqueue_collection_navigation(ctx, origin, action)
    }

    pub(crate) fn start_collection_slideshow_navigation(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
    ) -> bool {
        let Some(origin) = self.collection_root_navigation_origin(fs_idx, true) else {
            return false;
        };
        self.enqueue_or_reuse_collection_automatic_navigation(
            ctx,
            origin,
            CollectionNavigationAction::Slideshow {
                fs_idx,
                end_action: self.settings.slideshow_end_action,
                outer: false,
            },
        )
    }

    fn promote_collection_slideshow_to_outer(
        &mut self,
        request: &mut CollectionNavigationRequest,
        prepared: &CollectionPreparedSnapshot,
    ) {
        let visible = request
            .slideshow_visible_entries
            .as_ref()
            .map(|entries| entries.iter().collect::<std::collections::HashSet<_>>());
        if self.slideshow_shuffle_active()
            && let Some(entry) = prepared.entries.iter().rev().find(|entry| {
                visible
                    .as_ref()
                    .is_none_or(|visible| visible.contains(&entry.entry_id))
                    && matches!(
                        entry.availability,
                        crate::collection_store::CollectionSourcePreparation::Available {
                            kind: CollectionResolvedKind::Image,
                            ..
                        }
                    )
            })
        {
            request.origin.anchor = Some(CollectionNavigationAnchor {
                primary: CollectionNavigationEntryIdentity {
                    entry_id: entry.entry_id,
                    source_key: entry.source_key.clone(),
                },
                partner: None,
            });
        }
        let CollectionNavigationAction::Slideshow { fs_idx, outer, .. } = &mut request.action
        else {
            return;
        };
        if *outer {
            return;
        }
        self.capture_fs_nav_holdover(*fs_idx);
        self.retire_slideshow_playback();
        request.slideshow_visible_entries = None;
        *outer = true;
    }

    /// Share the origin's order between tree and sibling input. The caller keeps its
    /// existing snapshot/search/filter priority and (for tree input) ZIP-internal DFS.
    pub(crate) fn start_list_origin_grid_navigation(
        &mut self,
        ctx: &egui::Context,
        forward: bool,
        sibling: bool,
    ) -> bool {
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("list_origin_grid_navigation");
            return true;
        }
        if sibling
            && self
                .top_level_grid_view
                .collection_session()
                .is_some_and(|session| matches!(session.position, CollectionGridPosition::Root))
        {
            return false;
        }
        self.start_collection_outer_grid_navigation(ctx, forward)
            || ((!sibling || self.smart_folder_book_navigation_available())
                && self.start_smart_folder_scope_nav(forward, false))
    }

    pub(crate) fn smart_folder_book_navigation_available(&self) -> bool {
        self.top_level_grid_view
            .smart_folder()
            .is_some_and(|state| {
                !matches!(
                    state.position,
                    super::top_level_grid_view::SmartFolderPosition::Root
                )
            })
    }

    pub(crate) fn has_detached_collection_navigation_origin(&self) -> bool {
        // Keep Ctrl+up/down's existing return-origin semantics. A temporary list can
        // also retain this return destination; sibling input uses the owner below.
        self.top_level_grid_view.collection_session().is_none()
            && matches!(
                self.top_level_grid_view.return_to(),
                Some(TopLevelGridRestore::Collection(_))
            )
    }

    pub(crate) fn collection_sibling_navigation_origin_available(&self) -> bool {
        match self.top_level_grid_view.surface() {
            TopLevelGridSurface::Collection(_) => {
                self.top_level_grid_view.collection_session().is_some()
            }
            TopLevelGridSurface::Folder => {
                self.navigation_scope == super::ViewerNavigationScope::DetachedPhysical
                    && self.has_detached_collection_navigation_origin()
            }
            // Snapshot/Search return_to is a restoration destination, not this list's owner.
            _ => false,
        }
    }

    pub(crate) fn independent_collection_sibling_navigation_available(&self) -> bool {
        self.projected_viewer_context_id() != self.viewer_context_main()
            && self.collection_sibling_navigation_origin_available()
    }

    pub(crate) fn start_list_origin_fullscreen_navigation(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        forward: bool,
        native_toast: bool,
        sibling: bool,
    ) -> bool {
        self.start_list_origin_fullscreen_navigation_with_admission(
            ctx,
            fs_idx,
            forward,
            native_toast,
            sibling,
            &BookDfsAdmission::NewRequest,
        )
    }

    pub(crate) fn start_list_origin_fullscreen_navigation_with_admission(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        forward: bool,
        native_toast: bool,
        sibling: bool,
        admission: &BookDfsAdmission,
    ) -> bool {
        if !admission.allows(self) {
            if matches!(admission, BookDfsAdmission::NewRequest) {
                self.record_document_open_modal_refusal("list_origin_fullscreen_navigation");
            }
            return true;
        }
        if (!sibling || self.collection_sibling_navigation_origin_available())
            && self.start_collection_outer_fullscreen_navigation_with_admission(
                ctx,
                fs_idx,
                forward,
                false,
                native_toast,
                admission,
            )
        {
            return true;
        }
        if self.top_level_grid_view.smart_folder().is_some()
            && (!sibling || self.smart_folder_book_navigation_available())
        {
            self.begin_fs_folder_navigation_sequence(ctx, fs_idx);
            return self.start_smart_folder_scope_nav_with_admission(forward, true, admission);
        }
        false
    }

    /// An unresolved origin-order request already owns its destination sequence. Admit
    /// compatible presses before the generic sequence gate, without routing a new target.
    pub(crate) fn list_origin_fullscreen_navigation_can_accumulate(&self, sibling: bool) -> bool {
        ((!sibling || self.collection_sibling_navigation_origin_available())
            && self
                .top_level_grid_view
                .collection_outer_navigation_available(true))
            || ((!sibling || self.smart_folder_book_navigation_available())
                && (self.staged_smart_fullscreen_ctrl_step_available()
                    || matches!(
                        self.inflight_fullscreen_folder_nav_mode(false),
                        Some(super::FolderNavMode::SmartFolder { .. })
                    )))
    }

    pub(crate) fn accumulate_list_origin_fullscreen_navigation(
        &mut self,
        forward: bool,
        sibling: bool,
    ) -> bool {
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("accumulate_list_origin_fullscreen_navigation");
            return true;
        }
        if (!sibling || self.collection_sibling_navigation_origin_available())
            && self
                .top_level_grid_view
                .accumulate_collection_outer_navigation(true, forward)
        {
            return true;
        }
        if !sibling || self.smart_folder_book_navigation_available() {
            if self.accumulate_staged_smart_fullscreen_ctrl_step(forward) {
                return true;
            }
            if let Some(mode @ super::FolderNavMode::SmartFolder { .. }) =
                self.inflight_fullscreen_folder_nav_mode(false)
            {
                // The same-kind branch of start_folder_nav only extends its existing worker.
                if let Some(current) = self.effective_folder() {
                    self.start_folder_nav(current, forward, mode);
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn start_collection_outer_grid_navigation(
        &mut self,
        ctx: &egui::Context,
        forward: bool,
    ) -> bool {
        if self.document_open_modal_admission_blocked() {
            self.record_document_open_modal_refusal("collection_outer_grid_navigation");
            return false;
        }
        if self
            .top_level_grid_view
            .accumulate_collection_outer_navigation(false, forward)
        {
            let sequence = self
                .top_level_grid_view
                .advance_collection_navigation_sequence();
            if let Some(pending) = self
                .top_level_grid_view
                .take_collection_navigation_pending()
            {
                let mut pending = pending;
                pending.set_intent_sequence(sequence);
                self.top_level_grid_view
                    .set_collection_navigation_pending(Some(pending));
            }
            return true;
        }
        let Some(mut origin) = self.collection_outer_navigation_origin(None) else {
            return false;
        };
        origin.intent_sequence = self
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        self.enqueue_collection_navigation(
            ctx,
            origin,
            CollectionNavigationAction::OuterGrid {
                forward,
                queued_steps: 0,
            },
        )
    }

    pub(crate) fn start_collection_outer_fullscreen_navigation(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        forward: bool,
        resume_slideshow: bool,
        native_toast: bool,
    ) -> bool {
        self.start_collection_outer_fullscreen_navigation_with_admission(
            ctx,
            fs_idx,
            forward,
            resume_slideshow,
            native_toast,
            &BookDfsAdmission::NewRequest,
        )
    }

    pub(crate) fn start_collection_outer_fullscreen_navigation_with_admission(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        forward: bool,
        resume_slideshow: bool,
        native_toast: bool,
        admission: &BookDfsAdmission,
    ) -> bool {
        if !admission.allows(self) {
            if !resume_slideshow && matches!(admission, BookDfsAdmission::NewRequest) {
                self.record_document_open_modal_refusal("collection_outer_fullscreen_navigation");
            }
            return false;
        }
        if self
            .top_level_grid_view
            .accumulate_collection_outer_navigation(true, forward)
        {
            let sequence = self
                .top_level_grid_view
                .advance_collection_navigation_sequence();
            if let Some(pending) = self
                .top_level_grid_view
                .take_collection_navigation_pending()
            {
                let mut pending = pending;
                pending.set_intent_sequence(sequence);
                self.top_level_grid_view
                    .set_collection_navigation_pending(Some(pending));
            }
            return true;
        }
        let Some(mut origin) = self.collection_outer_navigation_origin(Some(fs_idx)) else {
            return false;
        };
        origin.intent_sequence = self
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        self.enqueue_collection_navigation(
            ctx,
            origin,
            CollectionNavigationAction::OuterFullscreen {
                fs_idx,
                forward,
                resume_slideshow,
                native_toast,
                queued_steps: 0,
            },
        )
    }

    pub(crate) fn collection_outer_fullscreen_navigation_available(&self, fs_idx: usize) -> bool {
        self.top_level_grid_view
            .collection_outer_navigation_available(true)
            || self
                .collection_outer_navigation_origin(Some(fs_idx))
                .is_some()
    }

    pub(crate) fn start_collection_video_eof_navigation(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        seek_serial: u64,
    ) -> bool {
        let Some(origin) = self.collection_root_navigation_origin(fs_idx, false) else {
            return false;
        };
        let Some(player_identity) = self.media_navigation_player_identity(fs_idx) else {
            return false;
        };
        self.enqueue_or_reuse_collection_automatic_navigation(
            ctx,
            origin,
            CollectionNavigationAction::VideoContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                wraps: self.video_continuous_mode.wraps(),
            },
        )
    }

    #[cfg(windows)]
    pub(crate) fn start_collection_video_audio_mode_eof_navigation(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        seek_serial: u64,
    ) -> bool {
        let Some(origin) = self.collection_root_navigation_origin(fs_idx, false) else {
            return false;
        };
        let Some(player_identity) = self.media_navigation_player_identity(fs_idx) else {
            return false;
        };
        self.enqueue_or_reuse_collection_automatic_navigation(
            ctx,
            origin,
            CollectionNavigationAction::VideoAudioModeContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                wraps: self.video_continuous_mode.wraps(),
            },
        )
    }

    pub(crate) fn start_collection_music_eof_navigation(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        seek_serial: u64,
    ) -> bool {
        let Some(origin) = self.collection_root_navigation_origin(fs_idx, false) else {
            return false;
        };
        let Some(player_identity) = self.media_navigation_player_identity(fs_idx) else {
            return false;
        };
        self.enqueue_or_reuse_collection_automatic_navigation(
            ctx,
            origin,
            CollectionNavigationAction::MusicContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                wraps: self.video_continuous_mode.wraps(),
            },
        )
    }

    pub(in crate::app) fn resume_collection_pdf_password_request(
        &mut self,
        path: &std::path::Path,
        password: String,
        save: bool,
    ) -> bool {
        let Some(pending) = self
            .top_level_grid_view
            .take_collection_navigation_pending()
        else {
            return false;
        };
        let CollectionNavigationPending::AwaitingPdfPassword {
            mut request,
            watch,
            revision_wake: _,
            prepared,
            target,
        } = pending
        else {
            self.top_level_grid_view
                .set_collection_navigation_pending(Some(pending));
            return false;
        };
        if !crate::folder_tree::path_eq(path, &target.source_path)
            || !self.collection_navigation_exact_target_is_current(&request, &prepared, &target)
        {
            self.finish_collection_navigation_without_target_no_context(&request.action);
            return true;
        }
        let cancel = Arc::new(crate::pdf_loader::NavigationPreflightCancel::new());
        let worker_cancel = Arc::clone(&cancel);
        let worker_path = target.source_path.clone();
        let worker_password = password.clone();
        let want_direction = self.settings.follow_document_reading_direction
            && self.spread_db.as_ref().is_ok_and(|db| {
                let stored = db.get_state_with_fallback(&worker_path, None);
                stored.needs_document_direction(true)
            });
        let (sender, receiver) = std::sync::mpsc::channel();
        let spawn = std::thread::Builder::new()
            .name("collection-pdf-password-preflight".into())
            .spawn(move || {
                let result = crate::pdf_loader::enumerate_pages_for_navigation(
                    &worker_path,
                    Some(&worker_password),
                    &worker_cancel,
                    crate::pdf_loader::EnumerateOptions { want_direction },
                );
                let _ = sender.send(result);
            });
        if spawn.is_err() {
            request.lease.finish(Instant::now(), "error");
            self.finish_collection_navigation_without_target_no_context(&request.action);
            return true;
        }
        request
            .lease
            .resume(Instant::now(), "pdf_password_preflight");
        self.top_level_grid_view
            .set_collection_navigation_pending(Some(
                CollectionNavigationPending::PdfPasswordPreflighting {
                    request,
                    watch,
                    prepared,
                    target,
                    password,
                    save,
                    cancel,
                    receiver,
                },
            ));
        true
    }

    pub(in crate::app) fn cancel_collection_pdf_password_request(&mut self) -> bool {
        let Some(pending) = self
            .top_level_grid_view
            .take_collection_navigation_pending()
        else {
            return false;
        };
        pending.cancel();
        match pending {
            CollectionNavigationPending::AwaitingPdfPassword { mut request, .. }
            | CollectionNavigationPending::PdfPasswordPreflighting { mut request, .. } => {
                request.lease.finish(Instant::now(), "cancelled");
                self.finish_collection_navigation_without_target_no_context(&request.action);
                true
            }
            pending => {
                self.top_level_grid_view
                    .set_collection_navigation_pending(Some(pending));
                false
            }
        }
    }

    fn restart_collection_navigation(
        &mut self,
        ctx: &egui::Context,
        mut request: CollectionNavigationRequest,
    ) {
        request.root_thumbnail_sources = None;
        request.book_owner = None;
        request.origin.surface_generation = self.top_level_grid_view.generation();
        request.origin.items_generation = self.items_generation;
        request.lease.defer(Instant::now(), "restart");
        self.start_or_defer_collection_navigation(ctx, request, None);
    }

    fn spawn_collection_navigation_prepare(
        &mut self,
        ctx: &egui::Context,
        mut request: CollectionNavigationRequest,
        watch: CollectionRevisionWatch,
        snapshot: CollectionSnapshot,
    ) {
        request.lease.phase_progress(Instant::now(), "prepare");
        let exact_revision = snapshot.revision();
        let reuse_key =
            self.collection_grid_prepare_reuse_key(request.origin.collection_id, exact_revision);
        let retained = self
            .top_level_grid_view
            .collection_session()
            .filter(|session| session.identity.collection_id == request.origin.collection_id)
            .and_then(CollectionGridSession::installed_presentation)
            .filter(|presentation| {
                presentation.reuse_key == reuse_key
                    && presentation.page_edit_revision == self.page_edit_revision
                    && presentation
                        .page_edit_snapshot
                        .as_ref()
                        .and_then(|snapshot| snapshot.stamp)
                        .is_some_and(|stamp| {
                            crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(stamp)
                        })
                    && reuse_key.order.matches_prepared(&presentation.prepared)
            })
            .and_then(|presentation| {
                presentation.sources.retained().and_then(|sources| {
                    presentation.page_edit_snapshot.as_ref().map(|snapshot| {
                        (
                            Arc::clone(&presentation.prepared),
                            Arc::clone(sources),
                            Arc::clone(snapshot),
                            Arc::clone(&presentation.page_identity_index),
                        )
                    })
                })
            });
        if let Some((prepared, sources, edit_snapshot, page_identity_index)) = retained {
            let mut owner = CollectionGridNavigationSources::new(
                reuse_key,
                self.page_edit_revision,
                CollectionGridPresentationSources::Retained(sources),
                None,
                page_identity_index,
            );
            owner.retained_edit_snapshot = Some(edit_snapshot);
            request.root_thumbnail_sources = Some(Arc::new(owner));
            let target_kind = request.action.target_kind();
            self.spawn_collection_navigation_preflight(ctx, request, watch, prepared, target_kind);
            return;
        }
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
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (sender, receiver) = std::sync::mpsc::channel();
        let collection_id = request.origin.collection_id;
        let request_sequence = request.origin.intent_sequence;
        #[cfg(test)]
        let test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::capture();
        let spawn = std::thread::Builder::new()
            .name("collection-navigation-prepare".into())
            .spawn(move || {
                #[cfg(test)]
                let _test_epoch_scope =
                    test_epoch_scope.map(crate::page_edit_write_epoch::TestEpochScope::enter);
                let perf_start = crate::perf::is_enabled().then(std::time::Instant::now);
                let result = super::collection_grid::prepare_collection_grid_install(
                    &snapshot,
                    &display_order,
                    &settings,
                    &worker_cancel,
                    None,
                    pin_stamp,
                    folder_pin_stamp,
                    thumbnail_source_epoch,
                    page_edit_availability,
                    page_edit_revision,
                );
                if let Some(start) = perf_start {
                    crate::perf::event(
                        "collection",
                        "navigation_prepare",
                        None,
                        0,
                        &[
                            (
                                "collection_id",
                                serde_json::Value::from(collection_id.as_uuid().to_string()),
                            ),
                            (
                                "request_sequence",
                                serde_json::Value::from(request_sequence),
                            ),
                            ("revision", serde_json::Value::from(exact_revision)),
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
                let _ = sender.send(result);
            });
        if spawn.is_err() {
            self.finish_collection_navigation_request_without_target(ctx, &request);
            return;
        }
        self.top_level_grid_view
            .set_collection_navigation_pending(Some(CollectionNavigationPending::Preparing {
                request,
                watch,
                exact_revision,
                cancel,
                receiver,
            }));
    }

    fn collection_shuffle_input(
        &self,
        collection_id: CollectionId,
    ) -> Option<CollectionShuffleInput> {
        if !self.slideshow_shuffle_active() {
            return None;
        }
        let shuffle = self.slideshow_shuffle.as_ref()?;
        let visible_entries = self
            .top_level_grid_view
            .collection_session()
            .filter(|session| {
                session.identity.collection_id == collection_id
                    && matches!(session.position, CollectionGridPosition::Root)
                    && session.installed_items_generation == Some(self.items_generation)
            })
            .and_then(|session| session.prepared())
            .map(|mounted| {
                self.visible_indices
                    .iter()
                    .filter_map(|&index| mounted.entries.get(index).map(|entry| entry.entry_id))
                    .collect()
            });
        Some(CollectionShuffleInput {
            seed: shuffle.seed,
            first: shuffle.first,
            last: shuffle.last,
            visible_entries,
        })
    }

    fn collection_navigation_shuffle(
        &mut self,
        prepared: &Arc<CollectionPreparedSnapshot>,
        request: &CollectionNavigationRequest,
        target_kind: CollectionNavigationTargetKind,
    ) -> Option<crate::collection_store::CollectionNavigationShuffle> {
        use crate::slideshow_shuffle::{keyed_entries, rank_keyed};
        if target_kind == CollectionNavigationTargetKind::OuterContainer {
            return None;
        }
        let input = match &request.action {
            CollectionNavigationAction::Manual { fs_idx, .. }
                if self
                    .items
                    .get(*fs_idx)
                    .is_some_and(crate::grid_item::GridItem::has_page_data) =>
            {
                self.collection_shuffle_input(prepared.collection_id)?
            }
            CollectionNavigationAction::Slideshow { .. } => {
                self.collection_shuffle_input(prepared.collection_id)?
            }
            _ => return None,
        };
        let cached = self
            .slideshow_shuffle
            .as_ref()
            .and_then(|shuffle| shuffle.collection.as_ref())
            .filter(|cache| Arc::ptr_eq(&cache.prepared, prepared) && cache.input == input);
        let cache = cached.cloned().unwrap_or_else(|| {
            let indices = input.visible_entries.as_ref().map_or_else(
                || (0..prepared.entries.len()).collect::<Vec<_>>(),
                |visible| {
                    let positions = prepared
                        .entries
                        .iter()
                        .enumerate()
                        .map(|(index, entry)| (entry.entry_id, index))
                        .collect::<std::collections::HashMap<_, _>>();
                    visible
                        .iter()
                        .filter_map(|id| positions.get(id).copied())
                        .collect()
                },
            );
            let indices: std::collections::HashSet<_> = indices.into_iter().collect();
            let keyed: Arc<[(usize, crate::slideshow_shuffle::Key)]> = Arc::from(
                keyed_entries(
                    prepared
                        .entries
                        .iter()
                        .enumerate()
                        .map(|(index, entry)| (index, &entry.item)),
                )
                .into_iter()
                .filter(|(index, _)| indices.contains(index))
                .collect::<Vec<_>>(),
            );
            let order = Arc::from(rank_keyed(&keyed, input.seed, input.first, input.last));
            CollectionShuffleCache {
                prepared: Arc::clone(prepared),
                input,
                keyed,
                order,
            }
        });
        let order = Arc::clone(&cache.order);
        if let Some(shuffle) = self.slideshow_shuffle.as_mut() {
            shuffle.collection = Some(cache);
        }
        Some(crate::collection_store::CollectionNavigationShuffle { order, next: None })
    }

    fn spawn_collection_navigation_preflight(
        &mut self,
        ctx: &egui::Context,
        mut request: CollectionNavigationRequest,
        watch: CollectionRevisionWatch,
        prepared: Arc<CollectionPreparedSnapshot>,
        target_kind: CollectionNavigationTargetKind,
    ) {
        request.lease.phase_progress(Instant::now(), "preflight");
        let shuffle = self.collection_navigation_shuffle(&prepared, &request, target_kind);
        if request.is_slideshow() && request.slideshow_visible_entries.is_none() {
            request.slideshow_visible_entries = self
                .collection_shuffle_input(prepared.collection_id)
                .and_then(|input| input.visible_entries);
        }
        // Only the current-round order is calculated on the UI thread, once per
        // prepared root and seed. Speculative next-round sorting belongs to the worker.
        let next_round = if shuffle.is_some()
            && request.is_slideshow()
            && request.action.tail() == CollectionNavigationTail::Loop
        {
            let playback = self.slideshow_shuffle.as_ref().unwrap();
            let cache = playback.collection.as_ref().unwrap();
            let key_for = |identity: &CollectionNavigationEntryIdentity| {
                let index = prepared
                    .entries
                    .iter()
                    .position(|entry| entry.entry_id == identity.entry_id)
                    .or_else(|| {
                        prepared
                            .entries
                            .iter()
                            .position(|entry| entry.source_key == identity.source_key)
                    })?;
                cache
                    .keyed
                    .iter()
                    .find_map(|(candidate, key)| (*candidate == index).then_some(*key))
            };
            let previous = request
                .origin
                .anchor
                .as_ref()
                .and_then(|anchor| key_for(&anchor.primary));
            Some((Arc::clone(&cache.keyed), playback.seed, previous))
        } else {
            None
        };
        let resolved = resolve_prepared_collection_navigation(
            &prepared,
            request.origin.anchor.as_ref(),
            request.action.direction(),
            target_kind,
            request.action.tail(),
            &std::collections::HashSet::new(),
            shuffle.as_ref(),
        );
        if resolved.targets.is_empty() && next_round.is_none() {
            if matches!(
                request.action,
                CollectionNavigationAction::Slideshow {
                    end_action: crate::settings::SlideshowEndAction::NextFolder,
                    ..
                }
            ) && target_kind != CollectionNavigationTargetKind::OuterContainer
            {
                self.promote_collection_slideshow_to_outer(&mut request, &prepared);
                self.spawn_collection_navigation_preflight(
                    ctx,
                    request,
                    watch,
                    prepared,
                    CollectionNavigationTargetKind::OuterContainer,
                );
            } else {
                self.finish_collection_navigation_exhausted(ctx, &request);
            }
            return;
        }
        let still_only = matches!(
            request.action,
            CollectionNavigationAction::Slideshow { .. }
                | CollectionNavigationAction::OuterFullscreen {
                    resume_slideshow: true,
                    ..
                }
        );
        let mut candidates = resolved
            .targets
            .into_iter()
            .map(|target| CollectionNavigationPreflightCandidate {
                pdf_password: (target.resolved_kind == CollectionResolvedKind::Pdf)
                    .then(|| self.pdf_open_password(&target.source_path))
                    .flatten(),
                want_direction: target.resolved_kind == CollectionResolvedKind::Pdf
                    && self.settings.follow_document_reading_direction
                    && self.spread_db.as_ref().is_ok_and(|db| {
                        let stored = db.get_state_with_fallback(&target.source_path, None);
                        stored.needs_document_direction(true)
                    }),
                target,
            })
            .collect::<Vec<_>>();
        let required_matches = if target_kind == CollectionNavigationTargetKind::OuterContainer {
            1
        } else {
            request.action.required_matches()
        };
        let tree_options = crate::folder_tree::FolderTreeOptions::from_settings(&self.settings);
        let show_hidden_files = self.settings.show_hidden_files;
        let books_root = self.settings.book_root.clone();
        let cancel = Arc::new(crate::pdf_loader::NavigationPreflightCancel::new());
        let worker_cancel = Arc::clone(&cancel);
        let (sender, receiver) = std::sync::mpsc::channel();
        let warm_live_delivery = request
            .root_thumbnail_sources
            .as_ref()
            .filter(|owner| owner.needs_live_delivery())
            .and_then(|owner| {
                owner
                    .retained()
                    .map(|sources| (Arc::clone(owner), Arc::clone(sources)))
            });
        let warm_page_edits = request.root_thumbnail_sources.as_ref().and_then(|owner| {
            owner.retained_edit_snapshot.as_ref().map(|snapshot| {
                (
                    Arc::clone(owner),
                    Arc::clone(snapshot),
                    Arc::clone(&prepared),
                )
            })
        });
        let prepared_for_shuffle = Arc::clone(&prepared);
        let collection_id = request.origin.collection_id;
        let request_sequence = request.origin.intent_sequence;
        let spawn = std::thread::Builder::new()
            .name("collection-navigation-preflight".into())
            .spawn(move || {
                if let Some((owner, retained)) = warm_live_delivery
                    && !worker_cancel.load(Ordering::Acquire)
                {
                    let live = match super::collection_grid::prepare_collection_grid_live_thumbnail_sources(retained.payload.clone(), worker_cancel.flag()) {
                        Ok(live) => live,
                        Err(error) => { let _ = sender.send(Err(error)); return; }
                    };
                    owner.publish_live(live);
                }
                if let Some((owner, snapshot, prepared)) = warm_page_edits
                    && !worker_cancel.load(Ordering::Acquire)
                {
                    let items = prepared
                        .entries
                        .iter()
                        .map(|entry| entry.item.clone())
                        .collect::<Vec<_>>();
                    owner.publish_page_edits(Some(((*snapshot).clone(), snapshot.project(&items))));
                }
                let mut round_boundary = None;
                if let Some((keyed, from_seed, previous)) = next_round {
                    round_boundary = previous.and_then(|key| keyed.iter().find(|(_, candidate)| *candidate == key)
                        .and_then(|(index, _)| prepared_for_shuffle.entries.get(*index))
                        .map(|entry| (key, entry.entry_id)));
                    let (round, next) = crate::slideshow_shuffle::next_round_keyed_with_order(&keyed, from_seed,
                        super::slideshow_playback::fresh_seed(), previous);
                    candidates.extend(next.into_iter().filter_map(|index| {
                        let entry = prepared_for_shuffle.entries.get(index)?;
                        let crate::collection_store::CollectionSourcePreparation::Available { kind: CollectionResolvedKind::Image, .. } = entry.availability else { return None; };
                        Some(CollectionNavigationPreflightCandidate { target: CollectionPreparedNavigationTarget {
                            shuffle_round: Some(round), entry_id: entry.entry_id, source_key: entry.source_key.clone(),
                            source_path: entry.source_path.clone(), resolved_kind: CollectionResolvedKind::Image,
                        }, pdf_password: None, want_direction: false })
                    }));
                }
                let result = preflight_candidates(
                    candidates,
                    required_matches,
                    still_only,
                    tree_options.clone(),
                    show_hidden_files,
                    books_root,
                    &worker_cancel,
                    collection_id,
                    request_sequence,
                    round_boundary,
                );
                let _ = sender.send(result);
            });
        if spawn.is_err() {
            self.finish_collection_navigation_request_without_target(ctx, &request);
            return;
        }
        self.top_level_grid_view
            .set_collection_navigation_pending(Some(CollectionNavigationPending::Preflighting {
                request,
                watch,
                prepared,
                target_kind,
                cancel,
                receiver,
            }));
    }

    pub(crate) fn poll_collection_navigation(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        use crate::collection_store::TestReadClock as Instant;

        if self
            .top_level_grid_view
            .take_collection_navigation_retired_pdf_password()
            && !self
                .top_level_grid_view
                .collection_navigation_owns_pdf_password()
        {
            self.pdf_password_request = None;
        }
        if self
            .top_level_grid_view
            .take_collection_navigation_retired_fs_lock()
            && !self
                .top_level_grid_view
                .collection_navigation_owns_fs_lock()
        {
            self.finish_fs_navigation_sequence(super::FsNavigationSequenceFinish::RequestFailed);
        }
        let Some(pending) = self
            .top_level_grid_view
            .take_collection_navigation_pending()
        else {
            return;
        };
        if let Some(request) = pending.request()
            && request.slideshow_visible_entries.is_some()
            && !self.collection_navigation_visible_population_is_current(request)
        {
            pending.cancel();
            if matches!(
                request.action,
                CollectionNavigationAction::Slideshow { outer: false, .. }
            ) && self.collection_navigation_request_owner_is_current(request)
            {
                self.schedule_next_slideshow_from_now();
            }
            self.finish_collection_navigation_rejected_request(ctx, request);
            return;
        }
        match pending {
            CollectionNavigationPending::RequestNeeded { request, watch } => {
                if !self.collection_navigation_request_is_current(&request) {
                    self.finish_collection_navigation_rejected_request(ctx, &request);
                } else if !request.lease.is_due(Instant::now()) {
                    self.top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::RequestNeeded { request, watch },
                        ));
                } else {
                    self.start_or_defer_collection_navigation(ctx, request, watch);
                }
            }
            CollectionNavigationPending::Snapshot {
                request,
                watch,
                receiver,
            } => {
                let observation = observe_revision(&watch, request.origin.collection_id);
                match receiver.try_recv() {
                    Ok(Ok(snapshot)) => {
                        match observation {
                            RevisionObservation::Deleted => self
                                .finish_collection_navigation_request_without_target(ctx, &request),
                            RevisionObservation::Revision(revision)
                                if revision > snapshot.revision() =>
                            {
                                self.restart_collection_navigation(ctx, request)
                            }
                            _ if snapshot.collection_id() == request.origin.collection_id => self
                                .spawn_collection_navigation_prepare(ctx, request, watch, snapshot),
                            _ => self
                                .finish_collection_navigation_request_without_target(ctx, &request),
                        }
                    }
                    Ok(Err(error)) if error.is_read_retryable() => {
                        self.defer_collection_navigation_read(ctx, request, Some(watch));
                    }
                    Ok(Err(error)) => {
                        self.finish_collection_navigation_store_error(ctx, &request, &error)
                    }
                    Err(crossbeam_channel::TryRecvError::Disconnected) => self
                        .finish_collection_navigation_read_error(
                            ctx,
                            &request,
                            "応答が途切れました",
                        ),
                    Err(crossbeam_channel::TryRecvError::Empty) => {
                        if matches!(observation, RevisionObservation::Deleted) {
                            self.finish_collection_navigation_request_without_target(ctx, &request);
                        } else {
                            self.top_level_grid_view
                                .set_collection_navigation_pending(Some(
                                    CollectionNavigationPending::Snapshot {
                                        request,
                                        watch,
                                        receiver,
                                    },
                                ));
                        }
                    }
                }
            }
            CollectionNavigationPending::Preparing {
                request,
                watch,
                exact_revision,
                cancel,
                receiver,
            } => match observe_revision(&watch, request.origin.collection_id) {
                RevisionObservation::Deleted => {
                    cancel.store(true, Ordering::Release);
                    self.finish_collection_navigation_request_without_target(ctx, &request);
                }
                RevisionObservation::Revision(revision) if revision > exact_revision => {
                    cancel.store(true, Ordering::Release);
                    self.restart_collection_navigation(ctx, request);
                }
                _ => match receiver.try_recv() {
                    Ok(Ok(install))
                        if install.prepared.collection_id == request.origin.collection_id
                            && install.prepared.collection_revision == exact_revision
                            && install.page_edit_revision == self.page_edit_revision
                            && install
                                .retained_page_edits
                                .as_ref()
                                .and_then(|snapshot| snapshot.stamp)
                                .is_some_and(|stamp| {
                                    crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(stamp)
                                })
                            && install.reuse_key
                                == self.collection_grid_prepare_reuse_key(
                                    request.origin.collection_id,
                                    exact_revision,
                                ) =>
                    {
                        let mut request = request;
                        let mut owner = CollectionGridNavigationSources::new(
                            install.reuse_key,
                            install.page_edit_revision,
                            install.thumbnail_sources.presentation,
                            Some(install.thumbnail_sources.live),
                            install.page_identity_index,
                        );
                        owner.retained_edit_snapshot = install.retained_page_edits;
                        let owner = Arc::new(owner);
                        owner.publish_page_edits(install.page_edits);
                        request.root_thumbnail_sources = Some(owner);
                        let target_kind = request.action.target_kind();
                        self.spawn_collection_navigation_preflight(
                            ctx,
                            request,
                            watch,
                            Arc::new(install.prepared),
                            target_kind,
                        );
                    }
                    Ok(Ok(_)) => self.restart_collection_navigation(ctx, request),
                    Ok(Err(CollectionPrepareError::Cancelled)) => {
                        self.finish_collection_navigation_without_target_no_context(&request.action)
                    }
                    Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.finish_collection_navigation_request_without_target(ctx, &request)
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        self.top_level_grid_view
                            .set_collection_navigation_pending(Some(
                                CollectionNavigationPending::Preparing {
                                    request,
                                    watch,
                                    exact_revision,
                                    cancel,
                                    receiver,
                                },
                            ));
                    }
                },
            },
            CollectionNavigationPending::Preflighting {
                request,
                watch,
                prepared,
                target_kind,
                cancel,
                receiver,
            } => match observe_revision(&watch, request.origin.collection_id) {
                RevisionObservation::Deleted => {
                    cancel.cancel();
                    self.finish_collection_navigation_request_without_target(ctx, &request);
                }
                RevisionObservation::Revision(revision)
                    if revision > prepared.collection_revision =>
                {
                    cancel.cancel();
                    self.restart_collection_navigation(ctx, request);
                }
                _ if request
                    .root_thumbnail_sources
                    .as_ref()
                    .is_some_and(|owner| owner.page_edit_revision != self.page_edit_revision) =>
                {
                    cancel.cancel();
                    self.restart_collection_navigation(ctx, request);
                }
                _ if self.sidecar_restore_active()
                    && target_kind == CollectionNavigationTargetKind::OuterContainer
                    && self.collection_navigation_request_is_current(&request) =>
                {
                    // Retain the accepted reply in its receiver until the current
                    // list hydration permits visible installation, as history does.
                    self.top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::Preflighting {
                                request,
                                watch,
                                prepared,
                                target_kind,
                                cancel,
                                receiver,
                            },
                        ));
                }
                _ => match receiver.try_recv() {
                    Ok(Ok(Some(ready))) => {
                        // Re-observe after the filesystem worker reply. The worker result is not
                        // a commit authority: an actor notice may have arrived between the first
                        // poll observation and this landing reply.
                        match observe_revision(&watch, request.origin.collection_id) {
                            RevisionObservation::Deleted => self
                                .finish_collection_navigation_request_without_target(ctx, &request),
                            RevisionObservation::Revision(revision)
                                if revision > prepared.collection_revision =>
                            {
                                self.restart_collection_navigation(ctx, request)
                            }
                            _ if self.collection_navigation_exact_target_is_current(
                                &request,
                                &prepared,
                                &ready.target,
                            ) =>
                            {
                                let mut request = request;
                                request.book_owner = Some(ready.owner.clone());
                                self.commit_collection_navigation(
                                    ctx, request, watch, prepared, ready,
                                )
                            }
                            _ => self
                                .finish_collection_navigation_request_without_target(ctx, &request),
                        }
                    }
                    Ok(Ok(None)) => {
                        let mut request = request;
                        if matches!(
                            request.action,
                            CollectionNavigationAction::Slideshow {
                                end_action: crate::settings::SlideshowEndAction::NextFolder,
                                ..
                            }
                        ) && target_kind != CollectionNavigationTargetKind::OuterContainer
                            && prepared.entries.iter().any(|entry| {
                                matches!(
                                    entry.availability,
                                    crate::collection_store::CollectionSourcePreparation::Available {
                                        kind: CollectionResolvedKind::Folder
                                            | CollectionResolvedKind::Zip
                                            | CollectionResolvedKind::Pdf
                                            | CollectionResolvedKind::ConvertibleArchive,
                                        ..
                                    }
                                )
                            })
                        {
                            self.promote_collection_slideshow_to_outer(&mut request, &prepared);
                            self.spawn_collection_navigation_preflight(
                                ctx,
                                request,
                                watch,
                                prepared,
                                CollectionNavigationTargetKind::OuterContainer,
                            );
                        } else {
                            self.finish_collection_navigation_exhausted(ctx, &request)
                        }
                    }
                    Ok(Err(CollectionPrepareError::Cancelled)) => {
                        self.finish_collection_navigation_without_target_no_context(&request.action)
                    }
                    Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.finish_collection_navigation_request_without_target(ctx, &request)
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        self.top_level_grid_view
                            .set_collection_navigation_pending(Some(
                                CollectionNavigationPending::Preflighting {
                                    request,
                                    watch,
                                    prepared,
                                    target_kind,
                                    cancel,
                                    receiver,
                                },
                            ));
                    }
                },
            },
            CollectionNavigationPending::InspectingAcceptedArchive {
                request,
                watch,
                prepared,
                mut ready,
                mut preflight,
            } => {
                if !self.collection_navigation_request_is_current(&request) {
                    self.finish_collection_navigation_rejected_request(ctx, &request);
                    return;
                }
                match observe_revision(&watch, request.origin.collection_id) {
                    RevisionObservation::Deleted => {
                        self.finish_collection_navigation_request_without_target(ctx, &request);
                        return;
                    }
                    RevisionObservation::Revision(revision)
                        if revision > prepared.collection_revision =>
                    {
                        self.restart_collection_navigation(ctx, request);
                        return;
                    }
                    _ => {}
                }
                if self.sidecar_restore_active() {
                    self.top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::InspectingAcceptedArchive {
                                request,
                                watch,
                                prepared,
                                ready,
                                preflight,
                            },
                        ));
                    return;
                }
                match preflight.poll() {
                    PhysicalHistoryPreflightPoll::Pending => {
                        self.top_level_grid_view
                            .set_collection_navigation_pending(Some(
                                CollectionNavigationPending::InspectingAcceptedArchive {
                                    request,
                                    watch,
                                    prepared,
                                    ready,
                                    preflight,
                                },
                            ));
                        ctx.request_repaint();
                    }
                    PhysicalHistoryPreflightPoll::Failed(error) => {
                        self.show_feedback_warning(error);
                        self.finish_collection_navigation_request_without_target(ctx, &request);
                    }
                    PhysicalHistoryPreflightPoll::Ready(payload) => {
                        ready.payload = CollectionNavigationPreflightPayload::InspectedArchive(
                            Box::new(payload),
                        );
                        self.commit_collection_navigation(ctx, request, watch, prepared, ready);
                    }
                }
            }
            CollectionNavigationPending::AwaitingPdfPassword {
                mut request,
                watch,
                revision_wake,
                prepared,
                target,
            } => {
                let observation = observe_revision(&watch, request.origin.collection_id);
                if matches!(
                    observation,
                    RevisionObservation::Revision(revision)
                        if revision > prepared.collection_revision
                ) {
                    self.pdf_password_request = None;
                    request.lease.resume(Instant::now(), "revision_restart");
                    self.restart_collection_navigation(ctx, request);
                } else if self
                    .collection_navigation_exact_target_is_current(&request, &prepared, &target)
                    && !matches!(observation, RevisionObservation::Deleted)
                {
                    self.top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::AwaitingPdfPassword {
                                request,
                                watch,
                                revision_wake,
                                prepared,
                                target,
                            },
                        ));
                } else {
                    self.pdf_password_request = None;
                    self.finish_collection_navigation_request_without_target(ctx, &request);
                }
            }
            CollectionNavigationPending::PdfPasswordPreflighting {
                request,
                watch,
                prepared,
                target,
                password,
                save,
                cancel,
                receiver,
            } => {
                let observation = observe_revision(&watch, request.origin.collection_id);
                if !self.collection_navigation_exact_target_is_current(&request, &prepared, &target)
                    || matches!(observation, RevisionObservation::Deleted)
                {
                    cancel.cancel();
                    self.finish_collection_navigation_request_without_target(ctx, &request);
                } else if matches!(
                    observation,
                    RevisionObservation::Revision(revision)
                        if revision > prepared.collection_revision
                ) {
                    cancel.cancel();
                    self.restart_collection_navigation(ctx, request);
                } else if self.sidecar_restore_active() {
                    self.top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::PdfPasswordPreflighting {
                                request,
                                watch,
                                prepared,
                                target,
                                password,
                                save,
                                cancel,
                                receiver,
                            },
                        ));
                } else {
                    match receiver.try_recv() {
                        Ok(Ok(pages)) if !pages.pages.is_empty() => {
                            let owner = request
                                .book_owner
                                .as_ref()
                                .expect("password retry owns book")
                                .clone();
                            self.commit_collection_navigation(
                                ctx,
                                request,
                                watch,
                                prepared,
                                CollectionNavigationPreflightReady {
                                    target,
                                    owner,
                                    payload: CollectionNavigationPreflightPayload::PdfPages(
                                        pages,
                                        Some(super::PdfOpenPassword::entered(password, save)),
                                    ),
                                    rejected: Vec::new(),
                                },
                            );
                        }
                        Ok(Err(error)) if crate::pdf_loader::is_password_required_error(&error) => {
                            let mut request = request;
                            request.lease.pause(Instant::now(), "pdf_password_input");
                            // The failed candidate never replaced the mounted PDF.
                            let password_request = match super::PdfPasswordRequest::try_legacy(
                                target.source_path.clone(),
                            ) {
                                Ok(request) => request,
                                Err(reason) => {
                                    self.show_open_admission_refusal(reason);
                                    return;
                                }
                            };
                            self.pdf_password_request = Some(password_request);
                            let revision_wake = CollectionRevisionWake::spawn(ctx, &watch);
                            self.top_level_grid_view
                                .set_collection_navigation_pending(Some(
                                    CollectionNavigationPending::AwaitingPdfPassword {
                                        request,
                                        watch,
                                        revision_wake,
                                        prepared,
                                        target,
                                    },
                                ));
                            self.foreground_main_context_dialog(
                                super::MainContextDialog::Document,
                                ctx,
                            );
                        }
                        Ok(Err(error))
                            if matches!(
                                crate::pdf_loader::typed_read_error(&error),
                                Some(
                                    crate::pdf_loader::PdfReadError::NotConverted
                                        | crate::pdf_loader::PdfReadError::EpubUnavailable { .. }
                                )
                            ) =>
                        {
                            let owner = request
                                .book_owner
                                .as_ref()
                                .expect("password retry owns book")
                                .clone();
                            self.commit_collection_navigation(
                                ctx,
                                request,
                                watch,
                                prepared,
                                CollectionNavigationPreflightReady {
                                    target,
                                    owner,
                                    payload: CollectionNavigationPreflightPayload::PdfOpenFailure(
                                        crate::pdf_loader::typed_read_error(&error).unwrap().into(),
                                    ),
                                    rejected: Vec::new(),
                                },
                            );
                        }
                        Ok(Ok(_))
                        | Ok(Err(_))
                        | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            self.finish_collection_navigation_request_without_target(ctx, &request)
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => self
                            .top_level_grid_view
                            .set_collection_navigation_pending(Some(
                                CollectionNavigationPending::PdfPasswordPreflighting {
                                    request,
                                    watch,
                                    prepared,
                                    target,
                                    password,
                                    save,
                                    cancel,
                                    receiver,
                                },
                            )),
                    }
                }
            }
            CollectionNavigationPending::AwaitingManualContinuation {
                steps,
                landing,
                page_landing,
                display_unit_step,
                still_only,
                wrap,
                stamp,
            } => {
                if !self.collection_navigation_manual_continuation_is_current(&stamp, landing) {
                    return;
                }
                let fs_idx = stamp.target_idx;
                #[cfg(windows)]
                let landing_ready = self.native_video_source_swap_pending.is_none()
                    && self.native_video_fast_swap_pending.is_none()
                    && self.video_tile_swap_pending.is_none()
                    && self.native_video_open_pending.is_none();
                #[cfg(not(windows))]
                let landing_ready = true;
                if !landing_ready {
                    self.top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::AwaitingManualContinuation {
                                steps,
                                landing,
                                page_landing,
                                display_unit_step,
                                still_only,
                                wrap,
                                stamp,
                            },
                        ));
                } else if steps != 0 {
                    let forward = steps > 0;
                    let remaining = steps - if forward { 1 } else { -1 };
                    let started = if display_unit_step {
                        self.start_collection_manual_display_unit_navigation_with_landing(
                            ctx,
                            fs_idx,
                            if forward { 1 } else { -1 },
                            landing,
                            wrap,
                            page_landing,
                        )
                    } else {
                        self.start_collection_manual_navigation_with_landing(
                            ctx,
                            fs_idx,
                            if forward { 1 } else { -1 },
                            landing,
                            wrap,
                            page_landing,
                        )
                    };
                    if started
                        && remaining != 0
                        && let Some(mut next) = self
                            .top_level_grid_view
                            .take_collection_navigation_pending()
                    {
                        if let CollectionNavigationPending::RequestNeeded { request, .. }
                        | CollectionNavigationPending::Snapshot { request, .. }
                        | CollectionNavigationPending::Preparing { request, .. }
                        | CollectionNavigationPending::Preflighting { request, .. }
                        | CollectionNavigationPending::InspectingAcceptedArchive {
                            request,
                            ..
                        } = &mut next
                            && let CollectionNavigationAction::Manual { queued_steps, .. } =
                                &mut request.action
                        {
                            *queued_steps = remaining;
                        }
                        self.top_level_grid_view
                            .set_collection_navigation_pending(Some(next));
                    }
                }
            }
            CollectionNavigationPending::AwaitingOuterContinuation {
                steps,
                fullscreen,
                resume_slideshow,
                native_toast,
            } => {
                if steps == 0 {
                    return;
                }
                let ready = if fullscreen {
                    self.fullscreen_idx.is_some() && !self.fs_nav_is_locked()
                } else {
                    self.fullscreen_idx.is_none()
                        && self.pdf_enumerate_pending.is_none()
                        && self.zip_enumerate_pending.is_none()
                        && !self.archive_convert_dialog_visible()
                };
                if !ready {
                    self.top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::AwaitingOuterContinuation {
                                steps,
                                fullscreen,
                                resume_slideshow,
                                native_toast,
                            },
                        ));
                } else {
                    let forward = steps > 0;
                    let remaining = steps - if forward { 1 } else { -1 };
                    let started = if fullscreen {
                        if let Some(fs_idx) = self.fullscreen_idx {
                            self.start_collection_outer_fullscreen_navigation(
                                ctx,
                                fs_idx,
                                forward,
                                resume_slideshow,
                                native_toast,
                            )
                        } else {
                            false
                        }
                    } else {
                        self.start_collection_outer_grid_navigation(ctx, forward)
                    };
                    if started {
                        self.top_level_grid_view
                            .set_collection_outer_queued_steps(remaining);
                    } else if fullscreen {
                        self.release_fs_nav_lock();
                    }
                }
            }
        }
        if let Some(delay) = self.top_level_grid_view.collection_navigation_poll_delay() {
            ctx.request_repaint_after(delay);
        }
    }

    pub(in crate::app) fn collection_navigation_request_is_current(
        &self,
        request: &CollectionNavigationRequest,
    ) -> bool {
        !self
            .top_level_grid_view
            .collection_session()
            .is_some_and(|session| matches!(session.load, CollectionGridLoadState::Deleted { .. }))
            && self.collection_navigation_request_owner_is_current(request)
            && self.collection_navigation_visible_population_is_current(request)
    }

    fn collection_navigation_visible_population_is_current(
        &self,
        request: &CollectionNavigationRequest,
    ) -> bool {
        request
            .slideshow_visible_entries
            .as_ref()
            .is_none_or(|accepted| {
                self.top_level_grid_view
                    .collection_session()
                    .filter(|session| {
                        session.identity.collection_id == request.origin.collection_id
                            && matches!(session.position, CollectionGridPosition::Root)
                            && session.installed_items_generation == Some(self.items_generation)
                    })
                    .and_then(|session| session.prepared())
                    .is_some_and(|prepared| {
                        accepted
                            .iter()
                            .copied()
                            .eq(self.visible_indices.iter().filter_map(|&index| {
                                prepared.entries.get(index).map(|entry| entry.entry_id)
                            }))
                    })
            })
    }

    /// A deleted Collection cannot supply a target, but still owns its fullscreen EOF terminal.
    fn collection_navigation_request_owner_is_current(
        &self,
        request: &CollectionNavigationRequest,
    ) -> bool {
        if !self.collection_navigation_origin_is_current(request) {
            return false;
        }
        self.collection_navigation_action_is_current(request)
    }

    fn collection_navigation_origin_is_current(
        &self,
        request: &CollectionNavigationRequest,
    ) -> bool {
        let owner_current = match self.top_level_grid_view.collection_session() {
            Some(session) => session.identity.collection_id == request.origin.collection_id,
            None => matches!(
                self.top_level_grid_view.return_to(),
                Some(TopLevelGridRestore::Collection(restore))
                    if restore.identity.collection_id == request.origin.collection_id
            ),
        };
        if !owner_current {
            return false;
        }
        if self.collection_grid_context_id() != request.origin.context_id
            || self.top_level_grid_view.generation() != request.origin.surface_generation
            || self.top_level_grid_view.collection_navigation_sequence()
                != request.origin.intent_sequence
        {
            return false;
        }
        if !matches!(request.action, CollectionNavigationAction::OuterGrid { .. })
            && self.items_generation != request.origin.items_generation
        {
            return false;
        }
        true
    }

    fn collection_navigation_action_is_current(
        &self,
        request: &CollectionNavigationRequest,
    ) -> bool {
        match &request.action {
            CollectionNavigationAction::Manual { fs_idx, .. }
            | CollectionNavigationAction::OuterFullscreen { fs_idx, .. } => {
                self.fullscreen_idx == Some(*fs_idx)
            }
            CollectionNavigationAction::Slideshow { fs_idx, outer, .. } => {
                self.fullscreen_idx == Some(*fs_idx) && (*outer || self.slideshow_playing)
            }
            CollectionNavigationAction::VideoContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                ..
            }
            | CollectionNavigationAction::MusicContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                ..
            } => {
                self.fullscreen_idx == Some(*fs_idx)
                    && self.video_continuous_mode.is_enabled()
                    && self.video_continuous_last_eof == Some((*fs_idx, *seek_serial))
                    && self.media_navigation_eof_transport_is_current(
                        *fs_idx,
                        *seek_serial,
                        *player_identity,
                    )
            }
            #[cfg(windows)]
            CollectionNavigationAction::VideoAudioModeContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                ..
            } => {
                self.fullscreen_idx == Some(*fs_idx)
                    && self.video_continuous_mode.is_enabled()
                    && self.video_audio_mode == Some(*fs_idx)
                    && self.video_continuous_last_eof == Some((*fs_idx, *seek_serial))
                    && self.media_navigation_eof_transport_is_current(
                        *fs_idx,
                        *seek_serial,
                        *player_identity,
                    )
            }
            CollectionNavigationAction::OuterGrid { .. } => {
                self.fullscreen_idx.is_none()
                    && match &request.origin.grid_source {
                        CollectionNavigationGridSource::PhysicalSource(owner) => {
                            request.origin.anchor.as_ref().is_some_and(|anchor| {
                                anchor.primary.entry_id == owner.anchor.entry_id
                                    && anchor.primary.source_key == owner.anchor.source_key
                            }) && self.collection_grid_physical_load_owner_is_current(
                                owner,
                                &owner.target_path,
                            )
                        }
                        CollectionNavigationGridSource::Root => self
                            .top_level_grid_view
                            .collection_session()
                            .filter(|session| {
                                matches!(session.position, CollectionGridPosition::Root)
                                    && session.installed_items_generation
                                        == Some(self.items_generation)
                            })
                            .is_some_and(|session| {
                                let selected = self.selected.and_then(|index| {
                                    session.prepared()?.entries.get(index).map(|entry| {
                                        CollectionNavigationEntryIdentity {
                                            entry_id: entry.entry_id,
                                            source_key: entry.source_key.clone(),
                                        }
                                    })
                                });
                                let requested = request
                                    .origin
                                    .anchor
                                    .as_ref()
                                    .map(|anchor| anchor.primary.clone());
                                selected == requested
                            }),
                    }
            }
        }
    }

    fn collection_navigation_exact_target_is_current(
        &self,
        request: &CollectionNavigationRequest,
        prepared: &CollectionPreparedSnapshot,
        target: &CollectionPreparedNavigationTarget,
    ) -> bool {
        // A page-edit write invalidates retained root edits, not this physical target.
        // Keep navigation alive; commit_collection_navigation rebases a stale edit owner.
        if !self.collection_navigation_request_is_current(request) {
            return false;
        }
        self.collection_navigation_target_membership_is_current(request, prepared, target)
    }

    /// The typed physical owner has already accepted the target at the normal
    /// action gate. Keep source/sequence/revision identity, not the departed HWND.
    fn collection_navigation_prepared_target_is_current(
        &self,
        request: &CollectionNavigationRequest,
        prepared: &CollectionPreparedSnapshot,
        target: &CollectionPreparedNavigationTarget,
        presentation: &PreparedCollectionPresentation,
    ) -> bool {
        // Continuing independent requests still validate their displayed action. Once the
        // accepted owner retires presentation, source authority remains in this typed owner.
        if request.origin.context_id != self.viewer_context_main()
            && !matches!(presentation, PreparedCollectionPresentation::Retired)
        {
            return self.collection_navigation_exact_target_is_current(request, prepared, target);
        }
        let origin_current = !self
            .top_level_grid_view
            .collection_session()
            .is_some_and(|session| matches!(session.load, CollectionGridLoadState::Deleted { .. }))
            && self.collection_navigation_origin_is_current(request);
        let action_current = matches!(presentation, PreparedCollectionPresentation::Retired)
            || match request.action {
                CollectionNavigationAction::OuterFullscreen { .. }
                | CollectionNavigationAction::Slideshow { .. } => true,
                _ => self.collection_navigation_action_is_current(request),
            };
        origin_current
            && action_current
            && (matches!(presentation, PreparedCollectionPresentation::Retired)
                || self.collection_navigation_visible_population_is_current(request))
            && self.collection_navigation_target_membership_is_current(request, prepared, target)
    }

    fn collection_navigation_target_membership_is_current(
        &self,
        request: &CollectionNavigationRequest,
        prepared: &CollectionPreparedSnapshot,
        target: &CollectionPreparedNavigationTarget,
    ) -> bool {
        if prepared.collection_id != request.origin.collection_id {
            return false;
        }
        let wanted_is_newer = self
            .top_level_grid_view
            .collection_session()
            .filter(|session| session.identity.collection_id == request.origin.collection_id)
            .is_some_and(|session| session.wanted_revision > prepared.collection_revision);
        if wanted_is_newer {
            return false;
        }
        prepared.entries.iter().any(|entry| {
            entry.entry_id == target.entry_id
                && entry.source_key == target.source_key
                && crate::folder_tree::path_eq(&entry.source_path, &target.source_path)
                && matches!(
                    entry.availability,
                    crate::collection_store::CollectionSourcePreparation::Available { kind, .. }
                        if kind == target.resolved_kind
                )
        })
    }

    fn collection_navigation_manual_continuation_is_current(
        &self,
        stamp: &CollectionNavigationContinuationStamp,
        landing: ManualMediaNavigationLanding,
    ) -> bool {
        #[cfg(windows)]
        let presentation_target_is_current = self.fullscreen_idx == Some(stamp.target_idx)
            || matches!(landing, ManualMediaNavigationLanding::NativeVideo)
                && (self
                    .native_video_fast_swap_pending
                    .as_ref()
                    .is_some_and(|pending| pending.target_idx == stamp.target_idx)
                    || self
                        .video_tile_swap_pending
                        .as_ref()
                        .is_some_and(|pending| pending.target_idx == stamp.target_idx)
                    || self
                        .native_video_open_pending
                        .as_ref()
                        .is_some_and(|pending| pending.idx == stamp.target_idx));
        #[cfg(not(windows))]
        let presentation_target_is_current = self.fullscreen_idx == Some(stamp.target_idx);
        if self.collection_grid_context_id() != stamp.context_id
            || self.top_level_grid_view.generation() != stamp.surface_generation
            || self.items_generation != stamp.items_generation
            || self.top_level_grid_view.collection_navigation_sequence() != stamp.intent_sequence
            || !presentation_target_is_current
        {
            return false;
        }
        self.top_level_grid_view
            .collection_session()
            .filter(|session| {
                session.identity.collection_id == stamp.collection_id
                    && matches!(session.position, CollectionGridPosition::Root)
                    && session.installed_items_generation == Some(stamp.items_generation)
            })
            .and_then(CollectionGridSession::prepared)
            .and_then(|prepared| prepared.entries.get(stamp.target_idx))
            .is_some_and(|entry| {
                entry.entry_id == stamp.target.entry_id
                    && entry.source_key == stamp.target.source_key
            })
    }

    fn install_collection_navigation_root(
        &mut self,
        request: &mut CollectionNavigationRequest,
        prepared: Arc<CollectionPreparedSnapshot>,
        target: &CollectionPreparedNavigationTarget,
        preserve_active_media: bool,
        before_install: impl FnOnce(&mut Self, &CollectionNavigationRequest),
    ) -> Option<CollectionNavigationRootLanding> {
        let return_to = request
            .navigation
            .as_ref()
            .and_then(collection_navigation_return_origin);
        self.install_collection_navigation_root_with_origin(
            request,
            prepared,
            target,
            preserve_active_media,
            return_to,
            before_install,
        )
    }

    fn install_collection_navigation_root_with_origin(
        &mut self,
        request: &mut CollectionNavigationRequest,
        prepared: Arc<CollectionPreparedSnapshot>,
        target: &CollectionPreparedNavigationTarget,
        preserve_active_media: bool,
        return_to: Option<super::top_level_grid_view::TopLevelGridOrigin>,
        before_install: impl FnOnce(&mut Self, &CollectionNavigationRequest),
    ) -> Option<CollectionNavigationRootLanding> {
        let owner = request.root_thumbnail_sources.as_ref()?;
        let page_identity_index = Arc::clone(&owner.page_identity_index);
        let prepared_thumbnail_source_identity = owner.identity();
        let target_idx = collection_navigation_root_target_index(&prepared, target)?;
        // Keep root preparation refusals above this acceptance boundary. The
        // caller can now retire its viewer immediately before root mutation.
        // Neither this hook nor the immutable prepared root can change request.
        before_install(self, request);
        let same_collection = self
            .top_level_grid_view
            .collection_session()
            .is_some_and(|session| session.identity.collection_id == request.origin.collection_id);
        if !same_collection {
            self.top_level_grid_view.begin_with_origin(
                TopLevelGridSurface::Collection(CollectionGridIdentity {
                    collection_id: request.origin.collection_id,
                }),
                return_to,
            );
        }
        // A linked detached viewer and the visible main Grid may intentionally share the same
        // mounted collection context. Moving between entries in an unchanged immutable root must
        // therefore move only the viewer cursor. Reinstalling the identical root bumps the Grid
        // items generation, tears down thumbnail workers and resets auto-aspect to its 1:1 seed.
        //
        // Revision equality alone is insufficient: filesystem preparation can change while the
        // actor revision remains stable. Reuse only the complete, ordered presentation binding.
        let installed = self
            .top_level_grid_view
            .collection_session()
            .filter(|session| {
                matches!(session.position, CollectionGridPosition::Root)
                    && session.installed_items_generation == Some(self.items_generation)
                    && session.accepted_revision == prepared.collection_revision
                    && matches!(
                        &session.load,
                        CollectionGridLoadState::Ready(_) | CollectionGridLoadState::Empty(_)
                    )
            })
            .and_then(CollectionGridSession::installed_presentation)
            .filter(|installed| {
                collection_root_presentation_is_identical(
                    installed.prepared.as_ref(),
                    prepared.as_ref(),
                ) && installed.sources.identity() == prepared_thumbnail_source_identity
                    && installed
                        .page_edit_snapshot
                        .as_ref()
                        .and_then(|snapshot| snapshot.stamp)
                        .is_some_and(|stamp| {
                            crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(stamp)
                        })
                    && installed.reuse_key
                        == self.collection_grid_prepare_reuse_key(
                            request.origin.collection_id,
                            prepared.collection_revision,
                        )
            })
            .cloned();
        if let Some(installed) = installed {
            let remapped_origin_idx = request.origin.anchor.as_ref().and_then(|anchor| {
                installed
                    .prepared
                    .entries
                    .iter()
                    .position(|entry| entry.entry_id == anchor.primary.entry_id)
                    .or_else(|| {
                        installed
                            .prepared
                            .entries
                            .iter()
                            .position(|entry| entry.source_key == anchor.primary.source_key)
                    })
            });
            // Identical immutable presentations preserve the prepared target index.
            if let Some(session) = self.top_level_grid_view.collection_session_mut() {
                session.wanted_revision = session.wanted_revision.max(prepared.collection_revision);
            }
            collection_navigation_root_install_event(request, &prepared, true);
            return Some(CollectionNavigationRootLanding {
                target_idx,
                remapped_origin_idx,
                transient_origin: false,
            });
        }
        let previous = self
            .top_level_grid_view
            .collection_session()
            .and_then(|session| session.prepared().cloned());
        if let Some(session) = self.top_level_grid_view.collection_session_mut() {
            session.wanted_revision = prepared.collection_revision;
            session.restore_anchor = Some(CollectionGridViewportAnchor {
                entry_id: target.entry_id,
                source_key: target.source_key.clone(),
            });
            session.load = CollectionGridLoadState::RequestNeeded {
                installed: previous.clone(),
                lease: request.lease.clone(),
            };
        }
        let remapped_origin_idx = request.origin.anchor.as_ref().and_then(|anchor| {
            prepared
                .entries
                .iter()
                .position(|entry| entry.entry_id == anchor.primary.entry_id)
                .or_else(|| {
                    prepared
                        .entries
                        .iter()
                        .position(|entry| entry.source_key == anchor.primary.source_key)
                })
        });
        let old_fs_idx = self.fullscreen_idx;
        let preserved_player = if preserve_active_media {
            old_fs_idx.and_then(|index| self.fs_cache.remove(&index))
        } else {
            None
        };
        // A latest-revision resolve may intentionally fall back to head after the currently
        // playing entry was deleted. EOF landing must still retain its existing player owner long
        // enough to use the established source-swap / ParkedLive path. Keep it under an index that
        // cannot alias a real item; the typed landing consumes that transient owner immediately.
        let landing_origin_idx = remapped_origin_idx.or_else(|| {
            (request.action.is_media_eof() && preserved_player.is_some())
                .then_some(prepared.entries.len())
        });
        let owner = request
            .root_thumbnail_sources
            .take()
            .expect("root owner validated before acceptance");
        let (thumbnail_sources, reuse_key, page_edits, retained_page_edits) = (
            owner.take_delivery(),
            owner.reuse_key.clone(),
            owner.take_page_edits(),
            owner.retained_edit_snapshot.clone(),
        );
        self.apply_collection_grid_prepared_install_for_cause(
            CollectionGridPreparedInstall {
                page_identity_index,
                prepared: (*prepared).clone(),
                page_edits,
                retained_page_edits,
                page_edit_revision: self.page_edit_revision,
                thumbnail_sources,
                auto_aspect_lookup: None,
                reuse_key,
            },
            previous,
            match &request.origin.grid_source {
                CollectionNavigationGridSource::PhysicalSource(_) => {
                    super::AutoAspectResetCause::Navigation
                }
                CollectionNavigationGridSource::Root => super::AutoAspectResetCause::Reload,
            },
        );
        #[cfg(windows)]
        if landing_origin_idx.is_none()
            && matches!(preserved_player.as_ref(),
                Some(FsCacheEntry::Video { player, .. }) if player.native_source_epoch().is_some()
            )
        {
            self.reset_native_video_input_press_state();
        }
        if let (Some(new_idx), Some(player)) = (landing_origin_idx, preserved_player) {
            if self.fullscreen_idx == old_fs_idx {
                match self.try_own_fullscreen_epub_at(new_idx) {
                    super::OpenAdmission::Accepted => {}
                    super::OpenAdmission::NotApplicable => {
                        #[cfg(windows)]
                        if matches!(&player, FsCacheEntry::Video { player, .. } if player.native_source_epoch().is_some())
                        {
                            self.reset_native_video_input_press_state();
                        }
                        return None;
                    }
                    super::OpenAdmission::Refused(reason) => {
                        #[cfg(windows)]
                        if matches!(&player, FsCacheEntry::Video { player, .. } if player.native_source_epoch().is_some())
                        {
                            self.reset_native_video_input_press_state();
                        }
                        self.show_open_admission_refusal(reason);
                        return None;
                    }
                }
                self.fullscreen_idx = Some(new_idx);
            }
            self.fs_cache.insert(new_idx, player);
            if self.video_audio_mode == old_fs_idx {
                self.video_audio_mode = Some(new_idx);
            }
            if let Some(video_audio_vst) = self.video_audio_vst.as_mut()
                && Some(video_audio_vst.fs_idx) == old_fs_idx
            {
                video_audio_vst.fs_idx = new_idx;
            }
            #[cfg(windows)]
            if let Some(runtime) = self.video_audio_mode_runtime.as_mut()
                && Some(runtime.fs_idx) == old_fs_idx
            {
                runtime.remap_fs_idx(new_idx);
            }
            if let Some((index, serial)) = self.video_continuous_last_eof
                && Some(index) == old_fs_idx
            {
                self.video_continuous_last_eof = Some((new_idx, serial));
            }
        }
        self.refresh_slideshow_sequence();
        collection_navigation_root_install_event(request, &prepared, false);
        Some(CollectionNavigationRootLanding {
            target_idx,
            remapped_origin_idx: landing_origin_idx,
            transient_origin: landing_origin_idx.is_some() && remapped_origin_idx.is_none(),
        })
    }

    pub(in crate::app) fn resume_collection_archive_navigation(
        &mut self,
        continuation: super::CollectionArchiveNavigationContinuation,
    ) {
        if continuation.steps == 0 {
            return;
        }
        self.top_level_grid_view
            .set_collection_navigation_pending(Some(
                CollectionNavigationPending::AwaitingOuterContinuation {
                    steps: continuation.steps,
                    fullscreen: continuation.fullscreen,
                    resume_slideshow: continuation.resume_slideshow,
                    native_toast: continuation.native_toast,
                },
            ));
    }

    fn prepare_collection_outer_physical_adoption(
        &mut self,
        request: &mut CollectionNavigationRequest,
        root: &Arc<CollectionPreparedSnapshot>,
        target: &CollectionPreparedNavigationTarget,
        payload: PhysicalHistoryPreflightPayload,
        entered: Option<super::PdfOpenPassword>,
        restore_intent: super::StartupListIntent,
    ) -> Option<PreparedCollectionOuterAdoption> {
        #[cfg(all(windows, feature = "test-script"))]
        let count_intent = restore_intent.clone();
        // Both the root owner and immutable membership are needed before adoption.
        // The preserved-player/EPUB branch is excluded by preserve_active_media=false.
        if request.root_thumbnail_sources.is_none()
            || !root.entries.iter().any(|entry| {
                entry.entry_id == target.entry_id && entry.source_key == target.source_key
            })
        {
            return None;
        }
        let display_policy =
            super::external_open::ViewerOpenDisplayPolicy::preferences(&self.settings);
        let listing = self.prepare_physical_listing(
            target.source_path.clone(),
            payload,
            None,
            entered,
            restore_intent,
            false,
            super::use_full_path_cache_keys_for_folder(&target.source_path),
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: request.origin.collection_id,
            }),
            display_policy,
        )?;
        let token = match self.prepare_visible_install(
            listing.source_path(),
            listing.items(),
            Some(&target.source_path),
        ) {
            Ok(token) => token,
            Err(reason) => {
                self.show_open_admission_refusal(reason);
                return None;
            }
        };
        let navigation = request.navigation.take()?;
        let root_restore = super::top_level_grid_view::CollectionGridRestore {
            identity: CollectionGridIdentity {
                collection_id: request.origin.collection_id,
            },
            revision_at_open: root.collection_revision,
            viewport_anchor: Some(CollectionGridViewportAnchor {
                entry_id: target.entry_id,
                source_key: target.source_key.clone(),
            }),
            return_to: collection_navigation_return_origin(&navigation).map(Box::new),
        };
        let location = super::FolderNavHistoryTarget::CollectionPhysical(
            super::top_level_grid_view::CollectionGridPhysicalRestore {
                root: root_restore.clone(),
                root_source_path: target.source_path.clone(),
                visible_path: target.source_path.clone(),
            },
        );
        let root_scope = Self::facet_scope_for_location(
            &super::FolderNavHistoryTarget::Collection(root_restore),
        );
        let route = navigation
            .source_location
            .as_ref()
            .and_then(|source| {
                source
                    .route
                    .0
                    .iter()
                    .rposition(|scope| scope == &root_scope)
                    .map(|index| super::FacetRoute(source.route.0[..=index].to_vec()))
            })
            .unwrap_or_else(|| super::FacetRoute::root(root_scope));
        let destination = super::FolderNavHistoryEntry::new(
            location.clone(),
            route.child(Self::facet_scope_for_location(&location)),
        );
        let adoption = self.prepare_main_list_adoption(navigation, destination)?;
        #[cfg(all(windows, feature = "test-script"))]
        self.test_script_record_folder_load_owner(&count_intent);
        Some(PreparedCollectionOuterAdoption {
            listing,
            token,
            adoption,
        })
    }

    fn install_collection_outer_physical_adoption(
        &mut self,
        request: &mut CollectionNavigationRequest,
        root: Arc<CollectionPreparedSnapshot>,
        target: &CollectionPreparedNavigationTarget,
        prepared: PreparedCollectionOuterAdoption,
        restore_intent: super::StartupListIntent,
        deferred: Option<super::DeferredFsReopen>,
    ) {
        let return_to = match &prepared.adoption.destination.location {
            super::FolderNavHistoryTarget::CollectionPhysical(child) => {
                child.root.return_to.as_deref().cloned()
            }
            _ => unreachable!("native outer adoption has a prepared Collection destination"),
        };
        let boundary_plan = self.physical_main_list_boundary_plan(&prepared.token);
        self.adopt_main_list_navigation(prepared.adoption, boundary_plan, |app, boundary| {
            if !matches!(request.action, CollectionNavigationAction::OuterGrid { .. }) {
                app.notify_depth_slideshow_folder_nav_exit(request.action.resume_slideshow());
                app.close_fullscreen_for_folder_nav_reopen();
            }
            app.install_collection_navigation_root_with_origin(
                request,
                root,
                target,
                false,
                return_to,
                |_, _| {},
            )
            .expect("prepared immutable outer target cannot reject at install");
            app.commit_collection_grid_source_open(
                CollectionGridViewportAnchor {
                    entry_id: target.entry_id,
                    source_key: target.source_key.clone(),
                },
                target.source_path.clone(),
            );
            app.fs_nav_after_pdf_enumerate = deferred;
            app.install_prepared_physical_listing(
                prepared.listing,
                super::VisibleInstallAuthority::Ordinary,
                restore_intent,
                prepared.token.with_install_boundary(boundary),
            )
        });
    }

    fn commit_collection_navigation(
        &mut self,
        ctx: &egui::Context,
        mut request: CollectionNavigationRequest,
        watch: CollectionRevisionWatch,
        prepared: Arc<CollectionPreparedSnapshot>,
        mut ready: CollectionNavigationPreflightReady,
    ) {
        let restore_intent = request.action.startup_list_intent();
        if request
            .navigation
            .as_ref()
            .is_some_and(|navigation| !self.main_list_navigation_is_current(navigation))
        {
            self.finish_collection_navigation_request_without_target(ctx, &request);
            return;
        }

        match observe_revision(&watch, request.origin.collection_id) {
            RevisionObservation::Deleted => {
                self.finish_collection_navigation_request_without_target(ctx, &request);
                return;
            }
            RevisionObservation::Revision(revision) if revision > prepared.collection_revision => {
                self.restart_collection_navigation(ctx, request);
                return;
            }
            _ => {}
        }
        if request
            .root_thumbnail_sources
            .as_ref()
            .is_some_and(|owner| {
                owner.reuse_key
                    != self.collection_grid_prepare_reuse_key(
                        request.origin.collection_id,
                        prepared.collection_revision,
                    )
                    || owner.page_edit_revision != self.page_edit_revision
                    || owner.retained_edit_snapshot.is_some() && !owner.page_edit_stamp_is_current()
            })
        {
            self.restart_collection_navigation(ctx, request);
            return;
        }
        if !self.collection_navigation_exact_target_is_current(&request, &prepared, &ready.target) {
            self.finish_collection_navigation_request_without_target(ctx, &request);
            return;
        }
        if matches!(
            ready.payload,
            CollectionNavigationPreflightPayload::InspectedArchive(_)
        ) {
            let CollectionNavigationPreflightPayload::InspectedArchive(payload) = std::mem::replace(
                &mut ready.payload,
                CollectionNavigationPreflightPayload::Media,
            ) else {
                unreachable!()
            };
            let payload =
                match self.prepare_accepted_archive_payload(&ready.target.source_path, *payload) {
                    Ok(payload) => payload,
                    Err(_) => unreachable!("shared scan returns inspected archive authority"),
                };
            match payload {
                PhysicalHistoryPreflightPayload::ZipCached {
                    enumeration,
                    backing_path,
                } => {
                    let navigation = request.navigation.take();
                    let action = request.action.clone();
                    request.book_owner = Some(ready.owner);
                    #[cfg(windows)]
                    let restore_video_tile = self.video_tile_mode_active;
                    #[cfg(not(windows))]
                    let restore_video_tile = false;
                    let owner = Box::new(PreparedCollectionPhysicalNavigation {
                        request,
                        watch,
                        root: prepared,
                        target: ready.target,
                        presentation: PreparedCollectionPresentation::Continuing {
                            restore_video_tile,
                        },
                    });
                    if let Some(navigation) = navigation {
                        if !self.start_prepared_collection_physical_navigation(
                            owner,
                            navigation,
                            PhysicalHistoryPreflightPayload::ZipCached {
                                enumeration,
                                backing_path,
                            },
                            restore_intent,
                            ctx,
                        ) {
                            self.finish_collection_navigation_without_target(ctx, &action);
                        }
                    } else {
                        self.adopt_collection_archive_navigation(
                            owner,
                            backing_path,
                            PhysicalHistoryPreflightPayload::Zip(enumeration),
                            ctx,
                        );
                    }
                    return;
                }
                PhysicalHistoryPreflightPayload::ConvertibleArchive(summary) => {
                    ready.payload =
                        CollectionNavigationPreflightPayload::ConvertibleArchive(summary)
                }
                PhysicalHistoryPreflightPayload::ConvertiblePasswordRequired => {
                    ready.payload =
                        CollectionNavigationPreflightPayload::ConvertiblePasswordRequired
                }
                _ => unreachable!("archive scan returns readable backing or a conversion decision"),
            }
        } else if self.archive_convert_dialog_visible()
            && matches!(
                ready.payload,
                CollectionNavigationPreflightPayload::ConvertibleArchive(_)
                    | CollectionNavigationPreflightPayload::ConvertiblePasswordRequired
                    | CollectionNavigationPreflightPayload::RarOpen
            )
            && let Some(preflight) = PhysicalHistoryPreflight::inspect_accepted_archive(
                self,
                ready.target.source_path.clone(),
            )
        {
            self.top_level_grid_view
                .set_collection_navigation_pending(Some(
                    CollectionNavigationPending::InspectingAcceptedArchive {
                        request,
                        watch,
                        prepared,
                        ready,
                        preflight,
                    },
                ));
            ctx.request_repaint();
            return;
        }
        let needs_modal = matches!(
            ready.payload,
            CollectionNavigationPreflightPayload::ConvertibleArchive(_)
                | CollectionNavigationPreflightPayload::ConvertiblePasswordRequired
                | CollectionNavigationPreflightPayload::RarOpen
                | CollectionNavigationPreflightPayload::PdfPasswordRequired
                | CollectionNavigationPreflightPayload::PdfOpenFailure(_)
        );
        if self.archive_modal_refuses_new_child(needs_modal) {
            self.finish_collection_navigation_request_without_target(ctx, &request);
            return;
        }
        #[cfg(windows)]
        if matches!(request.action, CollectionNavigationAction::Manual { .. })
            && prepared
                .entries
                .iter()
                .find(|entry| entry.entry_id == ready.target.entry_id)
                .is_some_and(|entry| {
                    !self.admit_manual_media_navigation_target(&entry.item, "collection_manual")
                })
        {
            return;
        }
        let loops_current_media = request
            .origin
            .anchor
            .as_ref()
            .is_some_and(|anchor| anchor.primary.source_key == ready.target.source_key)
            && request.action.is_media_eof();
        if loops_current_media {
            if let Some(fs_idx) = self.fullscreen_idx
                && let Some(super::FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx)
            {
                player.seek(
                    0.0,
                    crate::video::SeekPlayback::StartPlayback,
                    crate::video::SeekOrigin::Internal(crate::video::InternalContinuation::Loop),
                );
                player.set_playing_internal(true, crate::video::InternalContinuation::Loop);
            }
            return;
        }
        if matches!(
            ready.payload,
            CollectionNavigationPreflightPayload::PdfPasswordRequired
        ) {
            request.lease.pause(Instant::now(), "pdf_password_input");
            let password_request =
                match super::PdfPasswordRequest::try_legacy(ready.target.source_path.clone()) {
                    Ok(request) => request,
                    Err(reason) => {
                        self.show_open_admission_refusal(reason);
                        self.finish_collection_navigation_request_without_target(ctx, &request);
                        return;
                    }
                };
            self.pdf_password_request = Some(password_request);
            let revision_wake = CollectionRevisionWake::spawn(ctx, &watch);
            self.top_level_grid_view
                .set_collection_navigation_pending(Some(
                    CollectionNavigationPending::AwaitingPdfPassword {
                        request,
                        watch,
                        revision_wake,
                        prepared,
                        target: ready.target,
                    },
                ));
            self.foreground_main_context_dialog(super::MainContextDialog::Document, ctx);
            ctx.request_repaint();
            return;
        }
        for entry_id in &ready.rejected {
            crate::logger::log(format!(
                "[collection-nav] preflight rejected entry_id={entry_id} revision={}",
                prepared.collection_revision
            ));
        }
        let payload_description = match &ready.payload {
            CollectionNavigationPreflightPayload::InspectedArchive(_) => {
                unreachable!("inspection is consumed before commit")
            }
            CollectionNavigationPreflightPayload::RarOpen => "rar-open".into(),
            CollectionNavigationPreflightPayload::Media => "media".to_string(),
            CollectionNavigationPreflightPayload::Folder(scan) => format!(
                "folder:{}",
                scan.folders.len().saturating_add(scan.all_media.len())
            ),
            CollectionNavigationPreflightPayload::Zip(enumeration) => {
                format!("zip:{}", enumeration.entries.len())
            }
            CollectionNavigationPreflightPayload::PdfPages(pages, _) => {
                format!("pdf:{}", pages.pages.len())
            }
            CollectionNavigationPreflightPayload::PdfPasswordRequired => "pdf-password".into(),
            CollectionNavigationPreflightPayload::PdfOpenFailure(_) => "pdf-open-failure".into(),
            CollectionNavigationPreflightPayload::ConvertibleArchive(summary) => format!(
                "convertible:{}+{}",
                summary.image_count, summary.nested_archive_count
            ),
            CollectionNavigationPreflightPayload::ConvertiblePasswordRequired => {
                "convertible-password".into()
            }
        };
        crate::logger::log(format!(
            "[collection-nav] commit collection={} revision={} target={} payload={payload_description}",
            request.origin.collection_id,
            prepared.collection_revision,
            ready.target.source_path.display()
        ));
        if let Some(start) = request.perf_started_at {
            crate::perf::event(
                "collection",
                "navigation_decision",
                None,
                0,
                &[
                    (
                        "collection_id",
                        serde_json::Value::from(request.origin.collection_id.as_uuid().to_string()),
                    ),
                    (
                        "request_sequence",
                        serde_json::Value::from(request.origin.intent_sequence),
                    ),
                    (
                        "revision",
                        serde_json::Value::from(prepared.collection_revision),
                    ),
                    ("entries", serde_json::Value::from(prepared.entries.len())),
                    ("rejected", serde_json::Value::from(ready.rejected.len())),
                    (
                        "ms",
                        serde_json::Value::from(start.elapsed().as_secs_f64() * 1000.0),
                    ),
                    ("outcome", serde_json::Value::from("eligible")),
                ],
            );
        }

        let action = request.action.clone();
        let history_trigger = action.history_trigger();
        let outer_continuation = match &action {
            CollectionNavigationAction::OuterGrid { queued_steps, .. } if *queued_steps != 0 => {
                Some((*queued_steps, false, false, false))
            }
            CollectionNavigationAction::OuterFullscreen {
                queued_steps,
                resume_slideshow,
                native_toast,
                ..
            } if *queued_steps != 0 => {
                Some((*queued_steps, true, *resume_slideshow, *native_toast))
            }
            _ => None,
        };
        let is_outer_target = ready.target.resolved_kind.is_container();
        #[cfg(windows)]
        let restore_video_tile = self.video_tile_mode_active;
        #[cfg(not(windows))]
        let restore_video_tile = false;

        if request.navigation.is_some()
            && matches!(
                ready.payload,
                CollectionNavigationPreflightPayload::PdfOpenFailure(_)
                    | CollectionNavigationPreflightPayload::ConvertibleArchive(_)
                    | CollectionNavigationPreflightPayload::ConvertiblePasswordRequired
                    | CollectionNavigationPreflightPayload::RarOpen
            )
        {
            let payload = match std::mem::replace(
                &mut ready.payload,
                CollectionNavigationPreflightPayload::Media,
            ) {
                CollectionNavigationPreflightPayload::PdfOpenFailure(failure) => {
                    PhysicalHistoryPreflightPayload::PdfOpenFailure(failure)
                }
                CollectionNavigationPreflightPayload::ConvertibleArchive(summary) => {
                    PhysicalHistoryPreflightPayload::ConvertibleArchive(summary)
                }
                CollectionNavigationPreflightPayload::ConvertiblePasswordRequired => {
                    PhysicalHistoryPreflightPayload::ConvertiblePasswordRequired
                }
                CollectionNavigationPreflightPayload::RarOpen => {
                    PhysicalHistoryPreflightPayload::RarOpen
                }
                _ => unreachable!("typed failure/conversion transfer was checked"),
            };
            let navigation = request
                .navigation
                .take()
                .expect("main request retains original navigation");
            request.book_owner = Some(ready.owner.clone());
            let owner = Box::new(PreparedCollectionPhysicalNavigation {
                request,
                watch,
                root: prepared,
                target: ready.target,
                presentation: PreparedCollectionPresentation::Continuing { restore_video_tile },
            });
            if !self.start_prepared_collection_physical_navigation(
                owner,
                navigation,
                payload,
                restore_intent,
                ctx,
            ) {
                self.finish_collection_navigation_without_target(ctx, &action);
            }
            return;
        }

        if ready.target.resolved_kind == CollectionResolvedKind::ConvertibleArchive {
            if self.archive_modal_refuses_new_child(true) {
                self.finish_collection_navigation_without_target(ctx, &action);
                return;
            }
            if self.archive_convert.is_some() {
                self.cancel_archive_convert_for_navigation("collection_archive_scan_superseded");
            }
            let path = ready.target.source_path.clone();
            let format = path
                .extension()
                .and_then(|ext| ext.to_str())
                .and_then(crate::archive_converter::ArchiveFormat::from_extension);
            request.book_owner = Some(ready.owner);
            let owner = Box::new(PreparedCollectionPhysicalNavigation {
                request,
                watch,
                root: prepared,
                target: ready.target,
                presentation: PreparedCollectionPresentation::Continuing { restore_video_tile },
            });
            let started = format.is_some_and(|format| self.request_archive_open_with_completion(
                path, format, false,
                crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy::CollectionNavigation(owner),
                restore_intent,
            ));
            if !started {
                self.finish_collection_navigation_without_target(ctx, &action);
            }
            ctx.request_repaint();
            return;
        }

        if self.settings.epub_file_handling_ignores_epub()
            && matches!(ready.target.resolved_kind, CollectionResolvedKind::Pdf)
            && ready
                .target
                .source_path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("epub"))
        {
            self.finish_collection_navigation_without_target(ctx, &action);
            return;
        }
        let entered = match &ready.payload {
            CollectionNavigationPreflightPayload::PdfPages(_, entered) => entered.clone(),
            _ => None,
        };
        let common_outer = is_outer_target
            && request.navigation.is_some()
            && matches!(
                ready.payload,
                CollectionNavigationPreflightPayload::Folder(_)
                    | CollectionNavigationPreflightPayload::Zip(_)
                    | CollectionNavigationPreflightPayload::PdfPages(..)
            );
        let prepared_outer = if common_outer {
            let payload = std::mem::replace(
                &mut ready.payload,
                CollectionNavigationPreflightPayload::Media,
            );
            let payload = match payload {
                CollectionNavigationPreflightPayload::Folder(scan) => {
                    PhysicalHistoryPreflightPayload::Folder(scan)
                }
                CollectionNavigationPreflightPayload::Zip(enumeration) => {
                    PhysicalHistoryPreflightPayload::Zip(enumeration)
                }
                CollectionNavigationPreflightPayload::PdfPages(pages, _) => {
                    PhysicalHistoryPreflightPayload::PdfPages(pages)
                }
                _ => unreachable!("only prepared physical payloads enter the outer adopter"),
            };
            let Some(prepared_outer) = self.prepare_collection_outer_physical_adoption(
                &mut request,
                &prepared,
                &ready.target,
                payload,
                entered.clone(),
                restore_intent.clone(),
            ) else {
                self.finish_collection_navigation_without_target(ctx, &action);
                return;
            };
            Some(prepared_outer)
        } else {
            None
        };
        let landing = if common_outer {
            None
        } else {
            let Some(landing) = self.install_collection_navigation_root(
                &mut request,
                Arc::clone(&prepared),
                &ready.target,
                !is_outer_target,
                |app, request| {
                    if is_outer_target
                        && request.navigation.is_none()
                        && !matches!(action, CollectionNavigationAction::OuterGrid { .. })
                    {
                        app.notify_depth_slideshow_folder_nav_exit(action.resume_slideshow());
                        app.close_fullscreen_for_folder_nav_reopen();
                    }
                },
            ) else {
                self.finish_collection_navigation_without_target(ctx, &action);
                return;
            };
            #[cfg(all(windows, feature = "test-script"))]
            if is_outer_target {
                // Without a main history request, this adopted Collection lease owns the
                // physical load. Its InternalHydration calls below only execute that owner.
                self.test_script_record_folder_load_owner(&restore_intent);
            }
            Some(landing)
        };
        let target_idx = landing.as_ref().map_or(0, |landing| landing.target_idx);

        if is_outer_target {
            let anchor = CollectionGridViewportAnchor {
                entry_id: ready.target.entry_id,
                source_key: ready.target.source_key.clone(),
            };
            let deferred_pdf = action.defers_pdf_fullscreen(ready.target.resolved_kind);
            let deferred = self.collection_pdf_fullscreen_reopen(
                &action,
                ready.target.resolved_kind,
                outer_continuation.map(|(steps, fullscreen, resume_slideshow, native_toast)| {
                    super::CollectionArchiveNavigationContinuation {
                        steps,
                        fullscreen,
                        resume_slideshow,
                        native_toast,
                    }
                }),
            );
            let outcome = if let Some(prepared_outer) = prepared_outer {
                self.install_collection_outer_physical_adoption(
                    &mut request,
                    Arc::clone(&prepared),
                    &ready.target,
                    prepared_outer,
                    restore_intent.clone(),
                    deferred.clone(),
                );
                FolderOpenOutcome::Loaded
            } else {
                match ready.payload {
                    CollectionNavigationPreflightPayload::Folder(scan) => {
                        let path = ready.target.source_path.clone();
                        let owner = self
                            .collection_grid_playback_physical_load_owner(target_idx, &path)
                            .map(super::OpenRequestOwner::CollectionGridPhysical);
                        if let Some(owner) = owner {
                            if self.load_folder_with_scan_owned(
                                path,
                                Some(scan),
                                owner,
                                super::StartupListIntent::InternalHydration(Box::new(
                                    restore_intent.clone(),
                                )),
                            ) {
                                FolderOpenOutcome::Loaded
                            } else {
                                FolderOpenOutcome::Ignored
                            }
                        } else {
                            FolderOpenOutcome::Ignored
                        }
                    }
                    CollectionNavigationPreflightPayload::Zip(enumeration) => {
                        self.load_zip_as_folder_prepared(
                            ready.target.source_path.clone(),
                            enumeration,
                            super::StartupListIntent::InternalHydration(Box::new(
                                restore_intent.clone(),
                            )),
                        );
                        FolderOpenOutcome::Loaded
                    }
                    CollectionNavigationPreflightPayload::PdfPages(pages, _) => {
                        let path = ready.target.source_path.clone();
                        let owner = self
                            .collection_grid_physical_load_owner(target_idx, &path)
                            .map(super::OpenRequestOwner::CollectionGridPhysical);
                        if let Some(owner) = owner {
                            // The completed typed handle keeps direction and pages together.
                            self.load_pdf_as_folder_prepared(
                                path,
                                pages,
                                owner,
                                entered,
                                super::StartupListIntent::InternalHydration(Box::new(
                                    restore_intent.clone(),
                                )),
                            )
                        } else {
                            FolderOpenOutcome::Ignored
                        }
                    }
                    CollectionNavigationPreflightPayload::PdfOpenFailure(failure) => {
                        let path = ready.target.source_path.clone();
                        let owner = self
                            .collection_grid_physical_load_owner(target_idx, &path)
                            .map(super::OpenRequestOwner::CollectionGridPhysical);
                        if let Some(owner) = owner {
                            match self.route_pdf_open_failure(
                                owner,
                                &path,
                                failure,
                                restore_intent.clone(),
                            ) {
                                super::PdfOpenFailureRoute::ConversionDialogOpened => {
                                    FolderOpenOutcome::ConversionDialogOpened
                                }
                                super::PdfOpenFailureRoute::Handled => FolderOpenOutcome::Ignored,
                                super::PdfOpenFailureRoute::Unhandled => FolderOpenOutcome::Ignored,
                            }
                        } else {
                            FolderOpenOutcome::Ignored
                        }
                    }
                    _ => FolderOpenOutcome::Ignored,
                }
            };
            if !common_outer && matches!(outcome, FolderOpenOutcome::Loaded) {
                self.commit_collection_grid_source_open(anchor, ready.target.source_path);
                // The physical child, rather than its internally hydrated rows, owns adoption.
                self.finish_main_list_open(restore_intent.clone());
            }
            if !common_outer
                && matches!(
                    outcome,
                    FolderOpenOutcome::Loaded | FolderOpenOutcome::ConversionDialogOpened
                )
                && let Some(deferred) = deferred
            {
                match outcome {
                    // Prepared pages finished enumeration synchronously. The Collection
                    // location above must be committed before that owner's reopen runs;
                    // putting a reservation in the slot now would leave no consumer.
                    FolderOpenOutcome::Loaded => {
                        let position = deferred.position.clone();
                        match self.defer_book_landing_after_hydration(
                            &position,
                            super::MainListAfterHydration::DeferredReopen {
                                deferred,
                                ctx: ctx.clone(),
                            },
                        ) {
                            Ok(()) => {}
                            Err(super::MainListAfterHydration::DeferredReopen {
                                deferred, ..
                            }) => {
                                self.complete_deferred_book_composition_open(deferred);
                            }
                            Err(_) => unreachable!("hydration returns the same unaccepted action"),
                        }
                    }
                    FolderOpenOutcome::ConversionDialogOpened => {
                        if let Some(state) = self.epub_convert.as_mut() {
                            state.deferred_fullscreen = Some(deferred);
                        }
                    }
                    _ => unreachable!("only accepted PDF loads transfer a reopen"),
                }
            }
            if matches!(outcome, FolderOpenOutcome::ConversionDialogOpened) {
                self.foreground_new_epub_conversion_error(ctx);
            }
            self.finish_collection_fullscreen_navigation(
                ctx,
                &action,
                ready.target.resolved_kind,
                outcome,
                restore_video_tile,
            );
            if !deferred_pdf
                && !matches!(
                    outcome,
                    FolderOpenOutcome::Ignored | FolderOpenOutcome::Refused(_)
                )
                && let Some((steps, fullscreen, resume_slideshow, native_toast)) =
                    outer_continuation
            {
                self.top_level_grid_view
                    .set_collection_navigation_pending(Some(
                        CollectionNavigationPending::AwaitingOuterContinuation {
                            steps,
                            fullscreen,
                            resume_slideshow,
                            native_toast,
                        },
                    ));
            }
            ctx.request_repaint();
            return;
        }

        let landing = landing.expect("media navigation retains its native root landing");
        match action {
            CollectionNavigationAction::Manual {
                landing,
                page_landing,
                queued_steps,
                display_unit_step,
                still_only,
                wrap,
                ..
            } => {
                self.open_manual_media_navigation_target_with_landing(
                    ctx,
                    target_idx,
                    landing,
                    history_trigger,
                    page_landing,
                );
                #[cfg(windows)]
                let native_landing = matches!(landing, ManualMediaNavigationLanding::NativeVideo);
                #[cfg(not(windows))]
                let native_landing = false;
                if queued_steps != 0 || native_landing {
                    let target = Self::collection_navigation_identity_at(&prepared, target_idx);
                    if let Some(target) = target {
                        let stamp = CollectionNavigationContinuationStamp {
                            context_id: request.origin.context_id,
                            collection_id: request.origin.collection_id,
                            surface_generation: self.top_level_grid_view.generation(),
                            items_generation: self.items_generation,
                            intent_sequence: request.origin.intent_sequence,
                            target_idx,
                            target,
                        };
                        self.top_level_grid_view
                            .set_collection_navigation_pending(Some(
                                CollectionNavigationPending::AwaitingManualContinuation {
                                    steps: queued_steps,
                                    landing,
                                    page_landing,
                                    display_unit_step,
                                    still_only,
                                    wrap,
                                    stamp,
                                },
                            ));
                    }
                }
            }
            CollectionNavigationAction::Slideshow { .. } => {
                self.open_fullscreen_from_slideshow_navigation_with_round(
                    ctx,
                    target_idx,
                    ready.target.shuffle_round,
                );
            }
            CollectionNavigationAction::VideoContinuousEof { seek_serial, .. } => {
                if let Some(origin_idx) = landing.remapped_origin_idx {
                    self.apply_video_continuous_eof_target(
                        ctx,
                        origin_idx,
                        seek_serial,
                        Some(target_idx),
                        history_trigger,
                    );
                }
            }
            #[cfg(windows)]
            CollectionNavigationAction::VideoAudioModeContinuousEof { seek_serial, .. } => {
                if let Some(origin_idx) = landing.remapped_origin_idx {
                    self.apply_video_audio_mode_continuous_eof_target(
                        ctx,
                        origin_idx,
                        seek_serial,
                        Some(target_idx),
                        history_trigger,
                    );
                }
            }
            CollectionNavigationAction::MusicContinuousEof { seek_serial, .. } => {
                if let Some(origin_idx) = landing.remapped_origin_idx {
                    self.apply_music_continuous_eof_target(
                        ctx,
                        origin_idx,
                        seek_serial,
                        Some(target_idx),
                        history_trigger,
                    );
                }
            }
            CollectionNavigationAction::OuterGrid { .. }
            | CollectionNavigationAction::OuterFullscreen { .. } => {}
        }
        if landing.transient_origin
            && let Some(origin_idx) = landing.remapped_origin_idx
            && self.fullscreen_idx != Some(origin_idx)
        {
            self.discard_fs_page(origin_idx);
        }
        ctx.request_repaint();
    }

    fn finish_collection_navigation_rejected_request(
        &mut self,
        ctx: &egui::Context,
        request: &CollectionNavigationRequest,
    ) {
        if request.action.is_media_eof()
            && self.collection_navigation_request_owner_is_current(request)
        {
            self.finish_collection_navigation_without_target(ctx, &request.action);
        } else {
            self.finish_collection_navigation_without_target_no_context(&request.action);
        }
    }

    fn finish_collection_navigation_request_without_target(
        &mut self,
        ctx: &egui::Context,
        request: &CollectionNavigationRequest,
    ) {
        if !request.action.is_media_eof()
            || self.collection_navigation_request_owner_is_current(request)
        {
            self.finish_collection_navigation_without_target(ctx, &request.action);
        } else {
            self.finish_collection_navigation_without_target_no_context(&request.action);
        }
    }

    /// Only a current request that exhausted its finite candidates may cross the page edge.
    /// Both callers have already taken their pending owner; Manual requests own no folder lock.
    fn finish_collection_navigation_exhausted(
        &mut self,
        ctx: &egui::Context,
        request: &CollectionNavigationRequest,
    ) {
        if let CollectionNavigationAction::Manual {
            fs_idx,
            delta,
            landing,
            ..
        } = &request.action
            && self.collection_navigation_request_is_current(request)
            && request
                .navigation
                .as_ref()
                .is_none_or(|navigation| self.main_list_navigation_is_current(navigation))
        {
            #[cfg(windows)]
            let native_toast = matches!(landing, ManualMediaNavigationLanding::NativeVideo);
            #[cfg(not(windows))]
            let native_toast = {
                let _ = landing;
                false
            };
            self.finish_manual_page_navigation_at_edge(ctx, *fs_idx, *delta > 0, native_toast);
        } else {
            self.finish_collection_navigation_request_without_target(ctx, request);
        }
    }

    fn finish_collection_navigation_eof(&mut self, action: &CollectionNavigationAction) -> bool {
        match action {
            CollectionNavigationAction::VideoContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                ..
            }
            | CollectionNavigationAction::MusicContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                ..
            } => {
                self.finish_owned_local_now_playing_eof(*fs_idx, *seek_serial, *player_identity);
                true
            }
            #[cfg(windows)]
            CollectionNavigationAction::VideoAudioModeContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                ..
            } => {
                self.finish_owned_local_now_playing_eof(*fs_idx, *seek_serial, *player_identity);
                true
            }
            _ => false,
        }
    }

    fn finish_collection_navigation_without_target(
        &mut self,
        ctx: &egui::Context,
        action: &CollectionNavigationAction,
    ) {
        match action {
            CollectionNavigationAction::Manual { delta, landing, .. } => {
                #[cfg(windows)]
                if matches!(landing, ManualMediaNavigationLanding::NativeVideo) {
                    self.show_native_video_boundary_toast(ctx, *delta > 0);
                    return;
                }
                let _ = landing;
                self.fs_boundary_hint = Some(crate::ui_fullscreen::FsBoundaryHint::Edge {
                    scope: crate::ui_fullscreen::FsBoundaryEdgeScope::Page,
                    at_end: *delta > 0,
                    at: std::time::Instant::now(),
                });
            }
            CollectionNavigationAction::Slideshow { .. } => {
                self.stop_slideshow_playback();
                self.release_fs_nav_lock();
            }
            CollectionNavigationAction::OuterGrid { forward, .. } => {
                self.show_feedback_warning(if *forward {
                    "コレクション内の次のコンテナはありません".into()
                } else {
                    "コレクション内の前のコンテナはありません".into()
                });
            }
            CollectionNavigationAction::OuterFullscreen {
                forward,
                native_toast,
                ..
            } => {
                let hint = crate::ui_fullscreen::FsBoundaryHint::NoImageFolder {
                    forward: *forward,
                    at: std::time::Instant::now(),
                };
                self.fs_boundary_hint = Some(hint);
                #[cfg(windows)]
                if *native_toast {
                    self.show_native_video_boundary_hint_overlay(hint);
                }
                let _ = native_toast;
                self.release_fs_nav_lock();
            }
            CollectionNavigationAction::VideoContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                ..
            }
            | CollectionNavigationAction::MusicContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                ..
            } => {
                self.finish_owned_local_now_playing_eof(*fs_idx, *seek_serial, *player_identity);
                self.show_feedback_toast("コレクション末尾です".into());
            }
            #[cfg(windows)]
            CollectionNavigationAction::VideoAudioModeContinuousEof {
                fs_idx,
                seek_serial,
                player_identity,
                ..
            } => {
                self.finish_owned_local_now_playing_eof(*fs_idx, *seek_serial, *player_identity);
                self.show_feedback_toast("コレクション末尾です".into());
            }
        }
        ctx.request_repaint();
    }

    fn finish_collection_navigation_without_target_no_context(
        &mut self,
        action: &CollectionNavigationAction,
    ) {
        match action {
            CollectionNavigationAction::Slideshow { .. }
            | CollectionNavigationAction::OuterFullscreen { .. } => {
                self.release_fs_nav_lock();
            }
            CollectionNavigationAction::VideoContinuousEof {
                fs_idx,
                seek_serial,
                ..
            }
            | CollectionNavigationAction::MusicContinuousEof {
                fs_idx,
                seek_serial,
                ..
            } => {
                if self.video_continuous_last_eof == Some((*fs_idx, *seek_serial)) {
                    self.video_continuous_last_eof = None;
                }
            }
            #[cfg(windows)]
            CollectionNavigationAction::VideoAudioModeContinuousEof {
                fs_idx,
                seek_serial,
                ..
            } => {
                if self.video_continuous_last_eof == Some((*fs_idx, *seek_serial)) {
                    self.video_continuous_last_eof = None;
                }
            }
            CollectionNavigationAction::Manual { .. }
            | CollectionNavigationAction::OuterGrid { .. } => {}
        }
    }
}

fn collection_navigation_root_install_event(
    request: &CollectionNavigationRequest,
    prepared: &CollectionPreparedSnapshot,
    reused: bool,
) {
    let Some(start) = request.perf_started_at else {
        return;
    };
    crate::perf::event(
        "collection",
        "navigation_root_install",
        None,
        0,
        &[
            (
                "collection_id",
                serde_json::Value::from(request.origin.collection_id.as_uuid().to_string()),
            ),
            (
                "request_sequence",
                serde_json::Value::from(request.origin.intent_sequence),
            ),
            (
                "revision",
                serde_json::Value::from(prepared.collection_revision),
            ),
            ("entries", serde_json::Value::from(prepared.entries.len())),
            ("reused", serde_json::Value::from(reused)),
            (
                "ms",
                serde_json::Value::from(start.elapsed().as_secs_f64() * 1000.0),
            ),
            ("outcome", serde_json::Value::from("installed")),
        ],
    );
}

trait CollectionResolvedKindExt {
    fn is_container(self) -> bool;
}

impl CollectionResolvedKindExt for CollectionResolvedKind {
    fn is_container(self) -> bool {
        matches!(
            self,
            CollectionResolvedKind::Folder
                | CollectionResolvedKind::Zip
                | CollectionResolvedKind::Pdf
                | CollectionResolvedKind::ConvertibleArchive
        )
    }
}

#[cfg(test)]
#[path = "collection_sibling_navigation_tests.rs"]
mod sibling_navigation_tests;

#[cfg(test)]
mod depth_slideshow_tests;

#[cfg(all(test, windows))]
#[path = "collection_archive_dialog_1046_tests.rs"]
mod archive_dialog_1046_tests;

#[cfg(all(test, windows))]
#[path = "collection_pdf_navigation_1067_tests.rs"]
mod pdf_navigation_1067_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{AppTestEnvForTest, setup_app_for_test};
    use crate::grid_item::GridItem;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    #[cfg(windows)]
    mod whole_hydration_tests {
        include!("collection_whole_hydration_tests.rs");
    }

    mod scroll_landing_tests {
        include!("../ui_fullscreen/in_page_scroll/collection_scroll_tests.rs");
    }

    #[test]
    fn boundary_advance_1023_collection_only_current_candidate_exhaustion_starts_outer_move() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for outcome in [
            "empty_candidates",
            "exhausted",
            "invalid_target",
            "worker_error",
            "stale",
            "stale_authority",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let page = temp.path().join("page.png");
            image::RgbImage::new(1, 1).save(&page).unwrap();
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            let created = recv(client.create_collection("boundary".into()).unwrap());
            let added = recv(
                client
                    .add_batch(
                        created.collection_id(),
                        created.revision(),
                        vec![
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &page,
                                CollectionResolvedKind::Image,
                            )
                            .unwrap(),
                        ],
                    )
                    .unwrap(),
            );
            let prepared = prepare_snapshot(&added.snapshot);
            app.top_level_grid_view.begin(
                TopLevelGridSurface::Collection(CollectionGridIdentity {
                    collection_id: prepared.collection_id,
                }),
                None,
            );
            app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
            app.fullscreen_idx = Some(0);
            app.settings.fullscreen_manual_nav_advance_folder = true;
            let mut request = manual_navigation_request(&mut app, 0);
            let target_kind = request.action.target_kind();
            if outcome == "empty_candidates" {
                app.spawn_collection_navigation_preflight(
                    &egui::Context::default(),
                    request,
                    client.subscribe().unwrap(),
                    Arc::clone(&prepared),
                    target_kind,
                );
            } else {
                let (sender, receiver) = std::sync::mpsc::channel();
                match outcome {
                    "exhausted" => sender.send(Ok(None)).unwrap(),
                    "stale" => {
                        request.origin.items_generation += 1;
                        sender.send(Ok(None)).unwrap();
                    }
                    "stale_authority" => {
                        let mut navigation = app.capture_main_list_navigation(
                            crate::app::MainHistoryOperation::Restore { route: None },
                            crate::app::MainListSourceProof::Row,
                        );
                        navigation.source_items_generation += 1;
                        assert!(!app.main_list_navigation_is_current(&navigation));
                        assert!(app.collection_navigation_request_is_current(&request));
                        request.navigation = Some(navigation);
                        sender.send(Ok(None)).unwrap();
                    }
                    "invalid_target" => {
                        let mut target =
                            prepared_target(&prepared.entries[0], CollectionResolvedKind::Image);
                        target.entry_id = CollectionEntryId::new();
                        sender
                            .send(Ok(Some(CollectionNavigationPreflightReady {
                                owner: crate::pdf_loader::LeasedEpubPath::try_new(page.clone())
                                    .unwrap(),
                                target,
                                payload: CollectionNavigationPreflightPayload::Media,
                                rejected: vec![],
                            })))
                            .unwrap();
                    }
                    "worker_error" => sender
                        .send(Err(CollectionPrepareError::Io("fixture".into())))
                        .unwrap(),
                    _ => unreachable!(),
                }
                app.top_level_grid_view
                    .set_collection_navigation_pending(Some(
                        CollectionNavigationPending::Preflighting {
                            request,
                            watch: client.subscribe().unwrap(),
                            prepared: Arc::clone(&prepared),
                            target_kind,
                            cancel: Arc::new(crate::pdf_loader::NavigationPreflightCancel::new()),
                            receiver,
                        },
                    ));
                app.poll_collection_navigation(&egui::Context::default());
            }
            if matches!(outcome, "empty_candidates" | "exhausted") {
                assert!(
                    matches!(
                        app.top_level_grid_view
                            .collection_navigation_pending_for_test()
                            .and_then(CollectionNavigationPending::action),
                        Some(CollectionNavigationAction::OuterFullscreen {
                            forward: true,
                            queued_steps: 0,
                            ..
                        })
                    ),
                    "{outcome} must start exactly one list-origin move after its own pending is taken"
                );
                assert!(app.fs_boundary_hint.is_none(), "{outcome}");
                assert!(
                    app.fs_nav_is_locked(),
                    "the new outer request owns its lock"
                );
                if outcome == "empty_candidates" {
                    let sequence = app.top_level_grid_view.collection_navigation_sequence();
                    let ctx = egui::Context::default();
                    app.handle_fs_navigation(
                        &ctx,
                        false,
                        false,
                        None,
                        None,
                        None,
                        crate::ui_fullscreen::FsPageNav::Delta(1),
                        None,
                        0,
                    );
                    assert_eq!(
                        app.top_level_grid_view.collection_navigation_sequence(),
                        sequence
                    );
                    assert!(matches!(
                        app.top_level_grid_view
                            .collection_navigation_pending_for_test()
                            .and_then(CollectionNavigationPending::action),
                        Some(CollectionNavigationAction::OuterFullscreen {
                            queued_steps: 0,
                            ..
                        })
                    ));
                    app.settings.fullscreen_manual_nav_advance_folder = false;
                    app.handle_fs_navigation(
                        &ctx,
                        false,
                        false,
                        None,
                        None,
                        None,
                        crate::ui_fullscreen::FsPageNav::Delta(1),
                        None,
                        0,
                    );
                    assert!(
                        matches!(
                            app.top_level_grid_view
                                .collection_navigation_pending_for_test()
                                .and_then(CollectionNavigationPending::action),
                            Some(CollectionNavigationAction::Manual { .. })
                        ),
                        "Stop preserves the existing page-input replacement of an outer move"
                    );
                }
            } else {
                assert!(
                    !app.top_level_grid_view.collection_navigation_pending(),
                    "{outcome}"
                );
                assert!(
                    matches!(
                        app.fs_boundary_hint,
                        Some(crate::ui_fullscreen::FsBoundaryHint::Edge { at_end: true, .. })
                    ),
                    "{outcome} preserves the existing non-exhaustion finish"
                );
                assert!(!app.fs_nav_is_locked(), "{outcome}");
            }
            app.cancel_collection_navigation_intent();
            app.shutdown_collection_runtime_for_exit();
        }
    }

    fn cancellation_slideshow_request(
        app: &App,
        context_id: crate::app::ViewerContextId,
    ) -> CollectionNavigationRequest {
        CollectionNavigationRequest {
            origin: CollectionNavigationOrigin {
                grid_source: CollectionNavigationGridSource::Root,
                context_id,
                collection_id: CollectionId::new(),
                surface_generation: app.top_level_grid_view.generation(),
                items_generation: app.items_generation,
                intent_sequence: app.top_level_grid_view.collection_navigation_sequence(),
                anchor: None,
            },
            action: CollectionNavigationAction::Slideshow {
                fs_idx: 0,
                end_action: app.settings.slideshow_end_action,
                outer: true,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        }
    }

    #[test]
    fn shuffled_collection_next_round_avoids_repeating_the_current_image() {
        use crate::slideshow_shuffle::{keyed_entries, next_round_keyed_with_order, rank_keyed};
        let items = (0..5)
            .map(|index| {
                crate::grid_item::GridItem::Image(PathBuf::from(format!("C:/fixture/{index}.jpg")))
            })
            .collect::<Vec<_>>();
        let keyed = keyed_entries(items.iter().enumerate());
        let seed = (0..1000)
            .find(|seed| rank_keyed(&keyed, *seed, None, None)[0] == 4)
            .unwrap();
        let (_, next) = next_round_keyed_with_order(&keyed, 10, seed, Some(keyed[4].1));
        assert_ne!(next[0], 4);
        assert_eq!(next.last(), Some(&4));
    }

    #[test]
    fn shuffled_collection_preflight_defers_actual_boundary_but_allows_single_survivor() {
        for single in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let items: Vec<_> = (0..3)
                .map(|idx| GridItem::Image(temp.path().join(format!("{idx}.jpg"))))
                .collect();
            let keyed = crate::slideshow_shuffle::keyed_entries(items.iter().enumerate());
            let seed = (0..1000)
                .find(|&seed| {
                    crate::slideshow_shuffle::rank_keyed(&keyed, seed, None, None) == vec![0, 1, 2]
                })
                .unwrap();
            let (round, order) = crate::slideshow_shuffle::next_round_keyed_with_order(
                &keyed,
                10,
                seed,
                Some(keyed[1].1),
            );
            assert!(round.last.is_none());
            let mut candidates: Vec<_> = order
                .iter()
                .map(|&idx| {
                    let path = temp.path().join(format!("{idx}.jpg"));
                    if idx == 1 || (!single && idx == 2) {
                        std::fs::write(&path, b"fixture").unwrap();
                    }
                    let mut candidate = candidate(path, CollectionResolvedKind::Image);
                    candidate.target.shuffle_round = Some(round);
                    candidate
                })
                .collect();
            let previous = candidates[1].target.entry_id;
            let expected = candidates[if single { 1 } else { 2 }].target.entry_id;
            let cancel = Arc::new(crate::pdf_loader::NavigationPreflightCancel::new());
            let worker = std::thread::spawn(move || {
                preflight_candidates(
                    std::mem::take(&mut candidates),
                    1,
                    true,
                    crate::folder_tree::FolderTreeOptions::default(),
                    false,
                    None,
                    &cancel,
                    CollectionId::new(),
                    1,
                    Some((keyed[1].1, previous)),
                )
            });
            let ready = worker.join().unwrap().unwrap().unwrap();
            assert_eq!(ready.target.entry_id, expected);
            assert!(ready.target.shuffle_round.unwrap().last.is_some());
        }
    }

    #[test]
    fn shuffled_collection_cache_reuses_rank_and_outer_promotion_keeps_display_cursor() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, prepared) = shuffled_collection_fixture(temp.path());
        let mut request = cancellation_slideshow_request(&app, app.projected_viewer_context_id());
        request.action = CollectionNavigationAction::Slideshow {
            fs_idx: 0,
            end_action: crate::settings::SlideshowEndAction::NextFolder,
            outer: false,
        };
        let kind = CollectionNavigationTargetKind::StillImage;
        let first = app
            .collection_navigation_shuffle(&prepared, &request, kind)
            .unwrap();
        let second = app
            .collection_navigation_shuffle(&prepared, &request, kind)
            .unwrap();
        assert!(Arc::ptr_eq(&first.order, &second.order));
        app.promote_collection_slideshow_to_outer(&mut request, &prepared);
        assert_eq!(
            request.origin.anchor.unwrap().primary.entry_id,
            prepared.entries.last().unwrap().entry_id
        );
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(!app.slideshow_playing);
        assert!(app.slideshow_shuffle.is_none());
        assert!(
            app.fs_nav_is_locked(),
            "the new outer request owns its holdover after playback retires"
        );
        assert!(request.slideshow_visible_entries.is_none());
        let holdover = app.fs_holdover_tex.as_deref().unwrap() as *const _;
        app.close_fullscreen_content();
        assert!(app.fs_nav_is_locked());
        assert_eq!(
            app.fs_holdover_tex.as_deref().unwrap() as *const _,
            holdover
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn shuffled_collection_outer_starts_after_last_visible_still() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("A.jpg");
        let folder = temp.path().join("Folder1");
        let b = temp.path().join("B.jpg");
        std::fs::create_dir_all(&folder).unwrap();
        for path in [&a, &b, &folder.join("page.jpg")] {
            image::RgbImage::new(1, 1).save(path).unwrap();
        }
        let (mut app, client) = start_ready_app(&temp.path().join("visible-outer.db"));
        app.active_quick_folder_slot = None;
        app.settings.detached_viewer_open_images_in_window = false;
        let created = recv(client.create_collection("visible outer".into()).unwrap());
        let registrations = [
            (&a, CollectionResolvedKind::Image),
            (&folder, CollectionResolvedKind::Folder),
            (&b, CollectionResolvedKind::Image),
        ]
        .into_iter()
        .map(|(path, kind)| {
            crate::collection_store::CollectionRegistration::from_trusted_path(path, kind).unwrap()
        })
        .collect();
        let added = recv(
            client
                .add_batch(created.collection_id(), created.revision(), registrations)
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let ctx = egui::Context::default();
        while !app.collection_catalog_contains(added.snapshot.collection_id()) {
            assert!(Instant::now() < deadline);
            app.poll_collection_ui(&ctx);
            std::thread::yield_now();
        }
        let prepared = prepare_snapshot(&added.snapshot);
        assert_eq!(
            prepared
                .entries
                .iter()
                .map(|entry| &entry.source_path)
                .collect::<Vec<_>>(),
            vec![&a, &folder, &b]
        );
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.settings.rating_filter = [false, false, false, false, false, true];
        for (idx, rating) in [(0, 5), (1, 5), (2, 1)] {
            app.rating_cache.insert(idx, rating);
        }
        app.rebuild_visible_indices();
        assert_eq!(app.visible_indices, vec![0, 1]);
        app.fullscreen_idx = Some(0);
        app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
        app.settings.slideshow_end_action = crate::settings::SlideshowEndAction::NextFolder;
        app.begin_slideshow_playback(0);
        let mut request = cancellation_slideshow_request(&app, app.projected_viewer_context_id());
        request.origin = app.collection_root_navigation_origin(0, false).unwrap();
        request.action = CollectionNavigationAction::Slideshow {
            fs_idx: 0,
            end_action: app.settings.slideshow_end_action,
            outer: false,
        };
        request.root_thumbnail_sources = Some(installed_navigation_sources(&app));
        app.spawn_collection_navigation_preflight(
            &ctx,
            request,
            client.subscribe().unwrap(),
            prepared,
            CollectionNavigationTargetKind::StillImage,
        );
        let (request, watch, prepared, ready) = receive_shuffle_worker(&mut app);
        let ready = ready.expect("the visible Folder1 must be preflighted after A");
        assert_eq!(ready.target.source_path, folder);
        app.commit_collection_navigation(&ctx, request, watch, prepared, ready);
        app.finish_physical_navigation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn shuffled_collection_manual_wait_prevents_automatic_stop() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, _) = shuffled_collection_fixture(temp.path());
        let ctx = egui::Context::default();
        let current = *app.viewer_sequence_order().last().unwrap();
        app.fullscreen_idx = Some(current);
        app.settings.slideshow_end_action = crate::settings::SlideshowEndAction::Stop;
        assert!(app.start_collection_manual_navigation(
            &ctx,
            current,
            -1,
            ManualMediaNavigationLanding::Fullscreen,
            false
        ));
        assert!(app.has_collection_manual_shuffle_navigation());
        let sequence = app.top_level_grid_view.collection_navigation_sequence();
        let seed = app.slideshow_shuffle.as_ref().unwrap().seed;
        app.slideshow_next_at = std::time::Instant::now() - Duration::from_secs(1);
        app.advance_slideshow(&ctx, current);
        assert!(app.slideshow_playing);
        assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, seed);
        assert_eq!(app.fullscreen_idx, Some(current));
        assert!(app.slideshow_next_at > std::time::Instant::now());
        assert_eq!(
            app.top_level_grid_view.collection_navigation_sequence(),
            sequence
        );
        assert!(app.has_collection_manual_shuffle_navigation());
        app.cancel_collection_navigation_intent();
        app.shutdown_collection_runtime_for_exit();
    }

    fn shuffled_collection_fixture(
        root: &Path,
    ) -> (
        AppTestEnvForTest,
        crate::collection_store::CollectionStoreClient,
        Arc<CollectionPreparedSnapshot>,
    ) {
        let (mut app, client) = start_ready_app(&root.join("shuffle.db"));
        app.active_quick_folder_slot = None;
        let created = recv(client.create_collection("shuffle workers".into()).unwrap());
        let registrations = (0..4)
            .map(|index| {
                let path = root.join(format!("{index}.jpg"));
                image::RgbImage::new(1, 1).save(&path).unwrap();
                crate::collection_store::CollectionRegistration::from_trusted_path(
                    &path,
                    CollectionResolvedKind::Image,
                )
                .unwrap()
            })
            .collect();
        let added = recv(
            client
                .add_batch(created.collection_id(), created.revision(), registrations)
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.collection_catalog_contains(added.snapshot.collection_id()) {
            assert!(Instant::now() < deadline);
            app.poll_collection_ui(&egui::Context::default());
            std::thread::yield_now();
        }
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .prepared()
            .unwrap()
            .clone();
        app.fullscreen_idx = Some(0);
        app.visible_indices = vec![0, 1, 2, 3];
        app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
        let start = app.fullscreen_idx.unwrap();
        app.begin_slideshow_playback(start);
        (app, client, prepared)
    }

    fn receive_shuffle_worker(
        app: &mut App,
    ) -> (
        CollectionNavigationRequest,
        CollectionRevisionWatch,
        Arc<CollectionPreparedSnapshot>,
        Option<CollectionNavigationPreflightReady>,
    ) {
        let pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap();
        let CollectionNavigationPending::Preflighting {
            request,
            watch,
            prepared,
            receiver,
            ..
        } = pending
        else {
            panic!("expected the real preflight worker");
        };
        let ready = receiver
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        (request, watch, prepared, ready)
    }

    #[test]
    fn shuffled_collection_visible_membership_matches_viewer_and_reinstalled_ids() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, _, prepared) = shuffled_collection_fixture(temp.path());
        app.visible_indices = vec![0, 2];
        app.refresh_slideshow_sequence();
        let mut request = cancellation_slideshow_request(&app, app.projected_viewer_context_id());
        request.origin = app.collection_root_navigation_origin(0, false).unwrap();
        let kind = CollectionNavigationTargetKind::StillImage;
        let first = app
            .collection_navigation_shuffle(&prepared, &request, kind)
            .unwrap();
        assert_eq!(first.order.as_ref(), app.viewer_sequence_order());
        let second = app
            .collection_navigation_shuffle(&prepared, &request, kind)
            .unwrap();
        assert!(Arc::ptr_eq(&first.order, &second.order));
        app.visible_indices = vec![0, 3];
        let filtered = app
            .collection_navigation_shuffle(&prepared, &request, kind)
            .unwrap();
        assert!(!Arc::ptr_eq(&first.order, &filtered.order));
        assert!(filtered.order.contains(&3));
        assert!(!filtered.order.contains(&2));
        let mut reinstalled = (*prepared).clone();
        reinstalled.entries = prepared
            .entries
            .iter()
            .rev()
            .cloned()
            .collect::<Vec<_>>()
            .into();
        let reinstalled = Arc::new(reinstalled);
        let remapped = app
            .collection_navigation_shuffle(&reinstalled, &request, kind)
            .unwrap();
        assert_eq!(
            filtered
                .order
                .iter()
                .map(|&i| prepared.entries[i].entry_id)
                .collect::<Vec<_>>(),
            remapped
                .order
                .iter()
                .map(|&i| reinstalled.entries[i].entry_id)
                .collect::<Vec<_>>()
        );
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .installed_items_generation = None;
        let unmounted = app
            .collection_navigation_shuffle(&prepared, &request, kind)
            .unwrap();
        assert_eq!(unmounted.order.len(), 4);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn shuffled_collection_stop_cancels_manual_repeats_in_every_phase() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for phase in ["requested", "preflighting", "continuation"] {
            let temp = tempfile::tempdir().unwrap();
            let (mut app, client, prepared) = shuffled_collection_fixture(temp.path());
            let ctx = egui::Context::default();
            let keyed = crate::slideshow_shuffle::keyed_entries(app.items.iter().enumerate());
            let first = app.slideshow_shuffle.as_ref().unwrap().first;
            app.slideshow_shuffle.as_mut().unwrap().seed = (0..1000)
                .find(|&seed| {
                    crate::slideshow_shuffle::rank_keyed(&keyed, seed, first, None)[1] != 1
                })
                .unwrap();
            app.items_generation += 1;
            app.top_level_grid_view
                .collection_session_mut()
                .unwrap()
                .installed_items_generation = Some(app.items_generation);
            app.refresh_slideshow_sequence();
            assert_ne!(app.viewer_sequence_order()[1], 1);
            let origin = app.collection_root_navigation_origin(0, false).unwrap();
            assert!(app.enqueue_collection_navigation(
                &ctx,
                origin.clone(),
                CollectionNavigationAction::Manual {
                    fs_idx: 0,
                    delta: 1,
                    queued_steps: 2,
                    display_unit_step: false,
                    landing: ManualMediaNavigationLanding::Fullscreen,
                    page_landing: None,
                    still_only: false,
                    wrap: false,
                }
            ));
            if phase == "preflighting" {
                let pending = app
                    .top_level_grid_view
                    .take_collection_navigation_pending()
                    .unwrap();
                let mut request = pending.request().unwrap().clone();
                request.root_thumbnail_sources = Some(installed_navigation_sources(&app));
                app.spawn_collection_navigation_preflight(
                    &ctx,
                    request,
                    client.subscribe().unwrap(),
                    Arc::clone(&prepared),
                    CollectionNavigationTargetKind::NavigableMedia,
                );
            } else if phase == "continuation" {
                app.top_level_grid_view
                    .set_collection_navigation_pending(Some(
                        CollectionNavigationPending::AwaitingManualContinuation {
                            steps: 2,
                            landing: ManualMediaNavigationLanding::Fullscreen,
                            page_landing: None,
                            display_unit_step: false,
                            still_only: false,
                            wrap: false,
                            stamp: CollectionNavigationContinuationStamp {
                                context_id: origin.context_id,
                                collection_id: origin.collection_id,
                                surface_generation: origin.surface_generation,
                                items_generation: origin.items_generation,
                                intent_sequence: origin.intent_sequence,
                                target_idx: 0,
                                target: origin.anchor.unwrap().primary,
                            },
                        },
                    ));
            }
            app.fs_nav_locked_gen = Some(app.items_generation);
            let sequence = app.top_level_grid_view.collection_navigation_sequence();
            app.stop_slideshow_by_user();
            assert!(!app.slideshow_playing, "{phase}");
            assert!(app.slideshow_shuffle.is_none(), "{phase}");
            assert!(
                !app.top_level_grid_view.collection_navigation_pending(),
                "{phase}"
            );
            assert!(
                app.fs_nav_is_locked(),
                "{phase}: unrelated folder hold is retained"
            );
            assert_ne!(
                app.top_level_grid_view.collection_navigation_sequence(),
                sequence,
                "{phase}"
            );
            app.poll_collection_navigation(&ctx);
            assert_eq!(app.fullscreen_idx, Some(0), "{phase}");
            // A new input after stopping resolves in the list order.
            let mut request = manual_navigation_request(&mut app, 0);
            request.root_thumbnail_sources = Some(installed_navigation_sources(&app));
            app.spawn_collection_navigation_preflight(
                &ctx,
                request,
                client.subscribe().unwrap(),
                Arc::clone(&prepared),
                CollectionNavigationTargetKind::NavigableMedia,
            );
            let (_, _, prepared, ready) = receive_shuffle_worker(&mut app);
            assert_eq!(
                ready.unwrap().target.entry_id,
                prepared.entries[1].entry_id,
                "{phase}"
            );
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    fn shuffled_collection_auto_preflight_rejects_changed_visible_population() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for phase in ["requested", "preflighting"] {
            let temp = tempfile::tempdir().unwrap();
            let (mut app, client, prepared) = shuffled_collection_fixture(temp.path());
            let ctx = egui::Context::default();
            let mut request =
                cancellation_slideshow_request(&app, app.projected_viewer_context_id());
            request.origin = app.collection_root_navigation_origin(0, false).unwrap();
            request.root_thumbnail_sources = Some(installed_navigation_sources(&app));
            request.action = CollectionNavigationAction::Slideshow {
                fs_idx: 0,
                end_action: crate::settings::SlideshowEndAction::LoopFolder,
                outer: false,
            };
            let seed = app.slideshow_shuffle.as_ref().unwrap().seed;
            let hidden = app.viewer_sequence_order()[1];
            if phase == "requested" {
                assert!(app.enqueue_collection_navigation(&ctx, request.origin, request.action));
            } else {
                app.spawn_collection_navigation_preflight(
                    &ctx,
                    request,
                    client.subscribe().unwrap(),
                    prepared,
                    CollectionNavigationTargetKind::StillImage,
                );
            }
            app.slideshow_next_at = std::time::Instant::now() - Duration::from_secs(1);
            app.visible_indices.retain(|&index| index != hidden);
            app.fs_nav_locked_gen = Some(app.items_generation);
            app.poll_collection_navigation(&ctx);
            assert!(
                app.slideshow_next_at > std::time::Instant::now(),
                "{phase}: next interval must be in the future"
            );
            app.poll_collection_navigation(&ctx);
            assert_eq!(app.fullscreen_idx, Some(0), "{phase}");
            assert!(
                app.slideshow_playing,
                "{phase}: wait for the next timer interval"
            );
            assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, seed);
            assert!(
                !app.top_level_grid_view.collection_navigation_pending(),
                "{phase}"
            );
            assert!(!app.fs_nav_is_locked(), "{phase}");
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    fn shuffled_collection_real_worker_skips_rejected_ids_and_adopts_only_on_landing() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for all_missing in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let (mut app, client, prepared) = shuffled_collection_fixture(temp.path());
            app.visible_indices = vec![0, 2, 3]; // Entry 1 must never reach either round.
            app.refresh_slideshow_sequence();
            let current = app.viewer_sequence_order()[1];
            let remaining = app.viewer_sequence_order()[2];
            app.fullscreen_idx = Some(current);
            let make_unavailable = |idx: usize| {
                let path = &prepared.entries[idx].source_path;
                std::fs::rename(path, path.with_extension("unavailable")).unwrap();
            };
            make_unavailable(remaining);
            if all_missing {
                make_unavailable(current);
                make_unavailable(0);
            }
            let old_seed = app.slideshow_shuffle.as_ref().unwrap().seed;
            let mut request =
                cancellation_slideshow_request(&app, app.projected_viewer_context_id());
            request.origin = app
                .collection_root_navigation_origin(current, false)
                .unwrap();
            request.root_thumbnail_sources = Some(installed_navigation_sources(&app));
            request.action = CollectionNavigationAction::Slideshow {
                fs_idx: current,
                end_action: crate::settings::SlideshowEndAction::LoopFolder,
                outer: false,
            };
            app.spawn_collection_navigation_preflight(
                &egui::Context::default(),
                request,
                client.subscribe().unwrap(),
                Arc::clone(&prepared),
                CollectionNavigationTargetKind::StillImage,
            );
            if all_missing {
                app.fs_nav_locked_gen = Some(app.items_generation);
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                while app.top_level_grid_view.collection_navigation_pending() {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "worker exhaustion did not finish"
                    );
                    app.poll_collection_navigation(&egui::Context::default());
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert!(!app.slideshow_playing);
                assert!(app.slideshow_shuffle.is_none());
                assert!(!app.fs_nav_is_locked());
            } else {
                let (request, watch, prepared, ready) = receive_shuffle_worker(&mut app);
                assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, old_seed);
                let ready = ready.unwrap();
                assert_ne!(ready.target.entry_id, prepared.entries[1].entry_id);
                assert_eq!(ready.rejected, vec![prepared.entries[remaining].entry_id]);
                let round = ready
                    .target
                    .shuffle_round
                    .expect("remaining current-round image is unreadable");
                let landed = prepared
                    .entries
                    .iter()
                    .position(|entry| entry.entry_id == ready.target.entry_id)
                    .unwrap();
                app.commit_collection_navigation(
                    &egui::Context::default(),
                    request,
                    watch,
                    prepared,
                    ready,
                );
                assert_eq!(app.fullscreen_idx, Some(landed));
                assert_eq!(app.slideshow_shuffle.as_ref().unwrap().seed, round.seed);
            }
            app.shutdown_collection_runtime_for_exit();
        }
    }

    fn transferred_archive_for_cancellation(
        app: &mut App,
        request: CollectionNavigationRequest,
    ) -> (
        Arc<AtomicBool>,
        std::sync::mpsc::Sender<crate::ui_dialogs::archive_convert::ArchiveConvertMsg>,
    ) {
        use crate::ui_dialogs::archive_convert::{
            ArchiveConvertCompletionPolicy, ArchiveConvertPhase, ArchiveConvertState,
        };
        let path = PathBuf::from("C:/fixture/collection-slideshow.7z");
        let source_key = crate::collection_store::CollectionRegistration::from_trusted_path(
            &path,
            CollectionResolvedKind::ConvertibleArchive,
        )
        .unwrap()
        .source_key()
        .clone();
        // Cancellation reads the completion's request/context, independent of
        // snapshot validity. Only a revision watch needs a disposable runtime.
        let temp = tempfile::tempdir().unwrap();
        let runtime = crate::collection_store::CollectionStoreRuntime::start_at(
            temp.path().join("cancellation-collection.db"),
        )
        .unwrap();
        assert!(matches!(
            runtime
                .recv_event_timeout_for_test(Duration::from_secs(3))
                .unwrap(),
            crate::collection_store::CollectionRuntimeEvent::Ready(_)
        ));
        let watch = runtime.client().subscribe().unwrap();
        let owner = PreparedCollectionPhysicalNavigation {
            root: Arc::new(CollectionPreparedSnapshot {
                collection_id: request.origin.collection_id,
                collection_revision: 1,
                collection_name: "cancellation".into(),
                order_mode: Default::default(),
                standard_sort: app.settings.sort_order,
                auto_aspect_eligible_total: 0,
                registered_total: 0,
                removable_missing: Arc::from([]),
                entries: Arc::from([]),
            }),
            request,
            watch,
            target: CollectionPreparedNavigationTarget {
                shuffle_round: None,
                entry_id: CollectionEntryId::new(),
                source_key,
                source_path: path.clone(),
                resolved_kind: CollectionResolvedKind::ConvertibleArchive,
            },
            presentation: PreparedCollectionPresentation::Continuing {
                restore_video_tile: false,
            },
        };
        runtime.shutdown_and_join();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        app.archive_convert = Some(Box::new(ArchiveConvertState {
            src_path: path.clone(),
            input_seq: 0,
            format: crate::archive_converter::ArchiveFormat::SevenZ,
            password: None,
            password_input: String::new(),
            phase: ArchiveConvertPhase::Scanning,
            cancel: cancel.clone(),
            rx,
            pending_nav: None,
            pending_direct_nav: None,
            allow_direct_read: false,
            completion: ArchiveConvertCompletionPolicy::CollectionNavigation(Box::new(owner)),
            restore_intent: crate::app::StartupListIntent::PageContinuation,
            pending_sibling_output: None,
            auto_fullscreen: true,
            deferred_fullscreen: None,
            suppress_confirm: true,
            suppress_confirm_next_time: false,
        }));
        (cancel, tx)
    }

    fn assert_transferred_archive_still_owned(
        app: &App,
        cancel: &Arc<AtomicBool>,
        context_id: crate::app::ViewerContextId,
    ) {
        use crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy;
        let state = app
            .archive_convert
            .as_ref()
            .expect("foreign archive owner survives");
        assert!(Arc::ptr_eq(&state.cancel, cancel));
        assert_eq!(state.completion.context(), context_id);
        assert!(!cancel.load(Ordering::Acquire));
        let ArchiveConvertCompletionPolicy::CollectionNavigation(owner) = &state.completion else {
            panic!("the same transferred completion owner must remain installed");
        };
        let request = &owner.request;
        assert_eq!(request.origin.context_id, context_id);
        assert!(request.is_slideshow());
    }

    #[test]
    #[cfg(windows)]
    fn collection_slideshow_cancel_preserves_foreign_transferred_archive_and_local_sequence() {
        let mut app = setup_app_for_test();
        let sibling = app.build_window_context_for_test(94_101, |_| {});
        let request = cancellation_slideshow_request(&app, sibling);
        let (cancel, tx) = transferred_archive_for_cancellation(&mut app, request);
        let sequence = app.top_level_grid_view.collection_navigation_sequence();
        app.cancel_collection_slideshow_navigation_intent();
        assert_eq!(
            app.top_level_grid_view.collection_navigation_sequence(),
            sequence
        );
        assert_transferred_archive_still_owned(&app, &cancel, sibling);
        // General cancellation has its own context-owned sequence, but still cannot take
        // the process-global archive receiver from a different viewer.
        app.cancel_collection_navigation_intent();
        assert_transferred_archive_still_owned(&app, &cancel, sibling);
        assert!(
            tx.send(
                crate::ui_dialogs::archive_convert::ArchiveConvertMsg::ScanDone(Ok(
                    crate::ui_dialogs::archive_convert::ArchiveScanOutcome::Rejected {
                        message: "foreign receiver remains live".into()
                    }
                ))
            )
            .is_ok()
        );
    }

    #[test]
    #[cfg(windows)]
    fn collection_slideshow_cancel_retires_local_pending_without_cancelling_foreign_archive() {
        let mut app = setup_app_for_test();
        let sibling = app.build_window_context_for_test(94_102, |_| {});
        let transferred = cancellation_slideshow_request(&app, sibling);
        let (cancel, _tx) = transferred_archive_for_cancellation(&mut app, transferred);
        let local = cancellation_slideshow_request(&app, app.collection_grid_context_id());
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(CollectionNavigationPending::RequestNeeded {
                request: local,
                watch: None,
            }));
        let sequence = app.top_level_grid_view.collection_navigation_sequence();
        app.cancel_collection_slideshow_navigation_intent();
        assert!(
            app.top_level_grid_view
                .take_collection_navigation_pending()
                .is_none()
        );
        assert_ne!(
            app.top_level_grid_view.collection_navigation_sequence(),
            sequence
        );
        assert_transferred_archive_still_owned(&app, &cancel, sibling);
    }

    #[test]
    fn slideshow_ring_stop_cancels_collection_navigation_intent() {
        let mut app = setup_app_for_test();
        app.items = vec![crate::grid_item::GridItem::Image(PathBuf::from(
            "C:/fixture/slideshow.png",
        ))];
        app.fullscreen_idx = Some(0);
        app.slideshow_playing = true;
        app.slideshow_anchor_idx = Some(0);
        let request = cancellation_slideshow_request(&app, app.collection_grid_context_id());
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(CollectionNavigationPending::RequestNeeded {
                request,
                watch: None,
            }));
        let sequence = app.top_level_grid_view.collection_navigation_sequence();
        app.apply_ring_action(
            &egui::Context::default(),
            crate::ring_shortcut::RingShortcutContext::ImageFullscreen,
            crate::ring_shortcut::RingActionId::ImageSlideshow,
            "test",
        )
        .navigation;
        assert!(!app.slideshow_playing);
        assert!(app.slideshow_anchor_idx.is_none());
        assert!(
            app.top_level_grid_view
                .take_collection_navigation_pending()
                .is_none()
        );
        assert_ne!(
            app.top_level_grid_view.collection_navigation_sequence(),
            sequence
        );
    }

    #[test]
    fn collection_slideshow_cancel_retires_same_context_archive_despite_stale_generation() {
        for slideshow_only in [false, true] {
            let mut app = setup_app_for_test();
            let mut request =
                cancellation_slideshow_request(&app, app.collection_grid_context_id());
            request.origin.items_generation = app.items_generation.wrapping_add(1);
            request.origin.surface_generation =
                app.top_level_grid_view.generation().wrapping_add(1);
            request.origin.intent_sequence = app
                .top_level_grid_view
                .collection_navigation_sequence()
                .wrapping_add(1);
            let (cancel, tx) = transferred_archive_for_cancellation(&mut app, request);
            if slideshow_only {
                app.cancel_collection_slideshow_navigation_intent();
            } else {
                app.cancel_collection_navigation_intent();
            }
            assert!(app.archive_convert.is_none());
            assert!(cancel.load(Ordering::Acquire));
            assert!(
                tx.send(
                    crate::ui_dialogs::archive_convert::ArchiveConvertMsg::ScanDone(Ok(
                        crate::ui_dialogs::archive_convert::ArchiveScanOutcome::Rejected {
                            message: "retired receiver".into()
                        }
                    ))
                )
                .is_err()
            );
        }
    }

    pub(super) fn write_single_page_zip(path: &std::path::Path, page: &str) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(page, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, b"page").unwrap();
        zip.finish().unwrap();
    }

    fn await_physical_preflight(
        pending: &mut PhysicalHistoryPreflight,
    ) -> PhysicalHistoryPreflightPayload {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match pending.poll() {
                PhysicalHistoryPreflightPoll::Pending => {
                    assert!(Instant::now() < deadline, "physical preflight timed out");
                    std::thread::sleep(Duration::from_millis(2));
                }
                PhysicalHistoryPreflightPoll::Ready(payload) => return payload,
                PhysicalHistoryPreflightPoll::Failed(error) => panic!("{error}"),
            }
        }
    }

    #[test]
    fn ready_collection_child_preflight_waits_for_listing_identity_or_surface_switch() {
        use crate::app::top_level_grid_view::{
            CollectionGridPhysicalRestore, CollectionGridRestore,
        };
        use crate::app::{
            CollectionHistoryIntent, CollectionHistoryPhase, FolderNavHistoryTarget,
            HistoryNavigationTransition,
        };

        for supersede in [false, true] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("source");
            std::fs::create_dir(&source).unwrap();
            std::fs::write(source.join("source.jpg"), b"source").unwrap();
            let child = temp.path().join("child.zip");
            write_single_page_zip(&child, "page.jpg");
            let (mut app, client) = start_ready_app(&temp.path().join("retained-child.db"));
            app.active_quick_folder_slot = None;
            let created = recv(client.create_collection("Retained child".into()).unwrap());
            let added = recv(
                client
                    .add_batch(
                        created.collection_id(),
                        created.revision(),
                        vec![
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &child,
                                CollectionResolvedKind::Zip,
                            )
                            .unwrap(),
                        ],
                    )
                    .unwrap(),
            );
            let ctx = egui::Context::default();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !app.collection_catalog_contains(added.snapshot.collection_id()) {
                assert!(
                    Instant::now() < deadline,
                    "collection catalog did not become ready"
                );
                app.poll_collection_ui(&ctx);
                std::thread::sleep(Duration::from_millis(2));
            }
            app.load_folder_and_finish_for_test(source.clone());
            app.finish_page_identity_preparation_for_test();
            let saved = CollectionGridPhysicalRestore {
                root: CollectionGridRestore {
                    identity: CollectionGridIdentity {
                        collection_id: added.snapshot.collection_id(),
                    },
                    revision_at_open: added.snapshot.revision(),
                    viewport_anchor: Some(CollectionGridViewportAnchor {
                        entry_id: added.snapshot.entries[0].id,
                        source_key: added.snapshot.entries[0].source_key.clone(),
                    }),
                    return_to: None,
                },
                root_source_path: child.clone(),
                visible_path: child.clone(),
            };
            let generation = app.items_generation;
            let source_items = app
                .items
                .iter()
                .map(crate::grid_item::GridItem::perf_key)
                .collect::<Vec<_>>();
            let history = app.folder_nav_history_snapshot();
            let facet = app.facet_navigation.clone();
            assert!(app.start_collection_history_transition(
                FolderNavHistoryTarget::CollectionPhysical(saved.clone()),
                CollectionHistoryIntent::Restore,
                None,
            ));
            let deadline = Instant::now() + Duration::from_secs(5);
            while !matches!(app.top_level_grid_view.history_navigation_transition(),
                Some(HistoryNavigationTransition::Collection(request))
                    if matches!(&request.phase, CollectionHistoryPhase::ChildPreflighting { .. }))
            {
                assert!(
                    Instant::now() < deadline,
                    "collection child did not reach native preflight"
                );
                app.poll_collection_history_transition(&ctx);
                std::thread::sleep(Duration::from_millis(2));
            }
            let Some(HistoryNavigationTransition::Collection(mut request)) =
                app.top_level_grid_view.take_history_navigation_transition()
            else {
                unreachable!()
            };
            let CollectionHistoryPhase::ChildPreflighting { preflight, .. } = &mut request.phase
            else {
                unreachable!()
            };
            let payload = await_physical_preflight(preflight);
            assert!(matches!(&payload, PhysicalHistoryPreflightPayload::Zip(_)));
            // Requeue the real worker result in the same request, so readiness is deterministic.
            *preflight = PhysicalHistoryPreflight::ready_for_test(payload);
            let cancel = Arc::clone(preflight.enumeration_cancel_for_test());
            let request_id = request.request_id;
            let navigation = request.navigation.clone();
            app.top_level_grid_view
                .set_history_navigation_transition(Some(HistoryNavigationTransition::Collection(
                    request,
                )));

            app.prepare_current_listing_page_identity_index(Default::default(), None);
            assert!(app.sidecar_restore_active());
            assert!(
                !app.sidecar_restore_list_adoption_blocked(),
                "the actual worker is IndexOnly"
            );
            for _ in 0..3 {
                app.poll_collection_history_transition(&ctx);
                let Some(HistoryNavigationTransition::Collection(request)) =
                    app.top_level_grid_view.history_navigation_transition()
                else {
                    panic!("busy index preparation lost the accepted collection request");
                };
                assert_eq!(request.request_id, request_id);
                assert_eq!(request.navigation, navigation);
                let CollectionHistoryPhase::ChildPreflighting { preflight, .. } = &request.phase
                else {
                    panic!("busy index preparation consumed the child result");
                };
                assert!(Arc::ptr_eq(
                    preflight.enumeration_cancel_for_test(),
                    &cancel
                ));
                assert!(!cancel.load(Ordering::Acquire));
                assert!(app.sidecar_restore_active());
                assert_eq!(app.current_folder.as_deref(), Some(source.as_path()));
                assert_eq!(app.items_generation, generation);
                assert_eq!(
                    app.items
                        .iter()
                        .map(crate::grid_item::GridItem::perf_key)
                        .collect::<Vec<_>>(),
                    source_items
                );
                assert_eq!(app.folder_nav_history_snapshot(), history);
                assert_eq!(app.facet_navigation, facet);
            }
            if supersede {
                app.retire_main_list_requests_for_surface_switch();
                assert!(cancel.load(Ordering::Acquire));
                assert!(
                    app.top_level_grid_view
                        .history_navigation_transition()
                        .is_none()
                );
            }
            app.finish_page_identity_preparation_for_test();
            app.poll_collection_history_transition(&ctx);
            app.finish_page_identity_preparation_for_test();
            assert!(
                app.top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
            );
            if supersede {
                assert_eq!(app.current_folder.as_deref(), Some(source.as_path()));
                assert_eq!(app.items_generation, generation);
                assert_eq!(app.folder_nav_history_snapshot(), history);
                assert_eq!(app.facet_navigation, facet);
            } else {
                assert_eq!(app.current_folder.as_deref(), Some(child.as_path()));
                assert_eq!(app.items_generation, generation.wrapping_add(1));
                assert!(
                    matches!(app.items.as_slice(), [crate::grid_item::GridItem::ZipImage { zip_path, entry_name }]
                    if zip_path == &child && entry_name == "page.jpg")
                );
                assert_eq!(
                    app.folder_nav_current_target(),
                    Some(FolderNavHistoryTarget::CollectionPhysical(saved))
                );
            }
            let settled_generation = app.items_generation;
            let settled_history = app.folder_nav_history_snapshot();
            app.poll_collection_history_transition(&ctx);
            assert_eq!(app.items_generation, settled_generation);
            assert_eq!(app.folder_nav_history_snapshot(), settled_history);
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    fn ready_direct_classifier_waits_for_listing_identity_or_surface_switch() {
        use crate::app::{
            ClassifiedOpenContinuation, OpenAdmission, OpenPathKind, OpenRequestOwner,
            StartupListIntent,
        };

        for supersede in [false, true] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let mut app = setup_app_for_test();
            app.active_quick_folder_slot = None;
            let source = app.tmp.path().join("source");
            let target = app.tmp.path().join("next.epub");
            for folder in [&source, &target] {
                std::fs::create_dir(folder).unwrap();
            }
            std::fs::write(source.join("source.jpg"), b"source").unwrap();
            std::fs::write(target.join("target.jpg"), b"target").unwrap();
            app.load_folder_and_finish_for_test(source.clone());
            app.finish_page_identity_preparation_for_test();
            let generation = app.items_generation;
            let source_items = app
                .items
                .iter()
                .map(crate::grid_item::GridItem::perf_key)
                .collect::<Vec<_>>();
            let history = app.folder_nav_history_snapshot();
            let facet = app.facet_navigation.clone();
            assert!(matches!(
                app.start_open_path_classification(
                    target.clone(),
                    ClassifiedOpenContinuation::DirectNavigation {
                        restore_intent: StartupListIntent::ExplicitList,
                        pre_scan: None,
                        owner: OpenRequestOwner::Navigation,
                        pane_epub_restore: None,
                    }
                ),
                OpenAdmission::Accepted
            ));
            let mut candidate = app
                .top_level_grid_view
                .take_open_path_classification()
                .unwrap();
            let result = candidate
                .rx
                .recv_timeout(Duration::from_secs(5))
                .expect("real classifier worker must reply")
                .expect("directory classification succeeds");
            assert_eq!(result.kind, OpenPathKind::Directory);
            assert!(result.folder_scan.is_some());
            let (tx, rx) = std::sync::mpsc::channel();
            assert!(tx.send(Ok(result)).is_ok());
            candidate.rx = rx;
            let request_id = candidate.request_id;
            let cancel = Arc::clone(&candidate.cancel);
            let navigation = candidate
                .navigation
                .clone()
                .expect("direct classification owns navigation");
            app.top_level_grid_view
                .set_open_path_classification(Some(candidate));

            app.prepare_current_listing_page_identity_index(Default::default(), None);
            assert!(app.sidecar_restore_active());
            assert!(
                !app.sidecar_restore_list_adoption_blocked(),
                "the actual worker is IndexOnly"
            );
            let ctx = egui::Context::default();
            for _ in 0..3 {
                app.poll_open_path_classification(&ctx);
                let candidate = app
                    .top_level_grid_view
                    .open_path_classification()
                    .expect("busy index preparation must retain the queued classifier result");
                assert_eq!(candidate.request_id, request_id);
                assert!(Arc::ptr_eq(&candidate.cancel, &cancel));
                assert!(!cancel.load(Ordering::Acquire));
                assert_eq!(candidate.navigation.as_ref(), Some(&navigation));
                assert!(matches!(
                    candidate.continuation.as_deref(),
                    Some(ClassifiedOpenContinuation::DirectNavigation {
                        pre_scan: None,
                        owner: OpenRequestOwner::Navigation,
                        restore_intent: StartupListIntent::ExplicitList,
                        pane_epub_restore: None,
                    })
                ));
                assert!(app.sidecar_restore_active());
                assert_eq!(app.current_folder.as_deref(), Some(source.as_path()));
                assert_eq!(app.items_generation, generation);
                assert_eq!(
                    app.items
                        .iter()
                        .map(crate::grid_item::GridItem::perf_key)
                        .collect::<Vec<_>>(),
                    source_items
                );
                assert_eq!(app.folder_nav_history_snapshot(), history);
                assert_eq!(app.facet_navigation, facet);
            }
            if supersede {
                app.retire_main_list_requests_for_surface_switch();
                assert!(cancel.load(Ordering::Acquire));
                assert!(app.top_level_grid_view.open_path_classification().is_none());
            }
            app.finish_page_identity_preparation_for_test();
            app.poll_open_path_classification(&ctx);
            app.finish_page_identity_preparation_for_test();
            assert!(app.top_level_grid_view.open_path_classification().is_none());
            if supersede {
                assert_eq!(app.current_folder.as_deref(), Some(source.as_path()));
                assert_eq!(app.items_generation, generation);
                assert_eq!(app.folder_nav_history_snapshot(), history);
                assert_eq!(app.facet_navigation, facet);
            } else {
                assert_eq!(app.current_folder.as_deref(), Some(target.as_path()));
                assert_eq!(app.items_generation, generation.wrapping_add(1));
                assert!(
                    matches!(app.items.as_slice(), [crate::grid_item::GridItem::Image(path)]
                    if path == &target.join("target.jpg"))
                );
                assert_eq!(
                    app.folder_nav_back_stack.len(),
                    history.back_stack.len() + 1
                );
                assert!(
                    matches!(app.folder_history_back_target(), Some(crate::app::FolderNavHistoryTarget::Path(path))
                    if path == &source)
                );
            }
            let settled_generation = app.items_generation;
            let settled_history = app.folder_nav_history_snapshot();
            app.poll_open_path_classification(&ctx);
            assert_eq!(app.items_generation, settled_generation);
            assert_eq!(app.folder_nav_history_snapshot(), settled_history);
        }
    }

    #[test]
    #[cfg(windows)]
    fn section1339_collection_history_prune_rejects_fullscreen_move_and_releases_only_its_owner() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("source.jpg");
        let next = temp.path().join("next-book");
        std::fs::write(&image, b"source").unwrap();
        std::fs::create_dir(&next).unwrap();
        std::fs::write(next.join("page.jpg"), b"next").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("pruned-fullscreen.db"));
        app.active_quick_folder_slot = None;
        let created = recv(
            client
                .create_collection("source collection".into())
                .unwrap(),
        );
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &image,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &next,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let unrelated = recv(
            client
                .create_collection("history-only collection".into())
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.collection_catalog_contains(prepared.collection_id)
            || !app.collection_catalog_contains(unrelated.collection_id())
        {
            assert!(
                Instant::now() < deadline,
                "created collections must reach the native catalogue"
            );
            app.poll_collection_ui(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.adopt_main_facet_route(super::super::FacetRoute::root(
            super::super::FacetScope::Collection {
                id: prepared.collection_id.to_string(),
                entry: None,
            },
        ));
        app.settings.facet_filter.exts.insert("jpg".into());
        app.folder_nav_back_stack.push(
            super::super::FolderNavHistoryTarget::Collection(
                super::super::top_level_grid_view::CollectionGridRestore {
                    identity: CollectionGridIdentity {
                        collection_id: unrelated.collection_id(),
                    },
                    revision_at_open: unrelated.revision(),
                    viewport_anchor: None,
                    return_to: None,
                },
            )
            .into(),
        );
        let sibling = app.push_window_context_for_test(&ctx, 133902, |owner| {
            owner.fs_nav_locked_gen = Some(owner.items_generation);
            owner.fs_holdover_tex = Some(Box::new(super::super::FsHoldover::FolderNavigation(
                None,
                crate::app::FsFolderNavigationOrigin::Ordinary,
            )));
        });
        let sibling_before = app
            .with_viewer_context(sibling, |owner| {
                (
                    owner.items_generation,
                    owner.fs_nav_locked_gen,
                    owner.fs_holdover_tex.is_some(),
                )
            })
            .unwrap();
        let pixels = egui::ColorImage::new([2, 1], vec![egui::Color32::WHITE; 2]);
        let tex = ctx.load_texture(
            "collection-prune-source",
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
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        let source_items = app.items.clone();
        let source_folder = app.current_folder.clone();
        let source_generation = app.items_generation;
        let source_facet = app.facet_navigation.clone();
        let source_filter = app.settings.facet_filter.clone();
        assert!(app.start_collection_outer_fullscreen_navigation(&ctx, 0, true, false, false));
        assert!(app.fs_nav_is_locked());
        assert!(app.fs_holdover_tex.is_some());
        let deadline = Instant::now() + Duration::from_secs(5);
        let (request, watch, prepared, target_kind, cancel, ready) = loop {
            assert!(
                Instant::now() < deadline,
                "fullscreen move must reach its real preflight worker"
            );
            let pending = app
                .top_level_grid_view
                .take_collection_navigation_pending()
                .expect("unadopted fullscreen request retains its native owner");
            if let CollectionNavigationPending::Preflighting {
                request,
                watch,
                prepared,
                target_kind,
                cancel,
                receiver,
            } = pending
            {
                let ready = receiver
                    .recv_timeout(Duration::from_secs(5))
                    .expect("physical preflight worker reply")
                    .expect("physical preflight succeeds")
                    .expect("the next folder is a real eligible container");
                assert_eq!(ready.target.source_path, next);
                assert!(matches!(
                    ready.payload,
                    CollectionNavigationPreflightPayload::Folder(_)
                ));
                break (request, watch, prepared, target_kind, cancel, ready);
            }
            app.top_level_grid_view
                .set_collection_navigation_pending(Some(pending));
            app.poll_collection_navigation(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        };
        assert!(app.collection_navigation_request_is_current(&request));
        assert!(app.main_list_navigation_is_current(request.navigation.as_ref().unwrap()));
        recv(
            client
                .delete_collection(unrelated.collection_id(), unrelated.revision())
                .unwrap(),
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.collection_catalog_contains(unrelated.collection_id()) {
            assert!(
                Instant::now() < deadline,
                "delete notice must prune the real history owner"
            );
            app.poll_collection_ui(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            app.folder_nav_back_stack.is_empty(),
            "real catalogue deletion prunes Back"
        );
        assert!(
            app.collection_navigation_request_is_current(&request),
            "the source Collection remains the same native surface owner"
        );
        assert!(
            !app.main_list_navigation_is_current(request.navigation.as_ref().unwrap()),
            "history prune invalidates only the captured cursor baseline"
        );
        assert!(app.fs_nav_is_locked());
        let (sender, receiver) = std::sync::mpsc::channel();
        sender.send(Ok(Some(ready))).unwrap();
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(CollectionNavigationPending::Preflighting {
                request,
                watch,
                prepared,
                target_kind,
                cancel,
                receiver,
            }));
        app.poll_collection_navigation(&ctx);
        assert!(!app.top_level_grid_view.collection_navigation_pending());
        assert!(
            !app.fs_nav_is_locked(),
            "rejected adoption terminates its fullscreen navigation"
        );
        assert!(
            app.fs_holdover_tex.is_none(),
            "the rejected request releases its display holdover"
        );
        assert!(
            matches!(
                app.fs_boundary_hint,
                Some(crate::ui_fullscreen::FsBoundaryHint::NoImageFolder { forward: true, .. })
            ),
            "the request follows the existing terminal notification"
        );
        assert_eq!(app.items, source_items);
        assert_eq!(app.current_folder, source_folder);
        assert_eq!(app.items_generation, source_generation);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(app.facet_navigation, source_facet);
        assert_eq!(app.settings.facet_filter, source_filter);
        assert!(app.folder_nav_back_stack.is_empty());
        assert_eq!(
            app.with_viewer_context(sibling, |owner| (
                owner.items_generation,
                owner.fs_nav_locked_gen,
                owner.fs_holdover_tex.is_some(),
            ))
            .unwrap(),
            sibling_before,
            "main rejection does not release a parked sibling's lock"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn section1339_collection_outer_zip_adopts_facet_before_hydration_without_history() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book.zip");
        write_single_page_zip(&book, "page.jpg");
        let (mut app, client) = start_ready_app(&temp.path().join("outer-facet.db"));
        app.active_quick_folder_slot = None;
        let created = recv(client.create_collection("outer facet".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &book,
                            CollectionResolvedKind::Zip,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let catalog_deadline = Instant::now() + Duration::from_secs(5);
        while !app.collection_catalog_contains(added.snapshot.collection_id()) {
            assert!(
                Instant::now() < catalog_deadline,
                "catalog must admit the source identity"
            );
            app.poll_collection_ui(&egui::Context::default());
            std::thread::sleep(Duration::from_millis(2));
        }
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.selected = None;
        let root_scope = super::super::FacetScope::Collection {
            id: prepared.collection_id.to_string(),
            entry: None,
        };
        let root_route = super::super::FacetRoute::root(root_scope);
        app.adopt_main_facet_route(root_route.clone());
        app.settings.facet_filter.exts.insert("zip".into());
        let history = app.folder_nav_history_snapshot();
        #[cfg(all(windows, feature = "test-script"))]
        let before_loads = app.test_script_folder_load_requests;
        let ctx = egui::Context::default();
        assert!(app.start_collection_outer_grid_navigation(&ctx, true));
        assert!(
            app.facet_filter_active(),
            "unadopted worker leaves the root filter live"
        );
        app.items_generation += 1; // Native OuterGrid allows a newly installed row refresh.
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .installed_items_generation = Some(app.items_generation);
        let pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .expect("the native actor request must remain pending before its first poll");
        assert!(
            app.collection_navigation_request_is_current(pending.request().unwrap()),
            "an installed row refresh preserves the native OuterGrid owner"
        );
        assert!(pending.request().unwrap().navigation.is_some());
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(pending));
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.top_level_grid_view.collection_navigation_pending() {
            assert!(Instant::now() < deadline, "outer ZIP request did not adopt");
            app.poll_collection_navigation(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        #[cfg(all(windows, feature = "test-script"))]
        {
            assert_eq!(app.test_script_folder_load_requests, before_loads + 1);
            app.finish_page_identity_preparation_for_test();
            app.poll_collection_navigation(&ctx);
            assert_eq!(app.test_script_folder_load_requests, before_loads + 1);
        }
        assert_eq!(app.current_folder.as_ref(), Some(&book));
        assert!(app.items.iter().any(|item| matches!(item, crate::grid_item::GridItem::ZipImage { entry_name, .. } if entry_name == "page.jpg")));
        assert!(!app.facet_filter_active());
        assert_eq!(app.facet_navigation.saved_frame_count(), 1);
        assert_eq!(app.facet_navigation.route().0.first(), root_route.0.first());
        assert_eq!(
            app.folder_nav_history_snapshot(),
            history,
            "outer continuation keeps the folder cursor unchanged"
        );
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::PhysicalSource { .. }
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(all(windows, feature = "test-script"))]
    #[test]
    fn test_script_counts_prepared_collection_outer_owner_before_install_once() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book.zip");
        write_single_page_zip(&book, "page.jpg");
        let (mut app, client) = start_ready_app(&temp.path().join("outer-count.db"));
        app.active_quick_folder_slot = None;
        let created = recv(client.create_collection("outer count".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &book,
                            CollectionResolvedKind::Zip,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.collection_catalog_contains(added.snapshot.collection_id()) {
            assert!(Instant::now() < deadline);
            app.poll_collection_ui(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        let root = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: root.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(root, None);
        app.selected = None;
        assert!(app.start_collection_outer_grid_navigation(&ctx, true));
        let (mut request, root, ready) = loop {
            assert!(
                Instant::now() < deadline,
                "outer request must reach preflight"
            );
            let pending = app
                .top_level_grid_view
                .take_collection_navigation_pending()
                .unwrap();
            if let CollectionNavigationPending::Preflighting {
                request,
                prepared,
                receiver,
                ..
            } = pending
            {
                let ready = receiver
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .unwrap()
                    .unwrap();
                break (request, prepared, ready);
            }
            app.top_level_grid_view
                .set_collection_navigation_pending(Some(pending));
            app.poll_collection_navigation(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        };
        assert!(request.navigation.is_some());
        let CollectionNavigationPreflightPayload::Zip(zip) = ready.payload else {
            panic!("the real registered ZIP must yield its prepared listing");
        };
        let before_loads = app.test_script_folder_load_requests;
        let before_generation = app.items_generation;
        let before_items = app.items.clone();
        let prepared = app
            .prepare_collection_outer_physical_adoption(
                &mut request,
                &root,
                &ready.target,
                PhysicalHistoryPreflightPayload::Zip(zip),
                None,
                super::super::StartupListIntent::ExplicitList,
            )
            .expect("the current physical owner is accepted");
        assert_eq!(app.test_script_folder_load_requests, before_loads + 1);
        assert_eq!(app.items_generation, before_generation);
        assert_eq!(
            app.items, before_items,
            "admission has not installed the listing"
        );
        app.install_collection_outer_physical_adoption(
            &mut request,
            root,
            &ready.target,
            prepared,
            super::super::StartupListIntent::ExplicitList,
            None,
        );
        app.finish_page_identity_preparation_for_test();
        app.poll_collection_navigation(&ctx);
        assert_eq!(app.current_folder.as_ref(), Some(&book));
        assert!(app.items_generation > before_generation);
        assert_eq!(app.test_script_folder_load_requests, before_loads + 1);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn physical_zip_preflight_uses_cached_backing_and_falls_back_on_bad_cache() {
        let app = setup_app_for_test();
        let source = app.tmp.path().join("nested.zip");
        let cached = app.tmp.path().join("nested-cached.zip");
        write_single_page_zip(&source, "original.jpg");
        write_single_page_zip(&cached, "converted.jpg");
        let metadata = std::fs::metadata(&source).unwrap();
        app.archive_cache_db
            .as_ref()
            .expect("archive cache DB")
            .record(
                &source,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                crate::archive_converter::ArchiveFormat::Zip,
                &cached,
                std::fs::metadata(&cached).unwrap().len() as i64,
                1,
                false,
            )
            .unwrap();

        let mut pending = app
            .start_physical_history_preflight(source.clone(), Some(CollectionResolvedKind::Zip))
            .unwrap();
        assert!(matches!(
            await_physical_preflight(&mut pending),
            PhysicalHistoryPreflightPayload::ZipCached { backing_path, .. }
                if backing_path == cached
        ));

        std::fs::write(&cached, b"invalid cached ZIP").unwrap();
        let mut pending = app
            .start_physical_history_preflight(source, Some(CollectionResolvedKind::Zip))
            .unwrap();
        assert!(matches!(
            await_physical_preflight(&mut pending),
            PhysicalHistoryPreflightPayload::Zip(_)
        ));
    }

    #[test]
    fn physical_history_preflight_classifies_uppercase_extensions() {
        assert!(matches!(
            super::physical_history_file_kind("ZIP"),
            Some(CollectionResolvedKind::Zip)
        ));
        assert!(matches!(
            super::physical_history_file_kind("PDF"),
            Some(CollectionResolvedKind::Pdf)
        ));
        assert!(matches!(
            super::physical_history_file_kind("EPUB"),
            Some(CollectionResolvedKind::Pdf)
        ));
    }

    #[test]
    fn epub_preflight_keeps_not_converted_typed_and_directory_named_epub_is_a_folder() {
        let app = setup_app_for_test();
        let source = app.tmp.path().join("book.epub");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&source).unwrap());
        writer
            .start_file(
                "mimetype",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
        std::io::Write::write_all(&mut writer, b"application/epub+zip").unwrap();
        writer
            .start_file(
                "META-INF/container.xml",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        std::io::Write::write_all(&mut writer, b"<container/>").unwrap();
        writer.finish().unwrap();
        let _failure = crate::pdf_loader::fail_epub_for_test(
            &source,
            crate::pdf_loader::PdfReadError::NotConverted,
        );
        let mut pending = app.start_physical_history_preflight(source, None).unwrap();
        assert!(matches!(
            await_physical_preflight(&mut pending),
            PhysicalHistoryPreflightPayload::PdfOpenFailure(
                super::super::PdfOpenFailure::NotConverted
            )
        ));

        let directory = app.tmp.path().join("directory.epub");
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("page.jpg"), b"image").unwrap();
        let mut pending = app
            .start_physical_history_preflight(directory, Some(CollectionResolvedKind::Pdf))
            .unwrap();
        assert!(matches!(
            await_physical_preflight(&mut pending),
            PhysicalHistoryPreflightPayload::Folder(_)
        ));
    }

    #[test]
    fn history_child_preflight_accepts_an_empty_folder_without_visible_mutation() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("empty");
        std::fs::create_dir(&folder).unwrap();
        let app = setup_app_for_test();
        let surface = app.top_level_grid_view.surface().clone();
        let target = super::super::collection_grid::CollectionHistoryChildTarget {
            root: super::super::top_level_grid_view::CollectionGridRestore {
                identity: CollectionGridIdentity {
                    collection_id: CollectionId::new(),
                },
                revision_at_open: 1,
                viewport_anchor: None,
                return_to: None,
            },
            root_source_path: folder.clone(),
            visible_path: folder,
            kind: CollectionResolvedKind::Folder,
        };
        let mut pending = app
            .start_collection_history_child_preflight(&target)
            .expect("start offscreen preflight");
        loop {
            match pending.poll() {
                CollectionHistoryChildPreflightPoll::Pending => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                CollectionHistoryChildPreflightPoll::Ready(
                    CollectionHistoryChildPreflightPayload::Folder(_),
                ) => break,
                CollectionHistoryChildPreflightPoll::Ready(_) => panic!("wrong child payload"),
                CollectionHistoryChildPreflightPoll::Failed(message) => panic!("{message}"),
            }
        }
        assert_eq!(app.top_level_grid_view.surface(), &surface);
    }

    #[test]
    fn audit_collection_navigation_readers_with_foreign_writers() {
        crate::page_edit_write_epoch::with_foreign_scoped_writers(|| {
            navigation_reuses_exact_presentation_without_full_prepare_and_pin_mutation_invalidates_it();
            external_page_write_prevents_retained_collection_navigation_reuse();
            external_edit_during_preflight_restarts_navigation_instead_of_ending_it();
            auto_aspect_physical_child_carries_reusable_thumbnail_payload_back_to_root();
            navigation_root_reuses_only_when_thumbnail_sources_are_identical();
        });
    }

    pub(super) fn recv<T>(
        receiver: crossbeam_channel::Receiver<Result<T, CollectionStoreError>>,
    ) -> T {
        receiver
            .recv_timeout(Duration::from_secs(3))
            .expect("collection actor reply")
            .expect("collection actor operation")
    }

    pub(super) fn navigation_test_lease() -> crate::collection_store::CollectionReadLease {
        crate::collection_store::CollectionReadLease::new(
            crate::collection_store::CollectionReadScope::app_global("navigation-test"),
            Instant::now(),
            "admission",
        )
    }

    pub(super) fn start_ready_app(
        db_path: &std::path::Path,
    ) -> (
        AppTestEnvForTest,
        crate::collection_store::CollectionStoreClient,
    ) {
        let runtime =
            crate::collection_store::CollectionStoreRuntime::start_at(db_path.to_path_buf())
                .expect("collection runtime");
        let client = runtime.client();
        let mut app = setup_app_for_test();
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

    pub(super) fn prepare_snapshot(
        snapshot: &CollectionSnapshot,
    ) -> Arc<CollectionPreparedSnapshot> {
        Arc::new(
            crate::collection_store::prepare_collection_snapshot(
                snapshot,
                &crate::settings::Settings::default().grid_display_order,
                &AtomicBool::new(false),
                |_, _| {},
            )
            .unwrap(),
        )
    }

    pub(super) fn prepared_thumbnail_sources(
        sources: CollectionGridThumbnailSources,
    ) -> CollectionGridPreparedThumbnailDelivery {
        super::super::collection_grid::prepare_collection_grid_thumbnail_sources(
            sources,
            &AtomicBool::new(false),
        )
        .unwrap()
    }

    pub(super) fn navigation_sources(
        app: &App,
        prepared: &CollectionPreparedSnapshot,
        sources: CollectionGridPreparedThumbnailDelivery,
    ) -> Arc<CollectionGridNavigationSources> {
        Arc::new(CollectionGridNavigationSources::new(
            app.collection_grid_prepare_reuse_key(
                prepared.collection_id,
                prepared.collection_revision,
            ),
            app.page_edit_revision,
            sources.presentation,
            Some(sources.live),
            super::super::collection_grid::prepare_collection_page_identity_index(
                prepared,
                app.settings.file_type_visibility.clone(),
            ),
        ))
    }

    #[test]
    fn navigation_reuses_exact_presentation_without_full_prepare_and_pin_mutation_invalidates_it() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.mp3");
        let second = temp.path().join("second.mp3");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        app.video_pin_db =
            Some(crate::video_pins::VideoPinDb::open_at(&temp.path().join("pins.db")).unwrap());
        let created = recv(client.create_collection("reuse".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &first,
                            CollectionResolvedKind::Audio,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &second,
                            CollectionResolvedKind::Audio,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        let reuse_key = app.collection_grid_prepare_reuse_key(
            prepared.collection_id,
            prepared.collection_revision,
        );
        let page_edit_revision = app.page_edit_revision;
        let mut retained_edits = super::super::page_edit_snapshot::PageEditSnapshot::default();
        retained_edits.stamp = Some(crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample());
        let page_identity_index =
            super::super::collection_grid::prepare_collection_page_identity_index(
                &prepared,
                app.settings.file_type_visibility.clone(),
            );
        app.apply_collection_grid_prepared_install(
            CollectionGridPreparedInstall {
                page_identity_index,
                page_edits: None,
                retained_page_edits: Some(Arc::new(retained_edits)),
                page_edit_revision,
                prepared: (*prepared).clone(),
                thumbnail_sources: prepared_thumbnail_sources(
                    CollectionGridThumbnailSources::default(),
                ),
                auto_aspect_lookup: None,
                reuse_key,
            },
            None,
        );
        let installed = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::installed_presentation)
            .unwrap()
            .clone();
        let request = manual_navigation_request(&mut app, 0);
        app.spawn_collection_navigation_prepare(
            &egui::Context::default(),
            request,
            client.subscribe().unwrap(),
            added.snapshot.clone(),
        );
        assert!(
            matches!(app.top_level_grid_view.collection_navigation_pending_for_test(),
            Some(CollectionNavigationPending::Preflighting { prepared: reused, .. }) if Arc::ptr_eq(reused, &installed.prepared)),
            "same revision uses the already classified listing and thumbnail payload; no full stat/sidecar/pin pass is started"
        );
        let delivery_deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let delivered = matches!(
                app.top_level_grid_view.collection_navigation_pending_for_test(),
                Some(CollectionNavigationPending::Preflighting { request, .. })
                    if request
                        .root_thumbnail_sources
                        .as_ref()
                        .is_some_and(|owner| !owner.needs_live_delivery())
            );
            if delivered {
                break;
            }
            assert!(
                Instant::now() < delivery_deadline,
                "warm preflight worker did not publish the live thumbnail map"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        app.cancel_collection_navigation_intent();

        let mut mismatches = Vec::new();
        let mut collection_id = installed.reuse_key.clone();
        collection_id.order.collection_id = CollectionId::new();
        mismatches.push(("collection id", collection_id));
        let mut revision = installed.reuse_key.clone();
        revision.order.revision = revision.order.revision.wrapping_add(1);
        mismatches.push(("revision", revision));
        let mut display_order = installed.reuse_key.clone();
        display_order.order.display_order = crate::settings::GridDisplayOrder::from_rows([
            vec![
                crate::settings::GridItemDisplayKind::Image,
                crate::settings::GridItemDisplayKind::VideoAudio,
                crate::settings::GridItemDisplayKind::Folder,
                crate::settings::GridItemDisplayKind::Archive,
            ],
            vec![],
            vec![],
            vec![],
        ]);
        mismatches.push(("display order", display_order));
        let mut sidecar = installed.reuse_key.clone();
        sidecar.sidecar_scan_fingerprint ^= 1;
        mismatches.push(("sidecar fingerprint", sidecar));
        let mut skip_video = installed.reuse_key.clone();
        skip_video.skip_image_if_video_exists = !skip_video.skip_image_if_video_exists;
        mismatches.push(("skip-image policy", skip_video));
        let mut sidecar_video = installed.reuse_key.clone();
        sidecar_video.video_thumb_use_sidecar_image = !sidecar_video.video_thumb_use_sidecar_image;
        mismatches.push(("video-sidecar policy", sidecar_video));
        let mut pin_stamp = installed.reuse_key.clone();
        pin_stamp.pin_stamp = None;
        assert_ne!(
            pin_stamp, installed.reuse_key,
            "test requires a live pin DB stamp"
        );
        mismatches.push(("pin stamp", pin_stamp));
        let mut folder_pin_stamp = installed.reuse_key.clone();
        folder_pin_stamp.folder_pin_stamp = None;
        assert_ne!(folder_pin_stamp, installed.reuse_key);
        mismatches.push(("folder pin stamp", folder_pin_stamp));
        let mut folder_depth = installed.reuse_key.clone();
        folder_depth.folder_thumb_depth += 1;
        mismatches.push(("folder thumb depth", folder_depth));
        let mut folder_sort = installed.reuse_key.clone();
        folder_sort.folder_thumb_sort = crate::settings::SortOrder::DateDesc;
        assert_ne!(folder_sort, installed.reuse_key);
        mismatches.push(("folder thumb sort", folder_sort));
        let mut folder_layout = installed.reuse_key.clone();
        folder_layout.folder_thumb_layout = crate::settings::FolderThumbLayout::Grid4;
        assert_ne!(folder_layout, installed.reuse_key);
        mismatches.push(("folder thumb layout", folder_layout));
        let mut thumbnail_source_epoch = installed.reuse_key.clone();
        thumbnail_source_epoch.thumbnail_source_epoch = thumbnail_source_epoch
            .thumbnail_source_epoch
            .wrapping_add(1);
        mismatches.push(("metadata-import thumbnail epoch", thumbnail_source_epoch));

        for (label, reuse_key) in mismatches {
            app.top_level_grid_view
                .collection_session_mut()
                .unwrap()
                .load = CollectionGridLoadState::Ready(Arc::new(
                super::super::top_level_grid_view::CollectionGridInstalledPresentation::new(
                    Arc::clone(&installed.prepared),
                    installed.sources.clone(),
                    reuse_key,
                    Arc::clone(&installed.page_identity_index),
                ),
            ));
            let request = manual_navigation_request(&mut app, 0);
            app.spawn_collection_navigation_prepare(
                &egui::Context::default(),
                request,
                client.subscribe().unwrap(),
                added.snapshot.clone(),
            );
            assert!(
                matches!(
                    app.top_level_grid_view
                        .collection_navigation_pending_for_test(),
                    Some(CollectionNavigationPending::Preparing { .. })
                ),
                "{label} mismatch must start a full prepare"
            );
            app.cancel_collection_navigation_intent();
        }

        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Ready(Arc::new(
            super::super::top_level_grid_view::CollectionGridInstalledPresentation::new(
                Arc::clone(&installed.prepared),
                CollectionGridPresentationSources::Oversized(installed.sources.identity()),
                installed.reuse_key.clone(),
                Arc::clone(&installed.page_identity_index),
            ),
        ));
        let request = manual_navigation_request(&mut app, 0);
        app.spawn_collection_navigation_prepare(
            &egui::Context::default(),
            request,
            client.subscribe().unwrap(),
            added.snapshot.clone(),
        );
        assert!(
            matches!(
                app.top_level_grid_view
                    .collection_navigation_pending_for_test(),
                Some(CollectionNavigationPending::Preparing { .. })
            ),
            "an oversized presentation retains identity only and must start a full prepare"
        );
        app.cancel_collection_navigation_intent();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .load = CollectionGridLoadState::Ready(Arc::clone(&installed));

        app.video_pin_db
            .as_ref()
            .unwrap()
            .set_pin(&first, 1.0, b"webp")
            .unwrap();
        let request = manual_navigation_request(&mut app, 0);
        app.spawn_collection_navigation_prepare(
            &egui::Context::default(),
            request,
            client.subscribe().unwrap(),
            added.snapshot,
        );
        assert!(
            matches!(
                app.top_level_grid_view
                    .collection_navigation_pending_for_test(),
                Some(CollectionNavigationPending::Preparing { .. })
            ),
            "a successful app pin edit forces full preparation even with the same actor revision"
        );
        app.cancel_collection_navigation_intent();
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn external_page_write_prevents_retained_collection_navigation_reuse() {
        use crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy;
        // The same adoptable payload must succeed before testing stale-owner refusal.
        for external_edit in [false, true] {
            let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let first = temp.path().join("first.png");
            let second = temp.path().join("second.7z");
            image::RgbImage::new(1, 1).save(&first).unwrap();
            std::fs::write(&second, b"second").unwrap();
            let backing = temp.path().join("converted.zip");
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&backing).unwrap());
            zip.start_file("adopted.png", zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zip, &std::fs::read(&first).unwrap()).unwrap();
            zip.finish().unwrap();
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            let enumeration = crate::zip_loader::PreparedZipEnumeration::prepare(
                backing.clone(),
                crate::zip_loader::enumerate_image_entries_detailed(&backing).unwrap(),
                app.settings.file_type_visibility.clone(),
            );
            assert_eq!(enumeration.entries.len(), 1);
            let created = recv(client.create_collection("edit-stamp".into()).unwrap());
            let added = recv(
                client
                    .add_batch(
                        created.collection_id(),
                        created.revision(),
                        [&first, &second]
                            .into_iter()
                            .enumerate()
                            .map(|(index, path)| {
                                crate::collection_store::CollectionRegistration::from_trusted_path(
                                    path,
                                    if index == 0 {
                                        CollectionResolvedKind::Image
                                    } else {
                                        CollectionResolvedKind::ConvertibleArchive
                                    },
                                )
                                .unwrap()
                            })
                            .collect(),
                    )
                    .unwrap(),
            );
            let prepared = prepare_snapshot(&added.snapshot);
            app.top_level_grid_view.begin(
                TopLevelGridSurface::Collection(CollectionGridIdentity {
                    collection_id: prepared.collection_id,
                }),
                None,
            );
            let mut edit_snapshot = super::super::page_edit_snapshot::PageEditSnapshot::default();
            edit_snapshot.stamp = Some(crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample());
            let reuse_key = app.collection_grid_prepare_reuse_key(
                prepared.collection_id,
                prepared.collection_revision,
            );
            let page_edit_revision = app.page_edit_revision;
            let page_identity_index =
                super::super::collection_grid::prepare_collection_page_identity_index(
                    &prepared,
                    app.settings.file_type_visibility.clone(),
                );
            app.apply_collection_grid_prepared_install(
                CollectionGridPreparedInstall {
                    page_identity_index,
                    page_edits: None,
                    retained_page_edits: Some(Arc::new(edit_snapshot)),
                    page_edit_revision,
                    prepared: (*prepared).clone(),
                    thumbnail_sources: prepared_thumbnail_sources(
                        CollectionGridThumbnailSources::default(),
                    ),
                    auto_aspect_lookup: None,
                    reuse_key,
                },
                None,
            );
            let installed = app
                .top_level_grid_view
                .collection_session()
                .and_then(CollectionGridSession::installed_presentation)
                .unwrap()
                .clone();
            app.fullscreen_idx = Some(0);
            let mut in_flight = manual_navigation_request(&mut app, 0);
            in_flight.origin.intent_sequence = app
                .top_level_grid_view
                .advance_collection_navigation_sequence();
            let mut sources = CollectionGridNavigationSources::new(
                installed.reuse_key.clone(),
                app.page_edit_revision,
                installed.sources.clone(),
                None,
                Arc::clone(&installed.page_identity_index),
            );
            sources.retained_edit_snapshot = installed.page_edit_snapshot.clone();
            in_flight.root_thumbnail_sources = Some(Arc::new(sources));
            let target = prepared_target(
                &prepared.entries[1],
                CollectionResolvedKind::ConvertibleArchive,
            );
            let completion = ArchiveConvertCompletionPolicy::CollectionNavigation(Box::new(
                PreparedCollectionPhysicalNavigation {
                    request: in_flight,
                    watch: client.subscribe().unwrap(),
                    root: Arc::clone(&installed.prepared),
                    target,
                    presentation: PreparedCollectionPresentation::Continuing {
                        restore_video_tile: false,
                    },
                },
            ));
            let ArchiveConvertCompletionPolicy::CollectionNavigation(owner) = completion else {
                unreachable!();
            };
            assert!(owner.is_current(&app));
            assert!(owner.root_install_ready());
            let rows = app.items.clone();
            let generation = app.items_generation;
            if external_edit {
                let key = crate::adjustment_db::normalize_path(&second);
                app.mask_db
                    .as_ref()
                    .unwrap()
                    .set(&key, &[true], &[], 1, 1)
                    .unwrap();
                assert!(
                    !owner.is_current(&app),
                    "an external edit invalidates the retained completion before adoption"
                );
                assert!(
                    !owner
                        .request
                        .root_thumbnail_sources
                        .as_ref()
                        .unwrap()
                        .page_edit_stamp_is_current()
                );
            }
            app.adopt_collection_archive_navigation(
                owner,
                backing.clone(),
                PhysicalHistoryPreflightPayload::Zip(enumeration),
                &egui::Context::default(),
            );
            if external_edit {
                assert_eq!(app.items, rows);
                assert_eq!(app.items_generation, generation);
                assert!(
                    Arc::ptr_eq(
                        app.top_level_grid_view
                            .collection_session()
                            .and_then(CollectionGridSession::installed_presentation)
                            .unwrap(),
                        &installed,
                    ),
                    "a stale completion cannot publish a replacement root presentation"
                );
            } else {
                assert_ne!(
                    app.items, rows,
                    "the unedited control must adopt the ZIP page"
                );
                assert_ne!(app.items_generation, generation);
                assert_eq!(app.current_folder.as_ref(), Some(&backing));
                assert!(matches!(
                    app.items.as_slice(),
                    [crate::grid_item::GridItem::ZipImage { zip_path, entry_name, .. }]
                        if zip_path == &backing && entry_name == "adopted.png"
                ));
            }
            app.cancel_collection_navigation_intent();
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    fn external_edit_during_preflight_restarts_navigation_instead_of_ending_it() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.jpg");
        let second = temp.path().join("second.jpg");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("preflight-edit".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    [&first, &second]
                        .into_iter()
                        .map(|path| {
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                path,
                                CollectionResolvedKind::Image,
                            )
                            .unwrap()
                        })
                        .collect(),
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        let mut edit_snapshot = super::super::page_edit_snapshot::PageEditSnapshot::default();
        edit_snapshot.stamp = Some(crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample());
        let reuse_key = app.collection_grid_prepare_reuse_key(
            prepared.collection_id,
            prepared.collection_revision,
        );
        let page_edit_revision = app.page_edit_revision;
        let page_identity_index =
            super::super::collection_grid::prepare_collection_page_identity_index(
                &prepared,
                app.settings.file_type_visibility.clone(),
            );
        app.apply_collection_grid_prepared_install(
            CollectionGridPreparedInstall {
                page_identity_index,
                page_edits: None,
                retained_page_edits: Some(Arc::new(edit_snapshot)),
                page_edit_revision,
                prepared: (*prepared).clone(),
                thumbnail_sources: prepared_thumbnail_sources(
                    CollectionGridThumbnailSources::default(),
                ),
                auto_aspect_lookup: None,
                reuse_key,
            },
            None,
        );
        let installed = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::installed_presentation)
            .unwrap()
            .clone();
        app.fullscreen_idx = Some(0);
        let mut request = manual_navigation_request(&mut app, 0);
        request.origin.intent_sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let mut sources = CollectionGridNavigationSources::new(
            installed.reuse_key.clone(),
            app.page_edit_revision,
            installed.sources.clone(),
            None,
            Arc::clone(&installed.page_identity_index),
        );
        sources.retained_edit_snapshot = installed.page_edit_snapshot.clone();
        request.root_thumbnail_sources = Some(Arc::new(sources));
        let target_kind = request.action.target_kind();
        let target = prepared_target(&prepared.entries[1], CollectionResolvedKind::Image);
        let (sender, receiver) = std::sync::mpsc::channel();
        sender
            .send(Ok(Some(CollectionNavigationPreflightReady {
                owner: crate::pdf_loader::LeasedEpubPath::try_new(target.source_path.clone())
                    .unwrap(),
                target,
                payload: CollectionNavigationPreflightPayload::Media,
                rejected: Vec::new(),
            })))
            .unwrap();
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(CollectionNavigationPending::Preflighting {
                request,
                watch: client.subscribe().unwrap(),
                prepared,
                target_kind,
                cancel: Arc::new(crate::pdf_loader::NavigationPreflightCancel::new()),
                receiver,
            }));
        let key = crate::adjustment_db::normalize_path(&second);
        app.mask_db
            .as_ref()
            .unwrap()
            .set(&key, &[true], &[], 1, 1)
            .unwrap();
        app.poll_collection_navigation(&egui::Context::default());
        assert!(
            app.top_level_grid_view.collection_navigation_pending(),
            "a stale retained edit must restart the navigation, not end its intent"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn auto_aspect_physical_child_carries_reusable_thumbnail_payload_back_to_root() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("book");
        let next_folder = temp.path().join("next");
        let video = temp.path().join("movie.mp4");
        let sidecar = temp.path().join("movie.jpg");
        std::fs::create_dir(&folder).unwrap();
        std::fs::create_dir(&next_folder).unwrap();
        std::fs::write(folder.join("page.jpg"), b"page").unwrap();
        std::fs::write(&video, b"movie").unwrap();
        std::fs::write(&sidecar, b"sidecar").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("sources".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &folder,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &next_folder,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &video,
                            CollectionResolvedKind::Video,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        let pin_blobs = Arc::new(std::collections::HashMap::from([(
            video.clone(),
            vec![1, 2, 3, 4],
        )]));
        let seed_key = "retained-folder#pin:video".to_owned();
        let mut seed_webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut seed_webp)
            .encode(&[0, 255, 0, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        let seeds = Arc::new(vec![(
            super::super::smart_folder::PreparedVideoFolderPinSeed {
                cache_key: seed_key.clone(),
                video_path: video.clone(),
                mtime: 7,
                file_size: 8,
            },
            Some(seed_webp.clone()),
        )]);
        let folder_pins = std::collections::HashMap::from([(
            "retained-container".into(),
            crate::folder_thumb_pins::FolderPinSource::PdfPage {
                pdf_rel: String::new(),
                page: 3,
            },
        )]);
        let folder_pins: std::collections::HashMap<String, crate::folder_thumb_pins::FolderPin> =
            folder_pins
                .into_iter()
                .map(|(key, source)| (key, source.into()))
                .collect();
        let sources = prepared_thumbnail_sources(CollectionGridThumbnailSources {
            cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::for_identity(None),
            folder_pin_map: folder_pins.clone(),
            video_folder_pin_seeds: Arc::clone(&seeds),
            video_sidecars: std::collections::HashMap::from([(
                "video-key".into(),
                sidecar.clone(),
            )]),
            video_pin_blobs: Arc::clone(&pin_blobs),
        });
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        let reuse_key = app.collection_grid_prepare_reuse_key(
            prepared.collection_id,
            prepared.collection_revision,
        );
        let page_edit_revision = app.page_edit_revision;
        let mut retained_edits = super::super::page_edit_snapshot::PageEditSnapshot::default();
        retained_edits.stamp = Some(crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample());
        let page_identity_index =
            super::super::collection_grid::prepare_collection_page_identity_index(
                &prepared,
                app.settings.file_type_visibility.clone(),
            );
        app.apply_collection_grid_prepared_install(
            CollectionGridPreparedInstall {
                page_identity_index,
                page_edits: None,
                retained_page_edits: Some(Arc::new(retained_edits)),
                page_edit_revision,
                prepared: (*prepared).clone(),
                thumbnail_sources: sources,
                auto_aspect_lookup: None,
                reuse_key,
            },
            None,
        );
        app.selected = Some(0);
        let installed = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::installed_presentation)
            .unwrap()
            .clone();
        let retained = installed.sources.retained().unwrap().clone();
        assert!(Arc::ptr_eq(&retained.payload.video_pin_blobs, &pin_blobs));
        let mut origin = app.collection_outer_navigation_origin(None).unwrap();
        origin.intent_sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let request = CollectionNavigationRequest {
            origin,
            action: CollectionNavigationAction::OuterGrid {
                forward: true,
                queued_steps: 0,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: Some(installed_navigation_sources(&app)),
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
        let target = prepared_target(&prepared.entries[0], CollectionResolvedKind::Folder);
        let mut owner = PreparedCollectionPhysicalNavigation {
            request,
            watch: client.subscribe().unwrap(),
            root: Arc::clone(&installed.prepared),
            target,
            presentation: PreparedCollectionPresentation::Continuing {
                restore_video_tile: false,
            },
        };
        assert!(owner.is_current(&app));
        assert!(owner.root_install_ready());
        assert!(owner.install(&mut app, None));
        app.current_folder = Some(folder);
        let child_presentation = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::installed_presentation)
            .unwrap()
            .clone();
        assert!(Arc::ptr_eq(
            &child_presentation.prepared,
            &installed.prepared
        ));
        assert_eq!(
            child_presentation.page_edit_revision,
            app.page_edit_revision
        );
        assert!(child_presentation.page_edit_snapshot.is_some());
        assert!(Arc::ptr_eq(
            &child_presentation
                .sources
                .retained()
                .unwrap()
                .payload
                .video_pin_blobs,
            &pin_blobs,
        ));
        let mut return_origin = app.collection_outer_navigation_origin(None).unwrap();
        return_origin.intent_sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let return_request = CollectionNavigationRequest {
            origin: return_origin,
            action: CollectionNavigationAction::OuterGrid {
                forward: true,
                queued_steps: 0,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
        app.spawn_collection_navigation_prepare(
            &egui::Context::default(),
            return_request.clone(),
            client.subscribe().unwrap(),
            added.snapshot,
        );
        assert!(matches!(
            app.top_level_grid_view.collection_navigation_pending_for_test(),
            Some(CollectionNavigationPending::Preflighting { prepared: reused, .. })
                if Arc::ptr_eq(reused, &installed.prepared)
        ));
        app.cancel_collection_navigation_intent();
        let mut return_request = return_request;
        let returned_live_sources = child_presentation
            .sources
            .retained()
            .unwrap()
            .payload
            .clone();
        return_request.root_thumbnail_sources =
            Some(Arc::new(CollectionGridNavigationSources::new(
                child_presentation.reuse_key.clone(),
                app.page_edit_revision,
                CollectionGridPresentationSources::Retained(
                    child_presentation.sources.retained().unwrap().clone(),
                ),
                Some(
                    super::super::collection_grid::prepare_collection_grid_live_thumbnail_sources(
                        returned_live_sources,
                        &AtomicBool::new(false),
                    )
                    .unwrap(),
                ),
                Arc::clone(&child_presentation.page_identity_index),
            )));
        let target = prepared_target(&prepared.entries[1], CollectionResolvedKind::Folder);
        app.auto_aspect.generation_started_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(2));
        let input = std::time::Instant::now();
        app.last_input_at = Some(input);
        assert!(
            app.install_collection_navigation_root(
                &mut return_request,
                Arc::clone(&installed.prepared),
                &target,
                false,
                |_, _| {}
            )
            .is_some()
        );
        assert!(
            app.auto_aspect.generation_started_at.unwrap() >= input,
            "returning from a physical child must carry Navigation into the root reset"
        );
        assert_eq!(app.video_thumb_overrides.get("video-key"), Some(&sidecar));
        assert_eq!(app.folder_pin_map, folder_pins);
        assert_eq!(
            app.current_color_cache_map
                .as_ref()
                .unwrap()
                .read()
                .unwrap()[&seed_key]
                .jpeg_data,
            seed_webp
        );
        assert_eq!(
            app.current_color_cache_map
                .as_ref()
                .unwrap()
                .read()
                .unwrap()[&seed_key]
                .folder_provenance,
            Some(crate::catalog::FolderThumbProvenance::Seeded)
        );
        let root_presentation = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::installed_presentation)
            .unwrap();
        assert!(Arc::ptr_eq(
            &root_presentation
                .sources
                .retained()
                .unwrap()
                .payload
                .video_pin_blobs,
            &pin_blobs,
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn pin_blob_retention_budget_is_bounded_without_truncating_installed_payload() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        use super::super::top_level_grid_view::{
            MAX_RETAINED_COLLECTION_PIN_BLOB_BYTES, collection_pin_blob_sizes_fit_retention_budget,
        };
        assert!(collection_pin_blob_sizes_fit_retention_budget([
            MAX_RETAINED_COLLECTION_PIN_BLOB_BYTES
        ]));
        assert!(!collection_pin_blob_sizes_fit_retention_budget([
            MAX_RETAINED_COLLECTION_PIN_BLOB_BYTES,
            1
        ]));
        assert!(!collection_pin_blob_sizes_fit_retention_budget([
            usize::MAX,
            1
        ]));

        let complete_blobs = Arc::new(std::collections::HashMap::from([(
            PathBuf::from("oversized.mp4"),
            vec![7; MAX_RETAINED_COLLECTION_PIN_BLOB_BYTES + 1],
        )]));
        let delivery = prepared_thumbnail_sources(CollectionGridThumbnailSources {
            cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::for_identity(None),
            folder_pin_map: Default::default(),
            video_folder_pin_seeds: Default::default(),
            video_sidecars: std::collections::HashMap::new(),
            video_pin_blobs: Arc::clone(&complete_blobs),
        });
        assert!(matches!(
            delivery.presentation,
            CollectionGridPresentationSources::Oversized(_)
        ));
        assert!(Arc::ptr_eq(
            &delivery.live.sources.video_pin_blobs,
            &complete_blobs
        ));
        assert_eq!(
            delivery
                .live
                .sources
                .video_pin_blobs
                .get(&PathBuf::from("oversized.mp4"))
                .map(Vec::len),
            Some(MAX_RETAINED_COLLECTION_PIN_BLOB_BYTES + 1)
        );
    }

    fn installed_navigation_sources(app: &App) -> Arc<CollectionGridNavigationSources> {
        let installed = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::installed_presentation)
            .cloned()
            .unwrap();
        let mut owner = CollectionGridNavigationSources::new(
            installed.reuse_key.clone(),
            app.page_edit_revision,
            installed.sources.clone(),
            None,
            Arc::clone(&installed.page_identity_index),
        );
        owner.retained_edit_snapshot = installed.page_edit_snapshot.clone();
        Arc::new(owner)
    }

    #[cfg(windows)]
    #[test]
    fn activation_1149_manual_collection_missing_origin_discards_native_press() {
        use crate::app::NativeVideoSecondaryPress;
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let paths = [temp.path().join("a.mp4"), temp.path().join("b.mp4")];
        for path in &paths {
            std::fs::write(path, b"video fixture").unwrap();
        }
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("native discard".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    paths
                        .iter()
                        .map(|path| {
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                path,
                                CollectionResolvedKind::Video,
                            )
                            .unwrap()
                        })
                        .collect(),
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.fullscreen_idx = Some(0);
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(paths[0].clone());
        let _probe = player.install_native_ui_probe_for_test();
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        let mut request = manual_navigation_request(&mut app, 0);
        let mut latest = (*prepared).clone();
        latest.collection_revision += 1;
        latest.entries = prepared
            .entries
            .iter()
            .skip(1)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        let latest = Arc::new(latest);
        let target = prepared_target(&latest.entries[0], CollectionResolvedKind::Video);
        request.root_thumbnail_sources = Some(navigation_sources(
            &app,
            &latest,
            prepared_thumbnail_sources(Default::default()),
        ));
        app.native_video_secondary_press_start = NativeVideoSecondaryPress::Consumed;
        app.native_video_last_move_client = Some((12, 34));
        let landing = app
            .install_collection_navigation_root(&mut request, latest, &target, true, |_, _| {})
            .unwrap();
        assert!(landing.remapped_origin_idx.is_none());
        assert_eq!(
            app.native_video_secondary_press_start,
            NativeVideoSecondaryPress::Idle
        );
        assert!(app.native_video_last_move_client.is_none());
        app.shutdown_collection_runtime_for_exit();
    }

    fn manual_navigation_request(app: &mut App, origin_idx: usize) -> CollectionNavigationRequest {
        let root_thumbnail_sources = installed_navigation_sources(app);
        CollectionNavigationRequest {
            origin: app
                .collection_root_navigation_origin(origin_idx, false)
                .unwrap(),
            action: CollectionNavigationAction::Manual {
                fs_idx: origin_idx,
                delta: 1,
                queued_steps: 0,
                display_unit_step: false,
                landing: ManualMediaNavigationLanding::Fullscreen,
                page_landing: None,
                still_only: false,
                wrap: false,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: Some(root_thumbnail_sources),
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        }
    }

    #[test]
    fn visibility_missing_navigation_map_owner_refuses_before_replacing_surface() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let page = temp.path().join("page.jpg");
        image::RgbImage::new(1, 1).save(&page).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("root".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &page,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        let mut request = manual_navigation_request(&mut app, 0);
        request.root_thumbnail_sources = None;
        app.top_level_grid_view
            .replace_surface(TopLevelGridSurface::Folder);
        let items = app.items.clone();
        let generation = app.items_generation;
        let index = Arc::clone(&app.page_identity_index);
        let target = prepared_target(&prepared.entries[0], CollectionResolvedKind::Image);
        assert!(
            app.install_collection_navigation_root(
                &mut request,
                prepared,
                &target,
                false,
                |_, _| {
                    panic!("a rejected root must not retire its caller's viewer");
                }
            )
            .is_none()
        );
        assert!(matches!(
            app.top_level_grid_view.surface(),
            TopLevelGridSurface::Folder
        ));
        assert!(app.top_level_grid_view.collection_session().is_none());
        assert_eq!(app.items, items);
        assert_eq!(app.items_generation, generation);
        assert!(Arc::ptr_eq(&app.page_identity_index, &index));
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn section1078_main_collection_staged_archive_true_close_keeps_list_adoption() {
        use crate::ui_dialogs::archive_convert::{
            ArchiveConvertCompletionPolicy, ArchiveConvertMsg,
        };
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
                let temp = tempfile::tempdir().unwrap();
                let page = temp.path().join("source.png");
                image::RgbImage::new(2, 3).save(&page).unwrap();
                let archive = temp.path().join("target.7z");
                std::fs::write(&archive, b"controlled scan").unwrap();
                let backing = temp.path().join("prepared.zip");
                write_single_page_zip(&backing, "page.png");
                let (mut env, client) = start_ready_app(&temp.path().join("collection.db"));
                let app = &mut env.app;
                app.indexer_init.mark_unavailable_if_not_ready();
                app.settings.sidecar_backup_enabled = false;
                app.settings.tag_sidecar_backup_enabled = false;
                app.settings.auto_fullscreen_zip_pdf = false;
                app.settings.page_turn_animation_enabled = false;
                app.settings
                    .set_archive_file_handling(crate::settings::ArchiveFileHandling::Convert);
                let created = recv(client.create_collection("close staged".into()).unwrap());
                let added =
                    recv(
                        client
                            .add_batch(
                                created.collection_id(),
                                created.revision(),
                                vec![
                    crate::collection_store::CollectionRegistration::from_trusted_path(
                        &page, CollectionResolvedKind::Image,
                    ).unwrap(),
                    crate::collection_store::CollectionRegistration::from_trusted_path(
                        &archive, CollectionResolvedKind::ConvertibleArchive,
                    ).unwrap(),
                ],
                            )
                            .unwrap(),
                    );
                let ctx = egui::Context::default();
                let deadline = Instant::now() + Duration::from_secs(5);
                while !app.collection_catalog_contains(added.snapshot.collection_id()) {
                    assert!(Instant::now() < deadline);
                    app.poll_collection_ui(&ctx);
                    std::thread::yield_now();
                }
                let root = prepare_snapshot(&added.snapshot);
                app.top_level_grid_view.begin(
                    TopLevelGridSurface::Collection(CollectionGridIdentity {
                        collection_id: root.collection_id,
                    }),
                    None,
                );
                app.apply_collection_grid_prepared(Arc::clone(&root), None);
                app.finish_page_identity_preparation_for_test();
                app.fullscreen_idx = Some(0);
                app.selected = Some(0);
                crate::app::source_texture_test_support::seed(app, &ctx, 0);
                app.capture_fs_nav_holdover(0);
                app.fs_nav_locked_gen = Some(app.items_generation);
                let sibling = app.build_window_context_for_test(10793, |owner| {
                    owner.items = vec![GridItem::Image(page.clone())];
                    owner.selected = Some(0);
                    owner.fs_nav_locked_gen = Some(owner.items_generation);
                });
                let foreign_state = |owner: &mut App| {
                    (
                        owner.items.clone(),
                        owner.items_generation,
                        owner.selected,
                        owner.fullscreen_idx,
                        owner.fs_nav_locked_gen,
                    )
                };
                let sibling_before = app.with_window_context_for_test(sibling, foreign_state);
                let mut request = manual_navigation_request(app, 0);
                request.action = CollectionNavigationAction::OuterFullscreen {
                    fs_idx: 0,
                    forward: true,
                    resume_slideshow: true,
                    native_toast: false,
                    queued_steps: 2,
                };
                request.navigation = Some(app.capture_main_list_navigation(
                    crate::app::MainHistoryOperation::Restore { route: None },
                    crate::app::MainListSourceProof::Row,
                ));
                let source_proof = request.clone();
                let source_generation = app.items_generation;
                app.commit_collection_navigation(
                    &ctx,
                    request,
                    client.subscribe().unwrap(),
                    Arc::clone(&root),
                    CollectionNavigationPreflightReady {
                        target: prepared_target(
                            &root.entries[1],
                            CollectionResolvedKind::ConvertibleArchive,
                        ),
                        owner: crate::pdf_loader::LeasedEpubPath::try_new(archive.clone()).unwrap(),
                        payload: CollectionNavigationPreflightPayload::ConvertibleArchive(
                            crate::archive_converter::ArchiveImageSummary {
                                image_count: 1,
                                total_uncompressed_bytes: 1,
                                nested_archive_count: 0,
                            },
                        ),
                        rejected: Vec::new(),
                    },
                );
                let state = app.archive_convert.as_mut().unwrap();
                let ArchiveConvertCompletionPolicy::StagedHistory(context, id) = state.completion
                else {
                    panic!("main Collection retains staged history owner");
                };
                state.cancel.store(true, Ordering::Relaxed);
                let cancel = Arc::new(AtomicBool::new(false));
                state.cancel = Arc::clone(&cancel);
                let (tx, rx) = std::sync::mpsc::channel();
                state.rx = rx;
                state.phase = crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Converting {
                    progress: Arc::new(
                        crate::ui_dialogs::archive_convert::ArchiveConvertProgressShared::new(),
                    ),
                };
                app.close_fullscreen();
                assert!(app.fullscreen_idx.is_none(), "actual content teardown");
                assert!(!cancel.load(Ordering::Relaxed));
                let Some(crate::app::HistoryNavigationTransition::Physical(physical)) =
                    app.top_level_grid_view.history_navigation_transition()
                else {
                    panic!("physical adoption survives viewer close");
                };
                assert_eq!(physical.request_id, id);
                assert_eq!(physical.source_context, context);
                let crate::app::PhysicalHistoryIntent::CollectionNavigation { owner } =
                    &physical.intent
                else {
                    panic!("same typed Collection adoption owner");
                };
                // Navigation and the target lease moved at transfer; the original source
                // stamp and action must remain exact through the presentation close.
                assert_eq!(owner.request.origin, source_proof.origin);
                assert_eq!(owner.request.action, source_proof.action);
                assert_eq!(
                    owner.request.root_thumbnail_sources,
                    source_proof.root_thumbnail_sources
                );
                assert_eq!(owner.request.lease, source_proof.lease);
                assert!(owner.request.navigation.is_none());
                assert!(Arc::ptr_eq(&owner.root, &root));
                assert!(owner.is_current(app));
                assert!(app.physical_history_source_is_current(physical));
                assert!(!owner.reopens_fullscreen());
                assert!(!owner.resume_slideshow());
                assert!(owner.continuation().is_none());
                assert_eq!(app.items_generation, source_generation);
                assert!(!app.fs_nav_is_locked());
                tx.send(ArchiveConvertMsg::ConvertDone(Ok((
                    crate::archive_converter::ArchiveImageSummary {
                        image_count: 1,
                        total_uncompressed_bytes: 1,
                        nested_archive_count: 0,
                    },
                    backing,
                    1,
                ))))
                .unwrap();
                let deadline = Instant::now() + Duration::from_secs(5);
                while app.archive_convert.is_some()
                    || app
                        .top_level_grid_view
                        .history_navigation_transition()
                        .is_some()
                {
                    assert!(Instant::now() < deadline, "accepted archive list adoption");
                    app.service_archive_convert(&ctx);
                    app.poll_history_navigation_transition_for_test(&ctx);
                    std::thread::yield_now();
                }
                app.finish_page_identity_preparation_for_test();
                assert_eq!(app.effective_folder().as_ref(), Some(&archive));
                assert!(app.fullscreen_idx.is_none());
                assert!(!app.slideshow_playing);
                assert!(!app.top_level_grid_view.collection_navigation_pending());
                assert!(app.fs_nav_after_pdf_enumerate.is_none());
                assert!(!app.pending_auto_fs_open);
                assert!(!app.fs_nav_deferred_reopen_wait_active());
                assert_eq!(
                    app.with_window_context_for_test(sibling, foreign_state),
                    sibling_before
                );
                app.shutdown_collection_runtime_for_exit();
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn section1078_collection_archive_response_wait_retires_only_automatic_presentation() {
        use crate::ui_dialogs::archive_convert::{
            ArchiveConvertCompletionPolicy, ArchiveConvertMsg, ArchiveConvertPhase,
            ArchiveScanOutcome, CollectionArchiveBacking,
        };
        std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                for response in [
                    "confirm",
                    "password",
                    "error",
                    "opening_error",
                    "convert",
                    "viewer_close",
                    "viewer_close_slideshow",
                ] {
                    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
                    let temp = tempfile::tempdir().unwrap();
                    let page = temp.path().join("source.png");
                    image::RgbImage::new(2, 3).save(&page).unwrap();
                    let archive = temp.path().join("target.7z");
                    std::fs::write(&archive, b"controlled shared scan").unwrap();
                    let backing = temp.path().join("prepared.zip");
                    write_single_page_zip(&backing, "page.png");
                    let (mut env, client) = start_ready_app(&temp.path().join("collection.db"));
                    let app = &mut env.app;
                    app.indexer_init.mark_unavailable_if_not_ready();
                    app.settings.sidecar_backup_enabled = false;
                    app.settings.tag_sidecar_backup_enabled = false;
                    app.settings.auto_fullscreen_zip_pdf = false;
                    app.settings.page_turn_animation_enabled = false;
                    app.settings.set_archive_file_handling(
                        if matches!(
                            response,
                            "convert" | "opening_error" | "viewer_close" | "viewer_close_slideshow"
                        ) {
                            crate::settings::ArchiveFileHandling::Convert
                        } else {
                            crate::settings::ArchiveFileHandling::Ask
                        },
                    );
                    let created = recv(client.create_collection("response wait".into()).unwrap());
                    let added = recv(
                        client
                            .add_batch(
                                created.collection_id(),
                                created.revision(),
                                vec![
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &page,
                                CollectionResolvedKind::Image,
                            )
                            .unwrap(),
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &archive,
                                CollectionResolvedKind::ConvertibleArchive,
                            )
                            .unwrap(),
                        ],
                            )
                            .unwrap(),
                    );
                    let ctx = egui::Context::default();
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while !app.collection_catalog_contains(added.snapshot.collection_id()) {
                        assert!(Instant::now() < deadline, "Collection catalog");
                        app.poll_collection_ui(&ctx);
                        std::thread::yield_now();
                    }
                    let root = prepare_snapshot(&added.snapshot);
                    let sibling = app.build_window_context_for_test(10791, |owner| {
                        owner.items = vec![GridItem::Image(page.clone())];
                        owner.selected = Some(0);
                        owner.fs_nav_locked_gen = Some(owner.items_generation);
                    });
                    let context = app.build_window_context_for_test(10792, |owner| {
                        owner.navigation_scope = crate::app::ViewerNavigationScope::CollectionRoot;
                        owner.viewer_presentation = crate::app::ViewerPresentation::DetachedWindow;
                        owner.top_level_grid_view.begin(
                            TopLevelGridSurface::Collection(CollectionGridIdentity {
                                collection_id: root.collection_id,
                            }),
                            None,
                        );
                        owner.apply_collection_grid_prepared(Arc::clone(&root), None);
                        owner.finish_page_identity_preparation_for_test();
                        owner.fullscreen_idx = Some(0);
                        owner.selected = Some(0);
                        crate::app::source_texture_test_support::seed(owner, &ctx, 0);
                        owner.capture_fs_nav_holdover(0);
                        owner.fs_nav_locked_gen = Some(owner.items_generation);
                    });
                    let foreign_state = |owner: &mut App| {
                        (
                            owner.items.clone(),
                            owner.items_generation,
                            owner.selected,
                            owner.fullscreen_idx,
                            owner.fs_nav_locked_gen,
                        )
                    };
                    let main_before = foreign_state(app);
                    let sibling_before = app.with_window_context_for_test(sibling, foreign_state);
                    let summary = crate::archive_converter::ArchiveImageSummary {
                        image_count: 1,
                        total_uncompressed_bytes: 1,
                        nested_archive_count: 0,
                    };
                    let (tx, source_request, source_generation, accepted_revision) = app
                        .with_window_context_for_test(context, |owner| {
                            let mut request = manual_navigation_request(owner, 0);
                            request.action = CollectionNavigationAction::OuterFullscreen {
                                fs_idx: 0,
                                forward: true,
                                resume_slideshow: true,
                                native_toast: true,
                                queued_steps: 2,
                            };
                            if response == "viewer_close_slideshow" {
                                owner.slideshow_playing = true;
                                request.action = CollectionNavigationAction::Slideshow {
                                    fs_idx: 0,
                                    end_action: owner.settings.slideshow_end_action,
                                    outer: true,
                                };
                            }
                            owner.commit_collection_navigation(
                                &ctx,
                                request,
                                client.subscribe().unwrap(),
                                Arc::clone(&root),
                                CollectionNavigationPreflightReady {
                                    target: prepared_target(
                                        &root.entries[1],
                                        CollectionResolvedKind::ConvertibleArchive,
                                    ),
                                    owner: crate::pdf_loader::LeasedEpubPath::try_new(
                                        archive.clone(),
                                    )
                                    .unwrap(),
                                    payload:
                                        CollectionNavigationPreflightPayload::ConvertibleArchive(
                                            summary.clone(),
                                        ),
                                    rejected: Vec::new(),
                                },
                            );
                            let state = owner.archive_convert.as_mut().unwrap();
                            state.cancel.store(true, Ordering::Relaxed);
                            state.cancel = Arc::new(AtomicBool::new(false));
                            let (tx, rx) = std::sync::mpsc::channel();
                            state.rx = rx;
                            let ArchiveConvertCompletionPolicy::CollectionNavigation(prepared) =
                                &state.completion
                            else {
                                panic!("native Collection owner")
                            };
                            assert!(prepared.reopens_fullscreen());
                            assert!(prepared.resume_slideshow());
                            if response != "viewer_close_slideshow" {
                                assert_eq!(prepared.continuation().unwrap().steps, 2);
                            }
                            (
                                tx,
                                prepared.request.clone(),
                                owner.items_generation,
                                prepared.root.collection_revision,
                            )
                        });
                    let outcome = match response {
                        "password" => Err(crate::archive_converter::ConvertError::PasswordRequired),
                        "error" => Err(crate::archive_converter::ConvertError::Archive(
                            "controlled failure".into(),
                        )),
                        "confirm"
                        | "convert"
                        | "opening_error"
                        | "viewer_close"
                        | "viewer_close_slideshow" => Ok(ArchiveScanOutcome::NeedsConversion {
                            source: archive.clone(),
                            summary,
                        }),
                        _ => unreachable!(),
                    };
                    tx.send(ArchiveConvertMsg::ScanDone(outcome)).unwrap();
                    app.service_archive_convert(&ctx);
                    let viewer_closed = response.starts_with("viewer_close");
                    if viewer_closed {
                        app.with_window_context_for_test(context, |owner| {
                            owner.close_fullscreen();
                            assert!(owner.fullscreen_idx.is_none(), "actual content teardown");
                            assert!(
                                !owner
                                    .archive_convert
                                    .as_ref()
                                    .unwrap()
                                    .cancel
                                    .load(Ordering::Relaxed)
                            );
                        });
                    }
                    if response == "opening_error" {
                        app.with_window_context_for_test(context, |owner| {
                            let state = owner.archive_convert.as_mut().unwrap();
                            state.cancel.store(true, Ordering::Relaxed);
                            state.cancel = Arc::new(AtomicBool::new(false));
                            let (_tx, rx) = std::sync::mpsc::channel();
                            state.rx = rx;
                            let (preflight, failed) =
                                PhysicalHistoryPreflight::controlled_for_test();
                            failed
                                .send(Err("controlled backing failure".into()))
                                .unwrap();
                            state.phase = ArchiveConvertPhase::OpeningCollection {
                                backing: CollectionArchiveBacking::Converted(backing.clone()),
                                preflight,
                            };
                        });
                        app.service_archive_convert(&ctx);
                    }
                    app.with_window_context_for_test(context, |owner| {
                        let state = owner.archive_convert.as_ref().unwrap();
                        let ArchiveConvertCompletionPolicy::CollectionNavigation(prepared) =
                            &state.completion
                        else {
                            panic!("native Collection owner")
                        };
                        assert_eq!(
                            prepared.request, source_request,
                            "source proof survives {response}"
                        );
                        assert_eq!(prepared.root.collection_revision, accepted_revision);
                        assert!(Arc::ptr_eq(&prepared.root, &root));
                        assert!(prepared.is_current(owner));
                        assert_eq!(owner.items_generation, source_generation);
                        let continuing = response == "convert";
                        assert_eq!(prepared.reopens_fullscreen(), continuing);
                        assert_eq!(prepared.owns_fs_navigation_lock(), continuing);
                        assert_eq!(prepared.resume_slideshow(), continuing);
                        assert_eq!(prepared.continuation().is_some(), continuing);
                        assert_eq!(owner.fs_nav_is_locked(), continuing);
                        assert_eq!(owner.fullscreen_idx, (!viewer_closed).then_some(0));
                        if continuing || viewer_closed {
                            assert!(matches!(
                                state.phase,
                                ArchiveConvertPhase::Converting { .. }
                            ));
                        }
                        if response == "confirm" {
                            assert!(matches!(state.phase, ArchiveConvertPhase::Confirm { .. }));
                        }
                        if response == "password" {
                            assert!(matches!(
                                state.phase,
                                ArchiveConvertPhase::PasswordRequired { .. }
                            ));
                        }
                        if matches!(response, "error" | "opening_error") {
                            assert!(matches!(state.phase, ArchiveConvertPhase::Error { .. }));
                        }
                    });
                    // Repeating the response-wait boundary from ROOT is harmless to either sibling.
                    app.clear_archive_convert_deferred_fullscreen();
                    if matches!(response, "error" | "opening_error") {
                        app.cancel_archive_convert_for_navigation("response_error_closed");
                        app.with_window_context_for_test(context, |owner| {
                            assert!(owner.archive_convert.is_none());
                            assert!(!owner.fs_nav_is_locked());
                            assert_eq!(owner.fullscreen_idx, Some(0));
                            assert_eq!(owner.items_generation, source_generation);
                        });
                    } else {
                        app.with_window_context_for_test(context, |owner| {
                            if response == "password" {
                                let state = owner.archive_convert.as_mut().unwrap();
                                let (next, rx) = std::sync::mpsc::channel();
                                state.rx = rx;
                                state.phase = ArchiveConvertPhase::Scanning;
                                next.send(ArchiveConvertMsg::ScanDone(Ok(
                                    ArchiveScanOutcome::NeedsConversion {
                                        source: archive.clone(),
                                        summary: crate::archive_converter::ArchiveImageSummary {
                                            image_count: 1,
                                            total_uncompressed_bytes: 1,
                                            nested_archive_count: 0,
                                        },
                                    },
                                )))
                                .unwrap();
                                owner.service_archive_convert(&ctx);
                            }
                            if response != "convert" && !viewer_closed {
                                owner.confirm_archive_convert_for_test();
                            }
                            let state = owner.archive_convert.as_mut().unwrap();
                            state.cancel.store(true, Ordering::Relaxed);
                            state.cancel = Arc::new(AtomicBool::new(false));
                            let (_sender, receiver) = std::sync::mpsc::channel();
                            state.rx = receiver;
                            state.phase = ArchiveConvertPhase::OpeningCollection {
                                backing: CollectionArchiveBacking::Converted(backing.clone()),
                                preflight: PhysicalHistoryPreflight::prepared(
                                    PhysicalHistoryPreflightPayload::Zip(
                                        crate::zip_loader::PreparedZipEnumeration::prepare(
                                            backing.clone(),
                                            crate::zip_loader::ZipEnumeration {
                                                entries: vec![crate::zip_loader::ZipImageEntry {
                                                    entry_name: "page.png".into(),
                                                    uncompressed_size: 4,
                                                    mtime: 0,
                                                    container_ancestry: Vec::new(),
                                                }],
                                                has_foreign_archives: false,
                                                legacy_renames: Vec::new(),
                                            },
                                            owner.settings.file_type_visibility.clone(),
                                        ),
                                    ),
                                ),
                            };
                        });
                        app.service_archive_convert(&ctx);
                        app.with_window_context_for_test(context, |owner| {
                            owner.finish_page_identity_preparation_for_test();
                            assert!(owner.archive_convert.is_none());
                            assert_eq!(owner.effective_folder().as_ref(), Some(&archive));
                            if response == "convert" {
                                assert!(owner.fullscreen_idx.is_some());
                                assert!(owner.slideshow_playing);
                                assert!(owner.top_level_grid_view.collection_navigation_pending());
                            } else {
                                assert!(owner.fullscreen_idx.is_none());
                                assert!(!owner.slideshow_playing);
                                assert!(!owner.top_level_grid_view.collection_navigation_pending());
                                assert!(owner.fs_nav_after_pdf_enumerate.is_none());
                                assert!(!owner.pending_auto_fs_open);
                                assert!(!owner.fs_nav_deferred_reopen_wait_active());
                            }
                        });
                    }
                    assert_eq!(foreign_state(app), main_before);
                    assert_eq!(
                        app.with_window_context_for_test(sibling, foreign_state),
                        sibling_before
                    );
                    app.shutdown_collection_runtime_for_exit();
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn section1078_independent_collection_archive_keeps_owner_backing_visibility_and_terminal() {
        use crate::ui_dialogs::archive_convert::{
            ArchiveConvertCompletionPolicy, ArchiveConvertPhase, CollectionArchiveBacking,
        };
        for backing_kind in ["direct", "cached", "converted"] {
            for cancel in [true, false] {
                let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
                let temp = tempfile::tempdir().unwrap();
                let image = temp.path().join("first.png");
                image::RgbImage::from_pixel(2, 3, image::Rgb([30, 40, 50]))
                    .save(&image)
                    .unwrap();
                let archive = temp.path().join("second.rar");
                std::fs::write(&archive, b"controlled archive preflight").unwrap();
                let backing_path = temp.path().join("controlled-backing.zip");
                let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
                app.settings.sidecar_backup_enabled = false;
                app.settings.tag_sidecar_backup_enabled = false;
                app.settings.auto_fullscreen_zip_pdf = false;
                let created = recv(client.create_collection("section1078".into()).unwrap());
                let added = recv(
                    client
                        .add_batch(
                            created.collection_id(),
                            created.revision(),
                            vec![
                                crate::collection_store::CollectionRegistration::from_trusted_path(
                                    &image,
                                    CollectionResolvedKind::Image,
                                )
                                .unwrap(),
                                crate::collection_store::CollectionRegistration::from_trusted_path(
                                    &archive,
                                    CollectionResolvedKind::ConvertibleArchive,
                                )
                                .unwrap(),
                            ],
                        )
                        .unwrap(),
                );
                let prepared = prepare_snapshot(&added.snapshot);
                let ctx = egui::Context::default();
                let sibling = app.build_window_context_for_test(10782, |app| {
                    app.items = vec![GridItem::Image(PathBuf::from("C:/sibling/unchanged.jpg"))];
                    app.selected = Some(0);
                    app.fs_nav_locked_gen = Some(app.items_generation);
                });
                let owner_context = app.build_window_context_for_test(10781, |app| {
                    app.navigation_scope = crate::app::ViewerNavigationScope::CollectionRoot;
                    app.viewer_presentation = crate::app::ViewerPresentation::DetachedWindow;
                    app.top_level_grid_view.begin(
                        TopLevelGridSurface::Collection(CollectionGridIdentity {
                            collection_id: prepared.collection_id,
                        }),
                        None,
                    );
                    app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
                    app.fullscreen_idx = Some(0);
                    app.selected = Some(0);
                    app.fs_nav_locked_gen = Some(app.items_generation);
                });
                let main_before = (
                    app.items.clone(),
                    app.items_generation,
                    app.selected,
                    app.fs_nav_locked_gen,
                );
                let sibling_before = app.with_window_context_for_test(sibling, |app| {
                    (
                        app.items.clone(),
                        app.items_generation,
                        app.selected,
                        app.fs_nav_locked_gen,
                    )
                });
                let tx = app.with_window_context_for_test(owner_context, |app| {
                    let mut request = manual_navigation_request(app, 0);
                    request.action = CollectionNavigationAction::OuterFullscreen {
                        fs_idx: 0,
                        forward: true,
                        resume_slideshow: false,
                        native_toast: false,
                        queued_steps: 0,
                    };
                    let ready = CollectionNavigationPreflightReady {
                        target: prepared_target(
                            &prepared.entries[1],
                            CollectionResolvedKind::ConvertibleArchive,
                        ),
                        owner: crate::pdf_loader::LeasedEpubPath::try_new(archive.clone()).unwrap(),
                        payload: CollectionNavigationPreflightPayload::RarOpen,
                        rejected: Vec::new(),
                    };
                    app.commit_collection_navigation(
                        &ctx,
                        request,
                        client.subscribe().unwrap(),
                        Arc::clone(&prepared),
                        ready,
                    );
                    let state = app
                        .archive_convert
                        .as_mut()
                        .expect("independent Collection transfers its native owner");
                    assert!(matches!(
                        state.completion,
                        ArchiveConvertCompletionPolicy::CollectionNavigation(_)
                    ));
                    assert_eq!(state.completion.context(), owner_context);
                    state.cancel.store(true, Ordering::Relaxed);
                    state.cancel = Arc::new(AtomicBool::new(false));
                    let (_scan_tx, scan_rx) = std::sync::mpsc::channel();
                    state.rx = scan_rx;
                    let (preflight, tx) = PhysicalHistoryPreflight::controlled_for_test();
                    let backing = match backing_kind {
                        "direct" => CollectionArchiveBacking::Direct(backing_path.clone()),
                        "cached" => CollectionArchiveBacking::Cached(backing_path.clone()),
                        _ => CollectionArchiveBacking::Converted(backing_path.clone()),
                    };
                    state.phase = ArchiveConvertPhase::OpeningCollection { backing, preflight };
                    tx
                });
                for _ in 0..4 {
                    app.service_archive_convert(&ctx);
                    app.prepare_archive_convert_dialog_presentation();
                    assert_eq!(
                        app.archive_convert.as_ref().unwrap().completion.context(),
                        owner_context
                    );
                    assert_eq!(
                        app.archive_convert_dialog_viewport(),
                        Some(App::detached_image_window_viewport_id(10781))
                    );
                    assert_eq!(
                        app.archive_convert_dialog_visible(),
                        backing_kind == "converted"
                    );
                    assert_eq!(
                        app.document_open_modal_admission_blocked(),
                        backing_kind == "converted"
                    );
                }
                if cancel {
                    assert!(app.cancel_archive_convert_for_navigation("section1078_cancel"));
                    app.with_window_context_for_test(owner_context, |app| {
                        assert!(!app.fs_nav_is_locked());
                        assert_eq!(app.fullscreen_idx, Some(0));
                        assert!(app.start_collection_outer_fullscreen_navigation(
                            &ctx, 0, true, false, false
                        ));
                        app.cancel_collection_navigation_intent();
                    });
                } else {
                    let enumeration = crate::zip_loader::PreparedZipEnumeration::prepare(
                        backing_path.clone(),
                        crate::zip_loader::ZipEnumeration {
                            entries: vec![crate::zip_loader::ZipImageEntry {
                                entry_name: "prepared.jpg".into(),
                                uncompressed_size: 1,
                                mtime: 0,
                                container_ancestry: Vec::new(),
                            }],
                            has_foreign_archives: false,
                            legacy_renames: Vec::new(),
                        },
                        app.settings.file_type_visibility.clone(),
                    );
                    tx.send(Ok(PhysicalHistoryPreflightPayload::Zip(enumeration)))
                        .unwrap();
                    app.service_archive_convert(&ctx);
                    assert!(app.archive_convert.is_none());
                    app.with_window_context_for_test(owner_context, |app| {
                        assert_eq!(app.current_folder.as_ref(), Some(&backing_path));
                        assert_eq!(app.effective_folder().as_ref(), Some(&archive));
                        assert!(app.items.iter().any(|item| item.name() == "prepared.jpg"));
                        assert!(app.zip_enumerate_pending.is_none());
                    });
                }
                assert_eq!(
                    (
                        app.items.clone(),
                        app.items_generation,
                        app.selected,
                        app.fs_nav_locked_gen
                    ),
                    main_before
                );
                assert_eq!(
                    app.with_window_context_for_test(sibling, |app| (
                        app.items.clone(),
                        app.items_generation,
                        app.selected,
                        app.fs_nav_locked_gen
                    )),
                    sibling_before
                );
                app.shutdown_collection_runtime_for_exit();
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn section1078_accepted_collection_child_protects_modal_owner_and_adopts_readable_backing() {
        for outcome in [
            "password",
            "conversion",
            "direct",
            "cached",
            "missing_sources",
            "cancel",
            "slideshow_stop",
            "eof_stop",
            "true_close",
        ] {
            let password = outcome == "password";
            let readable = matches!(outcome, "direct" | "cached" | "missing_sources");
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join(if password {
                "next.pdf"
            } else if outcome == "direct" {
                "next.rar"
            } else {
                "next.7z"
            });
            let backing = temp.path().join("missing-prepared-backing.zip");
            std::fs::write(&path, b"controlled preflight").unwrap();
            let kind = if password {
                CollectionResolvedKind::Pdf
            } else {
                CollectionResolvedKind::ConvertibleArchive
            };
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            let created = recv(client.create_collection("accepted child".into()).unwrap());
            let added = recv(
                client
                    .add_batch(
                        created.collection_id(),
                        created.revision(),
                        vec![
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &path, kind,
                            )
                            .unwrap(),
                        ],
                    )
                    .unwrap(),
            );
            let prepared = prepare_snapshot(&added.snapshot);
            let context = app.build_window_context_for_test(10783, |app| {
                app.navigation_scope = crate::app::ViewerNavigationScope::CollectionRoot;
                app.top_level_grid_view.begin(
                    TopLevelGridSurface::Collection(CollectionGridIdentity {
                        collection_id: prepared.collection_id,
                    }),
                    None,
                );
                app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
                app.selected = Some(0);
                app.fullscreen_idx = Some(0);
                app.fs_nav_locked_gen = Some(app.items_generation);
            });
            let archive_cancel = crate::app::archive_modal_1078_tests::hidden_rar_scan(&mut app);
            app.archive_convert.as_mut().unwrap().phase =
                crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Converting {
                    progress: Arc::new(
                        crate::ui_dialogs::archive_convert::ArchiveConvertProgressShared::new(),
                    ),
                };
            let main_rows = app.items.clone();
            app.with_window_context_for_test(context, |app| {
                let rows = app.items.clone();
                let generation = app.items_generation;
                let root_thumbnail_sources = if outcome == "missing_sources" {
                    None
                } else {
                    Some(installed_navigation_sources(app))
                };
                let request = CollectionNavigationRequest {
                    origin: app.collection_outer_navigation_origin(Some(0)).unwrap(),
                    action: CollectionNavigationAction::OuterFullscreen {
                        fs_idx: 0,
                        forward: true,
                        resume_slideshow: false,
                        native_toast: false,
                        queued_steps: 0,
                    },
                    slideshow_visible_entries: None,
                    root_thumbnail_sources,
                    perf_started_at: None,
                    lease: navigation_test_lease(),
                    book_owner: Some(
                        crate::pdf_loader::LeasedEpubPath::try_new(path.clone()).unwrap(),
                    ),
                    navigation: None,
                };
                if outcome == "missing_sources" {
                    let mut incomplete = PreparedCollectionPhysicalNavigation {
                        request: request.clone(),
                        watch: client.subscribe().unwrap(),
                        root: Arc::clone(&prepared),
                        target: prepared_target(&prepared.entries[0], kind),
                        presentation: PreparedCollectionPresentation::Continuing {
                            restore_video_tile: false,
                        },
                    };
                    assert!(!incomplete.root_install_ready());
                    assert!(!incomplete.install(app, None));
                    assert_eq!(app.items, rows);
                    assert_eq!(app.items_generation, generation);
                    assert_eq!(app.fullscreen_idx, Some(0));
                    assert!(app.fs_nav_is_locked());
                }
                let ready = CollectionNavigationPreflightReady {
                    target: prepared_target(&prepared.entries[0], kind),
                    owner: crate::pdf_loader::LeasedEpubPath::try_new(path.clone()).unwrap(),
                    payload: if password {
                        CollectionNavigationPreflightPayload::PdfPasswordRequired
                    } else if outcome == "direct" {
                        CollectionNavigationPreflightPayload::RarOpen
                    } else {
                        CollectionNavigationPreflightPayload::ConvertibleArchive(
                            crate::archive_converter::ArchiveImageSummary {
                                image_count: 1,
                                total_uncompressed_bytes: 1,
                                nested_archive_count: 0,
                            },
                        )
                    },
                    rejected: Vec::new(),
                };
                app.commit_collection_navigation(
                    &egui::Context::default(),
                    request,
                    client.subscribe().unwrap(),
                    Arc::clone(&prepared),
                    ready,
                );
                if matches!(
                    outcome,
                    "cancel" | "slideshow_stop" | "eof_stop" | "true_close"
                ) {
                    let mut pending = app
                        .top_level_grid_view
                        .take_collection_navigation_pending()
                        .unwrap();
                    let CollectionNavigationPending::InspectingAcceptedArchive {
                        request,
                        preflight,
                        ..
                    } = &mut pending
                    else {
                        panic!("accepted inspection owns the Collection lifecycle")
                    };
                    if outcome == "slideshow_stop" {
                        request.action = CollectionNavigationAction::Slideshow {
                            fs_idx: 0,
                            end_action: crate::settings::SlideshowEndAction::NextFolder,
                            outer: true,
                        };
                    } else if outcome == "eof_stop" {
                        request.action = CollectionNavigationAction::MusicContinuousEof {
                            fs_idx: 0,
                            seek_serial: 1,
                            player_identity: 1,
                            wraps: false,
                        };
                        app.fs_nav_locked_gen = None;
                    }
                    let (controlled, late, cancel) =
                        PhysicalHistoryPreflight::controlled_archive_inspection_for_test(
                            app.settings.file_type_visibility.clone(),
                        );
                    *preflight = controlled;
                    app.top_level_grid_view
                        .set_collection_navigation_pending(Some(pending));
                    match outcome {
                        "cancel" => app.cancel_collection_navigation_intent(),
                        "slideshow_stop" => app.cancel_collection_slideshow_navigation_intent(),
                        "eof_stop" => app.cancel_collection_media_eof_navigation_intent(),
                        "true_close" => {
                            app.close_fullscreen();
                        }
                        _ => unreachable!(),
                    }
                    assert!(cancel.load(Ordering::Relaxed), "{outcome}");
                    assert!(
                        late.send(
                            crate::ui_dialogs::archive_convert::ArchiveConvertMsg::ScanDone(Err(
                                crate::archive_converter::ConvertError::PasswordRequired
                            ))
                        )
                        .is_err()
                    );
                    assert!(!app.top_level_grid_view.collection_navigation_pending());
                    assert_eq!(app.items, rows);
                    assert_eq!(app.items_generation, generation);
                    assert_eq!(
                        app.fullscreen_idx,
                        if outcome == "true_close" {
                            None
                        } else {
                            Some(0)
                        }
                    );
                    return;
                }
                if !password {
                    let mut pending = app
                        .top_level_grid_view
                        .take_collection_navigation_pending()
                        .unwrap();
                    let CollectionNavigationPending::InspectingAcceptedArchive {
                        preflight, ..
                    } = &mut pending
                    else {
                        panic!("accepted archive remains owned during inspection")
                    };
                    *preflight = PhysicalHistoryPreflight::prepared(
                        PhysicalHistoryPreflightPayload::InspectedArchive(Box::new(if readable {
                            PhysicalHistoryPreflightPayload::ZipCached {
                                enumeration: crate::zip_loader::PreparedZipEnumeration::prepare(
                                    backing.clone(),
                                    crate::zip_loader::ZipEnumeration {
                                        entries: vec![crate::zip_loader::ZipImageEntry {
                                            entry_name: "prepared.jpg".into(),
                                            uncompressed_size: 1,
                                            mtime: 0,
                                            container_ancestry: Vec::new(),
                                        }],
                                        has_foreign_archives: false,
                                        legacy_renames: Vec::new(),
                                    },
                                    app.settings.file_type_visibility.clone(),
                                ),
                                backing_path: backing.clone(),
                            }
                        } else {
                            PhysicalHistoryPreflightPayload::ConvertiblePasswordRequired
                        })),
                    );
                    app.top_level_grid_view
                        .set_collection_navigation_pending(Some(pending));
                    app.poll_collection_navigation(&egui::Context::default());
                }
                assert!(app.pdf_password_request.is_none());
                assert!(!app.top_level_grid_view.collection_navigation_pending());
                if readable && outcome != "missing_sources" {
                    assert_eq!(app.current_folder.as_ref(), Some(&backing));
                    assert_eq!(app.effective_folder().as_ref(), Some(&path));
                    assert!(app.items.iter().any(|item| item.name() == "prepared.jpg"));
                    assert!(
                        app.zip_enumerate_pending.is_none(),
                        "readable payload is adopted without reopening the backing"
                    );
                } else {
                    assert_eq!(app.items, rows);
                    assert_eq!(app.items_generation, generation);
                    assert_eq!(app.fullscreen_idx, Some(0));
                    assert!(!app.fs_nav_is_locked());
                }
            });
            assert_eq!(app.items, main_rows);
            assert!(!archive_cancel.load(Ordering::Relaxed));
            assert!(app.archive_convert.is_some());
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[cfg(windows)]
    #[test]
    fn section1078_shared_scan_outcomes_keep_inspection_and_enumeration_cancel_owners() {
        use crate::ui_dialogs::archive_convert::{ArchiveConvertMsg, ArchiveScanOutcome};
        let app = setup_app_for_test();
        let temp = tempfile::tempdir().unwrap();
        let cached = temp.path().join("cached.zip");
        write_single_page_zip(&cached, "prepared.jpg");
        let direct = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/multiwindow-rar-nav/01-direct.rar");
        for (path, cached_outcome) in [(direct, false), (cached, true)] {
            let (mut preflight, tx, scan_cancel) =
                PhysicalHistoryPreflight::controlled_archive_inspection_for_test(
                    app.settings.file_type_visibility.clone(),
                );
            let outcome = if cached_outcome {
                ArchiveScanOutcome::CachedZip {
                    source: temp.path().join("source.7z"),
                    path: path.clone(),
                }
            } else {
                ArchiveScanOutcome::Direct {
                    source: path.clone(),
                }
            };
            tx.send(ArchiveConvertMsg::ScanDone(Ok(outcome))).unwrap();
            assert!(matches!(
                preflight.poll(),
                PhysicalHistoryPreflightPoll::Pending
            ));
            assert!(!scan_cancel.load(Ordering::Relaxed));
            let PhysicalHistoryPreflightSource::Enumerating { cancel, .. } = &preflight.source
            else {
                panic!("shared scan hands its readable backing to enumeration")
            };
            let enumeration_cancel = Arc::clone(cancel);
            assert!(!enumeration_cancel.load(Ordering::Relaxed));
            let deadline = Instant::now() + Duration::from_secs(10);
            let payload = loop {
                match preflight.poll() {
                    PhysicalHistoryPreflightPoll::Pending => {
                        assert!(Instant::now() < deadline);
                        std::thread::yield_now();
                    }
                    PhysicalHistoryPreflightPoll::Failed(error) => panic!("{error}"),
                    PhysicalHistoryPreflightPoll::Ready(payload) => break payload,
                }
            };
            let PhysicalHistoryPreflightPayload::InspectedArchive(payload) = payload else {
                panic!("shared worker proof must survive enumeration")
            };
            assert!(
                matches!(*payload, PhysicalHistoryPreflightPayload::ZipCached { ref backing_path, .. } if backing_path == &path)
            );
            assert!(!enumeration_cancel.load(Ordering::Relaxed));
            drop(preflight);
            assert!(enumeration_cancel.load(Ordering::Relaxed));
        }
        let (preflight, _tx, cancel) =
            PhysicalHistoryPreflight::controlled_archive_inspection_for_test(
                app.settings.file_type_visibility.clone(),
            );
        drop(preflight);
        assert!(cancel.load(Ordering::Relaxed));
    }

    fn prepared_target(
        entry: &crate::collection_store::PreparedCollectionEntry,
        resolved_kind: CollectionResolvedKind,
    ) -> CollectionPreparedNavigationTarget {
        CollectionPreparedNavigationTarget {
            shuffle_round: None,
            entry_id: entry.entry_id,
            source_key: entry.source_key.clone(),
            source_path: entry.source_path.clone(),
            resolved_kind,
        }
    }

    #[test]
    #[cfg(windows)]
    fn realmachine50_collection_physical_finish_continues_owning_context_without_parking() {
        use crate::app::{DetachedSource, ViewerNavigationScope, ViewerPresentation};
        use crate::grid_item::{GridItem, ThumbnailState};

        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("continued-book");
        std::fs::create_dir(&folder).unwrap();
        let page = folder.join("page.jpg");
        image::RgbImage::from_pixel(2, 3, image::Rgb([80, 90, 100]))
            .save(&page)
            .unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("continued-owner.db"));
        let created = recv(client.create_collection("continued owner".into()).unwrap());
        let snapshot = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &folder,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        )
        .snapshot;
        let prepared = prepare_snapshot(&snapshot);
        let target = prepared_target(&prepared.entries[0], CollectionResolvedKind::Folder);
        app.settings.detached_viewer_enabled = true;
        app.settings.detached_viewer_open_images_in_window = true;
        let ctx = egui::Context::default();
        let sibling_window = 94_150;
        let sibling = app.push_window_context_for_test(&ctx, sibling_window, |owner| {
            owner.current_folder = Some(PathBuf::from("C:/fixture/unrelated"));
            owner.items = vec![GridItem::Image(PathBuf::from(
                "C:/fixture/unrelated/page.jpg",
            ))];
            owner.selected = Some(0);
            owner.fullscreen_idx = Some(0);
            owner.fs_nav_locked_gen = Some(owner.items_generation);
        });
        let sibling_before = app
            .with_viewer_context(sibling, |owner| {
                (
                    owner.current_folder.clone(),
                    owner.items.clone(),
                    owner.items_generation,
                    owner.selected,
                    owner.fullscreen_idx,
                    owner.fs_nav_locked_gen,
                )
            })
            .unwrap();
        let sibling_binding = app.viewer_context_window_binding_probe(sibling_window);
        let active_window = 94_151;
        let active =
            app.build_active_context_for_test(Some(active_window), DetachedSource::Book, |owner| {
                owner.navigation_scope = ViewerNavigationScope::DetachedPhysical;
                owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                owner.detached_viewer_independent_active = true;
                owner.top_level_grid_view.begin(
                    TopLevelGridSurface::Collection(CollectionGridIdentity {
                        collection_id: prepared.collection_id,
                    }),
                    None,
                );
                owner.apply_collection_grid_prepared(Arc::clone(&prepared), None);
            });
        let active_binding = app.viewer_context_window_binding_probe(active_window);
        app.with_viewer_context(active, |owner| {
            let origin = owner.collection_outer_navigation_origin(Some(0)).unwrap();
            assert_eq!(origin.context_id, active);
            let continuation = PreparedCollectionPhysicalNavigation {
                request: CollectionNavigationRequest {
                    origin,
                    action: CollectionNavigationAction::OuterFullscreen {
                        fs_idx: 0,
                        forward: true,
                        resume_slideshow: false,
                        native_toast: false,
                        queued_steps: 0,
                    },
                    slideshow_visible_entries: None,
                    root_thumbnail_sources: None,
                    perf_started_at: None,
                    lease: navigation_test_lease(),
                    book_owner: None,
                    navigation: None,
                },
                watch: client.subscribe().unwrap(),
                root: Arc::clone(&prepared),
                target,
                presentation: PreparedCollectionPresentation::Continuing {
                    restore_video_tile: false,
                },
            };
            // The accepted physical installer has materialized its destination; this is
            // its real post-hydration tail, while the original viewer still owns the open.
            owner.current_folder = Some(folder.clone());
            owner.items = vec![GridItem::Image(page.clone())];
            owner.image_metas = vec![None];
            owner.thumbnails = vec![ThumbnailState::Pending];
            owner.selected = Some(0);
            owner.fullscreen_idx = None;
            owner.rebuild_visible_indices();
            continuation.finish(owner, &ctx);
            assert_eq!(owner.projected_viewer_context_id(), active);
            assert_eq!(owner.active_detached_window_id(), Some(active_window));
            assert_eq!(owner.fullscreen_idx, Some(0));
            assert_eq!(owner.items[0], GridItem::Image(page.clone()));
            assert_eq!(
                owner.viewer_presentation,
                ViewerPresentation::DetachedWindow
            );
            assert!(!owner.active_detached_window_is_closing());
        })
        .unwrap();
        assert_eq!(app.active_viewer_context_id(), Some(active));
        assert_eq!(
            app.viewer_context_window_binding_probe(active_window),
            active_binding
        );
        assert_eq!(
            app.viewer_context_window_binding_probe(sibling_window),
            sibling_binding
        );
        assert_eq!(app.detached_image_windows.len(), 1);
        assert_eq!(app.detached_image_windows[0].id, sibling_window);
        assert_eq!(
            app.with_viewer_context(sibling, |owner| {
                (
                    owner.current_folder.clone(),
                    owner.items.clone(),
                    owner.items_generation,
                    owner.selected,
                    owner.fullscreen_idx,
                    owner.fs_nav_locked_gen,
                )
            })
            .unwrap(),
            sibling_before
        );
        app.shutdown_collection_runtime_for_exit();
    }

    fn thumbnail_state_kinds(app: &App) -> Vec<&'static str> {
        app.thumbnails
            .iter()
            .map(|thumbnail| match thumbnail {
                crate::grid_item::ThumbnailState::Pending => "pending",
                crate::grid_item::ThumbnailState::Loaded { .. } => "loaded",
                crate::grid_item::ThumbnailState::Failed => "failed",
                crate::grid_item::ThumbnailState::NoArt => "no-art",
                crate::grid_item::ThumbnailState::Evicted => "evicted",
            })
            .collect()
    }

    #[test]
    fn navigation_read_waits_for_starting_and_busy_then_reuses_subscription() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("navigation read".into()).unwrap());
        app.open_collection_grid(created.collection_id(), None);
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app
            .top_level_grid_view
            .collection_session()
            .is_some_and(|session| {
                matches!(
                    session.load,
                    CollectionGridLoadState::Ready(_) | CollectionGridLoadState::Empty(_)
                )
            })
        {
            assert!(Instant::now() < deadline);
            app.poll_collection_grid(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        app.collection_ui.set_read_phase_for_test(true);
        assert!(app.start_collection_outer_grid_navigation(&ctx, true));
        let first_deadline = match app.top_level_grid_view.take_collection_navigation_pending() {
            Some(pending @ CollectionNavigationPending::RequestNeeded { .. }) => {
                let deadline = match &pending {
                    CollectionNavigationPending::RequestNeeded { request, watch, .. } => {
                        assert!(watch.is_none());
                        request.lease.next_poll_at_for_test().unwrap()
                    }
                    _ => unreachable!(),
                };
                app.top_level_grid_view
                    .set_collection_navigation_pending(Some(pending));
                deadline
            }
            _ => panic!("Starting must preserve the navigation request"),
        };
        app.poll_collection_navigation(&ctx);
        assert!(matches!(
            app.top_level_grid_view.take_collection_navigation_pending(),
            Some(CollectionNavigationPending::RequestNeeded { request, .. })
                if request.lease.next_poll_at_for_test() == Some(first_deadline)
        ));
        // Re-stage the request from the same owner to test Busy admission.
        let mut origin = app.collection_outer_navigation_origin(None).unwrap();
        origin.intent_sequence = app.top_level_grid_view.collection_navigation_sequence();
        let request = CollectionNavigationRequest {
            origin,
            action: CollectionNavigationAction::OuterGrid {
                forward: true,
                queued_steps: 0,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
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
        app.start_or_defer_collection_navigation(&ctx, request, None);
        let busy_deadline = match app.top_level_grid_view.take_collection_navigation_pending() {
            Some(pending @ CollectionNavigationPending::RequestNeeded { .. }) => {
                let deadline = match &pending {
                    CollectionNavigationPending::RequestNeeded { request, watch, .. } => {
                        assert!(watch.is_some(), "subscribe succeeded before load was Busy");
                        request.lease.next_poll_at_for_test().unwrap()
                    }
                    _ => unreachable!(),
                };
                app.top_level_grid_view
                    .set_collection_navigation_pending(Some(pending));
                deadline
            }
            _ => panic!("Busy must preserve the navigation request and watch"),
        };
        app.poll_collection_navigation(&ctx);
        let mut pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap();
        assert!(matches!(
            &pending,
            CollectionNavigationPending::RequestNeeded { request, watch: Some(_), .. }
                if request.lease.next_poll_at_for_test() == Some(busy_deadline)
        ));
        let last_queued = queued.pop().unwrap();
        release.send(()).unwrap();
        barrier_reply
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        last_queued
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .unwrap();
        drop(queued);
        if let CollectionNavigationPending::RequestNeeded { request, .. } = &mut pending {
            request.lease.force_due_for_test(Instant::now());
        }
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(pending));
        app.poll_collection_navigation(&ctx);
        assert!(matches!(
            app.top_level_grid_view.take_collection_navigation_pending(),
            Some(CollectionNavigationPending::Snapshot { .. })
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn repeated_automatic_intent_keeps_its_retry_deadline_and_exact_action_identity() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = setup_app_for_test();
        let collection_id = CollectionId::new();
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity { collection_id }),
            None,
        );
        app.fullscreen_idx = Some(0);
        app.slideshow_playing = true;
        app.collection_ui.set_read_phase_for_test(true);
        let ctx = egui::Context::default();
        let origin = CollectionNavigationOrigin {
            grid_source: CollectionNavigationGridSource::Root,
            context_id: app.collection_grid_context_id(),
            collection_id,
            surface_generation: app.top_level_grid_view.generation(),
            items_generation: app.items_generation,
            intent_sequence: app.top_level_grid_view.collection_navigation_sequence(),
            anchor: None,
        };
        let action = CollectionNavigationAction::Slideshow {
            fs_idx: 0,
            end_action: app.settings.slideshow_end_action,
            outer: false,
        };
        let mut origin_at_request = origin.clone();
        assert!(app.enqueue_or_reuse_collection_automatic_navigation(
            &ctx,
            origin.clone(),
            action.clone(),
        ));
        origin_at_request.intent_sequence =
            app.top_level_grid_view.collection_navigation_sequence();
        let pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap();
        let first_deadline = match &pending {
            CollectionNavigationPending::RequestNeeded { request, .. } => {
                request.lease.next_poll_at_for_test().unwrap()
            }
            _ => panic!("Starting must defer automatic navigation"),
        };
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(pending));
        assert!(app.enqueue_or_reuse_collection_automatic_navigation(
            &ctx,
            origin_at_request.clone(),
            action.clone(),
        ));
        let pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap();
        assert!(matches!(
            &pending,
            CollectionNavigationPending::RequestNeeded { request, .. }
                if request.lease.next_poll_at_for_test() == Some(first_deadline)
                    && request.origin.intent_sequence == origin_at_request.intent_sequence
        ));
        let video = CollectionNavigationAction::VideoContinuousEof {
            fs_idx: 0,
            seek_serial: 7,
            player_identity: 0,
            wraps: false,
        };
        assert!(!pending.matches_automatic_intent(&origin_at_request, &video));
        assert!(!pending.matches_automatic_intent(
            &origin_at_request,
            &CollectionNavigationAction::VideoContinuousEof {
                fs_idx: 0,
                seek_serial: 8,
                player_identity: 0,
                wraps: false,
            },
        ));
        let video_request = CollectionNavigationPending::RequestNeeded {
            request: CollectionNavigationRequest {
                origin: origin_at_request.clone(),
                action: video,
                slideshow_visible_entries: None,
                root_thumbnail_sources: None,
                perf_started_at: None,
                lease: navigation_test_lease(),
                book_owner: None,
                navigation: None,
            },
            watch: None,
        };
        assert!(video_request.matches_automatic_intent(
            &origin_at_request,
            &CollectionNavigationAction::VideoContinuousEof {
                fs_idx: 0,
                seek_serial: 7,
                player_identity: 0,
                wraps: false,
            },
        ));
        assert!(!video_request.matches_automatic_intent(
            &origin_at_request,
            &CollectionNavigationAction::VideoContinuousEof {
                fs_idx: 0,
                seek_serial: 8,
                player_identity: 0,
                wraps: false,
            },
        ));
        assert!(!video_request.matches_automatic_intent(
            &origin_at_request,
            &CollectionNavigationAction::MusicContinuousEof {
                fs_idx: 0,
                seek_serial: 7,
                player_identity: 0,
                wraps: false,
            },
        ));
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(pending));
        app.top_level_grid_view
            .set_collection_navigation_pending(None);
    }

    #[test]
    fn terminal_read_error_is_not_reported_as_a_collection_boundary() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = setup_app_for_test();
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: CollectionId::new(),
            }),
            None,
        );
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .installed_items_generation = Some(app.items_generation);
        app.collection_ui.set_read_phase_for_test(true);
        let ctx = egui::Context::default();
        assert!(app.start_collection_outer_grid_navigation(&ctx, true));
        let mut pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap();
        if let CollectionNavigationPending::RequestNeeded { request, .. } = &mut pending {
            request.lease.force_due_for_test(Instant::now());
        } else {
            panic!("Starting must defer navigation");
        }
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(pending));
        app.shutdown_collection_runtime_for_exit();
        app.poll_collection_navigation(&ctx);
        assert!(!app.top_level_grid_view.collection_navigation_pending());
        assert!(
            app.top_level_grid_view
                .collection_navigation_poll_delay()
                .is_none()
        );
        assert!(app.fs_boundary_hint.is_none());
        let terminal_error = app
            .fs_feedback_toast
            .as_ref()
            .map(|(message, _, _)| message.as_str())
            .expect("terminal error toast");
        assert!(terminal_error.contains("コレクションを利用できません"));
        assert!(!terminal_error.contains("collection store"));
        assert!(!terminal_error.contains("次のコンテナはありません"));

        app.finish_collection_navigation_without_target(
            &ctx,
            &CollectionNavigationAction::OuterGrid {
                forward: true,
                queued_steps: 0,
            },
        );
        let boundary = app
            .fs_feedback_toast
            .as_ref()
            .map(|(message, _, _)| message.as_str())
            .expect("boundary toast");
        assert_eq!(boundary, "コレクション内の次のコンテナはありません");
    }

    #[test]
    fn latest_navigation_root_install_carries_prepared_thumbnail_sources() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("page.jpg");
        let sidecar = temp.path().join("video.jpg");
        std::fs::write(&image, b"image").unwrap();
        std::fs::write(&sidecar, b"sidecar").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("sources".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &image,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        // This test exercises the reinstall branch: the identical-root fast path is covered
        // separately below.
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .accepted_revision = prepared.collection_revision.saturating_sub(1);
        let target_entry = prepared.entries[0].clone();
        let target = CollectionPreparedNavigationTarget {
            shuffle_round: None,
            entry_id: target_entry.entry_id,
            source_key: target_entry.source_key,
            source_path: target_entry.source_path,
            resolved_kind: CollectionResolvedKind::Image,
        };
        let mut request = CollectionNavigationRequest {
            origin: app.collection_root_navigation_origin(0, false).unwrap(),
            action: CollectionNavigationAction::Manual {
                fs_idx: 0,
                delta: 1,
                queued_steps: 0,
                display_unit_step: false,
                landing: ManualMediaNavigationLanding::Fullscreen,
                page_landing: None,
                still_only: false,
                wrap: false,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
        request.root_thumbnail_sources = Some(navigation_sources(
            &app,
            &prepared,
            prepared_thumbnail_sources(CollectionGridThumbnailSources {
                cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::for_identity(
                    None,
                ),
                folder_pin_map: Default::default(),
                video_folder_pin_seeds: Default::default(),
                video_sidecars: std::collections::HashMap::from([(
                    "full-video-key".into(),
                    sidecar.clone(),
                )]),
                video_pin_blobs: Arc::new(std::collections::HashMap::new()),
            }),
        ));

        assert!(
            app.install_collection_navigation_root(
                &mut request,
                prepared,
                &target,
                false,
                |_, _| {}
            )
            .is_some()
        );
        assert_eq!(
            app.video_thumb_overrides.get("full-video-key"),
            Some(&sidecar)
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn identical_navigation_root_reuses_the_complete_grid_presentation() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.mp3");
        let second = temp.path().join("second.mp3");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("linked".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &first,
                            CollectionResolvedKind::Audio,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &second,
                            CollectionResolvedKind::Audio,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);

        app.settings.thumb_aspect_auto = true;
        app.auto_aspect.current = Some(crate::settings::ThumbAspect::Landscape16x9);
        app.last_cell_h = 112.5;
        app.grid_scroll.set_position(480.0);
        app.selected = Some(0);
        app.checked.insert(1);
        app.requested.insert(0, true);

        let generation = app.items_generation;
        let items = app.items.clone();
        let image_metas = app.image_metas.clone();
        let thumbnail_kinds = thumbnail_state_kinds(&app);
        let requested = app.requested.snapshot();
        let cancel = Arc::clone(&app.cancel_token);
        let reload_queue = app.reload_queue.as_ref().map(Arc::clone).unwrap();
        let heavy_io_queue = app.heavy_io_queue.as_ref().map(Arc::clone).unwrap();
        let color_cache = app
            .current_color_cache_map
            .as_ref()
            .map(Arc::clone)
            .unwrap();
        let mut request = manual_navigation_request(&mut app, 0);
        let target = prepared_target(&prepared.entries[1], CollectionResolvedKind::Audio);

        let landing = app
            .install_collection_navigation_root(
                &mut request,
                Arc::clone(&prepared),
                &target,
                false,
                |_, _| {},
            )
            .expect("unchanged root landing");

        assert_eq!(landing.target_idx, 1);
        assert_eq!(landing.remapped_origin_idx, Some(0));
        assert!(!landing.transient_origin);
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.items, items);
        assert_eq!(app.image_metas, image_metas);
        assert_eq!(thumbnail_state_kinds(&app), thumbnail_kinds);
        assert_eq!(app.requested.snapshot(), requested);
        assert_eq!(
            app.auto_aspect.current,
            Some(crate::settings::ThumbAspect::Landscape16x9)
        );
        assert_eq!(app.last_cell_h, 112.5);
        assert_eq!(app.grid_scroll.offset(), 480.0);
        assert_eq!(app.selected, Some(0));
        assert_eq!(app.checked, std::collections::HashSet::from([1]));
        assert!(Arc::ptr_eq(&app.cancel_token, &cancel));
        assert!(Arc::ptr_eq(
            app.reload_queue.as_ref().unwrap(),
            &reload_queue
        ));
        assert!(Arc::ptr_eq(
            app.heavy_io_queue.as_ref().unwrap(),
            &heavy_io_queue
        ));
        assert!(Arc::ptr_eq(
            app.current_color_cache_map.as_ref().unwrap(),
            &color_cache
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn manual_media_navigation_routes_collection_before_its_display_order_argument() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.jpg");
        let second = temp.path().join("second.jpg");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("actual next".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &first,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &second,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.settings.thumb_aspect_auto = true;
        app.auto_aspect.current = Some(crate::settings::ThumbAspect::Landscape16x9);
        app.last_cell_h = 109.0;
        app.grid_scroll.set_position(288.0);
        app.selected = Some(0);
        app.checked.insert(1);
        app.requested.insert(0, true);
        app.fullscreen_idx = Some(0);

        let generation = app.items_generation;
        let items = app.items.clone();
        let thumbnail_kinds = thumbnail_state_kinds(&app);
        let requested = app.requested.snapshot();
        let cancel = Arc::clone(&app.cancel_token);
        let reload_queue = app.reload_queue.as_ref().map(Arc::clone).unwrap();
        let heavy_io_queue = app.heavy_io_queue.as_ref().map(Arc::clone).unwrap();
        let ctx = egui::Context::default();
        app.start_manual_media_navigation(
            &ctx,
            &[], // Collection root owns reader order; a caller's list display order is irrelevant.
            0,
            1,
            false,
            "collection_manual_route_test",
            ManualMediaNavigationLanding::Fullscreen,
        );
        assert!(app.top_level_grid_view.collection_navigation_pending());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.fullscreen_idx != Some(1) {
            assert!(
                std::time::Instant::now() < deadline,
                "actual collection next did not land"
            );
            app.poll_collection_navigation(&ctx);
            assert_eq!(app.items_generation, generation);
            assert_eq!(app.items, items);
            assert_eq!(thumbnail_state_kinds(&app), thumbnail_kinds);
            assert_eq!(app.requested.snapshot(), requested);
            assert_eq!(
                app.auto_aspect.current,
                Some(crate::settings::ThumbAspect::Landscape16x9)
            );
            assert_eq!(app.last_cell_h, 109.0);
            assert_eq!(app.grid_scroll.offset(), 288.0);
            assert_eq!(
                app.selected,
                if app.fullscreen_idx == Some(1) {
                    Some(1)
                } else {
                    Some(0)
                },
                "selection changes only at the intended navigation landing"
            );
            assert_eq!(app.checked, std::collections::HashSet::from([1]));
            assert!(Arc::ptr_eq(&app.cancel_token, &cancel));
            assert!(Arc::ptr_eq(
                app.reload_queue.as_ref().unwrap(),
                &reload_queue
            ));
            assert!(Arc::ptr_eq(
                app.heavy_io_queue.as_ref().unwrap(),
                &heavy_io_queue
            ));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn navigation_root_reuses_only_when_thumbnail_sources_are_identical() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.mp4");
        let second = temp.path().join("second.mp4");
        let sidecar_a = temp.path().join("a.jpg");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        std::fs::write(&sidecar_a, b"a").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("thumb sources".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &first,
                            CollectionResolvedKind::Video,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &second,
                            CollectionResolvedKind::Video,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        let sources_a = CollectionGridThumbnailSources {
            cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::for_identity(None),
            folder_pin_map: Default::default(),
            video_folder_pin_seeds: Default::default(),
            video_sidecars: std::collections::HashMap::from([(
                "video-key".into(),
                sidecar_a.clone(),
            )]),
            video_pin_blobs: Arc::new(std::collections::HashMap::from([(
                first.clone(),
                vec![1, 2, 3],
            )])),
        };
        let prepared_sources_a = prepared_thumbnail_sources(sources_a.clone());
        let identity_a = prepared_sources_a.presentation.identity();
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        let reuse_key = app.collection_grid_prepare_reuse_key(
            prepared.collection_id,
            prepared.collection_revision,
        );
        let page_edit_revision = app.page_edit_revision;
        let edit_items = prepared
            .entries
            .iter()
            .map(|entry| entry.item.clone())
            .collect::<Vec<_>>();
        let edits = super::super::page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
            &edit_items,
            super::super::page_edit_snapshot::PageEditAvailability::default(),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
        let retained_edits = Some(Arc::new(edits.snapshot.clone()));
        let page_identity_index =
            super::super::collection_grid::prepare_collection_page_identity_index(
                &prepared,
                app.settings.file_type_visibility.clone(),
            );
        app.apply_collection_grid_prepared_install(
            CollectionGridPreparedInstall {
                page_identity_index,
                page_edits: Some((edits.snapshot, edits.projection)),
                retained_page_edits: retained_edits,
                page_edit_revision,
                prepared: (*prepared).clone(),
                thumbnail_sources: prepared_sources_a,
                auto_aspect_lookup: None,
                reuse_key,
            },
            None,
        );
        app.auto_aspect.current = Some(crate::settings::ThumbAspect::Landscape16x9);
        let generation = app.items_generation;
        let mut request = manual_navigation_request(&mut app, 0);
        request.root_thumbnail_sources = Some(navigation_sources(
            &app,
            &prepared,
            prepared_thumbnail_sources(sources_a),
        ));
        let target = prepared_target(&prepared.entries[1], CollectionResolvedKind::Video);
        assert!(
            app.install_collection_navigation_root(
                &mut request,
                Arc::clone(&prepared),
                &target,
                false,
                |_, _| {}
            )
            .is_some()
        );
        assert_eq!(app.items_generation, generation);
        assert_eq!(
            app.auto_aspect.current,
            Some(crate::settings::ThumbAspect::Landscape16x9)
        );

        std::fs::write(&sidecar_a, b"same-path-sidecar-updated").unwrap();
        let sidecar_changed = CollectionGridThumbnailSources {
            cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::for_identity(None),
            folder_pin_map: Default::default(),
            video_folder_pin_seeds: Default::default(),
            video_sidecars: std::collections::HashMap::from([(
                "video-key".into(),
                sidecar_a.clone(),
            )]),
            video_pin_blobs: Arc::new(std::collections::HashMap::from([(
                first.clone(),
                vec![1, 2, 3],
            )])),
        };
        let prepared_sidecar_changed = prepared_thumbnail_sources(sidecar_changed);
        let sidecar_changed_identity = prepared_sidecar_changed.presentation.identity();
        request.root_thumbnail_sources = Some(navigation_sources(
            &app,
            &prepared,
            prepared_sidecar_changed,
        ));
        assert!(
            app.install_collection_navigation_root(
                &mut request,
                Arc::clone(&prepared),
                &target,
                false,
                |_, _| {}
            )
            .is_some()
        );
        assert!(app.items_generation > generation);
        let sidecar_generation = app.items_generation;
        assert_ne!(sidecar_changed_identity, identity_a);
        assert_eq!(app.video_thumb_overrides.get("video-key"), Some(&sidecar_a));

        let pin_changed = CollectionGridThumbnailSources {
            cover_auto_crop_scope: crate::cover_auto_crop::CoverAutoCropScope::for_identity(None),
            folder_pin_map: Default::default(),
            video_folder_pin_seeds: Default::default(),
            video_sidecars: std::collections::HashMap::from([(
                "video-key".into(),
                sidecar_a.clone(),
            )]),
            video_pin_blobs: Arc::new(std::collections::HashMap::from([(first, vec![4, 5, 6])])),
        };
        let prepared_pin_changed = prepared_thumbnail_sources(pin_changed);
        let pin_changed_identity = prepared_pin_changed.presentation.identity();
        request.root_thumbnail_sources =
            Some(navigation_sources(&app, &prepared, prepared_pin_changed));
        assert!(
            app.install_collection_navigation_root(
                &mut request,
                prepared,
                &target,
                false,
                |_, _| {}
            )
            .is_some()
        );
        assert!(app.items_generation > sidecar_generation);
        assert_ne!(pin_changed_identity, sidecar_changed_identity);
        assert_eq!(
            app.top_level_grid_view
                .collection_session()
                .and_then(CollectionGridSession::installed_presentation)
                .map(|installed| installed.sources.identity()),
            Some(pin_changed_identity),
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[cfg(windows)]
    #[test]
    fn split_detached_collection_navigation_and_close_leave_the_main_grid_untouched() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first.mp3");
        let second = temp.path().join("second.mp3");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("detached".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &first,
                            CollectionResolvedKind::Audio,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &second,
                            CollectionResolvedKind::Audio,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.settings.thumb_aspect_auto = true;
        app.auto_aspect.current = Some(crate::settings::ThumbAspect::Landscape16x9);
        app.last_cell_h = 111.0;
        app.grid_scroll.set_position(360.0);
        app.selected = Some(0);
        app.checked.insert(1);
        app.requested.insert(0, true);
        app.fullscreen_idx = Some(0);

        let mut request = manual_navigation_request(&mut app, 0);
        let mut detached = app.split_current_context_preserving_main_grid();
        let main_generation = app.items_generation;
        let main_items = app.items.clone();
        let main_thumbnail_kinds = thumbnail_state_kinds(&app);
        let main_requested = app.requested.snapshot();
        let main_cancel = Arc::clone(&app.cancel_token);
        let main_reload_queue = app.reload_queue.as_ref().map(Arc::clone).unwrap();
        let main_heavy_io_queue = app.heavy_io_queue.as_ref().map(Arc::clone).unwrap();
        let main_color_cache = app
            .current_color_cache_map
            .as_ref()
            .map(Arc::clone)
            .unwrap();

        app.swap_viewer_context_bundle(&mut detached);
        request.origin = app
            .collection_root_navigation_origin(0, false)
            .expect("mounted detached navigation origin");
        let target = prepared_target(&prepared.entries[1], CollectionResolvedKind::Audio);
        let landing = app
            .install_collection_navigation_root(
                &mut request,
                Arc::clone(&prepared),
                &target,
                false,
                |_, _| {},
            )
            .expect("detached navigation landing");
        app.fullscreen_idx = Some(landing.target_idx);
        let detached_generation = app.items_generation;
        assert!(detached_generation > main_generation);
        app.swap_viewer_context_bundle(&mut detached);

        assert_eq!(app.fullscreen_idx, None);
        assert_eq!(app.items_generation, main_generation);
        assert_eq!(app.items, main_items);
        assert_eq!(thumbnail_state_kinds(&app), main_thumbnail_kinds);
        assert_eq!(app.requested.snapshot(), main_requested);
        assert_eq!(
            app.auto_aspect.current,
            Some(crate::settings::ThumbAspect::Landscape16x9)
        );
        assert_eq!(app.last_cell_h, 111.0);
        assert_eq!(app.grid_scroll.offset(), 360.0);
        assert_eq!(app.selected, Some(0));
        assert_eq!(app.checked, std::collections::HashSet::from([1]));
        assert!(Arc::ptr_eq(&app.cancel_token, &main_cancel));
        assert!(Arc::ptr_eq(
            app.reload_queue.as_ref().unwrap(),
            &main_reload_queue
        ));
        assert!(Arc::ptr_eq(
            app.heavy_io_queue.as_ref().unwrap(),
            &main_heavy_io_queue
        ));
        assert!(Arc::ptr_eq(
            app.current_color_cache_map.as_ref().unwrap(),
            &main_color_cache
        ));
        app.swap_viewer_context_bundle(&mut detached);
        assert_eq!(app.fullscreen_idx, Some(1));
        assert_eq!(app.items_generation, detached_generation);
        app.swap_viewer_context_bundle(&mut detached);

        drop(detached);
        assert_eq!(app.items_generation, main_generation);
        assert_eq!(
            app.auto_aspect.current,
            Some(crate::settings::ThumbAspect::Landscape16x9)
        );
        assert_eq!(app.grid_scroll.offset(), 360.0);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn same_revision_changed_presentation_reinstalls_the_collection_root() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("page.jpg");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("changed".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &image,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.auto_aspect.current = Some(crate::settings::ThumbAspect::Landscape16x9);
        let generation = app.items_generation;
        let old_cancel = Arc::clone(&app.cancel_token);
        let mut request = manual_navigation_request(&mut app, 0);

        let mut changed_entries = prepared.entries.to_vec();
        changed_entries[0].display_meta = Some((1234, 5678));
        let changed = Arc::new(CollectionPreparedSnapshot {
            removable_missing: Arc::from([]),
            registered_total: prepared.registered_total,
            collection_id: prepared.collection_id,
            collection_revision: prepared.collection_revision,
            collection_name: prepared.collection_name.clone(),
            order_mode: prepared.order_mode,
            standard_sort: prepared.standard_sort,
            auto_aspect_eligible_total: prepared.auto_aspect_eligible_total,
            entries: Arc::from(changed_entries),
        });
        let target = prepared_target(&changed.entries[0], CollectionResolvedKind::Image);

        assert!(
            app.install_collection_navigation_root(
                &mut request,
                changed,
                &target,
                false,
                |_, _| {}
            )
            .is_some()
        );
        assert!(app.items_generation > generation);
        assert!(!Arc::ptr_eq(&app.cancel_token, &old_cancel));
        assert_eq!(app.image_metas, vec![Some((1234, 5678))]);
        app.shutdown_collection_runtime_for_exit();
    }

    fn candidate(
        path: PathBuf,
        kind: CollectionResolvedKind,
    ) -> CollectionNavigationPreflightCandidate {
        let source = crate::collection_store::CollectionSourcePath::from_trusted(&path).unwrap();
        CollectionNavigationPreflightCandidate {
            target: CollectionPreparedNavigationTarget {
                shuffle_round: None,
                entry_id: CollectionEntryId::new(),
                source_key: source.key().clone(),
                source_path: path,
                resolved_kind: kind,
            },
            pdf_password: None,
            want_direction: false,
        }
    }

    #[test]
    fn section1339_collection_epub_failure_keeps_root_and_original_navigation_until_conversion() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let book = temp.path().join("book.epub");
        std::fs::write(&book, b"unconverted EPUB fixture").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("epub-facet.db"));
        app.active_quick_folder_slot = None;
        let created = recv(client.create_collection("EPUB facet".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &book,
                            CollectionResolvedKind::Pdf,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let catalog_deadline = Instant::now() + Duration::from_secs(5);
        while !app.collection_catalog_contains(added.snapshot.collection_id()) {
            assert!(
                Instant::now() < catalog_deadline,
                "catalog must admit the source identity"
            );
            app.poll_collection_ui(&egui::Context::default());
            std::thread::sleep(Duration::from_millis(2));
        }
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.selected = None;
        let route = super::super::FacetRoute::root(super::super::FacetScope::Collection {
            id: prepared.collection_id.to_string(),
            entry: None,
        });
        app.adopt_main_facet_route(route.clone());
        app.settings.facet_filter.exts.insert("epub".into());
        let history = app.folder_nav_history_snapshot();
        let generation = app.items_generation;
        let ctx = egui::Context::default();
        assert!(app.start_collection_outer_grid_navigation(&ctx, true));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(
                Instant::now() < deadline,
                "EPUB actor request did not reach its native preflight worker"
            );
            let pending = app
                .top_level_grid_view
                .take_collection_navigation_pending()
                .expect("the native EPUB request must not finish before its preflight");
            if let CollectionNavigationPending::Preflighting {
                request,
                watch,
                prepared,
                target_kind,
                cancel,
                receiver,
            } = pending
            {
                assert!(app.collection_navigation_request_is_current(&request));
                assert!(request.navigation.is_some());
                let mut ready = receiver
                    .recv_timeout(Duration::from_secs(5))
                    .expect("EPUB preflight worker reply")
                    .expect("EPUB preflight worker succeeds")
                    .expect("unconverted EPUB remains an eligible native target");
                assert_eq!(ready.target.source_path, book);
                assert!(matches!(
                    ready.payload,
                    CollectionNavigationPreflightPayload::PdfOpenFailure(
                        crate::app::PdfOpenFailure::NotConverted
                            | crate::app::PdfOpenFailure::EpubUnavailable(_)
                    )
                ));
                // A lib test has no process-lifetime EPUB startup gate. Its real worker may
                // report EpubUnavailable, whose released handler correctly ends the request.
                // Select the NotConverted reply at this native worker boundary to exercise
                // conversion ownership without installing or changing the global startup gate.
                ready.payload = CollectionNavigationPreflightPayload::PdfOpenFailure(
                    crate::app::PdfOpenFailure::NotConverted,
                );
                let (sender, receiver) = std::sync::mpsc::channel();
                sender.send(Ok(Some(ready))).unwrap();
                app.top_level_grid_view
                    .set_collection_navigation_pending(Some(
                        CollectionNavigationPending::Preflighting {
                            request,
                            watch,
                            prepared,
                            target_kind,
                            cancel,
                            receiver,
                        },
                    ));
                app.poll_collection_navigation(&ctx);
                break;
            }
            app.top_level_grid_view
                .set_collection_navigation_pending(Some(pending));
            app.poll_collection_navigation(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(app.epub_convert_dialog_visible());
        let Some(super::super::HistoryNavigationTransition::Physical(request)) =
            app.top_level_grid_view.history_navigation_transition()
        else {
            panic!("EPUB failure must move to the native typed physical owner");
        };
        assert!(matches!(
            request.intent,
            super::super::PhysicalHistoryIntent::CollectionNavigation { .. }
        ));
        assert_eq!(
            request.navigation.source_location.as_ref().unwrap().route,
            route
        );
        assert!(app.physical_history_source_is_current(request));
        assert_eq!(
            app.items_generation, generation,
            "unconverted target must not reinstall the root"
        );
        assert_eq!(app.folder_nav_history_snapshot(), history);
        assert!(app.facet_filter_active());
        assert_eq!(app.facet_navigation.saved_frame_count(), 0);
        assert!(matches!(
            app.top_level_grid_view
                .collection_session()
                .unwrap()
                .position,
            CollectionGridPosition::Root
        ));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn navigation_preflight_pdf_enqueues_critical() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("foreground.pdf");
        std::fs::write(&path, b"%PDF-1.4\n").unwrap();
        let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
        let (app, _) = start_ready_app(&temp.path().join("collection.db"));
        let mut preflight = app.start_physical_history_preflight(path, None).unwrap();
        let job = pool.take();
        let priority = job.priority();
        job.complete(1);
        let result = await_physical_preflight(&mut preflight);
        assert!(matches!(
            result,
            PhysicalHistoryPreflightPayload::PdfPages(_)
        ));
        assert_eq!(priority, crate::pdf_loader::JobPriority::Critical);
    }

    #[test]
    fn navigation_preflight_collection_candidates_release_each_pdf_and_cancel() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("empty.pdf");
        let second = temp.path().join("next.pdf");
        let never = temp.path().join("never.pdf");
        let first_pool = crate::pdf_loader::TestPdfEnumeratePool::new(&first);
        let second_pool = crate::pdf_loader::TestPdfEnumeratePool::new(&second);
        let cancel = Arc::new(crate::pdf_loader::NavigationPreflightCancel::new());
        let worker_cancel = Arc::clone(&cancel);
        let worker = std::thread::spawn(move || {
            preflight_candidates(
                vec![
                    candidate(first, CollectionResolvedKind::Pdf),
                    candidate(second, CollectionResolvedKind::Pdf),
                    candidate(never, CollectionResolvedKind::Pdf),
                ],
                1,
                false,
                crate::folder_tree::FolderTreeOptions::default(),
                false,
                None,
                &worker_cancel,
                CollectionId::new(),
                1,
                None,
            )
        });
        let first_job = first_pool.take();
        assert_eq!(
            first_job.priority(),
            crate::pdf_loader::JobPriority::Critical
        );
        first_job.complete(0);
        let second_job = second_pool.take();
        assert_eq!(
            second_job.priority(),
            crate::pdf_loader::JobPriority::Critical
        );
        cancel.cancel();
        assert!(matches!(
            worker.join().unwrap(),
            Err(CollectionPrepareError::Cancelled)
        ));
        assert!(second_job.cancelled());
    }

    #[test]
    fn navigation_preflight_password_and_open_failures_keep_existing_payloads() {
        use crate::pdf_loader::PdfReadError;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("errors.pdf");
        std::fs::write(&path, b"%PDF-1.4\n").unwrap();
        let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
        let (app, _) = start_ready_app(&temp.path().join("collection.db"));
        for failure in [
            PdfReadError::PasswordRequired,
            PdfReadError::NotConverted,
            PdfReadError::EpubUnavailable {
                reason: Arc::from("test"),
            },
        ] {
            let mut preflight = app
                .start_physical_history_preflight(path.clone(), None)
                .unwrap();
            let job = pool.take();
            assert_eq!(job.priority(), crate::pdf_loader::JobPriority::Critical);
            job.fail(failure.clone());
            let payload = await_physical_preflight(&mut preflight);
            assert!(matches!(
                (&failure, payload),
                (
                    PdfReadError::PasswordRequired,
                    PhysicalHistoryPreflightPayload::PdfPasswordRequired
                ) | (
                    PdfReadError::NotConverted,
                    PhysicalHistoryPreflightPayload::PdfOpenFailure(
                        super::super::PdfOpenFailure::NotConverted
                    )
                ) | (
                    PdfReadError::EpubUnavailable { .. },
                    PhysicalHistoryPreflightPayload::PdfOpenFailure(
                        super::super::PdfOpenFailure::EpubUnavailable(_)
                    )
                )
            ));
            let worker_path = path.clone();
            let worker = std::thread::spawn(move || {
                preflight_candidates(
                    vec![candidate(worker_path, CollectionResolvedKind::Pdf)],
                    1,
                    false,
                    crate::folder_tree::FolderTreeOptions::default(),
                    false,
                    None,
                    &Arc::new(crate::pdf_loader::NavigationPreflightCancel::new()),
                    CollectionId::new(),
                    1,
                    None,
                )
            });
            pool.take().fail(failure.clone());
            let ready = worker.join().unwrap().unwrap().unwrap();
            assert!(matches!(
                (failure, ready.payload),
                (
                    PdfReadError::PasswordRequired,
                    CollectionNavigationPreflightPayload::PdfPasswordRequired
                ) | (
                    PdfReadError::NotConverted,
                    CollectionNavigationPreflightPayload::PdfOpenFailure(
                        super::super::PdfOpenFailure::NotConverted
                    )
                ) | (
                    PdfReadError::EpubUnavailable { .. },
                    CollectionNavigationPreflightPayload::PdfOpenFailure(
                        super::super::PdfOpenFailure::EpubUnavailable(_)
                    )
                )
            ));
        }
        let mut preflight = app.start_physical_history_preflight(path, None).unwrap();
        pool.take().complete(0);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match preflight.poll() {
                PhysicalHistoryPreflightPoll::Pending => {
                    assert!(Instant::now() < deadline, "physical preflight timed out");
                    std::thread::yield_now();
                }
                PhysicalHistoryPreflightPoll::Failed(error) => {
                    assert!(error.contains("ページがありません"));
                    break;
                }
                PhysicalHistoryPreflightPoll::Ready(_) => panic!("empty PDF must fail preflight"),
            }
        }
    }

    #[test]
    fn navigation_preflight_collection_password_resume_enqueues_critical() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let pdf = temp.path().join("password.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("password".into()).unwrap());
        let snapshot = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &pdf,
                            CollectionResolvedKind::Pdf,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        )
        .snapshot;
        let prepared = prepare_snapshot(&snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .unwrap()
            .clone();
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        let mut request = CollectionNavigationRequest {
            origin: app.collection_outer_navigation_origin(Some(0)).unwrap(),
            action: CollectionNavigationAction::OuterFullscreen {
                fs_idx: 0,
                forward: true,
                resume_slideshow: false,
                native_toast: false,
                queued_steps: 0,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
        request.lease.pause(Instant::now(), "pdf_password_input");
        let watch = client.subscribe().unwrap();
        let revision_wake = CollectionRevisionWake::spawn(&egui::Context::default(), &watch);
        let target = prepared_target(&prepared.entries[0], CollectionResolvedKind::Pdf);
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(
                CollectionNavigationPending::AwaitingPdfPassword {
                    request,
                    watch,
                    revision_wake,
                    prepared,
                    target,
                },
            ));
        assert!(app.resume_collection_pdf_password_request(&pdf, "secret".into(), false));
        let job = pool.take();
        assert_eq!(job.priority(), crate::pdf_loader::JobPriority::Critical);
        job.complete(1);
        let pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap();
        let CollectionNavigationPending::PdfPasswordPreflighting { receiver, .. } = pending else {
            panic!("password preflight must be running");
        };
        assert_eq!(
            receiver
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap()
                .pages
                .len(),
            1
        );
    }

    #[test]
    fn epub_pdf_preflight_keeps_typed_open_failure_for_the_request_owner() {
        let temp = tempfile::TempDir::new().unwrap();
        let source = temp.path().join("book.epub");
        std::fs::write(&source, b"not converted").unwrap();
        let ready = preflight_candidates(
            vec![candidate(source.clone(), CollectionResolvedKind::Pdf)],
            1,
            false,
            crate::folder_tree::FolderTreeOptions::default(),
            false,
            None,
            &Arc::new(crate::pdf_loader::NavigationPreflightCancel::new()),
            CollectionId::new(),
            1,
            None,
        )
        .unwrap()
        .expect("typed EPUB failure must remain an open candidate");
        assert_eq!(ready.target.source_path, source);
        assert!(matches!(
            ready.payload,
            CollectionNavigationPreflightPayload::PdfOpenFailure(
                crate::app::PdfOpenFailure::NotConverted
                    | crate::app::PdfOpenFailure::EpubUnavailable(_)
            )
        ));
    }

    #[test]
    fn collection_preflight_is_finite_and_selects_the_required_existing_media() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::TempDir::new().unwrap();
        let missing = temp.path().join("missing.jpg");
        let first = temp.path().join("first.jpg");
        let second = temp.path().join("second.jpg");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let missing_id = candidate(missing, CollectionResolvedKind::Image)
            .target
            .entry_id;
        let candidates = vec![
            CollectionNavigationPreflightCandidate {
                target: CollectionPreparedNavigationTarget {
                    shuffle_round: None,
                    entry_id: missing_id,
                    source_key: crate::collection_store::CollectionSourcePath::from_trusted(
                        temp.path().join("missing.jpg"),
                    )
                    .unwrap()
                    .key()
                    .clone(),
                    source_path: temp.path().join("missing.jpg"),
                    resolved_kind: CollectionResolvedKind::Image,
                },
                pdf_password: None,
                want_direction: false,
            },
            candidate(first, CollectionResolvedKind::Image),
            candidate(second.clone(), CollectionResolvedKind::Image),
        ];
        let ready = preflight_candidates(
            candidates,
            2,
            false,
            crate::folder_tree::FolderTreeOptions::default(),
            false,
            None,
            &Arc::new(crate::pdf_loader::NavigationPreflightCancel::new()),
            CollectionId::new(),
            1,
            None,
        )
        .unwrap()
        .expect("second existing candidate");
        assert!(crate::folder_tree::path_eq(
            &ready.target.source_path,
            &second
        ));
        assert_eq!(ready.rejected, vec![missing_id]);
    }

    #[test]
    fn collection_preflight_observes_cancellation_before_filesystem_work() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let cancel = Arc::new(crate::pdf_loader::NavigationPreflightCancel::new());
        cancel.cancel();
        let result = preflight_candidates(
            vec![candidate(
                PathBuf::from(r"Z:\never-probed.jpg"),
                CollectionResolvedKind::Image,
            )],
            1,
            false,
            crate::folder_tree::FolderTreeOptions::default(),
            false,
            None,
            &cancel,
            CollectionId::new(),
            1,
            None,
        );
        assert!(matches!(result, Err(CollectionPrepareError::Cancelled)));
    }

    #[test]
    fn pdf_password_wait_pauses_the_same_lease_and_cancel_releases_navigation_lock() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let pdf = temp.path().join("locked.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("password".into()).unwrap());
        let snapshot = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &pdf,
                            CollectionResolvedKind::Pdf,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        )
        .snapshot;
        let prepared = prepare_snapshot(&snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .unwrap()
            .clone();
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.fs_nav_locked_gen = Some(app.items_generation);
        let request_sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let mut origin = app.collection_outer_navigation_origin(Some(0)).unwrap();
        origin.intent_sequence = request_sequence;
        let started = Instant::now();
        let _clock = crate::collection_store::TestReadClock::long_elapsed_since(started);
        let mut request = CollectionNavigationRequest {
            origin,
            action: CollectionNavigationAction::OuterFullscreen {
                fs_idx: 0,
                forward: true,
                resume_slideshow: false,
                native_toast: false,
                queued_steps: 0,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: crate::collection_store::CollectionReadLease::new(
                crate::collection_store::CollectionReadScope::app_global("navigation-test"),
                started,
                "preflight",
            ),
            book_owner: None,
            navigation: None,
        };
        let lease_id = request.lease.request_id();
        request.lease.pause(
            crate::collection_store::TestReadClock::now(),
            "pdf_password_input",
        );
        assert!(
            request
                .lease
                .active_elapsed(crate::collection_store::TestReadClock::now())
                >= crate::collection_store::TestReadClock::LONG_ELAPSED
        );
        let watch = client.subscribe().unwrap();
        let ctx = egui::Context::default();
        let revision_wake = CollectionRevisionWake::spawn(&ctx, &watch);
        let target = prepared_target(&prepared.entries[0], CollectionResolvedKind::Pdf);
        app.pdf_password_request = Some(super::super::PdfPasswordRequest::legacy(pdf.clone()));
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(
                CollectionNavigationPending::AwaitingPdfPassword {
                    request,
                    watch,
                    revision_wake,
                    prepared,
                    target,
                },
            ));

        app.poll_collection_navigation(&ctx);
        assert_eq!(
            app.top_level_grid_view.collection_navigation_poll_delay(),
            None
        );
        assert!(matches!(
            app.top_level_grid_view.collection_navigation_pending_for_test(),
            Some(CollectionNavigationPending::AwaitingPdfPassword { request, .. })
                if request.lease.request_id() == lease_id
                    && request.lease.is_paused()
                    && request.lease.phase() == "pdf_password_input"
        ));
        assert!(app.fs_nav_is_locked());

        let CollectionNavigationPending::AwaitingPdfPassword {
            request,
            watch,
            revision_wake,
            prepared,
            target,
        } = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap()
        else {
            panic!("the password phase still owns its exact target");
        };
        // Submission consumes the visible password request, while the context's typed
        // preflight continues to own the same physical book until adoption/cancellation.
        app.pdf_password_request = None;
        let cancel = Arc::new(crate::pdf_loader::NavigationPreflightCancel::new());
        let (_sender, receiver) = std::sync::mpsc::channel();
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(
                CollectionNavigationPending::PdfPasswordPreflighting {
                    request,
                    watch,
                    prepared,
                    target,
                    password: "password-test".into(),
                    save: false,
                    cancel: Arc::clone(&cancel),
                    receiver,
                },
            ));
        let CollectionNavigationPending::PdfPasswordPreflighting {
            request,
            watch,
            prepared,
            target,
            ..
        } = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap()
        else {
            panic!("the preflight still owns its exact target");
        };
        app.pdf_password_request = Some(super::super::PdfPasswordRequest::legacy(pdf));
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(
                CollectionNavigationPending::AwaitingPdfPassword {
                    request,
                    watch,
                    revision_wake,
                    prepared,
                    target,
                },
            ));

        assert!(app.cancel_collection_pdf_password_request());
        assert!(!app.top_level_grid_view.collection_navigation_pending());
        assert!(!app.fs_nav_is_locked());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn long_running_navigation_keeps_lock_and_history_then_adopts_exact_reply() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("page.png");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("long-running".into()).unwrap());
        let snapshot = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &image,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        )
        .snapshot;
        let prepared = prepare_snapshot(&snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .unwrap()
            .clone();
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.fs_nav_locked_gen = Some(app.items_generation);
        let request_sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let mut origin = app.collection_root_navigation_origin(0, false).unwrap();
        origin.intent_sequence = request_sequence;
        let started = Instant::now();
        let _clock = crate::collection_store::TestReadClock::long_elapsed_since(started);
        let request = CollectionNavigationRequest {
            origin,
            action: CollectionNavigationAction::OuterFullscreen {
                fs_idx: 0,
                forward: true,
                resume_slideshow: false,
                native_toast: false,
                queued_steps: 0,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: crate::collection_store::CollectionReadLease::new(
                crate::collection_store::CollectionReadScope::app_global("navigation-test"),
                started,
                "preflight",
            ),
            book_owner: None,
            navigation: None,
        };
        let request_id = request.lease.request_id();
        let target = prepared_target(&prepared.entries[0], CollectionResolvedKind::Image);
        let (sender, receiver) = std::sync::mpsc::channel();
        let cancel = Arc::new(crate::pdf_loader::NavigationPreflightCancel::new());
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(CollectionNavigationPending::Preflighting {
                request,
                watch: client.subscribe().unwrap(),
                prepared: Arc::clone(&prepared),
                target_kind: CollectionNavigationTargetKind::OuterContainer,
                cancel: Arc::clone(&cancel),
                receiver,
            }));
        let items_generation = app.items_generation;
        let history_len = app.folder_nav_back_stack.len();

        app.poll_collection_navigation(&egui::Context::default());

        assert!(!cancel.load(Ordering::Acquire));
        assert!(matches!(
            app.top_level_grid_view.collection_navigation_pending_for_test(),
            Some(CollectionNavigationPending::Preflighting { request, .. })
                if request.lease.request_id() == request_id
        ));
        assert!(app.fs_nav_is_locked());
        assert_eq!(app.items_generation, items_generation);
        assert_eq!(app.folder_nav_back_stack.len(), history_len);
        assert!(
            app.top_level_grid_view
                .collection_session()
                .and_then(CollectionGridSession::prepared)
                .is_some_and(|current| Arc::ptr_eq(current, &prepared))
        );

        sender
            .send(Ok(Some(CollectionNavigationPreflightReady {
                owner: crate::pdf_loader::LeasedEpubPath::try_new(target.source_path.clone())
                    .unwrap(),
                target,
                payload: CollectionNavigationPreflightPayload::Media,
                rejected: Vec::new(),
            })))
            .unwrap();
        app.poll_collection_navigation(&egui::Context::default());
        assert!(!cancel.load(Ordering::Acquire));
        assert!(!app.top_level_grid_view.collection_navigation_pending());
        assert!(
            app.fs_feedback_toast
                .as_ref()
                .is_none_or(|(text, _, _)| !text.contains("タイムアウト"))
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn password_revision_restart_resumes_same_lease_before_read_admission() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let pdf = temp.path().join("locked.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(
            client
                .create_collection("password-revision".into())
                .unwrap(),
        );
        let snapshot = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &pdf,
                            CollectionResolvedKind::Pdf,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        )
        .snapshot;
        let prepared = prepare_snapshot(&snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.selected = Some(0);
        app.fullscreen_idx = Some(0);
        app.fs_nav_locked_gen = Some(app.items_generation);
        let sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let mut origin = app.collection_outer_navigation_origin(Some(0)).unwrap();
        origin.intent_sequence = sequence;
        let mut request = CollectionNavigationRequest {
            origin,
            action: CollectionNavigationAction::OuterFullscreen {
                fs_idx: 0,
                forward: true,
                resume_slideshow: false,
                native_toast: false,
                queued_steps: 0,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
        let lease_id = request.lease.request_id();
        request.lease.pause(Instant::now(), "pdf_password_input");
        let watch = client.subscribe().unwrap();
        let ctx = egui::Context::default();
        let revision_wake = CollectionRevisionWake::spawn(&ctx, &watch);
        let target = prepared_target(&prepared.entries[0], CollectionResolvedKind::Pdf);
        app.pdf_password_request = Some(super::super::PdfPasswordRequest::legacy(pdf));
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(
                CollectionNavigationPending::AwaitingPdfPassword {
                    request,
                    watch,
                    revision_wake,
                    prepared,
                    target,
                },
            ));
        let _updated = recv(
            client
                .rename_collection(
                    snapshot.collection_id(),
                    snapshot.revision(),
                    "password-revision-updated".into(),
                )
                .unwrap(),
        );

        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            app.poll_collection_navigation(&ctx);
            let resumed = app
                .top_level_grid_view
                .collection_navigation_pending_for_test()
                .is_some_and(|pending| {
                    !matches!(
                        pending,
                        CollectionNavigationPending::AwaitingPdfPassword { .. }
                    ) && pending.request().is_some_and(|request| {
                        request.lease.request_id() == lease_id && !request.lease.is_paused()
                    })
                });
            if resumed {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "revision notice did not resume the paused navigation lease"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            app.top_level_grid_view
                .collection_navigation_poll_delay()
                .is_some()
        );
        assert!(app.fs_nav_is_locked());
        app.cancel_collection_navigation_intent();
        app.poll_collection_navigation(&ctx);
        assert!(!app.fs_nav_is_locked());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_outer_repeats_use_a_bounded_signed_accumulator() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut pending = CollectionNavigationPending::AwaitingOuterContinuation {
            steps: 1,
            fullscreen: true,
            resume_slideshow: false,
            native_toast: false,
        };
        assert!(pending.accumulate_outer(true, true));
        assert!(pending.accumulate_outer(true, false));
        assert!(!pending.accumulate_outer(false, true));
        assert!(matches!(
            pending,
            CollectionNavigationPending::AwaitingOuterContinuation {
                steps: 1,
                fullscreen: true,
                ..
            }
        ));
        for _ in 0..64 {
            assert!(pending.accumulate_outer(true, true));
        }
        assert!(matches!(
            pending,
            CollectionNavigationPending::AwaitingOuterContinuation { steps: 32, .. }
        ));
    }

    #[test]
    fn manual_collection_wrap_handler_lands_at_the_latest_actor_order_endpoints() {
        use crate::ui_fullscreen::FsPageNav;

        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for forward in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let paths = ["a.jpg", "b.jpg", "c.jpg", "d.jpg"].map(|name| temp.path().join(name));
            for path in &paths {
                image::RgbImage::new(90, 160).save(path).unwrap();
            }
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            let created = recv(
                client
                    .create_collection("latest wrap order".into())
                    .unwrap(),
            );
            let registrations = paths
                .iter()
                .map(|path| {
                    crate::collection_store::CollectionRegistration::from_trusted_path(
                        path,
                        CollectionResolvedKind::Image,
                    )
                    .unwrap()
                })
                .collect();
            let added = recv(
                client
                    .add_batch(created.collection_id(), created.revision(), registrations)
                    .unwrap(),
            );
            let prepared = prepare_snapshot(&added.snapshot);
            app.top_level_grid_view.begin(
                TopLevelGridSurface::Collection(CollectionGridIdentity {
                    collection_id: prepared.collection_id,
                }),
                None,
            );
            app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
            app.spread_mode = crate::settings::SpreadMode::Single;
            app.settings.fullscreen_manual_nav_wrap = true;
            app.settings.page_turn_animation_enabled = false;
            let current_idx = if forward { 3 } else { 0 };
            app.fullscreen_idx = Some(current_idx);
            // Keep the current endpoint but change the opposite endpoint in the actor only.
            // The handler must not land at the opposite end of the stale installed order.
            let latest_order = if forward { [1, 0, 2, 3] } else { [0, 3, 1, 2] };
            let entry_ids = latest_order.map(|index| prepared.entries[index].entry_id);
            let latest = recv(
                client
                    .reorder_manual(
                        prepared.collection_id,
                        prepared.collection_revision,
                        entry_ids.to_vec(),
                    )
                    .unwrap(),
            );
            assert_eq!(
                app.top_level_grid_view
                    .collection_session()
                    .unwrap()
                    .prepared()
                    .unwrap()
                    .collection_revision,
                prepared.collection_revision
            );
            let ctx = egui::Context::default();
            let delta = if forward { 1 } else { -1 };
            let nav = app.spread_page_nav(delta);
            assert_eq!(nav, FsPageNav::Delta(delta));
            app.handle_fs_navigation(&ctx, false, false, None, None, None, nav, None, current_idx);
            assert!(app.top_level_grid_view.collection_navigation_pending());
            let deadline = Instant::now() + Duration::from_secs(5);
            while app.top_level_grid_view.collection_navigation_pending() {
                assert!(Instant::now() < deadline, "latest-order wrap did not land");
                app.poll_collection_navigation(&ctx);
                std::thread::sleep(Duration::from_millis(2));
            }
            let target_idx = if forward { 0 } else { 3 };
            let expected_original = if forward { 1 } else { 2 };
            assert_eq!(app.fullscreen_idx, Some(target_idx));
            assert!(
                matches!(&app.items[target_idx], crate::grid_item::GridItem::Image(path)
                if path == &paths[expected_original])
            );
            let installed = app
                .top_level_grid_view
                .collection_session()
                .unwrap()
                .prepared()
                .unwrap();
            assert_eq!(installed.collection_revision, latest.revision());
            assert_eq!(
                installed
                    .entries
                    .iter()
                    .map(|entry| entry.entry_id)
                    .collect::<Vec<_>>(),
                entry_ids
            );
            assert!(app.fs_boundary_hint.is_none());
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    fn manual_collection_wrap_with_one_split_image_changes_slice_without_a_collection_request() {
        use crate::page_split::{PresentationStep, SplitDirection};
        use crate::settings::SpreadMode;
        use crate::ui_fullscreen::{FsPageNav, FsWrapTarget};

        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("landscape.jpg");
        image::RgbImage::new(160, 90).save(&image).unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("split image".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &image,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(prepared, None);
        app.fullscreen_idx = Some(0);
        app.settings.fullscreen_manual_nav_wrap = true;
        app.settings.page_turn_animation_enabled = false;
        app.record_page_dims_for_spread(0, (160, 90));
        app.rotation_cache
            .insert(0, crate::rotation_db::Rotation::None);
        let ctx = egui::Context::default();
        for mode in [SpreadMode::SplitLtr, SpreadMode::SplitRtl] {
            app.spread_mode = mode;
            app.viewer_navigation_caches.invalidate();
            let direction = SplitDirection::from_spread_mode(mode).unwrap();
            let steps = [
                PresentationStep {
                    source_idx: 0,
                    slice: direction.first(),
                },
                PresentationStep {
                    source_idx: 0,
                    slice: direction.second(),
                },
            ];
            for forward in [false, true] {
                let current = if forward { steps[1] } else { steps[0] };
                let target = if forward { steps[0] } else { steps[1] };
                app.fullscreen_page_slice = current.slice;
                assert!(
                    app.collection_root_navigation_origin(0, true).is_some(),
                    "the fixture must be eligible for collection-root navigation"
                );
                let sequence = app.top_level_grid_view.collection_navigation_sequence();
                let nav = app.spread_page_nav(if forward { 1 } else { -1 });
                assert_eq!(
                    nav,
                    FsPageNav::Wrap(FsWrapTarget {
                        idx: 0,
                        slice: Some(target.slice),
                        forward,
                    })
                );
                app.handle_fs_navigation(&ctx, false, false, None, None, None, nav, None, 0);
                assert_eq!(app.fullscreen_idx, Some(0));
                assert_eq!(app.fullscreen_page_slice, target.slice);
                assert!(app.fs_boundary_hint.is_none());
                assert!(!app.top_level_grid_view.collection_navigation_pending());
                assert_eq!(
                    app.top_level_grid_view.collection_navigation_sequence(),
                    sequence,
                    "same-source wrapping must not issue a collection request"
                );
            }
        }
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn manual_collection_wrap_without_another_display_unit_finishes_at_the_boundary() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        for case in ["image", "video", "audio", "spread", "missing"] {
            let temp = tempfile::tempdir().unwrap();
            let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
            let (extension, kind) = match case {
                "video" => ("mp4", CollectionResolvedKind::Video),
                "audio" => ("mp3", CollectionResolvedKind::Audio),
                _ => ("jpg", CollectionResolvedKind::Image),
            };
            let current = temp.path().join(format!("current.{extension}"));
            let other = temp.path().join("other.jpg");
            std::fs::write(&current, b"current fixture").unwrap();
            std::fs::write(&other, b"other fixture").unwrap();
            let mut registrations = vec![
                crate::collection_store::CollectionRegistration::from_trusted_path(&current, kind)
                    .unwrap(),
            ];
            if matches!(case, "spread" | "missing") {
                registrations.push(
                    crate::collection_store::CollectionRegistration::from_trusted_path(
                        &other,
                        CollectionResolvedKind::Image,
                    )
                    .unwrap(),
                );
            }
            let created = recv(client.create_collection(case.into()).unwrap());
            let added = recv(
                client
                    .add_batch(created.collection_id(), created.revision(), registrations)
                    .unwrap(),
            );
            let prepared = prepare_snapshot(&added.snapshot);
            app.top_level_grid_view.begin(
                TopLevelGridSurface::Collection(CollectionGridIdentity {
                    collection_id: prepared.collection_id,
                }),
                None,
            );
            app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
            app.fullscreen_idx = Some(0);
            if case == "missing" {
                std::fs::remove_file(&other).unwrap();
            }
            let ctx = egui::Context::default();
            for delta in [-1, 1] {
                app.fs_boundary_hint = None;
                let mut origin = app.collection_root_navigation_origin(0, false).unwrap();
                if case == "spread" {
                    origin.anchor.as_mut().unwrap().partner =
                        Some(App::collection_navigation_identity_at(&prepared, 1).unwrap());
                }
                origin.intent_sequence = app
                    .top_level_grid_view
                    .advance_collection_navigation_sequence();
                assert!(app.enqueue_collection_navigation(
                    &ctx,
                    origin,
                    CollectionNavigationAction::Manual {
                        fs_idx: 0,
                        delta,
                        queued_steps: 0,
                        display_unit_step: true,
                        landing: ManualMediaNavigationLanding::Fullscreen,
                        page_landing: None,
                        still_only: false,
                        wrap: true,
                    }
                ));
                let deadline = Instant::now() + Duration::from_secs(5);
                while app.top_level_grid_view.collection_navigation_pending() {
                    assert!(
                        Instant::now() < deadline,
                        "{case}, {delta}: navigation did not finish"
                    );
                    app.poll_collection_navigation(&ctx);
                    std::thread::sleep(Duration::from_millis(2));
                }
                assert_eq!(app.fullscreen_idx, Some(0), "{case}, {delta}");
                assert!(
                    matches!(app.fs_boundary_hint,
                        Some(crate::ui_fullscreen::FsBoundaryHint::Edge { at_end, .. }) if at_end == (delta > 0)
                    ),
                    "{case}, {delta}: an exhausted manual wrap must emit its boundary hint"
                );
            }
            app.shutdown_collection_runtime_for_exit();
        }
    }

    #[test]
    fn manual_request_repeats_merge_only_when_wrap_matches() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        for wrap in [false, true] {
            let mut request =
                cancellation_slideshow_request(&app, app.collection_grid_context_id());
            request.action = CollectionNavigationAction::Manual {
                fs_idx: 0,
                delta: 1,
                queued_steps: 0,
                display_unit_step: true,
                landing: ManualMediaNavigationLanding::Fullscreen,
                page_landing: None,
                still_only: true,
                wrap,
            };
            let mut pending = CollectionNavigationPending::RequestNeeded {
                request,
                watch: Some(client.subscribe().unwrap()),
            };
            assert!(!pending.accumulate_manual(
                1,
                ManualMediaNavigationLanding::Fullscreen,
                true,
                true,
                !wrap,
            ));
            assert!(pending.accumulate_manual(
                1,
                ManualMediaNavigationLanding::Fullscreen,
                true,
                true,
                wrap,
            ));
            assert!(
                matches!(pending.action(), Some(CollectionNavigationAction::Manual {
                queued_steps: 1, wrap: active_wrap, ..
            }) if *active_wrap == wrap)
            );
        }
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn manual_repeats_queue_while_the_previous_landing_is_pending() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let target_path = PathBuf::from(r"C:\collection\target.jpg");
        let source =
            crate::collection_store::CollectionSourcePath::from_trusted(&target_path).unwrap();
        let mut pending = CollectionNavigationPending::AwaitingManualContinuation {
            steps: 0,
            landing: ManualMediaNavigationLanding::Fullscreen,
            page_landing: None,
            display_unit_step: true,
            still_only: true,
            wrap: false,
            stamp: CollectionNavigationContinuationStamp {
                context_id: super::super::viewer_context_registry::ViewerContextId::for_test(7),
                collection_id: CollectionId::new(),
                surface_generation: 11,
                items_generation: 13,
                intent_sequence: 17,
                target_idx: 2,
                target: CollectionNavigationEntryIdentity {
                    entry_id: CollectionEntryId::new(),
                    source_key: source.key().clone(),
                },
            },
        };

        assert!(pending.accumulate_manual(
            1,
            ManualMediaNavigationLanding::Fullscreen,
            true,
            true,
            false
        ));
        assert!(!pending.accumulate_manual(
            1,
            ManualMediaNavigationLanding::Fullscreen,
            true,
            true,
            true,
        ));
        assert!(pending.accumulate_manual(
            1,
            ManualMediaNavigationLanding::Fullscreen,
            true,
            true,
            false
        ));
        pending.set_intent_sequence(18);
        assert!(!pending.accumulate_manual(
            -1,
            ManualMediaNavigationLanding::Fullscreen,
            true,
            true,
            false,
        ));
        assert!(matches!(
            pending,
            CollectionNavigationPending::AwaitingManualContinuation {
                steps: 2,
                stamp: CollectionNavigationContinuationStamp {
                    intent_sequence: 18,
                    ..
                },
                ..
            }
        ));
    }

    #[test]
    fn manual_landing_queue_uses_its_stamp_when_the_presenter_index_is_transient() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let image = temp.path().join("target.jpg");
        std::fs::write(&image, b"image").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("landing".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &image,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.fullscreen_idx = Some(0);
        let sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let target = CollectionNavigationEntryIdentity {
            entry_id: prepared.entries[0].entry_id,
            source_key: prepared.entries[0].source_key.clone(),
        };
        let context_id = app.collection_grid_context_id();
        let surface_generation = app.top_level_grid_view.generation();
        let items_generation = app.items_generation;
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(
                CollectionNavigationPending::AwaitingManualContinuation {
                    steps: 0,
                    landing: ManualMediaNavigationLanding::Fullscreen,
                    page_landing: None,
                    display_unit_step: false,
                    still_only: false,
                    wrap: true,
                    stamp: CollectionNavigationContinuationStamp {
                        context_id,
                        collection_id: prepared.collection_id,
                        surface_generation,
                        items_generation,
                        intent_sequence: sequence,
                        target_idx: 0,
                        target,
                    },
                },
            ));

        assert!(app.start_collection_manual_navigation(
            &egui::Context::default(),
            1,
            1,
            ManualMediaNavigationLanding::Fullscreen,
            true,
        ));
        let pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap();
        assert!(matches!(
            &pending,
            CollectionNavigationPending::AwaitingManualContinuation {
                steps: 1,
                wrap: true,
                stamp: CollectionNavigationContinuationStamp { target_idx: 0, .. },
                ..
            }
        ));
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(pending));
        app.settings.fullscreen_manual_nav_wrap = false;
        app.poll_collection_navigation(&egui::Context::default());
        let pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap();
        assert!(
            matches!(
                pending.action(),
                Some(CollectionNavigationAction::Manual { wrap: true, .. })
            ),
            "queued input must retain its captured wrap after the setting changes"
        );
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    #[cfg(windows)]
    fn changed_manual_wrap_replaces_queued_input_from_the_pending_native_landing() {
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let paths = [temp.path().join("old.mp4"), temp.path().join("target.mp4")];
        for path in &paths {
            std::fs::write(path, b"video fixture").unwrap();
        }
        let registrations = paths
            .iter()
            .map(|path| {
                crate::collection_store::CollectionRegistration::from_trusted_path(
                    path,
                    CollectionResolvedKind::Video,
                )
                .unwrap()
            })
            .collect();
        let created = recv(client.create_collection("native landing".into()).unwrap());
        let added = recv(
            client
                .add_batch(created.collection_id(), created.revision(), registrations)
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        let ctx = egui::Context::default();
        for previous_wrap in [false, true] {
            for caller_idx in [0, 2] {
                // Index 0 is the old presenter and now identifies a different prepared entry;
                // index 2 represents an old order that was longer than the latest root.
                app.fullscreen_idx = Some(0);
                let sequence = app
                    .top_level_grid_view
                    .advance_collection_navigation_sequence();
                let now = Instant::now();
                app.native_video_fast_swap_pending =
                    Some(super::super::NativeVideoFastSwapPending {
                        target_idx: 1,
                        target_path: paths[1].clone(),
                        source_epoch: 1,
                        started_at: now,
                        deadline: now + Duration::from_secs(5),
                        parked_live_window_id: None,
                    });
                let stamp = CollectionNavigationContinuationStamp {
                    context_id: app.collection_grid_context_id(),
                    collection_id: prepared.collection_id,
                    surface_generation: app.top_level_grid_view.generation(),
                    items_generation: app.items_generation,
                    intent_sequence: sequence,
                    target_idx: 1,
                    target: App::collection_navigation_identity_at(&prepared, 1).unwrap(),
                };
                app.top_level_grid_view
                    .set_collection_navigation_pending(Some(
                        CollectionNavigationPending::AwaitingManualContinuation {
                            steps: 3,
                            landing: ManualMediaNavigationLanding::NativeVideo,
                            page_landing: None,
                            display_unit_step: false,
                            still_only: false,
                            wrap: previous_wrap,
                            stamp,
                        },
                    ));
                let wrap = !previous_wrap;
                assert!(
                    app.start_collection_manual_navigation(
                        &ctx,
                        caller_idx,
                        1,
                        ManualMediaNavigationLanding::NativeVideo,
                        wrap,
                    ),
                    "a changed wrap policy must remain owned by the collection landing"
                );
                // Polling during the swap must keep the new intent without issuing a request
                // against either the transient presenter index or the unfinished target.
                app.poll_collection_navigation(&ctx);
                let pending = app
                    .top_level_grid_view
                    .take_collection_navigation_pending()
                    .unwrap();
                assert!(
                    matches!(&pending,
                        CollectionNavigationPending::AwaitingManualContinuation {
                            steps: 1, wrap: active_wrap,
                            stamp: CollectionNavigationContinuationStamp { target_idx: 1, intent_sequence, .. },
                            ..
                        } if *active_wrap == wrap && *intent_sequence != sequence
                    ),
                    "the new input replaces the three old queued steps"
                );
                app.top_level_grid_view
                    .set_collection_navigation_pending(Some(pending));
                app.native_video_fast_swap_pending = None;
                app.fullscreen_idx = Some(1);
                app.poll_collection_navigation(&ctx);
                let pending = app
                    .top_level_grid_view
                    .take_collection_navigation_pending()
                    .unwrap();
                let request = pending.request().unwrap();
                assert!(matches!(&request.action,
                    CollectionNavigationAction::Manual { fs_idx: 1, delta: 1, queued_steps: 0, wrap: active_wrap, .. }
                    if *active_wrap == wrap
                ));
                assert_eq!(
                    request.origin.anchor.as_ref().unwrap().primary.entry_id,
                    prepared.entries[1].entry_id
                );
            }
        }
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn replacing_a_surface_retires_its_fullscreen_navigation_lock_once() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut view = super::super::top_level_grid_view::TopLevelGridView::default();
        let initial_sequence = view.collection_navigation_sequence();
        view.set_collection_navigation_pending(Some(
            CollectionNavigationPending::AwaitingOuterContinuation {
                steps: 1,
                fullscreen: true,
                resume_slideshow: false,
                native_toast: false,
            },
        ));

        view.begin(TopLevelGridSurface::Folder, None);

        assert!(!view.collection_navigation_pending());
        assert_ne!(view.collection_navigation_sequence(), initial_sequence);
        assert!(view.take_collection_navigation_retired_fs_lock());
        assert!(!view.take_collection_navigation_retired_fs_lock());
    }

    #[test]
    #[cfg(windows)]
    fn now_playing_collection_eof_terminal_errors_and_cancellations_respect_request_owner() {
        use crate::effetune::NowPlayingOwner;
        use crate::video::{PlaybackStartOrigin, VideoContinuousMode, VideoPlayer};
        for kind in ["music", "video", "audio_mode"] {
            for terminal in [
                "read_error",
                "disconnected",
                "prepare_error",
                "deleted",
                "deleted_disconnected",
                "deleted_deferred",
                "deleted_admission",
                "cancelled",
                "superseded",
                "context",
                "player",
                "seek",
            ] {
                let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
                let temp = tempfile::tempdir().unwrap();
                let (mut app, client) = start_ready_app(&temp.path().join("eof.db"));
                let created = recv(client.create_collection("eof".into()).unwrap());
                let collection_id = created.collection_id();
                app.top_level_grid_view.begin(
                    TopLevelGridSurface::Collection(CollectionGridIdentity { collection_id }),
                    None,
                );
                let path = temp.path().join("failed-eof.mp3");
                app.items = vec![if kind == "music" {
                    super::super::GridItem::Audio(path.clone())
                } else {
                    super::super::GridItem::Video(path.clone())
                }];
                app.fullscreen_idx = Some(0);
                if kind == "audio_mode" {
                    app.video_audio_mode = Some(0);
                }
                app.video_continuous_mode = VideoContinuousMode::ContinuousLoop;
                let player = VideoPlayer::local_ready_disconnected_for_test(path);
                player.bind_playback_viewer_context(app.projected_viewer_context_id().serial());
                player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
                let identity = player.media_identity();
                let success = player.take_playback_success().unwrap();
                player.set_loop_enabled(false);
                player.mark_eof_for_test(30.0);
                let serial = player.current_seek_serial();
                app.fs_cache.insert(
                    0,
                    super::super::FsCacheEntry::Video {
                        player: Box::new(player),
                        load_seq: 0,
                    },
                );
                app.publish_mounted_local_now_playing(&[(0, identity, success)]);
                assert_eq!(
                    app.effetune.now_playing_owner(),
                    Some(NowPlayingOwner::Local(identity))
                );
                app.video_continuous_last_eof = Some((0, serial));
                let action = match kind {
                    "music" => CollectionNavigationAction::MusicContinuousEof {
                        fs_idx: 0,
                        seek_serial: serial,
                        player_identity: identity,
                        wraps: true,
                    },
                    "video" => CollectionNavigationAction::VideoContinuousEof {
                        fs_idx: 0,
                        seek_serial: serial,
                        player_identity: identity,
                        wraps: true,
                    },
                    "audio_mode" => CollectionNavigationAction::VideoAudioModeContinuousEof {
                        fs_idx: 0,
                        seek_serial: serial,
                        player_identity: identity,
                        wraps: true,
                    },
                    _ => unreachable!(),
                };
                let mut request = CollectionNavigationRequest {
                    origin: CollectionNavigationOrigin {
                        grid_source: CollectionNavigationGridSource::Root,
                        context_id: app.collection_grid_context_id(),
                        collection_id,
                        surface_generation: app.top_level_grid_view.generation(),
                        items_generation: app.items_generation,
                        intent_sequence: app.top_level_grid_view.collection_navigation_sequence(),
                        anchor: None,
                    },
                    action,
                    slideshow_visible_entries: None,
                    root_thumbnail_sources: None,
                    perf_started_at: None,
                    lease: navigation_test_lease(),
                    book_owner: None,
                    navigation: None,
                };
                assert!(app.collection_navigation_request_is_current(&request));
                let revision = app.effetune.now_playing_snapshot_for_test().revision;
                let ctx = egui::Context::default();
                match terminal {
                    "deleted"
                    | "deleted_disconnected"
                    | "deleted_deferred"
                    | "deleted_admission" => {
                        app.top_level_grid_view
                            .collection_session_mut()
                            .unwrap()
                            .load = CollectionGridLoadState::Deleted { installed: None };
                        assert!(!app.collection_navigation_request_is_current(&request));
                        assert!(app.collection_navigation_request_owner_is_current(&request));
                    }
                    "superseded" => {
                        app.top_level_grid_view
                            .advance_collection_navigation_sequence();
                    }
                    "context" => {
                        request.origin.context_id = super::super::ViewerContextId::for_test(
                            app.projected_viewer_context_id().serial() + 100,
                        );
                    }
                    "player" => {
                        let replacement = VideoPlayer::local_ready_disconnected_for_test(
                            temp.path().join("replacement.mp3"),
                        );
                        replacement.mark_eof_for_test(30.0);
                        app.fs_cache.insert(
                            0,
                            super::super::FsCacheEntry::Video {
                                player: Box::new(replacement),
                                load_seq: 0,
                            },
                        );
                    }
                    "seek" => {
                        if let Some(super::super::FsCacheEntry::Video { player, .. }) =
                            app.fs_cache.get(&0)
                        {
                            player.seek(
                                0.0,
                                crate::video::SeekPlayback::PreserveIntent,
                                crate::video::SeekOrigin::User,
                            );
                        }
                    }
                    _ => {}
                }
                if terminal == "deleted_deferred" {
                    app.top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::RequestNeeded {
                                request,
                                watch: None,
                            },
                        ));
                    app.poll_collection_navigation(&ctx);
                } else if terminal == "deleted_admission" {
                    app.start_or_defer_collection_navigation(&ctx, request, None);
                } else if matches!(terminal, "prepare_error" | "cancelled") {
                    let (sender, receiver) = std::sync::mpsc::channel();
                    if terminal == "cancelled" {
                        sender.send(Err(CollectionPrepareError::Cancelled)).unwrap();
                    }
                    drop(sender);
                    app.top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::Preparing {
                                request,
                                watch: client.subscribe().unwrap(),
                                exact_revision: created.revision(),
                                cancel: Arc::new(AtomicBool::new(false)),
                                receiver,
                            },
                        ));
                    app.poll_collection_navigation(&ctx);
                } else if matches!(terminal, "disconnected" | "deleted_disconnected") {
                    let (sender, receiver) = crossbeam_channel::unbounded();
                    drop(sender);
                    app.top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::Snapshot {
                                request,
                                watch: client.subscribe().unwrap(),
                                receiver,
                            },
                        ));
                    app.poll_collection_navigation(&ctx);
                } else {
                    if terminal == "deleted" {
                        app.finish_collection_navigation_request_without_target(&ctx, &request);
                    } else {
                        app.finish_collection_navigation_read_error(
                            &ctx,
                            &request,
                            "fixture failure",
                        );
                    }
                }
                let is_failure = matches!(
                    terminal,
                    "read_error"
                        | "disconnected"
                        | "prepare_error"
                        | "deleted"
                        | "deleted_disconnected"
                        | "deleted_deferred"
                        | "deleted_admission"
                );
                assert_eq!(
                    app.effetune.now_playing_owner().is_none(),
                    is_failure,
                    "{kind}/{terminal}"
                );
                assert_eq!(
                    app.video_continuous_last_eof,
                    is_failure.then_some((0, serial)),
                    "{kind}/{terminal}"
                );
                if !is_failure {
                    assert_eq!(
                        app.effetune.now_playing_snapshot_for_test().revision,
                        revision,
                        "{kind}/{terminal}"
                    );
                }
                app.shutdown_collection_runtime_for_exit();
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn now_playing_collection_same_source_eof_reuses_start_and_final_tail_clears() {
        use crate::effetune::NowPlayingOwner;
        use crate::video::{PlaybackStartOrigin, VideoContinuousMode, VideoPlayer};
        let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("single.mp3");
        std::fs::write(&path, b"identity-only fixture").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("single.db"));
        let created = recv(client.create_collection("single".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &path,
                            CollectionResolvedKind::Audio,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.fullscreen_idx = Some(0);
        app.video_continuous_mode = VideoContinuousMode::ContinuousLoop;
        let player = VideoPlayer::local_ready_disconnected_for_test(path.clone());
        player.bind_playback_viewer_context(app.projected_viewer_context_id().serial());
        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        let identity = player.media_identity();
        let success = player.take_playback_success().unwrap();
        player.mark_eof_for_test(30.0);
        let serial = player.current_seek_serial();
        app.fs_cache.insert(
            0,
            super::super::FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        app.publish_mounted_local_now_playing(&[(0, identity, success)]);
        let revision = app.effetune.now_playing_snapshot_for_test().revision;
        let mut request = manual_navigation_request(&mut app, 0);
        request.action = CollectionNavigationAction::MusicContinuousEof {
            fs_idx: 0,
            seek_serial: serial,
            player_identity: identity,
            wraps: true,
        };
        // handle_music_continuous_eof claims this generation before enqueueing navigation.
        app.video_continuous_last_eof = Some((0, serial));
        let target = prepared_target(&prepared.entries[0], CollectionResolvedKind::Audio);
        assert!(app.collection_navigation_exact_target_is_current(&request, &prepared, &target));
        app.reconcile_local_now_playing();
        assert_eq!(
            app.effetune.now_playing_owner(),
            Some(NowPlayingOwner::Local(identity))
        );
        app.commit_collection_navigation(
            &egui::Context::default(),
            request,
            client.subscribe().unwrap(),
            prepared,
            CollectionNavigationPreflightReady {
                owner: crate::pdf_loader::LeasedEpubPath::try_new(path).unwrap(),
                target,
                payload: CollectionNavigationPreflightPayload::Media,
                rejected: vec![],
            },
        );
        let Some(super::super::FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&0) else {
            panic!()
        };
        assert_eq!(player.current_seek_serial(), serial + 1);
        player.complete_seek_for_test(0.0);
        assert!(player.take_playback_success().is_none());
        app.publish_mounted_local_now_playing(&[]);
        assert_eq!(
            app.effetune.now_playing_snapshot_for_test().revision,
            revision
        );
        let Some(super::super::FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&0) else {
            panic!()
        };
        player.mark_eof_for_test(30.0);
        let serial = player.current_seek_serial();
        app.finish_collection_navigation_without_target(
            &egui::Context::default(),
            &CollectionNavigationAction::MusicContinuousEof {
                fs_idx: 0,
                seek_serial: serial,
                player_identity: identity,
                wraps: false,
            },
        );
        assert_eq!(app.effetune.now_playing_owner(), None);
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn commit_barrier_restarts_when_revision_changes_after_preflight() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("a.jpg");
        let second = temp.path().join("b.jpg");
        std::fs::write(&first, b"first").unwrap();
        std::fs::write(&second, b"second").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
        let created = recv(client.create_collection("before".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &first,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &second,
                            CollectionResolvedKind::Image,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.fullscreen_idx = Some(0);
        app.fs_nav_locked_gen = Some(app.items_generation);
        let sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let mut origin = app.collection_root_navigation_origin(0, false).unwrap();
        origin.intent_sequence = sequence;
        let request = CollectionNavigationRequest {
            origin,
            action: CollectionNavigationAction::Manual {
                fs_idx: 0,
                delta: 1,
                queued_steps: 0,
                display_unit_step: false,
                landing: ManualMediaNavigationLanding::Fullscreen,
                page_landing: None,
                still_only: false,
                wrap: false,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
        let request_id = request.lease.request_id();
        let expected_action = request.action.clone();
        let target_entry = prepared.entries[1].clone();
        let target = CollectionPreparedNavigationTarget {
            shuffle_round: None,
            entry_id: target_entry.entry_id,
            source_key: target_entry.source_key,
            source_path: target_entry.source_path,
            resolved_kind: CollectionResolvedKind::Image,
        };
        let watch = client.subscribe().unwrap();
        let baseline = watch
            .take_latest()
            .expect("new watch carries the current catalog baseline");
        assert_eq!(
            baseline
                .collection_revisions
                .iter()
                .find_map(|(id, revision)| {
                    (*id == prepared.collection_id).then_some(*revision)
                }),
            Some(prepared.collection_revision)
        );
        let renamed = recv(
            client
                .rename_collection(
                    prepared.collection_id,
                    prepared.collection_revision,
                    "after".into(),
                )
                .unwrap(),
        );
        assert!(renamed.revision() > prepared.collection_revision);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while !watch.has_pending() {
            assert!(
                std::time::Instant::now() < deadline,
                "revision watch was not published after the rename reply"
            );
            std::thread::yield_now();
        }
        let installed_generation = app.items_generation;
        let history_len = app.folder_nav_back_stack.len();
        let installed_prepared = Arc::clone(
            app.top_level_grid_view
                .collection_session()
                .and_then(CollectionGridSession::prepared)
                .expect("the original collection presentation stays installed"),
        );

        app.commit_collection_navigation(
            &egui::Context::default(),
            request,
            watch,
            Arc::clone(&prepared),
            CollectionNavigationPreflightReady {
                owner: crate::pdf_loader::LeasedEpubPath::try_new(target.source_path.clone())
                    .unwrap(),
                target,
                payload: CollectionNavigationPreflightPayload::Media,
                rejected: Vec::new(),
            },
        );

        assert_eq!(app.items_generation, installed_generation);
        assert_eq!(app.folder_nav_back_stack.len(), history_len);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(app.fs_nav_is_locked());
        assert!(
            app.top_level_grid_view
                .collection_session()
                .and_then(CollectionGridSession::prepared)
                .is_some_and(|current| Arc::ptr_eq(current, &installed_prepared))
        );
        let mut pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .expect("revision change keeps the navigation request pending");
        assert!(matches!(
            &pending,
            CollectionNavigationPending::RequestNeeded { request, .. }
                if request.lease.request_id() == request_id
                    && request.origin.intent_sequence == sequence
                    && request.action == expected_action
        ));
        if let CollectionNavigationPending::RequestNeeded { request, .. } = &mut pending {
            request.lease.force_due_for_test(Instant::now());
        }
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(pending));
        app.poll_collection_navigation(&egui::Context::default());
        assert!(matches!(
            app.top_level_grid_view.take_collection_navigation_pending(),
            Some(CollectionNavigationPending::Snapshot { request, .. })
                if request.lease.request_id() == request_id
        ));
        assert!(app.fs_nav_is_locked());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn intent_sequence_rejects_a_fullscreen_index_aba() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let mut app = App::from_settings_for_test(
            crate::settings::Settings::default(),
            crate::app::tests::AiRuntimeFixture::NotStarted,
        );
        let collection_id = CollectionId::new();
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity { collection_id }),
            None,
        );
        app.items.push(crate::app::GridItem::Image(PathBuf::from(
            r"C:\collection\a.jpg",
        )));
        app.fullscreen_idx = Some(0);
        let sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let request = CollectionNavigationRequest {
            origin: CollectionNavigationOrigin {
                grid_source: CollectionNavigationGridSource::Root,
                context_id: app.collection_grid_context_id(),
                collection_id,
                surface_generation: app.top_level_grid_view.generation(),
                items_generation: app.items_generation,
                intent_sequence: sequence,
                anchor: None,
            },
            action: CollectionNavigationAction::Manual {
                fs_idx: 0,
                delta: 1,
                queued_steps: 0,
                display_unit_step: false,
                landing: ManualMediaNavigationLanding::Fullscreen,
                page_landing: None,
                still_only: false,
                wrap: false,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
        assert!(app.collection_navigation_request_is_current(&request));

        app.cancel_collection_navigation_intent();
        app.fullscreen_idx = None;
        app.fullscreen_idx = Some(0);

        assert!(!app.collection_navigation_request_is_current(&request));
    }

    #[test]
    fn root_grid_selection_change_rejects_an_inflight_outer_request() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        std::fs::write(first.join("page.jpg"), b"first").unwrap();
        std::fs::write(second.join("page.jpg"), b"second").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("selection.db"));
        let created = recv(client.create_collection("selection".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &first,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &second,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.selected = Some(0);
        let mut origin = app.collection_outer_navigation_origin(None).unwrap();
        origin.intent_sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let request = CollectionNavigationRequest {
            origin,
            action: CollectionNavigationAction::OuterGrid {
                forward: true,
                queued_steps: 0,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: None,
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
        assert!(app.collection_navigation_request_is_current(&request));

        let previous = app
            .top_level_grid_view
            .collection_session()
            .and_then(CollectionGridSession::prepared)
            .cloned()
            .unwrap();
        app.apply_collection_grid_prepared(Arc::clone(&prepared), Some(previous));
        assert_ne!(app.items_generation, request.origin.items_generation);
        assert!(app.collection_navigation_request_is_current(&request));

        app.selected = Some(1);
        assert!(!app.collection_navigation_request_is_current(&request));

        app.selected = Some(0);
        let first_entry = &prepared.entries[0];
        app.commit_collection_grid_source_open(
            CollectionGridViewportAnchor {
                entry_id: first_entry.entry_id,
                source_key: first_entry.source_key.clone(),
            },
            first.clone(),
        );
        assert!(!app.collection_navigation_request_is_current(&request));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn transferred_archive_owner_is_rejected_after_its_intent_is_cancelled() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second.rar");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::write(first.join("page.jpg"), b"first").unwrap();
        std::fs::write(&second, b"archive").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("owner.db"));
        let created = recv(client.create_collection("owner".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &first,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &second,
                            CollectionResolvedKind::ConvertibleArchive,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.selected = Some(0);
        let mut origin = app.collection_outer_navigation_origin(None).unwrap();
        origin.intent_sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let request = CollectionNavigationRequest {
            origin,
            action: CollectionNavigationAction::OuterGrid {
                forward: true,
                queued_steps: 0,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: Some(installed_navigation_sources(&app)),
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
        let target_entry = &prepared.entries[1];
        let target = CollectionPreparedNavigationTarget {
            shuffle_round: None,
            entry_id: target_entry.entry_id,
            source_key: target_entry.source_key.clone(),
            source_path: target_entry.source_path.clone(),
            resolved_kind: CollectionResolvedKind::ConvertibleArchive,
        };
        let owner = PreparedCollectionPhysicalNavigation {
            request,
            watch: client.subscribe().unwrap(),
            root: Arc::clone(&prepared),
            target,
            presentation: PreparedCollectionPresentation::Continuing {
                restore_video_tile: false,
            },
        };
        assert!(owner.root_install_ready());
        assert!(owner.is_current(&app));

        app.cancel_collection_navigation_intent();
        assert!(!owner.is_current(&app));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn transferred_archive_owner_allows_the_grid_watch_to_catch_up_to_its_exact_revision() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second.rar");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::write(first.join("page.jpg"), b"first").unwrap();
        std::fs::write(&second, b"archive").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("owner-revision.db"));
        let created = recv(client.create_collection("owner revision".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &first,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &second,
                            CollectionResolvedKind::ConvertibleArchive,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        app.selected = Some(0);
        let previous_revision = prepared.collection_revision.saturating_sub(1);
        {
            let session = app.top_level_grid_view.collection_session_mut().unwrap();
            session.accepted_revision = previous_revision;
            session.wanted_revision = previous_revision;
        }
        let mut origin = app.collection_outer_navigation_origin(None).unwrap();
        origin.intent_sequence = app
            .top_level_grid_view
            .advance_collection_navigation_sequence();
        let request = CollectionNavigationRequest {
            origin,
            action: CollectionNavigationAction::OuterGrid {
                forward: true,
                queued_steps: 0,
            },
            slideshow_visible_entries: None,
            root_thumbnail_sources: Some(installed_navigation_sources(&app)),
            perf_started_at: None,
            lease: navigation_test_lease(),
            book_owner: None,
            navigation: None,
        };
        let target_entry = &prepared.entries[1];
        let target = CollectionPreparedNavigationTarget {
            shuffle_round: None,
            entry_id: target_entry.entry_id,
            source_key: target_entry.source_key.clone(),
            source_path: target_entry.source_path.clone(),
            resolved_kind: CollectionResolvedKind::ConvertibleArchive,
        };
        let owner = PreparedCollectionPhysicalNavigation {
            request,
            watch: client.subscribe().unwrap(),
            root: Arc::clone(&prepared),
            target,
            presentation: PreparedCollectionPresentation::Continuing {
                restore_video_tile: false,
            },
        };
        assert!(owner.root_install_ready());

        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .wanted_revision = prepared.collection_revision;
        assert!(owner.is_current(&app));

        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .wanted_revision = prepared.collection_revision + 1;
        assert!(!owner.is_current(&app));
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_physical_zip_uses_child_dfs_before_resuming_outer_order() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("first.zip");
        let next = temp.path().join("second");
        std::fs::write(&zip_path, b"fixture identity").unwrap();
        std::fs::create_dir_all(&next).unwrap();
        std::fs::write(next.join("page.jpg"), b"next").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("zip-child.db"));
        let created = recv(client.create_collection("zip child".into()).unwrap());
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &zip_path,
                            CollectionResolvedKind::Zip,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &next,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.collection_catalog_contains(prepared.collection_id) {
            assert!(
                Instant::now() < deadline,
                "the created Collection must reach the native catalogue"
            );
            app.poll_collection_ui(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        let first = &prepared.entries[0];
        app.commit_collection_grid_source_open(
            CollectionGridViewportAnchor {
                entry_id: first.entry_id,
                source_key: first.source_key.clone(),
            },
            zip_path.clone(),
        );
        let entries = ["root.jpg", "book-a/page.jpg", "book-b/page.jpg"]
            .into_iter()
            .map(|entry_name| crate::zip_loader::ZipImageEntry {
                entry_name: entry_name.into(),
                uncompressed_size: 0,
                mtime: 0,
                container_ancestry: Vec::new(),
            })
            .collect();
        app.current_folder = Some(zip_path.clone());
        app.zip_nav = Some(crate::zip_tree::ZipNavState::new(Arc::new(
            crate::zip_tree::ZipTree::build(zip_path.clone(), entries),
        )));
        assert!(
            app.folder_nav_current_entry().is_some(),
            "the accepted Collection source must own a current typed history entry"
        );
        app.zip_nav_show_current_level(crate::app::StartupListIntent::ExplicitList);
        assert!(
            app.items.iter().any(|item| matches!(item,
            crate::grid_item::GridItem::ZipImage { entry_name, .. } if entry_name == "root.jpg")),
            "the native root ZIP level must materialize before child DFS: {:?}",
            app.items
        );
        app.fullscreen_idx = app
            .items
            .iter()
            .position(|item| matches!(item, crate::grid_item::GridItem::ZipImage { entry_name, .. } if entry_name == "root.jpg"));
        let fs_idx = app
            .fullscreen_idx
            .expect("the root ZIP page is the fullscreen source");

        app.handle_fullscreen_ctrl_nav_context(&ctx, fs_idx, true, false);

        assert!(app.items.iter().any(|item| {
            matches!(item, crate::grid_item::GridItem::ZipImage { entry_name, .. } if entry_name == "book-a/page.jpg")
        }));
        assert!(!app.top_level_grid_view.collection_navigation_pending());

        app.finish_fs_navigation_sequence(super::super::FsNavigationSequenceFinish::RequestFailed);
        app.zip_nav.as_mut().unwrap().enter("book-b/");
        app.zip_nav_show_current_level(crate::app::StartupListIntent::ExplicitList);
        app.fullscreen_idx = Some(0);
        app.handle_fullscreen_ctrl_nav_context(&ctx, 0, true, false);
        assert!(app.top_level_grid_view.collection_navigation_pending());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn detached_collection_zip_uses_child_dfs_before_resuming_outer_order() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("first.zip");
        let next = temp.path().join("second");
        std::fs::write(&zip_path, b"fixture identity").unwrap();
        std::fs::create_dir_all(&next).unwrap();
        std::fs::write(next.join("page.jpg"), b"next").unwrap();
        let (mut app, client) = start_ready_app(&temp.path().join("detached-zip-child.db"));
        let created = recv(
            client
                .create_collection("detached zip child".into())
                .unwrap(),
        );
        let added = recv(
            client
                .add_batch(
                    created.collection_id(),
                    created.revision(),
                    vec![
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &zip_path,
                            CollectionResolvedKind::Zip,
                        )
                        .unwrap(),
                        crate::collection_store::CollectionRegistration::from_trusted_path(
                            &next,
                            CollectionResolvedKind::Folder,
                        )
                        .unwrap(),
                    ],
                )
                .unwrap(),
        );
        let prepared = prepare_snapshot(&added.snapshot);
        let ctx = egui::Context::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.collection_catalog_contains(prepared.collection_id) {
            assert!(
                Instant::now() < deadline,
                "the created Collection must reach the native catalogue"
            );
            app.poll_collection_ui(&ctx);
            std::thread::sleep(Duration::from_millis(2));
        }
        let first = &prepared.entries[0];
        app.top_level_grid_view.begin(
            TopLevelGridSurface::Folder,
            Some(TopLevelGridRestore::Collection(
                super::super::top_level_grid_view::CollectionGridRestore {
                    identity: CollectionGridIdentity {
                        collection_id: prepared.collection_id,
                    },
                    revision_at_open: prepared.collection_revision,
                    viewport_anchor: Some(CollectionGridViewportAnchor {
                        entry_id: first.entry_id,
                        source_key: first.source_key.clone(),
                    }),
                    return_to: None,
                },
            )),
        );
        let entries = ["root.jpg", "book-a/page.jpg", "book-b/page.jpg"]
            .into_iter()
            .map(|entry_name| crate::zip_loader::ZipImageEntry {
                entry_name: entry_name.into(),
                uncompressed_size: 0,
                mtime: 0,
                container_ancestry: Vec::new(),
            })
            .collect();
        app.current_folder = Some(zip_path.clone());
        app.zip_nav = Some(crate::zip_tree::ZipNavState::new(Arc::new(
            crate::zip_tree::ZipTree::build(zip_path, entries),
        )));
        assert!(
            app.folder_nav_current_entry().is_some(),
            "the accepted Collection source must own a current typed history entry"
        );
        app.zip_nav_show_current_level(crate::app::StartupListIntent::ExplicitList);
        assert!(
            app.items.iter().any(|item| matches!(item,
            crate::grid_item::GridItem::ZipImage { entry_name, .. } if entry_name == "root.jpg")),
            "the native root ZIP level must materialize before child DFS: {:?}",
            app.items
        );
        app.fullscreen_idx = app
            .items
            .iter()
            .position(|item| matches!(item, crate::grid_item::GridItem::ZipImage { entry_name, .. } if entry_name == "root.jpg"));
        let fs_idx = app
            .fullscreen_idx
            .expect("the root ZIP page is the fullscreen source");

        app.handle_fullscreen_ctrl_nav_context(&ctx, fs_idx, true, false);

        assert!(app.items.iter().any(|item| {
            matches!(item, crate::grid_item::GridItem::ZipImage { entry_name, .. } if entry_name == "book-a/page.jpg")
        }));
        assert!(!app.top_level_grid_view.collection_navigation_pending());

        app.finish_fs_navigation_sequence(super::super::FsNavigationSequenceFinish::RequestFailed);
        app.zip_nav.as_mut().unwrap().enter("book-b/");
        app.zip_nav_show_current_level(crate::app::StartupListIntent::ExplicitList);
        app.fullscreen_idx = Some(0);
        app.handle_fullscreen_ctrl_nav_context(&ctx, 0, true, false);
        assert!(app.top_level_grid_view.collection_navigation_pending());
        app.shutdown_collection_runtime_for_exit();
    }

    #[test]
    fn collection_intents_derive_media_filter_tail_and_history_class() {
        let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
        let manual = CollectionNavigationAction::Manual {
            fs_idx: 2,
            delta: -1,
            queued_steps: 0,
            display_unit_step: false,
            landing: ManualMediaNavigationLanding::Fullscreen,
            page_landing: None,
            still_only: true,
            wrap: false,
        };
        assert_eq!(manual.direction(), CollectionNavigationDirection::Backward);
        assert_eq!(
            manual.target_kind(),
            CollectionNavigationTargetKind::StillImage
        );
        assert_eq!(manual.tail(), CollectionNavigationTail::Stop);
        assert!(!manual.is_media_eof());
        assert_eq!(manual.history_trigger(), HistoryTrigger::UserChosen);
        let mut wrapping_manual = manual.clone();
        if let CollectionNavigationAction::Manual { wrap, .. } = &mut wrapping_manual {
            *wrap = true;
        }
        assert_eq!(
            wrapping_manual.tail(),
            CollectionNavigationTail::WrapExcludingCurrent
        );

        let eof = CollectionNavigationAction::MusicContinuousEof {
            fs_idx: 4,
            seek_serial: 9,
            player_identity: 0,
            wraps: true,
        };
        assert_eq!(eof.target_kind(), CollectionNavigationTargetKind::Audio);
        assert_eq!(eof.tail(), CollectionNavigationTail::Loop);
        assert!(eof.is_media_eof());
        assert_eq!(eof.history_trigger(), HistoryTrigger::AutoAdvance);
    }

    #[cfg(windows)]
    fn assert_collection_pdf_password_reentry(success: Option<bool>, reject_adoption: bool) {
        use crate::app::external_open::MainReturn;
        use crate::app::external_view_dialog::test_effects::Scope;
        for main_state in [MainReturn::Tray, MainReturn::Minimize, MainReturn::Keep] {
            for dedicated in [false, true] {
                let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
                let temp = tempfile::tempdir().unwrap();
                let path = temp.path().join("collection-password.pdf");
                std::fs::write(&path, b"%PDF-1.4\n").unwrap();
                let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&path);
                let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
                app.active_quick_folder_slot = None;
                let created = recv(
                    client
                        .create_collection("password transition".into())
                        .unwrap(),
                );
                let snapshot = recv(
                    client
                        .add_batch(
                            created.collection_id(),
                            created.revision(),
                            vec![
                                crate::collection_store::CollectionRegistration::from_trusted_path(
                                    &path,
                                    CollectionResolvedKind::Pdf,
                                )
                                .unwrap(),
                            ],
                        )
                        .unwrap(),
                )
                .snapshot;
                let prepared = prepare_snapshot(&snapshot);
                app.top_level_grid_view.begin(
                    TopLevelGridSurface::Collection(CollectionGridIdentity {
                        collection_id: prepared.collection_id,
                    }),
                    None,
                );
                app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
                let prepared = app
                    .top_level_grid_view
                    .collection_session()
                    .and_then(CollectionGridSession::prepared)
                    .unwrap()
                    .clone();
                app.selected = Some(0);
                app.fullscreen_idx = Some(0);
                app.viewer_presentation = if dedicated {
                    crate::app::ViewerPresentation::Fullscreen
                } else {
                    crate::app::ViewerPresentation::MainWindow
                };
                app.window_visible = main_state != MainReturn::Tray;
                let request = CollectionNavigationRequest {
                    origin: app.collection_outer_navigation_origin(Some(0)).unwrap(),
                    action: CollectionNavigationAction::OuterFullscreen {
                        fs_idx: 0,
                        forward: true,
                        resume_slideshow: false,
                        native_toast: false,
                        queued_steps: 0,
                    },
                    slideshow_visible_entries: None,
                    // Production preparation always supplies this owner before preflight.
                    root_thumbnail_sources: (!reject_adoption)
                        .then(|| installed_navigation_sources(&app)),
                    perf_started_at: None,
                    lease: navigation_test_lease(),
                    book_owner: Some(
                        crate::pdf_loader::LeasedEpubPath::try_new(path.clone()).unwrap(),
                    ),
                    navigation: None,
                };
                let target = prepared_target(&prepared.entries[0], CollectionResolvedKind::Pdf);
                let ready = CollectionNavigationPreflightReady {
                    target,
                    owner: crate::pdf_loader::LeasedEpubPath::try_new(path.clone()).unwrap(),
                    payload: CollectionNavigationPreflightPayload::PdfPasswordRequired,
                    rejected: Vec::new(),
                };
                if reject_adoption {
                    app.pdf_current_password = Some("source-session".into());
                    let mut request = request;
                    // This request has no prepared root-thumbnail owner, so admission refuses it.
                    let rejected = app.prepare_collection_outer_physical_adoption(
                        &mut request,
                        &prepared,
                        &ready.target,
                        PhysicalHistoryPreflightPayload::PdfPages(
                            vec![crate::pdf_loader::PdfPageEntry {
                                page_num: 0,
                                mtime: 1,
                                file_size: 10,
                            }]
                            .into(),
                        ),
                        Some(super::super::PdfOpenPassword::entered(
                            "new-entered".into(),
                            false,
                        )),
                        super::super::StartupListIntent::ExplicitList,
                    );
                    assert!(rejected.is_none());
                    assert!(
                        app.pdf_current_password.as_deref() == Some("source-session"),
                        "source credential changed on refusal"
                    );
                    continue;
                }
                let ctx = egui::Context::default();
                let mut raw = egui::RawInput::default();
                raw.viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .minimized = Some(main_state == MainReturn::Minimize);
                let effects = Scope::new();
                let mut seed = Some((request, prepared, ready));
                ctx.run_pass(raw.clone(), |ctx| {
                    if let Some((request, prepared, ready)) = seed.take() {
                        app.commit_collection_navigation(
                            ctx,
                            request,
                            client.subscribe().unwrap(),
                            prepared,
                            ready,
                        );
                    }
                })
                .drop_without_applying_deltas();
                let expected = usize::from(main_state != MainReturn::Keep);
                let events = effects.take();
                assert_eq!(events.len(), expected, "initial {main_state:?}/{dedicated}");
                assert!(app.pdf_password_request.is_some());
                ctx.run_pass(raw.clone(), |ctx| app.poll_collection_navigation(ctx))
                    .drop_without_applying_deltas();
                assert!(effects.take().is_empty());
                if let Some(save) = success {
                    assert!(crate::data_dir::get().as_path() == app.tmp.path());
                    app.pdf_passwords.set(&path, "stale-saved");
                    app.current_folder = Some(temp.path().join("source-a.pdf"));
                    app.pdf_current_password = Some("source-session".into());
                    assert!(app.retry_pdf_password_dialog_request("new-entered".into(), save));
                    pool.take().complete(1);
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while app.current_folder.as_deref() != Some(path.as_path()) {
                        assert!(
                            Instant::now() < deadline,
                            "collection adoption did not settle"
                        );
                        ctx.run_pass(raw.clone(), |ctx| app.poll_collection_navigation(ctx))
                            .drop_without_applying_deltas();
                        std::thread::yield_now();
                    }
                    app.finish_page_identity_preparation_for_test();
                    // The list is adopted with the typed value, not the stale saved one.
                    assert!(app.pdf_current_password.as_deref() == Some("new-entered"));
                    let expected_saved = save.then_some("new-entered");
                    assert!(app.pdf_passwords.get(&path).as_deref() == expected_saved);
                    assert!(
                        crate::pdf_passwords::PdfPasswordStore::load()
                            .get(&path)
                            .as_deref()
                            == expected_saved
                    );
                    continue;
                }
                // Section 1.1242: a rejected candidate must not clear the source session.
                app.pdf_current_password = Some("mounted-source-session".into());
                assert!(app.retry_pdf_password_dialog_request("wrong".into(), false));
                assert!(app.pdf_current_password.as_deref() == Some("mounted-source-session"));
                pool.take()
                    .fail(crate::pdf_loader::PdfReadError::PasswordRequired);
                let deadline = Instant::now() + Duration::from_secs(5);
                while app.pdf_password_request.is_none() {
                    assert!(
                        Instant::now() < deadline,
                        "collection validation did not return to password wait"
                    );
                    ctx.run_pass(raw.clone(), |ctx| app.poll_collection_navigation(ctx))
                        .drop_without_applying_deltas();
                    std::thread::yield_now();
                }
                assert_eq!(
                    effects.take().len(),
                    expected,
                    "validation {main_state:?}/{dedicated}"
                );
                assert_eq!(app.fullscreen_idx, Some(0));
                assert!(app.pdf_current_password.as_deref() == Some("mounted-source-session"));
                assert!(app.cancel_pdf_password_dialog_request());
                assert!(app.pdf_current_password.as_deref() == Some("mounted-source-session"));
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn section1463_collection_pdf_navigation_and_validation_reentry_foreground_once() {
        assert_collection_pdf_password_reentry(None, false);
    }

    #[cfg(windows)]
    #[test]
    fn pdf_password_1244_collection_retry_save_survives_adoption_and_store_reload() {
        assert_collection_pdf_password_reentry(Some(true), false);
    }

    #[cfg(windows)]
    #[test]
    fn pdf_password_1244_collection_retry_without_save_adopts_input_and_removes_stale_value() {
        assert_collection_pdf_password_reentry(Some(false), false);
    }

    #[cfg(windows)]
    #[test]
    fn pdf_password_1244_collection_adoption_refusal_preserves_source_password() {
        assert_collection_pdf_password_reentry(None, true);
    }

    #[cfg(windows)]
    #[test]
    fn section1463_collection_history_child_pdf_password_uses_the_shared_waiting_destination() {
        use crate::app::external_open::MainReturn;
        use crate::app::external_view_dialog::test_effects::Scope;
        use crate::app::top_level_grid_view::CollectionGridRestore;
        use crate::app::{
            CollectionHistoryPhase, CollectionHistoryTransition, HistoryNavigationTransition,
            MainHistoryOperation, MainListSourceProof,
        };
        for main_state in [MainReturn::Tray, MainReturn::Minimize, MainReturn::Keep] {
            for dedicated in [false, true] {
                let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
                let temp = tempfile::tempdir().unwrap();
                let path = temp.path().join("history-password.pdf");
                std::fs::write(&path, b"%PDF-1.4\n").unwrap();
                let (mut app, client) = start_ready_app(&temp.path().join("collection.db"));
                app.active_quick_folder_slot = None;
                let created = recv(client.create_collection("history password".into()).unwrap());
                let snapshot = recv(
                    client
                        .add_batch(
                            created.collection_id(),
                            created.revision(),
                            vec![
                                crate::collection_store::CollectionRegistration::from_trusted_path(
                                    &path,
                                    CollectionResolvedKind::Pdf,
                                )
                                .unwrap(),
                            ],
                        )
                        .unwrap(),
                )
                .snapshot;
                let ctx = egui::Context::default();
                let deadline = Instant::now() + Duration::from_secs(10);
                while !app.collection_catalog_contains(snapshot.collection_id()) {
                    assert!(Instant::now() < deadline);
                    app.poll_collection_ui(&ctx);
                    std::thread::yield_now();
                }
                let root = CollectionGridRestore {
                    identity: CollectionGridIdentity {
                        collection_id: snapshot.collection_id(),
                    },
                    revision_at_open: snapshot.revision(),
                    viewport_anchor: None,
                    return_to: None,
                };
                let mut preparation = app.start_collection_history_prepare(root.clone()).unwrap();
                let install = loop {
                    assert!(Instant::now() < deadline);
                    match app.poll_collection_history_prepare(&mut preparation) {
                        crate::app::collection_grid::CollectionHistoryPreparePoll::Ready(
                            install,
                        ) => break install,
                        crate::app::collection_grid::CollectionHistoryPreparePoll::Pending => {
                            std::thread::yield_now()
                        }
                        crate::app::collection_grid::CollectionHistoryPreparePoll::Failed(
                            error,
                        ) => panic!("{error}"),
                    }
                };
                if dedicated {
                    app.items = vec![crate::grid_item::GridItem::Image(
                        temp.path().join("source.png"),
                    )];
                    app.fullscreen_idx = Some(0);
                    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
                    app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
                        owner: app.projected_viewer_context_id(),
                        generation: app.fs_viewport_generation,
                        recreate_after_hide: false,
                    });
                }
                let navigation = app.capture_main_list_navigation(
                    MainHistoryOperation::Direct(crate::app::DirectNavigationPurpose::Navigation),
                    MainListSourceProof::Row,
                );
                app.top_level_grid_view
                    .set_history_navigation_transition(Some(
                        HistoryNavigationTransition::Collection(CollectionHistoryTransition {
                            request_id: 1463011,
                            target: crate::app::FolderNavHistoryTarget::Collection(root.clone()),
                            target_owner: None,
                            classified_kind: Some(crate::app::OpenPathKind::File),
                            navigation,
                            return_to: None,
                            phase: CollectionHistoryPhase::ChildPreflighting {
                                prepared: install,
                                target: crate::app::collection_grid::CollectionHistoryChildTarget {
                                    root,
                                    root_source_path: path.clone(),
                                    visible_path: path,
                                    kind: CollectionResolvedKind::Pdf,
                                },
                                preflight: PhysicalHistoryPreflight::ready_for_test(
                                    PhysicalHistoryPreflightPayload::PdfPasswordRequired,
                                ),
                                pdf_password_submission: None,
                            },
                        }),
                    ));
                app.window_visible = main_state != MainReturn::Tray;
                let mut raw = egui::RawInput::default();
                raw.viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .minimized = Some(main_state == MainReturn::Minimize);
                let effects = Scope::new();
                ctx.run_pass(raw.clone(), |ctx| {
                    app.poll_history_navigation_transition_for_test(ctx)
                })
                .drop_without_applying_deltas();
                let destination = app
                    .main_context_dialog_viewport(crate::app::MainContextDialog::Document)
                    .unwrap();
                let expected = if main_state == MainReturn::Keep {
                    Vec::new()
                } else {
                    vec![(main_state, destination)]
                };
                assert_eq!(effects.take(), expected);
                assert!(app.pdf_password_request.is_some());
                assert!(matches!(
                    app.top_level_grid_view.history_navigation_transition(),
                    Some(HistoryNavigationTransition::Collection(
                        CollectionHistoryTransition {
                            phase: CollectionHistoryPhase::ChildPdfPassword { .. },
                            ..
                        }
                    ))
                ));
                ctx.run_pass(raw, |ctx| {
                    app.poll_history_navigation_transition_for_test(ctx)
                })
                .drop_without_applying_deltas();
                assert!(effects.take().is_empty());
            }
        }
    }
}
