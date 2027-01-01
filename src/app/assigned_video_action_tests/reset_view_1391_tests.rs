use super::*;
use crate::fs_exclusive_view::FsExclusiveView;
use crate::video::zoom_view::{VideoZoomSourceGeometry, VideoZoomState};

#[test]
fn reset_view_1391_native_key_assignment_zoom_panorama_and_hidden_cursor() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(KeyAction::FsResetView);
    let source = VideoZoomSourceGeometry::new(
        1920,
        1080,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
    );
    let mut zoom = VideoZoomState::new();
    assert!(zoom.apply_wheel(480., [160., 100.], [640., 480.], source));
    assert_ne!(zoom, VideoZoomState::default());
    app.video_zoom_state = Some(zoom);
    app.reset_native_video_zoom(&ctx, 0);
    let after = app.video_zoom_state;
    assert_eq!(after, Some(VideoZoomState::default()));
    for assigned in [false, true] {
        app.video_zoom_state = Some(zoom);
        app.cursor_hide_reason = Some(crate::ui_fullscreen::FsCursorHide::Idle);
        let activity = app.cursor_last_activity;
        if assigned {
            assert!(matches!(
                app.run_assigned_native_video_action(
                    &ctx,
                    press(KeyAction::FsResetView, true),
                    RingScriptPhase::BeforeRender,
                ),
                AssignedOutcome::Rejected(_)
            ));
            assert_eq!(app.video_zoom_state, Some(zoom));
            assert!(matches!(
                app.run_assigned_native_video_action(
                    &ctx,
                    press(KeyAction::FsResetView, false),
                    RingScriptPhase::BeforeRender,
                ),
                AssignedOutcome::Executed { .. }
            ));
        } else {
            app.dispatch_native_video_key_event(&ctx, 0, native_key(true));
            assert_eq!(app.video_zoom_state, Some(zoom));
            assert_eq!(
                app.dispatch_native_video_key_event(&ctx, 0, native_key(false)),
                NativeVideoKeyOutcome::Action(KeyAction::FsResetView)
            );
        }
        assert_eq!(app.video_zoom_state, after);
        assert!(app.cursor_hidden());
        assert_eq!(app.cursor_last_activity, activity);
    }

    app.video_zoom_state = None;
    app.fs_zoom = 3.;
    app.fs_pan = egui::vec2(20., 30.);
    app.dispatch_native_video_key_event(&ctx, 0, native_key(false));
    assert!(app.video_zoom_state.is_none());
    assert_eq!((app.fs_zoom, app.fs_pan), (3., egui::vec2(20., 30.)));

    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) else {
        panic!("video fixture");
    };
    player.set_panorama_metadata_for_test(
        2000,
        1000,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
        None,
        crate::video::spherical_metadata::VideoStereoLayout::Mono,
    );
    let mut pano = crate::panorama::PanoramaState::new(
        0.2,
        -0.1,
        crate::panorama::PanoProjection::Perspective,
    );
    pano.cycle_projection();
    pano.yaw = 1.2;
    pano.pitch = 0.4;
    pano.fov_y = 0.5;
    app.set_fs_exclusive_view(FsExclusiveView::Panorama(pano.clone()), "reset_test");
    assert!(app.native_video_panorama_input_active(0));
    app.reset_native_video_panorama(&ctx, 0);
    let after = app.panorama_state().unwrap().clone();
    for assigned in [false, true] {
        *app.panorama_state_mut().unwrap() = pano.clone();
        if assigned {
            app.run_assigned_native_video_action(
                &ctx,
                press(KeyAction::FsResetView, false),
                RingScriptPhase::BeforeRender,
            );
        } else {
            app.dispatch_native_video_key_event(&ctx, 0, native_key(false));
        }
        let actual = app.panorama_state().unwrap();
        assert_eq!(
            (actual.yaw, actual.pitch, actual.fov_y),
            (after.yaw, after.pitch, after.fov_y)
        );
        assert_eq!(actual.projection, pano.projection);
        assert!(app.cursor_hidden());
    }

    *app.panorama_state_mut().unwrap() = pano.clone();
    app.fs_context_menu_idx = Some(0);
    app.dispatch_native_video_key_event(&ctx, 0, native_key(false));
    assert_eq!(app.panorama_state().unwrap().yaw, after.yaw);
    *app.panorama_state_mut().unwrap() = pano.clone();
    assert!(matches!(
        app.run_assigned_native_video_action(
            &ctx,
            press(KeyAction::FsResetView, false),
            RingScriptPhase::BeforeRender,
        ),
        AssignedOutcome::Executed { .. }
    ));
    assert_eq!(app.panorama_state().unwrap().yaw, after.yaw);
    app.fs_context_menu_idx = None;
    *app.panorama_state_mut().unwrap() = pano.clone();
    app.video_audio_mode = Some(0);
    app.run_assigned_native_video_action(
        &ctx,
        press(KeyAction::FsResetView, false),
        RingScriptPhase::BeforeRender,
    );
    assert_eq!(app.panorama_state().unwrap().yaw, pano.yaw);
}

