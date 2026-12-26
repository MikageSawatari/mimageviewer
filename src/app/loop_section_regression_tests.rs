// Regression module alongside native_video transport tests.
// These regressions use production apply/tick entry points and model displayed
// output separately from decoder readiness.
use super::configurable_video_seek_dispatch_tests::setup_seek_app;
use super::*;
use crate::settings::VideoLoopMode;
use crate::video::{InternalContinuation, PlaybackStartOrigin, SeekOrigin, SeekPlayback};

#[test]
fn loop_section_1290_late_paused_landing_returns_after_two_paused_ticks() {
    for route in [
        Route::VideoBookmark,
        Route::VideoChapter,
        Route::VideoAudio,
        Route::Music,
    ] {
        let (mut app, idx) = fixture(route, &[0.0, 10.0, 20.0], 15.0);
        let player = app.fs_video_player(idx).unwrap();
        player.seek_paused(19.96);
        apply(&mut app, idx, route);
        let player = app.fs_video_player(idx).unwrap();
        player.complete_seek_for_test(20.2);
        player.consume_post_seek_output_for_test();
        player.present_position_for_test(20.2);
        assert!(!player.is_playing());
        let serial = player.current_seek_serial();
        tick(&mut app, idx, route);
        tick(&mut app, idx, route);
        assert_eq!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial
        );
        app.fs_video_player(idx).unwrap().set_playing(true);
        assert!(app.fs_video_player(idx).unwrap().is_playing());
        tick(&mut app, idx, route);
        let player = app.fs_video_player(idx).unwrap();
        assert_ne!(player.current_seek_serial(), serial);
        assert_eq!(player.user_seek_base_secs(), 10.0);
    }
}

#[test]
fn loop_section_1290_coalesced_seek_does_not_use_previous_position_for_endpoint() {
    for route in [
        Route::VideoBookmark,
        Route::VideoChapter,
        Route::VideoAudio,
        Route::Music,
    ] {
        let (mut app, idx) = fixture(route, &[0.0, 10.0, 20.0, 30.0], 15.0);
        let player = app.fs_video_player(idx).unwrap();
        player.seek(25.0, SeekPlayback::StartPlayback, SeekOrigin::User);
        // Actor readiness is published before output consumes the seek override.
        player.complete_seek_for_test(25.0);
        let serial = player.current_seek_serial();
        player.seek(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
        assert_eq!(
            player.current_seek_serial(),
            serial,
            "second seek must be coalesced"
        );
        assert!(player.is_playing());
        assert_eq!(player.position_secs(), 25.0);
        assert_eq!(player.user_seek_base_secs(), 5.0);
        apply(&mut app, idx, route);
        tick(&mut app, idx, route);
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(player.current_seek_serial(), serial);
        assert_eq!(player.user_seek_base_secs(), 5.0);
        assert_eq!(player.loop_target_secs(), 0.0);
    }
}

#[derive(Clone, Copy, Debug)]
enum Route {
    VideoBookmark,
    VideoChapter,
    VideoAudio,
    Music,
}

impl Route {
    fn music_tick(self) -> bool {
        matches!(self, Self::VideoAudio | Self::Music)
    }
}

fn markers(starts: &[f64]) -> Vec<crate::video_bookmarks::VideoBookmarkMeta> {
    starts
        .iter()
        .enumerate()
        .map(|(i, &pts_secs)| crate::video_bookmarks::VideoBookmarkMeta {
            id: i as i64 + 1,
            pts_secs,
            title: None,
        })
        .collect()
}

fn install_markers(app: &mut App, idx: usize, route: Route, starts: &[f64]) {
    if matches!(route, Route::VideoChapter) {
        match app.fs_cache.get_mut(&idx).unwrap() {
            FsCacheEntry::Video { player, .. } => player.set_chapters_for_test(starts),
            _ => unreachable!(),
        }
        return;
    }
    let path = app.fs_video_player(idx).unwrap().path().clone();
    if route.music_tick() {
        app.music_bookmarks_loaded_for = Some(path);
        app.music_bookmarks = markers(starts);
    } else {
        app.fullscreen_video_marker_cache = Some(crate::app::FullscreenVideoMarkerCache {
            fs_idx: idx,
            path,
            pin_pts: None,
            pin_thumbnail: None,
            pin_thumb_current: false,
            bookmarks: markers(starts),
            bookmark_thumbnails: Default::default(),
            chapter_thumbnails: Default::default(),
        });
    }
}

fn apply(app: &mut App, idx: usize, route: Route) {
    if route.music_tick() {
        app.apply_music_loop_mode(idx);
    } else {
        app.apply_loop_mode_to_player(idx);
    }
}

fn tick(app: &mut App, idx: usize, route: Route) -> Option<std::time::Duration> {
    if route.music_tick() {
        app.tick_music_loop_boundary(idx)
    } else {
        app.tick_native_video_loop_boundary(idx)
    }
}

fn position(app: &App, idx: usize, pts: f64) {
    let player = app.fs_video_player(idx).unwrap();
    player.present_position_for_test(pts);
    assert_eq!(player.position_secs(), pts);
}

fn land_seek(app: &App, idx: usize, pts: f64) {
    let player = app.fs_video_player(idx).unwrap();
    player.complete_seek_for_test(pts);
    player.consume_post_seek_output_for_test();
    player.present_position_for_test(pts);
    assert!(
        player.is_playing(),
        "fixture must exercise playing boundary tick"
    );
    assert_eq!(player.position_secs(), pts);
}

fn fixture(route: Route, starts: &[f64], selected: f64) -> (crate::app::AppTestEnvForTest, usize) {
    let (mut app, idx) = setup_seek_app();
    app.settings.audio_normalize_enabled = false;
    app.video_continuous_mode = crate::video::VideoContinuousMode::Off;
    if matches!(route, Route::Music) {
        let path = PathBuf::from(r"C:\clips\loop-section.mp3");
        app.items[idx] = GridItem::Audio(path.clone());
        if let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&idx).unwrap() {
            **player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
            player.set_duration_for_test(300.0);
        }
    } else if matches!(route, Route::VideoAudio) {
        app.video_audio_mode = Some(idx);
    }
    // Even chapter mode uses the native marker-cache admission path.
    app.refresh_fullscreen_video_marker_cache(idx);
    install_markers(&mut app, idx, route, starts);
    app.settings.video_loop_mode = if matches!(route, Route::VideoChapter) {
        VideoLoopMode::Chapter
    } else {
        VideoLoopMode::Bookmark
    };
    let player = app.fs_video_player(idx).unwrap();
    player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
    player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
    player.seek(selected, SeekPlayback::StartPlayback, SeekOrigin::User);
    land_seek(&app, idx, selected);
    apply(&mut app, idx, route);
    (app, idx)
}

