use super::*;

#[test]
fn plain_folder_continuous_rounded_material_aspect_keeps_boundary_page() {
    use crate::material_display_basis::{MaterialDisplayBasis, MaterialLegacyBasis};
    let ctx = egui::Context::default();
    let (mut app, owner) = folder_fixture(&ctx, SpreadMode::Single, false, true, 7);
    configure_continuous(&mut app, ReadingFlow::Horizontal, FullscreenFitMode::Height);
    install_continuous_thumbnails(&mut app, &ctx, [721, 1200]);
    app.fs_cache.clear();
    if let ThumbnailState::Loaded { display_basis, .. } = &mut app.thumbnails[1] {
        let legacy = MaterialLegacyBasis::Raster {
            layout_size: egui::vec2(7193.0, 8205.0),
            original: crate::page_dims::DisplayOriginalDimensions::new(7182, 8192),
        };
        *display_basis = MaterialDisplayBasis::new(
            legacy,
            legacy,
            legacy,
            Ok(
                FullscreenFitBasis::new(egui::vec2(7182.0, 8192.0), egui::vec2(7182.0, 8192.0))
                    .unwrap(),
            ),
        );
    }
    app.fullscreen_idx = Some(1);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1502.0, 1200.0));
    let (units, current) = app.continuous_reading_units_and_pos(1).unwrap();
    for _ in 0..2 {
        app.permitted_continuous_reading_layout(&ctx, rect, &units, current, false)
            .unwrap();
    }
    app.fs_vertical_scroll = 1276.7;
    let (_, _, visible, _, _) = app
        .permitted_continuous_reading_layout(&ctx, rect, &units, current, false)
        .unwrap();
    assert_eq!(visible, vec![2, 3, 4]);
    assert_eq!(app.fs_vertical_scroll, 1276.7);
    owner.shutdown_and_join();
}

#[test]
fn plain_folder_continuous_visible_and_retained_extent_matrix() {
    for fit in [
        FullscreenFitMode::Width,
        FullscreenFitMode::Height,
        FullscreenFitMode::Page,
        FullscreenFitMode::Original,
        FullscreenFitMode::MarginFit,
        FullscreenFitMode::SpecifiedScale,
    ] {
        for mode in [SpreadMode::Single, SpreadMode::Ltr, SpreadMode::SplitLtr] {
            for rotation in [
                crate::rotation_db::Rotation::None,
                crate::rotation_db::Rotation::Cw90,
            ] {
                for availability in 0..4 {
                    if availability == 3 && fit != FullscreenFitMode::SpecifiedScale {
                        continue;
                    }
                    let ctx = egui::Context::default();
                    let (mut app, owner) = folder_fixture(&ctx, mode, false, true, 4);
                    configure_continuous(&mut app, ReadingFlow::Horizontal, fit);
                    if availability == 1 || availability == 2 {
                        app.fs_cache.clear();
                        app.thumbnails.fill(ThumbnailState::Pending);
                    }
                    if availability == 2 {
                        app.page_dims_cache.clear();
                    }
                    for idx in 0..4 {
                        app.rotation_cache.insert(idx, rotation);
                    }
                    let rect =
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0));
                    let (units, current) = app.continuous_reading_units_and_pos(0).unwrap();
                    for _ in 0..2 {
                        app.permitted_continuous_reading_layout(&ctx, rect, &units, current, false)
                            .unwrap();
                    }
                    let unit = &units[current];
                    if availability == 3 {
                        assert!(matches!(
                            app.fs_continuous_fit_reference,
                            ContinuousSpecifiedFitReference::Specified { base: Some(_), .. }
                        ));
                        for idx in unit.source_indices() {
                            app.fs_cache.remove(&idx);
                            app.thumbnails[idx] = ThumbnailState::Pending;
                            app.thumb_pixels.remove(&idx);
                        }
                        app.permitted_continuous_reading_layout(&ctx, rect, &units, current, false)
                            .unwrap();
                    }
                    let sources = app.retained_continuous_measurement_sources(unit).unwrap();
                    if availability == 3 {
                        assert!(sources.iter().all(|source| source.size.is_none()));
                        // Reference geometry must work even with no index candidate.
                        app.spread_display_units_cache
                            .continuous_measurements
                            .clear();
                    }
                    for (no_upscale, no_downscale) in [(false, false), (true, false), (false, true)]
                    {
                        if availability == 3 && (no_upscale || no_downscale) {
                            continue;
                        }
                        app.settings.fullscreen_fit_no_upscale = no_upscale;
                        app.settings.fullscreen_fit_no_downscale = no_downscale;
                        // A second viewport also checks that None uses today's fallback.
                        for size in [rect.size(), egui::vec2(900.0, 600.0)] {
                            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                            let live = app.continuous_unit_size_for_flow(
                                unit,
                                ReadingFlow::Horizontal,
                                viewport,
                                1.25,
                                size,
                                false,
                                1.0,
                            );
                            let mut base =
                                app.continuous_unit_base_size(unit, size, false, Some(&sources));
                            apply_continuous_spread_geometry(
                                &mut base,
                                spread_should_match_page_heights(fit),
                            );
                            let retained = app.continuous_unit_size_for_flow_with_measurement(
                                unit,
                                ReadingFlow::Horizontal,
                                viewport,
                                1.25,
                                size,
                                false,
                                1.0,
                                Some(base),
                            );
                            assert_eq!(
                                (live.width, live.height),
                                (retained.width, retained.height),
                                "fit={fit:?}, mode={mode:?}, rotation={rotation:?}, availability={availability}, limits={no_upscale}/{no_downscale}"
                            );
                            let mut placeholder = unit.clone();
                            placeholder.presentation.clear();
                            let live_layout = app
                                .continuous_reading_layout_with_canonical(
                                    &ctx,
                                    viewport,
                                    std::slice::from_ref(unit),
                                    std::slice::from_ref(unit),
                                    0,
                                    false,
                                )
                                .unwrap();
                            let retired_layout = app
                                .continuous_reading_layout_with_canonical(
                                    &ctx,
                                    viewport,
                                    &[placeholder],
                                    std::slice::from_ref(unit),
                                    0,
                                    false,
                                )
                                .unwrap();
                            assert_eq!(live_layout.3, retired_layout.3);
                            assert!(retired_layout.0.is_empty());
                        }
                    }
                    if (availability == 1 || availability == 2)
                        && fit == FullscreenFitMode::SpecifiedScale
                    {
                        assert!(matches!(
                            app.fs_continuous_fit_reference,
                            ContinuousSpecifiedFitReference::Specified { base: None, .. }
                                | ContinuousSpecifiedFitReference::Legacy
                        ));
                    }
                    owner.shutdown_and_join();
                }
            }
        }
    }
}

