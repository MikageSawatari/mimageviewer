use super::*;
use crate::fs_exclusive_view::FsExclusiveView;
use crate::plane_view::{PlaneTilt, PlaneViewPose, PlaneViewState};

fn transform(app: &App) -> (f32, egui::Vec2, f32) {
    (app.fs_zoom, app.fs_pan, app.fs_free_rotation)
}

fn set_transform(app: &mut App, value: (f32, egui::Vec2, f32)) {
    (app.fs_zoom, app.fs_pan, app.fs_free_rotation) = value;
}

fn double_click_reset(canvas: &mut Canvas, continuous: bool) {
    canvas.time += 1.0;
    assert_eq!(
        canvas.plan(
            double_click(canvas_pos()),
            Options {
                continuous,
                ..Default::default()
            }
        ),
        Outcome::Reset
    );
    assert!(!canvas.app.apply_fs_canvas_click(
        FsCanvasClickAction::ResetTransform,
        &mut FsPageNavRequest::default(),
        &mut None,
        None,
    ));
}

#[test]
fn reset_view_1391_flat_spread_continuous_depth_and_plane_match_double_click() {
    let _serial = crate::key_input::lock_test_input();
    let mut canvas = Canvas::new();
    let idx = canvas.app.fullscreen_idx.unwrap();
    canvas.app.settings.fullscreen_fit_mode = FullscreenFitMode::Width;
    canvas
        .app
        .rotation_cache
        .insert(idx, crate::rotation_db::Rotation::Cw90);
    let pan = egui::vec2(20., -30.);
    let cases = [
        (1., pan, 0.),
        (2., egui::Vec2::ZERO, 0.),
        (1., egui::Vec2::ZERO, 0.3),
        (2., pan, 0.3),
    ];
    for mode in [SpreadMode::Single, SpreadMode::Ltr] {
        canvas.app.spread_mode = mode;
        for value in cases {
            set_transform(&mut canvas.app, value);
            double_click_reset(&mut canvas, false);
            let after = transform(&canvas.app);
            set_transform(&mut canvas.app, value);
            assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
            assert_eq!(transform(&canvas.app), after);
            assert_eq!(after, (1., egui::Vec2::ZERO, 0.));
        }
    }

    canvas.app.spread_mode = SpreadMode::Single;
    canvas.app.reading_flow = ReadingFlow::Vertical;
    canvas.app.fs_vertical_scroll = 420.;
    set_transform(&mut canvas.app, (2., pan, 0.));
    double_click_reset(&mut canvas, true);
    let after = transform(&canvas.app);
    assert_eq!(canvas.app.fs_vertical_scroll, 420.);
    set_transform(&mut canvas.app, (2., pan, 0.));
    assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
    assert_eq!(transform(&canvas.app), after);
    assert_eq!(canvas.app.fs_vertical_scroll, 420.);
    canvas.app.reading_flow = ReadingFlow::Paged;

    canvas.app.fs_exclusive_view = FsExclusiveView::Depth(Box::new(
        crate::depth_parallax::DepthViewState::new(canvas.app.edit_request_owner_context()),
    ));
    set_transform(&mut canvas.app, cases[3]);
    double_click_reset(&mut canvas, false);
    let after = transform(&canvas.app);
    assert!(canvas.app.fs_exclusive_view.is_depth());
    set_transform(&mut canvas.app, cases[3]);
    assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
    assert_eq!(transform(&canvas.app), after);
    assert!(canvas.app.fs_exclusive_view.is_depth());
    canvas
        .app
        .set_fs_exclusive_view(FsExclusiveView::None, "reset_test");

    for assigned in [false, true] {
        let mut plane = PlaneViewState::new(PlaneViewPose {
            anchor: canvas.app.plane_view_anchor(idx),
            strength: 0.5,
            lens_center: egui::vec2(0.2, 0.3),
        });
        plane.tilt = PlaneTilt::from_rotation_vector([0.2, 0.1, 0.]);
        canvas
            .app
            .set_fs_exclusive_view(FsExclusiveView::PlaneView(plane), "reset_test");
        set_transform(&mut canvas.app, (1., egui::Vec2::ZERO, 0.));
        if assigned {
            assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
        } else {
            double_click_reset(&mut canvas, false);
        }
        assert!(!canvas.app.fs_exclusive_view.is_plane_view());
        assert_eq!(transform(&canvas.app), (1., egui::Vec2::ZERO, 0.));
    }
    assert_eq!(
        canvas.app.settings.fullscreen_fit_mode,
        FullscreenFitMode::Width
    );
    assert_eq!(
        canvas.app.get_rotation(idx),
        crate::rotation_db::Rotation::Cw90
    );
}

