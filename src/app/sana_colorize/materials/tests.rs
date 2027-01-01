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
    install_final_at(app, ctx, 0, ai_colorize, color)
}

fn install_final_at(
    app: &mut App,
    ctx: &egui::Context,
    idx: usize,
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
    app.bind_display_texture_identity(&texture, app.item_id(idx));
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(idx),
        pixels.resolution(),
        app.effective_params(idx),
    );
    let mut entry = FinalCompositeEntry::raster(
        None,
        pixels.resolution(),
        pixels.clone(),
        texture,
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
        true,
    );
    entry.ai_colorize_conditions = AiColorizeConditions::from_params(app.effective_params(idx));
    entry.ai_colorize = ai_colorize;
    app.final_composite_cache.insert(key, entry);
    let resource = app.current_final_composite_material(idx).unwrap();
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
fn ai_colorize_proxy_prefers_exact_applied_result_and_rebuilds_on_result_arc_change() {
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

fn change_final_stage(app: &mut App, change: impl FnOnce(&mut crate::adjustment::AdjustParams)) {
    let old = app.effective_params(0).clone();
    let mut new = old.clone();
    change(&mut new);
    app.adjustment_page_params.insert(0, new.clone());
    app.clear_caches_for_param_change(0, &old, &new);
}

#[test]
fn ai_colorize_final_stage_proxy_tracks_mix_and_continuous_material_without_old_full_output() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    app.reading_flow = ReadingFlow::Vertical;
    let thumbnail = install_thumbnail(&mut app, &ctx);
    let inferred = result([220, 110, 50]);
    install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(inferred.clone()),
        egui::Color32::RED,
    );
    let mut previous = None;
    for mix in [40, 80, 160] {
        change_final_stage(&mut app, |params| params.colorize.ai_mix = mix);
        assert!(Arc::ptr_eq(
            &app.passthrough_ai_colorize_result(0).unwrap(),
            &inferred
        ));
        assert!(app.current_final_composite_material(0).is_none());
        assert!(!app.current_final_composite_is_complete(0));
        assert!(app.exact_complete_final_composite_pixels_entry(0).is_none());
        let proxy = app.ensure_passthrough_material(&ctx, 0).unwrap();
        let selected = app
            .select_continuous_processed_material(0, Some(proxy.clone()))
            .unwrap();
        assert_eq!(selected.source_texture_id(), proxy.source_texture_id());
        let pixels = app
            .current_passthrough_rendition_pixels_for_test(0)
            .unwrap();
        assert_ne!(pixels.as_ref(), thumbnail.as_ref());
        if let Some(previous) = previous {
            assert_ne!(pixels, previous);
        }
        previous = Some(pixels);
    }
    for change in [
        (|p: &mut crate::adjustment::AdjustParams| p.smart_sharpen = 50)
            as fn(&mut crate::adjustment::AdjustParams),
        |p| p.post_filter = crate::adjustment::PostFilter::GameBoy,
        |p| p.colorize.mono_tolerance = 20,
    ] {
        change_final_stage(&mut app, change);
        assert!(Arc::ptr_eq(
            &app.passthrough_ai_colorize_result(0).unwrap(),
            &inferred
        ));
    }
    let edit_key = app.current_edit_result_key(0);
    app.input_generation
        .insert(0, edit_key.source_gen.wrapping_add(1));
    assert!(app.passthrough_ai_colorize_result(0).is_none());
    app.ensure_passthrough_material(&ctx, 0).unwrap();
    assert_eq!(
        app.current_passthrough_rendition_pixels_for_test(0)
            .unwrap()
            .as_ref(),
        thumbnail.as_ref()
    );
    app.input_generation.insert(0, edit_key.source_gen);
    change_final_stage(&mut app, |p| p.colorize.ai_tags.mood = 1);
    assert!(app.passthrough_ai_colorize_result(0).is_none());
    assert!(app.final_composite_cache.is_empty());
}

#[test]
fn ai_colorize_final_stage_model_change_rejects_proxy_even_without_invalidation() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(result([220, 110, 50])),
        egui::Color32::RED,
    );
    let (v6, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
        TicketState::Waiting,
        AiColorizeInputKind::LightV6,
    );
    assert!(
        app.sana_colorize
            .install_service_for_kind_for_test(AiColorizeInputKind::LightV6, v6)
    );
    let old = app.effective_params(0).clone();
    app.adjustment_page_params
        .get_mut(&0)
        .unwrap()
        .colorize
        .method = ColorizeMethod::LightV6Chroma;
    assert!(app.passthrough_ai_colorize_result(0).is_none());
    let new = app.effective_params(0).clone();
    // Final-stage invalidation must remove an entry whose recorded model disagrees.
    app.clear_caches_for_param_change(0, &old, &new);
    assert!(app.final_composite_cache.is_empty());
}

#[test]
fn ai_colorize_final_stage_compose_reuses_same_model_result() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    app.light_v6_colorize_addon
        .set_state_for_test(crate::light_v6_colorize_addon::Snapshot::installed_for_test(1).state);
    let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_kind_for_test(
        TicketState::Waiting,
        AiColorizeInputKind::LightV6,
    );
    assert!(
        app.sana_colorize
            .install_service_for_kind_for_test(AiColorizeInputKind::LightV6, service)
    );
    app.adjustment_page_params
        .get_mut(&0)
        .unwrap()
        .colorize
        .method = ColorizeMethod::LightV6Chroma;
    let inferred = result([220, 110, 50]);
    install_thumbnail(&mut app, &ctx);
    install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(inferred.clone()),
        egui::Color32::RED,
    );
    change_final_stage(&mut app, |p| p.colorize.method = ColorizeMethod::LightV6Rgb);
    assert!(Arc::ptr_eq(
        &app.passthrough_ai_colorize_result(0).unwrap(),
        &inferred
    ));
    app.ensure_passthrough_material(&ctx, 0).unwrap();
    assert!(
        app.current_passthrough_rendition_pixels_for_test(0)
            .unwrap()
            .pixels()
            .iter()
            .any(|p| p.r() != p.g())
    );
}

#[test]
fn ai_colorize_final_stage_pending_preserves_old_applied_until_complete_publication() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx);
    let inferred = result([220, 110, 50]);
    let (old, _, _) = install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(inferred.clone()),
        egui::Color32::RED,
    );
    change_final_stage(&mut app, |p| p.colorize.ai_mix = 60);
    let (current, _, _) = install_final(&mut app, &ctx, pending(&ticket), egui::Color32::GRAY);
    assert_ne!(old, current);
    assert_eq!(app.final_composite_cache.len(), 2);
    assert!(Arc::ptr_eq(
        &app.passthrough_ai_colorize_result(0).unwrap(),
        &inferred
    ));
    let replacement = result([30, 140, 220]);
    // Isolate exact-first selection from insert's retirement contract.
    app.final_composite_cache
        .get_mut(&current)
        .unwrap()
        .ai_colorize = EntryAiColorize::Applied(replacement.clone());
    assert!(Arc::ptr_eq(
        &app.passthrough_ai_colorize_result(0).unwrap(),
        &replacement
    ));
    let entry = app.final_composite_cache.remove(&current).unwrap();
    app.final_composite_cache.insert(current, entry);
    assert_eq!(app.final_composite_cache.len(), 1);
    assert!(app.final_composite_cache.contains_key(&current));
}

#[test]
fn ai_colorize_passthrough_fallback_is_deterministic_and_checks_material_boundaries() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    let first = result([220, 110, 50]);
    let second = result([30, 140, 220]);
    let (key, _, _) = install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(first.clone()),
        egui::Color32::RED,
    );
    change_final_stage(&mut app, |p| p.colorize.ai_mix = 60);
    let mut other = key;
    other.params_hash = key.params_hash.wrapping_add(1);
    let mut entry = app.final_composite_cache.remove(&key).unwrap();
    entry.ai_colorize = EntryAiColorize::Applied(second.clone());
    // Publish ordinary candidates through the real cache owner.
    entry.colorize_input_only = false;
    app.final_composite_cache.insert(other, entry);
    let mut entry = FinalCompositeEntry::raster(
        None,
        [80, 120],
        Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::RED)),
        app.final_composite_cache[&other].texture.clone(),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
        true,
    );
    entry.ai_colorize_conditions = AiColorizeConditions::from_params(app.effective_params(0));
    entry.ai_colorize = EntryAiColorize::Applied(first.clone());
    app.final_composite_cache.insert(key, entry);
    let expected = &first;
    assert!(Arc::ptr_eq(
        &app.passthrough_ai_colorize_result(0).unwrap(),
        expected
    ));
    // Republishing a different candidate makes that candidate newest.
    let entry = app.final_composite_cache.remove(&other).unwrap();
    app.final_composite_cache.insert(other, entry);
    let expected = &second;
    assert!(Arc::ptr_eq(
        &app.passthrough_ai_colorize_result(0).unwrap(),
        expected
    ));
    app.final_composite_cache.remove(&other);
    app.final_composite_cache.get_mut(&key).unwrap().complete = false;
    assert!(app.passthrough_ai_colorize_result(0).is_none());
    app.final_composite_cache.get_mut(&key).unwrap().complete = true;
    let entry = app.final_composite_cache.remove(&key).unwrap();
    let wrong_bg = FinalCompositeKey { bg: 1, ..key };
    app.final_composite_cache.insert(wrong_bg, entry);
    assert!(app.passthrough_ai_colorize_result(0).is_none());
    let mut entry = app.final_composite_cache.remove(&wrong_bg).unwrap();
    let wrong_texture = ctx.load_texture(
        "wrong-page-colorize",
        (*entry.pixels).clone(),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    app.bind_display_texture_identity(&wrong_texture, app.item_id(1));
    entry.texture = wrong_texture;
    app.final_composite_cache.insert(key, entry);
    // The wrong-page texture is built on purpose; the identity check reports it.
    let _expected = crate::item_identity::expect_mismatch();
    assert!(app.passthrough_ai_colorize_result(0).is_none());
}