#[test]
fn plain_folder_continuous_measurement_fit_semantics_expire() {
    let ctx = egui::Context::default();
    let (mut app, owner) = folder_fixture(&ctx, SpreadMode::Single, false, true, 4);
    configure_continuous(&mut app, ReadingFlow::Horizontal, FullscreenFitMode::Height);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0));
    let (units, pos) = app.continuous_reading_units_and_pos(0).unwrap();
    for (from, to) in [
        (FullscreenFitMode::Height, FullscreenFitMode::SpecifiedScale),
        (FullscreenFitMode::SpecifiedScale, FullscreenFitMode::Height),
    ] {
        app.spread_display_units_cache
            .continuous_measurements
            .clear();
        app.settings.fullscreen_fit_mode = from;
        for _ in 0..2 {
            app.permitted_continuous_reading_layout(&ctx, rect, &units, pos, false)
                .unwrap();
        }
        assert!(
            app.retained_continuous_measurement_sources(&units[pos])
                .is_some()
        );
        app.settings.fullscreen_fit_mode = to;
        assert!(
            app.retained_continuous_measurement_sources(&units[pos])
                .is_none()
        );
    }
    owner.shutdown_and_join();
}

#[test]
fn plain_folder_continuous_frozen_layout_does_not_write_measurements() {
    let ctx = egui::Context::default();
    let mut app = synthetic_large_folder(&ctx);
    let (service, owner) =
        BookCompositionService::spawn_at(app.tmp.path().join("composition-data"), None).unwrap();
    app.install_book_composition_runtime(service);
    let (units, pos) = app.continuous_reading_units_and_pos(0).unwrap();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1200.0));
    for _ in 0..2 {
        app.permitted_continuous_reading_layout(&ctx, rect, &units, pos, false)
            .unwrap();
    }
    let before = format!(
        "{:?}",
        app.spread_display_units_cache.continuous_measurements
    );
    CONTINUOUS_RETAINED_IDENTITY_BUILDS.with(|count| count.set(0));
    app.continuous_reading_layout(&ctx, rect, &units, pos, false)
        .unwrap();
    CONTINUOUS_RETAINED_IDENTITY_BUILDS.with(|count| assert_eq!(count.get(), 0));
    assert_eq!(
        before,
        format!(
            "{:?}",
            app.spread_display_units_cache.continuous_measurements
        )
    );
    // Without a service all units are Allowed, but only retained visible demand
    // may be remembered, even on a 10,000-unit book.
    app.book_composition_service = None;
    app.spread_display_units_cache
        .continuous_measurements
        .clear();
    for _ in 0..2 {
        app.permitted_continuous_reading_layout(&ctx, rect, &units, pos, false)
            .unwrap();
    }
    assert!(
        app.spread_display_units_cache.continuous_measurements.len()
            <= VERTICAL_READING_MAX_VISIBLE_PAGES * 2
    );
    owner.shutdown_and_join();
}

