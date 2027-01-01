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

fn stem_loop_tick(app: &mut App, idx: usize) {
    let audio_mode = app.video_audio_mode;
    let vst_idx = app.video_audio_vst.as_ref().map(|state| state.fs_idx);
    app.tick_media_loop_boundary(idx, audio_mode, vst_idx);
}

fn stem_loop_fixture(route: Route, ab: bool) -> (crate::app::AppTestEnvForTest, usize) {
    let (mut app, idx) = fixture(route, 15.0);
    if ab {
        app.fs_video_player(idx)
            .unwrap()
            .set_ab_repeat(crate::video::AbRepeatState::Active { a: 10.0, b: 20.0 });
        apply(&mut app, idx, route);
    }
    (app, idx)
}

#[test]
fn stem_1406_loop_preparation_seek_keeps_crossing_in_new_epoch() {
    for route in [
        Route::VideoChapter,
        Route::VideoBookmark,
        Route::VideoAudio,
        Route::Music,
    ] {
        for ab in [false, true] {
            for speed in [0.5, 0.8, 4.0] {
                let (mut app, idx) = stem_loop_fixture(route, ab);
                let player = app.fs_video_player(idx).unwrap();
                player.set_playback_speed(speed);
                player.set_frozen_position_for_test(19.95);
                let old_serial = player.current_seek_serial();
                app.resume_after_stem_preparation(idx, true);
                let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
                assert_eq!(serial, old_serial + 1);
                assert_eq!(app.last_loop_pos[&idx], (19.95, serial));
                land(&app, idx, 20.0 + speed * 0.005);
                stem_loop_tick(&mut app, idx);
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(
                    player.current_seek_serial(),
                    serial + 1,
                    "{route:?}, ab={ab}, speed={speed}"
                );
                assert_eq!(player.position_secs(), 10.0);
                stem_loop_tick(&mut app, idx);
                assert_eq!(
                    app.fs_video_player(idx).unwrap().current_seek_serial(),
                    serial + 1
                );
            }
        }
    }
}

#[test]
fn stem_1406_prep_second_seek_keeps_loop_target_after_early_picture() {
    for route in [Route::VideoChapter, Route::VideoBookmark, Route::VideoAudio] {
        for ab in [false, true] {
            for speed in [0.5, 0.8, 4.0] {
                let (mut app, idx) = stem_loop_fixture(route, ab);
                let player = app.fs_video_player(idx).unwrap();
                player.set_playback_speed(speed);
                player.set_frozen_position_for_test(19.95);
                app.resume_after_stem_preparation(idx, true);
                let player = app.fs_video_player(idx).unwrap();
                let serial = player.current_seek_serial();
                player.land_seek_picture_before_audio_for_test(19.95, 20.01);
                stem_loop_tick(&mut app, idx);
                let player = app.fs_video_player(idx).unwrap();
                let position = player.begin_stem_preparation_position();
                assert_eq!(position, (19.95, serial));
                player.set_playing_internal(false, crate::video::InternalContinuation::Normalize);
                stem_loop_tick(&mut app, idx);
                app.resume_after_stem_preparation_at(idx, true, Some(position));
                assert_eq!(app.last_loop_pos[&idx], (19.95, serial + 1));
                land(&app, idx, 20.0 + speed * 0.005);
                stem_loop_tick(&mut app, idx);
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(
                    player.current_seek_serial(),
                    serial + 2,
                    "{route:?}, ab={ab}, speed={speed}"
                );
                assert_eq!(player.position_secs(), 10.0);
            }
        }
    }
}

