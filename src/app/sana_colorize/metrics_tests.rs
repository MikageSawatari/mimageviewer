use super::*;
use crate::ai::sana_colorize::service::test_ticket_for_test;

#[test]
fn ai_colorize_finish_reporting_uses_visible_continuous_pages_including_prefetch_origin() {
    use crate::displayed_image_transform::{
        DisplayedImageTransform, DisplayedImageTransformInput, FullscreenFitScaleLimits,
        FullscreenPageLayoutKind, RectPixelFit, ResolvedDisplayPlacement,
    };

    let ctx = egui::Context::default();
    let mut app = crate::app::final_prepare::tests::app(&ctx);
    app.take_ai_colorize_priority_full_scans_for_test();
    app.fullscreen_idx = Some(0);
    app.reading_flow = crate::settings::ReadingFlow::Vertical;
    app.fullscreen_page_layout
        .begin(FullscreenPageLayoutKind::Continuous);
    for (idx, pan_y) in [(1, 0.0), (2, 1000.0)] {
        app.fullscreen_page_layout.push(
            DisplayedImageTransform::resolve(DisplayedImageTransformInput {
                page_idx: idx,
                viewport_rect: egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 400.0),
                ),
                source_size: egui::vec2(80.0, 120.0),
                texture_size: egui::vec2(80.0, 120.0),
                rotation: Default::default(),
                mirror_x: false,
                free_rotation_rad: 0.0,
                content_bbox: None,
                fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::Legacy(
                    crate::settings::FullscreenFitMode::Page,
                ),
                fit_scale_limits: FullscreenFitScaleLimits::default(),
                pixels_per_point: 1.0,
                placement: ResolvedDisplayPlacement::Normal {
                    zoom_pan: Some((1.0, egui::vec2(0.0, pan_y))),
                },
                pixel_fit: RectPixelFit::Texels,
            })
            .unwrap(),
        );
    }
    let pages = app.ai_colorize_display_unit_pages();
    assert!(
        pages.contains(&0),
        "anchor remains displayed before layout catches up"
    );
    assert!(
        pages.contains(&1),
        "visible non-anchor has a prefetch producer"
    );
    assert!(
        !pages.contains(&2),
        "offscreen prepared page is not displayed"
    );
    for (idx, expected) in [(0, true), (1, true), (2, false)] {
        let fields: HashMap<_, _> =
            ai_colorize_finish_fields(None, idx, pages.contains(&idx), 12.0, 9600)
                .into_iter()
                .map(|(name, value)| (name, value.into_value()))
                .collect();
        assert_eq!(fields["idx"], idx);
        assert_eq!(fields["display"], expected);
        assert_eq!(fields["display_at"], "finish_start");
    }
    assert_eq!(app.take_ai_colorize_priority_full_scans_for_test(), 0);
}