fn assert_two_cycles(route: Route) {
    let (mut app, idx) = fixture(route, &[0.0, 10.0, 20.0], 15.0);
    for cycle in 0..2 {
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
        position(&app, idx, 19.99);
        let before = app.fs_video_player(idx).unwrap().current_seek_serial();
        tick(&mut app, idx, route);
        assert_ne!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            before,
            "cycle {cycle}: boundary must actually request a loop seek"
        );
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
        // A decoded frame 0.3ms before A must not select the preceding section.
        land_seek(&app, idx, 10.0 - 0.0003);
        let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
        tick(&mut app, idx, route);
        assert_eq!(
            app.fs_video_player(idx).unwrap().loop_target_secs(),
            10.0,
            "{route:?}, cycle {cycle}: landing must retain the selected section"
        );
        position(&app, idx, 10.05);
        tick(&mut app, idx, route);
        assert_eq!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial,
            "crossing the selected start must not loop to the previous section"
        );
    }
}

#[test]
fn loop_section_1290_video_bookmark_two_cycles_keep_early_landing_section() {
    assert_two_cycles(Route::VideoBookmark);
}

#[test]
fn loop_section_1290_music_bookmark_two_cycles_keep_early_landing_section() {
    assert_two_cycles(Route::Music);
}

#[test]
fn loop_section_1290_video_chapter_two_cycles_keep_early_landing_section() {
    assert_two_cycles(Route::VideoChapter);
}

#[test]
fn loop_section_1290_video_audio_two_cycles_keep_early_landing_section() {
    assert_two_cycles(Route::VideoAudio);
}

#[test]
fn loop_section_1290_user_seek_selects_requested_section_before_and_after_landing() {
    for route in [
        Route::VideoBookmark,
        Route::VideoChapter,
        Route::VideoAudio,
        Route::Music,
    ] {
        let (mut app, idx) = fixture(route, &[0.0, 10.0, 20.0], 5.0);
        app.fs_video_player(idx)
            .unwrap()
            .seek(10.0, SeekPlayback::StartPlayback, SeekOrigin::User);
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
        land_seek(&app, idx, 9.9997);
        tick(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
        // Reapplying unchanged settings cannot discard the requested selection.
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
        // A genuinely earlier user request must select the earlier section.
        app.fs_video_player(idx).unwrap().seek(
            9.9997,
            SeekPlayback::StartPlayback,
            SeekOrigin::User,
        );
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 0.0);
    }
}

