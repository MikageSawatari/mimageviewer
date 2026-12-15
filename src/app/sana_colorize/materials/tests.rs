//! Headless material boundaries: managed handles never reach a GPU renderer.
use super::*;
use crate::ai::sana_colorize::service::test_ticket_for_test;
use crate::colorize::{ColorizeMethod, ColorizeMode};
use crate::gpu_lanczos::FullscreenPaintResource;
use crate::settings::ReadingFlow;
use crate::ui_fullscreen::SpreadPair;

fn fixture(
    ctx: &egui::Context,
) -> (
    crate::app::AppTestEnvForTest,
    Arc<SanaColorizeService>,
    AiColorizeTicket,
) {
    let mut app = crate::app::final_prepare::tests::app(ctx);
    app.wgpu_render_state = None;
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.sana_colorize_addon
        .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
    let mut params = crate::adjustment::AdjustParams::default();
    params.colorize.method = ColorizeMethod::Ai;
    params.colorize.mode = ColorizeMode::AllImages;
    app.settings.global_preset = params.clone();
    app.adjustment_page_params.insert(0, params);
    app.rotation_cache
        .insert(0, crate::rotation_db::Rotation::None);
    let (service, ticket) = test_ticket_for_test(TicketState::Waiting);
    assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
    (app, service, ticket)
}

fn result(rgb: [u8; 3]) -> Arc<AiColorizeResult> {
    Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: rgb.to_vec(),
    })
}

fn pending(ticket: &AiColorizeTicket) -> EntryAiColorize {
    AiColorizeOutcome::Pending {
        ticket: ticket.clone(),
        base: Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY)),
    }
    .into()
}

fn terminals() -> [EntryAiColorize; 4] {
    [
        EntryAiColorize::Applied(result([220, 110, 50])),
        EntryAiColorize::Skipped(AiColorizeAvailability {
            kind: AiColorizeAvailabilityKind::NotInstalled,
            revision: 0,
        }),
        AiColorizeOutcome::Failed("fixture".into()).into(),
        EntryAiColorize::NotApplicable,
    ]
}

fn install_final(
    app: &mut App,
    ctx: &egui::Context,
    ai_colorize: EntryAiColorize,
    color: egui::Color32,
) -> (
    FinalCompositeKey,
    FullscreenPaintResource,
    Arc<egui::ColorImage>,
) {
    let pixels = Arc::new(egui::ColorImage::filled([80, 120], color));
    let texture = ctx.load_texture(
        "ai-colorize-material",
        pixels.clone(),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    app.bind_display_texture_identity(&texture, app.item_id(0));
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(0),
        pixels.resolution(),
        app.effective_params(0),
    );
    let mut entry = FinalCompositeEntry::raster(
        None,
        pixels.resolution(),
        pixels.clone(),
        texture,
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
        true,
    );
    entry.ai_colorize = ai_colorize;
    app.final_composite_cache.insert(key, entry);
    let resource = app.current_final_composite_material(0).unwrap();
    (key, resource, pixels)
}

fn install_thumbnail(app: &mut App, ctx: &egui::Context) -> Arc<egui::ColorImage> {
    let pixels = Arc::new(egui::ColorImage::filled([4, 6], egui::Color32::GRAY));
    let texture = ctx.load_texture(
        "ai-colorize-thumbnail",
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    app.bind_display_texture_identity(&texture, app.item_id(0));
    app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
    app.thumbnails[0] = ThumbnailState::loaded_raster(
        texture,
        crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
            evaluated_display_px: 6,
        },
        false,
        6,
        crate::source_coverage::SourceCoverage::FullSource,
        Some((80, 120)),
        None,
    );
    app.thumb_pixels.insert(0, pixels.clone());
    pixels
}

#[test]
fn ai_colorize_held_material_predicate_waits_only_for_pending_over_old_color() {
    let (_service, ticket) = test_ticket_for_test(TicketState::Waiting);
    let pending = pending(&ticket);
    assert!(!new_material_supersedes_held(&pending, true));
    assert!(new_material_supersedes_held(&pending, false));
    ticket.complete_for_test(TicketState::Ready(result([255, 0, 0])));
    assert!(
        !new_material_supersedes_held(&pending, true),
        "ticket completion is not finished pixels"
    );
    for terminal in terminals() {
        for held_applied in [false, true] {
            assert!(new_material_supersedes_held(&terminal, held_applied));
        }
    }
}

