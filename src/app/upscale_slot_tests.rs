//! Selection admission and completed no-op results, without a GPU/model session.
use super::tests::phase_c_support::setup_app;

#[test]
fn nomosuni_display_keys_change_on_download_for_direct_and_slot_requests() {
    let mut app = setup_app();
    let path = app.tmp.path().join("nomosuni.png");
    std::fs::write(&path, b"keys only; no decoding").unwrap();
    app.items = vec![GridItem::Image(path)];
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    let mut definition = slot(1);
    definition.rule = UpscaleSelectRule::Size {
        metric: SelectionSizeMetric::LongEdge,
        threshold: 0,
        at_least: Some("nomosuni_2x".into()),
        below: None,
    };
    app.upscale_selection
        .publish([Some(definition), None, None, None, None]);
    for saved in ["nomosuni_2x", "select:1"] {
        let params = crate::adjustment::AdjustParams {
            upscale_model: Some(saved.into()),
            ..Default::default()
        };
        app.upscale_selection.publish_downloaded_pack(false);
        let old = app
            .final_ai_key_for_pixels(app.current_edit_result_key(0), [2, 3], &params)
            .unwrap();
        let old_composite =
            app.final_composite_key_for_pixels(app.current_edit_result_key(0), [2, 3], &params);
        let old_retained = app.retained_final_ai_key_for(0, old, [2, 3]).unwrap();
        app.upscale_selection.publish_downloaded_pack(true);
        let new = app
            .final_ai_key_for_pixels(app.current_edit_result_key(0), [2, 3], &params)
            .unwrap();
        let new_composite =
            app.final_composite_key_for_pixels(app.current_edit_result_key(0), [2, 3], &params);
        let new_retained = app.retained_final_ai_key_for(0, new, [2, 3]).unwrap();
        assert_ne!(old, new);
        assert_ne!(old_composite, new_composite);
        assert_ne!(old_retained, new_retained);
    }
}
use super::*;
use crate::ai::upscale_slots::{
    SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot, UpscaleSelectionOwner,
};

fn slot(threshold: u64) -> crate::ai::upscale_slots::UpscaleSelectSlot {
    UpscaleSelectSlot {
        name: "写真".into(),
        rule: UpscaleSelectRule::Size {
            metric: SelectionSizeMetric::LongEdge,
            threshold,
            at_least: None,
            below: Some("realesr_general_v3".into()),
        },
    }
}

#[test]
fn upscale_slot_display_preparing_never_enqueues_and_admitted_noop_is_ready() {
    let mut app = setup_app();
    app.items = vec![GridItem::Image(PathBuf::from("C:/selection/page.png"))];
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.settings.global_preset.upscale_model = Some("select:1".into());
    app.upscale_selection = UpscaleSelectionOwner::preparing_for_test();
    let params = app.effective_params(0).clone();
    let edit_key = app.current_edit_result_key(0);
    assert!(
        app.final_ai_key_for_pixels(edit_key, [2, 3], &params)
            .is_none()
    );
    let provisional = app.final_composite_key_for_pixels(edit_key, [2, 3], &params);
    // Even a caller holding an earlier key cannot enqueue while the owner prepares.
    assert!(app.maybe_start_final_ai(
        0,
        FinalAiKey {
            edit_key,
            color_ai_hash: 0,
            bg: 0
        },
        Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::WHITE)),
        params.clone(),
        false
    ));
    assert!(app.final_ai_pending.is_empty());
    assert!(app.ai_job_queue.is_none());
    app.upscale_selection
        .publish([Some(slot(3)), None, None, None, None]);
    let key = app
        .final_ai_key_for_pixels(edit_key, [2, 3], &params)
        .unwrap();
    assert_ne!(
        app.final_composite_key_for_pixels(edit_key, [2, 3], &params),
        provisional
    );
    let admitted = app.admit_display_upscale(0, &params).unwrap();
    let job = AiJob {
        sana_source: None,
        canonical_dims: None,
        diagnostic: None,
        job_id: 1073,
        key,
        priority: AiJobPriority::Display,
        cancel: Arc::new(AtomicBool::new(false)),
        retained_key: None,
        retained_source_stamp: crate::app::RetainedSourceStamp(None),
        retained_epoch: 0,
        runtime: crate::ai::runtime::AiRuntimeInitOwner::failed_for_test(
            "no-op must not wait for runtime",
        ),
        manager: app.ai_model_manager.clone(),
        source: Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::WHITE)),
        adjust_before_ai: None,
        selection: crate::ai::upscale_selection::FinalAiSelection {
            params: params.clone(),
            mode: app.settings.ai_feature_mode,
            upscale_limit: app.settings.ai_upscale_limit(),
            manga_upscale_limit: app.settings.manga_upscale_size_limit,
            denoise_limit: app.settings.ai_denoise_limit(),
            snapshot: app.mangajanai_addon.snapshot_source().admitted(),
            upscale: admitted,
        },
        _local_activity: app.local_ai_activity_lease(),
    };
    let result = run_final_ai_job(&job);
    assert!(
        matches!(&result, FinalAiResult::Ready { used_upscale: false, info, .. }
        if info.upscale_unselected == Some(crate::ai::upscale_slots::UnselectedReason::NoUpscale))
    );
    app.final_ai_pending.insert(
        key,
        FinalAiPending {
            feedback_request: Default::default(),
            job_id: 1073,
            cancel: job.cancel.clone(),
            retained_key: None,
            retained_source_stamp: crate::app::RetainedSourceStamp(None),
            retained_epoch: 0,
            allow_retained_orphan: false,
            cancel_on_drop: true,
        },
    );
    app.final_ai_result_backlog.push(result);
    app.poll_final_ai(&egui::Context::default());
    assert!(app.final_ai_cache.contains_key(&key));
    assert!(!app.final_ai_failed.contains(&key));
    assert!(app.final_ai_pending.is_empty());
}

