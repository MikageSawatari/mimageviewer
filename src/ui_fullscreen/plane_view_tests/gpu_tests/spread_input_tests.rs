//! Spread identity, eligibility and atomic two-slot material adoption.
use super::*;

pub(super) fn register_page(app: &mut App, viewer: &RootDepthViewer, page: usize) {
    let material = app
        .ensure_final_composite_material(&viewer.ctx, page)
        .unwrap();
    let pixels = app
        .ensure_final_composite_pixels(&viewer.ctx, page)
        .unwrap();
    let render = app.wgpu_render_state.as_ref().unwrap();
    render.renderer.write().update_texture(
        &render.device,
        &render.queue,
        material.source_texture().id(),
        &egui::epaint::ImageDelta::full(
            (*pixels).clone(),
            crate::app::DISPLAY_IMAGE_TEXTURE_OPTIONS,
        ),
    );
}

pub(super) fn spread(app: &mut App, viewer: &mut RootDepthViewer) {
    app.items[1] = GridItem::Image("plane-spread-companion.jpg".into());
    crate::app::source_texture_test_support::seed(app, &viewer.ctx, 1);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    assert!(matches!(
        app.plane_view_anchor(0).unit,
        PlaneUnitIdentity::Spread(_)
    ));
    register_page(app, viewer, 1);
}

fn install_folder_pages(app: &mut App, folder: &std::path::Path, count: usize) {
    app.current_folder = Some(folder.to_path_buf());
    app.top_level_grid_view
        .replace_surface(crate::app::top_level_grid_view::TopLevelGridSurface::Folder);
    let items = (0..count)
        .map(|page| GridItem::Image(folder.join(format!("{page}.png"))))
        .collect();
    // Match production's lightweight item-replacement boundary (e.g. ZIP level
    // adoption): install/bump the identity first, then retire all old idx owners
    // and pending work together, before seeding the replacement page materials.
    app.install_new_items(items, vec![None; count]);
    app.invalidate_idx_state_and_queues();
    app.rebuild_visible_indices();
    app.details_order = (0..count).collect();
}

#[test]
fn plane_spread_anchor_uses_current_screen_order_and_retires_the_previous_unit() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    spread(&mut app, &mut viewer);
    viewer.frame(&mut app, vec![]);
    let before = app.plane_view_anchor(0);
    let PlaneUnitIdentity::Spread(slots) = before.unit else {
        panic!("double fixture")
    };
    assert_eq!(slots.map(|slot| slot.idx), [0, 1]);
    assert!(
        slots
            .iter()
            .all(|slot| slot.role == SpreadPageRole::Navigation)
    );
    app.set_fs_exclusive_view(
        FsExclusiveView::PlaneView(PlaneViewState::new(PlaneViewPose {
            anchor: before,
            strength: 0.25,
            lens_center: egui::Vec2::splat(0.5),
        })),
        "spread_anchor_fixture",
    );
    app.spread_mode = crate::settings::SpreadMode::Rtl;
    // The last displayed layout is deliberately left untouched. Identity must
    // reflect the current composition before the next pass paints the reversal.
    assert_eq!(app.fullscreen_page_layout.spread_pair(), Some((0, 1)));
    let after = app.plane_view_anchor(0);
    assert_eq!(after.unit, PlaneUnitIdentity::Spread([slots[1], slots[0]]));
    assert!(!app.plane_view_may_continue(0));
    assert!(!app.fs_exclusive_view.is_plane_view());
    app.spread_mode = crate::settings::SpreadMode::Single;
    assert!(matches!(
        app.plane_view_anchor(0).unit,
        PlaneUnitIdentity::Single { .. }
    ));
}

#[test]
fn plane_spread_entry_checks_the_companion_animation_state() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    spread(&mut app, &mut viewer);
    assert_eq!(app.plane_view_entry_allowed(0), Ok(()));
    let Some(FsCacheEntry::Static { animation, .. }) = app.fs_cache.get_mut(&1) else {
        panic!("seeded companion");
    };
    *animation = crate::fs_animation::StaticAnimationState::FirstFrameOnly(
        crate::canonical_image_loader::CanonicalAnimatedFormat::Gif,
    );
    assert_eq!(
        app.plane_view_entry_allowed(0),
        Err(PlaneViewEntryBlock::SpreadAnimation)
    );
}

