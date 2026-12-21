// Sequential suite recipe. All paths are generated literals from the verified manifest.
const CASE_ID = "__CASE_ID__";
const RUNNER_PID = __RUNNER_PID__;
const CASE_DIRECTORY = "__CASE_DIRECTORY__";
const STATIC_PATH = "__STATIC_PATH__";
const MANY_PATH = "__MANY_PATH__";
const VIDEO_CHILD = "__VIDEO_CHILD__";
const VIDEO_SOURCE = "__VIDEO_SOURCE__";
const VIDEO_PARENT = "__VIDEO_PARENT__";
const SEARCH_TERM = "__SEARCH_TERM__";
const SEARCH_HITS = __SEARCH_HITS__;
const CACHE_PATHS = __CACHE_PATHS__;
const NAVIGATION_PATHS = __NAVIGATION_PATHS__;
const LOAD_PATHS = __LOAD_PATHS__;
const INCLUDE_FIRST_AI = __INCLUDE_FIRST_AI__;

fn root_selectable(s) {
    for w in s.windows {
        if w.role == "root" && w.host_ready { return true; }
    }
    false
}

fn multiwindow_ready(s) {
    let images = 0;
    for w in s.windows {
        if w.role == "detached" {
            images += 1;
            if !w.host_ready || w.media_kind != "image" || !w.page_ready
                || w.page_index != 0 || w.blockers.len() != 0 { return false; }
            let painted = false;
            for paint in w.paints {
                if paint.context_serial == w.context_serial
                    && paint.items_generation == w.items_generation
                    && paint.page_index == w.page_index
                    && paint.item_identity == w.item_identity
                    && (paint.final_composite_complete || paint.source == "full_or_processed") {
                    painted = true;
                }
            }
            if !painted { return false; }
        }
    }
    images == 1
}

fn multiwindow_foreground(s, role) {
    for w in s.windows {
        if w.role == role && w.host_ready {
            for host in s.host_styles {
                if host.role == role && host.hwnd == w.hwnd
                    && host.foreground_hwnd == w.hwnd { return true; }
            }
        }
    }
    false
}

// Win32 canonical paths can carry a verbatim prefix and backslash separators.
// Normalize only for comparing observed physical paths to generated literals.
fn comparable_path(path) {
    path.replace("\\", "/");
    if path.starts_with("//?/") { path = path.sub_string(4); }
    path.to_lower()
}
fn settled(path) {
    let last = #{};
    for attempt in 0..1800 {
        let state = release_check_observe();
        if comparable_path(state.current_folder_path) == comparable_path(path)
            && state.loading_complete && state.index_settled && state.interaction_ready {
            return state;
        }
        last = state;
        sleep(100);
    }
    fail("release-check readiness timeout for " + path + ": observed=" + last.current_folder_path
        + " generation=" + last.items_generation + " interaction_ready=" + last.interaction_ready
        + " loading_complete=" + last.loading_complete + " index_settled=" + last.index_settled);
}
fn focused() {
    let wait_start = release_check_foreground_wait_start();
    for attempt in 0..200 {
        if release_check_observe().focused { return; }
        sleep(100);
    }
    release_check_foreground_wait_failure("exact-root-foreground", wait_start);
}
fn search(term, expected_hits) {
    focused();
    let before = release_check_observe();
    let wait_start = release_check_foreground_wait_start();
    tap_key("G", "ctrl");
    for attempt in 0..300 {
        let state = release_check_observe();
        if state.search_active && state.search_focused { break; }
        if attempt == 299 { release_check_foreground_wait_failure("ctrl-g-search-focus", wait_start); }
        sleep(100);
    }
    release_check_text(term);
    for attempt in 0..1800 {
        let state = release_check_observe();
        if state.search_query == term && state.search_results_settled && !state.search_searching
            && state.interaction_ready {
            return #{ ctrl_g_receipt: true, text_receipt: true, completed: true,
                start_t: before.perf_t, end_t: state.perf_t, expected_query: term, actual_query: state.search_query,
                expected_hits: expected_hits, actual_hits: state.search_hits };
        }
        sleep(100);
    }
    fail("fixture search did not settle");
}


