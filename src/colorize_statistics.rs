//! Bounded, deterministic observations at the colorize-stage boundary.

use eframe::egui;

use crate::colorize::{ColorizeMethod, ColorizeParams, ToneDensityMethod};

const MAX_SAMPLES: usize = 65_536;
const SAMPLE_SEED: u64 = 0xc019_1020_5a7a_2026;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorizeAiState {
    NotApplicable,
    Applied,
    Pending,
    Skipped,
    Failed,
}

impl From<&super::AiColorizeOutcome> for ColorizeAiState {
    fn from(outcome: &super::AiColorizeOutcome) -> Self {
        match outcome {
            super::AiColorizeOutcome::NotApplicable => Self::NotApplicable,
            super::AiColorizeOutcome::Applied(_) => Self::Applied,
            super::AiColorizeOutcome::Pending { .. } => Self::Pending,
            super::AiColorizeOutcome::Skipped(_) => Self::Skipped,
            super::AiColorizeOutcome::Failed(_) => Self::Failed,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ColorizeStatistics {
    pub(crate) valid_samples: usize,
    /// Unmultiplied output RGB max-minus-min, in 0..=255.
    pub(crate) mean_saturation: Option<f64>,
    pub(crate) colored_fraction: Option<f64>,
    /// Input stage luma (AI BT.709 / existing LUT quantization) in 16..=239.
    pub(crate) midtone_fraction: Option<f64>,
    pub(crate) method: ColorizeMethod,
    pub(crate) ai_state: ColorizeAiState,
    /// Actual execution of the colorize LUT, independent of applicability.
    pub(crate) lut_applied: bool,
}

impl ColorizeStatistics {
    pub(crate) fn measure(
        input: &egui::ColorImage,
        output: &egui::ColorImage,
        method: ColorizeMethod,
        ai_state: ColorizeAiState,
        lut_applied: bool,
    ) -> Self {
        debug_assert_eq!(input.resolution(), output.resolution());
        debug_assert_eq!(input.pixels().len(), output.pixels().len());
        let mut valid_samples = 0usize;
        let mut saturation_sum = 0u64;
        let mut colored_samples = 0usize;
        let mut midtone_samples = 0usize;
        for index in sample_indices(input.pixels().len()) {
            let before = input.pixels()[index];
            let after = output.pixels()[index];
            if before.a() == 0 || after.a() == 0 {
                continue;
            }
            let midtone = if method.is_ai() {
                let [r, g, b, _] = before.to_srgba_unmultiplied();
                // AI statistics use unmultiplied BT.709. Integer weights keep
                // exact grayscale 16/239 from drifting across the boundaries.
                let luma = 2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b);
                (160_000..=2_390_000).contains(&luma)
            } else {
                // Match the released LUT's input conversion and rounding;
                // do not replace its BT.601-style, stored-channel calculation.
                let luma = (crate::adjustment::pixel_lum_f32(before) * 255.0)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                (16..=239).contains(&luma)
            };
            let [r, g, b, _] = after.to_srgba_unmultiplied();
            let saturation = r.max(g).max(b) - r.min(g).min(b);
            valid_samples += 1;
            saturation_sum += u64::from(saturation);
            colored_samples += usize::from(saturation >= 8);
            midtone_samples += usize::from(midtone);
        }
        let fraction = |value: f64| (valid_samples != 0).then(|| value / valid_samples as f64);
        Self {
            valid_samples,
            mean_saturation: fraction(saturation_sum as f64),
            colored_fraction: fraction(colored_samples as f64),
            midtone_fraction: fraction(midtone_samples as f64),
            method,
            ai_state,
            lut_applied,
        }
    }

    /// Call only inside the caller's perf-enabled branch; measurement itself
    /// never depends on logging being enabled.
    pub(crate) fn perf_fields(self) -> Vec<(&'static str, mimageviewer_safe_log::SafeValue)> {
        vec![
            ("colorize_samples", crate::perf_value!(self.valid_samples)),
            (
                "colorize_mean_saturation",
                crate::perf_value!(self.mean_saturation),
            ),
            (
                "colorize_colored_fraction",
                crate::perf_value!(self.colored_fraction),
            ),
            (
                "colorize_midtone_fraction",
                crate::perf_value!(self.midtone_fraction),
            ),
            (
                "colorize_method",
                crate::perf_value!(match self.method {
                    ColorizeMethod::Lut => crate::safe_format!("lut"),
                    ColorizeMethod::Ai => crate::safe_format!("ai"),
                    ColorizeMethod::LightV6Chroma => crate::safe_format!("light_v6_chroma"),
                    ColorizeMethod::LightV6Rgb => crate::safe_format!("light_v6_rgb"),
                    ColorizeMethod::Unknown => crate::safe_format!("unknown"),
                }),
            ),
            (
                "colorize_ai_state",
                crate::perf_value!(match self.ai_state {
                    ColorizeAiState::NotApplicable => "not_applicable",
                    ColorizeAiState::Applied => "applied",
                    ColorizeAiState::Pending => "pending",
                    ColorizeAiState::Skipped => "skipped",
                    ColorizeAiState::Failed => "failed",
                }),
            ),
            ("colorize_lut_applied", crate::perf_value!(self.lut_applied)),
        ]
    }
}

/// The caller supplies statistics only from the accepted, exact-key entry.
pub(crate) fn should_suggest_tone_conversion(
    params: &ColorizeParams,
    stats: &ColorizeStatistics,
) -> bool {
    params.is_enabled()
        && params.method == ColorizeMethod::Lut
        && stats.method == ColorizeMethod::Lut
        && stats.lut_applied
        && stats.valid_samples != 0
        // A selected conversion with zero strength remains enabled in the UI;
        // telling the user to enable it would be misleading.
        && params.tone_method == ToneDensityMethod::Off
        && stats.midtone_fraction.is_some_and(|fraction| fraction < 0.005)
        && stats.colored_fraction.is_some_and(|fraction| fraction < 0.005)
        && crate::colorize::preview_lut(params)[16..=239]
            .iter()
            .any(|[r, g, b]| r.max(g).max(b) - r.min(g).min(b) >= 8)
}

/// One jittered position in each disjoint stratum gives unique, scattered
/// samples without allocating an index buffer or locking onto periodic stripes.
fn sample_indices(pixel_count: usize) -> impl Iterator<Item = usize> {
    let count = pixel_count.min(MAX_SAMPLES);
    let mut seed = SAMPLE_SEED;
    (0..count).map(move |sample| {
        if pixel_count <= MAX_SAMPLES {
            return sample;
        }
        let begin = (sample as u128 * pixel_count as u128 / count as u128) as usize;
        let end = ((sample + 1) as u128 * pixel_count as u128 / count as u128) as usize;
        seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut random = seed;
        random = (random ^ (random >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        random = (random ^ (random >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        random ^= random >> 31;
        begin + (random % (end - begin) as u64) as usize
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(input: &egui::ColorImage, output: &egui::ColorImage) -> ColorizeStatistics {
        ColorizeStatistics::measure(
            input,
            output,
            ColorizeMethod::Lut,
            ColorizeAiState::NotApplicable,
            true,
        )
    }

    #[test]
    fn colorize_statistics_fixed_seed_scattered_samples_are_unique_and_bounded() {
        assert_eq!(sample_indices(0).count(), 0);
        assert_eq!(sample_indices(5).collect::<Vec<_>>(), vec![0, 1, 2, 3, 4]);
        assert_eq!(sample_indices(MAX_SAMPLES).count(), MAX_SAMPLES);
        let first: Vec<_> = sample_indices(26_099_229).collect();
        assert_eq!(first, sample_indices(26_099_229).collect::<Vec<_>>());
        assert_eq!(first.len(), MAX_SAMPLES);
        assert!(first.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(first.iter().all(|index| *index < 26_099_229));
        let gaps: std::collections::HashSet<_> =
            first.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(gaps.len() > 100);
    }

    #[test]
    fn colorize_statistics_large_periodic_stripes_cover_every_phase() {
        let size = [2048, 2048];
        let mut input = egui::ColorImage::filled(size, egui::Color32::BLACK);
        let mut output = input.clone();
        for period in [2, 3, 8, 16, 64, 256] {
            // Every phase, including the phases a regular sampling grid misses.
            for phase in 0..period {
                for index in sample_indices(input.pixels().len()) {
                    let stripe = ((index % size[0]) + phase) % period == 0;
                    input.pixels_mut()[index] =
                        egui::Color32::from_gray(if stripe { 128 } else { 0 });
                    output.pixels_mut()[index] = if stripe {
                        egui::Color32::from_rgb(200, 40, 100)
                    } else {
                        egui::Color32::BLACK
                    };
                }
                let actual = measure(&input, &output);
                let expected = 1.0 / period as f64;
                let colored = actual.colored_fraction.unwrap();
                assert!(
                    colored > 0.0,
                    "period={period}, phase={phase} must not be missed"
                );
                assert!(
                    (colored - expected).abs() < 0.015,
                    "period={period}, phase={phase}, fraction={colored}"
                );
                assert_eq!(actual.midtone_fraction, actual.colored_fraction);
                assert_eq!(
                    colored < 0.005,
                    expected < 0.005,
                    "period={period}, phase={phase}: phase must not change the hint decision"
                );
            }
        }
    }

    #[test]
    fn colorize_statistics_excludes_transparency_and_uses_unmultiplied_rgb() {
        let input = egui::ColorImage::new(
            [5, 1],
            vec![
                egui::Color32::TRANSPARENT,
                egui::Color32::from_gray(15),
                egui::Color32::from_gray(16),
                egui::Color32::from_gray(239),
                egui::Color32::from_gray(240),
            ],
        );
        let color = egui::Color32::from_rgba_unmultiplied(200, 40, 100, 64);
        let output = egui::ColorImage::filled([5, 1], color);
        let stats = measure(&input, &output);
        let [r, g, b, _] = color.to_srgba_unmultiplied();
        assert_eq!(stats.valid_samples, 4);
        assert_eq!(
            stats.mean_saturation,
            Some(f64::from(r.max(g).max(b) - r.min(g).min(b)))
        );
        assert_eq!(stats.colored_fraction, Some(1.0));
        assert_eq!(stats.midtone_fraction, Some(0.5));
        let transparent = egui::ColorImage::filled([5, 1], egui::Color32::TRANSPARENT);
        let unknown = measure(&transparent, &transparent);
        assert_eq!(unknown.valid_samples, 0);
        assert_eq!(unknown.mean_saturation, None);
        assert_eq!(unknown.colored_fraction, None);
        assert_eq!(unknown.midtone_fraction, None);
        let fields: serde_json::Map<_, _> = unknown
            .perf_fields()
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value.into_value()))
            .collect();
        assert!(fields["colorize_mean_saturation"].is_null());
    }

    #[test]
    fn colorize_statistics_uses_each_method_input_luma_and_inclusive_saturation_eight() {
        let input = egui::ColorImage::new(
            [2, 1],
            vec![
                egui::Color32::from_rgb(60, 0, 0),
                egui::Color32::from_rgb(0, 23, 0),
            ],
        );
        let output = egui::ColorImage::new(
            [2, 1],
            vec![
                egui::Color32::from_rgb(10, 17, 10),
                egui::Color32::from_rgb(10, 18, 10),
            ],
        );
        let stats = measure(&input, &output);
        assert_eq!(stats.mean_saturation, Some(7.5));
        assert_eq!(stats.colored_fraction, Some(0.5));
        assert_eq!(stats.midtone_fraction, Some(0.5));
        let red = egui::ColorImage::filled([1, 1], egui::Color32::from_rgb(60, 0, 0));
        for (method, expected) in [(ColorizeMethod::Ai, 0.0), (ColorizeMethod::Lut, 1.0)] {
            let stats = ColorizeStatistics::measure(
                &red,
                &red,
                method,
                ColorizeAiState::NotApplicable,
                false,
            );
            assert_eq!(stats.midtone_fraction, Some(expected));
        }
    }

    fn suggestion_fixture() -> (ColorizeParams, ColorizeStatistics) {
        let params = ColorizeParams {
            mode: crate::colorize::ColorizeMode::AllImages,
            ..ColorizeParams::default()
        };
        let input = egui::ColorImage::filled([200, 1], egui::Color32::WHITE);
        let stats = measure(&input, &input);
        assert!(should_suggest_tone_conversion(&params, &stats));
        (params, stats)
    }

    #[test]
    fn light_v6_statistics_use_ai_luma_record_method_and_never_suggest_lut_conversion() {
        let red = egui::ColorImage::filled([1, 1], egui::Color32::from_rgb(60, 0, 0));
        let (params, _) = suggestion_fixture();
        for (method, label) in [
            (ColorizeMethod::LightV6Chroma, "light_v6_chroma"),
            (ColorizeMethod::LightV6Rgb, "light_v6_rgb"),
        ] {
            let stats =
                ColorizeStatistics::measure(&red, &red, method, ColorizeAiState::Applied, false);
            assert_eq!(stats.midtone_fraction, Some(0.0), "{method:?}");
            let fields: serde_json::Map<_, _> = stats
                .perf_fields()
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value.into_value()))
                .collect();
            assert_eq!(fields["colorize_method"], label);
            assert!(!should_suggest_tone_conversion(
                &ColorizeParams {
                    method,
                    ..params.clone()
                },
                &stats,
            ));
        }
    }

    #[test]
    fn colorize_statistics_suggestion_has_strict_half_percent_boundaries() {
        let (params, stats) = suggestion_fixture();
        for count in [199, 200, 201] {
            let mut input = egui::ColorImage::filled([count, 1], egui::Color32::WHITE);
            let mut output = input.clone();
            input.pixels_mut()[0] = egui::Color32::from_gray(128);
            output.pixels_mut()[0] = egui::Color32::from_rgb(8, 0, 0);
            let measured = measure(&input, &output);
            assert_eq!(
                should_suggest_tone_conversion(&params, &measured),
                count == 201,
                "one out of {count}: 0.5% itself is excluded"
            );
        }
        for boundary in [0.005, 0.006] {
            assert!(!should_suggest_tone_conversion(
                &params,
                &ColorizeStatistics {
                    midtone_fraction: Some(boundary),
                    ..stats
                }
            ));
            assert!(!should_suggest_tone_conversion(
                &params,
                &ColorizeStatistics {
                    colored_fraction: Some(boundary),
                    ..stats
                }
            ));
        }
        assert!(should_suggest_tone_conversion(
            &params,
            &ColorizeStatistics {
                midtone_fraction: Some(0.004999),
                colored_fraction: Some(0.004999),
                ..stats
            }
        ));
        for count in [0, 1] {
            let candidate = ColorizeStatistics {
                valid_samples: count,
                ..stats
            };
            assert_eq!(
                should_suggest_tone_conversion(&params, &candidate),
                count != 0
            );
        }
    }

    #[test]
    fn colorize_statistics_suggestion_requires_effective_color_lut_and_conversion_off() {
        let (params, stats) = suggestion_fixture();
        assert!(!should_suggest_tone_conversion(
            &params,
            &ColorizeStatistics {
                lut_applied: false,
                ..stats
            }
        ));
        assert!(!should_suggest_tone_conversion(
            &params,
            &ColorizeStatistics {
                method: ColorizeMethod::Ai,
                ..stats
            }
        ));
        for method in [ColorizeMethod::Ai, ColorizeMethod::Unknown] {
            assert!(!should_suggest_tone_conversion(
                &ColorizeParams {
                    method,
                    ..params.clone()
                },
                &stats
            ));
        }
        for tone_strength in [0, 100] {
            assert!(!should_suggest_tone_conversion(
                &ColorizeParams {
                    tone_method: ToneDensityMethod::Fast,
                    tone_strength,
                    ..params.clone()
                },
                &stats
            ));
        }
        // Automatic levels is a separate setting from screentone conversion.
        assert!(should_suggest_tone_conversion(
            &ColorizeParams {
                density_normalization_strength: 100,
                ..params.clone()
            },
            &stats
        ));
        let mut gray = params.clone();
        gray.palette = crate::colorize::ColorizePalette::Custom;
        gray.control_points = vec![
            crate::colorize::ColorizeControlPoint {
                color: [0; 3],
                strength: 1.0,
            },
            crate::colorize::ColorizeControlPoint {
                color: [255; 3],
                strength: 1.0,
            },
        ];
        assert!(!should_suggest_tone_conversion(&gray, &stats));
        let transparent = egui::ColorImage::filled([1, 1], egui::Color32::TRANSPARENT);
        assert!(!should_suggest_tone_conversion(
            &params,
            &measure(&transparent, &transparent)
        ));
    }
}