#[test]
fn plane_spread_material_registration_wait_retains_the_entire_previous_pair() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    spread(&mut app, &mut viewer);
    let anchor = app.plane_view_anchor(0);
    app.set_fs_exclusive_view(
        FsExclusiveView::PlaneView(PlaneViewState::new(PlaneViewPose {
            anchor,
            strength: 0.25,
            lens_center: egui::Vec2::splat(0.5),
        })),
        "spread_material_fixture",
    );
    let render = app.wgpu_render_state.clone().unwrap();
    let pixels = egui::ColorImage::filled([4, 6], egui::Color32::WHITE);
    let make = |app: &App, label: &str, page: usize, registered: bool| {
        let texture = viewer
            .ctx
            .load_texture(label, pixels.clone(), Default::default());
        if registered {
            render.renderer.write().update_texture(
                &render.device,
                &render.queue,
                texture.id(),
                &egui::epaint::ImageDelta::full(pixels.clone(), Default::default()),
            );
        }
        let payload =
            FullscreenPaintPayload::from(app.fixture_raster_paint_resource(page, texture.clone()));
        (texture, payload)
    };
    let size = egui::vec2(4., 6.);
    let (_, left) = make(&app, "spread old left", 0, true);
    let (_, right) = make(&app, "spread old right", 1, true);
    let previous = app
        .select_plane_spread_materials(&viewer.ctx, [(&left, size, size), (&right, size, size)])
        .unwrap();
    let (next_left_texture, next_left) = make(&app, "spread new left", 0, true);
    let (next_right_texture, next_right) = make(&app, "spread new right", 1, false);
    let pending = app
        .select_plane_spread_materials(
            &viewer.ctx,
            [(&next_left, size, size), (&next_right, size, size)],
        )
        .unwrap();
    for slot in 0..2 {
        assert!(Arc::ptr_eq(&pending[slot], &previous[slot]));
    }
    assert!(
        matches!(&app.fs_exclusive_view, FsExclusiveView::PlaneView(state)
        if matches!(state.color, PlaneColorPhase::Pending { .. }) && state.last_drawn.is_none())
    );
    render.renderer.write().update_texture(
        &render.device,
        &render.queue,
        next_right_texture.id(),
        &egui::epaint::ImageDelta::full(pixels, Default::default()),
    );
    let adopted = app
        .select_plane_spread_materials(
            &viewer.ctx,
            [(&next_left, size, size), (&next_right, size, size)],
        )
        .unwrap();
    assert_eq!(adopted[0].copy.texture_id, next_left_texture.id());
    assert_eq!(adopted[1].copy.texture_id, next_right_texture.id());
    assert!(
        matches!(&app.fs_exclusive_view, FsExclusiveView::PlaneView(state)
        if matches!(state.color, PlaneColorPhase::Ready(PlaneMaterials::Spread(_))))
    );
}

#[test]
fn plane_spread_actual_paint_and_output_snapshot_keep_both_page_materials() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    spread(&mut app, &mut viewer);
    enter(&mut app, &mut viewer);
    viewer.frame(&mut app, vec![]);
    let expected_anchor = app.plane_view_anchor(0);
    let FsExclusiveView::PlaneView(state) = &app.fs_exclusive_view else {
        panic!("spread plane")
    };
    let snapshot = state
        .last_drawn
        .as_ref()
        .expect("real two-page callback")
        .clone();
    let right = snapshot
        .second_material
        .as_ref()
        .expect("right page retained");
    assert_ne!(snapshot.material.copy.texture_id, right.copy.texture_id);
    assert_eq!(snapshot.anchor, expected_anchor);
    assert_eq!(app.fullscreen_page_layout.spread_pair(), Some((0, 1)));
    let request = app
        .plane_frame_request(crate::plane_view_wgpu::PlaneOutputChoice::Canvas)
        .unwrap();
    assert!(Arc::ptr_eq(&request.snapshot, &snapshot));
}

fn install_pdf_page(
    app: &mut App,
    viewer: &RootDepthViewer,
    probe: &crate::app::PdfRerenderRequestProbe,
    page: usize,
    size: [usize; 2],
) {
    let generation = app.items_generation;
    assert!(probe.complete(
        app,
        generation,
        page,
        crate::fs_animation::FsLoadResult::StaticPdf {
            ci: egui::ColorImage::filled(size, egui::Color32::WHITE),
            source_dims: size,
            page_size_points: crate::pdf_loader::PdfPageSizePoints {
                width: 613.125,
                height: 791.875
            },
            content_type: PdfPageContentType::Vector,
        }
    ));
    app.poll_prefetch(&viewer.ctx, crate::app::PollPrefetchOrigin::TopLevel);
}

