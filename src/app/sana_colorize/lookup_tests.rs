//! The real hash boundary is counted only on this test thread, never in App state.
use super::*;
use crate::ai::sana_colorize::service::test_ticket_for_test;
use crate::app::prefetch_policy::AiPrefetchPlan;
use crate::colorize::{ColorizeMethod, ColorizeMode};

fn fixture(
    ctx: &egui::Context,
    bg: u8,
    complete: bool,
    applied: bool,
) -> (
    crate::app::AppTestEnvForTest,
    Arc<SanaColorizeService>,
    FinalCompositeKey,
) {
    let mut app = crate::app::final_prepare::tests::app(ctx);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.fs_transparent_bg_mode = bg;
    let mut params = crate::adjustment::AdjustParams::default();
    params.colorize.method = ColorizeMethod::Ai;
    params.colorize.mode = ColorizeMode::AllImages;
    if bg == 1 {
        params.upscale_model = Some(
            crate::ai::ModelKind::UpscaleRealEsrganX4Plus
                .as_str()
                .into(),
        );
    }
    app.adjustment_page_params.insert(0, params);
    let (service, ticket) = test_ticket_for_test(TicketState::Waiting);
    assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
    let pixels = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY));
    let texture = ctx.load_texture(
        "ai_colorize_lookup",
        pixels.clone(),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    app.bind_display_texture_identity(&texture, app.item_id(0));
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(0),
        pixels.resolution(),
        app.effective_params(0),
    );
    assert_eq!(key.bg, bg);
    let mut entry = FinalCompositeEntry::raster(
        None,
        pixels.resolution(),
        pixels.clone(),
        texture,
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
        complete,
    );
    entry.ai_colorize = if applied {
        EntryAiColorize::Applied(Arc::new(AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![200, 40, 60],
        }))
    } else {
        AiColorizeOutcome::Pending {
            ticket,
            base: pixels,
        }
        .into()
    };
    app.final_composite_cache.insert(key, entry);
    (app, service, key)
}

fn reset_hash_calls() {
    AI_COLORIZE_PARAMS_HASH_CALLS.with(|calls| calls.set(0));
}

fn hash_calls() -> usize {
    AI_COLORIZE_PARAMS_HASH_CALLS.with(Cell::get)
}

#[test]
fn ai_colorize_status_lut_and_disabled_skip_key_hashing() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx, 0, true, false);
    for (method, mode) in [
        (ColorizeMethod::Lut, ColorizeMode::AllImages),
        (ColorizeMethod::Lut, ColorizeMode::Disabled),
        (ColorizeMethod::Ai, ColorizeMode::Disabled),
    ] {
        let params = app.adjustment_page_params.get_mut(&0).unwrap();
        params.colorize.method = method;
        params.colorize.mode = mode;
        reset_hash_calls();
        assert!(!app.ai_colorize_display_pending(0));
        assert_eq!(
            hash_calls(),
            0,
            "inactive colorization never hashes cache keys"
        );
    }
}

#[test]
fn ai_colorize_status_candidate_lookup_matches_exact_entry_with_one_hash() {
    for bg in [0, 1] {
        for complete in [false, true] {
            for applied in [false, true] {
                let ctx = egui::Context::default();
                let (mut app, _service, key) = fixture(&ctx, bg, complete, applied);
                let original = &app.final_composite_cache[&key];
                let pixels = original.pixels.clone();
                let texture = original.texture.clone();
                let state = original.ai_colorize.clone();
                // A large stale cache must not multiply per-frame hashing work.
                for generation in 1..=512 {
                    let mut stale = key;
                    stale.edit_key.source_gen = stale.edit_key.source_gen.wrapping_add(generation);
                    let mut entry = FinalCompositeEntry::raster(
                        None,
                        pixels.resolution(),
                        pixels.clone(),
                        texture.clone(),
                        DISPLAY_IMAGE_TEXTURE_OPTIONS,
                        true,
                    );
                    entry.ai_colorize = state.clone();
                    app.final_composite_cache.insert(stale, entry);
                }
                let expected = app
                    .exact_complete_final_composite_entry(0)
                    .map(|(key, _)| key);
                reset_hash_calls();
                let actual = app
                    .ai_colorize_entry_candidates(0)
                    .into_iter()
                    .flatten()
                    .find(|(_, entry)| entry.complete)
                    .map(|(key, _)| key);
                assert_eq!(actual, expected);
                assert_eq!(hash_calls(), 1);
                reset_hash_calls();
                assert_eq!(app.ai_colorize_display_pending(0), complete && !applied);
                assert_eq!(hash_calls(), 1);
            }
        }
    }
}

