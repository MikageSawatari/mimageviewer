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

/// Use model color and shading, transferring finer base detail when available.
/// Detail comes from the composition-time base, including its adjustments.
/// Alpha is retained; moved or thickened lines can leave light/dark rims.
/// Small bases and model-dropped lines need not retain every original stroke.
pub fn compose_rgb(base: &ColorImage, result: &AiColorizeResult, mix: u8) -> ColorImage {
    compose_rgb_with_s_min(base, result, mix, S_MIN)
}

const S_MIN: f64 = 0.5;

fn compose_rgb_with_s_min(
    base: &ColorImage,
    result: &AiColorizeResult,
    mix: u8,
    s_min: f64,
) -> ColorImage {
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
    let dw = w.min(result.w);
    let dh = h.min(result.h);
    // With two identity axes there is no sub-grid detail: skip base reduction.
    let base_low = (w > dw || h > dh).then(|| {
        reduce_box_float(w, h, dw, dh, |x, y| {
            let [r, g, b, a] = base.pixels()[y * w + x].to_srgba_unmultiplied();
            let alpha = f64::from(a) / 255.0;
            [alpha * luminance([r.into(), g.into(), b.into()]), alpha]
        })
    });
    let model = reduce_box_float(result.w, result.h, dw, dh, |x, y| {
        std::array::from_fn(|c| f64::from(result.rgb[(y * result.w + x) * 3 + c]))
    });
    let mix = u32::from(mix.min(100));
    let mut pixels = vec![Color32::TRANSPARENT; w * h];
    pixels.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let [r, g, b, a] = base.pixels()[y * w + x].to_srgba_unmultiplied();
            let m = bilinear_float(&model, dw, dh, x, y, w, h);
            let ym = luminance(m);
            let detail = base_low.as_ref().map_or(0.0, |planes| {
                let [p, q] = bilinear_float(planes, dw, dh, x, y, w, h);
                if q > 0.0 {
                    luminance([r.into(), g.into(), b.into()]) - p / q
                } else {
                    0.0
                }
            });
            let c = m.map(|v| v - ym);
            let y0 = (ym + detail).clamp(0.0, 255.0);
            let target = chroma_luminance(y0, c.map(|v| s_min * v));
            let color = gamut_rgb(target, c);
            let base = [r, g, b];
            let rgb: [u8; 3] = std::array::from_fn(|channel| {
                ((u32::from(base[channel]) * (100 - mix) + u32::from(color[channel]) * mix + 50)
                    / 100) as u8
            });
            *out = Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], a);
        }
    });
    ColorImage::new(base.resolution(), pixels)
}

/// Separable Pillow BOX with the input's shared fixed coefficients, no u8 rounding.
/// Normalize their sum to retain constants despite coefficient quantization.
/// Identity axes sample directly; no full-resolution intermediate is allocated.
fn reduce_box_float<const N: usize>(
    w: usize,
    h: usize,
    dw: usize,
    dh: usize,
    sample: impl Fn(usize, usize) -> [f64; N] + Sync,
) -> Vec<[f64; N]> {
    use super::input::pillow_box_coefficients;
    let horizontal = (w != dw).then(|| {
        let coefficients = pillow_box_coefficients(w, dw);
        let mut pixels = vec![[0.0; N]; dw * h];
        pixels.par_chunks_mut(dw).enumerate().for_each(|(y, row)| {
            for (x, (start, weights)) in coefficients.iter().enumerate() {
                let total = weights.iter().sum::<i64>() as f64;
                let mut sum = [0.0; N];
                for (i, k) in weights.iter().enumerate() {
                    let value = sample(start + i, y);
                    for c in 0..N {
                        sum[c] += value[c] * *k as f64;
                    }
                }
                row[x] = sum.map(|v| v / total);
            }
        });
        pixels
    });
    if h == dh {
        return horizontal
            .unwrap_or_else(|| (0..dw * dh).map(|i| sample(i % dw, i / dw)).collect());
    }
    let coefficients = pillow_box_coefficients(h, dh);
    let mut pixels = vec![[0.0; N]; dw * dh];
    pixels.par_chunks_mut(dw).enumerate().for_each(|(y, row)| {
        let (start, weights) = &coefficients[y];
        let total = weights.iter().sum::<i64>() as f64;
        for (x, out) in row.iter_mut().enumerate() {
            let mut sum = [0.0; N];
            for (i, k) in weights.iter().enumerate() {
                let value = horizontal
                    .as_ref()
                    .map_or_else(|| sample(x, start + i), |p| p[(start + i) * dw + x]);
                for c in 0..N {
                    sum[c] += value[c] * *k as f64;
                }
            }
            *out = sum.map(|v| v / total);
        }
    });
    pixels
}

