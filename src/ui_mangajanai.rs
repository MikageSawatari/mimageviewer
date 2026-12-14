//! Manga overlay widgets. Only immutable, already-published values enter drawing.
use crate::ai::upscale_selection::{
    AiResultInfo, MangaOverlay, MangaScale, MangaScope, UpscaleRequest,
};
use crate::settings::AiFeatureMode;
use eframe::egui;

/// Pending names describe the selection, before the worker classifies the pixels.
pub(crate) fn pending_upscale_label(
    overlay: Option<MangaOverlay>,
    mode: AiFeatureMode,
    installation: &crate::mangajanai_addon::InstallationState,
    base_label: Option<String>,
) -> Option<String> {
    let Some(overlay) = overlay else {
        return base_label;
    };
    if mode != AiFeatureMode::HighQuality
        || !matches!(
            installation,
            crate::mangajanai_addon::InstallationState::Installed(_)
        )
    {
        return base_label;
    }
    Some(match (overlay.scope, base_label) {
        (MangaScope::Mono, Some(base)) => format!("MangaJaNai / {base}"),
        _ => "MangaJaNai".to_owned(),
    })
}

pub fn draw_base_models(
    ui: &mut egui::Ui,
    params: &mut crate::adjustment::AdjustParams,
    mode: AiFeatureMode,
    slots: &crate::ai::upscale_slots::UpscaleSelectSlots,
) -> bool {
    draw_base_models_with_users(ui, params, mode, slots, &[])
}

pub fn draw_base_models_with_users(
    ui: &mut egui::Ui,
    params: &mut crate::adjustment::AdjustParams,
    mode: AiFeatureMode,
    slots: &crate::ai::upscale_slots::UpscaleSelectSlots,
    users: &[(String, String, bool)],
) -> bool {
    let mut changed = false;
    let blocked = match params.upscale_request() {
        UpscaleRequest::None | UpscaleRequest::Unknown(_) => false,
        UpscaleRequest::Auto | UpscaleRequest::SelectSlot(_) => mode == AiFeatureMode::Disabled,
        UpscaleRequest::Model(kind) => !kind.allows_upscale(mode),
    };
    if blocked {
        ui.label(
            egui::RichText::new(format!(
                "（現在の選択「{}」は {} モードでは実行されません）",
                crate::adjustment::upscale_selection_label_with_users(
                    params.upscale_model.as_deref(),
                    slots,
                    users
                ),
                mode.label()
            ))
            .size(11.0)
            .weak()
            .italics(),
        );
    }
    for (label, value) in crate::adjustment::upscale_menu_items_with_users(mode, slots, users) {
        let value = value.as_deref();
        let guidance = crate::adjustment::upscale_model_mode_guidance(mode, value);
        let response = ui.radio(
            params.upscale_model.as_deref() == value,
            egui::RichText::new(label).color(if guidance.is_some() {
                ui.visuals().weak_text_color()
            } else {
                ui.visuals().text_color()
            }),
        );
        let response = if let Some(kind) = value.and_then(crate::ai::ModelKind::from_str) {
            crate::ai::model_footprint::tooltip(
                response,
                crate::ai::model_footprint::model_tooltip(kind),
            )
        } else if value.is_some_and(|key| key.starts_with("user:")) {
            crate::ai::model_footprint::tooltip(
                response,
                crate::ai::model_footprint::user_model_tooltip(),
            )
        } else {
            response
        };
        if response.clicked() {
            params.upscale_model = value.map(str::to_owned);
            changed = true;
        }
        if let Some(guidance) = guidance {
            ui.label(egui::RichText::new(guidance).weak());
        }
    }
    changed
}

pub fn draw_controls(
    ui: &mut egui::Ui,
    value: Option<MangaOverlay>,
    tolerance: &mut u8,
    levels_strength: &mut u8,
    changed: &mut bool,
    dragging: &mut bool,
    mode: AiFeatureMode,
    result: Option<AiResultInfo>,
) -> Option<Option<MangaOverlay>> {
    draw_controls_with_users(
        ui,
        value,
        tolerance,
        levels_strength,
        changed,
        dragging,
        mode,
        result,
        &[],
    )
}

