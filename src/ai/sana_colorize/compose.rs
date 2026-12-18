//! Shared chroma and RGB compositors for display, finishing, export and proxy images.
use super::AiColorizeResult;
use eframe::egui::{Color32, ColorImage};
use rayon::prelude::*;

const WEIGHTS: [f64; 3] = [0.2126, 0.7152, 0.0722];
// Bounds apply before RGB rounding; both white and black can carry AI chroma.
const MAX_WHITE_DARKENING: f64 = 64.0;
const MAX_BLACK_BRIGHTENING: f64 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiCompose {
    Chroma,
    Rgb,
}

pub fn compose_ai(
    kind: AiCompose,
    base: &ColorImage,
    result: &AiColorizeResult,
    mix: u8,
) -> ColorImage {
    match kind {
        AiCompose::Chroma => compose(base, result, mix),
        AiCompose::Rgb => compose_rgb(base, result, mix),
    }
}

/// Blend unmultiplied model RGB after Lanczos3 resizing, retaining base alpha.
pub fn compose_rgb(base: &ColorImage, result: &AiColorizeResult, mix: u8) -> ColorImage {
    let [w, h] = base.resolution();
    if w == 0 || h == 0 || mix == 0 {
        return base.clone();
    }
    assert_eq!(
        w.checked_mul(h),
        Some(base.pixels().len()),
        "invalid base image"
    );
    assert!(result.w > 0 && result.h > 0, "invalid AI colorize result");
    assert_eq!(
        result
            .w
            .checked_mul(result.h)
            .and_then(|n| n.checked_mul(3)),
        Some(result.rgb.len()),
        "invalid AI colorize result"
    );
    let source = image::RgbImage::from_raw(
        u32::try_from(result.w).expect("model width fits u32"),
        u32::try_from(result.h).expect("model height fits u32"),
        result.rgb.clone(),
    )
    .expect("invalid AI colorize result");
    let resized = crate::fast_resize::resize_rgb8_exact(
        &source,
        u32::try_from(w).expect("base width fits u32"),
        u32::try_from(h).expect("base height fits u32"),
        crate::fast_resize::Quality::Lanczos3,
    );
    let mix = u32::from(mix.min(100));
    let pixels = base
        .pixels()
        .par_iter()
        .zip(resized.as_raw().par_chunks_exact(3))
        .map(|(pixel, color)| {
            let [r, g, b, a] = pixel.to_srgba_unmultiplied();
            let base = [r, g, b];
            let out: [u8; 3] = std::array::from_fn(|channel| {
                ((u32::from(base[channel]) * (100 - mix) + u32::from(color[channel]) * mix + 50)
                    / 100) as u8
            });
            Color32::from_rgba_unmultiplied(out[0], out[1], out[2], a)
        })
        .collect();
    ColorImage::new(base.resolution(), pixels)
}

/// Preserve alpha and move base luminance only as far as needed (and allowed)
/// to fit AI chroma, then shrink chroma uniformly to the largest in-gamut scale.
/// A zero mix emits base luma; white and black may shift within the bounds above.
pub fn compose(base: &ColorImage, result: &AiColorizeResult, mix: u8) -> ColorImage {
    let [w, h] = base.resolution();
    if w == 0 || h == 0 {
        return base.clone();
    }
    assert_eq!(
        w.checked_mul(h),
        Some(base.pixels().len()),
        "invalid base image"
    );
    assert!(
        result.w > 0
            && result.h > 0
            && result
                .w
                .checked_mul(result.h)
                .and_then(|n| n.checked_mul(3))
                == Some(result.rgb.len()),
        "invalid Sana result"
    );
    let mix = f64::from(mix.min(200)) / 100.0;
    let pixels = base
        .pixels()
        .par_iter()
        .enumerate()
        .map(|(index, pixel)| {
            let [r, g, b, a] = pixel.to_srgba_unmultiplied();
            let y = luminance([f64::from(r), f64::from(g), f64::from(b)]).clamp(0.0, 255.0);
            let color = bilinear(result, index % w, index / w, w, h);
            let cy = luminance(color);
            let d = color.map(|component| (component - cy) * mix);
            let y = chroma_luminance(y, d);
            let mut scale: f64 = 1.0;
            for delta in d {
                if delta > 0.0 {
                    scale = scale.min((255.0 - y) / delta);
                } else if delta < 0.0 {
                    scale = scale.min(-y / delta);
                }
            }
            let out = d.map(|delta| {
                (y + scale.clamp(0.0, 1.0) * delta)
                    .round()
                    .clamp(0.0, 255.0) as u8
            });
            Color32::from_rgba_unmultiplied(out[0], out[1], out[2], a)
        })
        .collect();
    ColorImage::new(base.resolution(), pixels)
}

