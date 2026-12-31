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
                preview: None,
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

fn script_997_assert_boundaries(app: &mut App, first: Option<bool>, last: Option<bool>) {
    let snapshot = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
    assert_eq!(snapshot.context, ScriptContext::FsImage);
    assert_eq!(
        snapshot.page.is_first, first,
        "{:?} {:?}",
        app.reading_flow, app.spread_mode
    );
    assert_eq!(
        snapshot.page.is_last, last,
        "{:?} {:?}",
        app.reading_flow, app.spread_mode
    );
}

fn script_997_continuous_fixture(
    ctx: &egui::Context,
    flow: ReadingFlow,
    mode: SpreadMode,
) -> (
    crate::app::AppTestEnvForTest,
    egui::Rect,
    Vec<Script997Source>,
) {
    let mut app = fixture(ctx, mode);
    #[cfg(windows)]
    {
        app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
        app.native_video_in_window_active = true;
        app.settings.video_in_window_mode = true;
        assert_eq!(
            app.fs_page_scroll_destination_viewport(),
            egui::ViewportId::ROOT
        );
    }
    let (dims, viewport) = if mode.is_split() {
        (
            [240, 120],
            if flow.is_horizontal() {
                egui::vec2(1200.0, 400.0)
            } else {
                egui::vec2(600.0, 1600.0)
            },
        )
    } else if flow.is_horizontal() {
        ([24, 120], egui::vec2(600.0, 400.0))
    } else if mode.is_spread() {
        // Portrait sources really form pairs. Their width-fitted height is
        // shorter than half this viewport, including the final two units.
        ([80, 90], egui::vec2(600.0, 1000.0))
    } else {
        ([120, 24], egui::vec2(600.0, 400.0))
    };
    app.items_generation += 1;
    app.items = (0..12)
        .map(|idx| GridItem::Image(PathBuf::from(format!("C:/script-997/{idx}.png"))))
        .collect();
    app.visible_indices = (0..12).collect();
    app.details_order = app.visible_indices.clone();
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 12];
    app.image_metas = vec![None; 12];
    app.reading_flow = flow;
    app.settings.operation_script_enabled = true;
    app.settings.fullscreen_fit_mode = if flow.is_horizontal() {
        FullscreenFitMode::Height
    } else {
        FullscreenFitMode::Width
    };
    app.settings.fullscreen_fit_no_upscale = false;
    app.settings.fullscreen_fit_no_downscale = false;
    app.settings.continuous_reading_gap_px = 0;
    app.settings.spread_page_gap_px = 0;
    app.settings.fullscreen_manual_nav_wrap = false;
    for idx in 0..12 {
        let pixels = Arc::new(egui::ColorImage::filled(dims, egui::Color32::LIGHT_BLUE));
        let tex = ctx.load_texture(
            format!("script-997-continuous-{idx}"),
            pixels.clone(),
            crate::app::DISPLAY_IMAGE_TEXTURE_OPTIONS,
        );
        app.fs_cache.insert(
            idx,
            FsCacheEntry::Static {
                preview: None,
                pdf_rerender_failures: Vec::new(),
                pdf_metadata: None,
                tex,
                pixels,
                source_dims: Some(dims),
                load_seq: 1,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::None);
        app.record_page_dims_for_spread(idx, (dims[0] as u32, dims[1] as u32));
    }
    app.reconcile_fullscreen_page_slice(0);
    let sources = script_997_source_assets(&app);
    (
        app,
        egui::Rect::from_min_size(egui::Pos2::ZERO, viewport),
        sources,
    )
}

struct Script997Source {
    idx: usize,
    tex: egui::TextureHandle,
    pixels: Arc<egui::ColorImage>,
    dims: Option<[usize; 2]>,
    load_seq: u64,
}

fn script_997_source_assets(app: &App) -> Vec<Script997Source> {
    app.fs_cache
        .iter()
        .map(|(&idx, entry)| {
            let FsCacheEntry::Static {
                tex,
                pixels,
                source_dims,
                load_seq,
                ..
            } = entry
            else {
                panic!("the fixture uses accepted still source assets");
            };
            Script997Source {
                idx,
                tex: tex.clone(),
                pixels: Arc::clone(pixels),
                dims: *source_dims,
                load_seq: *load_seq,
            }
        })
        .collect()
}