#[test]
fn plain_folder_continuous_measurements_rotate_expire_and_relearn_without_permission() {
    let ctx = egui::Context::default();
    let (mut app, owner) =
        folder_fixture_with_dims(&ctx, SpreadMode::Single, false, true, 9, [800, 1130]);
    configure_continuous(&mut app, ReadingFlow::Horizontal, FullscreenFitMode::Height);
    let (units, _) = app.continuous_reading_units_and_pos(0).unwrap();
    assert!(app.presentation_candidate(0).is_none());
    app.remember_continuous_measurement(&units[0], false);
    let old = app
        .retained_continuous_measurement_sources(&units[0])
        .unwrap();
    assert_eq!(old[0].size, Some(egui::vec2(800.0, 1130.0)));
    let mut moved_anchor = units[0].clone();
    moved_anchor.presentation[0].navigation_anchor_idx = 5;
    assert!(
        app.retained_continuous_measurement_sources(&moved_anchor)
            .is_some()
    );
    // Same-generation replacement still needs the full path identity proof.
    app.items.swap(0, 1);
    assert!(
        app.retained_continuous_measurement_sources(&units[0])
            .is_none()
    );
    app.items.swap(0, 1);
    app.items_generation += 1;
    assert!(
        app.retained_continuous_measurement_sources(&units[0])
            .is_none()
    );
    app.remember_continuous_measurement(&units[0], false);

    // Retire the remembered page, retaining only its neighbor's image authority.
    app.retain_book_presentation_demand(&units[1].presentation_demand());
    let mut projected = units[..2].to_vec();
    projected[0].presentation.clear();
    app.rotation_cache
        .insert(0, crate::rotation_db::Rotation::Cw90);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1200.0));
    let (pages, _, offsets, _) = app
        .continuous_reading_layout_with_canonical(&ctx, rect, &projected, &units[..2], 1, false)
        .unwrap();
    let rotated_width = (1130.0_f32 * 1200.0 / 800.0).floor();
    let ordinary_width = (800.0_f32 * 1200.0 / 1130.0).floor();
    assert!((offsets[0] + (rotated_width + ordinary_width) * 0.5 + 20.0).abs() < 0.01);
    assert!(pages.iter().all(|page| page.idx() != 0));
    assert_eq!(
        app.book_presentation_allowed(&units[0].presentation_demand()),
        PresentationDecision::Checking
    );
    // Actual production paint also must not resurrect that offscreen image.
    app.fullscreen_idx = Some(8);
    app.fs_vertical_scroll = 0.0;
    frame_with_size(&ctx, Vec::new(), rect.size(), |ui, ctx| {
        let decision = app.fs_page_turn_decision_for_frame(ctx, 8);
        let painted = app.draw_fs_continuous_reading(ui, ctx, ui.max_rect(), 8, false, decision);
        assert!(
            !app.fullscreen_page_layout
                .page_indices()
                .any(|idx| idx == 0)
        );
        assert!(painted.pages.iter().all(|page| page.occurrence.idx != 0));
    });
    assert!(
        app.retained_continuous_measurement_sources(&units[0])
            .is_some()
    );
    assert_eq!(
        app.book_presentation_allowed(&units[0].presentation_demand()),
        PresentationDecision::Checking
    );

    // A new resident source on reentry replaces the old unrotated measurement.
    let GridItem::Image(path) = &app.items[0] else {
        panic!("folder image")
    };
    image::RgbImage::new(400, 1130).save(path).unwrap();
    let pixels = Arc::new(egui::ColorImage::filled([400, 1130], egui::Color32::BLUE));
    let tex = ctx.load_texture(
        "resized-folder-page",
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    app.fs_cache.insert(
        0,
        FsCacheEntry::Static {
            preview: None,
            pdf_rerender_failures: Vec::new(),
            pdf_metadata: None,
            tex,
            pixels,
            source_dims: Some([400, 1130]),
            load_seq: 2,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
    app.record_page_dims_for_spread(0, (400, 1130));
    app.record_page_layout_dims_for_spread(0, (400, 1130));
    app.rotation_cache
        .insert(0, crate::rotation_db::Rotation::None);
    app.fullscreen_idx = Some(0);
    app.fs_vertical_scroll = 0.0;
    for _ in 0..2 {
        frame_with_size(&ctx, Vec::new(), rect.size(), |ui, ctx| {
            // Original preview chooses the new raw resident source, avoiding any
            // previously processed material in this source-replacement fixture.
            let decision = app.fs_page_turn_decision_for_frame(ctx, 0);
            app.draw_fs_continuous_reading(ui, ctx, ui.max_rect(), 0, true, decision);
            assert!(
                app.fullscreen_page_layout
                    .page_indices()
                    .any(|idx| idx == 0)
            );
        });
    }
    assert_eq!(
        app.retained_continuous_measurement_sources(&units[0])
            .unwrap()[0]
            .size,
        Some(egui::vec2(400.0, 1130.0))
    );
    owner.shutdown_and_join();
}

fn synthetic_large_folder(ctx: &egui::Context) -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::tests::phase_c_support::setup_app();
    app.items = (0..10_000).map(|idx| GridItem::Image(PathBuf::from(format!(
        "C:/計測用の画像フォルダ/長い日本語の作品名と作者名/横連結の測定寸法保持の検証/{idx:05}.jpg"
    )))).collect();
    app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
    app.visible_indices = (0..app.items.len()).collect();
    app.spread_mode = SpreadMode::Single;
    app.fullscreen_idx = Some(0);
    configure_continuous(&mut app, ReadingFlow::Horizontal, FullscreenFitMode::Height);
    let pixels = Arc::new(egui::ColorImage::filled([80, 113], egui::Color32::GREEN));
    for idx in 0..40 {
        let tex = ctx.load_texture(
            format!("large-folder-source-{idx}"),
            pixels.clone(),
            egui::TextureOptions::LINEAR,
        );

        app.fs_cache.insert(
            idx,
            FsCacheEntry::Static {
                preview: None,
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels: pixels.clone(),
                source_dims: Some([80, 113]),
                load_seq: 1,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::None);
    }
    app
}

#[test]
fn plain_folder_continuous_ten_thousand_offscreen_identity_work_is_bounded() {
    let ctx = egui::Context::default();
    let mut app = synthetic_large_folder(&ctx);
    let (units, _) = app.continuous_reading_units_and_pos(0).unwrap();
    assert_eq!(units.len(), 10_000);
    CONTINUOUS_RETAINED_IDENTITY_BUILDS.with(|count| count.set(0));
    for unit in &units {
        assert!(app.retained_continuous_measurement_sources(unit).is_none());
    }
    CONTINUOUS_RETAINED_IDENTITY_BUILDS.with(|count| assert_eq!(count.get(), 0));
    for unit in units.iter().take(40) {
        app.remember_continuous_measurement(unit, false);
    }
    let retained = app.spread_display_units_cache.continuous_measurements.len();
    assert_eq!(retained, 40);
    CONTINUOUS_RETAINED_IDENTITY_BUILDS.with(|count| count.set(0));
    for (idx, unit) in units.iter().enumerate() {
        assert_eq!(
            app.retained_continuous_measurement_sources(unit).is_some(),
            idx < retained
        );
    }
    CONTINUOUS_RETAINED_IDENTITY_BUILDS.with(|count| assert_eq!(count.get(), retained));
    let mut placeholders = units.clone();
    for unit in &mut placeholders {
        unit.presentation.clear();
    }
    CONTINUOUS_RETAINED_IDENTITY_BUILDS.with(|count| count.set(0));
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1920.0, 1200.0));
    app.continuous_reading_layout_with_canonical(&ctx, rect, &placeholders, &units, 0, false)
        .unwrap();
    CONTINUOUS_RETAINED_IDENTITY_BUILDS.with(|count| assert!(count.get() <= retained));
}