release_check_begin(CASE_ID, CASE_DIRECTORY);
// host_ready joins the real context/HWND/backend identity used by select_root.
// host_incarnation belongs to detached hosts and is always absent on root.
// This passive startup wait adds no repaint or input to the measured idle window.
wait_until(|s| root_selectable(s), 30000);
select_root();
release_check_publish_root();
for attempt in 0..1800 {
    let state = release_check_observe();
    if state.index_settled && state.interaction_ready { break; }
    if attempt == 1799 { fail("initial index scans did not settle"); }
    sleep(100);
}
let evidence = #{ case_id: CASE_ID, pid: release_check_observe().pid };
if CASE_ID == "seed-profile" || CASE_ID == "seed-perf-cached" {
    for path in CACHE_PATHS {
        release_check_open(path);
        settled(path);
        release_check_seed("cache");
    }
    if CASE_ID == "seed-profile" {
        release_check_open(VIDEO_CHILD);
        settled(VIDEO_CHILD);
        release_check_pin(VIDEO_SOURCE);
        // DB persistence precedes the ordinary pin-triggered child reload. Wait for
        // its dirty/classification/sidecar owners before admitting another open.
        settled(VIDEO_CHILD);
        release_check_open(VIDEO_PARENT);
        settled(VIDEO_PARENT);
        release_check_seed("cache");
        evidence.search = search(SEARCH_TERM, SEARCH_HITS);
        release_check_seed("search");
    }
} else if CASE_ID == "first-ai" {
    release_check_open(STATIC_PATH);
    settled(STATIC_PATH);
    focused();
    evidence.first_ai = release_check_first_ai(STATIC_PATH);
} else if CASE_ID.starts_with("perf-") {
    // Preserve the initial startup lf_scan; do not turn it into a second open.
    if comparable_path(release_check_observe().current_folder_path) != comparable_path(MANY_PATH) {
        fail("initial perf folder does not match generated many-folder fixture");
    }
    settled(MANY_PATH);
    evidence.folder_open = #{ completed: true };
    // Distinct image folders exercise ordinary load/thumbnail work. Reopening
    // uncached folders would turn this measurement into a warm-cache workload.
    let loads = [];
    for path in LOAD_PATHS {
        focused();
        let before = release_check_observe();
        release_check_open(path);
        let after = settled(path);
        loads.push(#{ before_path: before.current_folder_path, after_path: after.current_folder_path,
            before_generation: before.items_generation, after_generation: after.items_generation,
            start_t: before.perf_t, end_t: after.perf_t });
    }
    evidence.folder_loads = loads;
    release_check_open(NAVIGATION_PATHS[0]);
    settled(NAVIGATION_PATHS[0]);
    let navigation = [];
    for step in 1..6 {
        focused();
        let before = release_check_observe();
        tap_key("Down", "ctrl");
        let after = settled(NAVIGATION_PATHS[step]);
        navigation.push(#{ receipt: true, before_generation: before.items_generation,
            after_generation: after.items_generation, before_path: before.current_folder_path,
            after_path: after.current_folder_path, start_t: before.perf_t, end_t: after.perf_t });
    }
    evidence.navigation = navigation;
    evidence.search = search(SEARCH_TERM, SEARCH_HITS);
} else {
    let path = if CASE_ID == "video-pin-background" { VIDEO_PARENT }
        else if CASE_ID.starts_with("tray-") { MANY_PATH } else { STATIC_PATH };
    release_check_open(path);
    if CASE_ID == "tray-close-while-loading" {
        release_check_close("while-loading");
    } else {
        settled(path);
        if CASE_ID.starts_with("multiwindow-") {
            // This suite branch owns initial root focus as well as the later
            // image/root handoff. The runner never activates a multiwindow root.
            run_action("GridMoveFirst");
            focused();
            tap_key("Home");
            tap_key("Enter");
            wait_until(|s| multiwindow_ready(s), 30000);
            let targets = #{};
            for w in snapshot().windows {
                if w.role == "root" { targets.root = w; }
                if w.role == "detached" { targets.image = w; }
            }
            evidence.multiwindow = targets;
            // Existing trace writes on the worker, before pause/ready. No UI command.
            trace(#{ t: "release_check_multiwindow", pid: evidence.pid, windows: targets });
            // The image host takes focus when its page mounts. Finish that
            // handoff before asking the product's targeted action path for root.
            wait_until(|s| multiwindow_foreground(s, "detached"), 20000);
            select_root();
            if CASE_ID == "multiwindow-list-foreground" {
                run_action("GridMoveFirst");
                wait_until(|s| s.focused && multiwindow_foreground(s, "root"), 20000);
            }
        }
        if CASE_ID == "tray-close-after-loading" { release_check_close("after-loading"); }
    }
    // One worker sleep includes warmup, actual sample, and completion margins.
    // pause waits read-only for sampler-finished.json after writing its real end clock.
    release_check_pause(CASE_DIRECTORY, 35, RUNNER_PID);
}
release_check_evidence(CASE_DIRECTORY, evidence);
release_check_quit();
