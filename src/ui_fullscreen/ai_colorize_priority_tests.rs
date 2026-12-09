//! Exercise the bulk-priority boundary through the real fullscreen dispatcher.
#![cfg(windows)]

use super::*;
use crate::ai::sana_colorize::service::{
    Priority, SanaColorizeService, SubscriptionPriority, TicketState, test_ticket_for_test,
    test_ticket_in_service_for_test,
};

fn pending_app(
    ctx: &egui::Context,
    mode: SpreadMode,
    flow: ReadingFlow,
) -> (
    crate::app::AppTestEnvForTest,
    Vec<Arc<SanaColorizeService>>,
    Vec<SubscriptionPriority>,
) {
    let mut app = page_turn_submission_tests::ready_app(ctx, mode);
    app.reading_flow = flow;
    app.native_video_in_window_active = true;
    app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
    app.settings.page_turn_animation_enabled = false;
    app.settings.fullscreen_fit_mode = FullscreenFitMode::Page;
    app.settings.fullscreen_navigator_visible = false;
    app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
    app.settings.fullscreen_processing_status_visible = false;
    app.settings.fullscreen_prefetch_status_visible = false;
    app.settings.still_seek_strip_visible = false;
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.sana_colorize_addon
        .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
    let mut params = crate::adjustment::AdjustParams::default();
    params.colorize.method = crate::colorize::ColorizeMethod::Ai;
    params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
    app.settings.global_preset = params.clone();
    for idx in 0..4 {
        app.adjustment_page_params.insert(idx, params.clone());
    }
    // Paged prefetch must retain every seeded entry. Continuous reading keeps
    // its three visible pages plus the fixed two-unit pad (four pages total).
    app.settings.prefetch_back = 4;
    app.settings.prefetch_forward = 4;
    app.settings.ai_upscale_prefetch_back = 4;
    app.settings.ai_upscale_prefetch_forward = 4;
    app.settings.continuous_reading_gap_px = 0;
    app.settings.fullscreen_fit_no_upscale = false;
    app.settings.fullscreen_fit_no_downscale = false;
    app.thumbnails = (0..4).map(|_| ThumbnailState::Pending).collect();
    if !flow.is_paged() {
        // Several pages, including one after the anchor, must be painted in the
        // same pass. The remaining pages must still be outside the viewport.
        app.fs_zoom = 0.45;
    }
    let mut services = Vec::new();
    let mut owners = Vec::new();
    let (service, first_ticket) = test_ticket_for_test(TicketState::Waiting);
    app.install_ai_colorize_service_for_draw_test(service.clone());
    app.reconcile_sana_colorize_service(ctx);
    for idx in 0..4 {
        let ticket = if idx == 0 {
            first_ticket.clone()
        } else {
            test_ticket_in_service_for_test(&service, TicketState::Waiting)
        };
        let owner = ticket.priority().clone();
        let FsCacheEntry::Static { tex, pixels, .. } = app.fs_cache.get(&idx).unwrap() else {
            panic!("ready fixture has raster pages");
        };
        let texture = tex.clone();
        let base = pixels.clone();
        app.bind_display_texture_identity(&texture, app.item_id(idx));
        let key = app.final_composite_key_for_pixels(
            app.current_edit_result_key(idx),
            base.size,
            app.effective_params(idx),
        );
        let mut entry = crate::app::FinalCompositeEntry::raster(
            None,
            base.size,
            base.clone(),
            texture,
            egui::TextureOptions::LINEAR,
            true,
        );
        // Seed ownership directly: the dispatcher and finish producers run,
        // while inference, model discovery and source-file decoding do not.
        entry.ai_colorize =
            crate::final_composite::AiColorizeOutcome::Pending { ticket, base }.into();
        app.final_composite_cache.insert(key, entry);
        services.push(service.clone());
        owners.push(owner);
    }
    assert!(app.fullscreen_embedded_still_active());
    app.take_ai_colorize_priority_full_scans_for_test();
    (app, services, owners)
}

fn rendered_pages(app: &App) -> Vec<usize> {
    app.fullscreen_page_layout
        .displayed_pages()
        .filter(|page| {
            page.transform
                .hit_rect
                .intersect(page.transform.viewport_rect)
                .is_positive()
        })
        .map(|page| page.transform.page_idx)
        .collect()
}

