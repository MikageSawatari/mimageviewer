//! Headless regression coverage through the continuous drawing owner.
use super::*;
use crate::app::sana_colorize::{AiColorizeConditions, EntryAiColorize};
use crate::colorize::{ColorizeMethod, ColorizeMode};

fn frame(
    app: &mut App,
    ctx: &egui::Context,
) -> (FsNavigatorTextureSources, Vec<String>, std::time::Duration) {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 1200.0));
    let mut sources = None;
    let idx = app.fullscreen_idx.unwrap();
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(rect),
            ..Default::default()
        },
        |ui| {
            sources = Some(app.draw_fs_continuous_reading(
                ui,
                ctx,
                rect,
                idx,
                false,
                FsPageTurnDecision::normal(),
            ));
        },
    );
    let mut text = Vec::new();
    for shape in &output.shapes {
        ai_status_text_lines(&shape.shape, &mut text);
    }
    let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    output.drop_without_applying_deltas();
    (sources.unwrap(), text, delay)
}

fn texture(sources: &FsNavigatorTextureSources, idx: usize) -> egui::TextureId {
    sources
        .pages
        .iter()
        .find(|page| page.idx() == idx)
        .expect("named page painted")
        .resource
        .source_texture_id()
}

#[test]
fn continuous_colorize_admitted_without_proxy_inputs_keeps_full_material() {
    for flow in [ReadingFlow::Horizontal, ReadingFlow::Vertical] {
        for missing_texture in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, mut params, _, old) =
                continuous_colorize_fixture(&ctx, flow, SpreadMode::Single);
            app.thumb_pixels.clear();
            if missing_texture {
                app.thumbnails.fill(ThumbnailState::Pending);
            }
            params.colorize.ai_mix = 60;
            app.copy_params_to_global(params);
            for _ in 0..3 {
                let (sources, text, delay) = frame(&mut app, &ctx);
                assert_eq!(sources.pages.len(), 3);
                assert!(!text.iter().any(|s| s.contains("読込中")), "{text:?}");
                for idx in 0..3 {
                    assert_eq!(texture(&sources, idx), old[idx]);
                    assert!(!app.vertical_reading_processed_texture_cached(idx));
                    assert!(!app.continuous_page_transitions.contains_key(&idx));
                }
                assert!(delay <= std::time::Duration::from_millis(16));
            }
        }
    }
}

pub(super) fn replace_full(app: &mut App, ctx: &egui::Context, idx: usize) {
    let params = app.effective_params(idx).clone();
    let pixels = Arc::new(egui::ColorImage::filled([160, 240], egui::Color32::RED));
    let tex = ctx.load_texture(
        format!("upscaled-{idx}"),
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    app.bind_display_texture_identity(&tex, app.item_id(idx));
    let key =
        app.final_composite_key_for_pixels(app.current_edit_result_key(idx), [80, 120], &params);
    let mut entry = crate::app::FinalCompositeEntry::raster(
        None,
        [80, 120],
        pixels,
        tex,
        egui::TextureOptions::LINEAR,
        true,
    );
    entry.ai_colorize_conditions = AiColorizeConditions::from_params(&params);
    entry.ai_colorize =
        EntryAiColorize::Applied(Arc::new(crate::ai::sana_colorize::AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![220, 110, 50],
        }));
    app.final_composite_cache.insert(key, entry);
}

fn rects(app: &App) -> Vec<(egui::Rect, egui::Rect)> {
    (0..3)
        .map(|idx| {
            let page = app
                .fullscreen_page_layout
                .page_by_idx(idx)
                .expect("named page laid out");
            (
                page.transform.paint_rect,
                page.transform.layout_full_image_rect,
            )
        })
        .collect()
}

#[test]
fn continuous_colorize_waiting_layout_keeps_upscaled_basis_and_gaps() {
    assert_waiting_layout(false);
}

#[test]
fn continuous_colorize_unknown_thumb_proxy_keeps_layout_through_cache_and_completion() {
    assert_waiting_layout(true);
}

