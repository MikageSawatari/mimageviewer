use super::*;
use crate::ai::sana_colorize::service::test_ticket_for_test;
use crate::colorize::{ColorizeMethod, ColorizeMode};

fn fixture(ctx: &egui::Context) -> (crate::app::AppTestEnvForTest, Arc<SanaColorizeService>) {
    let mut app = crate::app::final_prepare::tests::app(ctx);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.settings.prefetch_forward = 3;
    app.settings.prefetch_back = 0;
    app.settings.ai_upscale_prefetch_forward = 3;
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

fn indicator(app: &mut App, current: usize) -> Option<FsPrefetchIndicator> {
    let plan = app.ai_prefetch_plan(current)?;
    app.ai_colorize_prefetch_indicator(current, &plan)
}

#[test]
fn ai_colorize_prefetch_projects_ready_active_missing_from_composite_window() {
    let ctx = egui::Context::default();
    let (mut app, _service) = fixture(&ctx);
    let (_ticket_service, ticket) = test_ticket_for_test(TicketState::Waiting);
    install(&mut app, &ctx, 1, applied(), true);
    install(&mut app, &ctx, 2, pending(ticket.clone()), true);
    let before = indicator(&mut app, 0).unwrap();
    assert_eq!(
        before.ahead,
        vec![
            FsPrefetchPageState::Ready,
            FsPrefetchPageState::Active,
            FsPrefetchPageState::Missing
        ]
    );
    assert!(before.behind.is_empty());
    assert_eq!(
        (
            before.ready_count,
            before.active_count,
            before.missing_count
        ),
        (1, 1, 1)
    );
    // A published inference result still needs color finishing and remains active.
    ticket.complete_for_test(TicketState::Ready(Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: vec![100; 3],
    })));
    assert_eq!(indicator(&mut app, 0).unwrap(), before);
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
    assert!(indicator(&mut app, 0).is_some());
    let (_ticket_service, ticket) = test_ticket_for_test(TicketState::Waiting);
    let key = install(&mut app, &ctx, 0, pending(ticket), true);
    assert!(indicator(&mut app, 0).is_none());
    app.final_composite_cache.remove(&key);
    for (method, mode) in [
        (ColorizeMethod::Lut, ColorizeMode::AllImages),
        (ColorizeMethod::Ai, ColorizeMode::Disabled),
    ] {
        let params = app.adjustment_page_params.get_mut(&0).unwrap();
        params.colorize.method = method;
        params.colorize.mode = mode;
        assert!(indicator(&mut app, 0).is_none());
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
        assert!(indicator(&mut app, 0).is_none());
    }
    service.set_admission(Admission::Accepting("ai-colorize-test-models".into()));
    for idx in 1..4 {
        install(&mut app, &ctx, idx, EntryAiColorize::NotApplicable, true);
    }
    assert!(indicator(&mut app, 0).is_none());
    app.settings.ai_upscale_prefetch_forward = 0;
    assert!(indicator(&mut app, 0).is_none());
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

struct DirectMlAvailable(Option<bool>);

impl DirectMlAvailable {
    fn new() -> Self {
        Self(AI_COLORIZE_DIRECTML_UNAVAILABLE_OVERRIDE.with(|value| value.replace(Some(false))))
    }
}

impl Drop for DirectMlAvailable {
    fn drop(&mut self) {
        AI_COLORIZE_DIRECTML_UNAVAILABLE_OVERRIDE.with(|value| value.set(self.0));
    }
}