fn assert_one_scan_per_rendered_frame(mode: SpreadMode, flow: ReadingFlow, animation: bool) {
    let _input = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    install_fs_navigator_input_tracking(&ctx);
    let (mut app, _services, owners) = pending_app(&ctx, mode, flow);
    app.settings.page_turn_animation_enabled = animation;
    let mut previous_values = None;
    for frame in 0..2 {
        app.begin_ai_colorize_priority_lookups_for_test();
        let output = crate::test_ui::headless_paint_output(ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 900.0),
                )),
                time: Some(frame as f64 / 60.0),
                ..Default::default()
            },
            |ctx| ctx.root_ui(|root_ui| app.render_fullscreen_viewport(root_ui)),
        ));
        assert!(!output.shapes.is_empty());
        assert_eq!(
            app.take_ai_colorize_priority_full_scans_for_test(),
            1,
            "one real dispatcher pass must perform one complete priority scan"
        );
        let pages = rendered_pages(&app);
        assert_eq!(
            app.final_composite_cache.len(),
            owners.len(),
            "offscreen subscriptions must survive prefetch eviction"
        );
        assert!(
            pages.len() >= 2,
            "fixture must paint multiple pages: {pages:?}"
        );
        assert!(
            pages.len() < owners.len(),
            "fixture must retain offscreen pages"
        );
        if flow.is_paged() {
            assert_eq!(pages.len(), 2);
        } else {
            // Page fit gives height .45H, with zero gaps. Initial scroll is
            // clamped to align page zero's top, so pages 0/1/2 intersect H and
            // page three starts at 1.35H, outside the viewport.
            assert_eq!(pages.len(), 3);
        }
        for (idx, owner) in owners.iter().enumerate() {
            assert_eq!(
                owner.get(),
                if pages.contains(&idx) {
                    Priority::Display
                } else {
                    Priority::Background
                },
                "priority must reflect the completed layout: frame={frame}, idx={idx}"
            );
        }
        let mut reading = pages.clone();
        reading.sort_unstable();
        let values: Vec<_> = reading
            .iter()
            .map(|&idx| owners[idx].display_priority().unwrap())
            .collect();
        for (rank, value) in values.iter().enumerate() {
            assert_eq!(value.generation, values[0].generation);
            assert_eq!(value.rank, rank, "completed unit's reading order");
        }
        if let Some(previous) = previous_values {
            assert_eq!(values, previous);
        }
        previous_values = Some(values);
        let observations = app.take_ai_colorize_priority_lookups_for_test();
        assert!(
            !observations.is_empty(),
            "real material lookups after planning must run"
        );
        for (idx, planned, actual) in observations {
            if pages.contains(&idx) {
                assert_eq!(
                    planned,
                    owners[idx].display_priority(),
                    "page {idx} changed generation while drawing"
                );
                assert_eq!(
                    actual, planned,
                    "page {idx} published a different priority from its completed plan"
                );
            }
        }

        // Each ensure enters service reconciliation, finish production and
        // per-page promotion. Repeated individual reuse must not scan all jobs
        // and entries again after the dispatcher has committed the display unit.
        for _ in 0..2 {
            for &idx in &pages {
                assert!(app.ensure_final_composite_texture(&ctx, idx).is_some());
            }
        }
        assert_eq!(app.take_ai_colorize_priority_full_scans_for_test(), 0);
    }
}

#[test]
fn ai_colorize_spread_real_dispatcher_scans_priorities_once_per_frame() {
    crate::app::sana_colorize::with_ai_colorize_directml_available_for_test(|| {
        assert_one_scan_per_rendered_frame(SpreadMode::Ltr, ReadingFlow::Paged, false);
    });
}

#[test]
fn ai_colorize_continuous_real_dispatcher_scans_priorities_once_per_frame() {
    crate::app::sana_colorize::with_ai_colorize_directml_available_for_test(|| {
        assert_one_scan_per_rendered_frame(SpreadMode::Single, ReadingFlow::Vertical, false);
    });
}

