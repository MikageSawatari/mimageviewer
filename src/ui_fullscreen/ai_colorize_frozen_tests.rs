//! Freeze the real continuous presentation with managed textures and no renderer.
use super::*;
use crate::ai::sana_colorize::AiColorizeResult;
use crate::ai::sana_colorize::service::{SanaColorizeService, TicketState, test_ticket_for_test};
use crate::app::sana_colorize::EntryAiColorize;

struct Fixture {
    app: crate::app::AppTestEnvForTest,
    _service: Arc<SanaColorizeService>,
    key: crate::app::FinalCompositeKey,
    old: FullscreenPaintResource,
    new: FullscreenPaintResource,
}

fn result() -> Arc<AiColorizeResult> {
    Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: vec![220, 110, 50],
    })
}

fn install_final(
    app: &mut App,
    ctx: &egui::Context,
    ai_colorize: EntryAiColorize,
    color: egui::Color32,
) -> (crate::app::FinalCompositeKey, FullscreenPaintResource) {
    let pixels = Arc::new(egui::ColorImage::filled([80, 120], color));
    let texture = ctx.load_texture(
        "ai_colorize_frozen",
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    app.bind_display_texture_identity(&texture, app.item_id(0));
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(0),
        pixels.resolution(),
        app.effective_params(0),
    );
    let mut entry = crate::app::FinalCompositeEntry::raster(
        None,
        pixels.resolution(),
        pixels,
        texture,
        egui::TextureOptions::LINEAR,
        true,
    );
    entry.ai_colorize = ai_colorize;
    app.final_composite_cache.insert(key, entry);
    (key, app.current_final_composite_material(0).unwrap())
}

fn fixture(ctx: &egui::Context) -> Fixture {
    let mut app = page_turn_submission_tests::ready_app(ctx, SpreadMode::Single);
    app.wgpu_render_state = None;
    app.reading_flow = ReadingFlow::Vertical;
    app.settings.fullscreen_fit_mode = FullscreenFitMode::Page;
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.sana_colorize_addon
        .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
    let (service, ticket) = test_ticket_for_test(TicketState::Waiting);
    app.install_ai_colorize_service_for_draw_test(Arc::clone(&service));
    let mut params = crate::adjustment::AdjustParams::default();
    params.colorize.method = crate::colorize::ColorizeMethod::Ai;
    params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
    app.adjustment_page_params.insert(0, params);
    for idx in 0..app.items.len() {
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::None);
    }
    app.fs_vertical_cache_keep_set.insert(0);
    let (_, old) = install_final(
        &mut app,
        ctx,
        EntryAiColorize::Applied(result()),
        egui::Color32::RED,
    );
    let (key, new) = install_final(
        &mut app,
        ctx,
        crate::final_composite::AiColorizeOutcome::Pending {
            ticket,
            base: Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY)),
        }
        .into(),
        egui::Color32::GRAY,
    );
    let items_generation = app.items_generation;
    app.continuous_page_transitions.insert(
        0,
        crate::app::ContinuousPageTransition {
            ai_applied: true,
            texture: old.clone(),
            items_generation,
        },
    );
    assert_ne!(old.source_texture_id(), new.source_texture_id());
    assert_eq!(
        app.continuous_page_transition_texture(0)
            .unwrap()
            .source_texture_id(),
        old.source_texture_id()
    );
    Fixture {
        app,
        _service: service,
        key,
        old,
        new,
    }
}

fn assert_frozen_source(fixture: &mut Fixture, ctx: &egui::Context, expected: egui::TextureId) {
    assert!(fixture.app.wgpu_render_state.is_none());
    let pages = fixture.app.detached_continuous_frozen_pages_for_snapshot(
        ctx,
        1,
        0,
        crate::detached_window_geometry::PhysicalWindowPlacement {
            outer: crate::detached_window_geometry::PhysicalRect {
                left: 0,
                top: 0,
                right: 1200,
                bottom: 800,
            },
            maximized: false,
        },
    );
    let page = pages
        .iter()
        .find(|page| page.texture.page_idx() == Some(0))
        .expect("the frozen presentation contains its current page");
    assert_eq!(page.texture.source_texture_id(), expected);
    assert!(fixture.app.continuous_page_transitions[&0].ai_applied);
}

#[test]
fn ai_colorize_frozen_continuous_keeps_old_color_while_new_is_pending() {
    let ctx = egui::Context::default();
    let mut fixture = fixture(&ctx);
    let old = fixture.old.source_texture_id();
    assert_frozen_source(&mut fixture, &ctx, old);
}

fn assert_terminal_frozen_source(terminal: EntryAiColorize) {
    let ctx = egui::Context::default();
    let mut fixture = fixture(&ctx);
    fixture
        .app
        .final_composite_cache
        .get_mut(&fixture.key)
        .unwrap()
        .ai_colorize = terminal;
    let new = fixture.new.source_texture_id();
    assert_frozen_source(&mut fixture, &ctx, new);
}

#[test]
fn ai_colorize_frozen_continuous_selects_new_applied_material() {
    assert_terminal_frozen_source(EntryAiColorize::Applied(result()));
}

#[test]
fn ai_colorize_frozen_continuous_selects_new_skipped_material() {
    assert_terminal_frozen_source(EntryAiColorize::Skipped(
        crate::final_composite::AiColorizeAvailability {
            kind: crate::final_composite::AiColorizeAvailabilityKind::NotInstalled,
            revision: 0,
        },
    ));
}

#[test]
fn ai_colorize_frozen_continuous_selects_new_failed_material() {
    assert_terminal_frozen_source(
        crate::final_composite::AiColorizeOutcome::Failed("terminal fixture".into()).into(),
    );
}
