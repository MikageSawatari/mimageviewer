use super::*;
use crate::ai::sana_colorize::service::{gated_service_for_test, test_ticket_for_test};
use crate::colorize::{ColorizeMethod, ColorizeMode};

mod light_v6_tests;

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
        pixels.resolution(),
        app.effective_params(idx),
    );
    let mut entry = FinalCompositeEntry::raster(
        None,
        pixels.resolution(),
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
        Some(FsPrefetchPageState::Ready)
    );
    app.final_composite_cache.get_mut(&key).unwrap().complete = false;
    assert_eq!(
        app.ai_colorize_prefetch_page_state(3),
        Some(FsPrefetchPageState::Missing)
    );
    install(&mut app, &ctx, 3, pending(ticket), false);
    assert_eq!(
        app.ai_colorize_prefetch_page_state(3),
        Some(FsPrefetchPageState::Active)
    );
}

#[test]
fn ai_colorize_prefetch_excludes_failed_pages_from_dots_and_counts() {
    for complete in [true, false] {
        let ctx = egui::Context::default();
        let (mut app, _service) = fixture(&ctx);
        app.items.push(GridItem::Image("c:/page-turn/4.png".into()));
        app.visible_indices.push(4);
        app.items_generation += 1;
        app.record_page_dims_for_spread(4, (80, 120));
        let params = app.adjustment_page_params[&3].clone();
        app.adjustment_page_params.insert(4, params);
        app.settings.ai_upscale_prefetch_forward = 4;
        let (_ticket_service, ticket) = test_ticket_for_test(TicketState::Waiting);
        install(&mut app, &ctx, 1, applied(), true);
        install(
            &mut app,
            &ctx,
            2,
            AiColorizeOutcome::Failed("inference failed".into()).into(),
            complete,
        );
        install(&mut app, &ctx, 3, pending(ticket), true);
        let projected = indicator(&mut app, 0).unwrap();
        // Ahead stays in near-to-far order, with the failed position removed.
        assert_eq!(
            projected.ahead,
            vec![
                FsPrefetchPageState::Ready,
                FsPrefetchPageState::Active,
                FsPrefetchPageState::Missing
            ]
        );
        assert!(projected.behind.is_empty());
        assert_eq!(
            (
                projected.ready_count,
                projected.active_count,
                projected.missing_count
            ),
            (1, 1, 1)
        );
    }
}

#[test]
fn ai_colorize_prefetch_hides_finished_or_failed_window_and_reappears_for_pending() {
    for all_failed in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service) = fixture(&ctx);
        // A failed current page must neither hide the row nor enter its counts.
        install(
            &mut app,
            &ctx,
            0,
            AiColorizeOutcome::Failed("current page failed".into()).into(),
            true,
        );
        for idx in 1..4 {
            let state = if all_failed || idx == 2 {
                AiColorizeOutcome::Failed("inference failed".into()).into()
            } else {
                applied()
            };
            install(&mut app, &ctx, idx, state, true);
        }
        assert!(indicator(&mut app, 0).is_none());
        let (_ticket_service, ticket) = test_ticket_for_test(TicketState::Waiting);
        install(&mut app, &ctx, 2, pending(ticket), true);
        let projected = indicator(&mut app, 0).unwrap();
        assert_eq!(
            projected.ahead,
            if all_failed {
                vec![FsPrefetchPageState::Active]
            } else {
                vec![
                    FsPrefetchPageState::Ready,
                    FsPrefetchPageState::Active,
                    FsPrefetchPageState::Ready,
                ]
            }
        );
        assert!(projected.behind.is_empty());
        assert_eq!(
            (
                projected.ready_count,
                projected.active_count,
                projected.missing_count
            ),
            (if all_failed { 0 } else { 2 }, 1, 0)
        );
    }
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
        Some(FsPrefetchPageState::Missing)
    );
    app.final_composite_cache.get_mut(&key).unwrap().complete = true;
    app.adjustment_page_params
        .get_mut(&1)
        .unwrap()
        .colorize
        .ai_mix = 75;
    assert_eq!(
        app.ai_colorize_prefetch_page_state(1),
        Some(FsPrefetchPageState::Missing)
    );
    app.adjustment_page_params
        .get_mut(&1)
        .unwrap()
        .colorize
        .method = ColorizeMethod::Lut;
    assert_eq!(
        app.ai_colorize_prefetch_page_state(1),
        Some(FsPrefetchPageState::Ready)
    );
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色中");
}