#[test]
fn ai_colorize_final_stage_generation_advances_without_erasing_retained_input() {
    for has_source_key in [true, false] {
        let ctx = egui::Context::default();
        let (mut app, _service, _) = fixture(&ctx);
        let inferred = result([220, 110, 50]);
        let (mut key, _, _) = install_final(
            &mut app,
            &ctx,
            EntryAiColorize::Applied(inferred.clone()),
            egui::Color32::RED,
        );
        // A missing metadata key still invalidates final effects, but cannot
        // advance a source counter. Exercise that existing branch explicitly.
        if !has_source_key {
            let entry = app.final_composite_cache.remove(&key).unwrap();
            key.edit_key = app.current_edit_result_key(app.items.len());
            app.final_composite_cache.insert(key, entry);
        }
        let idx = key.edit_key.idx;
        let source = app.metadata_cache_key(idx);
        assert_eq!(source.is_some(), has_source_key);
        app.adjustment_generation
            .insert("unrelated-source".into(), 77);
        if let Some(source) = &source {
            app.adjustment_generation.insert(source.clone(), 7);
        }
        let before = app.adjustment_generation.clone();
        let conditions = AiColorizeConditions::from_params(app.effective_params(0));
        app.clear_final_stage_only_caches(idx, conditions);
        let entry = &app.final_composite_cache[&key];
        let EntryAiColorize::Applied(actual) = &entry.ai_colorize else {
            panic!("final-stage generation must preserve the applied inference input");
        };
        assert!(Arc::ptr_eq(actual, &inferred));
        let mut expected = before;
        if let Some(source) = &source {
            expected.insert(source.clone(), 8);
        }
        assert_eq!(app.adjustment_generation, expected);
        // Other callers of the historical API must still retire every final
        // composite for this page, including complete Applied entries.
        app.bump_adjustment_generation(idx);
        assert!(!app.final_composite_cache.contains_key(&key));
        if let Some(source) = source {
            expected.insert(source, 9);
        }
        assert_eq!(app.adjustment_generation, expected);
    }
}

#[test]
fn ai_colorize_final_stage_page_write_and_same_value_commit_keep_proxy_input() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    let thumbnail = install_thumbnail(&mut app, &ctx);
    let inferred = result([220, 110, 50]);
    let (key, _, _) = install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(inferred.clone()),
        egui::Color32::RED,
    );
    let old = app.effective_params(0).clone();
    let mut new = old.clone();
    new.colorize.ai_mix = 60;
    // This is the panel's single-input route, before its extra differential
    // invalidation. Checking here catches destruction hidden by the setter.
    app.set_page_params(0, new.clone());
    assert_eq!(app.effective_params(0), &new);
    assert!(app.final_composite_cache.contains_key(&key));
    assert!(Arc::ptr_eq(
        &app.passthrough_ai_colorize_result(0).unwrap(),
        &inferred
    ));
    app.clear_caches_for_param_change(0, &old, &new);
    // During a drag the in-memory params already equal the committed value.
    app.set_page_params(0, new);
    assert!(app.final_composite_cache.contains_key(&key));
    assert!(Arc::ptr_eq(
        &app.passthrough_ai_colorize_result(0).unwrap(),
        &inferred
    ));
    app.ensure_passthrough_material(&ctx, 0).unwrap();
    assert_ne!(
        app.current_passthrough_rendition_pixels_for_test(0)
            .unwrap()
            .as_ref(),
        thumbnail.as_ref()
    );
}

#[test]
fn ai_colorize_disabled_mode_retires_applied_input() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(result([220, 110, 50])),
        egui::Color32::RED,
    );
    change_final_stage(&mut app, |p| p.colorize.mode = ColorizeMode::Disabled);
    assert!(AiColorizeConditions::from_params(app.effective_params(0)).is_none());
    assert!(app.final_composite_cache.is_empty());
    assert!(app.passthrough_ai_colorize_result(0).is_none());
}

type ToneChange = fn(&mut crate::adjustment::AdjustParams);

/// Every tone field. None of them reaches the inference input.
const TONE_CHANGES: [(&str, ToneChange); 9] = [
    ("brightness", |p| p.brightness = 25.0),
    ("contrast", |p| p.contrast = 25.0),
    ("gamma", |p| p.gamma = 1.5),
    ("saturation", |p| p.saturation = 25.0),
    ("temperature", |p| p.temperature = 25.0),
    ("black_point", |p| p.black_point = 20),
    ("white_point", |p| p.white_point = 230),
    ("midtone", |p| p.midtone = 1.5),
    ("auto_mode", |p| {
        p.auto_mode = Some(crate::adjustment::AutoMode::Auto)
    }),
];

fn assert_colored_proxy(
    app: &mut App,
    ctx: &egui::Context,
    inferred: &Arc<AiColorizeResult>,
    name: &str,
) -> Arc<egui::ColorImage> {
    assert!(
        Arc::ptr_eq(&app.passthrough_ai_colorize_result(0).unwrap(), inferred),
        "{name}"
    );
    app.ensure_passthrough_material(ctx, 0).unwrap();
    let pixels = app
        .current_passthrough_rendition_pixels_for_test(0)
        .unwrap();
    // A warm tone also tints a gray page, so compare with the same tone uncolored.
    let mut plain = app.effective_params(0).clone();
    plain.colorize.mode = ColorizeMode::Disabled;
    let plain = crate::adjustment::apply_adjustments_fast(&app.thumb_pixels[&0], &plain);
    assert_ne!(pixels.as_ref(), &plain, "{name}: the page turned gray");
    pixels
}

#[test]
fn ai_colorize_tone_changes_keep_colored_proxy_for_page_drag_and_save() {
    for (name, change) in TONE_CHANGES {
        let ctx = egui::Context::default();
        let (mut app, _service, _) = fixture(&ctx);
        install_thumbnail(&mut app, &ctx);
        let inferred = result([220, 110, 50]);
        let (key, normal, _) = install_final(
            &mut app,
            &ctx,
            EntryAiColorize::Applied(inferred.clone()),
            egui::Color32::RED,
        );
        let before = app.effective_params(0).clone();
        // Live edit: the old full output only feeds the stand-in.
        change_final_stage(&mut app, change);
        assert!(
            app.final_composite_cache[&key].colorize_input_only,
            "{name}"
        );
        assert!(app.current_final_composite_material(0).is_none(), "{name}");
        assert!(!app.current_final_composite_is_complete(0));
        assert!(!app.final_composite_texture_is_complete(0, normal.source_texture()));
        let drag = assert_colored_proxy(&mut app, &ctx, &inferred, name);
        // Release: the old value is put back in memory, then the final one saved.
        let after = app.effective_params(0).clone();
        app.adjustment_page_params.insert(0, before.clone());
        app.set_page_params(0, after.clone());
        assert_eq!(app.effective_params(0), &after);
        assert_eq!(
            assert_colored_proxy(&mut app, &ctx, &inferred, name),
            drag,
            "{name}"
        );
        assert!(app.current_final_composite_material(0).is_none(), "{name}");
        // Coming back makes the same full output current again.
        app.set_page_params(0, before);
        assert!(!app.final_composite_cache[&key].colorize_input_only);
        assert_eq!(
            app.current_final_composite_material(0)
                .unwrap()
                .source_texture_id(),
            normal.source_texture_id(),
            "{name}"
        );
    }
}

#[test]
fn ai_colorize_tone_changes_keep_colored_proxy_for_standard_save() {
    for favorite in [false, true] {
        for (name, change) in TONE_CHANGES {
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            let id = colorize_standard_fixture(&mut app, favorite);
            install_thumbnail(&mut app, &ctx);
            let inferred = result([220, 110, 50]);
            let (key, ..) = install_final(
                &mut app,
                &ctx,
                EntryAiColorize::Applied(inferred.clone()),
                egui::Color32::RED,
            );
            let mut next = app.effective_params(0).clone();
            change(&mut next);
            persist_colorize_standard(&mut app, id, next.clone());
            assert_eq!(app.effective_params(0), &next);
            assert!(!app.adjustment_page_params.contains_key(&0));
            assert!(
                app.final_composite_cache[&key].colorize_input_only,
                "{name}"
            );
            assert!(app.current_final_composite_material(0).is_none(), "{name}");
            assert_colored_proxy(&mut app, &ctx, &inferred, name);
        }
    }
}

#[test]
fn ai_colorize_tone_rebuild_reuses_inference_and_retires_old_full() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx);
    let inferred = result([220, 110, 50]);
    let (old_key, ..) = install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(inferred.clone()),
        egui::Color32::RED,
    );
    change_final_stage(&mut app, |p| p.brightness = 25.0);
    assert!(app.final_composite_cache.contains_key(&old_key));
    assert!(crate::app::final_prepare::tests::start(&mut app, &ctx, 0));
    let key = crate::app::final_prepare::tests::wait_ready(&mut app, 0);
    assert_ne!(key, old_key);
    let _ = app.ensure_final_composite_texture(&ctx, 0).unwrap();
    let entry = &app.final_composite_cache[&key];
    assert!(entry.complete);
    assert!(
        matches!(&entry.ai_colorize, EntryAiColorize::Applied(actual) if Arc::ptr_eq(actual, &inferred))
    );
    assert!(entry.ai_colorize_fade.is_none());
    assert!(matches!(ticket.state(), TicketState::Waiting));
    assert!(!app.final_composite_cache.contains_key(&old_key));
}