#[test]
fn reset_view_1391_native_normalize_modal_blocks_until_provisional_gain() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(KeyAction::FsResetView);
    let player = app.fs_video_player(0).unwrap();
    let path = player.path().clone();
    let stream_index = player.applied_audio_stream_index().unwrap();
    app.playback_preparation = Some(prep::PlaybackPreparation {
        owner_context_id: app.projected_viewer_context_id_for_test(),
        fs_idx: 0,
        file_path: path,
        stream_index,
        resume_owed: false,
        step: prep::PreparationStep::Normalize(prep::NormalizeScan {
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            progress: std::sync::Arc::new(
                crate::video::normalize_scanner::NormalizeScanProgress::default(),
            ),
            rx: std::sync::mpsc::channel().1,
            target_lufs_milli: -14_000,
            provisional_result: None,
            _join: Some(std::thread::spawn(|| {})),
        }),
    });
    let source = VideoZoomSourceGeometry::new(
        1920,
        1080,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
    );
    let mut zoom = VideoZoomState::new();
    assert!(zoom.apply_wheel(480., [160., 100.], [640., 480.], source));
    assert_ne!(zoom, VideoZoomState::default());
    for provisional_applied in [false, true] {
        app.playback_preparation
            .as_mut()
            .unwrap()
            .normalize_mut()
            .unwrap()
            .provisional_result = (provisional_applied).then(prep::test_provisional_result);
        assert_eq!(app.preparation_blocks_input(0), !provisional_applied);
        let expected = Some(if provisional_applied {
            VideoZoomState::default()
        } else {
            zoom
        });

        app.video_zoom_state = Some(zoom);
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, 0, native_key(false)),
            if provisional_applied {
                NativeVideoKeyOutcome::Action(KeyAction::FsResetView)
            } else {
                NativeVideoKeyOutcome::Blocked(NativeVideoKeyBlockReason::NormalizeModal)
            }
        );
        assert_eq!(app.video_zoom_state, expected);

        app.video_zoom_state = Some(zoom);
        let outcome = app.run_assigned_native_video_action(
            &ctx,
            press(KeyAction::FsResetView, false),
            RingScriptPhase::BeforeRender,
        );
        if provisional_applied {
            assert!(matches!(outcome, AssignedOutcome::Executed { .. }));
        } else {
            assert!(matches!(
                outcome,
                AssignedOutcome::Rejected("normalize modal")
            ));
        }
        assert_eq!(app.video_zoom_state, expected);
    }
}

#[test]
fn reset_view_1391_native_text_and_modal_owners_reject() {
    use crate::video::native_presenter::NativeOverlayInputRouting;
    use crate::video::native_window::NativeVideoWindowEvent;

    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(KeyAction::FsResetView);
    let source = VideoZoomSourceGeometry::new(
        1920,
        1080,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
    );
    let mut zoom = VideoZoomState::new();
    assert!(zoom.apply_wheel(480., [160., 100.], [640., 480.], source));
    app.video_zoom_state = Some(zoom);
    if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
        player.install_native_ui_probe_for_test();
    }
    for (text, modal) in [(true, false), (false, true)] {
        let routing = NativeOverlayInputRouting {
            text_input_active: text,
            modal_dialog_active: modal,
            ..Default::default()
        };
        // The native presenter rejects these events before the App key dispatcher.
        assert!(!routing.should_forward_to_ui(&NativeVideoWindowEvent::KeyDown(native_key(false))));
        if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
            player.set_native_overlay_input_routing_for_test(routing);
        }
        assert!(matches!(
            app.run_assigned_native_video_action(
                &ctx,
                press(KeyAction::FsResetView, false),
                RingScriptPhase::BeforeRender,
            ),
            AssignedOutcome::Rejected("native input owner")
        ));
        assert_eq!(app.video_zoom_state, Some(zoom));
    }
}

