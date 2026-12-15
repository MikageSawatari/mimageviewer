use super::*;
use crate::ai::final_pipeline::{prepare_final_ai, select_final_ai_models};
use crate::ai::model_catalog::UpscaleModelRef;
use crate::ai::upscale::AiProcessSizeLimit;

fn is_mangajanai_model(model: UpscaleModelRef) -> bool {
    matches!(model, UpscaleModelRef::Builtin(kind) if kind.is_mangajanai())
}

#[test]
fn nomosuni_final_selection_returns_not_downloaded_or_mode_restricted_without_substitution() {
    let owner = super::super::upscale_slots::UpscaleSelectionOwner::default();
    for (downloaded, mode, expected) in [
        (
            false,
            AiFeatureMode::HighQuality,
            Err(super::super::upscale_slots::UnselectedReason::NotDownloaded),
        ),
        (
            false,
            AiFeatureMode::Light,
            Err(super::super::upscale_slots::UnselectedReason::ModeRestricted),
        ),
        (
            true,
            AiFeatureMode::HighQuality,
            Ok(ModelKind::UpscaleNomosUni2x.into()),
        ),
    ] {
        owner.publish_downloaded_pack(downloaded);
        let mut choice = selection(
            None,
            mode,
            Snapshot {
                generation: 1,
                state: InstallationState::Missing,
            },
        );
        choice.params.upscale_model = Some("nomosuni_2x".into());
        choice.upscale = owner
            .capture()
            .try_admit(choice.params.upscale_request(), None)
            .unwrap();
        let (_, result) = prepare_final_ai(
            Arc::new(egui::ColorImage::filled([2, 3], egui::Color32::WHITE)),
            false,
            &choice,
        );
        match expected {
            Ok(kind) => {
                assert_eq!(result.upscale, Some(kind));
                assert_eq!(result.info.upscale_unselected, None);
            }
            Err(reason) => {
                assert_eq!(result.upscale, None);
                assert_eq!(result.info.upscale_unselected, Some(reason));
            }
        }
    }
}

fn selection(value: Option<&str>, mode: AiFeatureMode, snapshot: Snapshot) -> FinalAiSelection {
    FinalAiSelection {
        upscale: super::super::upscale_slots::AdmittedUpscaleSelection::builtin(
            UpscaleRequest::None,
        ),
        params: AdjustParams {
            manga_upscale: value.map(str::to_owned),
            ..Default::default()
        },
        mode,
        upscale_limit: AiProcessSizeLimit::square(4096),
        manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit {
            long_edge_px: 4096,
            short_edge_px: 2048,
        },
        denoise_limit: AiProcessSizeLimit::square(4096),
        snapshot: Arc::new(snapshot).into(),
    }
}
/// Non-collinear hues prevent a tinted monochrome axis from fitting the fixture.
fn multihue_image(height: usize, alpha: u8) -> egui::ColorImage {
    let palette = [
        [255, 0, 0],
        [0, 255, 0],
        [0, 0, 255],
        [255, 255, 255],
        [0, 0, 0],
    ];
    let image = egui::ColorImage::new(
        [2, height],
        (0..2 * height)
            .map(|index| {
                let [r, g, b] = palette[index % palette.len()];
                egui::Color32::from_rgba_unmultiplied(r, g, b, alpha)
            })
            .collect(),
    );
    assert!(!crate::colorize::is_near_monochrome(&image, 12));
    image
}
fn missing() -> Snapshot {
    Snapshot {
        generation: 0,
        state: InstallationState::Missing,
    }
}

