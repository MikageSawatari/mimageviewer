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
        if !(if image {
            FS_IMAGE_ACTIVE_SCOPES.contains(&scope)
        } else {
            FS_VIDEO_ACTIVE_SCOPES.contains(&scope)
        }) {
            return false;
        }
        // Scope includes Global, whose grid-only commands have no viewer receiver.
        let screen = if image {
            crate::keymap::OperationScreenId::Image
        } else {
            crate::keymap::OperationScreenId::Video
        };
        if !crate::assigned_route::action_screens(key).contains(&screen) {
            return false;
        }
        if route == ArrowRoute::Music && Self::egui_video_only_key(key) {
            return false;
        }
        match key {
            FsSlideshow => fullscreen_slideshow_input_allowed(route == ArrowRoute::Music),
            FsContinuousScrollForward | FsContinuousScrollBack => {
                image && self.continuous_reading_active_for_idx(idx)
            }
            FsFixedJumpNextNoRtl | FsFixedJumpPrevNoRtl => {
                image && !self.continuous_reading_active_for_idx(idx)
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
            FsSeekStripToggle => self.fullscreen_seek_overlay_allowed(idx, !image),
            FsSpaceCheck | FsClose => route == ArrowRoute::Image,
            FsScrubZoomHold => self.scrub_zoom_canvas_allowed(idx),
            VideoPlayPause => route != ArrowRoute::Image,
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
            VideoExternalPlayer => route == ArrowRoute::NativeVideo,
            _ => true,
        }
    }
    pub(crate) fn arrow_state_owner(&self, idx: usize, route: ArrowRoute, key: KeyName) -> bool {
        self.keymap
            .plain_arrow_candidates(key)
            .iter()
            .any(|action| self.arrow_action_state_allowed(idx, route, *action))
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
        if self.ime_input_active(ctx)
            || ctx.text_edit_focused()
            || crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx)
        {
            return false;
        }
        if !matches!(
            self.resolve_fs_key_surface_route(ctx, idx).disposition,
            FsKeyDisposition::Continue(_)
        ) {
            return false;
        }
        if matches!(route, ArrowRoute::EguiVideo | ArrowRoute::Music)
            && !self.assigned_egui_video_owner_allowed(ctx, idx, key)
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
        self.image_action_context_allowed(ctx, idx, key, surface)
    }
    pub(crate) fn arrow_has_owner(
        &mut self,
        ctx: &egui::Context,
        idx: usize,
        route: ArrowRoute,
        key: KeyName,
    ) -> bool {
        for action in self.keymap.plain_arrow_candidates(key).to_vec() {
            if self.arrow_action_state_allowed(idx, route, action)
                && self.arrow_action_owner_allowed(ctx, idx, route, action)
            {
                return true;
            }
        }
        false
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
            || !self.fullscreen_seek_overlay_allowed(idx, false)
        {
            return false;
        }
        if self.viewer_navigation_caches.source == Some((self.items_generation, self.reading_flow))
        {
            if let Some(info) = self.viewer_navigation_caches.fs_seek_info(idx) {
                return info.has_page_strip_content();
            }
        }
        let images = crate::ui_helpers::still_image_display_indices(
            &self.items,
            self.current_reader_order(),
        );
        let nav = build_nav_indices(&self.items, self.current_reader_order());
        let (video, other) = count_seek_overlay_non_image_items(&self.items, &nav);
        images.contains(&idx) && !images.is_empty() && video == 0 && other == 0
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    fn map(action: KeyAction, key: KeyName) -> crate::keymap::Keymap {
        let mut settings = crate::keymap::KeymapSettings::default();
        for action in KeyAction::all() {
            settings.disable_action(*action);
        }
        settings.set_override_chords(action, vec![Chord::key(key)]);
        crate::keymap::Keymap::from_settings(&settings)
    }
    #[test]
    fn arrow_owner_1212_cached_candidates_all_actions_directions_and_routes() {
        let mut failures = Vec::new();
        for route in [
            ArrowRoute::Image,
            ArrowRoute::Animation,
            ArrowRoute::EguiVideo,
            ArrowRoute::NativeVideo,
            ArrowRoute::Music,
        ] {
            let ctx = egui::Context::default();
            let mut app =
                super::super::assigned_image_action_tests::ready(&ctx, KeyAction::FsZoomIn);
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
                let mut player =
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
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
            assert_eq!(
                if route == ArrowRoute::NativeVideo {
                    ArrowRoute::NativeVideo
                } else {
                    app.arrow_route(1)
                },
                route
            );
            for action in KeyAction::all().iter().copied() {
                for key in [KeyName::Left, KeyName::Right, KeyName::Up, KeyName::Down] {
                    app.keymap = map(action, key);
                    let cached = app.arrow_state_owner(1, route, key);
                    let expected = app
                        .keymap
                        .effective_chords(action)
                        .contains(&Chord::key(key))
                        && app.arrow_action_state_allowed(1, route, action);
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
    #[test]
    fn arrow_owner_1212_image_rotation_page_and_scrub_beat_fixed_navigation() {
        let _serial = crate::key_input::lock_test_input();
        let mut failures = Vec::new();
        for action in [
            KeyAction::FsRotateCw,
            KeyAction::FsPageNext,
            KeyAction::FsScrubZoomHold,
        ] {
            let ctx = egui::Context::default();
            let mut app = super::super::assigned_image_action_tests::ready(&ctx, action);
            app.keymap = map(action, KeyName::Right);
            let before = app.get_rotation(1);
            ctx.run_pass(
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
    #[test]
    fn arrow_owner_1212_focused_ui_keeps_fixed_arrow_and_state_query_separate() {
        let _serial = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        let mut app = super::super::assigned_image_action_tests::ready(&ctx, KeyAction::FsRotateCw);
        app.keymap = map(KeyAction::FsRotateCw, KeyName::Right);
        let before = app.get_rotation(1);
        ctx.run_ui(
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
                let mut value = 0.5;
                let response = ui.add(egui::Slider::new(&mut value, 0.0..=1.0));
                response.request_focus();
                crate::keyboard_input::cache_keyboard_owner(
                    ui.ctx(),
                    crate::keyboard_input::KeyboardOwner::FocusedUi {
                        viewport: ui.ctx().viewport_id(),
                        widget_id: response.id,
                    },
                );
                assert!(app.arrow_state_owner(1, ArrowRoute::Image, KeyName::Right));
                assert!(!app.arrow_has_owner(ui.ctx(), 1, ArrowRoute::Image, KeyName::Right));
                let result = app.handle_fs_key_input(ui.ctx(), 1, false);
                assert!(!result.page_nav.is_none());
                assert_eq!(app.get_rotation(1), before);
            },
        )
        .drop_without_applying_deltas();
    }
    #[test]
    fn arrow_owner_1212_egui_video_audio_mode_and_music_volume_replace_seek() {
        let _serial = crate::key_input::lock_test_input();
        let mut failures = Vec::new();
        for surface in 0..3 {
            let ctx = egui::Context::default();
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
            ctx.run_pass(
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
        let ctx = egui::Context::default();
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
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            crate::keyboard_input::cache_keyboard_owner(
                ctx,
                crate::keyboard_input::KeyboardOwner::Modal,
            );
            assert!(app.arrow_state_owner(1, ArrowRoute::Image, KeyName::Right));
            assert!(!app.arrow_has_owner(ctx, 1, ArrowRoute::Image, KeyName::Right));
            assert!(!app.fs_page_turn_chord_is_unambiguous(Chord::key(KeyName::Right)));
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn arrow_owner_1212_exit_share_still_uses_raw_reserved_conflicts() {
        let ctx = egui::Context::default();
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
    #[test]
    fn arrow_owner_1212_shift_and_rtl_fixed_results_match_without_an_owner() {
        let _serial = crate::key_input::lock_test_input();
        let mut failures = Vec::new();
        for shift in [false, true] {
            for rtl in [false, true] {
                let mut expected = None;
                for rebound in [false, true] {
                    let ctx = egui::Context::default();
                    let mut app = super::super::assigned_image_action_tests::ready(
                        &ctx,
                        KeyAction::FsRotateCw,
                    );
                    if rtl {
                        app.reading_direction = ReadingDirection::Rtl;
                    }
                    app.keymap = map(
                        KeyAction::FsRotateCw,
                        if rebound { KeyName::Left } else { KeyName::F16 },
                    );
                    let mut state = String::new();
                    ctx.run_pass(egui::RawInput { focused:true,events:vec![egui::Event::Key { key:egui::Key::ArrowRight,physical_key:None,pressed:true,repeat:false,modifiers:egui::Modifiers {shift,..Default::default()} }],..Default::default() }, |ctx| {
                        let result = app.handle_fs_key_input(ctx,1,false);
                        if result.page_nav.is_none() { failures.push(format!("shift={shift} rtl={rtl} rebound={rebound}: missing fixed navigation")); }
                        state = format!("{:?}|{:?}|{:?}|{:?}",result.page_nav,result.jump_to,result.ctrl_nav,result.book_nav);
                    }).drop_without_applying_deltas();
                    if let Some(expected) = &expected {
                        if &state != expected {
                            failures
                                .push(format!("shift={shift} rtl={rtl}: fixed request changed"));
                        }
                    } else {
                        expected = Some(state);
                    }
                    crate::key_input::clear_test_frame();
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