#[test]
fn plane_spread_pdf_pending_pair_uses_matching_geometry_or_whole_unit_2d_and_refreshes_record() {
    let _keys = crate::key_input::lock_test_input();
    for fit in [FullscreenFitMode::Page, FullscreenFitMode::Original] {
        let mut app = crate::app::setup_app_for_test();
        let mut viewer = viewer(&mut app);
        // Keep the newly completed 819px raster below the actual display demand.
        // The default 614px-high viewer already has enough pixels and correctly
        // does not issue another fit request while color registration is pending.
        viewer.size = egui::vec2(1600., 1200.);
        let probe = crate::app::PdfRerenderRequestProbe::start();
        for page in 0..2 {
            app.items[page] = GridItem::PdfPage {
                pdf_path: app.tmp.path().join("plane-spread-reraster.pdf"),
                page_num: page as u32,
                content_type: Some(PdfPageContentType::Vector),
            };
            install_pdf_page(&mut app, &viewer, &probe, page, [317, 409]);
            register_page(&mut app, &viewer, page);
        }
        app.spread_mode = crate::settings::SpreadMode::Ltr;
        viewer.frame(&mut app, vec![]);
        enter(&mut app, &mut viewer);
        let old = match &app.fs_exclusive_view {
            FsExclusiveView::PlaneView(state) => state.last_drawn.clone().unwrap(),
            _ => panic!("spread plane"),
        };
        probe.take_requests();
        install_pdf_page(&mut app, &viewer, &probe, 1, [634, 819]);
        app.settings.fullscreen_fit_mode = fit;
        viewer.frame(&mut app, vec![]);
        let FsExclusiveView::PlaneView(state) = &app.fs_exclusive_view else {
            panic!("preparation keeps plane state")
        };
        if fit == FullscreenFitMode::Page {
            let pending = state
                .last_drawn
                .as_ref()
                .expect("matching placement keeps both old slots");
            assert!(Arc::ptr_eq(&pending.material, &old.material));
            assert!(Arc::ptr_eq(
                pending.second_material.as_ref().unwrap(),
                old.second_material.as_ref().unwrap()
            ));
        } else {
            assert!(
                state.last_drawn.is_none(),
                "changed original-size placement makes the entire spread 2D"
            );
            assert!(
                app.plane_frame_request(crate::plane_view_wgpu::PlaneOutputChoice::Canvas)
                    .is_err()
            );
        }
        assert_eq!(app.fullscreen_page_layout.displayed_pages().count(), 2);
        let target = crate::pdf_loader::display_render_long_edge(
            app.fs_pdf_display_target
                .expect("real viewer display target"),
            634.,
            819.,
            false,
            PdfPageContentType::Vector,
        );
        assert!(
            819. < target as f32 * 0.9,
            "the completed raster must still require refinement for this display"
        );
        assert!(
            probe.take_requests().contains(&(1, target)),
            "pending color never stops the required current-raster PDF demand"
        );
        register_page(&mut app, &viewer, 1);
        viewer.frame(&mut app, vec![]);
        let FsExclusiveView::PlaneView(state) = &app.fs_exclusive_view else {
            panic!("registered plane")
        };
        let snapshot = state.last_drawn.as_ref().expect("new pair adopted");
        assert_eq!(
            snapshot
                .second_material
                .as_ref()
                .unwrap()
                .description
                .texture_size,
            egui::vec2(634., 819.)
        );
        let Some(crate::displayed_image_transform::PlaneCoverRecord::Spread(record)) =
            app.fullscreen_page_layout.plane_cover.as_deref()
        else {
            panic!("spread record")
        };
        assert_eq!(
            record.pages[1].material,
            snapshot.second_material.as_ref().unwrap().description
        );
    }
}

#[test]
fn plane_spread_final_cover_supplement_is_retained_by_capture_copy_and_export() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    let folder = app.tmp.path().join("plane-final-cover");
    install_folder_pages(&mut app, &folder, 4);
    for page in 0..4 {
        crate::app::source_texture_test_support::seed(&mut app, &viewer.ctx, page);
        register_page(&mut app, &viewer, page);
    }
    app.spread_mode = crate::settings::SpreadMode::LtrCover;
    app.settings.final_cover_spread_enabled = true;
    app.final_cover_spread_preference = crate::settings::FinalCoverSpreadPreference::FollowGlobal;
    app.fullscreen_idx = Some(3);
    let PlaneUnitIdentity::Spread(slots) = app.plane_view_anchor(3).unit else {
        panic!("last page plus cover")
    };
    assert_eq!(slots[0].idx, 3);
    assert_eq!(slots[1].idx, 0);
    assert_eq!(slots[1].role, SpreadPageRole::FrontCoverSupplement);
    enter(&mut app, &mut viewer);
    let request = app
        .plane_frame_request(crate::plane_view_wgpu::PlaneOutputChoice::Canvas)
        .unwrap();
    assert_eq!(
        request.snapshot.anchor.unit,
        PlaneUnitIdentity::Spread(slots)
    );
    assert!(request.snapshot.second_material.is_some());
    assert!(matches!(
        app.prepare_capture_pixel_work(&viewer.ctx, 3).unwrap(),
        crate::capture::CapturePixelWork::PlaneView { .. }
    ));
    assert!(matches!(
        app.prepare_export_dialog_target(&viewer.ctx, 3)
            .unwrap()
            .composite,
        crate::export_dialog::ExportComposite::PlaneView(_)
    ));
    app.settings.final_cover_spread_enabled = false;
    assert_ne!(app.plane_view_anchor(3).unit, request.snapshot.anchor.unit);
    assert!(!app.plane_view_may_continue(3));
}

