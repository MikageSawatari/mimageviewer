//! Content-addressed model input, built once at the edit boundary on a worker.
use eframe::egui::ColorImage;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SanaInput {
    pub kind: AiColorizeInputKind,
    pub w: usize,
    pub h: usize,
    pub luma: Vec<u8>,
    pub digest: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiColorizeInputKind {
    Sana,
    LightV6,
}

impl SanaInput {
    pub fn from_edit_result(source: &ColorImage) -> Self {
        Self::from_edit_result_with_kind(source, AiColorizeInputKind::Sana)
    }

    pub fn from_edit_result_with_kind(source: &ColorImage, kind: AiColorizeInputKind) -> Self {
        let [width, height] = source.resolution();
        if width == 0 || height == 0 || width.checked_mul(height) != Some(source.pixels().len()) {
            return Self::from_luma_with_kind(0, 0, Vec::new(), kind);
        }
        let mut luma: Vec<u8> = source
            .pixels()
            .iter()
            .map(|pixel| {
                let [r, g, b, _] = pixel.to_srgba_unmultiplied();
                match kind {
                    AiColorizeInputKind::Sana => {
                        (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b))
                            .round()
                            .clamp(0.0, 255.0) as u8
                    }
                    AiColorizeInputKind::LightV6 => {
                        (f32::from(r) * 0.299 + f32::from(g) * 0.587 + f32::from(b) * 0.114)
                            .round_ties_even()
                            .clamp(0.0, 255.0) as u8
                    }
                }
            })
            .collect();
        // Same sampling, alpha eligibility, clipping and 100% levels formula as
        // MangaJaNai's final_pipeline::apply_manga_levels. Sana uses BT.709.
        if kind == AiColorizeInputKind::Sana
            && let Some((black, white)) =
                crate::colorize::density_bounds_from_luma(&luma, |index| {
                    source.pixels()[index].a() >= 16
                })
        {
            for value in &mut luma {
                *value = (((f32::from(*value) - f32::from(black)) / f32::from(white - black))
                    .clamp(0.0, 1.0)
                    * 255.0)
                    .round() as u8;
            }
        }
        let (w, h) = match kind {
            AiColorizeInputKind::Sana => inference_dimensions(width, height),
            AiColorizeInputKind::LightV6 => (512, 512),
        };
        let resized = match kind {
            AiColorizeInputKind::Sana => resize_area(&luma, width, height, w, h),
            AiColorizeInputKind::LightV6 => resize_pillow_box(&luma, width, height, w, h),
        };
        Self::from_luma_with_kind(w, h, resized, kind)
    }

    fn from_luma(w: usize, h: usize, luma: Vec<u8>) -> Self {
        Self::from_luma_with_kind(w, h, luma, AiColorizeInputKind::Sana)
    }

    fn from_luma_with_kind(w: usize, h: usize, luma: Vec<u8>, kind: AiColorizeInputKind) -> Self {
        let mut hash = Sha256::new();
        if kind == AiColorizeInputKind::LightV6 {
            hash.update(b"light-v6-input-v1");
        }
        // Fixed-width little endian dimensions, independent of host usize size.
        hash.update((w as u64).to_le_bytes());
        hash.update((h as u64).to_le_bytes());
        hash.update(&luma);
        Self {
            kind,
            w,
            h,
            luma,
            digest: hash.finalize().into(),
        }
    }

    pub fn valid(&self) -> bool {
        self.w > 0
            && self.h > 0
            && self.w <= 1536
            && self.h <= 1536
            && self.w % 32 == 0
            && self.h % 32 == 0
            && self.w.checked_mul(self.h) == Some(self.luma.len())
    }
}

/// Python's round() uses ties to even, including 48 -> 64 and 80 -> 64.
pub fn model_dimensions(w: usize, h: usize) -> (usize, usize) {
    if w == 0 || h == 0 {
        return (0, 0);
    }
    let scale = (512.0 / w.min(h) as f64)
        .min(1536.0 / w.max(h) as f64)
        .min(1.0);
    let snap = |n: usize| ((n as f64 * scale / 32.0).round_ties_even().max(1.0) as usize) * 32;
    (snap(w), snap(h))
}

