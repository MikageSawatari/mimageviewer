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

fn deliver(app: &mut App, ctx: &egui::Context, event: WinEv) {
    assert!(
        app.handle_native_video_output_event(
            ctx,
            app.fullscreen_idx.unwrap(),
            0,
            Ev::Window(event),
        )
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
            poll_pending(mounted, &ctx);
            assert!(mounted.native_video_pointer_down.is_none());
            assert!(
                mounted
                    .native_video_parked_live_left_down_window_id
                    .is_none()
            );
        });
        assert_activation(&app); // proves the wrong-owner poll did not consume the input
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
    let ctx = egui::Context::default();
    let (mut app, probe) = pending_fixture(&ctx);
    acquire_remote(&mut app);
    probe.send_event(Ev::Window(eaten()));
    parked_input(&mut app, |mounted| poll_pending(mounted, &ctx));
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
        let correlation = std::time::Instant::now();
        app.native_video_context_menu_dismiss_click_started_at = Some(correlation);
        app.cursor_last_activity = None;
        deliver(&mut app, &ctx, eaten());
        assert!(app.native_video_pointer_down.is_none());
        assert!(app.fs_context_menu_idx.is_none());
        assert!(app.cursor_last_activity.is_none());
        assert_eq!(
            app.native_video_context_menu_dismiss_click_started_at,
            Some(correlation)
        );
        // Do not let the menu-dismiss correlation hide a stale press regression.
        app.native_video_context_menu_dismiss_click_started_at = None;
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