#[test]
fn reset_view_1391_native_drag_continues_from_reset_pose() {
    use crate::video::native_window::{NativeVideoMouseEvent, NativeVideoWindowEvent};
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(KeyAction::FsResetView);
    let region = egui::vec2(640., 480.);
    let start = egui::pos2(400., 200.);
    let next = egui::pos2(460., 230.);
    let delta = next - start;
    let movement = NativeVideoWindowEvent::MouseMove(NativeVideoMouseEvent {
        x: next.x as i32,
        y: next.y as i32,
        shift: false,
        ctrl: false,
    });
    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) else {
        panic!("video fixture")
    };
    player.set_panorama_metadata_for_test(
        1920,
        1080,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
        None,
        crate::video::spherical_metadata::VideoStereoLayout::Mono,
    );
    let source = VideoZoomSourceGeometry::new(
        1920,
        1080,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
    );
    let mut zoom = VideoZoomState::new();
    assert!(zoom.apply_wheel(480., [150., 120.], [region.x, region.y], source));
    app.video_zoom_state = Some(zoom);
    app.native_video_pointer_down = Some(NativeVideoPointerDown::ZoomPan {
        fs_idx: 0,
        last_position_points: start,
        region_size_points: region,
        pixels_per_point: 1.,
    });
    app.dispatch_native_video_key_event(&ctx, 0, native_key(false));
    assert_eq!(app.video_zoom_state, Some(VideoZoomState::default()));
    let mut expected = VideoZoomState::default();
    expected.apply_drag([delta.x, delta.y], [region.x, region.y], source);
    app.handle_native_video_window_event(&ctx, 0, movement.clone());
    assert_eq!(app.video_zoom_state, Some(expected));
    assert!(
        matches!(app.native_video_pointer_down, Some(NativeVideoPointerDown::ZoomPan { last_position_points, .. }) if last_position_points == next)
    );

    app.video_zoom_state = None;
    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) else {
        panic!("video fixture")
    };
    player.set_panorama_metadata_for_test(
        2000,
        1000,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
        None,
        crate::video::spherical_metadata::VideoStereoLayout::Mono,
    );
    let mut pano = crate::panorama::PanoramaState::new(
        0.2,
        -0.1,
        crate::panorama::PanoProjection::Perspective,
    );
    pano.yaw = 1.2;
    pano.pitch = 0.4;
    pano.fov_y = 0.5;
    app.set_fs_exclusive_view(FsExclusiveView::Panorama(pano.clone()), "reset_test");
    app.native_video_pointer_down = Some(NativeVideoPointerDown::PanoramaDrag {
        fs_idx: 0,
        last_position_points: start,
        viewport_height_points: region.y,
        pixels_per_point: 1.,
    });
    app.run_assigned_native_video_action(
        &ctx,
        press(KeyAction::FsResetView, false),
        RingScriptPhase::BeforeRender,
    );
    pano.reset();
    assert!(pano.apply_drag_delta(delta, region.y));
    app.handle_native_video_window_event(&ctx, 0, movement);
    let actual = app.panorama_state().unwrap();
    assert_eq!(
        (actual.yaw, actual.pitch, actual.fov_y),
        (pano.yaw, pano.pitch, pano.fov_y)
    );
    assert!(
        matches!(app.native_video_pointer_down, Some(NativeVideoPointerDown::PanoramaDrag { last_position_points, .. }) if last_position_points == next)
    );
}

#[test]
fn reset_view_1391_native_existing_frame_step_wins_shared_key() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = public_ready(KeyAction::FsResetView, false);
    app.keymap = crate::keymap::Keymap::from_ini_str(
        "[FsCommon]\nFsResetView = F16\n[FsVideo]\nVideoFrameStepBack = F16\n",
    );
    let source = VideoZoomSourceGeometry::new(
        1920,
        1080,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
    );
    let mut zoom = VideoZoomState::new();
    assert!(zoom.apply_wheel(480., [160., 100.], [640., 480.], source));
    app.video_zoom_state = Some(zoom);
    let moves = crate::video::frame_jump_player_tests::capture_frame_moves(|| {
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, 0, native_key(false)),
            NativeVideoKeyOutcome::Action(KeyAction::VideoFrameStepBack)
        );
    });
    assert_eq!(moves, vec![(-1, 1)]);
    assert_eq!(app.video_zoom_state, Some(zoom));
}

#[test]
fn reset_view_1391_native_middle_ring_and_gesture_release_reset() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    crate::key_input::install_operation_input_plugin(&ctx);
    let mut app = public_ready(KeyAction::FsResetView, false);
    let source = VideoZoomSourceGeometry::new(
        1920,
        1080,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
    );
    let mut zoom = VideoZoomState::new();
    assert!(zoom.apply_wheel(480., [160., 100.], [640., 480.], source));
    for route in [5, 6, 7] {
        app.video_zoom_state = Some(zoom);
        assert!(public_pass(&mut app, &ctx, route, false).is_empty());
        assert_eq!(
            app.video_zoom_state,
            Some(VideoZoomState::default()),
            "route {route}"
        );
    }
}

#[cfg(all(test, windows))]
use crate::app::playback_preparation as prep;