/// Keep common portrait/landscape pages at one token count for DirectML.
/// The upstream Python sizing remains available unchanged in model_dimensions.
pub fn inference_dimensions(w: usize, h: usize) -> (usize, usize) {
    let (w, h) = model_dimensions(w, h);
    match (w, h) {
        (512, 704..=832) => (512, 768),
        (704..=832, 512) => (768, 512),
        dimensions => dimensions,
    }
}

/// Exact rectangular pixel coverage (box/area), including noninteger ratios.
fn resize_area(src: &[u8], w: usize, h: usize, dw: usize, dh: usize) -> Vec<u8> {
    if (w, h) == (dw, dh) {
        return src.to_vec();
    }
    let sx = w as f64 / dw as f64;
    let sy = h as f64 / dh as f64;
    let mut output = vec![0; dw * dh];
    for y in 0..dh {
        let y0 = y as f64 * sy;
        let y1 = (y + 1) as f64 * sy;
        for x in 0..dw {
            let x0 = x as f64 * sx;
            let x1 = (x + 1) as f64 * sx;
            let mut sum = 0.0;
            for iy in y0.floor() as usize..(y1.ceil() as usize).min(h) {
                let wy = (y1.min((iy + 1) as f64) - y0.max(iy as f64)).max(0.0);
                for ix in x0.floor() as usize..(x1.ceil() as usize).min(w) {
                    let wx = (x1.min((ix + 1) as f64) - x0.max(ix as f64)).max(0.0);
                    sum += f64::from(src[iy * w + ix]) * wx * wy;
                }
            }
            output[y * dw + x] = (sum / (sx * sy)).round().clamp(0.0, 255.0) as u8;
        }
    }
    output
}

/// Center-sampled BOX weights, upper end included, with 22-bit pixel precision.
/// Independently implemented from the comparison preprocessing specification.
pub(super) fn pillow_box_coefficients(n: usize, dn: usize) -> Vec<(usize, Vec<i64>)> {
    let scale = n as f64 / dn as f64;
    let filterscale = scale.max(1.0);
    let support = 0.5 * filterscale;
    (0..dn)
        .map(|o| {
            let center = (o as f64 + 0.5) * scale;
            let xmin = (center - support + 0.5).trunc().max(0.0) as usize;
            let xmax = (center + support + 0.5).trunc().min(n as f64) as usize;
            let weights: Vec<f64> = (xmin..xmax)
                .map(|i| {
                    let t = (i as f64 - center + 0.5) / filterscale;
                    if t > -0.5 && t <= 0.5 { 1.0 } else { 0.0 }
                })
                .collect();
            let sum: f64 = weights.iter().sum();
            let fixed = weights
                .into_iter()
                .map(|k| {
                    let normalized = if sum == 0.0 { k } else { k / sum };
                    (0.5 + normalized * (1u64 << 22) as f64).trunc() as i64
                })
                .collect();
            (xmin, fixed)
        })
        .collect()
}

/// Horizontal then vertical, rounding to an intermediate u8 image between passes.
/// Pillow's size-dependent pass order is deliberately not reproduced.
/// This differs from exact area averaging even when both axes are downscaled.
fn resize_pillow_box(src: &[u8], w: usize, h: usize, dw: usize, dh: usize) -> Vec<u8> {
    let rounded = |sum: i64| ((sum + (1 << 21)) >> 22).clamp(0, 255) as u8;
    let horizontal = if w == dw {
        src.to_vec()
    } else {
        let coefficients = pillow_box_coefficients(w, dw);
        let mut pixels = vec![0; dw * h];
        for y in 0..h {
            for (x, (start, weights)) in coefficients.iter().enumerate() {
                let sum = weights
                    .iter()
                    .enumerate()
                    .map(|(i, k)| i64::from(src[y * w + start + i]) * k)
                    .sum();
                pixels[y * dw + x] = rounded(sum);
            }
        }
        pixels
    };
    if h == dh {
        return horizontal;
    }
    let coefficients = pillow_box_coefficients(h, dh);
    let mut pixels = vec![0; dw * dh];
    for (y, (start, weights)) in coefficients.iter().enumerate() {
        for x in 0..dw {
            let sum = weights
                .iter()
                .enumerate()
                .map(|(i, k)| i64::from(horizontal[(start + i) * dw + x]) * k)
                .sum();
            pixels[y * dw + x] = rounded(sum);
        }
    }
    pixels
}

