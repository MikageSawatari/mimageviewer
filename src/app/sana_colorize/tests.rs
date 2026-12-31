//! Headless lifecycle regressions. Fake inference tickets drive real finish workers.
use super::*;
use crate::ai::sana_colorize::service::test_ticket_for_test;
use crate::app::final_prepare::{FinalEffectReady, FinalEffectReceiver, FinalEffectState};
use crate::colorize::{ColorizeMethod, ColorizeMode};
use std::time::Duration;

mod priority_tests;

fn fixture(
    ctx: &egui::Context,
    state: TicketState,
) -> (
    crate::app::AppTestEnvForTest,
    Arc<SanaColorizeService>,
    AiColorizeTicket,
) {
    let mut app = crate::app::final_prepare::tests::app(ctx);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.sana_colorize_addon
        .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
    let mut params = crate::adjustment::AdjustParams::default();
    params.colorize.method = ColorizeMethod::Ai;
    params.colorize.mode = ColorizeMode::AllImages;
    app.settings.global_preset = params.clone();
    // A page draft overrides the global preset in the real adjustment resolver.
    app.adjustment_page_params.insert(0, params);
    assert_eq!(app.effective_params(0).colorize.method, ColorizeMethod::Ai);
    assert_eq!(
        app.effective_params(0).colorize.mode,
        ColorizeMode::AllImages
    );
    let (service, ticket) = test_ticket_for_test(state);
    assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
    (app, service, ticket)
}

fn result() -> Arc<AiColorizeResult> {
    Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: vec![220, 110, 50],
    })
}

fn install_pending(
    app: &mut App,
    ctx: &egui::Context,
    ticket: AiColorizeTicket,
    complete: bool,
    gray: u8,
) -> (FinalCompositeKey, Arc<egui::ColorImage>, egui::TextureId) {
    install_pending_for_idx(app, ctx, 0, ticket, complete, gray)
}

fn install_pending_for_idx(
    app: &mut App,
    ctx: &egui::Context,
    idx: usize,
    ticket: AiColorizeTicket,
    complete: bool,
    gray: u8,
) -> (FinalCompositeKey, Arc<egui::ColorImage>, egui::TextureId) {
    let base = Arc::new(egui::ColorImage::filled(
        [80, 120],
        egui::Color32::from_gray(gray),
    ));
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(idx),
        base.resolution(),
        app.effective_params(idx),
    );
    let texture = ctx.load_texture(
        "ai_colorize_pending_base",
        base.clone(),
        egui::TextureOptions::LINEAR,
    );
    let id = texture.id();
    let mut entry = FinalCompositeEntry::raster(
        None,
        base.resolution(),
        base.clone(),
        texture,
        egui::TextureOptions::LINEAR,
        complete,
    );
    entry.ai_colorize = AiColorizeOutcome::Pending {
        ticket,
        base: base.clone(),
    }
    .into();
    app.final_composite_cache.insert(key, entry);
    (key, base, id)
}

#[test]
fn ai_colorize_unselected_or_disabled_does_not_notify_unavailable_service() {
    for (method, mode) in [
        (ColorizeMethod::Lut, ColorizeMode::AllImages),
        (ColorizeMethod::Ai, ColorizeMode::Disabled),
    ] {
        let ctx = egui::Context::default();
        let (mut app, service, ticket) = fixture(&ctx, TicketState::Waiting);
        service.set_admission(Admission::Closed(ClosedReason::DirectMlUnavailable(
            "test GPU".into(),
        )));
        let mut params = app.effective_params(0).clone();
        params.colorize.method = method;
        params.colorize.mode = mode;
        app.adjustment_page_params.insert(0, params.clone());
        let (key, _, _) = install_pending(&mut app, &ctx, ticket, true, 120);
        let stage =
            app.ai_colorize_stage(&params, SanaInputSource::FromEditInWorker, Some(&ctx), true);
        assert!(matches!(stage, AiColorizeStage::NotApplicable));
        app.final_composite_cache.get_mut(&key).unwrap().ai_colorize =
            EntryAiColorize::NotApplicable;
        app.feedback_toasts_for_test.clear();
        app.reconcile_sana_colorize_service(&ctx);
        app.reconcile_ai_colorize_finishes(&ctx, 0, None);
        assert!(app.feedback_toasts_for_test.is_empty());
        assert!(!app.sana_colorize.notified_stopped);
    }
}

#[test]
fn ai_colorize_display_skipped_notifies_gpu_or_worker_stop_once() {
    for reason in [
        ClosedReason::DirectMlUnavailable("test GPU".into()),
        ClosedReason::WorkerStopped,
    ] {
        let ctx = egui::Context::default();
        let (mut app, service, ticket) = fixture(&ctx, TicketState::Waiting);
        service.set_admission(Admission::Closed(reason));
        let (key, _, _) = install_pending(&mut app, &ctx, ticket, true, 120);
        let stage = app.ai_colorize_stage(
            app.effective_params(0),
            SanaInputSource::FromEditInWorker,
            Some(&ctx),
            true,
        );
        let AiColorizeStage::Skipped(availability) = stage else {
            panic!("display plan must skip unavailable Sana");
        };
        app.final_composite_cache.get_mut(&key).unwrap().ai_colorize =
            EntryAiColorize::Skipped(availability);
        app.feedback_toasts_for_test.clear();
        app.reconcile_sana_colorize_service(&ctx);
        assert!(
            app.feedback_toasts_for_test.is_empty(),
            "service admission alone never notifies"
        );
        for _ in 0..3 {
            app.reconcile_ai_colorize_finishes(&ctx, 0, None);
        }
        assert_eq!(app.feedback_toasts_for_test.len(), 1);
        assert_eq!(
            app.feedback_toasts_for_test[0].1,
            crate::feedback::FeedbackKind::Warning
        );
        assert!(app.sana_colorize.notified_stopped);
    }
}

fn failure_notification_count(app: &App) -> usize {
    app.feedback_toasts_for_test
        .iter()
        .filter(|(text, kind)| {
            text == "AI 着色に失敗しました。このページは AI 着色なしで表示します"
                && *kind == crate::feedback::FeedbackKind::Warning
        })
        .count()
}

fn select_failure_test_page(app: &mut App, idx: usize) {
    app.fullscreen_idx = Some(idx);
    app.prepare_final_demand_topologies();
}

fn install_failure_test_pending(
    app: &mut App,
    ctx: &egui::Context,
    idx: usize,
    ticket: AiColorizeTicket,
) -> FinalCompositeKey {
    let params = app.effective_params(0).clone();
    app.adjustment_page_params.insert(idx, params);
    let (key, _, _) = install_pending_for_idx(app, ctx, idx, ticket, true, 120);
    let texture = app.final_composite_cache[&key].texture.clone();
    app.bind_display_texture_identity(&texture, app.item_id(idx));
    key
}

#[test]
fn ai_colorize_failure_prefetched_page_notifies_once_on_display_and_return() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let key = install_failure_test_pending(&mut app, &ctx, 1, ticket.clone());
    select_failure_test_page(&mut app, 0);
    assert!(!app.ai_colorize_display_unit_pages().contains(&1));
    app.feedback_toasts_for_test.clear();
    ticket.complete_for_test(TicketState::Failed("prefetch failed".into()));
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    assert!(matches!(
        app.final_composite_cache[&key].ai_colorize,
        EntryAiColorize::Failed { .. }
    ));
    assert_eq!(failure_notification_count(&app), 0);

    select_failure_test_page(&mut app, 1);
    for _ in 0..3 {
        app.reconcile_ai_colorize_finishes(&ctx, 1, None);
    }
    assert_eq!(failure_notification_count(&app), 1);
    select_failure_test_page(&mut app, 0);
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    select_failure_test_page(&mut app, 1);
    app.reconcile_ai_colorize_finishes(&ctx, 1, None);
    assert_eq!(failure_notification_count(&app), 1);
}

#[test]
fn ai_colorize_failure_displayed_pending_transition_notifies_once() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let key = install_failure_test_pending(&mut app, &ctx, 0, ticket.clone());
    select_failure_test_page(&mut app, 0);
    app.feedback_toasts_for_test.clear();
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    assert_eq!(failure_notification_count(&app), 0);
    ticket.complete_for_test(TicketState::Failed("display failed".into()));
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    assert_eq!(failure_notification_count(&app), 1);
    for _ in 0..3 {
        app.promote_ai_colorize_for_display(key);
        app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    }
    assert_eq!(failure_notification_count(&app), 1);
}

