//! Resolved native key bodies; physical matching remains in native_video.
use super::*;
pub(super) struct NativeResolvedAction {
    pub(super) outcome: NativeVideoKeyOutcome,
    accepted: bool,
}
impl App {
    pub(super) fn execute_native_video_resolved_action(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        action: KeyAction,
        close_owner: &mut Option<super::super::DetachedCloseOwner>,
        hud_activity: &mut bool,
    ) -> NativeResolvedAction {
        #[cfg(test)]
        if crate::ui_fullscreen::root_key_effect_probe::admission(action) {
            return NativeResolvedAction {
                outcome: NativeVideoKeyOutcome::Action(action),
                accepted: true,
            };
        }
        let mut accepted = true;
        let resolved_action = Some(action);
        let outcome = match action {
            KeyAction::FsMinimizeWindow
            | KeyAction::FsQuitApplication
            | KeyAction::FsOpenFavoritePicker => {
                let _ = self.execute_ring_command_key_action(ctx, action);
                NativeVideoKeyOutcome::Action(action)
            }
            KeyAction::FsOpenFolderInExplorer => {
                accepted = self.execute_d2_key_action(ctx, action).is_ok();
                NativeVideoKeyOutcome::Action(action)
            }

            KeyAction::VideoRotateCw | KeyAction::VideoRotateCcw => {
                let action = resolved_action.expect("resolved video rotation");
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    action,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                NativeVideoKeyOutcome::Action(action)
            }
            KeyAction::VideoCloseFullscreen => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoCloseFullscreen,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(&result, VideoKeyActionResult::Accepted(_));
                if let VideoKeyActionResult::Accepted(action) = result {
                    *close_owner = action.detached_close_owner;
                }
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoCloseFullscreen)
            }
            KeyAction::VideoExternalPlayer => {
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    crate::ui_helpers::open_external_player(player.path());
                }
                NativeVideoKeyOutcome::Action(KeyAction::VideoExternalPlayer)
            }
            KeyAction::VideoPlayPause => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoPlayPause,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoPlayPause)
            }
            KeyAction::FsBackToList => {
                let closed = self.try_close_fullscreen_to_page_list();
                accepted = closed;
                if closed {
                    self.reveal_minimized_main_for_root_dialog(ctx);
                }
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::FsBackToList)
            }
            KeyAction::VideoSeekStart => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekStart,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStart)
            }
            KeyAction::ToggleOtherMediaPlayback => {
                self.toggle_other_media_playback(ctx);
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(action)
            }
            KeyAction::ClearVideoMediaMemory | KeyAction::ClearBookResumePositions => {
                let action = resolved_action.expect("resolved clear action");
                self.execute_saved_position_clear(action, crate::app::ActionSurface::Viewer);
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(action)
            }
            KeyAction::ToggleAlwaysOnTop => {
                self.toggle_always_on_top(ctx, crate::app::ActionSurface::Viewer);
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::ToggleAlwaysOnTop)
            }
            KeyAction::FsDisplayMirrorToggle => {
                self.toggle_display_mirror(ctx, DisplayMirrorSource::Key);
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::FsDisplayMirrorToggle)
            }
            KeyAction::FsToggleWindowMode => {
                self.toggle_video_window_mode_for_input(ctx);
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::FsToggleWindowMode)
            }
            KeyAction::FsResetView => {
                *hud_activity = false;
                accepted = self.reset_fs_view_for_input(ctx, fs_idx, true);
                NativeVideoKeyOutcome::Action(action)
            }
            KeyAction::FsPanoramaProjection => {
                if self.native_video_panorama_input_active(fs_idx)
                    && self.cycle_panorama_projection().is_some()
                {
                    self.sync_native_video_panorama_state(fs_idx);
                }
                NativeVideoKeyOutcome::Action(KeyAction::FsPanoramaProjection)
            }
            KeyAction::FsPanorama => {
                self.toggle_native_video_display_mode_for_input(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::FsPanorama)
            }
            KeyAction::VideoFrameStepBack => {
                self.step_video_frame(ctx, fs_idx, -1);
                NativeVideoKeyOutcome::Action(KeyAction::VideoFrameStepBack)
            }
            KeyAction::VideoFrameStepForward => {
                self.step_video_frame(ctx, fs_idx, 1);
                NativeVideoKeyOutcome::Action(KeyAction::VideoFrameStepForward)
            }
            KeyAction::VideoFrameJumpBackSmall
            | KeyAction::VideoFrameJumpForwardSmall
            | KeyAction::VideoFrameJumpBackMedium
            | KeyAction::VideoFrameJumpForwardMedium
            | KeyAction::VideoFrameJumpBackLarge
            | KeyAction::VideoFrameJumpForwardLarge => {
                let (direction, step) = action.video_frame_jump().expect("frame jump action");
                self.step_video_frames(ctx, fs_idx, direction, step);
                NativeVideoKeyOutcome::Action(action)
            }
            KeyAction::VideoSeekBackSmall => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekBackSmall,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackSmall)
            }
            KeyAction::VideoSeekForwardSmall => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekForwardSmall,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekForwardSmall)
            }
            KeyAction::VideoSeekBackMedium => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekBackMedium,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackMedium)
            }
            KeyAction::VideoSeekForwardMedium => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekForwardMedium,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekForwardMedium)
            }
            KeyAction::VideoSeekBackLarge => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekBackLarge,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekBackLarge)
            }
            KeyAction::VideoSeekForwardLarge => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekForwardLarge,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekForwardLarge)
            }
            KeyAction::VideoPrevFile => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoPrevFile,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoPrevFile)
            }
            KeyAction::VideoNextFile => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoNextFile,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoNextFile)
            }
            KeyAction::FsJumpFirst => {
                let display_order = self.current_reader_order().to_vec();
                let target =
                    crate::ui_helpers::boundary_navigable_idx(&self.items, &display_order, false);
                match target {
                    Some(idx) if idx != fs_idx => {
                        self.open_native_video_fullscreen_from_input(
                            ctx,
                            idx,
                            crate::app::HistoryTrigger::UserChosen,
                        );
                    }
                    _ => {
                        self.show_native_video_boundary_toast(ctx, false);
                    }
                }
                NativeVideoKeyOutcome::Action(KeyAction::FsJumpFirst)
            }
            KeyAction::FsJumpLast => {
                let display_order = self.current_reader_order().to_vec();
                let target =
                    crate::ui_helpers::boundary_navigable_idx(&self.items, &display_order, true);
                match target {
                    Some(idx) if idx != fs_idx => {
                        self.open_native_video_fullscreen_from_input(
                            ctx,
                            idx,
                            crate::app::HistoryTrigger::UserChosen,
                        );
                    }
                    _ => {
                        self.show_native_video_boundary_toast(ctx, true);
                    }
                }
                NativeVideoKeyOutcome::Action(KeyAction::FsJumpLast)
            }
            KeyAction::VideoVolumeUp => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoVolumeUp,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoVolumeUp)
            }
            KeyAction::VideoVolumeDown => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoVolumeDown,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoVolumeDown)
            }
            KeyAction::VideoAudioEffectsToggle
            | KeyAction::VideoNormalizeToggle
            | KeyAction::VideoPartVolumeToggle => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    action,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(action)
            }
            KeyAction::VideoMute => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoMute,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoMute)
            }
            KeyAction::VideoSpeedUp => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSpeedUp,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSpeedUp)
            }
            KeyAction::VideoSpeedDown => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSpeedDown,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSpeedDown)
            }
            KeyAction::VideoSpeedFineUp => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSpeedFineUp,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSpeedFineUp)
            }
            KeyAction::VideoSpeedFineDown => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSpeedFineDown,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSpeedFineDown)
            }
            KeyAction::VideoSpeedReset => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSpeedReset,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSpeedReset)
            }
            KeyAction::VideoSpeedCycle => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSpeedCycle,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSpeedCycle)
            }
            KeyAction::VideoAbRepeat => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoAbRepeat,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoAbRepeat)
            }
            KeyAction::VideoAbRepeatSetStart => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoAbRepeatSetStart,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoAbRepeatSetStart)
            }
            KeyAction::VideoAbRepeatSetEnd => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoAbRepeatSetEnd,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoAbRepeatSetEnd)
            }
            KeyAction::VideoAbRepeatClear => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoAbRepeatClear,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoAbRepeatClear)
            }
            KeyAction::VideoLoop => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoLoop,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoLoop)
            }
            KeyAction::VideoMarkerPrev => {
                self.jump_native_video_marker(fs_idx, false);
                NativeVideoKeyOutcome::Action(KeyAction::VideoMarkerPrev)
            }
            KeyAction::VideoMarkerNext => {
                self.jump_native_video_marker(fs_idx, true);
                NativeVideoKeyOutcome::Action(KeyAction::VideoMarkerNext)
            }
            KeyAction::VideoPin => {
                if !self.pin_current_native_video_frame_for_input(ctx, fs_idx) {
                    accepted = false;
                    // If tile metadata is not ready or contains no timestamps, tile-mode P is
                    // an intentional no-op; falling back to playback position would pin a
                    // different frame than the highlighted tile UI suggests.
                    *hud_activity = false;
                }
                NativeVideoKeyOutcome::Action(KeyAction::VideoPin)
            }
            KeyAction::VideoPerfOverlay => {
                self.video_perf_overlay_visible = !self.video_perf_overlay_visible;
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.set_native_perf_overlay_visible(self.video_perf_overlay_visible);
                }
                NativeVideoKeyOutcome::Action(KeyAction::VideoPerfOverlay)
            }
            KeyAction::VideoCapture => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoCapture,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoCapture)
            }
            KeyAction::VideoAddToActiveBook => {
                self.add_current_video_frame_to_active_book(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoAddToActiveBook)
            }
            KeyAction::VideoAddToCollectionTarget => {
                self.add_media_shortcut_to_collection_target(fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoAddToCollectionTarget)
            }
            KeyAction::VideoCompareToggle
            | KeyAction::VideoCompareCycle
            | KeyAction::VideoCompareWipe
            | KeyAction::VideoCompareDiff => {
                *hud_activity = false;
                NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::ComparisonUnsupported)
            }
            KeyAction::VideoAnime4kRemeasure => {
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                    player.set_native_anime4k_state(
                        self.settings.video_anime4k_budget,
                        crate::video::native_presenter::NativeVideoAnime4kStatus::Measuring {
                            completed: 0,
                            total: crate::video::anime4k_policy::VIDEO_ANIME4K_MEASUREMENT_TOTAL,
                        },
                    );
                    player.start_native_anime4k_measurement();
                }
                NativeVideoKeyOutcome::Action(KeyAction::VideoAnime4kRemeasure)
            }
            KeyAction::VideoScaleFilterNext => {
                let filter = self.settings.video_scale_filter.next();
                accepted = self.request_native_video_scale_settings(
                    fs_idx,
                    filter,
                    self.settings.video_downscale_smoothing_percent,
                    crate::video::VideoScaleChangeOrigin::Key,
                );
                NativeVideoKeyOutcome::Action(KeyAction::VideoScaleFilterNext)
            }
            KeyAction::VideoTileMode => {
                let screen = self.video_tile_layout_size(fs_idx, ctx);
                self.toggle_video_tile_mode(fs_idx, screen);
                self.sync_native_video_tile_overlay(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoTileMode)
            }
            KeyAction::VideoSeekStripCycle => {
                accepted =
                    self.apply_video_seek_strip_action(fs_idx, KeyAction::VideoSeekStripCycle);
                self.sync_native_video_seek_strip(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStripCycle)
            }
            KeyAction::VideoSeekStripToggle => {
                let result = self.execute_video_key_action(
                    ctx,
                    fs_idx,
                    KeyAction::VideoSeekStripToggle,
                    VideoKeyActionSurface::Native,
                );
                accepted = matches!(result, VideoKeyActionResult::Accepted(_));
                *hud_activity = false;
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStripToggle)
            }
            KeyAction::VideoSeekStripNone => {
                accepted =
                    self.apply_video_seek_strip_action(fs_idx, KeyAction::VideoSeekStripNone);
                self.sync_native_video_seek_strip(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStripNone)
            }
            KeyAction::VideoSeekStripThumbnails => {
                accepted =
                    self.apply_video_seek_strip_action(fs_idx, KeyAction::VideoSeekStripThumbnails);
                self.sync_native_video_seek_strip(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStripThumbnails)
            }
            KeyAction::VideoSeekStripWaveform => {
                accepted =
                    self.apply_video_seek_strip_action(fs_idx, KeyAction::VideoSeekStripWaveform);
                self.sync_native_video_seek_strip(ctx, fs_idx);
                NativeVideoKeyOutcome::Action(KeyAction::VideoSeekStripWaveform)
            }
            KeyAction::VideoTimelineRangeNarrower | KeyAction::VideoTimelineRangeWider => {
                accepted = self.apply_video_timeline_range_action(ctx, fs_idx, action);
                *hud_activity = false; // The shared range executor updates activity only on change.
                NativeVideoKeyOutcome::Action(action)
            }
            KeyAction::VideoBookmark => {
                self.add_native_video_bookmark(fs_idx, None);
                NativeVideoKeyOutcome::Action(KeyAction::VideoBookmark)
            }
            KeyAction::VideoToggleAudioMode => {
                let toggled =
                    self.toggle_video_audio_mode(ctx, fs_idx, VideoAudioEnterSource::NativeKey);
                accepted = !matches!(
                    toggled,
                    VideoAudioToggleOutcome::RequestedAudioModeEnter(
                        VideoAudioEnterOutcome::Rejected(_)
                    )
                );
                NativeVideoKeyOutcome::Action(KeyAction::VideoToggleAudioMode)
            }
            KeyAction::VideoNextAudioTrack => {
                if let Some(label) = self.cycle_video_audio_track(fs_idx) {
                    self.show_native_video_overlay_toast(label, false);
                    self.sync_native_video_metadata(fs_idx);
                }
                NativeVideoKeyOutcome::Action(KeyAction::VideoNextAudioTrack)
            }
            _ => NativeVideoKeyOutcome::NoMatch,
        };
        NativeResolvedAction { outcome, accepted }
    }
    pub(super) fn execute_native_video_rating_key(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        rating_key: crate::keymap::RatingKey,
    ) -> NativeVideoKeyOutcome {
        use crate::keymap::{RatingEdit, RatingTargetFamily};
        use crate::ui_fullscreen::FullscreenRatingTarget;
        let rating = self.apply_fullscreen_shared_rating_edit_outcome(
            Some(fs_idx),
            rating_key.family,
            rating_key.edit,
        );
        let action = match rating_key.family {
            RatingTargetFamily::Container => match rating_key.edit {
                RatingEdit::Assign(stars) => NativeVideoFixedKeyAction::RatingContainer(stars),
                RatingEdit::Step(direction) => {
                    NativeVideoFixedKeyAction::RatingContainerStep(direction)
                }
            },
            RatingTargetFamily::Item => match rating_key.edit {
                RatingEdit::Assign(stars) => NativeVideoFixedKeyAction::RatingItem(stars),
                RatingEdit::Step(direction) => NativeVideoFixedKeyAction::RatingItemStep(direction),
            },
            RatingTargetFamily::BookPreferred => NativeVideoFixedKeyAction::RatingBookPreferred {
                applied_to: match rating.target {
                    FullscreenRatingTarget::Book => NativeVideoBookPreferredAppliedTo::Book,
                    FullscreenRatingTarget::Item => NativeVideoBookPreferredAppliedTo::Item,
                    FullscreenRatingTarget::Unavailable => {
                        NativeVideoBookPreferredAppliedTo::Unavailable
                    }
                    FullscreenRatingTarget::Container => {
                        unreachable!("book preferred rating target")
                    }
                },
                edit: rating_key.edit,
            },
        };
        if rating.changed || rating.target == FullscreenRatingTarget::Unavailable {
            self.request_native_video_hud_repaint(ctx);
        }
        return NativeVideoKeyOutcome::FixedAction(action);
    }
    pub(super) fn execute_native_video_metadata_key(&mut self, ctx: &egui::Context, fs_idx: usize) {
        self.cycle_fs_side_panel_mode();
        let label = self.settings.fullscreen_side_panel_mode.label();
        self.show_native_video_overlay_toast(format!("パネル表示: {label}"), false);
        self.sync_native_video_metadata(fs_idx);
        self.request_native_video_hud_repaint(ctx);
    }
    pub(crate) fn native_video_assigned_surface(&self, idx: usize) -> bool {
        (self.fullscreen_idx == Some(idx) && self.current_context_holds_source_swap_output())
            || self.operation_script_uses_native_video()
            || self
                .music_vst_shell
                .as_ref()
                .is_some_and(|s| s.fs_idx == idx)
            || self.video_audio_vst_active_for(idx)
    }
    pub(crate) fn native_assigned_input_blocked(&self, idx: usize) -> bool {
        let routing = if self.fullscreen_idx == Some(idx) {
            if let Some(pending) = self
                .native_video_source_swap_pending
                .as_ref()
                .filter(|_| self.current_context_holds_source_swap_output())
            {
                pending.native_output.overlay_input_routing_snapshot()
            } else if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&idx) {
                player.native_overlay_input_routing_snapshot()
            } else {
                return false;
            }
        } else {
            return false;
        };
        routing.text_input_active || routing.modal_dialog_active
    }
    pub(crate) fn native_assigned_open_help(&self, idx: usize) -> bool {
        if self.fullscreen_idx == Some(idx) {
            if let Some(pending) = self
                .native_video_source_swap_pending
                .as_ref()
                .filter(|_| self.current_context_holds_source_swap_output())
            {
                return pending.native_output.open_shortcut_help();
            }
        }
        matches!(self.fs_cache.get(&idx), Some(FsCacheEntry::Video { player, .. }) if player.open_native_shortcut_help())
    }
    pub(super) fn native_video_normalize_allows_action(action: KeyAction) -> bool {
        matches!(
            action,
            KeyAction::VideoPrevFile
                | KeyAction::VideoNextFile
                | KeyAction::FsJumpFirst
                | KeyAction::FsJumpLast
                | KeyAction::FsCtrlNavPrev
                | KeyAction::FsCtrlNavNext
                | KeyAction::FsListOrderPrev
                | KeyAction::FsListOrderNext
                | KeyAction::FsSiblingPrev
                | KeyAction::FsSiblingNext
        )
    }
    pub(crate) fn native_video_assigned_repeat_allowed(action: KeyAction, repeat: bool) -> bool {
        !repeat
            || matches!(
                action,
                KeyAction::VideoFrameStepBack
                    | KeyAction::VideoFrameStepForward
                    | KeyAction::VideoFrameJumpBackSmall
                    | KeyAction::VideoFrameJumpForwardSmall
                    | KeyAction::VideoFrameJumpBackMedium
                    | KeyAction::VideoFrameJumpForwardMedium
                    | KeyAction::VideoFrameJumpBackLarge
                    | KeyAction::VideoFrameJumpForwardLarge
                    | KeyAction::VideoVolumeUp
                    | KeyAction::VideoVolumeDown
                    | KeyAction::VideoPrevFile
                    | KeyAction::VideoNextFile
                    | KeyAction::VideoSeekBackSmall
                    | KeyAction::VideoSeekForwardSmall
                    | KeyAction::VideoSeekBackMedium
                    | KeyAction::VideoSeekForwardMedium
                    | KeyAction::VideoSeekBackLarge
                    | KeyAction::VideoSeekForwardLarge
            )
    }
    pub(crate) fn run_assigned_native_video_action(
        &mut self,
        ctx: &egui::Context,
        press: super::super::assigned_action::AssignedPress,
        _phase: super::super::assigned_action::RingScriptPhase,
    ) -> super::super::assigned_action::AssignedOutcome {
        use super::super::assigned_action::{AssignedOutcome, AssignedSurface};
        use crate::ui_fullscreen::{FsKeyAction, FsKeyPageTransition};
        let Some(idx) = self.fullscreen_idx else {
            return AssignedOutcome::Rejected("viewer closed");
        };
        let action = press.action;
        if super::super::operation_script_runtime::script_slot_number(action).is_some() {
            crate::logger::log(format!(
                "Noncanonical assigned script: {}",
                action.ini_name()
            ));
            return AssignedOutcome::Rejected("noncanonical script");
        }
        if press.surface != AssignedSurface::NativeVideo
            || press.screen != crate::keymap::OperationScreenId::Video
            || !crate::assigned_route::action_screens(action).contains(&press.screen)
            || !Self::native_video_assigned_repeat_allowed(action, press.repeat)
        {
            return AssignedOutcome::Rejected("native video action/repeat");
        }
        if self.is_overlay_edit_mode_active()
            || self.page_overview.session().is_some()
            || self.native_assigned_input_blocked(idx)
            || self
                .video_presentation_transition
                .has_pending_terminal_close()
        {
            return AssignedOutcome::Rejected("native input owner");
        }
        let shell = self
            .music_vst_shell
            .as_ref()
            .is_some_and(|s| s.fs_idx == idx);
        if shell
            && (self.music_vst_shell_returning()
                || !matches!(
                    action,
                    KeyAction::VideoAudioEffectsToggle
                        | KeyAction::VideoNormalizeToggle
                        | KeyAction::VideoPartVolumeToggle
                        | KeyAction::HelpShowContextShortcuts
                )
                || (action != KeyAction::HelpShowContextShortcuts
                    && self.fs_context_menu_idx.is_some())
                || (self.preparation_blocks_input(idx)
                    && !self.preparation_allows_volume_off(action)))
        {
            return AssignedOutcome::Rejected("music VST shell");
        }
        let vst_exit =
            self.video_audio_vst_active_for(idx) && action == KeyAction::VideoToggleAudioMode;
        if self.preparation_blocks_input(idx)
            && !vst_exit
            && !Self::native_video_normalize_allows_action(action)
            && !self.preparation_allows_volume_off(action)
        {
            return AssignedOutcome::Rejected("normalize modal");
        }
        let before = self
            .page_path_key(idx)
            .or_else(|| self.rating_path_key(idx));
        let mut close_owner = None;
        let mut hud_activity = true;
        let outcome = if vst_exit {
            self.toggle_video_audio_mode(ctx, idx, VideoAudioEnterSource::NativeKey);
            self.request_native_video_hud_repaint(ctx);
            hud_activity = false;
            NativeVideoKeyOutcome::FixedAction(NativeVideoFixedKeyAction::ExitVideoAudioVst)
        } else if let Some((family, edit)) =
            super::super::operation_script_grid::script_rating_key_edit(action)
        {
            hud_activity = false;
            self.execute_native_video_rating_key(
                ctx,
                idx,
                crate::keymap::RatingKey { family, edit },
            )
        } else if let Some(slot) = VIDEO_ADJUST_SLOT_ACTIONS.iter().position(|a| *a == action) {
            if self.video_audio_mode_hides_native_presenter_for(idx) {
                return AssignedOutcome::Rejected("video adjustment unavailable");
            }
            self.dispatch_video_adjust_slot_key(ctx, slot, VideoAdjustSlotInputSource::NativeKey);
            hud_activity = false;
            NativeVideoKeyOutcome::Action(action)
        } else if action == KeyAction::FsToggleMetadata {
            if crate::ui_helpers::fs_side_panel_key_owner(
                matches!(self.items.get(idx), Some(GridItem::Video(_))),
                self.fs_music_view_active(idx),
            ) != crate::ui_helpers::FsSidePanelKeyOwner::NativeVideo
            {
                return AssignedOutcome::Rejected("metadata owner");
            }
            self.execute_native_video_metadata_key(ctx, idx);
            hud_activity = false;
            NativeVideoKeyOutcome::Action(action)
        } else if Self::CVD_SIM_ACTIONS.contains(&action) {
            self.execute_cvd_sim_action(ctx, action);
            hud_activity = false;
            NativeVideoKeyOutcome::Action(action)
        } else if action == KeyAction::HelpShowContextShortcuts {
            if !self.native_assigned_open_help(idx) {
                return AssignedOutcome::Rejected("shortcut help unavailable");
            }
            hud_activity = false;
            NativeVideoKeyOutcome::Action(action)
        } else if matches!(
            action,
            KeyAction::FsListOrderPrev | KeyAction::FsListOrderNext
        ) {
            self.handle_fullscreen_list_order_nav_context(
                ctx,
                idx,
                action == KeyAction::FsListOrderNext,
                true,
            );
            NativeVideoKeyOutcome::Action(action)
        } else if action == KeyAction::UndoLastAction {
            return AssignedOutcome::Rejected("no native key handler");
        } else {
            let resolved = self.execute_native_video_resolved_action(
                ctx,
                idx,
                action,
                &mut close_owner,
                &mut hud_activity,
            );
            if !resolved.accepted {
                if hud_activity {
                    self.request_native_video_hud_repaint(ctx);
                }
                return AssignedOutcome::Rejected("action admission");
            }
            resolved.outcome
        };
        if outcome == NativeVideoKeyOutcome::NoMatch {
            return AssignedOutcome::Rejected("unknown action");
        }
        if hud_activity {
            self.request_native_video_hud_repaint(ctx);
        }
        let mut result = FsKeyAction::default();
        result.detached_close_owner = close_owner;
        match self.fullscreen_idx {
            None => result.page_transition = FsKeyPageTransition::Closed,
            Some(current)
                if current != idx
                    || self
                        .page_path_key(current)
                        .or_else(|| self.rating_path_key(current))
                        != before =>
            {
                result.page_transition = FsKeyPageTransition::Rebased { idx: current };
            }
            _ => {}
        }
        AssignedOutcome::Executed {
            navigation: None,
            close_results: self.finish_fullscreen_key_action_with_operation(
                ctx,
                idx,
                result,
                press.operation_id,
            ),
        }
    }
}

#[cfg(test)]
#[path = "assigned_video_action_tests.rs"]
mod tests;
