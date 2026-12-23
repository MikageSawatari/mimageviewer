#[test]
fn left_panel_lock_music_waveform_and_panel_click_matrix() {
    let _input = crate::key_input::lock_test_input();
    for video_audio in [false, true] {
        for (left, right) in [(true, false), (false, true), (true, true)] {
            for touch in [false, true] {
                let (mut app, ctx) = music_click_1211_fixture(video_audio, right);
                app.fs_info_panel.left_locked = left;
                let size = egui::vec2(1400.0, 720.0);
                for _ in 0..3 {
                    music_click_1211_frame(&mut app, &ctx, size, vec![]);
                }
                let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
                let pos = graph.min + egui::vec2(graph.width() * 0.7, 20.0);
                let before = music_click_1211_state(&app);
                music_click_1211_click(&mut app, &ctx, size, pos, touch);
                let after = music_click_1211_state(&app);
                assert_ne!(after.1, before.1);
                assert_eq!(after.0, before.0);
                for x in [
                    if left { 140.0 } else { -1.0 },
                    if right { 1200.0 } else { -1.0 },
                ] {
                    if x < 0.0 {
                        continue;
                    }
                    let before = music_click_1211_state(&app);
                    music_click_1211_click(&mut app, &ctx, size, egui::pos2(x, 200.0), touch);
                    assert_eq!(music_click_1211_state(&app), before);
                }
            }
        }
    }
}

#[test]
fn left_panel_lock_music_threshold_origin_suppression_and_video_audio() {
    for video_audio in [false, true] {
        for right in [false, true] {
            let (mut app, _) = music_click_1211_fixture(video_audio, right);
            app.fs_info_panel.left_locked = true;
            for remainder in [299.0, 300.0, 301.0] {
                let width = 292.0 + if right { 430.0 } else { 0.0 } + remainder;
                let full =
                    egui::Rect::from_min_size(egui::pos2(37.0, 51.0), egui::vec2(width, 720.0));
                let reserve = app.music_side_panel_reserve(full, 0);
                assert_eq!(reserve.left, if remainder >= 300.0 { 292.0 } else { 0.0 });
                assert_eq!(reserve.right, if right { 430.0 } else { 0.0 });
                assert_eq!(reserve.media_rect(full).left(), full.left() + reserve.left);
            }
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.settings.fullscreen_chrome_suppression.info = true;
            assert_eq!(
                app.music_side_panel_reserve(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 720.0)),
                    0
                ),
                crate::ui_helpers::SidePanelReserve::default()
            );
            assert!(app.fs_info_panel.left_locked);
        }
    }
}

#[test]
fn left_panel_lock_music_modal_hides_panels_and_preserves_width() {
    let (app, _) = music_click_1211_fixture(false, true);
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 720.0));
    let before = app.music_side_panel_reserve(full, 0);
    let state = MusicViewFrameUiState::from_panel_inputs(
        crate::settings::FsSidePanelMode::ClickToShow,
        false,
        false,
        crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle,
        crate::ui_helpers::MetadataPanelOpenState::Closed,
        true,
        true,
        true,
    );
    assert!(!state.left_panel_visible && !state.right_panel_visible);
    assert!(state.blocks_cursor_auto_hide());
    assert_eq!(app.music_side_panel_reserve(full, 0), before);
}

#[test]
fn left_panel_lock_music_error_has_no_reservation() {
    let (mut app, _) = music_click_1211_fixture(false, true);
    app.fs_info_panel.left_locked = true;
    if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
        player.set_error_for_test("decode failed".to_owned());
    }
    assert_eq!(
        app.music_side_panel_reserve(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 720.0)),
            0
        ),
        crate::ui_helpers::SidePanelReserve::default()
    );
    assert!(app.fs_info_panel.left_locked && app.fs_info_panel.locked);
}

