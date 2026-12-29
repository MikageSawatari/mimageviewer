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
    assert_eq!(app.panorama_state().unwrap().yaw, pano.yaw);
    app.fs_context_menu_idx = None;
    app.video_audio_mode = Some(0);
    app.run_assigned_native_video_action(
        &ctx,
        press(KeyAction::FsResetView, false),
        RingScriptPhase::BeforeRender,
    );
    assert_eq!(app.panorama_state().unwrap().yaw, pano.yaw);
}
