use super::*;
use crate::ai::sana_colorize::service::test_ticket_for_test;

#[test]
fn ai_colorize_admission_has_one_derivation_and_preserves_process_lifetime_stops() {
    use crate::sana_colorize_addon::{InstallationState as I, Snapshot};
    use crate::settings::AiFeatureMode as M;
    let installed = Snapshot::installed_for_test(1);
    assert_eq!(
        derive_admission(
            M::HighQuality,
            &installed.state,
            false,
            false,
            &Admission::Accepting
        ),
        Admission::Accepting
    );
    assert_eq!(
        derive_admission(
            M::Light,
            &installed.state,
            false,
            true,
            &Admission::Accepting
        ),
        Admission::Closed(ClosedReason::ModeRestricted)
    );
    assert_eq!(
        derive_admission(
            M::HighQuality,
            &installed.state,
            false,
            true,
            &Admission::Accepting
        ),
        Admission::Suspended(SuspensionReason::Remote)
    );
    for (installation, reason) in [
        (I::Checking, ClosedReason::Checking),
        (I::Missing, ClosedReason::NotInstalled),
        (I::RemovalPending, ClosedReason::RemovalPending),
    ] {
        assert_eq!(
            derive_admission(
                M::HighQuality,
                &installation,
                false,
                false,
                &Admission::Accepting
            ),
            Admission::Closed(reason)
        );
    }
    for stopped in [
        Admission::Closed(ClosedReason::WorkerStopped),
        Admission::Closed(ClosedReason::DirectMlUnavailable("provider".into())),
    ] {
        assert_eq!(
            derive_admission(M::HighQuality, &installed.state, false, false, &stopped),
            stopped
        );
    }
    assert!(matches!(
        derive_admission(
            M::HighQuality,
            &installed.state,
            true,
            false,
            &Admission::Accepting
        ),
        Admission::Closed(ClosedReason::DirectMlUnavailable(_))
    ));
}

#[test]
fn ai_colorize_perf_completion_uses_ticket_publication_and_keeps_deferral_reasons() {
    let ctx = egui::Context::default();
    let mut app = crate::app::final_prepare::tests::app(&ctx);
    let result = Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: vec![255, 30, 40],
    });
    let (service, ticket) = test_ticket_for_test(TicketState::Ready(result));
    let published = ticket.terminal_published_at().unwrap();
    assert!(app.sana_colorize.service.set(Ok(service)).is_ok());
    let mut params = crate::adjustment::AdjustParams::default();
    params.colorize.method = crate::colorize::ColorizeMethod::Ai;
    params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
    app.adjustment_page_params.insert(0, params);
    let pixels = Arc::new(egui::ColorImage::filled([32, 32], egui::Color32::GRAY));
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(0),
        pixels.size,
        app.effective_params(0),
    );
    let texture = ctx.load_texture(
        "ai_colorize_metrics",
        (*pixels).clone(),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    let mut entry = FinalCompositeEntry::raster(
        None,
        pixels.size,
        pixels.clone(),
        texture,
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
        true,
    );
    entry.ai_colorize = AiColorizeOutcome::Pending {
        ticket,
        base: pixels,
    }
    .into();
    app.final_composite_cache.insert(key, entry);
    app.promote_ai_colorize_for_display(key);
    app.note_ai_colorize_finish_wait(key, true, true, true);
    let before = published.elapsed().as_secs_f64() * 1000.0;
    let mut events = Vec::new();
    app.ai_colorize_completion_events(key, |kind, fields| {
        events.push((
            kind.to_owned(),
            fields
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect::<HashMap<_, _>>(),
        ))
    });
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].0, "ready_to_finish");
    assert!(events[0].1["ms"].as_f64().unwrap() >= before);
    for name in ["legacy_pending", "page_turn", "admission_denied"] {
        assert_eq!(events[0].1[name], true);
    }
    assert_eq!(events[1].0, "display_wait");
    assert_eq!(events[1].1["idx"], 0);
}

