//! Headless A-B state/handler coverage. No native window or decoder is launched.
use super::*;
use crate::video::{AbRepeatState, PlaybackStartOrigin, VideoContinuousMode, VideoPlayer};

fn setup(music: bool, pos: f64, playing: bool) -> (phase_c_support::AppTestEnv, usize) {
    let mut app = phase_c_support::setup_app();
    app.settings.audio_normalize_enabled = false;
    app.settings.video_loop_mode = crate::settings::VideoLoopMode::Off;
    app.settings.video_continuous_mode = VideoContinuousMode::Off;
    app.video_continuous_mode = VideoContinuousMode::Off;
    let path = PathBuf::from(if music {
        r"C:\clips\ab-repeat.flac"
    } else {
        r"C:\clips\ab-repeat.mp4"
    });
    let idx = install_native_deadline_player(&mut app, path.clone(), pos, 30.0, playing);
    if music {
        app.items[idx] = GridItem::Audio(path);
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
            player.set_has_video_for_test(false);
        }
    }
    app.fullscreen_idx = Some(idx);
    app.fs_video_player(idx)
        .unwrap()
        .set_playing_with_origin(playing, PlaybackStartOrigin::UserPlay);
    (app, idx)
}

fn surface(music: bool) -> VideoKeyActionSurface {
    if music {
        VideoKeyActionSurface::EguiMusic
    } else {
        VideoKeyActionSurface::Native
    }
}

fn install_boundaries(app: &mut App, idx: usize, music: bool) {
    let path = app.fs_video_player(idx).unwrap().path().clone();
    let bookmarks = [0.0, 5.0, 10.0]
        .into_iter()
        .enumerate()
        .map(|(id, pts_secs)| crate::video_bookmarks::VideoBookmarkMeta {
            id: id as i64,
            pts_secs,
            title: None,
        })
        .collect::<Vec<_>>();
    if music {
        app.settings.video_loop_mode = crate::settings::VideoLoopMode::Bookmark;
        app.music_bookmarks_loaded_for = Some(path);
        app.music_bookmarks = bookmarks;
    } else {
        app.settings.video_loop_mode = crate::settings::VideoLoopMode::Chapter;
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
            player.set_chapters_for_test(&[0.0, 5.0, 10.0]);
        }
        app.fullscreen_video_marker_cache = Some(FullscreenVideoMarkerCache {
            fs_idx: idx,
            path,
            pin_pts: None,
            pin_thumbnail: None,
            pin_thumb_current: false,
            bookmarks,
            bookmark_thumbnails: Default::default(),
            chapter_thumbnails: Default::default(),
        });
    }
}

fn playing_position(app: &mut App, idx: usize, position: f64) {
    if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
        player.configure_native_timing_for_test(position, 30.0, true, false);
    } else {
        panic!("missing test player");
    }
}

fn poll_disabled_boundary_crossing(app: &mut App, idx: usize, ctx: &egui::Context) -> u64 {
    let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
    for position in [6.0, 15.0] {
        playing_position(app, idx, position);
        app.poll_video(ctx);
        assert!(!app.last_loop_pos.contains_key(&idx));
        assert_eq!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial
        );
    }
    serial
}

fn assert_first_resumed_poll_does_not_seek(
    app: &mut App,
    idx: usize,
    serial: u64,
    ctx: &egui::Context,
) {
    app.poll_video(ctx);
    let player = app.fs_video_player(idx).unwrap();
    assert!(player.loop_enabled_for_test());
    assert!(
        player.is_playing(),
        "the resumed boundary check must run while playing"
    );
    assert_eq!(player.current_seek_serial(), serial);
    assert!(player.position_secs() >= 15.0);
}

fn assert_active_boundary(app: &mut App, idx: usize) {
    let ctx = egui::Context::default();
    // Poll a rewind baseline, then a fresh crossing. Never install a synthetic baseline.
    playing_position(app, idx, 6.0);
    app.poll_video(&ctx);
    let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
    app.fs_video_player(idx)
        .unwrap()
        .set_position_for_test(8.01);
    app.poll_video(&ctx);
    let player = app.fs_video_player(idx).unwrap();
    assert!(player.current_seek_serial() > serial);
    assert_eq!(player.user_seek_base_secs(), 2.0);
    assert_eq!(player.loop_target_secs(), 2.0);
}

#[test]
fn ab_repeat_active_apply_preserves_crossing_baseline_for_video_and_music() {
    for music in [false, true] {
        let (mut app, idx) = setup(music, 7.95, true);
        app.fs_video_player(idx)
            .unwrap()
            .set_ab_repeat(AbRepeatState::Active { a: 2.0, b: 8.0 });
        let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
        // Exact previous-tick input for the normal-apply regression, not a resume test.
        let baseline = (7.95, serial);
        app.last_loop_pos.insert(idx, baseline);
        playing_position(&mut app, idx, 8.01);
        app.apply_current_media_loop_mode(idx);
        assert_eq!(app.last_loop_pos[&idx], baseline);
        app.poll_video(&egui::Context::default());
        let player = app.fs_video_player(idx).unwrap();
        assert!(player.current_seek_serial() > serial);
        assert_eq!(player.user_seek_base_secs(), 2.0);
        assert_eq!(player.loop_target_secs(), 2.0);
    }
}

#[test]
fn regular_chapter_and_bookmark_resume_starts_with_fresh_baseline_in_other_context() {
    for music in [false, true] {
        let (mut app, idx) = setup(false, 6.0, false);
        let ctx = egui::Context::default();
        install_boundaries(&mut app, idx, false);
        let other = app.push_window_context_for_test(&ctx, 1145, |owner| {
            let path = PathBuf::from(if music { "other.flac" } else { "other.mp4" });
            owner.items = (0..=idx)
                .map(|_| {
                    if music {
                        GridItem::Audio(path.clone())
                    } else {
                        GridItem::Video(path.clone())
                    }
                })
                .collect();
            owner.fullscreen_idx = Some(idx);
            let mut player = VideoPlayer::stream_ready_disconnected_for_test(path);
            player.set_has_video_for_test(!music);
            owner.fs_cache.insert(
                idx,
                FsCacheEntry::Video {
                    player: Box::new(player),
                    load_seq: 0,
                },
            );
            install_boundaries(owner, idx, music);
            if music {
                owner
                    .music_bookmarks
                    .push(crate::video_bookmarks::VideoBookmarkMeta {
                        id: 3,
                        pts_secs: 20.0,
                        title: None,
                    });
            } else if let Some(FsCacheEntry::Video { player, .. }) = owner.fs_cache.get_mut(&idx) {
                player.set_chapters_for_test(&[0.0, 5.0, 10.0, 20.0]);
            }
            playing_position(owner, idx, 6.0);
            owner.apply_current_media_loop_mode(idx);
            owner.poll_video(&ctx);
        });
        app.set_video_continuous_mode_common(&ctx, idx, VideoContinuousMode::Continuous);
        let serial = app
            .with_viewer_context(other, |owner| {
                assert_eq!(owner.player_ab_repeat(idx), AbRepeatState::Off);
                poll_disabled_boundary_crossing(owner, idx, &ctx)
            })
            .unwrap();
        // Only the initiating context runs apply. The other context must rely on Phase 3.
        app.set_video_continuous_mode_common(&ctx, idx, VideoContinuousMode::Off);
        app.with_viewer_context(other, |owner| {
            assert_first_resumed_poll_does_not_seek(owner, idx, serial, &ctx);
            assert_eq!(owner.fs_video_player(idx).unwrap().loop_target_secs(), 10.0);
            owner
                .fs_video_player(idx)
                .unwrap()
                .set_position_for_test(20.01);
            owner.poll_video(&ctx);
            let player = owner.fs_video_player(idx).unwrap();
            assert!(player.current_seek_serial() > serial);
            assert_eq!(player.user_seek_base_secs(), 10.0);
        })
        .unwrap();
    }
}

