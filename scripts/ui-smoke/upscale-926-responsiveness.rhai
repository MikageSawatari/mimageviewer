// Section 1.926 stage 1 item 7: UI responsiveness and cancel while an AI upscale
// runs and thumbnail generation is still busy. A measurement, not a gate: the
// perf log is analysed afterwards (frame intervals, update times, page-turn
// latency, upscale_cancel timing, thumbnail decode throughput).
//
// Fixture: a00..a09 are upscale targets (below the AI size limit), b0000.. are
// 6000x4500 PNGs that keep the thumbnail workers busy (grid_cols 20, about 200
// visible cells). Start with a fresh data dir
// so no thumbnail is cached.

fn log_state(label) {
    let s = snapshot();
    log("ui926: " + label + " fs_idx=" + s.fs_idx + " pending_thumbs=" + s.pending_thumbs
        + " items_len=" + s.items_len + " fullscreen=" + s.is_fullscreen);
}

log("ui926: wait for the grid");
wait_until(|s|
    s.target_registered
        && s.target_rendered
        && s.focused
        && !s.is_fullscreen
        && s.items_len > 0
        && !s.modal_open
        && !s.popup_open,
    60000
);
log_state("grid ready");

tap_key("Home");
tap_key("Enter");

log("ui926: wait for fullscreen");
wait_until(|s|
    s.is_fullscreen
        && s.target_rendered
        && s.focused
        && s.current_is_still_image
        && s.fullscreen_raw_key_permit
        && !s.modal_open
        && !s.popup_open
        && s.has_next_page,
    30000
);
log_state("fullscreen ready");

// Phase 1: the first page and its prefetch upscale while thumbnails generate.
log("ui926: phase steady begin");
sleep(8000);
log_state("phase steady end");

// Phase 2: turn pages while upscales are in flight, so each turn cancels or
// re-prioritises running work.
log("ui926: phase turns begin");
for i in 0..6 {
    log_state("turn " + i);
    log("ui926: turn " + i);
    tap_key("Right");
    sleep(600);
}
log_state("phase turns end");

// Phase 3: let the last page and its prefetch finish.
log("ui926: phase settle begin");
sleep(10000);
log_state("phase settle end");
log("ui926: done");