#[test]
fn ai_colorize_processing_label_tracks_service_loading_edges() {
    let ctx = egui::Context::default();
    let (mut app, service) = fixture(&ctx);
    app.fullscreen_idx = Some(0);
    let ticket = crate::ai::sana_colorize::service::test_ticket_in_service_for_test(
        &service,
        TicketState::Waiting,
    );
    install(&mut app, &ctx, 0, pending(ticket), true);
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
            Some(FsCacheEntry::Static { pixels, .. }) => pixels.resolution(),
            _ => panic!("fixture requires resident sources"),
        };
        // Four non-collinear hues in blocks (8px at 32x32), also keeping
        // several hues in the tiny 4x6 PDF fixture. A flat tint is monochrome.
        let pixels = Arc::new(egui::ColorImage::new(
            size,
            (0..size[0] * size[1])
                .map(
                    |n| match ((n % size[0]) * 4 / size[0] + (n / size[0]) * 4 / size[1]) % 4 {
                        0 => egui::Color32::RED,
                        1 => egui::Color32::GREEN,
                        2 => egui::Color32::BLUE,
                        _ => egui::Color32::YELLOW,
                    },
                )
                .collect(),
        ));
        assert!(
            !crate::colorize::should_apply(&pixels, &app.effective_params(idx).colorize),
            "producer fixture must be outside MonochromeOnly at {size:?}"
        );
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
fn ai_colorize_prefetch_spread_animation_off_matches_on_units_and_shared_rows() {
    let _adapter = DirectMlAvailable::new();
    let ctx = egui::Context::default();
    for mode in [
        crate::settings::SpreadMode::Ltr,
        crate::settings::SpreadMode::Rtl,
    ] {
        let mut app = crate::app::paged_prefetch_tests::pdf_book(&ctx);
        app.spread_mode = mode;
        app.fullscreen_idx = Some(6);
        app.settings.ai_upscale_prefetch_forward = 3;
        app.settings.ai_upscale_prefetch_back = 2;
        prepare_producer(&mut app);
        app.reconcile_sana_colorize_service(&ctx);
        let animated = app.page_turn_prefetch_targets(6, 3, 2).unwrap();
        assert_eq!(
            animated.targets,
            vec![(3, 7), (4, 8), (4, 9), (2, 4), (2, 5), (5, 10), (5, 11)]
        );
        app.settings.page_turn_animation_enabled = false;
        assert!(app.page_turn_prefetch_targets(6, 3, 2).is_none());
        let plan = app.ai_prefetch_plan(6).unwrap();
        assert_eq!(plan.current_position, animated.current_position);
        assert_eq!(plan.targets, animated.targets);
        crate::ui_fullscreen::reset_native_topology_work_counts_for_test();
        crate::ui_fullscreen::reset_nav_indices_build_count_for_test();
        for _ in 0..16 {
            assert_eq!(app.ai_prefetch_plan(6).unwrap().targets, plan.targets);
        }
        assert_eq!(
            crate::ui_fullscreen::native_topology_work_counts_for_test(),
            [0; 5]
        );
        assert_eq!(crate::ui_fullscreen::nav_indices_build_count_for_test(), 0);
        assert_both_rows_use_plan(&mut app, 6, &plan);
        assert_producer_uses_plan(&mut app, &ctx, 6, &plan);
        let keep = app.compute_keep_set(6);
        assert!(plan.targets.iter().all(|(_, idx)| keep.contains(idx)));
        app.evict_final_pipeline_cache(6);
        for &(_, idx) in &plan.targets {
            assert!(app.exact_complete_final_composite_entry(idx).is_some());
        }
    }
}

#[test]
fn ai_colorize_prefetch_single_page_animation_off_preserves_page_window() {
    let ctx = egui::Context::default();
    let mut app = crate::app::paged_prefetch_tests::pdf_book(&ctx);
    app.spread_mode = crate::settings::SpreadMode::Single;
    app.fullscreen_idx = Some(6);
    app.settings.ai_upscale_prefetch_forward = 3;
    app.settings.ai_upscale_prefetch_back = 2;
    let expected = vec![(7, 7), (5, 5), (8, 8), (4, 4), (9, 9)];
    assert_eq!(app.ai_prefetch_plan(6).unwrap().targets, expected);
    app.settings.page_turn_animation_enabled = false;
    let plan = app.ai_prefetch_plan(6).unwrap();
    assert_eq!(plan.current_position, 6);
    assert_eq!(plan.targets, expected);
}