fn prepare_last_disabled_poll(
    app: &mut App,
    idx: usize,
    boundary: f64,
    ctx: &egui::Context,
) -> u64 {
    let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
    playing_position(app, idx, boundary - 0.05);
    app.poll_video(ctx);
    assert!(!app.last_loop_pos.contains_key(&idx));
    assert_eq!(
        app.fs_video_player(idx).unwrap().current_seek_serial(),
        serial
    );
    // Cross only after the final disabled poll, without a seek/serial change.
    app.fs_video_player(idx)
        .unwrap()
        .set_position_for_test(boundary + 0.01);
    serial
}

fn assert_late_crossing_resume(
    app: &mut App,
    idx: usize,
    serial: u64,
    boundary: f64,
    target: f64,
    ctx: &egui::Context,
) {
    app.poll_video(ctx);
    let player = app.fs_video_player(idx).unwrap();
    assert!(player.is_playing());
    assert!(player.loop_enabled_for_test());
    assert_eq!(player.current_seek_serial(), serial);
    assert!(player.position_secs() >= boundary);
    // Go back with a real seek: only a seek moves the repeated section.
    let player = app.fs_video_player(idx).unwrap();
    player.seek(
        6.0,
        crate::video::SeekPlayback::PreserveIntent,
        crate::video::SeekOrigin::User,
    );
    player.complete_seek_for_test(6.0);
    player.consume_post_seek_output_for_test();
    player.present_position_for_test(6.0);
    let serial = player.current_seek_serial();
    playing_position(app, idx, 6.0);
    app.poll_video(ctx);
    // A new crossing after resumption must still loop normally.
    assert_eq!(
        app.fs_video_player(idx).unwrap().current_seek_serial(),
        serial
    );
    app.fs_video_player(idx)
        .unwrap()
        .present_position_for_test(boundary + 0.01);
    app.poll_video(ctx);
    let player = app.fs_video_player(idx).unwrap();
    assert!(player.current_seek_serial() > serial);
    assert_eq!(player.user_seek_base_secs(), target);
}

#[test]
fn disabled_to_enabled_gap_does_not_replay_ab_or_regular_boundaries() {
    for ab in [false, true] {
        for music in [false, true] {
            for other_context in [false, true] {
                let (mut app, idx) = setup(music, 6.0, true);
                let ctx = egui::Context::default();
                let active = AbRepeatState::Active { a: 2.0, b: 8.0 };
                if ab {
                    app.fs_video_player(idx).unwrap().set_ab_repeat(active);
                } else {
                    install_boundaries(&mut app, idx, music);
                }
                app.apply_current_media_loop_mode(idx);
                app.poll_video(&ctx);
                let other = other_context.then(|| {
                    app.push_window_context_for_test(&ctx, 1146, |owner| {
                        let path = PathBuf::from(if music { "gap.flac" } else { "gap.mp4" });
                        owner.items = (0..=idx)
                            .map(|_| {
                                if music {
                                    GridItem::Audio(path.clone())
                                } else {
                                    GridItem::Video(path.clone())
                                }
                            })
                            .collect();
                        owner.fullscreen_idx = Some(idx);
                        let mut player = VideoPlayer::stream_ready_disconnected_for_test(path);
                        player.set_has_video_for_test(!music);
                        owner.fs_cache.insert(
                            idx,
                            FsCacheEntry::Video {
                                player: Box::new(player),
                                load_seq: 0,
                            },
                        );
                        if ab {
                            owner.fs_video_player(idx).unwrap().set_ab_repeat(active);
                        } else {
                            install_boundaries(owner, idx, music);
                        }
                        playing_position(owner, idx, 6.0);
                        owner.apply_current_media_loop_mode(idx);
                        owner.poll_video(&ctx);
                    })
                });
                app.set_video_continuous_mode_common(&ctx, idx, VideoContinuousMode::Continuous);
                let boundary = if ab { 8.0 } else { 10.0 };
                let serial = if let Some(other) = other {
                    app.with_viewer_context(other, |owner| {
                        prepare_last_disabled_poll(owner, idx, boundary, &ctx)
                    })
                    .unwrap()
                } else {
                    prepare_last_disabled_poll(&mut app, idx, boundary, &ctx)
                };
                app.set_video_continuous_mode_common(&ctx, idx, VideoContinuousMode::Off);
                let target = if ab { 2.0 } else { 5.0 };
                if let Some(other) = other {
                    app.with_viewer_context(other, |owner| {
                        assert!(!owner.last_loop_pos.contains_key(&idx));
                        assert_late_crossing_resume(owner, idx, serial, boundary, target, &ctx);
                    })
                    .unwrap();
                } else {
                    assert_late_crossing_resume(&mut app, idx, serial, boundary, target, &ctx);
                }
            }
        }
    }
}

#[test]
fn ab_pending_and_cancel_preserve_chapter_and_music_bookmark_crossing() {
    for music in [false, true] {
        for presses in [0, 1, 2] {
            let (mut app, idx) = setup(music, 4.9, true);
            install_boundaries(&mut app, idx, music);
            app.apply_current_media_loop_mode(idx);
            let player = app.fs_video_player(idx).unwrap();
            let serial = player.current_seek_serial();
            let baseline = app.last_loop_pos[&idx];
            player.set_position_for_test(5.01);
            for _ in 0..presses {
                assert!(app.advance_ab_repeat(&egui::Context::default(), idx, surface(music)));
                assert_eq!(app.last_loop_pos[&idx], baseline);
                assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 0.0);
            }
            if music {
                app.tick_music_loop_boundary(idx);
            } else {
                app.tick_native_video_loop_boundary(idx);
            }
            let player = app.fs_video_player(idx).unwrap();
            assert!(player.current_seek_serial() > serial);
            assert_eq!(player.user_seek_base_secs(), 0.0);
        }
    }
}

