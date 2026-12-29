// Exercise the production apply/tick routes with existing player fixtures.
// No saved interval or request-owner test APIs are required by the core cases.
use super::configurable_video_seek_dispatch_tests::setup_seek_app;
use super::*;
use crate::settings::VideoLoopMode;
use crate::video::{PlaybackStartOrigin, SeekOrigin, SeekPlayback};

#[derive(Clone, Copy, Debug)]
enum Route {
    VideoBookmark,
    VideoChapter,
    VideoAudio,
    Music,
}

impl Route {
    fn music(self) -> bool {
        matches!(self, Self::VideoAudio | Self::Music)
    }
}

fn apply(app: &mut App, idx: usize, route: Route) {
    if route.music() {
        app.apply_music_loop_mode(idx);
    } else {
        app.apply_loop_mode_to_player(idx);
    }
}

fn tick(app: &mut App, idx: usize, route: Route) {
    if route.music() {
        app.tick_music_loop_boundary(idx);
    } else {
        app.tick_native_video_loop_boundary(idx);
    }
}

fn land(app: &App, idx: usize, actual: f64) {
    let player = app.fs_video_player(idx).unwrap();
    player.complete_seek_for_test(actual);
    player.consume_post_seek_output_for_test();
    player.set_frozen_position_for_test(actual);
    assert_eq!(player.position_secs(), actual);
}

fn fixture(route: Route, selected: f64) -> (crate::app::AppTestEnvForTest, usize) {
    let (mut app, idx) = setup_seek_app();
    app.settings.audio_normalize_enabled = false;
    app.video_continuous_mode = crate::video::VideoContinuousMode::Off;
    if matches!(route, Route::Music) {
        let path = PathBuf::from(r"C:\clips\loop-position.mp3");
        app.items[idx] = GridItem::Audio(path.clone());
        if let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&idx).unwrap() {
            **player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
            player.set_duration_for_test(300.0);
        }
    } else if matches!(route, Route::VideoAudio) {
        app.video_audio_mode = Some(idx);
    }
    app.refresh_fullscreen_video_marker_cache(idx);
    let path = app.fs_video_player(idx).unwrap().path().clone();
    let bookmarks = [0.0, 10.0, 20.0]
        .into_iter()
        .enumerate()
        .map(|(i, pts_secs)| crate::video_bookmarks::VideoBookmarkMeta {
            id: i as i64 + 1,
            pts_secs,
            title: None,
        })
        .collect::<Vec<_>>();
    if matches!(route, Route::VideoChapter) {
        if let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&idx).unwrap() {
            player.set_chapters_for_test(&[0.0, 10.0, 20.0]);
        }
    } else if route.music() {
        app.music_bookmarks_loaded_for = Some(path);
        app.music_bookmarks = bookmarks;
    } else {
        app.fullscreen_video_marker_cache
            .as_mut()
            .unwrap()
            .bookmarks = bookmarks;
    }
    app.settings.video_loop_mode = if matches!(route, Route::VideoChapter) {
        VideoLoopMode::Chapter
    } else {
        VideoLoopMode::Bookmark
    };
    let player = app.fs_video_player(idx).unwrap();
    player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
    player.seek(selected, SeekPlayback::StartPlayback, SeekOrigin::User);
    land(&app, idx, selected);
    apply(&mut app, idx, route);
    (app, idx)
}

fn two_cycles(route: Route) {
    let (mut app, idx) = fixture(route, 15.0);
    let displayed = app.fs_video_player(idx).unwrap().displayed_frame_seq();
    for cycle in 0..2 {
        app.fs_video_player(idx)
            .unwrap()
            .set_frozen_position_for_test(19.99);
        let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
        tick(&mut app, idx, route);
        assert_ne!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial,
            "{route:?} cycle {cycle}: must issue the repeat request"
        );
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
        land(&app, idx, 10.0 - 0.0003);
        tick(&mut app, idx, route);
        let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
        assert_eq!(
            app.fs_video_player(idx).unwrap().loop_target_secs(),
            10.0,
            "{route:?} cycle {cycle}: early frame must not pick the prior bookmark"
        );
        app.fs_video_player(idx)
            .unwrap()
            .set_frozen_position_for_test(10.05);
        tick(&mut app, idx, route);
        assert_eq!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial
        );
        assert_eq!(
            app.fs_video_player(idx).unwrap().displayed_frame_seq(),
            displayed,
            "audio-clock progress must work without a new displayed video frame"
        );
    }
}

#[test]
fn loop_section_1290_video_bookmark_two_cycles_keep_early_landing_section() {
    two_cycles(Route::VideoBookmark);
}

#[test]
fn loop_section_1290_music_bookmark_two_cycles_keep_early_landing_section() {
    two_cycles(Route::Music);
}

