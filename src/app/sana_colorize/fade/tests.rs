//! Paint/fade ownership regressions: CPU egui output and fake Native leases only.
use super::*;
use crate::displayed_image_transform::{
    DisplayedImageTransformInput, FullscreenFitScaleLimits, RectPixelFit, ResolvedDisplayPlacement,
};
use crate::gpu_lanczos::{FullscreenPaintResource, FullscreenPaintSourceGeneration};
use std::time::Duration;

fn viewport_rect() -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0))
}

fn transform() -> DisplayedImageTransform {
    DisplayedImageTransform::resolve(DisplayedImageTransformInput {
        page_idx: 0,
        viewport_rect: viewport_rect(),
        source_size: egui::vec2(80.0, 120.0),
        texture_size: egui::vec2(80.0, 120.0),
        rotation: crate::rotation_db::Rotation::default(),
        mirror_x: false,
        free_rotation_rad: 0.0,
        content_bbox: None,
        fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::Legacy(
            crate::settings::FullscreenFitMode::Page,
        ),
        fit_scale_limits: FullscreenFitScaleLimits::default(),
        pixels_per_point: 1.0,
        placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
        pixel_fit: RectPixelFit::Texels,
    })
    .unwrap()
}

fn frame(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    mut draw: impl FnMut(&egui::Painter),
) -> egui::FullOutput {
    let mut raw = egui::RawInput {
        viewport_id: viewport,
        screen_rect: Some(viewport_rect()),
        ..Default::default()
    };
    raw.viewports.insert(
        viewport,
        egui::ViewportInfo {
            parent: (viewport != egui::ViewportId::ROOT).then_some(egui::ViewportId::ROOT),
            ..Default::default()
        },
    );
    crate::test_ui::headless_paint_output(ctx.run_pass(raw, |ctx| {
        ctx.root_ui(|root| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(root, |ui| draw(ui.painter()));
        });
    }))
}

fn pending(
    app: &mut App,
    ctx: &egui::Context,
    idx: usize,
    ticket: AiColorizeTicket,
) -> (FinalCompositeKey, FullscreenPaintPayload) {
    let mut params = crate::adjustment::AdjustParams::default();
    params.colorize.method = crate::colorize::ColorizeMethod::Ai;
    params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
    app.adjustment_page_params.insert(idx, params);
    let pixels = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY));
    let texture = ctx.load_texture(
        "ai_colorize_fade_pending",
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    let payload = FullscreenPaintResource::direct(texture.clone()).into();
    let mut entry = FinalCompositeEntry::raster(
        None,
        pixels.resolution(),
        pixels.clone(),
        texture,
        egui::TextureOptions::LINEAR,
        true,
    );
    entry.ai_colorize = AiColorizeOutcome::Pending {
        ticket,
        base: pixels,
    }
    .into();
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(idx),
        entry.source_size,
        app.effective_params(idx),
    );
    app.final_composite_cache.insert(key, entry);
    (key, payload)
}

fn fixture(
    ctx: &egui::Context,
) -> (
    crate::app::AppTestEnvForTest,
    Arc<SanaColorizeService>,
    FinalCompositeKey,
    FullscreenPaintPayload,
) {
    let mut app = crate::app::final_prepare::tests::app(ctx);
    app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.sana_colorize_addon
        .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
    let (service, ticket) =
        crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
    assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
    let (key, payload) = pending(&mut app, ctx, 0, ticket);
    (app, service, key, payload)
}

fn paint(
    app: &App,
    ctx: &egui::Context,
    payload: &FullscreenPaintPayload,
    transform: &DisplayedImageTransform,
    ordinary: bool,
) -> egui::FullOutput {
    frame(ctx, app.page_turn_destination().viewport, |painter| {
        payload.paint_texture(transform, painter, egui::Color32::WHITE);
        app.paint_ai_colorize_normal_overlay(0, payload, transform, painter, ordinary);
    })
}