#[test]
fn ab_repeat_global_continuous_suspends_and_resumes_both_registry_contexts() {
    let (mut app, idx) = setup(false, 3.0, false);
    let ctx = egui::Context::default();
    let active = AbRepeatState::Active { a: 2.0, b: 8.0 };
    app.fs_video_player(idx).unwrap().set_ab_repeat(active);
    app.apply_current_media_loop_mode(idx);
    let other = app.push_window_context_for_test(&ctx, 1143, |owner| {
        let path = PathBuf::from("other.mp4");
        owner.items = (0..=idx).map(|_| GridItem::Video(path.clone())).collect();
        owner.fullscreen_idx = Some(idx);
        let player = VideoPlayer::stream_ready_disconnected_for_test(path);
        player.set_ab_repeat(active);
        player.set_loop_target_secs(2.0);
        owner.fs_cache.insert(
            idx,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
    });
    app.set_video_continuous_mode_common(&ctx, idx, VideoContinuousMode::Continuous);
    assert_eq!(app.player_ab_repeat(idx), active);
    assert!(!app.fs_video_player(idx).unwrap().loop_enabled_for_test());
    assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 2.0);
    let main_serial = poll_disabled_boundary_crossing(&mut app, idx, &ctx);
    app.with_viewer_context(other, |owner| {
        assert_eq!(owner.player_ab_repeat(idx), active);
        let serial = poll_disabled_boundary_crossing(owner, idx, &ctx);
        let player = owner.fs_video_player(idx).unwrap();
        assert_eq!(player.ab_repeat(), active);
        assert!(!player.loop_enabled_for_test());
        assert_eq!(player.loop_target_secs(), 2.0);
        owner.set_video_continuous_mode_common(&ctx, idx, VideoContinuousMode::Off);
        assert_first_resumed_poll_does_not_seek(owner, idx, serial, &ctx);
        assert_eq!(owner.player_ab_repeat(idx), active);
        assert!(owner.fs_video_player(idx).unwrap().loop_enabled_for_test());
        assert_active_boundary(owner, idx);
    })
    .unwrap();
    assert_first_resumed_poll_does_not_seek(&mut app, idx, main_serial, &ctx);
    assert_eq!(app.player_ab_repeat(idx), active);
    assert!(app.fs_video_player(idx).unwrap().loop_enabled_for_test());
    assert_active_boundary(&mut app, idx);
}

#[test]
fn ab_repeat_other_context_open_does_not_clear_same_index_owner() {
    let (mut app, idx) = setup(false, 3.0, false);
    let ctx = egui::Context::default();
    let active = AbRepeatState::Active { a: 2.0, b: 8.0 };
    app.fs_video_player(idx).unwrap().set_ab_repeat(active);
    let other = app.push_window_context_for_test(&ctx, 1144, |owner| {
        owner.items = (0..=idx + 1)
            .map(|_| GridItem::Image(PathBuf::new()))
            .collect();
        owner.fullscreen_idx = Some(idx);
        owner.fs_cache.insert(
            idx,
            FsCacheEntry::Video {
                player: Box::new(VideoPlayer::stream_ready_disconnected_for_test(
                    "other.mp4".into(),
                )),
                load_seq: 0,
            },
        );
        owner.fs_video_player(idx).unwrap().set_ab_repeat(active);
    });
    app.with_viewer_context(other, |owner| {
        owner.open_fullscreen(idx + 1, HistoryTrigger::UserChosen);
        assert_eq!(owner.fullscreen_idx, Some(idx + 1));
        assert_eq!(owner.player_ab_repeat(idx), AbRepeatState::Off);
    })
    .unwrap();
    assert_eq!(app.player_ab_repeat(idx), active);
}

#[test]
fn ab_repeat_mode_roundtrip_preserves_player_state_and_active_target() {
    for state in [
        AbRepeatState::APending { a: 2.0 },
        AbRepeatState::Active { a: 2.0, b: 8.0 },
    ] {
        let (mut app, idx) = setup(false, 3.0, false);
        app.fs_video_player(idx).unwrap().set_ab_repeat(state);
        app.apply_current_media_loop_mode(idx);
        for audio_mode in [Some(idx), None] {
            app.video_audio_mode = audio_mode;
            app.apply_current_media_loop_mode(idx);
            app.poll_video(&egui::Context::default());
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.ab_repeat(), state);
            assert_eq!(
                player.loop_target_secs(),
                if matches!(state, AbRepeatState::Active { .. }) {
                    2.0
                } else {
                    0.0
                }
            );
        }
    }
}

#[test]
fn ab_repeat_handlers_swap_cancel_without_seek_and_ring_loop_is_excluded() {
    for music in [false, true] {
        for b in [4.0, 8.1] {
            let (mut app, idx) = setup(music, 8.0, false);
            let ctx = egui::Context::default();
            assert!(app.advance_ab_repeat(&ctx, idx, surface(music)));
            if music {
                app.music_seek_to(idx, b);
            } else {
                app.handle_native_video_seek_command(&ctx, idx, b);
            }
            let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
            assert!(app.advance_ab_repeat(&ctx, idx, surface(music)));
            let player = app.fs_video_player(idx).unwrap();
            if b < 8.0 {
                assert_eq!(player.ab_repeat(), AbRepeatState::Active { a: 4.0, b: 8.0 });
                assert_eq!(player.user_seek_base_secs(), 4.0);
            } else {
                assert_eq!(player.ab_repeat(), AbRepeatState::Off);
                assert_eq!(player.current_seek_serial(), serial);
            }
            assert!(!player.intent_playing());
            player.set_ab_repeat(AbRepeatState::APending { a: 2.0 });
            let before = app.settings.video_loop_mode;
            app.apply_ring_action(
                &ctx,
                crate::ring_shortcut::RingShortcutContext::VideoFullscreen,
                crate::ring_shortcut::RingActionId::VideoLoop,
                "ab_repeat_test",
            );
            assert_eq!(app.settings.video_loop_mode, before);
        }
    }
}

#[test]
fn ab_repeat_apply_and_poll_keep_active_priority_for_video_and_music() {
    for music in [false, true] {
        let (mut app, idx) = setup(music, 3.0, true);
        let ab = AbRepeatState::Active { a: 2.0, b: 8.0 };
        app.fs_video_player(idx).unwrap().set_ab_repeat(ab);
        app.apply_current_media_loop_mode(idx);
        assert!(app.fs_video_player(idx).unwrap().loop_enabled_for_test());
        assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 2.0);
        app.poll_video(&egui::Context::default());
        let player = app.fs_video_player(idx).unwrap();
        assert!(player.loop_enabled_for_test());
        assert_eq!(player.loop_target_secs(), 2.0);
        assert_eq!(player.ab_repeat(), ab);
    }
}

