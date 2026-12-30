//! §1.1149: exercise the normal output handler and the pending output's real poll.
use super::section1463_close_route_tests::{WINDOW, fixture, install_swap};
use super::*;
use crate::app::detached_activation::{DetachedActivationSource, DetachedActivationTargetState};
use crate::app::detached_window_manager::DetachedActivationIntent;
use crate::app::tests::phase_c_support::AppTestEnv;
use crate::ring_shortcut::{RightDragContext, RightDragMode, RightDragOwner};
use crate::video::native_window::{
    NativeVideoMouseActivationEvent, NativeVideoMouseButton, NativeVideoMouseButtonEvent,
    NativeVideoWindowEvent as WinEv,
};
use crate::video::{NativeUiProbeForTest, NativeVideoOutputEvent as Ev, VideoPlayer};

fn button(button: NativeVideoMouseButton, down: bool) -> WinEv {
    WinEv::MouseButton(NativeVideoMouseButtonEvent {
        receipt: crate::mouse_seek_debug::test_receipt(1149),
        owner: crate::video::native_window::test_mouse_input_owner(),
        button,
        down,
        double_click: false,
        x: 320,
        y: 180,
        shift: false,
        ctrl: false,
        #[cfg(feature = "test-script")]
        smoke_metadata: None,
    })
}

fn eaten() -> WinEv {
    WinEv::MouseActivationEaten(NativeVideoMouseActivationEvent {
        receipt: crate::mouse_seek_debug::test_receipt(1150),
        owner: crate::video::native_window::test_mouse_input_owner(),
    })
}

fn left_press(double_click: bool) -> WinEv {
    let WinEv::MouseButton(mut press) = button(NativeVideoMouseButton::Left, true) else {
        unreachable!();
    };
    press.double_click = double_click;
    WinEv::MouseButton(press)
}

fn deliver(app: &mut App, ctx: &egui::Context, event: WinEv) {
    let idx = app.fullscreen_idx.unwrap();
    // The presenter stamps the current source; a completed swap advances it past 0.
    let source_epoch = match app.fs_cache.get(&idx) {
        Some(FsCacheEntry::Video { player, .. }) => player.native_source_epoch().unwrap_or(0),
        _ => 0,
    };
    assert!(
        app.handle_native_video_output_event(ctx, idx, source_epoch, Ev::Window(event),)
            .is_none()
    );
}

fn playing(app: &App) -> bool {
    match app.fs_cache.get(&app.fullscreen_idx.unwrap()).unwrap() {
        FsCacheEntry::Video { player, .. } => player.is_playing(),
        _ => panic!("video player expected"),
    }
}

fn park(app: &mut App, ctx: &egui::Context) {
    app.settings.detached_viewer_enabled = true;
    assert!(app.park_current_viewer_context_as_live_media(ctx, "activation_1149_test"));
    assert_eq!(
        app.detached_window_state(WINDOW),
        Some(DetachedWindowState::ParkedLive)
    );
    assert!(
        app.detached_window_manager
            .activation_intent(WINDOW)
            .is_none()
    );
}

// The same scoped input owner as poll_parked_live_detached_windows; no passive render.
fn parked_input<R>(app: &mut App, f: impl FnOnce(&mut App) -> R) -> R {
    app.with_window_viewer_context(WINDOW, |mounted| {
        let saved = mounted.native_video_parked_live_input_window_id;
        mounted.native_video_parked_live_input_window_id = Some(WINDOW);
        let result = f(mounted);
        mounted.native_video_parked_live_input_window_id = saved;
        result
    })
    .expect("real parked context")
}

fn assert_activation(app: &App) {
    assert!(matches!(
        app.detached_window_manager.activation_intent(WINDOW),
        Some(DetachedActivationIntent::Discrete(request))
            if request.window_id == WINDOW
                && request.source == DetachedActivationSource::NativeMedia
                && request.expected_state == DetachedActivationTargetState::ParkedLive
                && request.context_id == app.locate_window_context(WINDOW).map(|(id, _)| id)
    ));
    assert_eq!(
        app.native_video_parked_live_activation_requests,
        vec![WINDOW]
    );
}

fn acquire_remote(app: &mut App) {
    let handle = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "activation-1149".to_owned(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    assert!(app.remote_session_blocks_local_control());
}

#[test]
fn activation_1149_parked_normal_eaten_press_ends_old_click_before_restore() {
    for stale_press in [false, true] {
        for release_before_restore in [false, true] {
            for click_enabled in [false, true] {
                let mut app = fixture();
                let ctx = egui::Context::default();
                if let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&0).unwrap() {
                    player.install_native_ui_probe_for_test();
                }
                app.settings.video_click_toggles_playback = click_enabled;
                if stale_press {
                    deliver(&mut app, &ctx, button(NativeVideoMouseButton::Left, true));
                    assert!(matches!(
                        app.native_video_pointer_down,
                        Some(NativeVideoPointerDown::PlaybackClick { .. })
                    ));
                }
                park(&mut app, &ctx);
                let before = parked_input(&mut app, |mounted| {
                    if stale_press {
                        assert!(matches!(
                            mounted.native_video_pointer_down,
                            Some(NativeVideoPointerDown::PlaybackClick { .. })
                        ));
                    }
                    let before = playing(mounted);
                    deliver(mounted, &ctx, eaten());
                    assert!(mounted.native_video_pointer_down.is_none());
                    assert!(
                        mounted
                            .native_video_parked_live_left_down_window_id
                            .is_none()
                    );
                    before
                });
                assert_activation(&app);
                let intent = app
                    .detached_window_manager
                    .activation_intent(WINDOW)
                    .cloned();
                if release_before_restore {
                    parked_input(&mut app, |mounted| {
                        deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, false))
                    });
                    assert_eq!(
                        app.detached_window_manager.activation_intent(WINDOW),
                        intent.as_ref()
                    );
                    assert_activation(&app);
                }
                assert!(app.commit_pending_deferred_detached_window_activation(&ctx));
                app.with_active_viewer_context(|active| {
                    deliver(active, &ctx, button(NativeVideoMouseButton::Left, false));
                    assert_eq!(playing(active), before);
                    assert!(active.native_video_pointer_down.is_none());
                })
                .unwrap();
                assert!(
                    app.detached_window_manager
                        .activation_intent(WINDOW)
                        .is_none()
                );
            }
        }
    }
}

#[test]
fn activation_1149_parked_normal_left_press_discards_stale_playback_click() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    deliver(&mut app, &ctx, button(NativeVideoMouseButton::Left, true));
    assert!(matches!(
        app.native_video_pointer_down,
        Some(NativeVideoPointerDown::PlaybackClick { .. })
    ));
    park(&mut app, &ctx);
    parked_input(&mut app, |mounted| {
        assert!(matches!(
            mounted.native_video_pointer_down,
            Some(NativeVideoPointerDown::PlaybackClick { .. })
        ));
        deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, true));
        assert!(mounted.native_video_pointer_down.is_none());
        assert_eq!(
            mounted.native_video_parked_live_left_down_window_id,
            Some(WINDOW)
        );
        deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, false));
    });
    assert_activation(&app);
}

#[test]
fn activation_1149_parked_normal_primary_cancels_only_video_right_drag() {
    for mode in [RightDragMode::MouseGesture, RightDragMode::RingShortcut] {
        for eat in [false, true] {
            let mut app = fixture();
            let ctx = egui::Context::default();
            app.settings
                .ring_shortcuts
                .set_right_drag_mode(RightDragContext::VideoFullscreen, mode.clone());
            park(&mut app, &ctx);
            parked_input(&mut app, |mounted| {
                deliver(mounted, &ctx, button(NativeVideoMouseButton::Right, true));
                assert!(mounted.right_drag_in_progress_for_owner(
                    RightDragOwner::DetachedWindow(WINDOW),
                    RightDragContext::VideoFullscreen
                ));
                if eat {
                    deliver(mounted, &ctx, eaten());
                } else {
                    deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, true));
                    deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, false));
                }
                assert!(mounted.mouse_ring_flick.is_none());
                assert!(mounted.mouse_gesture.is_none());
                assert!(mounted.mouse_ring_suppress_context_menu_once);
                deliver(mounted, &ctx, button(NativeVideoMouseButton::Right, false));
                assert!(!mounted.mouse_ring_suppress_context_menu_once);
                assert!(mounted.fs_context_menu_idx.is_none());
                assert!(mounted.mouse_ring_nav.is_none());
            });
            assert_activation(&app); // still Discrete, never a right-drag command
            assert!(app.commit_pending_deferred_detached_window_activation(&ctx));
        }
    }
}