#[test]
fn ai_colorize_failure_final_effect_adoption_notifies_once_by_display_membership() {
    for prefetched in [false, true] {
        for displayed in [false, true] {
            let ctx = egui::Context::default();
            let (mut app, _service, _) = fixture(&ctx, TicketState::Waiting);
            app.spread_mode = crate::settings::SpreadMode::Single;
            app.settings.page_turn_animation_enabled = false;
            let current = if displayed { 0 } else { 1 };
            select_failure_test_page(&mut app, current);
            let key = crate::app::final_prepare_tests::queued_final(&mut app, 0);
            receive_finish(&mut app, key);
            let pending = app.final_effect_pending.get_mut(&key).unwrap();
            pending.origin = if prefetched {
                FinalEffectOrigin::LegacyPrefetch
            } else {
                FinalEffectOrigin::LegacyDisplay
            };
            let FinalEffectState::CpuReady(FinalEffectReady::Legacy(FinalCompositeResult::Ready {
                ai_colorize,
                ..
            })) = &mut pending.state
            else {
                panic!("queued final result must be CPU-ready");
            };
            *ai_colorize = AiColorizeOutcome::Failed("final effect failed".into());
            app.feedback_toasts_for_test.clear();

            app.poll_final_effects(&ctx);
            assert!(app.final_effect_pending.is_empty());
            assert!(matches!(
                app.final_composite_cache[&key].ai_colorize,
                EntryAiColorize::Failed { .. }
            ));
            assert_eq!(failure_notification_count(&app), usize::from(displayed));
            for _ in 0..3 {
                app.promote_ai_colorize_for_display(key);
                app.reconcile_ai_colorize_finishes(&ctx, current, None);
                app.poll_final_effects(&ctx);
            }
            assert_eq!(failure_notification_count(&app), usize::from(displayed));
            if !displayed {
                select_failure_test_page(&mut app, 0);
                app.reconcile_ai_colorize_finishes(&ctx, 0, None);
            }
            assert_eq!(failure_notification_count(&app), 1);
        }
    }
}

#[test]
fn ai_colorize_failure_initial_outcome_notifies_once_and_snapshot_preserves_notice() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let key = install_failure_test_pending(&mut app, &ctx, 0, ticket);
    select_failure_test_page(&mut app, 0);
    // Immediate failed service results are adopted through this same conversion.
    let failure = EntryAiColorize::from(AiColorizeOutcome::Failed("already failed".into()));
    app.final_composite_cache.get_mut(&key).unwrap().ai_colorize = failure.snapshot().into();
    app.feedback_toasts_for_test.clear();
    app.sana_colorize.notified_stopped = true;
    app.promote_ai_colorize_for_display(key);
    assert_eq!(failure_notification_count(&app), 1);
    let snapshot = app.final_composite_cache[&key].ai_colorize.snapshot();
    app.final_composite_cache.get_mut(&key).unwrap().ai_colorize = snapshot.into();
    for _ in 0..3 {
        app.promote_ai_colorize_for_display(key);
    }
    assert_eq!(failure_notification_count(&app), 1);

    // Eviction and reconstruction start a new cache entry's notice lifetime.
    let mut recreated = app.final_composite_cache.remove(&key).unwrap();
    recreated.ai_colorize = AiColorizeOutcome::Failed("new entry".into()).into();
    app.final_composite_cache.insert(key, recreated);
    app.promote_ai_colorize_for_display(key);
    assert_eq!(failure_notification_count(&app), 2);
}

#[test]
fn ai_colorize_failure_visible_continuous_nonanchor_notifies_once() {
    for initially_failed in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
        app.reading_flow = crate::settings::ReadingFlow::Vertical;
        let key = install_failure_test_pending(&mut app, &ctx, 1, ticket.clone());
        select_failure_test_page(&mut app, 0);
        app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
        assert!(app.ai_colorize_display_unit_pages().contains(&1));
        app.feedback_toasts_for_test.clear();
        if initially_failed {
            app.final_composite_cache.get_mut(&key).unwrap().ai_colorize =
                AiColorizeOutcome::Failed("cached visible band failed".into()).into();
        } else {
            ticket.complete_for_test(TicketState::Failed("visible band failed".into()));
        }
        // No per-page promotion: cached annotation/presentation can bypass it.
        app.reconcile_ai_colorize_finishes(&ctx, 0, None);
        assert_eq!(failure_notification_count(&app), 1);
        for _ in 0..3 {
            app.reconcile_ai_colorize_finishes(&ctx, 0, None);
        }
        assert_eq!(failure_notification_count(&app), 1);
    }
}

#[test]
fn ai_colorize_failure_notification_requires_current_enabled_display_entry() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let key = install_failure_test_pending(&mut app, &ctx, 0, ticket);
    app.final_composite_cache.get_mut(&key).unwrap().ai_colorize =
        AiColorizeOutcome::Failed("display failed".into()).into();
    app.feedback_toasts_for_test.clear();
    app.fullscreen_idx = None;
    app.promote_ai_colorize_for_display(key);
    select_failure_test_page(&mut app, 1);
    app.promote_ai_colorize_for_display(key);
    select_failure_test_page(&mut app, 0);
    app.post_filter_bypassed = true;
    app.promote_ai_colorize_for_display(key);
    app.post_filter_bypassed = false;
    let params = app.effective_params(0).clone();
    for (method, mode) in [
        (ColorizeMethod::Lut, ColorizeMode::AllImages),
        (ColorizeMethod::Ai, ColorizeMode::Disabled),
    ] {
        let mut changed = params.clone();
        changed.colorize.method = method;
        changed.colorize.mode = mode;
        app.adjustment_page_params.insert(0, changed);
        app.promote_ai_colorize_for_display(key);
    }
    let mut changed = params.clone();
    changed.brightness = 25.0;
    app.adjustment_page_params.insert(0, changed);
    app.promote_ai_colorize_for_display(key);
    assert_eq!(failure_notification_count(&app), 0);
    app.adjustment_page_params.insert(0, params);
    app.promote_ai_colorize_for_display(key);
    assert_eq!(failure_notification_count(&app), 1);
}

#[cfg(windows)]
#[test]
fn ai_colorize_failure_notifications_are_owned_by_each_viewer_cache() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let key = install_failure_test_pending(&mut app, &ctx, 0, ticket.clone());
    app.final_composite_cache.get_mut(&key).unwrap().ai_colorize =
        AiColorizeOutcome::Failed("main failed".into()).into();
    select_failure_test_page(&mut app, 0);
    app.feedback_toasts_for_test.clear();
    app.promote_ai_colorize_for_display(key);
    assert_eq!(failure_notification_count(&app), 1);

    let sibling = app.build_window_context_for_test(1057001, |owner| {
        owner.items = vec![GridItem::Image("ai_colorize_failure_sibling.png".into())];
        owner.fullscreen_idx = Some(0);
        owner.spread_mode = crate::settings::SpreadMode::Single;
        owner
            .adjustment_page_params
            .insert(0, owner.settings.global_preset.clone());
    });
    app.with_owner_viewer_context(sibling, |owner| {
        let sibling_key = install_failure_test_pending(owner, &ctx, 0, ticket);
        owner
            .final_composite_cache
            .get_mut(&sibling_key)
            .unwrap()
            .ai_colorize = AiColorizeOutcome::Failed("sibling failed".into()).into();
        select_failure_test_page(owner, 0);
        owner.feedback_toasts_for_test.clear();
        for _ in 0..3 {
            owner.promote_ai_colorize_for_display(sibling_key);
        }
        assert_eq!(failure_notification_count(owner), 1);
    })
    .unwrap();
    app.feedback_toasts_for_test.clear();
    app.promote_ai_colorize_for_display(key);
    assert_eq!(failure_notification_count(&app), 0);
}

