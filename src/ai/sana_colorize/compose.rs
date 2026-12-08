//! One chroma compositor for display, finishing, export and proxy images.
use super::AiColorizeResult;
use eframe::egui::{Color32, ColorImage};
use rayon::prelude::*;

const WEIGHTS: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// Preserve base luminance and alpha, shrinking chroma to the largest in-gamut
/// scale instead of independently clipping channels. A zero mix emits base luma.
pub fn compose(base: &ColorImage, result: &AiColorizeResult, mix: u8) -> ColorImage {
    let [w, h] = base.size;
    if w == 0 || h == 0 {
        return base.clone();
    }
    assert_eq!(
        w.checked_mul(h),
        Some(base.pixels.len()),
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
        .pixels
        .par_iter()
        .enumerate()
        .map(|(index, pixel)| {
            let [r, g, b, a] = pixel.to_srgba_unmultiplied();
            let y = luminance([f64::from(r), f64::from(g), f64::from(b)]).clamp(0.0, 255.0);
            let color = bilinear(result, index % w, index / w, w, h);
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
        })
        .collect();
    ColorImage::new(base.size, pixels)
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
mod sana_colorize_compose_tests {
    use super::*;

    #[test]
    fn ai_colorize_mix_two_hundred_increases_chroma_with_same_luminance() {
        let base = ColorImage::filled([1, 1], Color32::from_gray(128));
        let result = AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![150, 100, 110],
        };
        let full = compose(&base, &result, 100).pixels[0].to_array();
        let double = compose(&base, &result, 200).pixels[0].to_array();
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
        // Red reaches the boundary. Uniform chroma scaling keeps green and blue
        // above zero; independently clipping Y + 2*d would give [255, 73, 0].
        let pixel = compose(&base, &result, 200).pixels[0].to_array();
        assert_eq!(pixel, [255, 99, 37, 255]);
        assert!(
            (luminance([pixel[0].into(), pixel[1].into(), pixel[2].into()]) - 128.0).abs() <= 0.5
        );
        for gray in [0, 16, 64, 128, 192, 240, 255] {
            let base = ColorImage::filled([1, 1], Color32::from_gray(gray));
            let pixel = compose(&base, &result, 200).pixels[0].to_array();
            assert!(
                (luminance([pixel[0].into(), pixel[1].into(), pixel[2].into()]) - f64::from(gray))
                    .abs()
                    <= 0.5
            );
        }
    }

    #[test]
    fn gamut_mapping_keeps_luminance_and_black_white_neutral() {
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
                assert_eq!(output.pixels[0], Color32::BLACK);
                assert_eq!(output.pixels[255], Color32::WHITE);
                for (index, pixel) in output.pixels.iter().enumerate() {
                    let [r, g, b, _] = pixel.to_srgba_unmultiplied();
                    assert!(
                        (luminance([r as f64, g as f64, b as f64]) - index as f64).abs() <= 1.0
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
        assert_eq!(zero.pixels[0], Color32::from_gray(105));
        for pixel in &zero.pixels {
            let [r, g, b, _] = pixel.to_array();
            assert_eq!((r, g), (g, b));
        }
        for mix in [0, 1, 100] {
            let output = compose(&source, &result, mix);
            for (base, out) in source.pixels.iter().zip(&output.pixels) {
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
            let zero = compose(&base, &result, 0).pixels[0];
            assert_eq!(zero, Color32::from_gray(105));
            let one = compose(&base, &result, 1).pixels[0];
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
        let full = compose(&base, &result, 100).pixels[0];
        let half = compose(&base, &result, 50).pixels[0];
        for (a, b) in full.to_array()[..3].iter().zip(&half.to_array()[..3]) {
            assert!((f64::from(*b) - (128.0 + f64::from(*a)) * 0.5).abs() <= 1.0);
        }
    }

    #[test]
    fn component_rounding_is_within_half_a_level_of_gamut_reference() {
        // Independently calculated BT.709 chroma/gamut fixtures at base Y=128.
        let base = ColorImage::filled([1, 1], Color32::from_gray(128));
        for (rgb, exact) in [
            ([255, 0, 0], [255.0, 93.70967741935485, 93.70967741935485]),
            ([0, 255, 0], [0.0, 178.9709172259508, 0.0]),
            ([0, 0, 255], [118.11705108859668, 118.11705108859668, 255.0]),
            ([255, 0, 255], [255.0, 77.42729306487696, 255.0]),
            ([20, 210, 123], [0.0, 169.68475753638944, 91.98700013814798]),
        ] {
            let result = AiColorizeResult {
                w: 1,
                h: 1,
                rgb: rgb.to_vec(),
            };
            let output = compose(&base, &result, 100).pixels[0].to_array();
            for channel in 0..3 {
                assert!((f64::from(output[channel]) - exact[channel]).abs() <= 0.5);
                assert!((0.0..=255.0).contains(&exact[channel]));
            }
        }
    }
}