#[test]
fn ai_colorize_spread_with_animation_keeps_both_display_owners_in_real_dispatcher() {
    crate::app::sana_colorize::with_ai_colorize_directml_available_for_test(|| {
        assert_one_scan_per_rendered_frame(SpreadMode::Ltr, ReadingFlow::Paged, true);
    });
}

#[test]
fn ai_colorize_rtl_spread_real_dispatcher_scans_priorities_once_per_frame() {
    crate::app::sana_colorize::with_ai_colorize_directml_available_for_test(|| {
        assert_one_scan_per_rendered_frame(SpreadMode::Rtl, ReadingFlow::Paged, false);
    });
}

#[test]
fn ai_colorize_continuous_completed_layout_promotes_from_top_with_one_scan() {
    crate::app::sana_colorize::with_ai_colorize_directml_available_for_test(|| {
        assert_one_scan_per_rendered_frame(SpreadMode::Single, ReadingFlow::Vertical, false);
    });
}

#[test]
fn ai_colorize_continuous_rows_keep_reading_order_with_unequal_image_heights() {
    for mode in [SpreadMode::Rtl, SpreadMode::Ltr] {
        let viewport = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(400.0, 400.0));
        let make = |idx: usize| VerticalReadingPage {
            occurrence: SpreadPageOccurrence::navigation(idx, idx / 2 * 2),
            rect: egui::Rect::from_min_size(
                egui::pos2(
                    if idx % 2 == 0 { 200.0 } else { 0.0 },
                    (idx / 2) as f32 * 160.0,
                ),
                egui::vec2(100.0, if idx % 2 == 0 { 120.0 } else { 20.0 }),
            ),
            content_bbox: None,
            unit_id: (idx / 2) as u32,
            singleton_placement: SingletonSpreadPlacement::Center,
        };
        let order = if mode == SpreadMode::Rtl {
            [1, 0, 3, 2]
        } else {
            [0, 1, 2, 3]
        };
        let pages: Vec<_> = order.into_iter().map(make).collect();
        assert_eq!(
            ai_colorize_continuous_unit_pages(&pages, viewport, 0, 0),
            vec![0, 1, 2, 3]
        );
        // The old center-y ordering would select page 1 before page 0.
        assert!(make(1).rect.center().y < make(0).rect.center().y);
    }
}

#[test]
fn ai_colorize_continuous_real_scroll_refreshes_retained_pages_from_top() {
    crate::app::sana_colorize::with_ai_colorize_directml_available_for_test(|| {
        let _input = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        install_fs_navigator_input_tracking(&ctx);
        let (mut app, _services, owners) =
            pending_app(&ctx, SpreadMode::Single, ReadingFlow::Vertical);
        let mut previous = 0;
        for frame in 0..2 {
            if frame == 1 {
                app.fs_vertical_scroll = app
                    .slideshow_scroll_range_cache
                    .expect("completed continuous range")
                    .2;
            }
            app.begin_ai_colorize_priority_lookups_for_test();
            let _output = crate::test_ui::headless_paint_output(ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 900.0),
                    )),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |ctx| ctx.root_ui(|root_ui| app.render_fullscreen_viewport(root_ui)),
            ));
            assert_eq!(app.take_ai_colorize_priority_full_scans_for_test(), 1);
            let pages = rendered_pages(&app);
            assert_eq!(
                pages,
                if frame == 0 {
                    vec![0, 1, 2]
                } else {
                    vec![1, 2, 3]
                }
            );
            let values: Vec<_> = pages
                .iter()
                .map(|&idx| owners[idx].display_priority().unwrap())
                .collect();
            assert!(values[0].generation > previous);
            previous = values[0].generation;
            for pair in values.windows(2) {
                assert_eq!(pair[0].generation, pair[1].generation);
                assert!(
                    pair[0].rank < pair[1].rank,
                    "scroll must not favor the new bottom page"
                );
            }
            let lookups = app.take_ai_colorize_priority_lookups_for_test();
            assert!(!lookups.is_empty());
            for (idx, planned, actual) in lookups {
                if pages.contains(&idx) {
                    assert_eq!(actual, planned);
                    assert_eq!(planned, owners[idx].display_priority());
                }
            }
        }
    });
}