#[test]
fn activation_1149_modal_and_remote_preserve_activation_admission_and_commit_gates() {
    for remote in [false, true] {
        for late in [false, true] {
            let mut app = fixture();
            let ctx = egui::Context::default();
            park(&mut app, &ctx);
            if !late {
                if remote {
                    acquire_remote(&mut app);
                } else {
                    app.show_about_dialog = true;
                }
            }
            parked_input(&mut app, |mounted| deliver(mounted, &ctx, eaten()));
            // Even Remote must let the fact reach the existing request/admission path.
            assert_eq!(
                app.native_video_parked_live_activation_requests,
                vec![WINDOW]
            );
            if late {
                assert_activation(&app);
                if remote {
                    acquire_remote(&mut app);
                } else {
                    app.show_about_dialog = true;
                }
            } else {
                assert!(
                    app.detached_window_manager
                        .activation_intent(WINDOW)
                        .is_none()
                );
            }
            assert!(!app.commit_pending_deferred_detached_window_activation(&ctx));
            assert_eq!(
                app.detached_window_state(WINDOW),
                Some(DetachedWindowState::ParkedLive)
            );
        }
    }
}

fn pending_fixture(ctx: &egui::Context) -> (AppTestEnv, NativeUiProbeForTest) {
    let mut app = fixture();
    let probe = install_swap(&mut app, false);
    // Park the actual pending owner, letting the park transaction rebind None -> WINDOW.
    park(&mut app, ctx);
    assert_eq!(
        app.native_video_source_swap_pending
            .as_ref()
            .unwrap()
            .parked_live_window_id,
        Some(WINDOW)
    );
    (app, probe)
}

fn poll_pending(app: &mut App, ctx: &egui::Context) {
    let (owner, _opens) = VideoPlayer::with_disconnected_opens_for_test(|| {
        app.poll_native_video_source_swap_pending(ctx)
    });
    assert!(owner.is_none());
}

#[test]
fn activation_1149_pending_poll_owner_gate_and_both_left_routes() {
    for eat in [false, true] {
        for double_click in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, probe) = pending_fixture(&ctx);
            if eat {
                probe.send_event(Ev::Window(eaten()));
            } else {
                probe.send_event(Ev::Window(button(NativeVideoMouseButton::Left, true)));
            }
            probe.send_event(Ev::Window(button(NativeVideoMouseButton::Left, false)));
            // The main/sibling poll must not drain this parked output.
            let identity = app
                .native_video_source_swap_pending
                .as_ref()
                .unwrap()
                .native_output
                .committed_generation();
            for wrong_owner in [None, Some(WINDOW + 1)] {
                app.native_video_parked_live_input_window_id = wrong_owner;
                poll_pending(&mut app, &ctx);
            }
            app.native_video_parked_live_input_window_id = None;
            assert!(
                app.detached_window_manager
                    .activation_intent(WINDOW)
                    .is_none()
            );
            assert_eq!(
                app.native_video_source_swap_pending
                    .as_ref()
                    .unwrap()
                    .native_output
                    .committed_generation(),
                identity
            );
            parked_input(&mut app, |mounted| {
                assert_eq!(
                    mounted
                        .native_video_source_swap_pending
                        .as_ref()
                        .unwrap()
                        .parked_live_window_id,
                    mounted.native_video_parked_live_input_window_id
                );
                assert!(
                    mounted
                        .drain_native_video_source_swap_pending_events(&ctx)
                        .is_none()
                );
                assert!(mounted.native_video_pointer_down.is_none());
                assert!(
                    mounted
                        .native_video_parked_live_left_down_window_id
                        .is_none()
                );
                // The pending fixture has no decoder/player until the swap completes.
                assert!(mounted.fs_cache.is_empty());
                let autoplay = mounted
                    .native_video_source_swap_pending
                    .as_ref()
                    .unwrap()
                    .autoplay_override;
                // Zoom must not acquire a drag from a press owned by ParkedLive.
                mounted.video_zoom_state = Some(crate::video::zoom_view::VideoZoomState::new());
                assert!(mounted.native_video_zoom_input_active(1));
                probe.send_event(Ev::Window(left_press(double_click)));
                assert!(
                    mounted
                        .drain_native_video_source_swap_pending_events(&ctx)
                        .is_none()
                );
                assert!(mounted.native_video_pointer_down.is_none());
                assert_eq!(
                    mounted.native_video_parked_live_left_down_window_id,
                    Some(WINDOW)
                );
                probe.send_event(Ev::Window(button(NativeVideoMouseButton::Left, false)));
                assert!(
                    mounted
                        .drain_native_video_source_swap_pending_events(&ctx)
                        .is_none()
                );
                assert!(mounted.native_video_pointer_down.is_none());
                assert!(
                    mounted
                        .native_video_parked_live_left_down_window_id
                        .is_none()
                );
                assert!(mounted.fs_cache.is_empty());
                assert_eq!(
                    mounted
                        .native_video_source_swap_pending
                        .as_ref()
                        .unwrap()
                        .autoplay_override,
                    autoplay
                );
                poll_pending(mounted, &ctx);
            });
            assert_activation(&app); // proves the wrong-owner poll did not consume the input
        }
    }
}

#[test]
fn activation_1149_pending_primary_cancels_right_drag_without_command() {
    for mode in [RightDragMode::MouseGesture, RightDragMode::RingShortcut] {
        for eat in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, probe) = pending_fixture(&ctx);
            app.settings
                .ring_shortcuts
                .set_right_drag_mode(RightDragContext::VideoFullscreen, mode.clone());
            probe.send_event(Ev::Window(button(NativeVideoMouseButton::Right, true)));
            if eat {
                probe.send_event(Ev::Window(eaten()));
            } else {
                probe.send_event(Ev::Window(button(NativeVideoMouseButton::Left, true)));
                probe.send_event(Ev::Window(button(NativeVideoMouseButton::Left, false)));
            }
            probe.send_event(Ev::Window(button(NativeVideoMouseButton::Right, false)));
            parked_input(&mut app, |mounted| {
                poll_pending(mounted, &ctx);
                assert!(mounted.mouse_ring_flick.is_none());
                assert!(mounted.mouse_gesture.is_none());
                assert!(!mounted.mouse_ring_suppress_context_menu_once);
                assert!(mounted.fs_context_menu_idx.is_none());
                assert!(mounted.mouse_ring_nav.is_none());
            });
            assert_activation(&app);
        }
    }
}

#[test]
fn activation_1149_pending_remote_queues_request_but_does_not_restore() {
    for pending in [false, true] {
        for double_click in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, probe) = if pending {
                let (app, probe) = pending_fixture(&ctx);
                (app, Some(probe))
            } else {
                let mut app = fixture();
                park(&mut app, &ctx);
                (app, None)
            };
            acquire_remote(&mut app);
            parked_input(&mut app, |mounted| {
                let idx = mounted.fullscreen_idx.unwrap();
                let before = mounted
                    .fs_video_player(idx)
                    .map(|player| player.intent_playing());
                for event in [
                    eaten(),
                    button(NativeVideoMouseButton::Left, false),
                    left_press(double_click),
                    button(NativeVideoMouseButton::Left, false),
                ] {
                    let output = Ev::Window(event.clone());
                    assert!(!App::native_video_output_event_blocked_while_parked_live(
                        &output
                    ));
                    assert!(!mounted.native_video_event_blocked_by_parked_live_filter(&output));
                    if let Some(probe) = &probe {
                        probe.send_event(output);
                        assert!(
                            mounted
                                .drain_native_video_source_swap_pending_events(&ctx)
                                .is_none()
                        );
                    } else {
                        deliver(mounted, &ctx, event);
                    }
                    assert!(mounted.native_video_pointer_down.is_none());
                    assert_eq!(
                        mounted
                            .fs_video_player(idx)
                            .map(|player| player.intent_playing()),
                        before
                    );
                }
                assert!(
                    mounted
                        .native_video_parked_live_left_down_window_id
                        .is_none()
                );
                if probe.is_some() {
                    poll_pending(mounted, &ctx);
                }
            });
            assert_eq!(
                app.native_video_parked_live_activation_requests,
                vec![WINDOW]
            );
            assert!(
                app.detached_window_manager
                    .activation_intent(WINDOW)
                    .is_none()
            );
            assert!(!app.commit_pending_deferred_detached_window_activation(&ctx));
            assert_eq!(
                app.detached_window_state(WINDOW),
                Some(DetachedWindowState::ParkedLive)
            );
        }
    }
}