/// Give the real prefetch producer resident edit inputs. These colored pages
/// classify as NotApplicable in its worker, so no inference or disk I/O is needed.
fn prepare_producer(app: &mut App) {
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.sana_colorize_addon
        .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
    if app.sana_colorize.service.get().is_none() {
        let (service, _) = test_ticket_for_test(TicketState::Waiting);
        assert!(app.sana_colorize.service.set(Ok(service)).is_ok());
    }
    for idx in 0..app.items.len() {
        let mut params = crate::adjustment::AdjustParams::default();
        params.colorize.method = ColorizeMethod::Ai;
        params.colorize.mode = ColorizeMode::MonochromeOnly;
        app.adjustment_page_params.insert(idx, params);
        let size = match app.fs_cache.get(&idx) {
            Some(FsCacheEntry::Static { pixels, .. }) => pixels.size,
            _ => panic!("fixture requires resident sources"),
        };
        let pixels = Arc::new(egui::ColorImage::filled(
            size,
            egui::Color32::from_rgb(20, 80, 200),
        ));
        let key = app.current_edit_result_key(idx);
        app.edit_result_cache
            .insert(key, EditResultEntry::raster(pixels, None));
    }
}

fn assert_both_rows_use_plan(app: &mut App, current: usize, plan: &AiPrefetchPlan) {
    // Enable upscale only for projection. Its untouched state classifier must
    // see the same missing pages; the producer below exercises coloring alone.
    for params in app.adjustment_page_params.values_mut() {
        params.upscale_model = Some(
            crate::ai::ModelKind::UpscaleRealEsrGeneralV3
                .as_str()
                .into(),
        );
    }
    let upscale = app
        .final_ai_prefetch_indicator(current, plan)
        .expect("missing upscale window");
    let colorize = app
        .ai_colorize_prefetch_indicator(current, plan)
        .expect("missing color window");
    let behind = plan
        .targets
        .iter()
        .filter(|(pos, _)| *pos < plan.current_position)
        .count();
    let ahead = plan
        .targets
        .iter()
        .filter(|(pos, _)| *pos > plan.current_position)
        .count();
    assert_eq!(upscale.behind, vec![FsPrefetchPageState::Missing; behind]);
    assert_eq!(upscale.ahead, vec![FsPrefetchPageState::Missing; ahead]);
    assert_eq!(colorize, upscale);
    // A paged plan also prepares the other half of the current spread. Both
    // existing indicator rows exclude that current-unit position from dots.
    assert_eq!(colorize.missing_count, behind + ahead);
    for params in app.adjustment_page_params.values_mut() {
        params.upscale_model = None;
    }
}

fn assert_producer_uses_plan(
    app: &mut App,
    ctx: &egui::Context,
    current: usize,
    plan: &AiPrefetchPlan,
) {
    let expected: Vec<_> = plan.targets.iter().map(|&(_, idx)| idx).collect();
    assert_eq!(app.ai_prefetch_targets(current), expected);
    let mut started = Vec::new();
    for &idx in &expected {
        app.prefetch_final_effects(ctx, current, None);
        assert_eq!(
            app.final_effect_pending.len(),
            1,
            "one producer start per boundary"
        );
        let key = *app.final_effect_pending.keys().next().unwrap();
        assert_eq!(key.edit_key.idx, idx, "forward-first producer order");
        started.push(key.edit_key.idx);
        // Receive the actual worker result and adopt it through the existing
        // CPU/registration boundaries, rather than pre-populating final cache.
        crate::app::paged_prefetch_tests::complete_pending_composites(app, ctx);
        let entry = app
            .final_composite_cache
            .get(&key)
            .expect("producer result adopted");
        assert!(entry.complete);
        assert!(matches!(entry.ai_colorize, EntryAiColorize::NotApplicable));
    }
    assert_eq!(started, expected);
    app.prefetch_final_effects(ctx, current, None);
    assert!(
        app.final_effect_pending.is_empty(),
        "no extra page outside the plan"
    );
}