#[test]
fn loop_section_1290_chapter_and_video_audio_two_cycles_without_display_updates() {
    two_cycles(Route::VideoChapter);
    two_cycles(Route::VideoAudio);
}

#[test]
fn loop_section_1290_apply_after_preroll_preserves_exact_request_but_allows_backward_seek() {
    for route in [
        Route::VideoBookmark,
        Route::VideoChapter,
        Route::VideoAudio,
        Route::Music,
    ] {
        let (mut app, idx) = fixture(route, 15.0);
        app.fs_video_player(idx)
            .unwrap()
            .seek(10.0, SeekPlayback::StartPlayback, SeekOrigin::User);
        land(&app, idx, 9.9997);
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
        app.fs_video_player(idx).unwrap().seek(
            9.9997,
            SeekPlayback::StartPlayback,
            SeekOrigin::User,
        );
        land(&app, idx, 9.9997);
        apply(&mut app, idx, route);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 0.0);
    }
}

#[test]
fn loop_section_1290_frame_step_prelanding_ticks_and_resume_use_landed_interval() {
    for route in [Route::VideoBookmark, Route::VideoChapter] {
        for (base, direction, actual, expected) in [(9.98, 1, 10.02, 10.0), (10.0, -1, 9.96, 0.0)] {
            for resume_before_landing in [false, true] {
                let (mut app, idx) = fixture(route, base);
                let player = app.fs_video_player(idx).unwrap();
                player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
                player.set_last_displayed_pts_for_test(base);
                player.step_frame(direction);
                for _ in 0..2 {
                    apply(&mut app, idx, route);
                    tick(&mut app, idx, route);
                }
                let player = app.fs_video_player(idx).unwrap();
                if resume_before_landing {
                    player.set_playing(true);
                }
                player.complete_frame_step_for_test(base, actual);
                // Model the actual decoder/presenter landing independently of
                // transport intent; no new saved-selection fixture is involved.
                player.set_frozen_position_for_test(actual);
                apply(&mut app, idx, route);
                assert_eq!(
                    app.fs_video_player(idx).unwrap().loop_target_secs(),
                    expected
                );
            }
        }
    }
}

#[test]
fn loop_section_1290_actual_eof_then_apply_and_tick_keep_final_interval_twice() {
    for route in [
        Route::VideoBookmark,
        Route::VideoChapter,
        Route::VideoAudio,
        Route::Music,
    ] {
        let (mut app, idx) = fixture(route, 25.0);
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 20.0);
        if let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&idx).unwrap() {
            player.configure_native_timing_for_test(300.0, 300.0, true, false);
        }
        for _ in 0..2 {
            let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
            if let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&idx).unwrap() {
                player.set_frozen_position_for_test(300.0);
                player.notify_demux_exhausted_for_test();
                let ctx = egui::Context::default();
                player.tick(&ctx);
                player.backdate_eof_quiet_for_test(std::time::Duration::from_millis(49));
                player.tick(&ctx);
            }
            assert_eq!(
                app.fs_video_player(idx).unwrap().current_seek_serial(),
                serial + 1
            );
            land(&app, idx, 20.0 - 0.0003);
            apply(&mut app, idx, route);
            tick(&mut app, idx, route);
            assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 20.0);
        }
    }
}

/// Plays from 19.5 to the end of a section at 20.0 and returns every picture shown before the
/// return to the section start is requested. The presenter looks at its queue every millisecond;
/// the UI runs only when the boundary check asked for it, as in undisturbed native playback.
fn pictures_shown_before_loop_return(
    route: Route,
    ab: crate::video::AbRepeatState,
    end: f64,
    fps: f64,
) -> Vec<f64> {
    let (mut app, idx) = fixture(route, 15.0);
    let player = app.fs_video_player(idx).unwrap();
    player.set_ab_repeat(ab);
    let serial = player.current_seek_serial();
    let first = ((19.5 - end) * fps).ceil() as i32;
    let mut queued: Vec<f64> = (first..=6).map(|n| end + f64::from(n) / fps).collect();
    let mut shown = Vec::new();
    let mut next_ui = 19.5;
    for millis in 0..=600 {
        let now = 19.5 + f64::from(millis) / 1000.0;
        let player = app.fs_video_player(idx).unwrap();
        player.set_frozen_position_for_test(now);
        let (taken, picture) = player.select_picture_for_test(&queued);
        shown.extend(picture);
        queued.drain(..taken);
        if now + 1.0e-9 >= next_ui {
            let wait = match route {
                Route::VideoBookmark | Route::VideoChapter => {
                    app.tick_native_video_loop_boundary(idx)
                }
                Route::VideoAudio | Route::Music => unreachable!("no picture"),
            };
            if app.fs_video_player(idx).unwrap().current_seek_serial() != serial {
                return shown;
            }
            next_ui = now + wait.expect("the end of the section is ahead").as_secs_f64();
        }
    }
    panic!("{route:?} {ab:?}: never returned to the section start");
}