/// Tone can move a page in or out of the monochrome-only target. The retained
/// inference must not decide that: the stand-in and the full output both do.
#[test]
fn ai_colorize_tone_change_across_monochrome_target_follows_the_new_tone() {
    fn colorful(size: [usize; 2]) -> Arc<egui::ColorImage> {
        let colors = [
            egui::Color32::from_rgb(230, 40, 40),
            egui::Color32::from_rgb(40, 200, 60),
            egui::Color32::from_rgb(50, 70, 220),
        ];
        let pixels = (0..size[0] * size[1])
            .map(|i| colors[i / size[0] * colors.len() / size[1]])
            .collect();
        Arc::new(egui::ColorImage::new(size, pixels))
    }
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    let pixels = colorful([80, 120]);
    let tex = ctx.load_texture("colorful", pixels.clone(), egui::TextureOptions::LINEAR);
    app.bind_display_texture_identity(&tex, app.item_id(0));
    app.fs_cache.insert(
        0,
        crate::fs_animation::FsCacheEntry::Static {
            preview: None,
            pdf_rerender_failures: Vec::new(),
            pdf_metadata: None,
            tex,
            pixels,
            source_dims: Some([80, 120]),
            load_seq: 1,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
    install_thumbnail(&mut app, &ctx);
    app.thumb_pixels.insert(0, colorful([4, 6]));
    let params = app.adjustment_page_params.get_mut(&0).unwrap();
    params.colorize.mode = ColorizeMode::MonochromeOnly;
    params.saturation = -100.0;
    let inferred = result([220, 110, 50]);
    let (old_key, ..) = install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(inferred.clone()),
        egui::Color32::RED,
    );
    change_final_stage(&mut app, |p| p.brightness = 10.0);
    assert_colored_proxy(&mut app, &ctx, &inferred, "gray tone");

    // The original colours are visible again, so the page is out of the target.
    change_final_stage(&mut app, |p| p.saturation = 0.0);
    assert!(app.final_composite_cache[&old_key].colorize_input_only);
    app.ensure_passthrough_material(&ctx, 0).unwrap();
    let mut plain = app.effective_params(0).clone();
    plain.colorize.mode = ColorizeMode::Disabled;
    assert_eq!(
        app.current_passthrough_rendition_pixels_for_test(0)
            .unwrap()
            .as_ref(),
        &crate::adjustment::apply_adjustments_fast(&app.thumb_pixels[&0], &plain)
    );

    // Going back before the full output is ready colours the page again.
    change_final_stage(&mut app, |p| p.saturation = -100.0);
    assert_colored_proxy(&mut app, &ctx, &inferred, "back to gray tone");

    change_final_stage(&mut app, |p| p.saturation = 0.0);
    assert!(crate::app::final_prepare::tests::start(&mut app, &ctx, 0));
    let key = crate::app::final_prepare::tests::wait_ready(&mut app, 0);
    let _ = app.ensure_final_composite_texture(&ctx, 0).unwrap();
    let entry = &app.final_composite_cache[&key];
    assert!(entry.complete);
    assert!(matches!(entry.ai_colorize, EntryAiColorize::NotApplicable));
    assert!(!entry.colorize_applicability.unwrap().applies);
    assert!(!app.final_composite_cache.contains_key(&old_key));
}

#[test]
fn ai_colorize_tone_change_keeps_dropping_uncolored_and_other_model_material() {
    let lut: ToneChange = |p| p.colorize.method = ColorizeMethod::Lut;
    let off: ToneChange = |p| p.colorize.mode = ColorizeMode::Disabled;
    let ai: ToneChange = |_| {};
    let model: ToneChange = |p| p.colorize.method = ColorizeMethod::LightV6Chroma;
    let tags: ToneChange = |p| p.colorize.ai_tags.mood = 1;
    let applied = || EntryAiColorize::Applied(result([220, 110, 50]));
    for route in ["edit", "page", "standard"] {
        for (name, setup, entry, with_tone) in [
            ("lut", lut, EntryAiColorize::NotApplicable, ai),
            ("off", off, EntryAiColorize::NotApplicable, ai),
            ("not applied", ai, EntryAiColorize::NotApplicable, ai),
            ("model", ai, applied(), model),
            ("tags", ai, applied(), tags),
            ("turned off", ai, applied(), off),
        ] {
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            let mut old = app.effective_params(0).clone();
            setup(&mut old);
            if route == "standard" {
                app.adjustment_page_params.remove(&0);
                app.settings.global_preset = old.clone();
            } else {
                app.adjustment_page_params.insert(0, old.clone());
            }
            install_final(&mut app, &ctx, entry, egui::Color32::GRAY);
            let mut new = old.clone();
            new.brightness = 25.0;
            with_tone(&mut new);
            match route {
                "edit" => {
                    app.adjustment_page_params.insert(0, new.clone());
                    app.clear_caches_for_param_change(0, &old, &new);
                }
                "page" => app.set_page_params(0, new),
                _ => app.copy_params_to_global(new),
            }
            assert!(
                app.final_composite_cache
                    .keys()
                    .all(|key| key.edit_key.idx != 0),
                "{route} {name}"
            );
            assert!(app.passthrough_ai_colorize_result(0).is_none());
        }
    }
}

#[test]
fn ai_colorize_continuous_draw_candidate_uses_proxy_and_reuses_without_service_lru() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx);
    app.reading_flow = ReadingFlow::Vertical;
    let thumbnail = install_thumbnail(&mut app, &ctx);
    let inferred = result([220, 110, 50]);
    install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(inferred.clone()),
        egui::Color32::RED,
    );
    change_final_stage(&mut app, |p| p.colorize.ai_mix = 60);
    let params = app.effective_params(0).clone();
    let pixels = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY));
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(0),
        pixels.resolution(),
        &params,
    );
    let mut plan = crate::final_composite::build_final_composite_plan_without_ai(&params, None);
    plan.ai_colorize = app.ai_colorize_stage(
        &params,
        SanaInputSource::FromEdit(pixels.clone()),
        Some(&ctx),
        true,
    );
    assert!(matches!(plan.ai_colorize, AiColorizeStage::Run { .. }));
    app.bind_ai_colorize_wake(&mut plan, &ctx, key);
    let AiColorizeStage::Reuse { result: reused, .. } = &plan.ai_colorize else {
        panic!("retained input must bypass inference admission");
    };
    assert!(Arc::ptr_eq(reused, &inferred));
    assert!(matches!(ticket.state(), TicketState::Waiting));
    // Exercise the same candidate owner invoked by process_indices in the
    // continuous draw loop; the test does not supply a hand-built proxy.
    // Keep full source material unavailable so this selection deterministically
    // exercises the proxy branch, independently of worker scheduling speed.
    app.fs_cache.remove(&0);
    app.edit_result_cache.clear();
    let chosen = app.continuous_processed_or_colorize_proxy(&ctx, 0).unwrap();
    assert!(app.current_final_composite_material(0).is_none());
    assert_eq!(
        chosen.source_texture_id(),
        app.cached_passthrough_material(0)
            .unwrap()
            .source_texture_id()
    );
    assert_ne!(
        app.current_passthrough_rendition_pixels_for_test(0)
            .unwrap()
            .as_ref(),
        thumbnail.as_ref()
    );
    // CPU completion must be Applied, never complete Pending, with no fade.
    let out =
        crate::final_composite::execute_final_composite(pixels, plan, &AtomicBool::new(false));
    let crate::final_composite::FinalCompositeResult::Ready {
        ai_colorize: AiColorizeOutcome::Applied(actual),
        pixels,
        ..
    } = out
    else {
        panic!("recomposition must finish without a new inference request");
    };
    assert!(Arc::ptr_eq(&actual, &inferred));
    assert!(pixels.pixels().iter().any(|p| p.r() != p.g()));
    assert!(
        app.final_composite_cache
            .values()
            .all(|entry| entry.ai_colorize_fade.is_none())
    );
}

#[test]
fn ai_colorize_continuous_reload_preserves_old_color_until_applied() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx);
    app.reading_flow = ReadingFlow::Vertical;
    app.fs_vertical_cache_keep_set.insert(0);
    install_thumbnail(&mut app, &ctx);
    let (_, old, _) = install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(result([220, 110, 50])),
        egui::Color32::RED,
    );
    app.capture_final_effect_source_reload_holdover(0);
    let generation = app.current_edit_result_key(0).source_gen;
    app.input_generation.insert(0, generation.wrapping_add(1));
    app.clear_final_pipeline_caches_for_idx(0);
    app.fs_cache.remove(&0);
    app.edit_result_cache.clear();
    assert!(app.passthrough_ai_colorize_result(0).is_none());
    let candidate = app.continuous_processed_or_colorize_proxy(&ctx, 0);
    assert!(
        candidate.is_none(),
        "no uncolored proxy may enter observation"
    );
    assert_eq!(
        app.select_continuous_processed_material(0, candidate)
            .unwrap()
            .source_texture_id(),
        old.source_texture_id()
    );
    install_final(&mut app, &ctx, pending(&ticket), egui::Color32::GRAY);
    let candidate = app.continuous_processed_or_colorize_proxy(&ctx, 0);
    if let Some(candidate) = &candidate {
        app.observe_continuous_page_processed_texture(0, candidate);
    }
    assert_eq!(
        app.select_continuous_processed_material(0, candidate)
            .unwrap()
            .source_texture_id(),
        old.source_texture_id()
    );
    let (_, new, _) = install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(result([30, 140, 220])),
        egui::Color32::BLUE,
    );
    let candidate = app.continuous_processed_or_colorize_proxy(&ctx, 0).unwrap();
    app.observe_continuous_page_processed_texture(0, &candidate);
    assert_eq!(
        app.select_continuous_processed_material(0, Some(candidate))
            .unwrap()
            .source_texture_id(),
        new.source_texture_id()
    );
}

#[test]
fn ai_colorize_reuse_prefetch_uses_resident_admission_without_finish_tag() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(result([220, 110, 50])),
        egui::Color32::RED,
    );
    change_final_stage(&mut app, |p| p.colorize.ai_mix = 60);
    assert!(crate::app::final_prepare::tests::start(&mut app, &ctx, 0));
    let key = crate::app::final_prepare::tests::wait_ready(&mut app, 0);
    assert!(app.final_effect_pending[&key].ai_colorize_finish.is_none());
    assert!(app.final_prepare_pending_is_current(key, &app.final_effect_pending[&key]));
    assert!(
        app.final_prepare_plan_from_resident(0)
            .is_some_and(|(current, ..)| current == key)
    );
}