#[test]
fn ab_repeat_boundary_and_deadline_for_video_and_music() {
    for music in [false, true] {
        for (prev, cur, playing, changed_serial, should_seek) in [
            (1.0, 8.01, true, false, true),
            (1.0, 20.0, true, false, true),
            (9.0, 10.0, true, false, false),
            (3.0, 8.01, true, true, false),
            (3.0, 8.01, false, false, false),
        ] {
            let (mut app, idx) = setup(music, cur, playing);
            let player = app.fs_video_player(idx).unwrap();
            player.set_ab_repeat(AbRepeatState::Active { a: 2.0, b: 8.0 });
            app.apply_current_media_loop_mode(idx);
            let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
            app.last_loop_pos.insert(
                idx,
                (
                    prev,
                    if changed_serial {
                        serial.wrapping_sub(1)
                    } else {
                        serial
                    },
                ),
            );
            let deadline = if music {
                app.tick_music_loop_boundary(idx)
            } else {
                app.tick_native_video_loop_boundary(idx)
            };
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(
                player.current_seek_serial() > serial,
                should_seek,
                "music={music}, prev={prev}, cur={cur}"
            );
            assert_eq!(player.loop_target_secs(), 2.0);
            if should_seek {
                assert_eq!(player.user_seek_base_secs(), 2.0);
            }
            if !playing {
                assert!(deadline.is_none());
                assert!(!player.intent_playing());
            }
        }
        let (mut app, idx) = setup(music, 3.0, true);
        app.fs_video_player(idx)
            .unwrap()
            .set_ab_repeat(AbRepeatState::Active { a: 2.0, b: 8.0 });
        let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
        app.last_loop_pos.insert(idx, (2.5, serial));
        let deadline = if music {
            app.tick_music_loop_boundary(idx)
        } else {
            app.tick_native_video_loop_boundary(idx)
        }
        .unwrap();
        assert!(deadline > std::time::Duration::from_secs(4));
        assert!(deadline <= std::time::Duration::from_secs(5));
    }
}

fn frame_step_loop_setup(base: f64, bookmark: bool) -> (phase_c_support::AppTestEnv, usize) {
    let (mut app, idx) = setup(false, base, false);
    if bookmark {
        install_boundaries(&mut app, idx, false);
        app.settings.video_loop_mode = crate::settings::VideoLoopMode::Bookmark;
    } else {
        app.fs_video_player(idx)
            .unwrap()
            .set_ab_repeat(AbRepeatState::Active { a: 5.0, b: 10.0 });
    }
    app.apply_current_media_loop_mode(idx);
    app.fs_video_player(idx)
        .unwrap()
        .set_last_displayed_pts_for_test(base);
    (app, idx)
}

#[test]
fn frame_step_settled_pause_then_play_preserves_ab_and_bookmark_boundary_crossings() {
    for bookmark in [false, true] {
        for delay_secs in [0.0, 0.5] {
            for (base, picture, should_loop) in [
                (9.96, 10.0, false), // forward: B was crossed while paused
                (10.0, 9.96, true),  // reverse: resume at adopted audio across B
                (6.0, 6.04, false),  // away from the boundary
            ] {
                let (mut app, idx) = frame_step_loop_setup(base, bookmark);
                let player = app.fs_video_player(idx).unwrap();
                player.step_frame(if picture > base { 1 } else { -1 });
                player.complete_frame_step_for_test(base, picture);
                assert_eq!(player.engine_state_name(), "Paused");
                assert_eq!(player.position(), picture);
                let serial = player.current_seek_serial();
                // Real App paused tick records the displayed PTS in this seek epoch.
                assert!(app.tick_native_video_loop_boundary(idx).is_none());
                assert_eq!(app.last_loop_pos[&idx], (picture, serial));
                let player = app.fs_video_player(idx).unwrap();
                player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
                assert!(player.is_playing());
                player.freeze_playback_position_for_test();
                let resumed = player.position();
                assert_eq!(resumed, picture.max(base));
                // Supply the first playback tick's position without wall-clock sleeps.
                player.set_frozen_position_for_test(resumed + delay_secs);
                assert!(player.is_playing());
                assert_eq!(player.position(), resumed + delay_secs);
                app.tick_native_video_loop_boundary(idx);
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(
                    player.current_seek_serial() > serial,
                    should_loop,
                    "bookmark={bookmark}, delay={delay_secs}, base={base}, picture={picture}"
                );
                if should_loop {
                    assert_eq!(player.user_seek_base_secs(), 5.0);
                } else {
                    assert_eq!(player.current_seek_serial(), serial);
                }
            }
        }
    }
}

#[test]
fn frame_step_in_flight_play_keeps_last_paused_base_for_boundary_detection() {
    let (mut app, idx) = frame_step_loop_setup(9.96, false);
    let player = app.fs_video_player(idx).unwrap();
    player.step_frame(1);
    let serial = player.current_seek_serial();
    // Readiness has not settled: the last stopped tick still sees base.
    assert!(app.tick_native_video_loop_boundary(idx).is_none());
    assert_eq!(app.last_loop_pos[&idx], (9.96, serial));
    let player = app.fs_video_player(idx).unwrap();
    player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
    player.complete_frame_step_for_test(9.96, 10.0);
    assert_eq!(player.engine_state_name(), "Playing");
    player.freeze_playback_position_for_test();
    assert_eq!(player.position(), 10.0);
    assert!(player.is_playing());
    app.tick_native_video_loop_boundary(idx);
    let player = app.fs_video_player(idx).unwrap();
    assert_eq!(player.current_seek_serial(), serial + 1);
    assert_eq!(player.user_seek_base_secs(), 5.0);
}

#[test]
fn ab_repeat_actions_preserve_pause_and_restore_latest_loop_setting() {
    for route in [
        VideoKeyActionSurface::Native,
        VideoKeyActionSurface::EguiVideo,
        VideoKeyActionSurface::EguiMusic,
    ] {
        let music = route == VideoKeyActionSurface::EguiMusic;
        let (mut app, idx) = setup(music, 2.0, false);
        let ctx = egui::Context::default();
        assert!(matches!(
            app.execute_video_key_action(&ctx, idx, KeyAction::VideoAbRepeat, route),
            VideoKeyActionResult::Accepted(_)
        ));
        assert_eq!(
            app.player_ab_repeat(idx),
            AbRepeatState::APending { a: 2.0 }
        );
        assert!(!app.fs_video_player(idx).unwrap().loop_enabled_for_test());
        let before = app.settings.video_loop_mode;
        app.execute_video_key_action(&ctx, idx, KeyAction::VideoLoop, route);
        assert_eq!(app.settings.video_loop_mode, before);
        assert!(!app.native_video_script_action_admitted(idx, KeyAction::VideoLoop));
        app.fs_video_player(idx).unwrap().set_position_for_test(8.0);
        app.execute_video_key_action(&ctx, idx, KeyAction::VideoAbRepeat, route);
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(player.ab_repeat(), AbRepeatState::Active { a: 2.0, b: 8.0 });
        assert_eq!(player.user_seek_base_secs(), 2.0);
        assert!(!player.intent_playing());
        app.execute_video_key_action(&ctx, idx, KeyAction::VideoLoop, route);
        assert_eq!(app.settings.video_loop_mode, before);
        // Preferences may change the stored intent while A-B is active.
        app.settings.video_loop_mode = crate::settings::VideoLoopMode::Full;
        app.execute_video_key_action(&ctx, idx, KeyAction::VideoAbRepeat, route);
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(player.ab_repeat(), AbRepeatState::Off);
        assert!(player.loop_enabled_for_test());
        assert_eq!(player.loop_target_secs(), 0.0);
    }
}

