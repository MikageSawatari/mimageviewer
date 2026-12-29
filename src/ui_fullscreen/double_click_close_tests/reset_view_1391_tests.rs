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
        &canvas.ctx,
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
            let anchor = canvas.app.plane_view_anchor(idx);
            canvas.app.fs_canvas_drag = crate::plane_view::FsCanvasDrag::PlaneTilt {
                anchor,
                start: canvas_pos(),
                previous: canvas_pos(),
            };
            assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
            assert!(!canvas.app.fs_canvas_drag.is_plane_drag());
            let used =
                egui::Id::unique(("plane_drag_used", canvas.app.edit_request_owner_context()));
            assert_eq!(
                canvas.ctx.data(|data| data.get_temp::<u64>(used)),
                Some(canvas.ctx.cumulative_frame_nr())
            );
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
    canvas
        .app
        .fullscreen_navigator_interaction
        .set_flat(Some(FsNavigatorInteraction {
            geometry: FsNavigatorGeometryIntent::Center {
                page_idx: idx,
                source_uv: egui::pos2(0.2, 0.3),
            },
            gesture: FsNavigatorPointerGesture::Pan {
                start: canvas_pos(),
                start_pan: pan,
                screen_scale: 0.5,
            },
        }));
    assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
    assert!(canvas.app.fs_initial_placement_request.is_none());
    assert!(canvas.app.fs_automatic_initial_view.is_none());
    assert!(!canvas.app.fullscreen_navigator_interaction.is_active());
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
    canvas.app.analysis_pan_drag_start = Some((canvas_pos(), pan));
    assert!(canvas.app.reset_fs_view_for_input(&canvas.ctx, idx, false));
    assert_eq!((canvas.app.analysis_zoom, canvas.app.analysis_pan), after);
    assert!(canvas.app.analysis_pan_drag_start.is_none());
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

#[test]
fn reset_view_1391_held_primary_and_zoom_drags_cannot_restore_previous_values() {
    let _serial = crate::key_input::lock_test_input();
    let mut canvas = Canvas::new();
    let idx = canvas.app.fullscreen_idx.unwrap();
    let pos = canvas_pos();
    let pan = egui::vec2(30., 20.);
    for rotation in [false, true] {
        let modifiers = if rotation {
            egui::Modifiers::CTRL
        } else {
            egui::Modifiers::NONE
        };
        canvas.merge(vec![
            egui::Event::PointerMoved(pos),
            button(pos, true, modifiers),
        ]);
        canvas.app.fs_zoom = 2.;
        canvas.app.fs_pan = pan;
        if rotation {
            canvas.app.fs_free_rotation = 0.3;
            canvas
                .app
                .fs_canvas_drag
                .set_rotation_start(Some((pos, 0.3)));
        } else {
            canvas.app.fs_canvas_drag.set_pan_start(Some((pos, pan)));
        }
        canvas.merge_using(vec![], true, None, |app, ui| {
            assert!(app.reset_fs_view_for_input(ui.ctx(), idx, false));
            assert!(app.fs_canvas_drag.pan_start().is_none());
            assert!(app.fs_canvas_drag.rotation_start().is_none());
            (false, false)
        });
        assert!(canvas.app.fs_primary_suppression.is_active());
        canvas.merge(vec![egui::Event::PointerMoved(pos + egui::vec2(85., 50.))]);
        assert_eq!(transform(&canvas.app), (1., egui::Vec2::ZERO, 0.));
        canvas.merge(vec![button(pos + egui::vec2(85., 50.), false, modifiers)]);
        canvas.time += 1.;
    }
    for input in [ZoomDragInput::Middle, ZoomDragInput::Scrub] {
        canvas.app.fs_zoom = 2.;
        canvas.app.fs_pan = pan;
        canvas.app.fs_middle_zoom_drag = Some(MiddleZoomDrag {
            input,
            surface: ZoomDragSurface::Viewer,
            owner: FsZoomOwner::Image,
            phase: ZoomDragPhase::Dragging,
            pivot: pos,
            start_zoom: 2.,
            start_pan: pan,
            rect_center: viewport().center(),
        });
        canvas.merge_using(vec![], true, None, |app, ui| {
            assert!(app.reset_fs_view_for_input(ui.ctx(), idx, false));
            assert_eq!(
                app.fs_middle_zoom_drag.as_ref().unwrap().phase,
                ZoomDragPhase::AwaitRelease
            );
            app.handle_drag_zoom(
                ui.ctx(),
                input,
                ZoomDragSurface::Viewer,
                FsZoomOwner::Image,
                viewport().center(),
                true,
                true,
                false,
                true,
                false,
                Some(pos + egui::vec2(100., -100.)),
            );
            assert_eq!(transform(app), (1., egui::Vec2::ZERO, 0.));
            assert!(app.fs_middle_zoom_drag.is_some());
            app.handle_drag_zoom(
                ui.ctx(),
                input,
                ZoomDragSurface::Viewer,
                FsZoomOwner::Image,
                viewport().center(),
                true,
                true,
                false,
                false,
                true,
                Some(pos),
            );
            assert!(app.fs_middle_zoom_drag.is_none());
            (false, false)
        });
    }
}
