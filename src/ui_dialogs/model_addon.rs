//! Shared model-addon controls. Draw only cached owner state here.
use crate::addon::{InstallProgress, InstallStage};
use eframe::egui;

pub(super) fn draw_actions(ui: &mut egui::Ui, busy: bool, can_remove: bool) -> (bool, bool, bool) {
    draw_actions_with_folder(ui, busy, can_remove, true)
}

pub(super) fn draw_actions_with_folder(
    ui: &mut egui::Ui,
    busy: bool,
    can_remove: bool,
    can_open_folder: bool,
) -> (bool, bool, bool) {
    let mut result = (false, false, false);
    ui.horizontal_wrapped(|ui| {
        result.0 = ui
            .add_enabled(!busy, egui::Button::new("ダウンロード"))
            .clicked();
        result.1 = ui
            .add_enabled(can_remove, egui::Button::new("削除"))
            .clicked();
        result.2 = ui
            .add_enabled(can_open_folder, egui::Button::new("フォルダを開く"))
            .clicked();
    });
    result
}

fn stage_label(stage: InstallStage) -> &'static str {
    match stage {
        InstallStage::Downloading => "ダウンロード中",
        InstallStage::Verifying => "ファイルを検証中...",
        InstallStage::Concatenating => "モデルのファイルをまとめています...",
        InstallStage::Installing => "モデルを配置中...",
    }
}

pub(super) fn draw_progress(ui: &mut egui::Ui, progress: &InstallProgress) {
    match progress {
        InstallProgress::Transfer {
            stage,
            bytes_done,
            bytes_total,
        } => {
            let ratio = if *bytes_total > 0 {
                *bytes_done as f32 / *bytes_total as f32
            } else {
                0.0
            };
            ui.add(egui::ProgressBar::new(ratio.clamp(0.0, 1.0)).text(format!(
                "{:.2} / {:.2} GB",
                *bytes_done as f64 / 1e9,
                *bytes_total as f64 / 1e9
            )));
            // Keep one status line even when the window is narrowed.
            ui.add(egui::Label::new(egui::RichText::new(stage_label(*stage)).small()).truncate());
        }
        InstallProgress::Idle | InstallProgress::FetchingIndex => {
            ui.label("配布一覧を取得中...");
        }
    }
}

/// 取得・中止・再開の表示はモデルの種類によらず共用する。
pub(super) fn draw_download_status(
    ui: &mut egui::Ui,
    progress: &InstallProgress,
    operation: crate::addon::AddonOperation,
) {
    if matches!(
        operation,
        crate::addon::AddonOperation::Cancelling | crate::addon::AddonOperation::Removing
    ) {
        ui.label("前の処理を片付けています");
    } else {
        ui.label("モデルをダウンロードしています。取得中も閲覧できます。");
        draw_progress(ui, progress);
    }
}

pub(super) fn draw_download_cancel(
    ui: &mut egui::Ui,
    operation: crate::addon::AddonOperation,
) -> bool {
    ui.add_enabled(
        operation == crate::addon::AddonOperation::Installing,
        egui::Button::new("キャンセル"),
    )
    .clicked()
}

pub(super) fn draw_download_cancelled(ui: &mut egui::Ui) {
    ui.label("ダウンロードをキャンセルしました。次回は続きから取得できます。");
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    const STAGES: [(InstallStage, &str); 4] = [
        (InstallStage::Downloading, "ダウンロード中"),
        (InstallStage::Verifying, "ファイルを検証中..."),
        (
            InstallStage::Concatenating,
            "モデルのファイルをまとめています...",
        ),
        (InstallStage::Installing, "モデルを配置中..."),
    ];

    fn transfer(stage: InstallStage) -> InstallProgress {
        InstallProgress::Transfer {
            stage,
            bytes_done: 120_000_000,
            bytes_total: 480_000_000,
        }
    }

    fn painted_progress(shape: &egui::Shape, texts: &mut Vec<String>, rects: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    painted_progress(shape, texts, rects);
                }
            }
            egui::Shape::Text(text) => texts.push(text.galley.text().into()),
            egui::Shape::Rect(rect) => rects.push(rect.rect),
            _ => {}
        }
    }

    #[test]
    fn model_addon_transfer_stages_keep_bar_amount_and_height() {
        // Include a narrow width where the longest stage must stay on one line.
        for width in [160.0, 560.0] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(width, 180.0))
                .build_ui_state(
                    |ui, state| {
                        state.1 = ui
                            .vertical(|ui| draw_progress(ui, &transfer(state.0)))
                            .response
                            .rect;
                        state.2 = ui.label("下の部品").rect;
                    },
                    (
                        InstallStage::Downloading,
                        egui::Rect::NOTHING,
                        egui::Rect::NOTHING,
                    ),
                );
            let mut geometry = None;
            for (stage, label) in STAGES {
                harness.state_mut().0 = stage;
                harness.run_steps(3);
                let bars: Vec<_> = harness
                    .get_all_by_role(egui::accesskit::Role::ProgressIndicator)
                    .collect();
                assert_eq!(bars.len(), 1, "{stage:?}");
                let bar = harness.get_by_role_and_label(
                    egui::accesskit::Role::ProgressIndicator,
                    "0.12 / 0.48 GB",
                );
                assert_eq!(bar.accesskit_node().numeric_value(), Some(25.0));
                let stage_node = harness.get_by_label(stage_label(stage));
                assert_eq!(stage_label(stage), label);
                assert!(stage_node.rect().top() >= bar.rect().bottom());
                let current = (bar.rect(), harness.state().1, harness.state().2);
                if let Some(expected) = geometry {
                    assert_eq!(current, expected, "{stage:?} at width {width}");
                } else {
                    geometry = Some(current);
                }
                let mut texts = Vec::new();
                let mut rects = Vec::new();
                for shape in &harness.output().shapes {
                    painted_progress(&shape.shape, &mut texts, &mut rects);
                }
                // Inspect the painted fill as well as the accessibility percentage.
                assert!(rects.iter().any(|rect| {
                    rect.min.distance(bar.rect().min) < 0.01
                        && (rect.height() - bar.rect().height()).abs() < 0.01
                        && (rect.width() - bar.rect().width() * 0.25).abs() < 0.01
                }));
                assert!(texts.iter().any(|text| text == "0.12 / 0.48 GB"));
                assert!(texts.iter().any(|text| text == label));
                for (other, other_label) in STAGES {
                    if other != stage {
                        assert!(harness.query_by_label(other_label).is_none());
                        assert!(!texts.iter().any(|text| text == other_label));
                    }
                }
            }
        }
    }

    #[test]
    fn model_addon_index_progress_remains_text_only() {
        for progress in [InstallProgress::Idle, InstallProgress::FetchingIndex] {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui(|ui| draw_progress(ui, &progress));
            harness.run_steps(3);
            harness.get_by_label("配布一覧を取得中...");
            assert!(
                harness
                    .query_by_role(egui::accesskit::Role::ProgressIndicator)
                    .is_none()
            );
        }
    }

    #[test]
    fn model_addon_transfer_stages_snapshot() {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
            })
            .with_size(egui::vec2(420.0, 240.0))
            .build_ui(|ui| {
                for (stage, _) in STAGES {
                    draw_progress(ui, &transfer(stage));
                    ui.add_space(8.0);
                }
            });
        harness.run_steps(3);
        harness.snapshot("model_addon_transfer_stages_dark");
    }
}