fn assert_waiting_layout(keep_cpu_pixels: bool) {
    for flow in [ReadingFlow::Horizontal, ReadingFlow::Vertical] {
        for mode in [
            FullscreenFitMode::Original,
            FullscreenFitMode::SpecifiedScale,
        ] {
            for unknown_thumb in [false, true] {
                let ctx = egui::Context::default();
                let (mut app, mut params, _, _) =
                    continuous_colorize_fixture(&ctx, flow, SpreadMode::Single);
                app.settings.fullscreen_fit_mode = mode;
                app.settings.fullscreen_specified_scale =
                    crate::settings::FullscreenSpecifiedScale {
                        width: crate::settings::SpecifiedScaleAxisSetting::disabled(
                            crate::settings::SpecifiedScaleAxis::PercentTenths(1000),
                        ),
                        height: crate::settings::SpecifiedScaleAxisSetting::enabled(
                            crate::settings::SpecifiedScaleAxis::LogicalPixels(120),
                        ),
                    };
                for idx in 0..3 {
                    replace_full(&mut app, &ctx, idx);
                }
                frame(&mut app, &ctx);
                let before = rects(&app);
                app.continuous_page_transitions.clear();
                let old = app
                    .current_final_composite_material(2)
                    .unwrap()
                    .source_texture_id();
                app.thumb_pixels.clear();
                app.thumbnails.fill(ThumbnailState::Pending);
                if unknown_thumb || keep_cpu_pixels {
                    for idx in 0..3 {
                        let tex = ctx.load_texture(
                            format!("unknown-thumb-{idx}"),
                            egui::ColorImage::filled([4, 6], egui::Color32::GRAY),
                            egui::TextureOptions::LINEAR,
                        );
                        app.bind_display_texture_identity(&tex, app.item_id(idx));
                        if keep_cpu_pixels {
                            app.thumb_pixels.insert(
                                idx,
                                Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::GRAY)),
                            );
                        }
                        app.thumbnails[idx] = ThumbnailState::loaded_raster(
                            tex,
                            crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
                                evaluated_display_px: 6,
                            },
                            false,
                            6,
                            crate::source_coverage::SourceCoverage::FullSource,
                            None,
                            None,
                        );
                    }
                }
                params.colorize.ai_mix = 60;
                app.copy_params_to_global(params);
                for _ in 0..3 {
                    // Small pages fit together, so drawing may re-anchor to the
                    // centered page. The current page owns the processing slot.
                    let admitted = app.fullscreen_idx.unwrap();
                    assert_ne!(admitted, 2, "page two must stay waiting");
                    let (sources, text, _) = frame(&mut app, &ctx);
                    assert_eq!(texture(&sources, 2), old);
                    if keep_cpu_pixels {
                        let proxy = app
                            .cached_passthrough_material(admitted)
                            .expect("admitted proxy");
                        assert_eq!(texture(&sources, admitted), proxy.source_texture_id());
                        let cached = app.ensure_passthrough_material(&ctx, admitted).unwrap();
                        assert_eq!(cached.source_texture_id(), proxy.source_texture_id());
                        assert_eq!(cached.display_basis(), proxy.display_basis());
                    }
                    assert!(!text.iter().any(|s| s.contains("読込中")));
                    assert_eq!(
                        rects(&app),
                        before,
                        "{flow:?} {mode:?} unknown={unknown_thumb}"
                    );
                    assert_eq!(
                        app.fs_fit_payload_for_idx(2).unwrap().source_texture_id(),
                        old
                    );
                }
                for idx in 0..3 {
                    replace_full(&mut app, &ctx, idx);
                }
                frame(&mut app, &ctx);
                assert_eq!(rects(&app), before);
                app.reading_flow = ReadingFlow::Paged;
                app.continuous_page_transitions.clear();
                // The new complete output is now current; retire it and verify
                // that paged fit cannot expose the retained waiting-only output.
                let old_params = app.effective_params(2).clone();
                let mut new = old_params.clone();
                new.colorize.ai_mix = 70;
                app.adjustment_page_params.insert(2, new.clone());
                app.clear_caches_for_param_change(2, &old_params, &new);
                assert!(app.fs_fit_payload_for_idx(2).is_none_or(|p| {
                    p.source_texture_id()
                        != app
                            .continuous_waiting_colorize_material(2)
                            .unwrap()
                            .source_texture_id()
                }));
            }
        }
    }
}

