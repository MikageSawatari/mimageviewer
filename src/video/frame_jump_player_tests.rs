use super::*;

impl VideoPlayer {
    /// App boundary tests inject a completed packet scan, without opening a file.
    pub(crate) fn complete_frame_jump_for_test(&self, direction: i32, count: usize, target: f64) {
        let (tx, _) = begin(self, direction, count);
        tx.send(Some(target)).unwrap();
        self.poll_frame_jump();
    }
}

#[test]
fn frame_jump_1354_mid_gop_first_picture_reverse_is_inert() {
    let fixture = keyframe_seek_test_support::Fixture::load("mid-gop.ts");
    let base = fixture.frames[0].media_secs;
    for direction in [-1, 1] {
        let target = frame_jump::resolve(
            &fixture.path,
            base,
            direction,
            2,
            1.0 / 30.0,
            &AtomicBool::new(false),
        )
        .unwrap();
        let player = VideoPlayer::video_only_disconnected_for_test(fixture.path.clone());
        player.set_position_for_test(base);
        player.set_last_displayed_pts_for_test(base);
        let serial = player.current_seek_serial();
        player.complete_frame_jump_for_test(direction, 2, target);
        assert_eq!(
            player.current_seek_serial(),
            serial + u64::from(direction > 0)
        );
        assert_eq!(
            target,
            fixture.frames[if direction < 0 { 0 } else { 2 }].media_secs
        );
    }
}

fn player() -> VideoPlayer {
    let player = VideoPlayer::video_only_disconnected_for_test("frame-jump.mp4".into());
    player.set_position_for_test(10.0);
    player.set_last_displayed_pts_for_test(10.0);
    player
}

fn begin(
    player: &VideoPlayer,
    direction: i32,
    count: usize,
) -> (crossbeam_channel::Sender<Option<f64>>, Arc<AtomicBool>) {
    let mut result = None;
    player.step_frames_launch(direction, count, |_, _, _, _, _, cancel, tx| {
        result = Some((tx, cancel));
    });
    result.unwrap()
}

#[test]
fn frame_jump_1354_pending_is_inert_and_repeat_is_dropped() {
    let player = player();
    player.clock.set_audio_pts(9.5, 1.0, 1.0);
    let epoch = player.current_seek_serial();
    let position = player.position();
    let audio = player.clock.anchor_pts_for_test();
    player.clock.set_audio_raw_pending_secs(0.25);
    let (_tx, _) = begin(&player, -1, 30);
    player.step_frames_launch(1, 5, |_, _, _, _, _, _, _| panic!("repeat launched"));
    player.step_frame(1);
    player.step_frames_launch(1, 1, |_, _, _, _, _, _, _| panic!("single repeat launched"));
    player.poll_frame_jump();
    assert_eq!(player.current_seek_serial(), epoch);
    assert_eq!(player.position(), position);
    assert_eq!(player.clock.anchor_pts_for_test(), audio);
    assert_eq!(player.clock.audio_raw_pending_secs(), 0.25);
}

#[test]
fn frame_jump_1354_stale_seek_play_and_close() {
    for route in ["seek", "play", "close"] {
        let player = player();
        let (tx, cancel) = begin(&player, -1, 30);
        if route == "close" {
            drop(player);
            assert!(cancel.load(Ordering::Acquire));
            assert!(tx.send(Some(9.0)).is_err());
            continue;
        }
        if route == "seek" {
            player.seek_paused(20.0);
        } else {
            player.set_playing(true);
        }
        let serial = player.current_seek_serial();
        assert!(cancel.load(Ordering::Acquire));
        assert!(tx.send(Some(9.0)).is_err());
        player.poll_frame_jump();
        assert_eq!(player.current_seek_serial(), serial, "{route}");
        assert!(player.frame_jump.lock().unwrap().is_none());
        assert!(cancel.load(Ordering::Acquire));
    }
}