#[test]
fn ai_colorize_waiting_scan_skips_heavy_checks_and_promotes_display_directly() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
    let (key, base, _) = install_pending(&mut app, &ctx, ticket.clone(), true, 120);
    let texture = app.final_composite_cache[&key].texture.clone();
    let (_other_service, other_ticket) = test_ticket_for_test(TicketState::Waiting);
    for generation in 1..=512 {
        let mut stale = key;
        stale.edit_key.source_gen = generation;
        let mut entry = FinalCompositeEntry::raster(
            None,
            base.resolution(),
            base.clone(),
            texture.clone(),
            egui::TextureOptions::LINEAR,
            true,
        );
        entry.ai_colorize = AiColorizeOutcome::Pending {
            ticket: other_ticket.clone(),
            base: base.clone(),
        }
        .into();
        app.final_composite_cache.insert(stale, entry);
    }
    let counts = app.reconcile_ai_colorize_finishes_for_role(&ctx, 0, None, None);
    assert_eq!(counts.entries, app.final_composite_cache.len());
    assert!(counts.entries >= 513);
    assert_eq!(counts.key_checks, 0);
    assert_eq!(counts.started, 0);
    let EntryAiColorize::Pending {
        ticket: display_ticket,
        display_requested_at,
        ..
    } = &app.final_composite_cache[&key].ai_colorize
    else {
        panic!("display ticket lost");
    };
    assert!(matches!(display_ticket.state(), TicketState::Waiting));
    assert!(
        display_requested_at.get().is_some(),
        "Waiting display bypasses terminal candidate filtering"
    );
    ticket.complete_for_test(TicketState::Ready(result()));
    let owned = crate::app::final_prepare_tests::queued_final(&mut app, 0);
    assert_eq!(owned, key);
    let counts = app.reconcile_ai_colorize_finishes_for_role(&ctx, 0, None, None);
    assert_eq!(
        counts.key_checks, 0,
        "the pending map excludes an already-owned terminal result"
    );
    app.final_effect_pending.remove(&key);
    let counts = app.reconcile_ai_colorize_finishes_for_role(&ctx, 0, None, None);
    assert_eq!(counts.key_checks, 1);
    assert_eq!(counts.started, 1);
    receive_finish(&mut app, key);
    app.poll_final_effects(&ctx);
}

/// Synchronize on the real output channel, retaining its reservation through adoption.
fn receive_finish(app: &mut App, key: FinalCompositeKey) {
    let pending = app
        .final_effect_pending
        .get_mut(&key)
        .expect("finish started");
    let ready = match &pending.state {
        FinalEffectState::Computing(FinalEffectReceiver::Legacy(rx)) => FinalEffectReady::Legacy(
            rx.recv_timeout(Duration::from_secs(10))
                .expect("legacy finish result"),
        ),
        FinalEffectState::Computing(FinalEffectReceiver::Prepared { rx, .. }) => {
            FinalEffectReady::Prepared(
                rx.recv_timeout(Duration::from_secs(10))
                    .expect("prepared finish result"),
            )
        }
        _ => panic!("finish must still be owned by its original output receiver"),
    };
    pending.state = FinalEffectState::CpuReady(ready);
}

fn completion_events_at(
    app: &App,
    key: FinalCompositeKey,
    now: Instant,
) -> Vec<(String, HashMap<String, serde_json::Value>)> {
    let mut events = Vec::new();
    app.ai_colorize_completion_events_at(key, now, |kind, fields| {
        events.push((
            kind.to_owned(),
            fields
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.as_value().clone()))
                .collect(),
        ));
    });
    events
}

#[test]
fn ai_colorize_display_wait_is_discarded_when_finishing_after_leaving_page() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let (key, _, _) = install_pending(&mut app, &ctx, ticket.clone(), true, 120);
    app.promote_ai_colorize_for_display_at(key, Instant::now() - Duration::from_secs(10));
    ticket.complete_for_test(TicketState::Ready(result()));
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    receive_finish(&mut app, key);
    app.fullscreen_idx = Some(1);
    app.reconcile_ai_colorize_finishes(&ctx, 1, None);
    let EntryAiColorize::Pending {
        display_requested_at,
        ..
    } = &app.final_composite_cache[&key].ai_colorize
    else {
        unreachable!()
    };
    assert!(
        display_requested_at.get().is_none(),
        "the producer boundary retires the old page's interval"
    );
    // Adoption also checks ownership if no producer boundary ran after navigation.
    display_requested_at.set(Some(Instant::now() - Duration::from_secs(10)));
    let events = completion_events_at(&app, key, Instant::now());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, "ready_to_finish");
    assert!(display_requested_at.get().is_none());
    app.poll_final_effects(&ctx);
    assert!(matches!(
        app.final_composite_cache[&key].ai_colorize,
        EntryAiColorize::Applied(_)
    ));
}

#[test]
fn ai_colorize_display_wait_restarts_at_return_to_display_unit() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
    app.spread_mode = crate::settings::SpreadMode::Single;
    let (key, _, _) = install_pending(&mut app, &ctx, ticket.clone(), true, 120);
    let first = Instant::now() - Duration::from_secs(10);
    app.promote_ai_colorize_for_display_at(key, first);
    app.fullscreen_idx = Some(1);
    app.reconcile_ai_colorize_finishes(&ctx, 1, None);
    app.fullscreen_idx = Some(0);
    app.prepare_final_demand_topologies();
    let returned = first + Duration::from_secs(5);
    app.promote_ai_colorize_for_display_at(key, returned);
    let EntryAiColorize::Pending {
        display_requested_at,
        ..
    } = &app.final_composite_cache[&key].ai_colorize
    else {
        unreachable!()
    };
    assert_eq!(display_requested_at.get(), Some(returned));
    ticket.complete_for_test(TicketState::Ready(result()));
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    receive_finish(&mut app, key);
    let events = completion_events_at(&app, key, returned + Duration::from_millis(250));
    let display = events
        .iter()
        .find(|(kind, _)| kind == "display_wait")
        .unwrap();
    assert_eq!(display.1["ms"], 250.0);
    app.poll_final_effects(&ctx);
    assert!(matches!(
        app.final_composite_cache[&key].ai_colorize,
        EntryAiColorize::Applied(_)
    ));
}

#[cfg(windows)]
#[test]
fn ai_colorize_parked_ready_ticket_survives_lru_eviction_and_finishes_on_remount() {
    use crate::ai::sana_colorize::key::AiColorizeKey;
    use crate::app::viewer_context_registry::{BuildOutcome, ContextResidence};
    let ctx = egui::Context::default();
    let (mut app, service, ticket) = fixture(&ctx, TicketState::Waiting);
    let a = app.projected_viewer_context_id();
    let (a_key, a_base, _) = install_pending(&mut app, &ctx, ticket.clone(), true, 120);
    let b = app
        .build_viewer_context("ai_colorize_terminal_sibling", |owner, _| {
            owner.items = vec![GridItem::Image("ai_colorize_terminal_sibling.png".into())];
            owner.fullscreen_idx = Some(0);
            owner
                .adjustment_page_params
                .insert(0, owner.settings.global_preset.clone());
            BuildOutcome::Commit
        })
        .unwrap();
    let mut b_identity = None;
    app.with_viewer_context_state(b, |owner| {
        assert_eq!(owner.viewer_context_residence(a), ContextResidence::AtRest);
        let (_b_service, b_ticket) = test_ticket_for_test(TicketState::Ready(result()));
        let (key, _, _) = install_pending(owner, &ctx, b_ticket, true, 180);
        owner.reconcile_ai_colorize_finishes(&ctx, 0, None);
        receive_finish(owner, key);
        owner.poll_final_effects(&ctx);
        let entry = &owner.final_composite_cache[&key];
        assert!(matches!(entry.ai_colorize, EntryAiColorize::Applied(_)));
        b_identity = Some((
            key,
            entry.pixels.clone(),
            entry.texture.id(),
            owner.final_composite_cache.len(),
        ));

        let ready = result();
        ticket.complete_for_test(TicketState::Ready(ready.clone()));
        let inference_key = AiColorizeKey([160; 32]);
        service.seed_memory_for_test(inference_key, ready.clone());
        assert!(service.lookup_memory(inference_key).is_some());
        for value in 0..64 {
            service.seed_memory_for_test(AiColorizeKey([value; 32]), ready.clone());
        }
        assert!(
            service.lookup_memory(inference_key).is_none(),
            "A's result really left the memory LRU"
        );
        owner
            .with_viewer_context_ref(a, |context| {
                let caches = context.texture_caches();
                let entry = &caches.final_composite_cache[&a_key];
                assert!(Arc::ptr_eq(&entry.pixels, &a_base));
                let EntryAiColorize::Pending { ticket, .. } = &entry.ai_colorize else {
                    panic!("parked A must still own Pending")
                };
                assert!(matches!(ticket.state(), TicketState::Ready(_)));
            })
            .unwrap();
    })
    .unwrap();
    assert_eq!(app.projected_viewer_context_id(), a);
    let _ = crate::test_ui::headless_paint_output(ctx.run_pass(Default::default(), |_| {}));
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    receive_finish(&mut app, a_key);
    app.poll_final_effects(&ctx);
    let entry = &app.final_composite_cache[&a_key];
    assert!(matches!(entry.ai_colorize, EntryAiColorize::Applied(_)));
    assert!(!Arc::ptr_eq(&entry.pixels, &a_base));
    let (b_key, b_pixels, b_texture, b_count) = b_identity.unwrap();
    app.with_viewer_context_ref(b, |context| {
        let caches = context.texture_caches();
        assert_eq!(caches.final_composite_cache.len(), b_count);
        let entry = &caches.final_composite_cache[&b_key];
        assert!(Arc::ptr_eq(&entry.pixels, &b_pixels));
        assert_eq!(entry.texture.id(), b_texture);
        assert!(matches!(entry.ai_colorize, EntryAiColorize::Applied(_)));
        assert!(caches.final_effect_pending.is_empty());
    })
    .unwrap();
}