#[cfg(test)]
mod sana_colorize_input_tests {
    use super::*;
    use eframe::egui::Color32;

    #[test]
    fn dimensions_match_python_ties_even_fixture() {
        // Evaluated independently with Python min(..., 1) / round(... / 32).
        for ((w, h), expected) in [
            ((1, 1), (32, 32)),
            ((48, 80), (64, 64)),
            ((80, 112), (64, 128)),
            ((512, 736), (512, 736)),
            ((1000, 1500), (512, 768)),
            ((4000, 1000), (1536, 384)),
            ((1000, 4000), (384, 1536)),
            ((200, 2000), (160, 1536)),
            ((511, 777), (512, 768)),
            ((1, 65536), (32, 1536)),
            ((65536, 1), (1536, 32)),
        ] {
            assert_eq!(model_dimensions(w, h), expected, "{w}x{h}");
        }
    }

    #[test]
    fn ai_colorize_inference_dimensions_normalize_only_common_page_shapes() {
        for (long, expected) in [
            (672, 672),
            (704, 768),
            (736, 768),
            (768, 768),
            (800, 768),
            (832, 768),
            (864, 864),
            (1536, 1536),
        ] {
            assert_eq!(inference_dimensions(512, long), (512, expected));
            assert_eq!(inference_dimensions(long, 512), (expected, 512));
            assert_eq!(model_dimensions(512, long), (512, long));
        }
        for (source, expected) in [
            ((0, 768), (0, 0)),
            ((768, 0), (0, 0)),
            ((512, 512), (512, 512)),
            ((1, 1), (32, 32)),
            ((1, 65536), (32, 1536)),
            ((65536, 1), (1536, 32)),
            ((480, 736), (480, 736)),
            ((1000, 1438), (512, 768)),
            ((1438, 1000), (768, 512)),
            ((512, 687), (512, 672)),
            ((512, 688), (512, 768)),
            ((512, 848), (512, 768)),
            ((512, 849), (512, 864)),
            ((1000, 4000), (384, 1536)),
            ((48, 80), (64, 64)),
        ] {
            assert_eq!(
                inference_dimensions(source.0, source.1),
                expected,
                "{source:?}"
            );
        }
    }

    #[test]
    fn ai_colorize_input_digest_uses_normalized_dimensions_and_resized_pixels() {
        let source = ColorImage::new(
            [512, 736],
            (0..512 * 736)
                .map(|i| Color32::from_gray(if i / 512 < 368 { 0 } else { 255 }))
                .collect(),
        );
        let input = SanaInput::from_edit_result(&source);
        assert!(input.valid());
        assert_eq!((input.w, input.h), (512, 768));
        let mut expected_luma = vec![0; 512 * 384];
        expected_luma.extend(vec![255; 512 * 384]);
        assert_eq!(input, SanaInput::from_luma(512, 768, expected_luma));
        assert_eq!(input, SanaInput::from_edit_result(&source));
        assert_ne!(
            input.digest,
            SanaInput::from_luma(
                512,
                736,
                source.pixels().iter().map(|pixel| pixel.r()).collect(),
            )
            .digest
        );
    }

    #[test]
    fn area_averages_instead_of_sampling_and_preserves_constant() {
        assert_eq!(resize_area(&[0, 0, 255, 255], 4, 1, 2, 1), vec![0, 255]);
        assert_eq!(resize_area(&[0, 255, 0], 3, 1, 2, 1), vec![85, 85]);
        assert_eq!(resize_area(&[77; 15], 3, 5, 32, 32), vec![77; 1024]);
    }