#[test]
fn ai_colorize_standard_and_page_model_changes_cancel_final_ai_but_mix_preserves_it() {
    for standard in [true, false] {
        for change_model in [true, false] {
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            app.settings.global_preset.upscale_model = Some("realesr_general_v3".into());
            app.adjustment_page_params.remove(&0);
            let old = app.effective_params(0).clone();
            let key = app
                .final_ai_key_for_pixels(app.current_edit_result_key(0), [80, 120], &old)
                .unwrap();
            let cancel = Arc::new(AtomicBool::new(false));
            app.final_ai_pending.insert(
                key,
                FinalAiPending {
                    feedback_request: Default::default(),
                    job_id: 1,
                    cancel: cancel.clone(),
                    retained_key: None,
                    retained_source_stamp: crate::app::RetainedSourceStamp(None),
                    retained_epoch: 0,
                    allow_retained_orphan: false,
                    cancel_on_drop: true,
                },
            );
            app.final_ai_failed.insert(key);
            app.final_ai_cache.insert(
                key,
                FinalAiEntry {
                    diagnostic_metadata: None,
                    sana_input: None,
                    canonical_dims: None,
                    source_size: [80, 120],
                    pixels: Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY)),
                    used_upscale: true,
                    info: Default::default(),
                },
            );
            let snapshot = app.snapshot_standard_resource_params();
            assert_eq!(
                snapshot.len(),
                1,
                "resource-free pages need no additional snapshot"
            );
            assert!(snapshot.contains_key(&0));
            let mut new = old.clone();
            if change_model {
                new.colorize.method = ColorizeMethod::LightV6Chroma;
            } else {
                new.colorize.ai_mix = 60;
            }
            if standard {
                app.copy_params_to_global(new);
            } else {
                app.adjustment_page_params.insert(0, new.clone());
                app.clear_caches_for_param_change(0, &old, &new);
            }
            assert_eq!(cancel.load(Ordering::Relaxed), change_model);
            assert_eq!(app.final_ai_pending.contains_key(&key), !change_model);
            assert_eq!(app.final_ai_cache.contains_key(&key), !change_model);
            assert_eq!(app.final_ai_failed.contains(&key), !change_model);
        }
    }
}

#[test]
fn ai_colorize_tone_change_drops_upscaled_result_but_keeps_colored_proxy() {
    for standard in [true, false] {
        for with_mix in [true, false] {
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            app.settings.global_preset.upscale_model = Some("realesr_general_v3".into());
            app.adjustment_page_params.remove(&0);
            let old = app.effective_params(0).clone();
            let key = app
                .final_ai_key_for_pixels(app.current_edit_result_key(0), [80, 120], &old)
                .unwrap();
            let cancel = Arc::new(AtomicBool::new(false));
            app.final_ai_pending.insert(
                key,
                FinalAiPending {
                    feedback_request: Default::default(),
                    job_id: 1,
                    cancel: cancel.clone(),
                    retained_key: None,
                    retained_source_stamp: crate::app::RetainedSourceStamp(None),
                    retained_epoch: 0,
                    allow_retained_orphan: false,
                    cancel_on_drop: true,
                },
            );
            app.final_ai_failed.insert(key);
            app.final_ai_cache.insert(
                key,
                FinalAiEntry {
                    diagnostic_metadata: None,
                    sana_input: None,
                    canonical_dims: None,
                    source_size: [80, 120],
                    pixels: Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY)),
                    used_upscale: true,
                    info: Default::default(),
                },
            );
            install_thumbnail(&mut app, &ctx);
            let inferred = result([220, 110, 50]);
            let (full, ..) = install_final(
                &mut app,
                &ctx,
                EntryAiColorize::Applied(inferred.clone()),
                egui::Color32::RED,
            );
            let mut new = old.clone();
            new.brightness = 25.0;
            if with_mix {
                new.colorize.ai_mix = 60;
            }
            let thumb = app.final_composite_cache[&full].texture.clone();
            app.thumb_adjust_tex.insert(0, thumb);
            let retained_epoch = app.retained_final_ai_epoch;
            if standard {
                app.copy_params_to_global(new);
            } else {
                app.adjustment_page_params.insert(0, new.clone());
                app.clear_caches_for_param_change(0, &old, &new);
                assert_ne!(app.retained_final_ai_epoch, retained_epoch);
            }
            assert!(!app.thumb_adjust_tex.contains_key(&0));
            // Upscaling reads the toned page, so its old result must not survive.
            assert!(cancel.load(Ordering::Relaxed));
            assert!(!app.final_ai_pending.contains_key(&key));
            assert!(!app.final_ai_cache.contains_key(&key));
            assert!(!app.final_ai_failed.contains(&key));
            assert!(app.final_composite_cache[&full].colorize_input_only);
            assert_colored_proxy(&mut app, &ctx, &inferred, "upscale");
        }
    }
}

#[test]
fn ai_colorize_clear_page_params_cancels_model_change_with_tone_on_non_anchor_page() {
    for change_model in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service, _) = fixture(&ctx);
        app.settings.global_preset.upscale_model = Some("realesr_general_v3".into());
        let mut individual = app.settings.global_preset.clone();
        individual.brightness = 25.0;
        if change_model {
            individual.colorize.method = ColorizeMethod::LightV6Chroma;
        }
        app.set_page_params(1, individual.clone());
        assert_eq!(app.effective_params(1), &individual);
        assert_ne!(app.fullscreen_idx, Some(1));
        let key = app
            .final_ai_key_for_pixels(app.current_edit_result_key(1), [80, 120], &individual)
            .unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        app.final_ai_pending.insert(
            key,
            FinalAiPending {
                feedback_request: Default::default(),
                job_id: 1,
                cancel: cancel.clone(),
                retained_key: None,
                retained_source_stamp: crate::app::RetainedSourceStamp(None),
                retained_epoch: 0,
                allow_retained_orphan: false,
                cancel_on_drop: true,
            },
        );
        app.final_ai_failed.insert(key);
        app.final_ai_cache.insert(
            key,
            FinalAiEntry {
                diagnostic_metadata: None,
                sana_input: None,
                canonical_dims: None,
                source_size: [80, 120],
                pixels: Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY)),
                used_upscale: true,
                info: Default::default(),
            },
        );
        app.clear_page_params(1);
        assert!(!app.adjustment_page_params.contains_key(&1));
        assert_eq!(app.effective_params(1), &app.settings.global_preset);
        assert_eq!(cancel.load(Ordering::Relaxed), change_model);
        assert_eq!(app.final_ai_pending.contains_key(&key), !change_model);
        assert_eq!(app.final_ai_cache.contains_key(&key), !change_model);
        assert_eq!(app.final_ai_failed.contains(&key), !change_model);
    }
}

#[test]
fn ai_colorize_marked_input_is_not_current_but_exact_return_is_current() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    let thumbnail = install_thumbnail(&mut app, &ctx);
    let inferred = result([220, 110, 50]);
    let (key, old, _) = install_final(
        &mut app,
        &ctx,
        EntryAiColorize::Applied(inferred.clone()),
        egui::Color32::RED,
    );
    change_final_stage(&mut app, |p| p.colorize.ai_mix = 60);
    assert!(app.final_composite_cache[&key].colorize_input_only);
    assert!(app.current_final_composite_material(0).is_none());
    assert!(!app.current_final_composite_is_complete(0));
    assert!(!app.final_composite_texture_is_complete(0, old.source_texture()));
    assert!(Arc::ptr_eq(
        &app.passthrough_ai_colorize_result(0).unwrap(),
        &inferred
    ));
    assert!(app.colorize_display_requires_final_effect(0));
    // Exercise the waiting-for-full-material branch deterministically. The
    // thumbnail is the proxy base; the marked entry supplies its AI input.
    app.fs_cache.remove(&0);
    app.edit_result_cache.clear();
    let proxy = app.continuous_processed_or_colorize_proxy(&ctx, 0).unwrap();
    assert_eq!(
        proxy.source_texture_id(),
        app.cached_passthrough_material(0)
            .unwrap()
            .source_texture_id()
    );
    let proxy_pixels = app
        .current_passthrough_rendition_pixels_for_test(0)
        .unwrap();
    assert_ne!(proxy_pixels.as_ref(), thumbnail.as_ref());
    assert!(
        proxy_pixels
            .pixels()
            .iter()
            .any(|pixel| pixel.r() != pixel.g())
    );
    // Returning to the original value makes the exact key authoritative again.
    change_final_stage(&mut app, |p| p.colorize.ai_mix = 100);
    assert_eq!(
        app.current_final_composite_material(0)
            .unwrap()
            .source_texture_id(),
        old.source_texture_id()
    );
    assert!(app.current_final_composite_is_complete(0));
    assert!(app.final_composite_texture_is_complete(0, old.source_texture()));
    assert!(!app.final_composite_cache[&key].colorize_input_only);
}

#[test]
fn ai_colorize_unmarked_legacy_fallback_and_bypass_pair_survive_publication() {
    for applied in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service, _) = fixture(&ctx);
        let state = if applied {
            EntryAiColorize::Applied(result([220, 110, 50]))
        } else {
            EntryAiColorize::NotApplicable
        };
        let (key, normal, _) = install_final(&mut app, &ctx, state, egui::Color32::RED);
        app.post_filter_bypassed = true;
        assert_eq!(
            app.current_final_composite_material(0)
                .unwrap()
                .source_texture_id(),
            normal.source_texture_id()
        );
        assert!(app.current_final_composite_is_complete(0));
        assert!(app.final_composite_texture_is_complete(0, normal.source_texture()));
        let (bypass_key, bypass, _) = install_final(
            &mut app,
            &ctx,
            EntryAiColorize::NotApplicable,
            egui::Color32::GRAY,
        );
        assert_ne!(key, bypass_key);
        assert_eq!(
            app.current_final_composite_material(0)
                .unwrap()
                .source_texture_id(),
            bypass.source_texture_id(),
            "exact beats legacy fallback"
        );
        assert!(app.final_composite_cache.contains_key(&key));
        app.post_filter_bypassed = false;
        assert_eq!(
            app.current_final_composite_material(0)
                .unwrap()
                .source_texture_id(),
            normal.source_texture_id()
        );
        assert!(app.final_composite_cache.contains_key(&bypass_key));
    }
}