fn clear_texture_delta(ctx: &egui::Context) {
    ctx.tex_manager().write().take_delta().clear();
}

fn uploaded_texture_ids(ctx: &egui::Context) -> Vec<egui::TextureId> {
    let mut delta = ctx.tex_manager().write().take_delta();
    let ids = delta.set.keys().copied().collect();
    delta.clear();
    ids
}

fn finish_plan(app: &App, result: Arc<AiColorizeResult>) -> FinalCompositePlan {
    FinalCompositePlan {
        adjust_before_effect: None,
        smart_sharpen: 0,
        colorize: app.effective_params(0).colorize.clone(),
        colorize_applicable_override: Some(crate::final_composite::ColorizeApplicability {
            applies: true,
            p95_residual: None,
        }),
        ai_colorize: AiColorizeStage::Finish {
            compose: crate::ai::sana_colorize::compose::AiCompose::Chroma,
            result,
            mix: app.effective_params(0).colorize.ai_mix,
        },
        creative_lut: None,
        post_filter: crate::adjustment::PostFilter::None,
    }
}

#[test]
fn ai_colorize_incomplete_base_never_starts_finishing() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Ready(result()));
    let (key, base, texture) = install_pending(&mut app, &ctx, ticket, false, 120);
    clear_texture_delta(&ctx);
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    assert!(app.final_effect_pending.is_empty());
    let entry = &app.final_composite_cache[&key];
    assert!(!entry.complete);
    assert!(matches!(entry.ai_colorize, EntryAiColorize::Pending { .. }));
    assert!(Arc::ptr_eq(&entry.pixels, &base));
    assert_eq!(entry.texture.id(), texture);
    assert!(uploaded_texture_ids(&ctx).is_empty());
}

#[test]
fn ai_colorize_waiting_ready_starts_one_finish_and_adopts_applied_once() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
    let (key, base, old_texture) = install_pending(&mut app, &ctx, ticket.clone(), true, 120);
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    assert!(app.final_effect_pending.is_empty());
    ticket.complete_for_test(TicketState::Ready(result()));
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    assert_eq!(app.final_effect_pending.len(), 1);
    let cancel = app.final_effect_pending[&key].cancel.clone();
    assert!(matches!(
        app.final_effect_pending[&key].origin,
        FinalEffectOrigin::LegacyDisplay
    ));
    assert!(
        app.ai_colorize_finish_matches(
            key,
            app.final_effect_pending[&key]
                .ai_colorize_finish
                .as_ref()
                .unwrap()
        )
    );
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    assert_eq!(app.final_effect_pending.len(), 1);
    assert!(Arc::ptr_eq(&cancel, &app.final_effect_pending[&key].cancel));
    receive_finish(&mut app, key);
    clear_texture_delta(&ctx);
    app.poll_final_effects(&ctx);
    assert!(app.final_effect_pending.is_empty());
    let entry = &app.final_composite_cache[&key];
    assert!(entry.complete);
    assert!(matches!(entry.ai_colorize, EntryAiColorize::Applied(_)));
    assert_ne!(entry.texture.id(), old_texture);
    assert_eq!(
        entry.pixels.as_ref(),
        &crate::ai::sana_colorize::compose::compose(&base, &result(), 100)
    );
    assert_eq!(uploaded_texture_ids(&ctx), vec![entry.texture.id()]);
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    app.poll_final_effects(&ctx);
    assert!(app.final_effect_pending.is_empty());
    assert!(uploaded_texture_ids(&ctx).is_empty());
}

#[test]
fn ai_colorize_spread_without_animation_fades_both_pages_after_actual_paint_and_adoption() {
    use crate::ui_fullscreen::page_turn_submission_tests::{
        draw_current_without_sources, frame, install_presentation,
    };
    with_ai_colorize_directml_available_for_test(|| {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        let (mut app, _service, left_ticket) = fixture(&ctx, TicketState::Waiting);
        let (_right_service, right_ticket) = test_ticket_for_test(TicketState::Waiting);
        app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
        app.wgpu_render_state = None;
        app.spread_mode = crate::settings::SpreadMode::Ltr;
        app.settings.page_turn_animation_enabled = false;
        app.reconcile_sana_colorize_service(&ctx);
        let params = app.settings.global_preset.clone();
        app.adjustment_page_params.insert(1, params);
        let mut pages = Vec::new();
        for (idx, ticket) in [(0, left_ticket), (1, right_ticket)] {
            let (key, _, texture_id) =
                install_pending_for_idx(&mut app, &ctx, idx, ticket.clone(), true, 120);
            let texture = app.final_composite_cache[&key].texture.clone();
            app.bind_display_texture_identity(&texture, app.item_id(idx));
            pages.push((idx, key, texture_id, ticket));
        }
        for (idx, key, old_texture, ticket) in pages {
            let _ = frame(&ctx, |ui, ctx| {
                draw_current_without_sources(&mut app, ui, ctx);
            });
            assert!(app.fullscreen_page_layout.page_by_idx(0).is_some());
            assert!(app.fullscreen_page_layout.page_by_idx(1).is_some());
            assert!(app.current_final_prepare_occurrences(0).is_none());
            let EntryAiColorize::Pending {
                last_drawn,
                last_paint,
                ..
            } = &app.final_composite_cache[&key].ai_colorize
            else {
                panic!("page {idx} must still display its uncoloured entry");
            };
            assert!(last_drawn.get().is_some());
            assert!(last_paint.get().is_some());
            ticket.complete_for_test(TicketState::Ready(result()));
            app.reconcile_ai_colorize_finishes(&ctx, 0, None);
            receive_finish(&mut app, key);
            app.poll_final_effects(&ctx);
            let entry = &app.final_composite_cache[&key];
            assert!(matches!(entry.ai_colorize, EntryAiColorize::Applied(_)));
            let fade = entry
                .ai_colorize_fade
                .as_ref()
                .unwrap_or_else(|| panic!("painted spread page {idx} must fade"));
            assert_eq!(fade.texture.id(), old_texture);
            assert_ne!(entry.texture.id(), old_texture);
        }
    });
}