#[test]
fn upscale_request_decodes_released_literal_strings_without_rewriting_saved_values() {
    use ModelKind::*;
    // Include legacy aliases and inference-only kinds: decoding has historically
    // accepted them, while effective admission rejects non-menu models.
    let models = [
        ("realesrgan_x4plus", UpscaleRealEsrganX4Plus),
        ("realesrgan_anime6b", UpscaleRealEsrganAnime6B),
        ("realesr_general_v3", UpscaleRealEsrGeneralV3),
        ("realcugan_4x", UpscaleRealCugan4x),
        ("nmkd_siax_4x", UpscaleNmkdSiax4x),
        ("denoise_realplksr", DenoiseRealplksr),
        ("inpaint_migan", InpaintMiGan),
        ("inpaint_lama", InpaintMiGan),
        ("subject_matte", SubjectMatte),
        ("subject_u2netp", SubjectMatte),
        ("depth_da3_mono_large", DepthDa3MonoLarge),
        ("mangajanai_2x_1200p", UpscaleMangaJaNai2x1200p),
        ("mangajanai_2x_1300p", UpscaleMangaJaNai2x1300p),
        ("mangajanai_2x_1400p", UpscaleMangaJaNai2x1400p),
        ("mangajanai_2x_1500p", UpscaleMangaJaNai2x1500p),
        ("mangajanai_2x_1600p", UpscaleMangaJaNai2x1600p),
        ("mangajanai_2x_1920p", UpscaleMangaJaNai2x1920p),
        ("mangajanai_2x_2048p", UpscaleMangaJaNai2x2048p),
        ("mangajanai_4x_1200p", UpscaleMangaJaNai4x1200p),
        ("mangajanai_4x_1300p", UpscaleMangaJaNai4x1300p),
        ("mangajanai_4x_1400p", UpscaleMangaJaNai4x1400p),
        ("mangajanai_4x_1500p", UpscaleMangaJaNai4x1500p),
        ("mangajanai_4x_1600p", UpscaleMangaJaNai4x1600p),
        ("mangajanai_4x_1920p", UpscaleMangaJaNai4x1920p),
        ("mangajanai_4x_2048p", UpscaleMangaJaNai4x2048p),
    ];
    let mut cases = vec![
        (None, UpscaleRequest::None),
        (Some("auto"), UpscaleRequest::Auto),
    ];
    cases.extend(
        models
            .into_iter()
            .map(|(saved, kind)| (Some(saved), UpscaleRequest::Model(kind.into()))),
    );
    for saved in [
        "",
        "waifu2x_cunet",
        "AUTO",
        "none",
        "select:6",
        "user:future-model",
        "unknown",
    ] {
        cases.push((Some(saved), UpscaleRequest::Unknown(saved.to_owned())));
    }
    for (saved, expected) in cases {
        let params: AdjustParams =
            serde_json::from_value(serde_json::json!({ "upscale_model": saved })).unwrap();
        let before = serde_json::to_vec(params.output_cache_params().as_ref()).unwrap();
        assert_eq!(params.upscale_request(), expected, "{saved:?}");
        assert_eq!(params.upscale_model.as_deref(), saved);
        assert_eq!(
            serde_json::to_value(&params).unwrap()["upscale_model"],
            serde_json::json!(saved)
        );
        assert_eq!(
            serde_json::to_vec(params.output_cache_params().as_ref()).unwrap(),
            before,
            "request decoding must not normalize saved aliases or cache bytes"
        );
    }
}