    #[test]
    fn density_is_fixed_full_strength_and_alpha_masks_bounds() {
        let source = ColorImage::new(
            [32, 32],
            (0..1024)
                .map(|i| Color32::from_gray(if i % 2 == 0 { 40 } else { 220 }))
                .collect(),
        );
        let input = SanaInput::from_edit_result(&source);
        assert!(input.valid());
        assert!(
            input
                .luma
                .iter()
                .enumerate()
                .all(|(i, v)| *v == if i % 2 == 0 { 0 } else { 255 })
        );
        let mut transparent = source.clone();
        transparent.pixels_mut()[0] = Color32::TRANSPARENT;
        assert_eq!(SanaInput::from_edit_result(&transparent).luma[1], 255);
    }

    #[test]
    fn light_v6_preserves_released_sana_bt709_and_digest_fixture() {
        // Too few eligible pixels for density normalization: pure red -> 54.
        let source = ColorImage::filled([1, 1], Color32::RED);
        let input = SanaInput::from_edit_result(&source);
        assert_eq!(input.luma, vec![54; 1024]);
        let hex: String = input
            .digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        // hashlib.sha256(struct.pack('<QQ',32,32)+bytes([54])*1024).
        assert_eq!(
            hex,
            "47decf02a0b0798fa193d17c1d36579bf18aa5d9e67928f85e59b71e38ae5c50"
        );
        assert_eq!(input, SanaInput::from_edit_result(&source));
        assert_ne!(
            input.digest,
            SanaInput::from_edit_result(&ColorImage::filled([1, 1], Color32::BLUE)).digest
        );
    }

    #[test]
    fn light_v6_square_bt601_without_density_correction() {
        for size in [[1, 1], [32, 64], [128, 32], [1024, 512]] {
            for (pixel, expected) in [
                (Color32::RED, 76),
                (Color32::GREEN, 150),
                (Color32::BLUE, 29),
                (Color32::from_gray(40), 40),
                (Color32::from_gray(220), 220),
            ] {
                let input = SanaInput::from_edit_result_with_kind(
                    &ColorImage::filled(size, pixel),
                    AiColorizeInputKind::LightV6,
                );
                assert!(input.valid());
                assert_eq!((input.w, input.h), (512, 512));
                assert!(input.luma.iter().all(|&v| v == expected));
            }
        }
        let source = ColorImage::new(
            [1024, 512],
            (0..1024 * 512)
                .map(|i| Color32::from_gray(if i % 2 == 0 { 40 } else { 220 }))
                .collect(),
        );
        let input = SanaInput::from_edit_result_with_kind(&source, AiColorizeInputKind::LightV6);
        assert_eq!(input.luma, vec![130; 512 * 512]);
        // A noninteger ratio distinguishes BOX center sampling from area averaging.
        let source = ColorImage::new(
            [768, 512],
            (0..768 * 512)
                .map(|i| Color32::from_gray(if i % 3 == 2 { 220 } else { 40 }))
                .collect(),
        );
        let input = SanaInput::from_edit_result_with_kind(&source, AiColorizeInputKind::LightV6);
        assert!(
            input
                .luma
                .iter()
                .enumerate()
                .all(|(i, &v)| v == if i % 2 == 0 { 40 } else { 220 })
        );
    }