#[cfg(windows)]
#[test]
fn ai_colorize_wanted_keeps_other_at_rest_fullscreen_after_one_viewer_closes() {
    use crate::app::viewer_context_registry::BuildOutcome;
    let ctx = egui::Context::default();
    let mut app = crate::app::final_prepare::tests::app(&ctx);
    let (service, _) = test_ticket_for_test(TicketState::Waiting);
    assert!(app.sana_colorize.service.set(Ok(service)).is_ok());
    let first = app
        .build_viewer_context("ai_colorize_wanted_first", |owner, _| {
            owner.fullscreen_idx = Some(0);
            BuildOutcome::Commit
        })
        .unwrap();
    let second = app
        .build_viewer_context("ai_colorize_wanted_second", |owner, _| {
            owner.fullscreen_idx = Some(0);
            BuildOutcome::Commit
        })
        .unwrap();
    app.fullscreen_idx = None;
    app.reconcile_sana_colorize_service(&ctx);
    assert_eq!(app.sana_colorize.sessions_wanted, Some(true));
    app.with_viewer_context_state(first, |owner| {
        owner.fullscreen_idx = None;
        owner.reconcile_sana_colorize_service(&ctx);
        assert_eq!(owner.sana_colorize.sessions_wanted, Some(true));
    })
    .unwrap();
    app.with_viewer_context_state(second, |owner| {
        owner.fullscreen_idx = None;
        owner.reconcile_sana_colorize_service(&ctx);
        assert_eq!(owner.sana_colorize.sessions_wanted, Some(false));
    })
    .unwrap();
}

#[cfg(windows)]
#[test]
fn ai_colorize_observation_preserves_parked_sibling_ticket_pixels_and_cache() {
    use crate::app::viewer_context_registry::BuildOutcome;
    let ctx = egui::Context::default();
    let mut app = crate::app::final_prepare::tests::app(&ctx);
    let (service, ticket) = test_ticket_for_test(TicketState::Waiting);
    assert!(app.sana_colorize.service.set(Ok(service)).is_ok());
    let base = Arc::new(egui::ColorImage::filled([32, 32], egui::Color32::GRAY));
    let sibling_base = base.clone();
    let mut sibling_key = None;
    let sibling = app
        .build_viewer_context("ai_colorize_sibling", |owner, _| {
            owner.items = vec![GridItem::Image("ai_colorize_sibling.png".into())];
            let mut params = crate::adjustment::AdjustParams::default();
            params.colorize.method = crate::colorize::ColorizeMethod::Ai;
            params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
            owner.adjustment_page_params.insert(0, params);
            let key = owner.final_composite_key_for_pixels(
                owner.current_edit_result_key(0),
                base.size,
                owner.effective_params(0),
            );
            let texture = ctx.load_texture(
                "ai_colorize_sibling",
                (*base).clone(),
                DISPLAY_IMAGE_TEXTURE_OPTIONS,
            );
            let mut entry = FinalCompositeEntry::raster(
                None,
                base.size,
                base.clone(),
                texture,
                DISPLAY_IMAGE_TEXTURE_OPTIONS,
                true,
            );
            entry.ai_colorize = AiColorizeOutcome::Pending { ticket, base }.into();
            owner.final_composite_cache.insert(key, entry);
            sibling_key = Some(key);
            BuildOutcome::Commit
        })
        .unwrap();
    let key = sibling_key.unwrap();
    app.reconcile_ai_colorize_finishes(&ctx, 0, None);
    app.with_viewer_context_ref(sibling, |context| {
        let caches = context.texture_caches();
        assert_eq!(caches.final_composite_cache.len(), 1);
        let entry = &caches.final_composite_cache[&key];
        assert!(Arc::ptr_eq(&entry.pixels, &sibling_base));
        let EntryAiColorize::Pending { ticket, base, .. } = &entry.ai_colorize else {
            panic!("sibling changed");
        };
        assert!(Arc::ptr_eq(base, &sibling_base));
        assert!(matches!(ticket.state(), TicketState::Waiting));
    })
    .unwrap();
}
