//! Content-addressed model input, built once at the edit boundary on a worker.
use eframe::egui::ColorImage;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SanaInput {
    pub w: usize,
    pub h: usize,
    pub luma: Vec<u8>,
    pub digest: [u8; 32],
}

impl SanaInput {
    pub fn from_edit_result(source: &ColorImage) -> Self {
        let [width, height] = source.resolution();
        if width == 0 || height == 0 || width.checked_mul(height) != Some(source.pixels().len()) {
            return Self::from_luma(0, 0, Vec::new());
        }
        let mut luma: Vec<u8> = source
            .pixels()
            .iter()
            .map(|pixel| {
                let [r, g, b, _] = pixel.to_srgba_unmultiplied();
                (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b))
                    .round()
                    .clamp(0.0, 255.0) as u8
            })
            .collect();
        // Same sampling, alpha eligibility, clipping and 100% levels formula as
        // MangaJaNai's final_pipeline::apply_manga_levels. Sana uses BT.709.
        if let Some((black, white)) = crate::colorize::density_bounds_from_luma(&luma, |index| {
            source.pixels()[index].a() >= 16
        }) {
            for value in &mut luma {
                *value = (((f32::from(*value) - f32::from(black)) / f32::from(white - black))
                    .clamp(0.0, 1.0)
                    * 255.0)
                    .round() as u8;
            }
        }
        let (w, h) = inference_dimensions(width, height);
        Self::from_luma(w, h, resize_area(&luma, width, height, w, h))
    }

    fn from_luma(w: usize, h: usize, luma: Vec<u8>) -> Self {
        let mut hash = Sha256::new();
        // Fixed-width little endian dimensions, independent of host usize size.
        hash.update((w as u64).to_le_bytes());
        hash.update((h as u64).to_le_bytes());
        hash.update(&luma);
        Self {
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
    fn bt709_and_digest_fixture() {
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
}