fn publish_colored(
    app: &mut App,
    ctx: &egui::Context,
    key: FinalCompositeKey,
    fade: Box<AiColorizeFade>,
) -> FullscreenPaintPayload {
    let pixels = Arc::new(egui::ColorImage::filled(
        [80, 120],
        egui::Color32::LIGHT_RED,
    ));
    let texture = ctx.load_texture(
        "ai_colorize_fade_colored",
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    let payload = FullscreenPaintResource::direct(texture.clone()).into();
    let mut entry = FinalCompositeEntry::raster(
        None,
        pixels.resolution(),
        pixels,
        texture,
        egui::TextureOptions::LINEAR,
        true,
    );
    entry.ai_colorize_fade = Some(fade);
    app.final_composite_cache.insert(key, entry);
    payload
}

#[test]
fn ai_colorize_fade_requires_recent_ordinary_pending_paint_on_current_page() {
    for case in [
        "unpainted",
        "ordinary",
        "proxy",
        "source_reload_holdover",
        "continuous_holdover",
        "other_page",
        "stale",
        "not_pending",
    ] {
        let ctx = egui::Context::default();
        let (mut app, _service, key, payload) = fixture(&ctx);
        if case == "source_reload_holdover" {
            app.capture_final_effect_source_reload_holdover(0);
            assert!(app.fs_holdover_tex.is_some());
        }
        if case == "continuous_holdover" {
            let FullscreenPaintPayload::NormalResource(resource) = &payload else {
                unreachable!()
            };
            let generation = app.items_generation;
            app.continuous_page_transitions.insert(
                0,
                ContinuousPageTransition {
                    ai_applied: false,
                    texture: resource.clone(),
                    items_generation: generation,
                },
            );
        }
        if case != "unpainted" {
            let _ = paint(&app, &ctx, &payload, &transform(), case != "proxy");
        }
        if case == "other_page" {
            app.fullscreen_idx = Some(1);
        }
        if case == "stale" {
            for _ in 0..2 {
                let _ = frame(&ctx, app.page_turn_destination().viewport, |_| {});
            }
        }
        if case == "not_pending" {
            app.final_composite_cache.get_mut(&key).unwrap().ai_colorize =
                EntryAiColorize::NotApplicable;
        }
        let fade = app.take_ai_colorize_fade(&ctx, key, false);
        assert_eq!(fade.is_some(), case == "ordinary", "{case}");
        if let Some(fade) = fade {
            assert_eq!(fade.texture.id(), payload.source_texture_id());
            assert!(fade.scaled_output.is_none());
            assert!(!app.final_composite_cache.contains_key(&key));
        } else {
            assert!(
                app.final_composite_cache.contains_key(&key),
                "rejection retains the entry: {case}"
            );
        }
    }
}

#[test]
fn ai_colorize_fade_rejects_transparency_in_either_old_or_new_output() {
    for old_transparent in [false, true] {
        for new_transparent in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, _service, key, payload) = fixture(&ctx);
            app.final_composite_cache
                .get_mut(&key)
                .unwrap()
                .has_transparency = old_transparent;
            let _ = paint(&app, &ctx, &payload, &transform(), true);
            let fade = app.take_ai_colorize_fade(&ctx, key, new_transparent);
            assert_eq!(fade.is_some(), !old_transparent && !new_transparent);
        }
    }
}

fn install_child_viewport_renderer(ctx: &egui::Context) {
    ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(|ctx, mut viewport| {
        let mut raw = egui::RawInput {
            viewport_id: viewport.ids.this,
            screen_rect: Some(viewport_rect()),
            ..Default::default()
        };
        raw.viewports.insert(
            viewport.ids.this,
            egui::ViewportInfo {
                parent: Some(viewport.ids.parent),
                ..Default::default()
            },
        );
        ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui))
            .drop_without_applying_deltas();
    });
}

fn show_child(ctx: &egui::Context, child: egui::ViewportId, mut draw: impl FnMut(&egui::Painter)) {
    ctx.show_viewport_immediate(child, egui::ViewportBuilder::default(), |ui, _| {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| draw(ui.painter()));
    });
}