#[test]
fn continuous_colorize_drawn_proxy_conditions_retire_only_changed_transitions() {
    for flow in [ReadingFlow::Horizontal, ReadingFlow::Vertical] {
        for route in 0..3 {
            for change in 0..4 {
                let ctx = egui::Context::default();
                let (mut app, mut params, _, _) =
                    continuous_colorize_fixture(&ctx, flow, SpreadMode::Single);
                let (v6, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
                    crate::ai::sana_colorize::service::TicketState::Waiting,
                    crate::ai::sana_colorize::input::AiColorizeInputKind::LightV6,
                );
                app.light_v6_colorize_addon.set_state_for_test(
                    crate::light_v6_colorize_addon::Snapshot::installed_for_test(1).state,
                );
                assert!(app.install_ai_colorize_service_for_kind_for_draw_test(
                    crate::ai::sana_colorize::input::AiColorizeInputKind::LightV6,
                    v6
                ));
                params.colorize.ai_mix = 60;
                app.copy_params_to_global(params.clone());
                let (sources, _, _) = frame(&mut app, &ctx);
                let proxy = texture(&sources, 0);
                assert_eq!(
                    app.cached_passthrough_material(0)
                        .unwrap()
                        .source_texture_id(),
                    proxy
                );
                assert!(app.continuous_page_transitions.contains_key(&0));
                // Only a transition remains: standard snapshot must include it.
                app.final_composite_cache.clear();
                let old = params.clone();
                match change {
                    0 => params.colorize.method = ColorizeMethod::LightV6Chroma,
                    1 => params.colorize.ai_tags.mood = 1,
                    2 => params.colorize.mode = ColorizeMode::Disabled,
                    _ => params.colorize.ai_mix = 70,
                }
                match route {
                    0 => app.copy_params_to_global(params),
                    1 => app.set_page_params(0, params),
                    _ => {
                        app.adjustment_page_params.insert(0, params.clone());
                        app.clear_caches_for_param_change(0, &old, &params);
                    }
                }
                assert_eq!(
                    app.continuous_page_transitions.contains_key(&0),
                    change == 3
                );
                if change != 3 {
                    // Make both siblings ready so the sole loading label can
                    // only belong to the named changed page, index zero.
                    replace_full(&mut app, &ctx, 1);
                    replace_full(&mut app, &ctx, 2);
                }
                let (sources, text, _) = frame(&mut app, &ctx);
                if change == 3 {
                    assert_eq!(texture(&sources, 0), proxy);
                } else {
                    assert!(
                        !sources
                            .pages
                            .iter()
                            .any(|p| p.resource.source_texture_id() == proxy)
                    );
                    // The disabled page paints a source; enabled new inference
                    // conditions explicitly wait, rather than passing vacuously.
                    if change == 2 {
                        assert_ne!(texture(&sources, 0), proxy);
                    } else {
                        assert_eq!(sources.pages.len(), 2);
                        assert!(sources.pages.iter().any(|p| p.idx() == 1));
                        assert!(sources.pages.iter().any(|p| p.idx() == 2));
                        assert_eq!(
                            text.iter().filter(|s| s.contains("読込中")).count(),
                            1,
                            "page 0 waits: {text:?}"
                        );
                    }
                }
            }
        }
    }
}

fn install_source(app: &mut App, ctx: &egui::Context, idx: usize) {
    let pixels = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY));
    let tex = ctx.load_texture(
        format!("source-{idx}"),
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    app.bind_display_texture_identity(&tex, app.item_id(idx));
    app.fs_cache.insert(
        idx,
        FsCacheEntry::Static {
            pdf_rerender_failures: Vec::new(),
            pdf_metadata: None,
            tex,
            pixels,
            source_dims: Some([80, 120]),
            load_seq: 1,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
}

fn reanchor(app: &mut App, ctx: &egui::Context, idx: usize) {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 1200.0));
    let (units, current) = app
        .continuous_reading_units_and_pos(app.fullscreen_idx.unwrap())
        .unwrap();
    let (_, _, offsets, _) = app
        .continuous_reading_layout(ctx, rect, &units, current, true)
        .unwrap();
    let pos = units
        .iter()
        .position(|unit| unit.anchor_idx == idx)
        .unwrap();
    let slice = units[pos].slice;
    app.reanchor_continuous_reading_viewer(
        ctx,
        &offsets,
        pos,
        idx,
        slice,
        crate::app::HistoryTrigger::UserChosen,
    );
    assert_eq!(app.fullscreen_idx, Some(idx));
}

#[test]
fn continuous_colorize_real_request_delayed_completion_preserves_proxy_on_reanchor() {
    let ctx = egui::Context::default();
    let (mut app, mut params, _, old) =
        continuous_colorize_fixture(&ctx, ReadingFlow::Vertical, SpreadMode::Single);
    params.colorize.ai_mix = 60;
    app.copy_params_to_global(params);
    install_source(&mut app, &ctx, 0);
    let hold = crate::app::final_prepare::tests::WorkerHold::new();
    let (sources, _, _) = frame(&mut app, &ctx);
    hold.entered();
    let request_key = *app
        .final_effect_pending
        .keys()
        .find(|k| k.edit_key.idx == 0)
        .expect("product recomposition requested");
    let proxy = texture(&sources, 0);
    assert_ne!(proxy, old[0]);
    for idx in [1, 2, 1] {
        reanchor(&mut app, &ctx, idx);
        let (sources, text, _) = frame(&mut app, &ctx);
        assert_eq!(texture(&sources, 0), proxy);
        assert!(app.final_effect_pending.contains_key(&request_key));
        assert!(!app.final_effect_cancelled_for_draw_test(&request_key));
        assert!(!text.iter().any(|s| s.contains("読込中")));
    }
    hold.release();
    crate::app::final_prepare::tests::wait_ready(&mut app, 0);
    // Production completion promotion, independently of the fixture insert tests.
    app.poll_final_effects(&ctx);
    reanchor(&mut app, &ctx, 0);
    frame(&mut app, &ctx);
    assert!(app.current_final_composite_is_complete(0));
    assert_ne!(
        app.current_final_composite_material(0)
            .unwrap()
            .source_texture_id(),
        proxy
    );
}