fn bilinear_float<const N: usize>(
    image: &[[f64; N]],
    iw: usize,
    ih: usize,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
) -> [f64; N] {
    let fx = ((x as f64 + 0.5) * iw as f64 / w as f64 - 0.5).clamp(0.0, (iw - 1) as f64);
    let fy = ((y as f64 + 0.5) * ih as f64 / h as f64 - 0.5).clamp(0.0, (ih - 1) as f64);
    let x0 = fx.floor() as usize;
    let x1 = (x0 + 1).min(iw - 1);
    let y0 = fy.floor() as usize;
    let y1 = (y0 + 1).min(ih - 1);
    let tx = fx - x0 as f64;
    let ty = fy - y0 as f64;
    std::array::from_fn(|c| {
        let top = image[y0 * iw + x0][c] * (1.0 - tx) + image[y0 * iw + x1][c] * tx;
        let bottom = image[y1 * iw + x0][c] * (1.0 - tx) + image[y1 * iw + x1][c] * tx;
        top * (1.0 - ty) + bottom * ty
    })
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
            let out = gamut_rgb(y, d);
            Color32::from_rgba_unmultiplied(out[0], out[1], out[2], a)
        })
        .collect();
    ColorImage::new(base.resolution(), pixels)
}

fn gamut_rgb(y: f64, d: [f64; 3]) -> [u8; 3] {
    let mut scale: f64 = 1.0;
    for delta in d {
        if delta > 0.0 {
            scale = scale.min((255.0 - y) / delta);
        } else if delta < 0.0 {
            scale = scale.min(-y / delta);
        }
    }
    d.map(|delta| {
        (y + scale.clamp(0.0, 1.0) * delta)
            .round()
            .clamp(0.0, 255.0) as u8
    })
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

    // Frozen pre-1.1167 Lanczos3 RGB compositor.
    fn old_compose_rgb(base: &ColorImage, result: &AiColorizeResult, mix: u8) -> ColorImage {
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
                    ((u32::from(base[channel]) * (100 - mix)
                        + u32::from(color[channel]) * mix
                        + 50)
                        / 100) as u8
                });
                Color32::from_rgba_unmultiplied(out[0], out[1], out[2], a)
            })
            .collect();
        ColorImage::new(base.resolution(), pixels)
    }

    #[test]
    fn light_v6_rgb_detail_float_box_preserves_fractional_intermediates_and_identities() {
        // 3->2 BOX selects {0,1}, {2}. The 2-D fixture has horizontal
        // half-levels; rounding them before the vertical pass would add 0.5.
        let reduced = reduce_box_float(3, 3, 2, 2, |x, y| [(y * 3 + x) as f64]);
        assert_eq!(reduced, vec![[2.0], [3.5], [6.5], [8.0]]);
        let identity = reduce_box_float(3, 2, 3, 2, |x, y| [(y * 3 + x) as f64 + 0.125]);
        assert_eq!(
            identity,
            (0..6).map(|v| [v as f64 + 0.125]).collect::<Vec<_>>()
        );
    }

    fn pixel_y(pixel: Color32) -> f64 {
        let [r, g, b, _] = pixel.to_srgba_unmultiplied();
        luminance([r.into(), g.into(), b.into()])
    }

    fn gray_model(base: &ColorImage, w: usize, h: usize) -> AiColorizeResult {
        let [bw, bh] = base.resolution();
        let low = reduce_box_float(bw, bh, w, h, |x, y| [pixel_y(base.pixels()[y * bw + x])]);
        AiColorizeResult {
            w,
            h,
            rgb: low.iter().flat_map(|v| [v[0].round() as u8; 3]).collect(),
        }
    }

    #[test]
    fn light_v6_rgb_detail_restores_thin_lines_and_strokes() {
        let base = ColorImage::new(
            [2048, 2048],
            (0..2048 * 2048)
                .map(|i| {
                    let (x, y) = (i % 2048, i / 2048);
                    if x % 64 == 31
                        || (y % 64 == 31 && x % 64 < 24)
                        || ((48..50).contains(&(x % 64)) && y % 64 < 16)
                    {
                        Color32::BLACK
                    } else {
                        Color32::WHITE
                    }
                })
                .collect(),
        );
        let mut model = gray_model(&base, 512, 512);
        // Low chroma (+1,0,-3) shifts luma by <=0.217 (at white); the 90% criterion
        // allows 25.5 levels, much larger than final rounding/gamut movement.
        for p in model.rgb.chunks_exact_mut(3) {
            p[0] = p[0].saturating_add(1);
            p[2] = p[2].saturating_sub(3);
        }
        let new = compose_rgb(&base, &model, 100);
        let old = old_compose_rgb(&base, &model, 100);
        let contrast = |image: &ColorImage| {
            // Middle of a vertical line, away from the short horizontal strokes.
            pixel_y(image.pixels()[40 * 2048 + 60]) - pixel_y(image.pixels()[40 * 2048 + 31])
        };
        assert!(contrast(&new) >= 0.9 * 255.0);
        // A one-pixel stroke occupies <=1/4 of a model cell; allow twice that
        // contrast for Lanczos ringing, still far below the restored stroke.
        assert!(contrast(&old) < 0.5 * 255.0);
        // Horizontal one-pixel stroke at (12,31), with background at (12,40).
        // The same 1/4-cell occupancy and 90% restoration bounds apply.
        let horizontal_contrast = |image: &ColorImage| {
            pixel_y(image.pixels()[40 * 2048 + 12]) - pixel_y(image.pixels()[31 * 2048 + 12])
        };
        assert!(horizontal_contrast(&new) >= 0.9 * 255.0);
        assert!(horizontal_contrast(&old) < 0.5 * 255.0);
        eprintln!(
            "detail contrast_new={} contrast_old={} horizontal_new={} horizontal_old={}",
            contrast(&new),
            contrast(&old),
            horizontal_contrast(&new),
            horizontal_contrast(&old)
        );
    }

    #[test]
    fn light_v6_rgb_detail_binary_tone_retains_color_with_bounded_luma() {
        let base = ColorImage::new(
            [64, 64],
            (0..4096)
                .map(|i| {
                    if (i % 64 + i / 64) % 2 == 0 {
                        Color32::BLACK
                    } else {
                        Color32::WHITE
                    }
                })
                .collect(),
        );
        let model = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![208, 112, 44],
        };
        let out = compose_rgb(&base, &model, 100);
        let mut colored = 0;
        let mut levels = [0.0; 2];
        for (i, p) in out.pixels().iter().enumerate() {
            let black = base.pixels()[i] == Color32::BLACK;
            let y = pixel_y(*p);
            // One final rounded RGB contributes at most half a luma level.
            if black {
                assert!(y <= MAX_BLACK_BRIGHTENING + 0.5);
            } else {
                assert!(255.0 - y <= MAX_WHITE_DARKENING + 0.5);
            }
            levels[usize::from(!black)] = y;
            if p.r().max(p.g()).max(p.b()) > p.r().min(p.g()).min(p.b()) {
                colored += 1;
            }
        }
        // Every pixel has the same nonzero chroma and a positive color budget.
        assert_eq!(colored, base.pixels().len());
        eprintln!(
            "binary tone contrast={} fraction={}",
            levels[1] - levels[0],
            colored as f64 / base.pixels().len() as f64
        );
    }

    #[test]
    fn light_v6_rgb_detail_768_to_512_uses_pillow_box_not_area() {
        let base = ColorImage::new(
            [768, 1],
            (0..768)
                .map(|x| Color32::from_gray([40, 40, 220][x % 3]))
                .collect(),
        );
        // Pillow's half-open center support produces [40,220] from each triple;
        // exact-area would produce [40,160], causing a spurious 60-level shift.
        let model = AiColorizeResult {
            w: 512,
            h: 1,
            rgb: [40, 40, 40, 220, 220, 220].repeat(256),
        };
        let low = reduce_box_float(768, 1, 512, 1, |x, _| [pixel_y(base.pixels()[x])]);
        for (i, p) in low.iter().enumerate() {
            assert!((p[0] - if i % 2 == 0 { 40.0 } else { 220.0 }).abs() < 1e-9);
        }
        let out = compose_rgb(&base, &model, 100);
        // Mi and P have exactly equal luma, hence Ym+Yb-P == Yb.
        assert_eq!(out, base);
    }

    #[test]
    fn light_v6_rgb_detail_saturated_step_has_no_white_rim() {
        let base = ColorImage::filled([16, 8], Color32::from_gray(128));
        let model = AiColorizeResult {
            w: 2,
            h: 1,
            rgb: vec![100, 0, 100, 100, 255, 100],
        };
        let out = compose_rgb(&base, &model, 100);
        // Convex bilinear interpolation keeps the constant red/blue exactly 100.
        for (i, p) in out.pixels().iter().enumerate() {
            let expected = bilinear(&model, i % 16, i / 16, 16, 8);
            assert_eq!(p.to_array(), [100, expected[1].round() as u8, 100, 255]);
        }
    }

    #[test]
    fn light_v6_rgb_detail_reduces_spatial_model_on_each_axis() {
        let model = AiColorizeResult {
            w: 6,
            h: 4,
            rgb: (0..4)
                .flat_map(|y| {
                    (0..6).flat_map(move |x| {
                        [
                            20 + 8 * x + 16 * y,
                            40 + 12 * x + 8 * y,
                            60 + 4 * x + 20 * y,
                        ]
                    })
                })
                .collect(),
        };
        // A 2:1 Pillow BOX averages adjacent pairs on each reduced axis.
        // For these affine channels, evaluate the formula at x=.5,2.5,4.5
        // and/or y=.5,2.5; e.g. the top-left 2x2 mean is [32,50,72].
        // A uniform base gives H=0; each RGB mean is in gamut, so the gamut
        // step leaves it unchanged. No production helper computes the oracle.
        for (size, expected) in [
            (
                [3, 2],
                vec![
                    32, 50, 72, 48, 74, 80, 64, 98, 88, 64, 66, 112, 80, 90, 120, 96, 114, 128,
                ],
            ),
            (
                [3, 4],
                vec![
                    24, 46, 62, 40, 70, 70, 56, 94, 78, 40, 54, 82, 56, 78, 90, 72, 102, 98, 56,
                    62, 102, 72, 86, 110, 88, 110, 118, 72, 70, 122, 88, 94, 130, 104, 118, 138,
                ],
            ),
            (
                [6, 2],
                vec![
                    28, 44, 70, 36, 56, 74, 44, 68, 78, 52, 80, 82, 60, 92, 86, 68, 104, 90, 60,
                    60, 110, 68, 72, 114, 76, 84, 118, 84, 96, 122, 92, 108, 126, 100, 120, 130,
                ],
            ),
        ] {
            let base = ColorImage::filled(size, Color32::from_gray(128));
            let out = compose_rgb(&base, &model, 100);
            let actual: Vec<u8> = out
                .pixels()
                .iter()
                .flat_map(|p| [p.r(), p.g(), p.b()])
                .collect();
            assert_eq!(actual, expected, "base size={size:?}");
        }
    }

    #[test]
    fn light_v6_rgb_detail_sizes_and_anisotropic_identity_axes() {
        for [w, h] in [
            [1, 1],
            [100, 80],
            [384, 384],
            [511, 511],
            [512, 512],
            [513, 513],
            [256, 2048],
            [2048, 256],
            [1024, 2048],
        ] {
            let base = ColorImage::new(
                [w, h],
                (0..w * h)
                    .map(|i| Color32::from_gray((64 + (i % w) * 64 / w + (i / w) * 64 / h) as u8))
                    .collect(),
            );
            let model = gray_model(&base, w.min(512), h.min(512));
            // Only two identity axes guarantee H=0 for an arbitrary base.
            let constant = AiColorizeResult {
                w: 512,
                h: 512,
                rgb: vec![123; 512 * 512 * 3],
            };
            if w <= 512 && h <= 512 {
                let out = compose_rgb(&base, &constant, 100);
                assert!(out.pixels().iter().all(|p| *p == Color32::from_gray(123)));
            }
            let restored = compose_rgb(&base, &model, 100);
            // Smooth ramp: D/U mismatch and model quantization are each <0.5
            // here; allow one output level (no clipping or chroma movement).
            for (a, b) in restored.pixels().iter().zip(base.pixels()) {
                assert!(a.r().abs_diff(b.r()) <= 1, "size={w}x{h}");
            }
        }
        for [w, h] in [[256, 2048], [2048, 256]] {
            let small_axis_base = ColorImage::new(
                [w, h],
                (0..w * h)
                    .map(|i| {
                        let coordinate = if w <= 512 { i % w } else { i / w };
                        Color32::from_gray(if coordinate % 2 == 0 { 64 } else { 192 })
                    })
                    .collect(),
            );
            let constant = AiColorizeResult {
                w: 512,
                h: 512,
                rgb: vec![123; 512 * 512 * 3],
            };
            let out = compose_rgb(&small_axis_base, &constant, 100);
            // Variation only along the identity axis survives D/U exactly;
            // the reduced axis is constant, so H=0 at every pixel.
            assert!(
                out.pixels().iter().all(|p| *p == Color32::from_gray(123)),
                "small-axis-only pattern size={w}x{h}"
            );

            let large_axis_base = ColorImage::new(
                [w, h],
                (0..w * h)
                    .map(|i| {
                        let coordinate = if w > 512 { i % w } else { i / w };
                        Color32::from_gray(if coordinate % 2 == 0 { 118 } else { 138 })
                    })
                    .collect(),
            );
            let constant = AiColorizeResult {
                w: 512,
                h: 512,
                rgb: vec![128; 512 * 512 * 3],
            };
            // Each four-pixel BOX cell averages (118+138)/2=128. Detail on
            // the reduced axis must still be restored despite the small sibling.
            assert_eq!(
                compose_rgb(&large_axis_base, &constant, 100),
                large_axis_base,
                "large-axis-only pattern size={w}x{h}"
            );
        }
    }

    #[test]
    fn light_v6_rgb_detail_shifted_thickened_and_erased_edges_report_rims() {
        for w in [512, 513, 514, 515] {
            let base = ColorImage::new(
                [w, 8],
                (0..w * 8)
                    .map(|i| {
                        if (w / 2..w / 2 + 2).contains(&(i % w)) {
                            Color32::from_gray(40)
                        } else {
                            Color32::from_gray(220)
                        }
                    })
                    .collect(),
            );
            for shifted in [false, true] {
                let model = AiColorizeResult {
                    w: 512,
                    h: 8,
                    rgb: (0..512 * 8)
                        .flat_map(|i| [if shifted && i % 512 == 254 { 40 } else { 220 }; 3])
                        .collect(),
                };
                let out = compose_rgb(&base, &model, 100);
                let rim = out
                    .pixels()
                    .iter()
                    .zip(base.pixels())
                    .map(|(a, b)| (pixel_y(*a) - pixel_y(*b)).abs())
                    .fold(0.0, f64::max);
                // The neutral model/base both span 180 levels. Convex sampling
                // and clamping cannot produce a rim greater than that contrast.
                assert!(rim <= 180.0 + 0.5);
                eprintln!("edge width={w} shifted={shifted} max_rim={rim}");
            }
        }
    }

    #[test]
    fn light_v6_rgb_detail_alpha_normalizes_after_bilinear_and_zero_coverage() {
        let boundary = ColorImage::new(
            [4, 1],
            vec![
                Color32::from_rgba_unmultiplied(0, 0, 0, 128),
                Color32::from_rgba_unmultiplied(0, 0, 0, 128),
                Color32::WHITE,
                Color32::WHITE,
            ],
        );
        let gray = AiColorizeResult {
            w: 2,
            h: 1,
            rgb: vec![128; 6],
        };
        // BOX: P=[0,255], A=[128/255,1]. At x=2, fx=0.75:
        // p=191.25, q=893/1020, l=195075/893=218.449048... .
        // H=255-l, y=128+H=164.550952... -> 165 (no chroma).
        // Normalizing cells first gives l=0*0.25+255*0.75=191.25,
        // hence y=191.75 -> 192, which must fail this pinned expectation.
        let boundary_out = compose_rgb(&boundary, &gray, 100);
        assert_eq!(boundary_out.pixels()[2], Color32::from_gray(165));
        assert_ne!(boundary_out.pixels()[2], Color32::from_gray(192));

        let base = ColorImage::new(
            [16, 1],
            (0..16)
                .map(|x| {
                    if x < 8 {
                        Color32::TRANSPARENT
                    } else if x < 12 {
                        Color32::from_rgba_unmultiplied(120, 120, 120, 128)
                    } else {
                        Color32::from_gray(120)
                    }
                })
                .collect(),
        );
        let model = AiColorizeResult {
            w: 4,
            h: 1,
            rgb: vec![100; 12],
        };
        let out = compose_rgb(&base, &model, 100);
        let actual_half = pixel_y(base.pixels()[8]);
        for (i, p) in out.pixels().iter().enumerate() {
            assert_eq!(p.a(), base.pixels()[i].a());
            if i >= 8 {
                // Coverage interpolation must not mix hidden black into luma.
                // Half-alpha encoding differs by <=1 from opaque gray.
                let expected = Color32::from_rgba_unmultiplied(100, 100, 100, p.a());
                let error = (pixel_y(*p) - pixel_y(expected)).abs();
                assert!(error <= (actual_half - 120.0).abs() + 1.0);
            }
        }
        let transparent = ColorImage::filled([16, 1], Color32::TRANSPARENT);
        assert_eq!(compose_rgb(&transparent, &model, 100), transparent);
    }

    #[test]
    fn light_v6_rgb_detail_keeps_model_brightness_away_from_boundaries() {
        let base = ColorImage::new(
            [128, 128],
            (0..128 * 128)
                .map(|i| {
                    Color32::from_gray(if (i % 128 + i / 128) % 2 == 0 {
                        118
                    } else {
                        138
                    })
                })
                .collect(),
        );
        let model = AiColorizeResult {
            w: 16,
            h: 16,
            rgb: (0..256)
                .flat_map(|i| [if i % 16 < 8 { 88 } else { 128 }; 3])
                .collect(),
        };
        let out = compose_rgb(&base, &model, 100);
        let low = reduce_box_float(128, 128, 16, 16, |x, y| {
            [pixel_y(out.pixels()[y * 128 + x])]
        });
        // 8x8 checker cells average exactly 128. Inside constant model regions,
        // detail has zero mean; allow the requested two levels for RGB rounding.
        for y in 1..15 {
            for x in [2, 3, 4, 11, 12, 13] {
                assert!((low[y * 16 + x][0] - if x < 8 { 88.0 } else { 128.0 }).abs() <= 2.0);
            }
        }
    }

    #[test]
    fn light_v6_rgb_detail_gamut_keeps_hue_and_midgray_contrast() {
        let base = ColorImage::new(
            [2, 1],
            vec![Color32::from_gray(118), Color32::from_gray(138)],
        );
        let model = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![255, 128, 0],
        };
        // At Ym+10, no luminance movement requires
        // s_min <= (255-(Ym+10))/(255-Ym), approximately 0.9085.
        // Both candidates below retain the full 20-level contrast.
        // Independently: Ym=145.7586, c=[109.2414,-17.7586,-145.7586].
        // At y=135.7586, s=y/145.7586=0.9313934135 (blue bound),
        // RGB=[237.5053204,119.2183569,0] -> [238,119,0].
        // At y=155.7586, s=(255-y)/109.2414=0.9084596133 (red bound),
        // RGB=[255,139.6256291,23.3427986] -> [255,140,23].
        for s_min in [0.25, 0.5] {
            let out = compose_rgb_with_s_min(&base, &model, 100, s_min);
            assert_eq!(
                out.pixels(),
                &[
                    Color32::from_rgb(238, 119, 0),
                    Color32::from_rgb(255, 140, 23),
                ],
                "s_min={s_min}"
            );
            assert!(
                (pixel_y(out.pixels()[1]) - pixel_y(out.pixels()[0]) - 20.0).abs() <= 1.0,
                "s_min={s_min}"
            );
        }
        let binary = ColorImage::new([2, 1], vec![Color32::BLACK, Color32::WHITE]);
        let brown = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![208, 112, 44],
        };
        // Ym=127.5 matches the binary mean; c=[80.5,-15.5,-83.5].
        // Black: half-chroma needs y=41.75, limited to y=16;
        // s=16/83.5, RGB=[31.4251497,13.0299401,0] -> [31,13,0].
        // White: y=255-80.5/2=214.75 (40.25 darkening, within 64);
        // s=0.5, RGB=[255,207,173]. Both obey the luminance budgets.
        let out = compose_rgb_with_s_min(&binary, &brown, 100, 0.5);
        assert_eq!(
            out.pixels(),
            &[
                Color32::from_rgb(31, 13, 0),
                Color32::from_rgb(255, 207, 173),
            ]
        );
    }

    #[test]
    #[ignore = "large CPU timing; run explicitly with --ignored --nocapture"]
    fn light_v6_rgb_detail_benchmark() {
        use std::hint::black_box;
        use std::time::Instant;
        let model = AiColorizeResult {
            w: 512,
            h: 512,
            rgb: (0..512 * 512)
                .flat_map(|i| [(i % 256) as u8, ((i / 512) % 256) as u8, 120])
                .collect(),
        };
        for [w, h] in [[4000, 6000], [360, 512], [724, 1024]] {
            let base = ColorImage::new(
                [w, h],
                (0..w * h)
                    .map(|i| Color32::from_gray(if i % 17 == 0 { 20 } else { 230 }))
                    .collect(),
            );
            drop(black_box(old_compose_rgb(&base, &model, 100)));
            drop(black_box(compose_rgb(&base, &model, 100)));
            let mut totals = [0.0; 2];
            for iteration in 0..6 {
                let old_first = iteration % 2 == 0;
                for old in [old_first, !old_first] {
                    let start = Instant::now();
                    let out = if old {
                        old_compose_rgb(black_box(&base), black_box(&model), 100)
                    } else {
                        compose_rgb(black_box(&base), black_box(&model), 100)
                    };
                    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
                    black_box(&out);
                    totals[usize::from(!old)] += elapsed_ms;
                    eprintln!(
                        "rgb_detail width={w} height={h} iteration={iteration} implementation={} elapsed_ms={elapsed_ms:.3}",
                        if old { "old_lanczos" } else { "new_detail" }
                    );
                }
            }
            let dw = w.min(model.w);
            let dh = h.min(model.h);
            let base_low = if w > dw || h > dh { dw * dh * 16 } else { 0 };
            // Horizontal-only reduction returns its buffer as the low image.
            // A distinct horizontal temporary exists only with two reductions.
            let base_horizontal = if w > dw && h > dh { dw * h * 16 } else { 0 };
            let model_horizontal = if model.w > dw && model.h > dh {
                dw * model.h * 24
            } else {
                0
            };
            let model_low = dw * dh * 24;
            let output = w * h * 4;
            // reduce_box_float drops its horizontal temporary before returning:
            // base temporary overlaps only base_low, model temporary overlaps
            // base_low+model_low, and output overlaps only the two low images.
            let peak = (base_horizontal + base_low)
                .max(base_low + model_horizontal + model_low)
                .max(base_low + model_low + output);
            // Exact numeric buffer payloads for this implementation; excludes
            // base input, coefficient Vec overhead, allocator/Rayon/FIR scratch.
            eprintln!(
                "rgb_detail width={w} height={h} new_old_ratio={:.3} proxy_difference_ms={:.3} target_large_ratio=2 base_horizontal_bytes={base_horizontal} base_low_bytes={base_low} model_horizontal_bytes={model_horizontal} model_low_bytes={model_low} output_bytes={output} new_peak_numeric_bytes={peak} old_model_clone_bytes={} old_resized_bytes={}",
                totals[1] / totals[0],
                (totals[1] - totals[0]) / 6.0,
                model.w * model.h * 3,
                w * h * 3
            );
        }
    }

    #[test]
    #[ignore = "opt-in PNG comparison; set MIV_1167_BASE, MIV_1167_MODEL, MIV_1167_OUT"]
    fn light_v6_rgb_detail_compare_images() {
        let (Some(base_path), Some(model_path), Some(out_dir)) = (
            std::env::var_os("MIV_1167_BASE"),
            std::env::var_os("MIV_1167_MODEL"),
            std::env::var_os("MIV_1167_OUT"),
        ) else {
            eprintln!("skip: set MIV_1167_BASE, MIV_1167_MODEL, MIV_1167_OUT");
            return;
        };
        let base_image = image::open(base_path).expect("read base PNG").to_rgba8();
        let size = [base_image.width() as usize, base_image.height() as usize];
        let base = ColorImage::from_rgba_unmultiplied(size, base_image.as_raw());
        let model_image = image::open(model_path).expect("read model PNG").to_rgb8();
        assert_eq!(
            model_image.dimensions(),
            (512, 512),
            "model must be 512x512"
        );
        let model = AiColorizeResult {
            w: 512,
            h: 512,
            rgb: model_image.into_raw(),
        };
        let out_dir = std::path::PathBuf::from(out_dir);
        std::fs::create_dir_all(&out_dir).expect("create comparison directory");
        let save = |name: &str, pixels: ColorImage| {
            let rgba: Vec<u8> = pixels
                .pixels()
                .iter()
                .flat_map(Color32::to_srgba_unmultiplied)
                .collect();
            image::RgbaImage::from_raw(size[0] as u32, size[1] as u32, rgba)
                .unwrap()
                .save(out_dir.join(name))
                .expect("write comparison PNG");
        };
        save("old.png", old_compose_rgb(&base, &model, 100));
        for (name, s_min) in [
            ("new_s025.png", 0.25),
            ("new_s050.png", 0.5),
            ("new_s100.png", 1.0),
        ] {
            save(name, compose_rgb_with_s_min(&base, &model, 100, s_min));
        }
        save("chroma.png", compose(&base, &model, 100));
    }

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
        // Half-transparent black has exact decoded RGB, avoiding an oracle
        // dependent on Color32's quantized unpremultiplication of colored RGB.
        let half = Color32::from_rgba_unmultiplied(0, 0, 0, 128);
        let base = ColorImage::new([3, 1], vec![opaque, half, Color32::TRANSPARENT]);
        let full = compose_rgb(&base, &result(), 100);
        let output = compose_rgb(&base, &result(), 50);
        // Yb=[94.464,0,0], l=255*94.464/383=62.8937859.
        // Ym=109.684, c=[130.316,-29.684,-89.684]; half-chroma fits
        // y=[141.2542141,46.7902141], so neither target moves.
        // Opaque: s=(255-y)/130.316=.8728458969 -> [255,115,63].
        // Half: s=y/89.684=.5217230955 -> [115,31,0].
        // Integer 50% blend: [(40+255+1)/2,(100+115+1)/2,(200+63+1)/2]
        // -> [148,108,132], and [(0+115+1)/2,(0+31+1)/2,0] -> [58,16,0].
        assert_eq!(full.pixels()[0], Color32::from_rgb(255, 115, 63));
        assert_eq!(
            full.pixels()[1],
            Color32::from_rgba_unmultiplied(115, 31, 0, 128)
        );
        assert_eq!(output.pixels()[0], Color32::from_rgb(148, 108, 132));
        assert_eq!(
            output.pixels()[1],
            Color32::from_rgba_unmultiplied(58, 16, 0, 128)
        );
        assert_eq!(full.pixels()[2], Color32::TRANSPARENT);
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
    fn light_v6_rgb_upscales_with_bilinear_sampling_without_overshoot() {
        let result = AiColorizeResult {
            w: 3,
            h: 1,
            rgb: vec![0, 0, 0, 255, 255, 255, 0, 0, 0],
        };
        let base = ColorImage::filled([24, 8], Color32::from_gray(128));
        let output = compose_rgb(&base, &result, 100);
        // A constant base has H=0; neutral model samples require no gamut fit.
        for (i, pixel) in output.pixels().iter().enumerate() {
            let expected = bilinear(&result, i % 24, i / 24, 24, 8);
            assert_eq!(*pixel, Color32::from_gray(expected[0].round() as u8));
        }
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
