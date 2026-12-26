// New-API coverage for the player-owned section introduced by backlog 1.1290.
// Player regression module; no hardware, device, or app launch needed.
use crate::video::{
    InternalContinuation, PlaybackStartOrigin, SeekOrigin, SeekPlayback, VideoPlayer,
};

#[test]
fn loop_section_1290_interrupted_player_request_reselects_only_once() {
    let player = selected_player(10.0);
    let starts = [0.0, 10.0, 20.0];
    assert_eq!(player.resolve_loop_section(&starts).start, 10.0);
    player
        .clock
        .mark_seek_interrupted(player.current_seek_serial());
    player.set_frozen_position_for_test(5.0);
    assert_eq!(player.resolve_loop_section(&starts).start, 0.0);
    assert_eq!(player.loop_section.lock().unwrap().requested, None);
    player.set_frozen_position_for_test(15.0);
    assert_eq!(player.resolve_loop_section(&starts).start, 0.0);
}

#[test]
fn loop_section_1290_seek_origins_classify_relocation_in_both_entrypoints() {
    for immediate in [false, true] {
        for (origin, moves) in [
            (SeekOrigin::User, true),
            (SeekOrigin::Internal(InternalContinuation::Loop), true),
            (SeekOrigin::Internal(InternalContinuation::Transport), true),
            (SeekOrigin::Internal(InternalContinuation::Normalize), false),
            (SeekOrigin::Internal(InternalContinuation::Seek), false),
            (SeekOrigin::Internal(InternalContinuation::Dsp), false),
            (
                SeekOrigin::Internal(InternalContinuation::AudioTrack),
                false,
            ),
        ] {
            let player = selected_player(10.0);
            let starts = [0.0, 10.0, 20.0];
            assert_eq!(player.resolve_loop_section(&starts).start, 10.0);
            assert_eq!(origin.relocates_position(), moves);
            if immediate {
                player.seek_with_play_state(0.0, true, origin);
            } else {
                player.seek(0.0, SeekPlayback::StartPlayback, origin);
            }
            assert_eq!(
                player.loop_section.lock().unwrap().requested,
                Some(if moves { 0.0 } else { 10.0 })
            );
            assert_eq!(
                player.resolve_loop_section(&starts).start,
                if moves { 0.0 } else { 10.0 }
            );
        }
    }
}

fn selected_player(requested: f64) -> VideoPlayer {
    let player = VideoPlayer::stream_ready_disconnected_for_test("section-player.mp4".into());
    player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
    player.seek(requested, SeekPlayback::StartPlayback, SeekOrigin::User);
    settle(&player, requested);
    player
}

fn settle(player: &VideoPlayer, actual: f64) {
    player.complete_seek_for_test(actual);
    player.consume_post_seek_output_for_test();
    player.set_frozen_position_for_test(actual);
}

#[test]
fn loop_section_1290_player_resolved_request_survives_landing_past_end() {
    let player = selected_player(5.0);
    player.seek(19.9997, SeekPlayback::StartPlayback, SeekOrigin::User);
    // The app applies the selected interval when issuing the user request.
    let section = player.resolve_loop_section(&[0.0, 10.0, 20.0]);
    assert_eq!(section.start, 10.0);
    assert_eq!(section.end, Some(20.0));
    settle(&player, 20.0001);
    assert_eq!(player.loop_section.lock().unwrap().requested, Some(19.9997));
    assert_eq!(player.resolve_loop_section(&[0.0, 10.0, 20.0]), section);
}

#[test]
fn loop_section_1290_player_configuration_reseeks_keep_request_and_section() {
    for continuation in [
        InternalContinuation::Dsp,
        InternalContinuation::AudioTrack,
        InternalContinuation::Normalize,
        InternalContinuation::Seek,
    ] {
        let player = selected_player(10.0);
        let starts = [0.0, 10.0, 20.0];
        let section = player.resolve_loop_section(&starts);
        settle(&player, 9.9997);
        // Configuration reseeks operate on the currently decoded position,
        // not on the logical selection originally requested by the user.
        player.seek_with_play_state(9.9997, true, SeekOrigin::Internal(continuation));
        settle(&player, 9.9994);
        assert_eq!(player.loop_section.lock().unwrap().requested, Some(10.0));
        assert_eq!(player.resolve_loop_section(&starts), section);
    }
}

#[test]
fn loop_section_1290_player_frame_step_invalidates_request_and_old_selection() {
    let player = selected_player(10.0);
    assert_eq!(player.resolve_loop_section(&[0.0, 10.0, 20.0]).start, 10.0);
    player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
    player.set_position_for_test(10.0);
    player.set_last_displayed_pts_for_test(10.0);
    player.step_frame(-1);
    assert_eq!(player.loop_section.lock().unwrap().requested, None);
    player.complete_frame_step_for_test(10.0, 9.96);
    assert_eq!(player.current_marker_secs(), 9.96);
    assert_eq!(player.resolve_loop_section(&[0.0, 10.0, 20.0]).start, 0.0);
}

#[cfg(windows)]
fn eof_cycle(player: &mut VideoPlayer) -> f64 {
    let serial = player.current_seek_serial();
    player.notify_demux_exhausted_for_test();
    let ctx = egui::Context::default();
    player.tick(&ctx);
    assert!(
        player.eof_loop_quiet_since.is_some(),
        "EOF must reach quiet wait"
    );
    player.backdate_eof_quiet_for_test(std::time::Duration::from_millis(49));
    player.tick(&ctx);
    assert_eq!(
        player.current_seek_serial(),
        serial + 1,
        "one EOF seek only"
    );
    player
        .clock
        .take_seek_request()
        .expect("EOF loop must issue seek")
        .target_secs
}

#[cfg(windows)]
#[test]
fn loop_section_1290_player_actual_native_and_non_native_eof_keep_section_for_two_cycles() {
    for native in [false, true] {
        let mut player = selected_player(15.0);
        let starts = [0.0, 10.0, 20.0];
        // Last selected interval is [10, EOF), not [10, 20).
        let starts = &starts[..2];
        assert_eq!(player.resolve_loop_section(starts).start, 10.0);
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
            settle(&player, 9.9997);
            assert!(player.is_playing());
            assert_eq!(player.loop_section.lock().unwrap().requested, Some(10.0));
            assert_eq!(player.resolve_loop_section(starts).start, 10.0);
        }
    }
}

#[cfg(windows)]
#[test]
fn loop_section_1290_player_subsecond_actual_eof_clamp_reselects_zero() {
    for native in [false, true] {
        let mut player = selected_player(0.2);
        let starts = [0.0, 0.2];
        assert_eq!(player.resolve_loop_section(&starts).start, 0.2);
        player.set_loop_enabled(true);
        player.set_loop_target_secs(0.2);
        player.configure_native_timing_for_test(0.5, 0.5, true, false);
        if !native {
            player.native_output = None;
            player.video_output = crate::video::VideoOutputState::Presentation;
        }
        // Existing EOF safety policy falls back to 0 when less than one
        // second remains; section ownership must follow the actual request.
        assert_eq!(eof_cycle(&mut player), 0.0);
        assert_eq!(player.loop_section.lock().unwrap().requested, Some(0.0));
        settle(&player, 0.0);
        let section = player.resolve_loop_section(&starts);
        assert_eq!(section.start, 0.0);
        assert_eq!(section.end, Some(0.2));
    }
}