#[test]
fn plane_spread_current_rotation_trim_resize_and_deferred_merge_share_frozen_cover_input() {
    let _keys = crate::key_input::lock_test_input();
    for delayed in [false, true] {
        let mut app = crate::app::setup_app_for_test();
        let mut viewer = viewer(&mut app);
        spread(&mut app, &mut viewer);
        viewer.frame(&mut app, vec![]);
        let old_record = app
            .fullscreen_page_layout
            .plane_cover
            .as_deref()
            .copied()
            .unwrap();
        app.rotation_cache
            .insert(0, crate::rotation_db::Rotation::Cw180);
        app.view_trim_book_preference = crate::view_trim::ViewTrimBookPreference::Manual;
        app.view_trim_page_overrides.insert(
            1,
            crate::view_trim::ViewTrimPageOverride::from_margins(
                crate::view_trim::ViewTrimMargins {
                    left: 0.05,
                    top: 0.1,
                    right: 0.15,
                    bottom: 0.2,
                },
            ),
        );
        let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 760.));
        let full_rect = egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            canvas.size() + egui::vec2(0., StillSeekGeometry::bar_only().reserved_height),
        );
        // Supply monitor DPI with the resized viewport. set_pixels_per_point queues
        // a UI zoom change, whose next begin_pass replaces screen_rect with the
        // previous viewport scaled by the zoom ratio, discarding this resize.
        app.frame_counter += 1;
        let mut events = vec![
            egui::Event::PointerMoved(canvas.center()),
            wheel(0., 40., egui::Modifiers::CTRL | egui::Modifiers::SHIFT),
        ];
        if delayed {
            events.push(wheel(0., -40., egui::Modifiers::NONE));
        }
        viewer
            .ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(full_rect),
                    time: Some(app.frame_counter as f64 / 60.),
                    viewports: [(
                        egui::ViewportId::ROOT,
                        egui::ViewportInfo {
                            native_pixels_per_point: Some(1.25),
                            focused: Some(true),
                            ..Default::default()
                        },
                    )]
                    .into_iter()
                    .collect(),
                    events,
                    ..Default::default()
                },
                |ui| {
                    assert_eq!(
                        ui.max_rect(),
                        full_rect,
                        "the input pass uses the resized viewport"
                    );
                    assert_eq!(ui.ctx().pixels_per_point(), 1.25);
                    let input_canvas = app.fullscreen_media_rect_with_geometry(
                        ui.max_rect(),
                        0,
                        false,
                        StillSeekGeometry::bar_only(),
                    );
                    assert_eq!(
                        input_canvas, canvas,
                        "the reference and handler use the same canvas"
                    );
                    let cover = app.plane_cover_input_for_canvas(ui.ctx(), canvas).unwrap();
                    let PlaneCoverInput::Spread(spread_cover) = cover else {
                        panic!("spread cover")
                    };
                    assert_eq!(spread_cover.geometry.viewport, canvas);
                    assert_eq!(
                        spread_cover.geometry.pixels_per_point,
                        ui.ctx().pixels_per_point()
                    );
                    assert_eq!(
                        spread_cover.geometry.pages[0].unwrap().transform.rotation,
                        crate::rotation_db::Rotation::Cw180
                    );
                    assert!(
                        spread_cover.geometry.content[1].is_some(),
                        "trim is from the current pass, not the material record"
                    );
                    assert_eq!(
                        app.fullscreen_page_layout
                            .plane_cover
                            .as_deref()
                            .unwrap()
                            .anchor(),
                        old_record.anchor()
                    );
                    let (zoom, pan, pose) = (app.fs_zoom, app.fs_pan, app.plane_view_pose());
                    let expected = plane_view_wheel_transition(
                        app.plane_view_wheel_input(
                            canvas,
                            Some(canvas.center()),
                            1.,
                            zoom,
                            pan,
                            pose,
                            Some(cover),
                        )
                        .unwrap(),
                    );
                    let (mut result, mut operation) =
                        super::super::super::wheel_frame_tests::collect_actual_merge(
                            &mut app, ui, false,
                        );
                    assert_eq!(result.deferred.is_some(), delayed);
                    if let Some(mut proposal) = result.deferred.take() {
                        let PlaneCoverInput::Spread(frozen) = proposal.plane_cover.unwrap() else {
                            panic!("frozen spread")
                        };
                        assert_eq!(frozen.geometry.viewport, canvas);
                        assert_eq!(frozen.geometry.content, spread_cover.geometry.content);
                        assert_eq!(
                            frozen.geometry.pages[0].unwrap().transform.rotation,
                            crate::rotation_db::Rotation::Cw180
                        );
                        assert_eq!(
                            frozen.geometry.layout_sizes,
                            spread_cover.geometry.layout_sizes
                        );
                        assert_eq!(frozen.materials, spread_cover.materials);
                        assert_eq!(frozen.composition, spread_cover.composition);
                        // Drawing/replacement after proposal must not change actual application.
                        app.fullscreen_page_layout.clear();
                        app.rotation_cache
                            .insert(0, crate::rotation_db::Rotation::None);
                        app.view_trim_page_overrides.clear();
                        app.claim_fs_wheel_frame_after_ui(&mut proposal);
                        result = app.apply_fs_wheel_frame_proposal(proposal, false, &mut operation);
                        assert!(!result.close);
                    }
                    assert_eq!((app.fs_zoom, app.fs_pan), (expected.zoom, expected.pan));
                    assert_eq!(app.plane_view_pose(), expected.pose);
                },
            )
            .drop_without_applying_deltas();
    }
}

fn draw_current_spread(app: &mut App, viewer: &RootDepthViewer) -> FsNavigatorTextureSources {
    // Direct paint passes share RootDepthViewer's integer frame clock. Mixing
    // implicit predicted_dt (f32) with counter / 60 (f64) can move time backwards.
    app.frame_counter += 1;
    let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, viewer.size);
    let mut sources = None;
    viewer
        .ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(canvas),
                time: Some(app.frame_counter as f64 / 60.),
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx().clone();
                sources = Some(app.draw_fs_spread(
                    ui,
                    &ctx,
                    canvas,
                    0,
                    1,
                    false,
                    FsPageTurnDecision::normal(),
                    None,
                ));
            },
        )
        .drop_without_applying_deltas();
    sources.unwrap()
}