#[test]
fn loop_section_1290_final_section_keeps_eof_target_after_internal_early_landing() {
    for route in [
        Route::VideoBookmark,
        Route::VideoChapter,
        Route::VideoAudio,
        Route::Music,
    ] {
        let (mut app, idx) = fixture(route, &[0.0, 10.0], 15.0);
        // Same continuation used by the player's EOF loop, without devices.
        app.fs_video_player(idx).unwrap().seek(
            10.0,
            SeekPlayback::StartPlayback,
            SeekOrigin::Internal(InternalContinuation::Loop),
        );
        land_seek(&app, idx, 9.9997);
        tick(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
        position(&app, idx, 299.99);
        let before = app.fs_video_player(idx).unwrap().current_seek_serial();
        tick(&mut app, idx, route);
        assert_eq!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            before
        );
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
    }
}

#[test]
fn loop_section_1290_subsecond_and_ten_ms_markers_remain_distinct() {
    for route in [Route::VideoBookmark, Route::VideoChapter, Route::Music] {
        for starts in [[0.0, 0.2, 0.21], [0.0, 10.0, 10.01]] {
            let selected = starts[1];
            let (mut app, idx) = fixture(route, &starts, selected);
            assert_eq!(
                app.fs_video_player(idx).unwrap().loop_target_secs(),
                selected
            );
            app.fs_video_player(idx).unwrap().seek(
                selected,
                SeekPlayback::StartPlayback,
                SeekOrigin::Internal(InternalContinuation::Loop),
            );
            land_seek(&app, idx, selected - 0.0003);
            tick(&mut app, idx, route);
            assert_eq!(
                app.fs_video_player(idx).unwrap().loop_target_secs(),
                selected
            );
            // No epsilon-based classification: a real request in the prior
            // 0.3ms still belongs to the preceding section.
            app.fs_video_player(idx).unwrap().seek(
                selected - 0.0003,
                SeekPlayback::StartPlayback,
                SeekOrigin::User,
            );
            apply(&mut app, idx, route);
            assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 0.0);
        }
    }
}

#[test]
fn loop_section_1290_marker_changes_and_mode_disable_reselect_without_old_section() {
    for route in [Route::VideoBookmark, Route::VideoChapter, Route::Music] {
        let (mut app, idx) = fixture(route, &[0.0, 10.0, 20.0], 15.0);
        install_markers(&mut app, idx, route, &[0.0, 12.0, 20.0]);
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 12.0);
        app.settings.video_loop_mode = VideoLoopMode::Off;
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 0.0);
        app.fs_video_player(idx)
            .unwrap()
            .seek(5.0, SeekPlayback::StartPlayback, SeekOrigin::User);
        land_seek(&app, idx, 5.0);
        app.settings.video_loop_mode = if matches!(route, Route::VideoChapter) {
            VideoLoopMode::Chapter
        } else {
            VideoLoopMode::Bookmark
        };
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 0.0);
    }
}

#[test]
fn loop_section_1290_ab_override_and_disable_restore_current_section() {
    for route in [Route::VideoBookmark, Route::VideoChapter, Route::Music] {
        let (mut app, idx) = fixture(route, &[0.0, 10.0, 20.0], 15.0);
        app.fs_video_player(idx)
            .unwrap()
            .set_ab_repeat(crate::video::AbRepeatState::Active { a: 2.0, b: 8.0 });
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 2.0);
        app.fs_video_player(idx)
            .unwrap()
            .seek(4.0, SeekPlayback::StartPlayback, SeekOrigin::User);
        land_seek(&app, idx, 4.0);
        app.fs_video_player(idx)
            .unwrap()
            .set_ab_repeat(crate::video::AbRepeatState::Off);
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 0.0);
    }
}