#[test]
fn spent_press_1335_parked_press_and_double_click_survive_restore_boundary() {
    let _input = crate::key_input::lock_test_input();
    for eat in [false, true] {
        for double_click in [false, true] {
            // Restore before the second press, between its edges, or after both.
            for restore_at in 0..3 {
                let mut app = fixture();
                let ctx = egui::Context::default();
                app.settings.video_click_toggles_playback = true;
                app.settings.vst3_gui_visible = false;
                park(&mut app, &ctx);
                let before = parked_input(&mut app, |mounted| {
                    let before = mounted.fs_video_player(0).unwrap().intent_playing();
                    deliver(mounted, &ctx, if eat { eaten() } else { left_press(false) });
                    deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, false));
                    assert!(mounted.native_video_pointer_down.is_none());
                    assert_eq!(mounted.fs_video_player(0).unwrap().intent_playing(), before);
                    before
                });
                assert_activation(&app);
                if restore_at != 0 {
                    parked_input(&mut app, |mounted| {
                        deliver(mounted, &ctx, left_press(double_click));
                        assert!(mounted.native_video_pointer_down.is_none());
                        assert_eq!(
                            mounted.native_video_parked_live_left_down_window_id,
                            Some(WINDOW)
                        );
                        if restore_at == 2 {
                            deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, false));
                            assert!(
                                mounted
                                    .native_video_parked_live_left_down_window_id
                                    .is_none()
                            );
                        }
                        assert_eq!(mounted.fs_video_player(0).unwrap().intent_playing(), before);
                    });
                    assert_activation(&app);
                }
                assert!(app.commit_pending_deferred_detached_window_activation(&ctx));
                app.with_active_viewer_context(|active| {
                    if restore_at == 0 {
                        deliver(active, &ctx, left_press(double_click));
                        if double_click {
                            assert!(active.native_video_pointer_down.is_none());
                        } else {
                            assert!(matches!(
                                active.native_video_pointer_down,
                                Some(NativeVideoPointerDown::PlaybackClick { .. })
                            ));
                        }
                        let _clock = (!double_click).then(|| {
                            super::context_menu_tests::freeze_press_elapsed(
                                active,
                                NativeVideoMouseButton::Left,
                                Duration::from_millis(10),
                            )
                        });
                        deliver(active, &ctx, button(NativeVideoMouseButton::Left, false));
                    } else if restore_at == 1 {
                        deliver(active, &ctx, button(NativeVideoMouseButton::Left, false));
                    }
                    let expected = before ^ (restore_at == 0 && !double_click);
                    assert_eq!(
                        active.fs_video_player(0).unwrap().intent_playing(),
                        expected
                    );
                    assert!(active.native_video_pointer_down.is_none());
                    // A new click works after the consumed press, including across restore.
                    deliver(active, &ctx, left_press(false));
                    let _clock = super::context_menu_tests::freeze_press_elapsed(
                        active,
                        NativeVideoMouseButton::Left,
                        Duration::from_millis(10),
                    );
                    deliver(active, &ctx, button(NativeVideoMouseButton::Left, false));
                    assert_eq!(
                        active.fs_video_player(0).unwrap().intent_playing(),
                        !expected
                    );
                    assert!(active.native_video_pointer_down.is_none());
                })
                .unwrap();
            }
        }
    }
}

#[test]
fn spent_press_1335_activation_double_click_then_unpaired_press_toggles_once() {
    let _input = crate::key_input::lock_test_input();
    let mut app = fixture();
    let ctx = egui::Context::default();
    app.settings.video_click_toggles_playback = true;
    app.settings.vst3_gui_visible = false;
    let before = app.fs_video_player(0).unwrap().intent_playing();
    deliver(&mut app, &ctx, eaten());
    assert!(app.native_video_pointer_down.is_none());
    deliver(&mut app, &ctx, button(NativeVideoMouseButton::Left, false));
    deliver(&mut app, &ctx, left_press(true));
    assert!(app.native_video_pointer_down.is_none());
    deliver(&mut app, &ctx, button(NativeVideoMouseButton::Left, false));
    assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), before);
    deliver(&mut app, &ctx, left_press(false));
    let _clock = super::context_menu_tests::freeze_press_elapsed(
        &app,
        NativeVideoMouseButton::Left,
        Duration::from_millis(10),
    );
    deliver(&mut app, &ctx, button(NativeVideoMouseButton::Left, false));
    assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !before);
    assert!(app.native_video_pointer_down.is_none());
    deliver(&mut app, &ctx, button(NativeVideoMouseButton::Left, false));
    assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !before);
}

#[test]
fn activation_1149_active_eaten_press_clears_old_click_and_menu_without_activity() {
    for mode in 0..3 {
        let mut app = fixture();
        let ctx = egui::Context::default();
        if let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&0).unwrap() {
            player.install_native_ui_probe_for_test();
        }
        app.settings.video_click_toggles_playback = true;
        deliver(&mut app, &ctx, button(NativeVideoMouseButton::Left, true));
        assert!(matches!(
            app.native_video_pointer_down,
            Some(NativeVideoPointerDown::PlaybackClick { .. })
        ));
        if mode != 0 {
            if let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&0).unwrap() {
                player.set_panorama_metadata_for_test(
                    if mode == 1 { 3840 } else { 1920 },
                    if mode == 1 { 1920 } else { 1080 },
                    1,
                    1,
                    crate::video::display_metadata::VideoOrientation::IDENTITY,
                    None,
                    crate::video::spherical_metadata::VideoStereoLayout::Mono,
                );
            }
            if mode == 1 {
                app.toggle_panorama_mode(0);
                assert!(app.native_video_panorama_input_active(0));
            } else {
                app.video_zoom_state = Some(crate::video::zoom_view::VideoZoomState::new());
                assert!(app.native_video_zoom_input_active(0));
            }
        }
        let before = playing(&app);
        app.fs_context_menu_idx = Some(0);
        let correlation = NativeVideoContextMenuTicks {
            opened: 100,
            closed: 200,
        };
        app.native_video_primary_press_use = NativeVideoPrimaryPressUse::CanceledMenu(correlation);
        app.cursor_last_activity = None;
        deliver(&mut app, &ctx, eaten());
        assert!(app.native_video_pointer_down.is_none());
        assert!(app.fs_context_menu_idx.is_none());
        assert!(app.cursor_last_activity.is_none());
        assert_eq!(
            app.native_video_primary_press_use,
            NativeVideoPrimaryPressUse::Spent
        );
        // Do not let the menu-dismiss correlation hide a stale press regression.
        app.native_video_primary_press_use = NativeVideoPrimaryPressUse::Idle;
        deliver(&mut app, &ctx, button(NativeVideoMouseButton::Left, false));
        assert!(app.native_video_pointer_down.is_none());
        assert_eq!(playing(&app), before);
        assert!(app.native_video_parked_live_activation_requests.is_empty());
    }
}

#[test]
fn activation_1149_active_eaten_press_preserves_other_drag_owner_and_surface() {
    for (owner, surface) in [
        (
            RightDragOwner::DetachedWindow(WINDOW + 1),
            RightDragContext::VideoFullscreen,
        ),
        (RightDragOwner::Root, RightDragContext::Grid),
        (RightDragOwner::Root, RightDragContext::VideoFullscreen),
    ] {
        let mut app = fixture();
        let ctx = egui::Context::default();
        app.settings
            .ring_shortcuts
            .set_right_drag_mode(surface, RightDragMode::MouseGesture);
        app.start_mouse_gesture(&ctx, owner, surface, egui::pos2(10.0, 10.0), None);
        assert!(app.right_drag_in_progress_for_owner(owner, surface));
        deliver(&mut app, &ctx, eaten());
        let cancelled =
            owner == RightDragOwner::Root && surface == RightDragContext::VideoFullscreen;
        assert_eq!(
            app.right_drag_in_progress_for_owner(owner, surface),
            !cancelled
        );
        assert_eq!(app.mouse_ring_suppress_context_menu_once, cancelled);
    }
}