#[test]
fn ab_repeat_continuous_setters_preserve_pending_and_active_and_reject_advance() {
    for music in [false, true] {
        for video_setter in [false, true] {
            for ab in [
                AbRepeatState::APending { a: 2.0 },
                AbRepeatState::Active { a: 2.0, b: 8.0 },
            ] {
                let (mut app, idx) = setup(music, 3.0, false);
                app.settings.video_loop_mode = crate::settings::VideoLoopMode::Full;
                app.fs_video_player(idx).unwrap().set_ab_repeat(ab);
                app.apply_current_media_loop_mode(idx);
                let target = app.fs_video_player(idx).unwrap().loop_target_secs();
                let ctx = egui::Context::default();
                if video_setter {
                    app.set_video_continuous_mode_common(
                        &ctx,
                        idx,
                        VideoContinuousMode::Continuous,
                    );
                } else {
                    app.set_music_continuous_mode(&ctx, idx, VideoContinuousMode::Continuous);
                }
                assert_eq!(app.player_ab_repeat(idx), ab);
                assert!(!app.fs_video_player(idx).unwrap().loop_enabled_for_test());
                app.poll_video(&ctx);
                assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), target);
                assert!(!app.advance_ab_repeat(&ctx, idx, surface(music)));
                assert!(!app.native_video_script_action_admitted(idx, KeyAction::VideoAbRepeat));
                assert_eq!(app.player_ab_repeat(idx), ab);
                let serial = poll_disabled_boundary_crossing(&mut app, idx, &ctx);
                if video_setter {
                    app.set_video_continuous_mode_common(&ctx, idx, VideoContinuousMode::Off);
                } else {
                    app.set_music_continuous_mode(&ctx, idx, VideoContinuousMode::Off);
                }
                assert_first_resumed_poll_does_not_seek(&mut app, idx, serial, &ctx);
                assert!(app.fs_video_player(idx).unwrap().loop_enabled_for_test());
                assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), target);
                if matches!(ab, AbRepeatState::Active { .. }) {
                    assert_active_boundary(&mut app, idx);
                }
            }
        }
    }
}

#[test]
fn ab_repeat_loading_player_refuses_advance() {
    let (mut app, idx) = setup(false, 2.0, false);
    let path = app.fs_video_player(idx).unwrap().path().clone();
    app.fs_cache.insert(
        idx,
        FsCacheEntry::Video {
            player: Box::new(VideoPlayer::disconnected_for_test(path, 2.0)),
            load_seq: 0,
        },
    );
    assert!(!app.advance_ab_repeat(&egui::Context::default(), idx, surface(false)));
    assert_eq!(app.player_ab_repeat(idx), AbRepeatState::Off);
}

#[test]
fn ab_repeat_clear_restores_each_regular_loop_mode() {
    use crate::settings::VideoLoopMode;
    for music in [false, true] {
        for mode in [
            VideoLoopMode::Off,
            VideoLoopMode::Full,
            VideoLoopMode::Chapter,
            VideoLoopMode::Bookmark,
        ] {
            let (mut app, idx) = setup(music, 6.0, false);
            app.settings.video_loop_mode = mode;
            let path = app.fs_video_player(idx).unwrap().path().clone();
            let bookmarks = vec![0.0, 5.0, 10.0]
                .into_iter()
                .enumerate()
                .map(|(id, pts_secs)| crate::video_bookmarks::VideoBookmarkMeta {
                    id: id as i64,
                    pts_secs,
                    title: None,
                })
                .collect::<Vec<_>>();
            if music {
                app.music_bookmarks_loaded_for = Some(path);
                app.music_bookmarks = bookmarks;
            } else {
                if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
                    player.set_chapters_for_test(&[0.0, 5.0, 10.0]);
                }
                app.fullscreen_video_marker_cache = Some(FullscreenVideoMarkerCache {
                    fs_idx: idx,
                    path,
                    pin_pts: None,
                    pin_thumbnail: None,
                    pin_thumb_current: false,
                    bookmarks,
                    bookmark_thumbnails: Default::default(),
                    chapter_thumbnails: Default::default(),
                });
            }
            app.fs_video_player(idx)
                .unwrap()
                .set_ab_repeat(AbRepeatState::Active { a: 2.0, b: 8.0 });
            app.apply_current_media_loop_mode(idx);
            assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 2.0);
            assert!(app.advance_ab_repeat(&egui::Context::default(), idx, surface(music)));
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.ab_repeat(), AbRepeatState::Off);
            assert_eq!(player.loop_enabled_for_test(), mode != VideoLoopMode::Off);
            let section =
                mode == VideoLoopMode::Bookmark || (!music && mode == VideoLoopMode::Chapter);
            assert_eq!(player.loop_target_secs(), if section { 5.0 } else { 0.0 });
        }
    }
}

#[test]
fn ab_repeat_accepting_b_at_eof_starts_from_a() {
    for music in [false, true] {
        let (mut app, idx) = setup(music, 2.0, false);
        let ctx = egui::Context::default();
        assert!(app.advance_ab_repeat(&ctx, idx, surface(music)));
        app.fs_video_player(idx).unwrap().mark_eof_for_test(30.0);
        assert!(app.advance_ab_repeat(&ctx, idx, surface(music)));
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(
            player.ab_repeat(),
            AbRepeatState::Active { a: 2.0, b: 30.0 }
        );
        assert_eq!(player.user_seek_base_secs(), 2.0);
        assert!(player.intent_playing());
    }
}

#[test]
fn ab_repeat_player_clear_resets_only_active_target_and_keeps_other_players() {
    let player = VideoPlayer::stream_ready_disconnected_for_test(PathBuf::from("first.mp4"));
    let other = VideoPlayer::stream_ready_disconnected_for_test(PathBuf::from("other.mp4"));
    let active = AbRepeatState::Active { a: 2.0, b: 8.0 };
    other.set_ab_repeat(active);
    other.set_loop_target_secs(2.0);
    player.set_ab_repeat(AbRepeatState::APending { a: 3.0 });
    player.set_loop_target_secs(1.0);
    player.clear_ab_repeat();
    assert_eq!(player.loop_target_secs(), 1.0);
    player.set_ab_repeat(active);
    player.set_loop_target_secs(2.0);
    player.clear_ab_repeat();
    assert_eq!(player.ab_repeat(), AbRepeatState::Off);
    assert_eq!(player.loop_target_secs(), 0.0);
    assert_eq!(other.ab_repeat(), active);
    assert_eq!(other.loop_target_secs(), 2.0);
}