#[test]
fn upscale_request_admission_keeps_released_mode_overlay_and_size_key_semantics() {
    use ModelKind::*;
    let cases = [
        (None, None, false, false),
        (Some("auto"), None, true, true),
        (
            Some("realesrgan_x4plus"),
            Some(UpscaleRealEsrganX4Plus),
            false,
            true,
        ),
        (
            Some("realesrgan_anime6b"),
            Some(UpscaleRealEsrganAnime6B),
            false,
            true,
        ),
        (
            Some("realesr_general_v3"),
            Some(UpscaleRealEsrGeneralV3),
            true,
            true,
        ),
        (Some("realcugan_4x"), Some(UpscaleRealCugan4x), true, true),
        (Some("nmkd_siax_4x"), Some(UpscaleNmkdSiax4x), false, true),
        (
            Some("denoise_realplksr"),
            Some(DenoiseRealplksr),
            false,
            false,
        ),
        (Some("inpaint_lama"), Some(InpaintMiGan), false, false),
        (Some("subject_u2netp"), Some(SubjectMatte), false, false),
        (
            Some("mangajanai_2x_1200p"),
            Some(UpscaleMangaJaNai2x1200p),
            false,
            false,
        ),
        (Some("waifu2x_cunet"), None, false, false),
        (Some("select:6"), None, false, false),
        (Some("user:future-model"), None, false, false),
    ];
    let normal = AiProcessSizeLimit::square(2048);
    let manga = AiProcessSizeLimit::square(4096);
    for (saved, kind, light, high_quality) in cases {
        for mode in [
            AiFeatureMode::Disabled,
            AiFeatureMode::Light,
            AiFeatureMode::HighQuality,
        ] {
            let base_requested = match mode {
                AiFeatureMode::Disabled => false,
                AiFeatureMode::Light => light,
                AiFeatureMode::HighQuality => high_quality,
            };
            for overlay in [None, Some("all:2x"), Some("unknown")] {
                let params = AdjustParams {
                    upscale_model: saved.map(str::to_owned),
                    manga_upscale: overlay.map(str::to_owned),
                    ..Default::default()
                };
                let effective =
                    crate::ai::final_pipeline::effective_base_upscale_request(mode, &params);
                assert_eq!(
                    effective.is_requested(),
                    base_requested,
                    "{saved:?} {mode:?}"
                );
                assert_eq!(effective.model_kind(), kind.filter(|_| base_requested));
                let overlay_requested =
                    overlay == Some("all:2x") && mode != AiFeatureMode::Disabled;
                let candidate = base_requested || overlay_requested;
                assert_eq!(upscale_candidate(mode, &params), candidate);
                let limits = relevant_size_limits(
                    mode,
                    &params,
                    normal,
                    manga,
                    normal,
                    &Snapshot::installed_for_test(1),
                );
                assert_eq!(limits.upscale, candidate.then_some((2048, 2048)));
                assert_eq!(
                    limits.manga_upscale,
                    (overlay_requested && mode == AiFeatureMode::HighQuality)
                        .then_some((4096, 4096))
                );
                assert_eq!(limits.denoise, None);
            }
        }
    }
}

#[test]
fn upscale_request_worker_resolution_preserves_auto_models_and_unknown_noops() {
    use super::super::ImageCategory;
    use ModelKind::*;
    let image = egui::ColorImage::filled([4, 6], egui::Color32::GRAY);
    for mode in [AiFeatureMode::Light, AiFeatureMode::HighQuality] {
        for (category, high_quality_kind, light_kind) in [
            (
                ImageCategory::Illustration,
                UpscaleRealEsrganAnime6B,
                UpscaleRealEsrGeneralV3,
            ),
            (ImageCategory::Comic, UpscaleRealCugan4x, UpscaleRealCugan4x),
            (
                ImageCategory::ThreeD,
                UpscaleRealEsrganX4Plus,
                UpscaleRealEsrGeneralV3,
            ),
            (
                ImageCategory::RealLife,
                UpscaleRealEsrganX4Plus,
                UpscaleRealEsrGeneralV3,
            ),
        ] {
            for saved in [None, Some("auto"), Some("unknown"), Some("select:6")] {
                let mut choice = selection(None, mode, missing());
                choice.params.upscale_model = saved.map(str::to_owned);
                choice.upscale = super::super::upscale_slots::AdmittedUpscaleSelection::builtin(
                    choice.params.upscale_request(),
                );
                let actual = resolve_upscale(&image, &choice, Some(category));
                let expected = (saved == Some("auto")).then_some(if mode == AiFeatureMode::Light {
                    light_kind
                } else {
                    high_quality_kind
                });
                assert_eq!(actual.upscale_model, expected.map(Into::into));
                assert_eq!(actual.upscale_size_limited, false);
                assert_eq!(actual.manga_unavailable, None);
            }
        }
    }
}