#[test]
fn ai_colorize_prefetch_zero_ai_window_does_not_start_work() {
    let _adapter = DirectMlAvailable::new();
    let ctx = egui::Context::default();
    let (mut app, _) = fixture(&ctx);
    app.settings.page_turn_animation_enabled = false;
    app.settings.prefetch_forward = 3;
    app.settings.ai_upscale_prefetch_forward = 0;
    prepare_producer(&mut app);
    app.reconcile_sana_colorize_service(&ctx);
    assert_eq!(
        app.ai_colorize_availability().kind,
        AiColorizeAvailabilityKind::Ready
    );
    let plan = app.ai_prefetch_plan(0).unwrap();
    assert!(plan.targets.is_empty());
    assert_producer_uses_plan(&mut app, &ctx, 0, &plan);
    assert!(app.final_ai_prefetch_indicator(0, &plan).is_none());
    assert!(app.ai_colorize_prefetch_indicator(0, &plan).is_none());
}

#[test]
fn ai_colorize_prefetch_plain_window_matches_producer_and_upscale() {
    let _adapter = DirectMlAvailable::new();
    let ctx = egui::Context::default();
    let (mut app, _) = fixture(&ctx);
    app.settings.page_turn_animation_enabled = false;
    app.fullscreen_idx = Some(1);
    app.settings.ai_upscale_prefetch_forward = 2;
    app.settings.ai_upscale_prefetch_back = 1;
    prepare_producer(&mut app);
    app.reconcile_sana_colorize_service(&ctx);
    let plan = app.ai_prefetch_plan(1).unwrap();
    assert_eq!(plan.current_position, 1);
    assert_eq!(plan.targets, vec![(2, 2), (0, 0), (3, 3)]);
    assert_both_rows_use_plan(&mut app, 1, &plan);
    assert_producer_uses_plan(&mut app, &ctx, 1, &plan);
}

#[test]
fn ai_colorize_prefetch_paged_window_matches_producer_and_upscale() {
    let _adapter = DirectMlAvailable::new();
    let ctx = egui::Context::default();
    let mut app = crate::app::paged_prefetch_tests::pdf_book(&ctx);
    app.settings.ai_upscale_prefetch_forward = 2;
    app.settings.ai_upscale_prefetch_back = 1;
    prepare_producer(&mut app);
    app.reconcile_sana_colorize_service(&ctx);
    let paged = app
        .page_turn_prefetch_targets(19, 2, 1)
        .expect("paged occurrence plan");
    let plan = app.ai_prefetch_plan(19).unwrap();
    assert_eq!(plan.current_position, paged.current_position);
    assert_eq!(plan.targets, paged.targets);
    assert!(
        plan.targets.iter().any(|&(_, idx)| idx == 0),
        "reused cover is ahead"
    );
    assert_both_rows_use_plan(&mut app, 19, &plan);
    assert_producer_uses_plan(&mut app, &ctx, 19, &plan);
}

#[test]
fn ai_colorize_prefetch_raw_demand_matches_producer_and_both_rows() {
    let _adapter = DirectMlAvailable::new();
    let ctx = egui::Context::default();
    let (mut app, _) = fixture(&ctx);
    app.settings.page_turn_animation_enabled = false;
    app.fullscreen_idx = Some(1);
    app.settings.ai_upscale_prefetch_forward = 2;
    app.settings.ai_upscale_prefetch_back = 1;
    for idx in [0, 2] {
        app.items[idx] = GridItem::Image(PathBuf::from(format!("G:/ai-colorize-test/{idx}.cr3")));
    }
    app.viewer_navigation_caches.invalidate();
    app.raw_pages
        .demand
        .insert(2, crate::raw::RawPriority::Normal);
    assert!(app.is_raw_page(0) && app.is_raw_page(2));
    prepare_producer(&mut app);
    app.reconcile_sana_colorize_service(&ctx);
    let plan = app.ai_prefetch_plan(1).unwrap();
    assert_eq!(plan.targets, vec![(2, 2), (3, 3)]);
    assert_both_rows_use_plan(&mut app, 1, &plan);
    assert_producer_uses_plan(&mut app, &ctx, 1, &plan);
    assert!(
        !app.final_composite_cache
            .keys()
            .any(|key| key.edit_key.idx == 0)
    );
}
