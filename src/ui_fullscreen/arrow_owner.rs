//! Fixed arrows yield only to a receiver in the current physical key route.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArrowRoute {
    Image,
    Animation,
    EguiVideo,
    NativeVideo,
    Music,
}
impl App {
    pub(crate) fn arrow_route(&self, idx: usize) -> ArrowRoute {
        if self.fs_music_view_active(idx) {
            ArrowRoute::Music
        } else if matches!(self.items.get(idx), Some(GridItem::Video(_))) {
            ArrowRoute::EguiVideo
        } else if self.fs_entry_is_animated(idx) {
            ArrowRoute::Animation
        } else {
            ArrowRoute::Image
        }
    }
    /// State only: also usable before the destination viewport has an input owner.
    pub(crate) fn arrow_action_state_allowed(
        &self,
        idx: usize,
        route: ArrowRoute,
        key: KeyAction,
    ) -> bool {
        use KeyAction::*;
        let image = matches!(route, ArrowRoute::Image | ArrowRoute::Animation);
        let scope = key.context();
        let animated_play = route == ArrowRoute::Animation && key == VideoPlayPause;
        let audio_page = route == ArrowRoute::Music
            && matches!(self.items.get(idx), Some(GridItem::Audio(_)))
            && Self::audio_file_page_key(key);
        if !animated_play
            && !audio_page
            && !(if image {
                FS_IMAGE_ACTIVE_SCOPES.contains(&scope)
            } else {
                FS_VIDEO_ACTIVE_SCOPES.contains(&scope)
            })
        {
            return false;
        }
        // Scope includes Global, whose grid-only commands have no viewer receiver.
        let screen = if image {
            crate::keymap::OperationScreenId::Image
        } else {
            crate::keymap::OperationScreenId::Video
        };
        if !audio_page && !crate::assigned_route::action_screens(key).contains(&screen) {
            return false;
        }
        if route == ArrowRoute::Music && !Self::music_arrow_receiver(key) {
            return false;
        }
        match key {
            FsSlideshow => fullscreen_slideshow_input_allowed(route == ArrowRoute::Music),
            FsContinuousScrollForward | FsContinuousScrollBack => {
                image && self.continuous_reading_active_for_idx(idx)
            }
            FsPageJumpBackSmall
            | FsPageJumpForwardSmall
            | FsPageJumpBackMedium
            | FsPageJumpForwardMedium
            | FsPageJumpBackLarge
            | FsPageJumpForwardLarge => image,
            FsFixedJumpNextNoRtl | FsFixedJumpPrevNoRtl => {
                (image || audio_page) && !self.continuous_reading_active_for_idx(idx)
            }
            FsStackJumpNext | FsStackJumpPrev => image && self.stack_showing_flat,
            FsPageScrollUp
            | FsPageScrollDown
            | FsPageScrollLeft
            | FsPageScrollRight
            | FsPageNScrollNext
            | FsPageNScrollPrev
            | FsPageScrollOrTurnNext
            | FsPageScrollOrTurnPrev => image && self.fs_in_page_scroll_surface(),
            FsPageOverviewToggle => image && self.arrow_page_overview_available(idx),
            FsSeekStripToggle => self.fullscreen_seek_overlay_state_allowed(idx, !image),
            FsSpaceCheck | FsClose => route == ArrowRoute::Image,
            FsScrubZoomHold => self.scrub_zoom_canvas_allowed(idx),
            FsResetView => self.fs_reset_view_surface_allowed(idx),
            VideoPlayPause => route != ArrowRoute::Image,
            VideoAddToCollectionTarget => self.fullscreen_idx == Some(idx),
            UndoLastAction => route != ArrowRoute::NativeVideo,
            FsToggleMetadata => {
                crate::ui_helpers::fs_side_panel_key_owner(
                    matches!(self.items.get(idx), Some(GridItem::Video(_))),
                    self.fs_music_view_active(idx),
                ) == if route == ArrowRoute::NativeVideo {
                    crate::ui_helpers::FsSidePanelKeyOwner::NativeVideo
                } else {
                    crate::ui_helpers::FsSidePanelKeyOwner::Egui
                }
            }
            VideoExternalPlayer => matches!(route, ArrowRoute::NativeVideo | ArrowRoute::EguiVideo),
            _ => true,
        }
    }
    fn audio_file_page_key(key: KeyAction) -> bool {
        matches!(
            key,
            KeyAction::FsPageNext
                | KeyAction::FsPagePrev
                | KeyAction::FsFixedJumpNext
                | KeyAction::FsFixedJumpPrev
                | KeyAction::FsFixedJumpNextNoRtl
                | KeyAction::FsFixedJumpPrevNoRtl
        )
    }
    /// Physical music handler inventory; intentionally independent of A4 assignment admission.
    fn music_arrow_receiver(key: KeyAction) -> bool {
        use KeyAction::*;
        if matches!(
            key,
            FsPanorama | FsPanoramaProjection | FsResetView | FsDisplayMirrorToggle
        ) {
            return false;
        }
        key.context() != crate::keymap::KeyContext::FsVideo
            || matches!(
                key,
                VideoTimelineRangeNarrower
                    | VideoTimelineRangeWider
                    | VideoAddToCollectionTarget
                    | VideoCloseFullscreen
                    | VideoToggleAudioMode
                    | VideoNextAudioTrack
                    | VideoPlayPause
                    | VideoBookmark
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
                    | VideoSeekStart
                    | VideoMarkerPrev
                    | VideoMarkerNext
                    | VideoVolumeUp
                    | VideoVolumeDown
                    | VideoAudioEffectsToggle
                    | VideoNormalizeToggle
                    | VideoPartVolumeToggle
                    | VideoMute
                    | VideoSeekBackSmall
                    | VideoSeekForwardSmall
                    | VideoSeekBackMedium
                    | VideoSeekForwardMedium
                    | VideoSeekBackLarge
                    | VideoSeekForwardLarge
                    | VideoPrevFile
                    | VideoNextFile
            )
            || crate::app::operation_script_runtime::script_slot_number(key).is_some()
    }
    pub(crate) fn arrow_state_owner(&self, idx: usize, route: ArrowRoute, key: KeyName) -> bool {
        self.keymap
            .plain_arrow_candidates(key)
            .iter()
            .any(|action| {
                self.arrow_action_state_allowed(idx, route, *action)
                    && !self.arrow_preempted_by_tile(route, key, *action)
            })
    }
    /// Input-owner checks are deliberately absent from the pre-draw hold query.
    fn arrow_action_owner_allowed(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        route: ArrowRoute,
        key: KeyAction,
    ) -> bool {
        if route == ArrowRoute::NativeVideo {
            #[cfg(windows)]
            return !self.native_assigned_input_blocked(idx);
            #[cfg(not(windows))]
            return false;
        }
        if self.ime_input_active(ctx) || ctx.text_edit_focused() {
            return false;
        }
        if !matches!(
            self.resolve_fs_key_surface_route(ctx, idx).disposition,
            FsKeyDisposition::Continue(_)
        ) {
            return false;
        }
        if matches!(
            crate::keyboard_input::cached_keyboard_owner(ctx),
            Some(crate::keyboard_input::KeyboardOwner::FocusedUi { .. })
        ) {
            return false;
        }
        if key == KeyAction::UndoLastAction {
            return self.edit_history_key_permit(ctx).is_some();
        }
        if crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return false;
        }
        if matches!(
            key,
            KeyAction::FsPageOverviewToggle | KeyAction::FsSeekStripToggle
        ) && self.any_dialog_open()
        {
            return false;
        }
        if key == KeyAction::FsPageOverviewToggle
            && self.page_overview_unavailable_before_seek(true).is_some()
        {
            return false;
        }