#[test]
fn ai_colorize_prefetch_single_page_mixed_media_preserves_forward_first_without_animation() {
    let mut app = single_page_mixed_media_app();
    let plan = app.ai_prefetch_plan(1).unwrap();
    assert_eq!(plan.current_position, 1);
    assert_eq!(
        plan.targets,
        vec![(2, 3), (0, 0)],
        "image C precedes image A"
    );
    // The released animation path still measures unit distance across video.
    app.settings.page_turn_animation_enabled = true;
    assert_eq!(
        app.ai_prefetch_plan(1).unwrap().targets,
        vec![(0, 0), (3, 3)]
    );
}

fn single_page_mixed_media_app() -> crate::app::AppTestEnvForTest {
    // Start cold: the larger producer fixture builds units during setup.
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![
        GridItem::Image("G:/ai-colorize-test/a.png".into()),
        GridItem::Image("G:/ai-colorize-test/b.png".into()),
        GridItem::Video("G:/ai-colorize-test/movie.mp4".into()),
        GridItem::Image("G:/ai-colorize-test/c.png".into()),
    ];
    app.visible_indices = vec![0, 1, 2, 3];
    app.fullscreen_idx = Some(1);
    app.spread_mode = crate::settings::SpreadMode::Single;
    app.reading_flow = crate::settings::ReadingFlow::Paged;
    app.settings.page_turn_animation_enabled = false;
    app.settings.ai_upscale_prefetch_forward = 1;
    app.settings.ai_upscale_prefetch_back = 1;
    app
}

#[test]
fn ai_colorize_prefetch_cold_single_page_does_not_build_units_or_extend_spread_keep() {
    let mut app = single_page_mixed_media_app();
    crate::ui_fullscreen::reset_spread_display_units_build_count_for_test();
    crate::ui_fullscreen::reset_nav_indices_build_count_for_test();
    assert_eq!(app.ai_prefetch_targets(1), vec![3, 0]);
    let mut keep = std::collections::HashSet::new();
    app.extend_ai_spread_prefetch_keep_set(1, &mut keep);
    assert!(
        keep.is_empty(),
        "single-page retention must keep its released policy"
    );
    assert_eq!(
        crate::ui_fullscreen::spread_display_units_build_count_for_test(),
        0
    );
    assert_eq!(crate::ui_fullscreen::nav_indices_build_count_for_test(), 0);
}

#[test]
fn ai_colorize_prefetch_split_and_continuous_keep_page_fallback() {
    let ctx = egui::Context::default();
    for (mode, flow) in [
        (
            crate::settings::SpreadMode::SplitLtr,
            crate::settings::ReadingFlow::Paged,
        ),
        (
            crate::settings::SpreadMode::Ltr,
            crate::settings::ReadingFlow::Vertical,
        ),
    ] {
        let (mut app, _) = fixture(&ctx);
        app.spread_mode = mode;
        app.reading_flow = flow;
        app.fullscreen_idx = Some(1);
        app.settings.ai_upscale_prefetch_forward = 2;
        app.settings.ai_upscale_prefetch_back = 1;
        assert!(app.paged_display_prefetch_targets(1, 2, 1).is_none());
        let plan = app.ai_prefetch_plan(1).unwrap();
        assert_eq!(plan.current_position, 1);
        assert_eq!(plan.targets, vec![(2, 2), (0, 0), (3, 3)]);
    }
}