#[test]
fn stem_1406_loop_picture_lands_beyond_boundary_before_audio_ready() {
    for route in [Route::VideoChapter, Route::VideoBookmark, Route::VideoAudio] {
        for ab in [false, true] {
            for preparation in [false, true] {
                let (mut app, idx) = stem_loop_fixture(route, ab);
                let player = app.fs_video_player(idx).unwrap();
                player.set_frozen_position_for_test(19.95);
                if preparation {
                    app.resume_after_stem_preparation(idx, true);
                } else {
                    player.seek_immediate(19.95, SeekPlayback::StartPlayback, SeekOrigin::User);
                }
                let player = app.fs_video_player(idx).unwrap();
                let serial = player.current_seek_serial();
                player.land_seek_picture_before_audio_for_test(19.95, 20.01);
                assert_eq!(player.engine_state_name(), "Buffering");
                assert!(!player.is_seeking());
                assert_eq!(player.position_secs(), 20.01);
                stem_loop_tick(&mut app, idx);
                let expected_baseline = if preparation { 19.95 } else { 20.01 };
                assert_eq!(app.last_loop_pos[&idx], (expected_baseline, serial));

                let player = app.fs_video_player(idx).unwrap();
                player.complete_audio_readiness_for_test(20.02);
                assert!(player.is_playing());
                player.set_frozen_position_for_test(20.02);
                stem_loop_tick(&mut app, idx);
                let player = app.fs_video_player(idx).unwrap();
                let expected_serial = if preparation { serial + 1 } else { serial };
                assert_eq!(
                    player.current_seek_serial(),
                    expected_serial,
                    "{route:?}, ab={ab}, preparation={preparation}"
                );
                if preparation {
                    assert_eq!(player.position_secs(), 10.0);
                } else {
                    assert_eq!(player.position_secs(), 20.02);
                }
            }
        }
    }
}

#[test]
fn stem_1406_loop_check_before_preparation_returns_only_once() {
    for route in [
        Route::VideoChapter,
        Route::VideoBookmark,
        Route::VideoAudio,
        Route::Music,
    ] {
        for ab in [false, true] {
            for speed in [0.5, 0.8, 4.0] {
                for position in [19.99, 20.0, 20.01] {
                    let (mut app, idx) = stem_loop_fixture(route, ab);
                    let player = app.fs_video_player(idx).unwrap();
                    player.set_playback_speed(speed);
                    player.set_frozen_position_for_test(19.95);
                    stem_loop_tick(&mut app, idx);
                    let player = app.fs_video_player(idx).unwrap();
                    let serial = player.current_seek_serial();
                    player.set_frozen_position_for_test(position);
                    stem_loop_tick(&mut app, idx);
                    assert_eq!(
                        app.fs_video_player(idx).unwrap().current_seek_serial(),
                        serial + 1
                    );
                    stem_loop_tick(&mut app, idx);
                    assert_eq!(
                        app.fs_video_player(idx).unwrap().current_seek_serial(),
                        serial + 1
                    );
                    app.resume_after_stem_preparation(idx, true);
                    assert_eq!(app.fs_video_player(idx).unwrap().position_secs(), 10.0);
                    assert_eq!(
                        app.fs_video_player(idx).unwrap().current_seek_serial(),
                        serial + 2
                    );
                }
            }
        }
    }
}

#[test]
fn stem_1406_loop_continuous_and_user_seek_keep_existing_baseline_policy() {
    for route in [
        Route::VideoChapter,
        Route::VideoBookmark,
        Route::VideoAudio,
        Route::Music,
    ] {
        for ab in [false, true] {
            let (mut app, idx) = stem_loop_fixture(route, ab);
            app.video_continuous_mode = crate::video::VideoContinuousMode::Continuous;
            app.last_loop_pos.remove(&idx);
            app.fs_video_player(idx)
                .unwrap()
                .set_frozen_position_for_test(19.95);
            app.resume_after_stem_preparation(idx, true);
            assert!(!app.last_loop_pos.contains_key(&idx));
            land(&app, idx, 20.01);
            let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
            app.video_continuous_mode = crate::video::VideoContinuousMode::Off;
            stem_loop_tick(&mut app, idx);
            assert_eq!(
                app.fs_video_player(idx).unwrap().current_seek_serial(),
                serial
            );
            for target in [19.996, 20.2] {
                let player = app.fs_video_player(idx).unwrap();
                player.seek_immediate(target, SeekPlayback::StartPlayback, SeekOrigin::User);
                let serial = player.current_seek_serial();
                land(&app, idx, target.max(20.01));
                stem_loop_tick(&mut app, idx);
                assert_eq!(
                    app.fs_video_player(idx).unwrap().current_seek_serial(),
                    serial,
                    "{route:?}, ab={ab}, target={target}"
                );
            }
        }
    }
}