#[test]
fn ai_colorize_analysis_and_erase_without_post_filter_keep_normal_final_on_exit() {
    for applied in [false, true] {
        for analysis in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            app.settings.page_turn_animation_enabled = false;
            app.editing_addon_declined_session = true;
            let state = if applied {
                EntryAiColorize::Applied(result([220, 110, 50]))
            } else {
                EntryAiColorize::NotApplicable
            };
            if !applied {
                app.adjustment_page_params
                    .get_mut(&0)
                    .unwrap()
                    .colorize
                    .mode = ColorizeMode::Disabled;
            }
            assert_eq!(
                app.effective_params(0).post_filter,
                crate::adjustment::PostFilter::None
            );
            let (normal_key, normal, _) = install_final(&mut app, &ctx, state, egui::Color32::RED);
            if analysis {
                app.toggle_analysis_mode();
                assert!(app.analysis_mode);
            } else {
                app.enter_erase_mode(0);
                assert!(app.erase_mode);
            }
            assert!(app.post_filter_bypassed);
            assert_eq!(
                app.current_final_composite_material(0)
                    .unwrap()
                    .source_texture_id(),
                normal.source_texture_id()
            );
            // A bypass result may be published by existing display work while
            // the tool is open. It must not retire the ordinary rendition.
            install_final(
                &mut app,
                &ctx,
                EntryAiColorize::NotApplicable,
                egui::Color32::GRAY,
            );
            assert!(app.final_composite_cache.contains_key(&normal_key));
            if analysis {
                app.toggle_analysis_mode();
            } else {
                app.reset_erase_mode();
            }
            assert!(!app.post_filter_bypassed);
            assert_eq!(
                app.current_final_composite_material(0)
                    .unwrap()
                    .source_texture_id(),
                normal.source_texture_id()
            );
            assert!(app.final_composite_cache.contains_key(&normal_key));
            assert_eq!(
                super::super::with_ai_colorize_directml_available_for_test(|| {
                    app.ensure_final_composite_material(&ctx, 0)
                        .unwrap()
                        .source_texture_id()
                }),
                normal.source_texture_id()
            );
            assert!(
                app.final_effect_pending.is_empty(),
                "returning must not start recomposition"
            );
        }
    }
}

#[test]
fn ai_colorize_conceal_bypass_publication_keeps_normal_final_before_exit_save() {
    for applied in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service, _) = fixture(&ctx);
        app.settings.page_turn_animation_enabled = false;
        if !applied {
            app.adjustment_page_params
                .get_mut(&0)
                .unwrap()
                .colorize
                .mode = ColorizeMode::Disabled;
        }
        let state = if applied {
            EntryAiColorize::Applied(result([220, 110, 50]))
        } else {
            EntryAiColorize::NotApplicable
        };
        let (key, normal, _) = install_final(&mut app, &ctx, state, egui::Color32::RED);
        app.enter_conceal_mode(&ctx, 0);
        // Entry is asynchronous: receive the real materializer result, then
        // let the product adoption path call complete_conceal_mode_entry.
        assert!(!app.conceal_mode);
        let pending = app
            .local_adjust_pending
            .get_mut(&0)
            .expect("conceal entry worker");
        assert!(matches!(
            pending.request.kind,
            EditMaterializeKind::Conceal {
                purpose: ConcealMaterializePurpose::EnterMode {
                    requested_fs_idx: 0
                },
                ..
            }
        ));
        let ready = pending
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("conceal entry materialization must complete");
        assert!(matches!(
            &ready,
            EditMaterializeResult::Ready {
                payload: EditMaterializePayload::ConcealEnter { .. },
                ..
            }
        ));
        pending.ready = Some(ready);
        app.poll_local_adjust_render(&ctx);
        assert!(app.local_adjust_pending.is_empty());
        assert!(app.conceal_mode);
        assert!(app.conceal_base_cache.contains_key(&0));
        assert!(app.post_filter_bypassed);
        assert_eq!(
            app.current_final_composite_material(0)
                .unwrap()
                .source_texture_id(),
            normal.source_texture_id()
        );
        install_final(
            &mut app,
            &ctx,
            EntryAiColorize::NotApplicable,
            egui::Color32::GRAY,
        );
        assert!(app.final_composite_cache.contains_key(&key));
        assert!(!app.final_composite_cache[&key].colorize_input_only);
        // Conceal exit additionally commits masks and invalidates the edit
        // pipeline in the existing product. This test isolates bypass entry
        // and publication from that separate lifetime boundary.
    }
}

// Use the actual standard persistence owners; no page override participates.
fn colorize_standard_fixture(app: &mut App, favorite: bool) -> Option<uuid::Uuid> {
    app.adjustment_page_params.remove(&0);
    if !favorite {
        return None;
    }
    let root = match &app.items[0] {
        crate::grid_item::GridItem::Image(path) => path.parent().unwrap().to_path_buf(),
        _ => unreachable!(),
    };
    let item = crate::settings::FavoriteEntry::new("colorize-standard".into(), root);
    let id = item.id;
    app.adjustment_favorite_params
        .insert(id, app.settings.global_preset.clone());
    app.settings.favorites.push(item);
    Some(id)
}

fn persist_colorize_standard(
    app: &mut App,
    favorite: Option<uuid::Uuid>,
    params: crate::adjustment::AdjustParams,
) {
    if let Some(id) = favorite {
        app.apply_favorite_change(id, Some(params));
    } else {
        app.copy_params_to_global(params);
    }
}

fn assert_normal_ai_final_survives_analysis(
    app: &mut App,
    ctx: &egui::Context,
    normal_key: FinalCompositeKey,
    normal: &FullscreenPaintResource,
    inferred: &Arc<AiColorizeResult>,
) {
    assert!(!app.final_composite_cache[&normal_key].colorize_input_only);
    if !app.analysis_mode {
        app.toggle_analysis_mode();
    }
    assert!(app.analysis_mode && app.post_filter_bypassed);
    let (bypass_key, _, _) = install_final(
        app,
        ctx,
        EntryAiColorize::NotApplicable,
        egui::Color32::GRAY,
    );
    assert_ne!(normal_key, bypass_key);
    assert!(app.final_composite_cache.contains_key(&normal_key));
    app.toggle_analysis_mode();
    assert!(!app.analysis_mode && !app.post_filter_bypassed);
    // The fake service stays available independently of the runner's GPU.
    let actual = super::super::with_ai_colorize_directml_available_for_test(|| {
        app.ensure_final_composite_material(ctx, 0).unwrap()
    });
    assert_eq!(actual.source_texture_id(), normal.source_texture_id());
    let EntryAiColorize::Applied(actual_result) =
        &app.final_composite_cache[&normal_key].ai_colorize
    else {
        panic!("the normal final must retain its Applied inference input");
    };
    assert!(Arc::ptr_eq(actual_result, inferred));
    assert!(
        app.final_effect_pending.is_empty(),
        "no recomposition on exit"
    );
}

#[test]
fn ai_colorize_returned_mix_and_equal_page_save_keep_normal_through_analysis() {
    for edit_while_bypassed in [false, true] {
        for equal_save in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            app.settings.page_turn_animation_enabled = false;
            let inferred = result([220, 110, 50]);
            let (key, normal, _) = install_final(
                &mut app,
                &ctx,
                EntryAiColorize::Applied(inferred.clone()),
                egui::Color32::RED,
            );
            assert_eq!(app.effective_params(0).colorize.ai_mix, 100);
            if edit_while_bypassed {
                app.toggle_analysis_mode();
                assert!(app.post_filter_bypassed);
            }
            change_final_stage(&mut app, |p| p.colorize.ai_mix = 60);
            assert!(app.final_composite_cache[&key].colorize_input_only);
            change_final_stage(&mut app, |p| p.colorize.ai_mix = 100);
            assert!(!app.final_composite_cache[&key].colorize_input_only);
            if equal_save {
                let params = app.effective_params(0).clone();
                app.set_page_params(0, params);
                assert!(!app.final_composite_cache[&key].colorize_input_only);
            }
            assert_normal_ai_final_survives_analysis(&mut app, &ctx, key, &normal, &inferred);
        }
    }
}

#[test]
fn ai_colorize_standard_returned_mix_keeps_normal_through_analysis() {
    for favorite in [false, true] {
        for edit_while_bypassed in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            app.settings.page_turn_animation_enabled = false;
            let id = colorize_standard_fixture(&mut app, favorite);
            let inferred = result([220, 110, 50]);
            let (key, normal, _) = install_final(
                &mut app,
                &ctx,
                EntryAiColorize::Applied(inferred.clone()),
                egui::Color32::RED,
            );
            let original = app.effective_params(0).clone();
            assert_eq!(original.colorize.ai_mix, 100);
            if edit_while_bypassed {
                app.toggle_analysis_mode();
                assert!(app.post_filter_bypassed);
            }
            let mut changed = original.clone();
            changed.colorize.ai_mix = 60;
            persist_colorize_standard(&mut app, id, changed);
            assert!(app.final_composite_cache[&key].colorize_input_only);
            persist_colorize_standard(&mut app, id, original.clone());
            assert!(!app.final_composite_cache[&key].colorize_input_only);
            // Drag release saves the same value that is already in memory.
            persist_colorize_standard(&mut app, id, original);
            assert!(!app.final_composite_cache[&key].colorize_input_only);
            assert_normal_ai_final_survives_analysis(&mut app, &ctx, key, &normal, &inferred);
        }
    }
}