#[test]
fn ai_colorize_fade_uses_destination_viewport_frames_and_rejects_other_viewport_paint() {
    for wrong_viewport in [false, true] {
        let ctx = egui::Context::default();
        install_child_viewport_renderer(&ctx);
        let (mut app, _service, key, payload) = fixture(&ctx);
        app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        let destination = app.page_turn_destination().viewport;
        assert_ne!(destination, egui::ViewportId::ROOT);
        for _ in 0..8 {
            let _ = frame(&ctx, egui::ViewportId::ROOT, |_| {});
        }
        // Register and render the child through the same immediate-viewport
        // nesting as the product, rather than inserting only RawInput metadata.
        let _ = frame(&ctx, egui::ViewportId::ROOT, |root| {
            show_child(&ctx, destination, |child| {
                if !wrong_viewport {
                    payload.paint_texture(&transform(), child, egui::Color32::WHITE);
                    app.paint_ai_colorize_normal_overlay(0, &payload, &transform(), child, true);
                }
            });
            if wrong_viewport {
                payload.paint_texture(&transform(), root, egui::Color32::WHITE);
                app.paint_ai_colorize_normal_overlay(0, &payload, &transform(), root, true);
            }
        });
        let EntryAiColorize::Pending { last_drawn, .. } =
            &app.final_composite_cache[&key].ai_colorize
        else {
            unreachable!()
        };
        assert_eq!(
            last_drawn.get().unwrap().0,
            if wrong_viewport {
                egui::ViewportId::ROOT
            } else {
                destination
            }
        );
        assert!(ctx.viewport_registration(destination).is_some());
        assert!(
            ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT)
                > ctx.cumulative_frame_nr_for(destination) + 1
        );
        let mut accepted = None;
        let _ = frame(&ctx, egui::ViewportId::ROOT, |_| {
            accepted = Some(app.take_ai_colorize_fade(&ctx, key, false).is_some());
            show_child(&ctx, destination, |_| {});
        });
        assert_eq!(accepted, Some(!wrong_viewport));
    }
}

#[test]
fn ai_colorize_fade_checks_destination_before_reading_its_frame() {
    let ctx = egui::Context::default();
    let (mut app, _service, key, payload) = fixture(&ctx);
    let _ = paint(&app, &ctx, &payload, &transform(), true);
    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
    let destination = app.page_turn_destination().viewport;
    assert!(ctx.viewport_registration(destination).is_none());
    let EntryAiColorize::Pending { last_drawn, .. } = &app.final_composite_cache[&key].ai_colorize
    else {
        unreachable!()
    };
    assert_eq!(last_drawn.get().unwrap().0, egui::ViewportId::ROOT);
    // No child was ever drawn. Looking up its frame before rejecting the
    // mismatched ROOT paint would reproduce the original debug assertion.
    assert!(app.take_ai_colorize_fade(&ctx, key, false).is_none());
    assert!(app.final_composite_cache.contains_key(&key));
}

#[test]
fn ai_colorize_fade_accepts_current_and_previous_destination_frame() {
    for previous in [false, true] {
        let ctx = egui::Context::default();
        install_child_viewport_renderer(&ctx);
        let (mut app, _service, key, payload) = fixture(&ctx);
        app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        let destination = app.page_turn_destination().viewport;
        let mut fade = None;
        let _ = frame(&ctx, egui::ViewportId::ROOT, |_| {
            show_child(&ctx, destination, |child| {
                payload.paint_texture(&transform(), child, egui::Color32::WHITE);
                app.paint_ai_colorize_normal_overlay(0, &payload, &transform(), child, true);
                if !previous {
                    fade = app.take_ai_colorize_fade(&ctx, key, false);
                }
            });
        });
        if previous {
            let _ = frame(&ctx, egui::ViewportId::ROOT, |_| {
                fade = app.take_ai_colorize_fade(&ctx, key, false);
                show_child(&ctx, destination, |_| {});
            });
        }
        let fade =
            fade.expect("the destination was actually painted in this or its previous frame");
        assert_eq!(fade.texture.id(), payload.source_texture_id());
    }
}