#[test]
fn left_panel_lock_music_unlock_preserves_hover_and_touch() {
    let _input = crate::key_input::lock_test_input();
    for mode in [
        crate::settings::FsSidePanelMode::Hover,
        crate::settings::FsSidePanelMode::ClickToShow,
    ] {
        for touch in [false, true] {
            let (mut app, ctx) = music_click_1211_fixture(false, false);
            app.fs_info_panel.left_locked = true;
            app.settings.fullscreen_side_panel_mode = mode;
            // Emulate file-change reset; the pointer has not passed through the edge.
            app.music_left_panel_active = false;
            app.music_left_panel_open = crate::ui_helpers::MetadataPanelOpenState::Closed;
            let size = egui::vec2(1400.0, 720.0);
            for _ in 0..3 {
                music_click_1211_frame(&mut app, &ctx, size, vec![]);
            }
            music_click_1211_click(
                &mut app,
                &ctx,
                size,
                egui::pos2(274.0, MUSIC_TOP_BAR_HEIGHT + 18.0),
                touch,
            );
            assert!(!app.fs_info_panel.left_locked);
            assert_eq!(
                app.music_left_panel_open,
                if touch {
                    crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle
                } else {
                    crate::ui_helpers::MetadataPanelOpenState::ByPointer
                }
            );
            if !touch && mode == crate::settings::FsSidePanelMode::Hover {
                assert!(app.music_left_panel_active);
            }
        }
    }
}

#[test]
fn left_panel_lock_music_real_modal_retains_geometry_and_hides_panels() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, true);
    app.fs_info_panel.left_locked = true;
    let size = egui::vec2(1400.0, 720.0);
    for _ in 0..3 {
        music_click_1211_frame(&mut app, &ctx, size, vec![]);
    }
    let before = music_click_1211_geometry(&ctx).0;
    app.music_bookmark_title_edit = Some(crate::video::native_presenter::NativeBookmarkTitleEdit {
        id: 1,
        title: "bookmark".to_owned(),
        request_focus: true,
    });
    let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
    assert_eq!(music_click_1211_geometry(&ctx).0, before);
    assert!(probe.panel.is_none());
    assert!(app.fs_info_panel.left_locked && app.fs_info_panel.locked);
}

#[test]
fn left_panel_lock_music_normal_wheel_keeps_assigned_action() {
    let _input = crate::key_input::lock_test_input();
    for right in [false, true] {
        let (mut app, ctx) = music_click_1211_fixture(false, right);
        app.fs_info_panel.left_locked = true;
        let size = egui::vec2(1400.0, 720.0);
        music_click_1211_frame(&mut app, &ctx, size, vec![]);
        let before = music_click_1211_state(&app);
        let volume = app.settings.video_volume;
        music_click_1211_frame(
            &mut app,
            &ctx,
            size,
            vec![
                egui::Event::PointerMoved(egui::pos2(700.0, 150.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -120.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                },
            ],
        );
        assert!(app.settings.video_volume < volume);
        assert_eq!(music_click_1211_state(&app), before);
    }
}

#[test]
fn left_panel_lock_music_video_audio_vst_roundtrip_keeps_lock() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(true, true);
    app.fs_info_panel.left_locked = true;
    let size = egui::vec2(1400.0, 720.0);
    music_click_1211_frame(&mut app, &ctx, size, vec![]);
    let before = app.music_side_panel_reserve(egui::Rect::from_min_size(egui::Pos2::ZERO, size), 0);
    app.video_audio_vst = Some(crate::app::VideoAudioVstState {
        fs_idx: 0,
        phase: crate::app::VideoAudioVstPhase::Opening,
    });
    assert!(!app.fs_music_view_active(0));
    assert!(app.fs_info_panel.left_locked && app.fs_info_panel.locked);
    app.video_audio_vst = None;
    assert!(app.fs_music_view_active(0));
    music_click_1211_frame(&mut app, &ctx, size, vec![]);
    assert_eq!(
        app.music_side_panel_reserve(egui::Rect::from_min_size(egui::Pos2::ZERO, size), 0),
        before
    );
}
