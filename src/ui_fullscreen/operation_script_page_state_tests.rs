//! Snapshot regression through the ordinary composition builder and headless painter.
use super::page_turn_submission_tests::{
    draw_current_without_sources, frame, install_presentation,
};
use super::*;
use crate::app::operation_script_runtime::ScriptInputSurface;
use crate::operation_script::ScriptContext;

fn fixture(ctx: &egui::Context, mode: SpreadMode) -> crate::app::AppTestEnvForTest {
    install_presentation(ctx);
    let mut app = crate::app::setup_app_for_test();
    let folder = PathBuf::from("C:/script-997");
    app.items_generation += 1;
    app.items = (0..6)
        .map(|idx| GridItem::Image(folder.join(format!("{idx}.png"))))
        .collect();
    app.current_folder = Some(folder);
    app.visible_indices = (0..6).collect();
    app.details_order = app.visible_indices.clone();
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 6];
    app.image_metas = vec![None; 6];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
    app.spread_mode = mode;
    app.reading_flow = ReadingFlow::Paged;
    app.slideshow_playing = false;
    app.settings.page_turn_animation_enabled = false;
    app.settings.singleton_spread_first_enabled = false;
    app.settings.singleton_spread_last_enabled = false;
    app.settings.page_after_cover_alone_enabled = false;
    app.settings.last_page_alone_enabled = false;
    app.settings.final_cover_spread_enabled = true;
    app.settings.margin_fit_enabled = false;
    app.settings.still_seek_strip_visible = false;
    let dims = if mode.is_split() {
        [240, 120]
    } else {
        [80, 120]
    };
    for idx in 0..6 {
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::None);
        let pixels = Arc::new(egui::ColorImage::filled(dims, egui::Color32::LIGHT_BLUE));
        let tex = ctx.load_texture(
            format!("script-997-{idx}"),
            pixels.clone(),
            crate::app::DISPLAY_IMAGE_TEXTURE_OPTIONS,
        );
        app.fs_cache.insert(
            idx,
            FsCacheEntry::Static {
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels,
                source_dims: Some(dims),
                load_seq: 1,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        app.record_page_dims_for_spread(idx, (dims[0] as u32, dims[1] as u32));
    }
    app
}

fn assert_page_state(app: &mut App, ctx: &egui::Context, idx: usize, first: bool, last: bool) {
    app.fullscreen_idx = Some(idx);
    // Same composition adoption and painter used by the final-demand tests.
    // No unit token, complete-list proof or unit positions are injected.
    frame(ctx, |ui, ctx| draw_current_without_sources(app, ui, ctx));
    let snapshot = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
    assert_eq!(snapshot.context, ScriptContext::FsImage);
    assert_eq!(
        snapshot.page.is_first,
        Some(first),
        "{:?}, idx={idx}",
        app.spread_mode
    );
    assert_eq!(
        snapshot.page.is_last,
        Some(last),
        "{:?}, idx={idx}",
        app.spread_mode
    );
    let pages = app.operation_script_display_unit_indices(idx).unwrap();
    assert!(pages.contains(&idx));
}

#[test]
fn script_997_snapshot_page_boundaries_follow_drawn_single_and_spread_units() {
    for mode in [
        SpreadMode::Ltr,
        SpreadMode::Rtl,
        SpreadMode::LtrCover,
        SpreadMode::RtlCover,
        SpreadMode::Single,
    ] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx, mode);
        assert_page_state(&mut app, &ctx, 0, true, false);
        assert_page_state(&mut app, &ctx, 2, false, false);
        assert_page_state(&mut app, &ctx, 5, false, true);
        if !mode.has_cover() {
            // This missing proof is legitimate: no active policy requires it.
            // Before §1.997 resident reads returned None for Ltr/Rtl here.
            assert_eq!(
                app.spread_display_units_cache.complete_page_permutation,
                None
            );
        }
    }
}

#[test]
fn script_997_snapshot_split_boundaries_follow_known_dimensions_and_half() {
    for mode in [SpreadMode::SplitLtr, SpreadMode::SplitRtl] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx, mode);
        let direction = app.split_direction_now().unwrap();
        app.reconcile_fullscreen_page_slice(0);
        assert_eq!(app.fullscreen_page_slice, direction.first());
        assert_page_state(&mut app, &ctx, 0, true, false);
        app.set_fullscreen_page_slice_for_display_unit(direction.second());
        assert_page_state(&mut app, &ctx, 0, false, false);
        assert_page_state(&mut app, &ctx, 2, false, false);
        app.set_fullscreen_page_slice_for_display_unit(direction.first());
        assert_page_state(&mut app, &ctx, 5, false, false);
        app.set_fullscreen_page_slice_for_display_unit(direction.second());
        assert_page_state(&mut app, &ctx, 5, false, true);
    }
}

#[test]
fn script_997_snapshot_required_complete_proof_stays_unknown_until_normal_adoption() {
    let ctx = egui::Context::default();
    let mut app = fixture(&ctx, SpreadMode::LtrCover);
    // Ordinary unit building alone has not yet adopted the final-cover policy.
    let nav = app.get_nav_indices();
    app.build_spread_display_units_for_nav(&nav);
    assert_eq!(
        app.spread_display_units_cache.complete_page_permutation,
        None
    );
    let snapshot = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
    assert_eq!(snapshot.page.is_first, None);
    assert_eq!(snapshot.page.is_last, None);
    assert_eq!(app.operation_script_display_unit_indices(0), None);
    assert_eq!(
        app.spread_display_units_cache.complete_page_permutation,
        None
    );
    assert_page_state(&mut app, &ctx, 0, true, false);
    assert_eq!(
        app.spread_display_units_cache.complete_page_permutation,
        Some(true)
    );
}