#[test]
fn ai_colorize_prefetch_animation_off_submits_two_spreads_and_retains_shared_window() {
    let _adapter = DirectMlAvailable::new();
    let ctx = egui::Context::default();
    let (service, entered, resume) = gated_service_for_test();
    let mut app = crate::app::paged_prefetch_tests::pdf_book(&ctx);
    assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    app.fullscreen_idx = Some(6);
    app.settings.page_turn_animation_enabled = false;
    app.settings.ai_upscale_prefetch_forward = 3;
    app.settings.ai_upscale_prefetch_back = 2;
    prepare_producer(&mut app);
    let mut digests = std::collections::HashSet::new();
    for idx in 0..app.items.len() {
        app.adjustment_page_params
            .get_mut(&idx)
            .unwrap()
            .colorize
            .mode = ColorizeMode::AllImages;
        // Shift ramp positions, not brightness: density normalization removes
        // brightness offsets. Each page must retain its own key after levels.
        let pixels = Arc::new(egui::ColorImage::new(
            [4, 6],
            (0..24)
                .map(|n| egui::Color32::from_gray((((n + idx) % 24) * 10) as u8))
                .collect(),
        ));
        assert!(digests.insert(SanaInput::from_edit_result(&pixels).digest));
        let key = app.current_edit_result_key(idx);
        app.edit_result_cache
            .insert(key, EditResultEntry::raster(pixels, None));
    }
    app.reconcile_sana_colorize_service(&ctx);
    let plan = app.ai_prefetch_plan(6).unwrap();
    assert_eq!(app.ai_prefetch_targets(6), vec![7, 8, 9, 4, 5, 10, 11]);
    let mut tickets = Vec::new();
    for &(_, idx) in &plan.targets {
        app.prefetch_final_effects(&ctx, 6, None);
        assert_eq!(app.final_effect_pending.len(), 1);
        let key = *app.final_effect_pending.keys().next().unwrap();
        assert_eq!(key.edit_key.idx, idx);
        crate::app::paged_prefetch_tests::complete_pending_composites(&mut app, &ctx);
        let EntryAiColorize::Pending { ticket, .. } = &app.final_composite_cache[&key].ai_colorize
        else {
            panic!("page {idx} must have submitted a live Sana subscription");
        };
        tickets.push(ticket.clone());
        assert_eq!(service.pending_count(), tickets.len());
    }
    entered
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("first inference gated");
    // Source retention and final-cache cancellation must include the same AI
    // window, although image prefetch remains at its original one-page setting.
    app.update_prefetch_window(6);
    app.evict_final_pipeline_cache(6);
    assert_eq!(service.pending_count(), plan.targets.len());
    for &(_, idx) in &plan.targets {
        assert!(app.fs_cache.contains_key(&idx));
        assert!(app.exact_complete_final_composite_entry(idx).is_some());
    }
    let indicator = app.ai_colorize_prefetch_indicator(6, &plan).unwrap();
    assert_eq!(indicator.ahead, vec![FsPrefetchPageState::Active; 4]);
    assert_eq!(indicator.behind, vec![FsPrefetchPageState::Active; 2]);
    // Shutdown cancels the queue; release only the one running fake inference.
    service.shutdown();
    resume.send(()).unwrap();
    for ticket in tickets {
        assert!(matches!(
            ticket.wait_blocking(&AtomicBool::new(false)),
            Ok(TicketState::Cancelled(_))
        ));
    }
    assert!(entered.try_recv().is_err());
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

fn retained_pdf_fixture(
    ctx: &egui::Context,
    service: &Arc<SanaColorizeService>,
    method: ColorizeMethod,
    mode: ColorizeMode,
) -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::paged_prefetch_tests::pdf_book(ctx);
    app.spread_mode = crate::settings::SpreadMode::Single;
    app.fullscreen_idx = Some(0);
    app.settings.prefetch_forward = 3;
    app.settings.prefetch_back = 0;
    app.settings.ai_upscale_prefetch_forward = 1;
    app.settings.ai_upscale_prefetch_back = 0;
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.settings.global_preset.upscale_model = Some(
        crate::ai::ModelKind::UpscaleRealEsrGeneralV3
            .as_str()
            .into(),
    );
    app.settings.global_preset.colorize.method = method;
    app.settings.global_preset.colorize.mode = mode;
    app.sana_colorize_addon
        .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
    assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
    for idx in 1..=3 {
        // These are intentionally grayscale ramps: MonochromeOnly must run
        // coloring here, unlike the non-collinear fixture used by other tests.
        let pixels = Arc::new(egui::ColorImage::new(
            [32, 32],
            (0..1024)
                .map(|n| egui::Color32::from_gray(((n + idx * 31) % 256) as u8))
                .collect(),
        ));
        let params = app.effective_params(idx).clone();
        if mode == ColorizeMode::MonochromeOnly {
            assert!(crate::colorize::should_apply(&pixels, &params.colorize));
        }
        let input =
            (method == ColorizeMethod::Ai).then(|| Arc::new(SanaInput::from_edit_result(&pixels)));
        let edit_key = app.current_edit_result_key(idx);
        let ai_key = app
            .final_ai_key_for_pixels(edit_key, pixels.resolution(), &params)
            .unwrap();
        let retained = app
            .retained_final_ai_key_for(idx, ai_key, pixels.resolution())
            .unwrap();
        let canonical = app.canonical_source_dimensions(idx);
        assert!(app.insert_retained_pdf_final_ai_with_dimensions_and_sana(
            idx,
            retained,
            crate::app::RetainedSourceStamp(None),
            pixels,
            true,
            canonical,
            Default::default(),
            input,
        ));
        app.fs_cache.remove(&idx);
    }
    app.reconcile_sana_colorize_service(ctx);
    app
}

