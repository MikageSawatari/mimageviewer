// A single disposable clip is supplied by run-step-resume.ps1.
// Detached fullscreen uses the native presenter but keeps a targeted egui
// handler for semantic Press actions. No arbitrary physical key bindings.
// The runner replaces this one setting in the disposable script copy.
let effects_off = false;
fn video_window(s) {
    for window in s.windows {
        if window.role == "detached" && window.host_ready
            && window.presentation == "active_immediate" && window.media_kind == "video" {
            return window;
        }
    }
    ()
}

fn is_state(s, state) {
    let window = video_window(s);
    window != () && !window.audio_track.audio_mode
        && window.audio_track.engine_state == state
}

fn wait_state(state) {
    wait_until(|s| is_state(s, state), 30000);
}

fn mark(case_name, round, stage) {
    trace(#{"case": case_name, round: round, stage: stage});
    // log() also emits test_script/step in perf_events.jsonl.
    log("step-resume " + case_name + " " + round.to_string() + " " + stage);
}

fn reset_position(round) {
    // Start every trial away from both file ends. SeekStart starts playback.
    // Large seek is 10 s and medium seek is 1 s. Vary the GOP phase by round.
    run_action("VideoSeekStart");
    wait_done(last_op(), 30000);
    wait_state("Playing");
    run_action("VideoSeekForwardLarge");
    wait_done(last_op(), 30000);
    wait_state("Playing");
    for i in 1..round {
        run_action("VideoSeekForwardMedium");
        wait_done(last_op(), 30000);
        wait_state("Playing");
    }
}

fn trial(case_name, round, action, count, spacing, settle) {
    reset_position(round);
    mark(case_name, round, "pause_before");
    run_action("VideoPlayPause");
    wait_done(last_op(), 30000);
    wait_state("Paused");
    mark(case_name, round, "begin");
    for i in 0..count {
        let started = timestamp();
        mark(case_name, round, "move_" + (i+1).to_string() + "_before");
        run_action(action);
        mark(case_name, round, "move_" + (i+1).to_string() + "_after");
        if i + 1 < count {
            let remaining_ms = (spacing.to_float() - started.elapsed * 1000.0).to_int();
            if remaining_ms > 0 { sleep(remaining_ms); }
        }
    }
    // Exactly these cases deliberately allow the last step to settle.
    if settle {
        sleep(600);
        wait_state("Paused");
    }
    mark(case_name, round, "play_before");
    run_action("VideoPlayPause");
    mark(case_name, round, "play_after");
    wait_done(last_op(), 30000);
    wait_state("Playing");
    // Capture the whole first 1.5 s even if entering Playing was delayed.
    sleep(1500);
    mark(case_name, round, "end");
}

wait_until(|s| !s.is_fullscreen && s.items_len == 1 && s.pending_thumbs == 0, 30000);
select_root();
run_action("GridMoveFirst");
run_action("GridOpenSelected");
wait_until(|s| is_state(s, "Playing"), 30000);
let window = video_window(snapshot());
let selected = select_window(window.window_id, window.context_serial);
if selected.target_mode != "targeted" || !selected.current {
    fail("native detached fullscreen target was not selected");
}
if effects_off {
    trace(#{stage: "effects_off_before"});
    run_action("VideoAudioEffectsToggle");
    wait_done(last_op(), 30000);
    wait_state("Playing");
    trace(#{stage: "effects_off_after"});
    log("step-resume effects_off_applied");
}

let cases = [
    ["pause", "", 0, 0, true],
    ["forward_1", "VideoFrameStepForward", 1, 0, true],
    ["back_1", "VideoFrameStepBack", 1, 0, true],
    ["forward_5", "VideoFrameStepForward", 5, 150, true],
    ["back_5", "VideoFrameStepBack", 5, 150, true],
    ["forward_1_immediate", "VideoFrameStepForward", 1, 0, false],
    ["back_1_immediate", "VideoFrameStepBack", 1, 0, false],
    ["forward_10_rapid", "VideoFrameStepForward", 10, 33, false],
    ["jump_forward_medium", "VideoFrameJumpForwardMedium", 1, 0, true],
    ["jump_back_medium", "VideoFrameJumpBackMedium", 1, 0, true],
    ["seek_back_5s", "VideoSeekBackSmall", 1, 0, true],
];
for entry in cases {
    for round in 1..7 {
        trial(entry[0], round, entry[1], entry[2], entry[3], entry[4]);
    }
}
log("step-resume suite finished");