    fn light_v6_pattern(w: usize, h: usize) -> Vec<u8> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| ((x * 37 + y * 91 + ((x * y) % 13) * 7) % 256) as u8))
            .collect()
    }

    #[test]
    fn light_v6_pillow_box_noninteger_two_pass_exact_pixels() {
        let expected = [
            107, 125, 151, 102, 140, 122, 149, 100, 134, 104, 141, 139, 113, 130, 110, 165, 106,
            116, 137, 127, 146, 132, 134, 153, 115, 133, 125, 116, 106, 135, 151, 141, 103, 122,
            134, 118, 149, 113, 102, 116, 118, 139, 150, 163, 127, 101, 114, 132, 125, 156, 81,
            140, 102, 128, 133, 116, 157, 97, 124, 135, 155, 117, 100, 140, 124, 129, 112, 129,
            152, 113, 111, 148, 107, 110, 108, 145, 123, 149, 101, 127, 144, 147, 126, 124, 151,
            133, 153, 115, 105, 121, 122, 113, 131, 121, 142, 132, 123, 123, 111, 101, 120, 139,
            122, 107, 138, 130, 133, 104, 135, 156, 138, 123, 144, 147, 102, 121, 113, 116, 155,
            122, 117, 122, 127, 132, 86, 91, 124, 155, 104, 108, 171, 137, 158, 163, 140, 133, 148,
            155, 124, 121, 137, 152, 150, 90, 105, 113, 139, 107, 123, 110, 136, 133, 92, 122, 133,
            149, 130, 131, 145, 118, 120, 135, 118, 141, 157, 143, 129, 153, 126, 128, 111, 152,
            126, 147, 164, 121, 123, 144, 127, 111, 161, 106, 112, 109, 130, 132, 143, 139, 162,
            139, 143, 120, 131, 164, 112, 144, 92, 125, 130, 104, 146, 123, 99, 149, 107, 115, 141,
            109, 125, 112, 138, 135, 122, 130, 98, 153, 111, 156, 96, 150, 137,
        ];
        assert_eq!(
            resize_pillow_box(&light_v6_pattern(53, 41), 53, 41, 17, 13),
            expected
        );
    }

    #[test]
    fn light_v6_pillow_box_vertical_only_exact_pixels() {
        let expected = [
            46, 86, 127, 167, 80, 120, 161, 73, 114, 154, 67, 107, 148, 102, 160, 133, 106, 133,
            161, 134, 131, 189, 131, 159, 132, 104, 117, 64, 140, 124, 72, 230, 132, 34, 192, 94,
            169, 154, 101, 171, 132, 131, 92, 91, 135, 179, 223, 139, 55, 53, 143, 141,
        ];
        assert_eq!(
            resize_pillow_box(&light_v6_pattern(13, 9), 13, 9, 13, 4),
            expected
        );
    }

    #[test]
    fn light_v6_pillow_box_portrait_differs_from_sana_area_average() {
        let source = light_v6_pattern(848, 1200);
        let output = resize_pillow_box(&source, 848, 1200, 512, 512);
        assert_eq!(output.len(), 512 * 512);
        assert_ne!(output, resize_area(&source, 848, 1200, 512, 512));
    }

    #[test]
    fn light_v6_pillow_box_spread_exact_digest() {
        let output = resize_pillow_box(&light_v6_pattern(1696, 1200), 1696, 1200, 512, 512);
        assert_eq!(
            format!("{:x}", Sha256::digest(output)),
            "5f6af5fc50c122fcaddadf923bf4f814fbcb33d7478090986e2452facdd00dbb"
        );
    }

    #[test]
    fn light_v6_pillow_box_luma_float32_ties_even() {
        // float32 BT.601 blue 250 is exactly 28.5: tie rounds down to even 28.
        let source = ColorImage::filled([1, 1], Color32::from_rgb(0, 0, 250));
        let input = SanaInput::from_edit_result_with_kind(&source, AiColorizeInputKind::LightV6);
        assert_eq!(input.luma, vec![28; 512 * 512]);
    }

    #[test]
    fn light_v6_digest_has_kind_and_fixed_prefix() {
        let luma = vec![76; 512 * 512];
        let sana = SanaInput::from_luma(512, 512, luma.clone());
        let v6 =
            SanaInput::from_luma_with_kind(512, 512, luma.clone(), AiColorizeInputKind::LightV6);
        let mut expected = Sha256::new();
        expected.update(b"light-v6-input-v1");
        expected.update(512u64.to_le_bytes());
        expected.update(512u64.to_le_bytes());
        expected.update(luma);
        assert_eq!(v6.digest, <[u8; 32]>::from(expected.finalize()));
        assert_ne!(sana.digest, v6.digest);
        assert!(
            !SanaInput::from_edit_result_with_kind(
                &ColorImage::new([0, 0], vec![]),
                AiColorizeInputKind::LightV6
            )
            .valid()
        );
    }
}