/// §1.1389 probe: what the released code shows at the end of a section, by the way it is set.
#[test]
fn loop_end_1389_probe_same_end_shows_the_same_pictures_for_bookmark_chapter_and_ab() {
    use crate::video::AbRepeatState::{Active, Off};
    for fps in [24.0, 30.0, 60.0] {
        let ab = Active { a: 10.0, b: 20.0 };
        for (name, route, ab) in [
            ("bookmark", Route::VideoBookmark, Off),
            ("chapter", Route::VideoChapter, Off),
            ("ab", Route::VideoBookmark, ab),
        ] {
            let shown = pictures_shown_before_loop_return(route, ab, 20.0, fps);
            println!("1389 {name} fps={fps} last={:?}", &shown[shown.len() - 2..]);
            // The next section starts with the picture at 20.0.
            assert_eq!(shown.last(), Some(&20.0), "{name} fps={fps}");
        }
        // B on the last picture of the scene: one picture past the end is never reached.
        let last = 20.0 - 1.0 / fps;
        let ab = Active { a: 10.0, b: last };
        let shown = pictures_shown_before_loop_return(Route::VideoBookmark, ab, last, fps);
        println!(
            "1389 ab-last fps={fps} last={:?}",
            &shown[shown.len() - 2..]
        );
        assert_eq!(
            shown.last(),
            Some(&last),
            "ab on the last picture fps={fps}"
        );
    }
}

/// B ちょうどで止めた着地が手前でも、再生を再開したら A へ戻る (A-B は実位置のまま)。
#[test]
fn loop_section_1290_ab_repeat_keeps_raw_baseline_when_paused_at_b() {
    for route in [Route::VideoBookmark, Route::Music] {
        let (mut app, idx) = fixture(route, 15.0);
        let player = app.fs_video_player(idx).unwrap();
        player.set_ab_repeat(crate::video::AbRepeatState::Active { a: 10.0, b: 20.0 });
        player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
        player.seek(20.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
        land(&app, idx, 20.0 - 0.0003);
        tick(&mut app, idx, route);
        let player = app.fs_video_player(idx).unwrap();
        assert!(!player.is_playing());
        player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
        player.set_frozen_position_for_test(20.001);
        assert!(player.is_playing());
        let serial = player.current_seek_serial();
        tick(&mut app, idx, route);
        let player = app.fs_video_player(idx).unwrap();
        assert_ne!(player.current_seek_serial(), serial, "{route:?}");
        assert_eq!(player.position_secs(), 10.0, "{route:?}");
    }
}

#[test]
fn frame_jump_1354_app_repeat_boundaries_match_ordinary_seek_after_play() {
    // Each app holds the shared test environment until it is dropped, so the two
    // moves run one after the other and only their results are compared.
    let settle = |route, ab, target: f64, jump: bool| {
        let (mut app, idx) = fixture(route, 15.0);
        let player = app.fs_video_player(idx).unwrap();
        player.set_ab_repeat(ab);
        player.set_last_displayed_pts_for_test(15.0);
        let serial = player.current_seek_serial();
        if jump {
            player.complete_frame_jump_for_test(if target < 15.0 { -1 } else { 1 }, 30, target);
        } else {
            player.seek_paused(target);
        }
        assert_eq!(player.current_seek_serial(), serial + 1);
        assert_eq!(player.user_seek_base_secs_for_test(), target);
        land(&app, idx, target);
        apply(&mut app, idx, route);
        tick(&mut app, idx, route);
        let player = app.fs_video_player(idx).unwrap();
        player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
        player.set_frozen_position_for_test(target);
        apply(&mut app, idx, route);
        tick(&mut app, idx, route);
        let player = app.fs_video_player(idx).unwrap();
        (
            player.loop_target_secs(),
            player.ab_repeat(),
            player.intent_playing(),
            player.position_secs(),
        )
    };
    for route in [Route::VideoBookmark, Route::VideoChapter] {
        for ab in [
            crate::video::AbRepeatState::Off,
            crate::video::AbRepeatState::Active { a: 12.0, b: 18.0 },
        ] {
            for target in [6.0, 24.0] {
                let jumped = settle(route, ab, target, true);
                let ordinary = settle(route, ab, target, false);
                let case = format!("{route:?} {ab:?} {target}");
                assert_eq!(jumped.0, ordinary.0, "loop target: {case}");
                assert_eq!(jumped.1, ordinary.1, "A-B repeat: {case}");
                assert_eq!(jumped.2, ordinary.2, "play intent: {case}");
                assert!((jumped.3 - ordinary.3).abs() < 0.01, "position: {case}");
            }
        }
    }
}