#[test]
fn plane_spread_specified_scale_pdf_pending_demand_keeps_both_current_material_rectangles() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    let probe = crate::app::PdfRerenderRequestProbe::start();
    for page in 0..2 {
        app.items[page] = GridItem::PdfPage {
            pdf_path: app.tmp.path().join("spread-demand.pdf"),
            page_num: page as u32,
            content_type: Some(PdfPageContentType::Vector),
        };
        install_pdf_page(&mut app, &viewer, &probe, page, [317, 409]);
        register_page(&mut app, &viewer, page);
    }
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    enter(&mut app, &mut viewer);
    install_pdf_page(&mut app, &viewer, &probe, 1, [634, 819]);
    app.settings.fullscreen_fit_mode = FullscreenFitMode::SpecifiedScale;
    app.settings.fullscreen_specified_scale = crate::settings::FullscreenSpecifiedScale {
        width: crate::settings::SpecifiedScaleAxisSetting::disabled(
            crate::settings::SpecifiedScaleAxis::PercentTenths(800),
        ),
        height: crate::settings::SpecifiedScaleAxisSetting::enabled(
            crate::settings::SpecifiedScaleAxis::LogicalPixels(1200),
        ),
    };
    let pending = draw_current_spread(&mut app, &viewer);
    assert_eq!(pending.pdf_demand_rects.len(), 2);
    assert_eq!(
        pending
            .pdf_demand_rects
            .iter()
            .map(|(page, _)| *page)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
    let pending_pages = app
        .fullscreen_page_layout
        .displayed_pages()
        .map(|page| page.transform)
        .collect::<Vec<_>>();
    assert_eq!(
        pending_pages[1].texture_size,
        egui::vec2(317., 409.),
        "old pixels still paint while demand uses new material"
    );
    register_page(&mut app, &viewer, 1);
    let adopted = draw_current_spread(&mut app, &viewer);
    assert_eq!(
        pending.pdf_demand_rects, adopted.pdf_demand_rects,
        "registration changes pixels only; both PDF demand frames already described current material"
    );
    let adopted_pages = app
        .fullscreen_page_layout
        .displayed_pages()
        .map(|page| page.transform)
        .collect::<Vec<_>>();
    assert_eq!(adopted_pages[1].texture_size, egui::vec2(634., 819.));
    for (page, rect) in adopted.pdf_demand_rects {
        assert_eq!(rect, adopted_pages[page].layout_full_image_rect);
    }
}

#[test]
fn plane_spread_captured_holdover_and_missing_companion_clear_output_for_whole_unit_2d() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    spread(&mut app, &mut viewer);
    enter(&mut app, &mut viewer);
    let held = app.capture_fs_display_unit(0).expect("captured pair");
    assert_eq!(held.pages.len(), 2);
    let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, viewer.size);
    app.frame_counter += 1;
    viewer
        .ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(canvas),
                time: Some(app.frame_counter as f64 / 60.),
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx().clone();
                app.draw_fs_display_unit_holdover(ui, &ctx, canvas, &held);
            },
        )
        .drop_without_applying_deltas();
    assert!(
        matches!(&app.fs_exclusive_view, FsExclusiveView::PlaneView(state) if state.last_drawn.is_none())
    );
    assert_eq!(app.fullscreen_page_layout.displayed_pages().count(), 2);
    assert!(
        app.plane_frame_request(crate::plane_view_wgpu::PlaneOutputChoice::Canvas)
            .is_err()
    );
    draw_current_spread(&mut app, &viewer);
    assert!(
        matches!(&app.fs_exclusive_view, FsExclusiveView::PlaneView(state) if state.last_drawn.is_some())
    );
    app.fs_cache.remove(&1);
    app.edit_result_cache.clear();
    app.final_composite_cache.clear();
    app.thumbnails[1] = ThumbnailState::Pending;
    draw_current_spread(&mut app, &viewer);
    assert!(
        matches!(&app.fs_exclusive_view, FsExclusiveView::PlaneView(state) if state.last_drawn.is_none()),
        "one missing page cannot leave a partial PlaneView callback or end the active projection"
    );
    assert!(
        app.plane_frame_request(crate::plane_view_wgpu::PlaneOutputChoice::Canvas)
            .is_err()
    );
}