#[test]
fn continuous_colorize_resolved_page_still_repaints_deferred_pages() {
    let ctx = egui::Context::default();
    let (mut app, mut params, _, _) =
        continuous_colorize_fixture(&ctx, ReadingFlow::Vertical, SpreadMode::Single);
    params.colorize.ai_mix = 60;
    app.copy_params_to_global(params);
    // This selected page has no expensive final stage and finishes synchronously;
    // its siblings still need their colorized outputs rebuilt.
    let mut selected = app.effective_params(0).clone();
    selected.colorize.mode = ColorizeMode::Disabled;
    app.set_page_params(0, selected);
    for idx in 0..3 {
        install_source(&mut app, &ctx, idx);
    }
    // Drain egui's initial repaint requests. All raw sources are resident, so
    // neither cold UI setup nor raw loading can provide this frame's wakeup.
    for _ in 0..4 {
        ctx.run_ui(Default::default(), |_| {})
            .drop_without_applying_deltas();
    }
    assert!(app.fs_pending.is_empty());
    assert!(!app.vertical_reading_processed_texture_cached(0));
    let (sources, _, delay) = frame(&mut app, &ctx);
    assert!(app.vertical_reading_processed_texture_cached(0));
    assert!(app.current_final_composite_is_complete(0));
    assert_eq!(sources.pages.len(), 3);
    assert!(!app.vertical_reading_processed_texture_cached(1));
    assert!(app.continuous_waiting_colorize_material(1).is_some());
    assert!(app.fs_pending.is_empty());
    assert!(!continuous_reading_needs_repaint(
        false,
        false,
        ContinuousProcessedAttempt::Resolved
    ));
    assert!(continuous_reading_needs_repaint(
        false,
        true,
        ContinuousProcessedAttempt::Resolved
    ));
    assert!(delay <= std::time::Duration::from_millis(16));
}

#[test]
fn continuous_colorize_align_all_retires_only_changed_proxy_conditions() {
    for clear in [false, true] {
        for model_change in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, mut live, _, _) =
                continuous_colorize_fixture(&ctx, ReadingFlow::Vertical, SpreadMode::Single);
            live.colorize.ai_mix = 60;
            app.set_page_params(0, live.clone());
            let mut target = live.clone();
            if model_change {
                target.colorize.method = ColorizeMethod::LightV6Chroma;
            } else {
                target.colorize.ai_mix = 70;
            }
            // Establish a different default before drawing the page override.
            app.settings.global_preset = target.clone();
            let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
                crate::ai::sana_colorize::service::TicketState::Waiting,
                crate::ai::sana_colorize::input::AiColorizeInputKind::LightV6,
            );
            assert!(app.install_ai_colorize_service_for_kind_for_draw_test(
                crate::ai::sana_colorize::input::AiColorizeInputKind::LightV6,
                service
            ));
            let (sources, _, _) = frame(&mut app, &ctx);
            let proxy = texture(&sources, 0);
            assert_eq!(
                proxy,
                app.cached_passthrough_material(0)
                    .unwrap()
                    .source_texture_id()
            );
            assert!(app.continuous_page_transitions.contains_key(&0));
            if clear {
                app.clear_all_page_params();
            } else {
                app.apply_params_to_all_pages(target);
            }
            assert_eq!(
                app.continuous_page_transitions.contains_key(&0),
                !model_change
            );
            let (sources, text, _) = frame(&mut app, &ctx);
            if model_change {
                assert!(
                    !sources
                        .pages
                        .iter()
                        .any(|page| page.resource.source_texture_id() == proxy)
                );
                assert!(text.iter().any(|s| s.contains("読込中")), "{text:?}");
            } else {
                assert_eq!(texture(&sources, 0), proxy);
            }
        }
    }
}