#[test]
fn mangajanai_height_and_scale_boundaries_use_the_whole_input_canvas() {
    for (height, band, x2) in [
        (1, 0, false),
        (1079, 0, false),
        (1080, 0, true),
        (1200, 0, true),
        (1250, 0, true),
        (1251, 1, true),
        (1350, 1, true),
        (1351, 2, true),
        (1450, 2, true),
        (1451, 3, true),
        (1550, 3, true),
        (1551, 4, true),
        (1760, 4, true),
        (1761, 5, true),
        (1984, 5, true),
        (1985, 6, true),
        (3000, 6, true),
    ] {
        for (scale, offset) in [("auto", if x2 { 0 } else { 7 }), ("2x", 0), ("4x", 7)] {
            let choice = selection(
                Some(&format!("all:{scale}")),
                AiFeatureMode::HighQuality,
                Snapshot::installed_for_test(1),
            );
            let image = egui::ColorImage::filled([2, height], egui::Color32::WHITE);
            assert_eq!(
                resolve_upscale(&image, &choice, None).upscale_model,
                Some(crate::mangajanai_addon::MODELS[band + offset].kind.into()),
                "height={height} scale={scale}"
            );
        }
    }
}

#[test]
fn mangajanai_admission_and_resolution_matrix() {
    let base = ModelKind::UpscaleRealCugan4x;
    for value in [None, Some("mono:auto"), Some("all:4x")] {
        for mono in [false, true] {
            for state in [
                InstallationState::Checking,
                Snapshot::installed_for_test(1).state,
                InstallationState::Missing,
                InstallationState::RemovalPending,
            ] {
                for mode in [
                    AiFeatureMode::Disabled,
                    AiFeatureMode::Light,
                    AiFeatureMode::HighQuality,
                ] {
                    let mut choice = selection(
                        value,
                        mode,
                        Snapshot {
                            generation: 1,
                            state: state.clone(),
                        },
                    );
                    choice.params.upscale_model = Some(base.as_str().to_owned());
                    choice.upscale = super::super::upscale_slots::AdmittedUpscaleSelection::builtin(
                        choice.params.upscale_request(),
                    );
                    let preparing = value.is_some()
                        && mode == AiFeatureMode::HighQuality
                        && matches!(state, InstallationState::Checking);
                    assert_eq!(choice.preparing(), preparing);
                    assert_eq!(
                        upscale_candidate(mode, &choice.params),
                        mode != AiFeatureMode::Disabled
                    );
                    if preparing {
                        continue;
                    }
                    let image = if mono {
                        egui::ColorImage::filled([2, 1500], egui::Color32::GRAY)
                    } else {
                        multihue_image(1500, 255)
                    };
                    let actual =
                        resolve_upscale(&image, &choice, Some(super::super::ImageCategory::Comic));
                    if mode == AiFeatureMode::Disabled {
                        assert_eq!(actual, AiResultInfo::default());
                        continue;
                    }
                    let applies = value == Some("all:4x") || value == Some("mono:auto") && mono;
                    let manga = applies
                        && mode == AiFeatureMode::HighQuality
                        && matches!(state, InstallationState::Installed(_));
                    assert_eq!(actual.upscale_model.is_some_and(is_mangajanai_model), manga);
                    assert_eq!(actual.manga_unavailable.is_some(), applies && !manga);
                    if !manga {
                        assert_eq!(actual.upscale_model, Some(base.into()));
                    }
                }
            }
        }
    }
}

#[test]
fn mangajanai_two_phase_resolution_uses_adjusted_pixels_before_denoise_and_background() {
    let raw = Arc::new(multihue_image(1761, 128));
    let mut choice = selection(
        Some("mono:auto"),
        AiFeatureMode::HighQuality,
        Snapshot::installed_for_test(1),
    );
    choice.params.denoise_model = Some(ModelKind::DenoiseRealplksr.as_str().into());
    let (uncolored, no_upscale) = prepare_final_ai(raw.clone(), true, &choice);
    assert_eq!(no_upscale.upscale, None);
    assert!(no_upscale.denoise.is_some());
    let rgba = crate::ai::final_pipeline::final_ai_input(&uncolored, false, [255; 3]).to_rgba8();
    assert_eq!(rgba.get_pixel(0, 0)[3], 128);
    choice.params.saturation = -100.0;
    let (gray, models) = prepare_final_ai(raw, true, &choice);
    assert!(crate::colorize::is_near_monochrome(&gray, 12));
    assert_eq!(
        models.upscale,
        Some(ModelKind::UpscaleMangaJaNai2x1920p.into())
    );
    assert_eq!(gray.resolution(), [2, 1761]);
    let composited = crate::ai::final_pipeline::final_ai_input(&gray, true, [255; 3]).to_rgba8();
    assert_eq!(composited.get_pixel(0, 0)[3], 255);
    let selected = select_final_ai_models(
        &gray,
        &choice.params,
        choice.mode,
        choice.upscale_limit,
        choice.manga_upscale_limit,
        choice.denoise_limit,
        None,
        choice.snapshot.clone(),
        choice.upscale.clone(),
    )
    .unwrap();
    assert_eq!(selected.info, models.info);
}