#[test]
fn ai_colorize_status_candidates_reject_stale_keys_and_wrong_page_textures() {
    for stale in ["params", "source", "availability", "background", "texture"] {
        let ctx = egui::Context::default();
        let (mut app, service, key) = fixture(&ctx, 0, true, false);
        match stale {
            "params" => {
                app.adjustment_page_params
                    .get_mut(&0)
                    .unwrap()
                    .colorize
                    .ai_mix = 63
            }
            "source" | "background" => {
                let entry = app.final_composite_cache.remove(&key).unwrap();
                let mut changed = key;
                if stale == "source" {
                    changed.edit_key.source_gen = changed.edit_key.source_gen.wrapping_add(1);
                } else {
                    changed.bg = 1;
                    app.fs_transparent_bg_mode = 1;
                }
                app.final_composite_cache.insert(changed, entry);
            }
            "availability" => {
                service.set_admission(Admission::Closed(ClosedReason::ModeRestricted))
            }
            "texture" => {
                let pixels = app.final_composite_cache[&key].pixels.clone();
                let texture = ctx.load_texture(
                    "ai_colorize_wrong_page",
                    pixels,
                    DISPLAY_IMAGE_TEXTURE_OPTIONS,
                );
                app.bind_display_texture_identity(&texture, app.item_id(1));
                app.final_composite_cache.get_mut(&key).unwrap().texture = texture;
            }
            _ => unreachable!(),
        }
        // The wrong-page case deliberately trips the display-identity check.
        let _expected = (stale == "texture").then(crate::item_identity::expect_mismatch);
        assert!(
            app.exact_complete_final_composite_entry(0).is_none(),
            "{stale}"
        );
        reset_hash_calls();
        assert!(!app.ai_colorize_display_pending(0), "{stale}");
        assert_eq!(hash_calls(), 1, "{stale}");
    }
}

#[test]
fn ai_colorize_exact_material_observers_hash_once_with_many_stale_entries() {
    let ctx = egui::Context::default();
    let (mut app, _service, key) = fixture(&ctx, 0, true, true);
    let texture = app.final_composite_cache[&key].texture.clone();
    let pixels = app.final_composite_cache[&key].pixels.clone();
    for generation in 1..=512 {
        let mut stale = key;
        stale.edit_key.source_gen = stale.edit_key.source_gen.wrapping_add(generation);
        let mut entry = FinalCompositeEntry::raster(
            None,
            pixels.resolution(),
            pixels.clone(),
            texture.clone(),
            DISPLAY_IMAGE_TEXTURE_OPTIONS,
            true,
        );
        entry.colorize_input_only = true;
        app.final_composite_cache.insert(stale, entry);
    }
    reset_hash_calls();
    assert!(app.current_final_composite_material(0).is_some());
    // test_script_support::test_script_resource_content_proof の final_composite_texture_is_complete が追加の 1 回を計算する。
    assert_eq!(
        hash_calls(),
        if cfg!(feature = "test-script") { 2 } else { 1 }
    );
    reset_hash_calls();
    assert!(app.final_composite_texture_is_complete(0, &texture));
    assert_eq!(hash_calls(), 1);
    reset_hash_calls();
    assert!(app.exact_complete_final_composite_entry(0).is_some());
    assert_eq!(hash_calls(), 1);
}

#[test]
fn ai_colorize_retention_without_candidate_skips_key_hashing() {
    // None policy, no entry, non-Applied, incomplete and different inference
    // input must be rejected before hashing or current_edit_result_key.
    for case in 0..5 {
        let ctx = egui::Context::default();
        let (mut app, _service, key) = fixture(&ctx, 0, true, true);
        let conditions = AiColorizeConditions::from_params(app.effective_params(0));
        let entry = app.final_composite_cache.get_mut(&key).unwrap();
        entry.ai_colorize_conditions = conditions;
        let policy = if case == 0 { None } else { conditions };
        if case == 2 {
            entry.ai_colorize = EntryAiColorize::NotApplicable;
        }
        if case == 3 {
            entry.complete = false;
        }
        if case == 4 {
            entry.ai_colorize_conditions = None;
        }
        if case == 1 {
            app.final_composite_cache.remove(&key);
        }
        reset_hash_calls();
        assert!(
            app.select_retained_colorize_inputs([(0, policy), (usize::MAX, conditions)])
                .is_empty()
        );
        assert_eq!(hash_calls(), 0, "case={case}");
    }
    let ctx = egui::Context::default();
    let (mut app, _service, key) = fixture(&ctx, 0, true, true);
    let conditions = AiColorizeConditions::from_params(app.effective_params(0));
    app.final_composite_cache
        .get_mut(&key)
        .unwrap()
        .ai_colorize_conditions = conditions;
    reset_hash_calls();
    let selected = app.select_retained_colorize_inputs([(0, conditions), (0, conditions)]);
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[&0].key, key);
    assert!(selected[&0].current);
    assert_eq!(hash_calls(), 1, "retainable page hashes once");
}

