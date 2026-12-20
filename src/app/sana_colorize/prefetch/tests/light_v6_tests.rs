//! Status projections use fake services and page composites, without ORT/GPU.
use super::*;
use crate::ai::sana_colorize::service::{
    test_ticket_for_kind_for_test, test_ticket_in_service_for_test,
};

fn with_v6(app: &App) -> Arc<SanaColorizeService> {
    let (service, _) =
        test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::LightV6);
    assert!(
        app.sana_colorize
            .install_service_for_kind_for_test(AiColorizeInputKind::LightV6, service.clone(),)
    );
    service
}

fn method(app: &mut App, idx: usize, method: ColorizeMethod) {
    app.adjustment_page_params
        .get_mut(&idx)
        .unwrap()
        .colorize
        .method = method;
}

#[test]
fn ai_colorize_v6_prefetch_mixed_models_count_page_finishing_not_tickets() {
    let ctx = egui::Context::default();
    let (mut app, sana) = fixture(&ctx);
    let v6 = with_v6(&app);
    method(&mut app, 0, ColorizeMethod::LightV6Rgb);
    method(&mut app, 2, ColorizeMethod::LightV6Chroma);
    method(&mut app, 3, ColorizeMethod::LightV6Rgb);
    install(&mut app, &ctx, 1, applied(), true);
    let ticket = test_ticket_in_service_for_test(&v6, TicketState::Waiting);
    install(&mut app, &ctx, 2, pending(ticket.clone()), true);
    let projected = indicator(&mut app, 0).unwrap();
    assert_eq!(
        (
            projected.ready_count,
            projected.active_count,
            projected.missing_count
        ),
        (1, 1, 1)
    );
    ticket.complete_for_test(TicketState::Ready(Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: vec![128; 3],
    })));
    assert_eq!(indicator(&mut app, 0).unwrap(), projected);
    // Only the page whose service is unavailable drops out of the window.
    sana.set_admission(Admission::Closed(ClosedReason::ModeRestricted));
    let projected = indicator(&mut app, 0).unwrap();
    assert_eq!(
        projected.ahead,
        vec![FsPrefetchPageState::Active, FsPrefetchPageState::Missing]
    );
    assert_eq!(
        (
            projected.ready_count,
            projected.active_count,
            projected.missing_count
        ),
        (0, 1, 1)
    );
}

#[test]
fn light_v6_prefetch_ignores_unavailable_targets_and_uses_current_model() {
    let ctx = egui::Context::default();
    let (mut app, sana) = fixture(&ctx);
    let v6 = with_v6(&app);
    method(&mut app, 1, ColorizeMethod::LightV6Chroma);
    method(&mut app, 2, ColorizeMethod::LightV6Rgb);
    install(&mut app, &ctx, 3, applied(), true);
    for reason in [
        ClosedReason::NotInstalled,
        ClosedReason::ModeRestricted,
        ClosedReason::Checking,
        ClosedReason::RemovalPending,
        ClosedReason::WorkerStopped,
    ] {
        v6.set_admission(Admission::Closed(reason));
        assert_eq!(app.ai_colorize_prefetch_page_state(1), None);
        assert_eq!(app.ai_colorize_prefetch_page_state(2), None);
        assert!(indicator(&mut app, 0).is_none());
    }
    v6.set_admission(Admission::Accepting("fake-v6-models".into()));
    assert_eq!(indicator(&mut app, 0).unwrap().missing_count, 2);
    method(&mut app, 0, ColorizeMethod::LightV6Rgb);
    sana.set_admission(Admission::Closed(ClosedReason::NotInstalled));
    // Current V6 page is usable even though Sana is not installed.
    let projected = indicator(&mut app, 0).unwrap();
    assert_eq!(projected.ahead, vec![FsPrefetchPageState::Missing; 2]);
    assert_eq!(projected.ready_count, 0);
    v6.set_admission(Admission::Suspended(SuspensionReason::Remote));
    assert_eq!(app.ai_colorize_prefetch_page_state(1), None);
    assert!(indicator(&mut app, 0).is_none());
}

#[test]
fn ai_colorize_v6_preparation_label_observes_displayed_pending_model_only() {
    let ctx = egui::Context::default();
    let (mut app, sana) = fixture(&ctx);
    let v6 = with_v6(&app);
    app.fullscreen_idx = Some(0);
    app.settings.page_turn_animation_enabled = false;
    method(&mut app, 0, ColorizeMethod::LightV6Rgb);
    let ticket = test_ticket_in_service_for_test(&v6, TicketState::Waiting);
    let key = install(&mut app, &ctx, 0, pending(ticket), true);
    sana.set_loading_sessions_for_test(true);
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色中");
    v6.set_loading_sessions_for_test(true);
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色の準備中");
    v6.set_loading_sessions_for_test(false);
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色中");
    // Loading with a terminal displayed composite does not mean preparation.
    v6.set_loading_sessions_for_test(true);
    app.final_composite_cache.get_mut(&key).unwrap().ai_colorize = applied();
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色中");
    let ticket = test_ticket_in_service_for_test(&v6, TicketState::Waiting);
    install(&mut app, &ctx, 0, pending(ticket), true);
    app.fullscreen_idx = Some(3);
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色中");
    app.fullscreen_idx = Some(0);
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色の準備中");
    // A mixed displayed unit observes either model, independently of anchor.
    let ticket = test_ticket_in_service_for_test(&sana, TicketState::Waiting);
    install(&mut app, &ctx, 1, pending(ticket), true);
    app.reading_flow = crate::settings::ReadingFlow::Vertical;
    app.commit_ai_colorize_display_unit_for_pages(&[0, 1]);
    v6.set_loading_sessions_for_test(false);
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色の準備中");
    sana.set_loading_sessions_for_test(false);
    assert_eq!(app.ai_colorize_processing_label(), "AI 着色中");
}