pub fn draw_controls_with_users(
    ui: &mut egui::Ui,
    value: Option<MangaOverlay>,
    tolerance: &mut u8,
    levels_strength: &mut u8,
    changed: &mut bool,
    dragging: &mut bool,
    mode: AiFeatureMode,
    result: Option<AiResultInfo>,
    users: &[(String, String, bool)],
) -> Option<Option<MangaOverlay>> {
    let mut request = None;
    ui.add_space(8.0);
    ui.label(egui::RichText::new("白黒漫画モデル (MangaJaNai)").strong());
    ui.add_enabled_ui(mode == AiFeatureMode::HighQuality, |ui| {
        if ui.radio(value.is_none(), "使わない").clicked() {
            request = Some(None);
        }
        for (scope, label) in [
            (MangaScope::Mono, "モノクロのページだけ"),
            (MangaScope::All, "すべてのページ (カラーも白黒になる)"),
        ] {
            if ui
                .radio(value.is_some_and(|v| v.scope == scope), label)
                .clicked()
            {
                request = Some(Some(MangaOverlay {
                    scope,
                    scale: value.map_or(MangaScale::Auto, |v| v.scale),
                }));
            }
            if scope == MangaScope::Mono {
                ui.label(egui::RichText::new("(それ以外のページは上のモデル)").weak());
                if value.is_some_and(|v| v.scope == MangaScope::Mono) {
                    let (edited, dragged) = crate::ui_helpers::mono_tolerance_slider(ui, tolerance);
                    *changed |= edited;
                    *dragging |= dragged;
                }
            }
        }
        if let Some(value) = value {
            ui.horizontal(|ui| {
                ui.label("濃淡の自動補正").on_hover_text(
                    "濃い所を黒、白い所を白に引き伸ばしてから処理します。黒い塗りが網点になる場合に効きます。1% 以上では白黒にして入力し、0% では補正しません。",
                );
                if *levels_strength != crate::adjustment::default_manga_levels_strength()
                    && ui.small_button("↩").on_hover_text("デフォルトに戻す").clicked()
                {
                    *levels_strength = crate::adjustment::default_manga_levels_strength();
                    *changed = true;
                }
            });
            let mut strength = *levels_strength as f32;
            let response = ui.add(
                crate::ui_helpers::PanelSlider::new(&mut strength, 0.0..=100.0)
                    .step_by(1.0).suffix("%")
                    .reset_to(crate::adjustment::default_manga_levels_strength() as f32)
                    .accessibility_label("濃淡の自動補正"),
            );
            crate::ui_helpers::set_accessibility_label(&response, "濃淡の自動補正");
            if response.changed() {
                *levels_strength = strength as u8;
                *changed = true;
            }
            *dragging |= response.dragged();
            ui.horizontal_wrapped(|ui| {
                ui.label("倍率:");
                for (scale, label) in [
                    (MangaScale::Auto, "自動"),
                    (MangaScale::X2, "2 倍"),
                    (MangaScale::X4, "4 倍"),
                ] {
                    if crate::ai::model_footprint::tooltip(ui.radio(value.scale == scale, label), crate::ai::model_footprint::manga_tooltip(scale))
                        .clicked() {
                        request = Some(Some(MangaOverlay { scale, ..value }));
                    }
                }
            });
        }
    });
    if mode != AiFeatureMode::HighQuality {
        ui.label(
            egui::RichText::new("高画質モードで選べます。保存済みの選択は保持されます。").weak(),
        );
    }
    if let Some(info) = result {
        draw_result_with_users(ui, info, users);
    }
    request
}

pub fn draw_result(ui: &mut egui::Ui, info: AiResultInfo) {
    draw_result_with_users(ui, info, &[]);
}

