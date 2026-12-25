use super::*;
use crate::ring_shortcut::{RightDragContext, RightDragMode, RightDragOwner};
use crate::video::NativeRingOverlayCommandForTest as Command;
use crate::video::native_presenter::{NativeOverlayRingGuide, NativeOverlayRingPicker};

const WINDOW: u64 = 1060;

fn install(app: &mut App, path: PathBuf) -> crate::video::NativeUiProbeForTest {
    let idx = install_native_deadline_player(app, path.clone(), 10.0, 30.0, false);
    app.fullscreen_idx = Some(idx);
    // These fixtures have no saved markers. Preload that empty cache so the real poll
    // does not start an unrelated marker-thumb reader (16ms pending / immediate adoption
    // repaint). Keep the production poll and the player's paused timing unchanged.
    let markers = app.build_fullscreen_video_marker_cache_light(idx, path);
    assert!(markers.pin_pts.is_none() && markers.bookmarks.is_empty());
    app.fullscreen_video_marker_cache = Some(markers);
    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&idx) else {
        unreachable!();
    };
    player.install_native_ui_probe_for_test()
}

fn install_parked(app: &mut App, path: PathBuf) -> crate::video::NativeUiProbeForTest {
    let mut probe = None;
    app.push_window_context_for_test(&egui::Context::default(), WINDOW, |owner| {
        probe = Some(install(owner, path));
        owner.viewer_presentation = ViewerPresentation::DetachedWindow;
        owner.set_detached_window_binding_for_test(Some(WINDOW));
    });
    app.transition_detached_window_state(WINDOW, DetachedWindowState::ParkedLive, "test_setup");
    assert_eq!(app.parked_live_media_window_ids(), vec![WINDOW]);
    probe.unwrap()
}

// The observer sees every request, even when egui coalesces backend callbacks. Count the
// polling thread only: unrelated transcript-reader completions may wake ROOT asynchronously.
// Delayed deadlines and other viewports are separate work, not the guide's immediate ROOT wake.
fn poll(
    app: &mut App,
    probe: &crate::video::NativeUiProbeForTest,
    ctx: &egui::Context,
) -> (Vec<Command>, usize) {
    let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = std::sync::Arc::clone(&requests);
    let polling_thread = std::thread::current().id();
    ctx.set_repaint_observer(move |request| {
        if std::thread::current().id() == polling_thread {
            observed.lock().unwrap().push(request);
        }
    });
    app.poll_parked_live_detached_windows(ctx);
    let requests = requests.lock().unwrap();
    let immediate_root_requests = requests
        .iter()
        .filter(|request| request.viewport_id == egui::ViewportId::ROOT && request.delay.is_zero())
        .count();
    let commands = probe.drain_ring_overlay_commands();
    let guide_render_requests = commands
        .iter()
        .filter(|command| matches!(command, Command::Render))
        .count();
    assert_eq!(
        immediate_root_requests, guide_render_requests,
        "ParkedLive guide must pair each Render with one immediate ROOT repaint; \
         requests (viewport_id, delay included)={requests:#?}; guide_commands={commands:#?}"
    );
    (commands, immediate_root_requests)
}

fn show_guide(app: &mut App, mode: &RightDragMode) {
    let owner = RightDragOwner::DetachedWindow(WINDOW);
    app.settings
        .ring_shortcuts
        .set_right_drag_mode(RightDragContext::VideoFullscreen, mode.clone());
    app.settings.ring_shortcuts.mouse_gesture_help_visible = true;
    app.settings.ring_shortcuts.mouse_ring_help_visible = true;
    let pos = egui::pos2(80.0, 120.0);
    match mode {
        RightDragMode::MouseGesture => {
            let mut state = crate::ring_shortcut::MouseGestureState::new(
                owner,
                RightDragContext::VideoFullscreen,
                std::time::Instant::now(),
                pos,
            );
            state.pattern = vec![crate::ring_shortcut::MouseGestureDirection::Right];
            state.armed = true;
            state.current_pos = egui::pos2(160.0, 120.0);
            app.mouse_gesture = Some(state);
        }
        RightDragMode::RingShortcut => {
            let mut state = crate::ring_shortcut::MouseFlickState::new(
                owner,
                crate::ring_shortcut::RingShortcutContext::VideoFullscreen,
                std::time::Instant::now(),
                pos,
            );
            state.armed = true;
            state.current_pos = egui::pos2(160.0, 120.0);
            app.mouse_ring_flick = Some(state);
        }
        _ => unreachable!(),
    }
}