#[test]
fn frame_jump_1354_play_pause_invalidates_before_result_and_allows_new_request() {
    for route in ["play_pause", "seek", "immediate", "relative", "remote"] {
        let player = player();
        let (tx, cancel) = begin(&player, -1, 30);
        match route {
            "play_pause" => {
                player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
                player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
            }
            "seek" => player.seek(12.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
            "immediate" => {
                player.seek_immediate(12.0, SeekPlayback::PreserveIntent, SeekOrigin::User)
            }
            "relative" => {
                player.seek_relative(2.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            }
            "remote" => player.seek_for_remote_streaming(12.0),
            _ => unreachable!(),
        }
        assert!(cancel.load(Ordering::Acquire), "{route}");
        let pos = player.position();
        let serial = player.current_seek_serial();
        assert!(tx.send(Some(9.0)).is_err());
        player.poll_frame_jump();
        assert_eq!(player.position(), pos);
        assert_eq!(player.current_seek_serial(), serial);
        player.set_playing(false);
        let (_tx, new_cancel) = begin(&player, -1, 5);
        assert!(!new_cancel.load(Ordering::Acquire));
    }
}

#[cfg(windows)]
#[test]
fn frame_jump_1354_dsp_play_and_seek_invalidate_before_result() {
    for route in ["play", "seek"] {
        let mut player = VideoPlayer::stream_ready_disconnected_for_test("dsp-jump.mp4".into());
        player.enable_dsp_acquisition_for_test();
        player.set_position_for_test(10.0);
        player.set_last_displayed_pts_for_test(10.0);
        let (tx, cancel) = begin(&player, -1, 30);
        let info = player.info.take(); // Deterministically retain the DSP metadata handoff.
        if route == "play" {
            player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
        } else {
            player.seek(20.0, SeekPlayback::StartPlayback, SeekOrigin::User);
        }
        assert!(matches!(
            *player.dsp_handoff.lock().unwrap(),
            LocalDspAcquisition::AwaitingMetadata(_)
        ));
        assert!(cancel.load(Ordering::Acquire));
        let position = player.position();
        assert!(tx.send(Some(9.0)).is_err());
        player.poll_frame_jump();
        assert_eq!(player.position(), position);
        assert!(matches!(
            *player.dsp_handoff.lock().unwrap(),
            LocalDspAcquisition::AwaitingMetadata(_)
        ));
        player.info = info;
        let (_tx, cancel) = begin(&player, -1, 5);
        assert!(!cancel.load(Ordering::Acquire));
    }
}

#[test]
fn frame_jump_1354_poll_discards_invalid_unfinished_request() {
    for route in ["generation", "intent", "dsp"] {
        let player = player();
        let (_tx, cancel) = begin(&player, -1, 5);
        match route {
            "generation" => {
                player.clock.request_seek(12.0);
            }
            "intent" => player
                .engine
                .lock()
                .unwrap()
                .apply_internal_continuation(true, InternalContinuation::Transport),
            "dsp" => {
                #[cfg(windows)]
                {
                    *player.dsp_handoff.lock().unwrap() =
                        LocalDspAcquisition::AwaitingMetadata(LocalDspPosition::Exact(12.0));
                }
                #[cfg(not(windows))]
                {
                    continue;
                }
            }
            _ => unreachable!(),
        }
        player.poll_frame_jump();
        assert!(cancel.load(Ordering::Acquire), "{route}");
        assert!(player.frame_jump.lock().unwrap().is_none());
    }
}

#[test]
fn frame_jump_1354_landing_wait_covers_both_counts_and_releases() {
    for displayed in [true, false] {
        let player = player();
        player.complete_frame_jump_for_test(1, 30, 11.0);
        let serial = player.current_seek_serial();
        player.step_frame(1);
        player.step_frames_launch(1, 5, |_, _, _, _, _, _, _| panic!("landing repeat"));
        assert_eq!(player.current_seek_serial(), serial);
        if displayed {
            player.set_last_displayed_pts_for_test(11.0);
            player.displayed_frame_seq.fetch_add(1, Ordering::Release);
        }
        // No picture / EOF uses the same override release as one-frame stepping.
        player.clock.clear_seek_target_override(serial);
        // Without a new picture, both kinds of press start from the one still shown.
        let shown = if displayed { 11.0 } else { 10.0 };
        let (_tx, _) = begin(&player, 1, 5);
        assert_eq!(
            player.frame_jump.lock().unwrap().as_ref().unwrap().base,
            shown
        );
        player.cancel_frame_jump();
        player.step_frame(-1);
        assert_eq!(player.current_seek_serial(), serial + 1);
        assert_eq!(player.frame_step_base(), Some(shown));
    }
    let player = player();
    player.complete_frame_jump_for_test(1, 30, 11.0);
    player.set_last_displayed_pts_for_test(11.0);
    player.displayed_frame_seq.fetch_add(1, Ordering::Release);
    player.step_frame(1);
    assert_eq!(player.frame_step_base(), Some(11.0));
}

#[test]
fn frame_jump_1354_players_own_cancel_and_results() {
    let first = player();
    let second = player();
    let (_first_tx, first_cancel) = begin(&first, -1, 30);
    let (second_tx, second_cancel) = begin(&second, 1, 30);
    drop(first);
    assert!(first_cancel.load(Ordering::Acquire));
    assert!(!second_cancel.load(Ordering::Acquire));
    let serial = second.current_seek_serial();
    second_tx.send(Some(11.0)).unwrap();
    second.poll_frame_jump();
    assert_eq!(second.current_seek_serial(), serial + 1);
    assert_eq!(second.user_seek_base_secs(), 11.0);
}

#[test]
fn frame_jump_1354_tick_exact_tail_and_repeat_until_landing() {
    let mut player = player();
    player.info.as_mut().unwrap().duration_secs = 10.035;
    let (tx, _) = begin(&player, 1, 2);
    let serial = player.current_seek_serial();
    tx.send(Some(10.025)).unwrap();
    player.tick(&egui::Context::default());
    assert_eq!(player.current_seek_serial(), serial + 1);
    assert_eq!(player.user_seek_base_secs(), 10.025);
    assert!(!player.intent_playing());
    player.step_frames_launch(1, 2, |_, _, _, _, _, _, _| panic!("landing repeat"));
}

#[test]
fn frame_jump_1354_fallback_and_direction_after_clamp() {
    for (base, direction, expected) in [
        (10.0, -1, 9.0),
        (10.0, 1, 11.0),
        (29.8, 1, 29.9),
        (29.95, 1, 29.95),
        (30.0, 1, 30.0),
        (31.0, 1, 31.0),
        (0.0, -1, 0.0),
    ] {
        let player = player();
        player.set_position_for_test(base);
        player.set_last_displayed_pts_for_test(base);
        let serial = player.current_seek_serial();
        let (tx, _) = begin(&player, direction, 30);
        tx.send(None).unwrap();
        player.poll_frame_jump();
        assert!((player.user_seek_base_secs() - expected).abs() < 1e-9);
        assert_eq!(
            player.current_seek_serial(),
            serial + u64::from(expected != base)
        );
    }
}

#[test]
fn frame_jump_1354_one_frame_delegates_and_audio_only_is_inert() {
    for count in [0, 1] {
        for direction in [-1, 1] {
            let first = player();
            let second = player();
            first.step_frames_launch(direction, count, |_, _, _, _, _, _, _| panic!("N=1 worker"));
            second.step_frame(direction);
            assert_eq!(first.current_seek_serial(), second.current_seek_serial());
            assert_eq!(first.user_seek_base_secs(), second.user_seek_base_secs());
            assert_eq!(first.frame_step_base(), second.frame_step_base());
            assert_eq!(first.intent_playing(), second.intent_playing());
        }
    }
    let mut player = player();
    player.set_has_video_for_test(false);
    let serial = player.current_seek_serial();
    for count in [1, 30] {
        player.step_frames_launch(1, count, |_, _, _, _, _, _, _| panic!("audio worker"));
    }
    assert_eq!(player.current_seek_serial(), serial);
}

#[test]
fn frame_jump_1354_crossing_repeat_boundaries_matches_paused_seek() {
    for repeat in [
        AbRepeatState::Off,
        AbRepeatState::Active { a: 8.0, b: 12.0 },
    ] {
        for target in [6.0, 14.0] {
            let first = player();
            let second = player();
            for player in [&first, &second] {
                player.set_ab_repeat(repeat);
                player.set_loop_enabled(true);
                // Chapter/bookmark boundaries are owned by App; player retains
                // their published loop target just as it does on ordinary seek.
                player.set_loop_target_secs(8.0);
            }
            let (tx, _) = begin(&first, if target < 10.0 { -1 } else { 1 }, 30);
            tx.send(Some(target)).unwrap();
            first.poll_frame_jump();
            second.seek_paused(target);
            for player in [&first, &second] {
                player.complete_seek_for_test(target);
                player.consume_post_seek_output_for_test();
                player.set_frozen_position_for_test(target);
                player.set_playing(true);
            }
            assert_eq!(first.ab_repeat(), second.ab_repeat());
            assert_eq!(first.loop_target_secs(), second.loop_target_secs());
            assert_eq!(first.user_seek_base_secs(), second.user_seek_base_secs());
            assert_eq!(first.intent_playing(), second.intent_playing());
            assert_eq!(first.engine_state_name(), second.engine_state_name());
        }
    }
}

thread_local! {
    static FRAME_MOVES: std::cell::RefCell<Option<Vec<(i32, usize)>>> = const { std::cell::RefCell::new(None) };
}
pub(super) fn record_frame_move(direction: i32, count: usize) -> bool {
    FRAME_MOVES.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(moves) = slot.as_mut() {
            moves.push((direction, count));
            true
        } else {
            false
        }
    })
}
pub(crate) fn capture_frame_moves(f: impl FnOnce()) -> Vec<(i32, usize)> {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            FRAME_MOVES.with(|s| {
                s.borrow_mut().take();
            });
        }
    }
    FRAME_MOVES.with(|s| {
        assert!(s.borrow().is_none());
        *s.borrow_mut() = Some(Vec::new());
    });
    let _reset = Reset;
    f();
    FRAME_MOVES.with(|s| s.borrow_mut().take().unwrap())
}