#[test]
fn stem_1406_loop_dsp_deferred_seek_uses_normal_paused_tick_baseline() {
    let (mut app, idx) = stem_loop_fixture(Route::VideoChapter, true);
    if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
        player.set_frozen_position_for_test(19.95);
        player.enable_dsp_acquisition_for_test();
    }
    let old_serial = app.fs_video_player(idx).unwrap().current_seek_serial();
    let old_baseline = app.last_loop_pos[&idx];
    app.resume_after_stem_preparation(idx, true);
    assert_eq!(
        app.fs_video_player(idx).unwrap().current_seek_serial(),
        old_serial
    );
    assert_eq!(app.last_loop_pos[&idx], old_baseline);
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.fs_video_player(idx).unwrap().current_seek_serial() == old_serial {
        stem_loop_tick(&mut app, idx);
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
            player.tick(&ctx);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "DSP handoff did not issue seek"
        );
        std::thread::yield_now();
    }
    let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
    assert_eq!(serial, old_serial + 1);
    // The ordinary tick while seeking supplies the deferred generation's baseline.
    stem_loop_tick(&mut app, idx);
    assert_eq!(app.last_loop_pos[&idx], (19.95, serial));
    land(&app, idx, 20.01);
    stem_loop_tick(&mut app, idx);
    assert_eq!(
        app.fs_video_player(idx).unwrap().current_seek_serial(),
        serial + 1
    );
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

/// Plays from 19.5 until the scheduled boundary tick requests a return. The presenter selects
/// every millisecond, even while the UI is late. The initial tick publishes the current interval.
fn pictures_shown_before_loop_return(
    app: &mut App,
    idx: usize,
    route: Route,
    mut queued: Vec<f64>,
    ui_delay_ms: u32,
) -> Vec<f64> {
    let player = app.fs_video_player(idx).unwrap();
    let serial = player.current_seek_serial();
    player.set_frozen_position_for_test(19.5);
    let deadline = app
        .tick_native_video_loop_boundary(idx)
        .expect("next boundary");
    assert_eq!(
        app.fs_video_player(idx).unwrap().current_seek_serial(),
        serial
    );
    let mut shown = Vec::new();
    let next_ui = 19.5 + deadline.as_secs_f64() + f64::from(ui_delay_ms) / 1000.0;
    for millis in 0..=1000 {
        let now = 19.5 + f64::from(millis) / 1000.0;
        let player = app.fs_video_player(idx).unwrap();
        player.set_frozen_position_for_test(now);
        let (taken, picture) = player.select_picture_for_test(&queued);
        shown.extend(picture);
        queued.drain(..taken);
        if now + 1.0e-9 >= next_ui {
            app.tick_native_video_loop_boundary(idx);
            assert_ne!(
                app.fs_video_player(idx).unwrap().current_seek_serial(),
                serial,
                "{route:?}: boundary tick must issue a loop seek"
            );
            return shown;
        }
    }
    panic!("{route:?}: never returned to the section start");
}

/// §1.1389: a marker starts the next section; B includes the selected picture.
#[test]
fn loop_end_1389_marker_and_ab_end_pictures_even_with_late_ui_for_two_cycles() {
    use crate::video::AbRepeatState::{Active, Off};
    for fps in [24.0, 30.0, 60.0] {
        let last = 20.0 - 1.0 / fps;
        let first = (-0.5_f64 * fps).ceil() as i32;
        let queued: Vec<_> = (first..=20).map(|n| 20.0 + f64::from(n) / fps).collect();
        for delay in [0, 30, 200] {
            for (route, ab, expected) in [
                (Route::VideoBookmark, Off, last),
                (Route::VideoChapter, Off, last),
                (Route::VideoBookmark, Active { a: 10.0, b: 20.0 }, 20.0),
                (Route::VideoBookmark, Active { a: 10.0, b: last }, last),
            ] {
                let (mut app, idx) = fixture(route, 15.0);
                app.fs_video_player(idx).unwrap().set_ab_repeat(ab);
                for cycle in 0..2 {
                    let shown = pictures_shown_before_loop_return(
                        &mut app,
                        idx,
                        route,
                        queued.clone(),
                        delay,
                    );
                    assert_eq!(
                        shown.last(),
                        Some(&expected),
                        "{route:?} {ab:?} fps={fps} delay={delay} cycle={cycle}"
                    );
                    assert!(shown.iter().all(|pts| *pts <= expected));
                    land(&app, idx, 10.0);
                    // The return tick's old serial cannot install a limit for the new serial.
                    // Until the next boundary tick, the new serial has no picture limit.
                    let player = app.fs_video_player(idx).unwrap();
                    player.set_frozen_position_for_test(20.1);
                    assert_eq!(player.select_picture_for_test(&[20.05]), (1, Some(20.05)));
                    player.set_frozen_position_for_test(10.0);
                    tick(&mut app, idx, route);
                }
            }
        }
    }
}

