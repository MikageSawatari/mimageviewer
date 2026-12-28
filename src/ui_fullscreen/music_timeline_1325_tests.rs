// Use the production CentralPanel / draw_fs_music_view hierarchy under real
// viewport roots. No timeline ID or stored scroll offset is supplied by tests.
fn music_frame_1325(
    app: &mut App,
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    size: egui::Vec2,
) -> Option<MusicTimelinePanProbe> {
    let mut probe = None;
    let mut input = egui::RawInput {
        viewport_id: viewport,
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..Default::default()
    };
    if viewport != egui::ViewportId::ROOT {
        input.viewports.entry(viewport).or_default().parent = Some(egui::ViewportId::ROOT);
    }
    let _ = ctx
        .run_pass(input, |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        let full = ui.max_rect();
                        app.draw_fs_music_view(
                            ui,
                            ctx,
                            full,
                            0,
                            false,
                            MusicOverflowFrameInput::default(),
                            false,
                        );
                    });
            });
            let id = egui::Id::unique(("music_pan_probe", ctx.viewport_id()));
            probe = ctx.data(|data| data.get_temp::<MusicTimelinePanProbe>(id));
        })
        .drop_without_applying_deltas();
    probe
}

fn music_centered_1325(app: &mut App, ctx: &egui::Context, viewport: egui::ViewportId) {
    let size = egui::vec2(820.0, 600.0);
    app.music_timeline_programmatic_scroll_until = None;
    music_frame_1325(app, ctx, viewport, size);
    // The first draw must submit the target. egui applies it next pass, as in 1295.
    assert!(app.music_timeline_programmatic_scroll_until.is_some());
    assert!(!app.music_timeline_reanchor_playhead_once);
    assert!(app.music_timeline_scroll_cooldown_until.is_none());
    let probe = music_frame_1325(app, ctx, viewport, size).unwrap();
    let position = app
        .fs_video_player(0)
        .unwrap()
        .marker_selection_position_secs();
    let expected = crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
        position,
        3600.0,
        app.settings.music_timeline_row_secs(),
        probe.clip.height(),
    )
    .unwrap();
    assert!(
        (probe.offset.y - expected).abs() < 2.0,
        "offset={} expected={expected}",
        probe.offset.y
    );
    assert!(app.music_timeline_scroll_cooldown_until.is_none());
}

fn music_browse_1325(app: &mut App, ctx: &egui::Context, viewport: egui::ViewportId) -> f32 {
    let size = egui::vec2(820.0, 600.0);
    let before = music_frame_1325(app, ctx, viewport, size).unwrap().offset.y;
    app.music_timeline_scroll_req = -1400.0;
    music_frame_1325(app, ctx, viewport, size);
    let browsed = music_frame_1325(app, ctx, viewport, size).unwrap().offset.y;
    assert!(browsed > before + 1000.0);
    // Expire the manual cooldown without sleeping: offscreen browsing must stay
    // put even after normal following is allowed again.
    app.music_timeline_scroll_cooldown_until = None;
    app.music_timeline_programmatic_scroll_until = None;
    for _ in 0..3 {
        let probe = music_frame_1325(app, ctx, viewport, size).unwrap();
        assert!((probe.offset.y - browsed).abs() < 1.0);
        assert!(!app.music_timeline_reanchor_playhead_once);
        assert!(app.music_timeline_programmatic_scroll_until.is_none());
    }
    browsed
}

#[test]
fn music_timeline_window_1325_switch_and_return_center_once_playing_or_paused() {
    let _input = crate::key_input::lock_test_input();
    for playing in [false, true] {
        let (mut app, ctx) = fixture();
        let fullscreen = egui::ViewportId::from_hash_of("music-fullscreen-1325");
        let detached = egui::ViewportId::from_hash_of("music-detached-1325");
        let embedded = egui::ViewportId::ROOT;
        let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) else {
            panic!("audio fixture must have a player");
        };
        player.set_has_video_for_test(false);
        player.configure_native_timing_for_test(1800.0, 3600.0, playing, false);
        player.freeze_playback_position_for_test();
        assert_eq!(player.is_playing(), playing);
        // The fixture skips ensure_music_analysis, which arms centering on open.
        app.music_timeline_reanchor_playhead_once = true;
        music_centered_1325(&mut app, &ctx, fullscreen);
        music_browse_1325(&mut app, &ctx, fullscreen);
        for (viewport, position) in [
            (detached, 2100.0),
            (fullscreen, 1500.0),
            (embedded, 1800.0),
            (fullscreen, 2100.0),
        ] {
            let previous_id = app.music_timeline_last_scroll_id;
            // Change only the clock, not the seek counters, so only owner change
            // can request centering. Returning roots retain their old scroll state.
            app.fs_video_player(0)
                .unwrap()
                .set_frozen_position_for_test(position);
            music_centered_1325(&mut app, &ctx, viewport);
            assert_ne!(app.music_timeline_last_scroll_id, previous_id);
            music_browse_1325(&mut app, &ctx, viewport);
        }
    }
}