#[test]
fn ab_repeat_admitted_open_clears_old_cached_player_but_refresh_keeps_it() {
    let mut app = phase_c_support::setup_app();
    app.settings.audio_normalize_enabled = false;
    let first = app.items.len();
    for name in ["first.mp4", "second.mp4"] {
        let path = PathBuf::from(r"C:\clips").join(name);
        let idx = app.items.len();
        app.items.push(GridItem::Video(path.clone()));
        app.thumbnails.push(ThumbnailState::Pending);
        app.fs_cache.insert(
            idx,
            FsCacheEntry::Video {
                player: Box::new(VideoPlayer::stream_ready_disconnected_for_test(path)),
                load_seq: 0,
            },
        );
    }
    app.settings.video_loop_mode = crate::settings::VideoLoopMode::Full;
    app.items[first + 1] = GridItem::Image(PathBuf::new());
    app.fs_cache.remove(&(first + 1));
    app.fullscreen_idx = Some(first);
    let ab = AbRepeatState::Active { a: 2.0, b: 8.0 };
    app.fs_video_player(first).unwrap().set_ab_repeat(ab);
    app.fs_video_player(first)
        .unwrap()
        .set_loop_target_secs(2.0);
    app.open_fullscreen(first, HistoryTrigger::UserChosen);
    assert_eq!(app.player_ab_repeat(first), ab);
    // Rejected candidates must not retire the current player's interval.
    app.open_fullscreen(usize::MAX, HistoryTrigger::UserChosen);
    assert_eq!(app.player_ab_repeat(first), ab);
    app.open_fullscreen(first + 1, HistoryTrigger::UserChosen);
    assert_eq!(app.fullscreen_idx, Some(first + 1));
    let player = app
        .fs_video_player(first)
        .expect("neighbor remains cached without a native source handoff");
    assert_eq!(player.ab_repeat(), AbRepeatState::Off);
    assert_eq!(player.loop_target_secs(), 0.0);
    app.open_fullscreen(first, HistoryTrigger::UserChosen);
    app.poll_video(&egui::Context::default());
    let player = app.fs_video_player(first).unwrap();
    assert_eq!(player.ab_repeat(), AbRepeatState::Off);
    assert!(player.loop_enabled_for_test());
    assert_eq!(player.loop_target_secs(), 0.0);
}

fn individual_action(
    app: &mut App,
    idx: usize,
    route: VideoKeyActionSurface,
    action: KeyAction,
    pos: f64,
) -> bool {
    let player = app.fs_video_player(idx).unwrap();
    // Model navigation before the edit, including any previous unpresented seek.
    if player.user_seek_base_secs() != pos {
        player.seek_immediate(
            pos,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
    }
    matches!(
        app.execute_video_key_action(&egui::Context::default(), idx, action, route),
        VideoKeyActionResult::Accepted(_)
    )
}

#[test]
fn ab_repeat_individual_actions_edit_both_orders_and_preserve_pause_on_all_surfaces() {
    use KeyAction::{
        VideoAbRepeatClear as Clear, VideoAbRepeatSetEnd as End, VideoAbRepeatSetStart as Start,
    };
    for route in [
        VideoKeyActionSurface::Native,
        VideoKeyActionSurface::EguiVideo,
        VideoKeyActionSurface::EguiMusic,
    ] {
        for end_first in [false, true] {
            let (mut app, idx) = setup(route == VideoKeyActionSurface::EguiMusic, 2.0, false);
            assert!(!individual_action(&mut app, idx, route, Clear, 2.0));
            if end_first {
                assert!(individual_action(&mut app, idx, route, End, 8.0));
                assert_eq!(
                    app.player_ab_repeat(idx),
                    AbRepeatState::Active { a: 0.0, b: 8.0 }
                );
                assert_eq!(app.fs_video_player(idx).unwrap().user_seek_base_secs(), 0.0);
                let player = app.fs_video_player(idx).unwrap();
                assert!(!player.intent_playing());
                assert!(player.loop_enabled_for_test());
                assert_eq!(player.loop_target_secs(), 0.0);
            } else {
                assert!(individual_action(&mut app, idx, route, Start, 2.0));
                assert_eq!(
                    app.player_ab_repeat(idx),
                    AbRepeatState::APending { a: 2.0 }
                );
                assert!(individual_action(&mut app, idx, route, End, 8.0));
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(player.ab_repeat(), AbRepeatState::Active { a: 2.0, b: 8.0 });
                assert_eq!(player.user_seek_base_secs(), 2.0);
                assert!(!player.intent_playing());
                assert!(player.loop_enabled_for_test());
                assert_eq!(player.loop_target_secs(), 2.0);
            }
            app.fs_video_player(idx).unwrap().seek_immediate(
                3.0,
                crate::video::SeekPlayback::PreserveIntent,
                crate::video::SeekOrigin::User,
            );
            let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
            assert!(individual_action(&mut app, idx, route, Start, 3.0));
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.ab_repeat(), AbRepeatState::Active { a: 3.0, b: 8.0 });
            assert_eq!(player.current_seek_serial(), serial);
            assert_eq!(player.user_seek_base_secs(), 3.0);
            assert_eq!(player.loop_target_secs(), 3.0);
            assert!(individual_action(&mut app, idx, route, End, 9.0));
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.ab_repeat(), AbRepeatState::Active { a: 3.0, b: 9.0 });
            assert_eq!(player.user_seek_base_secs(), 3.0);
            assert!(!player.intent_playing());
            app.settings.video_loop_mode = crate::settings::VideoLoopMode::Full;
            assert!(individual_action(&mut app, idx, route, Clear, 4.0));
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.ab_repeat(), AbRepeatState::Off);
            assert!(player.loop_enabled_for_test());
            assert_eq!(player.loop_target_secs(), 0.0);
            assert!(individual_action(&mut app, idx, route, Start, 4.0));
            assert!(individual_action(&mut app, idx, route, Clear, 4.0));
            assert_eq!(app.player_ab_repeat(idx), AbRepeatState::Off);
        }
    }
}

