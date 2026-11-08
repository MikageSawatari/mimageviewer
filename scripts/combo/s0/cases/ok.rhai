// S0 case "ok": a short single-window run that must succeed.
// Grid -> fullscreen -> next page -> back to grid, with targeted actions so
// the foreground/focus requirement is exercised inside Windows Sandbox.
const WAIT_MS = 60000;

fn root_ready(s) {
    for window in s.windows {
        if window.role == "root" && window.host_ready { return true; }
    }
    false
}

log("s0-ok:wait-grid");
wait_until(|s| !s.is_fullscreen && s.items_len == 4 && s.pending_thumbs == 0 && root_ready(s), WAIT_MS);
let selected = select_root();
log("s0-ok:select_root target_mode=" + selected.target_mode + " current=" + selected.current);
if selected.target_mode != "targeted" || !selected.current {
    fail("s0-ok: select_root did not establish a targeted owner");
}
run_action("GridColumnCount6");
wait_until(|s| !s.is_fullscreen && s.focused && s.target_registered, WAIT_MS);
log("s0-ok:open");
run_action("GridOpenSelected");
wait_until(|s| s.is_fullscreen, WAIT_MS);
let first = snapshot().fs_idx;
log("s0-ok:fullscreen fs_idx=" + first);
run_action("FsPageNext");
wait_until(|s| s.is_fullscreen && s.fs_idx != first, WAIT_MS);
log("s0-ok:paged fs_idx=" + snapshot().fs_idx);
run_action("FsClose");
wait_until(|s| !s.is_fullscreen, WAIT_MS);
log("s0-ok:done");