#[test]
fn upscale_slot_pdf_display_prefetch_key_uses_native_or_exact_points_and_builtins_bypass() {
    let mut app = setup_app();
    app.items = vec![GridItem::PdfPage {
        pdf_path: PathBuf::from("C:/selection/book.pdf"),
        page_num: 0,
        content_type: None,
    }];
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    let mut params = crate::adjustment::AdjustParams {
        upscale_model: Some("select:1".into()),
        ..Default::default()
    };
    let edit_key = app.current_edit_result_key(0);
    assert!(
        app.final_ai_key_for_pixels(edit_key, [300, 600], &params)
            .is_none()
    );
    params.upscale_model = Some("auto".into());
    assert!(
        app.final_ai_key_for_pixels(edit_key, [300, 600], &params)
            .is_some()
    );
    params.upscale_model = Some("select:1".into());
    if let GridItem::PdfPage { content_type, .. } = &mut app.items[0] {
        *content_type = Some(crate::pdf_loader::PdfPageContentType::Raster { w: 9000, h: 10800 });
    }
    for _zoom_or_prefetch_size in [[600, 720], [4096, 4915], [6827, 8192]] {
        assert_eq!(
            app.admit_display_upscale(0, &params)
                .unwrap()
                .canonical_dims,
            Some([9000, 10800])
        );
    }
    if let GridItem::PdfPage { content_type, .. } = &mut app.items[0] {
        *content_type = Some(crate::pdf_loader::PdfPageContentType::Vector);
    }
    let generation = app.items_generation;
    app.page_dims_cache
        .record_layout(generation, 0, (72_120, 72_000));
    assert!(
        app.admit_display_upscale(0, &params).is_none(),
        "rounded catalog layout is not an exact selection size"
    );
    app.page_dims_cache
        .record_pdf_selection(generation, 0, [300, 300]);
    assert_eq!(
        app.admit_display_upscale(0, &params)
            .unwrap()
            .canonical_dims,
        Some([300, 300])
    );
    app.page_dims_cache.clear();
    assert!(app.admit_display_upscale(0, &params).is_none());
}