fn draw_result_with_users(ui: &mut egui::Ui, info: AiResultInfo, users: &[(String, String, bool)]) {
    let model_label = |model: crate::ai::model_catalog::UpscaleModelRef| {
        users
            .iter()
            .find(|(id, _, _)| *id == model.as_saved())
            .map_or_else(
                || model.display_label().to_owned(),
                |(_, name, _)| name.clone(),
            )
    };
    if let Some(number) = info.selection_slot {
        ui.label(format!(
            "選択 {number} → {}",
            info.upscale_model
                .map_or_else(|| "拡大しない".to_owned(), model_label)
        ));
    }
    if let Some(model) = info.upscale_model {
        ui.label(format!("実際のモデル: {}", model_label(model)));
    }
    if let Some(note) = info.note() {
        ui.label(egui::RichText::new(note).color(ui.visuals().warn_fg_color));
    }
}

pub fn draw_credits(ui: &mut egui::Ui) {
    draw_license_history(ui);
    ui.label("元のファイルを変更せずに再配布しています。モデルは現状のまま提供され、作者と mImageViewer は保証しません。");
    draw_source_links(ui);
}

fn draw_license_history(ui: &mut egui::Ui) {
    ui.label("MangaJaNai (作者: the-database)");
    ui.label("作者のリポジトリの現在のライセンスは、クリエイティブ・コモンズ 表示 - 非営利 4.0 国際 (CC BY-NC 4.0) です。");
    ui.label("このモデル (V1) の公開時のライセンスは、クリエイティブ・コモンズ 表示 - 非営利 - 継承 4.0 国際 (CC BY-NC-SA 4.0) です。利用の条件はライセンス本文をご確認ください。");
}

fn draw_source_links(ui: &mut egui::Ui) {
    ui.hyperlink_to(
        "CC BY-NC 4.0 の本文を開く",
        "https://creativecommons.org/licenses/by-nc/4.0/legalcode.ja",
    );
    ui.hyperlink_to(
        "CC BY-NC-SA 4.0 の本文を開く",
        "https://creativecommons.org/licenses/by-nc-sa/4.0/legalcode.ja",
    );
    ui.hyperlink_to(
        "入手元を開く (リリース 1.0.0)",
        "https://github.com/the-database/MangaJaNai/releases/tag/1.0.0",
    );
}

pub fn draw_trt_credits(ui: &mut egui::Ui) {
    draw_license_history(ui);
    ui.label("作者の ONNX モデルを mImageViewer が TensorRT 用に変換しました (FP16、入力は 2 倍モデルが 1 × 3 × 512 × 512、4 倍モデルが 1 × 3 × 256 × 256、RTX 30 シリーズ以降)。重みの再学習は行っていません。");
    ui.label("このエンジンは NVIDIA TensorRT 10.16.1.11 で生成しており、実行には NVIDIA のライセンス条件で配布する mImageViewer の TensorRT 高速化パックが必要です。");
    ui.label("エンジンは現状のまま提供され、作者と mImageViewer は保証しません。");
    draw_source_links(ui);
}

/// This hint only opens management; downloading remains an explicit action there.
pub(crate) fn trt_engine_hint_visible(
    backend: Option<&str>,
    models: &crate::mangajanai_addon::InstallationState,
    engines: &crate::mangajanai_trt_addon::TrtEngineState,
) -> bool {
    backend == Some("tensorrt")
        && matches!(
            models,
            crate::mangajanai_addon::InstallationState::Installed(_)
        )
        && matches!(
            engines,
            crate::mangajanai_trt_addon::TrtEngineState::Unusable(
                crate::mangajanai_trt_addon::TrtEngineUnavailable::Missing
            )
        )
}