fn shown_command(app: &App, mode: &RightDragMode) -> Command {
    let (picker, guide) =
        app.native_video_right_drag_overlays_for_owner(RightDragOwner::DetachedWindow(WINDOW));
    match mode {
        RightDragMode::MouseGesture => {
            assert!(guide.is_none());
            Command::Picker(Some(picker.expect("visible gesture")))
        }
        RightDragMode::RingShortcut => {
            assert!(picker.is_none());
            Command::Guide(Some(guide.expect("visible ring")))
        }
        _ => unreachable!(),
    }
}

#[test]
fn parked_live_repaint_1060_idle_poll_sends_nothing() {
    let mut env = phase_c_support::setup_app();
    let path = env.tmp.path().join("paused.mp4");
    let app = &mut env.app;
    let ctx = egui::Context::default();
    let probe = install_parked(app, path);
    for _ in 0..3 {
        assert_eq!(poll(app, &probe, &ctx), (vec![], 0));
    }
}

#[test]
fn parked_live_repaint_1060_transitions_notify_once_and_preserve_sibling() {
    for mode in [RightDragMode::MouseGesture, RightDragMode::RingShortcut] {
        let mut env = phase_c_support::setup_app();
        let path = env.tmp.path().join("same-path.mp4");
        let app = &mut env.app;
        let ctx = egui::Context::default();
        // Use the same path and fullscreen index in both contexts: neither is an output identity.
        let main = install(app, path.clone());
        let parked = install_parked(app, path);
        let main_picker = NativeOverlayRingPicker {
            style: crate::video::native_presenter::NativeOverlayRingPickerStyle::Picker,
            title: "main".into(),
            rows: vec![],
            selected_row: None,
            footer: String::new(),
            drill: None,
        };
        let main_guide = NativeOverlayRingGuide {
            heading: "main".into(),
            detail: String::new(),
            selected_slot: None,
            center_client_px: None,
            slots: vec![],
        };
        assert_eq!(
            app.set_native_video_ring_picker_overlay(Some(main_picker.clone())),
            Some((0, true))
        );
        assert!(app.set_native_video_ring_guide_overlay(Some(main_guide.clone())));
        assert_eq!(
            main.drain_ring_overlay_commands(),
            vec![
                Command::Picker(Some(main_picker.clone())),
                Command::Guide(Some(main_guide.clone())),
            ]
        );
        assert_eq!(poll(app, &parked, &ctx), (vec![], 0));

        show_guide(app, &mode);
        let first = shown_command(app, &mode);
        assert_eq!(
            poll(app, &parked, &ctx),
            (vec![first.clone(), Command::Render], 1)
        );
        for _ in 0..3 {
            assert_eq!(poll(app, &parked, &ctx), (vec![], 0));
        }
        assert_eq!(
            app.set_native_video_ring_picker_overlay(Some(main_picker.clone())),
            Some((0, false))
        );
        assert!(!app.set_native_video_ring_guide_overlay(Some(main_guide.clone())));
        assert!(main.drain_ring_overlay_commands().is_empty());

        // A change to the contents of Some must also be sent exactly once.
        if let Some(gesture) = app.mouse_gesture.as_mut() {
            gesture
                .pattern
                .push(crate::ring_shortcut::MouseGestureDirection::Left);
        }
        if let Some(ring) = app.mouse_ring_flick.as_mut() {
            ring.current_pos = egui::pos2(-80.0, 120.0);
        }
        let changed = shown_command(app, &mode);
        assert_ne!(first, changed);
        assert_eq!(
            poll(app, &parked, &ctx),
            (vec![changed, Command::Render], 1)
        );
        assert_eq!(poll(app, &parked, &ctx), (vec![], 0));

        // Main's clear cannot clear the parked output or forget its notification history.
        assert_eq!(app.clear_native_video_picker_overlay(&ctx), Some(0));
        app.clear_native_video_ring_guide_overlay(&egui::Context::default());
        assert_eq!(
            main.drain_ring_overlay_commands(),
            vec![Command::Picker(None), Command::Guide(None), Command::Render]
        );
        assert_eq!(poll(app, &parked, &ctx), (vec![], 0));

        assert!(app.cancel_right_drag_for_owner(RightDragOwner::DetachedWindow(WINDOW)));
        let cleared = match mode {
            RightDragMode::MouseGesture => Command::Picker(None),
            RightDragMode::RingShortcut => Command::Guide(None),
            _ => unreachable!(),
        };
        assert_eq!(
            poll(app, &parked, &ctx),
            (vec![cleared, Command::Render], 1)
        );
        for _ in 0..3 {
            assert_eq!(poll(app, &parked, &ctx), (vec![], 0));
        }
        assert!(main.drain_ring_overlay_commands().is_empty());
        // Reaching an already-cleared player is still reported to cleanup callers.
        assert_eq!(app.clear_native_video_picker_overlay(&ctx), Some(0));
        assert!(main.drain_ring_overlay_commands().is_empty());
    }
}