#[test]
fn reset_view_1391_analysis_panorama_and_automatic_placement() {
    let _serial = crate::key_input::lock_test_input();
    let mut canvas = Canvas::new();
    let idx = canvas.app.fullscreen_idx.unwrap();
    let pan = egui::vec2(30., -40.);
    canvas.app.fs_pan = pan;
    canvas.app.record_fs_automatic_initial_view(pan);
    assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
    assert_eq!(canvas.app.fs_pan, pan);
    assert!(canvas.app.fs_automatic_initial_view.is_some());
    canvas
        .app
        .request_fs_initial_placement_with_kind(idx, FsInitialPlacementKind::LandingStart);
    canvas.app.fs_zoom = 2.;
    assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
    assert!(canvas.app.fs_initial_placement_request.is_none());
    assert!(canvas.app.fs_automatic_initial_view.is_none());
    canvas.app.fs_pan = pan;

    canvas.app.analysis_mode = true;
    canvas.app.analysis_zoom = 2.;
    canvas.app.analysis_pan = pan;
    canvas.merge(vec![egui::Event::PointerMoved(canvas_pos())]);
    canvas.time += 1.0;
    assert_eq!(canvas.merge(double_click(canvas_pos())), (false, false));
    let after = (canvas.app.analysis_zoom, canvas.app.analysis_pan);
    assert_eq!(after, (1., egui::Vec2::ZERO));
    canvas.app.analysis_zoom = 2.;
    canvas.app.analysis_pan = pan;
    assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
    assert_eq!((canvas.app.analysis_zoom, canvas.app.analysis_pan), after);
    assert_eq!(canvas.app.fs_pan, pan);
    canvas.app.analysis_mode = false;

    let Some(FsCacheEntry::Static { source_dims, .. }) = canvas.app.fs_cache.get_mut(&idx) else {
        panic!("missing image fixture");
    };
    *source_dims = Some([2000, 1000]);
    let mut pano =
        crate::panorama::PanoramaState::new(0.2, 0.1, crate::panorama::PanoProjection::Perspective);
    pano.cycle_projection();
    pano.yaw = 0.8;
    pano.pitch = -0.4;
    pano.fov_y = 0.6;
    canvas
        .app
        .set_fs_exclusive_view(FsExclusiveView::Panorama(pano.clone()), "reset_test");
    assert!(canvas.app.is_panorama_mode_active(idx));
    assert!(canvas.app.handle_panorama_drag_if_active(
        &canvas.ctx,
        viewport(),
        false,
        egui::Vec2::ZERO,
        true,
    ));
    let after = canvas.app.panorama_state().unwrap().clone();
    *canvas.app.panorama_state_mut().unwrap() = pano.clone();
    assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
    let actual = canvas.app.panorama_state().unwrap();
    assert_eq!(
        (actual.yaw, actual.pitch, actual.fov_y),
        (after.yaw, after.pitch, after.fov_y)
    );
    assert_eq!(actual.projection, pano.projection);
}