#[test]
fn mangajanai_user_tolerance_controls_resolution_independently_of_colorize() {
    let mut choice = selection(
        Some("mono:2x"),
        AiFeatureMode::HighQuality,
        Snapshot::installed_for_test(1),
    );
    // Colorize's tinted-paper ramp with a faint alternating scan tint.
    // A perfectly straight color axis would pass even at tolerance 1.
    let mut image = egui::ColorImage::filled([64, 64], egui::Color32::BLACK);
    for y in 0..64 {
        for x in 0..64 {
            let v = ((x + y) * 2) as u8;
            image.pixels_mut()[y * 64 + x] = egui::Color32::from_rgb(
                v.saturating_add((x % 2) as u8 * 4),
                v.saturating_add(18),
                v.saturating_add(28),
            );
        }
    }
    for (tolerance, expected) in [(1, false), (12, true), (64, true)] {
        choice.params.manga_mono_tolerance = tolerance;
        for colorize_tolerance in [1, 12, 64] {
            choice.params.colorize.mono_tolerance = colorize_tolerance;
            assert_eq!(
                resolve_upscale(&image, &choice, None)
                    .upscale_model
                    .is_some_and(is_mangajanai_model),
                expected,
                "manga={tolerance} colorize={colorize_tolerance}",
            );
        }
    }
}

#[test]
fn mangajanai_unavailable_noop_carries_note_and_does_not_need_a_runtime_model() {
    let choice = selection(Some("all:auto"), AiFeatureMode::HighQuality, missing());
    let pixels = Arc::new(egui::ColorImage::filled(
        [2, 3],
        egui::Color32::from_rgba_unmultiplied(10, 20, 30, 128),
    ));
    let (source, models) = prepare_final_ai(pixels.clone(), true, &choice);
    let output = crate::ai::final_pipeline::execute_selected_final_ai(
        &crate::ai::runtime::AiRuntime::empty_for_test(),
        &crate::ai::model_manager::ModelManager::new(),
        crate::ai::final_pipeline::FinalAiExecutionRequest {
            source,
            denoise_kind: models.denoise,
            upscale_kind: models.upscale,
            background_mode: 1,
            manga_levels_strength: choice.params.manga_levels_strength,
            upscale_snapshot: choice.upscale.snapshot.clone(),
            snapshot: choice.snapshot,
            info: models.info,
        },
        &Arc::new(std::sync::atomic::AtomicBool::new(false)),
        &crate::ai::final_pipeline::NoFinalAiProgress,
    )
    .unwrap_or_else(|_| panic!("normal no-upscale result"));
    assert_eq!(output.image, *pixels);
    assert!(!output.used_upscale);
    assert_eq!(
        output.info.note().as_deref(),
        Some("MangaJaNai が使えないため、拡大していません")
    );
    let with_base = AiResultInfo {
        upscale_model: Some(ModelKind::UpscaleRealCugan4x.into()),
        ..output.info
    };
    assert!(
        with_base
            .note()
            .unwrap()
            .contains(ModelKind::UpscaleRealCugan4x.display_label())
    );
}