#[test]
fn ai_colorize_continuous_ready_visible_pages_finish_serially_across_frames() {
    use crate::ui_fullscreen::page_turn_submission_tests::{frame, install_presentation};
    with_ai_colorize_directml_available_for_test(|| {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        // Continuous drawing reads navigator input state at begin-pass.
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        let (mut app, service, ticket) = fixture(&ctx, TicketState::Waiting);
        app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
        app.native_video_in_window_active = true;
        app.reading_flow = crate::settings::ReadingFlow::Vertical;
        app.spread_mode = crate::settings::SpreadMode::Single;
        app.settings.page_turn_animation_enabled = false;
        app.settings.fullscreen_fit_mode = crate::settings::FullscreenFitMode::Page;
        app.settings.fullscreen_fit_no_upscale = false;
        app.settings.fullscreen_fit_no_downscale = false;
        app.settings.continuous_reading_gap_px = 0;
        app.settings.prefetch_forward = 4;
        app.settings.prefetch_back = 4;
        app.settings.ai_upscale_prefetch_forward = 4;
        app.settings.ai_upscale_prefetch_back = 4;
        app.fs_zoom = 0.45;
        app.reconcile_sana_colorize_service(&ctx);
        let mut keys = Vec::new();
        let mut services = Vec::new();
        let mut tickets = Vec::new();
        for idx in 0..4 {
            let (page_service, page_ticket) = if idx == 0 {
                (service.clone(), ticket.clone())
            } else {
                (
                    service.clone(),
                    crate::ai::sana_colorize::service::test_ticket_in_service_for_test(
                        &service,
                        TicketState::Waiting,
                    ),
                )
            };
            let params = app.settings.global_preset.clone();
            app.adjustment_page_params.insert(idx, params);
            let (key, _, _) =
                install_pending_for_idx(&mut app, &ctx, idx, page_ticket.clone(), true, 120);
            let texture = app.final_composite_cache[&key].texture.clone();
            app.bind_display_texture_identity(&texture, app.item_id(idx));
            keys.push(key);
            services.push(page_service);
            tickets.push(page_ticket);
        }
        let _ = frame(&ctx, |ui, _| app.render_fullscreen_viewport(ui));
        let visible = app.ai_colorize_display_unit_pages();
        assert!(visible.contains(&0) && visible.contains(&1) && visible.contains(&2));
        assert!(app.final_effect_pending.is_empty());
        for ticket in &tickets {
            ticket.complete_for_test(TicketState::Ready(result()));
        }
        let prepare: HashSet<_> = visible.iter().copied().collect();
        for idx in 0..3 {
            app.reconcile_ai_colorize_finishes(&ctx, 0, Some(&prepare));
            assert_eq!(app.final_effect_pending.len(), 1);
            let key = keys[idx];
            assert!(
                matches!(
                    app.final_effect_pending[&key].origin,
                    FinalEffectOrigin::LegacyDisplay if idx == 0
                ) || matches!(
                    app.final_effect_pending[&key].origin,
                    FinalEffectOrigin::LegacyPrefetch if idx != 0
                )
            );
            receive_finish(&mut app, key);
            // Advance frames without adopting the pending result. Its Legacy
            // ownership must block every other visible/prepare-band finish.
            for _ in 0..2 {
                let _ = frame(&ctx, |_, _| {});
                app.reconcile_ai_colorize_finishes(&ctx, 0, Some(&prepare));
                assert_eq!(app.final_effect_pending.len(), 1);
                assert!(app.final_effect_pending.contains_key(&key));
                for other_key in &keys[idx + 1..3] {
                    let EntryAiColorize::Pending {
                        ticket,
                        display_requested_at,
                        ..
                    } = &app.final_composite_cache[other_key].ai_colorize
                    else {
                        panic!("remaining visible page must still await its finish");
                    };
                    assert_eq!(ticket.priority().get(), Priority::Display);
                    assert!(display_requested_at.get().is_some());
                }
            }
            app.poll_final_effects(&ctx);
            assert!(app.final_effect_pending.is_empty());
            assert!(matches!(
                app.final_composite_cache[&key].ai_colorize,
                EntryAiColorize::Applied(_)
            ));
        }
    });
}

#[test]
fn ai_colorize_finish_adoption_fades_only_the_page_actually_drawn_and_still_displayed() {
    use crate::ui_fullscreen::page_turn_submission_tests::{
        draw_current_without_sources, frame, install_presentation,
    };
    for (draw_pending, leave_page) in [(false, false), (true, false), (true, true)] {
        let ctx = egui::Context::default();
        install_presentation(&ctx);
        let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
        app.viewer_presentation = crate::app::ViewerPresentation::MainWindow;
        app.spread_mode = crate::settings::SpreadMode::Single;
        app.wgpu_render_state = None;
        let (key, _, old_texture) = install_pending(&mut app, &ctx, ticket.clone(), true, 120);
        let texture = app.final_composite_cache[&key].texture.clone();
        app.bind_display_texture_identity(&texture, app.item_id(0));
        if draw_pending {
            let _ = frame(&ctx, |ui, ctx| {
                draw_current_without_sources(&mut app, ui, ctx)
            });
            let EntryAiColorize::Pending { last_drawn, .. } =
                &app.final_composite_cache[&key].ai_colorize
            else {
                panic!("pending display")
            };
            assert!(last_drawn.get().is_some());
        }
        ticket.complete_for_test(TicketState::Ready(result()));
        app.reconcile_ai_colorize_finishes(&ctx, 0, None);
        receive_finish(&mut app, key);
        if leave_page {
            app.fullscreen_idx = Some(1);
        }
        app.poll_final_effects(&ctx);
        let entry = &app.final_composite_cache[&key];
        assert!(matches!(entry.ai_colorize, EntryAiColorize::Applied(_)));
        assert_eq!(
            entry.ai_colorize_fade.is_some(),
            draw_pending && !leave_page
        );
        if let Some(fade) = &entry.ai_colorize_fade {
            assert_eq!(fade.texture.id(), old_texture);
            assert_ne!(entry.texture.id(), old_texture);
        }
    }
}

#[test]
fn ai_colorize_changed_base_rejects_old_ready_without_gpu_publication() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Ready(result()));
    let (key, old_base, _) = install_pending(&mut app, &ctx, ticket.clone(), true, 120);
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    receive_finish(&mut app, key);
    let cancel = app.final_effect_pending[&key].cancel.clone();
    let (replacement_key, new_base, texture) = install_pending(&mut app, &ctx, ticket, true, 180);
    assert_eq!(key, replacement_key);
    assert!(!Arc::ptr_eq(&old_base, &new_base));
    clear_texture_delta(&ctx);
    app.poll_final_effects(&ctx);
    assert!(app.final_effect_pending.is_empty());
    assert!(cancel.load(Ordering::Relaxed));
    let entry = &app.final_composite_cache[&key];
    assert!(Arc::ptr_eq(&entry.pixels, &new_base));
    assert_eq!(entry.texture.id(), texture);
    assert!(matches!(entry.ai_colorize, EntryAiColorize::Pending { .. }));
    assert!(uploaded_texture_ids(&ctx).is_empty());
}

#[test]
fn ai_colorize_failed_ticket_is_terminal_without_gpu_registration() {
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Failed("inference failed".into()));
    let (key, base, texture) = install_pending(&mut app, &ctx, ticket, true, 120);
    clear_texture_delta(&ctx);
    for _ in 0..2 {
        app.reconcile_ai_colorize_finishes(&ctx, 0, None);
        app.poll_final_effects(&ctx);
        assert!(app.final_effect_pending.is_empty());
    }
    let entry = &app.final_composite_cache[&key];
    assert!(
        matches!(&entry.ai_colorize, EntryAiColorize::Failed { reason, .. } if reason == "inference failed")
    );
    assert!(entry.complete);
    assert!(Arc::ptr_eq(&entry.pixels, &base));
    assert_eq!(entry.texture.id(), texture);
    assert!(uploaded_texture_ids(&ctx).is_empty());
}

#[test]
fn ai_colorize_display_unit_reads_drawing_composition_without_rebuilding_navigation() {
    for animation in [false, true] {
        for mode in [
            crate::settings::SpreadMode::Single,
            crate::settings::SpreadMode::Ltr,
            crate::settings::SpreadMode::Rtl,
        ] {
            let ctx = egui::Context::default();
            let (mut app, _service, _ticket) = fixture(&ctx, TicketState::Waiting);
            app.spread_mode = mode;
            app.settings.page_turn_animation_enabled = animation;
            let composition = app.spread_display_composition_for_anchor(0);
            let expected: Vec<_> = composition
                .pages_in_reading_order()
                .iter()
                .map(|page| page.idx)
                .collect();
            assert_eq!(expected.len(), if mode.is_spread() { 2 } else { 1 });
            if !animation {
                assert!(app.current_final_prepare_occurrences(0).is_none());
            }
            crate::ui_fullscreen::reset_nav_indices_build_count_for_test();
            crate::ui_fullscreen::reset_spread_display_units_build_count_for_test();
            for _ in 0..32 {
                assert_eq!(app.ai_colorize_display_unit_pages(), expected);
            }
            assert_eq!(crate::ui_fullscreen::nav_indices_build_count_for_test(), 0);
            assert_eq!(
                crate::ui_fullscreen::spread_display_units_build_count_for_test(),
                0
            );
        }
    }
}