fn script_997_restore_source_assets(app: &mut App, sources: &[Script997Source]) {
    // Production prefetch legitimately evicts distant pages. The fixture has no
    // files/loader, so retain the accepted sources outside that cache and make
    // missing sources available before paint/seek. Never seed layout or proof.
    for source in sources {
        if !app.fs_cache.contains_key(&source.idx) {
            app.fs_cache.insert(
                source.idx,
                FsCacheEntry::Static {
                    tex: source.tex.clone(),
                    pixels: Arc::clone(&source.pixels),
                    source_dims: source.dims,
                    load_seq: source.load_seq,
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    pdf_metadata: None,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
        }
    }
}

fn script_997_destination_input(
    app: &App,
    ctx: &egui::Context,
    rect: egui::Rect,
) -> egui::RawInput {
    let viewport = app.fs_page_scroll_destination_viewport();
    if viewport != egui::ViewportId::ROOT {
        // Context::input outside a pass reads ROOT. Keep that real input's
        // viewport inventory current while the dedicated viewer stays alive.
        let mut root = egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        };
        root.viewports
            .insert(viewport, egui::ViewportInfo::default());
        crate::test_ui::headless_paint_output(ctx.run_pass(root, |_| {}))
            .drop_without_applying_deltas();
    }
    let mut raw = egui::RawInput {
        viewport_id: viewport,
        screen_rect: Some(rect),
        ..Default::default()
    };
    raw.viewports
        .insert(viewport, egui::ViewportInfo::default());
    raw
}

fn script_997_continuous_pass(
    app: &mut App,
    ctx: &egui::Context,
    rect: egui::Rect,
    sources: &[Script997Source],
) -> egui::FullOutput {
    script_997_restore_source_assets(app, sources);
    let raw = script_997_destination_input(app, ctx, rect);
    crate::test_ui::headless_paint_output(ctx.run_pass(raw, |ctx| {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(root_ui, |ui| {
                    app.draw_fs_continuous_reading(
                        ui,
                        ctx,
                        rect,
                        app.fullscreen_idx.unwrap(),
                        true,
                        FsPageTurnDecision::normal(),
                    );
                })
        });
    }))
}

fn script_997_draw_continuous(
    app: &mut App,
    ctx: &egui::Context,
    rect: egui::Rect,
    sources: &[Script997Source],
) {
    // The first pass may reanchor; later passes adopt the new anchor normally.
    // Only source pixels/dimensions are seeded, never layout or boundary proof.
    let mut previous = None;
    for pass in 0..4 {
        script_997_continuous_pass(app, ctx, rect, sources);
        let current = (
            app.fullscreen_idx,
            app.fullscreen_page_slice,
            app.fs_vertical_scroll,
        );
        if pass == 3 {
            assert_eq!(Some(current), previous, "reanchor must have settled");
        }
        previous = Some(current);
    }
    assert!(
        app.fullscreen_page_layout
            .displayed_pages()
            .next()
            .is_some()
    );
}

fn script_997_continuous_boundary_case(flow: ReadingFlow, mode: SpreadMode) {
    let ctx = egui::Context::default();
    let (mut app, rect, sources) = script_997_continuous_fixture(&ctx, flow, mode);
    script_997_assert_boundaries(&mut app, None, None);
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    script_997_assert_boundaries(&mut app, Some(true), Some(false));
    let anchor = app.fullscreen_idx.unwrap();
    let (units, _) = app.continuous_reading_units_and_pos(anchor).unwrap();
    if mode.is_spread() {
        assert!(
            units.iter().all(|unit| unit.presentation.len() == 2),
            "exercise real spreads"
        );
    }
    let record = app
        .fullscreen_page_layout
        .continuous_boundary
        .as_ref()
        .unwrap();
    assert_eq!(
        record.scroll_edges_for_test(),
        (true, false),
        "the stream must really scroll"
    );
    // Select a real interior unit through ordinary seeking; the stream's
    // origin can move on reanchor, so do not use an earlier cache's offsets.
    script_997_restore_source_assets(&mut app, &sources);
    app.seek_to_continuous_page_with_contract(
        &ctx,
        6,
        crate::fs_page_load_scheduler::FsPageLoadContract::Sequential,
    );
    script_997_assert_boundaries(&mut app, None, None);
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    script_997_assert_boundaries(&mut app, Some(false), Some(false));

    app.scroll_vertical_reading_by(&ctx, 1_000_000.0, crate::app::HistoryTrigger::UserChosen);
    script_997_assert_boundaries(&mut app, None, None);
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    script_997_assert_boundaries(&mut app, Some(false), Some(true));
    let record = app
        .fullscreen_page_layout
        .continuous_boundary
        .as_ref()
        .unwrap();
    assert_eq!(
        record.scroll_edges_for_test(),
        (false, true),
        "paint clamped to scroll end"
    );
    let anchor = app.fullscreen_idx.unwrap();
    let (units, pos) = app.continuous_reading_units_and_pos(anchor).unwrap();
    assert!(
        pos < units.len() - 1,
        "nearest unit is deliberately not the last unit"
    );
    if !mode.is_split() {
        assert_ne!(app.fullscreen_idx, Some(units.last().unwrap().anchor_idx));
    }

    app.scroll_vertical_reading_by(&ctx, -1_000_000.0, crate::app::HistoryTrigger::UserChosen);
    script_997_assert_boundaries(&mut app, None, None);
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    let record = app
        .fullscreen_page_layout
        .continuous_boundary
        .as_ref()
        .unwrap();
    assert_eq!(
        record.scroll_edges_for_test(),
        (true, false),
        "paint clamped to scroll start"
    );
    script_997_assert_boundaries(&mut app, Some(true), Some(false));
}

