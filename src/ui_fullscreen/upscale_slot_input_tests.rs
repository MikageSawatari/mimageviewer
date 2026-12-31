use super::*;

#[test]
fn nomosuni_fullscreen_selection_guidance_above_size_limit() {
    for shortcut in ["U", "AI"] {
        for (mode, downloaded) in [
            (crate::settings::AiFeatureMode::HighQuality, false),
            (crate::settings::AiFeatureMode::HighQuality, true),
            (crate::settings::AiFeatureMode::Light, false),
            (crate::settings::AiFeatureMode::Light, true),
        ] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            app.items = vec![crate::grid_item::GridItem::Image(
                app.tmp.path().join("nomosuni.png"),
            )];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.visible_indices = vec![0];
            app.fullscreen_idx = Some(0);
            app.settings.ai_feature_mode = mode;
            app.settings.ai_upscale_size_limit =
                Some(crate::ai::upscale::AiProcessSizeLimit::square(40));
            let model_root = app.tmp.path().join("unused-models");
            app.install_hq_startup(
                &crate::hq_model_addon::StartupCheck::Available(
                    crate::hq_model_addon::InstalledModels {
                        source: if downloaded {
                            crate::hq_model_addon::Source::Downloaded
                        } else {
                            crate::hq_model_addon::Source::Local
                        },
                        root: model_root,
                    },
                ),
                None,
            );
            // Same size-gate case as 6000 x 4000 / 4096, with a small pixel fixture.
            let pixels =
                std::sync::Arc::new(egui::ColorImage::filled([60, 40], egui::Color32::WHITE));
            app.fs_cache.insert(
                0,
                crate::fs_animation::FsCacheEntry::Static {
                    pdf_metadata: None,
                    preview: None,
                    pdf_rerender_failures: Vec::new(),
                    tex: ctx.load_texture("over-limit", (*pixels).clone(), Default::default()),
                    pixels,
                    source_dims: Some([60, 40]),
                    load_seq: 0,
                    animation: crate::fs_animation::StaticAnimationState::Still,
                },
            );
            app.settings.upscale_select_slots = std::array::from_fn(|index| {
                Some(crate::ai::upscale_slots::UpscaleSelectSlot {
                    name: format!("guidance-{}", index + 1),
                    rule: crate::ai::upscale_slots::UpscaleSelectRule::Size {
                        metric: crate::ai::upscale_slots::SelectionSizeMetric::LongEdge,
                        threshold: u64::MAX,
                        at_least: (index != 4).then(|| "nomosuni_2x".into()),
                        below: Some("realesr_general_v3".into()),
                    },
                })
            });
            app.upscale_selection
                .publish(app.settings.upscale_select_slots.clone());
            // Even the branch not selected by these dimensions must be announced.
            for saved in [
                "nomosuni_2x",
                "select:1",
                "select:2",
                "select:3",
                "select:4",
                "select:5",
            ] {
                let references_extra = saved != "select:5";
                app.feedback_toasts_for_test.clear();
                let label = crate::adjustment::upscale_selection_label(
                    Some(saved),
                    &app.settings.upscale_select_slots,
                );
                app.apply_fullscreen_ai_model_selection(0, Some(saved), &label, shortcut);
                let params = app.effective_params(0).clone();
                assert_eq!(params.upscale_model.as_deref(), Some(saved));
                assert!(
                    app.final_ai_key_for_pixels(app.current_edit_result_key(0), [60, 40], &params)
                        .is_none(),
                    "the size gate must still skip AI requests"
                );
                assert!(!app.hq_setup.dialog_open_for_test());
                let messages: Vec<_> = app
                    .feedback_toasts_for_test
                    .iter()
                    .map(|(message, _)| message.as_str())
                    .collect();
                assert_eq!(
                    messages
                        .iter()
                        .any(|message| message.contains("環境設定の AI から取得できます")),
                    mode == crate::settings::AiFeatureMode::HighQuality
                        && !downloaded
                        && references_extra
                );
                assert_eq!(
                    messages
                        .iter()
                        .any(|message| message.contains("高画質モードで使えます")),
                    mode == crate::settings::AiFeatureMode::Light && references_extra
                );
            }
        }
    }
}