#[test]
fn ab_repeat_individual_rejections_do_not_mutate_state_position_or_target() {
    use KeyAction::{VideoAbRepeatSetEnd as End, VideoAbRepeatSetStart as Start};
    for route in [
        VideoKeyActionSurface::Native,
        VideoKeyActionSurface::EguiVideo,
        VideoKeyActionSurface::EguiMusic,
    ] {
        for (state, action, pos) in [
            (AbRepeatState::Off, Start, 29.01),
            (AbRepeatState::APending { a: 2.0 }, Start, 29.01),
            (AbRepeatState::Off, End, 0.24),
            (AbRepeatState::APending { a: 2.0 }, End, 1.0),
            (AbRepeatState::APending { a: 2.0 }, End, 2.24),
            (AbRepeatState::Active { a: 2.0, b: 8.0 }, Start, 8.0),
            (AbRepeatState::Active { a: 2.0, b: 8.0 }, Start, 7.76),
            (AbRepeatState::Active { a: 2.0, b: 8.0 }, End, 2.0),
            (AbRepeatState::Active { a: 2.0, b: 8.0 }, End, 2.24),
            (AbRepeatState::Active { a: 2.0, b: 30.0 }, Start, 29.01),
            (AbRepeatState::APending { a: 29.5 }, End, 30.0),
        ] {
            let (mut app, idx) = setup(route == VideoKeyActionSurface::EguiMusic, pos, false);
            app.fs_video_player(idx).unwrap().set_ab_repeat(state);
            app.apply_current_media_loop_mode(idx);
            let player = app.fs_video_player(idx).unwrap();
            let serial = player.current_seek_serial();
            let target = player.loop_target_secs();
            assert!(!individual_action(&mut app, idx, route, action, pos));
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.ab_repeat(), state);
            assert_eq!(player.user_seek_base_secs(), pos);
            assert_eq!(player.current_seek_serial(), serial);
            assert_eq!(player.loop_target_secs(), target);
        }
    }
}

#[test]
fn ab_repeat_individual_and_advance_share_state_on_all_surfaces() {
    use AbRepeatState::{APending, Active, Off};
    use KeyAction::{
        VideoAbRepeat as Advance, VideoAbRepeatSetEnd as End, VideoAbRepeatSetStart as Start,
    };
    for route in [
        VideoKeyActionSurface::Native,
        VideoKeyActionSurface::EguiVideo,
        VideoKeyActionSurface::EguiMusic,
    ] {
        for steps in [
            vec![
                (Advance, 2.0, APending { a: 2.0 }),
                (End, 8.0, Active { a: 2.0, b: 8.0 }),
                (Advance, 3.0, Off),
            ],
            vec![
                (Start, 8.0, APending { a: 8.0 }),
                (Advance, 2.0, Active { a: 2.0, b: 8.0 }),
            ],
            vec![(Start, 3.0, APending { a: 3.0 }), (Advance, 3.0, Off)],
            vec![
                (Start, 2.0, APending { a: 2.0 }),
                (Advance, 8.0, Active { a: 2.0, b: 8.0 }),
            ],
            vec![
                (Start, 2.0, APending { a: 2.0 }),
                (End, 8.0, Active { a: 2.0, b: 8.0 }),
                (Start, 3.0, Active { a: 3.0, b: 8.0 }),
                (Advance, 3.0, Off),
            ],
        ] {
            let (mut app, idx) = setup(route == VideoKeyActionSurface::EguiMusic, 2.0, false);
            assert_eq!(app.player_ab_repeat(idx), Off);
            for (action, pos, expected) in steps {
                assert!(individual_action(&mut app, idx, route, action, pos));
                assert_eq!(
                    app.player_ab_repeat(idx),
                    expected,
                    "route={route:?}, action={action:?}"
                );
            }
        }
    }
}

#[test]
fn ab_repeat_individual_actions_reject_continuous_and_loading_on_all_surfaces() {
    for route in [
        VideoKeyActionSurface::Native,
        VideoKeyActionSurface::EguiVideo,
        VideoKeyActionSurface::EguiMusic,
    ] {
        for action in [
            KeyAction::VideoAbRepeatSetStart,
            KeyAction::VideoAbRepeatSetEnd,
            KeyAction::VideoAbRepeatClear,
        ] {
            for loading in [false, true] {
                let (mut app, idx) = setup(route == VideoKeyActionSurface::EguiMusic, 3.0, false);
                if loading {
                    let path = app.fs_video_player(idx).unwrap().path().clone();
                    app.fs_cache.insert(
                        idx,
                        FsCacheEntry::Video {
                            player: Box::new(VideoPlayer::disconnected_for_test(path, 3.0)),
                            load_seq: 0,
                        },
                    );
                } else {
                    app.video_continuous_mode = VideoContinuousMode::Continuous;
                    assert!(!app.native_video_script_action_admitted(idx, action));
                }
                let state = AbRepeatState::Active { a: 2.0, b: 8.0 };
                app.fs_video_player(idx).unwrap().set_ab_repeat(state);
                assert!(!individual_action(&mut app, idx, route, action, 3.0));
                assert_eq!(app.player_ab_repeat(idx), state);
            }
        }
    }
}

#[test]
fn ab_repeat_individual_end_at_eof_restarts_at_a() {
    for route in [
        VideoKeyActionSurface::Native,
        VideoKeyActionSurface::EguiVideo,
        VideoKeyActionSurface::EguiMusic,
    ] {
        let (mut app, idx) = setup(route == VideoKeyActionSurface::EguiMusic, 2.0, false);
        app.fs_video_player(idx).unwrap().mark_eof_for_test(30.0);
        assert!(matches!(
            app.execute_video_key_action(
                &egui::Context::default(),
                idx,
                KeyAction::VideoAbRepeatSetEnd,
                route
            ),
            VideoKeyActionResult::Accepted(_)
        ));
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(
            player.ab_repeat(),
            AbRepeatState::Active { a: 0.0, b: 30.0 }
        );
        assert_eq!(player.user_seek_base_secs(), 0.0);
        assert!(player.intent_playing());
    }
}
#[test]
fn ab_repeat_individual_clear_restores_each_regular_loop_mode() {
    use crate::settings::VideoLoopMode;
    for music in [false, true] {
        for mode in [
            VideoLoopMode::Off,
            VideoLoopMode::Full,
            VideoLoopMode::Chapter,
            VideoLoopMode::Bookmark,
        ] {
            let (mut app, idx) = setup(music, 6.0, false);
            app.settings.video_loop_mode = mode;
            let path = app.fs_video_player(idx).unwrap().path().clone();
            let bookmarks = vec![0.0, 5.0, 10.0]
                .into_iter()
                .enumerate()
                .map(|(id, pts_secs)| crate::video_bookmarks::VideoBookmarkMeta {
                    id: id as i64,
                    pts_secs,
                    title: None,
                })
                .collect::<Vec<_>>();
            if music {
                app.music_bookmarks_loaded_for = Some(path);
                app.music_bookmarks = bookmarks;
            } else {
                if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) {
                    player.set_chapters_for_test(&[0.0, 5.0, 10.0]);
                }
                app.fullscreen_video_marker_cache = Some(FullscreenVideoMarkerCache {
                    fs_idx: idx,
                    path,
                    pin_pts: None,
                    pin_thumbnail: None,
                    pin_thumb_current: false,
                    bookmarks,
                    bookmark_thumbnails: Default::default(),
                    chapter_thumbnails: Default::default(),
                });
            }
            app.fs_video_player(idx)
                .unwrap()
                .set_ab_repeat(AbRepeatState::Active { a: 2.0, b: 8.0 });
            app.apply_current_media_loop_mode(idx);
            assert_eq!(app.fs_video_player(idx).unwrap().loop_target_secs(), 2.0);
            assert!(app.clear_ab_repeat_by_user(idx));
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.ab_repeat(), AbRepeatState::Off);
            assert_eq!(player.loop_enabled_for_test(), mode != VideoLoopMode::Off);
            let section =
                mode == VideoLoopMode::Bookmark || (!music && mode == VideoLoopMode::Chapter);
            assert_eq!(player.loop_target_secs(), if section { 5.0 } else { 0.0 });
        }
    }
}