#[test]
fn script_997_continuous_single_and_spread_boundaries_include_scroll_edges() {
    for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
        for mode in [SpreadMode::Single, SpreadMode::Ltr, SpreadMode::Rtl] {
            script_997_continuous_boundary_case(flow, mode);
        }
    }
}

#[test]
fn script_997_continuous_split_boundaries_include_scroll_edges() {
    for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
        for mode in [SpreadMode::SplitLtr, SpreadMode::SplitRtl] {
            script_997_continuous_boundary_case(flow, mode);
        }
    }
}

#[test]
fn script_997_continuous_input_changes_need_another_paint() {
    for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
        for change in ["scroll", "zoom", "pan", "rotation", "flow", "anchor", "nav"] {
            let ctx = egui::Context::default();
            let (mut app, rect, sources) =
                script_997_continuous_fixture(&ctx, flow, SpreadMode::Ltr);
            script_997_draw_continuous(&mut app, &ctx, rect, &sources);
            script_997_assert_boundaries(&mut app, Some(true), Some(false));
            match change {
                "scroll" => app.scroll_vertical_reading_by(
                    &ctx,
                    40.0,
                    crate::app::HistoryTrigger::UserChosen,
                ),
                "zoom" => app.fs_zoom *= 1.25,
                "pan" => app.fs_pan += egui::vec2(1.0, 2.0),
                "rotation" => app.fs_free_rotation = 0.125,
                "flow" => {
                    app.reading_flow = if flow.is_horizontal() {
                        ReadingFlow::Vertical
                    } else {
                        ReadingFlow::Horizontal
                    }
                }
                "anchor" => app.fullscreen_idx = Some(6),
                "nav" => {
                    app.visible_indices = (0..10).collect();
                    app.details_order = app.visible_indices.clone();
                    app.viewer_navigation_caches.invalidate();
                }
                _ => unreachable!(),
            }
            script_997_assert_boundaries(&mut app, None, None);
            script_997_draw_continuous(&mut app, &ctx, rect, &sources);
            let snapshot = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
            assert!(snapshot.page.is_first.is_some(), "{flow:?} {change}");
            assert!(snapshot.page.is_last.is_some(), "{flow:?} {change}");
        }
    }
}

#[test]
fn script_997_continuous_page_changes_keep_last_painted_boundaries() {
    let ctx = egui::Context::default();
    let (mut app, rect, sources) =
        script_997_continuous_fixture(&ctx, ReadingFlow::Vertical, SpreadMode::Single);
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    let before = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
    let idx = app.fullscreen_idx.unwrap();
    let dims = match app.fs_cache.get_mut(&idx).unwrap() {
        FsCacheEntry::Static { source_dims, .. } => {
            let mut dims = source_dims.unwrap();
            dims[0] += 1;
            *source_dims = Some(dims);
            dims
        }
        _ => unreachable!(),
    };
    app.record_page_dims_for_spread(idx, (dims[0] as u32, dims[1] as u32));
    app.settings.fullscreen_fit_mode = FullscreenFitMode::Original;
    app.settings.continuous_reading_gap_px += 1;
    app.fs_info_panel.locked = !app.fs_info_panel.locked;
    let pending = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
    assert_eq!(
        (pending.page.is_first, pending.page.is_last),
        (before.page.is_first, before.page.is_last)
    );
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    let painted = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
    assert!(painted.page.is_first.is_some());
    assert!(painted.page.is_last.is_some());
}

