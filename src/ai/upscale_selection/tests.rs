use super::*;
use crate::ai::final_pipeline::{prepare_final_ai, select_final_ai_models};
use crate::ai::upscale::AiProcessSizeLimit;

fn selection(value: Option<&str>, mode: AiFeatureMode, snapshot: Snapshot) -> FinalAiSelection {
    FinalAiSelection {
        params: AdjustParams {
            manga_upscale: value.map(str::to_owned),
            ..Default::default()
        },
        mode,
        upscale_limit: AiProcessSizeLimit::square(4096),
        denoise_limit: AiProcessSizeLimit::square(4096),
        snapshot: Arc::new(snapshot).into(),
    }
}
/// Two hues side by side. A single solid colour lies on one colour axis, which
/// `colorize::is_near_monochrome` accepts as monochrome (tinted paper), so a
/// colour page fixture needs at least two hues.
fn two_hue_image(height: usize, alpha: u8) -> egui::ColorImage {
    let mut image = egui::ColorImage::filled(
        [2, height],
        egui::Color32::from_rgba_unmultiplied(255, 0, 0, alpha),
    );
    for y in 0..height {
        image.pixels[y * 2 + 1] = egui::Color32::from_rgba_unmultiplied(0, 0, 255, alpha);
    }
    image
}
fn missing() -> Snapshot {
    Snapshot {
        generation: 0,
        state: InstallationState::Missing,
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
                Some(crate::mangajanai_addon::MODELS[band + offset].kind),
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
                    let preparing = value.is_some()
                        && mode != AiFeatureMode::Disabled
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
                        two_hue_image(1500, 255)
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
                    assert_eq!(
                        actual.upscale_model.is_some_and(ModelKind::is_mangajanai),
                        manga
                    );
                    assert_eq!(actual.manga_unavailable.is_some(), applies && !manga);
                    if !manga {
                        assert_eq!(actual.upscale_model, Some(base));
                    }
                }
            }
        }
    }
}

#[test]
fn mangajanai_two_phase_resolution_uses_adjusted_pixels_before_denoise_and_background() {
    let raw = Arc::new(two_hue_image(1761, 128));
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
    assert_eq!(models.upscale, Some(ModelKind::UpscaleMangaJaNai2x1920p));
    assert_eq!(gray.size, [2, 1761]);
    let composited = crate::ai::final_pipeline::final_ai_input(&gray, true, [255; 3]).to_rgba8();
    assert_eq!(composited.get_pixel(0, 0)[3], 255);
    let selected = select_final_ai_models(
        &gray,
        &choice.params,
        choice.mode,
        choice.upscale_limit,
        choice.denoise_limit,
        None,
        choice.snapshot.clone(),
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
            image.pixels[y * 64 + x] = egui::Color32::from_rgb(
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
                    .is_some_and(ModelKind::is_mangajanai),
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
        upscale_model: Some(ModelKind::UpscaleRealCugan4x),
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
    let path =
        crate::ai::final_pipeline::model_path_for_request(&manager, kind, &snapshot).unwrap();
    let removed = Snapshot {
        generation: 6,
        state: InstallationState::RemovalPending,
    };
    assert_eq!(
        crate::ai::final_pipeline::model_path_for_request(&manager, kind, &snapshot),
        Some(path)
    );
    assert!(crate::ai::final_pipeline::model_path_for_request(&manager, kind, &removed).is_none());
    let mut limited = choice;
    limited.upscale_limit = AiProcessSizeLimit::square(1024);
    let (source, models) = prepare_final_ai(Arc::new(image), true, &limited);
    assert_eq!(source.size, [2, 1761]);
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
        upscale_model: Some(ModelKind::UpscaleRealCugan4x),
        manga_unavailable: Some(MangaUnavailable::NotInstalled),
    });
    counts.add(AiResultInfo {
        upscale_model: None,
        manga_unavailable: Some(MangaUnavailable::RemovalPending),
    });
    assert_eq!(counts.base_upscale, 1);
    assert_eq!(counts.no_upscale, 1);
    assert!(
        counts
            .suffix()
            .contains("通常のモデルで拡大 1 件 / 拡大なし 1 件")
    );
}