#[test]
fn loop_end_1389_variable_frames_rounded_chapter_and_no_later_frame() {
    use crate::video::AbRepeatState::Active;
    let queued = vec![19.5, 19.65, 19.902, 19.987, 20.0, 20.071, 20.073, 20.16];
    for offset in [-0.0004, 0.0004] {
        let route = Route::VideoChapter;
        let (mut app, idx) = fixture(route, 15.0);
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
            player.set_chapters_for_test(&[0.0, 10.0, 20.0 + offset]);
        }
        let shown = pictures_shown_before_loop_return(&mut app, idx, route, queued.clone(), 200);
        assert_eq!(shown.last(), Some(&19.987), "chapter offset {offset}");
    }
    for (b, last, count) in [
        (20.03, 20.0, queued.len()),
        (20.071, 20.071, queued.len()),
        (20.071, 20.071, 6),
    ] {
        let route = Route::VideoBookmark;
        let (mut app, idx) = fixture(route, 15.0);
        app.fs_video_player(idx)
            .unwrap()
            .set_ab_repeat(Active { a: 10.0, b });
        let shown =
            pictures_shown_before_loop_return(&mut app, idx, route, queued[..count].to_vec(), 200);
        assert_eq!(shown.last(), Some(&last));
    }
    let route = Route::VideoBookmark;
    let (mut app, idx) = fixture(route, 15.0);
    let shown = pictures_shown_before_loop_return(&mut app, idx, route, queued[..4].to_vec(), 200);
    assert_eq!(shown.last(), Some(&19.987));
}

#[test]
fn loop_end_1389_seek_and_paused_step_can_cross_end_then_resume() {
    use crate::video::AbRepeatState::{Active, Off};
    for route in [Route::VideoBookmark, Route::VideoChapter] {
        for ab in [Off, Active { a: 10.0, b: 20.0 }] {
            for playing in [false, true] {
                for (target, actual) in [(20.0, 20.0), (20.2, 20.25), (19.996, 20.0)] {
                    let (mut app, idx) = fixture(route, 15.0);
                    if target == 19.996 && matches!(ab, Off) {
                        if matches!(route, Route::VideoChapter) {
                            if let Some(FsCacheEntry::Video { player, .. }) =
                                app.fs_cache.get_mut(&idx)
                            {
                                player.set_chapters_for_test(&[0.0, 10.0, 19.99, 20.0]);
                            }
                        } else {
                            app.fullscreen_video_marker_cache
                                .as_mut()
                                .unwrap()
                                .bookmarks
                                .push(crate::video_bookmarks::VideoBookmarkMeta {
                                    id: 4,
                                    pts_secs: 19.99,
                                    title: None,
                                });
                        }
                    }
                    app.fs_video_player(idx).unwrap().set_ab_repeat(ab);
                    tick(&mut app, idx, route);
                    let player = app.fs_video_player(idx).unwrap();
                    let serial = player.current_seek_serial();
                    player.set_playing_with_origin(playing, PlaybackStartOrigin::UserPlay);
                    player.seek_immediate(target, SeekPlayback::PreserveIntent, SeekOrigin::User);
                    assert_ne!(player.current_seek_serial(), serial);
                    assert_eq!(
                        player.select_picture_for_test(&[actual]),
                        (1, Some(actual)),
                        "{route:?} {ab:?} {playing} {target}"
                    );
                    land(&app, idx, actual);
                    tick(&mut app, idx, route);
                    assert_eq!(app.fs_video_player(idx).unwrap().intent_playing(), playing);
                    if !playing && actual > 20.0 {
                        let player = app.fs_video_player(idx).unwrap();
                        player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
                        player.set_frozen_position_for_test(actual + 0.05);
                        assert!(player.is_playing());
                        assert_eq!(
                            player.select_picture_for_test(&[actual + 0.05]),
                            (1, Some(actual + 0.05))
                        );
                    }
                }
            }
            let (mut app, idx) = fixture(route, 19.98);
            app.fs_video_player(idx).unwrap().set_ab_repeat(ab);
            tick(&mut app, idx, route);
            let player = app.fs_video_player(idx).unwrap();
            player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
            player.set_last_displayed_pts_for_test(19.98);
            player.step_frame(1);
            assert_eq!(player.select_picture_for_test(&[20.02]), (1, Some(20.02)));
            player.complete_frame_step_for_test(19.98, 20.02);
            player.set_frozen_position_for_test(20.02);
            tick(&mut app, idx, route);
            let player = app.fs_video_player(idx).unwrap();
            assert!(!player.intent_playing());
            let serial = player.current_seek_serial();
            player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
            player.set_frozen_position_for_test(20.05);
            assert!(player.is_playing());
            // The parked tick already moved the limit to the landed interval.
            assert_eq!(player.select_picture_for_test(&[20.05]), (1, Some(20.05)));
            tick(&mut app, idx, route);
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.current_seek_serial(), serial);
            assert_eq!(player.select_picture_for_test(&[20.05]), (1, Some(20.05)));
        }
    }
}