#[test]
fn mangajanai_snapshot_keeps_the_verified_path_after_removal_and_size_gates_do_not_resize() {
    let snapshot = Arc::new(Snapshot::installed_for_test(5));
    let choice = selection(
        Some("all:2x"),
        AiFeatureMode::HighQuality,
        (*snapshot).clone(),
    );
    let image = egui::ColorImage::filled([2, 1761], egui::Color32::WHITE);
    let kind = resolve_upscale(&image, &choice, None)
        .upscale_model
        .unwrap();
    let manager = crate::ai::model_manager::ModelManager::new();
    let path = crate::ai::final_pipeline::upscale_model_path_for_request(
        &manager,
        kind,
        &snapshot,
        choice.upscale.snapshot.as_deref(),
    )
    .unwrap();
    let removed = Snapshot {
        generation: 6,
        state: InstallationState::RemovalPending,
    };
    assert_eq!(
        crate::ai::final_pipeline::upscale_model_path_for_request(
            &manager,
            kind,
            &snapshot,
            choice.upscale.snapshot.as_deref(),
        ),
        Some(path)
    );
    assert!(
        crate::ai::final_pipeline::upscale_model_path_for_request(
            &manager,
            kind,
            &removed,
            choice.upscale.snapshot.as_deref(),
        )
        .is_none()
    );
    let mut limited = choice;
    limited.upscale_limit = AiProcessSizeLimit::square(1024);
    limited.manga_upscale_limit = AiProcessSizeLimit::square(1024);
    let (source, models) = prepare_final_ai(Arc::new(image), true, &limited);
    assert_eq!(source.resolution(), [2, 1761]);
    assert!(models.upscale.is_none());
    assert!(models.info.note().is_none());
}

#[test]
fn mangajanai_overlay_admission_and_note_counts_are_explicit() {
    let value = MangaOverlay::parse("all:4x");
    let installed = Snapshot::installed_for_test(1);
    assert_eq!(
        admit_overlay(value, AiFeatureMode::HighQuality, &installed),
        OverlayAdmission::Allowed
    );
    assert_eq!(
        admit_overlay(value, AiFeatureMode::HighQuality, &missing()),
        OverlayAdmission::DownloadNeeded
    );
    assert_eq!(
        admit_overlay(value, AiFeatureMode::Light, &installed),
        OverlayAdmission::ModeRestricted
    );
    assert_eq!(
        admit_overlay(
            value,
            AiFeatureMode::HighQuality,
            &Snapshot {
                generation: 0,
                state: InstallationState::Checking
            }
        ),
        OverlayAdmission::Preparing
    );
    let mut counts = AiNoteCounts::default();
    counts.add(AiResultInfo::default());
    assert!(counts.suffix().is_empty());
    counts.add(AiResultInfo {
        ai_colorize_skipped: false,
        upscale_size_limited: false,
        upscale_model: Some(ModelKind::UpscaleRealCugan4x.into()),
        manga_unavailable: Some(MangaUnavailable::NotInstalled),
        ..Default::default()
    });
    counts.add(AiResultInfo {
        ai_colorize_skipped: false,
        upscale_size_limited: false,
        upscale_model: None,
        manga_unavailable: Some(MangaUnavailable::RemovalPending),
        ..Default::default()
    });
    assert_eq!(counts.base_upscale, 1);
    assert_eq!(counts.no_upscale, 1);
    assert!(
        counts
            .suffix()
            .contains("通常のモデルで拡大 1 件 / 拡大なし 1 件")
    );
}

