// Position-contract regressions. No saved interval or request-owner state.
use crate::video::{
    InternalContinuation, PlaybackStartOrigin, SeekOrigin, SeekPlayback, VideoPlayer,
};

fn player_at(position: f64) -> VideoPlayer {
    let player = VideoPlayer::stream_ready_disconnected_for_test("playback-position.mp4".into());
    player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
    player.seek(position, SeekPlayback::StartPlayback, SeekOrigin::User);
    land(&player, position);
    player
}

fn land(player: &VideoPlayer, actual: f64) {
    player.complete_seek_for_test(actual);
    player.consume_post_seek_output_for_test();
    player.set_frozen_position_for_test(actual);
}

#[test]
fn playback_position_1290_floor_survives_preroll_without_display_and_releases_to_clock() {
    let player = player_at(10.0);
    let displayed = player.displayed_frame_seq();
    player.set_frozen_position_for_test(9.9997);
    assert_eq!(player.loop_position_secs(), 10.0);
    assert_eq!(player.marker_selection_position_secs(), 10.0);
    player.set_frozen_position_for_test(15.0);
    assert_eq!(player.loop_position_secs(), 15.0);
    assert_eq!(player.marker_selection_position_secs(), 15.0);
    assert_eq!(player.displayed_frame_seq(), displayed);
    player.seek(5.0, SeekPlayback::StartPlayback, SeekOrigin::User);
    land(&player, 4.9997);
    assert_eq!(player.loop_position_secs(), 5.0);
}

#[test]
fn playback_position_1290_failed_seek_then_configuration_reseek_uses_actual_position() {
    for immediate in [false, true] {
        for continuation in [
            InternalContinuation::Normalize,
            InternalContinuation::Seek,
            InternalContinuation::Dsp,
            InternalContinuation::AudioTrack,
        ] {
            let player = player_at(25.0);
            player
                .clock
                .mark_seek_interrupted(player.current_seek_serial());
            player.set_frozen_position_for_test(5.0);
            assert_eq!(player.loop_position_secs(), 5.0);
            if immediate {
                player.seek_with_play_state(5.0, true, SeekOrigin::Internal(continuation));
            } else {
                player.seek(
                    5.0,
                    SeekPlayback::StartPlayback,
                    SeekOrigin::Internal(continuation),
                );
            }
            land(&player, 5.0);
            assert_eq!(player.loop_position_secs(), 5.0);
            assert_eq!(player.marker_selection_position_secs(), 5.0);
        }
    }
}