#[test]
fn ai_colorize_fade_draw_request_change_marks_ended_until_next_cleanup() {
    for changed in ["transform", "clip", "smoothing", "anime_limit"] {
        let ctx = egui::Context::default();
        let (mut app, _service, key, old) = fixture(&ctx);
        let original = transform();
        let _ = paint(&app, &ctx, &old, &original, true);
        let fade = app.take_ai_colorize_fade(&ctx, key, false).unwrap();
        let colored = publish_colored(&mut app, &ctx, key, fade);
        let actual = if changed == "transform" {
            original.translated_by(egui::vec2(1.0, 0.0))
        } else {
            original
        };
        if changed == "smoothing" {
            app.settings.downscale_smoothing_percent =
                app.settings.downscale_smoothing_percent.wrapping_add(1);
        }
        if changed == "anime_limit" {
            app.settings.anime_upscale_source_limit =
                crate::settings::AnimeUpscaleSourceLimit::Unlimited;
        }
        let _ = frame(&ctx, app.page_turn_destination().viewport, |painter| {
            let painter = if changed == "clip" {
                painter.with_clip_rect(viewport_rect().shrink(1.0))
            } else {
                painter.clone()
            };
            app.paint_ai_colorize_normal_overlay(0, &colored, &actual, &painter, true);
        });
        assert!(
            app.final_composite_cache[&key]
                .ai_colorize_fade
                .as_ref()
                .unwrap()
                .ended
                .get(),
            "{changed}"
        );
        app.clean_ai_colorize_fades(Instant::now());
        assert!(
            app.final_composite_cache[&key].ai_colorize_fade.is_none(),
            "{changed}"
        );
    }
}

fn has_tinted_texture(shape: &egui::Shape, texture: egui::TextureId) -> bool {
    match shape {
        egui::Shape::Vec(shapes) => shapes
            .iter()
            .any(|shape| has_tinted_texture(shape, texture)),
        egui::Shape::Mesh(mesh) => {
            mesh.texture_id == texture && mesh.vertices.iter().any(|vertex| vertex.color.a() < 255)
        }
        _ => false,
    }
}

#[test]
fn ai_colorize_fade_paints_old_texture_over_new_identity_and_expires_without_sleep() {
    let ctx = egui::Context::default();
    let (mut app, _service, key, old) = fixture(&ctx);
    let view = transform();
    let _ = paint(&app, &ctx, &old, &view, true);
    let mut fade = app.take_ai_colorize_fade(&ctx, key, false).unwrap();
    fade.started_at = Instant::now() - Duration::from_millis(100);
    let started = fade.started_at;
    let colored = publish_colored(&mut app, &ctx, key, fade);
    assert_ne!(old.source_texture_id(), colored.source_texture_id());
    let output = paint(&app, &ctx, &colored, &view, true);
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| has_tinted_texture(&shape.shape, old.source_texture_id()))
    );
    assert!(
        !app.final_composite_cache[&key]
            .ai_colorize_fade
            .as_ref()
            .unwrap()
            .ended
            .get()
    );
    app.clean_ai_colorize_fades(started + Duration::from_millis(374));
    assert!(app.final_composite_cache[&key].ai_colorize_fade.is_some());
    app.clean_ai_colorize_fades(started + Duration::from_millis(376));
    assert!(app.final_composite_cache[&key].ai_colorize_fade.is_none());
}

#[test]
fn ai_colorize_fade_vram_counts_old_managed_and_native_allocations_until_cleanup() {
    use crate::vram_budget::VramSubsystem;
    let ctx = egui::Context::default();
    let (mut app, _service, key, old) = fixture(&ctx);
    let _ = paint(&app, &ctx, &old, &transform(), true);
    let mut fade = app.take_ai_colorize_fade(&ctx, key, false).unwrap();
    let native = crate::gpu_lanczos::test_native_resource(
        FullscreenPaintResource::resampleable(
            0,
            fade.texture.clone(),
            FullscreenPaintSourceGeneration {
                items: 41,
                input: 1,
            },
        ),
        [40, 60],
    );
    fade.scaled_output = native.lanczos_output().cloned();
    let _ = publish_colored(&mut app, &ctx, key, fade);
    let fade = app
        .final_composite_cache
        .get_mut(&key)
        .unwrap()
        .ai_colorize_fade
        .take()
        .unwrap();
    let without = app.vram_accounting_snapshot();
    let expiry = fade.started_at + Duration::from_millis(376);
    app.final_composite_cache
        .get_mut(&key)
        .unwrap()
        .ai_colorize_fade = Some(fade);
    let with = app.vram_accounting_snapshot();
    assert_eq!(
        with.subsystem_texels(VramSubsystem::FinalCompositeCache)
            - without.subsystem_texels(VramSubsystem::FinalCompositeCache),
        80 * 120
    );
    assert_eq!(
        with.subsystem_texels(VramSubsystem::LanczosOutputs)
            - without.subsystem_texels(VramSubsystem::LanczosOutputs),
        40 * 60
    );
    assert_eq!(with.total_texels - without.total_texels, 80 * 120 + 40 * 60);
    app.clean_ai_colorize_fades(expiry);
    assert_eq!(app.vram_accounting_snapshot(), without);
}