#[test]
fn ai_colorize_retained_pdf_inference_stays_in_ai_window_and_matches_indicator() {
    let _adapter = DirectMlAvailable::new();
    let ctx = egui::Context::default();
    let (service, entered, resume) = gated_service_for_test();
    let mut app = retained_pdf_fixture(
        &ctx,
        &service,
        ColorizeMethod::Ai,
        ColorizeMode::MonochromeOnly,
    );
    assert!(app.settings.page_turn_animation_enabled);
    let images = app.page_turn_prefetch_targets(0, 3, 0).unwrap();
    assert_eq!(
        images
            .targets
            .iter()
            .map(|&(_, idx)| idx)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    let plan = app.ai_prefetch_plan(0).unwrap();
    let displayed_targets: Vec<_> = plan.targets.iter().map(|&(_, idx)| idx).collect();
    assert_eq!(displayed_targets, vec![1]);

    app.prefetch_retained_paged_composites(&ctx, 0);
    let requested: Vec<_> = app
        .final_effect_pending
        .keys()
        .map(|key| key.edit_key.idx)
        .collect();
    assert_eq!(requested, displayed_targets);
    crate::app::paged_prefetch_tests::complete_pending_composites(&mut app, &ctx);
    entered
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("one-page inference requested");
    assert_eq!(service.pending_count(), 1);
    let key = *app
        .final_composite_cache
        .keys()
        .find(|key| key.edit_key.idx == 1)
        .unwrap();
    let ticket = match &app.final_composite_cache[&key].ai_colorize {
        EntryAiColorize::Pending { ticket, .. } => ticket.clone(),
        _ => panic!("grayscale page must wait on the gated inference"),
    };
    for _ in 0..2 {
        app.prefetch_retained_paged_composites(&ctx, 0);
        assert!(
            app.final_effect_pending.is_empty(),
            "pages 2 and 3 must not be restored for inference"
        );
        assert_eq!(service.pending_count(), 1);
    }
    for idx in [2, 3] {
        assert!(
            app.retained_pdf_final_ai_matches_current(idx).is_some(),
            "out-of-window result stays retained"
        );
        assert!(!app.final_ai_cache.keys().any(|key| key.edit_key.idx == idx));
        assert!(
            !app.final_composite_cache
                .keys()
                .any(|key| key.edit_key.idx == idx)
        );
    }
    let indicator = app.ai_colorize_prefetch_indicator(0, &plan).unwrap();
    assert!(indicator.behind.is_empty());
    assert_eq!(indicator.ahead, vec![FsPrefetchPageState::Active]);
    assert_eq!(
        (
            indicator.ready_count,
            indicator.active_count,
            indicator.missing_count
        ),
        (0, requested.len(), 0)
    );
    assert!(entered.try_recv().is_err());
    resume.send(()).unwrap();
    assert!(matches!(
        ticket.wait_blocking(&AtomicBool::new(false)),
        Ok(TicketState::Ready(_))
    ));
}

#[test]
fn ai_colorize_retained_pdf_nonrunning_stages_preserve_image_window_restoration() {
    let _adapter = DirectMlAvailable::new();
    for (method, mode, stopped) in [
        (ColorizeMethod::Lut, ColorizeMode::MonochromeOnly, false),
        (ColorizeMethod::Ai, ColorizeMode::Disabled, false),
        (ColorizeMethod::Ai, ColorizeMode::MonochromeOnly, true),
    ] {
        let ctx = egui::Context::default();
        let (service, _) = test_ticket_for_test(TicketState::Waiting);
        if stopped {
            service.set_admission(Admission::Closed(ClosedReason::WorkerStopped));
        }
        let mut app = retained_pdf_fixture(&ctx, &service, method, mode);
        assert_eq!(app.ai_prefetch_targets(0), vec![1]);
        for idx in 1..=3 {
            app.prefetch_retained_paged_composites(&ctx, 0);
            assert_eq!(app.final_effect_pending.len(), 1);
            let key = *app.final_effect_pending.keys().next().unwrap();
            assert_eq!(
                key.edit_key.idx, idx,
                "non-running stage keeps the full image window"
            );
            crate::app::paged_prefetch_tests::complete_pending_composites(&mut app, &ctx);
            let entry = &app.final_composite_cache[&key];
            assert!(entry.complete);
            if stopped {
                assert!(matches!(entry.ai_colorize, EntryAiColorize::Skipped(_)));
            } else {
                assert!(matches!(entry.ai_colorize, EntryAiColorize::NotApplicable));
            }
        }
        assert_eq!(service.pending_count(), 0);
        app.prefetch_retained_paged_composites(&ctx, 0);
        assert!(app.final_effect_pending.is_empty());
    }
}