#[test]
fn loop_end_1389_disabled_boundary_paths_release_picture_limit() {
    use crate::video::AbRepeatState::Active;
    for change in [
        "off",
        "full",
        "no bookmarks",
        "no cache",
        "continuous tick",
        "continuous poll",
        "ab clear",
        "audio mode",
    ] {
        let (mut app, idx) = fixture(Route::VideoBookmark, 15.0);
        if change == "ab clear" {
            app.settings.video_loop_mode = VideoLoopMode::Off;
            app.fs_video_player(idx)
                .unwrap()
                .set_ab_repeat(Active { a: 10.0, b: 20.0 });
        }
        tick(&mut app, idx, Route::VideoBookmark);
        let player = app.fs_video_player(idx).unwrap();
        player.set_frozen_position_for_test(20.1);
        assert_eq!(
            player.select_picture_for_test(&[20.05]),
            (0, None),
            "{change}"
        );
        player.set_frozen_position_for_test(15.0);
        match change {
            "off" => app.settings.video_loop_mode = VideoLoopMode::Off,
            "full" => app.settings.video_loop_mode = VideoLoopMode::Full,
            "no bookmarks" => app
                .fullscreen_video_marker_cache
                .as_mut()
                .unwrap()
                .bookmarks
                .clear(),
            "no cache" => app.fullscreen_video_marker_cache = None,
            "continuous tick" | "continuous poll" => {
                app.video_continuous_mode = crate::video::VideoContinuousMode::Continuous
            }
            "ab clear" => app.fs_video_player(idx).unwrap().clear_ab_repeat(),
            "audio mode" => app.video_audio_mode = Some(idx),
            _ => unreachable!(),
        }
        if matches!(change, "continuous poll" | "audio mode") {
            let ctx = egui::Context::default();
            ctx.run_ui(Default::default(), |_| {
                app.poll_video(&ctx);
            })
            .drop_without_applying_deltas();
        } else {
            tick(&mut app, idx, Route::VideoBookmark);
        }
        let player = app.fs_video_player(idx).unwrap();
        player.set_frozen_position_for_test(20.1);
        assert_eq!(
            player.select_picture_for_test(&[20.05]),
            (1, Some(20.05)),
            "{change}"
        );
    }
}

#[test]
fn loop_end_1389_paused_tick_protects_first_resume_at_four_times_speed() {
    use crate::video::AbRepeatState::{Active, Off};
    for (route, ab, expected) in [
        (Route::VideoBookmark, Off, 19.975),
        (Route::VideoChapter, Off, 19.975),
        (Route::VideoBookmark, Active { a: 10.0, b: 20.0 }, 20.0),
    ] {
        let (mut app, idx) = fixture(route, 19.95);
        let player = app.fs_video_player(idx).unwrap();
        player.set_ab_repeat(ab);
        player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
        player.set_playback_speed(4.0);
        player.set_frozen_position_for_test(19.95);
        let serial = player.current_seek_serial();
        assert!(!player.is_playing());
        assert!(!player.is_seeking());
        assert_eq!(app.tick_native_video_loop_boundary(idx), None);
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(player.current_seek_serial(), serial);
        player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
        assert!(player.is_playing());
        assert_eq!(player.playback_speed(), 4.0);
        let mut queued = vec![19.975, 20.0, 20.025, 20.1];
        let mut shown = Vec::new();
        // Fifty milliseconds of wall time before the UI runs again.
        for millis in 0..=50 {
            player.set_frozen_position_for_test(
                19.95 + f64::from(millis) * player.playback_speed() / 1000.0,
            );
            let (taken, picture) = player.select_picture_for_test(&queued);
            shown.extend(picture);
            queued.drain(..taken);
        }
        assert_eq!(shown.last(), Some(&expected), "{route:?} {ab:?}");
        assert_eq!(player.current_seek_serial(), serial);
    }
}