        if key == KeyAction::FsClose
            && !should_close_fullscreen_on_enter(
                false,
                self.ime_input_active(ctx),
                self.fs_context_menu_idx.is_some(),
                self.fs_suppress_enter_close_until_release,
            )
        {
            return false;
        }
        if route == ArrowRoute::Music && Self::audio_file_page_key(key) {
            return matches!(self.items.get(idx), Some(GridItem::Audio(_)))
                && !self.music_fullscreen_editor_or_modal_blocks_input(ctx, idx)
                && !self.fs_navigation_front_menu_presented(ctx);
        }
        if matches!(route, ArrowRoute::EguiVideo | ArrowRoute::Music)
            && !(key == KeyAction::VideoToggleAudioMode
                && route == ArrowRoute::Music
                && matches!(self.items.get(idx), Some(GridItem::Audio(_))))
            && !self.assigned_egui_video_owner_allowed(ctx, idx, key, false)
        {
            return false;
        }
        if key == KeyAction::VideoToggleAudioMode
            && route == ArrowRoute::Music
            && (self.fs_context_menu_idx.is_some()
                || self.music_fullscreen_editor_or_modal_blocks_input(ctx, idx))
        {
            return false;
        }
        let surface = match route {
            ArrowRoute::Image | ArrowRoute::Animation => {
                crate::app::assigned_action::AssignedSurface::Image
            }
            ArrowRoute::EguiVideo => crate::app::assigned_action::AssignedSurface::EguiVideo,
            ArrowRoute::Music => crate::app::assigned_action::AssignedSurface::Music,
            ArrowRoute::NativeVideo => crate::app::assigned_action::AssignedSurface::NativeVideo,
        };
        self.image_action_context_allowed(ctx, idx, key, surface, false)
    }
    pub(crate) fn arrow_has_owner(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        route: ArrowRoute,
        key: KeyName,
    ) -> bool {
        if self.keymap.plain_arrow_candidates(key).is_empty()
            || !self.keymap.plain_arrow_press_in_pass(ctx, key)
        {
            return false;
        }
        if self.any_modal_dialog_open_for_fullscreen_keys() {
            return false;
        }
        let mut index = 0;
        while let Some(action) = self.keymap.plain_arrow_candidates(key).get(index).copied() {
            index += 1;
            if self.arrow_action_state_allowed(idx, route, action)
                && !self.arrow_preempted_by_tile(route, key, action)
                && self.arrow_action_owner_allowed(ctx, idx, route, action)
            {
                return true;
            }
        }
        false
    }
    pub(crate) fn arrow_help_for_viewer(
        &self,
        keys: &str,
        fallback: &str,
        route: ArrowRoute,
    ) -> Vec<(String, String)> {
        self.keymap
            .arrow_help_rows_with(keys, fallback, |direction, action| {
                self.arrow_help_action_allowed(route, direction, action)
            })
    }
    pub(crate) fn arrow_help_action_allowed(
        &self,
        route: ArrowRoute,
        direction: KeyName,
        action: KeyAction,
    ) -> bool {
        self.fullscreen_idx
            .is_some_and(|idx| self.arrow_action_state_allowed(idx, route, action))
            && !self.arrow_preempted_by_tile(route, direction, action)
    }
    fn tile_cursor_owns_direction(&self, route: ArrowRoute, key: KeyName) -> bool {
        #[cfg(windows)]
        return self.video_tile_mode_active
            && matches!(route, ArrowRoute::EguiVideo | ArrowRoute::NativeVideo)
            && matches!(key, KeyName::Left | KeyName::Right);
        #[cfg(not(windows))]
        {
            let _ = (route, key);
            false
        }
    }
    fn arrow_preempted_by_tile(
        &self,
        route: ArrowRoute,
        direction: KeyName,
        action: KeyAction,
    ) -> bool {
        self.tile_cursor_owns_direction(route, direction)
            && !Self::arrow_action_before_tile(route, action)
    }
    pub(crate) fn arrow_action_before_tile(route: ArrowRoute, key: KeyAction) -> bool {
        use KeyAction::*;
        if Self::CVD_SIM_ACTIONS.contains(&key)
            || crate::app::operation_script_runtime::script_slot_number(key).is_some()
            || matches!(
                key,
                ToggleAlwaysOnTop
                    | ToggleDetachedViewerMode
                    | HelpShowContextShortcuts
                    | FsOpenFolderInExplorer
                    | FsMinimizeWindow
                    | FsQuitApplication
                    | FsOpenFavoritePicker
                    | FsZoomModeToggle
                    | ClearVideoMediaMemory
                    | ClearBookResumePositions
            )
        {
            return true;
        }
        if route == ArrowRoute::EguiVideo {
            return crate::keymap::VIDEO_ADJUST_SLOT_ACTIONS.contains(&key)
                || matches!(
                    key,
                    VideoToggleAudioMode
                        | VideoNextAudioTrack
                        | VideoRotateCw
                        | VideoRotateCcw
                        | VideoSpeedUp
                        | VideoSpeedDown
                        | VideoSpeedFineUp
                        | VideoSpeedFineDown
                        | VideoSpeedReset
                        | VideoSpeedCycle
                        | FsToggleWindowMode
                        | VideoCloseFullscreen
                        | VideoExternalPlayer
                        | VideoPlayPause
                        | FsPanorama
                        | FsDisplayMirrorToggle
                );
        }
        key.context() == crate::keymap::KeyContext::Rating
            || crate::keymap::VIDEO_ADJUST_SLOT_ACTIONS.contains(&key)
            || matches!(
                key,
                VideoCloseFullscreen
                    | VideoExternalPlayer
                    | VideoPlayPause
                    | FsToggleMetadata
                    | FsBackToList
                    | VideoSeekStart
                    | VideoRotateCw
                    | VideoRotateCcw
                    | FsDisplayMirrorToggle
                    | FsToggleWindowMode
                    | FsPanoramaProjection
                    | FsPanorama
            )
    }
    pub(crate) fn scrub_zoom_canvas_allowed(&self, idx: usize) -> bool {
        !self.analysis_mode
            && !matches!(
                self.items.get(idx),
                Some(GridItem::Video(_) | GridItem::Audio(_))
            )
            && !self.fs_music_view_active(idx)
            && self.page_overview.session().is_none()
            && !self.is_overlay_edit_mode_active()
            && !self.view_trim_mode
            && matches!(
                self.items.get(idx),
                Some(GridItem::Image(_) | GridItem::ZipImage { .. } | GridItem::PdfPage { .. })
            )
    }
    fn arrow_page_overview_available(&self, idx: usize) -> bool {
        if self.fs_navigation_sequence_blocks_new_target()
            || self.page_turn_barrier_active()
            || self.page_overview_unavailable_before_seek(false).is_some()
            || !self.fullscreen_seek_overlay_state_allowed(idx, false)
        {
            return false;
        }
        let order = self.viewer_navigation_order(idx);
        if std::ptr::eq(order, self.viewer_sequence_order())
            && self.viewer_navigation_caches.source == Some(self.viewer_navigation_source())
            && self.viewer_navigation_caches.fs_seek_info(idx).is_some()
        {
            return true;
        }
        let images = crate::ui_helpers::still_image_display_indices(&self.items, order);
        images.contains(&idx)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    struct InputCleanup;
    impl Drop for InputCleanup {
        fn drop(&mut self) {
            crate::key_input::clear_test_synthetic_input();
            crate::key_input::clear_test_frame();
        }
    }
    fn map(action: KeyAction, key: KeyName) -> crate::keymap::Keymap {
        let empty: Vec<String> = Vec::new();
        let chosen = vec![Chord::key(key).settings_name()];
        crate::keymap::Keymap::from_resolved_overrides([
            (KeyAction::VideoPrevFile, empty.as_slice()),
            (KeyAction::VideoNextFile, empty.as_slice()),
            (action, chosen.as_slice()),
        ])
    }
    fn route_fixture(route: ArrowRoute) -> (egui::Context, crate::app::AppTestEnvForTest) {
        let ctx = egui::Context::default();
        crate::key_input::install_synthetic_input_plugin(&ctx);
        let mut app = super::super::assigned_image_action_tests::ready(&ctx, KeyAction::FsZoomIn);
        if matches!(
            route,
            ArrowRoute::EguiVideo | ArrowRoute::NativeVideo | ArrowRoute::Music
        ) {
            let path = app.tmp.path().join(if route == ArrowRoute::Music {
                "matrix.flac"
            } else {
                "matrix.mp4"
            });
            app.items[1] = if route == ArrowRoute::Music {
                GridItem::Audio(path.clone())
            } else {
                GridItem::Video(path.clone())
            };
            let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
            if route != ArrowRoute::NativeVideo {
                drop(player.take_native_output());
            }
            app.fs_cache.insert(
                1,
                FsCacheEntry::Video {
                    player: Box::new(player),
                    load_seq: 0,
                },
            );
        } else if route == ArrowRoute::Animation {
            let pixels = Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::WHITE));
            let tex = ctx.load_texture(
                "arrow-matrix-animation",
                pixels.clone(),
                egui::TextureOptions::LINEAR,
            );
            app.fs_cache.insert(
                1,
                FsCacheEntry::Animated {
                    frames: vec![(tex.clone(), 0.1), (tex, 0.1)],
                    frame_pixels: vec![pixels.clone(), pixels],
                    current_frame: 0,
                    playback: crate::fs_animation::AnimationPlayback::Paused,
                    stream: None,
                    source_dims: Some([2, 2]),
                    load_seq: 1,
                },
            );
        }
        app.rebuild_page_identities_for_test();
        assert_eq!(
            if route == ArrowRoute::NativeVideo {
                assert!(app.native_video_assigned_surface(1));
                ArrowRoute::NativeVideo
            } else {
                app.arrow_route(1)
            },
            route
        );
        (ctx, app)
    }
    crate::test_parts::in_parts!(arrow_owner_1212_candidates => candidates_part [p00 p01 p02 p03 p04 p05 p06 p07 p08 p09 p10 p11 p12 p13 p14 p15]);
    fn candidates_part(part: usize, parts: usize) {
        let mut failures = Vec::new();
        for route in [
            ArrowRoute::Image,
            ArrowRoute::Animation,
            ArrowRoute::EguiVideo,
            ArrowRoute::NativeVideo,
            ArrowRoute::Music,
        ] {
            let (_ctx, mut app) = route_fixture(route);
            for action in crate::test_parts::rows_of(KeyAction::all().iter().copied(), part, parts)
            {
                for key in [KeyName::Left, KeyName::Right, KeyName::Up, KeyName::Down] {
                    app.keymap = map(action, key);
                    let cached = app.keymap.plain_arrow_candidates(key).contains(&action);
                    let expected = app
                        .keymap
                        .effective_chords(action)
                        .contains(&Chord::key(key));
                    if cached != expected {
                        failures.push(format!(
                            "{action:?}/{key:?}/{route:?}: cache={cached} state={expected}"
                        ));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
    crate::test_parts::in_parts!(arrow_owner_1212_image_rotation_page_and_scrub_beat_fixed_navigation => image_effect_part [p0 p1 p2]);
    fn image_effect_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let mut failures = Vec::new();
        for action in crate::test_parts::rows_of(
            [
                KeyAction::FsRotateCw,
                KeyAction::FsPageNext,
                KeyAction::FsScrubZoomHold,
            ],
            part,
            parts,
        ) {
            let ctx = egui::Context::default();
            crate::key_input::install_synthetic_input_plugin(&ctx);
            let mut app = super::super::assigned_image_action_tests::ready(&ctx, action);
            app.keymap = map(action, KeyName::Right);
            let before = app.get_rotation(1);
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    let result = app.handle_fs_key_input(ctx, 1, false);
                    let worked = match action {
                        KeyAction::FsPageNext => !result.page_nav.is_none(),
                        KeyAction::FsRotateCw => {
                            result.page_nav.is_none() && app.get_rotation(1) != before
                        }
                        _ => result.page_nav.is_none() && app.scrub_zoom_canvas_allowed(1),
                    };
                    if !worked {
                        failures.push(format!("{action:?}: fixed/result arbitration"));
                    }
                },
            )
            .drop_without_applying_deltas();
            crate::key_input::clear_test_frame();
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
    crate::test_parts::in_parts!(arrow_owner_1212_slider_focus_from_previous_pass_keeps_value_page_rotation_and_undo => slider_part [p0 p1 p2 p3 p4 p5]);
    fn slider_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let rows = [
            KeyAction::HelpShowContextShortcuts,
            KeyAction::FsRotateCw,
            KeyAction::UndoLastAction,
        ]
        .into_iter()
        .flat_map(|action| {
            [false, true]
                .into_iter()
                .map(move |native| (action, native))
        });
        for (action, native) in crate::test_parts::rows_of(rows, part, parts) {
            let ctx = egui::Context::default();
            crate::key_input::install_synthetic_input_plugin(&ctx);
            let mut app = super::super::assigned_image_action_tests::ready(&ctx, action);
            app.keymap = map(action, KeyName::Right);
            let before = app.get_rotation(1);
            let mut value = 0.5f32;
            let mut widget = None;
            crate::test_ui::run_1212_ui(
                &ctx,
                egui::RawInput {
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    let response = ui.add(egui::Slider::new(&mut value, 0.0..=1.0));
                    response.request_focus();
                    widget = Some(response.id);
                },
            )
            .drop_without_applying_deltas();
            let (_, effects) =
                crate::ui_fullscreen::root_key_effect_probe::capture_admissions(|| {
                    crate::test_ui::run_1212_ui(
                        &ctx,
                        egui::RawInput {
                            focused: true,
                            events: vec![egui::Event::Key {
                                key: egui::Key::ArrowRight,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            }],
                            ..Default::default()
                        },
                        |ui| {
                            if native {
                                crate::key_input::set_test_frame(vec![crate::key_input::KeyEdge {
                                    operation_id: crate::key_input::KeyOperationId::unassigned(),
                                    source_hwnd: 0x1212,
                                    source_viewport: egui::ViewportId::ROOT,
                                    virtual_key: 0x27,
                                    scan_code: 0x4D,
                                    extended: true,
                                    pressed: true,
                                    repeat: false,
                                    ctrl: false,
                                    shift: false,
                                    alt: false,
                                }]);
                            }
                            let response = ui.add(egui::Slider::new(&mut value, 0.0..=1.0));
                            assert_eq!(Some(response.id), widget);
                            assert!(response.has_focus());
                            crate::keyboard_input::cache_keyboard_owner(
                                ui.ctx(),
                                crate::keyboard_input::KeyboardOwner::FocusedUi {
                                    viewport: ui.ctx().viewport_id(),
                                    widget_id: response.id,
                                },
                            );
                            assert!(ui.input(|input| input.key_pressed(egui::Key::ArrowRight)
                                && input.key_down(egui::Key::ArrowRight)));
                            if native {
                                assert!(crate::key_input::pressed_key_down(
                                    ui.ctx().viewport_id(),
                                    |edge| edge.virtual_key == 0x27
                                ));
                            }
                            let result = app.handle_fs_key_input(ui.ctx(), 1, false);
                            assert_eq!(result.page_nav, FsPageNav::Delta(1));
                            assert_eq!(app.get_rotation(1), before);
                        },
                    )
                    .drop_without_applying_deltas();
                });
            assert!(value > 0.5, "{action:?}: slider did not consume arrow");
            assert!(
                !effects
                    .iter()
                    .any(|effect| effect == "admit:UndoLastAction"),
                "slider-owned arrow must not reach undo"
            );
            crate::key_input::clear_test_frame();
        }
    }
    crate::test_parts::in_parts!(arrow_owner_1212_egui_video_audio_mode_and_music_volume_replace_seek => media_volume_part [p0 p1 p2]);
    fn media_volume_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let mut failures = Vec::new();
        for surface in crate::test_parts::rows_of(0..3, part, parts) {
            let ctx = egui::Context::default();
            crate::key_input::install_synthetic_input_plugin(&ctx);
            let mut app =
                super::super::assigned_image_action_tests::ready(&ctx, KeyAction::VideoVolumeUp);
            let path = app.tmp.path().join(if surface == 2 {
                "arrow.flac"
            } else {
                "arrow.mp4"
            });
            app.items[1] = if surface == 2 {
                GridItem::Audio(path.clone())
            } else {
                GridItem::Video(path.clone())
            };
            app.rebuild_page_identities_for_test();
            let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
            drop(player.take_native_output());
            player.set_position_for_test(100.0);
            player.set_duration_for_test(300.0);
            player.set_volume(0.5);
            app.fs_cache.insert(
                1,
                FsCacheEntry::Video {
                    player: Box::new(player),
                    load_seq: 0,
                },
            );
            if surface == 1 {
                app.video_audio_mode = Some(1);
            }
            app.keymap = map(KeyAction::VideoVolumeUp, KeyName::Right);
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    app.handle_fs_key_input(ctx, 1, false);
                },
            )
            .drop_without_applying_deltas();
            let player = app.fs_video_player(1).unwrap();
            if player.volume() <= 0.5 || player.position() != 100.0 {
                failures.push(format!(
                    "VideoVolumeUp/surface={surface}: volume={} position={}",
                    player.volume(),
                    player.position()
                ));
            }
            crate::key_input::clear_test_frame();
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
    #[test]
    fn arrow_owner_1212_state_conditions_have_both_outcomes_and_hold_ignores_owner() {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let ctx = egui::Context::default();
        crate::key_input::install_synthetic_input_plugin(&ctx);
        let mut app = super::super::assigned_image_action_tests::ready(
            &ctx,
            KeyAction::FsContinuousScrollForward,
        );
        for continuous in [false, true] {
            app.reading_flow = if continuous {
                ReadingFlow::Vertical
            } else {
                ReadingFlow::Paged
            };
            assert_eq!(
                app.arrow_action_state_allowed(
                    1,
                    ArrowRoute::Image,
                    KeyAction::FsContinuousScrollForward
                ),
                continuous
            );
            assert_eq!(
                app.arrow_action_state_allowed(
                    1,
                    ArrowRoute::Image,
                    KeyAction::FsFixedJumpNextNoRtl
                ),
                !continuous
            );
        }
        for flat in [false, true] {
            app.stack_showing_flat = flat;
            assert_eq!(
                app.arrow_action_state_allowed(1, ArrowRoute::Image, KeyAction::FsStackJumpNext),
                flat
            );
        }
        for analysis in [false, true] {
            app.analysis_mode = analysis;
            assert_eq!(
                app.arrow_action_state_allowed(1, ArrowRoute::Image, KeyAction::FsScrubZoomHold),
                !analysis
            );
        }
        app.analysis_mode = false;
        app.keymap = map(KeyAction::FsRotateCw, KeyName::Right);
        for owner in [
            None,
            Some(crate::keyboard_input::KeyboardOwner::Modal),
            Some(crate::keyboard_input::KeyboardOwner::TextInput {
                viewport: egui::ViewportId::ROOT,
                widget_id: egui::Id::unique("owner-text"),
                phase: crate::keyboard_input::TextInputPhase::Focused,
            }),
            Some(crate::keyboard_input::KeyboardOwner::FocusedUi {
                viewport: egui::ViewportId::ROOT,
                widget_id: egui::Id::unique("owner-widget"),
            }),
        ] {
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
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
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    assert!(ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)));
                    app.show_context_shortcuts_help = false;
                    app.show_preferences =
                        owner == Some(crate::keyboard_input::KeyboardOwner::Modal);
                    if app.show_preferences {
                        app.show_context_shortcuts_help = true;
                        app.show_context_shortcuts_dialog(ctx);
                        app.keyboard_owner_for_pass(ctx);
                    } else if let Some(owner) = owner {
                        crate::keyboard_input::cache_keyboard_owner(ctx, owner);
                    } else {
                        app.keyboard_owner_for_pass(ctx);
                    }
                    assert!(app.arrow_state_owner(1, ArrowRoute::Image, KeyName::Right));
                    assert_eq!(
                        app.arrow_has_owner(ctx, 1, ArrowRoute::Image, KeyName::Right),
                        owner.is_none(),
                        "{owner:?}"
                    );
                    assert!(!app.fs_page_turn_chord_is_unambiguous(Chord::key(KeyName::Right)));
                },
            )
            .drop_without_applying_deltas();
            crate::key_input::clear_test_frame();
        }
    }

    crate::test_parts::in_parts!(arrow_owner_1212_real_modal_blocks_rotation_and_fixed_navigation => real_modal_part [image egui_video music]);
    fn real_modal_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        for route in crate::test_parts::rows_of(
            [ArrowRoute::Image, ArrowRoute::EguiVideo, ArrowRoute::Music],
            part,
            parts,
        ) {
            let (ctx, mut app) = route_fixture(route);
            let action = if route == ArrowRoute::Image {
                KeyAction::FsRotateCw
            } else {
                KeyAction::VideoRotateCw
            };
            app.keymap = map(action, KeyName::Right);
            if route != ArrowRoute::Image {
                app.fs_video_player(1).unwrap().set_position_for_test(100.);
                {
                    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&1) else {
                        panic!("video fixture");
                    };
                    player.set_duration_for_test(300.);
                }
            }
            app.show_context_shortcuts_help = true;
            let raw = |pressed| egui::RawInput {
                focused: true,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 400.),
                )),
                events: vec![egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            crate::test_ui::run_1212_pass(&ctx, raw(false), |ctx| {
                app.show_context_shortcuts_dialog(ctx)
            })
            .drop_without_applying_deltas();
            assert!(
                app.show_context_shortcuts_help && app.any_modal_dialog_open_for_fullscreen_keys()
            );
            let rotation = app.get_rotation(1);
            crate::test_ui::run_1212_pass(&ctx, raw(true), |ctx| {
                let result = app.handle_fs_key_input(ctx, 1, false);
                assert!(
                    result.page_nav.is_none()
                        && result.jump_to.is_none()
                        && result.ctrl_nav.is_none()
                        && result.book_nav.is_none()
                );
                assert!(!result.close && !result.close_to_page_list);
                assert_eq!(app.get_rotation(1), rotation);
                assert_eq!(app.fullscreen_idx, Some(1));
                if route != ArrowRoute::Image {
                    assert_eq!(app.fs_video_player(1).unwrap().position(), 100.);
                }
            })
            .drop_without_applying_deltas();
        }
    }
    #[test]
    fn arrow_owner_1212_exit_share_still_uses_raw_reserved_conflicts() {
        let ctx = egui::Context::default();
        crate::key_input::install_synthetic_input_plugin(&ctx);
        let mut app = super::super::assigned_image_action_tests::ready(&ctx, KeyAction::FsClose);
        app.keymap = map(KeyAction::FsClose, KeyName::Right);
        assert!(app.fs_exit_binding_share().fs_close_shared);
        assert!(
            !app.keymap
                .presented_binding_conflicts()
                .iter()
                .any(|c| c.reserved_kind
                    == Some(crate::keymap::ReservedBindingKind::PlainArrowNavigation))
        );
    }
    crate::test_parts::in_parts!(arrow_owner_1212_shift_and_rtl_fixed_results_match_without_an_owner => shift_rtl_part [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15]);
    fn shift_rtl_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let rows = [false, true].into_iter().flat_map(|shift| {
            [false, true].into_iter().flat_map(move |rtl| {
                [false, true]
                    .into_iter()
                    .map(move |rebound| (shift, rtl, rebound))
            })
        });
        let rows = rows.flat_map(|row| {
            [false, true]
                .into_iter()
                .map(move |clear_jump| (row, clear_jump))
        });
        for ((shift, rtl, rebound), clear_jump) in crate::test_parts::rows_of(rows, part, parts) {
            let ctx = egui::Context::default();
            crate::key_input::install_synthetic_input_plugin(&ctx);
            let mut app =
                super::super::assigned_image_action_tests::ready(&ctx, KeyAction::FsRotateCw);
            if rtl {
                app.reading_direction = ReadingDirection::Rtl;
            }
            app.keymap = map(
                KeyAction::FsRotateCw,
                if rebound {
                    if shift { KeyName::Right } else { KeyName::Left }
                } else {
                    KeyName::F16
                },
            );
            if clear_jump {
                let action = if rebound {
                    if shift { KeyName::Right } else { KeyName::Left }
                } else {
                    KeyName::F16
                };
                let binding = [Chord::key(action).settings_name()];
                let empty: Vec<String> = Vec::new();
                app.keymap = crate::keymap::Keymap::from_resolved_overrides([
                    (KeyAction::FsRotateCw, binding.as_slice()),
                    (KeyAction::FsFixedJumpNext, empty.as_slice()),
                ]);
            }
            let jump = app.fullscreen_large_jump_target(1, !rtl);
            assert_eq!(app.spread_mode, SpreadMode::Single);
            let expected = FsPageNavRequest::from(FsPageNav::Delta(if rtl { -1 } else { 1 }));
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers {
                            shift,
                            ..Default::default()
                        },
                    }],
                    ..Default::default()
                },
                |ctx| {
                    let result = app.handle_fs_key_input(ctx, 1, false);
                    if shift && !clear_jump {
                        assert!(result.page_nav.is_none());
                        assert_eq!(result.jump_to, jump);
                        assert!(jump.is_some());
                        return;
                    }
                    assert!(
                        !result.page_nav.is_none(),
                        "shift={shift} rtl={rtl} rebound={rebound}"
                    );
                    assert_eq!(
                        result.page_nav, expected,
                        "shift={shift} rtl={rtl} rebound={rebound}"
                    );
                    assert!(
                        result.jump_to.is_none()
                            && result.ctrl_nav.is_none()
                            && result.book_nav.is_none()
                    );
                },
            )
            .drop_without_applying_deltas();
        }
    }
    // Independent physical-receiver table: columns image/animation/egui/native/music.
    const RECEIVERS: &[(KeyAction, [bool; 5])] = &[
        (KeyAction::VideoCapture, [false, false, true, true, false]),
        (
            KeyAction::VideoAddToActiveBook,
            [false, false, true, true, false],
        ),
        (KeyAction::VideoPin, [false, false, true, true, false]),
        (KeyAction::VideoTileMode, [false, false, true, true, false]),
        (
            KeyAction::VideoExternalPlayer,
            [false, false, true, true, false],
        ),
        (KeyAction::VideoPlayPause, [false, true, true, true, true]),
        (KeyAction::UndoLastAction, [true, true, true, false, true]),
        (KeyAction::FsClose, [true, false, false, false, false]),
        (KeyAction::FsSpaceCheck, [true, false, false, false, false]),
        (KeyAction::FsToggleMetadata, [true, true, false, true, true]),
        (KeyAction::VideoVolumeUp, [false, false, true, true, true]),
        (KeyAction::VideoMute, [false, false, true, true, true]),
        (KeyAction::VideoBookmark, [false, false, true, true, true]),
    ];
    crate::test_parts::in_parts!(arrow_owner_1212_receivers => receivers_part [image animation egui native music]);
    fn receivers_part(part: usize, parts: usize) {
        let routes = [
            ArrowRoute::Image,
            ArrowRoute::Animation,
            ArrowRoute::EguiVideo,
            ArrowRoute::NativeVideo,
            ArrowRoute::Music,
        ];
        let mut failures = Vec::new();
        for (route_index, route) in
            crate::test_parts::rows_of(routes.into_iter().enumerate(), part, parts)
        {
            let (_ctx, app) = route_fixture(route);
            for (action, receivers) in RECEIVERS {
                if app.arrow_action_state_allowed(1, route, *action) != receivers[route_index] {
                    failures.push(format!(
                        "{action:?}/{route:?}: receiver differs from physical table"
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
    #[test]
    fn arrow_owner_1212_absent_and_shifted_edges_do_not_query_owners() {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let ctx = egui::Context::default();
        crate::key_input::install_synthetic_input_plugin(&ctx);
        let mut app = super::super::assigned_image_action_tests::ready(&ctx, KeyAction::FsClose);
        app.keymap = map(KeyAction::FsClose, KeyName::Right);
        for shift in [false, true] {
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    events: if shift {
                        vec![egui::Event::Key {
                            key: egui::Key::ArrowRight,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::SHIFT,
                        }]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
                |ctx| {
                    assert!(!app.keymap.plain_arrow_press_in_pass(ctx, KeyName::Right));
                    assert!(!app.arrow_has_owner(ctx, 1, ArrowRoute::Image, KeyName::Right));
                },
            )
            .drop_without_applying_deltas();
        }
    }
    #[test]
    fn arrow_owner_1212_animation_hold_uses_key_admission() {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let (_ctx, mut app) = route_fixture(ArrowRoute::Animation);
        app.keymap = map(KeyAction::VideoPlayPause, KeyName::Right);
        assert!(app.arrow_state_owner(1, ArrowRoute::Animation, KeyName::Right));
        assert!(!app.fs_page_turn_chord_is_unambiguous(Chord::key(KeyName::Right)));
    }
    #[test]
    fn arrow_owner_1212_close_suppression_uses_key_admission() {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let ctx = egui::Context::default();
        crate::key_input::install_synthetic_input_plugin(&ctx);
        let mut app = super::super::assigned_image_action_tests::ready(&ctx, KeyAction::FsClose);
        app.keymap = map(KeyAction::FsClose, KeyName::Right);
        crate::test_ui::run_1212_pass(
            &ctx,
            egui::RawInput {
                focused: true,
                events: vec![
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ctx| {
                app.fs_suppress_enter_close_until_release = true;
                app.keyboard_owner_for_pass(ctx);
                assert!(!app.arrow_has_owner(ctx, 1, ArrowRoute::Image, KeyName::Right));
                let result = app.handle_fs_key_input(ctx, 1, false);
                assert!(!result.close);
                assert!(!result.page_nav.is_none());
            },
        )
        .drop_without_applying_deltas();
    }

    #[test]
    fn arrow_owner_1212_egui_undo_reaches_real_history_handler_before_seek() {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let (ctx, mut app) = route_fixture(ArrowRoute::EguiVideo);
        app.keymap = map(KeyAction::UndoLastAction, KeyName::Right);
        let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture_admissions(|| {
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    app.handle_fs_key_input(ctx, 1, false);
                },
            )
            .drop_without_applying_deltas();
        });
        assert!(
            effects
                .iter()
                .any(|effect| effect == "admit:UndoLastAction"),
            "{effects:?}"
        );
    }
    crate::test_parts::in_parts!(arrow_owner_1212_music_non_receivers_retain_the_fixed_seek => music_non_receivers_part [p0 p1 p2 p3 p4 p5 p6 p7]);
    fn music_non_receivers_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let mut failures = Vec::new();
        for (audio_file, action) in crate::test_parts::rows_of(
            [false, true].into_iter().flat_map(|audio| {
                [
                    KeyAction::VideoCapture,
                    KeyAction::VideoAddToActiveBook,
                    KeyAction::VideoPin,
                    KeyAction::VideoTileMode,
                ]
                .into_iter()
                .map(move |action| (audio, action))
            }),
            part,
            parts,
        ) {
            let (ctx, mut app) = route_fixture(if audio_file {
                ArrowRoute::Music
            } else {
                ArrowRoute::EguiVideo
            });
            if !audio_file {
                app.video_audio_mode = Some(1);
            }
            app.keymap = map(action, KeyName::Right);
            app.fs_video_player(1).unwrap().set_position_for_test(100.);
            {
                let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&1) else {
                    panic!("video fixture");
                };
                player.set_duration_for_test(300.);
            }
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    app.handle_fs_key_input(ctx, 1, false);
                },
            )
            .drop_without_applying_deltas();
            if app.fs_video_player(1).unwrap().position() <= 100. {
                failures.push(format!("{action:?}/audio={audio_file}: fixed seek missing"));
            }
            crate::key_input::clear_test_frame();
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    crate::test_parts::in_parts!(arrow_owner_1212_continuous_binding_and_fixed_down_are_exclusive => continuous_part [p0 p1]);
    fn continuous_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let mut failures = Vec::new();
        for continuous in crate::test_parts::rows_of([false, true], part, parts) {
            let ctx = egui::Context::default();
            crate::key_input::install_synthetic_input_plugin(&ctx);
            let mut app = super::super::assigned_image_action_tests::ready(
                &ctx,
                KeyAction::FsContinuousScrollForward,
            );
            app.keymap = map(KeyAction::FsContinuousScrollForward, KeyName::Down);
            app.reading_flow = if continuous {
                ReadingFlow::Vertical
            } else {
                ReadingFlow::Paged
            };
            let before = app.fs_vertical_scroll;
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 400.),
                    )),
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowDown,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    let result = app.handle_fs_key_input(ctx, 1, false);
                    let scrolled = app.fs_vertical_scroll > before;
                    if scrolled != continuous || result.page_nav.is_none() != continuous {
                        failures.push(format!(
                            "continuous={continuous}: scroll={scrolled}, request={:?}",
                            result.page_nav
                        ));
                    }
                },
            )
            .drop_without_applying_deltas();
            crate::key_input::clear_test_frame();
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
    crate::test_parts::in_parts!(arrow_owner_1212_overview_input_owners_are_checked_only_for_real_input => overview_owners_part [p0 p1]);
    fn overview_owners_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        for blocked in crate::test_parts::rows_of([false, true], part, parts) {
            let (ctx, mut app) = route_fixture(ArrowRoute::Image);
            app.keymap = map(KeyAction::FsPageOverviewToggle, KeyName::Right);
            assert!(app.arrow_state_owner(1, ArrowRoute::Image, KeyName::Right));
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    app.context_menu_idx = blocked.then(|| app.capture_grid_context_menu_owner(0));
                    app.keyboard_owner_for_pass(ctx);
                    assert_eq!(
                        app.arrow_has_owner(ctx, 1, ArrowRoute::Image, KeyName::Right),
                        !blocked
                    );
                    assert!(app.arrow_state_owner(1, ArrowRoute::Image, KeyName::Right));
                },
            )
            .drop_without_applying_deltas();
            crate::key_input::clear_test_frame();
        }
    }
    #[test]
    fn arrow_owner_1212_audio_file_toggle_has_a_receiver_and_no_repeat_fallthrough() {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let (ctx, mut app) = route_fixture(ArrowRoute::Music);
        app.keymap = map(KeyAction::VideoToggleAudioMode, KeyName::Right);
        app.fs_video_player(1).unwrap().set_position_for_test(100.);
        {
            let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&1) else {
                panic!("video fixture");
            };
            player.set_duration_for_test(300.);
        }
        for repeat in [false, true] {
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    app.keyboard_owner_for_pass(ctx);
                    if !repeat {
                        assert!(app.arrow_has_owner(ctx, 1, ArrowRoute::Music, KeyName::Right));
                    }
                    app.handle_fs_key_input(ctx, 1, false);
                },
            )
            .drop_without_applying_deltas();
            assert_eq!(app.video_audio_mode, None);
            assert_eq!(app.fs_video_player(1).unwrap().position(), 100.);
            crate::key_input::clear_test_frame();
        }
    }

    crate::test_parts::in_parts!(arrow_owner_1212_no_repeat_claims_repeats_on_arrows_and_other_keys => repeat_claims_part [p0 p1 p2 p3]);
    fn repeat_claims_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let mut failures = Vec::new();
        for (route, arrow) in crate::test_parts::rows_of(
            [ArrowRoute::EguiVideo, ArrowRoute::Music]
                .into_iter()
                .flat_map(|route| [false, true].into_iter().map(move |arrow| (route, arrow))),
            part,
            parts,
        ) {
            let (ctx, mut app) = route_fixture(route);
            let chord = if arrow { "Right" } else { "F16" };
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "[FsVideo]\nVideoAudioEffectsToggle = {chord}\nVideoMute = {chord}\n"
            ));
            app.fs_video_player(1).unwrap().set_position_for_test(100.);
            {
                let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&1) else {
                    panic!("video fixture");
                };
                player.set_duration_for_test(300.);
            }
            let before = app.audio_effects_bypassed();
            for repeat in [false, true] {
                crate::test_ui::run_1212_pass(
                    &ctx,
                    egui::RawInput {
                        focused: true,
                        events: vec![egui::Event::Key {
                            key: if arrow {
                                egui::Key::ArrowRight
                            } else {
                                egui::Key::F16
                            },
                            physical_key: None,
                            pressed: true,
                            repeat,
                            modifiers: egui::Modifiers::NONE,
                        }],
                        ..Default::default()
                    },
                    |ctx| {
                        assert_eq!(
                            ctx.input(|input| input.events.iter().find_map(|event| match event {
                                egui::Event::Key { repeat, .. } => Some(*repeat),
                                _ => None,
                            })),
                            Some(repeat)
                        );
                        app.handle_fs_key_input(ctx, 1, false);
                    },
                )
                .drop_without_applying_deltas();
                if app.audio_effects_bypassed() == before
                    || app.fs_video_player(1).unwrap().is_muted()
                    || app.fs_video_player(1).unwrap().position() != 100.
                {
                    failures.push(format!("{route:?}/arrow={arrow}/repeat={repeat}: first effect or repeat consumption differs"));
                }
                crate::key_input::clear_test_frame();
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn arrow_owner_1212_egui_tile_cursor_keeps_priority_over_late_volume() {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let (ctx, mut app) = route_fixture(ArrowRoute::EguiVideo);
        app.keymap = map(KeyAction::VideoVolumeUp, KeyName::Right);
        let path = app.fs_video_player(1).unwrap().path().clone();
        app.fs_video_player(1).unwrap().set_volume(0.5);
        app.video_tile_mode_active = true;
        assert!(!app.arrow_state_owner(1, ArrowRoute::EguiVideo, KeyName::Right));
        app.video_tile_state = Some(crate::ui_video_tile::VideoTileState {
            video_path: path.clone(),
            interval_secs: 20.,
            worker: crate::video::tile_thumbnails::TileThumbnailWorker::spawn(
                path,
                vec![],
                1,
                1,
                false,
                None,
                0,
            ),
            timestamps: vec![0., 20., 40., 60.],
            tile_w: 160,
            tile_h: 90,
            columns: 4,
            selected_idx: 0,
        });
        crate::test_ui::run_1212_pass(
            &ctx,
            egui::RawInput {
                focused: true,
                events: vec![egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                app.handle_fs_key_input(ctx, 1, false);
            },
        )
        .drop_without_applying_deltas();
        assert_eq!(app.video_tile_state.as_ref().unwrap().selected_idx, 1);
        assert_eq!(app.fs_video_player(1).unwrap().volume(), 0.5);
    }
    crate::test_parts::in_parts!(arrow_owner_1212_tile_priority_matches_each_handler_order => tile_handler_part [p0 p1 p2 p3 p4 p5]);
    fn tile_handler_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let rows = [
            (KeyAction::VideoSpeedUp, true, false),
            (KeyAction::VideoSpeedFineUp, true, false),
            (KeyAction::VideoSpeedFineDown, true, false),
            (KeyAction::VideoToggleAudioMode, true, false),
            (KeyAction::VideoPlayPause, true, true),
            (KeyAction::VideoVolumeUp, false, false),
            (KeyAction::VideoRotateCw, true, true),
            (KeyAction::RatingItem3, false, true),
        ];
        for (action, egui, native) in crate::test_parts::rows_of(rows, part, parts) {
            for route in [ArrowRoute::EguiVideo, ArrowRoute::NativeVideo] {
                let (ctx, mut app) = route_fixture(route);
                if route == ArrowRoute::EguiVideo && action == KeyAction::VideoToggleAudioMode {
                    let path = app.items[1].file_operation_path().unwrap().to_path_buf();
                    let player =
                        crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
                    player.set_native_presenter_hwnd_for_test(0x1234);
                    player.set_native_presenter_hidden_for_test(true);
                    app.fs_cache.insert(
                        1,
                        FsCacheEntry::Video {
                            player: Box::new(player),
                            load_seq: 0,
                        },
                    );
                    assert_eq!(
                        app.assigned_surface(&ctx, crate::keymap::OperationScreenId::Video),
                        crate::app::assigned_action::AssignedSurface::EguiVideo
                    );
                    assert_ne!(app.fs_video_player(1).unwrap().native_presenter_hwnd(), 0);
                }
                app.keymap = map(action, KeyName::Right);
                let path = app.fs_video_player(1).unwrap().path().clone();
                app.fs_video_player(1).unwrap().set_volume(0.5);
                app.fs_video_player(1).unwrap().set_playback_speed(1.0);
                app.video_tile_mode_active = true;
                app.video_tile_state = Some(crate::ui_video_tile::VideoTileState {
                    video_path: path.clone(),
                    interval_secs: 20.,
                    worker: crate::video::tile_thumbnails::TileThumbnailWorker::spawn(
                        path,
                        vec![],
                        1,
                        1,
                        false,
                        None,
                        0,
                    ),
                    timestamps: vec![0., 20., 40., 60.],
                    tile_w: 160,
                    tile_h: 90,
                    columns: 4,
                    selected_idx: 0,
                });
                crate::test_ui::run_1212_pass(
                    &ctx,
                    egui::RawInput {
                        focused: true,
                        events: vec![egui::Event::Key {
                            key: egui::Key::ArrowRight,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Default::default(),
                        }],
                        ..Default::default()
                    },
                    |ctx| {
                        app.keyboard_owner_for_pass(ctx);
                        let before = (
                            app.fs_video_player(1).unwrap().playback_speed(),
                            app.video_audio_mode,
                            app.fs_video_player(1).unwrap().intent_playing(),
                            app.fs_video_player(1).unwrap().volume(),
                            app.video_user_rotation_for_idx(1),
                            app.get_rating(1),
                        );
                        if route == ArrowRoute::NativeVideo {
                            app.dispatch_native_video_key_event(
                                ctx,
                                1,
                                crate::video::native_window::NativeVideoKeyEvent {
                                    receipt: crate::mouse_seek_debug::test_receipt(1214),
                                    virtual_key: 0x27,
                                    scan_code: 0,
                                    extended: true,
                                    shift: false,
                                    ctrl: false,
                                    alt: false,
                                    repeat: false,
                                },
                            );
                        } else {
                            app.handle_fs_key_input(ctx, 1, false);
                        }
                        let worked = match action {
                            KeyAction::VideoSpeedUp
                            | KeyAction::VideoSpeedFineUp
                            | KeyAction::VideoSpeedFineDown => {
                                app.fs_video_player(1).unwrap().playback_speed() != before.0
                            }
                            KeyAction::VideoToggleAudioMode => app.video_audio_mode != before.1,
                            KeyAction::VideoPlayPause => {
                                app.fs_video_player(1).unwrap().intent_playing() != before.2
                            }
                            KeyAction::VideoVolumeUp => {
                                app.fs_video_player(1).unwrap().volume() != before.3
                            }
                            KeyAction::VideoRotateCw => {
                                app.video_user_rotation_for_idx(1) != before.4
                            }
                            KeyAction::RatingItem3 => app.get_rating(1) != before.5,
                            _ => unreachable!(),
                        };
                        let expected = if route == ArrowRoute::NativeVideo {
                            native
                        } else {
                            egui
                        };
                        assert_eq!(worked, expected, "{route:?}/{action:?}: operation result");
                        if expected {
                            match action {
                                KeyAction::VideoSpeedUp => assert_eq!(
                                    app.fs_video_player(1).unwrap().playback_speed(),
                                    1.25
                                ),
                                KeyAction::VideoSpeedFineUp => assert_eq!(
                                    app.fs_video_player(1).unwrap().playback_speed(),
                                    1.05
                                ),
                                KeyAction::VideoSpeedFineDown => assert_eq!(
                                    app.fs_video_player(1).unwrap().playback_speed(),
                                    0.95
                                ),
                                KeyAction::VideoToggleAudioMode => {
                                    assert_eq!(app.video_audio_mode, Some(1))
                                }
                                KeyAction::VideoPlayPause => {
                                    assert!(app.fs_video_player(1).unwrap().intent_playing())
                                }
                                KeyAction::VideoRotateCw => assert_eq!(
                                    app.video_user_rotation_for_idx(1),
                                    crate::rotation_db::Rotation::Cw90
                                ),
                                KeyAction::RatingItem3 => assert_eq!(app.get_rating(1), 3),
                                _ => unreachable!(),
                            }
                        }
                        let cursor = app
                            .video_tile_state
                            .as_ref()
                            .map(|tiles| tiles.selected_idx);
                        if expected
                            && matches!(
                                action,
                                KeyAction::VideoToggleAudioMode | KeyAction::VideoPlayPause
                            )
                        {
                            assert!(
                                cursor.is_none(),
                                "audio entry and tile playback close the tile surface"
                            );
                        } else {
                            assert_eq!(
                                cursor,
                                Some(usize::from(!expected)),
                                "{route:?}/{action:?}: cursor result"
                            );
                        }
                    },
                )
                .drop_without_applying_deltas();
            }
        }
    }
    crate::test_parts::in_parts!(arrow_owner_1212_all_classifications_match_physical_queries => query_inventory_part [image animation egui native audio audio_mode]);
    fn query_inventory_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        for mode in crate::test_parts::rows_of(0..6, part, parts) {
            let route = [
                ArrowRoute::Image,
                ArrowRoute::Animation,
                ArrowRoute::EguiVideo,
                ArrowRoute::NativeVideo,
                ArrowRoute::Music,
                ArrowRoute::Music,
            ][mode];
            let (ctx, mut app) = route_fixture(if mode == 5 {
                ArrowRoute::EguiVideo
            } else {
                route
            });
            if mode == 5 {
                app.video_audio_mode = Some(1);
            }
            let mut queries = Vec::new();
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 400.),
                    )),
                    events: vec![egui::Event::PointerMoved(egui::pos2(300., 200.))],
                    ..Default::default()
                },
                |ctx| {
                    app.keyboard_owner_for_pass(ctx);
                    queries = if route == ArrowRoute::NativeVideo {
                        app.native_arrow_queries_for_test(ctx, 1)
                    } else {
                        crate::keymap::arrow_query_probe::capture(|| {
                            app.handle_fs_key_input(ctx, 1, false);
                            if matches!(route, ArrowRoute::Image | ArrowRoute::Animation) {
                                app.fs_prev_focused = true;
                                app.original_preview_hold_active(ctx, 1);
                                app.fs_navigator_allowed_for_display_unit(ctx, 1, false);
                                ctx.root_ui(|ui| {
                                    app.draw_fs_loupe_if_active(ui, ctx, ui.max_rect(), 1);
                                    super::super::wheel_frame_tests::actual_merge(
                                        &mut app, ui, false,
                                    );
                                });
                            }
                        })
                    };
                },
            )
            .drop_without_applying_deltas();
            let rows: Vec<_> = KeyAction::all()
                .iter()
                .copied()
                .map(|action| {
                    // Independent exceptions: explicit queried rows without a receiver on this route.
                    const QUERY_ONLY_VIDEO: &[(&[KeyAction], &str)] = &[
                        (
                            &[KeyAction::FsZoomMode],
                            "video/music reads the level only to retire a still zoom latch",
                        ),
                        (
                            &[KeyAction::FsSlideshow],
                            "shared query; image slideshow receiver only",
                        ),
                        (
                            &[KeyAction::FsImageAnalysis],
                            "shared query; image analysis receiver only",
                        ),
                        (
                            &[
                                KeyAction::FsPixelGrid,
                                KeyAction::FsLoupeLockToggle,
                                KeyAction::FsBgCycle,
                            ],
                            "shared query; image pixels, loupe and background only",
                        ),
                        (
                            &[
                                KeyAction::FsEraseMode,
                                KeyAction::FsLocalAdjustMode,
                                KeyAction::FsConcealMode,
                                KeyAction::FsTextMode,
                            ],
                            "shared query; image editor entry only",
                        ),
                        (
                            &[
                                KeyAction::FsApplyErase1,
                                KeyAction::FsApplyErase2,
                                KeyAction::FsApplyConceal1,
                                KeyAction::FsApplyConceal2,
                                KeyAction::FsDeleteEraseMask,
                                KeyAction::FsDeleteConcealMask,
                            ],
                            "shared query; image mask/slot receiver only",
                        ),
                        (
                            &[
                                KeyAction::FsSpreadSingle,
                                KeyAction::FsSpreadLtr,
                                KeyAction::FsSpreadLtrCover,
                                KeyAction::FsSpreadRtl,
                                KeyAction::FsSpreadRtlCover,
                                KeyAction::FsSpreadSplitLtr,
                                KeyAction::FsSpreadSplitRtl,
                                KeyAction::FsViewSpread,
                                KeyAction::FsViewLandscapeSplit,
                            ],
                            "shared query; image page layout only",
                        ),
                        (
                            &[
                                KeyAction::FsReadingFlowCycle,
                                KeyAction::FsReadingDirectionToggle,
                                KeyAction::FsFitModeCycle,
                            ],
                            "shared query; image reading/fit only",
                        ),
                        (
                            &[
                                KeyAction::FsAdjustSlot1,
                                KeyAction::FsAdjustSlot2,
                                KeyAction::FsAdjustSlot3,
                                KeyAction::FsAdjustSlot4,
                                KeyAction::FsAdjustSlot5,
                                KeyAction::FsAdjustSlot6,
                                KeyAction::FsAdjustSlot7,
                                KeyAction::FsAdjustSlot8,
                                KeyAction::FsAdjustSlot9,
                                KeyAction::FsAdjustSlot10,
                                KeyAction::FsAdjustSlotDefault1,
                                KeyAction::FsAdjustSlotDefault2,
                                KeyAction::FsAdjustSlotDefault3,
                                KeyAction::FsAdjustSlotDefault4,
                                KeyAction::FsAdjustSlotDefault5,
                                KeyAction::FsAdjustSlotDefault6,
                                KeyAction::FsAdjustSlotDefault7,
                                KeyAction::FsAdjustSlotDefault8,
                                KeyAction::FsAdjustSlotDefault9,
                                KeyAction::FsAdjustSlotDefault10,
                                KeyAction::FsAdjustCopyGlobalDefaultToFavorite,
                                KeyAction::FsClearAdjust,
                            ],
                            "shared query; image adjustment slot receiver only",
                        ),
                    ];
                    let reason = matches!(route, ArrowRoute::EguiVideo | ArrowRoute::Music)
                        .then(|| {
                            QUERY_ONLY_VIDEO
                                .iter()
                                .find(|(keys, _)| keys.contains(&action))
                                .map(|(_, reason)| *reason)
                        })
                        .flatten();
                    let queried = queries.contains(&action);
                    (action, queried, queried && reason.is_none(), reason)
                })
                .collect();
            assert_eq!(rows.len(), KeyAction::all().len());
            let failures: Vec<_> = rows
                .into_iter()
                .filter_map(|(action, queried, expected, reason)| {
                    (app.arrow_action_state_allowed(1, route, action) != expected)
                        .then(|| format!("{action:?}/{mode}: queried={queried}, expected={expected}, exception={reason:?}"))
                })
                .collect();
            assert!(failures.is_empty(), "{}", failures.join("\n"));
        }
    }
    crate::test_parts::in_parts!(arrow_owner_1212_vst_volume_and_audio_page_receivers => vst_audio_part [vst audio audio_mode]);
    fn vst_audio_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        for mode in crate::test_parts::rows_of(0..3, part, parts) {
            let (ctx, mut app) = route_fixture(if mode == 1 {
                ArrowRoute::Music
            } else {
                ArrowRoute::EguiVideo
            });
            if mode == 2 {
                app.video_audio_mode = Some(1);
            }
            let action = if mode == 0 {
                KeyAction::VideoVolumeUp
            } else {
                KeyAction::FsPageNext
            };
            app.keymap = map(action, KeyName::Right);
            app.show_vst3_manager = mode == 0;
            if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&1) {
                player.set_duration_for_test(300.);
                player.set_position_for_test(100.);
                player.set_volume(0.5);
            }
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    app.keyboard_owner_for_pass(ctx);
                    let route = if mode == 0 {
                        ArrowRoute::EguiVideo
                    } else {
                        ArrowRoute::Music
                    };
                    assert_eq!(
                        app.arrow_has_owner(ctx, 1, route, KeyName::Right),
                        mode != 2
                    );
                    let result = app.handle_fs_key_input(ctx, 1, false);
                    if mode == 0 {
                        assert!(app.fs_video_player(1).unwrap().volume() > 0.5);
                        assert_eq!(app.fs_video_player(1).unwrap().position(), 100.);
                    } else if mode == 1 {
                        assert!(!result.page_nav.is_none());
                        assert_eq!(app.fs_video_player(1).unwrap().position(), 100.);
                    } else {
                        assert!(result.page_nav.is_none());
                        assert!(app.fs_video_player(1).unwrap().position() > 100.);
                    }
                },
            )
            .drop_without_applying_deltas();
        }
    }

    crate::test_parts::in_parts!(arrow_owner_1212_close_stage_and_physical_hold => stage_hold_part [close fixed_hold assigned_hold]);
    fn stage_hold_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        for mode in crate::test_parts::rows_of(0..3, part, parts) {
            let ctx = egui::Context::default();
            crate::key_input::install_synthetic_input_plugin(&ctx);
            let mut app =
                super::super::assigned_image_action_tests::ready(&ctx, KeyAction::FsClose);
            app.keymap = map(
                if mode == 0 {
                    KeyAction::FsClose
                } else {
                    KeyAction::FsScrubZoomHold
                },
                if mode == 1 {
                    KeyName::F16
                } else {
                    KeyName::Right
                },
            );
            crate::key_input::arm_test_synthetic_input(0x1212, egui::ViewportId::ROOT);
            crate::key_input::enqueue_test_synthetic_command(
                crate::key_input::SyntheticKeyCommand::down(
                    std::time::Instant::now(),
                    crate::key_input::SyntheticNavigationKey::Right,
                    crate::key_input::SyntheticModifiers::default(),
                ),
            );
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    ..Default::default()
                },
                |ctx| {
                    assert!(ctx.input(|input| input.key_pressed(egui::Key::ArrowRight)));
                    assert!(ctx.input(|input| input.key_down(egui::Key::ArrowRight)));
                    if mode == 0 {
                        let action = app.handle_fs_key_input(ctx, 1, false);
                        assert!(action.close);
                        assert_eq!(app.fullscreen_idx, Some(1));
                        app.finish_fullscreen_key_action(ctx, 1, action);
                        assert!(app.fullscreen_idx.is_none());
                    } else {
                        assert_eq!(
                            app.fs_page_turn_physical_input_for_frame(ctx, egui::ViewportId::ROOT)
                                .held,
                            mode == 1
                        );
                    }
                },
            )
            .drop_without_applying_deltas();
        }
    }
    crate::test_parts::in_parts!(arrow_owner_1212_edit_nudges_keep_priority => edit_nudge_part [erase conceal local]);
    fn edit_nudge_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        for mode in crate::test_parts::rows_of(0..3, part, parts) {
            let ctx = egui::Context::default();
            crate::key_input::install_synthetic_input_plugin(&ctx);
            let mut app =
                super::super::assigned_image_action_tests::ready(&ctx, KeyAction::FsRotateCw);
            app.keymap = map(KeyAction::FsRotateCw, KeyName::Right);
            let shape = crate::mask_db::Shape::Ellipse {
                op: crate::mask_db::ShapeOp::Add,
                center: (20., 20.),
                rx: 2.,
                ry: 2.,
                rotation_rad: 0.,
            };
            if mode == 0 {
                app.erase_mode = true;
                app.erase_shapes.push(shape);
                app.erase_selected_shape = Some(0);
            } else if mode == 1 {
                app.conceal_mode = true;
                // Entering the tool always fixes both sizes; nudges scale by their ratio.
                app.conceal_mask_size = [80, 120];
                app.conceal_entry_image_size = [80, 120];
                app.conceal_shapes.push(shape);
                app.conceal_selected_shape = Some(0);
            } else {
                let mut mask = local_adjust_core::RasterVectorMask::empty(80, 120);
                mask.shapes.push(local_adjust_core::MaskShape::Ellipse {
                    op: local_adjust_core::ShapeOp::Add,
                    center: [0.5, 0.5],
                    rx: 0.1,
                    ry: 0.1,
                    rotation_rad: 0.,
                });
                app.local_adjust_page_layers.insert(
                    1,
                    Arc::new(vec![local_adjust_core::LocalAdjustmentLayer::new(
                        "arrow",
                        local_adjust_core::LocalMask::RasterVector(mask),
                        local_adjust_core::LocalEffect::None,
                    )]),
                );
                app.local_adjust_selected_layers.insert(1, 0);
                app.local_adjust_selected_shape = Some(0);
                app.local_adjust_mode = true;
                app.local_adjust_mask_edit_target = crate::app::LocalAdjustMaskEditTarget::Base;
            }
            let rotation = app.get_rotation(1);
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    let action = app.handle_fs_key_input(ctx, 1, false);
                    assert!(action.page_nav.is_none());
                    assert_eq!(app.get_rotation(1), rotation);
                },
            )
            .drop_without_applying_deltas();
            let x = if mode == 0 {
                app.erase_shapes[0].center().0
            } else if mode == 1 {
                app.conceal_shapes[0].center().0
            } else {
                let local_adjust_core::LocalMask::RasterVector(mask) =
                    &app.local_adjust_page_layers[&1][0].mask
                else {
                    panic!("local mask");
                };
                mask.shapes[0].center()[0]
            };
            assert!(
                x > if mode == 2 { 0.5 } else { 20. },
                "edit mode {mode} did not nudge"
            );
        }
    }

    crate::test_parts::in_parts!(arrow_owner_1212_overview_preserves_its_own_arrows => overview_arrow_part [embedded fullscreen]);
    fn overview_arrow_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        for separate in crate::test_parts::rows_of([false, true], part, parts) {
            let (ctx, mut app) = route_fixture(ArrowRoute::Image);
            if separate {
                app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
                app.settings.video_in_window_mode = false;
                app.native_video_in_window_active = false;
            }
            app.keymap = map(KeyAction::FsRotateCw, KeyName::Right);
            let rotation = app.get_rotation(1);
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 400.));
            assert!(app.open_page_overview(viewport, Default::default()));
            let before = app.page_overview.session().unwrap().view().cursor;
            let viewport_id = if separate {
                app.fullscreen_viewport_id()
            } else {
                egui::ViewportId::ROOT
            };
            assert!(
                app.reflow_page_overview_to_surface(&ctx, viewport_id, viewport)
                    .is_some()
            );
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    viewport_id,
                    viewports: std::iter::once((
                        viewport_id,
                        egui::ViewportInfo {
                            focused: Some(true),
                            ..Default::default()
                        },
                    ))
                    .collect(),
                    focused: true,
                    screen_rect: Some(viewport),
                    events: vec![egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ctx| {
                    app.handle_fs_key_input(ctx, 1, false);
                },
            )
            .drop_without_applying_deltas();
            assert_ne!(app.page_overview.session().unwrap().view().cursor, before);
            assert_eq!(app.get_rotation(1), rotation);
            assert_eq!(app.fullscreen_idx, Some(1));
        }
    }
    #[test]
    fn arrow_owner_1212_audio_help_uses_the_same_six_receivers() {
        let _serial = crate::key_input::lock_test_input();
        for audio_file in [true, false] {
            for action in [
                KeyAction::FsPageNext,
                KeyAction::FsPagePrev,
                KeyAction::FsFixedJumpNext,
                KeyAction::FsFixedJumpPrev,
                KeyAction::FsFixedJumpNextNoRtl,
                KeyAction::FsFixedJumpPrevNoRtl,
            ] {
                let (ctx, mut app) = route_fixture(if audio_file {
                    ArrowRoute::Music
                } else {
                    ArrowRoute::EguiVideo
                });
                if !audio_file {
                    app.video_audio_mode = Some(1);
                }
                app.keymap = map(action, KeyName::Right);
                let rows = app.arrow_help_for_viewer("\u{2192}", "fixed seek", ArrowRoute::Music);
                assert_eq!(
                    rows[0].1 == action.description(),
                    audio_file,
                    "{action:?}/{audio_file}"
                );
                crate::test_ui::run_1212_pass(
                    &ctx,
                    egui::RawInput {
                        focused: true,
                        events: vec![egui::Event::Key {
                            key: egui::Key::ArrowRight,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Default::default(),
                        }],
                        ..Default::default()
                    },
                    |ctx| {
                        app.keyboard_owner_for_pass(ctx);
                        assert_eq!(
                            app.arrow_has_owner(ctx, 1, ArrowRoute::Music, KeyName::Right),
                            audio_file
                        );
                    },
                )
                .drop_without_applying_deltas();
            }
        }
    }
    crate::test_parts::in_parts!(arrow_owner_1212_all_state_actions_ignore_open_help => help_state_part [image animation egui native audio audio_mode]);
    fn help_state_part(part: usize, parts: usize) {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        for mode in crate::test_parts::rows_of(0..6, part, parts) {
            let route = [
                ArrowRoute::Image,
                ArrowRoute::Animation,
                ArrowRoute::EguiVideo,
                ArrowRoute::NativeVideo,
                ArrowRoute::Music,
                ArrowRoute::Music,
            ][mode];
            let (ctx, mut app) = route_fixture(if mode == 5 {
                ArrowRoute::EguiVideo
            } else {
                route
            });
            if mode == 5 {
                app.video_audio_mode = Some(1);
            }
            assert!(!app.show_context_shortcuts_help);
            let before: Vec<_> = KeyAction::all()
                .iter()
                .map(|&key| (key, app.arrow_action_state_allowed(1, route, key)))
                .collect();
            app.show_context_shortcuts_help = true;
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000., 800.),
                    )),
                    ..Default::default()
                },
                |ctx| app.show_context_shortcuts_dialog(ctx),
            )
            .drop_without_applying_deltas();
            assert!(app.show_context_shortcuts_help && app.any_dialog_open());
            let differences: Vec<_> = before
                .iter()
                .filter(|(key, allowed)| app.arrow_action_state_allowed(1, route, *key) != *allowed)
                .collect();
            assert!(differences.is_empty(), "{mode}: {differences:?}");
            let picker = app.build_ring_picker_state(
                crate::ring_shortcut::RingShortcutContext::ImageFullscreen,
            );
            app.ring_picker = Some(Box::new(picker));
            assert!(app.page_overview_unavailable_before_seek(true).is_some());
            // Menus/pickers are input owners too; they must not alter the state-only inventory.
            app.fs_context_menu_idx = Some(1);
            let menu = app.capture_grid_context_menu_owner(1);
            app.context_menu_idx = Some(menu);
            let differences: Vec<_> = before
                .iter()
                .filter(|(key, allowed)| app.arrow_action_state_allowed(1, route, *key) != *allowed)
                .collect();
            assert!(differences.is_empty(), "menus/{mode}: {differences:?}");
        }
    }

    #[test]
    fn arrow_owner_1212_help_keeps_overview_and_seek_assignments_while_open() {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        for action in [
            KeyAction::FsPageOverviewToggle,
            KeyAction::FsSeekStripToggle,
        ] {
            let (ctx, mut app) = route_fixture(ArrowRoute::Image);
            app.keymap = map(action, KeyName::Right);
            assert!(app.arrow_action_state_allowed(1, ArrowRoute::Image, action));
            assert!(app.fullscreen_seek_overlay_allowed(1, false));
            app.show_context_shortcuts_help = true;
            crate::test_ui::run_1212_pass(
                &ctx,
                egui::RawInput {
                    focused: true,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000., 800.),
                    )),
                    ..Default::default()
                },
                |ctx| app.show_context_shortcuts_dialog(ctx),
            )
            .drop_without_applying_deltas();
            assert!(app.show_context_shortcuts_help && app.any_dialog_open());
            let rows = app.arrow_help_for_viewer(
                "\u{2190} / \u{2192}",
                "fixed movement",
                ArrowRoute::Image,
            );
            assert!(
                rows.contains(&("\u{2192}".into(), action.description().into())),
                "{action:?}: {rows:?}"
            );
            assert!(app.arrow_state_owner(1, ArrowRoute::Image, KeyName::Right));
            assert!(!app.arrow_action_owner_allowed(&ctx, 1, ArrowRoute::Image, action));
            assert!(!app.fullscreen_seek_overlay_allowed(1, false));
        }
    }

    #[test]
    fn arrow_owner_1212_seek_state_split_preserves_existing_admission() {
        let _serial = crate::key_input::lock_test_input();
        let _cleanup = InputCleanup;
        let (_ctx, mut app) = route_fixture(ArrowRoute::Image);
        assert!(!app.any_dialog_open());
        for video in [false, true] {
            for idx in [1, usize::MAX] {
                for edit in [false, true] {
                    for analysis in [false, true] {
                        for dialog in [false, true] {
                            app.erase_mode = edit;
                            app.analysis_mode = analysis;
                            app.show_preferences = dialog;
                            let state = !video && idx == 1 && !edit && !analysis;
                            assert_eq!(
                                app.fullscreen_seek_overlay_state_allowed(idx, video),
                                state
                            );
                            assert_eq!(
                                app.fullscreen_seek_overlay_allowed(idx, video),
                                state && !dialog
                            );
                        }
                    }
                }
            }
        }
    }
}