#[test]
fn ai_colorize_continuous_old_color_survives_pending_selection_observation_and_release() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx);
    app.reading_flow = ReadingFlow::Vertical;
    app.fs_vertical_cache_keep_set.insert(0);
    let (_, old, _) = install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(result([220, 110, 50])),
        egui::Color32::RED,
    );
    app.capture_final_effect_source_reload_holdover(0);
    assert!(app.continuous_page_transitions[&0].ai_applied);
    let (key, new, _) = install_final(&mut app, &ctx, pending(&ticket), egui::Color32::GRAY);
    assert_ne!(old.source_texture_id(), new.source_texture_id());
    app.observe_continuous_page_processed_texture(0, &new);
    app.capture_final_effect_source_reload_holdover(0);
    app.release_continuous_transition_for_final(key);
    assert_eq!(
        app.continuous_page_transition_texture(0)
            .unwrap()
            .source_texture_id(),
        old.source_texture_id()
    );
    assert_eq!(
        app.select_continuous_processed_material(0, Some(new.clone()))
            .unwrap()
            .source_texture_id(),
        old.source_texture_id()
    );

    let items_generation = app.items_generation;
    for terminal in terminals() {
        app.final_composite_cache.get_mut(&key).unwrap().ai_colorize = terminal;
        app.continuous_page_transitions.insert(
            0,
            ContinuousPageTransition {
                ai_applied: true,
                texture: old.clone(),
                items_generation,
            },
        );
        assert_eq!(
            app.select_continuous_processed_material(0, Some(new.clone()))
                .unwrap()
                .source_texture_id(),
            new.source_texture_id()
        );
        app.final_composite_cache.get_mut(&key).unwrap().complete = false;
        app.release_continuous_transition_for_final(key);
        assert!(app.continuous_page_transitions.contains_key(&0));
        app.final_composite_cache.get_mut(&key).unwrap().complete = true;
        app.release_continuous_transition_for_final(key);
        assert!(!app.continuous_page_transitions.contains_key(&0));
        app.continuous_page_transitions.insert(
            0,
            ContinuousPageTransition {
                ai_applied: true,
                texture: old.clone(),
                items_generation,
            },
        );
        app.observe_continuous_page_processed_texture(0, &new);
        assert!(!app.continuous_page_transitions.contains_key(&0));
    }
}

#[test]
fn ai_colorize_source_reload_holds_old_color_until_terminal_replacement() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx);
    let (_, old, _) = install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(result([220, 110, 50])),
        egui::Color32::RED,
    );
    app.capture_final_effect_source_reload_holdover(0);
    let FsHoldover::FinalEffectSourceReload(held) = app.fs_holdover_tex.as_deref().unwrap() else {
        panic!("captured source-reload unit")
    };
    assert!(held.previous.pages[0].ai_applied);
    let captured = app.fs_holdover_tex.clone();
    let (key, _, _) = install_final(&mut app, &ctx, pending(&ticket), egui::Color32::GRAY);
    app.capture_final_effect_source_reload_holdover(0);
    let during = app
        .final_effect_source_reload_holdover_for_draw(0, SpreadPair::Single, false)
        .unwrap();
    assert_eq!(
        during.pages[0].texture.source_texture_id(),
        old.source_texture_id()
    );
    for terminal in terminals() {
        app.fs_holdover_tex = captured.clone();
        app.final_composite_cache.get_mut(&key).unwrap().ai_colorize = terminal;
        assert!(
            app.final_effect_source_reload_holdover_for_draw(0, SpreadPair::Single, false)
                .is_none()
        );
        assert!(app.fs_holdover_tex.is_none());
    }
}

#[test]
fn ai_colorize_pixel_output_waits_while_display_and_panorama_keep_pending_pixels() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx);
    let (key, _, base) = install_final(&mut app, &ctx, pending(&ticket), egui::Color32::GRAY);
    assert!(app.exact_complete_final_composite_texture(0).is_some());
    assert!(app.ensure_final_composite_pixels(&ctx, 0).is_none());
    assert!(app.exact_complete_final_composite_pixels_entry(0).is_none());
    let before = app.resolve_pano_source(&ctx, 0).unwrap();
    assert!(Arc::ptr_eq(&before.pixels, &base));
    assert_eq!(
        before.source_kind,
        crate::panorama::SOURCE_KIND_FINAL_COMPOSITE
    );

    let colored = Arc::new(egui::ColorImage::filled(
        base.resolution(),
        egui::Color32::RED,
    ));
    let entry = app.final_composite_cache.get_mut(&key).unwrap();
    entry.pixels = colored.clone();
    entry.ai_colorize = EntryAiColorize::Applied(result([255, 0, 0]));
    let after = app.resolve_pano_source(&ctx, 0).unwrap();
    assert_eq!(
        before.cache_key, after.cache_key,
        "logical key remains unchanged"
    );
    assert!(Arc::ptr_eq(&after.pixels, &colored));
    assert!(
        !Arc::ptr_eq(&before.pixels, &after.pixels),
        "the upload owner can detect the new pixel identity"
    );
    for terminal in terminals() {
        app.final_composite_cache.get_mut(&key).unwrap().ai_colorize = terminal;
        assert!(Arc::ptr_eq(
            &app.ensure_final_composite_pixels(&ctx, 0).unwrap(),
            &colored
        ));
        assert!(app.exact_complete_final_composite_pixels_entry(0).is_some());
    }
}