#[test]
fn activation_1149_eaten_fact_preserves_main_and_detached_sibling_contexts() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    let started = std::time::Instant::now();
    let configure = |viewer: &mut App| {
        viewer.items = vec![GridItem::Video(PathBuf::from("sibling.mp4"))];
        viewer.fullscreen_idx = Some(0);
        viewer.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(VideoPlayer::stream_ready_disconnected_for_test(
                    PathBuf::from("sibling.mp4"),
                )),
                load_seq: 1149,
            },
        );
        viewer.fs_secondary_press = crate::ui_fullscreen::FullscreenSecondaryPress::armed_for_test(
            viewer.projected_viewer_context_id(),
            viewer.items_generation,
            0,
            RightDragContext::ImageFullscreen,
            started,
            egui::pos2(17.0, 23.0),
        );
    };
    let sibling = app.build_window_context_for_test(WINDOW + 1, configure);
    let target =
        app.build_active_context_for_test(Some(WINDOW + 2), DetachedSource::Video, configure);
    // The main and the separate parked context both retain their own egui press.
    app.fs_secondary_press = crate::ui_fullscreen::FullscreenSecondaryPress::armed_for_test(
        app.projected_viewer_context_id(),
        app.items_generation,
        0,
        RightDragContext::ImageFullscreen,
        started,
        egui::pos2(5.0, 7.0),
    );
    let main_press = app.fs_secondary_press;
    let main_playing = playing(&app);
    let sibling_before = app
        .with_viewer_context_state(sibling, |mounted| {
            (playing(mounted), mounted.fs_secondary_press)
        })
        .unwrap();
    app.with_viewer_context_state(target, |mounted| {
        if let FsCacheEntry::Video { player, .. } = mounted.fs_cache.get_mut(&0).unwrap() {
            player.install_native_ui_probe_for_test();
        }
        deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, true));
        assert!(mounted.native_video_pointer_down.is_some());
        let before = playing(mounted);
        deliver(mounted, &ctx, eaten());
        assert!(mounted.native_video_pointer_down.is_none());
        deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, false));
        assert_eq!(playing(mounted), before);
        assert!(mounted.native_video_pointer_down.is_none());
    })
    .unwrap();
    assert_eq!(playing(&app), main_playing);
    assert_eq!(app.fs_secondary_press, main_press);
    app.with_viewer_context_state(sibling, |mounted| {
        assert_eq!(
            (playing(mounted), mounted.fs_secondary_press),
            sibling_before
        );
        assert!(matches!(
            mounted.fs_cache.get(&0),
            Some(FsCacheEntry::Video { load_seq: 1149, .. })
        ));
    })
    .unwrap();
}

fn seed_cancel_guides(app: &App) {
    use crate::video::native_presenter::{NativeOverlayRingGuide, NativeOverlayRingPicker};
    let guide = Some(NativeOverlayRingGuide {
        heading: "cancel test".into(),
        detail: String::new(),
        selected_slot: None,
        center_client_px: None,
        slots: Vec::new(),
    });
    let picker = Some(NativeOverlayRingPicker {
        style: crate::video::native_presenter::NativeOverlayRingPickerStyle::Picker,
        title: "cancel test".into(),
        rows: Vec::new(),
        selected_row: None,
        footer: String::new(),
        drill: None,
    });
    if let Some(pending) = app.native_video_source_swap_pending.as_ref() {
        pending.native_output.set_ring_guide_overlay(guide);
        pending.native_output.set_ring_picker_overlay(picker);
    } else {
        app.set_native_video_ring_guide_overlay(guide);
        app.set_native_video_ring_picker_overlay(picker);
    }
}