#[test]
fn loop_section_1290_second_player_has_independent_selection_and_seek_serial() {
    let route = Route::VideoBookmark;
    let (mut app, first) = fixture(route, &[0.0, 10.0, 20.0], 15.0);
    let first_serial = app.fs_video_player(first).unwrap().current_seek_serial();
    let second = app.items.len();
    let path = PathBuf::from(r"C:\clips\second-loop-section.mp4");
    app.items.push(GridItem::Video(path.clone()));
    app.thumbnails.push(ThumbnailState::Pending);
    let player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
    player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
    player.seek(5.0, SeekPlayback::StartPlayback, SeekOrigin::User);
    app.fs_cache.insert(
        second,
        FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
    app.fullscreen_idx = Some(second);
    land_seek(&app, second, 5.0);
    install_markers(&mut app, second, route, &[0.0, 10.0, 20.0]);
    apply(&mut app, second, route);
    position(&app, second, 9.99);
    tick(&mut app, second, route);
    assert_eq!(app.fs_video_player(second).unwrap().loop_target_secs(), 0.0);
    assert_eq!(app.fs_video_player(first).unwrap().loop_target_secs(), 10.0);
    assert_eq!(
        app.fs_video_player(first).unwrap().current_seek_serial(),
        first_serial
    );
}

#[test]
fn loop_section_1290_user_seek_landing_past_end_returns_to_requested_section() {
    for route in [
        Route::VideoBookmark,
        Route::VideoChapter,
        Route::VideoAudio,
        Route::Music,
    ] {
        let (mut app, idx) = fixture(route, &[0.0, 10.0, 20.0], 5.0);
        app.fs_video_player(idx).unwrap().seek(
            19.9997,
            SeekPlayback::StartPlayback,
            SeekOrigin::User,
        );
        apply(&mut app, idx, route);
        land_seek(&app, idx, 20.0001);
        let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
        tick(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
        assert_ne!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial
        );
    }
}

#[test]
fn loop_section_1290_audio_clock_progress_repeats_without_display_sequence_progress() {
    for route in [Route::VideoBookmark, Route::VideoAudio, Route::Music] {
        let (mut app, idx) = fixture(route, &[0.0, 10.0, 20.0], 15.0);
        let player = app.fs_video_player(idx).unwrap();
        let displayed = player.displayed_frame_seq();
        let returns = player.loop_section_moves().loop_returns;
        for cycle in 1..=2 {
            app.fs_video_player(idx)
                .unwrap()
                .set_frozen_position_for_test(19.99);
            tick(&mut app, idx, route);
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.loop_section_moves().loop_returns, returns + cycle);
            player.complete_seek_for_test(9.9997);
            player.consume_post_seek_output_for_test();
            player.set_frozen_position_for_test(9.9997);
            assert!(player.loop_section_boundary_ready());
            tick(&mut app, idx, route);
            app.fs_video_player(idx)
                .unwrap()
                .set_frozen_position_for_test(10.05);
            tick(&mut app, idx, route);
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.loop_target_secs(), 10.0);
            assert_eq!(player.loop_section_moves().loop_returns, returns + cycle);
            assert_eq!(player.displayed_frame_seq(), displayed);
        }
    }
}

#[test]
fn loop_section_1290_seek_within_boundary_margin_waits_for_first_landing() {
    for route in [
        Route::VideoBookmark,
        Route::VideoChapter,
        Route::VideoAudio,
        Route::Music,
    ] {
        let (mut app, idx) = fixture(route, &[0.0, 10.0, 20.0], 15.0);
        let player = app.fs_video_player(idx).unwrap();
        let returns = player.loop_section_moves().loop_returns;
        player.seek(19.99, SeekPlayback::StartPlayback, SeekOrigin::User);
        apply(&mut app, idx, route);
        let player = app.fs_video_player(idx).unwrap();
        // Decoder readiness can precede output consumption. The clock override
        // still owns the request, so these ticks must not emit a repeat seek.
        player.complete_seek_for_test(19.995);
        let serial = player.current_seek_serial();
        assert!(!player.loop_section_boundary_ready());
        for _ in 0..2 {
            tick(&mut app, idx, route);
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.current_seek_serial(), serial);
            assert_eq!(player.loop_section_moves().loop_returns, returns);
        }
        let player = app.fs_video_player(idx).unwrap();
        player.consume_post_seek_output_for_test();
        player.set_frozen_position_for_test(19.995);
        assert!(player.loop_section_boundary_ready());
        tick(&mut app, idx, route);
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(player.loop_section_moves().loop_returns, returns + 1);
        assert_eq!(player.loop_target_secs(), 10.0);
    }
}

#[test]
fn loop_section_1290_frame_step_two_prelanding_ticks_do_not_pin_old_interval() {
    for route in [Route::VideoBookmark, Route::VideoChapter] {
        for (base, direction, landed, expected) in [(9.98, 1, 10.02, 10.0), (10.0, -1, 9.96, 0.0)] {
            let (mut app, idx) = fixture(route, &[0.0, 10.0, 20.0], base);
            let player = app.fs_video_player(idx).unwrap();
            player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
            player.set_position_for_test(base);
            player.set_last_displayed_pts_for_test(base);
            player.step_frame(direction);
            let serial = player.current_seek_serial();
            let returns = player.loop_section_moves().loop_returns;
            for _ in 0..2 {
                apply(&mut app, idx, route);
                tick(&mut app, idx, route);
                assert_eq!(
                    app.fs_video_player(idx).unwrap().current_seek_serial(),
                    serial
                );
            }
            app.fs_video_player(idx)
                .unwrap()
                .complete_frame_step_for_test(base, landed);
            apply(&mut app, idx, route);
            tick(&mut app, idx, route);
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.loop_target_secs(), expected);
            assert_eq!(player.loop_section_moves().loop_returns, returns);
            assert!(!player.is_playing());
        }
    }
}