#[test]
fn ai_colorize_admission_has_one_derivation_and_preserves_process_lifetime_stops() {
    use crate::sana_colorize_addon::{InstallationState as I, Snapshot};
    use crate::settings::AiFeatureMode as M;
    let installed = Snapshot::installed_for_test(1);
    let I::Installed(models) = &installed.state else {
        unreachable!()
    };
    let accepting = Admission::Accepting(models.root().to_owned());
    assert_eq!(
        derive_admission(M::HighQuality, &installed.state, false, false, &accepting),
        accepting.clone()
    );
    assert_eq!(
        derive_admission(M::Light, &installed.state, false, true, &accepting),
        Admission::Closed(ClosedReason::ModeRestricted)
    );
    assert_eq!(
        derive_admission(M::HighQuality, &installed.state, false, true, &accepting),
        Admission::Suspended(SuspensionReason::Remote)
    );
    for (installation, reason) in [
        (I::Checking, ClosedReason::Checking),
        (I::Missing, ClosedReason::NotInstalled),
        (I::RemovalPending, ClosedReason::RemovalPending),
    ] {
        assert_eq!(
            derive_admission(M::HighQuality, &installation, false, false, &accepting),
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
        derive_admission(M::HighQuality, &installed.state, true, false, &accepting),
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
        pixels.resolution(),
        app.effective_params(0),
    );
    let texture = ctx.load_texture(
        "ai_colorize_metrics",
        (*pixels).clone(),
        DISPLAY_IMAGE_TEXTURE_OPTIONS,
    );
    let mut entry = FinalCompositeEntry::raster(
        None,
        pixels.resolution(),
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
                .map(|(name, value)| ((*name).to_owned(), value.as_value().clone()))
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
fn ai_colorize_fullscreen_mount_and_park_preserve_service_admission_and_ticket() {
    use crate::app::viewer_context_registry::BuildOutcome;
    struct AdapterOverride(Option<bool>);
    impl Drop for AdapterOverride {
        fn drop(&mut self) {
            AI_COLORIZE_DIRECTML_UNAVAILABLE_OVERRIDE.with(|value| value.set(self.0));
        }
    }
    let _adapter = AdapterOverride(
        AI_COLORIZE_DIRECTML_UNAVAILABLE_OVERRIDE.with(|value| value.replace(Some(false))),
    );
    let ctx = egui::Context::default();
    let mut app = crate::app::final_prepare::tests::app(&ctx);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.sana_colorize_addon
        .set_state_for_test(crate::sana_colorize_addon::Snapshot::installed_for_test(1).state);
    let (service, ticket) = test_ticket_for_test(TicketState::Waiting);
    assert!(app.sana_colorize.service.set(Ok(service.clone())).is_ok());
    app.reconcile_sana_colorize_service(&ctx);
    let snapshot = service.admission_snapshot();
    assert!(matches!(snapshot.0, Admission::Accepting(_)));
    let check_service = |owner: &App| {
        assert!(Arc::ptr_eq(
            owner.sana_colorize.service().unwrap(),
            &service
        ));
        assert_eq!(service.admission_snapshot(), snapshot);
    };
    let base = Arc::new(egui::ColorImage::filled([32, 32], egui::Color32::GRAY));
    let mut first_key = None;
    let first = app
        .build_viewer_context("ai_colorize_lifetime_first", |owner, _| {
            owner.items = vec![GridItem::Image("ai_colorize_lifetime.png".into())];
            owner.fullscreen_idx = Some(0);
            let mut params = crate::adjustment::AdjustParams::default();
            params.colorize.method = crate::colorize::ColorizeMethod::Ai;
            params.colorize.mode = crate::colorize::ColorizeMode::AllImages;
            owner.adjustment_page_params.insert(0, params);
            let key = owner.final_composite_key_for_pixels(
                owner.current_edit_result_key(0),
                base.resolution(),
                owner.effective_params(0),
            );
            let texture = ctx.load_texture(
                "ai_colorize_lifetime",
                (*base).clone(),
                DISPLAY_IMAGE_TEXTURE_OPTIONS,
            );
            let mut entry = FinalCompositeEntry::raster(
                None,
                base.resolution(),
                base.clone(),
                texture,
                DISPLAY_IMAGE_TEXTURE_OPTIONS,
                true,
            );
            entry.ai_colorize = AiColorizeOutcome::Pending {
                ticket: ticket.clone(),
                base: base.clone(),
            }
            .into();
            owner.final_composite_cache.insert(key, entry);
            first_key = Some(key);
            owner.reconcile_sana_colorize_service(&ctx);
            check_service(owner);
            BuildOutcome::Commit
        })
        .unwrap();
    let second = app
        .build_viewer_context("ai_colorize_lifetime_second", |owner, _| {
            owner.fullscreen_idx = Some(0);
            owner.reconcile_sana_colorize_service(&ctx);
            check_service(owner);
            BuildOutcome::Commit
        })
        .unwrap();
    for fullscreen in [Some(0), None, Some(0), None] {
        app.fullscreen_idx = fullscreen;
        app.reconcile_sana_colorize_service(&ctx);
        check_service(&app);
        for id in [first, second] {
            app.with_viewer_context_state(id, |owner| {
                owner.fullscreen_idx = fullscreen;
                owner.reconcile_sana_colorize_service(&ctx);
                check_service(owner);
            })
            .unwrap();
            check_service(&app);
        }
    }
    let key = first_key.unwrap();
    app.with_viewer_context_ref(first, |context| {
        let caches = context.texture_caches();
        let entry = &caches.final_composite_cache[&key];
        assert!(Arc::ptr_eq(&entry.pixels, &base));
        let EntryAiColorize::Pending {
            ticket, base: kept, ..
        } = &entry.ai_colorize
        else {
            panic!("mounted or parked ticket changed");
        };
        assert!(Arc::ptr_eq(kept, &base));
        assert!(matches!(ticket.state(), TicketState::Waiting));
    })
    .unwrap();
    let result = Arc::new(AiColorizeResult {
        w: 1,
        h: 1,
        rgb: vec![1, 2, 3],
    });
    ticket.complete_for_test(TicketState::Ready(result.clone()));
    app.with_viewer_context_ref(first, |context| {
        let caches = context.texture_caches();
        let entry = &caches.final_composite_cache[&key];
        let EntryAiColorize::Pending { ticket, .. } = &entry.ai_colorize else {
            panic!("parked ticket lost");
        };
        let TicketState::Ready(kept) = ticket.state() else {
            panic!("ticket slot replaced");
        };
        assert!(Arc::ptr_eq(&kept, &result));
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
                base.resolution(),
                owner.effective_params(0),
            );
            let texture = ctx.load_texture(
                "ai_colorize_sibling",
                (*base).clone(),
                DISPLAY_IMAGE_TEXTURE_OPTIONS,
            );
            let mut entry = FinalCompositeEntry::raster(
                None,
                base.resolution(),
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