#[test]
fn activation_1149_native_cancel_survives_grid_idle_restore_and_clears_output_guides() {
    use crate::ring_shortcut::ViewerShortRightClickAction;
    use crate::video::NativeRingOverlayCommandForTest as Command;
    for pending in [false, true] {
        for parked in [false, true] {
            if pending && !parked {
                continue;
            }
            for eat in [false, true] {
                for mode in [RightDragMode::RingShortcut, RightDragMode::MouseGesture] {
                    for action in [
                        ViewerShortRightClickAction::ContextMenu,
                        ViewerShortRightClickAction::CloseFullscreen,
                    ] {
                        let ctx = egui::Context::default();
                        let (mut app, probe) = if pending {
                            pending_fixture(&ctx)
                        } else {
                            let mut app = fixture();
                            let FsCacheEntry::Video { player, .. } =
                                app.fs_cache.get_mut(&0).unwrap()
                            else {
                                unreachable!()
                            };
                            let probe = player.install_native_ui_probe_for_test();
                            if parked {
                                park(&mut app, &ctx);
                            }
                            (app, probe)
                        };
                        app.settings
                            .ring_shortcuts
                            .set_right_drag_mode(RightDragContext::VideoFullscreen, mode.clone());
                        app.settings
                            .ring_shortcuts
                            .set_viewer_short_right_click_action(
                                RightDragContext::VideoFullscreen,
                                action.clone(),
                            );
                        let press_and_cancel = |mounted: &mut App| {
                            // Same handler as Window dispatch; retain pending output until cancellation.
                            if pending {
                                probe.send_event(Ev::Window(button(
                                    NativeVideoMouseButton::Right,
                                    true,
                                )));
                                mounted.drain_native_video_source_swap_pending_events(&ctx);
                            } else {
                                deliver(mounted, &ctx, button(NativeVideoMouseButton::Right, true));
                            }
                            seed_cancel_guides(mounted);
                            probe.drain_ring_overlay_commands();
                            let events = if eat {
                                vec![eaten()]
                            } else {
                                vec![
                                    button(NativeVideoMouseButton::Left, true),
                                    button(NativeVideoMouseButton::Left, false),
                                ]
                            };
                            if pending {
                                for event in events {
                                    probe.send_event(Ev::Window(event));
                                }
                                poll_pending(mounted, &ctx);
                            } else {
                                for event in events {
                                    deliver(mounted, &ctx, event);
                                }
                            }
                            assert_eq!(
                                mounted.native_video_secondary_press_start,
                                NativeVideoSecondaryPress::Consumed
                            );
                            assert!(mounted.mouse_ring_flick.is_none());
                            assert!(mounted.mouse_gesture.is_none());
                            let commands = probe.drain_ring_overlay_commands();
                            assert!(commands.contains(&Command::Guide(None)), "{commands:?}");
                            assert!(commands.contains(&Command::Picker(None)), "{commands:?}");
                        };
                        if parked {
                            parked_input(&mut app, press_and_cancel);
                        } else {
                            press_and_cancel(&mut app);
                        }
                        if parked {
                            assert_activation(&app);
                        }
                        app.clear_mouse_ring_context_menu_suppression_if_idle(&ctx);
                        assert!(!app.mouse_ring_suppress_context_menu_once);
                        if parked {
                            assert!(app.commit_pending_deferred_detached_window_activation(&ctx));
                        }
                        app.clear_mouse_ring_context_menu_suppression_if_idle(&ctx);
                        let release = |active: &mut App| {
                            let idx = active.fullscreen_idx.unwrap();
                            assert_eq!(
                                active.native_video_secondary_press_start,
                                NativeVideoSecondaryPress::Consumed
                            );
                            if active.native_video_source_swap_pending.is_some() {
                                probe.send_event(Ev::Window(button(
                                    NativeVideoMouseButton::Right,
                                    false,
                                )));
                                poll_pending(active, &ctx);
                            } else {
                                let epoch = match active.fs_cache.get(&idx).unwrap() {
                                    FsCacheEntry::Video { player, .. } => {
                                        player.native_source_epoch().unwrap()
                                    }
                                    _ => unreachable!(),
                                };
                                assert!(
                                    active
                                        .handle_native_video_output_event(
                                            &ctx,
                                            idx,
                                            epoch,
                                            Ev::Window(button(
                                                NativeVideoMouseButton::Right,
                                                false
                                            ))
                                        )
                                        .is_none()
                                );
                            }
                            assert_eq!(active.fullscreen_idx, Some(idx));
                            assert_eq!(
                                active.native_video_secondary_press_start,
                                NativeVideoSecondaryPress::Idle
                            );
                            assert!(active.fs_context_menu_idx.is_none());
                            assert!(active.mouse_ring_nav.is_none());
                            // A fresh native press replaces the terminal state normally.
                            active.handle_native_video_window_event(
                                &ctx,
                                idx,
                                button(NativeVideoMouseButton::Right, true),
                            );
                            assert!(active.right_drag_in_progress_for_owner(
                                RightDragOwner::Root,
                                RightDragContext::VideoFullscreen
                            ));
                        };
                        if parked {
                            app.with_active_viewer_context(release).unwrap();
                        } else {
                            release(&mut app);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn activation_1149_eaten_clears_parked_left_record_across_request_collection() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    park(&mut app, &ctx);
    parked_input(&mut app, |mounted| {
        assert!(!mounted.native_video_event_blocked_by_parked_live_filter(&Ev::Window(eaten())));
        assert!(!App::native_video_output_event_blocked_while_parked_live(
            &Ev::Window(eaten())
        ));
        deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, true));
        assert_eq!(
            mounted.native_video_parked_live_left_down_window_id,
            Some(WINDOW)
        );
        deliver(mounted, &ctx, eaten());
    });
    assert_activation(&app);
    assert_eq!(
        app.take_parked_live_activation_requests_after_passive_render(),
        vec![WINDOW]
    );
    let intent = app
        .detached_window_manager
        .activation_intent(WINDOW)
        .cloned();
    parked_input(&mut app, |mounted| {
        deliver(mounted, &ctx, button(NativeVideoMouseButton::Left, false))
    });
    assert!(
        app.take_parked_live_activation_requests_after_passive_render()
            .is_empty()
    );
    assert_eq!(
        app.detached_window_manager.activation_intent(WINDOW),
        intent.as_ref()
    );
}

#[test]
fn activation_1149_pending_without_matching_fullscreen_does_not_consume_activation() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    let probe = install_swap(&mut app, false);
    app.fullscreen_idx = None;
    app.native_video_parked_live_input_window_id = Some(WINDOW);
    app.native_video_parked_live_left_down_window_id = Some(WINDOW);
    probe.send_event(Ev::Window(eaten()));
    app.drain_native_video_source_swap_pending_events(&ctx);
    assert!(app.native_video_parked_live_activation_requests.is_empty());
    assert_eq!(
        app.native_video_parked_live_left_down_window_id,
        Some(WINDOW)
    );
}

#[test]
fn activation_1149_video_consumed_release_survives_sibling_park_without_snapshot_close() {
    use crate::ring_shortcut::ViewerShortRightClickAction;
    for action in [
        ViewerShortRightClickAction::ContextMenu,
        ViewerShortRightClickAction::CloseFullscreen,
    ] {
        let mut app = fixture();
        let ctx = egui::Context::default();
        app.settings.ring_shortcuts.set_right_drag_mode(
            RightDragContext::VideoFullscreen,
            RightDragMode::MouseGesture,
        );
        app.settings
            .ring_shortcuts
            .set_viewer_short_right_click_action(RightDragContext::VideoFullscreen, action);
        park(&mut app, &ctx);
        const SIBLING: u64 = WINDOW + 40;
        let sibling =
            app.build_active_context_for_test(Some(SIBLING), DetachedSource::Image, |image| {
                image.items = vec![GridItem::Image(PathBuf::from("loading-sibling.png"))];
                image.thumbnails = vec![ThumbnailState::Pending];
                image.image_metas = vec![None];
                image.visible_indices = vec![0];
                image.fullscreen_idx = Some(0);
                image.viewer_presentation = ViewerPresentation::DetachedWindow;
            });
        app.fs_viewport_output =
            Some(crate::app::ShownViewportOutput::Detached { window_id: SIBLING });
        app.with_active_viewer_context(|image| {
            assert!(!image.current_context_owns_native_video_output());
            assert!(
                image
                    .build_active_detached_image_window_snapshot(Some(&ctx))
                    .is_none()
            );
        })
        .unwrap();
        parked_input(&mut app, |video| {
            deliver(video, &ctx, button(NativeVideoMouseButton::Right, true));
            deliver(video, &ctx, eaten());
            assert_eq!(
                video.native_video_secondary_press_start,
                NativeVideoSecondaryPress::Consumed
            );
        });
        assert_activation(&app);
        app.clear_mouse_ring_context_menu_suppression_if_idle(&ctx);
        assert!(app.commit_pending_deferred_detached_window_activation(&ctx));
        // The loading image could neither make a snapshot nor pause: the real
        // handoff retired it through park_without_snapshot, rather than parking it.
        assert!(app.with_viewer_context_ref(sibling, |_| ()).is_none());
        assert!(app.locate_window_context(SIBLING).is_none());
        app.with_active_viewer_context(|video| {
            assert_eq!(
                video.native_video_secondary_press_start,
                NativeVideoSecondaryPress::Consumed
            );
            let idx = video.fullscreen_idx;
            deliver(video, &ctx, button(NativeVideoMouseButton::Right, false));
            assert_eq!(video.fullscreen_idx, idx);
            assert!(video.fs_context_menu_idx.is_none());
            assert!(video.mouse_gesture.is_none());
            assert!(video.mouse_ring_flick.is_none());
            assert_eq!(
                video.native_video_secondary_press_start,
                NativeVideoSecondaryPress::Idle
            );
        })
        .unwrap();
    }
}

#[test]
fn activation_1149_native_owner_close_resets_all_native_press_state() {
    for pending in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _probe) = if pending {
            pending_fixture(&ctx)
        } else {
            let mut app = fixture();
            let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&0).unwrap() else {
                unreachable!()
            };
            let probe = player.install_native_ui_probe_for_test();
            (app, probe)
        };
        let check = |owner: &mut App| {
            assert!(owner.current_context_owns_native_video_output());
            let idx = owner.fullscreen_idx.unwrap();
            owner.native_video_secondary_press_start = NativeVideoSecondaryPress::Consumed;
            owner.native_video_last_move_client = Some((3, 4));
            owner.native_video_pointer_down = Some(NativeVideoPointerDown::PlaybackClick {
                fs_idx: idx,
                x: 1,
                y: 2,
                at: std::time::Instant::now(),
            });
            owner.native_video_middle_press_start = Some(NativeVideoMiddlePressStart {
                fs_idx: idx,
                x: 3,
                y: 4,
                at: std::time::Instant::now(),
            });
            owner.native_video_primary_press_use =
                NativeVideoPrimaryPressUse::CanceledMenu(NativeVideoContextMenuTicks {
                    opened: 100,
                    closed: 200,
                });
            owner.close_fullscreen_now_for_destination(
                FsMetadataBoundary::Manual,
                FullscreenCloseDestination::CurrentList,
            );
            assert_eq!(
                owner.native_video_secondary_press_start,
                NativeVideoSecondaryPress::Idle
            );
            assert!(owner.native_video_pointer_down.is_none());
            assert!(owner.native_video_last_move_client.is_none());
            assert!(owner.native_video_middle_press_start.is_none());
            assert!(owner.native_video_primary_press_use == NativeVideoPrimaryPressUse::Spent);
        };
        if pending {
            parked_input(&mut app, check);
        } else {
            check(&mut app);
        }
    }
}