fn chroma_luminance(y: f64, d: [f64; 3]) -> f64 {
    let min = d[0].min(d[1]).min(d[2]);
    let max = d[0].max(d[1]).max(d[2]);
    let lo = 0.0_f64.max(-min);
    let hi = 255.0_f64.min(255.0 - max);
    let target = if lo > hi {
        // No luminance fits unscaled chroma. This target maximizes the scale.
        255.0 * (-min) / (max - min)
    } else if y > hi {
        hi
    } else if y < lo {
        lo
    } else {
        // Keep the original value and the existing gamut arithmetic even at
        // the boundary: directly assigning scale=1 can change rounded output.
        return y;
    };
    target
        .clamp(y - MAX_WHITE_DARKENING, y + MAX_BLACK_BRIGHTENING)
        .clamp(0.0, 255.0)
}

fn luminance(rgb: [f64; 3]) -> f64 {
    rgb[0] * WEIGHTS[0] + rgb[1] * WEIGHTS[1] + rgb[2] * WEIGHTS[2]
}

fn bilinear(image: &AiColorizeResult, x: usize, y: usize, w: usize, h: usize) -> [f64; 3] {
    let fx = ((x as f64 + 0.5) * image.w as f64 / w as f64 - 0.5).clamp(0.0, (image.w - 1) as f64);
    let fy = ((y as f64 + 0.5) * image.h as f64 / h as f64 - 0.5).clamp(0.0, (image.h - 1) as f64);
    let x0 = fx.floor() as usize;
    let x1 = (x0 + 1).min(image.w - 1);
    let y0 = fy.floor() as usize;
    let y1 = (y0 + 1).min(image.h - 1);
    let tx = fx - x0 as f64;
    let ty = fy - y0 as f64;
    std::array::from_fn(|channel| {
        let sample = |x, y| f64::from(image.rgb[(y * image.w + x) * 3 + channel]);
        let top = sample(x0, y0) * (1.0 - tx) + sample(x1, y0) * tx;
        let bottom = sample(x0, y1) * (1.0 - tx) + sample(x1, y1) * tx;
        top * (1.0 - ty) + bottom * ty
    })
}

#[cfg(test)]
mod light_v6_compose_tests {
    use super::*;

