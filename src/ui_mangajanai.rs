//! Manga overlay widgets. Only immutable, already-published values enter drawing.
use crate::ai::upscale_selection::{AiResultInfo, MangaOverlay, MangaScale, MangaScope};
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
) -> bool {
    let mut changed = false;
    let blocked = match params.upscale_model_kind() {
        None => false,
        Some(None) => mode == AiFeatureMode::Disabled,
        Some(Some(kind)) => !mode.allows_upscale_model(kind),
    };
    if blocked {
        ui.label(
            egui::RichText::new(format!(
                "（現在の選択「{}」は {} モードでは実行されません）",
                crate::adjustment::upscale_model_label(params.upscale_model.as_deref()),
                mode.label()
            ))
            .size(11.0)
            .weak()
            .italics(),
        );
    }
    for (label, value) in crate::adjustment::upscale_menu_items_for_mode(mode) {
        if ui
            .radio(
                params.upscale_model.as_deref() == value,
                egui::RichText::new(label).color(ui.visuals().text_color()),
            )
            .clicked()
        {
            params.upscale_model = value.map(str::to_owned);
            changed = true;
        }
    }
    changed
}

pub fn draw_controls(
    ui: &mut egui::Ui,
    value: Option<MangaOverlay>,
    tolerance: &mut u8,
    changed: &mut bool,
    dragging: &mut bool,
    mode: AiFeatureMode,
    result: Option<AiResultInfo>,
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
            ui.horizontal_wrapped(|ui| {
                ui.label("倍率:");
                for (scale, label) in [
                    (MangaScale::Auto, "自動"),
                    (MangaScale::X2, "2 倍"),
                    (MangaScale::X4, "4 倍"),
                ] {
                    if ui.radio(value.scale == scale, label).clicked() {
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
        draw_result(ui, info);
    }
    request
}

pub fn draw_result(ui: &mut egui::Ui, info: AiResultInfo) {
    if let Some(model) = info.upscale_model {
        ui.label(format!("実際のモデル: {}", model.display_label()));
    }
    if let Some(note) = info.note() {
        ui.label(egui::RichText::new(note).color(ui.visuals().warn_fg_color));
    }
}

pub fn draw_credits(ui: &mut egui::Ui) {
    ui.label("MangaJaNai (作者: the-database)");
    ui.label("作者のリポジトリの現在のライセンスは、クリエイティブ・コモンズ 表示 - 非営利 4.0 国際 (CC BY-NC 4.0) です。");
    ui.label("このモデル (V1) の公開時のライセンスは、クリエイティブ・コモンズ 表示 - 非営利 - 継承 4.0 国際 (CC BY-NC-SA 4.0) です。利用の条件はライセンス本文をご確認ください。");
    ui.label("元のファイルを変更せずに再配布しています。モデルは現状のまま提供され、作者と mImageViewer は保証しません。");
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mangajanai_addon::{InstallationState, Snapshot};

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
