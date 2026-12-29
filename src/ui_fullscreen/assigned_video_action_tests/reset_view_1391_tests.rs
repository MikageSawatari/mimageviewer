use super::*;
use crate::fs_exclusive_view::FsExclusiveView;

#[test]
fn reset_view_1391_egui_video_keys_assignments_repeat_and_music_gate() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = public_fixture(&ctx, KeyAction::FsResetView, 0);
    let pan = egui::vec2(20., 30.);
    app.fs_zoom = 2.;
    app.fs_pan = pan;
    app.apply_fs_canvas_click(
        &ctx,
        FsCanvasClickAction::ResetTransform,
        &mut FsPageNavRequest::default(),
        &mut None,
        None,
    );
    let after = (app.fs_zoom, app.fs_pan);
    for route in [0, 1] {
        app.fs_zoom = 2.;
        app.fs_pan = pan;
        if route == 0 {
            public_frame(&mut app, &ctx, vec![key_event(true)]);
            assert_eq!((app.fs_zoom, app.fs_pan), (2., pan));
            public_frame(&mut app, &ctx, vec![key_event(false)]);
        } else {
            crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
                assert!(matches!(
                    app.run_assigned_action(
                        ctx,
                        press(KeyAction::FsResetView, false),
                        RingScriptPhase::DrawOwned
                    ),
                    AssignedOutcome::Fullscreen { .. }
                ));
            })
            .drop_without_applying_deltas();
        }
        assert_eq!((app.fs_zoom, app.fs_pan), after);
    }
    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&1) else {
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
    assert!(app.is_panorama_mode_active(1));
    app.handle_panorama_drag_if_active(
        &ctx,
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 400.)),
        false,
        egui::Vec2::ZERO,
        true,
    );
    let after = app.panorama_state().unwrap().clone();
    for route in [0, 1] {
        *app.panorama_state_mut().unwrap() = pano.clone();
        if route == 0 {
            public_frame(&mut app, &ctx, vec![key_event(false)]);
        } else {
            crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
                app.run_assigned_action(
                    ctx,
                    press(KeyAction::FsResetView, false),
                    RingScriptPhase::DrawOwned,
                );
            })
            .drop_without_applying_deltas();
        }
        let actual = app.panorama_state().unwrap();
        assert_eq!(
            (actual.yaw, actual.pitch, actual.fov_y),
            (after.yaw, after.pitch, after.fov_y)
        );
        assert_eq!(actual.projection, pano.projection);
    }
    *app.panorama_state_mut().unwrap() = pano.clone();
    app.fs_context_menu_idx = Some(1);
    crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
        assert!(matches!(
            app.run_assigned_action(
                ctx,
                press(KeyAction::FsResetView, false),
                RingScriptPhase::DrawOwned
            ),
            AssignedOutcome::Rejected(_)
        ));
    })
    .drop_without_applying_deltas();
    assert_eq!(app.panorama_state().unwrap().yaw, pano.yaw);
    app.fs_context_menu_idx = None;
    // Exercise the music admission before the visual state could be changed.
    app.video_audio_mode = Some(1);
    assert!(!app.assigned_egui_video_owner_allowed(&ctx, 1, KeyAction::FsResetView, false));
    assert!(!app.reset_fs_view_for_input(&ctx, 1, false));
    assert_eq!(app.panorama_state().unwrap().yaw, pano.yaw);
}