#[test]
fn plane_spread_native_only_companion_cannot_adopt_one_page_or_keep_stale_output() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    spread(&mut app, &mut viewer);
    enter(&mut app, &mut viewer);
    let left =
        FullscreenPaintPayload::from(app.ensure_final_composite_material(&viewer.ctx, 0).unwrap());
    let original_right = app.ensure_final_composite_material(&viewer.ctx, 1).unwrap();
    let native = crate::gpu_lanczos::test_native_resource(original_right, [2, 3]);
    let right =
        FullscreenPaintPayload::PresentationMaterial(native.capture_presentation(&viewer.ctx));
    assert!(
        right.source_texture().is_none(),
        "exercise a NativeOnly presentation without its original handle"
    );
    let selected = app.select_plane_spread_materials(
        &viewer.ctx,
        [
            (&left, egui::vec2(400., 600.), egui::vec2(4., 6.)),
            (&right, egui::vec2(400., 600.), egui::vec2(4., 6.)),
        ],
    );
    assert!(selected.is_none());
    assert!(
        matches!(&app.fs_exclusive_view, FsExclusiveView::PlaneView(state) if state.last_drawn.is_none())
    );
    assert!(
        app.plane_frame_request(crate::plane_view_wgpu::PlaneOutputChoice::Canvas)
            .is_err()
    );
}

#[test]
fn plane_white_companion_actual_paint_keeps_single_identity_cover_and_free_rotation() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    let folder = app.tmp.path().join("plane-white-companion");
    install_folder_pages(&mut app, &folder, 3);
    for page in 0..3 {
        crate::app::source_texture_test_support::seed(&mut app, &viewer.ctx, page);
        register_page(&mut app, &viewer, page);
    }
    app.spread_mode = crate::settings::SpreadMode::LtrCover;
    app.settings.final_cover_spread_enabled = false;
    app.settings.page_after_cover_alone_enabled = true;
    app.fullscreen_idx = Some(1);
    assert!(matches!(
        app.plane_view_anchor(1).unit,
        PlaneUnitIdentity::Single { .. }
    ));
    enter(&mut app, &mut viewer);
    app.fs_free_rotation = 0.31;
    viewer.frame(&mut app, vec![]);
    assert_eq!(
        app.fullscreen_page_layout.kind(),
        FullscreenPageLayoutKind::Single
    );
    let page = app
        .fullscreen_page_layout
        .displayed_pages()
        .next()
        .unwrap()
        .transform;
    assert_eq!(page.free_rotation_rad, 0.31);
    let white = white_companion_rect(&page).expect("ordinary single-page white companion");
    let FsExclusiveView::PlaneView(state) = &app.fs_exclusive_view else {
        panic!("single plane")
    };
    let snapshot = state
        .last_drawn
        .as_ref()
        .expect("painted single with white");
    assert!(snapshot.second_material.is_none());
    assert_eq!(snapshot.params.values[24][0], 0.);
    assert_eq!(snapshot.params.values[24][2], 1.);
    let white = white * page.pixels_per_point;
    assert_eq!(
        snapshot.params.values[25],
        [white.left(), white.top(), white.right(), white.bottom()]
    );
    assert!(matches!(
        app.plane_cover_input_for_canvas(&viewer.ctx, page.viewport_rect),
        Some(PlaneCoverInput::Single(_))
    ));
}

fn extracted_permission_spread(
    app: &mut App,
    viewer: &mut RootDepthViewer,
    probe: &crate::app::PdfRerenderRequestProbe,
) -> (
    tempfile::TempDir,
    crate::book_composition::BookCompositionProcessOwner,
    Vec<crate::book_composition::PresentationOccurrence>,
) {
    let data = tempfile::tempdir().unwrap();
    let items = (0..2)
        .map(|page| GridItem::PdfPage {
            pdf_path: data.path().join("permission-source.pdf"),
            page_num: page as u32,
            content_type: Some(PdfPageContentType::Vector),
        })
        .collect();
    // Replace the ready viewer's old image identities through the same boundary
    // as production, before installing any PDF raster or final material.
    app.install_new_items(items, vec![None; 2]);
    app.invalidate_idx_state_and_queues();
    // Seed both sources before presenting either one. Polling the first PDF
    // while page 0 is displayed would prefetch the unseeded page 1 from the
    // nonexistent fixture path. That ordinary worker is outside the rerender
    // probe and its Failed result can replace our synthetic StaticPdf result.
    app.fullscreen_idx = None;
    app.rebuild_visible_indices();
    app.details_order = (0..2).collect();
    for page in 0..2 {
        install_pdf_page(app, viewer, probe, page, [317, 409]);
        assert!(
            app.fs_pending.is_empty(),
            "source seeding must not start an ordinary PDF load before publication"
        );
        assert!(app.fs_upload_backlog.is_empty());
        assert_eq!(
            app.current_raw_source_pixels(page)
                .expect("synthetic PDF completion must be adopted before material registration")
                .resolution(),
            [317, 409]
        );
        register_page(app, viewer, page);
    }
    app.projection_recipe = crate::app::book_materialization::ProjectionRecipe::ExtractedResult(
        crate::app::book_materialization::ExtractedSurface::Rating,
    );
    app.settings.default_reading_direction = crate::settings::ReadingDirection::Ltr;
    app.begin_extracted_result_view();
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    app.reading_flow = crate::settings::ReadingFlow::Paged;
    app.fullscreen_idx = Some(0);
    app.viewer_navigation_caches.invalidate();
    let (service, owner) =
        crate::book_composition::BookCompositionService::spawn_at(data.path().to_path_buf(), None)
            .unwrap();
    app.install_book_composition_runtime(service);
    let demand = app
        .spread_display_composition_for_anchor(0)
        .presentation_demand(app.spread_mode, app.fullscreen_page_slice);
    assert_eq!(
        demand
            .iter()
            .map(|occurrence| occurrence.item_index)
            .collect::<Vec<_>>(),
        vec![0, 1]
    );
    app.install_allowed_presentation_for_test(&demand);
    (data, owner, demand)
}