#[test]
fn ai_colorize_completed_mix_equal_page_and_standard_saves_keep_normal() {
    for scope in ["page", "global", "favorite"] {
        let ctx = egui::Context::default();
        let (mut app, _service, _) = fixture(&ctx);
        app.settings.page_turn_animation_enabled = false;
        let id = if scope == "page" {
            None
        } else {
            colorize_standard_fixture(&mut app, scope == "favorite")
        };
        let (old_key, _, _) = install_final(
            &mut app,
            &ctx,
            EntryAiColorize::Applied(result([220, 110, 50])),
            egui::Color32::RED,
        );
        let old = app.effective_params(0).clone();
        let mut changed = old.clone();
        changed.colorize.ai_mix = 60;
        // Model the panel's live in-memory write, followed by its normal
        // page-scoped invalidation. Full publication wins before drag release.
        if scope == "page" {
            app.adjustment_page_params.insert(0, changed.clone());
        } else if let Some(id) = id {
            app.adjustment_favorite_params.insert(id, changed.clone());
        } else {
            app.settings.global_preset = changed.clone();
        }
        app.clear_caches_for_param_change(0, &old, &changed);
        assert!(app.final_composite_cache[&old_key].colorize_input_only);
        let inferred = result([210, 100, 40]);
        let (key, normal, _) = install_final(
            &mut app,
            &ctx,
            EntryAiColorize::Applied(inferred.clone()),
            egui::Color32::from_rgb(210, 100, 40),
        );
        assert_ne!(key, old_key);
        assert!(!app.final_composite_cache.contains_key(&old_key));
        if scope == "page" {
            app.set_page_params(0, changed);
        } else {
            persist_colorize_standard(&mut app, id, changed);
            assert!(!app.adjustment_page_params.contains_key(&0));
        }
        assert!(
            !app.final_composite_cache[&key].colorize_input_only,
            "{scope}"
        );
        assert_normal_ai_final_survives_analysis(&mut app, &ctx, key, &normal, &inferred);
    }
}

#[test]
fn ai_colorize_standard_change_marks_old_full_but_reuses_ai_input() {
    for favorite in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service, _) = fixture(&ctx);
        let id = colorize_standard_fixture(&mut app, favorite);
        install_thumbnail(&mut app, &ctx);
        let inferred = result([220, 110, 50]);
        let (key, normal, _) = install_final(
            &mut app,
            &ctx,
            EntryAiColorize::Applied(inferred.clone()),
            egui::Color32::RED,
        );
        let mut changed = app.effective_params(0).clone();
        changed.colorize.ai_mix = 60;
        persist_colorize_standard(&mut app, id, changed);
        assert_eq!(app.effective_params(0).colorize.ai_mix, 60);
        assert!(!app.adjustment_page_params.contains_key(&0));
        assert!(app.final_composite_cache[&key].colorize_input_only);
        assert!(Arc::ptr_eq(
            &app.passthrough_ai_colorize_result(0).unwrap(),
            &inferred
        ));
        assert!(app.current_final_composite_material(0).is_none());
        assert!(!app.current_final_composite_is_complete(0));
        assert!(!app.final_composite_texture_is_complete(0, normal.source_texture()));
        let proxy = app.ensure_passthrough_material(&ctx, 0).unwrap();
        assert_ne!(proxy.source_texture_id(), normal.source_texture_id());
        assert!(
            app.current_passthrough_rendition_pixels_for_test(0)
                .unwrap()
                .pixels()
                .iter()
                .any(|pixel| pixel.r() != pixel.g())
        );
    }
}

#[test]
fn ai_colorize_standard_change_leaves_individual_current_unmarked() {
    for favorite in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service, _) = fixture(&ctx);
        app.settings.page_turn_animation_enabled = false;
        let id = colorize_standard_fixture(&mut app, favorite);
        let mut individual = app.effective_params(0).clone();
        individual.colorize.ai_mix = 80;
        app.set_page_params(0, individual.clone());
        let inferred = result([220, 110, 50]);
        let (key, normal, _) = install_final(
            &mut app,
            &ctx,
            EntryAiColorize::Applied(inferred.clone()),
            egui::Color32::RED,
        );
        let mut standard = app.effective_default_for_idx(0).clone();
        standard.colorize.ai_mix = 60;
        persist_colorize_standard(&mut app, id, standard);
        assert_eq!(app.effective_params(0), &individual);
        assert!(!app.final_composite_cache[&key].colorize_input_only);
        assert_normal_ai_final_survives_analysis(&mut app, &ctx, key, &normal, &inferred);
    }
}

#[test]
fn ai_colorize_retention_classifies_normal_hash_once_with_upscale_preparing_and_bypass() {
    use crate::ai::model_catalog::{UpscaleModelRef, UserModelId};
    for (preparing, standard, exact) in [
        (false, false, false),
        (false, false, true),
        (false, true, false),
        (false, true, true),
        (true, false, false),
        (true, false, true),
        (true, true, false),
        (true, true, true),
    ] {
        let ctx = egui::Context::default();
        let (mut app, _service, _) = fixture(&ctx);
        if preparing {
            app.upscale_selection.begin_user_loading();
            app.adjustment_page_params
                .get_mut(&0)
                .unwrap()
                .upscale_model = Some(UpscaleModelRef::User(UserModelId([1; 16])).as_saved());
        }
        assert_eq!(
            app.upscale_selection_pending(0, app.effective_params(0)),
            preparing
        );
        let inferred = result([220, 110, 50]);
        let (normal_key, _, pixels) = install_final(
            &mut app,
            &ctx,
            EntryAiColorize::Applied(inferred.clone()),
            egui::Color32::RED,
        );
        assert_eq!(
            normal_key.params_hash != app.final_composite_params_hash(app.effective_params(0)),
            preparing
        );
        for offset in 1..=128 {
            let mut key = normal_key;
            key.params_hash = key.params_hash.wrapping_add(offset);
            let mut entry = FinalCompositeEntry::raster(
                None,
                pixels.resolution(),
                pixels.clone(),
                app.final_composite_cache[&normal_key].texture.clone(),
                DISPLAY_IMAGE_TEXTURE_OPTIONS,
                true,
            );
            entry.ai_colorize = EntryAiColorize::Applied(inferred.clone());
            entry.ai_colorize_conditions =
                AiColorizeConditions::from_params(app.effective_params(0));
            app.final_composite_cache.insert(key, entry);
        }
        app.final_composite_cache
            .get_mut(&normal_key)
            .unwrap()
            .colorize_input_only = true;
        if !exact {
            app.final_composite_cache.remove(&normal_key);
        }
        let fallback_key = *app
            .final_composite_cache
            .iter()
            .filter(|(_, entry)| !entry.colorize_input_only)
            .max_by_key(|(_, entry)| entry.sequence)
            .unwrap()
            .0;
        app.post_filter_bypassed = true;
        let conditions = AiColorizeConditions::from_params(app.effective_params(0));
        let before = HashMap::from([(0, app.effective_params(0).clone())]);
        super::super::AI_COLORIZE_PARAMS_HASH_CALLS.with(|calls| calls.set(0));
        if standard {
            app.clear_color_caches_for_standard_change(&before);
        } else {
            app.clear_final_stage_only_caches(0, conditions);
        }
        assert_eq!(
            super::super::AI_COLORIZE_PARAMS_HASH_CALLS.with(|calls| calls.get()),
            1
        );
        assert_eq!(app.final_composite_cache.len(), 1);
        let expected_key = if exact { normal_key } else { fallback_key };
        assert_eq!(
            app.final_composite_cache[&expected_key].colorize_input_only,
            !exact
        );
    }
}

fn set_standard_in_memory(
    app: &mut App,
    favorite: Option<uuid::Uuid>,
    params: crate::adjustment::AdjustParams,
) {
    if let Some(id) = favorite {
        app.adjustment_favorite_params.insert(id, params);
    } else {
        app.settings.global_preset = params;
    }
}

fn drag_value(params: &mut crate::adjustment::AdjustParams, mix: bool, step: u8) {
    if mix {
        params.colorize.ai_mix = 10 + step * 10;
    } else {
        params.brightness = f32::from(step) * 5.0;
    }
}