#[test]
fn activation_1149_sibling_close_preserves_other_native_press_state() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    park(&mut app, &ctx);
    let sibling = app.build_window_context_for_test(WINDOW + 41, |image| {
        image.items = vec![GridItem::Image(PathBuf::from("loading-sibling.png"))];
        image.thumbnails = vec![ThumbnailState::Pending];
        image.image_metas = vec![None];
        image.visible_indices = vec![0];
        image.fullscreen_idx = Some(0);
    });
    let at = std::time::Instant::now();
    app.native_video_pointer_down = Some(NativeVideoPointerDown::PlaybackClick {
        fs_idx: 0,
        x: 1,
        y: 2,
        at,
    });
    app.native_video_middle_press_start = Some(NativeVideoMiddlePressStart {
        fs_idx: 0,
        x: 3,
        y: 4,
        at,
    });
    let ticks = NativeVideoContextMenuTicks {
        opened: 100,
        closed: 200,
    };
    app.native_video_primary_press_use = NativeVideoPrimaryPressUse::CanceledMenu(ticks);
    app.native_video_secondary_press_start = NativeVideoSecondaryPress::Consumed;
    app.with_viewer_context(sibling, |image| {
        assert!(!image.current_context_owns_native_video_output());
        image.close_fullscreen_now_for_destination(
            FsMetadataBoundary::Manual,
            FullscreenCloseDestination::CurrentList,
        );
    })
    .unwrap();
    assert!(matches!(
        app.native_video_pointer_down,
        Some(NativeVideoPointerDown::PlaybackClick { x: 1, y: 2, .. })
    ));
    assert!(matches!(
        app.native_video_middle_press_start,
        Some(NativeVideoMiddlePressStart { x: 3, y: 4, .. })
    ));
    assert_eq!(
        app.native_video_primary_press_use,
        NativeVideoPrimaryPressUse::CanceledMenu(ticks)
    );
    assert_eq!(
        app.native_video_secondary_press_start,
        NativeVideoSecondaryPress::Consumed
    );
}

#[test]
fn activation_1149_source_swap_transfers_native_press_lifetime_without_reset() {
    let ctx = egui::Context::default();
    let mut app = fixture();
    let at = std::time::Instant::now();
    let pos = egui::pos2(12.0, 34.0);
    app.native_video_secondary_press_start = NativeVideoSecondaryPress::Pending { at, pos };
    app.native_video_last_move_client = Some((12, 34));
    let _probe = install_swap(&mut app, false);
    poll_pending(&mut app, &ctx);
    if app.native_video_source_swap_pending.is_some() {
        let _ = VideoPlayer::with_disconnected_opens_for_test(|| {
            app.poll_native_video_source_swap_pending_after_owner_gate_with_decoder_count(
                &ctx,
                || 0,
            );
        });
    }
    assert!(app.native_video_source_swap_pending.is_none());
    assert!(matches!(
        app.fs_cache.get(&1),
        Some(FsCacheEntry::Video { .. })
    ));
    assert_eq!(
        app.native_video_secondary_press_start,
        NativeVideoSecondaryPress::Pending { at, pos }
    );
    assert_eq!(app.native_video_last_move_client, Some((12, 34)));
}

#[test]
fn activation_1149_pending_output_discard_ends_press_only_for_its_owner() {
    let ctx = egui::Context::default();
    let (mut app, _probe) = pending_fixture(&ctx);
    app.native_video_secondary_press_start = NativeVideoSecondaryPress::Consumed;
    app.native_video_last_move_client = Some((12, 34));
    assert!(!app.discard_parked_source_swap_pending_for_window(WINDOW + 1, "test_other_owner"));
    assert_eq!(
        app.native_video_secondary_press_start,
        NativeVideoSecondaryPress::Consumed
    );
    assert!(app.discard_parked_source_swap_pending_for_window(WINDOW, "test_output_discard"));
    assert!(app.native_video_source_swap_pending.is_none());
    assert_eq!(
        app.native_video_secondary_press_start,
        NativeVideoSecondaryPress::Idle
    );
    assert!(app.native_video_last_move_client.is_none());
}

#[test]
fn activation_1149_sibling_still_navigation_preserves_parked_pending_output() {
    let ctx = egui::Context::default();
    let (mut app, _probe) = pending_fixture(&ctx);
    let paths = [
        app.tmp.path().join("sibling-0.png"),
        app.tmp.path().join("sibling-1.png"),
    ];
    for path in &paths {
        image::RgbaImage::new(2, 2).save(path).unwrap();
    }
    let sibling =
        app.build_active_context_for_test(Some(WINDOW + 50), DetachedSource::Image, |image| {
            image.items = paths.iter().cloned().map(GridItem::Image).collect();
            image.thumbnails = vec![ThumbnailState::Pending; 2];
            image.image_metas = vec![None; 2];
            image.visible_indices = vec![0, 1];
            image.fullscreen_idx = Some(0);
            image.viewer_presentation = ViewerPresentation::DetachedWindow;
            image.spread_mode = crate::settings::SpreadMode::Single;
            crate::app::detached_media_exchange_tests::install_still(image, &ctx, 0);
            crate::app::detached_media_exchange_tests::install_still(image, &ctx, 1);
        });
    let at = std::time::Instant::now();
    let press = NativeVideoSecondaryPress::Pending {
        at,
        pos: egui::pos2(12.0, 34.0),
    };
    app.native_video_secondary_press_start = press;
    app.native_video_last_move_client = Some((12, 34));
    let before = app
        .native_video_source_swap_pending
        .as_ref()
        .map(|p| {
            (
                p.native_output.identity_for_test(),
                p.target_idx,
                p.target_path.clone(),
                p.parked_live_window_id,
                p.requested_at,
            )
        })
        .unwrap();
    app.with_viewer_context(sibling, |image| {
        assert!(!image.current_context_owns_source_swap_pending());
        assert!(!image.defer_native_video_source_swap_until_decoder_free(
            &ctx,
            1,
            None,
            false,
            false,
            "navigation",
            HistoryTrigger::UserChosen
        ));
        assert!(!image.try_start_video_tile_fast_swap(&ctx, 1));
        // This calls the real manual-navigation request/poll and fullscreen landing.
        crate::app::detached_media_exchange_tests::resolve_navigation(image, &ctx, Some(1), false);
        assert_eq!(image.fullscreen_idx, Some(1));
    })
    .unwrap();
    let after = app
        .native_video_source_swap_pending
        .as_ref()
        .map(|p| {
            (
                p.native_output.identity_for_test(),
                p.target_idx,
                p.target_path.clone(),
                p.parked_live_window_id,
                p.requested_at,
            )
        })
        .unwrap();
    assert_eq!(after, before);
    assert_eq!(app.native_video_secondary_press_start, press);
    assert_eq!(app.native_video_last_move_client, Some((12, 34)));
}

#[test]
fn activation_1149_direct_parked_bundle_retire_resets_only_actual_output_owner() {
    let ctx = egui::Context::default();
    let mut app = fixture();
    park(&mut app, &ctx);
    let sibling = app.build_window_context_for_test(WINDOW + 51, |image| {
        image.items = vec![GridItem::Image(PathBuf::from("loading.png"))];
        image.fullscreen_idx = Some(0);
    });
    app.native_video_secondary_press_start = NativeVideoSecondaryPress::Consumed;
    app.native_video_last_move_client = Some((12, 34));
    app.retire_context(sibling, "test_still_retire", |_| ())
        .unwrap();
    assert_eq!(
        app.native_video_secondary_press_start,
        NativeVideoSecondaryPress::Consumed
    );
    assert_eq!(app.native_video_last_move_client, Some((12, 34)));
    // The same entry used before opening new media, without restoring parked A.
    app.close_parked_live_media_windows_for_new_media("test_new_media");
    assert!(app.locate_window_context(WINDOW).is_none());
    assert_eq!(
        app.native_video_secondary_press_start,
        NativeVideoSecondaryPress::Idle
    );
    assert!(app.native_video_last_move_client.is_none());
}

type ReadySwapStamp = (
    usize,
    PathBuf,
    u64,
    std::time::Instant,
    std::time::Instant,
    Option<u64>,
);

fn ready_swap_stamp(app: &App, tile: bool) -> ReadySwapStamp {
    if tile {
        let p = app
            .video_tile_swap_pending
            .as_ref()
            .expect("tile completion pending");
        (
            p.target_idx,
            p.target_path.clone(),
            p.source_epoch,
            p.started_at,
            p.deadline,
            p.parked_live_window_id,
        )
    } else {
        let p = app
            .native_video_fast_swap_pending
            .as_ref()
            .expect("native completion pending");
        (
            p.target_idx,
            p.target_path.clone(),
            p.source_epoch,
            p.started_at,
            p.deadline,
            p.parked_live_window_id,
        )
    }
}

