//! Resolved egui media assignments; the physical consumer retains query ordering.
use super::assigned_image_action::ImageActionResult;
use super::*;
impl App {
    pub(super) fn apply_egui_video_extra_key(
        &mut self,
        _ctx: &egui::Context,
        _fs_idx: usize,
        key: KeyAction,
    ) {
        match key {
            #[cfg(windows)]
            KeyAction::VideoAnime4kRemeasure => {
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&_fs_idx) {
                    player.set_native_anime4k_state(
                        self.settings.video_anime4k_budget,
                        crate::video::native_presenter::NativeVideoAnime4kStatus::Measuring {
                            completed: 0,
                            total: crate::video::anime4k_policy::VIDEO_ANIME4K_MEASUREMENT_TOTAL,
                        },
                    );
                    player.start_native_anime4k_measurement();
                }
                self.request_native_video_hud_repaint(_ctx);
            }
            #[cfg(windows)]
            KeyAction::VideoScaleFilterNext => {
                let filter = self.settings.video_scale_filter.next();
                self.request_native_video_scale_settings(
                    _fs_idx,
                    filter,
                    self.settings.video_downscale_smoothing_percent,
                    crate::video::VideoScaleChangeOrigin::Key,
                );
                self.request_native_video_hud_repaint(_ctx);
            }
            KeyAction::VideoPerfOverlay => {
                self.video_perf_overlay_visible = !self.video_perf_overlay_visible;
                // perf overlay は native presenter が描画する。フラグを反転するだけでなく、
                // presenter 側の AtomicBool にも伝搬しないと表示が切り替わらない。native
                // HWND 経由の handle_native_video_key_event は伝搬しているが、こちらの
                // egui 経路 (= main ウィンドウにフォーカスがある in-window モード等) でも
                // 同じ更新を行う必要がある。
                #[cfg(windows)]
                if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&_fs_idx) {
                    player.set_native_perf_overlay_visible(self.video_perf_overlay_visible);
                }
            }
            _ => {}
        }
    }

    pub(super) fn egui_media_key_surface(&self, idx: usize) -> VideoKeyActionSurface {
        if self.fs_music_view_active(idx) {
            VideoKeyActionSurface::EguiMusic
        } else {
            VideoKeyActionSurface::EguiVideo
        }
    }
    pub(crate) fn assigned_egui_video_rejects_repeat(&self, _idx: usize, key: KeyAction) -> bool {
        use KeyAction::*;
        matches!(
            key,
            ToggleAlwaysOnTop
                | ToggleDetachedViewerMode
                | ViewCvdSimToggle
                | ViewCvdSimCycle
                | ViewCvdSimProtan
                | ViewCvdSimDeutan
                | ViewCvdSimTritan
                | ViewCvdSimAchromat
                | ToggleOtherMediaPlayback
                | ClearVideoMediaMemory
                | ClearBookResumePositions
                | HelpShowContextShortcuts
                | FsPanorama
                | FsResetView
                | FsToggleWindowMode
                | FsToggleMetadata
                | FsOpenFolderInExplorer
                | FsMinimizeWindow
                | FsQuitApplication
                | FsOpenFavoritePicker
                | FsZoomModeToggle
                | FsDisplayMirrorToggle
                | VideoAudioEffectsToggle
                | VideoNormalizeToggle
                | VideoPartVolumeToggle
                | VideoAbRepeat
                | VideoAbRepeatSetStart
                | VideoAbRepeatSetEnd
                | VideoAbRepeatClear
                | VideoToggleAudioMode
                | VideoNextAudioTrack
                | VideoRotateCw
                | VideoRotateCcw
                | VideoSpeedUp
                | VideoSpeedDown
                | VideoSpeedFineUp
                | VideoSpeedFineDown
                | VideoSpeedReset
                | VideoSpeedCycle
                | VideoTimelineRangeNarrower
                | VideoTimelineRangeWider
        ) || crate::keymap::VIDEO_ADJUST_SLOT_ACTIONS.contains(&key)
    }
    #[cfg(windows)]
    pub(super) fn music_normalize_file_nav_allowed(
        &self,
        ctx: &egui::Context,
        idx: usize,
        key: KeyAction,
    ) -> bool {
        self.fs_music_view_active(idx)
            && self.music_normalize_modal_active(idx)
            && !ctx.egui_wants_keyboard_input()
            && !self.ime_input_active(ctx)
            && !self.music_bookmark_modal_open()
            && matches!(key, KeyAction::VideoPrevFile | KeyAction::VideoNextFile)
    }

    #[cfg(windows)]
    pub(super) fn music_preparation_volume_off_allowed(
        &self,
        ctx: &egui::Context,
        idx: usize,
        key: KeyAction,
    ) -> bool {
        self.fs_music_view_active(idx)
            && self.music_normalize_modal_active(idx)
            && !ctx.egui_wants_keyboard_input()
            && !self.ime_input_active(ctx)
            && !self.music_bookmark_modal_open()
            && self.fs_context_menu_idx.is_none()
            && self.preparation_allows_volume_off(key)
    }

    pub(super) fn egui_video_only_key(key: KeyAction) -> bool {
        use KeyAction::*;
        matches!(
            key,
            VideoRotateCw
                | VideoRotateCcw
                | VideoFrameStepBack
                | VideoFrameStepForward
                | VideoFrameJumpBackSmall
                | VideoFrameJumpForwardSmall
                | VideoFrameJumpBackMedium
                | VideoFrameJumpForwardMedium
                | VideoFrameJumpBackLarge
                | VideoFrameJumpForwardLarge
                | VideoPerfOverlay
                | VideoSeekStripCycle
                | VideoSeekStripToggle
                | VideoSeekStripNone
                | VideoSeekStripThumbnails
                | VideoSeekStripWaveform
                | VideoScaleFilterNext
                | VideoAnime4kRemeasure
                | VideoCompareToggle
                | VideoCompareCycle
                | VideoCompareWipe
                | VideoCompareDiff
                | FsDisplayMirrorToggle
                | FsPanorama
                | FsResetView
                | FsPanoramaProjection
        ) || crate::keymap::VIDEO_ADJUST_SLOT_ACTIONS.contains(&key)
    }
    pub(super) fn assigned_egui_video_owner_allowed(
        &self,
        ctx: &egui::Context,
        idx: usize,
        key: KeyAction,
        remote_target: bool,
    ) -> bool {
        use KeyAction::*;
        let music = self.fs_music_view_active(idx);
        if music
            && matches!(key, VideoTimelineRangeNarrower | VideoTimelineRangeWider)
            && (self.any_modal_dialog_open_for_fullscreen_keys()
                || fs_still_seek_strip_popup_open(ctx))
        {
            return false;
        }
        if key == UndoLastAction && !music {
            return false;
        }
        if key == VideoToggleAudioMode && !matches!(self.items.get(idx), Some(GridItem::Video(_))) {
            return false;
        }
        #[cfg(windows)]
        if self
            .video_presentation_transition
            .has_pending_terminal_close()
        {
            return false;
        }
        #[cfg(windows)]
        if music
            && if remote_target {
                self.music_bookmark_modal_open() || self.music_normalize_modal_active(idx)
            } else {
                self.music_fullscreen_editor_or_modal_blocks_input(ctx, idx)
            }
        {
            if matches!(
                key,
                ToggleAlwaysOnTop
                    | ToggleDetachedViewerMode
                    | ClearVideoMediaMemory
                    | ClearBookResumePositions
                    | ViewCvdSimToggle
                    | ViewCvdSimCycle
                    | ViewCvdSimProtan
                    | ViewCvdSimDeutan
                    | ViewCvdSimTritan
                    | ViewCvdSimAchromat
            ) {
                return true;
            }
            return if remote_target {
                self.music_normalize_modal_active(idx)
                    && !self.music_bookmark_modal_open()
                    && (matches!(key, VideoPrevFile | VideoNextFile)
                        || (self.fs_context_menu_idx.is_none()
                            && self.preparation_allows_volume_off(key)))
            } else {
                self.music_normalize_file_nav_allowed(ctx, idx, key)
                    || self.music_preparation_volume_off_allowed(ctx, idx, key)
            };
        }
        if music && Self::egui_video_only_key(key) {
            return false;
        }
        if (key.context() == crate::keymap::KeyContext::FsVideo
            || matches!(key, FsPanorama | FsResetView))
            && (self.fs_context_menu_idx.is_some()
                || (music && (!remote_target && ctx.egui_wants_keyboard_input())))
        {
            return false;
        }
        #[cfg(windows)]
        if matches!(
            key,
            VideoRotateCw
                | VideoRotateCcw
                | VideoToggleAudioMode
                | VideoNextAudioTrack
                | VideoSpeedUp
                | VideoSpeedDown
                | VideoSpeedFineUp
                | VideoSpeedFineDown
                | VideoSpeedReset
                | VideoSpeedCycle
                | VideoTimelineRangeNarrower
                | VideoTimelineRangeWider
                | FsPanorama
                | FsResetView
        ) || crate::keymap::VIDEO_ADJUST_SLOT_ACTIONS.contains(&key)
        {
            if self.preparation_blocks_input(idx)
                || (!remote_target && ctx.egui_wants_keyboard_input())
            {
                return false;
            }
            if music
                && (self.music_vst_shell.is_some() || self.video_audio_vst_active_for(idx))
                && matches!(
                    key,
                    VideoSpeedUp
                        | VideoSpeedDown
                        | VideoSpeedFineUp
                        | VideoSpeedFineDown
                        | VideoSpeedReset
                        | VideoSpeedCycle
                        | VideoTimelineRangeNarrower
                        | VideoTimelineRangeWider
                )
            {
                return false;
            }
            if !music
                && self.video_audio_mode_hides_native_presenter_for(idx)
                && (matches!(
                    key,
                    VideoRotateCw
                        | VideoRotateCcw
                        | VideoSpeedUp
                        | VideoSpeedDown
                        | VideoSpeedFineUp
                        | VideoSpeedFineDown
                        | VideoSpeedReset
                        | VideoSpeedCycle
                        | VideoTimelineRangeNarrower
                        | VideoTimelineRangeWider
                ) || crate::keymap::VIDEO_ADJUST_SLOT_ACTIONS.contains(&key))
            {
                return false;
            }
        }
        true
    }
    pub(super) fn apply_assigned_egui_video_action(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        key: KeyAction,
        surface: VideoKeyActionSurface,
        out: &mut FsKeyAction,
        remote_target: bool,
    ) -> ImageActionResult {
        if matches!(
            key,
            KeyAction::FsMinimizeWindow
                | KeyAction::FsQuitApplication
                | KeyAction::FsOpenFavoritePicker
        ) {
            out.mouse_nav = self.execute_ring_command_key_action(ctx, key);
            return ImageActionResult::Executed;
        }
        if key == KeyAction::FsOpenFolderInExplorer {
            return self.execute_d2_key_action(ctx, key).is_ok().into();
        }
        use KeyAction::*;
        if !crate::assigned_route::action_screens(key)
            .contains(&crate::keymap::OperationScreenId::Video)
        {
            return ImageActionResult::Unknown;
        }
        if key == FsResetView {
            return self.reset_fs_view_for_input(ctx, idx, false).into();
        }
        match self.apply_fullscreen_shared_key_action(ctx, idx, key, out) {
            ImageActionResult::Unknown => {}
            result => return result,
        }
        if crate::app::operation_script_grid::script_rating_key_edit(key).is_some()
            || matches!(
                key,
                ToggleAlwaysOnTop
                    | ViewCvdSimToggle
                    | ViewCvdSimCycle
                    | ViewCvdSimProtan
                    | ViewCvdSimDeutan
                    | ViewCvdSimTritan
                    | ViewCvdSimAchromat
                    | ToggleOtherMediaPlayback
                    | ClearVideoMediaMemory
                    | ClearBookResumePositions
                    | UndoLastAction
                    | HelpShowContextShortcuts
                    | FsDisplayMirrorToggle
            )
        {
            return self.apply_assigned_image_key_body(ctx, idx, key, out, remote_target);
        }
        #[cfg(windows)]
        {
            if let Some(slot) = crate::keymap::VIDEO_ADJUST_SLOT_ACTIONS
                .iter()
                .position(|a| *a == key)
            {
                self.dispatch_video_adjust_slot_key(
                    ctx,
                    slot,
                    crate::app::VideoAdjustSlotInputSource::EguiKey,
                );
                return ImageActionResult::Executed;
            }
            match key {
                VideoPerfOverlay | VideoAnime4kRemeasure | VideoScaleFilterNext => {
                    if key == VideoPerfOverlay
                        && !matches!(self.fs_cache.get(&idx), Some(FsCacheEntry::Video { .. }))
                    {
                        return ImageActionResult::Rejected;
                    }
                    self.apply_egui_video_extra_key(ctx, idx, key);
                    return ImageActionResult::Executed;
                }
                VideoFrameJumpBackSmall
                | VideoFrameJumpForwardSmall
                | VideoFrameJumpBackMedium
                | VideoFrameJumpForwardMedium
                | VideoFrameJumpBackLarge
                | VideoFrameJumpForwardLarge => {
                    if !matches!(self.fs_cache.get(&idx), Some(FsCacheEntry::Video { .. })) {
                        return ImageActionResult::Rejected;
                    }
                    let (direction, step) = key.video_frame_jump().expect("frame jump action");
                    self.step_video_frames(ctx, idx, direction, step);
                    return ImageActionResult::Executed;
                }
                VideoFrameStepBack | VideoFrameStepForward => {
                    if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&idx) {
                        player.step_frame(if key == VideoFrameStepBack { -1 } else { 1 });
                        return ImageActionResult::Executed;
                    }
                    return ImageActionResult::Rejected;
                }
                VideoCompareToggle | VideoCompareCycle | VideoCompareWipe | VideoCompareDiff => {
                    return ImageActionResult::Executed;
                }
                VideoTimelineRangeNarrower | VideoTimelineRangeWider => {
                    if self.fs_music_view_active(idx) {
                        self.step_music_timeline_row_secs(if key == VideoTimelineRangeNarrower {
                            -1
                        } else {
                            1
                        });
                        return ImageActionResult::Executed;
                    }
                    return self.apply_video_timeline_range_action(ctx, idx, key).into();
                }
                VideoSeekStripCycle
                | VideoSeekStripNone
                | VideoSeekStripThumbnails
                | VideoSeekStripWaveform => {
                    let accepted = self.apply_video_seek_strip_action(idx, key);
                    self.sync_native_video_seek_strip(ctx, idx);
                    return accepted.into();
                }
                VideoToggleAudioMode => {
                    if surface != VideoKeyActionSurface::EguiMusic
                        || self.video_audio_mode == Some(idx)
                    {
                        self.toggle_video_audio_mode(
                            ctx,
                            idx,
                            crate::app::VideoAudioEnterSource::EguiKey,
                        );
                    }
                    return ImageActionResult::Executed;
                }
                FsPanorama => {
                    self.toggle_native_video_display_mode_for_input(ctx, idx);
                    return ImageActionResult::Executed;
                }
                FsPanoramaProjection => {
                    if !self.is_panorama_mode_active(idx) {
                        return ImageActionResult::Rejected;
                    }
                    self.apply_image_projection_key(ctx);
                    return ImageActionResult::Executed;
                }
                VideoNextAudioTrack => {
                    self.apply_egui_video_next_audio_track_for_surface(idx, surface);
                    return ImageActionResult::Executed;
                }
                _ => {}
            }
            // The script executor returns Rejected for unknown keys too. Keep
            // its existing range unchanged and classify our known shared bodies
            // explicitly, so a newly added Video key cannot hide a missing body.
            if !matches!(
                key,
                VideoCapture
                    | VideoCloseFullscreen
                    | VideoPrevFile
                    | VideoNextFile
                    | VideoRotateCw
                    | VideoRotateCcw
                    | VideoPlayPause
                    | VideoSeekStart
                    | VideoSeekBackSmall
                    | VideoSeekForwardSmall
                    | VideoSeekBackMedium
                    | VideoSeekForwardMedium
                    | VideoSeekBackLarge
                    | VideoSeekForwardLarge
                    | VideoVolumeUp
                    | VideoVolumeDown
                    | VideoAudioEffectsToggle
                    | VideoNormalizeToggle
                    | VideoPartVolumeToggle
                    | VideoMute
                    | VideoLoop
                    | VideoAbRepeat
                    | VideoAbRepeatSetStart
                    | VideoAbRepeatSetEnd
                    | VideoAbRepeatClear
                    | VideoSpeedUp
                    | VideoSpeedDown
                    | VideoSpeedFineUp
                    | VideoSpeedFineDown
                    | VideoSpeedReset
                    | VideoSpeedCycle
                    | VideoSeekStripToggle
            ) {
                return ImageActionResult::Unknown;
            }
            return match self.execute_video_key_action(ctx, idx, key, surface) {
                VideoKeyActionResult::Accepted(action) => {
                    *out = action;
                    ImageActionResult::Executed
                }
                VideoKeyActionResult::Rejected => ImageActionResult::Rejected,
            };
        }
        #[cfg(not(windows))]
        {
            let _ = surface;
            ImageActionResult::Rejected
        }
    }
    #[cfg(windows)]
    pub(super) fn apply_egui_video_next_audio_track(&mut self, idx: usize) {
        let surface = self.egui_media_key_surface(idx);
        self.apply_egui_video_next_audio_track_for_surface(idx, surface);
    }
    #[cfg(windows)]
    fn apply_egui_video_next_audio_track_for_surface(
        &mut self,
        idx: usize,
        surface: VideoKeyActionSurface,
    ) {
        if let Some(label) = self.cycle_video_audio_track(idx) {
            if surface == VideoKeyActionSurface::EguiMusic {
                self.show_music_feedback(Some(idx), label, crate::feedback::FeedbackKind::Info);
            } else {
                self.show_native_video_overlay_toast(label, false);
            }
        }
    }
}