#[test]
fn script_997_continuous_viewport_change_waits_for_another_paint() {
    for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
        let ctx = egui::Context::default();
        let (mut app, rect, sources) = script_997_continuous_fixture(&ctx, flow, SpreadMode::Ltr);
        script_997_draw_continuous(&mut app, &ctx, rect, &sources);
        script_997_assert_boundaries(&mut app, Some(true), Some(false));
        let resized = egui::Rect::from_min_size(rect.min, rect.size() + egui::vec2(40.0, 30.0));
        // Adopt a real viewport input pass, without drawing or clearing the old
        // page layout. Snapshot validation itself must reject that stale paint.
        let raw = script_997_destination_input(&app, &ctx, resized);
        let _output = crate::test_ui::headless_paint_output(ctx.run_pass(raw, |_| {}));
        script_997_assert_boundaries(&mut app, None, None);
        script_997_draw_continuous(&mut app, &ctx, resized, &sources);
        app.scroll_vertical_reading_by(&ctx, -1_000_000.0, crate::app::HistoryTrigger::UserChosen);
        script_997_draw_continuous(&mut app, &ctx, resized, &sources);
        script_997_assert_boundaries(&mut app, Some(true), Some(false));
    }
}

#[test]
fn script_997_paged_slideshow_boundaries_use_manual_mixed_navigation() {
    for mode in [
        SpreadMode::Single,
        SpreadMode::Ltr,
        SpreadMode::Rtl,
        SpreadMode::SplitLtr,
        SpreadMode::SplitRtl,
    ] {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx, mode);
        app.items[5] = GridItem::Video(PathBuf::from("C:/script-997/5.mp4"));
        app.items_generation += 1;
        app.settings.fullscreen_manual_nav_wrap = false;
        app.fullscreen_idx = Some(4);
        app.reconcile_fullscreen_page_slice(4);
        if let Some(direction) = app.split_direction_now() {
            app.set_fullscreen_page_slice_for_display_unit(direction.second());
        }
        assert_eq!(app.get_still_image_indices().last(), Some(&4));
        for playing in [true, false] {
            app.slideshow_playing = playing;
            frame(&ctx, |ui, ctx| {
                draw_current_without_sources(&mut app, ui, ctx)
            });
            script_997_assert_boundaries(&mut app, Some(false), Some(false));
            let target = match app.spread_page_nav(1) {
                FsPageNav::Delta(delta) => crate::ui_helpers::adjacent_page_navigation_idx(
                    &app.items,
                    app.current_reader_order(),
                    4,
                    delta,
                    false,
                ),
                FsPageNav::Target(idx) => Some(idx),
                FsPageNav::Split(step) => Some(step.source_idx),
                other => panic!("manual next must reach the video: {other:?}"),
            };
            assert_eq!(target, Some(5));
        }
    }
}