#[test]
fn loop_end_1389_paused_marker_edits_and_off_update_end_without_seeking() {
    let (mut app, idx) = fixture(Route::VideoBookmark, 15.0);
    let player = app.fs_video_player(idx).unwrap();
    player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
    let serial = player.current_seek_serial();
    for (edit, expected) in [
        ("initial", 18.0),
        ("add", 17.95),
        ("remove", 18.0),
        ("off", 20.0),
    ] {
        match edit {
            "initial" => {}
            "add" => app
                .fullscreen_video_marker_cache
                .as_mut()
                .unwrap()
                .bookmarks
                .push(crate::video_bookmarks::VideoBookmarkMeta {
                    id: 4,
                    pts_secs: 18.0,
                    title: None,
                }),
            "remove" => app
                .fullscreen_video_marker_cache
                .as_mut()
                .unwrap()
                .bookmarks
                .retain(|marker| marker.id != 4),
            "off" => app.settings.video_loop_mode = VideoLoopMode::Off,
            _ => unreachable!(),
        }
        let player = app.fs_video_player(idx).unwrap();
        player.set_frozen_position_for_test(15.0);
        assert_eq!(app.tick_native_video_loop_boundary(idx), None);
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(player.current_seek_serial(), serial, "{edit}");
        assert!(!player.is_playing());
        player.set_frozen_position_for_test(20.1);
        assert_eq!(
            player.select_picture_for_test(&[17.95, 18.0, 20.0]).1,
            Some(expected),
            "{edit}"
        );
    }
}

#[test]
fn loop_end_1389_paused_seek_has_no_limit_until_position_is_settled() {
    let (mut app, idx) = fixture(Route::VideoBookmark, 15.0);
    let player = app.fs_video_player(idx).unwrap();
    player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
    player.seek_immediate(19.9995, SeekPlayback::PreserveIntent, SeekOrigin::User);
    assert!(player.is_seeking());
    let serial = player.current_seek_serial();
    assert_eq!(app.tick_native_video_loop_boundary(idx), None);
    let player = app.fs_video_player(idx).unwrap();
    assert!(!player.is_playing());
    // Both are eligible with the seek override. The second is a normal candidate after
    // the first forced one, so a prematurely published limit would prevent selecting it.
    assert_eq!(
        player.select_picture_for_test(&[19.9995, 20.0]),
        (2, Some(20.0))
    );
    land(&app, idx, 19.9995);
    assert_eq!(app.tick_native_video_loop_boundary(idx), None);
    let player = app.fs_video_player(idx).unwrap();
    assert_eq!(player.current_seek_serial(), serial);
    assert!(!player.is_seeking());
    assert_eq!(player.select_picture_for_test(&[20.0]), (0, None));
}

#[test]
fn loop_end_1389_ab_clear_restores_bookmark_end_and_final_interval_is_unlimited() {
    use crate::video::AbRepeatState::Active;
    let route = Route::VideoBookmark;
    let (mut app, idx) = fixture(route, 15.0);
    app.fs_video_player(idx)
        .unwrap()
        .set_ab_repeat(Active { a: 10.0, b: 18.0 });
    tick(&mut app, idx, route);
    let player = app.fs_video_player(idx).unwrap();
    player.set_frozen_position_for_test(18.1);
    assert_eq!(player.select_picture_for_test(&[18.05]), (0, None));
    player.set_frozen_position_for_test(15.0);
    player.clear_ab_repeat();
    apply(&mut app, idx, route);
    tick(&mut app, idx, route);
    let player = app.fs_video_player(idx).unwrap();
    player.set_frozen_position_for_test(20.1);
    assert_eq!(
        player.select_picture_for_test(&[18.05, 20.0]),
        (1, Some(18.05))
    );
    player.seek_immediate(20.2, SeekPlayback::StartPlayback, SeekOrigin::User);
    land(&app, idx, 20.2);
    tick(&mut app, idx, route);
    let player = app.fs_video_player(idx).unwrap();
    player.set_frozen_position_for_test(21.0);
    assert_eq!(player.select_picture_for_test(&[21.0]), (1, Some(21.0)));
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