#[test]
fn ai_colorize_spread_partner_finish_bypasses_speculative_budgets_with_or_without_animation() {
    let _vram = crate::app::vram_accounting::DetectedVramForTest::new(1);
    for animation in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service, ticket) = fixture(&ctx, TicketState::Ready(result()));
        app.spread_mode = crate::settings::SpreadMode::Ltr;
        app.settings.page_turn_animation_enabled = animation;
        app.settings.gpu_memory_percent = 100;
        let params = app.settings.global_preset.clone();
        app.adjustment_page_params.insert(1, params);
        let composition = app.spread_display_composition_for_anchor(0);
        assert_eq!(
            composition
                .pages_in_reading_order()
                .iter()
                .map(|page| page.idx)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
        let (anchor_key, base, _) = install_pending(&mut app, &ctx, ticket, true, 120);
        let entry = app.final_composite_cache.remove(&anchor_key).unwrap();
        let partner_key = app.final_composite_key_for_pixels(
            app.current_edit_result_key(1),
            base.resolution(),
            app.effective_params(1),
        );
        app.final_composite_cache.insert(partner_key, entry);
        let unit = crate::app::final_prepare::tests::unit(&app, 3);
        let (permit, reservation) = app
            .final_prepare_cpu
            .try_start(unit, 1024 * 1024 * 1024, app.final_prepare_wake(&ctx))
            .expect("reserve all speculative CPU capacity");
        assert!(matches!(
            app.admit_final_prepare_registration(base.resolution(), egui::TextureOptions::LINEAR),
            crate::app::final_prepare_budget::FinalPrepareGpuAdmission::OverBudget
        ));
        app.reconcile_ai_colorize_finishes(&ctx, 0, None);
        assert!(matches!(
            app.final_effect_pending[&partner_key].origin,
            FinalEffectOrigin::LegacyDisplay
        ));
        receive_finish(&mut app, partner_key);
        app.poll_final_effects(&ctx);
        assert!(matches!(
            app.final_composite_cache[&partner_key].ai_colorize,
            EntryAiColorize::Applied(_)
        ));
        assert_eq!(app.final_prepare_cpu.reserved_bytes(), 1024 * 1024 * 1024);
        drop((permit, reservation));
        assert_eq!(app.final_prepare_cpu.reserved_bytes(), 0);
    }
}

#[test]
fn ai_colorize_display_finish_bypasses_full_speculative_cpu_and_vram_budgets() {
    let _vram = crate::app::vram_accounting::DetectedVramForTest::new(1);
    let ctx = egui::Context::default();
    let (mut app, _service, ticket) = fixture(&ctx, TicketState::Ready(result()));
    app.settings.gpu_memory_percent = 100;
    let (key, base, _) = install_pending(&mut app, &ctx, ticket, true, 120);
    let unit = crate::app::final_prepare::tests::unit(&app, 1);
    let (permit, reservation) = app
        .final_prepare_cpu
        .try_start(unit, 1024 * 1024 * 1024, app.final_prepare_wake(&ctx))
        .expect("reserve the full CPU budget without allocating pixels");
    assert_eq!(app.final_prepare_cpu.reserved_bytes(), 1024 * 1024 * 1024);
    assert!(matches!(
        app.admit_final_prepare_registration(base.resolution(), egui::TextureOptions::LINEAR),
        crate::app::final_prepare_budget::FinalPrepareGpuAdmission::OverBudget
    ));
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    assert!(matches!(
        app.final_effect_pending[&key].origin,
        FinalEffectOrigin::LegacyDisplay
    ));
    assert_eq!(app.final_prepare_cpu.reserved_bytes(), 1024 * 1024 * 1024);
    receive_finish(&mut app, key);
    app.poll_final_effects(&ctx);
    assert!(matches!(
        app.final_composite_cache[&key].ai_colorize,
        EntryAiColorize::Applied(_)
    ));
    assert_eq!(app.final_prepare_cpu.reserved_bytes(), 1024 * 1024 * 1024);
    drop((permit, reservation));
    assert_eq!(app.final_prepare_cpu.reserved_bytes(), 0);
}

#[test]
fn ai_colorize_prefetch_finish_promotes_before_complete_cache_early_return() {
    for prepared in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service, ticket) = fixture(&ctx, TicketState::Ready(result()));
        let (key, base, texture) = install_pending(&mut app, &ctx, ticket, true, 120);
        let plan = finish_plan(&app, result());
        let started = if prepared {
            let unit = crate::app::final_prepare::tests::unit(&app, 0);
            app.spawn_prepared_final_job(
                &ctx,
                key,
                base.clone(),
                base.resolution(),
                plan,
                None,
                unit,
                &mut false,
            )
        } else {
            app.spawn_final_effect_job(
                &ctx,
                key,
                base.clone(),
                base.resolution(),
                plan,
                true,
                true,
                None,
            )
        };
        assert!(started);
        app.final_effect_pending
            .get_mut(&key)
            .unwrap()
            .ai_colorize_finish = Some(FinishTag {
            base_ptr: base.clone(),
        });
        let cancel = app.final_effect_pending[&key].cancel.clone();
        let reservation = match &app.final_effect_pending[&key].state {
            FinalEffectState::Computing(FinalEffectReceiver::Prepared { _reservation, .. }) => {
                Some(_reservation.clone())
            }
            FinalEffectState::Computing(FinalEffectReceiver::Legacy(_)) => None,
            _ => panic!("original receiver"),
        };
        let bytes = app.final_prepare_cpu.reserved_bytes();
        assert_eq!(bytes > 0, prepared);
        let params = app.effective_params(0).clone();
        assert_eq!(
            app.start_final_effect_worker_with_sana_input(
                &ctx,
                key,
                &params,
                base.clone(),
                base.resolution(),
                true,
                None,
                SanaInputSource::FromEditInWorker,
            )
            .unwrap()
            .id(),
            texture
        );
        let pending = &app.final_effect_pending[&key];
        assert!(Arc::ptr_eq(&cancel, &pending.cancel));
        assert!(!cancel.load(Ordering::Relaxed));
        assert_eq!(app.final_prepare_cpu.reserved_bytes(), bytes);
        if prepared {
            assert!(matches!(
                pending.origin,
                FinalEffectOrigin::DisplayPrepared(_)
            ));
            let FinalEffectState::Computing(FinalEffectReceiver::Prepared { _reservation, .. }) =
                &pending.state
            else {
                panic!("promotion must retain the original prepared receiver");
            };
            assert!(Arc::ptr_eq(reservation.as_ref().unwrap(), _reservation));
        } else {
            assert!(matches!(pending.origin, FinalEffectOrigin::LegacyDisplay));
        }
        receive_finish(&mut app, key);
        app.poll_final_effects(&ctx);
        assert!(matches!(
            app.final_composite_cache[&key].ai_colorize,
            EntryAiColorize::Applied(_)
        ));
        drop(reservation);
        assert_eq!(app.final_prepare_cpu.reserved_bytes(), 0);
    }
}

#[test]
fn ai_colorize_admission_revision_prevents_high_low_high_old_key_reuse() {
    let ctx = egui::Context::default();
    let (mut app, service, ticket) = fixture(&ctx, TicketState::Ready(result()));
    let (old_key, base, _) = install_pending(&mut app, &ctx, ticket, true, 120);
    let original = app.ai_colorize_availability();
    assert_eq!(original.kind, AiColorizeAvailabilityKind::Ready);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::Light;
    service.set_admission(Admission::Closed(ClosedReason::ModeRestricted));
    let low = app.ai_colorize_availability();
    assert_eq!(low.kind, AiColorizeAvailabilityKind::ModeRestricted);
    assert!(low.revision > original.revision);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    let crate::sana_colorize_addon::InstallationState::Installed(models) =
        &app.sana_colorize_addon.snapshot().state
    else {
        unreachable!()
    };
    service.set_admission(Admission::Accepting(models.root().to_owned()));
    let restored = app.ai_colorize_availability();
    assert_eq!(restored.kind, AiColorizeAvailabilityKind::Ready);
    assert!(restored.revision > low.revision);
    let new_key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(0),
        base.resolution(),
        app.effective_params(0),
    );
    assert_ne!(old_key, new_key);
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    assert!(app.final_effect_pending.is_empty());
    assert!(matches!(
        app.final_composite_cache[&old_key].ai_colorize,
        EntryAiColorize::Pending { .. }
    ));
}

#[test]
fn ai_colorize_method_changes_final_ai_input_key_even_when_colorize_is_off() {
    let ctx = egui::Context::default();
    let (app, _service, _ticket) = fixture(&ctx, TicketState::Waiting);
    let edit_key = app.current_edit_result_key(0);
    let mut params = app.effective_params(0).clone();
    params.upscale_model = Some(
        crate::ai::ModelKind::UpscaleRealEsrganX4Plus
            .as_str()
            .into(),
    );
    params.colorize.method = ColorizeMethod::Lut;
    params.colorize.mode = ColorizeMode::Disabled;
    let lut = app
        .final_ai_key_for_pixels(edit_key, [80, 120], &params)
        .expect("upscale key");
    params.colorize.method = ColorizeMethod::Ai;
    let ai_off = app
        .final_ai_key_for_pixels(edit_key, [80, 120], &params)
        .expect("AI input key");
    assert_ne!(lut.color_ai_hash, ai_off.color_ai_hash);
    params.colorize.mode = ColorizeMode::AllImages;
    let ai_on = app
        .final_ai_key_for_pixels(edit_key, [80, 120], &params)
        .unwrap();
    assert_eq!(
        ai_off, ai_on,
        "OFF retains the Sana-input bit so enabling cannot reuse an input-less AI result"
    );
}