#[test]
fn parked_live_repaint_1060_new_output_receives_current_guide() {
    for mode in [RightDragMode::MouseGesture, RightDragMode::RingShortcut] {
        let mut env = phase_c_support::setup_app();
        let path = env.tmp.path().join("replacement.mp4");
        let app = &mut env.app;
        let ctx = egui::Context::default();
        let original = install_parked(app, path);
        show_guide(app, &mode);
        let shown = shown_command(app, &mode);
        assert_eq!(
            poll(app, &original, &ctx),
            (vec![shown.clone(), Command::Render], 1)
        );
        let replacement = app
            .with_window_viewer_context(WINDOW, |owner| {
                let Some(FsCacheEntry::Video { player, .. }) = owner.fs_cache.get_mut(&0) else {
                    unreachable!();
                };
                player.install_native_ui_probe_for_test()
            })
            .unwrap();
        assert_eq!(
            poll(app, &replacement, &ctx),
            (vec![shown, Command::Render], 1)
        );
        assert_eq!(poll(app, &replacement, &ctx), (vec![], 0));
        assert!(original.drain_ring_overlay_commands().is_empty());
    }
}

#[test]
fn parked_live_repaint_1060_mode_switch_updates_both_overlays_with_one_repaint() {
    let mut env = phase_c_support::setup_app();
    let path = env.tmp.path().join("mode-switch.mp4");
    let app = &mut env.app;
    let ctx = egui::Context::default();
    let probe = install_parked(app, path);
    show_guide(app, &RightDragMode::MouseGesture);
    let picker = shown_command(app, &RightDragMode::MouseGesture);
    assert_eq!(poll(app, &probe, &ctx), (vec![picker, Command::Render], 1));

    assert!(app.cancel_right_drag_for_owner(RightDragOwner::DetachedWindow(WINDOW)));
    show_guide(app, &RightDragMode::RingShortcut);
    let guide = shown_command(app, &RightDragMode::RingShortcut);
    assert_eq!(
        poll(app, &probe, &ctx),
        (vec![Command::Picker(None), guide, Command::Render], 1)
    );
    assert_eq!(poll(app, &probe, &ctx), (vec![], 0));
}

#[test]
fn parked_live_repaint_1060_recreated_presenter_restores_guides_before_first_tick() {
    // Like native_cvd_initial_snapshot_and_placement_recreation_wiring_are_complete:
    // real core construction requires HWNDs/GPU. Guard the production wiring without
    // introducing a separate test-only restore path or changing the placement lifecycle.
    let source = include_str!("../../video/mod.rs").replace("\r\n", "\n");
    let run = source
        .split_once("\nfn run_native_video_output(")
        .expect("native output loop")
        .1
        .split_once("\nfn ")
        .expect("end of native output loop")
        .0
        .split_whitespace()
        .collect::<String>();
    let recreated = run
        .split_once("letprepare_result=(||->Result<_,String>{")
        .expect("placement candidate preparation")
        .1;
    let first_tick = recreated
        .find("new_presenter.tick_overlay_video_state(")
        .expect("candidate's first overlay tick");

    for (command, snapshot, setter) in [
        (
            "SetRingPickerOverlay",
            "cur_ring_picker_overlay",
            "set_overlay_ring_picker",
        ),
        (
            "SetRingGuideOverlay",
            "cur_ring_guide_overlay",
            "set_overlay_ring_guide",
        ),
    ] {
        let arm = format!("NativeVideoOutputCommand::{command}{{overlay}}=>{{");
        let received = run
            .split_once(arm.as_str())
            .expect("guide command handler")
            .1
            .split_once('}')
            .expect("end of guide command handler")
            .0;
        let saved = received
            .find(format!("{snapshot}=overlay.clone();").as_str())
            .expect("save the latest received Some or None for recreation");
        let applied = received
            .find(format!("presenter.{setter}(overlay);").as_str())
            .expect("apply guide to current presenter");
        assert!(
            saved < applied,
            "{command}: save before consuming the payload"
        );

        let restored = recreated
            .find(format!("new_presenter.{setter}({snapshot}.clone());").as_str())
            .expect("restore the received snapshot, including None, to the new presenter");
        assert!(
            restored < first_tick,
            "{command}: restore before the first overlay tick"
        );
    }
}