pub(crate) fn draw_trt_engine_hint(ui: &mut egui::Ui, visible: bool) -> bool {
    if !visible {
        return false;
    }
    ui.label("TensorRT 用のエンジンを追加すると速くなります");
    ui.button("アドオン一覧を開く").clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mangajanai_addon::{InstallationState, Snapshot};

    #[test]
    fn nomosuni_light_base_picker_keeps_the_new_selection_and_high_quality_guidance() {
        use egui_kittest::kittest::Queryable;
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 600.0))
            .build_ui_state(
                |ui, params| {
                    draw_base_models(ui, params, AiFeatureMode::Light, &Default::default());
                },
                crate::adjustment::AdjustParams::default(),
            );
        harness.run();
        let kind = crate::ai::ModelKind::UpscaleNomosUni2x;
        harness
            .get_by_role_and_label(egui::accesskit::Role::RadioButton, kind.display_label())
            .click();
        harness.run();
        assert_eq!(
            harness.state().upscale_model.as_deref(),
            Some(kind.as_str())
        );
        assert!(
            harness
                .query_by_label(
                    crate::adjustment::upscale_model_mode_guidance(
                        AiFeatureMode::Light,
                        Some(kind.as_str())
                    )
                    .unwrap()
                )
                .is_some()
        );
    }

    #[test]
    fn model_footprint_base_picker_tooltip_reads_shared_table() {
        use crate::ai::model_footprint::{
            EstimateRange, FootprintKey, ModelFootprint, ProcessingTime, lookup,
            with_test_footprint,
        };
        use egui_kittest::kittest::Queryable;
        let kind = crate::ai::ModelKind::UpscaleRealEsrganX4Plus;
        let entry = ModelFootprint {
            gpu_memory_mib: Some(EstimateRange::single(73728.0)),
            processing: Some(ProcessingTime::PerImageMs(EstimateRange::single(9876.0))),
            machine_label: "picker sentinel GPU",
            ..lookup(kind)
        };
        with_test_footprint(FootprintKey::Model(kind), entry, || {
            let expected = crate::ai::model_footprint::model_tooltip(kind);
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1093.0, 614.0))
                .build_ui(|ui| {
                    ui.ctx()
                        .global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
                    draw_base_models(
                        ui,
                        &mut crate::adjustment::AdjustParams::default(),
                        AiFeatureMode::HighQuality,
                        &Default::default(),
                    );
                });
            harness.run();
            assert!(harness.query_by_label(&expected).is_none());
            harness
                .get_by_role_and_label(egui::accesskit::Role::RadioButton, kind.display_label())
                .hover();
            harness.run();
            assert!(harness.query_by_label(&expected).is_some());
        });
    }

    #[test]
    fn model_footprint_manga_scale_tooltips_read_shared_table() {
        use crate::ai::model_footprint::{
            EstimateRange, FootprintKey, ModelFootprint, ProcessingTime, lookup,
            with_test_footprint,
        };
        use egui_kittest::kittest::Queryable;
        for (scale, label, kind) in [
            (
                MangaScale::Auto,
                "自動",
                crate::ai::ModelKind::UpscaleMangaJaNai2x1600p,
            ),
            (
                MangaScale::X2,
                "2 倍",
                crate::ai::ModelKind::UpscaleMangaJaNai2x1600p,
            ),
            (
                MangaScale::X4,
                "4 倍",
                crate::ai::ModelKind::UpscaleMangaJaNai4x1600p,
            ),
        ] {
            let entry = ModelFootprint {
                gpu_memory_mib: Some(EstimateRange::single(73728.0)),
                processing: Some(ProcessingTime::PerImageMs(EstimateRange::single(9876.0))),
                machine_label: "manga sentinel GPU",
                ..lookup(kind)
            };
            with_test_footprint(FootprintKey::Model(kind), entry, || {
                let expected = crate::ai::model_footprint::manga_tooltip(scale);
                assert!(expected.contains("manga sentinel GPU"));
                assert!(expected.contains("72.0 GB"));
                assert_eq!(expected.contains("2 倍 (1600p"), scale != MangaScale::X4);
                assert_eq!(expected.contains("4 倍 (1600p"), scale != MangaScale::X2);
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(1093.0, 614.0))
                    .build_ui(|ui| {
                        ui.ctx()
                            .global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
                        draw_controls(
                            ui,
                            Some(MangaOverlay {
                                scope: MangaScope::All,
                                scale: MangaScale::Auto,
                            }),
                            &mut 10,
                            &mut 0,
                            &mut false,
                            &mut false,
                            AiFeatureMode::HighQuality,
                            None,
                        );
                    });
                harness.run();
                harness
                    .get_by_role_and_label(egui::accesskit::Role::RadioButton, label)
                    .hover();
                harness.run();
                assert!(harness.query_by_label(&expected).is_some(), "{scale:?}");
            });
        }
    }

    #[test]
    fn model_footprint_manga_auto_tooltip_fits_small_viewport() {
        use egui_kittest::kittest::Queryable;
        let size = egui::vec2(546.5, 307.0);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
            })
            .with_size(size)
            .build_ui(|ui| {
                draw_controls(
                    ui,
                    Some(MangaOverlay {
                        scope: MangaScope::All,
                        scale: MangaScale::Auto,
                    }),
                    &mut 10,
                    &mut 0,
                    &mut false,
                    &mut false,
                    AiFeatureMode::HighQuality,
                    None,
                );
            });
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::RadioButton, "自動")
            .hover();
        harness.run();
        let rect = harness
            .get_by_label(&crate::ai::model_footprint::manga_tooltip(MangaScale::Auto))
            .rect();
        assert!(
            egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(rect),
            "{rect:?}"
        );
    }

    #[test]
    fn mangajanai_trt_hint_only_offers_management_for_missing_engines() {
        use crate::mangajanai_trt_addon::{
            TrtEngineSnapshot, TrtEngineState, TrtEngineUnavailable,
        };
        for backend in [None, Some("directml"), Some("cpu"), Some("tensorrt")] {
            for models in [
                InstallationState::Checking,
                InstallationState::Missing,
                InstallationState::RemovalPending,
                Snapshot::installed_for_test(1).state,
            ] {
                for engines in [
                    TrtEngineState::Checking,
                    TrtEngineSnapshot::missing().state,
                    TrtEngineSnapshot::usable_for_test(1).state,
                    TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending),
                    TrtEngineState::Unusable(TrtEngineUnavailable::VersionMismatch),
                ] {
                    assert_eq!(
                        trt_engine_hint_visible(backend, &models, &engines),
                        backend == Some("tensorrt")
                            && matches!(models, InstallationState::Installed(_))
                            && matches!(
                                engines,
                                TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
                            )
                    );
                }
            }
        }
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(|ui| {
                let _ = draw_trt_engine_hint(ui, true);
            });
        harness.run();
        use egui_kittest::kittest::Queryable;
        assert!(harness.query_by_label("アドオン一覧を開く").is_some());
        assert!(harness.query_by_label("ダウンロード").is_none());
        assert!(harness.query_by_label("エンジンをダウンロード").is_none());
    }

    #[test]
    fn mangajanai_pending_upscale_label_selection_mode_installation_matrix() {
        for overlay in [
            None,
            MangaOverlay::parse("mono:auto"),
            MangaOverlay::parse("all:4x"),
        ] {
            for installation in [
                Snapshot::installed_for_test(1).state,
                InstallationState::Missing,
                InstallationState::RemovalPending,
                InstallationState::Checking,
            ] {
                for mode in [
                    AiFeatureMode::HighQuality,
                    AiFeatureMode::Light,
                    AiFeatureMode::Disabled,
                ] {
                    for base in [
                        None,
                        Some("自動"),
                        Some("自動: 漫画"),
                        Some("漫画 (トーン保持)"),
                    ] {
                        let expected = match overlay {
                            Some(value)
                                if mode == AiFeatureMode::HighQuality
                                    && matches!(installation, InstallationState::Installed(_)) =>
                            {
                                match (value.scope, base) {
                                    (MangaScope::Mono, Some(base)) => {
                                        Some(format!("MangaJaNai / {base}"))
                                    }
                                    _ => Some("MangaJaNai".to_owned()),
                                }
                            }
                            _ => base.map(str::to_owned),
                        };
                        assert_eq!(
                            pending_upscale_label(
                                overlay,
                                mode,
                                &installation,
                                base.map(str::to_owned)
                            ),
                            expected,
                            "overlay={overlay:?}, mode={mode:?}, installation={installation:?}, base={base:?}"
                        );
                    }
                }
            }
        }
    }
}