#[test]
fn script_997_paged_outside_nav_boundaries_match_delta_fallback_destinations() {
    for mode in [
        SpreadMode::Single,
        SpreadMode::Ltr,
        SpreadMode::Rtl,
        SpreadMode::SplitLtr,
        SpreadMode::SplitRtl,
    ] {
        for visible in [vec![0, 4, 5], vec![4, 5], vec![0, 1], vec![]] {
            let ctx = egui::Context::default();
            let mut app = fixture(&ctx, mode);
            app.settings.fullscreen_manual_nav_wrap = false;
            app.fullscreen_idx = Some(2);
            app.reconcile_fullscreen_page_slice(2);
            frame(&ctx, |ui, ctx| {
                draw_current_without_sources(&mut app, ui, ctx)
            });
            app.visible_indices = visible;
            app.details_order = app.visible_indices.clone();
            app.viewer_navigation_caches.invalidate();
            if mode.is_spread() {
                // Spread boundaries need normally adopted units; Single/Split
                // can resolve the Delta fallback directly from current memory.
                script_997_assert_boundaries(&mut app, None, None);
            }
            frame(&ctx, |ui, ctx| {
                draw_current_without_sources(&mut app, ui, ctx)
            });
            let snapshot = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
            assert_eq!(snapshot.context, ScriptContext::FsImage);
            assert!(!app.get_nav_indices().contains(&2));
            let mut boundary = [false; 2];
            for (slot, delta) in [-1, 1].into_iter().enumerate() {
                let FsPageNav::Delta(actual_delta) = app.spread_page_nav(delta) else {
                    panic!("outside-nav manual operation must take Delta fallback");
                };
                assert_eq!(actual_delta, delta);
                let target = crate::ui_helpers::adjacent_page_navigation_idx(
                    &app.items,
                    app.current_reader_order(),
                    2,
                    actual_delta,
                    false,
                );
                assert_eq!(
                    target,
                    if delta < 0 {
                        app.visible_indices
                            .iter()
                            .copied()
                            .filter(|&idx| idx < 2)
                            .max()
                    } else {
                        app.visible_indices
                            .iter()
                            .copied()
                            .filter(|&idx| idx > 2)
                            .min()
                    }
                );
                boundary[slot] = target.is_none();
            }
            assert_eq!(snapshot.page.is_first, Some(boundary[0]), "{mode:?}");
            assert_eq!(snapshot.page.is_last, Some(boundary[1]), "{mode:?}");
        }
    }
}

#[test]
fn script_997_continuous_current_endpoint_is_boundary_before_scroll_edge() {
    let ctx = egui::Context::default();
    let (mut app, rect, _) =
        script_997_continuous_fixture(&ctx, ReadingFlow::Vertical, SpreadMode::Single);
    let last = app.items.len() - 1;
    let dims = [120, 480];
    for idx in [0, last] {
        let pixels = Arc::new(egui::ColorImage::filled(dims, egui::Color32::LIGHT_BLUE));
        let tex = ctx.load_texture(
            format!("script-997-tall-endpoint-{idx}"),
            pixels.clone(),
            crate::app::DISPLAY_IMAGE_TEXTURE_OPTIONS,
        );
        let FsCacheEntry::Static {
            tex: previous_tex,
            pixels: previous_pixels,
            source_dims,
            load_seq,
            ..
        } = app.fs_cache.get_mut(&idx).unwrap()
        else {
            panic!("the fixture uses still image assets");
        };
        *previous_tex = tex;
        *previous_pixels = pixels;
        *source_dims = Some(dims);
        *load_seq += 1;
        app.record_page_dims_for_spread(idx, (dims[0] as u32, dims[1] as u32));
    }

    let sources = script_997_source_assets(&app);

    // Width fit gives each endpoint a 2400-point height in a 400-point
    // viewport. Centering the selected endpoint is strictly inside its range.
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    script_997_assert_boundaries(&mut app, Some(true), Some(false));
    assert_eq!(app.fullscreen_idx, Some(0));
    assert_eq!(app.fs_vertical_scroll, 0.0);
    let record = app
        .fullscreen_page_layout
        .continuous_boundary
        .as_ref()
        .unwrap();
    assert_eq!(record.scroll_edges_for_test(), (false, false));
    assert_eq!(record.unit_position_for_test().0, 0);
    let (_, position) = app.continuous_reading_units_and_pos(0).unwrap();
    assert_eq!(position, 0, "the nearest selected unit is the first");

    script_997_restore_source_assets(&mut app, &sources);
    app.seek_to_continuous_page_with_contract(
        &ctx,
        last,
        crate::fs_page_load_scheduler::FsPageLoadContract::Sequential,
    );
    assert_eq!(
        app.fullscreen_idx,
        Some(last),
        "ordinary image seek was accepted"
    );
    assert_eq!(app.fs_vertical_scroll, 0.0);
    script_997_assert_boundaries(&mut app, None, None);
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    script_997_assert_boundaries(&mut app, Some(false), Some(true));
    assert_eq!(app.fullscreen_idx, Some(last));
    assert_eq!(app.fs_vertical_scroll, 0.0);
    let record = app
        .fullscreen_page_layout
        .continuous_boundary
        .as_ref()
        .unwrap();
    assert_eq!(record.scroll_edges_for_test(), (false, false));
    let (painted_position, painted_count) = record.unit_position_for_test();
    assert_eq!(painted_position + 1, painted_count);
    let (units, position) = app.continuous_reading_units_and_pos(last).unwrap();
    assert_eq!(
        position,
        units.len() - 1,
        "the nearest selected unit is the last"
    );
}

