//! ★固定 (Snapshot Lock) 機能の App メソッド群。
//!
//! 型定義・正規化純関数は [`crate::snapshot`] にあり、ここは App との結合
//! (= state 切替・filter 比較・owner lookup) を担当する。
//!
//! 設計: [docs/star-lock-snapshot-design.md](../../docs/star-lock-snapshot-design.md)

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::app::{App, DirectoryScanRoute, FsPageTransfer};
use crate::grid_item::GridItem;
use crate::snapshot::{
    FilterState, SnapshotEntry, SnapshotKey, SnapshotSourceLabel, SnapshotState, is_inside_fs,
    snapshot_entry_from_grid_item, snapshot_key_from_grid_item, snapshot_key_from_path,
};

/// An open viewer belongs to one concrete item identity while `App::items` is replaced.
///
/// `old_to_new` is deliberately built from exact [`SnapshotKey`] equality. It is not the
/// owner-entry relation used by cross-container navigation: a `ZipImage` must never turn into
/// its `ZipFile` container merely because both share a path prefix.
pub(crate) struct SnapshotViewerIndexSwap {
    policy: ViewerIndexSwapPolicy,
    old_items_generation: u64,
    old_fullscreen_idx: usize,
    new_fullscreen_idx: usize,
    old_to_new: HashMap<usize, usize>,
    preserved_fs_page: Option<FsPageTransfer>,
    opened_media_path: Option<PathBuf>,
    current_owns_global_media_indices: bool,
    restart_marker_thumb_decode: Option<PathBuf>,
    #[cfg(windows)]
    last_sync_stamp_new_idx: Option<usize>,
    #[cfg(windows)]
    last_sync_stamp_existed: bool,
}

/// A snapshot transition changes the browsing surface; membership publication
/// only remaps identities in the same surface and keeps live input ownership.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewerIndexSwapPolicy {
    Snapshot,
    Membership,
}

#[derive(Clone, Copy)]
enum SnapshotSubfolderRestoreSlot {
    FavSearch,
    GlobalSearch,
    Expansion,
}

/// Copied snapshot input, carried by the existing context-owned classification request.
/// Native generation and entry identity prevent a completion from opening a replacement lock.
pub(super) struct SnapshotArchiveCacheOpen {
    source: SnapshotArchiveSourceProof,
    destination: SnapshotArchiveCacheDestination,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SnapshotArchiveSourceProof {
    generation_id: u64,
    key: crate::snapshot::SnapshotKey,
    kind: crate::snapshot::SnapshotEntryKind,
    target: crate::snapshot::SnapshotTarget,
}

pub(crate) struct SnapshotEntryOpenContinuation {
    source: SnapshotArchiveSourceProof,
    pub(super) move_kind: SnapshotEntryMove,
    pub(super) rescans: usize,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum SnapshotSlideshowResume {
    No,
    WhilePlaying,
    HandedOff,
}

impl SnapshotSlideshowResume {
    fn for_admission(requested: bool, shuffle_active: bool) -> Self {
        if !requested {
            Self::No
        } else if shuffle_active {
            Self::HandedOff
        } else {
            Self::WhilePlaying
        }
    }

    fn should_resume(self, playing: bool) -> bool {
        match self {
            Self::No => false,
            Self::WhilePlaying => playing,
            Self::HandedOff => true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum SnapshotEntryMove {
    Fullscreen {
        request_id: u64,
        resume_slideshow: SnapshotSlideshowResume,
        history_trigger: super::HistoryTrigger,
    },
    GridToLeaf {
        history_trigger: super::HistoryTrigger,
    },
    GridOnly,
}

impl SnapshotEntryMove {
    pub(super) fn is_grid(self) -> bool {
        !matches!(self, Self::Fullscreen { .. })
    }
}

impl SnapshotEntryOpenContinuation {
    pub(super) fn perf_extras(&self) -> (&'static str, &'static str, bool, usize) {
        match self.move_kind {
            SnapshotEntryMove::Fullscreen {
                resume_slideshow, ..
            } => (
                "fullscreen",
                "open",
                !matches!(resume_slideshow, SnapshotSlideshowResume::No),
                self.rescans,
            ),
            SnapshotEntryMove::GridToLeaf { .. } => ("grid", "open", false, self.rescans),
            SnapshotEntryMove::GridOnly => ("grid", "grid", false, self.rescans),
        }
    }
}

impl SnapshotArchiveSourceProof {
    pub(super) fn allows_leaf_container_open(&self, app: &App, path: &Path) -> bool {
        let container = match &self.target {
            crate::snapshot::SnapshotTarget::ZipImage { zip_path, .. } => Some(zip_path),
            crate::snapshot::SnapshotTarget::PdfPage { pdf_path, .. } => Some(pdf_path),
            _ => None,
        };
        self.is_current(app)
            && container.is_some_and(|container| crate::path_key::eq_keep_drive(container, path))
    }

    pub(super) fn is_current(&self, app: &App) -> bool {
        app.snapshot.as_ref().is_some_and(|snapshot| {
            app.is_snapshot_active()
                && snapshot.generation_id == self.generation_id
                && snapshot.membership.get(&self.key).is_some_and(|idx| {
                    snapshot.items.get(*idx).is_some_and(|entry| {
                        entry.key == self.key
                            && entry.kind == self.kind
                            && entry.target == self.target
                    })
                })
        })
    }
}

impl SnapshotArchiveCacheOpen {
    pub(super) fn source_proof(&self) -> SnapshotArchiveSourceProof {
        self.source.clone()
    }

    pub(super) fn opens_entry(&self) -> bool {
        matches!(
            self.destination,
            SnapshotArchiveCacheDestination::Entry { .. }
        )
    }
}

enum SnapshotArchiveCacheDestination {
    Entry {
        resume_slideshow: SnapshotSlideshowResume,
        history_trigger: crate::app::HistoryTrigger,
    },
    Grid,
}

/// The producer states who owns completion; callers must not infer it from pending fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SnapshotEntryOpen {
    /// No snapshot reader was opened or handed off. A general classification/conversion
    /// may still load a grid; callers finish the reader's navigation failure in either case.
    Refused,
    OpenedHere,
    HandedOff,
}

impl SnapshotEntryOpen {
    fn accepted(self) -> bool {
        self != Self::Refused
    }

    fn handoff(accepted: bool) -> Self {
        if accepted {
            Self::HandedOff
        } else {
            Self::Refused
        }
    }
}

impl App {
    fn snapshot_entry_source_proof(&self, entry_idx: usize) -> Option<SnapshotArchiveSourceProof> {
        let snapshot = self.snapshot.as_ref()?;
        let entry = snapshot.items.get(entry_idx)?;
        Some(SnapshotArchiveSourceProof {
            generation_id: snapshot.generation_id,
            key: entry.key.clone(),
            kind: entry.kind,
            target: entry.target.clone(),
        })
    }

    fn snapshot_entry_uses_worker_scan(&self, kind: crate::snapshot::SnapshotEntryKind) -> bool {
        use crate::snapshot::SnapshotEntryKind;
        self.main_folder_history_available()
            && !self.navigation_scope.is_detached_physical()
            && matches!(
                kind,
                SnapshotEntryKind::Image
                    | SnapshotEntryKind::Video
                    | SnapshotEntryKind::Audio
                    | SnapshotEntryKind::Folder
            )
    }

    fn start_snapshot_entry_scan(
        &mut self,
        entry_idx: usize,
        path: PathBuf,
        grid_only: bool,
        resume_slideshow: bool,
        history_trigger: super::HistoryTrigger,
    ) -> bool {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return false;
        };
        let Some(entry) = snapshot.items.get(entry_idx) else {
            return false;
        };
        let source = SnapshotArchiveSourceProof {
            generation_id: snapshot.generation_id,
            key: entry.key.clone(),
            kind: entry.kind,
            target: entry.target.clone(),
        };
        // Capture the painted unit before admission can retire the old navigation owner.
        // This is drawing data only; no close request or ROOT focus is issued.
        let presentation = self.fullscreen_idx.map(|_| {
            self.capture_fullscreen_close_return_presentation()
                .expect("main snapshot reader must have a presentation owner")
        });
        let move_kind = if let Some(presentation) = presentation.as_ref() {
            SnapshotEntryMove::Fullscreen {
                request_id: presentation.request_id,
                resume_slideshow: SnapshotSlideshowResume::for_admission(
                    resume_slideshow,
                    self.slideshow_shuffle_active(),
                ),
                history_trigger,
            }
        } else if grid_only {
            SnapshotEntryMove::GridOnly
        } else {
            SnapshotEntryMove::GridToLeaf { history_trigger }
        };
        let admission = self.start_folder_open_scan_with_restore_and_navigation_at_stage(
            path,
            super::FolderOpenScanPurpose::SnapshotEntryOpen(Box::new(
                SnapshotEntryOpenContinuation {
                    source,
                    move_kind,
                    rescans: 0,
                },
            )),
            None,
            None,
            super::MainListRequestStage::Admission,
        );
        if admission == super::FolderOpenScanAdmission::Refused {
            // The entry caller finishes refused reader navigation; a grid request owns no lock.
            if resume_slideshow {
                self.schedule_next_slideshow_from_now();
            }
            return false;
        }
        if let Some(presentation) = presentation {
            self.begin_snapshot_entry_navigation_sequence(&presentation);
        }
        if matches!(
            move_kind,
            SnapshotEntryMove::Fullscreen {
                resume_slideshow: SnapshotSlideshowResume::HandedOff,
                ..
            }
        ) {
            self.retire_slideshow_playback();
        }
        true
    }

    pub(super) fn resume_snapshot_entry_scan(
        &mut self,
        path: PathBuf,
        scan: super::ScannedDir,
        call: SnapshotEntryOpenContinuation,
        navigation: Option<super::MainListNavigation>,
    ) {
        let fullscreen_current = match call.move_kind {
            SnapshotEntryMove::Fullscreen { request_id, .. } => {
                self.fullscreen_idx.is_some()
                    && self.snapshot_entry_navigation_sequence_is_current(request_id)
            }
            _ => true,
        };
        if !self.main_folder_history_available()
            || self.navigation_scope.is_detached_physical()
            || self.document_open_modal_admission_blocked()
            || navigation
                .as_ref()
                .is_none_or(|nav| !self.main_list_navigation_is_current(nav))
            || !call.source.is_current(self)
            || !fullscreen_current
        {
            self.finish_folder_open_scan_purpose(
                &super::FolderOpenScanPurpose::SnapshotEntryOpen(Box::new(call)),
                super::FsNavigationSequenceFinish::Superseded,
            );
            return;
        }
        let target = call
            .source
            .kind
            .is_playable_leaf()
            .then_some(call.source.target);
        let opened = match call.move_kind {
            SnapshotEntryMove::Fullscreen {
                request_id,
                resume_slideshow,
                history_trigger,
            } => {
                let resume_slideshow = resume_slideshow.should_resume(self.slideshow_playing);
                self.adopt_snapshot_entry_navigation_sequence(request_id);
                self.snapshot_load_and_open_with_scan(
                    path,
                    resume_slideshow,
                    target,
                    history_trigger,
                    Some(scan),
                    navigation,
                    Some(super::OpenPathKind::Directory),
                )
            }
            SnapshotEntryMove::GridToLeaf { history_trigger } => self
                .snapshot_load_and_open_with_scan(
                    path,
                    false,
                    target,
                    history_trigger,
                    Some(scan),
                    navigation,
                    Some(super::OpenPathKind::Directory),
                ),
            SnapshotEntryMove::GridOnly => {
                // Grid-only completion owns no reader/sequence; the loader reports refusal.
                match self.snapshot_load_grid_with_scan(
                    path,
                    Some(scan),
                    navigation,
                    Some(super::OpenPathKind::Directory),
                ) {
                    super::FolderOpenOutcome::Loaded
                    | super::FolderOpenOutcome::Classifying
                    | super::FolderOpenOutcome::ConversionDialogOpened
                    | super::FolderOpenOutcome::Ignored
                    | super::FolderOpenOutcome::Refused(_) => {}
                }
                return;
            }
        };
        match opened {
            SnapshotEntryOpen::Refused => self.finish_required_fullscreen_folder_scan_failure(),
            // Successful open/enumeration keeps its existing display-readiness completion.
            SnapshotEntryOpen::OpenedHere | SnapshotEntryOpen::HandedOff => {}
        }
    }

    pub(super) fn capture_snapshot_folder_order(
        &self,
    ) -> Box<crate::folder_order::FolderOrderState> {
        let mut saved = self.folder_order.clone();
        // The fixed list keeps recorded positions with its saved physical rows. The
        // transient unrecorded selection ends when leaving that physical listing.
        if saved.mode == crate::folder_order::FolderOrderMode::ManualUnrecorded {
            saved.mode = crate::folder_order::FolderOrderMode::Normal;
            saved.input = saved.listing_input();
        }
        saved
    }

    #[cfg(windows)]
    fn remap_snapshot_native_pending_indices(&mut self, old_to_new: &HashMap<usize, usize>) {
        let remap = |idx: usize| old_to_new.get(&idx).copied();
        let source_owned = self
            .native_video_source_swap_pending
            .as_ref()
            .is_some_and(|pending| {
                self.snapshot_current_context_owns_ownerless_native_pending(
                    pending.parked_live_window_id,
                )
            });
        if source_owned {
            let discard = self
                .native_video_source_swap_pending
                .as_ref()
                .is_some_and(|pending| {
                    remap(pending.target_idx).is_none()
                        || !remap(pending.target_idx).is_some_and(|new_idx| {
                            self.items.get(new_idx).is_some_and(|item| {
                                matches!(item, GridItem::Video(path)
                                    if crate::folder_tree::path_eq(path, &pending.target_path))
                            })
                        })
                });
            if discard {
                if let Some(pending) = self.native_video_source_swap_pending.take() {
                    self.reset_native_video_input_press_state();
                    pending.native_output.set_navigation_preview(None);
                    if pending.reason == "tile" {
                        self.video_tile_state = None;
                        self.video_tile_mode_active = false;
                        self.video_tile_reopen_pending = false;
                        self.video_tile_reopen_deadline = None;
                        self.native_video_deferred_nav_delta = None;
                    }
                }
            } else if let Some(pending) = self.native_video_source_swap_pending.as_mut() {
                let new_target =
                    remap(pending.target_idx).expect("source-swap target survival checked above");
                // `from_idx` is provenance only. Preserve its exact source identity when it
                // survives; otherwise collapse it onto the still-valid target.
                pending.from_idx = remap(pending.from_idx).unwrap_or(new_target);
                pending.target_idx = new_target;
            }
        }

        let projected_context = self.projected_viewer_context_id();
        let open_owned = self
            .native_video_open_pending
            .as_ref()
            .is_some_and(|pending| pending.owner_context_id == projected_context);
        if open_owned {
            let discard = self
                .native_video_open_pending
                .as_ref()
                .is_some_and(|pending| remap(pending.idx).is_none());
            if discard {
                self.clear_native_video_open_pending("snapshot_items_swap");
            } else if let Some(pending) = self.native_video_open_pending.as_mut() {
                pending.idx = remap(pending.idx).expect("native open survival checked above");
            }
        }

        let fast_owned = self
            .native_video_fast_swap_pending
            .as_ref()
            .is_some_and(|pending| {
                self.snapshot_current_context_owns_ownerless_native_pending(
                    pending.parked_live_window_id,
                )
            });
        if fast_owned {
            let discard = self
                .native_video_fast_swap_pending
                .as_ref()
                .is_some_and(|pending| remap(pending.target_idx).is_none());
            if discard {
                self.native_video_fast_swap_pending = None;
                self.native_video_deferred_nav_delta = None;
            } else if let Some(pending) = self.native_video_fast_swap_pending.as_mut() {
                pending.target_idx =
                    remap(pending.target_idx).expect("fast-swap survival checked above");
            }
        }

        let tile_owned = self
            .video_tile_swap_pending
            .as_ref()
            .is_some_and(|pending| {
                self.snapshot_current_context_owns_ownerless_native_pending(
                    pending.parked_live_window_id,
                )
            });
        if tile_owned {
            let discard = self
                .video_tile_swap_pending
                .as_ref()
                .is_some_and(|pending| remap(pending.target_idx).is_none());
            if discard {
                self.video_tile_swap_pending = None;
                self.video_tile_state = None;
                self.video_tile_mode_active = false;
                self.video_tile_reopen_pending = false;
                self.video_tile_reopen_deadline = None;
                self.native_video_deferred_nav_delta = None;
            } else if let Some(pending) = self.video_tile_swap_pending.as_mut() {
                pending.target_idx =
                    remap(pending.target_idx).expect("tile-swap survival checked above");
            }
        }
    }

    fn clear_snapshot_index_space_derived_state(&mut self) {
        self.clear_viewer_index_space_derived_state(ViewerIndexSwapPolicy::Snapshot);
    }

    fn clear_viewer_index_space_derived_state(&mut self, policy: ViewerIndexSwapPolicy) {
        self.slideshow_scroll_range_cache = None;
        self.viewer_navigation_caches.invalidate();
        self.fs_vertical_cache_keep_set.clear();
        self.continuous_page_transitions.clear();
        self.continuous_reading_scroll_transition = None;
        self.analysis_overlay_cache = None;
        self.analysis_hist_cache = None;
        self.analysis_sv_cache = None;
        self.fs_context_menu_idx = None;
        // ★固定などの一覧載せ替えでは、従来どおりパネル選択も初期値から導出し直す。
        self.adjust_scope_selection_page = None;
        if policy == ViewerIndexSwapPolicy::Snapshot {
            self.fs_secondary_press.cancel();
            self.cancel_mouse_ring_flick();
            self.mouse_ring_grid_target_idx = None;
            self.mouse_gesture_grid_target_idx = None;
            self.mouse_ring_suppress_context_menu_once = false;
        }
    }

    pub(super) fn capture_snapshot_viewing_state(&self) -> crate::snapshot::SnapshotViewingState {
        crate::snapshot::SnapshotViewingState {
            spread_presentation_source: self.spread_presentation_source.clone(),
            mode: self.spread_mode,
            direction: self.reading_direction,
            flow: self.reading_flow,
            shift: self.spread_shift.fork_accepted(),
            composition: self.book_composition.clone(),
            final_cover: self.final_cover_spread_preference,
            endpoints: self.singleton_spread_endpoint_preferences,
            page_alone: self.page_alone_preferences,
        }
    }

    fn restore_snapshot_viewing_state(&mut self, state: crate::snapshot::SnapshotViewingState) {
        let previous_mode = self.spread_mode;
        self.spread_presentation_source = state.spread_presentation_source;
        self.spread_mode = state.mode;
        self.reading_direction = state.direction;
        self.reading_flow = state.flow;
        self.spread_shift = state.shift;
        self.retire_book_presentation_permission();
        self.book_composition = state.composition;
        self.final_cover_spread_preference = state.final_cover;
        self.singleton_spread_endpoint_preferences = state.endpoints;
        self.page_alone_preferences = state.page_alone;
        if self.spread_mode != previous_mode {
            self.request_fs_initial_placement_after_composition_change();
        }
    }

    fn finish_snapshot_viewer_index_swap(&mut self, swap: Option<SnapshotViewerIndexSwap>) {
        self.finish_viewer_index_swap(swap, ViewerIndexSwapPolicy::Snapshot);
    }

    /// Finish an exact-identity membership remap after installing the new items.
    /// A missing anchor is handled by the caller's membership decision/teardown.
    pub(crate) fn finish_rating_membership_viewer_swap(
        &mut self,
        swap: Option<SnapshotViewerIndexSwap>,
    ) {
        self.finish_viewer_index_swap(swap, ViewerIndexSwapPolicy::Membership);
    }

    fn finish_viewer_index_swap(
        &mut self,
        swap: Option<SnapshotViewerIndexSwap>,
        policy: ViewerIndexSwapPolicy,
    ) {
        let Some(mut swap) = swap else {
            match policy {
                ViewerIndexSwapPolicy::Snapshot => self.clear_snapshot_index_space_derived_state(),
                ViewerIndexSwapPolicy::Membership => {
                    self.clear_viewer_index_space_derived_state(policy)
                }
            }
            return;
        };
        debug_assert_eq!(swap.policy, policy);
        let remap = |idx: usize| swap.old_to_new.get(&idx).copied();

        match self.try_own_fullscreen_epub_at(swap.new_fullscreen_idx) {
            super::OpenAdmission::Accepted => {}
            super::OpenAdmission::NotApplicable => return,
            super::OpenAdmission::Refused(reason) => {
                self.show_open_admission_refusal(reason);
                return;
            }
        }
        if let Some(transfer) = swap.preserved_fs_page.take() {
            self.restore_fs_page_from_snapshot(swap.new_fullscreen_idx, transfer);
        }
        self.fullscreen_idx = Some(swap.new_fullscreen_idx);
        self.align_page_edit_slots_with_exact_reader();
        self.video_audio_mode = self.video_audio_mode.and_then(&remap);
        self.video_audio_vst = self.video_audio_vst.take().and_then(|mut state| {
            remap(state.fs_idx).map(|new_idx| {
                state.fs_idx = new_idx;
                state
            })
        });
        self.normalize_ui_states = std::mem::take(&mut self.normalize_ui_states)
            .into_iter()
            .filter_map(|(mut key, state)| {
                key.fs_idx = remap(key.fs_idx)?;
                Some((key, state))
            })
            .collect();
        self.normalize_auto_scan_suppressed = self
            .normalize_auto_scan_suppressed
            .iter()
            .filter_map(|key| {
                let mut key = key.clone();
                key.fs_idx = remap(key.fs_idx)?;
                Some(key)
            })
            .collect();
        self.last_loop_pos = std::mem::take(&mut self.last_loop_pos)
            .into_iter()
            .filter_map(|(idx, state)| remap(idx).map(|new_idx| (new_idx, state)))
            .collect();

        self.slideshow_anchor_idx = self.slideshow_anchor_idx.and_then(&remap);
        self.fs_pdf_rerender_demand.remap_indices(&remap);
        self.fs_continuous_fit_reference.remap_indices(&remap);

        self.finish_snapshot_platform_media_index_swap(&swap);
        if policy == ViewerIndexSwapPolicy::Membership {
            let owner = self.edit_request_owner_context();
            self.fs_secondary_press.remap_owner(
                owner,
                swap.old_items_generation,
                swap.old_fullscreen_idx,
                self.items_generation,
                swap.new_fullscreen_idx,
            );
        }
        match policy {
            ViewerIndexSwapPolicy::Snapshot => self.clear_snapshot_index_space_derived_state(),
            ViewerIndexSwapPolicy::Membership => {
                self.clear_viewer_index_space_derived_state(policy)
            }
        }
    }

    fn finish_snapshot_platform_media_index_swap(&mut self, swap: &SnapshotViewerIndexSwap) {
        let remap = |idx: usize| swap.old_to_new.get(&idx).copied();
        let opened_path_matches = |path: &Path| {
            swap.opened_media_path
                .as_deref()
                .is_some_and(|opened| crate::folder_tree::path_eq(opened, path))
        };

        let projected_context = self.projected_viewer_context_id();
        if let Some(preparation) = self.playback_preparation.as_mut()
            && preparation.owner_context_id == projected_context
        {
            match remap(preparation.fs_idx) {
                Some(idx) => preparation.fs_idx = idx,
                None => self.finish_preparation(
                    crate::app::playback_preparation::PreparationFinishReason::DiscardPlayer,
                ),
            }
        }
        if swap.current_owns_global_media_indices {
            if self
                .video_continuous_last_eof
                .is_some_and(|(idx, _)| idx == swap.old_fullscreen_idx)
            {
                self.video_continuous_last_eof = self
                    .video_continuous_last_eof
                    .and_then(|(idx, serial)| remap(idx).map(|new_idx| (new_idx, serial)));
            }
            if let Some(cache) = self.fullscreen_video_marker_cache.as_mut()
                && cache.fs_idx == swap.old_fullscreen_idx
                && opened_path_matches(&cache.path)
            {
                cache.fs_idx = swap.new_fullscreen_idx;
            }
        }

        if let Some(path) = swap.restart_marker_thumb_decode.clone() {
            self.start_fullscreen_video_marker_thumb_decode(swap.new_fullscreen_idx, path);
        }

        #[cfg(windows)]
        self.finish_snapshot_windows_media_index_swap(swap);
    }

    #[cfg(windows)]
    fn finish_snapshot_windows_media_index_swap(&mut self, swap: &SnapshotViewerIndexSwap) {
        let remap = |idx: usize| swap.old_to_new.get(&idx).copied();
        self.video_audio_mode_runtime =
            self.video_audio_mode_runtime
                .take()
                .and_then(|mut runtime| {
                    remap(runtime.fs_idx).map(|new_idx| {
                        runtime.remap_fs_idx(new_idx);
                        runtime
                    })
                });
        self.vst3_deferred_media_open = self
            .vst3_deferred_media_open
            .and_then(|request| request.remap(&remap));
        self.remap_video_seek_strip_for_snapshot(
            &swap.old_to_new,
            swap.opened_media_path.as_deref(),
        );

        if swap.current_owns_global_media_indices {
            if let Some(shell) = self.music_vst_shell.as_mut()
                && shell.fs_idx == swap.old_fullscreen_idx
            {
                shell.fs_idx = swap.new_fullscreen_idx;
            }
            if let Some(refresh) = self.pending_pin_thumb_refresh.as_mut()
                && refresh.fs_idx == swap.old_fullscreen_idx
                && swap
                    .opened_media_path
                    .as_deref()
                    .is_some_and(|path| crate::folder_tree::path_eq(path, &refresh.path))
            {
                refresh.fs_idx = swap.new_fullscreen_idx;
            }
        }

        if swap.last_sync_stamp_existed {
            self.last_viewer_sync_stamp = swap
                .last_sync_stamp_new_idx
                .and_then(|idx| self.viewer_sync_stamp_for_idx(idx));
        }
        self.remap_snapshot_native_pending_indices(&swap.old_to_new);
    }

    /// Build the exact old-index to replacement-index relation for a wholesale items swap.
    fn snapshot_exact_idx_map(
        &self,
        target_membership: &HashMap<SnapshotKey, usize>,
    ) -> HashMap<usize, usize> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(old_idx, item)| {
                snapshot_key_from_grid_item(item)
                    .and_then(|key| target_membership.get(&key).copied())
                    .map(|new_idx| (old_idx, new_idx))
            })
            .collect()
    }

    /// App-global media state belongs to the mounted context only when no unmounted media
    /// context is currently consuming it. A ParkedLive bundle sets the explicit input owner
    /// while mounted, whereas mounted main and promoted active both use `None`.
    fn snapshot_current_context_owns_global_media_indices(&self) -> bool {
        #[cfg(windows)]
        {
            self.native_video_parked_live_input_window_id.is_some()
                || (!self.other_active_viewer_context_contains_video()
                    && !self.parked_live_media_window_exists())
        }
        #[cfg(not(windows))]
        {
            true
        }
    }

    #[cfg(windows)]
    fn snapshot_current_context_owns_ownerless_native_pending(
        &self,
        owner_window_id: Option<u64>,
    ) -> bool {
        match owner_window_id {
            Some(owner) => self.native_video_parked_live_input_window_id == Some(owner),
            None => {
                self.native_video_parked_live_input_window_id.is_none()
                    && !self.other_active_viewer_context_contains_video()
            }
        }
    }

    /// Prepare preservation/cancellation while the old index space is still authoritative.
    /// A miss closes through the normal lifecycle before callers replace `items`.
    ///
    /// **Every outcome is logged.** Whether the open reader followed its item or was closed
    /// is the whole user-visible behaviour of this path, and in the multi-window mode a
    /// close takes a whole window down. Without a line here the only evidence left is an
    /// `items_len` that changed and a reader that vanished, which is what the 2026-08-26
    /// report had to be reconstructed from (backlog §1.125).
    fn prepare_snapshot_viewer_index_swap(
        &mut self,
        phase: &'static str,
        target_membership: &HashMap<SnapshotKey, usize>,
    ) -> Option<SnapshotViewerIndexSwap> {
        self.prepare_viewer_index_swap(phase, target_membership, ViewerIndexSwapPolicy::Snapshot)
    }

    /// Preserve a still/media page when asynchronous rating/search membership
    /// replaces its item slots. No navigation or close is started on a miss.
    pub(crate) fn prepare_rating_membership_viewer_swap(
        &mut self,
        new_items: &[GridItem],
    ) -> Option<SnapshotViewerIndexSwap> {
        let membership = new_items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| snapshot_key_from_grid_item(item).map(|key| (key, idx)))
            .collect();
        self.prepare_viewer_index_swap(
            "rating-membership",
            &membership,
            ViewerIndexSwapPolicy::Membership,
        )
    }

    fn prepare_viewer_index_swap(
        &mut self,
        phase: &'static str,
        target_membership: &HashMap<SnapshotKey, usize>,
        policy: ViewerIndexSwapPolicy,
    ) -> Option<SnapshotViewerIndexSwap> {
        if policy == ViewerIndexSwapPolicy::Snapshot {
            self.cancel_media_navigation_pending_for_current_context("snapshot_items_swap");
            self.cancel_pending_folder_nav();
        }

        // The list owns the pairing anchor even after Esc closes its reader. Remap
        // at the items-swap boundary for every outcome, exactly once.
        let old_to_new = self.snapshot_exact_idx_map(target_membership);
        self.spread_shift
            .remap_with(&|idx| old_to_new.get(&idx).copied());
        if policy == ViewerIndexSwapPolicy::Membership {
            let remap = |idx: usize| old_to_new.get(&idx).copied();
            let projected = self.projected_viewer_context_id();
            let owns_drag = |owner| match owner {
                crate::ring_shortcut::RightDragOwner::Root => {
                    projected == self.viewer_context_main()
                }
                crate::ring_shortcut::RightDragOwner::DetachedWindow(window_id) => {
                    #[cfg(windows)]
                    {
                        self.viewer_context_window(projected) == Some(window_id)
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = window_id;
                        false
                    }
                }
            };
            let owns_flick = self
                .mouse_ring_flick
                .as_ref()
                .is_some_and(|flick| owns_drag(flick.owner));
            let owns_gesture = self
                .mouse_gesture
                .as_ref()
                .is_some_and(|gesture| owns_drag(gesture.owner));
            if owns_flick {
                self.mouse_ring_grid_target_idx = self.mouse_ring_grid_target_idx.and_then(&remap);
            }
            if owns_gesture {
                self.mouse_gesture_grid_target_idx =
                    self.mouse_gesture_grid_target_idx.and_then(&remap);
            }
        }

        let Some(old_fullscreen_idx) = self.fullscreen_idx else {
            crate::logger::log(format!(
                "[snapshot] {phase}: no open reader to reconcile (items={})",
                self.items.len()
            ));
            return None;
        };
        let open_label = self
            .items
            .get(old_fullscreen_idx)
            .map(crate::grid_item::GridItem::display_path)
            .unwrap_or_else(|| "<out of range>".to_string());
        let Some(open_key) = self
            .items
            .get(old_fullscreen_idx)
            .and_then(snapshot_key_from_grid_item)
        else {
            let outcome = match policy {
                ViewerIndexSwapPolicy::Snapshot => "closing reader",
                ViewerIndexSwapPolicy::Membership => "membership caller decides reader",
            };
            crate::logger::log(format!(
                "[snapshot] {phase}: {outcome}, the open item has no snapshot key \
                 old_idx={old_fullscreen_idx} item={open_label}"
            ));
            if policy == ViewerIndexSwapPolicy::Snapshot {
                self.close_fullscreen();
            }
            return None;
        };
        let Some(&new_fullscreen_idx) = target_membership.get(&open_key) else {
            let outcome = match policy {
                ViewerIndexSwapPolicy::Snapshot => "closing reader",
                ViewerIndexSwapPolicy::Membership => "membership caller decides reader",
            };
            crate::logger::log(format!(
                "[snapshot] {phase}: {outcome}, the open item is outside the new list \
                 old_idx={old_fullscreen_idx} target_len={} item={open_label}",
                target_membership.len()
            ));
            if policy == ViewerIndexSwapPolicy::Snapshot {
                self.close_fullscreen();
            }
            return None;
        };
        crate::logger::log(format!(
            "[snapshot] {phase}: reader follows its item \
             old_idx={old_fullscreen_idx} -> new_idx={new_fullscreen_idx} \
             target_len={} item={open_label}",
            target_membership.len()
        ));

        let opened_media_path = self
            .items
            .get(old_fullscreen_idx)
            .and_then(|item| match item {
                GridItem::Video(path) | GridItem::Audio(path) => Some(path.clone()),
                _ => None,
            });
        let current_owns_global_media_indices =
            self.snapshot_current_context_owns_global_media_indices();

        let restart_marker_thumb_decode = self
            .fullscreen_video_marker_thumb_decode_pending
            .as_ref()
            .filter(|pending| {
                current_owns_global_media_indices
                    && pending.fs_idx == old_fullscreen_idx
                    && opened_media_path
                        .as_deref()
                        .is_some_and(|path| crate::folder_tree::path_eq(path, &pending.path))
            })
            .map(|pending| pending.path.clone());
        if restart_marker_thumb_decode.is_some() {
            self.cancel_fullscreen_video_marker_thumb_decode();
        }

        #[cfg(windows)]
        let (last_sync_stamp_existed, last_sync_stamp_new_idx) = self
            .last_viewer_sync_stamp
            .as_ref()
            .map(|stamp| {
                let current = stamp.items_generation == self.items_generation
                    && stamp.idx == old_fullscreen_idx;
                (current, current.then_some(new_fullscreen_idx))
            })
            .unwrap_or((false, None));

        // `bump_items_generation` immediately discards old-generation entries, so ownership
        // must leave the generation map before the caller bumps it.
        let preserved_fs_page = self.take_fs_page_for_snapshot(old_fullscreen_idx);

        Some(SnapshotViewerIndexSwap {
            policy,
            old_items_generation: self.items_generation,
            old_fullscreen_idx,
            new_fullscreen_idx,
            old_to_new,
            preserved_fs_page: Some(preserved_fs_page),
            opened_media_path,
            current_owns_global_media_indices,
            restart_marker_thumb_decode,
            #[cfg(windows)]
            last_sync_stamp_new_idx,
            #[cfg(windows)]
            last_sync_stamp_existed,
        })
    }

    /// snapshot active 中か。
    pub(crate) fn direct_media_basis_allows_index(&self, idx: usize) -> bool {
        match self
            .snapshot
            .as_ref()
            .map(|snapshot| &snapshot.source_label)
        {
            Some(SnapshotSourceLabel::DirectMedia { target, policy, .. }) => {
                match self.items.get(idx) {
                    Some(GridItem::Image(path) | GridItem::Video(path) | GridItem::Audio(path)) => {
                        !crate::path_key::eq_keep_drive(path, target)
                            && policy.allows_physical_file(path)
                    }
                    _ => true,
                }
            }
            _ => true,
        }
    }

