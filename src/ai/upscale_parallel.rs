//! Disjoint row bands for upscale CPU work. Tile submission order stays serial.

use rayon::prelude::*;

use super::{
    TILE_OVERLAP, TileOutput, TileRect, sample_tile_channel, target_pixel_to_full, target_span_end,
    target_span_start,
};

const ROWS_PER_BAND: usize = 16;

#[allow(clippy::too_many_arguments)]
pub(super) fn blend_tile(
    pool: Option<&rayon::ThreadPool>,
    accum_r: &mut [f32],
    accum_g: &mut [f32],
    accum_b: &mut [f32],
    accum_w: &mut [f32],
    out_w: u32,
    out_h: u32,
    tile_out: &TileOutput,
    tile: &TileRect,
    scale: u32,
    img_w: u32,
    img_h: u32,
    full_out_w: u32,
    full_out_h: u32,
) {
    let tw = tile_out.width as usize;
    let th = tile_out.height as usize;
    let is_first_x = tile.x == 0;
    let is_first_y = tile.y == 0;
    let is_last_x = tile.x + tile.w >= img_w;
    let is_last_y = tile.y + tile.h >= img_h;
    let ramp = (TILE_OVERLAP * scale) as f32;
    let tile_full_x0 = tile.x as f64 * scale as f64;
    let tile_full_y0 = tile.y as f64 * scale as f64;
    let tile_full_x1 = tile_full_x0 + tile_out.width as f64;
    let tile_full_y1 = tile_full_y0 + tile_out.height as f64;
    let target_x0 = target_span_start(tile_full_x0, out_w, full_out_w);
    let target_y0 = target_span_start(tile_full_y0, out_h, full_out_h);
    let target_x1 = target_span_end(tile_full_x1, out_w, full_out_w);
    let target_y1 = target_span_end(tile_full_y1, out_h, full_out_h);
    if out_w == 0 || target_y0 == target_y1 {
        return;
    }
    let direct = out_w == full_out_w && out_h == full_out_h;
    let row_width = out_w as usize;
    let active = target_y0 * row_width..target_y1 * row_width;
    let accum_r = &mut accum_r[active.clone()];
    let accum_g = &mut accum_g[active.clone()];
    let accum_b = &mut accum_b[active.clone()];
    let accum_w = &mut accum_w[active];

    // Both execution paths use this body. Only whole rows are split, so every
    // pixel retains the original weight arithmetic and tile addition order.
    let blend_rows =
        |first_y: usize, r: &mut [f32], g: &mut [f32], b: &mut [f32], w: &mut [f32]| {
            for row in 0..r.len() / row_width {
                let dy = first_y + row;
                let full_y = target_pixel_to_full(dy, out_h, full_out_h);
                let sy = full_y - tile_full_y0 as f32;
                if !(0.0..=(th.saturating_sub(1) as f32)).contains(&sy) {
                    continue;
                }
                let dist_top = if is_first_y { ramp } else { sy };
                let dist_bot = if is_last_y {
                    ramp
                } else {
                    th.saturating_sub(1) as f32 - sy
                };
                let wy = (dist_top.min(dist_bot) / ramp).clamp(1e-4, 1.0);
                for dx in target_x0..target_x1 {
                    let full_x = target_pixel_to_full(dx, out_w, full_out_w);
                    let sx = full_x - tile_full_x0 as f32;
                    if !(0.0..=(tw.saturating_sub(1) as f32)).contains(&sx) {
                        continue;
                    }
                    let dist_left = if is_first_x { ramp } else { sx };
                    let dist_right = if is_last_x {
                        ramp
                    } else {
                        tw.saturating_sub(1) as f32 - sx
                    };
                    let wx = (dist_left.min(dist_right) / ramp).clamp(1e-4, 1.0);
                    let weight = wx * wy;
                    let dst_idx = row * row_width + dx;
                    if direct {
                        // At 1:1 both sample fractions are zero. Read the integer
                        // sample without touching the three zero-weight neighbors.
                        let src_idx = sy as usize * tw + sx as usize;
                        let plane = tw * th;
                        r[dst_idx] += tile_out.data[src_idx] * weight;
                        g[dst_idx] += tile_out.data[plane + src_idx] * weight;
                        b[dst_idx] += tile_out.data[2 * plane + src_idx] * weight;
                    } else {
                        r[dst_idx] += sample_tile_channel(tile_out, 0, sx, sy) * weight;
                        g[dst_idx] += sample_tile_channel(tile_out, 1, sx, sy) * weight;
                        b[dst_idx] += sample_tile_channel(tile_out, 2, sx, sy) * weight;
                    }
                    w[dst_idx] += weight;
                }
            }
        };

    if let Some(pool) = pool {
        let band_pixels = row_width * ROWS_PER_BAND;
        pool.install(|| {
            accum_r
                .par_chunks_mut(band_pixels)
                .zip(accum_g.par_chunks_mut(band_pixels))
                .zip(accum_b.par_chunks_mut(band_pixels))
                .zip(accum_w.par_chunks_mut(band_pixels))
                .enumerate()
                .for_each(|(band, (((r, g), b), w))| {
                    blend_rows(target_y0 + band * ROWS_PER_BAND, r, g, b, w);
                });
        });
    } else {
        blend_rows(target_y0, accum_r, accum_g, accum_b, accum_w);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn finalize(
    pool: Option<&rayon::ThreadPool>,
    r: &[f32],
    g: &[f32],
    b: &[f32],
    w: &[f32],
    alpha: Option<&[u8]>,
    out_w: u32,
    out_h: u32,
) -> Vec<egui::Color32> {
    let row_width = out_w as usize;
    let mut pixels = vec![egui::Color32::TRANSPARENT; row_width * out_h as usize];
    if pixels.is_empty() {
        return pixels;
    }
    let finalize_rows = |start: usize, output: &mut [egui::Color32]| {
        for (offset, pixel) in output.iter_mut().enumerate() {
            let i = start + offset;
            let weight = w[i].max(1e-6);
            let red = (r[i] / weight).clamp(0.0, 255.0) as u8;
            let green = (g[i] / weight).clamp(0.0, 255.0) as u8;
            let blue = (b[i] / weight).clamp(0.0, 255.0) as u8;
            let a = alpha.map_or(255, |v| v[i]);
            *pixel = egui::Color32::from_rgba_unmultiplied(red, green, blue, a);
        }
    };
    if let Some(pool) = pool {
        let band_pixels = row_width * ROWS_PER_BAND;
        pool.install(|| {
            pixels
                .par_chunks_mut(band_pixels)
                .enumerate()
                .for_each(|(band, output)| finalize_rows(band * band_pixels, output));
        });
    } else {
        finalize_rows(0, &mut pixels);
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_serial_parallel(scale: u32, target: (u32, u32)) {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(3)
            .build()
            .unwrap();
        let (img_w, img_h) = (81, 75);
        let len = target.0 as usize * target.1 as usize;
        let mut serial = [
            vec![0.0; len],
            vec![0.0; len],
            vec![0.0; len],
            vec![0.0; len],
        ];
        let mut parallel = serial.clone();
        // Partial bottom/right tiles and overlap in both axes, including bands
        // which start at a nonzero output row.
        for y in [0, 32] {
            for x in [0, 32] {
                let tile = TileRect {
                    x,
                    y,
                    w: 64.min(img_w - x),
                    h: 64.min(img_h - y),
                };
                let width = tile.w * scale;
                let height = tile.h * scale;
                let plane = width as usize * height as usize;
                let tile_out = TileOutput {
                    data: (0..3 * plane)
                        .map(|i| ((i * 37 + x as usize * 11 + y as usize) % 2041) as f32 / 8.0)
                        .collect(),
                    width,
                    height,
                };
                for (handle, accum) in [(None, &mut serial), (Some(&pool), &mut parallel)] {
                    let [r, g, b, w] = accum;
                    blend_tile(
                        handle,
                        r,
                        g,
                        b,
                        w,
                        target.0,
                        target.1,
                        &tile_out,
                        &tile,
                        scale,
                        img_w,
                        img_h,
                        img_w * scale,
                        img_h * scale,
                    );
                }
            }
        }
        for (expected, actual) in serial.iter().zip(&parallel) {
            assert_eq!(
                expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                actual.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
            );
        }
        let alpha: Vec<_> = (0..len).map(|i| (i % 256) as u8).collect();
        for alpha in [None, Some(alpha.as_slice())] {
            let [r, g, b, w] = &serial;
            let expected = finalize(None, r, g, b, w, alpha, target.0, target.1);
            let actual = finalize(Some(&pool), r, g, b, w, alpha, target.0, target.1);
            assert_eq!(expected, actual);
        }
    }

    #[test]
    fn upscale_926_parallel_rows_match_serial_full_size() {
        for scale in [1, 2, 4] {
            check_serial_parallel(scale, (81 * scale, 75 * scale));
        }
    }

    #[test]
    fn upscale_926_parallel_rows_match_serial_shrink() {
        for scale in [1, 2, 4] {
            check_serial_parallel(scale, (53, 49));
            // Width alone matching the full size must still use bilinear.
            check_serial_parallel(scale, (81 * scale, 49));
        }
    }

    #[test]
    fn upscale_926_finalize_preserves_scalar_formula_and_alpha() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .build()
            .unwrap();
        let (width, height) = (17, 39);
        let len = width as usize * height as usize;
        let r: Vec<_> = (0..len).map(|i| i as f32 * 1.125 - 32.0).collect();
        let g: Vec<_> = r.iter().rev().copied().collect();
        let b = vec![127.75; len];
        let w: Vec<_> = (0..len).map(|i| (i % 7) as f32 / 3.0).collect();
        let alpha: Vec<_> = (0..len).map(|i| (i % 256) as u8).collect();
        let expected: Vec<_> = (0..len)
            .map(|i| {
                let weight = w[i].max(1e-6);
                egui::Color32::from_rgba_unmultiplied(
                    (r[i] / weight).clamp(0.0, 255.0) as u8,
                    (g[i] / weight).clamp(0.0, 255.0) as u8,
                    (b[i] / weight).clamp(0.0, 255.0) as u8,
                    alpha[i],
                )
            })
            .collect();
        assert_eq!(
            expected,
            finalize(Some(&pool), &r, &g, &b, &w, Some(&alpha), width, height)
        );
    }
}