    fn result() -> AiColorizeResult {
        AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![240, 80, 20],
        }
    }

    #[test]
    fn light_v6_rgb_thirty_percent_half_level_rounds_up() {
        let base = ColorImage::filled([1, 1], Color32::from_gray(12));
        let result = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![17; 3],
        };
        assert_eq!(
            compose_rgb(&base, &result, 30).pixels()[0],
            Color32::from_gray(14)
        );
    }

    #[test]
    fn light_v6_rgb_zero_mix_keeps_colored_and_transparent_base_exactly() {
        let base = ColorImage::new(
            [3, 1],
            vec![
                Color32::from_rgb(20, 60, 220),
                Color32::from_rgba_unmultiplied(40, 100, 200, 128),
                Color32::TRANSPARENT,
            ],
        );
        assert_eq!(compose_rgb(&base, &result(), 0), base);
    }

    #[test]
    fn light_v6_rgb_blends_unmultiplied_channels_and_preserves_alpha() {
        let opaque = Color32::from_rgb(40, 100, 200);
        let half = Color32::from_rgba_unmultiplied(40, 100, 200, 128);
        let base = ColorImage::new([3, 1], vec![opaque, half, Color32::TRANSPARENT]);
        let output = compose_rgb(&base, &result(), 50);
        for (index, pixel) in [opaque, half].into_iter().enumerate() {
            // Color32 stores premultiplied bytes, so use the actual decoded
            // source for the expected blend before encoding with the same alpha.
            let [r, g, b, a] = pixel.to_srgba_unmultiplied();
            let expected = [r, g, b].map(f64::from);
            let rgb: [u8; 3] = std::array::from_fn(|c| {
                ((expected[c] + f64::from(result().rgb[c])) / 2.0).round() as u8
            });
            assert_eq!(
                output.pixels()[index],
                Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], a)
            );
            assert_eq!(output.pixels()[index].a(), a);
        }
        assert_eq!(output.pixels()[0], Color32::from_rgb(140, 90, 110));
        assert_eq!(output.pixels()[2], Color32::TRANSPARENT);
    }

    #[test]
    fn light_v6_rgb_stored_mix_above_one_hundred_clamps_without_changing_alpha() {
        let base = ColorImage::filled([3, 2], Color32::from_rgba_unmultiplied(40, 100, 200, 128));
        let full = compose_rgb(&base, &result(), 100);
        assert!(
            full.pixels()
                .iter()
                .all(|p| { *p == Color32::from_rgba_unmultiplied(240, 80, 20, 128) })
        );
        for mix in [101, 137, 200, 255] {
            assert_eq!(compose_rgb(&base, &result(), mix), full);
        }
    }

    #[test]
    fn light_v6_rgb_upscales_with_lanczos3_instead_of_chroma_bilinear_sampling() {
        let result = AiColorizeResult {
            w: 3,
            h: 1,
            rgb: vec![0, 0, 0, 255, 255, 255, 0, 0, 0],
        };
        let base = ColorImage::filled([11, 2], Color32::BLACK);
        let output = compose_rgb(&base, &result, 100);
        let source = image::RgbImage::from_raw(3, 1, result.rgb.clone()).unwrap();
        let expected = crate::fast_resize::resize_rgb8_exact(
            &source,
            11,
            2,
            crate::fast_resize::Quality::Lanczos3,
        );
        for (actual, expected) in output.pixels().iter().zip(expected.pixels()) {
            assert_eq!(
                *actual,
                Color32::from_rgb(expected[0], expected[1], expected[2])
            );
        }
        assert!((0..11).any(|x| {
            output.pixels()[x].r() != bilinear(&result, x, 0, 11, 2)[0].round() as u8
        }));
    }

    #[test]
    fn light_v6_compose_ai_dispatches_both_modes_from_the_same_result() {
        let base = ColorImage::filled([7, 3], Color32::from_rgb(30, 100, 180));
        let result = result();
        for mix in [0, 50, 100, 200] {
            assert_eq!(
                compose_ai(AiCompose::Chroma, &base, &result, mix),
                compose(&base, &result, mix)
            );
            assert_eq!(
                compose_ai(AiCompose::Rgb, &base, &result, mix),
                compose_rgb(&base, &result, mix)
            );
        }
        assert_ne!(
            compose_ai(AiCompose::Chroma, &base, &result, 100),
            compose_ai(AiCompose::Rgb, &base, &result, 100)
        );
    }
}

#[cfg(test)]
mod sana_colorize_compose_tests {
    use super::*;

    // Frozen pre-Stage-I arithmetic, including operation order and rounding.
    fn old_pixel(pixel: Color32, color: [f64; 3], mix: f64) -> Color32 {
        let [r, g, b, a] = pixel.to_srgba_unmultiplied();
        let y = luminance([f64::from(r), f64::from(g), f64::from(b)]).clamp(0.0, 255.0);
        let cy = luminance(color);
        let d = color.map(|component| (component - cy) * mix);
        let mut scale: f64 = 1.0;
        for delta in d {
            if delta > 0.0 {
                scale = scale.min((255.0 - y) / delta);
            } else if delta < 0.0 {
                scale = scale.min(-y / delta);
            }
        }
        let out = d.map(|delta| {
            (y + scale.clamp(0.0, 1.0) * delta)
                .round()
                .clamp(0.0, 255.0) as u8
        });
        Color32::from_rgba_unmultiplied(out[0], out[1], out[2], a)
    }

    fn old_compose(base: &ColorImage, result: &AiColorizeResult, mix: u8) -> ColorImage {
        let [w, h] = base.resolution();
        let mix = f64::from(mix.min(200)) / 100.0;
        ColorImage::new(
            base.resolution(),
            base.pixels()
                .par_iter()
                .enumerate()
                .map(|(index, pixel)| {
                    old_pixel(*pixel, bilinear(result, index % w, index / w, w, h), mix)
                })
                .collect(),
        )
    }