    pub(crate) fn direct_media_reader_active(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|snapshot| {
            matches!(
                snapshot.source_label,
                SnapshotSourceLabel::DirectMedia { .. }
            )
        })
    }

    pub(crate) fn is_snapshot_active(&self) -> bool {
        self.snapshot.is_some() && !self.direct_media_reader_active()
    }

    /// snapshot 中の件数。inactive なら None。
    pub(crate) fn snapshot_count(&self) -> Option<usize> {
        self.snapshot
            .as_ref()
            .filter(|_| !self.direct_media_reader_active())
            .map(|s| s.items.len())
    }

    /// snapshot の起点フォルダ path。inactive なら None。
    #[allow(dead_code)] // 将来の debug log / restore 用、SL-C3 では未使用
    pub(crate) fn snapshot_origin(&self) -> Option<&Path> {
        self.snapshot.as_ref().map(|s| s.origin.as_path())
    }

    /// 現在の ★レベル filter を `FilterState` として取得。
    pub(crate) fn current_filter_state(&self) -> FilterState {
        FilterState::from_rating(self.settings.rating_filter)
    }

    /// snapshot 中、capture 時から ★ filter が変わったか。
    /// inactive なら false。
    pub(crate) fn snapshot_filter_changed_since_capture(&self) -> bool {
        let Some(snap) = self.snapshot.as_ref() else {
            return false;
        };
        snap.filter_at_capture != self.current_filter_state()
    }

    /// `[★固定]` ボタンが disabled になる理由 (= tooltip 表示用)。
    /// None なら enabled。snapshot active 中も enabled (= 解除ボタンになる)。
    ///
    /// disabled になる条件 (= §4.5):
    /// - Ctrl+G ストリーミング中 (= `global_search.is_searching()`)
    /// - Ctrl+G aggregated view 表示中 (= drill-down 前で SearchContainer 一覧)
    /// - Ctrl+F の pending 入力中 (= dirty で確定前)
    /// - Ctrl+S の pending 入力中
    pub(crate) fn snapshot_button_disabled_reason(&self) -> Option<String> {
        // snapshot 解除中は判定をしない (= 解除ボタン側として常に enabled)
        if self.is_snapshot_active() {
            return None;
        }
        // Ctrl+G ストリーミング中 (= worker が active)
        if self.global_search.pending.is_some() && !self.global_search.done {
            return Some(format!(
                "{}結果取得中は使用不可 (取得完了後にお試しください)",
                self.keymap.ui_hint_prefix(
                    crate::keymap::KeyAction::GlobalMetadataSearch,
                    "",
                    " の"
                )
            ));
        }
        // Ctrl+G aggregated view (= drill-down 前のコンテナ一覧)
        if self.global_search.active
            && self.global_search.drill.is_none()
            && self.global_search.aggregate
        {
            return Some(
                "集約表示中はスナップショットできません (コンテナを開いてください)".to_owned(),
            );
        }
        // Ctrl+G dirty (= query が last_executed と異なる、入力中で結果未確定)
        if self.global_search.active
            && !self.global_search.draft().is_empty()
            && self.global_search.draft() != self.global_search.last_executed
        {
            return Some(self.keymap.ui_action_parenthesis_label(
                "検索結果の確定後にお試しください",
                crate::keymap::KeyAction::GlobalMetadataSearch,
            ));
        }
        // Ctrl+F (= text search) の pending: search_pending が None になるまで待つ
        if self.search_pending.is_some() {
            return Some(self.keymap.ui_action_parenthesis_label(
                "検索結果の確定後にお試しください",
                crate::keymap::KeyAction::GlobalLocalSearch,
            ));
        }
        // Ctrl+S (= favsearch) の dirty / pending
        if self.favsearch_pending.is_some() || self.favsearch.input_quiet.is_some() {
            return Some(self.keymap.ui_action_parenthesis_label(
                "検索結果の確定後にお試しください",
                crate::keymap::KeyAction::GlobalFavSearch,
            ));
        }
        if self.favsearch.active && self.favsearch.query != self.favsearch.last_executed {
            return Some(self.keymap.ui_action_parenthesis_label(
                "検索結果の確定後にお試しください",
                crate::keymap::KeyAction::GlobalFavSearch,
            ));
        }
        None
    }

    /// snapshot ON/OFF を切り替える。
    ///
    /// active なら deactivate、inactive なら `source_label` 引数で activate。
    pub(crate) fn toggle_snapshot(&mut self, source_label: SnapshotSourceLabel) {
        if self.is_snapshot_active() {
            self.deactivate_snapshot();
        } else {
            self.activate_snapshot(source_label);
        }
    }

    /// 現在の絞り込み状態から `SnapshotSourceLabel` を推定する。
    ///
    /// 優先順位 (= active な検索が最も具体的、なければ ★ filter、それも無ければ Mixed):
    /// 1. Ctrl+G active → GlobalSearch
    /// 2. Ctrl+S active → FavSearch
    /// 3. Ctrl+F (show_search_bar) → TextSearch
    /// 4. ★ filter で 1 つでも OFF (= 絞り込みあり) → RatingFilter
    /// 5. それ以外 → Mixed
    pub(crate) fn infer_snapshot_source_label(&self) -> SnapshotSourceLabel {
        if self.global_search.active && !self.global_search.last_executed.is_empty() {
            return SnapshotSourceLabel::GlobalSearch {
                query: self.global_search.last_executed.clone(),
            };
        }
        if self.favsearch.active && !self.favsearch.last_executed.is_empty() {
            return SnapshotSourceLabel::FavSearch {
                query: self.favsearch.last_executed.clone(),
            };
        }
        if self.show_search_bar && !self.search_query.is_empty() {
            return SnapshotSourceLabel::TextSearch {
                query: self.search_query.clone(),
            };
        }
        // ★ filter で 1 つでも OFF なら絞り込みあり
        let rating = self.settings.rating_filter;
        let any_off = rating.iter().any(|&b| !b);
        if any_off {
            let levels: Vec<u8> = rating
                .iter()
                .enumerate()
                .filter_map(|(i, &b)| if b { Some(i as u8) } else { None })
                .collect();
            return SnapshotSourceLabel::RatingFilter {
                active_levels: levels,
            };
        }
        SnapshotSourceLabel::Mixed
    }

    /// snapshot 中の filter 変化検出を含むフォルダパス suffix を返す。
    ///
    /// inactive なら None。active なら `(スナップショット中 N件)` または
    /// `(スナップショット中 N件 / filter 変更後)` のような文字列を返す。
    pub(crate) fn snapshot_path_suffix(&self) -> Option<String> {
        let count = self.snapshot_count()?;
        if self.snapshot_filter_changed_since_capture() {
            Some(format!("(スナップショット中 {count}件 / filter 変更後)"))
        } else {
            Some(format!("(スナップショット中 {count}件)"))
        }
    }

    /// `items` の index space を直接交換する snapshot 経路用の Details invalidation。
    ///
    /// 遅延 metadata worker は idx と visible revision を snapshot しているため、受信側を
    /// drop して cancel を立てる。viewport 由来の prewarm indices も旧 index space なので
    /// 次の Details 描画で作り直すまで空にする。
    fn invalidate_snapshot_details_index_state(&mut self) {
        self.invalidate_details_meta_requirements();
        self.details_tag_prewarm_indices.clear();
    }

    /// swap 後の `visible_indices` を canonical source として Details order を復元する。
    fn rebuild_snapshot_details_index_state(&mut self) {
        if self.settings.grid_view_mode == crate::settings::GridViewMode::Details {
            self.rebuild_details_order();
        } else {
            self.details_order.clear();
            self.details_order_revision = self.details_order_revision.wrapping_add(1);
        }
    }

    /// snapshot を activate する (= 現在の visible_indices を capture して固定)。
    ///
    /// 実装手順 (§4.5 mutual exclusion lifecycle):
    /// 1. **capture first**: 現在 visible_indices の path 一覧 + filter state を
    ///    local 変数に持つ (= state 上書きの前に確保)
    /// 2. **close search**: 検索系 mode を解除 (= Ctrl+F/S/G の query / active flag clear)
    /// 3. **activate snapshot**: `self.snapshot = Some(Box::new(SnapshotState { ... }))`、
    ///    items / thumbnails / visible_indices / scroll_offset / selected を退避して
    ///    snapshot subset で置き換え
    /// Compose the external reader with a normal fixed snapshot at its ownership
    /// boundary. The prepared parent is a stable prefix; completed thumbnail and
    /// metadata work survives while the explicit tail page leaves the ordinary basis.
    fn normalize_direct_media_basis_for_snapshot(&mut self) {
        if !self.direct_media_reader_active() {
            return;
        }
        let direct = self.snapshot.take().expect("typed direct reader exists");
        self.top_level_grid_view.take_return_origin();
        self.top_level_grid_view
            .replace_surface(super::top_level_grid_view::TopLevelGridSurface::Folder);
        let parent_len = direct.list_view_items.len();
        let membership = self
            .items
            .iter()
            .take(parent_len)
            .enumerate()
            .filter_map(|(idx, item)| snapshot_key_from_grid_item(item).map(|key| (key, idx)))
            .collect::<HashMap<_, _>>();
        // Reconcile before removing the tail so the old player still has its exact
        // identity. The consumed Direct owner cannot dispatch a competing reload.
        let viewer_swap = self.prepare_snapshot_viewer_index_swap("direct-to-fixed", &membership);
        self.truncate_item_rows(parent_len);
        self.thumbnails.truncate(parent_len);
        self.image_metas.truncate(parent_len);
        self.page_identity_index = direct.saved_page_identity_index;
        self.projection_recipe = direct.saved_projection_recipe;
        self.visible_indices.retain(|idx| *idx < parent_len);
        self.details_order.retain(|idx| *idx < parent_len);
        self.checked.retain(|idx| *idx < parent_len);
        self.rating_cache.remove(&parent_len);
        self.rotation_cache.remove(&parent_len);
        self.zip_nav = direct.saved_zip_nav;
        self.finish_snapshot_viewer_index_swap(viewer_swap);
    }

    pub(crate) fn activate_snapshot(&mut self, source_label: SnapshotSourceLabel) {
        if self.sidecar_restore_active() {
            return;
        }
        if !self.visible_indices.iter().any(|&idx| {
            self.direct_media_basis_allows_index(idx)
                && self
                    .items
                    .get(idx)
                    .and_then(snapshot_key_from_grid_item)
                    .is_some()
        }) {
            self.show_feedback_warning("固定する items がありません".into());
            return;
        }
        let continue_local = self.local_page_edit_survives_items_adoption(
            self.visible_indices
                .iter()
                .copied()
                .filter(|idx| self.direct_media_basis_allows_index(*idx))
                .filter_map(|idx| self.items.get(idx))
                .filter(|item| snapshot_key_from_grid_item(item).is_some()),
        );
        self.end_page_edit_tools_for_item_adoption("snapshot_activate", continue_local);
        self.normalize_direct_media_basis_for_snapshot();
        let accepted_policy = self.page_identity_index.policy.clone();
        // A list still waiting for its first read is read by exact page key as well.
        let source_had_exact_page_edits =
            self.page_edit_snapshot.is_some() || self.saved_page_edits_pending();
        // Step 1: capture (= visible_indices から SnapshotEntry を構築)。
        let captured_entries: Vec<SnapshotEntry> = self
            .visible_indices
            .iter()
            .filter_map(|&i| self.items.get(i))
            .filter_map(snapshot_entry_from_grid_item)
            .collect();
        if captured_entries.is_empty() {
            // 0 件の snapshot は意味がない (= scope なし)。toast で警告して早期 return。
            self.show_feedback_warning("固定する items がありません".into());
            return;
        }
        self.capture_main_list_restore_cursor();
        let captured_thumbnails: Vec<crate::grid_item::ThumbnailState> = self
            .visible_indices
            .iter()
            .filter_map(|&i| self.items.get(i))
            .zip(
                self.visible_indices
                    .iter()
                    .filter_map(|&i| self.thumbnails.get(i)),
            )
            .filter_map(|(item, thumb)| {
                // snapshot 対象外 (SearchContainer / 仮想コンテナ) は entry が None になるので
                // entry と同じ filter で thumbnails 側も削る
                if snapshot_key_from_grid_item(item).is_some() {
                    Some(thumb.clone())
                } else {
                    None
                }
            })
            .collect();
        debug_assert_eq!(captured_entries.len(), captured_thumbnails.len());
        let captured_items_grid: Vec<crate::grid_item::GridItem> = self
            .visible_indices
            .iter()
            .filter_map(|&i| self.items.get(i))
            .filter(|item| snapshot_key_from_grid_item(item).is_some())
            .cloned()
            .collect();
        debug_assert_eq!(captured_items_grid.len(), captured_entries.len());
        let captured_image_metas: Vec<Option<(i64, i64)>> = self
            .visible_indices
            .iter()
            .filter_map(|&i| {
                let item = self.items.get(i)?;
                snapshot_key_from_grid_item(item)?;
                Some(self.image_metas.get(i).copied().flatten())
            })
            .collect();
        debug_assert_eq!(captured_image_metas.len(), captured_entries.len());

        let filter_at_capture = self.current_filter_state();
        let origin = self
            .current_folder
            .clone()
            .unwrap_or_else(std::path::PathBuf::new);
        let list_view_archive_source_override = self.archive_source_override.clone();
        // 検索 view (Ctrl+G / Ctrl+S) から ★固定した場合の戻り先 folder を採用
        // (= deactivate 時に合成 path `__search_results__` から本物 folder に戻るため)。
        // close_searches_for_snapshot が走る前に capture する必要あり。
        let pre_snapshot_search_origin = if self.global_search.active {
            self.global_search.saved_folder.clone()
        } else if self.favsearch.active {
            self.favsearch.saved_folder.clone()
        } else if self.tag_view.active {
            self.tag_view.saved_folder.clone()
        } else {
            None
        };
        let mut top_level_return = self.current_top_level_restore_snapshot();
        // 旧 state / テスト補助経路などで検索 active flag と TopLevelGridView の同期前に
        // snapshot が開始されても、結果一覧の合成 path を戻り先にしない。通常経路では
        // return_to が既に完全な SmartFolder state 等を持つため、その値を優先する。
        if self.global_search.active || self.favsearch.active || self.tag_view.active {
            top_level_return = self.top_level_grid_view.return_to().cloned().or_else(|| {
                let subfolder_restore = if self.global_search.active {
                    self.global_search_subfolder_restore.as_deref().cloned()
                } else if self.favsearch.active {
                    self.favsearch_subfolder_restore.as_deref().cloned()
                } else {
                    self.tag_view_subfolder_restore.as_deref().cloned()
                };
                Some(self.view_return_context_from_parts(
                    pre_snapshot_search_origin.clone(),
                    subfolder_restore,
                    None,
                ))
            });
        }
        // 検索の終了処理はreturn originも消費するので、戻り先とrouteを終了前に対で確定する。
        let top_level_return = top_level_return.map(|restore| {
            let route = self
                .top_level_grid_view
                .return_origin()
                .filter(|origin| {
                    super::FolderNavHistoryTarget::from_restore(&origin.restore)
                        == super::FolderNavHistoryTarget::from_restore(&restore)
                })
                .map(|origin| origin.route.clone())
                .unwrap_or_else(|| self.facet_navigation.route().clone());
            super::top_level_grid_view::TopLevelGridOrigin { restore, route }
        });
        let mut membership: std::collections::HashMap<SnapshotKey, usize> =
            std::collections::HashMap::with_capacity(captured_entries.len());
        for (idx, entry) in captured_entries.iter().enumerate() {
            // 同一 key (= 同 path) が複数あれば後勝ち (= 通常 visible_indices 内では重複しない)
            membership.insert(entry.key.clone(), idx);
        }

        // Park the original presentation before the index-swap helper remaps live state.
        // Its book anchor stays on saved_items, even when the subset drops preceding rows.
        let mut saved_viewing_state = self.capture_snapshot_viewing_state();
        saved_viewing_state.shift = std::mem::take(&mut self.spread_shift);
        saved_viewing_state.composition = std::mem::take(&mut self.book_composition);
        saved_viewing_state.shift.cancel_retained_readoption();
        // Preserve or close the open viewer while the old index space and player are alive.
        let viewer_index_swap = self.prepare_snapshot_viewer_index_swap("activate", &membership);

        // Step 2: close search (= mutual exclusion)
        let search_was_active = self.close_searches_for_snapshot();

        self.save_departing_session_grid_positions();

        // Step 3: activate
        let generation_id = self.snapshot_next_generation_id;
        self.snapshot_next_generation_id = self.snapshot_next_generation_id.saturating_add(1);

        let n = captured_entries.len();
        let snapshot_visible_indices: Vec<usize> = (0..n).collect();
        // 元の selected idx (= items 内のグローバル位置) を snapshot 内の対応 idx に
        // 変換 (= ユーザー要望: ボタンを押したときのカーソル位置を保持)。
        // 元 items[old_idx] の SnapshotKey → membership で snapshot 内 idx を引く。
        // snapshot 対象外 item や、そもそも未選択なら None。
        let new_selected = self.selected.and_then(|old_idx| {
            self.items
                .get(old_idx)
                .and_then(snapshot_key_from_grid_item)
                .and_then(|key| membership.get(&key).copied())
        });
        // list_view_items / list_view_thumbnails / list_view_image_metas 用に clone を確保
        // (= BS で snapshot list 復帰した時に Pending リセットせず再利用するため)。
        let list_view_items = captured_items_grid.clone();
        let list_view_thumbnails = captured_thumbnails.clone();
        let list_view_converted_archive_sources = self.converted_archive_cache_paths.clone();
        let saved_converted_archive_sources = self.converted_archive_cache_paths.clone();
        let list_view_image_metas = captured_image_metas.clone();
        let saved_page_identity_index = self.page_identity_index.clone();
        // Fixing this list is an explicit display request; late initial opens must retire.
        if self.main_folder_history_available() {
            self.cancel_unresolved_open_for_navigation(true);
        }
        // The departing ordinary book still owns its key here. Row replacement
        // also flushes, but the extracted recipe would no longer expose that key.
        self.persist_pending_view_trim_state();
        let saved_projection_recipe = std::mem::replace(
            &mut self.projection_recipe,
            super::book_materialization::ProjectionRecipe::ExtractedResult(
                super::book_materialization::ExtractedSurface::Snapshot,
            ),
        );
        let saved_folder_order = self.capture_snapshot_folder_order();
        self.retire_folder_order_for_listing();
        let saved_items =
            self.replace_item_rows(captured_items_grid, super::item_rows::RowPageEdits::Reset);
        let saved_thumbnails = std::mem::replace(&mut self.thumbnails, captured_thumbnails);
        let saved_image_metas = std::mem::replace(&mut self.image_metas, captured_image_metas);
        let saved_visible_indices =
            std::mem::replace(&mut self.visible_indices, snapshot_visible_indices);
        self.grid_scroll.renew_session();
        let saved_scroll_offset_y = self.grid_scroll.offset();
        self.grid_scroll.set_position(0.0);
        let saved_selected = std::mem::replace(&mut self.selected, new_selected);
        // snapshot は別の item 配列なので、元一覧の index アンカーを持ち込まない。
        // 次の Shift+クリックは snapshot 側の selected を起点に再確立する。
        self.grid_click_selection_anchor = None;
        // ネスト ZIP ツリーナビ状態は必ず take して退避する。snapshot は items を
        // start_loading_items を通さず差し替えるので、残したままだと snapshot 表示中の
        // BS が zip_nav_back() に落ちて stale な ZIP 階層を snapshot ビューへ上書き
        // materialize する (レビュー P2)。at_origin の deactivate で saved_items と
        // 対で復元する。
        let saved_zip_nav = self.zip_nav.take();
        // 新 selected がある場合は次フレームで画面内にスクロール (= 表示されたカーソルが
        // 画面外にあるとユーザー視認できないため)。new_selected が None なら scroll_offset_y
        // = 0.0 のままで先頭表示。
        if new_selected.is_some() {
            self.grid_scroll.set_reveal_requested(true);
        }
        // ★情報 / 回転 / タグ / EXIF 等の idx-based cache を全 clear する。
        // items を入れ替えたので idx の意味が変わる (= 旧 idx → stars の対応が壊れ、
        // 「★バッジが全部消える」「★一時解除中が発動しない」原因になる)。
        // 既存の load_folder 経路 (= self.start_loading_items) と同様に invalidate する。
        self.rating_cache.clear();
        self.clear_rotation_cache_for_reload();
        self.clear_tags_cache();
        self.mark_color_filter_scope_dirty();

        self.snapshot = Some(Box::new(SnapshotState {
            page_edit_source: if source_had_exact_page_edits {
                crate::snapshot::SnapshotPageEditSource::PreparedExact
            } else {
                crate::snapshot::SnapshotPageEditSource::PhysicalPrefix
            },
            items: captured_entries,
            membership,
            origin,
            filter_at_capture,
            source_label,
            generation_id,
            saved_items,
            saved_folder_order,
            saved_page_identity_index,
            saved_projection_recipe,
            saved_viewing_state,
            saved_thumbnails,
            saved_converted_archive_sources,
            saved_image_metas,
            saved_visible_indices,
            saved_scroll_offset_y,
            saved_selected,
            saved_zip_nav,
            list_view_items,
            list_view_archive_source_override,
            list_view_projection_recipe: self.projection_recipe.clone(),
            list_view_thumbnails,
            list_view_converted_archive_sources,
            list_view_image_metas,
            list_view_page_identity_index: Default::default(),
            pre_snapshot_search_origin,
        }));
        // The original shift owner is parked above; the extracted list has no Book scope.
        self.spread_shift.detach_book_scope_for_ordinary_list();
        self.top_level_grid_view.begin_with_origin(
            super::top_level_grid_view::TopLevelGridSurface::Snapshot,
            top_level_return,
        );

        // ★items_generation bump + invalidate_idx_state_and_queues (= Codex P1-1):
        // items を差し替えたので、旧 ThumbMsg / pending / keep_set / idx-keyed cache が
        // 新 idx に着地して「サムネが化ける/消える」事故を防ぐ。`invalidate_idx_state_and_queues`
        // は thumbnails 自体は触らないので、上で入れ替えた captured_thumbnails は維持される。
        self.invalidate_idx_state_and_queues();
        self.invalidate_snapshot_details_index_state();
        self.begin_extracted_result_view();
        self.finish_snapshot_viewer_index_swap(viewer_index_swap);
        self.page_identity_index = Default::default();
        self.prepare_snapshot_page_identity_index(accepted_policy);
        // tags_cache は invalidate 対象外なので手動 clear (= 既存 clear は冗長になるが
        // 残しておく方が安全、二重 clear は no-op)
        self.clear_tags_cache();
        // ★items を subset へ差し替えたので、idx-keyed なページ編集状態 (補正 / ローカル
        // 調整 / crop / マスク / 隠蔽) を新 idx に合わせ直す (Codex P1)。これをやらないと、
        // 差し替え前 idx に紐付いた補正・マスクが subset の別 idx に乗って表示 / エクスポート /
        // 保存される。`invalidate_idx_state_and_queues` は idx-keyed cache を落とすがユーザー
        // 設定マップ (adjustment_page_params 等) は残すため、ここで明示的に処理する必要がある。
        //
        // A prepared virtual source carries exact page keys, so its subset must use the same
        // worker projection. A physical folder / Ctrl+F source keeps its prefix rehydrate.
        // A search result with no exact-key read at all cannot use a physical prefix; clear
        // only that unprepared fallback.
        if source_had_exact_page_edits {
            self.prepare_page_edits_for_current_virtual_items();
        } else if let Some((origin, is_search_view)) = self
            .snapshot
            .as_ref()
            .map(|s| (s.origin.clone(), s.pre_snapshot_search_origin.is_some()))
        {
            if is_search_view {
                self.clear_page_edit_state();
            } else {
                self.rehydrate_page_edit_state_for_current_items(&origin);
            }
        }
        self.rebuild_snapshot_details_index_state();

        let msg = if search_was_active {
            format!("検索結果をスナップショットに固定しました ({n} 件)")
        } else {
            format!("スナップショットに固定しました ({n} 件)")
        };
        self.show_feedback_toast(msg);
    }

    /// Leave Snapshot Lock for another top-level view without rebuilding the captured source.
    ///
    /// A snapshot created from Ctrl+S / Ctrl+G owns two locations: `origin` is the result grid
    /// (or its drill target), while `pre_snapshot_search_origin` is the real view to which the
    /// user should return.  Callers that transition directly to another synthetic view must take
    /// the latter as return ownership instead of recording the result-grid path in history.
    fn snapshot_fallback_path(&self, snap: &SnapshotState) -> Option<PathBuf> {
        let at_origin = self.current_folder.as_ref().is_some_and(|path| {
            crate::snapshot::snapshot_key_from_path(path)
                == crate::snapshot::snapshot_key_from_path(&snap.origin)
        });
        if at_origin {
            snap.pre_snapshot_search_origin
                .clone()
                .or_else(|| Some(snap.origin.clone()))
        } else {
            self.current_folder.clone()
        }
    }

    fn snapshot_subfolder_restore_slot(
        &self,
        snap: &SnapshotState,
        path: Option<&Path>,
    ) -> Option<SnapshotSubfolderRestoreSlot> {
        let path = path?;
        if !crate::folder_tree::path_eq(path, &super::subfolder_expansion_synthetic_path()) {
            return None;
        }
        Some(match &snap.source_label {
            SnapshotSourceLabel::FavSearch { .. } if self.favsearch_subfolder_restore.is_some() => {
                SnapshotSubfolderRestoreSlot::FavSearch
            }
            SnapshotSourceLabel::GlobalSearch { .. }
                if self.global_search_subfolder_restore.is_some() =>
            {
                SnapshotSubfolderRestoreSlot::GlobalSearch
            }
            _ => SnapshotSubfolderRestoreSlot::Expansion,
        })
    }

    pub(crate) fn snapshot_return_context_without_restore(
        &self,
    ) -> Option<super::top_level_grid_view::TopLevelGridRestore> {
        let snap = self.snapshot.as_ref()?;
        Some(
            self.view_return_context_from_canonical_or_fallback(
                self.top_level_grid_view
                    .return_to()
                    .map(std::borrow::Cow::Borrowed),
                || {
                    let path = self.snapshot_fallback_path(snap);
                    let subfolder_restore =
                        match self.snapshot_subfolder_restore_slot(snap, path.as_deref()) {
                            Some(SnapshotSubfolderRestoreSlot::FavSearch) => {
                                self.favsearch_subfolder_restore.as_deref().cloned()
                            }
                            Some(SnapshotSubfolderRestoreSlot::GlobalSearch) => {
                                self.global_search_subfolder_restore.as_deref().cloned()
                            }
                            Some(SnapshotSubfolderRestoreSlot::Expansion) => {
                                self.subfolder_expansion_restore_for_synthetic_path(path.as_deref())
                            }
                            None => None,
                        };
                    (path, subfolder_restore)
                },
            ),
        )
    }

    pub(crate) fn dismiss_snapshot_without_restore(
        &mut self,
    ) -> Option<super::top_level_grid_view::TopLevelGridRestore> {
        self.dismiss_snapshot_with_origin()
            .map(|origin| origin.restore)
    }

    pub(crate) fn dismiss_snapshot_with_origin(
        &mut self,
    ) -> Option<super::top_level_grid_view::TopLevelGridOrigin> {
        let snap = self.snapshot.take()?;
        let _ = self.restore_rating_filter_suppression();
        // Canonical return_to がある間は fallback slot を consume しない。検索由来 snapshot
        // を fork した sibling が、それぞれ自分の restore payload を保持できるようにする。
        let canonical = self.top_level_grid_view.take_return_origin();
        let route = canonical
            .as_ref()
            .map(|origin| origin.route.clone())
            .unwrap_or_default();
        let (path, subfolder_restore) = if canonical.is_none() {
            let path = self.snapshot_fallback_path(&snap);
            let subfolder_restore =
                match self.snapshot_subfolder_restore_slot(&snap, path.as_deref()) {
                    Some(SnapshotSubfolderRestoreSlot::FavSearch) => {
                        self.favsearch_subfolder_restore.take().map(|state| *state)
                    }
                    Some(SnapshotSubfolderRestoreSlot::GlobalSearch) => self
                        .global_search_subfolder_restore
                        .take()
                        .map(|state| *state),
                    Some(SnapshotSubfolderRestoreSlot::Expansion) => {
                        self.take_subfolder_expansion_restore_for_synthetic_path(path.as_deref())
                    }
                    None => None,
                };
            (path, subfolder_restore)
        } else {
            (None, None)
        };
        let return_context = self.view_return_context_from_canonical_or_fallback(
            canonical.map(|origin| std::borrow::Cow::Owned(origin.restore)),
            || (path, subfolder_restore),
        );
        if !matches!(snap.source_label, SnapshotSourceLabel::DirectMedia { .. }) {
            self.show_feedback_toast("★固定を解除しました".into());
        }
        Some(super::top_level_grid_view::TopLevelGridOrigin {
            restore: return_context,
            route,
        })
    }

    /// snapshot を deactivate する (= 退避していた items 等を復元)。
    ///
    /// 検索 state は **consume 済み** で復元しない (= §4.5 mutual exclusion の対称性)。
    ///
    /// Fix-D (Codex P1-3): user が snapshot 内 child folder の中に居る状態で解除した
    /// 場合、saved_items を強制復元すると address/grid 不整合になる。current_folder が
    /// origin と一致する場合のみ復元、不一致の場合は current_folder の items を維持する。
    /// 物理 child に手動順の記録が有り得る場合だけ、Read 後の通常 reload へ渡す。
    pub(crate) fn deactivate_snapshot(&mut self) {
        if let Some(snapshot) = self.snapshot.as_ref() {
            let continue_local = self.current_folder.as_ref().is_some_and(|path| {
                snapshot_key_from_path(path) == snapshot_key_from_path(&snapshot.origin)
            }) && snapshot.pre_snapshot_search_origin.is_none()
                && self.local_page_edit_survives_items_adoption(&snapshot.saved_items);
            self.end_page_edit_tools_for_item_adoption("snapshot_deactivate", continue_local);
        }
        let Some(snap) = self.snapshot.take() else {
            return;
        };
        // Unfixing explicitly chooses the retained/current list, before any restore branch.
        if self.main_folder_history_available() {
            self.retire_snapshot_reading_preparation();
            self.cancel_unresolved_open_for_navigation(true);
        }
        // filter suppress も解除 (= snapshot 内 folder enter で発動していた可能性がある)
        let _ = self.restore_rating_filter_suppression();
        // current_folder が snapshot origin と一致するか
        let at_origin = self
            .current_folder
            .as_ref()
            .map(|p| {
                crate::snapshot::snapshot_key_from_path(p)
                    == crate::snapshot::snapshot_key_from_path(&snap.origin)
            })
            .unwrap_or(false);
        let top_level_origin = if at_origin {
            self.top_level_grid_view.take_return_origin()
        } else {
            // Keep the return owner until the child branch decides whether it can
            // release these rows immediately or needs a worker Read before adoption.
            self.top_level_grid_view.return_origin().cloned()
        };
        let top_level_return = top_level_origin
            .as_ref()
            .map(|origin| origin.restore.clone());
        if let Some(super::top_level_grid_view::TopLevelGridRestore::SmartFolder(mut state)) =
            top_level_return.as_ref().cloned()
        {
            let current_in_scope = self.current_folder.as_deref().is_some_and(|current| {
                if state.contains_scoped_path(current) {
                    state.state.move_to(current)
                } else {
                    state.state.enter_containing_path(current)
                }
            });
            if at_origin || current_in_scope {
                if !at_origin {
                    let _ = self.top_level_grid_view.take_return_origin();
                }
                let route = if at_origin {
                    top_level_origin.as_ref().unwrap().route.clone()
                } else {
                    self.facet_navigation.route().clone()
                };
                self.restore_view_return_origin(super::top_level_grid_view::TopLevelGridOrigin {
                    restore: super::top_level_grid_view::TopLevelGridRestore::SmartFolder(state),
                    route,
                });
                self.show_feedback_toast("★固定を解除しました".into());
                return;
            }
        }
        if at_origin
            && let Some(return_context) = top_level_return
            && !matches!(
                return_context,
                super::top_level_grid_view::TopLevelGridRestore::Folder(_)
            )
        {
            self.restore_view_return_origin(super::top_level_grid_view::TopLevelGridOrigin {
                restore: return_context,
                route: top_level_origin.as_ref().unwrap().route.clone(),
            });
            self.show_feedback_toast("★固定を解除しました".into());
            return;
        }
        // ユーザー報告 fix (3 段階目): Ctrl+G/Ctrl+S 検索 view から ★固定した場合、
        // snapshot は検索 mode を consume したので解除しても自然な表示にならない (= items
        // だけ復元しても active=false で UI 不整合 / 「🌐 アイテム検索: ...」表示が残る)。
        // 検索 view 由来 snapshot + **まだ origin に居る** (= 検索 view の合成 path や
        // drilled container 内で解除) なら、検索開始前の現実 folder に load_folder で戻る。
        //
        // 段階履歴:
        // - c508ca25: origin == __search_results__ (= Ctrl+G flat view のみ) で synthetic
        //   判定 → drilled view (実 path) が漏れて 🌐 表示残るバグ
        // - 021c54fe: pre_snapshot_search_origin.is_some() のみで判定 → drilled view も
        //   救うが、captured child folder の中で解除しても検索前に飛ぶバグ (Codex P2)
        // - 本コミット: pre_snapshot_search_origin Some **かつ** at_origin の場合に限定。
        //   child folder の中で解除した場合は既存「解除直前のフォルダ維持」path に落ちる。
        if at_origin {
            if let Some(restore_to) = snap.pre_snapshot_search_origin.clone() {
                let subfolder_restore = match snap.source_label {
                    SnapshotSourceLabel::FavSearch { .. } => {
                        self.favsearch_subfolder_restore.take().map(|state| *state)
                    }
                    SnapshotSourceLabel::GlobalSearch { .. } => self
                        .global_search_subfolder_restore
                        .take()
                        .map(|state| *state),
                    _ => None,
                }
                .or_else(|| {
                    self.take_subfolder_expansion_restore_for_synthetic_path(Some(&restore_to))
                });
                // Use the same owner-aware restore boundary as search/smart-folder transitions.
                // Besides suppressing history, this restores synthetic subfolder/smart views
                // instead of handing their paths to the real-folder loader.
                let rating_view_stars =
                    self.view_return_rating_view_stars_for_path(Some(&restore_to));
                let return_context = self.view_return_context_from_parts(
                    Some(restore_to),
                    subfolder_restore,
                    rating_view_stars,
                );
                self.restore_view_return_origin(super::top_level_grid_view::TopLevelGridOrigin {
                    restore: return_context,
                    route: top_level_origin
                        .as_ref()
                        .map(|origin| origin.route.clone())
                        .unwrap_or_else(|| self.facet_navigation.route().clone()),
                });
                self.show_feedback_toast("★固定を解除しました".into());
                return;
            }
        }
        if at_origin {
            // origin のまま解除 → 元の items 復元 (= snapshot 元のフォルダに戻る)。
            let restore_membership: HashMap<SnapshotKey, usize> = snap
                .saved_items
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| snapshot_key_from_grid_item(item).map(|key| (key, idx)))
                .collect();
            // Resolve the item actually open now; navigation may have changed it since capture.
            let viewer_index_swap =
                self.prepare_snapshot_viewer_index_swap("deactivate", &restore_membership);

            // snapshot 中に subset (= self.thumbnails) で thumbnail worker が
            // Pending → Loaded に進めたものを、path key 経由で saved 側に merge する。
            // これをしないと「snapshot 解除後に新生成サムネが消える」(ユーザー報告)。
            // GPU TextureHandle は内部 Arc なので clone は cheap。
            use crate::grid_item::ThumbnailState;
            let mut merged_thumbnails = snap.saved_thumbnails;
            for (subset_idx, subset_thumb) in self.thumbnails.iter().enumerate() {
                if !matches!(subset_thumb, ThumbnailState::Loaded { .. }) {
                    continue; // Pending/Failed/Evicted は merge 対象外
                }
                let Some(subset_item) = self.items.get(subset_idx) else {
                    continue;
                };
                let Some(subset_key) = crate::snapshot::snapshot_key_from_grid_item(subset_item)
                else {
                    continue;
                };
                // saved 内で同じ path key の item を探す (O(saved) linear、実用上問題なし)
                if let Some(saved_idx) = snap.saved_items.iter().position(|it| {
                    crate::snapshot::snapshot_key_from_grid_item(it).as_ref() == Some(&subset_key)
                }) {
                    if let Some(slot) = merged_thumbnails.get_mut(saved_idx) {
                        // 既に Loaded のスロットも上書き OK (= 新しい方が確実に新しい render)
                        *slot = subset_thumb.clone();
                    }
                }
            }
            self.grid_scroll.renew_session();
            let mut folder_order = snap.saved_folder_order;
            folder_order.order_revision = self
                .folder_order
                .order_revision
                .max(folder_order.order_revision)
                .checked_add(1)
                .expect("folder order revision exhausted");
            self.folder_order = folder_order;
            self.replace_item_rows(snap.saved_items, super::item_rows::RowPageEdits::Reset);
            self.page_identity_index = snap.saved_page_identity_index;
            self.projection_recipe = snap.saved_projection_recipe;
            self.spread_presentation_source =
                snap.saved_viewing_state.spread_presentation_source.clone();
            self.thumbnails = merged_thumbnails;
            self.converted_archive_cache_paths = snap.saved_converted_archive_sources;
            self.catch_up_converted_archive_sources();
            self.image_metas = snap.saved_image_metas;
            self.visible_indices = snap.saved_visible_indices;
            self.grid_scroll.set_position(snap.saved_scroll_offset_y);
            // ネスト ZIP 由来の snapshot: saved_items (= ZIP 階層の items) と対で
            // ナビ状態も復元する。これをしないと「ZIP items なのに nav なし」になり、
            // BS が階層を戻らず ZIP ごと抜ける / ZipDir セルの Enter が無反応になる。
            self.zip_nav = snap.saved_zip_nav;
            // items_generation bump + invalidate (= Codex P1-1)
            // items を saved に戻したので、snapshot 中に走った ThumbMsg / pending が
            // 新 idx 配置に着地して壊さないよう invalidate。merged_thumbnails は
            // invalidate 後も保持される (= thumbnails 自体は invalidate 対象外)。
            if let Some(folder) = self.current_folder.clone() {
                let projection_key = self.current_folder_projection_key(&folder);
                if let Some(observation) = self
                    .folder_observation
                    .as_mut()
                    .filter(|observation| observation.source == folder)
                {
                    observation.generation = self.items_generation;
                    observation.projection_key = projection_key;
                }
            }
            self.invalidate_idx_state_and_queues();
            self.reconcile_restored_cover_thumbnails();
            self.move_grid_cursor(snap.saved_selected, crate::app::GridCursorIntent::Automatic);
            self.invalidate_snapshot_details_index_state();
            self.finish_snapshot_viewer_index_swap(viewer_index_swap);
            // Complete this same retained-list adoption with the saved presentation. Its
            // shift owner already belongs to saved_items and must not be subset-remapped.
            // DirectMedia is an ordinary reader, so retain its existing return behavior.
            if !matches!(snap.source_label, SnapshotSourceLabel::DirectMedia { .. }) {
                self.restore_snapshot_viewing_state(snap.saved_viewing_state);
                self.restore_view_trim_after_snapshot();
            }
            self.clear_tags_cache();
            // items を saved (元フォルダ) に戻したので、ページ編集状態も元 idx で hydrate
            // し直す (= activate の subset hydrate と対称、Codex P1)。snapshot 中に編集した分は
            // set_page_params 等が DB に同期保存済みなので、DB から読み直せば反映される。
            // (child folder 経路は load_folder 由来で既に hydrate 済みなので不要。検索 view 由来
            //  解除は上の at_origin + pre_search_origin 分岐で load_folder に入るのでこちらは通らない。)
            let origin = snap.origin.clone();
            if snap.page_edit_source == crate::snapshot::SnapshotPageEditSource::PreparedExact {
                self.prepare_page_edits_for_current_virtual_items();
            } else {
                self.rehydrate_page_edit_state_for_current_items(&origin);
            }
            if self.color_filter.enabled {
                self.mark_color_filter_scope_dirty();
                self.rebuild_visible_indices();
            }
            self.rebuild_snapshot_details_index_state();
        } else {
            // child folder の中で解除 → 現在の items はそのまま、snapshot state だけ捨てる
            // visible_indices は filter / current_folder に対して再構築
            let physical = self.current_folder.clone().filter(|path| {
                (match self.current_physical_source_kind() {
                    super::PhysicalSourceKind::Directory => true,
                    super::PhysicalSourceKind::ContainerFile => false,
                    super::PhysicalSourceKind::PathOnly => {
                        !crate::folder_tree::is_virtual_folder(path)
                            && !crate::folder_tree::is_paged_document_path(path)
                    }
                }) && crate::folder_order::physical_folder_order_eligible(
                    &self.settings,
                    path,
                    &self.items,
                )
            });
            if let Some(folder) = physical
                .as_ref()
                .filter(|folder| !self.folder_order_record_is_known_absent(folder))
            {
                // The retained fixed rows stay on the Snapshot surface while the existing
                // restore worker reads the ordinary folder. Only its successful adoption
                // publishes a normal physical listing with a completed Read input.
                self.preserve_cursor_hint_for_reload();
                self.restore_view_return_origin(super::top_level_grid_view::TopLevelGridOrigin {
                    restore: super::top_level_grid_view::TopLevelGridRestore::Folder(
                        folder.clone(),
                    ),
                    route: self.facet_navigation.route().clone(),
                });
            } else {
                if let Some(folder) = physical {
                    // The prepared index proves no record exists, so the already
                    // scanned child is also the ordinary list. Its materializer
                    // retained the complete pre-projection inventory even though
                    // snapshot navigation suppressed the manual-order input.
                    let revision = self
                        .folder_order
                        .order_revision
                        .checked_add(1)
                        .expect("folder order revision exhausted");
                    let inventory = std::mem::take(&mut self.folder_order.inventory);
                    *self.folder_order = crate::folder_order::FolderOrderState::from_listing(
                        &folder,
                        crate::folder_order::FolderOrderListingInput::from_read(Ok(None))
                            .with_stack(self.stack_mode_requested),
                        inventory,
                    );
                    self.folder_order.order_revision = revision;
                }
                let _ = self.top_level_grid_view.take_return_origin();
                self.mark_color_filter_scope_dirty();
                self.rebuild_visible_indices();
            }
        }
        self.show_feedback_toast("★固定を解除しました".into());
    }

    /// A close return selects the captured page/container only in its original fixed-list owner.
    pub(super) fn snapshot_return_to_pinned_list(
        &mut self,
        anchor: super::close_return::PinnedListAnchor,
    ) -> bool {
        let Some(snapshot) = self.snapshot.as_ref().filter(|snapshot| {
            self.is_snapshot_active() && snapshot.generation_id == anchor.snapshot_generation
        }) else {
            return false;
        };
        let cursor = anchor
            .page
            .as_ref()
            .and_then(|key| snapshot.membership.get(key).copied())
            .or_else(|| {
                anchor
                    .container
                    .as_ref()
                    .and_then(|key| self.snapshot_owner_entry_for_key(key))
            });
        let returned = self.snapshot_return_to_list_view();
        if returned {
            self.move_grid_cursor(cursor, crate::app::GridCursorIntent::Automatic);
            if cursor.is_some() {
                self.grid_scroll.set_reveal_requested(true);
            }
        }
        returned
    }

    /// Restore the retained fixed rows, thumbnails and logical origin. Backspace
    /// keeps its existing no-cursor/top-of-list behavior. At the origin there is
    /// no replacement (and no EPUB lease acquisition or feedback).
    pub(crate) fn snapshot_return_to_list_view(&mut self) -> bool {
        let Some(snap) = self.snapshot.as_ref() else {
            return false;
        };
        // No list replacement is needed at the origin, including an EPUB origin
        // whose display lease may no longer be available.
        if self.current_folder.as_ref().is_some_and(|path| {
            snapshot_key_from_path(path) == snapshot_key_from_path(&snap.origin)
        }) {
            return false;
        }
        // 必要な snapshot field を最初に clone して借用を切る (= 後段の mut self call と衝突しない)。
        // list_view_items / list_view_thumbnails は activate_snapshot 時に保存した clone を
        // 使う (= reconstruct だと folder 代表サムネが Pending に戻って「フォルダアイコン」
        // 表示になるユーザー報告対応)。
        let (
            snap_origin,
            archive_source_override,
            list_items,
            list_thumbs,
            list_sources,
            list_image_metas,
            list_identity_index,
            list_recipe,
            spread_presentation_source,
            exact_page_edits,
        ) = {
            let Some(snap) = self.snapshot.as_ref() else {
                return false;
            };
            (
                snap.origin.clone(),
                snap.list_view_archive_source_override.clone(),
                snap.list_view_items.clone(),
                snap.list_view_thumbnails.clone(),
                snap.list_view_converted_archive_sources.clone(),
                snap.list_view_image_metas.clone(),
                snap.list_view_page_identity_index.clone(),
                snap.list_view_projection_recipe.clone(),
                snap.saved_viewing_state.spread_presentation_source.clone(),
                // 検索 view 由来 snapshot は origin が cross-folder prefix なので rehydrate せず
                // clear のみ (= activate と同じ判定。pre_snapshot_search_origin Some が search 由来)。
                snap.page_edit_source == crate::snapshot::SnapshotPageEditSource::PreparedExact,
            )
        };
        let display_epub_source =
            match crate::pdf_loader::LeasedEpubPath::try_new(snap_origin.clone()) {
                Ok(source) => source,
                Err(reason) => {
                    self.show_open_admission_refusal(reason.into());
                    return false;
                }
            };
        let display_epub_source = display_epub_source
            .has_epub_lease()
            .then_some(display_epub_source);
        let n = list_items.len();
        // filter suppress 解除 (= snapshot list view は filter 通常適用)
        let _ = self.restore_rating_filter_suppression();
        // A pending reader also ends here; list-only preparation is not a reader.
        if self.projected_viewer_session_open() {
            self.close_fullscreen();
        }
        // snapshot 内から ZipFile を開いていた場合、その子 ZIP の zip_nav が残っている。
        // list view は start_loading_items を通さず items を差し替えるので、ここで明示的に
        // 破棄しないと stale zip_nav が list view 上の BS で旧 ZIP 階層を復活させる
        // (レビュー P2)。子 ZIP を離れるのでネスト ZIP バイト列キャッシュも合わせて破棄。
        if self.zip_nav.take().is_some() {
            crate::zip_loader::clear_nested_cache();
        }
        // items 入れ替え (= 保存したサムネ付き state を復帰)
        self.grid_scroll.renew_session();
        self.retire_folder_order_for_listing();
        self.replace_item_rows(list_items, super::item_rows::RowPageEdits::Reset);
        self.page_identity_index = list_identity_index;
        self.projection_recipe = list_recipe;
        self.spread_presentation_source = spread_presentation_source;
        self.thumbnails = list_thumbs;
        self.converted_archive_cache_paths = list_sources;
        self.catch_up_converted_archive_sources();
        self.image_metas = list_image_metas;
        self.visible_indices = (0..n).collect();
        self.display_epub_source = display_epub_source;
        self.current_folder = Some(snap_origin.clone());
        self.archive_source_override = archive_source_override;
        self.address = self
            .archive_source_override
            .as_ref()
            .unwrap_or(&snap_origin)
            .display()
            .to_string();
        self.grid_scroll.set_position(0.0);
        self.grid_scroll.clear_edge();
        self.move_grid_cursor(None, crate::app::GridCursorIntent::Automatic);
        // items_generation bump + invalidate (= Codex P1-1)
        self.invalidate_idx_state_and_queues();
        self.reconcile_restored_cover_thumbnails();
        self.invalidate_snapshot_details_index_state();
        self.clear_tags_cache();
        // snapshot list (= subset) に戻したので、ページ編集状態も subset idx で合わせ直す
        // (= activate と同じ、Codex P1)。通常フォルダ由来は origin の DB から hydrate
        // (child folder で編集した分は DB に同期保存済みなので subset 該当ページに反映される)。
        // Prepared virtual sources use their exact keys; physical sources keep prefix hydrate.
        if exact_page_edits {
            self.prepare_page_edits_for_current_virtual_items();
        } else {
            self.rehydrate_page_edit_state_for_current_items(&snap_origin);
        }
        if self.color_filter.enabled {
            self.mark_color_filter_scope_dirty();
            self.rebuild_visible_indices();
        }
        self.rebuild_snapshot_details_index_state();
        self.show_feedback_toast("★固定リストに戻りました".into());
        true
    }

    /// 検索系を全部 close する (= snapshot ON 時に呼ぶ)。
    ///
    /// 戻り値: いずれかの検索が active だったか (= toast 文面の分岐用)。
    fn close_searches_for_snapshot(&mut self) -> bool {
        let mut had_active = false;

        // 戻り先は activate_snapshot で保存済み。固定一覧へ検索結果を遅着させず、
        // タグ専用列・選択情報も同じ検索の終了境界で退役させる。
        if self.tag_view.active || self.items_are_tag_view || self.tag_view_pending.is_some() {
            had_active = true;
            let _ = self.dismiss_tag_view_without_restore();
        }

        // Ctrl+F (= text search): search bar を閉じる + pending cancel + query クリア
        if self.show_search_bar {
            had_active = true;
            self.show_search_bar = false;
            self.clear_search_draft_on_end(crate::ui_pinned_search::PinnedSearchKind::Local);
            self.cancel_search_pending();
        }

        // Ctrl+S (= favsearch): active false + query/last_executed クリア
        if self.favsearch.active {
            had_active = true;
            self.favsearch.active = false;
            self.clear_search_draft_on_end(crate::ui_pinned_search::PinnedSearchKind::Container);
            self.favsearch.last_executed.clear();
            // FavSearchPending は take すれば drop で rx 閉じる (= cancel field は private、
            // 既存パターンも take で済ませている)
            self.favsearch_pending = None;
        }

        // 戻り先は保存済み。通常の終了境界でaccepted・prepareも含めて退役する。
        if self.global_search.active {
            had_active = true;
            let _ = self.dismiss_global_search_without_restore();
        }

        had_active
    }

    // ─── snapshot navigation (§4.6 混合 nav resolver) ──────────────────────────────────────

    /// 現在 fullscreen で開いている path を返す。
    /// snapshot 中で folder enter 後の場合、items は folder contents なので
    /// items[fullscreen_idx] の path を取り出す。
    pub(crate) fn snapshot_current_fullscreen_path(&self) -> Option<std::path::PathBuf> {
        let idx = self.fullscreen_idx?;
        let item = self.items.get(idx)?;
        // GridItem の path は display_path() ではなく真の path を取り出す必要がある
        use crate::grid_item::GridItem;
        match item {
            GridItem::Folder(p)
            | GridItem::Image(p)
            | GridItem::Video(p)
            | GridItem::Audio(p)
            | GridItem::ZipFile(p)
            | GridItem::PdfFile(p) => Some(p.clone()),
            GridItem::ConvertibleArchive { path, .. } => Some(path.clone()),
            GridItem::ZipImage {
                zip_path,
                entry_name,
            } => {
                // `<zip>/<entry>` 形式で構築 (= snapshot_key_from_path の split_archive_path
                // と整合)
                let mut p = zip_path.clone();
                p.push(entry_name);
                Some(p)
            }
            GridItem::PdfPage {
                pdf_path, page_num, ..
            } => {
                // `<book>/p:<num>` 形式。Windows で PathBuf::push("p:1") を使うと
                // `p:` がドライブ指定と見なされ、本のパスが失われる。
                let mut pseudo_path = pdf_path.as_os_str().to_os_string();
                pseudo_path.push("/");
                pseudo_path.push(format!("p:{page_num}"));
                Some(pseudo_path.into())
            }
            _ => None,
        }
    }

    /// snapshot 内の **次/前 entry** index を計算する (= 混合 nav の Arrow 用)。
    ///
    /// `current_idx` が None なら snapshot 先頭 / 末尾を返す (= snapshot に最初に入る場合)。
    /// forward=true なら次へ、false なら前へ。末尾 (= wrap せず stop) なら None。
    pub(crate) fn snapshot_next_arrow_entry(
        &self,
        current_idx: Option<usize>,
        forward: bool,
    ) -> Option<usize> {
        let snap = self.snapshot.as_ref()?;
        let n = snap.items.len();
        if n == 0 {
            return None;
        }
        match current_idx {
            None => Some(if forward { 0 } else { n - 1 }),
            Some(i) => {
                if forward {
                    if i + 1 < n { Some(i + 1) } else { None }
                } else {
                    if i > 0 { Some(i - 1) } else { None }
                }
            }
        }
    }

    /// snapshot 内の **次/前 playable image-like entry** index (= Ctrl+PageUp/Down +
    /// slideshow 末尾用)。Folder/Zip/Pdf entry は skip。
    pub(crate) fn snapshot_next_playable_entry(
        &self,
        current_idx: Option<usize>,
        forward: bool,
    ) -> Option<usize> {
        let snap = self.snapshot.as_ref()?;
        let n = snap.items.len();
        if n == 0 {
            return None;
        }
        let start: isize = match current_idx {
            None => {
                if forward {
                    -1
                } else {
                    n as isize
                }
            }
            Some(i) => i as isize,
        };
        let step: isize = if forward { 1 } else { -1 };
        let mut cur = start + step;
        while cur >= 0 && cur < n as isize {
            let idx = cur as usize;
            if snap.items[idx].kind.is_playable_leaf() {
                return Some(idx);
            }
            cur += step;
        }
        None
    }

    /// snapshot 内 entry を open する (= load_folder + open_fullscreen のエントリポイント)。
    ///
    /// 動作:
    /// - playable leaf (Image/Video/ZipImage/PdfPage):
    ///   - 現在 items に同 path があれば `open_fullscreen(items_idx)` で直接
    ///   - 無ければ owner folder を `load_folder` してから fullscreen 開く
    /// - container (Folder/ZipFile/PdfFile):
    ///   - `load_folder(container_path)` で中身を items に展開
    ///   - 完了後に **最初の playable item を fullscreen で開く** (= 設計 §4.6)
    ///   - スライドショー継続の場合は `resume_slideshow` で起動
    ///
    /// 戻り値は snapshot の読書要求の受理。一般の分類/変換へ渡った場合は
    /// 一覧読み込みが続いていても false を返し、snapshot の読書は終了する。
    pub(crate) fn snapshot_open_entry(
        &mut self,
        entry_idx: usize,
        resume_slideshow: bool,
        history_trigger: crate::app::HistoryTrigger,
    ) -> bool {
        let opened = self.snapshot_open_entry_with_navigation(
            entry_idx,
            resume_slideshow,
            history_trigger,
            None,
        );
        if opened == SnapshotEntryOpen::Refused {
            self.finish_required_fullscreen_folder_scan_failure();
        }
        opened.accepted()
    }

    fn begin_snapshot_archive_cache_open(
        &mut self,
        entry_idx: usize,
        path: PathBuf,
        destination: SnapshotArchiveCacheDestination,
    ) -> bool {
        let handed_off = matches!(
            &destination,
            SnapshotArchiveCacheDestination::Entry {
                resume_slideshow: SnapshotSlideshowResume::HandedOff,
                ..
            }
        );
        let Some(snapshot) = self.snapshot.as_ref() else {
            return false;
        };
        let Some(entry) = snapshot.items.get(entry_idx) else {
            return false;
        };
        let request = SnapshotArchiveCacheOpen {
            source: SnapshotArchiveSourceProof {
                generation_id: snapshot.generation_id,
                key: entry.key.clone(),
                kind: entry.kind,
                target: entry.target.clone(),
            },
            destination,
        };
        match self.start_open_path_classification(
            path,
            super::ClassifiedOpenContinuation::SnapshotArchiveCacheOnly(request),
        ) {
            super::OpenAdmission::Accepted => {
                if handed_off {
                    self.retire_slideshow_playback();
                }
                true
            }
            super::OpenAdmission::Refused(reason) => {
                self.show_open_admission_refusal(reason);
                false
            }
            super::OpenAdmission::NotApplicable => false,
        }
    }

    pub(super) fn finish_snapshot_archive_cache_open(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        kind: super::OpenPathKind,
        request: SnapshotArchiveCacheOpen,
        navigation: Option<super::MainListNavigation>,
    ) {
        if !request.source.is_current(self) || kind != super::OpenPathKind::File {
            return;
        }
        // The classification worker has proved this is not a subsequent RAR volume.
        // This route remains cache-only: a miss never opens a conversion dialog.
        let Some(cached) = self.try_archive_cache_lookup(&path) else {
            self.show_feedback_warning(
                "変換対応アーカイブは★固定範囲内で開けません (解除してから開いてください)".into(),
            );
            if request.opens_entry() {
                self.release_fs_nav_lock();
            }
            return;
        };
        if let Some(navigation) = navigation {
            let dfs = match &request.destination {
                SnapshotArchiveCacheDestination::Entry {
                    resume_slideshow,
                    history_trigger,
                } if self.fullscreen_idx.is_some()
                    || !matches!(resume_slideshow, SnapshotSlideshowResume::No) =>
                {
                    Some(super::PhysicalHistoryDfsContinuation {
                        target: None,
                        queued_steps: 0,
                        mode: if !matches!(resume_slideshow, SnapshotSlideshowResume::No) {
                            super::FolderNavMode::SlideshowNext
                        } else {
                            super::FolderNavMode::Fullscreen {
                                landing: crate::app::FolderNavLanding::Configured,
                            }
                        },
                        history_trigger: *history_trigger,
                        restore_video_tile: false,
                        resume_slideshow: !matches!(resume_slideshow, SnapshotSlideshowResume::No),
                        fullscreen: true,
                    })
                }
                _ => None,
            };
            let reading = dfs.is_some();
            if self.start_snapshot_archive_cache_transition(path, cached, navigation, dfs) {
                if reading {
                    if let SnapshotArchiveCacheDestination::Entry {
                        resume_slideshow, ..
                    } = request.destination
                    {
                        self.accept_snapshot_archive_navigation(ctx, resume_slideshow);
                    }
                }
            } else if request.opens_entry() {
                self.release_fs_nav_lock();
            }
            return;
        }
        match request.destination {
            SnapshotArchiveCacheDestination::Entry {
                resume_slideshow,
                history_trigger,
            } => {
                self.accept_snapshot_archive_navigation(ctx, resume_slideshow);
                match self.snapshot_load_and_open(
                    cached,
                    !matches!(resume_slideshow, SnapshotSlideshowResume::No),
                    None,
                    history_trigger,
                    Some(super::OpenPathKind::File),
                ) {
                    SnapshotEntryOpen::Refused => {
                        self.finish_required_fullscreen_folder_scan_failure()
                    }
                    // Successful open/enumeration keeps its existing display-readiness completion.
                    SnapshotEntryOpen::OpenedHere | SnapshotEntryOpen::HandedOff => {}
                }
            }
            SnapshotArchiveCacheDestination::Grid => {
                // Cache grid completion owns no reader/sequence; the loader reports refusal.
                match self.snapshot_load_grid_with_scan(
                    cached,
                    None,
                    None,
                    Some(super::OpenPathKind::File),
                ) {
                    super::FolderOpenOutcome::Loaded
                    | super::FolderOpenOutcome::Classifying
                    | super::FolderOpenOutcome::ConversionDialogOpened
                    | super::FolderOpenOutcome::Ignored
                    | super::FolderOpenOutcome::Refused(_) => {}
                }
            }
        }
    }

    fn accept_snapshot_archive_navigation(
        &mut self,
        ctx: &egui::Context,
        resume: SnapshotSlideshowResume,
    ) {
        if matches!(resume, SnapshotSlideshowResume::HandedOff)
            && let Some(fs_idx) = self.fullscreen_idx
            && let Some(super::FsHoldover::FolderNavigation(previous, _)) =
                self.fs_holdover_tex.as_deref()
        {
            let previous = previous.clone();
            self.begin_fs_folder_navigation_sequence_from_previous(ctx, fs_idx, previous);
        } else {
            self.accept_snapshot_navigation(Some(ctx), true);
        }
    }

    fn accept_snapshot_navigation(&mut self, ctx: Option<&egui::Context>, reload: bool) {
        let (Some(ctx), Some(fs_idx)) = (ctx, self.fullscreen_idx) else {
            return;
        };
        if reload {
            self.begin_fs_folder_navigation_sequence(ctx, fs_idx);
        }
    }

    fn snapshot_book_uses_history(&self, path: &Path) -> bool {
        self.main_folder_history_available()
            && !self.navigation_scope.is_detached_physical()
            && path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ["zip", "cbz", "epub"]
                        .iter()
                        .any(|book| ext.eq_ignore_ascii_case(book))
                })
    }

    /// Carry the reading intent into the book's existing preparation route. This request,
    /// then its hydration owner, owns reopen and leaf selection until success or retirement.
    fn start_snapshot_book_reading(
        &mut self,
        entry_idx: usize,
        path: PathBuf,
        target: Option<crate::snapshot::SnapshotTarget>,
        resume_slideshow: bool,
        history_trigger: super::HistoryTrigger,
        ctx: Option<&egui::Context>,
    ) -> bool {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return false;
        };
        let Some(entry) = snapshot.items.get(entry_idx) else {
            return false;
        };
        let proof = SnapshotArchiveSourceProof {
            generation_id: snapshot.generation_id,
            key: entry.key.clone(),
            kind: entry.kind,
            target: entry.target.clone(),
        };
        if self.document_open_modal_admission_blocked() {
            if !resume_slideshow {
                self.record_document_open_modal_refusal("snapshot_book_navigation");
            }
            self.show_open_admission_refusal(super::OpenAdmissionRefusal::DocumentOpenBusy);
            return false;
        }
        // These fixed book/container-page entries identify a file. Bypassing the ordinary
        // dispatcher must not bypass its format policy, even while the fixed rows persist.
        if let Some(reason) =
            self.physical_open_file_type_refusal(&path, Some(super::OpenPathKind::File))
        {
            self.show_open_admission_refusal(reason);
            return false;
        }
        let Some(mut navigation) = self.capture_physical_open_navigation(
            &super::OpenRequestOwner::Navigation,
            &path,
            crate::auto_aspect::AutoAspectResetCause::Navigation,
        ) else {
            return false;
        };
        navigation.source_proof = super::MainListSourceProof::Snapshot(proof);
        let continuation = super::PhysicalHistoryDfsContinuation {
            queued_steps: 0,
            mode: if resume_slideshow {
                super::FolderNavMode::SlideshowNext
            } else {
                super::FolderNavMode::Fullscreen {
                    landing: crate::app::FolderNavLanding::Configured,
                }
            },
            history_trigger,
            restore_video_tile: false,
            resume_slideshow,
            fullscreen: true,
            target,
        };
        let search_origin = self.capture_search_open_origin();
        let intent = super::PhysicalHistoryIntent::Navigation {
            replay: None,
            auto_fullscreen: false,
        };
        if !Self::path_needs_open_classification(&path) {
            // ZIP/CBZ entries already identify a file. Keep their released direct
            // preflight route, whose LocationNavigation owner also gates grid input.
            // The source-proof boundary above shares the classifier's modal admission.
            let accepted = self.start_physical_history_transition_classified_with_search_origin(
                intent,
                path,
                Some(continuation),
                Some(super::OpenPathKind::File),
                super::StartupListIntent::PageContinuation,
                navigation,
                None,
                super::MainListRequestStage::Admission,
                search_origin,
            );
            if accepted {
                self.accept_snapshot_navigation(ctx, true);
                if resume_slideshow && self.slideshow_shuffle_active() {
                    self.retire_slideshow_playback();
                }
            }
            return accepted;
        }
        match self.start_open_path_classification_with_navigation(
            path,
            super::ClassifiedOpenContinuation::Physical {
                intent,
                dfs_continuation: Some(continuation),
                restore_intent: super::StartupListIntent::PageContinuation,
                search_origin,
            },
            navigation,
            super::MainListRequestStage::Admission,
        ) {
            super::OpenAdmission::Accepted => {
                self.accept_snapshot_navigation(ctx, true);
                if resume_slideshow && self.slideshow_shuffle_active() {
                    self.retire_slideshow_playback();
                }
                true
            }
            super::OpenAdmission::Refused(reason) => {
                self.show_open_admission_refusal(reason);
                false
            }
            super::OpenAdmission::NotApplicable => unreachable!("explicit book classification"),
        }
    }

    fn snapshot_open_entry_with_navigation(
        &mut self,
        entry_idx: usize,
        resume_slideshow: bool,
        history_trigger: crate::app::HistoryTrigger,
        ctx: Option<&egui::Context>,
    ) -> SnapshotEntryOpen {
        use crate::grid_item::GridItem;
        use crate::snapshot::{SnapshotEntryKind, SnapshotTarget};
        let Some(snap) = self.snapshot.as_ref() else {
            return SnapshotEntryOpen::Refused;
        };
        let Some(entry) = snap.items.get(entry_idx) else {
            return SnapshotEntryOpen::Refused;
        };
        let entry_kind = entry.kind;
        // 構造化 target を使う (Codex P1-1 fix): display 文字列の round-trip 破綻を回避
        let entry_target = entry.target.clone();
        match entry_kind {
            SnapshotEntryKind::Image | SnapshotEntryKind::Video | SnapshotEntryKind::Audio => {
                let SnapshotTarget::Fs(target_path) = entry_target.clone() else {
                    return SnapshotEntryOpen::Refused;
                };
                // 現在 items の中に同 path があれば直接 open (音声も Inc 3 で音楽ビューを開く)
                if let Some(idx) = self.items.iter().position(|it| match it {
                    GridItem::Image(p) | GridItem::Video(p) | GridItem::Audio(p) => {
                        *p == target_path
                    }
                    _ => false,
                }) {
                    self.accept_snapshot_navigation(ctx, false);
                    self.open_fullscreen(idx, history_trigger);
                    if resume_slideshow {
                        self.begin_slideshow_playback(idx);
                    }
                    return SnapshotEntryOpen::OpenedHere;
                }
                // 該当 path が現在 items に無い → owner folder を load してから対象 leaf を open
                // (Codex 3rd P2 fix: 旧版は target を渡していなかったので first playable に
                // 着地していた)
                if let Some(folder) = target_path.parent().map(|p| p.to_path_buf()) {
                    if self.snapshot_entry_uses_worker_scan(entry_kind) {
                        return SnapshotEntryOpen::handoff(self.start_snapshot_entry_scan(
                            entry_idx,
                            folder,
                            false,
                            resume_slideshow,
                            history_trigger,
                        ));
                    }
                    self.accept_snapshot_navigation(ctx, true);
                    return self.snapshot_load_and_open(
                        folder,
                        resume_slideshow,
                        Some(entry_target),
                        history_trigger,
                        Some(super::OpenPathKind::Directory),
                    );
                }
                SnapshotEntryOpen::Refused
            }
            SnapshotEntryKind::ZipImage => {
                let SnapshotTarget::ZipImage {
                    zip_path,
                    entry_name,
                } = entry_target.clone()
                else {
                    return SnapshotEntryOpen::Refused;
                };
                // 現在 items の中に同 zip/entry があれば直接 open
                if let Some(idx) = self.items.iter().position(|it| match it {
                    GridItem::ZipImage {
                        zip_path: zp,
                        entry_name: en,
                    } => *zp == zip_path && *en == entry_name,
                    _ => false,
                }) {
                    self.accept_snapshot_navigation(ctx, false);
                    self.open_fullscreen(idx, history_trigger);
                    if resume_slideshow {
                        self.begin_slideshow_playback(idx);
                    }
                    return SnapshotEntryOpen::OpenedHere;
                }
                // 該当 zip が現在開かれていない → zip を load してから対象 entry を open
                if self.snapshot_book_uses_history(&zip_path) {
                    return SnapshotEntryOpen::handoff(self.start_snapshot_book_reading(
                        entry_idx,
                        zip_path,
                        Some(entry_target),
                        resume_slideshow,
                        history_trigger,
                        ctx,
                    ));
                }
                self.accept_snapshot_navigation(ctx, true);
                return self.snapshot_load_and_open(
                    zip_path,
                    resume_slideshow,
                    Some(entry_target),
                    history_trigger,
                    Some(super::OpenPathKind::File),
                );
            }
            SnapshotEntryKind::PdfPage => {
                let SnapshotTarget::PdfPage { pdf_path, page_num } = entry_target.clone() else {
                    return SnapshotEntryOpen::Refused;
                };
                if let Some(idx) = self.items.iter().position(|it| match it {
                    GridItem::PdfPage {
                        pdf_path: pp,
                        page_num: pn,
                        ..
                    } => *pp == pdf_path && *pn == page_num,
                    _ => false,
                }) {
                    self.accept_snapshot_navigation(ctx, false);
                    self.open_fullscreen(idx, history_trigger);
                    if resume_slideshow {
                        self.begin_slideshow_playback(idx);
                    }
                    return SnapshotEntryOpen::OpenedHere;
                }
                if self.snapshot_book_uses_history(&pdf_path) {
                    return SnapshotEntryOpen::handoff(self.start_snapshot_book_reading(
                        entry_idx,
                        pdf_path,
                        Some(entry_target),
                        resume_slideshow,
                        history_trigger,
                        ctx,
                    ));
                }
                self.accept_snapshot_navigation(ctx, true);
                let Some(proof) = self.snapshot_entry_source_proof(entry_idx) else {
                    return SnapshotEntryOpen::Refused;
                };
                let navigation = self
                    .capture_physical_open_navigation(
                        &super::OpenRequestOwner::Navigation,
                        &pdf_path,
                        crate::auto_aspect::AutoAspectResetCause::Navigation,
                    )
                    .map(|mut navigation| {
                        navigation.source_proof = super::MainListSourceProof::Snapshot(proof);
                        navigation
                    });
                // Plain PDF keeps direct enumeration (and its warm display), carrying
                // the fixed-page authorization to the cold result's adoption boundary.
                return self.snapshot_load_and_open_with_scan(
                    pdf_path,
                    resume_slideshow,
                    Some(entry_target),
                    history_trigger,
                    None,
                    navigation,
                    Some(super::OpenPathKind::File),
                );
            }
            SnapshotEntryKind::Folder | SnapshotEntryKind::ZipFile | SnapshotEntryKind::PdfFile => {
                let SnapshotTarget::Fs(container_path) = entry_target else {
                    return SnapshotEntryOpen::Refused;
                };
                // container 経路は target None (= first playable に着地)
                if self.snapshot_entry_uses_worker_scan(entry_kind) {
                    return SnapshotEntryOpen::handoff(self.start_snapshot_entry_scan(
                        entry_idx,
                        container_path,
                        false,
                        resume_slideshow,
                        history_trigger,
                    ));
                }
                if (self.fullscreen_idx.is_some() || resume_slideshow)
                    && self.snapshot_book_uses_history(&container_path)
                {
                    return SnapshotEntryOpen::handoff(self.start_snapshot_book_reading(
                        entry_idx,
                        container_path,
                        None,
                        resume_slideshow,
                        history_trigger,
                        ctx,
                    ));
                }
                self.accept_snapshot_navigation(ctx, true);
                return self.snapshot_load_and_open(
                    container_path,
                    resume_slideshow,
                    None,
                    history_trigger,
                    Some(if entry_kind == SnapshotEntryKind::Folder {
                        super::OpenPathKind::Directory
                    } else {
                        super::OpenPathKind::File
                    }),
                );
            }
            SnapshotEntryKind::ConvertibleArchive => {
                // ConvertibleArchive (= RAR/7z/LZH 等) は format を保持して別経路 (= 変換 cache
                // 確認 + 必要なら変換 dialog) で開く。snapshot 中の自動 open は cache hit 時
                // のみサポート (= dialog が出る case は snapshot scope を逸脱するため skip)。
                let SnapshotTarget::ConvertibleArchive { path, format } = entry_target else {
                    return SnapshotEntryOpen::Refused;
                };
                let _ = format; // 変換 dialog は snapshot scope 外、cache hit 時のみ自動 open
                if self.settings.archive_file_handling_ignores_convertible() {
                    self.show_feedback_warning(
                        "設定により RAR / 7z / LZH アーカイブを無視しています".into(),
                    );
                    return SnapshotEntryOpen::Refused;
                }
                SnapshotEntryOpen::handoff(self.begin_snapshot_archive_cache_open(
                    entry_idx,
                    path,
                    SnapshotArchiveCacheDestination::Entry {
                        resume_slideshow: SnapshotSlideshowResume::for_admission(
                            resume_slideshow,
                            self.slideshow_shuffle_active(),
                        ),
                        history_trigger,
                    },
                ))
            }
        }
    }

    /// snapshot internal nav flag を立てて load_folder + 対象 leaf or 最初の playable item を
    /// fullscreen で開く。
    ///
    /// `target` が `Some` なら、load 完了後に items 内で対象を探して open (Codex 3rd P2 fix:
    /// 対象画像でなくフォルダ先頭に着地するバグの修正)。マッチしなければ first playable に
    /// fallback。`target` が `None` (= container 経路) なら first playable を開く。
    ///
    /// `load_folder_with_scan` の snapshot guard を bypass するため、`snapshot_internal_nav`
    /// を true にしてから呼ぶ。flag は呼び出し後に false に戻す (= scope guard pattern)。
    fn snapshot_load_and_open(
        &mut self,
        folder_path: std::path::PathBuf,
        resume_slideshow: bool,
        target: Option<crate::snapshot::SnapshotTarget>,
        history_trigger: crate::app::HistoryTrigger,
        source_kind: Option<super::OpenPathKind>,
    ) -> SnapshotEntryOpen {
        self.snapshot_load_and_open_with_scan(
            folder_path,
            resume_slideshow,
            target,
            history_trigger,
            None,
            None,
            source_kind,
        )
    }

    fn snapshot_load_grid_with_scan(
        &mut self,
        folder_path: PathBuf,
        pre_scan: Option<super::ScannedDir>,
        navigation: Option<super::MainListNavigation>,
        source_kind: Option<super::OpenPathKind>,
    ) -> super::FolderOpenOutcome {
        self.snapshot_internal_nav = true;
        let outcome = if let Some(scan) = pre_scan {
            self.load_folder_or_convert_archive_with_auto_fullscreen_classified_with_navigation_at_stage(
                folder_path, false, super::OpenRequestOwner::Navigation,
                Some(super::OpenPathKind::Directory), Some(scan),
                super::StartupListIntent::ExplicitList, navigation,
                super::MainListRequestStage::Continuation, DirectoryScanRoute::MainWorker,
            )
        } else {
            // Preserve the original dispatcher (including path classification) for ZIP/PDF
            // and non-main contexts. A fixed PDF page supplies its native source proof.
            let source_kind = self.prefer_scanned_directory_kind(&folder_path, source_kind);
            self.load_folder_or_convert_archive_with_auto_fullscreen_owned_with_navigation_and_source_kind(
                folder_path,
                false,
                super::OpenRequestOwner::Navigation,
                super::StartupListIntent::ExplicitList,
                super::MainListRequestStage::Admission,
                DirectoryScanRoute::MainWorker,
                navigation,
                source_kind,
            )
        };
        self.snapshot_internal_nav = false;
        if self.rating_filter_suppressed_at.is_some() {
            self.rebuild_visible_indices();
        }
        outcome
    }

    fn snapshot_load_and_open_with_scan(
        &mut self,
        folder_path: PathBuf,
        resume_slideshow: bool,
        target: Option<crate::snapshot::SnapshotTarget>,
        history_trigger: super::HistoryTrigger,
        pre_scan: Option<super::ScannedDir>,
        navigation: Option<super::MainListNavigation>,
        source_kind: Option<super::OpenPathKind>,
    ) -> SnapshotEntryOpen {
        let was_fs = self.fullscreen_idx.is_some();
        // 現在 fullscreen を閉じる (= items が入れ替わるので)
        if was_fs {
            self.close_fullscreen_content();
        }
        // guard bypass
        match self.snapshot_load_grid_with_scan(folder_path, pre_scan, navigation, source_kind) {
            super::FolderOpenOutcome::Loaded => {}
            super::FolderOpenOutcome::Ignored | super::FolderOpenOutcome::Refused(_) => {
                return SnapshotEntryOpen::Refused;
            }
            super::FolderOpenOutcome::Classifying
            | super::FolderOpenOutcome::ConversionDialogOpened => {
                // General grid continuation cannot reopen this reader; callers finish RequestFailed after teardown.
                return SnapshotEntryOpen::Refused;
            }
        }
        // ★一時解除中の自動発動は `maybe_restore_rating_filter_if_out_of_scope`
        // (= load_folder 末尾で呼ばれる) が現在 folder の★を見て自動再評価するので、
        // ここで明示的に呼ぶ必要はない (= 旧版で必要だった理由が消えた)。
        // ただし suppress 発動後に rebuild_visible_indices が走らないケースがある
        // (= 一部の load_folder 経路) ので、念のため rebuild を呼ぶ。
        // open 意図 (= was_fs / resume_slideshow / 明示 target) が無ければ何もしない。
        // Codex 4th P2 fix: `target.is_some()` も open 条件に含める (grid 経路の snapshot
        // leaf navigation でも target で指定された leaf を開く)。
        if !(was_fs || resume_slideshow || target.is_some()) {
            return SnapshotEntryOpen::HandedOff;
        }
        // ZIP/PDF は非同期列挙なので、この時点では items がまだ揃っていない。その場合は
        // target を deferred reopen に載せ、`poll_zip_enumerate` /
        // `poll_pdf_enumerate` 完了時に解決して開く (Codex P2 fix: 旧版は同期 lookup のみで
        // first playable / 先頭に着地し、ロックリストから未展開 ZIP/PDF 内ページへの
        // ジャンプ・スライドショー復帰が対象ページに到達しなかった)。
        if self.pdf_enumerate_pending.is_some() || self.zip_enumerate_pending.is_some() {
            self.fs_nav_after_pdf_enumerate = Some(crate::app::DeferredFsReopen {
                viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                history_trigger,
                resume_slideshow,
                target: target.map_or(
                    crate::app::DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation),
                    crate::app::DeferredFsTarget::Preferred,
                ),
                position: (false).into(),
                from_explicit_open: false,
                preserve_after_password_prompt: false,
            });
            return SnapshotEntryOpen::HandedOff;
        }
        // 同期に items が揃った場合 (= 通常フォルダ / cache hit PDF placeholder 等) は即 open:
        // - target Some → items 内で対象 leaf を探す
        // - target None or マッチしない → 最初の playable item に fallback
        use crate::grid_item::GridItem;
        let open_idx = target
            .as_ref()
            .and_then(|t| self.resolve_snapshot_target_idx(t))
            .or_else(|| {
                self.items.iter().position(|it| {
                    matches!(
                        it,
                        GridItem::Image(_)
                            | GridItem::Video(_)
                            | GridItem::ZipImage { .. }
                            | GridItem::PdfPage { .. }
                    )
                })
            });
        let open_idx = self.slideshow_folder_entry_candidate_with_notice(
            open_idx,
            resume_slideshow,
            target.is_some(),
        );
        if let Some(idx) = open_idx {
            self.open_fullscreen(idx, history_trigger);
            if resume_slideshow {
                self.begin_slideshow_playback(idx);
            }
            SnapshotEntryOpen::OpenedHere
        } else {
            SnapshotEntryOpen::Refused
        }
    }

    /// Open one explicitly chosen similar-result leaf without falling back to another item.
    /// Physical directories are scanned by the existing worker first, so a failed read leaves
    /// the current viewer untouched. Archive/PDF containers keep a typed navigation owner from
    /// teardown through asynchronous enumerate and password retry.
    pub(crate) fn open_required_fullscreen_location(
        &mut self,
        ctx: &egui::Context,
        folder_path: PathBuf,
        target: crate::snapshot::SnapshotTarget,
        history_trigger: crate::app::HistoryTrigger,
    ) {
        self.open_required_fullscreen_location_with_purpose(
            ctx,
            folder_path,
            target,
            history_trigger,
            crate::app::FsNavigationPurpose::Ordinary,
        );
    }

    pub(crate) fn open_required_fullscreen_location_with_purpose(
        &mut self,
        ctx: &egui::Context,
        folder_path: PathBuf,
        target: crate::snapshot::SnapshotTarget,
        history_trigger: crate::app::HistoryTrigger,
        navigation_purpose: crate::app::FsNavigationPurpose,
    ) {
        self.capture_main_list_restore_cursor();
        if matches!(target, crate::snapshot::SnapshotTarget::Fs(_)) {
            // Accepting the new scan supersedes any old ZIP/PDF enumerate or password retry.
            // The current viewer remains intact until this physical scan succeeds.
            self.finish_similar_move_diagnostic("async_replaced");
            self.retire_superseded_required_fullscreen_async_request();
            self.start_required_fullscreen_folder_open(
                folder_path,
                target,
                history_trigger,
                navigation_purpose,
            );
            return;
        }
        self.open_required_fullscreen_from_location_load(
            ctx,
            folder_path,
            target,
            history_trigger,
            navigation_purpose,
        );
    }

    fn retire_superseded_required_fullscreen_async_request(&mut self) {
        self.cancel_inflight_order_dependent_folder_nav();
        self.pdf_enumerate_pending = None;
        self.zip_enumerate_pending = None;
        self.pdf_password_request = None;
        self.pdf_password_input.clear();
        self.pdf_password_error = None;
        self.pdf_password_save = false;
        self.fs_nav_after_pdf_enumerate = None;
    }

    /// A refused reader continuation keeps an existing page when one still exists. After
    /// snapshot teardown or a PDF password gap, no page remains and the viewer really ends.
    pub(crate) fn finish_required_fullscreen_folder_scan_failure(&mut self) {
        let finish = if self.fullscreen_idx.is_some() {
            crate::app::FsNavigationSequenceFinish::Superseded
        } else {
            crate::app::FsNavigationSequenceFinish::RequestFailed
        };
        self.finish_fs_navigation_sequence(finish);
    }

    pub(crate) fn finish_fullscreen_navigation_for_true_close(&mut self) {
        // A live return can defer content teardown until the main UI dispatcher.
        // Its accepted Close already ends this viewer's automatic navigation owner.
        self.stop_projected_slideshow_for_presentation_close();
        self.finish_collection_navigation_intent(
            super::collection_navigation::CollectionNavigationEnd::PresentationClosed,
        );
        self.cancel_sidecar_restore_fullscreen_reopen();
        self.cancel_required_fullscreen_folder_open();
        self.cancel_snapshot_entry_scan_for_true_close();
        // Admission of a new close retires only this context's C5 request.
        // Content-only teardown (including deferred TerminalClose) never calls this.
        self.cancel_main_fullscreen_close_return_scan();
        self.cancel_inflight_order_dependent_folder_nav();
        if self.fs_nav_after_pdf_enumerate.is_some() || self.pdf_password_request.is_some() {
            self.pdf_enumerate_pending = None;
            self.zip_enumerate_pending = None;
            self.pdf_password_request = None;
            // The request is bundle-owned, but the dialog editor is App-global.
            // A sibling's surviving prompt still owns its current input/error.
            if self.pdf_password_dialog_path().is_none() {
                self.pdf_password_input.clear();
                self.pdf_password_error = None;
                self.pdf_password_save = false;
            }
            self.fs_nav_after_pdf_enumerate = None;
        }
        self.finish_fs_navigation_sequence(crate::app::FsNavigationSequenceFinish::ViewerExited);
        self.retire_viewer_reopen_requests(self.projected_viewer_context_id());
    }

    /// Check the owner after list adoption, immediately before either completion reopens.
    /// Adoption itself may retire a context; an earlier take/check is not sufficient.
    pub(crate) fn resume_archive_convert_viewer_after_load(
        &mut self,
        ctx: &egui::Context,
        deferred: crate::ui_dialogs::archive_convert::ArchiveConvertDeferredFullscreen,
    ) {
        if !matches!(
            self.viewer_context_residence(deferred.owner_context),
            crate::app::ContextResidence::Mounted | crate::app::ContextResidence::AtRest
        ) {
            return;
        }
        let reason = self.reopen_fullscreen_after_folder_nav_load_at(
            ctx,
            deferred.restore_video_tile,
            deferred.reopen.resume_slideshow,
            deferred.reopen.history_trigger,
            deferred.reopen.viewer_adoption,
            deferred.reopen.position,
        );
        if reason == "enumerate_defer" {
            ctx.request_repaint();
        }
    }

    /// Capture the requesting viewer here, inside App's context ownership boundary.
    pub(crate) fn attach_archive_convert_deferred_fullscreen(
        &mut self,
        restore_video_tile: bool,
        resume_slideshow: bool,
        history_trigger: crate::app::HistoryTrigger,
    ) -> bool {
        self.attach_archive_convert_deferred_fullscreen_at(
            restore_video_tile,
            resume_slideshow,
            history_trigger,
            self.settings.book_nav_resume.resumes().into(),
        )
    }

    pub(crate) fn attach_archive_convert_deferred_fullscreen_at(
        &mut self,
        restore_video_tile: bool,
        resume_slideshow: bool,
        history_trigger: crate::app::HistoryTrigger,
        position: crate::app::BookOpenPosition,
    ) -> bool {
        let owner_context = self.projected_viewer_context_id();
        let Some(state) = self.archive_convert.as_mut() else {
            return false;
        };
        if state.completion.context() != owner_context {
            return false;
        }
        if !state.suppress_confirm && !state.allow_direct_read {
            return false;
        }
        state.deferred_fullscreen = Some(
            crate::ui_dialogs::archive_convert::ArchiveConvertDeferredFullscreen {
                owner_context,
                restore_video_tile,
                reopen: crate::app::DeferredFsReopen {
                    viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                    history_trigger,
                    resume_slideshow,
                    target: crate::app::DeferredFsTarget::First(
                        crate::app::ArchiveBookEntry::Activation,
                    ),
                    position,
                    from_explicit_open: false,
                    preserve_after_password_prompt: false,
                },
            },
        );
        true
    }

    pub(super) fn prepare_required_fullscreen_navigation(
        &mut self,
        ctx: &egui::Context,
        navigation_purpose: crate::app::FsNavigationPurpose,
    ) -> bool {
        if !self.supersede_and_begin_fs_folder_navigation_sequence(ctx, navigation_purpose) {
            return false;
        }
        // The new typed owner has replaced the old request. Retire the old async payload without
        // publishing a fullscreen exit; the new owner now carries the same viewer forward.
        self.retire_superseded_required_fullscreen_async_request();
        if self.is_snapshot_active() {
            let _ = self.dismiss_snapshot_without_restore();
        }
        // ZIP/PDF loaders clear and enumerate before the shared item-install teardown. Close the
        // old content explicitly while the typed owner is already active; a physical directory
        // reaches this same boundary only after its worker scan succeeds.
        self.close_fullscreen_for_folder_nav_reopen();
        true
    }

    pub(super) fn finish_required_fullscreen_load(
        &mut self,
        target: crate::snapshot::SnapshotTarget,
        history_trigger: crate::app::HistoryTrigger,
    ) {
        self.finish_required_fullscreen_load_with_adoption(
            target,
            history_trigger,
            super::ViewerOpenAdoption::ContextContinuation,
        );
    }

    pub(super) fn finish_required_fullscreen_load_with_adoption(
        &mut self,
        target: crate::snapshot::SnapshotTarget,
        history_trigger: crate::app::HistoryTrigger,
        viewer_adoption: super::ViewerOpenAdoption,
    ) {
        if self.pdf_enumerate_pending.is_some() || self.zip_enumerate_pending.is_some() {
            self.fs_nav_after_pdf_enumerate = Some(crate::app::DeferredFsReopen {
                viewer_adoption,
                history_trigger,
                resume_slideshow: false,
                target: crate::app::DeferredFsTarget::Required(target),
                position: (false).into(),
                from_explicit_open: false,
                preserve_after_password_prompt: true,
            });
            return;
        }
        self.complete_deferred_book_composition_open(crate::app::DeferredFsReopen {
            viewer_adoption,
            history_trigger,
            resume_slideshow: false,
            target: crate::app::DeferredFsTarget::Required(target),
            position: (false).into(),
            from_explicit_open: false,
            preserve_after_password_prompt: true,
        });
    }

    fn open_required_fullscreen_from_location_load(
        &mut self,
        ctx: &egui::Context,
        folder_path: PathBuf,
        target: crate::snapshot::SnapshotTarget,
        history_trigger: crate::app::HistoryTrigger,
        navigation_purpose: crate::app::FsNavigationPurpose,
    ) {
        if self.main_folder_history_available()
            && matches!(
                target,
                crate::snapshot::SnapshotTarget::ZipImage { .. }
                    | crate::snapshot::SnapshotTarget::PdfPage { .. }
            )
            && crate::folder_tree::is_virtual_folder(&folder_path)
        {
            // A prepared ZIP/PDF has no legacy enumerate receiver yet. Carry the required
            // page into the staged owner so exact-leaf resolution runs after visible adoption.
            self.snapshot_internal_nav = true;
            let started = self
                .claim_open_request_owner(&folder_path, &crate::app::OpenRequestOwner::Navigation)
                && self.start_physical_history_transition(
                    crate::app::PhysicalHistoryIntent::RequiredFullscreen {
                        target,
                        history_trigger,
                        navigation_purpose,
                    },
                    folder_path,
                    crate::app::StartupListIntent::PageContinuation,
                );
            self.snapshot_internal_nav = false;
            if !started {
                self.show_feedback_warning("画像の場所を開けません".to_string());
            }
            return;
        }
        if !self.prepare_required_fullscreen_navigation(ctx, navigation_purpose) {
            self.show_feedback_warning("画像の場所を開けません".to_string());
            return;
        }
        self.snapshot_internal_nav = true;
        let source_kind = match &target {
            crate::snapshot::SnapshotTarget::PdfPage { pdf_path, .. }
                if crate::folder_tree::path_eq(pdf_path, &folder_path) =>
            {
                Some(super::OpenPathKind::File)
            }
            crate::snapshot::SnapshotTarget::ZipImage { zip_path, .. }
                if crate::folder_tree::path_eq(zip_path, &folder_path) =>
            {
                Some(super::OpenPathKind::File)
            }
            _ => None, // A filesystem leaf authorizes its parent, not a PDF file.
        };
        let outcome = self.load_folder_with_scan_owned_outcome_and_effects_at_stage_with_navigation_with_root_grid_authority(
            folder_path,
            None,
            crate::app::OpenRequestOwner::Navigation,
            None,
            crate::app::StartupListIntent::PageContinuation,
            None,
            super::MainListRequestStage::Admission,
            None,
            source_kind,
        );
        self.snapshot_internal_nav = false;
        let warning = match outcome {
            super::FolderOpenOutcome::Loaded
            // Keep legacy behavior: non-main EPUB/convertible archives lose the
            // Required target on classification re-entry (known gap).
            | super::FolderOpenOutcome::Classifying => {
                self.finish_required_fullscreen_load(target, history_trigger);
                return;
            }
            super::FolderOpenOutcome::ConversionDialogOpened
            | super::FolderOpenOutcome::Ignored => {
                // Already-reported Ignored outcomes can notify twice, as the old unconditional finish did.
                Some("画像の場所を開けません")
            }
            super::FolderOpenOutcome::Refused(_) => {
                // The dispatcher already reported the refusal.
                None
            }
        };
        self.finish_required_fullscreen_open_failed(warning, "required_location_open_not_accepted");
    }

    pub(crate) fn open_required_fullscreen_from_completed_scan(
        &mut self,
        ctx: &egui::Context,
        folder_path: PathBuf,
        scan: crate::app::ScannedDir,
        target: crate::snapshot::SnapshotTarget,
        history_trigger: crate::app::HistoryTrigger,
        navigation_purpose: crate::app::FsNavigationPurpose,
        navigation: Option<super::MainListNavigation>,
    ) {
        if let Some(navigation) = navigation {
            // Transfer the scan's proof to the existing prepared Physical owner. Its adoption
            // validates the source BEFORE fullscreen preparation dismisses a snapshot.
            self.snapshot_internal_nav = true;
            let started = self.start_physical_history_transition_classified_at_stage(
                super::PhysicalHistoryIntent::RequiredFullscreen {
                    target,
                    history_trigger,
                    navigation_purpose,
                },
                folder_path,
                None,
                Some(super::OpenPathKind::Directory),
                super::StartupListIntent::PageContinuation,
                navigation,
                Some(scan),
                super::MainListRequestStage::Continuation,
            );
            if started {
                self.poll_collection_history_transition(ctx);
            }
            self.snapshot_internal_nav = false;
            return;
        }
        if !self.prepare_required_fullscreen_navigation(ctx, navigation_purpose) {
            self.show_feedback_warning("画像の場所を開けません".to_string());
            return;
        }
        self.snapshot_internal_nav = true;
        self.load_folder_with_scan_owned(
            folder_path,
            Some(scan),
            crate::app::OpenRequestOwner::Navigation,
            crate::app::StartupListIntent::PageContinuation,
        );
        self.snapshot_internal_nav = false;
        self.finish_required_fullscreen_load(target, history_trigger);
    }

    pub(crate) fn resolve_required_snapshot_target_idx(
        &mut self,
        target: &crate::snapshot::SnapshotTarget,
    ) -> Option<usize> {
        use crate::grid_item::GridItem;
        use crate::snapshot::SnapshotTarget;
        match target {
            SnapshotTarget::Fs(path) => self.items.iter().position(|item| {
                matches!(
                    item,
                    GridItem::Image(candidate) | GridItem::Video(candidate) | GridItem::Audio(candidate)
                        if crate::path_key::eq_keep_drive(candidate, path)
                )
            }),
            SnapshotTarget::PdfPage { pdf_path, page_num } => self.items.iter().position(|item| {
                matches!(
                    item,
                    GridItem::PdfPage {
                        pdf_path: candidate,
                        page_num: candidate_page,
                        ..
                    } if crate::path_key::eq_keep_drive(candidate, pdf_path)
                        && candidate_page == page_num
                )
            }),
            SnapshotTarget::ZipImage {
                zip_path,
                entry_name,
            } => {
                let materialized =
                    self.materialize_required_archive_target(zip_path, entry_name)?;
                self.resolve_snapshot_target_idx(&materialized)
            }
            SnapshotTarget::ConvertibleArchive { .. } => None,
        }
    }

    fn materialize_required_archive_target(
        &mut self,
        requested_outer: &Path,
        requested_entry: &str,
    ) -> Option<crate::snapshot::SnapshotTarget> {
        let (tree_path, target) = {
            let nav = self.zip_nav.as_ref()?;
            let tree_path = nav.tree.zip_path.clone();
            let direct = crate::path_key::eq_keep_drive(&tree_path, requested_outer);
            let converted_alias = self
                .archive_source_override
                .as_deref()
                .is_some_and(|source| {
                    crate::path_key::eq_keep_drive(source, requested_outer)
                        && self.current_folder.as_deref().is_some_and(|current| {
                            crate::path_key::eq_keep_drive(current, &tree_path)
                        })
                });
            if !direct && !converted_alias {
                return None;
            }
            let target =
                crate::book_bookmarks::resolve_archive_bookmark_target(&nav.tree, requested_entry)?;
            (tree_path, target)
        };
        // Required leaf opens are direct navigation, including a leaf whose
        // level is already installed. Earlier list choices grant no return.
        self.zip_nav.as_mut()?.clear_list_choices();
        let already_materialized = self.zip_nav.as_ref().is_some_and(|nav| {
            let current = nav.current().join("/");
            current == target.effective_prefix.trim_end_matches('/')
        });
        if !already_materialized {
            self.zip_nav.as_mut()?.enter(&target.effective_prefix);
            self.zip_nav_show_current_level(crate::app::StartupListIntent::PageContinuation);
        }
        Some(crate::snapshot::SnapshotTarget::ZipImage {
            zip_path: tree_path,
            entry_name: target.entry_name,
        })
    }

    /// `SnapshotTarget` を現在の `items` から解決して idx を返す (Codex P2 fix の共有 helper)。
    ///
    /// `snapshot_load_and_open` の同期 open 経路と、`poll_zip_enumerate` /
    /// `poll_pdf_enumerate` の deferred reopen 経路の両方から使い、target マッチロジックの
    /// 重複を避ける。`ConvertibleArchive` は leaf ではないので常に `None`。
    pub(crate) fn resolve_snapshot_target_idx(
        &self,
        target: &crate::snapshot::SnapshotTarget,
    ) -> Option<usize> {
        use crate::grid_item::GridItem;
        use crate::snapshot::SnapshotTarget;
        match target {
            SnapshotTarget::Fs(p) => self.items.iter().position(|it| match it {
                GridItem::Image(ip) | GridItem::Video(ip) | GridItem::Audio(ip) => ip == p,
                _ => false,
            }),
            SnapshotTarget::ZipImage {
                zip_path,
                entry_name,
            } => self
                .items
                .iter()
                .position(|it| match it {
                    GridItem::ZipImage {
                        zip_path: zp,
                        entry_name: en,
                    } => zp == zip_path && en == entry_name,
                    _ => false,
                })
                .or_else(|| {
                    // The similar index stores its Windows/ZIP identity case-folded. Preserve
                    // exact matching for normal snapshot callers, then accept that canonical
                    // identity as a fallback for a result-row navigation target.
                    self.items.iter().position(|it| match it {
                        GridItem::ZipImage {
                            zip_path: zp,
                            entry_name: en,
                        } => {
                            crate::similar_index::item_key_for_zip_page(zp, en)
                                == crate::similar_index::item_key_for_zip_page(zip_path, entry_name)
                        }
                        _ => false,
                    })
                }),
            SnapshotTarget::PdfPage { pdf_path, page_num } => {
                self.items.iter().position(|it| match it {
                    GridItem::PdfPage {
                        pdf_path: pp,
                        page_num: pn,
                        ..
                    } => pp == pdf_path && pn == page_num,
                    _ => false,
                })
            }
            SnapshotTarget::ConvertibleArchive { .. } => None,
        }
    }

    /// Only an immediate open may bind the display target here. A snapshot reading handoff
    /// owns its lock until completion or refusal; general grid classification does not.
    fn snapshot_open_entry_release_lock_if_direct(
        &mut self,
        entry_idx: usize,
        resume_slideshow: bool,
        history_trigger: crate::app::HistoryTrigger,
        ctx: Option<&egui::Context>,
    ) -> bool {
        let opened = self.snapshot_open_entry_with_navigation(
            entry_idx,
            resume_slideshow,
            history_trigger,
            ctx,
        );
        match opened {
            SnapshotEntryOpen::OpenedHere => {
                if !self.bind_fs_navigation_sequence_to_current_target() {
                    self.release_fs_nav_lock();
                }
            }
            SnapshotEntryOpen::Refused => self.finish_required_fullscreen_folder_scan_failure(),
            SnapshotEntryOpen::HandedOff => {
                if resume_slideshow && self.slideshow_shuffle_active() {
                    self.retire_slideshow_playback();
                }
            }
        }
        opened.accepted()
    }

    /// snapshot navigation のエントリポイント (Ctrl+↑↓ / Ctrl+PageUp/Down)。
    ///
    /// fullscreen から呼ばれる。`forward=true` で次へ、`page_only=true` で image-like のみ巡回。
    ///
    /// 戻り値: `true` = navigation した、`false` = snapshot inactive / 末尾。
    /// 末尾の場合は boundary hint をセットする。
    pub(crate) fn snapshot_navigate(
        &mut self,
        ctx: &egui::Context,
        forward: bool,
        page_only: bool,
        resume_slideshow: bool,
        history_trigger: crate::app::HistoryTrigger,
    ) -> bool {
        if !self.is_snapshot_active() {
            return false;
        }
        let next = self.snapshot_next_fullscreen_entry(forward, page_only);
        if let Some(idx) = next {
            // 直接 open 後の nav lock 解除を含めて wrapper に委譲 (= スライドショー経路と共有、
            // 経路漏れ防止)。
            self.snapshot_open_entry_release_lock_if_direct(
                idx,
                resume_slideshow,
                history_trigger,
                Some(ctx),
            )
        } else {
            // 末尾: boundary hint + nav lock 解除
            // snapshot 経路は apply_folder_nav_result を通らないので、capture_fs_nav_holdover
            // で取得した lock が残ったまま (= 次の Ctrl+↑↓ が fs_nav_is_locked() で block される)。
            // 末尾検知時に明示的に release が必要。
            self.release_fs_nav_lock();
            self.fs_boundary_hint = Some(crate::ui_fullscreen::FsBoundaryHint::NoImageFolder {
                forward,
                at: std::time::Instant::now(),
            });
            ctx.request_repaint();
            false
        }
    }

    /// fullscreen の所属先から次の snapshot entry を計算する (open は行わない)。
    fn snapshot_next_fullscreen_entry(&self, forward: bool, page_only: bool) -> Option<usize> {
        let current_owner = self
            .snapshot_current_fullscreen_path()
            .and_then(|p| self.snapshot_navigation_owner_entry(&p));
        if page_only {
            self.snapshot_next_playable_entry(current_owner, forward)
        } else {
            self.snapshot_next_arrow_entry(current_owner, forward)
        }
    }

    /// snapshot 内の **次/前 container entry** index を返す
    /// (= Folder / ZipFile / PdfFile / ConvertibleArchive のみ対象、image-like は skip)。
    ///
    /// P2-2 fix 後は内部利用なし (= 全 entry を扱う arrow / playable resolver に統一)。
    /// 将来 container only nav が必要になった場合のために保持。
    #[allow(dead_code)]
    pub(crate) fn snapshot_next_container_entry(
        &self,
        current_idx: Option<usize>,
        forward: bool,
    ) -> Option<usize> {
        let snap = self.snapshot.as_ref()?;
        let n = snap.items.len();
        if n == 0 {
            return None;
        }
        let start: isize = match current_idx {
            None => {
                if forward {
                    -1
                } else {
                    n as isize
                }
            }
            Some(i) => i as isize,
        };
        let step: isize = if forward { 1 } else { -1 };
        let mut cur = start + step;
        while cur >= 0 && cur < n as isize {
            let idx = cur as usize;
            if snap.items[idx].kind.is_container() {
                return Some(idx);
            }
            cur += step;
        }
        None
    }

    /// グリッド中の snapshot navigation (= Ctrl+↑↓ from grid)。
    ///
    /// Codex P2-2 修正: resolver semantics 統一。
    /// - Ctrl+↑↓ → 全 entry (snapshot_next_arrow_entry)
    /// - 次 entry が container なら load_folder で grid 表示
    /// - 次 entry が image-like なら直接 open_fullscreen (= 自然な「次へ」)
    ///
    /// fullscreen 中の snapshot_navigate と semantics 完全一致。
    /// 戻り値: `true` = navigation を受理した、`false` = 拒否 / 末尾 / inactive。末尾は toast。
    pub(crate) fn snapshot_navigate_grid(&mut self, forward: bool) -> bool {
        self.snapshot_navigate_grid_inner(forward, /*page_only=*/ false)
    }

    /// グリッド中の snapshot Ctrl+PageUp/Down 用 (= playable のみ巡回)。
    pub(crate) fn snapshot_navigate_grid_page(&mut self, forward: bool) -> bool {
        self.snapshot_navigate_grid_inner(forward, /*page_only=*/ true)
    }

    fn snapshot_navigate_grid_inner(&mut self, forward: bool, page_only: bool) -> bool {
        if !self.is_snapshot_active() {
            return false;
        }
        let current_owner = self
            .current_folder
            .clone()
            .and_then(|p| self.snapshot_navigation_owner_entry(&p));
        let next_idx = if page_only {
            self.snapshot_next_playable_entry(current_owner, forward)
        } else {
            self.snapshot_next_arrow_entry(current_owner, forward)
        };
        let Some(next_idx) = next_idx else {
            self.show_feedback_toast(
                if forward {
                    "★固定リスト末尾です"
                } else {
                    "★固定リスト先頭です"
                }
                .into(),
            );
            return false;
        };
        // kind で動作分岐: container は grid 表示 (load_folder)、playable は fullscreen
        let entry_kind = self
            .snapshot
            .as_ref()
            .and_then(|s| s.items.get(next_idx))
            .map(|e| e.kind);
        let Some(entry_kind) = entry_kind else {
            return false;
        };
        if entry_kind.is_playable_leaf() {
            // image-like → fullscreen で開く (= grid からでも snapshot 内 image を直接 view)
            self.snapshot_open_entry(
                next_idx,
                /*resume_slideshow=*/ false,
                crate::app::HistoryTrigger::UserChosen,
            )
        } else {
            // container → grid 表示で load_folder (fullscreen は開かない、既存挙動)
            let Some(entry) = self.snapshot.as_ref().and_then(|s| s.items.get(next_idx)) else {
                return false;
            };
            use crate::snapshot::SnapshotTarget;
            let entry_target = entry.target.clone();
            let target_path = match &entry_target {
                SnapshotTarget::Fs(p) => p.clone(),
                SnapshotTarget::ConvertibleArchive { path, .. } => {
                    if self.settings.archive_file_handling_ignores_convertible() {
                        self.show_feedback_warning(
                            "設定により RAR / 7z / LZH アーカイブを無視しています".into(),
                        );
                        return false;
                    }
                    return self.begin_snapshot_archive_cache_open(
                        next_idx,
                        path.clone(),
                        SnapshotArchiveCacheDestination::Grid,
                    );
                }
                _ => return false,
            };
            if self.snapshot_entry_uses_worker_scan(entry_kind) {
                return self.start_snapshot_entry_scan(
                    next_idx,
                    target_path,
                    true,
                    false,
                    super::HistoryTrigger::UserChosen,
                );
            }
            match self.snapshot_load_grid_with_scan(
                target_path,
                None,
                None,
                Some(
                    if entry_kind == crate::snapshot::SnapshotEntryKind::Folder {
                        super::OpenPathKind::Directory
                    } else {
                        super::OpenPathKind::File
                    },
                ),
            ) {
                super::FolderOpenOutcome::Loaded
                | super::FolderOpenOutcome::Classifying
                | super::FolderOpenOutcome::ConversionDialogOpened => true,
                super::FolderOpenOutcome::Ignored | super::FolderOpenOutcome::Refused(_) => false,
            }
        }
    }

    fn snapshot_slideshow_outer_anchor(&self, owner: Option<usize>) -> Option<usize> {
        use crate::snapshot::SnapshotEntryKind;
        let is_still = |kind| {
            matches!(
                kind,
                SnapshotEntryKind::Image | SnapshotEntryKind::ZipImage | SnapshotEntryKind::PdfPage
            )
        };
        if self.slideshow_shuffle_active()
            && let Some(snapshot) = self.snapshot.as_ref()
            && owner
                .and_then(|index| snapshot.items.get(index))
                .is_some_and(|entry| is_still(entry.kind))
        {
            // Pinned outer order ignores later filter changes, as in list order. Starting
            // after every still also keeps a filtered-out leaf from being reopened here.
            return snapshot
                .items
                .iter()
                .rposition(|entry| is_still(entry.kind));
        }
        owner
    }

    /// snapshot navigation のスライドショー版 (末尾で slideshow 停止)。
    ///
    /// Codex P2-2 修正: resolver semantics 統一。snapshot_next_arrow_entry (= 全 entry)
    /// で次 entry を探し、kind に応じて:
    /// - container → snapshot_open_entry が snapshot_load_and_open で最初の playable item
    ///   を fullscreen で開く + slideshow_playing=true 再開
    /// - playable leaf → snapshot_open_entry が直接 open_fullscreen + slideshow_playing
    ///
    /// 旧版は container 限定 (snapshot_next_container_entry) だったため、snapshot 内が
    /// image のみだと末尾扱いで停止していた。新挙動では image-only snapshot でも
    /// 次 image に進める。
    ///
    /// 戻り値:
    /// - true = 次 entry open or 末尾停止のいずれかで処理完了 (= caller の loop fallback 抑止)
    /// - false = snapshot inactive (= caller が通常 fallback)
    pub(crate) fn snapshot_advance_for_slideshow(
        &mut self,
        ctx: &egui::Context,
        forward: bool,
    ) -> bool {
        // A different pinned entry starts a new Snapshot request. A preceding
        // archive-book permission never substitutes for that entry's owner.
        if self.document_open_modal_admission_blocked() {
            // Legacy entry callers may already own a drawing holdover. Refusal
            // must finish that attempt just like snapshot_open_entry's Refused
            // result, while the timer/DFS gates still refuse before acquisition.
            if self.slideshow_playing {
                self.schedule_next_slideshow_from_now();
            }
            self.finish_required_fullscreen_folder_scan_failure();
            return true;
        }
        if !self.is_snapshot_active() {
            return false;
        }
        let current_owner = self
            .snapshot_current_fullscreen_path()
            .and_then(|p| self.snapshot_navigation_owner_entry(&p))
            .or_else(|| {
                self.current_folder
                    .clone()
                    .and_then(|p| self.snapshot_navigation_owner_entry(&p))
            });
        // P2-2 fix: 全 entry を対象に巡回 (= Ctrl+↑↓ と同じ semantics)
        let current_owner = self.snapshot_slideshow_outer_anchor(current_owner);
        let mut next = self.snapshot_next_arrow_entry(current_owner, forward);
        // Random playback already consumed the root's still leaves. Crossing a media
        // leaf would restart that same root sequence instead of advancing outward.
        // Media owners reached by a separate operation retain their released routing.
        let skip_media = self.slideshow_shuffle_active()
            && current_owner
                .and_then(|index| self.snapshot.as_ref()?.items.get(index))
                .is_some_and(|entry| {
                    !matches!(
                        entry.kind,
                        crate::snapshot::SnapshotEntryKind::Video
                            | crate::snapshot::SnapshotEntryKind::Audio
                    )
                });
        while skip_media
            && next
                .and_then(|index| self.snapshot.as_ref()?.items.get(index))
                .is_some_and(|entry| {
                    matches!(
                        entry.kind,
                        crate::snapshot::SnapshotEntryKind::Video
                            | crate::snapshot::SnapshotEntryKind::Audio
                    )
                })
        {
            next = self.snapshot_next_arrow_entry(next, forward);
        }
        if let Some(idx) = next {
            // スライドショー自動送りも fullscreen から holdover を取って呼ばれるので、直接 open
            // 後は nav lock を解除する (= 手動 Ctrl+↑↓ と共有の wrapper、Codex follow-up)。
            let _ = self.snapshot_open_entry_release_lock_if_direct(
                idx,
                /*resume_slideshow=*/ true,
                crate::app::HistoryTrigger::AutoAdvance,
                Some(ctx),
            );
            true
        } else {
            // 末尾: 次 entry 無し → slideshow 停止 + nav lock 解除
            self.release_fs_nav_lock();
            self.retire_slideshow_playback();
            self.show_feedback_toast(
                if forward {
                    "★固定リスト末尾です (スライドショー停止)"
                } else {
                    "★固定リスト先頭です (スライドショー停止)"
                }
                .into(),
            );
            true
        }
    }

    /// 表示中の変換 ZIP の所属先だけ、元書庫の identity でナビゲーションする。
    /// 範囲判定には使わない。条件成立時は元書庫だけを照合し、cache path へ再照合しない。
    fn snapshot_navigation_owner_entry(&self, path: &Path) -> Option<usize> {
        let query = if let (Some(source), Some(nav), Some(current)) = (
            self.archive_source_override.as_deref(),
            self.zip_nav.as_ref(),
            self.current_folder.as_deref(),
        ) && crate::path_key::eq_keep_drive(&nav.tree.zip_path, current)
            && (crate::path_key::eq_keep_drive(path, current)
                || crate::snapshot::split_archive_path(path).is_some_and(|(container, _)| {
                    crate::path_key::eq_keep_drive(&container, current)
                })) {
            source
        } else {
            path
        };
        self.snapshot_owner_entry(query)
    }

    /// snapshot 範囲内のどの entry が `path` を own するか。
    ///
    /// - 完全一致 (= image/video/zipimage/pdfpage entry を直接 fullscreen で開いた場合) → O(1)
    /// - Archive の container 完全一致 (= ZipFile/PdfFile entry の中の画像/ページ) → O(1)
    /// - prefix 一致 (= container 内の画像。本やフォルダが重なるときは最深を優先) → linear scan
    /// - 範囲外 → None
    ///
    /// 設計: docs/star-lock-snapshot-design.md §4.6 owner-entry lookup (P1-1)
    pub(crate) fn snapshot_owner_entry(&self, path: &Path) -> Option<usize> {
        self.snapshot_owner_entry_for_key(&snapshot_key_from_path(path))
    }

    fn snapshot_owner_entry_for_key(&self, key: &SnapshotKey) -> Option<usize> {
        use crate::snapshot::SnapshotEntryKind;

        let snap = self.snapshot.as_ref()?;
        // 1. 完全一致 (HashMap O(1))
        if let Some(&idx) = snap.membership.get(key) {
            return Some(idx);
        }
        // 2. 本の中の画像/ページは container 本体の完全一致で所属先を解決する。
        if let SnapshotKey::Archive { container, .. } = key {
            if let Some(&idx) = snap.membership.get(&SnapshotKey::Fs(container.clone())) {
                if matches!(
                    snap.items[idx].kind,
                    SnapshotEntryKind::ZipFile | SnapshotEntryKind::PdfFile
                ) {
                    return Some(idx);
                }
            }
        }
        // 3. prefix 一致: 正規化済み Fs キーが最長の container を所属先にする。
        snap.items
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| match &entry.key {
                SnapshotKey::Fs(fs_path)
                    if entry.kind.is_container() && is_inside_fs(key, fs_path) =>
                {
                    Some((idx, fs_path.len()))
                }
                _ => None,
            })
            .max_by_key(|(_, len)| *len)
            .map(|(idx, _)| idx)
    }
}