fn completed_source_pending_fixture(
    ctx: &egui::Context,
    tile: bool,
) -> (AppTestEnv, NativeUiProbeForTest) {
    let (mut app, probe) = pending_fixture(ctx);
    let pending = app.native_video_source_swap_pending.as_mut().unwrap();
    pending.reason = if tile { "tile" } else { "navigation" };
    pending.requested_at -= std::time::Duration::from_secs(1);
    parked_input(&mut app, |video| {
        // Real deferred completion transfers the output to the next player and
        // creates one of the two readiness phases (not a hand-written pending).
        let _ = VideoPlayer::with_disconnected_opens_for_test(|| {
            video.poll_native_video_source_swap_pending_after_owner_gate_with_decoder_count(
                ctx,
                || 0,
            );
        });
        assert!(video.native_video_source_swap_pending.is_none());
        assert!(video.current_context_owns_ready_native_video_swap());
    });
    (app, probe)
}

#[test]
fn activation_1149_ready_swap_allows_sibling_still_navigation_once_without_changing_pending() {
    for tile in [false, true] {
        for ui_handler in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, _probe) = completed_source_pending_fixture(&ctx, tile);
            let paths: Vec<_> = (0..3)
                .map(|idx| app.tmp.path().join(format!("ready-sibling-{idx}.png")))
                .collect();
            for path in &paths {
                image::RgbaImage::new(2, 2).save(path).unwrap();
            }
            let sibling = app.build_active_context_for_test(
                Some(WINDOW + 60),
                DetachedSource::Image,
                |image| {
                    image.items = paths.iter().cloned().map(GridItem::Image).collect();
                    image.thumbnails = vec![ThumbnailState::Pending; 3];
                    image.image_metas = vec![None; 3];
                    image.visible_indices = vec![0, 1, 2];
                    image.fullscreen_idx = Some(0);
                    image.viewer_presentation = ViewerPresentation::DetachedWindow;
                    image.spread_mode = crate::settings::SpreadMode::Single;
                    image.settings.page_turn_animation_enabled = false;
                    for idx in 0..3 {
                        crate::app::detached_media_exchange_tests::install_still(image, &ctx, idx);
                    }
                },
            );
            let before = ready_swap_stamp(&app, tile);
            let press = NativeVideoSecondaryPress::Consumed;
            app.native_video_secondary_press_start = press;
            app.native_video_last_move_client = Some((12, 34));
            app.with_viewer_context(sibling, |image| {
                assert!(!image.current_context_owns_ready_native_video_swap());
                assert!(!image.try_start_video_tile_fast_swap(&ctx, 1));
                assert!(!image.try_start_native_video_fast_swap(
                    &ctx,
                    1,
                    None,
                    false,
                    HistoryTrigger::UserChosen
                ));
                if ui_handler {
                    // The production top-level early return must not swallow B's request.
                    let result = image.handle_fs_navigation(
                        &ctx,
                        false,
                        false,
                        None,
                        None,
                        None,
                        crate::ui_fullscreen::FsPageNav::Delta(1),
                        None,
                        0,
                    );
                    assert!(result.detached.is_empty());
                } else {
                    crate::app::detached_media_exchange_tests::resolve_navigation(
                        image,
                        &ctx,
                        Some(1),
                        false,
                    );
                }
                assert_eq!(
                    image.fullscreen_idx,
                    Some(1),
                    "one request advances to 1, never 2"
                );
                // A no-navigation continuation must not repeat the previous request.
                image.handle_fs_navigation(
                    &ctx,
                    false,
                    false,
                    None,
                    None,
                    None,
                    crate::ui_fullscreen::FsPageNav::None,
                    None,
                    1,
                );
                assert_eq!(image.fullscreen_idx, Some(1));
                assert!(image.media_navigation_pending.is_none());
                assert_eq!(ready_swap_stamp(image, tile), before);
                // Readiness alone is not presentation. Run the renderer's real draw latch
                // before acknowledging a live display unit; an ACK in Ready is ignored.
                image.poll_fs_nav_lock(&ctx);
                assert!(
                    image.fs_nav_holdover_for_draw().is_none(),
                    "resident target must be drawable"
                );
                image.observe_fs_navigation_pages_for_test(&[1]);
                assert!(
                    !image.fs_navigation_sequence_blocks_new_target(),
                    "first display was acknowledged before the second request"
                );
                if ui_handler {
                    let result = image.handle_fs_navigation(
                        &ctx,
                        false,
                        false,
                        None,
                        None,
                        None,
                        crate::ui_fullscreen::FsPageNav::Delta(1),
                        None,
                        1,
                    );
                    assert!(result.detached.is_empty());
                } else {
                    crate::app::detached_media_exchange_tests::resolve_navigation(
                        image,
                        &ctx,
                        Some(2),
                        false,
                    );
                }
                assert_eq!(
                    image.fullscreen_idx,
                    Some(2),
                    "the second request advances 1 -> 2 exactly once"
                );
                assert!(image.media_navigation_pending.is_none());
                assert_eq!(ready_swap_stamp(image, tile), before);
                assert_eq!(image.native_video_secondary_press_start, press);
                assert_eq!(image.native_video_last_move_client, Some((12, 34)));
                image.handle_fs_navigation(
                    &ctx,
                    false,
                    false,
                    None,
                    None,
                    None,
                    crate::ui_fullscreen::FsPageNav::None,
                    None,
                    2,
                );
                assert_eq!(image.fullscreen_idx, Some(2));
            })
            .unwrap();
            assert_eq!(ready_swap_stamp(&app, tile), before);
            assert_eq!(app.native_video_secondary_press_start, press);
            assert_eq!(app.native_video_last_move_client, Some((12, 34)));
            // Global tile display-state cleanup is deliberately outside this test's contract.
        }
    }
}

#[test]
fn activation_1149_ready_swap_owner_keeps_early_return_without_second_navigation() {
    for tile in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _probe) = completed_source_pending_fixture(&ctx, tile);
        let before = ready_swap_stamp(&app, tile);
        parked_input(&mut app, |video| {
            assert!(video.current_context_owns_ready_native_video_swap());
            if tile {
                assert!(video.try_start_video_tile_fast_swap(&ctx, 0));
            }
            assert!(video.try_start_native_video_fast_swap(
                &ctx,
                0,
                None,
                false,
                HistoryTrigger::UserChosen
            ));
            let idx = video.fullscreen_idx.unwrap();
            video.handle_fs_navigation(
                &ctx,
                false,
                false,
                None,
                None,
                None,
                crate::ui_fullscreen::FsPageNav::Target(0),
                None,
                idx,
            );
            assert_eq!(video.fullscreen_idx, Some(idx));
            assert!(video.media_navigation_pending.is_none());
        });
        assert_eq!(ready_swap_stamp(&app, tile), before);
    }
}

#[test]
fn activation_1149_stale_tile_cancel_keeps_foreign_pending_and_cancels_owner_pending() {
    // Every runtime caller shares this cancellation boundary. Reopen flags have
    // no owner stamp; their existing cleanup is deliberately unchanged.
    let reason = "test-stale-tile-owner";
    let ctx = egui::Context::default();
    let (mut app, _probe) = completed_source_pending_fixture(&ctx, true);
    let before = ready_swap_stamp(&app, true);
    app.video_tile_mode_active = false;
    app.native_video_secondary_press_start = NativeVideoSecondaryPress::Consumed;
    app.native_video_last_move_client = Some((12, 34));
    // Root is not parked A's bound context, even if its numeric idx is the same.
    assert!(!app.current_context_owns_ready_native_video_swap());
    app.cancel_stale_video_tile_reopen(Some(before.0), reason);
    assert_eq!(ready_swap_stamp(&app, true), before);
    assert_eq!(
        app.native_video_secondary_press_start,
        NativeVideoSecondaryPress::Consumed
    );
    assert_eq!(app.native_video_last_move_client, Some((12, 34)));
    parked_input(&mut app, |owner| {
        assert!(owner.current_context_owns_ready_native_video_swap());
        owner.video_tile_reopen_pending = true;
        owner.video_tile_reopen_deadline = Some(before.4);
        let idx = owner.fullscreen_idx;
        owner.cancel_stale_video_tile_reopen(idx, reason);
        assert!(owner.video_tile_swap_pending.is_none());
        assert!(!owner.video_tile_reopen_pending);
        assert!(owner.video_tile_reopen_deadline.is_none());
        assert_eq!(
            owner.native_video_secondary_press_start,
            NativeVideoSecondaryPress::Consumed
        );
        assert_eq!(owner.native_video_last_move_client, Some((12, 34)));
    });
}