fn permission_demand_snapshot(app: &App) -> Vec<crate::book_composition::PresentationOccurrence> {
    let mut demand = app.book_presentation_demand_snapshot();
    demand.sort_by_key(|occurrence| format!("{occurrence:?}"));
    demand
}

#[test]
fn plane_permission_projected_single_uses_visible_item_for_anchor_entry_and_actual_paint() {
    let _keys = crate::key_input::lock_test_input();
    for hidden in [0, 1] {
        let mut app = crate::app::setup_app_for_test();
        let mut viewer = viewer(&mut app);
        let probe = crate::app::PdfRerenderRequestProbe::start();
        let (_data, owner, demand) = extracted_permission_spread(&mut app, &mut viewer, &probe);
        app.install_hidden_presentation_for_test(&demand[hidden..hidden + 1]);
        let before = permission_demand_snapshot(&app);
        let visible = 1 - hidden;
        let projected = app
            .current_permitted_paged_composition(0)
            .expect("one permitted page");
        assert_eq!(
            projected
                .pages_in_screen_order(app.spread_mode)
                .iter()
                .map(|page| page.idx)
                .collect::<Vec<_>>(),
            vec![visible]
        );
        let anchor = app.plane_view_anchor(0);
        assert_eq!(
            anchor.fs_idx, 0,
            "navigation ownership stays on the accepted raw anchor"
        );
        assert!(matches!(anchor.unit, PlaneUnitIdentity::Single { item, .. }
            if item == app.item_id(visible)));
        assert_eq!(app.plane_view_entry_allowed(0), Ok(()));
        assert_eq!(
            permission_demand_snapshot(&app),
            before,
            "anchor and entry queries must not retain, poll or prune permission demand"
        );
        enter(&mut app, &mut viewer);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(
            app.fullscreen_page_layout.kind(),
            FullscreenPageLayoutKind::Single
        );
        let pages = app
            .fullscreen_page_layout
            .displayed_pages()
            .collect::<Vec<_>>();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].transform.page_idx, visible);
        let request = app
            .plane_frame_request(crate::plane_view_wgpu::PlaneOutputChoice::Canvas)
            .unwrap();
        assert_eq!(request.snapshot.anchor, anchor);
        assert!(request.snapshot.second_material.is_none());
        owner.shutdown_and_join();
    }
}

#[test]
fn plane_permission_single_spread_mask_changes_retire_the_old_projection() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    let probe = crate::app::PdfRerenderRequestProbe::start();
    let (_data, owner, demand) = extracted_permission_spread(&mut app, &mut viewer, &probe);
    for hide_companion in [true, false] {
        let anchor = app.plane_view_anchor(0);
        assert_eq!(
            matches!(anchor.unit, PlaneUnitIdentity::Spread(_)),
            hide_companion
        );
        app.set_fs_exclusive_view(
            FsExclusiveView::PlaneView(PlaneViewState::new(PlaneViewPose {
                anchor,
                strength: 0.25,
                lens_center: egui::Vec2::splat(0.5),
            })),
            "permission_mask_fixture",
        );
        if hide_companion {
            app.install_hidden_presentation_for_test(&demand[1..]);
        } else {
            app.install_allowed_presentation_for_test(&demand);
        }
        assert_ne!(app.plane_view_anchor(0), anchor);
        assert!(!app.plane_view_may_continue(0));
        assert!(!app.fs_exclusive_view.is_plane_view());
    }
    owner.shutdown_and_join();
}

#[test]
fn plane_permission_hidden_animated_companion_allows_visible_single_tilt() {
    let _keys = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = viewer(&mut app);
    let probe = crate::app::PdfRerenderRequestProbe::start();
    let (_data, owner, demand) = extracted_permission_spread(&mut app, &mut viewer, &probe);
    app.install_hidden_presentation_for_test(&demand[1..]);
    let Some(FsCacheEntry::Static { animation, .. }) = app.fs_cache.get_mut(&1) else {
        panic!("companion")
    };
    *animation = crate::fs_animation::StaticAnimationState::FirstFrameOnly(
        crate::canonical_image_loader::CanonicalAnimatedFormat::Gif,
    );
    assert_eq!(app.plane_view_entry_allowed(0), Ok(()));
    viewer.frame(&mut app, vec![]);
    assert_eq!(
        app.fullscreen_page_layout.kind(),
        FullscreenPageLayoutKind::Single
    );
    super::tilt_input_tests::enter_tilt(&mut viewer, &mut app);
    let pose = app.plane_view_pose().expect("visible page entered tilt");
    assert!(
        matches!(pose.anchor.unit, PlaneUnitIdentity::Single { item, .. } if item == app.item_id(0))
    );
    assert_eq!(pose.strength, 0.);
    assert!(
        matches!(&app.fs_exclusive_view, FsExclusiveView::PlaneView(state) if !state.tilt.is_identity())
    );
    owner.shutdown_and_join();
}