#[cfg(windows)]
#[test]
fn ai_colorize_fade_take_and_cleanup_do_not_mutate_parked_sibling() {
    let ctx = egui::Context::default();
    let (mut app, _service, key, old) = fixture(&ctx);
    let (_, ticket) = crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
    let mut sibling_key = None;
    let sibling = app.build_window_context_for_test(1020002, |owner| {
        owner.items = vec![GridItem::Image("C:/ai-colorize-fade/sibling.png".into())];
        owner.fullscreen_idx = Some(0);
        let (key, payload) = pending(owner, &ctx, 0, ticket);
        let _ = paint(owner, &ctx, &payload, &transform(), true);
        let mut fade = owner.take_ai_colorize_fade(&ctx, key, false).unwrap();
        fade.started_at = Instant::now() - Duration::from_secs(1);
        let _ = publish_colored(owner, &ctx, key, fade);
        sibling_key = Some(key);
    });
    let sibling_key = sibling_key.unwrap();
    let identity = app
        .with_viewer_context_ref(sibling, |context| {
            let entry = &context.texture_caches().final_composite_cache[&sibling_key];
            let fade = entry.ai_colorize_fade.as_ref().unwrap();
            (entry.texture.id(), fade.texture.id(), fade.started_at)
        })
        .unwrap();
    let _ = paint(&app, &ctx, &old, &transform(), true);
    let fade = app.take_ai_colorize_fade(&ctx, key, false).unwrap();
    let _ = publish_colored(&mut app, &ctx, key, fade);
    app.clean_ai_colorize_fades(Instant::now() + Duration::from_secs(1));
    assert!(app.final_composite_cache[&key].ai_colorize_fade.is_none());
    app.with_viewer_context_ref(sibling, |context| {
        let caches = context.texture_caches();
        assert_eq!(caches.final_composite_cache.len(), 1);
        let entry = &caches.final_composite_cache[&sibling_key];
        let fade = entry.ai_colorize_fade.as_ref().unwrap();
        assert_eq!(
            (entry.texture.id(), fade.texture.id(), fade.started_at),
            identity
        );
        assert!(!fade.ended.get());
    })
    .unwrap();
}

#[cfg(windows)]
fn install_owned_native_fade(
    app: &mut App,
    ctx: &egui::Context,
    key: FinalCompositeKey,
    payload: FullscreenPaintPayload,
) -> (
    std::sync::Weak<crate::gpu_lanczos::LanczosOutput>,
    egui::TextureId,
) {
    let _ = paint(app, ctx, &payload, &transform(), true);
    let mut fade = app.take_ai_colorize_fade(ctx, key, false).unwrap();
    let old_texture = fade.texture.id();
    let native = crate::gpu_lanczos::test_native_resource(
        FullscreenPaintResource::resampleable(
            0,
            fade.texture.clone(),
            FullscreenPaintSourceGeneration {
                items: app.items_generation,
                input: 1,
            },
        ),
        [40, 60],
    );
    let output = native.lanczos_output().unwrap();
    let weak = Arc::downgrade(output);
    fade.scaled_output = Some(Arc::clone(output));
    let _ = publish_colored(app, ctx, key, fade);
    // No external handle/lease may hide whether the context releases its owner.
    drop(native);
    drop(payload);
    (weak, old_texture)
}