#[test]
fn upscale_slot_display_keys_change_only_for_the_referenced_slot() {
    let mut app = setup_app();
    app.items = vec![GridItem::Image(PathBuf::from("C:/selection/page.png"))];
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    let slot_params = crate::adjustment::AdjustParams {
        upscale_model: Some("select:1".into()),
        ..Default::default()
    };
    let auto = crate::adjustment::AdjustParams {
        upscale_model: Some("auto".into()),
        ..Default::default()
    };
    let key = |app: &App, params: &crate::adjustment::AdjustParams| {
        app.final_ai_key_for_pixels(app.current_edit_result_key(0), [2, 3], params)
            .unwrap()
    };
    let mut slots = [Some(slot(3)), None, None, None, None];
    app.upscale_selection.publish(slots.clone());
    let selected = key(&app, &slot_params);
    let builtin = key(&app, &auto);
    slots[4] = Some(slot(100));
    app.upscale_selection.publish(slots.clone());
    assert_eq!(key(&app, &slot_params), selected);
    assert_eq!(key(&app, &auto), builtin);
    slots[0] = Some(slot(4));
    app.upscale_selection.publish(slots);
    assert_ne!(key(&app, &slot_params), selected);
    assert_eq!(key(&app, &auto), builtin);
}

#[test]
fn upscale_slot_preparing_composite_stays_provisional_then_rebuilds_from_noop() {
    let ctx = egui::Context::default();
    let mut app = setup_app();
    app.items = vec![GridItem::Image(app.tmp.path().join("selection.png"))];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.visible_indices = vec![0];
    app.fullscreen_idx = Some(0);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.settings.global_preset.upscale_model = Some("select:1".into());
    app.upscale_selection = UpscaleSelectionOwner::preparing_for_test();
    let pixels = Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::WHITE));
    app.fs_cache.insert(
        0,
        FsCacheEntry::Static {
            preview: None,
            pdf_rerender_failures: Vec::new(),
            pdf_metadata: None,
            tex: ctx.load_texture(
                "selection-source",
                (*pixels).clone(),
                DISPLAY_IMAGE_TEXTURE_OPTIONS,
            ),
            pixels: pixels.clone(),
            source_dims: Some([2, 3]),
            load_seq: 0,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
    assert!(app.ensure_final_composite_texture(&ctx, 0).is_some());
    assert!(!app.current_final_composite_is_complete(0));
    assert_eq!(app.final_ai_job_state(0), FinalAiJobState::Waiting);
    assert!(app.final_ai_pending.is_empty());
    assert!(app.ai_job_queue.is_none());
    let old_key = *app.final_composite_cache.keys().next().unwrap();
    app.upscale_selection
        .publish([Some(slot(3)), None, None, None, None]);
    let params = app.effective_params(0).clone();
    let key = app
        .final_ai_key_for_pixels(app.current_edit_result_key(0), [2, 3], &params)
        .unwrap();
    let selection = crate::ai::upscale_selection::FinalAiSelection {
        params,
        mode: app.settings.ai_feature_mode,
        upscale_limit: app.settings.ai_upscale_limit(),
        manga_upscale_limit: app.settings.manga_upscale_size_limit,
        denoise_limit: app.settings.ai_denoise_limit(),
        snapshot: app.mangajanai_addon.snapshot_source().admitted(),
        upscale: app
            .admit_display_upscale(0, app.effective_params(0))
            .unwrap(),
    };
    let (_, models) =
        crate::ai::final_pipeline::prepare_final_ai(pixels.clone(), false, &selection);
    assert!(models.info.upscale_unselected.is_some());
    app.final_ai_cache.insert(
        key,
        FinalAiEntry {
            sana_input: None,
            info: models.info,
            diagnostic_metadata: None,
            canonical_dims: None,
            source_size: pixels.resolution(),
            pixels,
            used_upscale: false,
        },
    );
    assert!(app.ensure_final_composite_texture(&ctx, 0).is_some());
    let (new_key, entry) = app.exact_complete_final_composite_entry(0).unwrap();
    assert_ne!(new_key, old_key);
    assert!(entry.complete);
    assert_eq!(
        entry.ai_applied.unwrap().info.upscale_unselected,
        Some(crate::ai::upscale_slots::UnselectedReason::NoUpscale)
    );
    assert_eq!(
        app.displayed_final_ai_state(0, crate::ui_fullscreen::FsDisplayStage::Final),
        DisplayedFinalAiState::NotApplied(NotAppliedReason::Unselected(
            crate::ai::upscale_slots::UnselectedReason::NoUpscale,
        ))
    );
}