#[test]
fn ai_colorize_method_switch_rejects_inputless_resident_ai_and_uses_edit_route() {
    let ctx = egui::Context::default();
    let (mut app, _service, _ticket) = fixture(&ctx, TicketState::Waiting);
    let mut params = app.effective_params(0).clone();
    params.upscale_model = Some(
        crate::ai::ModelKind::UpscaleRealEsrganX4Plus
            .as_str()
            .into(),
    );
    params.colorize.method = ColorizeMethod::Lut;
    app.adjustment_page_params.insert(0, params.clone());
    let edit_key = app.current_edit_result_key(0);
    let raw = app
        .current_raw_source_pixels(0)
        .expect("resident edit input");
    let old_key = app
        .final_ai_key_for_pixels(edit_key, raw.resolution(), &params)
        .unwrap();
    let ai_pixels = Arc::new(egui::ColorImage::filled([160, 240], egui::Color32::GRAY));
    app.final_ai_cache.insert(
        old_key,
        FinalAiEntry {
            sana_input: None,
            diagnostic_metadata: None,
            canonical_dims: None,
            source_size: raw.resolution(),
            pixels: ai_pixels.clone(),
            used_upscale: true,
            info: Default::default(),
        },
    );
    let (_, selected, source_size, old_plan, stages) = app
        .final_prepare_plan_from_resident(0)
        .expect("LUT mode can reuse its exact resident final-AI output");
    assert!(Arc::ptr_eq(&selected, &ai_pixels));
    assert_eq!(source_size, raw.resolution());
    assert!(stages.is_some());
    assert!(matches!(
        old_plan.ai_colorize,
        AiColorizeStage::NotApplicable
    ));

    params.colorize.method = ColorizeMethod::Ai;
    app.adjustment_page_params.insert(0, params.clone());
    let new_key = app
        .final_ai_key_for_pixels(edit_key, raw.resolution(), &params)
        .unwrap();
    assert_ne!(old_key, new_key);
    // The normal edit path first waits for the newly keyed final-AI producer.
    // Reusing AfterAi here would either lose Sana input or panic at its boundary.
    assert!(app.final_prepare_plan_from_resident(0).is_none());
    assert!(
        app.final_ai_pending.is_empty(),
        "resident observation starts no work"
    );
    assert!(app.final_ai_cache[&old_key].sana_input.is_none());
    assert!(Arc::ptr_eq(
        &app.final_ai_cache[&old_key].pixels,
        &ai_pixels
    ));

    // Existing final-AI failure policy permits finishing from the edit input.
    // This exposes which resident source the same resolver selected after the switch.
    app.final_ai_failed.insert(new_key);
    let (_, selected, source_size, plan, stages) = app
        .final_prepare_plan_from_resident(0)
        .expect("edit route is available after the new final-AI request terminates");
    assert!(Arc::ptr_eq(&selected, &raw));
    assert!(!Arc::ptr_eq(&selected, &ai_pixels));
    assert_eq!(source_size, raw.resolution());
    assert!(stages.is_none());
    assert!(matches!(&plan.ai_colorize,
        AiColorizeStage::Run { input: SanaInputSource::FromEdit(input), .. }
            if Arc::ptr_eq(input, &raw)));
    assert!(app.final_ai_cache[&old_key].sana_input.is_none());
}

#[test]
fn ai_colorize_method_switch_rejects_inputless_retained_pdf_final_ai() {
    let ctx = egui::Context::default();
    let mut app = crate::app::paged_prefetch_tests::pdf_book(&ctx);
    app.settings.global_preset = crate::adjustment::AdjustParams::default();
    app.settings.global_preset.colorize.mode = ColorizeMode::AllImages;
    app.adjustment_page_params.clear();
    // Reuse the existing PDF slot insertion path, without rendering or reading a PDF.
    let _old_composite = crate::app::paged_prefetch_tests::retain_pdf_ai(&mut app, 0);
    let (old_key, edit_size) = app
        .retained_pdf_final_ai_matches_current(0)
        .expect("old LUT settings match the retained PDF final-AI slot");
    let page_key = app.retained_pdf_page_key_for(0).unwrap();
    let retained_pixels = match &app.retained_pdf_page_cache[&page_key].kind {
        RetainedPdfPageCacheKind::FinalAi {
            sana_input,
            pixels,
            color_ai_hash,
            ..
        } => {
            assert!(sana_input.is_none());
            assert_eq!(*color_ai_hash, old_key.color_ai_hash);
            pixels.clone()
        }
        _ => panic!("existing helper must create a final-AI PDF slot"),
    };
    let bytes = app.retained_pdf_page_cache[&page_key].bytes;
    app.settings.global_preset.colorize.method = ColorizeMethod::Ai;
    assert_eq!(app.effective_params(0).colorize.method, ColorizeMethod::Ai);
    let new_key = app
        .final_ai_key_for_pixels(
            app.current_edit_result_key(0),
            edit_size,
            app.effective_params(0),
        )
        .unwrap();
    assert_ne!(old_key.color_ai_hash, new_key.color_ai_hash);
    assert!(app.retained_pdf_final_ai_matches_current(0).is_none());
    assert!(
        app.lookup_retained_pdf_final_ai(0, "ai_colorize_method_switch_test")
            .is_none()
    );
    assert!(app.final_ai_cache.is_empty());
    let retained = &app.retained_pdf_page_cache[&page_key];
    assert_eq!(retained.bytes, bytes);
    assert!(matches!(&retained.kind,
        RetainedPdfPageCacheKind::FinalAi { sana_input: None, pixels, color_ai_hash, .. }
            if Arc::ptr_eq(pixels, &retained_pixels) && *color_ai_hash == old_key.color_ai_hash));
}

fn adjustment_end_preserves_colorize_subscription(terminal: u8) {
    use crate::adjustment::PostFilter;
    use crate::app::AdjustScopeSelection;
    use crate::ring_shortcut::RingShortcutContext;
    for finishing in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
        app.settings.page_turn_animation_enabled = false;
        if terminal == 1 {
            // Keep a real page override distinct from the standard at commit.
            app.settings.global_preset.brightness = -7.0;
        } else {
            app.adjustment_page_params.clear();
        }
        let before = app.effective_params(0).clone();
        if terminal < 2 {
            let scope = if terminal == 0 {
                AdjustScopeSelection::Standard
            } else {
                AdjustScopeSelection::Page
            };
            for brightness in [10.0, before.brightness] {
                let old = app.effective_params(0).clone();
                let mut next = old.clone();
                next.brightness = brightness;
                app.apply_adjustment_panel_edit_frame(0, scope, old, next, true, true, false);
            }
        } else {
            app.ring_picker = Some(Box::new(
                app.build_ring_picker_state(RingShortcutContext::ImageFullscreen),
            ));
            for filter in [PostFilter::Sepia, before.post_filter] {
                app.set_ring_picker_post_filter_selection_for_test(&ctx, filter);
            }
        }
        // Publish after returning to the starting value, while the operation is still open.
        let (key, base, texture) = install_pending(&mut app, &ctx, ticket.clone(), true, 120);
        app.post_filter_bypassed = true;
        let (bypass, _, _) = install_pending(&mut app, &ctx, ticket.clone(), false, 100);
        app.post_filter_bypassed = false;
        assert_ne!(key, bypass);
        if !finishing {
            // A completed bypass has no colorize subscription, but is still a
            // current rendition and must survive even though it is not Applied.
            let entry = app.final_composite_cache.get_mut(&bypass).unwrap();
            entry.complete = true;
            entry.ai_colorize = EntryAiColorize::NotApplicable;
        }
        let cancel = if finishing {
            ticket.complete_for_test(TicketState::Ready(result()));
            app.reconcile_ai_colorize_finishes(&ctx, 0, None);
            let cancel = app.final_effect_pending[&key].cancel.clone();
            receive_finish(&mut app, key);
            Some(cancel)
        } else {
            None
        };
        match terminal {
            0 | 1 => {
                let scope = if terminal == 0 {
                    AdjustScopeSelection::Standard
                } else {
                    AdjustScopeSelection::Page
                };
                app.apply_adjustment_panel_edit_frame(
                    0,
                    scope,
                    before.clone(),
                    before.clone(),
                    false,
                    false,
                    false,
                );
            }
            2 => app.commit_ring_picker(&ctx),
            3 => app.finish_rating_picker_for_manual_navigation(),
            _ => unreachable!(),
        }
        let entry = &app.final_composite_cache[&key];
        assert_eq!(entry.texture.id(), texture);
        let EntryAiColorize::Pending {
            base: retained,
            ticket: retained_ticket,
            ..
        } = &entry.ai_colorize
        else {
            panic!("operation end must retain the subscribed entry");
        };
        assert!(Arc::ptr_eq(retained, &base));
        assert!(app.final_composite_cache.contains_key(&bypass));
        if let Some(cancel) = cancel {
            assert!(!cancel.load(Ordering::Relaxed));
            assert!(Arc::ptr_eq(&cancel, &app.final_effect_pending[&key].cancel));
        } else {
            ticket.complete_for_test(TicketState::Ready(result()));
            assert!(
                matches!(retained_ticket.state(), TicketState::Ready(_)),
                "original subscription remains live"
            );
            app.reconcile_ai_colorize_finishes(&ctx, 0, None);
            receive_finish(&mut app, key);
        }
        clear_texture_delta(&ctx);
        app.poll_final_effects(&ctx);
        let entry = &app.final_composite_cache[&key];
        assert!(matches!(entry.ai_colorize, EntryAiColorize::Applied(_)));
        assert_ne!(entry.texture.id(), texture);
        assert_eq!(
            entry.pixels.as_ref(),
            &crate::ai::sana_colorize::compose::compose(&base, &result(), 100)
        );
    }
}