#[test]
fn manga_size_limit_admission_matrix_and_strict_boundaries() {
    let usual = AiProcessSizeLimit::square(2048);
    let manga = AiProcessSizeLimit {
        long_edge_px: 4096,
        short_edge_px: 2048,
    };
    for overlay in [None, Some("mono:auto"), Some("all:2x"), Some("unknown")] {
        for state in [
            InstallationState::Checking,
            Snapshot::installed_for_test(1).state,
            InstallationState::Missing,
            InstallationState::RemovalPending,
        ] {
            for mode in [
                AiFeatureMode::Disabled,
                AiFeatureMode::Light,
                AiFeatureMode::HighQuality,
            ] {
                let snapshot = Snapshot {
                    generation: 1,
                    state: state.clone(),
                };
                let choice = selection(overlay, mode, snapshot.clone());
                let wide = choice.params.manga_overlay().is_some()
                    && mode == AiFeatureMode::HighQuality
                    && matches!(
                        state,
                        InstallationState::Checking | InstallationState::Installed(_)
                    );
                let limits = admission_size_limits(
                    usual,
                    manga,
                    usual,
                    choice.params.manga_overlay(),
                    mode,
                    &snapshot,
                );
                assert_eq!(limits.upscale, if wide { manga } else { usual });
                assert_eq!(limits.denoise, usual);
                for (w, h, fits_wide, fits_usual) in [
                    (2, 2047, true, true),
                    (2, 2048, true, false),
                    (2047, 4095, true, false),
                    (2048, 4095, false, false),
                    (2047, 4096, false, false),
                ] {
                    assert_eq!(
                        super::super::upscale::should_process_rect(w, h, limits.upscale),
                        if wide { fits_wide } else { fits_usual }
                    );
                }
            }
        }
    }
    // Per-axis union preserves a larger ordinary limit, even with crossed axes.
    assert_eq!(
        admission_size_limits(
            AiProcessSizeLimit {
                long_edge_px: 8192,
                short_edge_px: 1024
            },
            manga,
            usual,
            MangaOverlay::parse("all:2x"),
            AiFeatureMode::HighQuality,
            &Snapshot::installed_for_test(1)
        )
        .upscale,
        AiProcessSizeLimit {
            long_edge_px: 8192,
            short_edge_px: 2048
        }
    );
}

#[test]
fn manga_size_limit_worker_uses_actual_scope_and_retains_rejection_reason() {
    for scope in ["mono:2x", "all:2x"] {
        for color in [false, true] {
            for height in [2047, 2048, 4095, 4096] {
                let mut choice = selection(
                    Some(scope),
                    AiFeatureMode::HighQuality,
                    Snapshot::installed_for_test(1),
                );
                choice.upscale_limit = AiProcessSizeLimit::square(2048);
                choice.params.upscale_model = Some(ModelKind::UpscaleRealCugan4x.as_str().into());
                choice.upscale = super::super::upscale_slots::AdmittedUpscaleSelection::builtin(
                    choice.params.upscale_request(),
                );
                let image = if color {
                    multihue_image(height, 255)
                } else {
                    egui::ColorImage::filled([2, height], egui::Color32::GRAY)
                };
                let (_, models) = prepare_final_ai(Arc::new(image), false, &choice);
                let manga = scope == "all:2x" || !color;
                let fits = height < if manga { 4096 } else { 2048 };
                assert_eq!(
                    models.upscale.is_some(),
                    fits,
                    "{scope} color={color} height={height}"
                );
                assert_eq!(
                    models.upscale.is_some_and(is_mangajanai_model),
                    manga && fits
                );
                assert_eq!(models.info.upscale_size_limited, !fits);
                if fits && manga {
                    assert_eq!(
                        models.upscale,
                        Some(ModelKind::UpscaleMangaJaNai2x2048p.into())
                    );
                }
            }
        }
    }
}

#[test]
fn manga_size_limit_relevant_keys_ignore_unrelated_or_enclosed_changes() {
    let usual = AiProcessSizeLimit::square(2048);
    let manga = AiProcessSizeLimit {
        long_edge_px: 4096,
        short_edge_px: 2048,
    };
    let installed = Snapshot::installed_for_test(1);
    for overlay in [None, Some("unknown"), Some("all:2x"), Some("mono:auto")] {
        for mode in [
            AiFeatureMode::Disabled,
            AiFeatureMode::Light,
            AiFeatureMode::HighQuality,
        ] {
            let params = selection(overlay, mode, installed.clone()).params;
            let key = |normal, manga, denoise| {
                relevant_size_limits(mode, &params, normal, manga, denoise, &installed)
            };
            let before = key(usual, manga, usual);
            assert_eq!(
                before == key(usual, AiProcessSizeLimit::square(8192), usual),
                mode != AiFeatureMode::HighQuality || params.manga_overlay().is_none()
            );
            assert_eq!(before, key(usual, manga, AiProcessSizeLimit::square(8192)));
            assert_eq!(
                key(AiProcessSizeLimit::square(8192), manga, usual),
                key(
                    AiProcessSizeLimit::square(8192),
                    AiProcessSizeLimit::square(4096),
                    usual
                )
            );
        }
    }
}