#[test]
fn music_timeline_window_1325_analysis_arrives_after_switch() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = fixture();
    // The fixture skips ensure_music_analysis, which arms centering on open.
    app.music_timeline_reanchor_playhead_once = true;
    music_centered_1325(&mut app, &ctx, egui::ViewportId::ROOT);
    let analysis = app.music_analysis.take().unwrap();
    let second = egui::ViewportId::from_hash_of("analysis-1325");
    app.fs_video_player(0).unwrap().set_position_for_test(1800.0);
    let previous_id = app.music_timeline_last_scroll_id;
    for _ in 0..2 {
        music_frame_1325(&mut app, &ctx, second, egui::vec2(820.0, 600.0));
        // show_timeline is false: owner change has not been consumed yet.
        assert_eq!(app.music_timeline_last_scroll_id, previous_id);
        assert!(!app.music_timeline_reanchor_playhead_once);
    }
    app.music_analysis = Some(analysis);
    music_centered_1325(&mut app, &ctx, second);
    music_browse_1325(&mut app, &ctx, second);
}

#[test]
fn music_timeline_window_1325_same_owner_layout_and_track_preserve_browsing() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = fixture();
    let path = app.tmp.path().join("layout-track-1325.flac");
    music_media_1295(&mut app, &path, 1800.0, 1);
    music_analysis_result_1295(&mut app, &path);
    let viewport = egui::ViewportId::ROOT;
    music_centered_1325(&mut app, &ctx, viewport);
    let id = app.music_timeline_last_scroll_id;
    let browsed = music_browse_1325(&mut app, &ctx, viewport);
    let size = egui::vec2(820.0, 600.0);
    // Tall/short sizes also change the lower spectrum band's height/visibility.
    for (size, left, right) in [
        (egui::vec2(960.0, 720.0), false, false),
        (size, false, true),
        (size, true, true),
        (egui::vec2(820.0, 280.0), false, false),
        (size, false, false),
    ] {
        app.fs_info_panel.left_locked = left;
        app.fs_info_panel.locked = right;
        let probe = music_frame_1325(&mut app, &ctx, viewport, size).unwrap();
        assert_eq!(app.music_timeline_last_scroll_id, id);
        assert!((probe.offset.y - browsed).abs() < 1.0);
        assert!(!app.music_timeline_reanchor_playhead_once);
    }
    music_switch_track_1295(&mut app, &path);
    let probe = music_frame_1325(&mut app, &ctx, viewport, size).unwrap();
    assert_eq!(app.music_timeline_last_scroll_id, id);
    assert!((probe.offset.y - browsed).abs() < 1.0);
    app.music_timeline_scroll_cooldown_until = None;
    assert!(app.set_music_timeline_row_secs_from_input(15.0));
    music_centered_1325(&mut app, &ctx, viewport);
    assert_eq!(app.music_timeline_last_scroll_id, id);
    app.clear_music_view_state();
    assert_eq!(app.music_timeline_last_scroll_id, id);
    music_media_1295(&mut app, &path, 1500.0, 2);
    music_analysis_result_1295(&mut app, &path);
    assert_eq!(app.music_timeline_last_scroll_id, id);
    music_centered_1325(&mut app, &ctx, viewport);
    assert_eq!(app.music_timeline_last_scroll_id, id);
}

#[test]
fn music_timeline_window_1325_first_draw_is_not_an_owner_change() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = fixture();
    assert!(app.music_timeline_last_scroll_id.is_none());
    app.music_timeline_programmatic_scroll_until = None;
    let size = egui::vec2(820.0, 600.0);
    music_frame_1325(&mut app, &ctx, egui::ViewportId::ROOT, size).unwrap();
    assert!(app.music_timeline_last_scroll_id.is_some());
    assert!(!app.music_timeline_reanchor_playhead_once);
    assert!(app.music_timeline_programmatic_scroll_until.is_none());
}

#[test]
fn music_timeline_window_1325_foreign_draw_keeps_the_owner_state() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = fixture();
    let path = app.tmp.path().join("owner-1325.flac");
    music_media_1295(&mut app, &path, 1800.0, 1);
    music_analysis_result_1295(&mut app, &path);
    let owner = egui::ViewportId::ROOT;
    let size = egui::vec2(820.0, 600.0);
    music_centered_1325(&mut app, &ctx, owner);
    let id = app.music_timeline_last_scroll_id;
    let browsed = music_browse_1325(&mut app, &ctx, owner);

    // Another context draws before its own audio track is applied, so production
    // ensure keeps the owner's analysis on display instead of clearing it.
    let source = app.music_analysis_source.clone();
    let mut parked = source.clone().unwrap();
    parked.owner_context_id = crate::app::ViewerContextId::for_test(999);
    app.music_analysis_source = Some(parked);
    let other = crate::video::VideoPlayer::disconnected_for_test(path.clone(), 0.0);
    assert!(other.applied_audio_stream_index().is_none());
    let owner_entry = app.fs_cache.remove(&0).unwrap();
    app.fs_cache.insert(
        0,
        FsCacheEntry::Video {
            player: Box::new(other),
            load_seq: 2,
        },
    );
    let foreign = egui::ViewportId::from_hash_of("foreign-1325");
    music_frame_1325(&mut app, &ctx, foreign, size).expect("the kept analysis must be drawn");
    assert!(app.music_analysis.is_some());
    assert_eq!(app.music_timeline_last_scroll_id, id);
    assert!(!app.music_timeline_reanchor_playhead_once);

    app.music_analysis_source = source;
    app.fs_cache.insert(0, owner_entry);
    let probe = music_frame_1325(&mut app, &ctx, owner, size).unwrap();
    assert!((probe.offset.y - browsed).abs() < 1.0);
    assert!(!app.music_timeline_reanchor_playhead_once);
}