fn standard_drag_release_case(exact: bool, upscale: bool) {
    for favorite in [false, true] {
        for mix in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            if upscale {
                app.settings.global_preset.upscale_model = Some("realesr_general_v3".into());
            }
            let id = colorize_standard_fixture(&mut app, favorite);
            install_thumbnail(&mut app, &ctx);
            let inferred = result([220, 110, 50]);
            let mut params = app.effective_params(0).clone();
            let mut last_key = None;
            let mut ai_keys = Vec::new();
            for step in 0..5 {
                drag_value(&mut params, mix, step);
                set_standard_in_memory(&mut app, id, params.clone());
                if upscale {
                    let ai_key = app
                        .final_ai_key_for_pixels(app.current_edit_result_key(0), [80, 120], &params)
                        .unwrap();
                    app.final_ai_cache.insert(
                        ai_key,
                        FinalAiEntry {
                            diagnostic_metadata: None,
                            sana_input: None,
                            canonical_dims: None,
                            source_size: [80, 120],
                            pixels: Arc::new(egui::ColorImage::filled(
                                [160, 240],
                                egui::Color32::GRAY,
                            )),
                            used_upscale: true,
                            info: Default::default(),
                        },
                    );
                    ai_keys.push(ai_key);
                }
                let (key, _, _) = install_final(
                    &mut app,
                    &ctx,
                    EntryAiColorize::Applied(inferred.clone()),
                    egui::Color32::from_rgb(200 + step, 100, 50),
                );
                if upscale {
                    let pixels = Arc::new(egui::ColorImage::filled([160, 240], egui::Color32::RED));
                    let texture = ctx.load_texture(
                        "scaled-final",
                        pixels.clone(),
                        DISPLAY_IMAGE_TEXTURE_OPTIONS,
                    );
                    app.bind_display_texture_identity(&texture, app.item_id(0));
                    let mut entry = FinalCompositeEntry::raster(
                        None,
                        [80, 120],
                        pixels,
                        texture,
                        DISPLAY_IMAGE_TEXTURE_OPTIONS,
                        true,
                    );
                    entry.ai_colorize_conditions = AiColorizeConditions::from_params(&params);
                    entry.ai_colorize = EntryAiColorize::Applied(inferred.clone());
                    entry.ai_applied = Some(FinalAiStages {
                        upscale: true,
                        ..Default::default()
                    });
                    app.final_composite_cache.insert(key, entry);
                }
                last_key = Some(key);
            }
            assert_eq!(app.final_composite_cache.len(), 5);
            let last_key = last_key.unwrap();
            let (target, expected_texture) = if exact {
                let target = params.clone();
                let texture = app.final_composite_cache[&last_key].texture.id();
                // Restore the previous value, as standard drag commit does.
                drag_value(&mut params, mix, 3);
                set_standard_in_memory(&mut app, id, params.clone());
                (target, texture)
            } else {
                drag_value(&mut params, mix, 5);
                set_standard_in_memory(&mut app, id, params.clone());
                let texture = app
                    .display_final_composite_entry(0, true, None)
                    .unwrap()
                    .1
                    .texture
                    .id();
                let target = params.clone();
                drag_value(&mut params, mix, 4);
                set_standard_in_memory(&mut app, id, params.clone());
                (target, texture)
            };
            persist_colorize_standard(&mut app, id, target);
            assert_eq!(app.final_composite_cache.len(), 1);
            let (&held_key, held) = app.final_composite_cache.iter().next().unwrap();
            assert_eq!(held.texture.id(), expected_texture);
            assert_eq!(held.colorize_input_only, !exact);
            if upscale {
                for key in ai_keys {
                    assert_eq!(app.final_ai_cache.contains_key(&key), mix);
                }
                assert_eq!(held.pixels.resolution(), [160, 240]);
            }
            if exact {
                assert_eq!(held_key, last_key);
                assert_eq!(
                    app.current_final_composite_material(0)
                        .unwrap()
                        .source_texture_id(),
                    expected_texture
                );
            } else {
                assert_colored_proxy(&mut app, &ctx, &inferred, "standard drag release");
                let (new_key, new, _) = install_final(
                    &mut app,
                    &ctx,
                    EntryAiColorize::Applied(inferred.clone()),
                    egui::Color32::BLUE,
                );
                assert_ne!(new_key, held_key);
                assert_eq!(app.final_composite_cache.len(), 1);
                assert_eq!(
                    app.final_composite_cache[&new_key].texture.id(),
                    new.source_texture_id()
                );
                assert!(!app.final_composite_cache[&new_key].colorize_input_only);
            }
        }
    }
}

#[test]
fn ai_colorize_standard_drag_release_keeps_only_exact_final() {
    standard_drag_release_case(true, false);
}

#[test]
fn ai_colorize_standard_drag_release_keeps_displayed_input_until_publication() {
    standard_drag_release_case(false, false);
}

#[test]
fn ai_colorize_upscaled_standard_drag_release_keeps_one_and_preserves_ai_policy() {
    standard_drag_release_case(true, true);
    standard_drag_release_case(false, true);
}

#[test]
fn ai_colorize_duplicate_page_drag_release_prunes_sibling_slot() {
    use crate::app::AdjustmentDragSession;
    for exact in [false, true] {
        for return_to_origin in [false, true] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            app.items[1] = app.items[0].clone();
            app.page_edit_snapshot =
                Some(Box::new(crate::app::page_edit_snapshot::PageEditSnapshot {
                    order: Arc::new(
                        crate::app::page_edit_snapshot::PageKeyOrder::from_items(&app.items)
                            .unwrap(),
                    ),
                    ..Default::default()
                }));
            app.settings.global_preset.brightness = -7.0;
            let before = app.effective_params(0).clone();
            let owner = app.capture_page_edit_owner(0).unwrap();
            assert!(owner.slots.contains(&1));
            app.adjustment_drag_session = Some(Box::new(AdjustmentDragSession {
                fs_idx: 0,
                owner,
                draft: Some(before.clone()),
                before: Some(before),
            }));
            let inferred = result([220, 110, 50]);
            for step in 0..5 {
                let mut params = app.effective_params(0).clone();
                drag_value(&mut params, true, step);
                app.adjustment_drag_session.as_mut().unwrap().draft = Some(params);
                app.project_adjustment_page_edit_document();
                let (key, _, pixels) = install_final(
                    &mut app,
                    &ctx,
                    EntryAiColorize::Applied(inferred.clone()),
                    egui::Color32::RED,
                );
                let texture = ctx.load_texture(
                    "sibling-final",
                    pixels.clone(),
                    DISPLAY_IMAGE_TEXTURE_OPTIONS,
                );
                app.bind_display_texture_identity(&texture, app.item_id(1));
                let mut sibling = FinalCompositeEntry::raster(
                    None,
                    [80, 120],
                    pixels,
                    texture,
                    DISPLAY_IMAGE_TEXTURE_OPTIONS,
                    true,
                );
                sibling.ai_colorize = EntryAiColorize::Applied(inferred.clone());
                sibling.ai_colorize_conditions =
                    AiColorizeConditions::from_params(app.effective_params(1));
                let sibling_key = FinalCompositeKey {
                    edit_key: app.current_edit_result_key(1),
                    ..key
                };
                app.final_composite_cache.insert(sibling_key, sibling);
            }
            assert_eq!(
                app.final_composite_cache
                    .iter()
                    .filter(|(key, _)| key.edit_key.idx == 1)
                    .count(),
                5
            );
            if return_to_origin {
                let before = app.adjustment_drag_session.as_ref().unwrap().before.clone();
                app.adjustment_drag_session.as_mut().unwrap().draft = before;
                app.project_adjustment_page_edit_document();
            } else if !exact {
                let mut params = app.effective_params(0).clone();
                drag_value(&mut params, true, 5);
                app.adjustment_drag_session.as_mut().unwrap().draft = Some(params);
                app.project_adjustment_page_edit_document();
            }
            let expected = app
                .display_final_composite_entry(1, true, None)
                .unwrap()
                .1
                .texture
                .id();
            let stamp = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample();
            let session = app.adjustment_drag_session.take().unwrap();
            app.commit_adjustment_page_edit_session(*session);
            if return_to_origin {
                assert_eq!(
                    crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample(),
                    stamp
                );
            }
            let entries: Vec<_> = app
                .final_composite_cache
                .iter()
                .filter(|(key, _)| key.edit_key.idx == 1)
                .collect();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].1.colorize_input_only, !exact || return_to_origin);
            assert_eq!(entries[0].1.texture.id(), expected);
        }
    }
}

#[test]
fn lut_standard_drag_release_removes_all_old_finals() {
    for favorite in [false, true] {
        for mix in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            app.settings.global_preset.colorize.method = ColorizeMethod::Lut;
            let id = colorize_standard_fixture(&mut app, favorite);
            let mut params = app.effective_params(0).clone();
            for step in 0..5 {
                drag_value(&mut params, mix, step);
                set_standard_in_memory(&mut app, id, params.clone());
                install_final(
                    &mut app,
                    &ctx,
                    EntryAiColorize::NotApplicable,
                    egui::Color32::RED,
                );
            }
            assert_eq!(app.final_composite_cache.len(), 5);
            persist_colorize_standard(&mut app, id, params);
            assert!(app.final_composite_cache.is_empty());
        }
    }
}

#[test]
fn ai_colorize_release_with_only_marked_inputs_keeps_newest_reusable_input() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    install_thumbnail(&mut app, &ctx);
    let inferred = result([220, 110, 50]);
    for step in 0..5 {
        drag_value(app.adjustment_page_params.get_mut(&0).unwrap(), true, step);
        install_final(
            &mut app,
            &ctx,
            EntryAiColorize::Applied(inferred.clone()),
            egui::Color32::RED,
        );
    }
    // Mark after publication so insert cannot retire earlier candidates.
    for entry in app.final_composite_cache.values_mut() {
        entry.colorize_input_only = true;
    }
    drag_value(app.adjustment_page_params.get_mut(&0).unwrap(), true, 5);
    let expected = *app
        .final_composite_cache
        .iter()
        .max_by_key(|(_, entry)| entry.sequence)
        .unwrap()
        .0;
    let conditions = AiColorizeConditions::from_params(app.effective_params(0));
    app.clear_final_stage_only_caches(0, conditions);
    assert_eq!(app.final_composite_cache.len(), 1);
    assert!(app.final_composite_cache[&expected].colorize_input_only);
    assert_colored_proxy(&mut app, &ctx, &inferred, "newest marked input");
}