#[cfg(windows)]
#[test]
fn ai_colorize_fade_context_close_releases_owned_resources_without_changing_sibling() {
    use crate::app::viewer_context_registry::ContextResidence;
    use crate::vram_budget::VramSubsystem;
    for terminal_retire in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service, sibling_key, sibling_payload) = fixture(&ctx);
        let (sibling_native, sibling_old) =
            install_owned_native_fade(&mut app, &ctx, sibling_key, sibling_payload);
        let sibling_entry = &app.final_composite_cache[&sibling_key];
        let sibling_pixels = sibling_entry.pixels.clone();
        let sibling_identity = (
            sibling_entry.texture.id(),
            sibling_entry.ai_colorize_fade.as_ref().unwrap().started_at,
        );
        let mut retired_native = None;
        let mut retired_texture = None;
        let victim = app.build_window_context_for_test(1020004, |owner| {
            owner.items = vec![GridItem::Image("C:/ai-colorize-fade/close.png".into())];
            owner.fullscreen_idx = Some(0);
            owner.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
            let (_service, ticket) =
                crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
            let (key, payload) = pending(owner, &ctx, 0, ticket);
            let (native, texture) = install_owned_native_fade(owner, &ctx, key, payload);
            retired_native = Some(native);
            retired_texture = Some(texture);
        });
        let retired_native = retired_native.unwrap();
        let retired_texture = retired_texture.unwrap();
        let before = app.vram_accounting_snapshot();
        assert!(retired_native.upgrade().is_some());
        assert!(ctx.tex_manager().read().meta(retired_texture).is_some());
        if terminal_retire {
            // Exercise Retiring -> bundle Drop directly, with live fade fields.
            app.retire_context(victim, "ai_colorize_fade_close_test", |_| ())
                .unwrap();
            assert_eq!(
                app.viewer_context_residence(victim),
                ContextResidence::Retired
            );
        } else {
            // Normal fullscreen exit clears only the mounted owner's pipeline.
            app.with_viewer_context_state(victim, |owner| owner.close_fullscreen())
                .unwrap();
            app.with_viewer_context_ref(victim, |context| {
                let caches = context.texture_caches();
                assert!(caches.final_composite_cache.is_empty());
                assert!(caches.final_effect_pending.is_empty());
            })
            .unwrap();
        }
        assert!(
            retired_native.upgrade().is_none(),
            "the owner's Native lease must be released"
        );
        assert!(
            ctx.tex_manager().read().meta(retired_texture).is_none(),
            "the owner's old managed texture must be released"
        );
        let after = app.vram_accounting_snapshot();
        assert_eq!(
            before.subsystem_texels(VramSubsystem::LanczosOutputs)
                - after.subsystem_texels(VramSubsystem::LanczosOutputs),
            40 * 60
        );
        let sibling_entry = &app.final_composite_cache[&sibling_key];
        let sibling_fade = sibling_entry.ai_colorize_fade.as_ref().unwrap();
        assert!(Arc::ptr_eq(&sibling_entry.pixels, &sibling_pixels));
        assert_eq!(
            (sibling_entry.texture.id(), sibling_fade.started_at),
            sibling_identity
        );
        assert_eq!(sibling_fade.texture.id(), sibling_old);
        assert!(sibling_native.upgrade().is_some());
        assert!(ctx.tex_manager().read().meta(sibling_old).is_some());
    }
}

#[test]
fn ai_colorize_pending_actual_single_and_spread_draw_record_normal_paint() {
    use crate::settings::SpreadMode;
    use crate::ui_fullscreen::page_turn_submission_tests::{
        draw_current_without_sources, frame as draw_frame, install_presentation,
    };
    for mode in [SpreadMode::Single, SpreadMode::Rtl, SpreadMode::Ltr] {
        for animation in [false, true] {
            let ctx = egui::Context::default();
            install_presentation(&ctx);
            let (mut app, _service, key, _) = fixture(&ctx);
            app.spread_mode = mode;
            app.settings.page_turn_animation_enabled = animation;
            let mut keys = vec![key];
            let mut other_service = None;
            if mode.is_spread() {
                let (service, ticket) =
                    crate::ai::sana_colorize::service::test_ticket_for_test(TicketState::Waiting);
                other_service = Some(service);
                keys.push(pending(&mut app, &ctx, 1, ticket).0);
            }
            let expected_viewport = app.page_turn_destination().viewport;
            let _ = draw_frame(&ctx, |ui, ctx| {
                draw_current_without_sources(&mut app, ui, ctx);
            });
            for key in keys {
                let EntryAiColorize::Pending {
                    last_drawn,
                    last_paint,
                    ..
                } = &app.final_composite_cache[&key].ai_colorize
                else {
                    panic!("the normal draw must retain the pending entry")
                };
                assert!(
                    last_paint.get().is_some(),
                    "mode={mode:?}, animation={animation}, idx={}",
                    key.edit_key.idx
                );
                let (viewport, drawn) = last_drawn
                    .get()
                    .expect("the real draw hook must record Pending");
                assert_eq!(viewport, expected_viewport);
                assert!(ctx.cumulative_frame_nr_for(viewport).saturating_sub(drawn) <= 1);
            }
            drop(other_service);
        }
    }
}