#[test]
fn playback_position_1290_pause_cancels_pending25_and_keeps_issued5() {
    for toggle in [false, true] {
        let player = player_at(5.0);
        player.seek(5.0, SeekPlayback::StartPlayback, SeekOrigin::User);
        player.complete_seek_for_test(5.0); // keep override until output consumes it
        player.seek(25.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
        assert_eq!(
            player
                .user_seek_coalesce
                .lock()
                .unwrap()
                .pending_target_secs,
            Some(25.0)
        );
        assert_eq!(player.marker_selection_position_secs(), 25.0);
        let before = player.playback_moves();
        if toggle {
            player.toggle_play_with_origin(PlaybackStartOrigin::UserPlay);
        } else {
            player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
        }
        assert_eq!(
            player
                .user_seek_coalesce
                .lock()
                .unwrap()
                .pending_target_secs,
            None
        );
        let after = player.playback_moves();
        assert_eq!(after.moves, before.moves + 1);
        assert_eq!(after.loop_returns, before.loop_returns);
        player.consume_post_seek_output_for_test();
        player.set_frozen_position_for_test(5.0);
        assert_eq!(player.marker_selection_position_secs(), 5.0);
        assert!(!player.intent_playing());
    }
}

#[cfg(windows)]
#[test]
fn playback_position_1290_dsp_request_takes_precedence_over_current_clock() {
    let player = player_at(5.0);
    *player.dsp_handoff.lock().unwrap() = crate::video::LocalDspAcquisition::AwaitingMetadata(
        crate::video::LocalDspPosition::Exact(25.0),
    );
    assert_eq!(player.loop_position_secs(), 5.0);
    assert_eq!(player.marker_selection_position_secs(), 25.0);
    *player.dsp_handoff.lock().unwrap() = crate::video::LocalDspAcquisition::Idle;
}

#[cfg(windows)]
fn eof_cycle(player: &mut VideoPlayer) -> f64 {
    let serial = player.current_seek_serial();
    let before = player.playback_moves();
    player.notify_demux_exhausted_for_test();
    let ctx = egui::Context::default();
    player.tick(&ctx);
    assert!(player.eof_loop_quiet_since.is_some());
    player.backdate_eof_quiet_for_test(std::time::Duration::from_millis(49));
    player.tick(&ctx);
    assert_eq!(player.current_seek_serial(), serial + 1);
    let after = player.playback_moves();
    assert_eq!(after.moves, before.moves);
    assert_eq!(after.loop_returns, before.loop_returns + 1);
    player.clock.take_seek_request().unwrap().target_secs
}

#[cfg(windows)]
#[test]
fn playback_position_1290_actual_eof_two_cycles_keep_preroll_floor_native_and_non_native() {
    for native in [false, true] {
        let mut player = player_at(15.0);
        player.set_loop_target_secs(10.0);
        player.set_loop_enabled(true);
        player.configure_native_timing_for_test(30.0, 30.0, true, false);
        if !native {
            player.native_output = None;
            player.video_output = crate::video::VideoOutputState::Presentation;
        }
        for _ in 0..2 {
            player.set_frozen_position_for_test(30.0);
            assert_eq!(eof_cycle(&mut player), 10.0);
            land(&player, 9.9997);
            assert_eq!(player.loop_position_secs(), 10.0);
        }
    }
}

#[cfg(windows)]
#[test]
fn playback_position_1290_subsecond_eof_clamp_replaces_previous_floor_with_zero() {
    for native in [false, true] {
        let mut player = player_at(0.2);
        player.set_loop_target_secs(0.2);
        player.set_loop_enabled(true);
        player.configure_native_timing_for_test(0.5, 0.5, true, false);
        if !native {
            player.native_output = None;
            player.video_output = crate::video::VideoOutputState::Presentation;
        }
        assert_eq!(eof_cycle(&mut player), 0.0);
        land(&player, 0.0);
        assert_eq!(player.loop_position_secs(), 0.0);
        assert_eq!(player.marker_selection_position_secs(), 0.0);
    }
}

#[test]
fn playback_position_1290_counter_matrix_classifies_seek_origins_in_both_entrypoints() {
    for immediate in [false, true] {
        for (origin, moves, returns) in [
            (SeekOrigin::User, 1, 0),
            (SeekOrigin::Internal(InternalContinuation::Transport), 1, 0),
            (SeekOrigin::Internal(InternalContinuation::Loop), 0, 1),
            (SeekOrigin::Internal(InternalContinuation::Normalize), 0, 0),
            (SeekOrigin::Internal(InternalContinuation::Seek), 0, 0),
            (SeekOrigin::Internal(InternalContinuation::Dsp), 0, 0),
            (SeekOrigin::Internal(InternalContinuation::AudioTrack), 0, 0),
        ] {
            let player = player_at(15.0);
            let before = player.playback_moves();
            if immediate {
                player.seek_with_play_state(5.0, true, origin);
            } else {
                player.seek(5.0, SeekPlayback::StartPlayback, origin);
            }
            let after = player.playback_moves();
            assert_eq!(
                after.moves,
                before.moves + moves,
                "{origin:?} immediate={immediate}"
            );
            assert_eq!(
                after.loop_returns,
                before.loop_returns + returns,
                "{origin:?}"
            );
        }
    }
}

#[test]
fn playback_position_1290_replay_and_frame_step_counter_classification() {
    for toggle in [false, true] {
        let player = player_at(15.0);
        player.mark_eof_for_test(30.0);
        let before = player.playback_moves();
        if toggle {
            player.toggle_play_with_origin(PlaybackStartOrigin::UserPlay);
        } else {
            player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
        }
        let after = player.playback_moves();
        assert_eq!(after.moves, before.moves + 1);
        assert_eq!(after.loop_returns, before.loop_returns);
    }
    let player = player_at(10.0);
    player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
    player.set_last_displayed_pts_for_test(10.0);
    let before = player.playback_moves();
    player.step_frame(-1);
    player.complete_frame_step_for_test(10.0, 9.96);
    let after = player.playback_moves();
    assert_eq!(after.moves, before.moves);
    assert_eq!(after.loop_returns, before.loop_returns);
}