#[test]
fn composite_1226_standard_release_preserves_pending_and_finishing_subscription() {
    adjustment_end_preserves_colorize_subscription(0);
}
#[test]
fn composite_1226_page_release_preserves_pending_and_finishing_subscription() {
    adjustment_end_preserves_colorize_subscription(1);
}
#[test]
fn composite_1226_picker_commit_preserves_pending_and_finishing_subscription() {
    adjustment_end_preserves_colorize_subscription(2);
}
#[test]
fn composite_1226_picker_cancel_preserves_pending_and_finishing_subscription() {
    adjustment_end_preserves_colorize_subscription(3);
}

#[test]
fn composite_1226_end_removes_stale_unfinished_pending_and_finishing_entries() {
    for stage in 0..3 {
        let ctx = egui::Context::default();
        let (mut app, _service, ticket) = fixture(&ctx, TicketState::Waiting);
        let before = app.effective_params(0).clone();
        app.adjustment_page_params.get_mut(&0).unwrap().brightness = 10.0;
        let (old, _, _) = install_pending(&mut app, &ctx, ticket.clone(), stage != 0, 100);
        if stage == 2 {
            ticket.complete_for_test(TicketState::Ready(result()));
            app.reconcile_ai_colorize_finishes(&ctx, 0, None);
            receive_finish(&mut app, old);
        }
        app.adjustment_page_params.insert(0, before);
        app.finish_adjustment_composites([0]);
        assert!(!app.final_composite_cache.contains_key(&old));
        app.poll_final_effects(&ctx);
        assert!(!app.final_composite_cache.contains_key(&old));
    }
}

fn publish_real_colorize_wait(app: &mut App, ctx: &egui::Context) -> FinalCompositeKey {
    let (key, source, size, plan, stages) = app.final_prepare_plan_from_resident(0).unwrap();
    assert!(app.spawn_final_effect_job(ctx, key, source, size, plan, true, false, stages));
    receive_finish(app, key);
    app.poll_final_effects(ctx);
    assert!(matches!(
        app.final_composite_cache[&key].ai_colorize,
        EntryAiColorize::Pending { .. }
    ));
    key
}

fn wait_real_colorize_ticket(app: &App, key: FinalCompositeKey) {
    let EntryAiColorize::Pending { ticket, .. } = &app.final_composite_cache[&key].ai_colorize
    else {
        panic!("live subscription");
    };
    assert!(matches!(
        ticket.wait_blocking(&AtomicBool::new(false)),
        Ok(TicketState::Ready(_))
    ));
}

#[test]
fn composite_1226_pruning_old_subscription_keeps_current_inference_running() {
    use crate::ai::sana_colorize::service::gated_service_for_test;
    let ctx = egui::Context::default();
    let (mut app, previous, _) = fixture(&ctx, TicketState::Waiting);
    let (service, entered, resume) = gated_service_for_test();
    service.set_admission(previous.admission());
    app.sana_colorize.service.take();
    assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
    app.settings.page_turn_animation_enabled = false;
    with_ai_colorize_directml_available_for_test(|| app.reconcile_sana_colorize_service(&ctx));
    app.adjustment_page_params.get_mut(&0).unwrap().brightness = 10.0;
    let old = publish_real_colorize_wait(&mut app, &ctx);
    entered
        .recv_timeout(Duration::from_secs(10))
        .expect("first inference started");
    app.adjustment_page_params.get_mut(&0).unwrap().brightness = 0.0;
    let current = publish_real_colorize_wait(&mut app, &ctx);
    assert_ne!(old, current);
    assert_eq!(
        service.pending_count(),
        1,
        "two independent subscriptions share one inference"
    );
    app.finish_adjustment_composites([0]);
    assert!(!app.final_composite_cache.contains_key(&old));
    assert!(app.final_composite_cache.contains_key(&current));
    resume.send(()).unwrap();
    wait_real_colorize_ticket(&app, current);
    assert!(service.wait_idle_blocking(&AtomicBool::new(false)));
    assert!(entered.try_recv().is_err(), "no replacement inference");
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    receive_finish(&mut app, current);
    app.poll_final_effects(&ctx);
    assert!(matches!(
        app.final_composite_cache[&current].ai_colorize,
        EntryAiColorize::Applied(_)
    ));
}

#[test]
fn composite_1226_last_old_subscription_restarts_on_display_same_as_save_cleanup() {
    use crate::ai::sana_colorize::service::gated_service_for_test;
    for save_cleanup in [false, true] {
        let ctx = egui::Context::default();
        let (mut app, previous, _) = fixture(&ctx, TicketState::Waiting);
        let (service, entered, resume) = gated_service_for_test();
        service.set_admission(previous.admission());
        app.sana_colorize.service.take();
        assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
        app.settings.page_turn_animation_enabled = false;
        with_ai_colorize_directml_available_for_test(|| app.reconcile_sana_colorize_service(&ctx));
        app.adjustment_page_params.get_mut(&0).unwrap().brightness = 10.0;
        let old = publish_real_colorize_wait(&mut app, &ctx);
        entered
            .recv_timeout(Duration::from_secs(10))
            .expect("old inference started");
        app.adjustment_page_params.get_mut(&0).unwrap().brightness = 0.0;
        if save_cleanup {
            let conditions = AiColorizeConditions::from_params(app.effective_params(0));
            app.clear_final_stage_only_caches(0, conditions);
        } else {
            app.finish_adjustment_composites([0]);
        }
        assert!(!app.final_composite_cache.contains_key(&old));
        let current = app.final_prepare_plan_from_resident(0).unwrap().0;
        // The next actual display ensure must submit the current parameter key.
        with_ai_colorize_directml_available_for_test(|| {
            let _ = app.ensure_final_composite_material(&ctx, 0);
        });
        receive_finish(&mut app, current);
        app.poll_final_effects(&ctx);
        assert_eq!(
            service.pending_count(),
            2,
            "abandoned active request plus a new queued request"
        );
        resume.send(()).unwrap();
        entered
            .recv_timeout(Duration::from_secs(10))
            .expect("replacement inference started");
        resume.send(()).unwrap();
        wait_real_colorize_ticket(&app, current);
        assert!(service.wait_idle_blocking(&AtomicBool::new(false)));
        assert!(entered.try_recv().is_err());
        app.reconcile_ai_colorize_finishes(&ctx, 0, None);
        receive_finish(&mut app, current);
        app.poll_final_effects(&ctx);
        assert!(matches!(
            app.final_composite_cache[&current].ai_colorize,
            EntryAiColorize::Applied(_)
        ));
    }
}