#[test]
fn script_997_continuous_boundary_storage_is_independent_of_book_size() {
    let mut storage = Vec::new();
    for count in [12, 500] {
        let ctx = egui::Context::default();
        let (mut app, rect, _) =
            script_997_continuous_fixture(&ctx, ReadingFlow::Vertical, SpreadMode::Ltr);
        // Seed accepted source assets only. Layout, units and boundary record
        // are all built by the same real painter as the small-book cases.
        let FsCacheEntry::Static {
            pixels,
            source_dims,
            ..
        } = app.fs_cache.get(&0).unwrap()
        else {
            unreachable!()
        };
        let (pixels, dims) = (Arc::clone(pixels), source_dims.unwrap());
        for idx in app.items.len()..count {
            app.items.push(GridItem::Image(PathBuf::from(format!(
                "C:/script-997/{idx}.png"
            ))));
            app.thumbnails
                .push(crate::grid_item::ThumbnailState::Pending);
            app.image_metas.push(None);
            app.rotation_cache
                .insert(idx, crate::rotation_db::Rotation::None);
            let tex = ctx.load_texture(
                format!("script-997-large-book-{idx}"),
                Arc::clone(&pixels),
                crate::app::DISPLAY_IMAGE_TEXTURE_OPTIONS,
            );
            app.fs_cache.insert(
                idx,
                FsCacheEntry::Static {
                    tex,
                    pixels: Arc::clone(&pixels),
                    source_dims: Some(dims),
                    load_seq: 1,
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    pdf_metadata: None,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
            app.record_page_dims_for_spread(idx, (dims[0] as u32, dims[1] as u32));
        }
        app.items_generation += 1;
        app.visible_indices = (0..count).collect();
        app.details_order = app.visible_indices.clone();
        app.viewer_navigation_caches.invalidate();
        let sources = script_997_source_assets(&app);
        script_997_draw_continuous(&mut app, &ctx, rect, &sources);
        script_997_assert_boundaries(&mut app, Some(true), Some(false));
        let record = app
            .fullscreen_page_layout
            .continuous_boundary
            .as_ref()
            .unwrap();
        storage.push(record.owned_storage_bytes_for_test());
    }
    assert_eq!(
        storage[0], storage[1],
        "only the current two-page unit is owned by the record"
    );
}

#[test]
fn script_997_paged_split_rotation_retires_half_for_boundaries_before_next_paint() {
    for mode in [SpreadMode::SplitLtr, SpreadMode::SplitRtl] {
        for idx in [0, 5] {
            let ctx = egui::Context::default();
            let mut app = fixture(&ctx, mode);
            app.settings.fullscreen_manual_nav_wrap = false;
            app.fullscreen_idx = Some(idx);
            app.reconcile_fullscreen_page_slice(idx);
            let direction = app.split_direction_now().unwrap();
            let old_half = if idx == 0 {
                direction.second()
            } else {
                direction.first()
            };
            app.set_fullscreen_page_slice_for_display_unit(old_half);
            assert_page_state(&mut app, &ctx, idx, false, false);
            assert_eq!(app.fullscreen_page_slice, old_half);

            // Accept the new rotation metadata without another reconciliation
            // or paint. The previous half remains in the UI state for now.
            app.rotation_cache
                .insert(idx, crate::rotation_db::Rotation::Cw90);
            app.reconcile_spread_landscape_for_idx(idx);
            assert_eq!(app.fullscreen_page_slice, old_half);
            assert_eq!(
                app.peek_rotation(idx),
                Some(crate::rotation_db::Rotation::Cw90)
            );
            assert!(!app.page_is_landscape(idx, crate::rotation_db::Rotation::Cw90));
            let snapshot = app.collect_operation_script_snapshot(ScriptInputSurface::Viewer);
            assert_eq!(snapshot.page.is_first, Some(idx == 0), "{mode:?} idx={idx}");
            assert_eq!(snapshot.page.is_last, Some(idx == 5), "{mode:?} idx={idx}");
            for (delta, expected) in [(-1, snapshot.page.is_first), (1, snapshot.page.is_last)] {
                assert_eq!(
                    Some(matches!(
                        app.spread_page_nav(delta),
                        FsPageNav::Boundary { .. }
                    )),
                    expected,
                    "snapshot and manual navigation must share the accepted dimensions"
                );
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn script_997_continuous_destination_change_rejects_live_old_viewport_paint() {
    let ctx = egui::Context::default();
    let (mut app, rect, sources) =
        script_997_continuous_fixture(&ctx, ReadingFlow::Vertical, SpreadMode::Single);
    app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
    app.native_video_in_window_active = true;
    app.settings.video_in_window_mode = true;
    assert_eq!(
        app.fs_page_scroll_destination_viewport(),
        egui::ViewportId::ROOT
    );
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    script_997_assert_boundaries(&mut app, Some(true), Some(false));

    app.native_video_in_window_active = false;
    app.settings.video_in_window_mode = false;
    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
    let destination = app.fs_page_scroll_destination_viewport();
    assert_ne!(destination, egui::ViewportId::ROOT);
    let mut raw = egui::RawInput {
        screen_rect: Some(rect),
        ..Default::default()
    };
    raw.viewports
        .insert(destination, egui::ViewportInfo::default());
    let _output = crate::test_ui::headless_paint_output(ctx.run_pass(raw, |_| {}));
    assert!(ctx.input(|input| input.raw.viewports.contains_key(&egui::ViewportId::ROOT)));
    assert!(app.fullscreen_page_layout.continuous_boundary.is_some());
    script_997_assert_boundaries(&mut app, None, None);
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    script_997_assert_boundaries(&mut app, Some(true), Some(false));
}

#[test]
fn script_997_continuous_reanchor_records_boundaries_in_the_same_paint() {
    let ctx = egui::Context::default();
    let (mut app, rect, sources) =
        script_997_continuous_fixture(&ctx, ReadingFlow::Vertical, SpreadMode::Single);
    script_997_draw_continuous(&mut app, &ctx, rect, &sources);
    let before = app.fullscreen_idx;
    app.scroll_vertical_reading_by(&ctx, rect.height(), crate::app::HistoryTrigger::UserChosen);
    script_997_assert_boundaries(&mut app, None, None);
    let output = script_997_continuous_pass(&mut app, &ctx, rect, &sources);
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::epaint::Shape::Mesh(mesh)
            if !mesh.indices.is_empty() && sources.iter().any(|source| source.tex.id() == mesh.texture_id))
    }), "the same paint actually submitted a source image mesh");
    assert_ne!(app.fullscreen_idx, before, "the actual paint must reanchor");
    assert!(
        app.fullscreen_page_layout
            .displayed_pages()
            .next()
            .is_some(),
        "the paint retains its displayed transforms"
    );
    assert!(app.fullscreen_page_layout.continuous_boundary.is_some());
    script_997_assert_boundaries(&mut app, Some(false), Some(false));
}

#[test]
fn script_997_continuous_split_second_half_stays_stable_on_next_paint() {
    for flow in [ReadingFlow::Vertical, ReadingFlow::Horizontal] {
        for mode in [SpreadMode::SplitLtr, SpreadMode::SplitRtl] {
            let ctx = egui::Context::default();
            let (mut app, rect, sources) = script_997_continuous_fixture(&ctx, flow, mode);
            app.fullscreen_idx = Some(6);
            app.reconcile_fullscreen_page_slice(6);
            let second = app.split_direction_now().unwrap().second();
            app.set_fullscreen_page_slice_for_display_unit(second);
            script_997_continuous_pass(&mut app, &ctx, rect, &sources);
            script_997_assert_boundaries(&mut app, Some(false), Some(false));
            assert_eq!(app.fullscreen_page_slice, second);
            let before = (
                app.fullscreen_idx,
                app.fullscreen_page_slice,
                app.fs_vertical_scroll,
            );
            script_997_continuous_pass(&mut app, &ctx, rect, &sources);
            assert_eq!(
                (
                    app.fullscreen_idx,
                    app.fullscreen_page_slice,
                    app.fs_vertical_scroll
                ),
                before
            );
            script_997_assert_boundaries(&mut app, Some(false), Some(false));
            // An unnecessary same-half reanchor clears this cache even though
            // its index/slice/scroll remain unchanged. A stable paint retains it.
            assert!(
                app.slideshow_scroll_range_cache.is_some(),
                "{flow:?} {mode:?}"
            );
            assert!(
                app.fullscreen_page_layout
                    .displayed_pages()
                    .next()
                    .is_some()
            );
        }
    }
}