    fn fits_unchanged(pixel: Color32, color: [f64; 3], mix: u8) -> bool {
        let [r, g, b, _] = pixel.to_srgba_unmultiplied();
        let y = luminance([r.into(), g.into(), b.into()]).clamp(0.0, 255.0);
        let cy = luminance(color);
        let mix = f64::from(mix.min(200)) / 100.0;
        let d = color.map(|c| (c - cy) * mix);
        let lo = 0.0_f64.max(-d[0].min(d[1]).min(d[2]));
        let hi = 255.0_f64.min(255.0 - d[0].max(d[1]).max(d[2]));
        lo <= y && y <= hi
    }

    fn next_byte(seed: &mut u64) -> u8 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 32) as u8
    }

    #[test]
    fn ai_colorize_stage_i_rule_one_matches_old_bits_on_random_bilinear_images_and_alpha() {
        let mut seed = 0x8513_2ab9_f017_64d5;
        let base = ColorImage::new(
            [257, 37],
            (0..257 * 37)
                .map(|_| {
                    Color32::from_rgba_unmultiplied(
                        next_byte(&mut seed),
                        next_byte(&mut seed),
                        next_byte(&mut seed),
                        next_byte(&mut seed),
                    )
                })
                .collect(),
        );
        let result = AiColorizeResult {
            w: 19,
            h: 11,
            rgb: (0..19 * 11 * 3).map(|_| next_byte(&mut seed)).collect(),
        };
        let mut checked = 0;
        for mix in [0, 1, 33, 100, 137, 200] {
            let old = old_compose(&base, &result, mix);
            let new = compose(&base, &result, mix);
            for (i, pixel) in base.pixels().iter().enumerate() {
                let color = bilinear(&result, i % 257, i / 257, 257, 37);
                if fits_unchanged(*pixel, color, mix) {
                    assert_eq!(new.pixels()[i], old.pixels()[i], "index={i}, mix={mix}");
                    checked += 1;
                }
                assert_eq!(new.pixels()[i].a(), pixel.a());
            }
        }
        assert!(checked > 30_000);
    }

    #[test]
    fn ai_colorize_stage_i_rule_one_matches_old_bits_for_every_gray_and_mix_in_sampled_color_ranges()
     {
        let base = ColorImage::new([256, 1], (0..=255).map(Color32::from_gray).collect());
        let mut checked = 0;
        for r in [0, 64, 128, 192, 255] {
            for g in [0, 64, 128, 192, 255] {
                for b in [0, 64, 128, 192, 255] {
                    let result = AiColorizeResult {
                        w: 1,
                        h: 1,
                        rgb: vec![r, g, b],
                    };
                    let color = [r.into(), g.into(), b.into()];
                    for mix in 0..=200 {
                        let output = compose(&base, &result, mix);
                        for (i, pixel) in base.pixels().iter().enumerate() {
                            if fits_unchanged(*pixel, color, mix) {
                                assert_eq!(
                                    output.pixels()[i],
                                    old_pixel(*pixel, color, f64::from(mix) / 100.0),
                                    "rgb={r},{g},{b}, gray={i}, mix={mix}"
                                );
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 1_000_000);
    }

    #[test]
    fn ai_colorize_stage_i_rule_one_matches_old_bits_at_exact_rgb_gamut_boundaries() {
        let mut checked = 0;
        for component in 0..=255 {
            for rgb in [
                [0, component, 255],
                [component, 255, 0],
                [255, 0, component],
            ] {
                let pixel = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                let color = rgb.map(f64::from);
                if fits_unchanged(pixel, color, 100) {
                    let base = ColorImage::filled([1, 1], pixel);
                    let result = AiColorizeResult {
                        w: 1,
                        h: 1,
                        rgb: rgb.to_vec(),
                    };
                    assert_eq!(
                        compose(&base, &result, 100).pixels()[0],
                        old_pixel(pixel, color, 1.0)
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 256);
    }

    #[test]
    fn ai_colorize_stage_i_binary_black_and_white_receive_ai_chroma_with_bounded_luminance_change()
    {
        let base = ColorImage::new([2, 1], vec![Color32::BLACK, Color32::WHITE]);
        for rgb in [[255, 0, 0], [0, 255, 0], [0, 0, 255], [20, 210, 123]] {
            let result = AiColorizeResult {
                w: 1,
                h: 1,
                rgb: rgb.to_vec(),
            };
            for mix in [1, 25, 100, 200] {
                let output = compose(&base, &result, mix);
                for (index, pixel) in output.pixels().iter().enumerate() {
                    let [r, g, b, a] = pixel.to_array();
                    assert!(r.max(g).max(b) > r.min(g).min(b));
                    let y = luminance([r.into(), g.into(), b.into()]);
                    if index == 0 {
                        assert!(y > 0.0 && y <= MAX_BLACK_BRIGHTENING + 0.5);
                    } else {
                        assert!(255.0 - y <= MAX_WHITE_DARKENING + 0.5);
                    }
                    assert_eq!(a, 255);
                }
            }
        }
    }

    #[test]
    fn ai_colorize_stage_i_neutral_ai_and_zero_mix_match_old_output_for_all_gray_levels() {
        let base = ColorImage::new([256, 1], (0..=255).map(Color32::from_gray).collect());
        for gray in 0..=255 {
            let result = AiColorizeResult {
                w: 1,
                h: 1,
                rgb: vec![gray; 3],
            };
            for mix in [0, 1, 100, 200] {
                assert_eq!(compose(&base, &result, mix), base);
            }
        }
        let colored = ColorImage::new(
            [3, 1],
            vec![
                Color32::WHITE,
                Color32::BLACK,
                Color32::from_rgb(20, 120, 200),
            ],
        );
        let result = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![255, 0, 255],
        };
        assert_eq!(
            compose(&colored, &result, 0),
            old_compose(&colored, &result, 0)
        );
    }

    #[test]
    fn ai_colorize_stage_i_primary_and_complementary_colors_at_two_hundred_percent_follow_optimal_target()
     {
        let base = ColorImage::new(
            [3, 1],
            [0, 128, 255].into_iter().map(Color32::from_gray).collect(),
        );
        for (rgb, black, middle, white) in [
            ([255, 0, 0], [75, 0, 0], [255, 12, 12], [255, 174, 174]),
            ([0, 255, 0], [0, 22, 0], [0, 201, 0], [30, 255, 30]),
            ([0, 0, 255], [0, 0, 222], [49, 49, 255], [186, 186, 255]),
            ([0, 255, 255], [0, 20, 20], [0, 183, 183], [0, 255, 255]),
            ([255, 0, 255], [56, 0, 56], [255, 0, 255], [255, 166, 255]),
            ([255, 255, 0], [17, 17, 0], [155, 155, 0], [255, 255, 0]),
        ] {
            let result = AiColorizeResult {
                w: 1,
                h: 1,
                rgb: rgb.to_vec(),
            };
            let output = compose(&base, &result, 200);
            // Mix=200 makes each of these chroma ranges empty (rule 0).
            let color = rgb.map(f64::from);
            let cy = luminance(color);
            let d = color.map(|component| (component - cy) * 2.0);
            assert!(-d[0].min(d[1]).min(d[2]) > 255.0 - d[0].max(d[1]).max(d[2]));
            let target = chroma_luminance(0.0, d);
            assert!(target > 0.0 && target <= MAX_BLACK_BRIGHTENING);
            assert_eq!(
                output.pixels()[0],
                Color32::from_rgb(black[0], black[1], black[2])
            );
            let black_y = luminance(black.map(f64::from));
            assert!(black_y > 0.0 && black_y <= MAX_BLACK_BRIGHTENING + 0.5);
            assert_eq!(
                output.pixels()[1],
                Color32::from_rgb(middle[0], middle[1], middle[2])
            );
            assert_eq!(
                output.pixels()[2],
                Color32::from_rgb(white[0], white[1], white[2])
            );
        }
    }

    #[test]
    fn ai_colorize_stage_i_luminance_range_boundaries_and_single_point_range_obey_budgets() {
        let d = [-20.0, 0.0, 40.0]; // [lo, hi] = [20, 215].
        let epsilon = 1e-9;
        for y in [20.0, 20.0 + epsilon, 215.0 - epsilon, 215.0] {
            assert_eq!(chroma_luminance(y, d).to_bits(), y.to_bits());
        }
        assert_eq!(chroma_luminance(20.0 - epsilon, d), 20.0);
        assert_eq!(chroma_luminance(215.0 + epsilon, d), 215.0);
        assert_eq!(chroma_luminance(255.0, d), 215.0);
        let single = [-100.0, 0.0, 155.0]; // lo = hi = 100.
        for y in [0.0, 99.0, 100.0, 101.0, 255.0] {
            let expected = 100.0_f64.clamp(y - MAX_WHITE_DARKENING, y + MAX_BLACK_BRIGHTENING);
            assert_eq!(chroma_luminance(y, single), expected);
        }
    }

    #[test]
    fn ai_colorize_stage_i_impossible_chroma_range_uses_optimal_target_in_both_directions() {
        // Both ranges are empty. Include targets above/below midgray and
        // white, gray, black, plus the exact optimum and its neighbors.
        let cases: [([f64; 3], f64); 2] =
            [([-400.0, 0.0, 100.0], 204.0), ([-100.0, 0.0, 400.0], 51.0)];
        for (d, target) in cases {
            for y in [0.0, 128.0, 255.0, target - 1.0, target, target + 1.0] {
                let expected = target.clamp(y - MAX_WHITE_DARKENING, y + MAX_BLACK_BRIGHTENING);
                assert_eq!(chroma_luminance(y, d), expected);
            }
            // The empty-range optimum is above black: only the allowed amount
            // of brightening is available, even though the target is far away.
            assert_eq!(chroma_luminance(0.0, d), target.min(MAX_BLACK_BRIGHTENING));
            assert!(chroma_luminance(0.0, d) > 0.0);
            for y in [0.0, 128.0, 255.0] {
                let shift = chroma_luminance(y, d) - y;
                assert!((-MAX_WHITE_DARKENING..=MAX_BLACK_BRIGHTENING).contains(&shift));
            }
        }
    }

    #[test]
    fn ai_colorize_stage_i_white_darkening_budget_allows_only_component_rounding_error() {
        let base = ColorImage::filled([1, 1], Color32::WHITE);
        let result = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![0, 255, 0],
        };
        let pixel = compose(&base, &result, 100).pixels()[0].to_array();
        assert_eq!(pixel, [30, 255, 30, 255]);
        let darkening = 255.0 - luminance([pixel[0].into(), pixel[1].into(), pixel[2].into()]);
        assert!(darkening > MAX_WHITE_DARKENING);
        assert!(darkening <= MAX_WHITE_DARKENING + 0.5);
        assert_eq!(
            chroma_luminance(255.0, [-182.376, 72.624, -182.376]),
            72.624_f64.clamp(255.0 - MAX_WHITE_DARKENING, 255.0),
        );
    }

    #[test]
    #[ignore = "26-million-pixel CPU timing; run explicitly with --ignored --nocapture"]
    fn ai_colorize_stage_i_benchmark_stage_i_compose_4299x6071_against_old_reference() {
        use std::hint::black_box;
        use std::time::Instant;

        let base = ColorImage::new(
            [4299, 6071],
            (0..4299 * 6071)
                .map(|i| {
                    if i % 7 == 0 {
                        Color32::BLACK
                    } else {
                        Color32::WHITE
                    }
                })
                .collect(),
        );
        let mut seed = 0x9654_827a_39f1_4e67;
        let result = AiColorizeResult {
            w: 512,
            h: 768,
            rgb: (0..512 * 768 * 3).map(|_| next_byte(&mut seed)).collect(),
        };
        eprintln!(
            "stage_i_compose_bounds white_darkening={} black_brightening={}",
            MAX_WHITE_DARKENING, MAX_BLACK_BRIGHTENING
        );
        // The old reference intentionally has no luminance movement. Both paths
        // keep the same binary fixture; no assertion requires black to match.
        // Warm both paths and Rayon before taking alternating measurements.
        drop(black_box(old_compose(&base, &result, 100)));
        drop(black_box(compose(&base, &result, 100)));
        for iteration in 0..6 {
            let old_first = iteration % 2 == 0;
            for old in [old_first, !old_first] {
                let start = Instant::now();
                let output = if old {
                    old_compose(black_box(&base), black_box(&result), 100)
                } else {
                    compose(black_box(&base), black_box(&result), 100)
                };
                let elapsed = start.elapsed();
                black_box(&output);
                eprintln!(
                    "stage_i_compose pixels={} threads={} iteration={iteration} implementation={} elapsed_ms={:.3}",
                    base.pixels().len(),
                    rayon::current_num_threads(),
                    if old { "old_reference" } else { "stage_i" },
                    elapsed.as_secs_f64() * 1000.0,
                );
                drop(output);
            }
        }
    }

    #[test]
    fn ai_colorize_mix_two_hundred_increases_chroma_with_same_luminance() {
        let base = ColorImage::filled([1, 1], Color32::from_gray(128));
        let result = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![150, 100, 110],
        };
        // This fixture fits unchanged at both mixes (rule 1), so keeping
        // luminance is still required even though other fixtures may move it.
        for mix in [100, 200] {
            assert!(fits_unchanged(base.pixels()[0], [150.0, 100.0, 110.0], mix));
        }
        let full = compose(&base, &result, 100).pixels()[0].to_array();
        let double = compose(&base, &result, 200).pixels()[0].to_array();
        let chroma = |rgb: &[u8]| rgb.iter().max().unwrap() - rgb.iter().min().unwrap();
        assert!(chroma(&double[..3]) > chroma(&full[..3]));
        for pixel in [full, double] {
            assert!(
                (luminance([pixel[0].into(), pixel[1].into(), pixel[2].into()]) - 128.0).abs()
                    <= 0.5
            );
            assert_eq!(pixel[3], 255);
        }
        assert_eq!(compose(&base, &result, 201), compose(&base, &result, 200));
        assert_eq!(
            compose(&base, &result, u8::MAX),
            compose(&base, &result, 200)
        );
    }

    #[test]
    fn ai_colorize_mix_two_hundred_maps_gamut_without_channel_clipping() {
        let base = ColorImage::filled([1, 1], Color32::from_gray(128));
        let result = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![240, 90, 30],
        };
        // At mix=200, d=[244.884,-55.116,-175.116] gives lo=175.116 >
        // hi=10.116 (rule 0). The optimal Y'=106.320428... lies within
        // the allowed luminance interval, and one common scale 255/420 maps
        // red/blue to 255/0.
        let pixel = compose(&base, &result, 200).pixels()[0].to_array();
        assert_eq!(pixel, [255, 73, 0, 255]);
        let darkening = 128.0 - luminance([pixel[0].into(), pixel[1].into(), pixel[2].into()]);
        assert!(darkening > 0.0 && darkening <= MAX_WHITE_DARKENING + 0.5);
        let source = ColorImage::new([256, 1], (0..=255).map(Color32::from_gray).collect());
        let output = compose(&source, &result, 200);
        // Y=128 happens to round to the same RGB as clipping at the old Y.
        // Y=191 is budget-limited to Y'=127 and distinguishes uniform scaling
        // from per-channel clipping, which would instead give [255,72,0].
        assert_eq!(output.pixels()[191].to_array(), [255, 98, 35, 255]);
        let optimal_target: f64 = 255.0 * 175.116 / 420.0;
        for (gray, pixel) in output.pixels().iter().enumerate() {
            let [r, g, b, a] = pixel.to_array();
            let change = luminance([r.into(), g.into(), b.into()]) - gray as f64;
            assert!((-MAX_WHITE_DARKENING - 0.5..=MAX_BLACK_BRIGHTENING + 0.5).contains(&change));
            // Independent fixture arithmetic: each component must use the same
            // in-gamut scale, with only the final half-level rounding error.
            let y = optimal_target.clamp(
                gray as f64 - MAX_WHITE_DARKENING,
                gray as f64 + MAX_BLACK_BRIGHTENING,
            );
            let scale = 1.0_f64.min((255.0 - y) / 244.884).min(y / 175.116);
            for (channel, delta) in [244.884, -55.116, -175.116].into_iter().enumerate() {
                let exact = y + scale * delta;
                assert!(
                    (f64::from(pixel.to_array()[channel]) - exact).abs() <= 0.5,
                    "gray={gray}, channel={channel}, expected={exact}"
                );
            }
            assert_eq!(a, 255);
        }
    }

    #[test]
    fn ai_colorize_gamut_mapping_colors_black_and_white_with_bounded_luminance_change() {
        let source = ColorImage::new([256, 1], (0..=255).map(Color32::from_gray).collect());
        for rgb in [
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [255, 0, 255],
            [20, 210, 123],
        ] {
            let result = AiColorizeResult {
                w: 1,
                h: 1,
                rgb: rgb.to_vec(),
            };
            for mix in [0, 1, 25, 50, 100] {
                let output = compose(&source, &result, mix);
                if mix == 0 {
                    assert_eq!(output.pixels()[0], Color32::BLACK);
                    assert_eq!(output.pixels()[255], Color32::WHITE);
                } else {
                    for index in [0, 255] {
                        let [r, g, b, _] = output.pixels()[index].to_array();
                        assert!(r.max(g).max(b) > r.min(g).min(b));
                    }
                }
                for (index, pixel) in output.pixels().iter().enumerate() {
                    let [r, g, b, _] = pixel.to_srgba_unmultiplied();
                    let change = luminance([r as f64, g as f64, b as f64]) - index as f64;
                    assert!(
                        (-MAX_WHITE_DARKENING - 0.5..=MAX_BLACK_BRIGHTENING + 0.5)
                            .contains(&change)
                    );
                }
            }
        }
    }

    #[test]
    fn zero_mix_emits_base_luma_and_alpha_is_unchanged() {
        let source = ColorImage::new(
            [3, 1],
            vec![
                Color32::from_rgb(20, 120, 200),
                Color32::from_rgba_unmultiplied(90, 140, 70, 80),
                Color32::TRANSPARENT,
            ],
        );
        let result = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![255, 30, 40],
        };
        let zero = compose(&source, &result, 0);
        // BT.709(20,120,200) = 104.516, rounded to 105 in every channel.
        assert_eq!(zero.pixels()[0], Color32::from_gray(105));
        for pixel in zero.pixels() {
            let [r, g, b, _] = pixel.to_array();
            assert_eq!((r, g), (g, b));
        }
        for mix in [0, 1, 100] {
            let output = compose(&source, &result, mix);
            for (base, out) in source.pixels().iter().zip(output.pixels()) {
                assert_eq!(base.a(), out.a());
            }
        }
    }

    #[test]
    fn colored_base_is_continuous_between_zero_and_one_percent() {
        let base = ColorImage::filled([1, 1], Color32::from_rgb(20, 120, 200));
        for rgb in [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 30, 40]] {
            let result = AiColorizeResult {
                w: 1,
                h: 1,
                rgb: rgb.to_vec(),
            };
            let zero = compose(&base, &result, 0).pixels()[0];
            assert_eq!(zero, Color32::from_gray(105));
            let one = compose(&base, &result, 1).pixels()[0];
            for channel in 0..3 {
                assert!(zero.to_array()[channel].abs_diff(one.to_array()[channel]) <= 3);
            }
            let [r, g, b, _] = one.to_array();
            assert!((luminance([r.into(), g.into(), b.into()]) - 104.516).abs() <= 1.0);
        }
    }

    #[test]
    fn bilinear_uses_pixel_centers_and_mix_is_chroma_scale() {
        let result = AiColorizeResult {
            w: 2,
            h: 1,
            rgb: vec![200, 0, 0, 0, 0, 200],
        };
        assert_eq!(bilinear(&result, 0, 0, 3, 1), [200.0, 0.0, 0.0]);
        assert_eq!(bilinear(&result, 1, 0, 3, 1), [100.0, 0.0, 100.0]);
        assert_eq!(bilinear(&result, 2, 0, 3, 1), [0.0, 0.0, 200.0]);
        let result = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![150, 100, 110],
        };
        let base = ColorImage::filled([1, 1], Color32::from_gray(128));
        let full = compose(&base, &result, 100).pixels()[0];
        let half = compose(&base, &result, 50).pixels()[0];
        for (a, b) in full.to_array()[..3].iter().zip(&half.to_array()[..3]) {
            assert!((f64::from(*b) - (128.0 + f64::from(*a)) * 0.5).abs() <= 1.0);
        }
    }

    #[test]
    fn component_rounding_is_within_half_a_level_of_gamut_reference() {
        // Independently calculated bounded-luminance BT.709 fixtures at Y=128.
        let base = ColorImage::filled([1, 1], Color32::from_gray(128));
        for (rgb, exact) in [
            ([255, 0, 0], [255.0, 12.429514859029723, 12.429514859029723]),
            ([0, 255, 0], [0.0, 201.34228187919464, 0.0]),
            ([0, 0, 255], [49.13666738521233, 49.13666738521233, 255.0]),
            ([255, 0, 255], [255.0, 0.0, 255.0]),
            ([20, 210, 123], [0.0, 190.0, 103.0]),
        ] {
            let result = AiColorizeResult {
                w: 1,
                h: 1,
                rgb: rgb.to_vec(),
            };
            let output = compose(&base, &result, 100).pixels()[0].to_array();
            for channel in 0..3 {
                assert!((f64::from(output[channel]) - exact[channel]).abs() <= 0.5);
                assert!((0.0..=255.0).contains(&exact[channel]));
            }
        }
    }
}