#[test]
fn nomosuni_fullscreen_selection_saves_without_download_and_uses_shared_terminal_note() {
    use crate::ai::upscale_slots::UnselectedReason;
    for (mode, expected) in [
        (
            crate::settings::AiFeatureMode::HighQuality,
            UnselectedReason::NotDownloaded,
        ),
        (
            crate::settings::AiFeatureMode::Light,
            UnselectedReason::ModeRestricted,
        ),
    ] {
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![crate::grid_item::GridItem::Image(
            app.tmp.path().join("nomosuni.png"),
        )];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.fullscreen_idx = Some(0);
        app.settings.ai_feature_mode = mode;
        app.hq_setup.set_admitted_for_test(true); // Legacy four only.
        app.apply_fullscreen_ai_model_selection(
            0,
            Some("nomosuni_2x"),
            crate::ai::ModelKind::UpscaleNomosUni2x.display_label(),
            "U",
        );
        let params = app.effective_params(0).clone();
        assert_eq!(params.upscale_model.as_deref(), Some("nomosuni_2x"));
        assert!(!app.hq_setup.dialog_open_for_test());
        if mode == crate::settings::AiFeatureMode::Light {
            assert!(
                app.feedback_toasts_for_test
                    .iter()
                    .any(|(message, _)| message.contains("高画質モードで使えます"))
            );
        }
        let upscale = app
            .upscale_selection
            .capture()
            .try_admit(params.upscale_request(), None)
            .unwrap();
        let selection = crate::ai::upscale_selection::FinalAiSelection {
            params,
            mode,
            upscale_limit: app.settings.ai_upscale_limit(),
            manga_upscale_limit: app.settings.manga_upscale_size_limit,
            denoise_limit: app.settings.ai_denoise_limit(),
            snapshot: app.mangajanai_addon.snapshot_source().admitted(),
            upscale,
        };
        let (_, selected) = crate::ai::final_pipeline::prepare_final_ai(
            std::sync::Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::WHITE)),
            false,
            &selection,
        );
        assert_eq!(selected.upscale, None);
        assert_eq!(selected.info.upscale_unselected, Some(expected));
        if expected == UnselectedReason::NotDownloaded {
            assert!(
                selected
                    .info
                    .note()
                    .unwrap()
                    .contains("環境設定の AI から取得できます")
            );
        }
        assert!(!app.hq_setup.dialog_open_for_test());
    }
}

#[test]
fn upscale_slot_u_selection_handler_keeps_scope_and_rejects_empty_slots() {
    use crate::ai::upscale_slots::{SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot};
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![crate::grid_item::GridItem::Image(
        app.tmp.path().join("selection.png"),
    )];
    app.thumbnails = vec![ThumbnailState::Pending];
    app.visible_indices = vec![0];
    app.fullscreen_idx = Some(0);
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::Light;
    app.settings.upscale_select_slots[0] = Some(UpscaleSelectSlot {
        name: "写真".into(),
        rule: UpscaleSelectRule::Size {
            metric: SelectionSizeMetric::LongEdge,
            threshold: 2048,
            at_least: Some("nmkd_siax_4x".into()),
            below: None,
        },
    });
    let menu = crate::adjustment::upscale_menu_items_for_selection(
        app.settings.ai_feature_mode,
        &app.settings.upscale_select_slots,
    );
    let (label, key) = &menu[2];
    assert_eq!(*key, Some("select:1"));
    app.apply_fullscreen_ai_model_selection(0, *key, label, "U");
    assert_eq!(
        app.effective_params(0).upscale_model.as_deref(),
        Some("select:1")
    );
    app.apply_fullscreen_ai_model_selection(0, Some("select:2"), "空の枠", "U");
    assert_eq!(
        app.effective_params(0).upscale_model.as_deref(),
        Some("select:1")
    );
    // Reverse cycling uses the same ordered table, including the filled slot.
    let current = menu
        .iter()
        .position(|(_, value)| *value == Some("select:1"))
        .unwrap();
    let previous = (current + menu.len() - 1) % menu.len();
    assert_eq!(menu[previous].1, Some("auto"));
}