#[test]
fn ab_repeat_individual_start_while_playing_loops_to_new_a_on_all_surfaces() {
    for route in [
        VideoKeyActionSurface::Native,
        VideoKeyActionSurface::EguiVideo,
        VideoKeyActionSurface::EguiMusic,
    ] {
        let music = route == VideoKeyActionSurface::EguiMusic;
        let (mut app, idx) = setup(music, 3.0, true);
        let ctx = egui::Context::default();
        let player = app.fs_video_player(idx).unwrap();
        player.set_ab_repeat(AbRepeatState::Active { a: 2.0, b: 8.0 });
        player.freeze_playback_position_for_test();
        player.set_frozen_position_for_test(3.0);
        app.apply_current_media_loop_mode(idx);
        let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
        assert!(matches!(
            app.execute_video_key_action(&ctx, idx, KeyAction::VideoAbRepeatSetStart, route),
            VideoKeyActionResult::Accepted(_)
        ));
        let player = app.fs_video_player(idx).unwrap();
        assert_eq!(player.ab_repeat(), AbRepeatState::Active { a: 3.0, b: 8.0 });
        assert_eq!(player.current_seek_serial(), serial);
        assert_eq!(player.user_seek_base_secs(), 3.0);
        assert!(player.intent_playing());
        assert!(player.loop_enabled_for_test());
        assert_eq!(player.loop_target_secs(), 3.0);

        // Establish the baseline via the normal playing tick, then cross the unchanged B.
        playing_position(&mut app, idx, 6.0);
        app.fs_video_player(idx)
            .unwrap()
            .freeze_playback_position_for_test();
        assert!(app.fs_video_player(idx).unwrap().is_playing());
        if music {
            app.tick_music_loop_boundary(idx);
        } else {
            app.tick_native_video_loop_boundary(idx);
        }
        assert_eq!(app.last_loop_pos[&idx].1, serial);
        assert_eq!(
            app.fs_video_player(idx).unwrap().current_seek_serial(),
            serial
        );
        app.fs_video_player(idx)
            .unwrap()
            .set_frozen_position_for_test(8.01);
        if music {
            app.tick_music_loop_boundary(idx);
        } else {
            app.tick_native_video_loop_boundary(idx);
        }
        let player = app.fs_video_player(idx).unwrap();
        assert!(player.current_seek_serial() > serial);
        assert_eq!(player.user_seek_base_secs(), 3.0);
        assert_eq!(player.loop_target_secs(), 3.0);
        assert!(player.intent_playing());
    }
}

#[test]
fn ab_repeat_individual_end_while_playing_uses_extended_and_shortened_b_on_all_surfaces() {
    for route in [
        VideoKeyActionSurface::Native,
        VideoKeyActionSurface::EguiVideo,
        VideoKeyActionSurface::EguiMusic,
    ] {
        for b in [9.0, 6.0] {
            let music = route == VideoKeyActionSurface::EguiMusic;
            let (mut app, idx) = setup(music, b, true);
            let ctx = egui::Context::default();
            let player = app.fs_video_player(idx).unwrap();
            player.set_ab_repeat(AbRepeatState::Active { a: 2.0, b: 8.0 });
            player.freeze_playback_position_for_test();
            player.set_frozen_position_for_test(b);
            app.apply_current_media_loop_mode(idx);
            assert!(matches!(
                app.execute_video_key_action(&ctx, idx, KeyAction::VideoAbRepeatSetEnd, route),
                VideoKeyActionResult::Accepted(_)
            ));
            let player = app.fs_video_player(idx).unwrap();
            assert_eq!(player.ab_repeat(), AbRepeatState::Active { a: 2.0, b });
            assert_eq!(player.user_seek_base_secs(), 2.0);
            assert!(player.intent_playing());
            assert!(player.loop_enabled_for_test());
            assert_eq!(player.loop_target_secs(), 2.0);
            let seek_serial = player.current_seek_serial();
            player.complete_seek_for_test(2.0);
            assert!(
                player.clock_is_seeking_for_test(),
                "readiness is not output consumption"
            );
            // No audio callback or presenter runs in this fixture. Retire the
            // current seek's override as real post-seek output consumption would.
            player.consume_post_seek_output_for_test();
            assert!(!player.clock_is_seeking_for_test());
            assert_eq!(player.current_seek_serial(), seek_serial);
            assert!(player.intent_playing());
            playing_position(&mut app, idx, 5.0);
            app.fs_video_player(idx)
                .unwrap()
                .freeze_playback_position_for_test();
            assert!(app.fs_video_player(idx).unwrap().is_playing());
            assert_eq!(app.fs_video_player(idx).unwrap().position_secs(), 5.0);
            if music {
                app.tick_music_loop_boundary(idx);
            } else {
                app.tick_native_video_loop_boundary(idx);
            }
            let serial = app.fs_video_player(idx).unwrap().current_seek_serial();
            assert_eq!(serial, seek_serial);
            assert_eq!(app.last_loop_pos[&idx], (5.0, serial));
            if b > 8.0 {
                app.fs_video_player(idx)
                    .unwrap()
                    .set_frozen_position_for_test(8.01);
                assert_eq!(app.fs_video_player(idx).unwrap().position_secs(), 8.01);
                if music {
                    app.tick_music_loop_boundary(idx);
                } else {
                    app.tick_native_video_loop_boundary(idx);
                }
                let player = app.fs_video_player(idx).unwrap();
                assert_eq!(
                    player.current_seek_serial(),
                    serial,
                    "old B must no longer loop"
                );
                assert_eq!(player.position_secs(), 8.01);
                assert_eq!(app.last_loop_pos[&idx], (8.01, serial));
                assert_eq!(player.ab_repeat(), AbRepeatState::Active { a: 2.0, b });
                assert!(player.intent_playing());
            }
            app.fs_video_player(idx)
                .unwrap()
                .set_frozen_position_for_test(b + 0.01);
            assert_eq!(app.fs_video_player(idx).unwrap().position_secs(), b + 0.01);
            if music {
                app.tick_music_loop_boundary(idx);
            } else {
                app.tick_native_video_loop_boundary(idx);
            }
            let player = app.fs_video_player(idx).unwrap();
            assert!(player.current_seek_serial() > serial);
            assert_eq!(player.user_seek_base_secs(), 2.0);
            assert_eq!(player.loop_target_secs(), 2.0);
            assert!(player.intent_playing());
        }
    }
}
