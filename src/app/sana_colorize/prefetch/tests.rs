use super::*;
use crate::ai::sana_colorize::service::test_ticket_for_test;
use crate::colorize::{ColorizeMethod, ColorizeMode};

fn fixture(ctx: &egui::Context) -> (crate::app::AppTestEnvForTest, Arc<SanaColorizeService>) {
    let mut app = crate::app::final_prepare::tests::app(ctx);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.settings.prefetch_forward = 3;
    app.settings.prefetch_back = 0;
    app.settings.ai_upscale_prefetch_forward = 0;
    app.settings.ai_upscale_prefetch_back = 0;
    for idx in 0..4 {
        let mut params = crate::adjustment::AdjustParams::default();
        params.colorize.method = ColorizeMethod::Ai;
        params.colorize.mode = ColorizeMode::AllImages;
        app.adjustment_page_params.insert(idx, params);
    }
    let (service, _) = test_ticket_for_test(TicketState::Waiting);
    assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
    (app, service)
}

fn install(
    app: &mut App,
    ctx: &egui::Context,
    idx: usize,
    state: EntryAiColorize,
    complete: bool,
) -> FinalCompositeKey {
    let pixels = Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY));
    let texture = ctx.load_texture(
        format!("ai_colorize_prefetch_{idx}"),
        pixels.clone(),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    app.bind_display_texture_identity(&texture, app.item_id(idx));
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(idx),
        pixels.size,
        app.effective_params(idx),
    );
    let mut entry = FinalCompositeEntry::raster(
        None,
        pixels.size,
        pixels,
        texture,
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
        complete,
    );
    entry.ai_colorize = state;
    app.final_composite_cache.insert(key, entry);
    key
}

fn pending(ticket: AiColorizeTicket) -> EntryAiColorize {
    AiColorizeOutcome::Pending {
        ticket,
        base: Arc::new(egui::ColorImage::filled([80, 120], egui::Color32::GRAY)),
    }
    .into()
}

fn applied() -> EntryAiColorize {
    EntryAiColorize::Applied(Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: vec![100; 3],
    }))
}

#[test]
fn ai_colorize_prefetch_projects_ready_active_missing_from_composite_window() {
    let ctx = egui::Context::default();
    let (mut app, _service) = fixture(&ctx);
    let (_ticket_service, ticket) = test_ticket_for_test(TicketState::Waiting);
    install(&mut app, &ctx, 1, applied(), true);
    install(&mut app, &ctx, 2, pending(ticket.clone()), true);
    let indicator = app.ai_colorize_prefetch_indicator(0).unwrap();
    assert_eq!(
        indicator.ahead,
        vec![
            FsPrefetchPageState::Ready,
            FsPrefetchPageState::Active,
            FsPrefetchPageState::Missing
        ]
    );
    assert!(indicator.behind.is_empty());
    assert_eq!(
        (
            indicator.ready_count,
            indicator.active_count,
            indicator.missing_count
        ),
        (1, 1, 1)
    );
    // A published inference result still needs color finishing and remains active.
    ticket.complete_for_test(TicketState::Ready(Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: vec![100; 3],
    })));
    assert_eq!(app.ai_colorize_prefetch_indicator(0).unwrap(), indicator);
    let key = install(&mut app, &ctx, 3, EntryAiColorize::NotApplicable, true);
    assert_eq!(
        app.ai_colorize_prefetch_page_state(3),
        FsPrefetchPageState::Ready
    );
    app.final_composite_cache.get_mut(&key).unwrap().complete = false;
    assert_eq!(
        app.ai_colorize_prefetch_page_state(3),
        FsPrefetchPageState::Missing
    );
    install(&mut app, &ctx, 3, pending(ticket), false);
    assert_eq!(
        app.ai_colorize_prefetch_page_state(3),
        FsPrefetchPageState::Active
    );
}

#[test]
fn ai_colorize_prefetch_omits_current_pending_all_ready_inactive_and_unavailable() {
    let ctx = egui::Context::default();
    let (mut app, service) = fixture(&ctx);
    assert!(app.ai_colorize_prefetch_indicator(0).is_some());
    let (_ticket_service, ticket) = test_ticket_for_test(TicketState::Waiting);
    let key = install(&mut app, &ctx, 0, pending(ticket), true);
    assert!(app.ai_colorize_prefetch_indicator(0).is_none());
    app.final_composite_cache.remove(&key);
    for (method, mode) in [
        (ColorizeMethod::Lut, ColorizeMode::AllImages),
        (ColorizeMethod::Ai, ColorizeMode::Disabled),
    ] {
        let params = app.adjustment_page_params.get_mut(&0).unwrap();
        params.colorize.method = method;
        params.colorize.mode = mode;
        assert!(app.ai_colorize_prefetch_indicator(0).is_none());
    }
    app.adjustment_page_params
        .get_mut(&0)
        .unwrap()
        .colorize
        .mode = ColorizeMode::AllImages;
    for admission in [
        Admission::Closed(ClosedReason::Checking),
        Admission::Closed(ClosedReason::NotInstalled),
        Admission::Suspended(SuspensionReason::Remote),
    ] {
        service.set_admission(admission);
        assert!(app.ai_colorize_prefetch_indicator(0).is_none());
    }
    service.set_admission(Admission::Accepting("ai-colorize-test-models".into()));
    for idx in 1..4 {
        install(&mut app, &ctx, idx, EntryAiColorize::NotApplicable, true);
    }
    assert!(app.ai_colorize_prefetch_indicator(0).is_none());
    app.settings.prefetch_forward = 0;
    assert!(app.ai_colorize_prefetch_indicator(0).is_none());
}

#[test]
fn ai_colorize_prefetch_rejects_stale_entries_and_unfinished_color() {
    let ctx = egui::Context::default();
    let (mut app, _service) = fixture(&ctx);
    let key = install(&mut app, &ctx, 1, applied(), false);
    assert_eq!(
        app.ai_colorize_prefetch_page_state(1),
        FsPrefetchPageState::Missing
    );
    app.final_composite_cache.get_mut(&key).unwrap().complete = true;
    app.adjustment_page_params
        .get_mut(&1)
        .unwrap()
        .colorize
        .ai_mix = 75;
    assert_eq!(
        app.ai_colorize_prefetch_page_state(1),
        FsPrefetchPageState::Missing
    );
    app.adjustment_page_params
        .get_mut(&1)
        .unwrap()
        .colorize
        .method = ColorizeMethod::Lut;
    assert_eq!(
        app.ai_colorize_prefetch_page_state(1),
        FsPrefetchPageState::Ready
    );
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色中");
}

#[test]
fn ai_colorize_processing_label_tracks_service_loading_edges() {
    let ctx = egui::Context::default();
    let (app, service) = fixture(&ctx);
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色中");
    service.set_loading_sessions_for_test(true);
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色の準備中");
    service.set_loading_sessions_for_test(false);
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色中");
}