#[cfg(windows)]
#[test]
fn reset_view_1391_held_primary_and_zoom_drags_reject_until_next_frame() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let mut canvas = super::suppression_906_tests::page_canvas();
    canvas.app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
    canvas.app.native_video_in_window_active = true;
    canvas.app.settings.fullscreen_bound_drag_pan = false;
    crate::key_input::install_operation_input_plugin(&canvas.ctx);
    canvas.app.keymap = crate::keymap::Keymap::from_ini_str(
        "[FsCommon]\nFsResetView.1 = F16\nFsResetView.2 = Ctrl+F16\n[FsImage]\nFsScrubZoomHold = Ctrl+Tab\n",
    );
    let pos = canvas_pos();
    let end = pos + egui::vec2(75., -45.);
    let later = end + egui::vec2(35., -25.);
    for mode in 0..5 {
        canvas.app.analysis_mode = mode == 4;
        canvas.app.analysis_zoom = 2.;
        canvas.app.analysis_pan = egui::Vec2::ZERO;
        canvas.app.fs_zoom = 2.;
        canvas.app.fs_pan = egui::Vec2::ZERO;
        canvas.app.fs_free_rotation = 0.;
        let ctrl = mode == 1 || mode == 3;
        let modifiers = if ctrl {
            egui::Modifiers::CTRL
        } else {
            egui::Modifiers::NONE
        };
        if mode == 3 {
            crate::key_input::arm_test_synthetic_input(0xE1391, egui::ViewportId::ROOT);
            super::suppression_906_tests::scrub_key(true);
        }
        let button_kind = if mode == 2 {
            egui::PointerButton::Middle
        } else {
            egui::PointerButton::Primary
        };
        let edge = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: button_kind,
            pressed,
            modifiers,
        };
        let key = || {
            [true, false].map(|pressed| egui::Event::Key {
                key: egui::Key::F16,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            })
        };
        let run = |app: &mut App, ui: &mut egui::Ui| {
            let ctx = ui.ctx().clone();
            ctx.input_mut(|input| input.modifiers = modifiers);
            let idx = app.fullscreen_idx.unwrap();
            let action = app.handle_fs_key_input(&ctx, idx, false);
            let (result, _) = super::super::wheel_frame_tests::actual_merge(app, ui, false);
            if app.analysis_mode {
                app.draw_analysis_panel(
                    ui,
                    &ctx,
                    viewport(),
                    analysis_image_rect(viewport()),
                    None,
                    FsFrontPointerFrameInput::default(),
                );
            }
            (
                action.close || result.close,
                !action.page_nav.is_none() || !result.page_nav.is_none(),
            )
        };
        let visible = |app: &App| {
            if mode == 4 {
                (app.analysis_zoom, app.analysis_pan, 0.)
            } else {
                transform(app)
            }
        };
        canvas.merge_using(vec![egui::Event::PointerMoved(pos)], true, None, run);
        canvas.merge_using(vec![edge(pos, true)], true, None, run);
        canvas.merge_using(vec![egui::Event::PointerMoved(end)], true, None, run);
        let idx = canvas.app.fullscreen_idx.unwrap();
        assert!(
            canvas.app.fs_reset_view_drag_active(&canvas.ctx, idx),
            "mode {mode}"
        );
        let before = visible(&canvas.app);
        canvas.merge_using(key().into_iter().collect(), true, None, run);
        assert_eq!(visible(&canvas.app), before, "mode {mode}");
        assert!(canvas.app.fs_reset_view_drag_active(&canvas.ctx, idx));
        canvas.merge_using(vec![egui::Event::PointerMoved(later)], true, None, run);
        assert_ne!(
            visible(&canvas.app),
            before,
            "drag must continue: mode {mode}"
        );
        let before_release = visible(&canvas.app);
        canvas.merge_using(
            std::iter::once(edge(later, false)).chain(key()).collect(),
            true,
            None,
            run,
        );
        assert_eq!(
            visible(&canvas.app),
            before_release,
            "release pass must retain the completed drag: mode {mode}"
        );
        canvas.merge_using(key().into_iter().collect(), true, None, run);
        assert_eq!(
            visible(&canvas.app),
            (1., egui::Vec2::ZERO, 0.),
            "mode {mode}"
        );

        if mode == 3 {
            super::suppression_906_tests::scrub_key(false);
            crate::key_input::clear_test_synthetic_input();
        }
        // A normal backing stream can be used again after the reset.
        canvas.app.analysis_mode = false;
        canvas.app.fs_zoom = 1.;
        canvas.app.fs_pan = egui::Vec2::ZERO;
        canvas.time += 1.;
        // egui keeps the modifiers written above until it is told that they changed.
        canvas.merge(vec![
            egui::Event::ModifiersChanged(egui::Modifiers::NONE),
            egui::Event::PointerMoved(pos),
        ]);
        assert_eq!(
            canvas.merge(click(pos, egui::Modifiers::NONE)),
            (false, true)
        );
        canvas.merge(vec![button(pos, true, egui::Modifiers::NONE)]);
        canvas.merge(vec![egui::Event::PointerMoved(end)]);
        assert_ne!(canvas.app.fs_pan, egui::Vec2::ZERO, "mode {mode}");
        canvas.merge(vec![button(end, false, egui::Modifiers::NONE)]);
        canvas.time += 1.;
    }
}