#[test]
fn ai_colorize_retention_rejects_unusable_exact_before_selecting_old_input() {
    for stale in ["edit", "background", "texture"] {
        let ctx = egui::Context::default();
        let (mut app, _service, key) = fixture(&ctx, 0, true, true);
        let conditions = AiColorizeConditions::from_params(app.effective_params(0));
        let mut exact = app.final_composite_cache.remove(&key).unwrap();
        exact.ai_colorize_conditions = conditions;
        let mut reusable = FinalCompositeEntry::raster(
            None,
            exact.source_size,
            exact.pixels.clone(),
            exact.texture.clone(),
            DISPLAY_IMAGE_TEXTURE_OPTIONS,
            true,
        );
        reusable.ai_colorize_conditions = conditions;
        let EntryAiColorize::Applied(result) = &exact.ai_colorize else {
            unreachable!()
        };
        reusable.ai_colorize = EntryAiColorize::Applied(result.clone());
        let reusable_key = FinalCompositeKey {
            params_hash: key.params_hash.wrapping_add(1),
            ..key
        };
        app.final_composite_cache.insert(reusable_key, reusable);
        let mut unusable_key = key;
        match stale {
            "edit" => {
                unusable_key.edit_key.source_gen = unusable_key.edit_key.source_gen.wrapping_add(1)
            }
            "background" => unusable_key.bg = 1,
            "texture" => {
                let texture = ctx.load_texture(
                    "wrong-retained-page",
                    exact.pixels.clone(),
                    DISPLAY_IMAGE_TEXTURE_OPTIONS,
                );
                app.bind_display_texture_identity(&texture, app.item_id(1));
                exact.texture = texture;
            }
            _ => unreachable!(),
        }
        app.final_composite_cache.insert(unusable_key, exact);
        let _expected = (stale == "texture").then(crate::item_identity::expect_mismatch);
        reset_hash_calls();
        let selected = app.select_retained_colorize_inputs([(0, conditions)]);
        assert_eq!(hash_calls(), 1, "{stale}");
        assert_eq!(selected.len(), 1, "{stale}");
        assert_eq!(selected[&0].key, reusable_key, "{stale}");
        assert!(!selected[&0].current, "{stale}");
        app.clear_final_stage_only_caches(0, conditions);
        assert_eq!(app.final_composite_cache.len(), 1, "{stale}");
        assert!(app.final_composite_cache[&reusable_key].colorize_input_only);
        assert!(app.passthrough_ai_colorize_result(0).is_some(), "{stale}");
    }
}

#[test]
fn composite_1226_exact_ensure_and_size_hash_once_per_page_not_per_resident_entry() {
    with_ai_colorize_directml_available_for_test(
        exact_ensure_and_size_hash_once_per_page_not_per_resident_entry,
    );
}

fn exact_ensure_and_size_hash_once_per_page_not_per_resident_entry() {
    let ctx = egui::Context::default();
    let (mut app, _service, key) = fixture(&ctx, 0, true, true);
    // The real ensure path derives availability, which is part of the key.
    app.sana_colorize_addon
        .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
    let entry = app.final_composite_cache.remove(&key).unwrap();
    app.reconcile_sana_colorize_service(&ctx);
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(0),
        entry.source_size,
        app.effective_params(0),
    );
    app.final_composite_cache.insert(key, entry);
    app.edit_result_cache.clear();
    app.final_ai_cache.clear();
    reset_hash_calls();
    assert!(app.ensure_final_composite_material(&ctx, 0).is_some());
    let ensure_hashes = hash_calls();
    let texture = app.final_composite_cache[&key].texture.clone();
    let pixels = app.final_composite_cache[&key].pixels.clone();
    for generation in 1..=512 {
        let mut unrelated = key;
        unrelated.edit_key = app.current_edit_result_key(1);
        unrelated.params_hash = generation;
        app.final_composite_cache.insert(
            unrelated,
            FinalCompositeEntry::raster(
                None,
                pixels.resolution(),
                pixels.clone(),
                texture.clone(),
                DISPLAY_IMAGE_TEXTURE_OPTIONS,
                true,
            ),
        );
    }
    reset_hash_calls();
    assert!(app.ensure_final_composite_material(&ctx, 0).is_some());
    assert_eq!(
        hash_calls(),
        ensure_hashes,
        "unrelated pages must not multiply parameter hashing"
    );
    reset_hash_calls();
    assert!(app.pre_ai_display_size_for_idx(0).is_some());
    assert_eq!(hash_calls(), 1);
    reset_hash_calls();
    app.observe_displayed_final_composite(0, texture.id());
    assert_eq!(
        hash_calls(),
        0,
        "the selected unmarked texture needs no parameter hash"
    );
    reset_hash_calls();
    app.observe_displayed_final_composite(0, egui::TextureId::User(999));
    assert_eq!(hash_calls(), 0, "reject a non-final texture before hashing");
}

#[test]
fn composite_1226_filter_reuses_positioned_plan_without_resolving_targets_again() {
    let ctx = egui::Context::default();
    let (mut app, _service, _) = fixture(&ctx, 0, true, true);
    app.reading_flow = crate::settings::ReadingFlow::Vertical;
    app.fs_vertical_cache_keep_set = HashSet::from([1]);
    // A supplied positioned plan is authoritative even if current inputs no
    // longer describe the same list. Filtering must not call ai_prefetch_plan.
    let plan = AiPrefetchPlan {
        current_position: 17,
        targets: vec![(18, 1), (19, 2)],
    };
    assert_eq!(
        app.filter_colorize_prefetch_plan(plan),
        AiPrefetchPlan {
            current_position: 17,
            targets: vec![(18, 1)]
        }
    );
}
