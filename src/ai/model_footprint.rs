//! Fixed, measured model estimates. Drawing never probes a GPU or runs inference.
use super::ModelKind;
use super::runtime::directml::AdapterDisplayState;
use super::upscale_selection::MangaScale;
use crate::settings::AiFeatureMode;
use eframe::egui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddonKind {
    MangaJaNai,
    SanaColorize,
    LightV6Colorize,
    Tagger,
    Depth,
    Editing,
    Vlm,
    Asr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FootprintKey {
    Model(ModelKind),
    /// User registrations have no reference measurement and expose no ID here.
    UserUpscale,
    SanaColorize,
    LightV6Colorize,
    Tagger,
    Vlm,
    Asr,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EstimateRange {
    pub min: f64,
    pub max: f64,
}

impl EstimateRange {
    pub const fn single(value: f64) -> Self {
        Self {
            min: value,
            max: value,
        }
    }
    pub const fn range(min: f64, max: f64) -> Self {
        Self { min, max }
    }
    fn scaled_text(self, divisor: f64, precision: usize) -> String {
        let min = self.min / divisor;
        let max = self.max / divisor;
        if self.min == self.max {
            format!("{min:.precision$}")
        } else {
            format!("{min:.precision$}〜{max:.precision$}")
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ProcessingTime {
    PerImageMs(EstimateRange),
    PerInferenceMs(EstimateRange),
    AudioRatio(EstimateRange),
}

#[derive(Clone, Copy, Debug)]
pub struct IntegratedFootprint {
    pub machine_label: &'static str,
    pub shared_memory_mb: f64,
    pub audio_ratio: EstimateRange,
}

#[derive(Clone, Copy, Debug)]
pub enum MemoryScope {
    ModelIncrease,
    WholeProcessPeak,
}

#[derive(Clone, Copy, Debug)]
pub struct ModelFootprint {
    pub gpu_memory_mib: Option<EstimateRange>,
    pub shared_memory_mib: Option<EstimateRange>,
    pub processing: Option<ProcessingTime>,
    /// Reference GPU for the processing time. ORT memory remains the RTX 4090 measurement.
    pub machine_label: &'static str,
    pub integrated: Option<IntegratedFootprint>,
    pub memory_scope: MemoryScope,
    pub conditions: &'static str,
}

impl ModelFootprint {
    pub fn gpu_memory_text(self) -> String {
        let Some(memory) = self.gpu_memory_mib else {
            return "未計測".to_owned();
        };
        // The established UI calls MiB / 1024 "GB". ASR's source GB values
        // are stored as source GB * 1024 so that their precision is preserved.
        let precision = if memory.min == memory.max { 1 } else { 2 };
        let mut text = format!("約 {} GB", memory.scaled_text(1024.0, precision));
        if let Some(shared) = self.shared_memory_mib {
            text = format!("専用 {text} + 共有 約 {} GB", shared.scaled_text(1024.0, 1));
        }
        if let Some(integrated) = self.integrated {
            text = format!(
                "{}: 専用 {text} / {}: 共有 約 {:.0} MB",
                self.machine_label, integrated.machine_label, integrated.shared_memory_mb
            );
        }
        if matches!(self.memory_scope, MemoryScope::WholeProcessPeak) {
            text.push_str(" (処理中の全体の最大値)");
        }
        text
    }

    pub fn processing_text(self) -> String {
        match self.processing {
            None => "未計測".to_owned(),
            Some(ProcessingTime::PerImageMs(value) | ProcessingTime::PerInferenceMs(value)) => {
                let unit = if matches!(self.processing, Some(ProcessingTime::PerImageMs(_))) {
                    "1 枚"
                } else {
                    "1 回"
                };
                let precision = if value.min < 100.0 || value.min != value.max {
                    2
                } else if value.min < 1000.0 && unit == "1 回" {
                    2
                } else {
                    1
                };
                format!(
                    "{} で {unit} 約 {} 秒",
                    self.machine_label,
                    value.scaled_text(1000.0, precision)
                )
            }
            Some(ProcessingTime::AudioRatio(value)) => {
                let mut text = format!(
                    "1 時間の音声: {} で 約 {} 分",
                    self.machine_label,
                    value.scaled_text(1.0 / 60.0, 0)
                );
                if let Some(integrated) = self.integrated {
                    text.push_str(&format!(
                        " / {} で 約 {} 分",
                        integrated.machine_label,
                        integrated.audio_ratio.scaled_text(1.0 / 60.0, 0)
                    ));
                }
                text
            }
        }
    }
}

const SQUARE: &str = "1024×1024 の画像での目安です。初回の準備の時間は含みません。";
const MANGA: &str = "1200×1700 の漫画のページでの目安です。初回の準備の時間は含みません。";
pub const ESTIMATE_NOTE: &str = "目安は GPU・設定・画像の大きさで変わります。";

/// §1.1406, three-minute track on RTX 4060 Ti 16 GB.
pub(crate) fn draw_stem_addon(ui: &mut egui::Ui, kind: crate::stem_addon::StemModelKind) {
    use crate::stem_addon::StemModelKind;
    let (memory_mib, seconds) = match kind {
        StemModelKind::Vocal => (2572.0, 17),
        StemModelKind::Four => (9183.0, 31),
    };
    ui.label(format!(
        "GPU メモリの目安: 約 {:.1} GB ({} GB 以上の製品で使えます)",
        memory_mib / 1024.0,
        kind.product_gb()
    ));
    ui.label(format!(
        "処理時間の目安: 3 分の曲で約 {seconds} 秒 (RTX 4060 Ti 16 GB)"
    ));
    ui.label(
        egui::RichText::new("目安は GPU と曲の長さで変わります。初めの準備の時間は含みません。")
            .weak()
            .small(),
    );
}

fn measured(
    memory_mib: f64,
    processing: ProcessingTime,
    conditions: &'static str,
) -> ModelFootprint {
    ModelFootprint {
        gpu_memory_mib: Some(EstimateRange::single(memory_mib)),
        shared_memory_mib: None,
        processing: Some(processing),
        machine_label: "RTX 4090",
        integrated: None,
        memory_scope: MemoryScope::ModelIncrease,
        conditions,
    }
}

/// The only estimate table. Exhaustive matching makes new ModelKinds require
/// an explicit measurement or unmeasured entry.
/// Memory source: ClaudeCode, RTX 4090, 2026-12-03, bench_ai --footprint f26132279.
/// Process dedicated resident delta = run maximum, MiB (shared separate).
/// ORT time source: sub-PC Claude, RTX 4060 Ti 16 GB, 2026-12-03 17:39,
/// bench_ai --footprint f26132279, DirectML selected, warm median in ms.
/// Other user applications (including LM Studio) were running: reported GPU
/// use before measurement 1,205 MiB; nvidia-smi-before.txt/csv records 1,210 MiB.
/// Raw results: C:/home/mimageviewer-subpc/footprint951/results/subpc (read-only).
/// These time measurements do not replace the RTX 4090 memory measurements.
/// ORT inputs: upscale/denoise 1920x1080; Manga 1200x1700, 1600p models
/// with tiles 512 (2x) / 256 (4x); MI-GAN 512x512; others 1024x1024
/// (depth is resized to 504x504). PerInferenceMs excludes drawing.
fn table(key: FootprintKey) -> ModelFootprint {
    use ModelKind::*;
    use ProcessingTime::*;
    let image = |mib, ms, conditions| ModelFootprint {
        machine_label: "RTX 4060 Ti",
        ..measured(mib, PerImageMs(EstimateRange::single(ms)), conditions)
    };
    let inference = |mib, ms, conditions| ModelFootprint {
        machine_label: "RTX 4060 Ti",
        ..measured(mib, PerInferenceMs(EstimateRange::single(ms)), conditions)
    };
    if let FootprintKey::Model(kind) = key
        && let Some(entry) = super::model_catalog::builtin(kind)
    {
        return image(
            entry.memory_mib,
            entry.processing_ms,
            entry.footprint_conditions,
        );
    }
    match key {
        FootprintKey::Model(model) => match model {
            UpscaleRealEsrganX4Plus
            | UpscaleRealEsrganAnime6B
            | UpscaleRealEsrGeneralV3
            | UpscaleRealCugan4x
            | UpscaleNmkdSiax4x
            | UpscaleNomosUni2x
            | DenoiseRealplksr => unreachable!("built-in catalog footprint"),
            UpscaleMangaJaNai2x1600p => image(1421.0, 1910.0, MANGA),
            UpscaleMangaJaNai4x1600p => image(1418.0, 7383.0, MANGA),
            InpaintMiGan => inference(
                707.0,
                32.0,
                "512×512 の範囲での目安です。初回の準備の時間は含みません。",
            ),
            SubjectMatte => inference(10196.0, 374.0, SQUARE),
            DepthDa3MonoLarge => ModelFootprint {
                shared_memory_mib: Some(EstimateRange::single(683.0)),
                ..inference(1325.0, 107.0, SQUARE)
            },
            UpscaleMangaJaNai2x1200p
            | UpscaleMangaJaNai2x1300p
            | UpscaleMangaJaNai2x1400p
            | UpscaleMangaJaNai2x1500p
            | UpscaleMangaJaNai2x1920p
            | UpscaleMangaJaNai2x2048p
            | UpscaleMangaJaNai4x1200p
            | UpscaleMangaJaNai4x1300p
            | UpscaleMangaJaNai4x1400p
            | UpscaleMangaJaNai4x1500p
            | UpscaleMangaJaNai4x1920p
            | UpscaleMangaJaNai4x2048p => ModelFootprint {
                gpu_memory_mib: None,
                processing: None,
                conditions: "この解像度のモデルは未計測です。1600p モデルの目安は倍率のツールチップで確認できます。",
                ..image(0.0, 0.0, "")
            },
        },
        FootprintKey::UserUpscale => ModelFootprint {
            gpu_memory_mib: None,
            shared_memory_mib: None,
            processing: None,
            machine_label: "",
            integrated: None,
            memory_scope: MemoryScope::ModelIncrease,
            conditions: "持ち込みの拡大モデルは未計測です。",
        },
        FootprintKey::Tagger => image(1162.0, 82.0, SQUARE),
        // Research V6 zero SAM / WD14, RTX 4090, DirectML, 512x512.
        FootprintKey::LightV6Colorize => measured(
            983.0,
            PerImageMs(EstimateRange::single(30.0)),
            "512×512、DirectML での推論の目安です。読み込みと前後の処理、初回の準備の時間は含みません。",
        ),
        // Research ort-trial, RTX 4090, DirectML INT8, 512x736, 20 steps.
        // Resident increase is independent of the step-cache speed measurement.
        FootprintKey::SanaColorize => measured(
            7.7 * 1024.0,
            PerImageMs(EstimateRange::single(700.0)),
            "512×736、DirectML INT8、20 step、step キャッシュありでの目安です。キャッシュなしは約 1.2 秒です。初回の準備の時間は含みません。",
        ),
        // Time: ClaudeCode / RTX4090 / Vulkan / 2026-11-02 / local-vlm-caption-plan.md §18.7 C9.
        // 1024px, v0-3 prompt + schema limits, transcription field included: median 1.59 s.
        // C9 has no recorded VRAM peak. Retain §18.1 C1r's 4.34 GiB whole-process
        // peak (old prompt without transcription), unlike the model deltas above.
        FootprintKey::Vlm => ModelFootprint {
            memory_scope: MemoryScope::WholeProcessPeak,
            ..measured(
                4.34 * 1024.0,
                PerImageMs(EstimateRange::single(1590.0)),
                "長辺 1024 ピクセルまでの画像での目安です。初回の準備の時間は含みません。",
            )
        },
        // ClaudeCode / Vulkan / 2026-11-12 / local-asr-transcript-plan.md §18.3.
        // Source dedicated 0.94–1.30 GB; Intel integrated shared 905 MB.
        // Vulkan, 30-minute audio windows; loading about 0.5s per window,
        // integrated GPU's first shader preparation about 5s (not shown in UI).
        FootprintKey::Asr => ModelFootprint {
            memory_scope: MemoryScope::WholeProcessPeak,
            gpu_memory_mib: Some(EstimateRange::range(0.94 * 1024.0, 1.30 * 1024.0)),
            integrated: Some(IntegratedFootprint {
                machine_label: "Intel 内蔵 GPU",
                shared_memory_mb: 905.0,
                audio_ratio: EstimateRange::range(0.17, 0.20),
            }),
            ..measured(
                0.0,
                AudioRatio(EstimateRange::range(0.012, 0.034)),
                "1 時間の音声での目安です。初回の準備の時間は含みません。",
            )
        },
    }
}

pub fn lookup(model: ModelKind) -> ModelFootprint {
    lookup_key(FootprintKey::Model(model))
}

pub fn lookup_key(key: FootprintKey) -> ModelFootprint {
    #[cfg(test)]
    if let Some((overridden, value)) = TEST_OVERRIDE.with(|slot| slot.get()) {
        if overridden == key {
            return value;
        }
    }
    table(key)
}

/// Display-only estimate; never probes the GPU or changes inference policy.
#[cfg(test)]
pub fn ai_colorize_gpu_memory_note(state: &AdapterDisplayState) -> Option<String> {
    ai_colorize_gpu_memory_note_for(
        super::sana_colorize::input::AiColorizeInputKind::Sana,
        state,
    )
}

pub(crate) fn ai_colorize_gpu_memory_note_for(
    model: super::sana_colorize::input::AiColorizeInputKind,
    state: &AdapterDisplayState,
) -> Option<String> {
    let AdapterDisplayState::Ready(info) = state else {
        return None;
    };
    // The selected model's measured increase, plus 2 GB for display and other
    // uses. An unmeasured model does not get a guessed memory warning.
    let key = match model {
        super::sana_colorize::input::AiColorizeInputKind::Sana => FootprintKey::SanaColorize,
        super::sana_colorize::input::AiColorizeInputKind::LightV6 => FootprintKey::LightV6Colorize,
    };
    let memory = lookup_key(key).gpu_memory_mib?;
    let threshold_bytes = ((memory.max + 2048.0) * 1024.0 * 1024.0) as u64;
    if info.dedicated_bytes == 0 || info.dedicated_bytes >= threshold_bytes {
        return None;
    }
    // Keep the table's established MiB / 1024 = "GB" convention.
    let dedicated_gb = info.dedicated_bytes as f64 / 1024.0_f64.powi(3);
    let required_gb = (threshold_bytes as f64 / 1024.0_f64.powi(3)).round();
    Some(format!(
        "この GPU の専用メモリは {dedicated_gb:.1} GB で、AI 着色の目安（約 {required_gb:.0} GB）より少ないため、1 ページに時間がかかることがあります。"
    ))
}

/// The grouping is separate from the values, so all consumers share one table.
/// Manga's two scale entries use distinct 1600p ModelKind keys. These are
/// representative estimates only, never a lookup alias for another resolution.
pub fn addon_entries(kind: AddonKind) -> &'static [(FootprintKey, &'static str)] {
    use FootprintKey::*;
    match kind {
        AddonKind::MangaJaNai => &[
            (
                Model(ModelKind::UpscaleMangaJaNai2x1600p),
                "2 倍 (1600p モデルの目安)",
            ),
            (
                Model(ModelKind::UpscaleMangaJaNai4x1600p),
                "4 倍 (1600p モデルの目安)",
            ),
        ],
        AddonKind::Tagger => &[(Tagger, "AI タグ付け")],
        AddonKind::SanaColorize => &[(SanaColorize, "AI 着色")],
        AddonKind::LightV6Colorize => &[(LightV6Colorize, "AI 着色 (V6)")],
        AddonKind::Depth => &[(Model(ModelKind::DepthDa3MonoLarge), "3D 写真")],
        AddonKind::Editing => &[
            (Model(ModelKind::InpaintMiGan), "消しゴム (MI-GAN)"),
            (Model(ModelKind::SubjectMatte), "被写体分離"),
        ],
        AddonKind::Vlm => &[(Vlm, "AI 説明文")],
        AddonKind::Asr => &[(Asr, "文字起こし")],
    }
}

fn estimate_lines(value: ModelFootprint) -> [String; 3] {
    let integrated = if value.integrated.is_none() {
        " (内蔵 GPU では未計測)"
    } else {
        ""
    };
    [
        format!("GPU メモリの目安: {}{integrated}", value.gpu_memory_text()),
        format!("処理時間の目安: {}", value.processing_text()),
        value.conditions.to_owned(),
    ]
}

/// Used directly below the disk-size line in setup dialogs and preferences.
pub fn draw_addon(ui: &mut egui::Ui, kind: AddonKind) {
    for &(key, title) in addon_entries(kind) {
        let value = lookup_key(key);
        if addon_entries(kind).len() > 1 {
            ui.label(title);
        }
        for line in estimate_lines(value) {
            ui.label(line);
        }
    }
    ui.label(egui::RichText::new(ESTIMATE_NOTE).weak());
}

pub fn model_tooltip(model: ModelKind) -> String {
    format!(
        "{}\n{}\n{}",
        model.display_label(),
        estimate_lines(lookup(model)).join("\n"),
        ESTIMATE_NOTE
    )
}

pub fn user_model_tooltip() -> String {
    estimate_lines(lookup_key(FootprintKey::UserUpscale)).join("\n")
}

/// Use the viewport's width for these multi-model estimates. Scrolling
/// tooltips disappear on wheel input in egui 0.37; mode text is compact below.
pub fn tooltip(response: egui::Response, text: String) -> egui::Response {
    let width = (response.ctx.content_rect().width() - 24.0).clamp(80.0, 720.0);
    egui::Tooltip::for_enabled(&response)
        .width(width)
        .show(|ui| {
            ui.label(text);
        });
    response
}

pub fn manga_tooltip(scale: MangaScale) -> String {
    addon_entries(AddonKind::MangaJaNai)
        .iter()
        .filter(|(key, _)| match scale {
            MangaScale::Auto => true,
            MangaScale::X2 => *key == FootprintKey::Model(ModelKind::UpscaleMangaJaNai2x1600p),
            MangaScale::X4 => *key == FootprintKey::Model(ModelKind::UpscaleMangaJaNai4x1600p),
        })
        .map(|(key, title)| format!("{title}\n{}", estimate_lines(lookup_key(*key)).join("\n")))
        .chain(std::iter::once(ESTIMATE_NOTE.to_owned()))
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn mode_models(mode: AiFeatureMode) -> Vec<ModelKind> {
    ModelKind::upscale_models()
        .iter()
        .copied()
        .filter(|&kind| mode.allows_upscale_model(kind))
        .chain(
            ModelKind::denoise_models()
                .iter()
                .copied()
                .filter(|_| mode.allows_denoise()),
        )
        .collect()
}

pub fn mode_tooltip(mode: AiFeatureMode) -> String {
    let models = mode_models(mode);
    if models.is_empty() {
        return "表示時の AI 処理は行いません。".to_owned();
    }
    // Keep only the two estimate lines per model. Shared measurement conditions
    // are in the linked manual; adding them here clips the small 200% viewport.
    models
        .into_iter()
        .map(|model| {
            let value = lookup(model);
            format!(
                "{} - GPU メモリの目安: {}\n処理時間の目安: {}",
                model.display_label(),
                value.gpu_memory_text(),
                value.processing_text()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
thread_local! {
    static TEST_OVERRIDE: std::cell::Cell<Option<(FootprintKey, ModelFootprint)>> = const { std::cell::Cell::new(None) };
}

/// Thread-local, scope-bound override exercises the actual UI lookup, without
/// changing another parallel test's table or introducing production state.
#[cfg(test)]
pub(crate) fn with_test_footprint<R>(
    key: FootprintKey,
    value: ModelFootprint,
    draw: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<(FootprintKey, ModelFootprint)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_OVERRIDE.with(|slot| slot.set(self.0));
        }
    }
    let _restore = Restore(TEST_OVERRIDE.with(|slot| slot.replace(Some((key, value)))));
    draw()
}

#[cfg(test)]
pub(crate) fn assert_test_table_rendered(
    key: FootprintKey,
    draw: impl FnMut(&mut egui::Ui) + 'static,
) {
    use egui_kittest::kittest::Queryable;
    let replacement = ModelFootprint {
        gpu_memory_mib: Some(EstimateRange::single(73728.0)),
        processing: Some(ProcessingTime::PerImageMs(EstimateRange::single(9876.0))),
        machine_label: "table sentinel GPU",
        ..lookup_key(key)
    };
    with_test_footprint(key, replacement, || {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui(draw);
        harness.run();
        for line in estimate_lines(replacement).iter().take(2) {
            assert!(harness.query_by_label(line).is_some(), "{line}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colorize_adapter(dedicated_bytes: u64) -> AdapterDisplayState {
        use super::super::runtime::directml::{AdapterDisplay, AdapterKind};
        AdapterDisplayState::Ready(AdapterDisplay {
            name: "test GPU".into(),
            device_id: 0,
            dedicated_bytes,
            shared_bytes: 0,
            kind: AdapterKind::Discrete,
        })
    }

    #[test]
    fn ai_colorize_gpu_memory_note_formats_eight_gb_and_includes_all_adapter_kinds() {
        use super::super::runtime::directml::AdapterKind;
        let mut state = colorize_adapter(8192 * 1024 * 1024);
        for kind in [
            AdapterKind::Discrete,
            AdapterKind::Integrated,
            AdapterKind::Unknown,
        ] {
            let AdapterDisplayState::Ready(info) = &mut state else {
                unreachable!();
            };
            info.kind = kind;
            assert_eq!(
                ai_colorize_gpu_memory_note(&state).as_deref(),
                Some(
                    "この GPU の専用メモリは 8.0 GB で、AI 着色の目安（約 10 GB）より少ないため、1 ページに時間がかかることがあります。"
                )
            );
        }
    }

    #[test]
    fn ai_colorize_gpu_memory_note_omits_unknown_zero_and_sufficient_memory() {
        let memory = lookup_key(FootprintKey::SanaColorize)
            .gpu_memory_mib
            .unwrap();
        let threshold = ((memory.max + 2048.0) * 1024.0 * 1024.0) as u64;
        for state in [
            AdapterDisplayState::Checking,
            AdapterDisplayState::Unavailable,
            colorize_adapter(0),
            colorize_adapter(10240 * 1024 * 1024),
            colorize_adapter(12288 * 1024 * 1024),
            colorize_adapter(threshold),
        ] {
            assert_eq!(ai_colorize_gpu_memory_note(&state), None, "{state:?}");
        }
        assert!(ai_colorize_gpu_memory_note(&colorize_adapter(threshold - 1)).is_some());
    }

    #[test]
    fn ai_colorize_gpu_memory_note_derives_threshold_from_sana_table() {
        let replacement = ModelFootprint {
            gpu_memory_mib: Some(EstimateRange::single(6.0 * 1024.0)),
            ..lookup_key(FootprintKey::SanaColorize)
        };
        with_test_footprint(FootprintKey::SanaColorize, replacement, || {
            let threshold = 8192 * 1024 * 1024;
            assert_eq!(
                ai_colorize_gpu_memory_note(&colorize_adapter(threshold)),
                None
            );
            let note = ai_colorize_gpu_memory_note(&colorize_adapter(threshold - 1)).unwrap();
            assert!(note.contains("目安（約 8 GB）"), "{note}");
        });
        let half_gb = ModelFootprint {
            gpu_memory_mib: Some(EstimateRange::single(6.5 * 1024.0)),
            ..replacement
        };
        with_test_footprint(FootprintKey::SanaColorize, half_gb, || {
            let note = ai_colorize_gpu_memory_note(&colorize_adapter(8192 * 1024 * 1024)).unwrap();
            assert!(note.contains("目安（約 9 GB）"), "{note}");
        });
        assert!(ai_colorize_gpu_memory_note(&colorize_adapter(8192 * 1024 * 1024)).is_some());
    }

    #[test]
    fn light_v6_gpu_memory_note_uses_own_footprint_and_omits_unmeasured_value() {
        use super::super::sana_colorize::input::AiColorizeInputKind;
        let state = colorize_adapter(8192 * 1024 * 1024);
        assert!(ai_colorize_gpu_memory_note_for(AiColorizeInputKind::Sana, &state).is_some());
        assert_eq!(
            ai_colorize_gpu_memory_note_for(AiColorizeInputKind::LightV6, &state),
            None
        );
        let replacement = ModelFootprint {
            gpu_memory_mib: Some(EstimateRange::single(7.0 * 1024.0)),
            ..lookup_key(FootprintKey::LightV6Colorize)
        };
        with_test_footprint(FootprintKey::LightV6Colorize, replacement, || {
            let note = ai_colorize_gpu_memory_note_for(AiColorizeInputKind::LightV6, &state)
                .expect("selected V6 estimate must be used");
            assert!(note.contains("目安（約 9 GB）"), "{note}");
        });
        with_test_footprint(
            FootprintKey::LightV6Colorize,
            ModelFootprint {
                gpu_memory_mib: None,
                ..replacement
            },
            || {
                assert_eq!(
                    ai_colorize_gpu_memory_note_for(AiColorizeInputKind::LightV6, &state),
                    None
                )
            },
        );
    }

    #[test]
    fn light_v6_footprint_preserves_measured_conditions() {
        let entry = lookup_key(FootprintKey::LightV6Colorize);
        assert_eq!(entry.gpu_memory_mib, Some(EstimateRange::single(983.0)));
        assert_eq!(entry.machine_label, "RTX 4090");
        let Some(ProcessingTime::PerImageMs(time)) = entry.processing else {
            panic!("per-image estimate required");
        };
        assert_eq!(time, EstimateRange::single(30.0));
        assert!(entry.conditions.contains("512×512"));
        assert!(entry.conditions.contains("DirectML"));
        assert_eq!(
            addon_entries(AddonKind::LightV6Colorize),
            &[(FootprintKey::LightV6Colorize, "AI 着色 (V6)")]
        );
    }

    #[test]
    fn sana_colorize_footprint_preserves_measured_conditions() {
        let entry = lookup_key(FootprintKey::SanaColorize);
        assert_eq!(
            entry.gpu_memory_mib,
            Some(EstimateRange::single(7.7 * 1024.0))
        );
        assert_eq!(entry.machine_label, "RTX 4090");
        let Some(ProcessingTime::PerImageMs(time)) = entry.processing else {
            panic!("per-image estimate required");
        };
        assert_eq!(time, EstimateRange::single(700.0));
        for condition in ["512×736", "DirectML INT8", "20 step", "1.2 秒"] {
            assert!(entry.conditions.contains(condition));
        }
        assert_eq!(
            addon_entries(AddonKind::SanaColorize),
            &[(FootprintKey::SanaColorize, "AI 着色")]
        );
    }

    #[test]
    fn model_footprint_covers_models_addons_and_mode_permissions() {
        let models = ModelKind::upscale_models()
            .iter()
            .copied()
            .chain(ModelKind::denoise_models().iter().copied())
            .chain([
                ModelKind::InpaintMiGan,
                ModelKind::SubjectMatte,
                ModelKind::DepthDa3MonoLarge,
            ])
            .chain(
                crate::mangajanai_addon::MODELS
                    .iter()
                    .map(|entry| entry.kind),
            )
            .collect::<Vec<_>>();
        assert_eq!(models.len(), 24);
        for kind in models {
            let entry = lookup(kind);
            assert_eq!(entry.machine_label, "RTX 4060 Ti");
            if kind.is_mangajanai()
                && !matches!(
                    kind,
                    ModelKind::UpscaleMangaJaNai2x1600p | ModelKind::UpscaleMangaJaNai4x1600p
                )
            {
                assert!(entry.gpu_memory_mib.is_none(), "{kind:?}");
                assert!(entry.processing.is_none(), "{kind:?}");
            } else {
                assert!(entry.gpu_memory_mib.is_some(), "{kind:?}");
                assert!(entry.processing.is_some(), "{kind:?}");
            }
        }
        for kind in [
            AddonKind::MangaJaNai,
            AddonKind::Tagger,
            AddonKind::Depth,
            AddonKind::Editing,
            AddonKind::Vlm,
            AddonKind::Asr,
        ] {
            assert!(!addon_entries(kind).is_empty());
            for &(key, _) in addon_entries(kind) {
                assert!(lookup_key(key).processing.is_some());
            }
        }
        for mode in [
            AiFeatureMode::Disabled,
            AiFeatureMode::Light,
            AiFeatureMode::HighQuality,
        ] {
            for &model in ModelKind::upscale_models() {
                assert_eq!(
                    mode_models(mode).contains(&model),
                    mode.allows_upscale_model(model)
                );
            }
            assert_eq!(
                mode_models(mode).contains(&ModelKind::DenoiseRealplksr),
                mode.allows_denoise()
            );
        }
    }

    #[test]
    fn model_footprint_addon_renderer_reads_table_override() {
        let original = lookup_key(FootprintKey::Tagger).gpu_memory_mib;
        assert_test_table_rendered(FootprintKey::Tagger, |ui| draw_addon(ui, AddonKind::Tagger));
        assert_eq!(lookup_key(FootprintKey::Tagger).gpu_memory_mib, original);
    }

    #[test]
    fn model_footprint_ort_reference_times_preserve_main_pc_memory() {
        use FootprintKey::*;
        use ModelKind::*;
        for (key, memory, ms) in [
            (Model(UpscaleRealEsrganX4Plus), 922.0, 6817.0),
            (Model(UpscaleRealEsrganAnime6B), 982.0, 3949.0),
            (Model(UpscaleRealEsrGeneralV3), 353.0, 1053.0),
            (Model(UpscaleRealCugan4x), 588.0, 1406.0),
            (Model(UpscaleNmkdSiax4x), 1042.0, 11127.0),
            (Model(DenoiseRealplksr), 389.0, 6182.0),
            (Model(UpscaleMangaJaNai2x1600p), 1421.0, 1910.0),
            (Model(UpscaleMangaJaNai4x1600p), 1418.0, 7383.0),
            (Model(InpaintMiGan), 707.0, 32.0),
            (Model(SubjectMatte), 10196.0, 374.0),
            (Model(DepthDa3MonoLarge), 1325.0, 107.0),
            (Tagger, 1162.0, 82.0),
        ] {
            let entry = lookup_key(key);
            assert_eq!(entry.machine_label, "RTX 4060 Ti", "{key:?}");
            assert_eq!(
                entry.gpu_memory_mib,
                Some(EstimateRange::single(memory)),
                "{key:?}"
            );
            let Some(ProcessingTime::PerImageMs(time) | ProcessingTime::PerInferenceMs(time)) =
                entry.processing
            else {
                panic!("{key:?} must use image/inference milliseconds");
            };
            assert_eq!(time, EstimateRange::single(ms), "{key:?}");
        }
        assert_eq!(
            lookup(DepthDa3MonoLarge).shared_memory_mib,
            Some(EstimateRange::single(683.0))
        );
        for key in [Vlm, Asr] {
            assert_eq!(lookup_key(key).machine_label, "RTX 4090", "{key:?}");
        }
    }

    #[test]
    fn model_footprint_vlm_uses_product_prompt_time_and_documents_memory_reference() {
        let entry = lookup_key(FootprintKey::Vlm);
        let Some(ProcessingTime::PerImageMs(time)) = entry.processing else {
            panic!("VLM must use per-image milliseconds");
        };
        assert_eq!(
            time,
            EstimateRange::single(1590.0),
            "1024px C9, including transcription"
        );
        assert_eq!(
            entry.gpu_memory_mib,
            Some(EstimateRange::single(4.34 * 1024.0)),
            "C1r reference peak; C9 has no memory measurement"
        );
        assert!(matches!(entry.memory_scope, MemoryScope::WholeProcessPeak));
        assert_eq!(entry.machine_label, "RTX 4090");
    }

    #[test]
    fn model_footprint_public_estimates_use_short_conditions_and_time_heading() {
        let mut texts = Vec::new();
        for kind in [
            AddonKind::MangaJaNai,
            AddonKind::Tagger,
            AddonKind::Depth,
            AddonKind::Editing,
            AddonKind::Vlm,
            AddonKind::Asr,
        ] {
            for &(key, _) in addon_entries(kind) {
                let lines = estimate_lines(lookup_key(key));
                assert!(lines[0].starts_with("GPU メモリの目安: "));
                assert!(lines[1].starts_with("処理時間の目安: "));
                assert_eq!(lines[2].lines().count(), 1);
                texts.push(lines.join("\n"));
            }
        }
        for &model in ModelKind::upscale_models()
            .iter()
            .chain(ModelKind::denoise_models())
        {
            texts.push(model_tooltip(model));
        }
        texts.push(manga_tooltip(MangaScale::Auto));
        for &mode in AiFeatureMode::all() {
            let text = mode_tooltip(mode);
            assert_eq!(
                text.matches("GPU メモリの目安:").count(),
                mode_models(mode).len()
            );
            assert_eq!(
                text.matches("処理時間の目安:").count(),
                mode_models(mode).len()
            );
            texts.push(text);
        }
        texts.push(ESTIMATE_NOTE.to_owned());
        for text in texts {
            for internal in [
                "タイル",
                "DirectML",
                "Vulkan",
                "推論",
                "30 分",
                "シェーダ",
                "処理の重さ",
                "ORT",
            ] {
                assert!(!text.contains(internal), "{internal}: {text}");
            }
        }
    }

    #[test]
    fn model_footprint_formats_measurement_units_and_ranges() {
        assert_eq!(
            lookup(ModelKind::UpscaleRealEsrganX4Plus).processing_text(),
            "RTX 4060 Ti で 1 枚 約 6.8 秒"
        );
        assert_eq!(
            lookup(ModelKind::InpaintMiGan).processing_text(),
            "RTX 4060 Ti で 1 回 約 0.03 秒"
        );
        assert_eq!(
            lookup(ModelKind::SubjectMatte).processing_text(),
            "RTX 4060 Ti で 1 回 約 0.37 秒"
        );
        assert_eq!(
            lookup(ModelKind::DepthDa3MonoLarge).gpu_memory_text(),
            "専用 約 1.3 GB + 共有 約 0.7 GB"
        );
        assert_eq!(
            lookup_key(FootprintKey::Vlm).processing_text(),
            "RTX 4090 で 1 枚 約 1.6 秒"
        );
        assert_eq!(
            lookup_key(FootprintKey::Asr).processing_text(),
            "1 時間の音声: RTX 4090 で 約 1〜2 分 / Intel 内蔵 GPU で 約 10〜12 分"
        );
        assert!(
            lookup_key(FootprintKey::Asr)
                .gpu_memory_text()
                .contains("0.94〜1.30 GB")
        );
    }
}