#[test]
fn ai_colorize_proxy_uses_only_exact_applied_result_and_rebuilds_on_result_arc_change() {
    let ctx = egui::Context::default();
    let (mut app, service, ticket) = fixture(&ctx);
    let thumbnail = install_thumbnail(&mut app, &ctx);
    let (key, _, _) = install_final(&mut app, &ctx, pending(&ticket), egui::Color32::GRAY);
    let first_result = result([220, 110, 50]);
    ticket.complete_for_test(TicketState::Ready(first_result.clone()));
    assert!(app.passthrough_ai_colorize_result(0).is_none());
    let white = app.ensure_passthrough_material(&ctx, 0).unwrap();
    assert_eq!(
        app.current_passthrough_rendition_pixels_for_test(0)
            .unwrap()
            .as_ref(),
        thumbnail.as_ref()
    );
    assert_eq!(
        app.current_passthrough_colorize_applied_for_test(0),
        Some(true),
        "applicability is independent of inferred color"
    );
    assert_eq!(
        app.cached_passthrough_material(0)
            .unwrap()
            .source_texture_id(),
        white.source_texture_id()
    );
    for terminal in terminals() {
        if matches!(terminal, EntryAiColorize::Applied(_)) {
            continue;
        }
        app.final_composite_cache.get_mut(&key).unwrap().ai_colorize = terminal;
        assert!(app.passthrough_ai_colorize_result(0).is_none());
        assert_eq!(
            app.ensure_passthrough_material(&ctx, 0)
                .unwrap()
                .source_texture_id(),
            white.source_texture_id()
        );
        assert_eq!(
            app.current_passthrough_rendition_pixels_for_test(0)
                .unwrap()
                .as_ref(),
            thumbnail.as_ref()
        );
    }

    app.final_composite_cache.get_mut(&key).unwrap().ai_colorize =
        EntryAiColorize::Applied(first_result.clone());
    assert!(app.cached_passthrough_material(0).is_none());
    assert!(Arc::ptr_eq(
        &app.passthrough_ai_colorize_result(0).unwrap(),
        &first_result
    ));
    let first = app.ensure_passthrough_material(&ctx, 0).unwrap();
    let first_pixels = app
        .current_passthrough_rendition_pixels_for_test(0)
        .unwrap();
    assert_ne!(first_pixels.as_ref(), thumbnail.as_ref());
    assert_eq!(
        app.cached_passthrough_material(0)
            .unwrap()
            .source_texture_id(),
        first.source_texture_id()
    );

    let replacement = Arc::new((*first_result).clone());
    app.final_composite_cache.get_mut(&key).unwrap().ai_colorize =
        EntryAiColorize::Applied(replacement);
    assert!(
        app.cached_passthrough_material(0).is_none(),
        "even equal RGB belongs to a new result owner"
    );
    let rebuilt = app.ensure_passthrough_material(&ctx, 0).unwrap();
    assert_ne!(first.source_texture_id(), rebuilt.source_texture_id());
    assert_eq!(
        first_pixels.as_ref(),
        app.current_passthrough_rendition_pixels_for_test(0)
            .unwrap()
            .as_ref()
    );

    app.adjustment_page_params
        .get_mut(&0)
        .unwrap()
        .colorize
        .ai_tags
        .mood = 1;
    assert!(app.passthrough_ai_colorize_result(0).is_none());
    assert!(app.cached_passthrough_material(0).is_none());
    app.ensure_passthrough_material(&ctx, 0).unwrap();
    assert_eq!(
        app.current_passthrough_rendition_pixels_for_test(0)
            .unwrap()
            .as_ref(),
        thumbnail.as_ref()
    );
    app.adjustment_page_params
        .get_mut(&0)
        .unwrap()
        .colorize
        .ai_tags
        .mood = 0;
    service.set_admission(Admission::Closed(ClosedReason::ModeRestricted));
    assert!(app.passthrough_ai_colorize_result(0).is_none());
    assert!(app.cached_passthrough_material(0).is_none());
    app.ensure_passthrough_material(&ctx, 0).unwrap();
    assert_eq!(
        app.current_passthrough_rendition_pixels_for_test(0)
            .unwrap()
            .as_ref(),
        thumbnail.as_ref()
    );
}