#[test]
fn activation_1149_source_swap_input_stamp_and_bound_output_owner_are_distinct() {
    let ctx = egui::Context::default();
    let (mut app, _probe) = pending_fixture(&ctx);
    app.with_window_viewer_context(WINDOW, |owner| {
        assert!(owner.native_video_parked_live_input_window_id.is_none());
        // Real resource owner is mounted outside poll_parked_live_detached_windows.
        assert!(!owner.current_context_owns_source_swap_pending());
        assert!(owner.current_context_holds_source_swap_output());
        assert!(owner.current_context_owns_native_video_output());
        owner.native_video_parked_live_input_window_id = Some(WINDOW);
        assert!(owner.current_context_owns_source_swap_pending());
        assert!(owner.current_context_holds_source_swap_output());
        owner.native_video_parked_live_input_window_id = None;
    })
    .unwrap();
    assert!(!app.current_context_owns_source_swap_pending());
    assert!(!app.current_context_holds_source_swap_output());
}

#[test]
fn spent_press_1335_parked_pending_restore_double_then_unpaired_press() {
    let _input = crate::key_input::lock_test_input();
    for eat in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, probe) = pending_fixture(&ctx);
        app.settings.video_click_toggles_playback = true;
        app.settings.vst3_gui_visible = false;
        probe.send_event(Ev::Window(if eat { eaten() } else { left_press(false) }));
        probe.send_event(Ev::Window(button(NativeVideoMouseButton::Left, false)));
        parked_input(&mut app, |mounted| {
            assert!(
                mounted
                    .drain_native_video_source_swap_pending_events(&ctx)
                    .is_none()
            );
            assert_eq!(
                mounted.native_video_primary_press_use,
                NativeVideoPrimaryPressUse::Spent
            );
        });
        assert_activation(&app);
        assert!(app.commit_pending_deferred_detached_window_activation(&ctx));
        app.with_active_viewer_context(|active| {
            probe.send_event(Ev::Window(left_press(true)));
            probe.send_event(Ev::Window(button(NativeVideoMouseButton::Left, false)));
            assert!(
                active
                    .drain_native_video_source_swap_pending_events(&ctx)
                    .is_none()
            );
            assert!(active.native_video_pointer_down.is_none());
            assert_eq!(
                active.native_video_primary_press_use,
                NativeVideoPrimaryPressUse::Spent
            );
            // Complete the real output transfer without a decoder thread or desktop UI.
            VideoPlayer::with_disconnected_opens_for_test(|| {
                active.poll_native_video_source_swap_pending_after_owner_gate_with_decoder_count(
                    &ctx,
                    || 0,
                );
            });
            assert!(active.native_video_source_swap_pending.is_none());
            let idx = active.fullscreen_idx.unwrap();
            let before = active.fs_video_player(idx).unwrap().intent_playing();
            assert_ne!(
                active.fs_video_player(idx).unwrap().native_source_epoch(),
                Some(0),
                "completed swap advances the accepted source: eat={eat}"
            );
            // The same spent sequence also survives completion of the pending
            // output transfer, when a real player can now toggle playback.
            deliver(active, &ctx, left_press(true));
            assert!(active.native_video_pointer_down.is_none());
            deliver(active, &ctx, button(NativeVideoMouseButton::Left, false));
            assert_eq!(
                active.fs_video_player(idx).unwrap().intent_playing(),
                before
            );
            assert_eq!(
                active.native_video_primary_press_use,
                NativeVideoPrimaryPressUse::Spent
            );
            deliver(active, &ctx, left_press(false));
            assert!(
                matches!(
                    active.native_video_pointer_down,
                    Some(NativeVideoPointerDown::PlaybackClick { .. })
                ),
                "unpaired press after a spent sequence is a playback click: eat={eat} \
                 down={:?} press_use={:?}",
                active.native_video_pointer_down,
                active.native_video_primary_press_use
            );
            let _clock = super::context_menu_tests::freeze_press_elapsed(
                active,
                NativeVideoMouseButton::Left,
                Duration::from_millis(10),
            );
            deliver(active, &ctx, button(NativeVideoMouseButton::Left, false));
            assert_eq!(
                active.fs_video_player(idx).unwrap().intent_playing(),
                !before,
                "eat={eat}"
            );
        })
        .unwrap();
    }
}

#[test]
fn spent_press_1335_sibling_open_close_preserves_spent_output_owner() {
    let _input = crate::key_input::lock_test_input();
    for pending in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, probe) = if pending {
            let (app, probe) = pending_fixture(&ctx);
            (app, Some(probe))
        } else {
            let mut app = fixture();
            park(&mut app, &ctx);
            (app, None)
        };
        parked_input(&mut app, |owner| {
            if let Some(probe) = &probe {
                probe.send_event(Ev::Window(eaten()));
                owner.drain_native_video_source_swap_pending_events(&ctx);
            } else {
                deliver(owner, &ctx, eaten());
            }
            assert_eq!(
                owner.native_video_primary_press_use,
                NativeVideoPrimaryPressUse::Spent
            );
        });
        let sibling = app.build_window_context_for_test(WINDOW + 99, |image| {
            image.items = vec![GridItem::Image(PathBuf::from("spent-sibling.png"))];
            image.thumbnails = vec![ThumbnailState::Pending];
            image.image_metas = vec![None];
            image.visible_indices = vec![0];
            image.fullscreen_idx = Some(0);
        });
        app.with_viewer_context(sibling, |image| {
            assert!(!image.current_context_owns_native_video_output());
            image.close_fullscreen_now_for_destination(
                FsMetadataBoundary::Manual,
                FullscreenCloseDestination::CurrentList,
            );
            assert_eq!(
                image.native_video_primary_press_use,
                NativeVideoPrimaryPressUse::Spent
            );
        })
        .unwrap();
        parked_input(&mut app, |owner| {
            assert_eq!(
                owner.native_video_primary_press_use,
                NativeVideoPrimaryPressUse::Spent
            )
        });
    }
}

#[test]
fn spent_press_1335_sibling_open_close_preserves_ordinary_output_owner() {
    let _input = crate::key_input::lock_test_input();
    let mut app = fixture();
    let ctx = egui::Context::default();
    app.settings.video_click_toggles_playback = true;
    app.settings.vst3_gui_visible = false;
    let initial_playing = app.fs_video_player(0).unwrap().intent_playing();
    deliver(&mut app, &ctx, left_press(false));
    let _clock = super::context_menu_tests::freeze_press_elapsed(
        &app,
        NativeVideoMouseButton::Left,
        Duration::from_millis(10),
    );
    deliver(&mut app, &ctx, button(NativeVideoMouseButton::Left, false));
    assert_eq!(
        app.fs_video_player(0).unwrap().intent_playing(),
        !initial_playing
    );
    assert_eq!(
        app.native_video_primary_press_use,
        NativeVideoPrimaryPressUse::Idle
    );
    let sibling = app.build_window_context_for_test(WINDOW + 99, |image| {
        image.items = vec![GridItem::Image(PathBuf::from("ordinary-sibling.png"))];
        image.thumbnails = vec![ThumbnailState::Pending];
        image.image_metas = vec![None];
        image.visible_indices = vec![0];
        image.fullscreen_idx = Some(0);
    });
    app.with_viewer_context(sibling, |image| {
        assert!(!image.current_context_owns_native_video_output());
        image.close_fullscreen_now_for_destination(
            FsMetadataBoundary::Manual,
            FullscreenCloseDestination::CurrentList,
        );
    })
    .unwrap();
    assert_eq!(
        app.native_video_primary_press_use,
        NativeVideoPrimaryPressUse::Idle
    );
    let before = app.fs_video_player(0).unwrap().intent_playing();
    deliver(&mut app, &ctx, left_press(true));
    let _clock = super::context_menu_tests::freeze_press_elapsed(
        &app,
        NativeVideoMouseButton::Left,
        Duration::from_millis(10),
    );
    deliver(&mut app, &ctx, button(NativeVideoMouseButton::Left, false));
    assert_eq!(app.fs_video_player(0).unwrap().intent_playing(), !before);
}