#[cfg(test)]
#[path = "tests/snapshot_entry_worker_913.rs"]
mod worker_913;

#[cfg(test)]
#[path = "tests/snapshot_zip_fullscreen_repro.rs"]
mod zip_fullscreen_repro;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{AppTestEnvForTest, setup_app_for_test};
    use crate::grid_item::{GridItem, ThumbnailState};
    use crate::snapshot::SnapshotSourceLabel;
    use std::path::PathBuf;

    /// テスト用の App 構築。
    fn test_app_with_items(items: Vec<GridItem>) -> AppTestEnvForTest {
        let mut app = setup_app_for_test();
        app.items = items;
        app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
        app.visible_indices = (0..app.items.len()).collect();
        app.current_folder = Some(PathBuf::from(r"E:\test"));
        app
    }

    #[test]
    fn shuffled_snapshot_leaves_exit_from_original_last_still_leaf() {
        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from("E:/test/a.jpg")),
            GridItem::Image(PathBuf::from("E:/test/b.jpg")),
            GridItem::Folder(PathBuf::from("E:/test/child")),
            GridItem::Video(PathBuf::from("E:/test/c.mp4")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        app.fullscreen_idx = Some(0);
        app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
        app.begin_slideshow_playback(0);
        assert_eq!(app.snapshot_slideshow_outer_anchor(Some(0)), Some(1));
        assert_eq!(app.snapshot_slideshow_outer_anchor(Some(2)), Some(2));
        assert_eq!(app.snapshot_slideshow_outer_anchor(Some(3)), Some(3));
        app.retire_slideshow_playback();
        assert_eq!(app.snapshot_slideshow_outer_anchor(Some(0)), Some(0));
    }

    #[test]
    fn slideshow_random_snapshot_repeated_advance_visits_all_three_next_folder_pages() {
        let mut app = test_app_with_items(Vec::new());
        let root = app.tmp.path().join("random-snapshot");
        let child = root.join("D");
        std::fs::create_dir_all(&child).unwrap();
        let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([80, 90, 100, 255]));
        let a = root.join("A.png");
        let b = root.join("B.png");
        let child_pages: Vec<_> = (0..3).map(|n| child.join(format!("D{n}.png"))).collect();
        for path in [&a, &b].into_iter().chain(child_pages.iter()) {
            image.save(path).unwrap();
        }
        let video = root.join("V.mp4");
        std::fs::write(&video, []).unwrap();
        app.items = vec![
            GridItem::Image(a.clone()),
            GridItem::Image(b.clone()),
            GridItem::Video(video),
            GridItem::Folder(child.clone()),
        ];
        app.thumbnails = vec![ThumbnailState::Pending; 4];
        app.image_metas = vec![None; 4];
        app.visible_indices = vec![0, 1, 2, 3];
        app.current_folder = Some(root);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        app.fullscreen_idx = Some(0);
        app.spread_mode = crate::settings::SpreadMode::Single;
        app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
        app.settings.slideshow_end_action = crate::settings::SlideshowEndAction::NextFolder;
        app.begin_slideshow_playback(0);
        let ctx = egui::Context::default();
        let mut displayed = Vec::new();
        for _ in 0..10 {
            if !app.slideshow_playing {
                break;
            }
            displayed.push(app.snapshot_current_fullscreen_path().expect("landed page"));
            let current = app.fullscreen_idx.unwrap();
            app.advance_slideshow(&ctx, current);
            if displayed.len() == 2 {
                assert!(
                    !app.slideshow_playing,
                    "accepted outer scan owns resumption"
                );
                assert!(app.fs_nav_is_locked());
                assert!(app.fs_holdover_tex.is_some());
            }
            app.finish_snapshot_entry_scan_for_test();
            drain_snapshot_identity_preparation(&mut app);
            if app.fs_nav_is_locked() {
                // No frame is painted here. Check that the landed page owns the wait, then
                // release it as presenting that page does before the next automatic move.
                app.bind_fs_navigation_sequence_to_current_target();
                let sequence = app
                    .fs_holdover_tex
                    .as_deref()
                    .and_then(crate::app::FsHoldover::navigation_sequence)
                    .expect("landed navigation sequence");
                assert!(matches!(
                    &sequence.target,
                    crate::app::FsNavigationSequenceTarget::Display(target)
                        if Some(target.anchor_idx) == app.fullscreen_idx
                            && target.items_generation == app.items_generation
                ));
                app.release_fs_nav_lock();
            }
        }
        assert!(!app.slideshow_playing, "outer progression must terminate");
        assert_eq!(&displayed[..2], &[a, b]);
        let mut landed_child_pages = displayed[2..].to_vec();
        landed_child_pages.sort();
        assert_eq!(landed_child_pages, child_pages);
        assert_eq!(app.current_folder.as_ref(), Some(&child));
        assert_eq!(
            app.feedback_toasts_for_test
                .iter()
                .filter(|(message, _)| message
                    == "表示できる画像が無いため、スライドショーを停止しました")
                .count(),
            0
        );
    }

    #[test]
    fn slideshow_snapshot_video_only_child_stops_random_but_list_opens_video() {
        use crate::settings::SlideshowOrder;
        for order in [SlideshowOrder::Random, SlideshowOrder::List] {
            let mut app = test_app_with_items(Vec::new());
            let root = app.tmp.path().join("video-only-snapshot");
            let child = root.join("child");
            std::fs::create_dir_all(&child).unwrap();
            let image = root.join("A.png");
            image::RgbImage::new(2, 3).save(&image).unwrap();
            let video = child.join("V.mp4");
            std::fs::write(&video, []).unwrap();
            app.items = vec![GridItem::Image(image), GridItem::Folder(child.clone())];
            app.visible_indices = vec![0, 1];
            app.thumbnails = vec![ThumbnailState::Pending; 2];
            app.current_folder = Some(root);
            app.settings.detached_viewer_open_images_in_window = false;
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            drain_snapshot_identity_preparation(&mut app);
            app.fullscreen_idx = Some(0);
            app.settings.slideshow_order = order;
            app.settings.slideshow_end_action = crate::settings::SlideshowEndAction::NextFolder;
            app.begin_slideshow_playback(0);
            let ctx = egui::Context::default();
            app.advance_slideshow(&ctx, 0);
            app.finish_snapshot_entry_scan_for_test();
            assert_eq!(app.current_folder.as_ref(), Some(&child));
            assert_eq!(
                app.feedback_toasts_for_test
                    .iter()
                    .filter(|(message, _)| message
                        == "表示できる画像が無いため、スライドショーを停止しました")
                    .count(),
                usize::from(order == SlideshowOrder::Random)
            );
            if order == SlideshowOrder::Random {
                assert!(!app.slideshow_playing);
                assert_eq!(app.fullscreen_idx, None);
                assert!(!app.fs_nav_is_locked());
                assert!(app.fs_holdover_tex.is_none());
                assert_eq!(
                    app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
                    Some("表示できる画像が無いため、スライドショーを停止しました")
                );
            } else {
                assert!(app.fullscreen_idx.is_some_and(
                    |idx| matches!(&app.items[idx], GridItem::Video(path) if path == &video)
                ));
            }
        }
    }

    #[test]
    fn random_snapshot_filtered_root_never_reopens_a_hidden_still() {
        // B is pinned but filtered out later: with or without a folder around it, the
        // slideshow must not land on B.
        for (rows, lands) in [("AB", false), ("ADB", false), ("ABD", true)] {
            let mut app = test_app_with_items(Vec::new());
            let root = app.tmp.path().join(rows);
            let child = root.join("D");
            std::fs::create_dir_all(&child).unwrap();
            let page = child.join("page.png");
            image::RgbImage::new(2, 3).save(&page).unwrap();
            app.items = rows
                .chars()
                .map(|row| {
                    if row == 'D' {
                        return GridItem::Folder(child.clone());
                    }
                    let path = root.join(format!("{row}.png"));
                    image::RgbImage::new(2, 3).save(&path).unwrap();
                    GridItem::Image(path)
                })
                .collect();
            let count = app.items.len();
            app.visible_indices = (0..count).collect();
            app.thumbnails = vec![ThumbnailState::Pending; count];
            app.current_folder = Some(root.clone());
            app.settings.detached_viewer_open_images_in_window = false;
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            drain_snapshot_identity_preparation(&mut app);
            app.visible_indices = (0..count)
                .filter(|&idx| rows.as_bytes()[idx] != b'B')
                .collect();
            app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
            app.settings.slideshow_end_action = crate::settings::SlideshowEndAction::NextFolder;
            app.fullscreen_idx = Some(0);
            app.begin_slideshow_playback(0);
            app.advance_slideshow(&egui::Context::default(), 0);
            if lands {
                app.finish_snapshot_entry_scan_for_test();
                assert_eq!(app.snapshot_current_fullscreen_path(), Some(page), "{rows}");
            } else {
                assert!(!app.slideshow_playing, "{rows}");
                assert_eq!(app.fullscreen_idx, Some(0), "{rows}");
                assert_eq!(app.current_folder, Some(root), "{rows}");
                assert!(!app.fs_nav_is_locked(), "{rows}");
            }
        }
    }

    #[test]
    fn section1078_snapshot_book_modal_refusal_records_manual_input_but_not_slideshow() {
        for resume_slideshow in [false, true] {
            let book = PathBuf::from(r"E:\test\book.zip");
            let mut app = test_app_with_items(vec![GridItem::ZipFile(book.clone())]);
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            drain_snapshot_identity_preparation(&mut app);
            let cancel =
                crate::app::archive_modal_1078_tests::visible_archive_for_refusal_diagnostics(
                    &mut app,
                );
            let context = app.projected_viewer_context_id().serial();
            let before = (app.items.clone(), app.items_generation, app.fullscreen_idx);
            let capture = crate::perf::close_nav::TestCapture::begin(None);
            assert!(!app.start_snapshot_book_reading(
                0,
                book,
                None,
                resume_slideshow,
                if resume_slideshow {
                    crate::app::HistoryTrigger::AutoAdvance
                } else {
                    crate::app::HistoryTrigger::UserChosen
                },
                None,
            ));
            let refused: Vec<_> = capture
                .events()
                .into_iter()
                .filter(|event| {
                    matches!(
                        event,
                        crate::perf::close_nav::TestEvent::ModalRefused { .. }
                    )
                })
                .collect();
            if resume_slideshow {
                assert!(refused.is_empty(), "timer continuation remains quiet");
            } else {
                assert_eq!(
                    refused,
                    vec![crate::perf::close_nav::TestEvent::ModalRefused {
                        entry: "snapshot_book_navigation",
                        reason: "archive_convert",
                        context,
                    }]
                );
            }
            assert_eq!(
                (app.items.clone(), app.items_generation, app.fullscreen_idx),
                before
            );
            assert!(
                app.top_level_grid_view
                    .history_navigation_transition()
                    .is_none()
            );
            assert!(app.top_level_grid_view.open_path_classification().is_none());
            assert!(!cancel.load(std::sync::atomic::Ordering::Relaxed));
        }
    }

    #[cfg(windows)]
    fn display_mirror_1039_snapshot_entry_app() -> AppTestEnvForTest {
        let mut app = test_app_with_items(Vec::new());
        app.items = vec![
            GridItem::Video(app.tmp.path().join("removed-entry.mp4")),
            GridItem::Video(app.tmp.path().join("retained-entry.mp4")),
        ];
        app.thumbnails = vec![ThumbnailState::Pending; 2];
        app.image_metas = vec![None; 2];
        app.visible_indices = vec![0, 1];
        app.settings.video_in_window_mode = false;
        app.settings.detached_viewer_enabled = false;
        app.settings.video_hw_decode = false;
        app.settings.audio_normalize_enabled = false;
        app.main_hwnd = Some(0);
        app.display_mirror.0 = true;
        app
    }

    #[cfg(windows)]
    fn assert_display_mirror_1039_snapshot_followup_has_no_entry(app: &mut App) {
        app.audio_plugin_migration = Default::default();
        app.close_fullscreen();
        assert!(app.fullscreen_idx.is_none());
        assert!(!app.fs_open_intent_from_grid.is_from_grid());
        let (_, mut opens) =
            crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                app.open_fullscreen(0, crate::app::HistoryTrigger::UserChosen);
            });
        assert_eq!(opens.len(), 1);
        let probe = opens
            .remove(0)
            .native_probe
            .expect("follow-up native output");
        assert!(
            probe.drain_toasts().is_empty(),
            "a non-grid open must not inherit the discarded snapshot target's entry"
        );
    }

    #[cfg(windows)]
    #[test]
    fn display_mirror_1039_snapshot_vst_target_removal_retires_entry_and_preserves_next_grid() {
        for future_grid in [false, true] {
            let mut app = display_mirror_1039_snapshot_entry_app();
            let (migration, _tx) = crate::effetune::startup::StartupMigration::pending_for_test();
            app.audio_plugin_migration = migration;
            app.fs_open_intent_from_grid = true.into();
            let (_, opens) =
                crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                    app.open_fullscreen(0, crate::app::HistoryTrigger::UserChosen);
                });
            assert!(opens.is_empty(), "VST startup must retain the open request");
            let request = app.vst3_deferred_media_open.expect("admitted VST wait");
            assert_eq!(request.idx, 0);
            assert!(request.open_intent.is_viewer_entry());
            assert!(!app.fs_open_intent_from_grid.is_from_grid());

            // Exercise the platform remap boundary itself. The outer snapshot preparation
            // closes a missing reader earlier; that close must not mask this retirement.
            let old_to_new = HashMap::from([(1, 0)]);
            let swap = SnapshotViewerIndexSwap {
                policy: ViewerIndexSwapPolicy::Snapshot,
                old_items_generation: app.items_generation,
                old_fullscreen_idx: 0,
                new_fullscreen_idx: 0,
                old_to_new,
                preserved_fs_page: None,
                opened_media_path: None,
                current_owns_global_media_indices: true,
                restart_marker_thumb_decode: None,
                last_sync_stamp_new_idx: None,
                last_sync_stamp_existed: false,
            };
            app.items.remove(0);
            app.thumbnails.remove(0);
            app.image_metas.remove(0);
            app.visible_indices = vec![0];
            app.fs_open_intent_from_grid = future_grid.into();
            app.finish_snapshot_windows_media_index_swap(&swap);

            assert!(app.vst3_deferred_media_open.is_none());
            assert_eq!(app.fs_open_intent_from_grid.is_from_grid(), future_grid);
            assert!(!app.fs_open_intent_from_grid.is_viewer_entry());
            app.consume_deferred_vst3_media_open_in_all_contexts(|_, _, _| {
                panic!("removed snapshot target must not resume")
            });
            if !future_grid {
                assert_display_mirror_1039_snapshot_followup_has_no_entry(&mut app);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn display_mirror_1039_snapshot_native_target_removal_retires_entry_and_preserves_next_grid() {
        for future_grid in [false, true] {
            let mut app = display_mirror_1039_snapshot_entry_app();
            let (migration, _tx) = crate::effetune::startup::StartupMigration::pending_for_test();
            app.audio_plugin_migration = migration;
            app.fs_open_intent_from_grid = true.into();
            let (_, opens) =
                crate::video::VideoPlayer::with_disconnected_open_snapshots_for_test(|| {
                    app.open_fullscreen(0, crate::app::HistoryTrigger::UserChosen);
                });
            assert!(opens.is_empty(), "VST startup must retain the open request");
            app.consume_deferred_vst3_media_open_in_all_contexts(|owner, idx, intent| {
                let GridItem::Video(path) = owner.items[idx].clone() else {
                    panic!("video target")
                };
                assert!(
                    owner.defer_native_video_open_until_detached_host(
                        idx, &path, intent, None, false,
                    )
                );
            });
            assert!(app.vst3_deferred_media_open.is_none());
            assert!(
                app.native_video_open_pending
                    .as_ref()
                    .expect("host wait owns the admitted request")
                    .from_grid
                    .is_viewer_entry()
            );
            assert!(!app.fs_open_intent_from_grid.is_from_grid());

            app.items.remove(0);
            app.thumbnails.remove(0);
            app.image_metas.remove(0);
            app.visible_indices = vec![0];
            app.fs_open_intent_from_grid = future_grid.into();
            app.remap_snapshot_native_pending_indices(&HashMap::from([(1, 0)]));

            assert!(app.native_video_open_pending.is_none());
            assert_eq!(app.fs_open_intent_from_grid.is_from_grid(), future_grid);
            assert!(!app.fs_open_intent_from_grid.is_viewer_entry());
            app.poll_native_video_open_pending_with_readiness(
                &egui::Context::default(),
                |_| true,
                || 0,
                |_, _, _| panic!("removed snapshot target must not resume"),
            );
            if !future_grid {
                assert_display_mirror_1039_snapshot_followup_has_no_entry(&mut app);
            }
        }
    }

    #[test]
    fn snapshot_pdf_file_and_page_keep_native_file_proof_418() {
        for page in [false, true] {
            let mut app = test_app_with_items(Vec::new());
            let pdf = app.tmp.path().join("fixed.pdf");
            std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
            let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
            app.settings.follow_document_reading_direction = true;
            app.settings.auto_fullscreen_zip_pdf = false;
            app.items = vec![if page {
                super::super::book_materialization::document_page_item(&pdf, 0)
            } else {
                GridItem::PdfFile(pdf.clone())
            }];
            app.visible_indices = vec![0];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            drain_snapshot_identity_preparation(&mut app);
            // The fixed entry remains; the mounted listing no longer has its page.
            app.items.clear();
            app.visible_indices.clear();
            app.thumbnails.clear();
            app.image_metas.clear();
            assert!(app.snapshot_open_entry(0, false, crate::app::HistoryTrigger::UserChosen));
            assert!(app.top_level_grid_view.open_path_classification().is_none());
            assert_eq!(app.pdf_enumerate_pending.as_deref().unwrap().0, pdf);
            pool.take().complete(2);
        }
    }

    #[test]
    fn slideshow_snapshot_pdf_enumeration_wait_does_not_report_empty_folder() {
        let mut app = test_app_with_items(Vec::new());
        let pdf = app.tmp.path().join("slideshow-pending.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
        app.settings.slideshow_order = crate::settings::SlideshowOrder::Random;
        app.settings.auto_fullscreen_zip_pdf = false;
        let outcome = app.snapshot_load_and_open_with_scan(
            pdf.clone(),
            true,
            None,
            crate::app::HistoryTrigger::AutoAdvance,
            None,
            None,
            Some(super::super::OpenPathKind::File),
        );
        assert_eq!(outcome, SnapshotEntryOpen::HandedOff);
        assert_eq!(app.pdf_enumerate_pending.as_deref().unwrap().0, pdf);
        assert!(
            app.fs_nav_after_pdf_enumerate
                .as_ref()
                .unwrap()
                .resume_slideshow
        );
        assert_eq!(
            app.feedback_toasts_for_test
                .iter()
                .filter(|(message, _)| message
                    == "表示できる画像が無いため、スライドショーを停止しました")
                .count(),
            0
        );
        pool.take().complete(2);
    }

    #[test]
    fn snapshot_list_return_restores_origin_identity_after_aliased_book() {
        for extension in ["epub", "rar", "7z", "lzh"] {
            let mut app =
                test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\test\fixed.png"))]);
            let origin = app.current_folder.clone().unwrap();
            let fixed_items = app.items.clone();
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            drain_snapshot_identity_preparation(&mut app);
            let child = app.tmp.path().join("book-cache.zip");
            app.start_loading_items(
                child.clone(),
                vec![GridItem::ZipImage {
                    zip_path: child,
                    entry_name: "page.png".into(),
                }],
                vec![None],
                Default::default(),
                Vec::new(),
                None,
            );
            app.archive_source_override =
                Some(PathBuf::from(format!(r"Z:\books\book.{extension}")));

            assert!(app.snapshot_return_to_list_view());
            assert_eq!(app.items, fixed_items);
            assert_eq!(app.current_folder.as_ref(), Some(&origin));
            assert_eq!(app.effective_folder().as_ref(), Some(&origin));
            assert_eq!(
                app.current_location_root(),
                super::super::location_root_for_path(&origin)
            );
            assert!(app.archive_source_override.is_none());
            assert_eq!(app.address, origin.display().to_string());
            assert!(app.selected.is_none(), "BS keeps its no-cursor behavior");

            app.deactivate_snapshot();
            assert_eq!(app.effective_folder().as_ref(), Some(&origin));
            assert!(app.archive_source_override.is_none());
            assert!(matches!(
                app.grid_parent_nav_target(),
                Some(crate::ui_main::AddressBarNav::Direct(path, _))
                    if Some(path.as_path()) == origin.parent()
            ));
        }
    }

    #[test]
    fn snapshot_list_return_restores_converted_origin_override_and_address() {
        let mut app = test_app_with_items(Vec::new());
        let origin = app.tmp.path().join("origin-cache.zip");
        let logical = PathBuf::from(r"Z:\books\origin.rar");
        app.current_folder = Some(origin.clone());
        app.archive_source_override = Some(logical.clone());
        app.address = logical.display().to_string();
        app.items = vec![GridItem::ZipImage {
            zip_path: origin.clone(),
            entry_name: "page.png".into(),
        }];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let child = app.tmp.path().join("child.pdf");
        app.start_loading_items(
            child.clone(),
            vec![GridItem::PdfPage {
                pdf_path: child,
                page_num: 0,
                content_type: None,
            }],
            vec![None],
            Default::default(),
            Vec::new(),
            None,
        );
        app.archive_source_override = None;

        assert!(app.snapshot_return_to_list_view());
        assert_eq!(app.current_folder.as_ref(), Some(&origin));
        assert_eq!(app.archive_source_override.as_ref(), Some(&logical));
        assert_eq!(app.effective_folder().as_ref(), Some(&logical));
        assert_eq!(
            app.current_location_root(),
            super::super::location_root_for_path(&logical)
        );
        assert_eq!(app.address, logical.display().to_string());
    }

    #[test]
    fn folder_order_snapshot_retains_recorded_basis_and_forgets_unrecorded_selection() {
        use crate::folder_order::{
            FolderOrderListingInput, FolderOrderMode, FolderOrderRecord, FolderOrderState,
            folder_key,
        };
        for recorded in [false, true] {
            let mut app = test_app_with_items(Vec::new());
            let root = app.tmp.path().join("manual-fixed-basis");
            std::fs::create_dir_all(&root).unwrap();
            let a = root.join("a.jpg");
            let b = root.join("b.jpg");
            for path in [&a, &b] {
                image::RgbImage::new(2, 3).save(path).unwrap();
            }
            let keys = vec![folder_key(&b), folder_key(&a)];
            app.items = vec![GridItem::Image(b.clone()), GridItem::Image(a.clone())];
            app.thumbnails = vec![ThumbnailState::Pending; 2];
            app.image_metas = vec![None; 2];
            app.current_folder = Some(root.clone());
            app.settings.auto_fullscreen_image_folders = false;
            let record = recorded.then(|| FolderOrderRecord {
                active: true,
                revision: 3,
                items: keys.clone(),
            });
            let mut state = FolderOrderState::from_listing(
                &root,
                FolderOrderListingInput::from_read(Ok(record)),
                keys.iter().cloned().collect(),
            );
            if !recorded {
                let _ = state.enter_manual();
            }
            state.order_revision = 40;
            *app.folder_order = state.clone();
            app.visible_indices = vec![0];
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            assert!(app.is_snapshot_active());
            assert!(matches!(
                app.folder_order.input,
                FolderOrderListingInput::NotApplicable
            ));
            assert!(!app.folder_order.manual_active());
            assert!(app.folder_order.order_revision > state.order_revision);
            let fixed_revision = app.folder_order.order_revision;
            app.deactivate_snapshot();
            assert_eq!(
                app.items,
                vec![GridItem::Image(b.clone()), GridItem::Image(a.clone())]
            );
            assert_eq!(app.folder_order.record, state.record);
            assert_eq!(app.folder_order.inventory, state.inventory);
            assert_eq!(
                app.folder_order.mode,
                if recorded {
                    FolderOrderMode::ManualRecorded
                } else {
                    FolderOrderMode::Normal
                }
            );
            assert!(app.folder_order.order_revision > fixed_revision);
        }
    }

    #[test]
    fn folder_order_unlocking_known_absent_snapshot_child_preserves_current_listing() {
        for name in ["child", "a.zip", "a.pdf", "a.epub", "a.cbz", "a.rar"] {
            assert_unlocking_known_absent_snapshot_child_418(name);
        }
    }

    fn assert_unlocking_known_absent_snapshot_child_418(child_name: &str) {
        use crate::folder_order::{FolderOrderListingInput, FolderOrderMode, folder_key};

        fn settle_color_filter(app: &mut App, ctx: &egui::Context) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                app.poll_color_scan(ctx);
                if app.color_filter.pending.is_none()
                    && app.color_filter_scope_refresh_pending.is_none()
                {
                    assert!(app.color_filter.applied_scope_signature.is_some());
                    return;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "snapshot child color filter did not settle"
                );
                std::thread::yield_now();
            }
        }

        let mut app = setup_app_for_test();
        app.active_quick_folder_slot = None;
        app.settings.auto_fullscreen_image_folders = false;
        let root = app.tmp.path().join("unrecorded-fixed-origin");
        let child = root.join(child_name);
        std::fs::create_dir_all(&child).unwrap();
        for (name, rgb) in [("a.png", [255, 0, 0]), ("b.png", [0, 0, 255])] {
            image::RgbImage::from_pixel(8, 8, image::Rgb(rgb))
                .save(child.join(name))
                .unwrap();
        }
        let inventory_only = folder_key(&child.join("notes.txt"));
        std::fs::write(child.join("notes.txt"), b"not a listing item").unwrap();
        app.load_folder(root);
        app.finish_page_identity_preparation_for_test();
        let actor = app.folder_order_handle().unwrap();
        assert!(
            actor
                .read(&child)
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap()
                .unwrap()
                .is_none()
        );
        assert!(actor.index_ready_for_test());
        assert!(actor.record_is_known_absent(&child));
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        app.finish_page_identity_preparation_for_test();
        assert!(app.snapshot_navigate_grid(true));
        app.finish_snapshot_entry_scan_for_test();
        app.finish_page_identity_preparation_for_test();
        assert!(app.is_snapshot_active());
        assert!(matches!(
            app.folder_order.input,
            FolderOrderListingInput::NotApplicable
        ));
        let fixed_inventory = app.folder_order.inventory.clone();
        assert!(fixed_inventory.contains(&inventory_only));
        assert_eq!(fixed_inventory.len(), 3);
        let ctx = egui::Context::default();
        app.color_filter.tolerance = crate::color_search::MIN_TOLERANCE;
        app.apply_image_color_filter_from_swatch([255, 0, 0], &ctx);
        settle_color_filter(&mut app, &ctx);
        let red_key = folder_key(&child.join("a.png"));
        let visible_keys = |app: &App| {
            app.visible_indices
                .iter()
                .filter_map(|&index| crate::folder_order::physical_item_key(&app.items[index]))
                .collect::<Vec<_>>()
        };
        assert_eq!(visible_keys(&app), vec![red_key.clone()]);
        let palette_keys = app
            .color_filter
            .palettes
            .map
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(palette_keys.len(), 2);
        let generation = app.items_generation;
        let fixed_items = app.items.clone();
        let fixed_identity = app.page_identity_index.clone();
        let fixed_revision = app.folder_order.order_revision;
        let reads = actor.read_request_count_for_test();
        let scans = super::super::folder_scan::caller_scan_count_for_test();
        app.deactivate_snapshot();
        settle_color_filter(&mut app, &ctx);
        assert!(!app.is_snapshot_active());
        assert_eq!(app.current_folder.as_deref(), Some(child.as_path()));
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.items, fixed_items);
        assert!(std::sync::Arc::ptr_eq(
            &app.page_identity_index,
            &fixed_identity
        ));
        assert_eq!(app.folder_order.folder_key, Some(folder_key(&child)));
        assert_eq!(
            app.folder_order.input,
            FolderOrderListingInput::from_read(Ok(None))
        );
        assert_eq!(app.folder_order.mode, FolderOrderMode::Normal);
        assert!(app.folder_order.record.is_none());
        assert_eq!(app.folder_order.inventory, fixed_inventory);
        assert!(app.folder_order.order_revision > fixed_revision);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            crate::app::top_level_grid_view::TopLevelGridSurface::Folder
        ));
        assert!(app.top_level_grid_view.return_origin().is_none());
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        assert_eq!(actor.read_request_count_for_test(), reads);
        assert_eq!(
            super::super::folder_scan::caller_scan_count_for_test(),
            scans
        );
        assert!(app.color_filter.enabled);
        assert_eq!(app.color_filter.query_rgb, [255, 0, 0]);
        assert_eq!(
            app.color_filter.tolerance,
            crate::color_search::MIN_TOLERANCE
        );
        assert_eq!(visible_keys(&app), vec![red_key]);
        assert!(
            palette_keys
                .iter()
                .all(|key| app.color_filter.palettes.map.contains_key(key))
        );
        let observation = app.folder_observation.as_ref().unwrap();
        assert_eq!(observation.generation, generation);
        assert_eq!(
            observation.projection_key,
            app.current_folder_projection_key(&child)
        );

        // The first reorder records listing items only; the scan's unsupported
        // child remains inventory-only and acquires no saved position.
        let full = app
            .items
            .iter()
            .filter_map(crate::folder_order::physical_item_key)
            .collect::<Vec<_>>();
        assert_eq!(full.len(), 2);
        let mut first_save = app.folder_order.clone();
        assert!(first_save.enter_manual().is_none());
        let reordered = full.iter().rev().cloned().collect::<Vec<_>>();
        let intent = first_save
            .commit_reorder(&full, &full.iter().cloned().collect(), &reordered)
            .unwrap();
        assert!(matches!(
            intent,
            Some(crate::folder_order::FolderOrderWriteIntent::Save(_))
        ));
        assert_eq!(first_save.record.as_ref().unwrap().items, reordered);
        assert!(
            !first_save
                .record
                .as_ref()
                .unwrap()
                .items
                .contains(&inventory_only)
        );
        assert_eq!(first_save.inventory, fixed_inventory);
        assert!(
            app.listing_sort_capabilities()
                .manual_order_disabled_reason
                .is_none()
        );
        assert!(
            app.select_folder_sort(super::super::folder_manual_order::FolderSortChoice::Manual)
        );
        assert_eq!(app.folder_order.mode, FolderOrderMode::ManualUnrecorded);
    }

    #[test]
    fn folder_order_unlocking_snapshot_child_reads_before_normal_listing_adoption() {
        for name in ["child", "a.zip", "a.pdf", "a.epub", "a.cbz", "a.rar"] {
            assert_unlocking_recorded_snapshot_child_418(name);
        }
    }

    fn assert_unlocking_recorded_snapshot_child_418(child_name: &str) {
        use crate::folder_order::{FolderOrderListingInput, FolderOrderSave, folder_key};
        let mut app = setup_app_for_test();
        app.active_quick_folder_slot = None;
        app.settings.auto_fullscreen_image_folders = false;
        let root = app.tmp.path().join("manual-fixed-origin");
        let child = root.join(child_name);
        std::fs::create_dir_all(&child).unwrap();
        for name in ["a.png", "b.png"] {
            image::RgbImage::new(2, 3).save(child.join(name)).unwrap();
        }
        app.load_folder(root.clone());
        app.finish_page_identity_preparation_for_test();
        let a = folder_key(&child.join("a.png"));
        let b = folder_key(&child.join("b.png"));
        let actor = app.folder_order_handle().unwrap();
        actor
            .save(
                &child,
                FolderOrderSave {
                    listing_order: vec![b.clone(), a.clone()],
                    inventory: [a.clone(), b.clone()].into_iter().collect(),
                    revision: 71,
                },
            )
            .unwrap();
        let _ = actor
            .read(&child)
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        app.finish_page_identity_preparation_for_test();
        assert!(app.is_snapshot_active());
        assert!(app.snapshot_navigate_grid(true));
        app.finish_snapshot_entry_scan_for_test();
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.current_folder.as_deref(), Some(child.as_path()));
        assert!(app.is_snapshot_active());
        assert!(matches!(
            app.folder_order.input,
            FolderOrderListingInput::NotApplicable
        ));
        let generation = app.items_generation;
        let fixed_items = app.items.clone();
        let fixed_order = app.folder_order.clone();
        let fixed_surface_generation = app.top_level_grid_view.generation();
        let fixed_return_origin = app.top_level_grid_view.return_origin().cloned();
        let reads = actor.read_request_count_for_test();
        app.deactivate_snapshot();
        assert!(!app.is_snapshot_active());
        assert_eq!(app.items_generation, generation);
        assert_eq!(app.items, fixed_items);
        assert_eq!(app.folder_order, fixed_order);
        assert_eq!(
            app.top_level_grid_view.generation(),
            fixed_surface_generation
        );
        assert_eq!(
            app.top_level_grid_view.return_origin(),
            fixed_return_origin.as_ref()
        );
        assert!(matches!(
            app.top_level_grid_view.surface(),
            crate::app::top_level_grid_view::TopLevelGridSurface::Snapshot
        ));
        // A suffix first classifies the path, then starts the history scan.
        // Drive that complete production flow before checking its accepted Read.
        app.finish_physical_navigation_for_test();
        assert_eq!(app.current_folder.as_deref(), Some(child.as_path()));
        assert!(app.folder_order.input.is_read(), "child={child_name}");
        assert!(app.folder_order.order_revision > fixed_order.order_revision);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            crate::app::top_level_grid_view::TopLevelGridSurface::Folder
        ));
        assert!(app.top_level_grid_view.return_origin().is_none());
        assert_eq!(
            app.items
                .iter()
                .filter_map(crate::folder_order::physical_item_key)
                .collect::<Vec<_>>(),
            vec![b, a]
        );
        assert_eq!(app.items_generation, generation + 1);
        assert!(actor.read_request_count_for_test() > reads);
        assert!(
            app.listing_sort_capabilities()
                .manual_order_disabled_reason
                .is_none()
        );
    }

    #[test]
    fn initial_placement_snapshot_mode_restore_aligns_only_changed_paged_composition() {
        use crate::settings::{FullscreenPageStartPosition, ReadingFlow, SpreadMode};
        for reading_start in [false, true] {
            for changed in [false, true] {
                for flow in [ReadingFlow::Paged, ReadingFlow::Vertical] {
                    let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(
                        "E:/test/page.png",
                    ))]);
                    app.fullscreen_idx = Some(0);
                    app.settings.fullscreen_page_start_position = if reading_start {
                        FullscreenPageStartPosition::ReadingStart
                    } else {
                        FullscreenPageStartPosition::Center
                    };
                    app.spread_mode = if changed {
                        SpreadMode::Rtl
                    } else {
                        SpreadMode::Single
                    };
                    app.reading_flow = flow;
                    let saved = app.capture_snapshot_viewing_state();
                    app.spread_mode = SpreadMode::Single;
                    app.fs_zoom = 1.75;
                    app.fs_pan = egui::vec2(45.0, -62.0);
                    app.restore_snapshot_viewing_state(saved);
                    let expected = reading_start && changed && flow.is_paged();
                    assert_eq!(app.fs_zoom, 1.75);
                    assert_eq!(
                        app.fs_pan,
                        if expected {
                            egui::Vec2::ZERO
                        } else {
                            egui::vec2(45.0, -62.0)
                        }
                    );
                    assert_eq!(app.fs_initial_placement_request.is_some(), expected);
                    if let Some(request) = app.fs_initial_placement_request {
                        assert_eq!(request.anchor_idx, 0);
                        assert_eq!(request.items_generation, app.items_generation);
                        assert_eq!(
                            (request.origin_zoom, request.origin_pan),
                            (1.75, egui::Vec2::ZERO)
                        );
                    }
                }
            }
        }
    }

    fn drain_snapshot_identity_preparation(app: &mut App) {
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app.sidecar_restore_active() {
            app.poll_sidecar_restore(&ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "snapshot identity preparation did not settle"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn legacy_later_rar_cache_fixture(app: &AppTestEnvForTest) -> (PathBuf, PathBuf) {
        use std::io::Write;
        let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/archives/rar-multipart-filename-regression/real-split-control");
        let source = app.tmp.path().join("legacy.part2.rar");
        std::fs::copy(fixture.join("real-split-control.part2.rar"), &source).unwrap();
        std::fs::copy(
            fixture.join("real-split-control.part1.rar"),
            app.tmp.path().join("legacy.part1.rar"),
        )
        .unwrap();
        let cached = app.tmp.path().join("legacy-cache.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&cached).unwrap());
        zip.start_file("page.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"legacy converted page").unwrap();
        zip.finish().unwrap();
        let metadata = std::fs::metadata(&source).unwrap();
        app.archive_cache_db
            .as_ref()
            .unwrap()
            .record(
                &source,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                crate::archive_converter::ArchiveFormat::Rar,
                &cached,
                std::fs::metadata(&cached).unwrap().len() as i64,
                1,
                false,
            )
            .unwrap();
        assert_eq!(app.try_archive_cache_lookup(&source), Some(cached.clone()));
        (source, cached)
    }

    fn drain_snapshot_archive_classification(app: &mut App) {
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.top_level_grid_view.open_path_classification().is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "classification timed out"
            );
            app.poll_open_path_classification(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn snapshot_cache_only_entry_rejects_confirmed_later_rar_with_valid_legacy_cache() {
        let mut app = setup_app_for_test();
        let (source, cached) = legacy_later_rar_cache_fixture(&app);
        let origin = app.tmp.path().to_path_buf();
        app.current_folder = Some(origin.clone());
        app.items = vec![GridItem::ConvertibleArchive {
            path: source,
            format: crate::archive_converter::ArchiveFormat::Rar,
        }];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let generation = app.items_generation;
        let _ = app.snapshot_open_entry(0, false, crate::app::HistoryTrigger::UserChosen);
        app.finish_snapshot_entry_scan_for_test();
        drain_snapshot_archive_classification(&mut app);
        assert_eq!(app.current_folder, Some(origin));
        assert_eq!(app.items_generation, generation);
        assert!(app.zip_enumerate_pending.is_none());
        assert_ne!(app.current_folder.as_ref(), Some(&cached));
        assert!(app.archive_convert.is_none());
        assert!(app.fs_feedback_toast.as_ref().unwrap().0.contains("part1"));
    }

    #[test]
    fn snapshot_cache_only_grid_rejects_confirmed_later_rar_with_valid_legacy_cache() {
        let mut app = setup_app_for_test();
        let (source, cached) = legacy_later_rar_cache_fixture(&app);
        let origin = app.tmp.path().to_path_buf();
        app.current_folder = Some(origin.clone());
        app.items = vec![GridItem::ConvertibleArchive {
            path: source,
            format: crate::archive_converter::ArchiveFormat::Rar,
        }];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let generation = app.items_generation;
        let _ = app.snapshot_navigate_grid(true);
        app.finish_snapshot_entry_scan_for_test();
        drain_snapshot_archive_classification(&mut app);
        assert_eq!(app.current_folder, Some(origin));
        assert_eq!(app.items_generation, generation);
        assert!(app.zip_enumerate_pending.is_none());
        assert_ne!(app.current_folder.as_ref(), Some(&cached));
        assert!(app.archive_convert.is_none());
        assert!(app.fs_feedback_toast.as_ref().unwrap().0.contains("part1"));
    }

    fn legacy_standalone_rar_cache_fixture(app: &AppTestEnvForTest) -> (PathBuf, PathBuf) {
        let (source, cached) = legacy_later_rar_cache_fixture(app);
        // The filename looks multipart; only this standalone header has admission authority.
        std::fs::write(&source, crate::rar_loader::direct_read_test_fixture_bytes()).unwrap();
        let metadata = std::fs::metadata(&source).unwrap();
        app.archive_cache_db
            .as_ref()
            .unwrap()
            .record(
                &source,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                crate::archive_converter::ArchiveFormat::Rar,
                &cached,
                std::fs::metadata(&cached).unwrap().len() as i64,
                1,
                false,
            )
            .unwrap();
        (source, cached)
    }

    fn drain_snapshot_archive_adoption(app: &mut App) {
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while app.top_level_grid_view.open_path_classification().is_some()
            || app
                .top_level_grid_view
                .history_navigation_transition()
                .is_some()
            || app.zip_enumerate_pending.is_some()
            || app.sidecar_restore_active()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "cached ZIP adoption timed out"
            );
            app.poll_open_path_classification(&ctx);
            app.poll_collection_history_transition(&ctx);
            app.poll_zip_enumerate();
            app.poll_sidecar_restore(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn snapshot_convertible_cache_fixture(
        app: &AppTestEnvForTest,
        format: crate::archive_converter::ArchiveFormat,
    ) -> (PathBuf, PathBuf) {
        snapshot_convertible_cache_fixture_with_pages(app, format, &["page.png"])
    }

    #[test]
    fn random_snapshot_zip_history_and_cache_keep_single_page_texture_through_handoff() {
        use crate::app::FsHoldover;
        use crate::settings::{SlideshowOrder, SpreadMode};
        for converted in [false, true] {
            let ctx = egui::Context::default();
            let mut app =
                crate::ui_fullscreen::page_turn_submission_tests::ready_app(&ctx, SpreadMode::Ltr);
            let ready_pages = [0, 1].map(|idx| (idx, app.fs_cache.remove(&idx).unwrap()));
            app.active_quick_folder_slot = None;
            app.settings.detached_viewer_open_images_in_window = false;
            app.settings.page_turn_animation_enabled = false;
            let format = crate::archive_converter::ArchiveFormat::SevenZ;
            let (source, cached) = snapshot_convertible_cache_fixture(&app, format);
            let root = app.tmp.path().to_path_buf();
            let pages = [root.join("A.png"), root.join("B.png")];
            for page in &pages {
                image::RgbImage::new(2, 3).save(page).unwrap();
            }
            app.items = vec![
                GridItem::Image(pages[0].clone()),
                GridItem::Image(pages[1].clone()),
                if converted {
                    GridItem::ConvertibleArchive {
                        path: source,
                        format,
                    }
                } else {
                    GridItem::ZipFile(cached.clone())
                },
            ];
            app.visible_indices = vec![0, 1, 2];
            app.thumbnails = vec![ThumbnailState::Pending; 3];
            app.current_folder = Some(root);
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            drain_snapshot_identity_preparation(&mut app);
            // Pinning replaces the rows and drops their decoded pages; restore the two
            // stills as if they were opened from the pinned list.
            for (idx, page) in ready_pages {
                app.fs_cache.insert(idx, page);
            }
            app.settings.slideshow_order = SlideshowOrder::Random;
            app.fullscreen_idx = Some(0);
            app.begin_slideshow_playback(0);
            // Only stills join the order and A is pinned first, so B is always last.
            assert_eq!(app.viewer_sequence_order(), &[0, 1]);
            let current = 1;
            app.fullscreen_idx = Some(current);
            let expected = app.capture_fs_display_unit(current).unwrap().pages[0]
                .texture
                .id();
            assert!(app.try_start_slideshow_next_folder(&ctx, current));
            assert!(!app.slideshow_playing);
            let assert_hold = |app: &App| {
                let hold = app
                    .fs_holdover_tex
                    .as_deref()
                    .expect("accepted move retains pixels");
                let previous = match hold {
                    FsHoldover::FolderNavigation(previous, _) => previous.as_ref(),
                    FsHoldover::NavigationSequence(sequence) => sequence.previous.as_ref(),
                    _ => panic!("navigation owner"),
                }
                .unwrap();
                assert_eq!(previous.pages.len(), 1, "converted={converted}");
                assert_eq!(hold.primary_texture_id(), expected, "converted={converted}");
            };
            assert_hold(&app);
            drain_snapshot_archive_classification(&mut app);
            assert_hold(&app);
            drain_snapshot_archive_adoption(&mut app);
            assert_hold(&app);
            assert_eq!(app.current_folder.as_ref(), Some(&cached));
        }
    }

    fn snapshot_convertible_cache_fixture_with_pages(
        app: &AppTestEnvForTest,
        format: crate::archive_converter::ArchiveFormat,
        entry_names: &[&str],
    ) -> (PathBuf, PathBuf) {
        use std::io::Write;
        let (rar, cached) = legacy_standalone_rar_cache_fixture(app);
        let source = match format {
            crate::archive_converter::ArchiveFormat::Rar => rar,
            crate::archive_converter::ArchiveFormat::SevenZ => rar.with_extension("7z"),
            crate::archive_converter::ArchiveFormat::Lzh => rar.with_extension("lzh"),
            _ => unreachable!("convertible cache fixture only"),
        };
        // Only source classification and DB lookup run; no source decompression is needed.
        if format != crate::archive_converter::ArchiveFormat::Rar {
            std::fs::write(&source, b"cached convertible archive").unwrap();
        }
        let page = app.tmp.path().join("fixture-page.png");
        image::RgbImage::new(2, 3).save(&page).unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&cached).unwrap());
        let pixels = std::fs::read(page).unwrap();
        for entry_name in entry_names {
            // Conversion flattens expanded inner archives into literal member names,
            // e.g. "inner.zip/page.png", rather than retaining an inner ZIP payload.
            zip.start_file(*entry_name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&pixels).unwrap();
        }
        zip.finish().unwrap();
        let metadata = std::fs::metadata(&source).unwrap();
        app.archive_cache_db
            .as_ref()
            .unwrap()
            .record(
                &source,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                format,
                &cached,
                std::fs::metadata(&cached).unwrap().len() as i64,
                entry_names.len() as u32,
                false,
            )
            .unwrap();
        (source, cached)
    }

    fn assert_snapshot_navigation_from_converted_cache(
        format: crate::archive_converter::ArchiveFormat,
    ) {
        assert_snapshot_navigation_from_converted_cache_at_level(format, None);
    }

    fn assert_snapshot_navigation_from_converted_cache_at_level(
        format: crate::archive_converter::ArchiveFormat,
        level: Option<(&str, bool)>,
    ) {
        let navigation_cases: &[(bool, bool)] = if level.is_some() {
            &[(false, false)] // Ctrl+↑↓ from an explicitly entered cache level.
        } else {
            &[(false, false), (true, false), (false, true)]
        };
        for grid in [false, true] {
            // Arrow, page-only and slideshow each start from a newly adopted cached book.
            for &(page_only, slideshow) in navigation_cases {
                for forward in [false, true] {
                    let mut app = setup_app_for_test();
                    let level_page = level.map(|(prefix, _)| format!("{prefix}page.png"));
                    let (source, cached) = if let Some(entry_name) = level_page.as_deref() {
                        // A root page prevents wrapper collapse from entering the child
                        // before the test explicitly traverses its ZipDir.
                        snapshot_convertible_cache_fixture_with_pages(
                            &app,
                            format,
                            &["page.png", entry_name],
                        )
                    } else {
                        snapshot_convertible_cache_fixture(&app, format)
                    };
                    let root = app.tmp.path().to_path_buf();
                    let before = root.join("before");
                    let after = root.join("after");
                    for folder in [&before, &after] {
                        std::fs::create_dir(folder).unwrap();
                        image::RgbImage::new(2, 3)
                            .save(folder.join("page.png"))
                            .unwrap();
                    }
                    let previous_image = root.join("previous.png");
                    let next_image = root.join("next.png");
                    let first = root.join("first.png");
                    let last = root.join("last.png");
                    for path in [&previous_image, &next_image, &first, &last] {
                        image::RgbImage::new(2, 3).save(path).unwrap();
                    }
                    app.current_folder = Some(root);
                    app.items = vec![
                        GridItem::Image(first),
                        GridItem::Image(previous_image.clone()),
                        GridItem::Folder(before.clone()),
                        GridItem::ConvertibleArchive {
                            path: source.clone(),
                            format,
                        },
                        GridItem::Folder(after.clone()),
                        GridItem::Image(next_image.clone()),
                        GridItem::Image(last),
                    ];
                    app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
                    app.visible_indices = (0..app.items.len()).collect();
                    app.activate_snapshot(SnapshotSourceLabel::Mixed);
                    drain_snapshot_identity_preparation(&mut app);
                    if grid || level.is_some() {
                        // Model the preceding pinned folder's grid, then enter the book
                        // through the production ConvertibleArchive grid branch.
                        app.current_folder = Some(before.clone());
                        assert!(app.snapshot_navigate_grid(true));
                    } else {
                        app.fullscreen_idx = Some(1);
                        assert!(app.snapshot_open_entry(
                            3,
                            false,
                            crate::app::HistoryTrigger::UserChosen,
                        ));
                    }
                    app.finish_snapshot_entry_scan_for_test();
                    drain_snapshot_archive_classification(&mut app);
                    drain_snapshot_archive_adoption(&mut app);
                    assert_eq!(app.current_folder.as_ref(), Some(&cached));
                    assert_eq!(app.archive_source_override.as_ref(), Some(&source));
                    assert_eq!(app.effective_folder().as_ref(), Some(&source));
                    if let Some((prefix, is_archive)) = level {
                        assert_eq!(app.fullscreen_idx, None);
                        assert!(app.zip_nav.as_ref().unwrap().current().is_empty());
                        assert!(app.items.iter().any(|item| matches!(item,
                            GridItem::ZipDir { zip_path, dir_prefix, is_archive: actual, .. }
                            if zip_path == &cached && dir_prefix == prefix && *actual == is_archive
                        )));
                        assert_eq!(app.zip_nav.as_ref().unwrap().tree.zip_path, cached);
                        app.zip_nav_enter(prefix);
                        drain_snapshot_identity_preparation(&mut app);
                        let nav = app.zip_nav.as_ref().unwrap();
                        assert_eq!(nav.tree.zip_path, cached);
                        assert_eq!(format!("{}/", nav.current().join("/")), prefix);
                        assert_eq!(app.current_folder.as_ref(), Some(&cached));
                        assert_eq!(app.archive_source_override.as_ref(), Some(&source));
                        let entry_name = level_page.as_ref().unwrap();
                        assert!(matches!(app.items.as_slice(),
                            [GridItem::ZipImage { zip_path, entry_name: actual }]
                            if zip_path == &cached && actual == entry_name
                        ));
                        let page = cached.join(entry_name);
                        let (outer, inner) = crate::snapshot::split_archive_path(&page).unwrap();
                        assert!(crate::path_key::eq_keep_drive(&outer, &cached));
                        assert_eq!(&inner, entry_name);
                        assert_eq!(app.snapshot_navigation_owner_entry(&cached), Some(3));
                        assert_eq!(app.snapshot_navigation_owner_entry(&page), Some(3));
                        if !grid {
                            app.open_fullscreen(0, crate::app::HistoryTrigger::UserChosen);
                            assert_eq!(app.snapshot_current_fullscreen_path(), Some(page));
                        }
                    } else {
                        assert!(
                            matches!(app.items.as_slice(), [GridItem::ZipImage { zip_path, .. }]
                            if zip_path == &cached)
                        );
                    }
                    assert_eq!(app.fullscreen_idx, if grid { None } else { Some(0) });

                    let ctx = egui::Context::default();
                    if slideshow {
                        // The no-fullscreen case checks the folder-lookup destination;
                        // the fullscreen case models an already playing slideshow.
                        app.slideshow_playing = !grid;
                        assert!(app.snapshot_advance_for_slideshow(&ctx, forward));
                    } else if grid {
                        assert!(if page_only {
                            app.snapshot_navigate_grid_page(forward)
                        } else {
                            app.snapshot_navigate_grid(forward)
                        });
                    } else {
                        assert_eq!(
                            app.snapshot_next_fullscreen_entry(forward, page_only),
                            Some(match (page_only, forward) {
                                (false, false) => 2,
                                (false, true) => 4,
                                (true, false) => 1,
                                (true, true) => 5,
                            }),
                        );
                        assert!(app.snapshot_navigate(
                            &ctx,
                            forward,
                            page_only,
                            false,
                            crate::app::HistoryTrigger::UserChosen,
                        ));
                    }
                    app.finish_snapshot_entry_scan_for_test();
                    drain_snapshot_archive_adoption(&mut app);
                    if page_only {
                        assert_eq!(
                            app.snapshot_current_fullscreen_path(),
                            Some(if forward { next_image } else { previous_image }),
                        );
                    } else {
                        let expected = if forward { after } else { before };
                        assert_eq!(app.current_folder.as_ref(), Some(&expected));
                        if grid {
                            assert_eq!(app.fullscreen_idx, None);
                        } else {
                            assert_eq!(
                                app.snapshot_current_fullscreen_path(),
                                Some(expected.join("page.png")),
                            );
                        }
                    }
                    if slideshow && !grid {
                        assert!(app.slideshow_playing);
                    }
                }
            }
        }
    }

    #[test]
    fn snapshot_navigation_from_rar_cache_selects_adjacent_entries() {
        assert_snapshot_navigation_from_converted_cache(
            crate::archive_converter::ArchiveFormat::Rar,
        );
    }

    #[test]
    fn snapshot_navigation_from_rar_cache_subfolder_selects_adjacent_entries() {
        assert_snapshot_navigation_from_converted_cache_at_level(
            crate::archive_converter::ArchiveFormat::Rar,
            Some(("sub/", false)),
        );
    }

    #[test]
    fn snapshot_navigation_from_rar_cache_expanded_inner_archive_selects_adjacent_entries() {
        assert_snapshot_navigation_from_converted_cache_at_level(
            crate::archive_converter::ArchiveFormat::Rar,
            Some(("inner.zip/", true)),
        );
    }

    #[test]
    fn snapshot_navigation_from_sevenz_cache_selects_adjacent_entries() {
        assert_snapshot_navigation_from_converted_cache(
            crate::archive_converter::ArchiveFormat::SevenZ,
        );
    }

    #[test]
    fn snapshot_navigation_from_lzh_cache_selects_adjacent_entries() {
        assert_snapshot_navigation_from_converted_cache(
            crate::archive_converter::ArchiveFormat::Lzh,
        );
    }

    #[test]
    fn snapshot_cache_only_sevenz_lzh_miss_keeps_current_book_and_warns() {
        use crate::archive_converter::ArchiveFormat;
        for (extension, format) in [("7z", ArchiveFormat::SevenZ), ("lzh", ArchiveFormat::Lzh)] {
            for grid in [false, true] {
                let mut app = setup_app_for_test();
                let origin = app.tmp.path().to_path_buf();
                let source = origin.join(format!("uncached.{extension}"));
                std::fs::write(&source, b"uncached convertible archive").unwrap();
                app.current_folder = Some(origin.clone());
                app.items = vec![GridItem::ConvertibleArchive {
                    path: source,
                    format,
                }];
                app.thumbnails = vec![ThumbnailState::Pending];
                app.visible_indices = vec![0];
                app.activate_snapshot(SnapshotSourceLabel::Mixed);
                drain_snapshot_identity_preparation(&mut app);
                let generation = app.items_generation;
                assert!(if grid {
                    app.snapshot_navigate_grid(true)
                } else {
                    app.snapshot_open_entry(0, false, crate::app::HistoryTrigger::UserChosen)
                });
                drain_snapshot_archive_classification(&mut app);
                assert_eq!(app.current_folder, Some(origin));
                assert_eq!(app.items_generation, generation);
                assert!(app.archive_convert.is_none());
                assert!(app.zip_enumerate_pending.is_none());
                assert!(
                    app.fs_feedback_toast
                        .as_ref()
                        .unwrap()
                        .0
                        .contains("変換対応アーカイブは★固定範囲内で開けません")
                );
            }
        }
    }

    #[test]
    fn snapshot_scope_navigation_rejects_cache_alias_with_source_override() {
        let mut app = setup_app_for_test();
        let (source, cached) = legacy_standalone_rar_cache_fixture(&app);
        app.current_folder = Some(app.tmp.path().to_path_buf());
        activate_single_archive_snapshot(&mut app, source.clone());
        assert!(app.snapshot_navigate_grid(true));
        drain_snapshot_archive_adoption(&mut app);
        assert_eq!(app.archive_source_override.as_ref(), Some(&source));
        let owner = crate::app::OpenRequestOwner::Navigation;
        assert!(app.snapshot_scope_allows_open(&source, &owner));
        for path in [&cached, &cached.join("page.png")] {
            assert_eq!(app.snapshot_navigation_owner_entry(path), Some(0));
            assert!(!app.snapshot_scope_allows_open(path, &owner));
        }
    }

    #[test]
    fn snapshot_navigation_owner_uses_only_the_active_archive_alias() {
        let mut app = setup_app_for_test();
        let (source, cached) = legacy_standalone_rar_cache_fixture(&app);
        let other = app.tmp.path().join("other.zip");
        app.current_folder = Some(app.tmp.path().to_path_buf());
        app.items = vec![
            GridItem::ConvertibleArchive {
                path: source.clone(),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            GridItem::ZipFile(cached.clone()),
            GridItem::ZipFile(other.clone()),
        ];
        app.thumbnails = vec![ThumbnailState::Pending; 3];
        app.visible_indices = vec![0, 1, 2];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        assert!(app.snapshot_open_entry(0, false, crate::app::HistoryTrigger::UserChosen));
        drain_snapshot_archive_adoption(&mut app);
        let page = cached.join("page.png");
        for path in [&cached, &page] {
            assert_eq!(app.snapshot_navigation_owner_entry(path), Some(0));
        }
        for path in [&other, &other.join("page.png")] {
            assert_eq!(app.snapshot_navigation_owner_entry(path), Some(2));
        }
        app.archive_source_override = None;
        assert_eq!(app.snapshot_navigation_owner_entry(&page), Some(1));
        app.archive_source_override = Some(source.clone());
        app.current_folder = Some(other);
        assert_eq!(app.snapshot_navigation_owner_entry(&page), Some(1));
        app.current_folder = Some(cached);
        let nav = app.zip_nav.take();
        assert_eq!(app.snapshot_navigation_owner_entry(&page), Some(1));
        app.zip_nav = nav;
        // Even a pinned cache ZIP cannot be a fallback when the alias condition holds.
        app.archive_source_override = Some(app.tmp.path().join("unpinned.rar"));
        assert_eq!(app.snapshot_navigation_owner_entry(&page), None);
    }

    fn snapshot_cover_rotation_zip(app: &AppTestEnvForTest) -> (PathBuf, PathBuf, String) {
        use std::io::Write;
        let folder = app.tmp.path().join("cover-books");
        std::fs::create_dir(&folder).unwrap();
        let page = folder.join("cover.png");
        image::RgbaImage::from_pixel(2, 1, image::Rgba([255, 255, 255, 255]))
            .save(&page)
            .unwrap();
        let book = folder.join("book.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&book).unwrap());
        zip.start_file("cover.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&std::fs::read(page).unwrap()).unwrap();
        zip.finish().unwrap();
        let key = crate::adjustment_db::zip_entry_key(&book, "cover.png");
        (folder, book, key)
    }

    fn snapshot_loaded_cover(
        ctx: &egui::Context,
        cover: crate::cover_source_scope::LoadedCoverIdentity,
    ) -> ThumbnailState {
        let texture = ctx.load_texture(
            "snapshot-retained-cover",
            egui::ColorImage::filled([2, 1], egui::Color32::WHITE),
            Default::default(),
        );
        let mut state = ThumbnailState::loaded_raster(
            texture,
            crate::thumb_loader::ThumbLoadOrigin::FinalCache,
            false,
            2,
            crate::source_coverage::SourceCoverage::FullSource,
            Some((2, 1)),
            None,
        );
        let ThumbnailState::Loaded {
            cover: identity, ..
        } = &mut state
        else {
            unreachable!();
        };
        *identity = cover;
        state
    }

    fn snapshot_cover_texture_id(state: &ThumbnailState) -> egui::TextureId {
        let ThumbnailState::Loaded { tex, .. } = state else {
            panic!("retained cover lost its texture");
        };
        tex.id()
    }

    fn snapshot_open_zip_cover_and_rotate(app: &mut App, book: &Path, key: &str) {
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(app);
        assert!(app.snapshot_open_entry(0, false, crate::app::HistoryTrigger::UserChosen));
        app.finish_snapshot_entry_scan_for_test();
        drain_snapshot_archive_adoption(app);
        assert_eq!(app.current_folder.as_deref(), Some(book));
        let idx = app
            .items
            .iter()
            .position(|item| {
                matches!(item, GridItem::ZipImage { zip_path, entry_name }
                if zip_path == book && entry_name == "cover.png")
            })
            .expect("real ZIP adoption exposes the cover page");
        app.set_image_rotation(idx, crate::rotation_db::Rotation::Cw90)
            .unwrap();
        assert_eq!(
            app.rotation_for_page_key(key),
            crate::rotation_db::Rotation::Cw90,
        );
        assert!(app.snapshot_return_to_list_view());
        drain_snapshot_identity_preparation(app);
    }

    fn assert_snapshot_normal_cover_refresh(app: &mut App, idx: usize) {
        use std::sync::{Arc, Condvar, Mutex};
        assert!(!app.settings.thumb_idle_upgrade);
        assert!(matches!(app.thumbnails[idx], ThumbnailState::Evicted));
        assert!(!app.requested.contains_key(&idx));
        // Capture the ordinary enqueue result without a thumbnail worker racing the assertion.
        let queue = Arc::new((Mutex::new(Vec::new()), Condvar::new()));
        app.heavy_io_queue = Some(queue.clone());
        app.reload_queue = Some(queue.clone());
        assert_eq!(
            app.enqueue_priority_thumbnail(idx),
            crate::app::PriorityThumbnailAdmission::Enqueued,
        );
        let pending = queue.0.lock().unwrap();
        let request = pending.iter().find(|req| req.idx == idx).unwrap();
        assert!(request.refresh_legacy_cover);
        assert_eq!(
            request.source_policy,
            crate::thumb_loader::LoadSourcePolicy::CacheOrSource,
        );
        assert_eq!(
            app.requested.cover_facts(idx, request.request_id),
            Some((request.cover_scope.clone(), true)),
        );
    }

    #[test]
    fn cover_rotation_snapshot_return_reconciles_retained_legacy_and_preserves_current_material() {
        use crate::cover_source_scope::{CoverSourceScope, LoadedCoverIdentity};
        for material in 0..5 {
            let mut app = setup_app_for_test();
            let ctx = egui::Context::default();
            let (_, book, key) = snapshot_cover_rotation_zip(&app);
            let cover = match material {
                0 => LoadedCoverIdentity::Legacy {
                    scope: Some(CoverSourceScope::archive(&book)),
                },
                1 | 4 => LoadedCoverIdentity::Page(key.clone()),
                2 => LoadedCoverIdentity::Legacy { scope: None },
                _ => LoadedCoverIdentity::Unknown,
            };
            app.current_folder = Some(app.tmp.path().to_path_buf());
            app.items = vec![GridItem::ZipFile(book.clone())];
            app.thumbnails = vec![snapshot_loaded_cover(&ctx, cover)];
            let automatic = crate::cover_auto_material::AutoMaterial::Automatic(
                crate::cover_auto_material::AutoCropResults::new([
                    None,
                    crate::folder_thumb_pins::CoverCrop::new([0, 0, 500_000, 1_000_000]).unwrap(),
                    None,
                    None,
                ]),
            );
            if material == 4 {
                let ThumbnailState::Loaded { auto_material, .. } = &mut app.thumbnails[0] else {
                    unreachable!()
                };
                *auto_material = automatic;
            }
            app.image_metas = vec![Some((1, std::fs::metadata(&book).unwrap().len() as i64))];
            app.visible_indices = vec![0];
            app.settings.thumb_idle_upgrade = false;
            let texture_id = snapshot_cover_texture_id(&app.thumbnails[0]);

            snapshot_open_zip_cover_and_rotate(&mut app, &book, &key);

            for deactivate in [false, true] {
                if deactivate {
                    app.deactivate_snapshot();
                    drain_snapshot_identity_preparation(&mut app);
                    assert!(!app.is_snapshot_active());
                }
                assert_eq!(app.items, vec![GridItem::ZipFile(book.clone())]);
                if material == 0 {
                    assert_snapshot_normal_cover_refresh(&mut app, 0);
                } else {
                    assert_eq!(snapshot_cover_texture_id(&app.thumbnails[0]), texture_id);
                    assert_eq!(
                        app.grid_tile_rotation_memory(0),
                        if material == 1 || material == 4 {
                            crate::rotation_db::Rotation::Cw90
                        } else {
                            crate::rotation_db::Rotation::None
                        },
                    );
                    if material == 4 {
                        let ThumbnailState::Loaded {
                            tex, auto_material, ..
                        } = &app.thumbnails[0]
                        else {
                            unreachable!()
                        };
                        assert_eq!(*auto_material, automatic);
                        let view = app.thumbnails[0]
                            .tile_view_for_texture(tex, app.grid_tile_rotation_memory(0));
                        assert_eq!(view.uv.max.x, 0.5);
                        assert_eq!(view.displayed_size, egui::vec2(1.0, 1.0));
                    }
                }
            }
        }
    }

    #[test]
    fn converted_source_snapshot_keeps_each_source_table_through_child_and_unfix() {
        use crate::app::{
            ConvertedArchiveCachePathsMsg, ConvertedArchiveCachePathsPending,
            ConvertedArchiveSourceState as S,
        };
        use crate::thumb_loader::ConvertedSourceBinding;
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let (_, book, key) = snapshot_cover_rotation_zip(&app);
        let logical = app.tmp.path().join("logical.rar");
        let cached = app.tmp.path().join("converted.zip");
        std::fs::write(&cached, b"cache").unwrap();
        let archive_key = crate::path_key::normalize_keep_drive(&logical);
        let db = app.archive_cache_db.as_ref().unwrap().clone();
        app.current_folder = Some(app.tmp.path().to_owned());
        app.items = vec![GridItem::ZipFile(book.clone())];
        app.thumbnails = vec![snapshot_loaded_cover(
            &ctx,
            crate::cover_source_scope::LoadedCoverIdentity::Page(key),
        )];
        if let ThumbnailState::Loaded {
            converted_source_binding,
            ..
        } = &mut app.thumbnails[0]
        {
            *converted_source_binding = Some(ConvertedSourceBinding {
                archive_key: archive_key.clone(),
                read_archive: crate::path_key::normalize_keep_drive(&logical),
            });
        }
        app.converted_archive_cache_paths
            .insert(archive_key.clone(), S::Direct(logical.clone()));
        app.image_metas = vec![Some((1, 1))];
        app.visible_indices = vec![0];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let child = app.tmp.path().join("child");
        std::fs::create_dir(&child).unwrap();
        app.install_new_items(vec![], vec![]);
        app.current_folder = Some(child);
        assert!(app.converted_archive_cache_paths.is_empty());
        db.record(
            &logical,
            1,
            1,
            crate::archive_converter::ArchiveFormat::Rar,
            &cached,
            5,
            1,
            false,
        )
        .unwrap();

        for unfix in [false, true] {
            if unfix {
                app.deactivate_snapshot();
            } else {
                assert!(app.snapshot_return_to_list_view());
            }
            drain_snapshot_identity_preparation(&mut app);
            assert_eq!(app.items, vec![GridItem::ZipFile(book.clone())]);
            assert!(matches!(
                app.converted_archive_cache_paths.get(&archive_key),
                Some(S::Pending)
            ));
            assert_eq!(
                app.converted_archive_cache_paths.synced_revision(),
                db.revision()
            );
            // Pending retains cached pixels until the existing decision handler confirms.
            assert!(app.thumbnails[0].has_pixels());
            let (tx, rx) = std::sync::mpsc::channel();
            app.converted_archive_cache_paths_pending = Some(ConvertedArchiveCachePathsPending {
                generation: app.items_generation,
                cascade_depth: app.settings.folder_thumb_depth as usize,
                cancel: Default::default(),
                desired_indices: Default::default(),
                rx,
                pin_archive_dependencies: Default::default(),
            });
            tx.send(ConvertedArchiveCachePathsMsg::Resolved {
                archive_key: archive_key.clone(),
                state: S::CachedZip {
                    logical_source: logical.clone(),
                    path: cached.clone(),
                },
                idx: 0,
                ordinal: 0,
                elapsed_ms: 0.0,
                input_seq: 0,
            })
            .unwrap();
            app.poll_converted_archive_cache_paths(&ctx);
            assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
        }
    }

    #[test]
    fn cover_cache_snapshot_saved_and_list_view_restore_evict_old_material_and_samples() {
        use crate::cover_auto_material::{AutoCropResults, AutoMaterial};
        use crate::cover_rotation_cache::{AutoCoverSlot, BookCoverId, InvalidationCompletion};
        use crate::cover_source_scope::LoadedCoverIdentity;
        for list_view in [false, true] {
            let mut app = setup_app_for_test();
            let ctx = egui::Context::default();
            let (_, book, key) = snapshot_cover_rotation_zip(&app);
            let slot = AutoCoverSlot {
                logical_book: BookCoverId::from_grid_item(&GridItem::ZipFile(book.clone()))
                    .unwrap(),
                representative_page_key: key.clone(),
            };
            app.current_folder = Some(app.tmp.path().to_owned());
            app.items = vec![GridItem::ZipFile(book.clone())];
            app.thumbnails = vec![snapshot_loaded_cover(&ctx, LoadedCoverIdentity::Page(key))];
            let old_stamp = app.cover_rotation_cache.stamp(slot.clone());
            if let ThumbnailState::Loaded {
                auto_material,
                cover_cache_stamp,
                ..
            } = &mut app.thumbnails[0]
            {
                *auto_material = AutoMaterial::Automatic(AutoCropResults::new([None; 4]));
                *cover_cache_stamp = old_stamp;
            }
            app.image_metas = vec![Some((1, std::fs::metadata(&book).unwrap().len() as i64))];
            app.visible_indices = vec![0];
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            drain_snapshot_identity_preparation(&mut app);
            assert!(app.snapshot_open_entry(0, false, crate::app::HistoryTrigger::UserChosen));
            app.finish_snapshot_entry_scan_for_test();
            drain_snapshot_archive_adoption(&mut app);
            assert_eq!(app.current_folder.as_deref(), Some(book.as_path()));
            // A real deletion completion arrives while both retained lists are
            // offscreen; it must not restamp either saved clone as new material.
            app.cover_rotation_cache
                .complete_for_test(InvalidationCompletion {
                    affected_slots: vec![slot],
                    ..Default::default()
                });
            app.poll_cover_rotation_cache(&ctx);
            // Leaving a child book returns to the fixed list first. Unfixing
            // while still inside it intentionally keeps that child's list.
            assert!(app.snapshot_return_to_list_view());
            drain_snapshot_identity_preparation(&mut app);
            if !list_view {
                assert!(app.snapshot.as_ref().unwrap().saved_thumbnails[0].has_pixels());
                app.deactivate_snapshot();
                drain_snapshot_identity_preparation(&mut app);
            }
            assert_eq!(app.items, vec![GridItem::ZipFile(book)]);
            assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
            assert!(!app.auto_aspect.samples.contains_key(&0));
        }
    }

    #[test]
    fn cover_rotation_snapshot_deactivation_reconciles_saved_rows_outside_fixed_subset() {
        use crate::cover_source_scope::{CoverSourceScope, LoadedCoverIdentity};
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let (folder, book, key) = snapshot_cover_rotation_zip(&app);
        app.current_folder = Some(app.tmp.path().to_path_buf());
        // A filtered multi-folder result retains the ancestor cover outside the fixed subset.
        app.items = vec![
            GridItem::Folder(folder.clone()),
            GridItem::ZipFile(book.clone()),
        ];
        app.thumbnails = vec![
            snapshot_loaded_cover(
                &ctx,
                LoadedCoverIdentity::Legacy {
                    scope: Some(CoverSourceScope::folder(&folder)),
                },
            ),
            snapshot_loaded_cover(
                &ctx,
                LoadedCoverIdentity::Legacy {
                    scope: Some(CoverSourceScope::archive(&book)),
                },
            ),
        ];
        app.image_metas = vec![
            Some((1, 0)),
            Some((1, std::fs::metadata(&book).unwrap().len() as i64)),
        ];
        app.visible_indices = vec![1];
        app.settings.thumb_idle_upgrade = false;

        snapshot_open_zip_cover_and_rotate(&mut app, &book, &key);

        assert_eq!(app.items, vec![GridItem::ZipFile(book.clone())]);
        let saved = &app.snapshot.as_ref().unwrap().saved_thumbnails;
        assert!(saved.iter().all(ThumbnailState::has_pixels));
        assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
        app.deactivate_snapshot();
        assert!(!app.is_snapshot_active());
        assert_eq!(
            app.items,
            vec![GridItem::Folder(folder), GridItem::ZipFile(book)]
        );
        assert!(
            app.thumbnails
                .iter()
                .all(|state| matches!(state, ThumbnailState::Evicted))
        );
        assert_snapshot_normal_cover_refresh(&mut app, 0);
        assert_snapshot_normal_cover_refresh(&mut app, 1);
    }

    fn activate_single_archive_snapshot(app: &mut App, source: PathBuf) {
        app.items = vec![GridItem::ConvertibleArchive {
            path: source,
            format: crate::archive_converter::ArchiveFormat::Rar,
        }];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(app);
    }

    #[test]
    fn snapshot_cache_only_grid_adopts_cached_zip_with_logical_archive_owner() {
        let mut app = setup_app_for_test();
        let (source, cached) = legacy_standalone_rar_cache_fixture(&app);
        app.current_folder = Some(app.tmp.path().to_path_buf());
        activate_single_archive_snapshot(&mut app, source.clone());
        #[cfg(all(windows, feature = "test-script"))]
        let before = app.test_script_folder_load_requests;
        assert!(app.snapshot_navigate_grid(true));
        app.finish_snapshot_entry_scan_for_test();
        #[cfg(all(windows, feature = "test-script"))]
        {
            drain_snapshot_archive_classification(&mut app);
            assert_eq!(app.test_script_folder_load_requests, before + 1);
            assert!(
                matches!(app.top_level_grid_view.history_navigation_transition(),
                Some(crate::app::HistoryNavigationTransition::Physical(request))
                    if matches!(request.phase, crate::app::PhysicalHistoryPhase::ArchivePreflighting { .. }))
            );
        }
        drain_snapshot_archive_adoption(&mut app);
        assert_eq!(app.current_folder, Some(cached.clone()));
        assert_eq!(app.archive_source_override, Some(source));
        assert_eq!(app.fullscreen_idx, None);
        assert!(matches!(
            app.items.as_slice(),
            [GridItem::ZipImage { zip_path, entry_name }]
                if zip_path == &cached && entry_name == "page.png"
        ));
        assert!(app.archive_convert.is_none());
        #[cfg(all(windows, feature = "test-script"))]
        assert_eq!(app.test_script_folder_load_requests, before + 1);
    }

    #[test]
    fn snapshot_cache_only_from_open_book_preserves_fullscreen_and_slideshow_modes() {
        for resume_slideshow in [false, true] {
            let mut app = setup_app_for_test();
            let (source, cached) = legacy_standalone_rar_cache_fixture(&app);
            let origin = app.tmp.path().to_path_buf();
            app.current_folder = Some(origin.clone());
            activate_single_archive_snapshot(&mut app, source.clone());
            // The active book contains pages, while the next archive exists only in the
            // immutable snapshot. There is no current grid row/index for its source.
            app.items = vec![GridItem::Image(origin.join("previous.png"))];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.visible_indices = vec![0];
            app.current_folder = Some(origin.join("previous-book"));
            app.top_level_grid_view
                .replace_surface(super::super::top_level_grid_view::TopLevelGridSurface::Folder);
            app.bump_items_generation();
            app.fullscreen_idx = Some(0);
            let ctx = egui::Context::default();
            assert!(app.snapshot_navigate(
                &ctx,
                true,
                false,
                resume_slideshow,
                crate::app::HistoryTrigger::UserChosen,
            ));
            app.finish_snapshot_entry_scan_for_test();
            // A current-page refresh is unrelated to the native next-snapshot entry.
            app.bump_items_generation();
            drain_snapshot_archive_adoption(&mut app);
            assert_eq!(app.current_folder, Some(cached));
            assert_eq!(app.archive_source_override, Some(source));
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.slideshow_playing, resume_slideshow);
            assert!(app.archive_convert.is_none());
        }
    }

    #[test]
    fn snapshot_cache_only_replacement_during_cached_preflight_cannot_adopt_old_book() {
        let mut app = setup_app_for_test();
        let (source, _) = legacy_standalone_rar_cache_fixture(&app);
        let origin = app.tmp.path().to_path_buf();
        app.current_folder = Some(origin.clone());
        activate_single_archive_snapshot(&mut app, source);
        let old_snapshot = app.snapshot.as_ref().unwrap().generation_id;
        assert!(app.snapshot_navigate_grid(true));
        app.finish_snapshot_entry_scan_for_test();
        drain_snapshot_archive_classification(&mut app);
        assert!(matches!(
            app.top_level_grid_view.history_navigation_transition(),
            Some(super::super::HistoryNavigationTransition::Physical(request))
                if matches!(request.phase, super::super::PhysicalHistoryPhase::ArchivePreflighting { .. })
        ));
        app.deactivate_snapshot();
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        assert_ne!(app.snapshot.as_ref().unwrap().generation_id, old_snapshot);
        drain_snapshot_archive_adoption(&mut app);
        assert_eq!(app.current_folder, Some(origin));
        assert!(matches!(
            app.items.as_slice(),
            [GridItem::ConvertibleArchive { .. }]
        ));
        assert!(app.archive_source_override.is_none());
        assert!(app.archive_convert.is_none());
    }

    #[test]
    fn snapshot_cache_only_standalone_multipart_name_uses_valid_cache() {
        let mut app = setup_app_for_test();
        let (source, cached) = legacy_standalone_rar_cache_fixture(&app);
        app.current_folder = Some(app.tmp.path().to_path_buf());
        app.items = vec![GridItem::ConvertibleArchive {
            path: source,
            format: crate::archive_converter::ArchiveFormat::Rar,
        }];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        assert!(app.snapshot_open_entry(0, false, crate::app::HistoryTrigger::UserChosen));
        app.finish_snapshot_entry_scan_for_test();
        drain_snapshot_archive_classification(&mut app);
        // Classification admits the logical source; the cached ZIP owner adopts its pages.
        drain_snapshot_archive_adoption(&mut app);
        assert_eq!(app.current_folder, Some(cached.clone()));
        assert!(matches!(
            app.items.as_slice(),
            [GridItem::ZipImage { zip_path, entry_name }]
                if zip_path == &cached && entry_name == "page.png"
        ));
        assert!(app.archive_convert.is_none());
    }

    #[test]
    fn snapshot_cache_only_first_rar_miss_never_starts_conversion() {
        let mut app = setup_app_for_test();
        let source = app.tmp.path().join("standalone.Vol.2.rar");
        std::fs::write(&source, crate::rar_loader::direct_read_test_fixture_bytes()).unwrap();
        let origin = app.tmp.path().to_path_buf();
        app.current_folder = Some(origin.clone());
        app.items = vec![GridItem::ConvertibleArchive {
            path: source,
            format: crate::archive_converter::ArchiveFormat::Rar,
        }];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let generation = app.items_generation;
        assert!(app.snapshot_navigate_grid(true));
        app.finish_snapshot_entry_scan_for_test();
        drain_snapshot_archive_classification(&mut app);
        assert_eq!(app.current_folder, Some(origin));
        assert_eq!(app.items_generation, generation);
        assert!(app.archive_convert.is_none());
        assert!(app.zip_enumerate_pending.is_none());
    }

    #[test]
    fn snapshot_cache_only_completion_cannot_adopt_replacement_snapshot_generation() {
        let mut app = setup_app_for_test();
        let (source, _) = legacy_standalone_rar_cache_fixture(&app);
        let origin = app.tmp.path().to_path_buf();
        app.current_folder = Some(origin.clone());
        app.items = vec![GridItem::ConvertibleArchive {
            path: source,
            format: crate::archive_converter::ArchiveFormat::Rar,
        }];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let generation = app.items_generation;
        assert!(app.snapshot_navigate_grid(true));
        app.finish_snapshot_entry_scan_for_test();
        app.snapshot.as_mut().unwrap().generation_id += 1;
        drain_snapshot_archive_classification(&mut app);
        assert_eq!(app.current_folder, Some(origin));
        assert_eq!(app.items_generation, generation);
        assert!(app.zip_enumerate_pending.is_none());
        assert!(app.archive_convert.is_none());
    }

    #[test]
    fn required_snapshot_target_matches_scanned_path_separator_variants() {
        use crate::snapshot::SnapshotTarget;

        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\test\page.png")),
            GridItem::Video(PathBuf::from(r"E:\test\clip.mp4")),
            GridItem::PdfPage {
                pdf_path: PathBuf::from(r"E:\test\book.pdf"),
                page_num: 3,
                content_type: None,
            },
        ]);
        assert_eq!(
            app.resolve_required_snapshot_target_idx(&SnapshotTarget::Fs(PathBuf::from(
                "E:/test/page.png"
            ))),
            Some(0)
        );
        assert_eq!(
            app.resolve_required_snapshot_target_idx(&SnapshotTarget::Fs(PathBuf::from(
                "E:/test/clip.mp4"
            ))),
            Some(1)
        );
        assert_eq!(
            app.resolve_required_snapshot_target_idx(&SnapshotTarget::PdfPage {
                pdf_path: PathBuf::from("E:/test/book.pdf"),
                page_num: 3,
            }),
            Some(2)
        );

        let zip_path = PathBuf::from(r"E:\test\book.zip");
        app.items = vec![GridItem::ZipImage {
            zip_path: zip_path.clone(),
            entry_name: "page.png".into(),
        }];
        let tree = std::sync::Arc::new(crate::zip_tree::ZipTree::build(
            zip_path.clone(),
            vec![crate::zip_loader::ZipImageEntry {
                entry_name: "page.png".into(),
                uncompressed_size: 0,
                mtime: 0,
                container_ancestry: Vec::new(),
            }],
        ));
        app.zip_nav = Some(crate::zip_tree::ZipNavState::new(tree));
        assert_eq!(
            app.resolve_required_snapshot_target_idx(&SnapshotTarget::ZipImage {
                zip_path: PathBuf::from("E:/test/book.zip"),
                entry_name: "page.png".into(),
            }),
            Some(0)
        );
        app.archive_source_override = Some(PathBuf::from(r"E:\test\book.rar"));
        app.current_folder = Some(PathBuf::from("E:/test/book.zip"));
        assert_eq!(
            app.resolve_required_snapshot_target_idx(&SnapshotTarget::ZipImage {
                zip_path: PathBuf::from("E:/test/book.rar"),
                entry_name: "page.png".into(),
            }),
            Some(0)
        );
    }

    #[test]
    fn section1676_choice_required_leaf_clears_same_archive_choices_even_when_materialized() {
        let source = PathBuf::from(r"E:\test\choice-required.zip");
        let tree = std::sync::Arc::new(crate::zip_tree::ZipTree::build(
            source.clone(),
            ["A/page.jpg", "B/page.jpg"]
                .into_iter()
                .map(|entry| crate::zip_loader::ZipImageEntry {
                    entry_name: entry.into(),
                    uncompressed_size: 0,
                    mtime: 0,
                    container_ancestry: Vec::new(),
                })
                .collect(),
        ));
        for already_materialized in [false, true] {
            let mut nav = crate::zip_tree::ZipNavState::new(tree.clone());
            nav.choose_current_list(Some(5));
            nav.enter(if already_materialized { "A/" } else { "B/" });
            assert!(nav.chosen_list_return_plan().is_some());
            let (items, _) = nav.materialize_current(crate::settings::SortOrder::FileName);
            let mut app = test_app_with_items(items);
            app.current_folder = Some(source.clone());
            app.zip_nav = Some(nav);
            let resolved = app.materialize_required_archive_target(&source, "A/page.jpg");
            assert!(resolved.is_some());
            let nav = app.zip_nav.as_mut().unwrap();
            assert_eq!(nav.current(), &["A".to_owned()]);
            assert!(nav.chosen_list_return_plan().is_none());
            while nav.back() {
                assert!(nav.chosen_list_return_plan().is_none());
            }
        }
    }

    #[test]
    fn required_virtual_leaf_stages_before_filesystem_preflight() {
        use crate::snapshot::SnapshotTarget;

        let temp = tempfile::tempdir().unwrap();
        for (name, pdf) in [("missing.zip", false), ("missing.pdf", true)] {
            let path = temp.path().join(name);
            let target = if pdf {
                SnapshotTarget::PdfPage {
                    pdf_path: path.clone(),
                    page_num: 0,
                }
            } else {
                SnapshotTarget::ZipImage {
                    zip_path: path.clone(),
                    entry_name: "page.jpg".into(),
                }
            };
            let old_page = temp.path().join("old.jpg");
            let mut app = test_app_with_items(vec![GridItem::Image(old_page)]);
            app.fullscreen_idx = Some(0);
            let old_items = app.items.clone();

            app.open_required_fullscreen_location(
                &egui::Context::default(),
                path,
                target,
                crate::app::HistoryTrigger::UserChosen,
            );

            assert!(
                app.top_level_grid_view
                    .history_navigation_transition()
                    .is_some(),
                "the worker must classify the container before changing the visible viewer"
            );
            assert_eq!(app.items, old_items);
            assert_eq!(app.fullscreen_idx, Some(0));
        }
    }

    #[test]
    #[cfg(windows)]
    fn required_fullscreen_refusal_does_not_finish_or_leave_reopen_418() {
        use crate::app::{DetachedSource, HistoryTrigger, ViewerNavigationScope};
        use crate::snapshot::SnapshotTarget;

        let mut app = test_app_with_items(Vec::new());
        let incumbent = app.tmp.path().join("shown.png");
        image::RgbImage::new(8, 16).save(&incumbent).unwrap();
        let epub = app.tmp.path().join("required.epub");
        std::fs::write(&epub, b"book").unwrap();
        let deleting = crate::pdf_loader::acquire_epub_delete_coverage(&epub).unwrap();
        app.build_active_context_for_test(Some(34180), DetachedSource::Book, |context| {
            context.navigation_scope = ViewerNavigationScope::DetachedPhysical;
            context.install_new_items(vec![GridItem::Image(incumbent)], vec![None]);
            context.finish_page_identity_preparation_for_test();
            context.fullscreen_idx = Some(0);
        });
        // This fixture represents an existing reader that has already displayed content.
        app.active_detached_session.as_mut().unwrap().content_phase =
            crate::app::DetachedSessionContentPhase::Ready;
        app.with_active_viewer_context(|reader| {
            assert!(!reader.main_folder_history_available());
            assert_eq!(
                reader.active_detached_session.unwrap().content_phase,
                crate::app::DetachedSessionContentPhase::Ready
            );
            let old_items = reader.items.clone();
            reader.feedback_toasts_for_test.clear();

            reader.open_required_fullscreen_location(
                &egui::Context::default(),
                epub.clone(),
                SnapshotTarget::PdfPage {
                    pdf_path: epub.clone(),
                    page_num: 0,
                },
                HistoryTrigger::UserChosen,
            );

            assert!(!reader.snapshot_internal_nav);
            assert_eq!(reader.items, old_items);
            assert!(reader.fullscreen_idx.is_none());
            assert!(reader.fs_nav_after_pdf_enumerate.is_none());
            assert!(reader.pdf_enumerate_pending.is_none());
            assert!(reader.zip_enumerate_pending.is_none());
            assert!(reader.fs_nav_locked_gen.is_none());
            assert!(reader.fs_holdover_tex.is_none());
            assert_eq!(
                reader.active_detached_session.unwrap().content_phase,
                crate::app::DetachedSessionContentPhase::Ready
            );
            assert!(reader.detached_window_state(34180).is_some());
            assert_ne!(
                reader.detached_window_state(34180),
                Some(crate::app::DetachedWindowState::Closing)
            );
            assert!(
                reader
                    .top_level_grid_view
                    .open_path_classification()
                    .is_none()
            );
            // An unconditional finish would also report the required page missing in old_items.
            assert_eq!(reader.feedback_toasts_for_test.len(), 1);
            assert!(
                reader.feedback_toasts_for_test[0]
                    .0
                    .contains("EPUB の削除処理")
            );

            // Reopening the retained page can start another navigation after the failure.
            reader.open_fullscreen(0, HistoryTrigger::UserChosen);
            assert_eq!(reader.fullscreen_idx, Some(0));
            assert!(reader.prepare_required_fullscreen_navigation(
                &egui::Context::default(),
                crate::app::FsNavigationPurpose::Ordinary,
            ));
            assert!(reader.fs_nav_locked_gen.is_some());
            assert!(matches!(
                reader.fs_holdover_tex.as_deref(),
                Some(crate::app::FsHoldover::NavigationSequence(_))
            ));
            reader.finish_visible_container_fs_nav_failed();
        })
        .unwrap();
        drop(deleting);
    }

    #[test]
    #[cfg(windows)]
    fn required_fullscreen_ignored_modal_reports_and_ends_navigation_418() {
        use crate::app::{DetachedSource, HistoryTrigger, ViewerNavigationScope};
        use crate::snapshot::SnapshotTarget;

        let mut app = test_app_with_items(Vec::new());
        let incumbent = app.tmp.path().join("shown.png");
        image::RgbImage::new(8, 16).save(&incumbent).unwrap();
        let pdf = app.tmp.path().join("required.pdf");
        app.build_active_context_for_test(Some(34181), DetachedSource::Book, |context| {
            context.navigation_scope = ViewerNavigationScope::DetachedPhysical;
            context.install_new_items(vec![GridItem::Image(incumbent)], vec![None]);
            context.finish_page_identity_preparation_for_test();
            context.fullscreen_idx = Some(0);
        });
        app.epub_batch_convert = Some(
            crate::ui_dialogs::epub_batch_convert::EpubBatchPending::completed_for_test(
                app.tmp.path().join("batch.epub"),
                Err(crate::epub_convert::EpubConvertError::ExistingPdf),
            ),
        );
        app.with_active_viewer_context(|reader| {
            assert!(!reader.main_folder_history_available());
            assert!(reader.document_open_modal_admission_blocked());
            assert_eq!(
                reader.active_detached_session.unwrap().content_phase,
                crate::app::DetachedSessionContentPhase::Preparing
            );
            let old_items = reader.items.clone();
            reader.feedback_toasts_for_test.clear();

            reader.open_required_fullscreen_location(
                &egui::Context::default(),
                pdf.clone(),
                SnapshotTarget::PdfPage {
                    pdf_path: pdf.clone(),
                    page_num: 0,
                },
                HistoryTrigger::UserChosen,
            );

            assert!(reader.document_open_modal_admission_blocked());
            assert!(!reader.snapshot_internal_nav);
            assert_eq!(reader.items, old_items);
            assert!(reader.fullscreen_idx.is_none());
            assert!(reader.fs_nav_after_pdf_enumerate.is_none());
            assert!(reader.pdf_enumerate_pending.is_none());
            assert!(reader.zip_enumerate_pending.is_none());
            assert!(reader.fs_nav_locked_gen.is_none());
            assert!(reader.fs_holdover_tex.is_none());
            assert_eq!(
                reader.detached_window_state(34181),
                Some(crate::app::DetachedWindowState::Closing)
            );
            assert_eq!(reader.feedback_toasts_for_test.len(), 1);
            assert_eq!(
                reader.feedback_toasts_for_test[0].0,
                "画像の場所を開けません"
            );
        })
        .unwrap();
        app.epub_batch_convert = None;
    }

    #[test]
    fn grid_scroll_session_snapshot_entry_exit_are_fresh_without_changing_saved_offset() {
        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\test\a.png")),
            GridItem::Image(PathBuf::from(r"E:\test\b.png")),
        ]);
        let session = app.grid_scroll.session();
        app.grid_scroll.set_position(140.0);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert!(app.is_snapshot_active());
        assert_ne!(app.grid_scroll.session(), session);
        let snapshot_session = app.grid_scroll.session();
        app.deactivate_snapshot();
        assert!(!app.is_snapshot_active());
        assert_ne!(app.grid_scroll.session(), snapshot_session);
        assert_ne!(app.grid_scroll.session(), session);
        assert_eq!(app.grid_scroll.offset(), 140.0);
    }

    #[test]
    fn grid_scroll_session_snapshot_dismiss_and_child_unfix_keep_visible_rows_lifetime() {
        for dismiss in [false, true] {
            let mut app =
                test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\test\a.png"))]);
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            assert!(app.is_snapshot_active());
            app.current_folder = Some(PathBuf::from(r"E:\test\child"));
            app.items = vec![GridItem::Image(PathBuf::from(r"E:\test\child\b.png"))];
            let child = app.grid_scroll.session();
            let rows = app.items.clone();
            if dismiss {
                assert!(app.dismiss_snapshot_with_origin().is_some());
            } else {
                app.deactivate_snapshot();
            }
            assert!(!app.is_snapshot_active());
            assert_eq!(app.grid_scroll.session(), child);
            assert_eq!(app.items, rows);
        }
    }

    #[test]
    fn snapshot_inactive_by_default() {
        let app = setup_app_for_test();
        assert!(!app.is_snapshot_active());
        assert_eq!(app.snapshot_count(), None);
        assert!(app.snapshot_origin().is_none());
    }

    #[test]
    fn rating_membership_swap_keeps_still_texture_picker_and_input_owner() {
        use crate::ring_shortcut::{MouseFlickState, RightDragOwner, RingShortcutContext};

        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\test\a.png")),
            GridItem::Image(PathBuf::from(r"E:\test\b.png")),
        ]);
        app.fullscreen_idx = Some(1);
        let ctx = egui::Context::default();
        let pixels = std::sync::Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::WHITE));
        let tex = ctx.load_texture("membership-still", (*pixels).clone(), Default::default());
        let texture_id = tex.id();
        app.fs_cache.insert(
            1,
            crate::app::FsCacheEntry::Static {
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels: pixels.clone(),
                source_dims: Some([2, 3]),
                load_seq: 41,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        let picker = app.build_ring_picker_state(RingShortcutContext::ImageFullscreen);
        app.ring_picker = Some(Box::new(picker.clone()));
        let now = std::time::Instant::now();
        let pos = egui::pos2(100.0, 120.0);
        app.mouse_ring_flick = Some(MouseFlickState::new(
            RightDragOwner::Root,
            RingShortcutContext::ImageFullscreen,
            now,
            pos,
        ));
        app.mouse_ring_grid_target_idx = Some(1);
        app.mouse_gesture = Some(crate::ring_shortcut::MouseGestureState::new(
            RightDragOwner::Root,
            crate::ring_shortcut::RightDragContext::ImageFullscreen,
            now,
            pos,
        ));
        app.mouse_gesture_grid_target_idx = Some(0);
        app.mouse_ring_suppress_context_menu_once = true;
        let owner = app.edit_request_owner_context();
        app.fs_secondary_press = crate::ui_fullscreen::FullscreenSecondaryPress::armed_for_test(
            owner,
            app.items_generation,
            1,
            crate::ring_shortcut::RightDragContext::ImageFullscreen,
            now,
            pos,
        );
        app.pending_folder_nav_steps = 3;
        let replacement = vec![
            GridItem::Image(PathBuf::from(r"E:\test\new.png")),
            app.items[0].clone(),
            app.items[1].clone(),
        ];

        let swap = app.prepare_rating_membership_viewer_swap(&replacement);
        assert!(swap.is_some());
        app.items = replacement;
        app.visible_indices = vec![0, 1, 2];
        app.bump_items_generation();
        app.finish_rating_membership_viewer_swap(swap);

        assert_eq!(app.fullscreen_idx, Some(2));
        let Some(crate::app::FsCacheEntry::Static {
            tex,
            pixels: kept,
            load_seq,
            ..
        }) = app.fs_cache.get(&2)
        else {
            panic!("current still page was not transferred");
        };
        assert_eq!(tex.id(), texture_id);
        assert!(std::sync::Arc::ptr_eq(kept, &pixels));
        assert_eq!(*load_seq, 41);
        assert_eq!(app.ring_picker.as_deref(), Some(&picker));
        assert!(app.mouse_ring_flick.is_some());
        assert_eq!(app.mouse_ring_grid_target_idx, Some(2));
        assert_eq!(app.mouse_gesture_grid_target_idx, Some(1));
        assert!(app.mouse_ring_suppress_context_menu_once);
        assert_eq!(app.pending_folder_nav_steps, 3);
        let generation = app.items_generation;
        assert_eq!(
            app.fs_secondary_press.finish_for_test(
                owner,
                generation,
                2,
                crate::ring_shortcut::RightDragContext::ImageFullscreen,
                now + std::time::Duration::from_millis(10),
                pos,
                false,
                true,
            ),
            Some(false),
            "the same page's armed short tap follows its identity across generation/slot changes"
        );
    }

    #[test]
    fn rating_membership_swap_does_not_remap_sibling_pointer_targets() {
        use crate::ring_shortcut::{
            MouseFlickState, MouseGestureState, RightDragOwner, RingShortcutContext,
        };

        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\test\a.png"))]);
        app.fullscreen_idx = Some(0);
        let now = std::time::Instant::now();
        let pos = egui::pos2(100.0, 120.0);
        app.mouse_ring_flick = Some(MouseFlickState::new(
            RightDragOwner::DetachedWindow(77),
            RingShortcutContext::ImageFullscreen,
            now,
            pos,
        ));
        app.mouse_gesture = Some(MouseGestureState::new(
            RightDragOwner::DetachedWindow(77),
            crate::ring_shortcut::RightDragContext::ImageFullscreen,
            now,
            pos,
        ));
        app.mouse_ring_grid_target_idx = Some(0);
        app.mouse_gesture_grid_target_idx = Some(0);
        let replacement = vec![
            GridItem::Image(PathBuf::from(r"E:\test\new.png")),
            app.items[0].clone(),
        ];
        let swap = app.prepare_rating_membership_viewer_swap(&replacement);
        app.items = replacement;
        app.bump_items_generation();
        app.finish_rating_membership_viewer_swap(swap);
        assert_eq!(app.fullscreen_idx, Some(1));
        assert_eq!(app.mouse_ring_grid_target_idx, Some(0));
        assert_eq!(app.mouse_gesture_grid_target_idx, Some(0));
        assert_eq!(
            app.mouse_ring_flick.as_ref().unwrap().owner,
            RightDragOwner::DetachedWindow(77)
        );
        assert_eq!(
            app.mouse_gesture.as_ref().unwrap().owner,
            RightDragOwner::DetachedWindow(77)
        );
    }

    #[test]
    fn rating_membership_swap_keeps_exact_media_player_allocation() {
        let path = PathBuf::from(r"E:\test\playing.mp4");
        let mut app = test_app_with_items(vec![GridItem::Video(path.clone())]);
        app.fullscreen_idx = Some(0);
        let player = Box::new(crate::video::VideoPlayer::stream_ready_disconnected_for_test(path));
        let original_player = std::ptr::from_ref(&*player);
        app.fs_cache.insert(
            0,
            crate::app::FsCacheEntry::Video {
                player,
                load_seq: 19,
            },
        );
        app.video_audio_mode = Some(0);
        let replacement = vec![
            GridItem::Image(PathBuf::from(r"E:\test\new.png")),
            app.items[0].clone(),
        ];
        let swap = app.prepare_rating_membership_viewer_swap(&replacement);
        app.items = replacement;
        app.bump_items_generation();
        app.finish_rating_membership_viewer_swap(swap);
        let Some(crate::app::FsCacheEntry::Video { player, load_seq }) = app.fs_cache.get(&1)
        else {
            panic!("media player was not transferred");
        };
        assert_eq!(std::ptr::from_ref(&**player), original_player);
        assert_eq!(*load_seq, 19);
        assert_eq!(app.fullscreen_idx, Some(1));
        assert_eq!(app.video_audio_mode, Some(1));
    }

    #[test]
    fn rating_membership_missing_page_does_not_close_or_match_container() {
        let archive = PathBuf::from(r"E:\test\book.zip");
        let mut app = test_app_with_items(vec![GridItem::ZipImage {
            zip_path: archive.clone(),
            entry_name: "page.png".into(),
        }]);
        app.fullscreen_idx = Some(0);
        app.fs_cache.insert(0, crate::app::FsCacheEntry::Failed);
        app.pending_folder_nav_steps = 2;
        assert!(
            app.prepare_rating_membership_viewer_swap(&[GridItem::ZipFile(archive)])
                .is_none()
        );
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(app.fs_cache.get(&0).is_some());
        assert_eq!(app.pending_folder_nav_steps, 2);
    }

    #[test]
    fn snapshot_reindex_still_retires_live_pointer_sequence() {
        use crate::ring_shortcut::{MouseFlickState, RightDragOwner, RingShortcutContext};

        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\test\a.png"))]);
        app.fullscreen_idx = Some(0);
        let now = std::time::Instant::now();
        let pos = egui::pos2(100.0, 120.0);
        app.mouse_ring_flick = Some(MouseFlickState::new(
            RightDragOwner::Root,
            RingShortcutContext::ImageFullscreen,
            now,
            pos,
        ));
        app.fs_secondary_press = crate::ui_fullscreen::FullscreenSecondaryPress::armed_for_test(
            app.edit_request_owner_context(),
            app.items_generation,
            0,
            crate::ring_shortcut::RightDragContext::ImageFullscreen,
            now,
            pos,
        );
        let membership = HashMap::from([(snapshot_key_from_grid_item(&app.items[0]).unwrap(), 0)]);
        let swap = app.prepare_snapshot_viewer_index_swap("test", &membership);
        app.bump_items_generation();
        app.finish_snapshot_viewer_index_swap(swap);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(app.mouse_ring_flick.is_none());
        assert_eq!(
            app.fs_secondary_press,
            crate::ui_fullscreen::FullscreenSecondaryPress::Idle
        );
    }

    #[test]
    fn snapshot_index_space_change_retires_secondary_press_owner() {
        let mut app = setup_app_for_test();
        app.fullscreen_idx = Some(0);
        app.fs_secondary_press = crate::ui_fullscreen::FullscreenSecondaryPress::armed_for_test(
            app.edit_request_owner_context(),
            app.items_generation,
            0,
            crate::ring_shortcut::RightDragContext::ImageFullscreen,
            std::time::Instant::now(),
            egui::pos2(100.0, 120.0),
        );

        app.clear_snapshot_index_space_derived_state();

        assert_eq!(
            app.fs_secondary_press,
            crate::ui_fullscreen::FullscreenSecondaryPress::Idle
        );
    }

    /// ネスト ZIP の本の中で ★固定 → zip_nav は必ず退避 (take) され、at_origin の解除で
    /// saved_items と対で復元される。残したままだと snapshot 表示中の BS が
    /// `zip_nav_back()` に落ちて stale な ZIP 階層を snapshot ビューへ上書きする
    /// (レビュー P2)。
    #[test]
    fn activate_parks_zip_nav_and_deactivate_restores_it() {
        let zip_path = PathBuf::from(r"E:\test\outer.zip");
        let mut app = test_app_with_items(vec![GridItem::ZipImage {
            zip_path: zip_path.clone(),
            entry_name: "bookA/p1.jpg".to_string(),
        }]);
        app.current_folder = Some(zip_path.clone());

        let entries = vec![
            crate::zip_loader::ZipImageEntry {
                entry_name: "bookA/p1.jpg".to_string(),
                uncompressed_size: 0,
                mtime: 0,
                container_ancestry: Vec::new(),
            },
            crate::zip_loader::ZipImageEntry {
                entry_name: "bookB/p1.jpg".to_string(),
                uncompressed_size: 0,
                mtime: 0,
                container_ancestry: Vec::new(),
            },
        ];
        let tree = std::sync::Arc::new(crate::zip_tree::ZipTree::build(zip_path, entries));
        let mut nav = crate::zip_tree::ZipNavState::new(tree);
        nav.choose_current_list(Some(3));
        nav.enter("bookA/"); // 本の中 (スタック深さ 2)
        let return_plan = nav.chosen_list_return_plan().unwrap();
        app.zip_nav = Some(nav);

        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert!(app.is_snapshot_active());
        assert!(
            app.zip_nav.is_none(),
            "snapshot 中に zip_nav が残ると BS が ZIP 階層を復活させる"
        );
        assert!(
            app.snapshot
                .as_ref()
                .unwrap()
                .saved_zip_nav
                .as_ref()
                .unwrap()
                .matches_list_return_plan(&return_plan)
        );

        // at_origin (= current_folder 不変) の解除で nav も復元される。
        app.deactivate_snapshot();
        assert!(!app.is_snapshot_active());
        let nav = app.zip_nav.as_ref().expect("saved_zip_nav が復元される");
        assert!(
            !nav.at_root(),
            "退避時のスタック深さ (本の中) ごと復元される"
        );
        assert!(nav.matches_list_return_plan(&return_plan));
    }

    #[test]
    fn activate_captures_visible_indices_paths() {
        let mut app = test_app_with_items(vec![
            GridItem::Folder(PathBuf::from(r"E:\a")),
            GridItem::Image(PathBuf::from(r"E:\b.png")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert!(app.is_snapshot_active());
        assert_eq!(app.snapshot_count(), Some(2));
    }

    #[test]
    fn activate_with_empty_visible_indices_is_noop() {
        let mut app = test_app_with_items(vec![]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert!(!app.is_snapshot_active());
    }

    #[test]
    fn activate_skips_unrelated_grid_items() {
        // SearchContainer は snapshot 対象外なので、混ざっていても snapshot からは除外される。
        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\a.png")),
            GridItem::SearchContainer {
                path: PathBuf::from(r"E:\hits"),
                kind: crate::grid_item::SearchContainerKind::Folder,
                hit_count: 2,
                representative: None,
            },
            GridItem::Image(PathBuf::from(r"E:\b.png")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        // SearchContainer は除外されて 2 件。
        assert_eq!(app.snapshot_count(), Some(2));
    }

    #[test]
    fn g1_snapshot_a2_deactivation_preserves_source_book_presentation() {
        use crate::app::book_materialization::{BookScope, ExtractedSurface, ProjectionRecipe};
        use crate::settings::{ReadingDirection, ReadingFlow, SpreadMode};
        let mut app = setup_app_for_test();
        let book = app.tmp.path().join("g1-snapshot-source-book");
        std::fs::create_dir(&book).unwrap();
        for name in ["01.png", "02.png"] {
            image::RgbImage::new(2, 3).save(book.join(name)).unwrap();
        }
        app.settings.auto_fullscreen_zip_pdf = true;
        app.settings.auto_fullscreen_image_folders = true;
        app.settings.default_spread_mode = SpreadMode::LtrCover;
        app.settings.default_reading_direction = ReadingDirection::Ltr;
        app.settings.default_reading_flow = ReadingFlow::Horizontal;
        let db_path = app.tmp.path().join("g1-snapshot-spread.db");
        app.spread_db = Ok(crate::spread_db::SpreadDb::open_at(&db_path).unwrap());
        app.spread_db
            .as_ref()
            .unwrap()
            .set_presentation_state(
                &book,
                SpreadMode::RtlCover,
                ReadingFlow::Vertical,
                ReadingDirection::Rtl,
                (
                    SpreadMode::LtrCover,
                    ReadingFlow::Horizontal,
                    ReadingDirection::Ltr,
                ),
            )
            .unwrap();
        // §1.853: the source Book must be adopted before snapshot captures its presentation.
        app.load_folder_and_finish_for_test(book.clone());
        app.settle_open_path_classification_for_test();
        app.finish_page_identity_preparation_for_test();
        let original_recipe = ProjectionRecipe::Book(BookScope::ImageFolder(book));
        assert_eq!(app.projection_recipe, original_recipe);
        app.set_spread_shift_anchor_for_test(Some(1));
        let source_items = app.items.clone();
        let before = app.capture_snapshot_viewing_state();
        let observer = rusqlite::Connection::open(&db_path).unwrap();
        let version: i64 = observer
            .pragma_query_value(None, "data_version", |row| row.get(0))
            .unwrap();
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let recipe = ProjectionRecipe::ExtractedResult(ExtractedSurface::Snapshot);
        assert_eq!(app.projection_recipe, recipe);
        assert_eq!(app.spread_mode, SpreadMode::Single);
        // HEAD^ activation swapped rows directly and retained the preceding flow.
        assert_eq!(app.reading_flow, ReadingFlow::Vertical);
        assert_eq!(app.snapshot.as_ref().unwrap().saved_viewing_state, before);
        let ctx = egui::Context::default();
        for idx in [0, 1] {
            assert!(app.snapshot_open_entry(idx, false, crate::app::HistoryTrigger::UserChosen));
            app.finish_snapshot_entry_scan_for_test();
            assert_eq!(app.fullscreen_idx, Some(idx));
            assert_eq!(app.projection_recipe, recipe);
            assert_eq!(app.spread_mode, SpreadMode::Single);
            assert_eq!(app.reading_direction, ReadingDirection::Ltr);
            assert_eq!(app.reading_flow, ReadingFlow::Vertical);
            app.apply_fullscreen_spread_mode(&ctx, idx, SpreadMode::RtlCover);
            assert_eq!(app.spread_mode, SpreadMode::Ltr);
            assert_eq!(app.reading_flow, ReadingFlow::Vertical);
            if idx == 1 {
                app.set_reading_flow_for_fullscreen(&ctx, idx, ReadingFlow::Horizontal);
                assert_eq!(app.reading_flow, ReadingFlow::Horizontal);
            }
            app.close_fullscreen();
        }
        app.deactivate_snapshot();
        assert_eq!(app.items, source_items);
        assert_eq!(app.capture_snapshot_viewing_state(), before);
        assert_eq!(app.projection_recipe, original_recipe);
        assert_eq!(app.spread_mode, SpreadMode::RtlCover);
        assert_eq!(app.reading_direction, ReadingDirection::Rtl);
        assert_eq!(
            observer
                .pragma_query_value::<i64, _>(None, "data_version", |row| row.get(0))
                .unwrap(),
            version,
            "snapshot opens and temporary modes/flow must not write spread.db"
        );
    }

    #[test]
    fn g1_snapshot_real_producer_classifies_cross_book_and_mixed_lists_as_a2() {
        use crate::app::book_materialization::{ExtractedSurface, ProjectionRecipe};
        use crate::settings::{ReadingFlow, SpreadMode};
        for mixed in [false, true] {
            let second = if mixed {
                GridItem::Video(PathBuf::from(r"E:\book-b\clip.mp4"))
            } else {
                GridItem::Image(PathBuf::from(r"E:\book-b\page.png"))
            };
            let mut app = test_app_with_items(vec![
                GridItem::Image(PathBuf::from(r"E:\book-a\page.png")),
                second,
            ]);
            app.reading_flow = ReadingFlow::Vertical;
            app.settings.default_spread_mode = SpreadMode::RtlCover;
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            drain_snapshot_identity_preparation(&mut app);
            assert_eq!(
                app.projection_recipe,
                ProjectionRecipe::ExtractedResult(ExtractedSurface::Snapshot)
            );
            assert_eq!(app.snapshot_count(), Some(2));
            assert_eq!(
                app.items
                    .iter()
                    .any(|item| matches!(item, GridItem::Video(_))),
                mixed
            );
            assert!(app.snapshot_open_entry(0, false, crate::app::HistoryTrigger::UserChosen));
            app.finish_snapshot_entry_scan_for_test();
            assert_eq!(app.spread_mode, SpreadMode::Single);
            assert_eq!(app.reading_flow, ReadingFlow::Vertical);
            app.close_fullscreen();
            app.deactivate_snapshot();
        }
    }

    #[test]
    fn section1672_snapshot_physical_child_can_explicitly_leave_fixed_scope() {
        use crate::app::book_materialization::{BookScope, ProjectionRecipe};
        let mut app =
            test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\test\page.png"))]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        assert!(!app.grid_physical_parent_action().available());
        let parent = app.tmp.path().join("missing-physical-parent");
        let child = parent.join("child.pdf");
        app.current_folder = Some(child.clone());
        app.projection_recipe = ProjectionRecipe::Book(BookScope::Document(child.clone()));
        app.items = vec![GridItem::PdfPage {
            pdf_path: child.clone(),
            page_num: 0,
            content_type: None,
        }];
        assert!(app.grid_physical_parent_action().available());
        assert!(
            app.is_snapshot_active(),
            "preview must not dismiss membership"
        );
        assert!(matches!(
            app.grid_parent_action(),
            super::super::grid_parent::GridParentAction::SnapshotList
        ));
        app.handle_grid_physical_parent_action();
        assert!(!app.is_snapshot_active());
        assert_eq!(app.current_folder.as_ref(), Some(&child));
        let pending = app
            .folder_pane_open_pending
            .take()
            .expect("existing jump scan owns selection");
        assert_eq!(pending.path, parent);
        assert!(
            matches!(&pending.purpose, super::super::FolderOpenScanPurpose::JumpToPhysicalFolder {
            selection: crate::ui_dialogs::context_menu::JumpToFolderSelection::ExactPath(path), ..
        } if path == &child)
        );
        pending
            .cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let before = app.items.clone();
        let ready = super::super::FolderPaneOpenReady {
            path: pending.path,
            purpose: pending.purpose,
            navigation: pending.navigation,
            epub_restore: None,
            scan: Err(std::io::Error::new(std::io::ErrorKind::NotFound, "fixture")),
        };
        assert!(
            app.resolve_main_folder_open_ready(&egui::Context::default(), ready)
                .is_none()
        );
        assert_eq!(app.current_folder.as_ref(), Some(&child));
        assert_eq!(app.items, before);
        assert!(
            !app.is_snapshot_active(),
            "failure does not recreate fixed membership"
        );
    }

    #[test]
    fn g1_snapshot_child_return_and_deactivation_restore_accepted_recipes() {
        use crate::app::book_materialization::{BookScope, ExtractedSurface, ProjectionRecipe};
        let items = vec![GridItem::Image(PathBuf::from(r"E:\test\page.png"))];
        let mut app = test_app_with_items(items.clone());
        let original = ProjectionRecipe::Book(BookScope::ImageFolder(PathBuf::from(r"E:\test")));
        app.projection_recipe = original.clone();
        app.spread_mode = crate::settings::SpreadMode::RtlCover;
        app.set_spread_shift_anchor_for_test(Some(0));
        let before = app.capture_snapshot_viewing_state();
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let fixed = ProjectionRecipe::ExtractedResult(ExtractedSurface::Snapshot);
        assert_eq!(app.projection_recipe, fixed);
        assert_eq!(app.spread_mode, crate::settings::SpreadMode::Single);
        app.current_folder = Some(PathBuf::from(r"E:\test\child.pdf"));
        app.projection_recipe =
            ProjectionRecipe::Book(BookScope::Document(app.current_folder.clone().unwrap()));
        app.items = vec![GridItem::PdfPage {
            pdf_path: app.current_folder.clone().unwrap(),
            page_num: 8,
            content_type: None,
        }];
        let ctx = egui::Context::default();
        let _ = ctx
            .run_pass(
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::Backspace,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    assert!(app.handle_keyboard(ctx).is_none());
                },
            )
            .drop_without_applying_deltas();
        assert_eq!(app.projection_recipe, fixed);
        assert_eq!(app.items, items);
        app.deactivate_snapshot();
        assert_eq!(app.projection_recipe, original);
        assert_eq!(app.items, items);
        assert_eq!(app.capture_snapshot_viewing_state(), before);
    }

    #[cfg(windows)]
    #[test]
    fn g1_f12_snapshot_fork_return_keeps_original_book_state_and_main_unchanged() {
        use crate::app::book_materialization::{BookScope, ProjectionRecipe};
        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\test\01.png"))]);
        app.projection_recipe =
            ProjectionRecipe::Book(BookScope::ImageFolder(PathBuf::from(r"E:\test")));
        app.spread_mode = crate::settings::SpreadMode::RtlCover;
        app.set_spread_shift_anchor_for_test(Some(0));
        let book_state = app.capture_snapshot_viewing_state();
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        app.apply_fullscreen_spread_mode(
            &egui::Context::default(),
            0,
            crate::settings::SpreadMode::Ltr,
        );
        let main_state = app.capture_snapshot_viewing_state();
        let main_generation = app.items_generation;
        let mut fork = app.split_current_context_preserving_main_grid();
        app.swap_viewer_context_bundle(&mut fork);
        assert_eq!(
            app.snapshot.as_ref().unwrap().saved_viewing_state,
            book_state
        );
        app.deactivate_snapshot();
        assert_eq!(app.capture_snapshot_viewing_state(), book_state);
        assert!(matches!(app.projection_recipe, ProjectionRecipe::Book(_)));
        app.swap_viewer_context_bundle(&mut fork);
        drop(fork);
        assert_eq!(app.capture_snapshot_viewing_state(), main_state);
        assert_eq!(app.items_generation, main_generation);
        assert!(app.is_snapshot_active());
        app.deactivate_snapshot();
        assert_eq!(app.capture_snapshot_viewing_state(), book_state);
    }

    #[test]
    fn deactivate_restores_saved_state() {
        let original_items = vec![
            GridItem::Folder(PathBuf::from(r"E:\original")),
            GridItem::Image(PathBuf::from(r"E:\img.png")),
        ];
        let mut app = test_app_with_items(original_items.clone());
        app.grid_scroll.set_position(123.0);
        app.selected = Some(1);

        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert!(app.is_snapshot_active());
        // snapshot 中は scroll はリセット、selected は snapshot 内対応 idx に変換される
        // (= 両 items とも snapshot 対象なので元 idx=1 → 新 idx=1)
        assert_eq!(app.grid_scroll.offset(), 0.0);
        assert_eq!(app.selected, Some(1));
        assert!(
            app.grid_scroll.reveal_requested(),
            "保持した selected が画面外に居る可能性があるので scroll_to_selected を立てる"
        );

        app.deactivate_snapshot();
        assert!(!app.is_snapshot_active());
        // 復元
        assert_eq!(app.items.len(), 2);
        assert_eq!(app.grid_scroll.offset(), 123.0);
        assert_eq!(app.selected, Some(1));
    }

    #[test]
    fn g1_snapshot_restores_book_pairing_and_remaps_reader_target_exactly_once() {
        use super::super::spread_shift_owner::ViewerShift;
        use crate::spread_shift::{
            ShiftPersistence, ShiftResolution, SpreadShiftPageRef, SpreadShiftState,
        };

        for reader_open in [false, true] {
            let mut app = setup_app_for_test();
            app.current_folder = Some(PathBuf::from("c:/books/book"));
            app.projection_recipe = super::super::book_materialization::ProjectionRecipe::Book(
                super::super::book_materialization::BookScope::ImageFolder(
                    app.current_folder.clone().unwrap(),
                ),
            );
            app.items = (0..6)
                .map(|idx| GridItem::Image(PathBuf::from(format!("c:/books/book/{idx}.jpg"))))
                .collect();
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 6];
            app.visible_indices = vec![1, 3, 5];
            app.page_identity_index = std::sync::Arc::new(
                super::super::file_type_resume::PreparedPageIdentityIndex::prepare(
                    &app.items,
                    None,
                    Default::default(),
                ),
            );
            app.spread_shift.scope =
                Some(crate::book_scope::BookScopeKey::folder("c:/books/book").unwrap());
            app.spread_shift.state = ViewerShift::Book(SpreadShiftState::Adjusted {
                anchor_ref: SpreadShiftPageRef::RelativePath("3.jpg".into()),
                resolution: ShiftResolution::Resolved(3),
                persistence: ShiftPersistence::SessionOnly,
            });
            let original_shift = app.spread_shift.clone();
            app.fullscreen_idx = reader_open.then_some(3);
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            assert!(app.extracted_result_surface().is_some());
            assert_eq!(app.spread_mode, crate::settings::SpreadMode::Single);
            assert_eq!(app.spread_shift.scope, None);
            assert_eq!(app.spread_shift.state, ViewerShift::None);
            assert_eq!(
                app.snapshot.as_ref().unwrap().saved_viewing_state.shift,
                original_shift,
                "the book identity stays on the original row basis, outside A2",
            );
            assert_eq!(app.fullscreen_idx, reader_open.then_some(1));
            drain_snapshot_identity_preparation(&mut app);
            app.deactivate_snapshot();
            assert_eq!(app.spread_shift, original_shift);
            assert!(matches!(
                app.projection_recipe,
                super::super::book_materialization::ProjectionRecipe::Book(_)
            ));
            assert_eq!(app.fullscreen_idx, reader_open.then_some(3));
        }
    }

    #[test]
    fn snapshot_preserves_selected_with_remapped_index() {
        // 元 items: [SearchContainer, Folder, Image]、selected=2 (= Image)。
        // SearchContainer は対象外なので snapshot subset は [Folder, Image]。
        // 元 selected=2 (Image) → snapshot 内 idx=1 (Image) に remap される
        let mut app = test_app_with_items(vec![
            GridItem::SearchContainer {
                path: PathBuf::from(r"E:\hits"),
                kind: crate::grid_item::SearchContainerKind::Folder,
                hit_count: 1,
                representative: None,
            },
            GridItem::Folder(PathBuf::from(r"E:\folder")),
            GridItem::Image(PathBuf::from(r"E:\img.png")),
        ]);
        app.selected = Some(2);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        // snapshot subset 内で Image は idx=1
        assert_eq!(app.selected, Some(1));
    }

    #[test]
    fn snapshot_clears_selected_when_selected_not_in_snapshot() {
        // 元 selected が SearchContainer (snapshot 対象外) → 新 selected は None。
        let mut app = test_app_with_items(vec![
            GridItem::Folder(PathBuf::from(r"E:\folder")),
            GridItem::SearchContainer {
                path: PathBuf::from(r"E:\hits"),
                kind: crate::grid_item::SearchContainerKind::Folder,
                hit_count: 1,
                representative: None,
            },
        ]);
        app.selected = Some(1); // SearchContainer
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert_eq!(app.selected, None);
        // scroll_to_selected は new_selected が None なので立たない
        assert!(!app.grid_scroll.reveal_requested());
    }

    #[test]
    fn toggle_alternates_state() {
        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\a.png"))]);
        app.toggle_snapshot(SnapshotSourceLabel::Mixed);
        assert!(app.is_snapshot_active());
        app.toggle_snapshot(SnapshotSourceLabel::Mixed);
        assert!(!app.is_snapshot_active());
    }

    #[test]
    fn generation_id_advances_per_activate() {
        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\a.png"))]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let gen1 = app.snapshot.as_ref().unwrap().generation_id;
        app.deactivate_snapshot();
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let gen2 = app.snapshot.as_ref().unwrap().generation_id;
        assert!(gen2 > gen1);
    }

    #[test]
    fn filter_change_detection() {
        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\a.png"))]);
        app.settings.rating_filter = [true, false, false, false, false, true]; // ★5 + 未評価
        app.activate_snapshot(SnapshotSourceLabel::RatingFilter {
            active_levels: vec![5],
        });
        assert!(!app.snapshot_filter_changed_since_capture());

        // filter を変えた
        app.settings.rating_filter = [true; 6];
        assert!(app.snapshot_filter_changed_since_capture());
    }

    #[test]
    fn owner_entry_exact_match_for_image() {
        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\a.png")),
            GridItem::Image(PathBuf::from(r"E:\b.png")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert_eq!(app.snapshot_owner_entry(Path::new(r"E:\a.png")), Some(0));
        assert_eq!(app.snapshot_owner_entry(Path::new(r"E:\b.png")), Some(1));
        // case-only 差 (Windows) でも owner 解決できる
        assert_eq!(app.snapshot_owner_entry(Path::new(r"e:\A.PNG")), Some(0));
    }

    #[test]
    fn owner_entry_container_exact_match_for_pdf_page() {
        let book = PathBuf::from(r"E:\book.pdf");
        let mut app = test_app_with_items(vec![GridItem::PdfFile(book.clone())]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        app.items = vec![GridItem::PdfPage {
            pdf_path: book,
            page_num: 3,
            content_type: None,
        }];
        app.fullscreen_idx = Some(0);
        let path = app.snapshot_current_fullscreen_path().unwrap();
        assert_eq!(path, PathBuf::from(r"E:\book.pdf/p:3"));
        assert_eq!(app.snapshot_owner_entry(&path), Some(0));
    }

    #[test]
    fn owner_entry_container_exact_match_for_zip_image() {
        let mut app = test_app_with_items(vec![GridItem::ZipFile(PathBuf::from(r"E:\book.zip"))]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert_eq!(
            app.snapshot_owner_entry(Path::new(r"E:\book.zip/sub/img.png")),
            Some(0)
        );
    }

    #[test]
    fn owner_entry_container_exact_match_for_unc_pdf_page() {
        for book in [
            r"\\server\share\dir\book.pdf",
            r"\\?\UNC\server\share\dir\book.pdf",
        ] {
            let mut app = test_app_with_items(vec![GridItem::PdfFile(PathBuf::from(book))]);
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            for page in [
                r"\\server\share\dir\book.pdf/p:3",
                r"\\?\UNC\server\share\dir\book.pdf/p:3",
            ] {
                assert_eq!(app.snapshot_owner_entry(Path::new(page)), Some(0));
            }
        }
    }

    #[test]
    fn owner_entry_container_exact_match_for_extended_drive_pdf_page() {
        for book in [r"C:\book.pdf", r"\\?\C:\book.pdf"] {
            let mut app = test_app_with_items(vec![GridItem::PdfFile(PathBuf::from(book))]);
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            for page in [r"C:\book.pdf/p:3", r"\\?\C:\book.pdf/p:3"] {
                assert_eq!(app.snapshot_owner_entry(Path::new(page)), Some(0));
            }
        }
    }

    #[test]
    fn owner_entry_container_exact_match_for_epub_page() {
        let mut app = test_app_with_items(vec![GridItem::PdfFile(PathBuf::from(r"E:\book.epub"))]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert_eq!(
            app.snapshot_owner_entry(Path::new(r"E:\book.epub/p:3")),
            Some(0)
        );
    }

    #[test]
    fn owner_entry_container_exact_match_precedes_parent_folder() {
        let mut app = test_app_with_items(vec![
            GridItem::Folder(PathBuf::from(r"E:\folderA")),
            GridItem::PdfFile(PathBuf::from(r"E:\folderA\book.pdf")),
            GridItem::ZipFile(PathBuf::from(r"E:\folderA\book.zip")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert_eq!(
            app.snapshot_owner_entry(Path::new(r"E:\folderA\book.pdf/p:3")),
            Some(1)
        );
        assert_eq!(
            app.snapshot_owner_entry(Path::new(r"E:\folderA\book.zip/sub/img.png")),
            Some(2)
        );
    }

    #[test]
    fn owner_entry_direct_rar_page_uses_deeper_archive_before_parent_folder() {
        let mut app = setup_app_for_test();
        let parent = app.tmp.path().join("shelf");
        let rar = parent.join("book.rar");
        app.items = vec![
            GridItem::Folder(parent),
            GridItem::ConvertibleArchive {
                path: rar.clone(),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
        ];
        app.visible_indices = vec![0, 1];
        app.thumbnails = vec![ThumbnailState::Pending; 2];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        app.items = vec![GridItem::ZipImage {
            zip_path: rar,
            entry_name: "sub/page.png".into(),
        }];
        app.fullscreen_idx = Some(0);
        let page = app.snapshot_current_fullscreen_path().unwrap();
        assert!(crate::snapshot::split_archive_path(&page).is_none());
        assert_eq!(app.snapshot_owner_entry(&page), Some(1));
    }

    #[test]
    fn owner_entry_nested_folder_prefers_deepest_normalized_fs_key() {
        let mut app = setup_app_for_test();
        let parent = app.tmp.path().join("shelf");
        let child = parent.join("child");
        let deepest = child.join("deepest");
        // Put the middle ancestor last: neither first nor last match is sufficient.
        app.items = vec![
            GridItem::Folder(parent),
            GridItem::Folder(deepest.clone()),
            GridItem::Folder(child.clone()),
        ];
        app.visible_indices = vec![0, 1, 2];
        app.thumbnails = vec![ThumbnailState::Pending; 3];
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert_eq!(app.snapshot_owner_entry(&child.join("page.png")), Some(2));
        assert_eq!(app.snapshot_owner_entry(&deepest.join("page.png")), Some(1));
        assert_eq!(
            app.snapshot_owner_entry(&deepest.join("book.zip/sub/page.png")),
            Some(1)
        );
    }

    #[test]
    fn owner_entry_container_exact_match_rejects_non_book_kind() {
        for item in [
            GridItem::Folder(PathBuf::from(r"E:\x.zip")),
            GridItem::Image(PathBuf::from(r"E:\x.zip")),
        ] {
            let mut app = test_app_with_items(vec![item]);
            app.activate_snapshot(SnapshotSourceLabel::Mixed);
            assert_eq!(
                app.snapshot_owner_entry(Path::new(r"E:\x.zip/sub/img.png")),
                None
            );
        }
    }

    #[test]
    fn owner_entry_container_sibling_false_positive_blocked() {
        let mut app = test_app_with_items(vec![
            GridItem::PdfFile(PathBuf::from(r"E:\book.pdf")),
            GridItem::ZipFile(PathBuf::from(r"E:\book.zip")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        for path in [
            r"E:\book.pdf2\img.png",
            r"E:\book.pdfx/p:1",
            r"E:\book.zip2\img.png",
            r"E:\book.zipx/sub/img.png",
        ] {
            assert_eq!(app.snapshot_owner_entry(Path::new(path)), None);
        }
    }

    #[test]
    fn owner_entry_exact_page_or_image_precedes_container_match() {
        let mut app = test_app_with_items(vec![
            GridItem::PdfFile(PathBuf::from(r"E:\book.pdf")),
            GridItem::PdfPage {
                pdf_path: PathBuf::from(r"E:\book.pdf"),
                page_num: 3,
                content_type: None,
            },
            GridItem::ZipFile(PathBuf::from(r"E:\book.zip")),
            GridItem::ZipImage {
                zip_path: PathBuf::from(r"E:\book.zip"),
                entry_name: "sub/img.png".into(),
            },
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert_eq!(
            app.snapshot_owner_entry(Path::new(r"E:\book.pdf/p:3")),
            Some(1)
        );
        assert_eq!(
            app.snapshot_owner_entry(Path::new(r"E:\book.zip/sub/img.png")),
            Some(3)
        );
    }

    #[test]
    fn owner_entry_prefix_match_for_folder_inner_book() {
        let mut app = test_app_with_items(vec![GridItem::Folder(PathBuf::from(r"E:\folderA"))]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        for path in [
            r"E:\folderA\book.pdf/p:3",
            r"E:\folderA\book.zip/sub/img.png",
        ] {
            assert_eq!(app.snapshot_owner_entry(Path::new(path)), Some(0));
        }
    }

    /// snapshot_navigate が使う計算だけを駆動し、実際の open/scan は起動しない。
    fn assert_snapshot_navigation_from_book_inner(book: GridItem, page: GridItem) {
        let mut app = test_app_with_items(vec![
            GridItem::Folder(PathBuf::from(r"E:\folderA")),
            book,
            GridItem::Image(PathBuf::from(r"E:\imageC.png")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        app.items = vec![page];
        app.fullscreen_idx = Some(0);
        // Ctrl+↑↓: 本 B の前後の A / C へ移る。
        assert_eq!(app.snapshot_next_fullscreen_entry(false, false), Some(0));
        assert_eq!(app.snapshot_next_fullscreen_entry(true, false), Some(2));
        // Ctrl+PageUp/Down: Folder A は skip し、後方には leaf がない。
        assert_eq!(app.snapshot_next_fullscreen_entry(false, true), None);
        assert_eq!(app.snapshot_next_fullscreen_entry(true, true), Some(2));
    }

    #[test]
    fn snapshot_navigate_from_pdf_page_selects_adjacent_entries() {
        let book = PathBuf::from(r"E:\bookB.pdf");
        assert_snapshot_navigation_from_book_inner(
            GridItem::PdfFile(book.clone()),
            GridItem::PdfPage {
                pdf_path: book,
                page_num: 3,
                content_type: None,
            },
        );
    }

    #[test]
    fn snapshot_navigate_from_zip_image_selects_adjacent_entries() {
        let book = PathBuf::from(r"E:\bookB.zip");
        assert_snapshot_navigation_from_book_inner(
            GridItem::ZipFile(book.clone()),
            GridItem::ZipImage {
                zip_path: book,
                entry_name: "sub/img.png".into(),
            },
        );
    }

    #[test]
    fn owner_entry_prefix_match_for_folder_inner_image() {
        let mut app = test_app_with_items(vec![
            GridItem::Folder(PathBuf::from(r"E:\folderA")),
            GridItem::Folder(PathBuf::from(r"E:\folderB")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        // folderA 内の image は owner_entry 0
        assert_eq!(
            app.snapshot_owner_entry(Path::new(r"E:\folderA\sub\image.png")),
            Some(0)
        );
        // folderB 内
        assert_eq!(
            app.snapshot_owner_entry(Path::new(r"E:\folderB\other.png")),
            Some(1)
        );
        // 完全に範囲外
        assert_eq!(
            app.snapshot_owner_entry(Path::new(r"E:\folderC\image.png")),
            None
        );
    }

    #[test]
    fn owner_entry_sibling_false_positive_blocked() {
        // P1-1 重要観点: `E:\folder` は `E:\folderXX\image.png` を own しない
        let mut app = test_app_with_items(vec![GridItem::Folder(PathBuf::from(r"E:\folder"))]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert_eq!(
            app.snapshot_owner_entry(Path::new(r"E:\folderXX\image.png")),
            None
        );
    }

    #[test]
    fn owner_entry_returns_none_when_inactive() {
        let app = setup_app_for_test();
        assert_eq!(app.snapshot_owner_entry(Path::new(r"E:\a.png")), None);
    }

    #[test]
    fn button_disabled_when_inactive_and_clean() {
        // 何も検索していない通常状態では enabled
        let app = setup_app_for_test();
        assert!(app.snapshot_button_disabled_reason().is_none());
    }

    #[test]
    fn infer_source_label_defaults_to_mixed_for_default_state() {
        let app = setup_app_for_test();
        // Default state: rating_filter=[true; 6] (= 全部許可) なので Mixed
        let label = app.infer_snapshot_source_label();
        assert_eq!(label, SnapshotSourceLabel::Mixed);
    }

    #[test]
    fn infer_source_label_returns_rating_filter_when_filtering() {
        let mut app = setup_app_for_test();
        // ★5 + 未評価 のみ
        app.settings.rating_filter = [true, false, false, false, false, true];
        let label = app.infer_snapshot_source_label();
        assert_eq!(
            label,
            SnapshotSourceLabel::RatingFilter {
                active_levels: vec![0, 5],
            }
        );
    }

    #[test]
    fn snapshot_path_suffix_includes_count_and_filter_change_marker() {
        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\a.png"))]);
        assert!(app.snapshot_path_suffix().is_none());
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        let suffix = app.snapshot_path_suffix().unwrap();
        assert!(suffix.contains("スナップショット中"));
        assert!(suffix.contains("1件"));
        assert!(!suffix.contains("filter 変更後"));

        // filter を変えると marker が付く
        app.settings.rating_filter = [false; 6];
        let suffix2 = app.snapshot_path_suffix().unwrap();
        assert!(suffix2.contains("filter 変更後"));
    }

    // ─── nav resolver tests (§4.6 P1-3 解決) ──────────

    #[test]
    fn next_arrow_entry_forward_steps_through_all_kinds() {
        // [Image, Folder, Video] の混合 entry を Ctrl+↑↓ で全部巡回
        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\a.png")),
            GridItem::Folder(PathBuf::from(r"E:\folder")),
            GridItem::Video(PathBuf::from(r"E:\b.mp4")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        // current=None で先頭、forward → 0 → 1 → 2 → None
        assert_eq!(app.snapshot_next_arrow_entry(None, true), Some(0));
        assert_eq!(app.snapshot_next_arrow_entry(Some(0), true), Some(1));
        assert_eq!(app.snapshot_next_arrow_entry(Some(1), true), Some(2));
        assert_eq!(app.snapshot_next_arrow_entry(Some(2), true), None);
    }

    #[test]
    fn next_arrow_entry_backward_steps_through_all_kinds() {
        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\a.png")),
            GridItem::Folder(PathBuf::from(r"E:\folder")),
            GridItem::Video(PathBuf::from(r"E:\b.mp4")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        // current=None で末尾、backward → 2 → 1 → 0 → None
        assert_eq!(app.snapshot_next_arrow_entry(None, false), Some(2));
        assert_eq!(app.snapshot_next_arrow_entry(Some(2), false), Some(1));
        assert_eq!(app.snapshot_next_arrow_entry(Some(1), false), Some(0));
        assert_eq!(app.snapshot_next_arrow_entry(Some(0), false), None);
    }

    #[test]
    fn next_playable_entry_skips_folder_entries() {
        // Ctrl+PageUp/Down は image-like のみ巡回 (Folder/Zip/Pdf skip)
        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\a.png")),
            GridItem::Folder(PathBuf::from(r"E:\folder")), // skip 対象
            GridItem::ZipFile(PathBuf::from(r"E:\b.zip")), // skip 対象
            GridItem::Video(PathBuf::from(r"E:\c.mp4")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert_eq!(app.snapshot_next_playable_entry(None, true), Some(0));
        // 0 (Image) → next playable は 3 (Video)、1 (Folder) と 2 (ZipFile) は skip
        assert_eq!(app.snapshot_next_playable_entry(Some(0), true), Some(3));
        assert_eq!(app.snapshot_next_playable_entry(Some(3), true), None);
    }

    #[test]
    fn next_playable_entry_all_folders_returns_none() {
        // 全部 Folder の snapshot だと playable が無い
        let mut app = test_app_with_items(vec![
            GridItem::Folder(PathBuf::from(r"E:\a")),
            GridItem::Folder(PathBuf::from(r"E:\b")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        assert_eq!(app.snapshot_next_playable_entry(None, true), None);
        assert_eq!(app.snapshot_next_playable_entry(Some(0), true), None);
    }

    #[test]
    fn next_arrow_entry_inactive_returns_none() {
        let app = setup_app_for_test();
        assert_eq!(app.snapshot_next_arrow_entry(None, true), None);
        assert_eq!(app.snapshot_next_playable_entry(None, true), None);
    }

    // ─── Codex 5th review P3: 回帰テスト追加 ────────────

    /// Ctrl+G 検索 view から ★固定すると `pre_snapshot_search_origin` が
    /// `global_search.saved_folder` から capture されることを保証する回帰テスト
    /// (Codex 4th review で deactivate 時に検索表示が残るバグの根本対策)。
    #[test]
    fn activate_with_global_search_captures_pre_snapshot_origin() {
        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\a.png"))]);
        // Ctrl+G が active + saved_folder を持っている状態を模擬
        app.global_search.active = true;
        app.global_search.saved_folder = Some(PathBuf::from(r"E:\original_folder"));
        app.activate_snapshot(SnapshotSourceLabel::GlobalSearch {
            query: "klee".into(),
        });
        let snap = app.snapshot.as_ref().expect("snapshot active");
        assert_eq!(
            snap.pre_snapshot_search_origin,
            Some(PathBuf::from(r"E:\original_folder")),
            "Ctrl+G の saved_folder が pre_snapshot_search_origin に capture される"
        );
        // 検索 mode は consume 済み (= scope mutual exclusion)
        assert!(!app.global_search.active);
    }

    /// Ctrl+S 検索 view から ★固定すると `pre_snapshot_search_origin` が
    /// `favsearch.saved_folder` から capture されることを保証する。
    #[test]
    fn activate_with_favsearch_captures_pre_snapshot_origin() {
        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\a.png"))]);
        app.favsearch.active = true;
        app.favsearch.saved_folder = Some(PathBuf::from(r"E:\fav_origin"));
        app.activate_snapshot(SnapshotSourceLabel::FavSearch {
            query: "sun".into(),
        });
        let snap = app.snapshot.as_ref().expect("snapshot active");
        assert_eq!(
            snap.pre_snapshot_search_origin,
            Some(PathBuf::from(r"E:\fav_origin")),
            "Ctrl+S の saved_folder が pre_snapshot_search_origin に capture される"
        );
        assert!(!app.favsearch.active);
    }

    /// 通常 folder (= 検索 view ではない) から ★固定した場合、
    /// `pre_snapshot_search_origin` は None になる (= deactivate で saved_items
    /// 復元 path に入る、検索戻り先 load_folder は走らない)。
    #[test]
    fn activate_from_normal_folder_has_no_pre_snapshot_search_origin() {
        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\a.png"))]);
        // 検索系すべて inactive
        assert!(!app.global_search.active);
        assert!(!app.favsearch.active);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        let snap = app.snapshot.as_ref().expect("snapshot active");
        assert!(
            snap.pre_snapshot_search_origin.is_none(),
            "通常 folder からの ★固定では pre_snapshot_search_origin は None"
        );
    }

    /// Codex 6th P3 回帰テスト: 検索 view 由来 snapshot を **child folder 内で** 解除した
    /// 場合は、検索前 folder に飛ばず「解除直前のフォルダ維持」(= 既存仕様) を守る。
    ///
    /// シナリオ:
    /// - Ctrl+G で ★固定 (= pre_snapshot_search_origin Some)
    /// - snapshot 内 child folder X に入る (= current_folder が origin と不一致)
    /// - 解除 → child folder X のままで居る (= restore_to に飛ばない)
    #[test]
    fn deactivate_in_child_folder_keeps_current_when_pre_origin_some() {
        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\a.png"))]);
        app.global_search.active = true;
        app.global_search.saved_folder = Some(PathBuf::from(r"E:\before_search"));
        app.activate_snapshot(SnapshotSourceLabel::GlobalSearch {
            query: "test".into(),
        });
        // snapshot 中、child folder の中に navigate した状態を模擬 (= current_folder 変更)
        let child_folder = PathBuf::from(r"E:\drilled\container\subfolder");
        app.current_folder = Some(child_folder.clone());
        // 解除: at_origin = false なので pre_snapshot_search_origin Some でも load_folder
        // しない (= 既存「解除直前のフォルダ維持」path に落ちる)
        app.deactivate_snapshot();
        // current_folder は child folder のまま (= restore_to に飛んでいない)
        assert_eq!(
            app.current_folder,
            Some(child_folder),
            "child folder 内での解除では current_folder を維持 (= P2-1 fix)"
        );
        // suppress_nav_record_for_search_restore は立っていない (= load_folder してない)
        assert!(!app.suppress_nav_record_for_search_restore);
    }

    /// Codex 6th P3 回帰テスト: 検索 view 由来 snapshot を **origin で** 解除すると
    /// load_folder(restore_to) が呼ばれる (= current_folder が restore_to に向かう)。
    /// 同経路で suppress_nav_record_for_search_restore も立てられるが、load_folder 内で
    /// `mem::take` 消費されるので、観測可能な指標 (= snapshot None + current_folder 変化) で
    /// verify する。
    #[test]
    fn deactivate_at_origin_with_pre_search_origin_takes_restore_path() {
        let temp = tempfile::TempDir::new().unwrap();
        let origin = temp.path().join("drilled").join("container");
        let before_search = temp.path().join("before_search");
        std::fs::create_dir_all(&origin).unwrap();
        std::fs::create_dir_all(&before_search).unwrap();
        let mut app = test_app_with_items(vec![GridItem::Image(origin.join("a.png"))]);
        app.current_folder = Some(origin.clone());
        app.global_search.active = true;
        app.global_search.saved_folder = Some(before_search.clone());
        app.activate_snapshot(SnapshotSourceLabel::GlobalSearch {
            query: "test".into(),
        });
        // current_folder は origin のまま (= drilled view で固定したケース)
        assert_eq!(app.current_folder, Some(origin));
        let before_cf = app.current_folder.clone();
        // 解除: at_origin = true + pre_search_origin Some → load_folder(restore_to)
        app.deactivate_snapshot();
        // 重要な不変条件: snapshot は解除された
        assert!(app.snapshot.is_none());
        // current_folder は実在する restore_to の load 成功後に更新される。
        assert_eq!(
            app.current_folder, before_cf,
            "restore prepare keeps the source mounted"
        );
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_some()
        );
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while app
            .top_level_grid_view
            .history_navigation_transition()
            .is_some()
            || app.sidecar_restore_active()
        {
            app.poll_collection_history_transition(&ctx);
            app.poll_sidecar_restore(&ctx);
            assert!(
                std::time::Instant::now() < deadline,
                "typed snapshot return did not finish"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let after_cf = app.current_folder.clone();
        assert_ne!(after_cf, before_cf);
        assert_eq!(after_cf, Some(before_search));
    }

    /// snapshot_open_entry が現在 items 内に同 path の image leaf を直接 fullscreen で
    /// 開けることを保証する (= 同 folder 内 leaf navigation の最短経路)。
    /// Codex 4th P2 fix の前提となる「items hit時は load_folder せず直接 open」を verify。
    #[test]
    fn snapshot_open_entry_image_leaf_in_current_items_opens_directly() {
        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\test\a.png")),
            GridItem::Image(PathBuf::from(r"E:\test\b.png")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        // entry idx 1 (= b.png) を open する → items[1] が既にあるので open_fullscreen 直接呼び
        let result = app.snapshot_open_entry(
            1,
            /*resume_slideshow=*/ false,
            crate::app::HistoryTrigger::UserChosen,
        );
        app.finish_snapshot_entry_scan_for_test();
        assert!(result, "items 内 leaf の直接 open は true 返す");
        // fullscreen_idx は items の idx 経由で設定される
        assert_eq!(app.fullscreen_idx, Some(1));
    }

    /// `pre_snapshot_search_origin` の **active flag としての使用** = synthetic 判定では
    /// なく Some/None で deactivate path を分岐 (= 021c54fe の修正対象)。
    /// drilled view (= origin が drill container の実 path) でも検索 view 由来なら
    /// 戻り先 load_folder path に入ることを保証する設計上の不変条件テスト。
    #[test]
    fn pre_snapshot_search_origin_works_for_drilled_view_not_synthetic() {
        // drilled view を模擬: current_folder = drill container 実 path、
        // global_search.active=true + saved_folder=Some
        let mut app = test_app_with_items(vec![GridItem::Image(PathBuf::from(r"E:\a.png"))]);
        app.current_folder = Some(PathBuf::from(r"E:\drilled\container")); // 実 path
        app.global_search.active = true;
        app.global_search.saved_folder = Some(PathBuf::from(r"E:\before_search"));
        app.activate_snapshot(SnapshotSourceLabel::GlobalSearch {
            query: "test".into(),
        });
        let snap = app.snapshot.as_ref().expect("snapshot active");
        // origin は drill container 実 path (= 合成 path ではない)
        assert_eq!(snap.origin, PathBuf::from(r"E:\drilled\container"));
        // しかし pre_snapshot_search_origin は Some なので、deactivate 時に
        // synthetic 判定でなく Some/None 判定で 戻り先 load_folder path に入る
        assert_eq!(
            snap.pre_snapshot_search_origin,
            Some(PathBuf::from(r"E:\before_search"))
        );
    }

    /// Codex P2 (deferred target 解決): `resolve_snapshot_target_idx` が各 leaf 種別の
    /// target を現在 items から正しく idx 解決する。これが snapshot_load_and_open の同期
    /// open 経路と poll_zip/pdf_enumerate の deferred reopen 経路の両方の核。
    #[test]
    fn resolve_snapshot_target_idx_matches_each_leaf_kind() {
        use crate::snapshot::SnapshotTarget;
        let app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\test\a.png")),
            GridItem::PdfPage {
                pdf_path: PathBuf::from(r"E:\test\doc.pdf"),
                page_num: 3,
                content_type: None,
            },
            GridItem::ZipImage {
                zip_path: PathBuf::from(r"E:\test\arc.zip"),
                entry_name: "sub/img.png".into(),
            },
        ]);

        // Fs (画像) target → idx 0
        assert_eq!(
            app.resolve_snapshot_target_idx(&SnapshotTarget::Fs(PathBuf::from(r"E:\test\a.png"))),
            Some(0)
        );
        // PdfPage target → idx 1 (path + page_num 一致)
        assert_eq!(
            app.resolve_snapshot_target_idx(&SnapshotTarget::PdfPage {
                pdf_path: PathBuf::from(r"E:\test\doc.pdf"),
                page_num: 3,
            }),
            Some(1)
        );
        // ZipImage target → idx 2 (zip_path + entry_name 一致)
        assert_eq!(
            app.resolve_snapshot_target_idx(&SnapshotTarget::ZipImage {
                zip_path: PathBuf::from(r"E:\test\arc.zip"),
                entry_name: "sub/img.png".into(),
            }),
            Some(2)
        );
        // Similar-result identity is case-folded; exact lookup misses but canonical fallback lands
        // on the enumerated entry without doing filesystem work on the UI thread.
        assert_eq!(
            app.resolve_snapshot_target_idx(&SnapshotTarget::ZipImage {
                zip_path: PathBuf::from(r"e:\TEST\ARC.ZIP"),
                entry_name: "SUB/IMG.PNG".into(),
            }),
            Some(2)
        );
        // 別ページ番号は不一致 → None
        assert_eq!(
            app.resolve_snapshot_target_idx(&SnapshotTarget::PdfPage {
                pdf_path: PathBuf::from(r"E:\test\doc.pdf"),
                page_num: 99,
            }),
            None
        );
        // items に無い path → None
        assert_eq!(
            app.resolve_snapshot_target_idx(&SnapshotTarget::Fs(PathBuf::from(r"E:\test\zzz.png"))),
            None
        );
        // ConvertibleArchive は leaf でない → 常に None
        assert_eq!(
            app.resolve_snapshot_target_idx(&SnapshotTarget::ConvertibleArchive {
                path: PathBuf::from(r"E:\test\arc.7z"),
                format: crate::archive_converter::ArchiveFormat::SevenZ,
            }),
            None
        );
    }

    /// Codex follow-up: snapshot list 内 leaf 間の Ctrl+↑↓ (= 直接 open、reload 無し) の後、
    /// nav lock が解除されること。直接 open は items_generation を進めないので、解除しないと
    /// `poll_fs_nav_lock` の gen-check に到達せず lock が残り、次の Ctrl+↑↓ が永久 block される
    /// (= 末尾経路と同じ理由だが成功経路で漏れていた)。
    #[test]
    fn snapshot_direct_open_nav_releases_fs_nav_lock() {
        let ctx = egui::Context::default();
        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\test\a.png")),
            GridItem::Image(PathBuf::from(r"E:\test\b.png")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        // a を fullscreen で開く (= 現 items 内なので直接 open)。
        assert!(app.snapshot_open_entry(
            0,
            /*resume_slideshow=*/ false,
            crate::app::HistoryTrigger::UserChosen,
        ));
        app.finish_snapshot_entry_scan_for_test();
        assert_eq!(app.fullscreen_idx, Some(0));
        // Ctrl+↑↓ 入口の capture_fs_nav_holdover が lock を立てた状態を再現。
        app.capture_fs_nav_holdover(0);
        assert!(app.fs_nav_is_locked(), "ナビ直前は lock が立つ");
        let gen_before = app.items_generation;

        // 次の leaf (b) へ snapshot_navigate (= 直接 open、reload 無し)。
        let moved = app.snapshot_navigate(
            &ctx,
            /*forward=*/ true,
            false,
            false,
            crate::app::HistoryTrigger::UserChosen,
        );
        app.finish_snapshot_entry_scan_for_test();

        assert!(moved, "次の leaf へ移動する");
        assert_eq!(app.fullscreen_idx, Some(1), "b に移動");
        assert_eq!(
            app.items_generation, gen_before,
            "直接 open は items_generation を進めない (= reload していない)"
        );
        assert!(
            !app.fs_nav_is_locked(),
            "直接 open 後は nav lock が解除され、次の Ctrl+↑↓ が block されない"
        );
    }

    #[cfg(windows)]
    #[test]
    fn snapshot_rejected_archive_keeps_scan_and_accepted_leaf_cancels_it() {
        use crate::app::playback_preparation::PlaybackPreparation;
        use crate::archive_converter::ArchiveFormat;
        use std::sync::atomic::{AtomicBool, Ordering};

        let ctx = egui::Context::default();
        let old_path = PathBuf::from(r"E:\test\playing.mp4");
        let next_path = PathBuf::from(r"E:\test\next.mp4");
        let archive_path = PathBuf::from(r"E:\test\missing.7z");
        let mut app = test_app_with_items(vec![
            GridItem::Video(old_path.clone()),
            GridItem::ConvertibleArchive {
                path: archive_path,
                format: ArchiveFormat::SevenZ,
            },
            GridItem::Video(next_path),
        ]);
        app.settings.archive_file_handling = crate::settings::ArchiveFileHandling::Ignore;
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        app.fullscreen_idx = Some(0);
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(old_path.clone());
        player.set_opened_audio_stream_for_test(1, 0);
        app.fs_cache.insert(
            0,
            crate::app::FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        let cancelled = std::sync::Arc::new(AtomicBool::new(false));
        app.playback_preparation = Some(PlaybackPreparation {
            owner_context_id: app.projected_viewer_context_id(),
            fs_idx: 0,
            file_path: old_path,
            stream_index: 1,
            resume_owed: false,
            step: prep::PreparationStep::Normalize(prep::NormalizeScan {
                cancel: cancelled.clone(),
                progress: std::sync::Arc::new(
                    crate::video::normalize_scanner::NormalizeScanProgress::default(),
                ),
                rx: std::sync::mpsc::channel().1,
                target_lufs_milli: -14_000,
                provisional_result: None,
                _join: Some(std::thread::spawn(|| {})),
            }),
        });

        assert!(!app.snapshot_navigate(
            &ctx,
            true,
            false,
            false,
            crate::app::HistoryTrigger::UserChosen,
        ));
        app.finish_snapshot_entry_scan_for_test();
        assert!(
            app.playback_preparation.is_some(),
            "開けない項目では scan を続ける"
        );
        assert!(!cancelled.load(Ordering::Acquire));

        // The next accepted direct leaf uses the same snapshot owner path.
        app.snapshot.as_mut().unwrap().items.remove(1);
        assert!(app.snapshot_navigate(
            &ctx,
            true,
            false,
            false,
            crate::app::HistoryTrigger::UserChosen,
        ));
        app.finish_snapshot_entry_scan_for_test();
        assert!(cancelled.load(Ordering::Acquire));
        assert!(app.playback_preparation.is_none());
        assert_eq!(app.fullscreen_idx, Some(2));
    }

    #[test]
    fn snapshot_epub_page_list_navigates_from_current_page() {
        let ctx = egui::Context::default();
        let book = PathBuf::from(r"E:\test\book.epub");
        let mut app = test_app_with_items(
            (0..3)
                .map(|page_num| GridItem::PdfPage {
                    pdf_path: book.clone(),
                    page_num,
                    content_type: None,
                })
                .collect(),
        );
        app.current_folder = Some(book);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        assert!(app.snapshot_open_entry(1, false, crate::app::HistoryTrigger::UserChosen,));
        app.finish_snapshot_entry_scan_for_test();
        assert_eq!(
            app.snapshot_owner_entry(&app.snapshot_current_fullscreen_path().unwrap()),
            Some(1)
        );
        assert!(app.snapshot_navigate(
            &ctx,
            true,
            false,
            false,
            crate::app::HistoryTrigger::UserChosen,
        ));
        app.finish_snapshot_entry_scan_for_test();
        assert_eq!(app.fullscreen_idx, Some(2));
        assert_eq!(
            app.snapshot_owner_entry(&app.snapshot_current_fullscreen_path().unwrap()),
            Some(2)
        );
    }

    #[test]
    fn snapshot_pdf_pages_inside_epub_named_folder_keep_their_owner() {
        let ctx = egui::Context::default();
        let book = PathBuf::from(r"E:\test\shelf.epub\book.pdf");
        let mut app = test_app_with_items(
            (0..3)
                .map(|page_num| GridItem::PdfPage {
                    pdf_path: book.clone(),
                    page_num,
                    content_type: None,
                })
                .collect(),
        );
        app.current_folder = Some(book);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        assert!(app.snapshot_open_entry(1, false, crate::app::HistoryTrigger::UserChosen));
        app.finish_snapshot_entry_scan_for_test();
        assert_eq!(
            app.snapshot_owner_entry(&app.snapshot_current_fullscreen_path().unwrap()),
            Some(1),
        );
        assert!(app.snapshot_navigate(
            &ctx,
            true,
            false,
            false,
            crate::app::HistoryTrigger::UserChosen,
        ));
        app.finish_snapshot_entry_scan_for_test();
        assert_eq!(app.fullscreen_idx, Some(2));
    }

    /// Codex follow-up (スライドショー経路): snapshot スライドショーの直接 leaf 送りでも
    /// nav lock が解除されること。`snapshot_advance_for_slideshow` も fullscreen から holdover
    /// を取って呼ばれるので、手動 Ctrl+↑↓ と同じ wrapper で release する。
    #[test]
    fn snapshot_slideshow_direct_advance_releases_fs_nav_lock() {
        let mut app = test_app_with_items(vec![
            GridItem::Image(PathBuf::from(r"E:\test\a.png")),
            GridItem::Image(PathBuf::from(r"E:\test\b.png")),
        ]);
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        assert!(app.snapshot_open_entry(
            0,
            /*resume_slideshow=*/ true,
            crate::app::HistoryTrigger::UserChosen,
        ));
        app.finish_snapshot_entry_scan_for_test();
        assert_eq!(app.fullscreen_idx, Some(0));
        app.capture_fs_nav_holdover(0);
        assert!(app.fs_nav_is_locked());
        let gen_before = app.items_generation;

        let advanced =
            app.snapshot_advance_for_slideshow(&egui::Context::default(), /*forward=*/ true);
        app.finish_snapshot_entry_scan_for_test();

        assert!(advanced, "次の leaf へ自動送りする");
        assert_eq!(app.fullscreen_idx, Some(1), "b に送られる");
        assert_eq!(
            app.items_generation, gen_before,
            "直接 open は items_generation を進めない"
        );
        assert!(
            !app.fs_nav_is_locked(),
            "スライドショー直接送り後も nav lock が解除される"
        );
    }

    #[test]
    fn browser870_snapshot_child_pdf_round_trip_restores_directory_source() {
        use crate::app::SpreadPresentationSource;
        use crate::settings::{ReadingDirection, ReadingFlow, SpreadMode};
        let mut app = setup_app_for_test();
        let folder = app.tmp.path().join("browser870-snapshot");
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["01.jpg", "02.jpg"] {
            image::RgbImage::new(2, 3).save(folder.join(name)).unwrap();
        }
        app.settings.browser_view_output_dir = Some(folder.clone());
        app.settings.default_spread_mode = SpreadMode::RtlCover;
        app.settings.apply_default_spread_to_plain_folders = true;
        app.load_folder_and_finish_for_test(folder.clone());
        app.finish_page_identity_preparation_for_test();
        let source = app.spread_presentation_source.clone();
        assert_eq!(
            source,
            SpreadPresentationSource::PhysicalDirectory {
                key: folder.clone(),
                classification: crate::app::SpreadBookClassification::new(
                    app.page_order_locked_for_current_view(),
                    &app.settings,
                    app.items_generation,
                ),
            }
        );
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        drain_snapshot_identity_preparation(&mut app);
        let pdf = folder.join("child.pdf");
        app.start_loading_items(
            pdf.clone(),
            vec![GridItem::PdfPage {
                pdf_path: pdf.clone(),
                page_num: 0,
                content_type: None,
            }],
            vec![None],
            Default::default(),
            Vec::new(),
            None,
        );
        app.finish_page_identity_preparation_for_test();
        assert_eq!(
            app.spread_presentation_source,
            SpreadPresentationSource::PhysicalListing {
                key: pdf.clone(),
                classification: crate::app::SpreadBookClassification::new(
                    true,
                    &app.settings,
                    app.items_generation
                ),
            }
        );
        assert_eq!(
            app.persist_spread_presentation(
                SpreadMode::Ltr,
                ReadingFlow::Paged,
                ReadingDirection::Ltr
            )
            .unwrap(),
            crate::ui_fullscreen::SpreadPresentationPersistence::Saved
        );
        assert!(app.snapshot_return_to_list_view());
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        assert_eq!(app.spread_presentation_source, source);
        app.deactivate_snapshot();
        assert_eq!(app.spread_presentation_source, source);
        assert!(app.apply_fullscreen_spread_mode(&egui::Context::default(), 0, SpreadMode::Ltr));
        assert_eq!(app.spread_mode, SpreadMode::Ltr);
        assert_eq!(
            app.spread_db
                .as_ref()
                .unwrap()
                .get_state_with_fallback(&folder, None),
            crate::spread_db::StoredSpreadState::default()
        );
        assert_eq!(
            app.spread_db
                .as_ref()
                .unwrap()
                .get_state_with_fallback(&pdf, None)
                .mode,
            Some(SpreadMode::Ltr)
        );
        app.app.load_folder(folder);
        // A plain directory reload now admits a worker scan. Identity preparation
        // alone cannot adopt it or restore the browser directory's NON_BOOK default.
        assert!(app.direct_navigation_scan_pending());
        assert_eq!(app.spread_mode, SpreadMode::Ltr);
        app.finish_direct_navigation_scan_for_test();
        assert_eq!(app.spread_mode, SpreadMode::Single);
    }
}

#[cfg(all(test, windows))]
use crate::app::playback_preparation as prep;