#[test]
fn composite_1226_displayed_exact_becomes_newest_substitute_in_any_publication_order() {
    for order in [[0, 1, 2], [2, 0, 1], [1, 2, 0]] {
        let ctx = egui::Context::default();
        let (mut app, _service, _) = fixture(&ctx);
        let base = app.effective_params(0).clone();
        let mut keys = HashMap::new();
        for value in order {
            let mut params = base.clone();
            params.brightness = value as f32 * 10.0;
            app.adjustment_page_params.insert(0, params);
            let (key, _, _) = install_final(
                &mut app,
                &ctx,
                EntryAiColorize::Applied(result([200, 50, value])),
                egui::Color32::RED,
            );
            keys.insert(value, key);
        }
        for value in [0, 2, 1, 0] {
            let mut params = base.clone();
            params.brightness = value as f32 * 10.0;
            app.adjustment_page_params.insert(0, params.clone());
            let texture = app.final_composite_cache[&keys[&value]].texture.id();
            // Actual continuous-display observer, including return to an old exact key.
            let resource = app.current_final_composite_material(0).unwrap();
            assert_eq!(resource.source_texture_id(), texture);
            app.observe_continuous_page_processed_texture(0, &resource);
            params.brightness = 99.0;
            app.adjustment_page_params.insert(0, params);
            assert_eq!(
                app.current_final_composite_material(0)
                    .unwrap()
                    .source_texture_id(),
                texture
            );
            assert!(Arc::ptr_eq(
                &app.passthrough_ai_colorize_result(0).unwrap(),
                match &app.final_composite_cache[&keys[&value]].ai_colorize {
                    EntryAiColorize::Applied(result) => result,
                    _ => unreachable!(),
                }
            ));
        }
        // Newer but ineligible entries cannot displace the displayed complete one.
        let expected = keys[&0];
        let (incomplete, _, _) = install_final(
            &mut app,
            &ctx,
            EntryAiColorize::NotApplicable,
            egui::Color32::BLUE,
        );
        app.final_composite_cache
            .get_mut(&incomplete)
            .unwrap()
            .complete = false;
        app.adjustment_page_params.get_mut(&0).unwrap().brightness = 98.0;
        assert_eq!(
            app.display_final_composite_entry(0, true, None).unwrap().0,
            expected
        );
        app.final_composite_cache
            .get_mut(&incomplete)
            .unwrap()
            .colorize_input_only = true;
        assert_eq!(
            app.current_final_composite_material(0)
                .unwrap()
                .source_texture_id(),
            app.final_composite_cache[&expected].texture.id()
        );
    }
}

#[test]
fn composite_1226_standard_panel_return_to_origin_compacts_neighbour_without_page_writes() {
    for favorite in [false, true] {
        for boundary in [false, true] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            colorize_standard_fixture(&mut app, favorite);
            app.adjustment_page_params.clear();
            let before = app.effective_params(0).clone();
            for brightness in [10.0, 20.0, before.brightness] {
                let old = app.effective_params(0).clone();
                let mut next = old.clone();
                next.brightness = brightness;
                app.apply_adjustment_panel_edit_frame(
                    0,
                    crate::app::AdjustScopeSelection::Standard,
                    old,
                    next,
                    true,
                    true,
                    false,
                );
                install_final_at(
                    &mut app,
                    &ctx,
                    1,
                    EntryAiColorize::Applied(result([200, 50, 10])),
                    egui::Color32::RED,
                );
            }
            assert_eq!(
                app.final_composite_cache
                    .keys()
                    .filter(|key| key.edit_key.idx == 1)
                    .count(),
                3
            );
            let stamp = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample();
            if boundary {
                app.finish_adjustment_drag_context_boundary();
            } else {
                app.apply_adjustment_panel_edit_frame(
                    0,
                    crate::app::AdjustScopeSelection::Standard,
                    before.clone(),
                    before.clone(),
                    false,
                    false,
                    false,
                );
            }
            assert_eq!(
                app.final_composite_cache
                    .keys()
                    .filter(|key| key.edit_key.idx == 1)
                    .count(),
                1
            );
            assert_eq!(app.effective_params(0), &before);
            assert_eq!(
                crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample(),
                stamp
            );
        }
    }
}

#[test]
fn composite_1226_continuous_prefetch_completion_removes_indicator() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    app.items = (0..9)
        .map(|i| {
            crate::grid_item::GridItem::Image(std::path::PathBuf::from(format!("page-{i}.png")))
        })
        .collect();
    app.visible_indices = (0..9).collect();
    app.adjustment_page_params.clear();
    app.fullscreen_idx = Some(4);
    app.settings.ai_upscale_prefetch_forward = 3;
    app.settings.ai_upscale_prefetch_back = 2;
    app.settings.page_turn_animation_enabled = false;
    for mode in [
        crate::settings::SpreadMode::Single,
        crate::settings::SpreadMode::Ltr,
    ] {
        // Paged plans preserve all released targets, including spread rounding.
        app.reading_flow = ReadingFlow::Paged;
        app.spread_mode = mode;
        let expected = app.ai_prefetch_plan(4).unwrap().targets;
        assert_eq!(app.colorize_prefetch_plan(4).unwrap().targets, expected);
    }
    app.reading_flow = ReadingFlow::Vertical;
    app.fs_vertical_cache_keep_set = (2..=6).collect();
    let plan = app.colorize_prefetch_plan(4).unwrap();
    assert_eq!(
        plan.targets
            .iter()
            .map(|&(_, idx)| idx)
            .collect::<HashSet<_>>(),
        HashSet::from([2, 3, 5, 6])
    );
    assert!(app.ai_colorize_prefetch_indicator(4, &plan).is_some());
    for idx in 2..=6 {
        install_final_at(
            &mut app,
            &ctx,
            idx,
            EntryAiColorize::Applied(result([200, 50, 10])),
            egui::Color32::RED,
        );
    }
    app.prefetch_final_effects(&ctx, 4, None);
    assert!(app.final_effect_pending.is_empty());
    let plan = app.colorize_prefetch_plan(4).unwrap();
    assert!(app.ai_colorize_prefetch_indicator(4, &plan).is_none());
    assert_eq!(app.ai_prefetch_plan(4).unwrap().targets.len(), 5);
}

#[test]
fn composite_1226_picker_return_to_origin_compacts_neighbour_without_page_writes() {
    use crate::adjustment::PostFilter;
    use crate::ring_shortcut::RingShortcutContext;
    for favorite in [false, true] {
        for commit in [false, true] {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx);
            colorize_standard_fixture(&mut app, favorite);
            app.adjustment_page_params.clear();
            app.fullscreen_idx = Some(0);
            app.ring_picker = Some(Box::new(
                app.build_ring_picker_state(RingShortcutContext::ImageFullscreen),
            ));
            let before = app.effective_params(0).clone();
            for filter in [
                PostFilter::Sepia,
                PostFilter::MonoNeutral,
                before.post_filter,
            ] {
                app.set_ring_picker_post_filter_selection_for_test(&ctx, filter);
                install_final_at(
                    &mut app,
                    &ctx,
                    1,
                    EntryAiColorize::Applied(result([200, 50, 10])),
                    egui::Color32::RED,
                );
            }
            assert_eq!(
                app.final_composite_cache
                    .keys()
                    .filter(|key| key.edit_key.idx == 1)
                    .count(),
                3
            );
            let stamp = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample();
            if commit {
                app.commit_ring_picker(&ctx);
            } else {
                app.finish_rating_picker_for_manual_navigation();
            }
            assert_eq!(
                app.final_composite_cache
                    .keys()
                    .filter(|key| key.edit_key.idx == 1)
                    .count(),
                1
            );
            assert_eq!(app.effective_params(0), &before);
            assert_eq!(
                crate::page_edit_write_epoch::PAGE_EDIT_WRITES.sample(),
                stamp
            );
        }
    }
}

#[test]
fn composite_1226_retention_prefers_usable_unmarked_over_newer_marked_or_unfinished() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    let mut keys = Vec::new();
    for value in 0..4 {
        app.adjustment_page_params.get_mut(&0).unwrap().brightness = value as f32;
        keys.push(
            install_final(
                &mut app,
                &ctx,
                EntryAiColorize::Applied(result([200, 50, 10])),
                egui::Color32::RED,
            )
            .0,
        );
    }
    app.final_composite_cache
        .get_mut(&keys[0])
        .unwrap()
        .colorize_input_only = true;
    app.final_composite_cache
        .get_mut(&keys[2])
        .unwrap()
        .complete = false;
    app.final_composite_cache
        .get_mut(&keys[3])
        .unwrap()
        .ai_colorize = EntryAiColorize::NotApplicable;
    // Give the marked candidate the smallest hash and newest publication number.
    let mut marked_key = keys[0];
    let entry = app.final_composite_cache.remove(&marked_key).unwrap();
    marked_key.params_hash = 0;
    app.final_composite_cache.insert(marked_key, entry);
    app.adjustment_page_params.get_mut(&0).unwrap().brightness = 99.0;
    let conditions = AiColorizeConditions::from_params(app.effective_params(0));
    app.clear_final_stage_only_caches(0, conditions);
    assert_eq!(app.final_composite_cache.len(), 1);
    assert!(app.final_composite_cache.contains_key(&keys[1]));
}

#[cfg(windows)]
#[test]
fn composite_1226_finish_and_display_touch_only_mounted_context() {
    use crate::app::viewer_context_registry::BuildOutcome;
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx);
    let mut identities = Vec::new();
    for brightness in [0.0, 10.0, 20.0] {
        app.adjustment_page_params.get_mut(&0).unwrap().brightness = brightness;
        let (key, _, _) = install_final(
            &mut app,
            &ctx,
            EntryAiColorize::Applied(result([200, 50, 10])),
            egui::Color32::RED,
        );
        let entry = &app.final_composite_cache[&key];
        identities.push((key, entry.sequence, entry.texture.id()));
    }
    let a = app.projected_viewer_context_id();
    let b = app
        .build_viewer_context("composite_1226_sibling", |owner, _| {
            owner.items = vec![crate::grid_item::GridItem::Image(
                "composite-sibling.png".into(),
            )];
            owner.fullscreen_idx = Some(0);
            owner
                .adjustment_page_params
                .insert(0, owner.settings.global_preset.clone());
            BuildOutcome::Commit
        })
        .unwrap();
    app.with_viewer_context_state(b, |owner| {
        let (_, resource, _) = install_final(
            owner,
            &ctx,
            EntryAiColorize::Applied(result([200, 50, 10])),
            egui::Color32::BLUE,
        );
        owner.observe_continuous_page_processed_texture(0, &resource);
        owner.finish_standard_adjustment_composites();
        owner
            .with_viewer_context_ref(a, |context| {
                let caches = context.texture_caches();
                assert_eq!(caches.final_composite_cache.len(), identities.len());
                for &(key, sequence, texture) in &identities {
                    let entry = &caches.final_composite_cache[&key];
                    assert_eq!(entry.sequence, sequence);
                    assert_eq!(entry.texture.id(), texture);
                }
            })
            .unwrap();
    })
    .unwrap();
    assert_eq!(app.projected_viewer_context_id(), a);
}
