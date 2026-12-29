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
        FsCanvasClickAction::ResetTransform,
        &mut FsPageNavRequest::default(),
        &mut None,
        None,
    );
    let after = (app.fs_zoom, app.fs_pan);
    // egui derives repeat from its held-key state, not the raw event flag.
    public_frame(&mut app, &ctx, vec![key_event(false)]);
    let key_pair = || {
        let mut release = key_event(false);
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        vec![key_event(false), release]
    };
    for route in [0, 1] {
        app.fs_zoom = 2.;
        app.fs_pan = pan;
        if route == 0 {
            public_frame(&mut app, &ctx, vec![key_event(true)]);
            assert_eq!((app.fs_zoom, app.fs_pan), (2., pan));
            public_frame(&mut app, &ctx, vec![key_pair()[1].clone()]);
            public_frame(&mut app, &ctx, key_pair());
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
            public_frame(&mut app, &ctx, key_pair());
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

#[test]
fn reset_view_1391_egui_video_menus_keep_key_unconsumed_and_reject_assignment() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = public_fixture(&ctx, KeyAction::FsResetView, 0);
    for menu in 0..6 {
        app.fs_zoom = 2.;
        let mut release = key_event(false);
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        crate::test_ui::run_1212_pass(&ctx, public_raw(vec![key_event(false), release]), |ctx| {
            match menu {
                0 => app.fs_context_menu_idx = Some(1),
                1 => app.fit_popup_open = true,
                2 => app.spread_popup_open = true,
                3 => app.panorama_projection_popup_open = true,
                4 => egui::Popup::open_id(ctx, fs_rotation_popup_id()),
                _ => egui::Popup::open_id(
                    ctx,
                    egui::Id::unique(FULLSCREEN_STILL_SEEK_STRIP_BUTTON_ID).with("popup"),
                ),
            }
            app.handle_fs_key_input(ctx, 1, false);
            assert!(
                ctx.input(|input| input.events.iter().any(|event| matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::F16,
                        pressed: true,
                        ..
                    }
                ))),
                "menu {menu}"
            );
            assert_eq!(app.fs_zoom, 2.);
            assert!(matches!(
                app.run_assigned_action(
                    ctx,
                    press(KeyAction::FsResetView, false),
                    RingScriptPhase::DrawOwned
                ),
                AssignedOutcome::Rejected(_)
            ));
            assert_eq!(app.fs_zoom, 2.);
            app.fs_context_menu_idx = None;
            app.fit_popup_open = false;
            app.spread_popup_open = false;
            app.panorama_projection_popup_open = false;
            egui::Popup::close_all(ctx);
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn reset_view_1391_egui_video_drag_rejects_key_and_assignment_until_release() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let action = KeyAction::FsResetView;
    let mut app = public_fixture(&ctx, action, 0);
    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
    app.native_video_in_window_active = false;
    app.fs_focus_regained_at = None;
    app.settings.fullscreen_bound_drag_pan = false;
    assert!(!app.native_video_assigned_surface(1));
    assert!(!app.is_panorama_mode_active(1));
    let target = app.fullscreen_viewport_id();
    assert_eq!(app.fs_page_scroll_destination_viewport(), target);

    let key_pair = || {
        let mut release = key_event(false);
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        vec![key_event(false), release]
    };
    let start = egui::pos2(300., 180.);
    let end = start + egui::vec2(60., 25.);
    let later = end + egui::vec2(35., 20.);
    let button = |pressed, pos| public_pointer(egui::PointerButton::Primary, pressed, pos);
    let frame = |app: &mut App,
                 events: Vec<egui::Event>,
                 key_accepted: Option<bool>,
                 assigned_accepted: Option<bool>| {
        let mut raw = public_raw(events);
        raw.viewport_id = target;
        raw.viewports.insert(
            target,
            egui::ViewportInfo {
                parent: Some(egui::ViewportId::ROOT),
                focused: Some(true),
                inner_rect: raw.screen_rect,
                ..Default::default()
            },
        );
        crate::test_ui::run_1212_ui(&ctx, raw, |ui| {
            let ctx = ui.ctx().clone();
            let key_action = app.handle_fs_key_input(&ctx, 1, false);
            assert!(!key_action.navigation_already_accepted());
            if let Some(accepted) = key_accepted {
                let unconsumed = ctx.input(|input| {
                    input.events.iter().any(|event| {
                        matches!(
                            event,
                            egui::Event::Key {
                                key: egui::Key::F16,
                                pressed: true,
                                ..
                            }
                        )
                    })
                });
                assert_eq!(unconsumed, !accepted);
            }
            if let Some(accepted) = assigned_accepted {
                let result =
                    app.run_assigned_action(&ctx, press(action, false), RingScriptPhase::DrawOwned);
                assert_eq!(
                    matches!(result, AssignedOutcome::Fullscreen { .. }),
                    accepted
                );
                if !accepted {
                    assert!(matches!(result, AssignedOutcome::Rejected(_)));
                }
            }
            let (result, _) = wheel_frame_tests::actual_merge(app, ui, false);
            assert!(!result.close && result.page_nav.is_none());
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    };

    for assigned_after_release in [false, true] {
        app.fs_zoom = 2.;
        app.fs_pan = egui::Vec2::ZERO;
        frame(&mut app, vec![egui::Event::PointerMoved(start)], None, None);
        frame(&mut app, vec![button(true, start)], None, None);
        frame(&mut app, vec![egui::Event::PointerMoved(end)], None, None);
        let before = (app.fs_zoom, app.fs_pan);
        assert!(app.fs_canvas_drag.pan_start().is_some());
        assert_ne!(before.1, egui::Vec2::ZERO);

        frame(&mut app, key_pair(), Some(false), Some(false));
        assert_eq!((app.fs_zoom, app.fs_pan), before);
        frame(&mut app, vec![egui::Event::PointerMoved(later)], None, None);
        let dragged = (app.fs_zoom, app.fs_pan);
        assert_ne!(dragged.1, before.1);
        assert_eq!(dragged.0, before.0);
        assert!(app.fs_canvas_drag.pan_start().is_some());

        let mut release = vec![button(false, later)];
        release.extend(key_pair());
        frame(&mut app, release, Some(false), Some(false));
        assert_eq!((app.fs_zoom, app.fs_pan), dragged);
        assert!(app.fs_canvas_drag.pan_start().is_none());

        if assigned_after_release {
            frame(&mut app, vec![], None, Some(true));
        } else {
            frame(&mut app, key_pair(), Some(true), None);
        }
        assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO));
    }
}