#[test]
fn plane_permission_checking_and_hidden_produce_no_anchor_without_mutating_permission_demand() {
    let _keys = crate::key_input::lock_test_input();
    for checking in [true, false] {
        let mut app = crate::app::setup_app_for_test();
        let mut viewer = viewer(&mut app);
        let probe = crate::app::PdfRerenderRequestProbe::start();
        let (_data, owner, demand) = extracted_permission_spread(&mut app, &mut viewer, &probe);
        let anchor = app.plane_view_anchor(0);
        app.set_fs_exclusive_view(
            FsExclusiveView::PlaneView(PlaneViewState::new(PlaneViewPose {
                anchor,
                strength: 0.25,
                lens_center: egui::Vec2::splat(0.5),
            })),
            "permission_unavailable_fixture",
        );
        let requests = if checking {
            app.install_checking_presentation_for_test(&demand)
        } else {
            app.install_hidden_presentation_for_test(&demand);
            Vec::new()
        };
        let before = permission_demand_snapshot(&app);
        let pending = app.pending_book_target_demand_for_test();
        let correlations =
            checking.then(|| app.checking_presentation_correlations_for_test(&demand));
        for _ in 0..3 {
            assert_eq!(
                app.plane_view_anchor(0).unit,
                PlaneUnitIdentity::Unavailable
            );
            assert!(app.current_permitted_paged_composition(0).is_none());
            assert_eq!(
                app.plane_view_entry_allowed(0),
                Err(PlaneViewEntryBlock::NotImage)
            );
        }
        assert_eq!(permission_demand_snapshot(&app), before);
        assert_eq!(app.presentation_demand_count_for_test(), before.len());
        assert_eq!(app.pending_book_target_demand_for_test(), pending);
        if let Some(correlations) = correlations {
            assert_eq!(
                app.checking_presentation_correlations_for_test(&demand),
                correlations,
                "read-only anchor queries must not replace Checking requests or their identity"
            );
        }
        assert!(!app.plane_view_may_continue(0));
        assert!(!app.fs_exclusive_view.is_plane_view());
        assert_eq!(permission_demand_snapshot(&app), before);
        let presentation = app.resolve_book_fullscreen_presentation(0);
        assert!(
            !presentation.allowed,
            "drawing must refuse the same unavailable unit"
        );
        assert!(presentation.checking_mode_surface.is_none());
        drop(requests);
        owner.shutdown_and_join();
    }
}

#[test]
fn plane_permission_stale_generation_receipts_are_ignored_without_retaining_new_demand() {
    use crate::book_composition::PresentationDecision;
    let _keys = crate::key_input::lock_test_input();
    // Ordinary images need no qualified receipt in the successor generation.
    {
        let mut app = crate::app::setup_app_for_test();
        let mut viewer = viewer(&mut app);
        spread(&mut app, &mut viewer);
        let demand = app
            .spread_display_composition_for_anchor(0)
            .presentation_demand(app.spread_mode, app.fullscreen_page_slice);
        app.install_hidden_presentation_for_test(&demand);
        app.bump_items_generation();
        for page in 0..2 {
            app.record_page_dims_for_spread(page, (400, 600));
        }
        let before = permission_demand_snapshot(&app);
        assert_eq!(
            app.book_presentation_allowed(&demand),
            PresentationDecision::Hidden
        );
        assert!(
            matches!(app.plane_view_anchor(0).unit, PlaneUnitIdentity::Spread(_)),
            "a previous generation's Hidden receipt cannot hide permission-free current images"
        );
        assert_eq!(app.plane_view_entry_allowed(0), Ok(()));
        assert_eq!(permission_demand_snapshot(&app), before);
        assert_eq!(
            app.book_presentation_allowed(&demand),
            PresentationDecision::Hidden,
            "pre-draw queries leave old receipts for the draw owner's bind/retire boundary"
        );
    }
    // Qualified document pages need fresh admission; an old Allowed receipt is insufficient.
    {
        let mut app = crate::app::setup_app_for_test();
        let mut viewer = viewer(&mut app);
        let probe = crate::app::PdfRerenderRequestProbe::start();
        let (_data, owner, demand) = extracted_permission_spread(&mut app, &mut viewer, &probe);
        app.bump_items_generation();
        for page in 0..2 {
            app.record_page_layout_dims_for_spread(page, (61313, 79188));
            app.record_page_dims_for_spread(page, (317, 409));
        }
        let before = permission_demand_snapshot(&app);
        let old_decision = PresentationDecision::Allowed(vec![true, true]);
        assert_eq!(app.book_presentation_allowed(&demand), old_decision);
        assert_eq!(
            app.plane_view_anchor(0).unit,
            PlaneUnitIdentity::Unavailable
        );
        assert_eq!(
            app.plane_view_entry_allowed(0),
            Err(PlaneViewEntryBlock::NotImage)
        );
        assert!(app.current_permitted_paged_composition(0).is_none());
        assert_eq!(permission_demand_snapshot(&app), before);
        assert_eq!(
            app.book_presentation_allowed(&demand),
            old_decision,
            "the query must neither reuse old admission nor mutate it into a new request"
        );
        owner.shutdown_and_join();
    }
}
