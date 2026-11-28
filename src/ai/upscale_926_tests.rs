//! Stage-0 CPU reference and seam coverage. No AiRuntime or GPU is constructed.
use super::*;

fn fake_raw(input: &ndarray::Array4<f32>, scale: u32) -> (Vec<i64>, Vec<f32>) {
    let h = input.shape()[2] * scale as usize;
    let w = input.shape()[3] * scale as usize;
    let mut raw = vec![0.0; 3 * w * h];
    for c in 0..3 {
        for y in 0..h {
            for x in 0..w {
                let base = input[[0, c, y / scale as usize, x / scale as usize]];
                let pattern = ((x * 7 + y * 11 + c * 31) % 17) as f32 / 16.0;
                raw[c * w * h + y * w + x] = base * 0.75 + pattern * 0.25;
            }
        }
    }
    (vec![1, 3, h as i64, w as i64], raw)
}

fn fake_infer(
    input: ndarray::Array4<f32>,
    scale: u32,
    cw: usize,
    ch: usize,
) -> Result<(TileOutput, InferBreakdown), AiError> {
    let (shape, raw) = fake_raw(&input, scale);
    let (output, post_copy_ms) = build_tile_output(&raw, &shape, cw, ch)?;
    Ok((
        output,
        InferBreakdown {
            route: "dml",
            post_copy_ms,
            ..Default::default()
        },
    ))
}

fn input_image(w: u32, h: u32, alpha: bool) -> image::DynamicImage {
    let rgba = image::RgbaImage::from_fn(w, h, |x, y| {
        image::Rgba([
            ((x * 17 + y * 3) % 256) as u8,
            ((x * 5 + y * 23) % 256) as u8,
            ((x * 31 + y * 11) % 256) as u8,
            if alpha {
                ((x * 13 + y * 7) % 256) as u8
            } else {
                255
            },
        ])
    });
    if alpha {
        image::DynamicImage::ImageRgba8(rgba)
    } else {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(rgba).to_rgb8())
    }
}

fn cpu_pipeline(
    input: &image::DynamicImage,
    scale: u32,
    tile_size: u32,
    max_dim: Option<u32>,
    perf: bool,
    cancel: &Arc<AtomicBool>,
    progress: Option<&dyn Fn(usize, usize)>,
) -> Result<(UpscaledImage, UpscaleTimings), AiError> {
    let start = std::time::Instant::now();
    run_tiled_pipeline(
        input,
        cancel,
        ModelKind::UpscaleRealEsrganAnime6B,
        scale,
        tile_size,
        max_dim,
        progress,
        PipelinePrep {
            t_all: start,
            t_prep: start,
            route: "dml",
            scale_detect_ms: 0.0,
            scale_detect_hit: true,
        },
        perf,
        |tile, cw, ch, _, _| fake_infer(tile, scale, cw, ch),
        |_, _| {},
    )
}

// Serial reference: preserve pre-stage-1 blend math and final conversion below.
// It intentionally does not call run_tiled_pipeline or the production blend.
fn serial_reference(
    input: &image::DynamicImage,
    scale: u32,
    tile_size: u32,
    max_dim: Option<u32>,
) -> egui::ColorImage {
    let (iw, ih) = (input.width(), input.height());
    let (fw, fh) = (iw * scale, ih * scale);
    let (ow, oh) = max_dim.map_or((fw, fh), |m| {
        upscale_target_size_for_max_dim(iw, ih, scale, m)
    });
    let rgb = input.to_rgb8();
    let alpha = if input.color().has_alpha() {
        let rgba = input.to_rgba8();
        if rgba.pixels().any(|p| p.0[3] < 255) {
            let plane = image::GrayImage::from_raw(iw, ih, rgba.pixels().map(|p| p.0[3]).collect())
                .unwrap();
            Some(
                image::imageops::resize(&plane, ow, oh, image::imageops::FilterType::Lanczos3)
                    .into_raw(),
            )
        } else {
            None
        }
    } else {
        None
    };
    let len = (ow * oh) as usize;
    let (mut r, mut g, mut b, mut w) = (
        vec![0.0; len],
        vec![0.0; len],
        vec![0.0; len],
        vec![0.0; len],
    );
    for tile in compute_tiles(iw, ih, tile_size, TILE_OVERLAP) {
        let (out, _) = fake_infer(
            extract_tile(&rgb, &tile, tile_size),
            scale,
            (tile.w * scale) as usize,
            (tile.h * scale) as usize,
        )
        .unwrap();
        reference::blend_tile(
            &mut r, &mut g, &mut b, &mut w, ow, oh, &out, &tile, scale, iw, ih, fw, fh,
        );
    }
    let pixels = (0..len)
        .map(|i| {
            let weight = w[i].max(1e-6);
            egui::Color32::from_rgba_unmultiplied(
                (r[i] / weight).clamp(0.0, 255.0) as u8,
                (g[i] / weight).clamp(0.0, 255.0) as u8,
                (b[i] / weight).clamp(0.0, 255.0) as u8,
                alpha.as_ref().map_or(255, |v| v[i]),
            )
        })
        .collect();
    egui::ColorImage::new([ow as usize, oh as usize], pixels)
}

#[test]
fn upscale_926_cpu_pipeline_dimensions_pixels_and_perf() {
    for (w, h, scale, alpha, max_dim) in [
        (91, 27, 2, false, None), // Multiple tiles; incomplete height and padding.
        (91, 27, 4, true, None),
        (91, 77, 2, true, Some(83)),
        (91, 77, 4, true, Some(83)),
        (13, 7, 2, false, None), // Single small tile, both axes padded.
        (13, 7, 4, true, None),
        (65, 39, 1, true, None), // Denoise-shaped output.
    ] {
        let input = input_image(w, h, alpha);
        let reference = serial_reference(&input, scale, 64, max_dim);
        let cancel = Arc::new(AtomicBool::new(false));
        for perf in [false, true] {
            let (result, timings) =
                cpu_pipeline(&input, scale, 64, max_dim, perf, &cancel, None).unwrap();
            assert_eq!(result.image.size, reference.size);
            assert_eq!(
                result.image.pixels, reference.pixels,
                "{w}x{h}, scale={scale}, alpha={alpha}, capped={max_dim:?}, perf={perf}"
            );
            assert_eq!(
                timings.tiles.len(),
                compute_tiles(w, h, 64, TILE_OVERLAP).len()
            );
            assert_eq!(result.used_upscale, scale > 1);
        }
    }
}

#[test]
fn upscale_926_cpu_cancel_at_each_tile_boundary() {
    let input = input_image(91, 77, true);
    let total = compute_tiles(91, 77, 64, TILE_OVERLAP).len();
    for after in 0..total {
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = |done, _| {
            if done == after {
                cancel.store(true, Ordering::Relaxed);
            }
        };
        assert!(matches!(
            cpu_pipeline(&input, 2, 64, None, false, &cancel, Some(&progress)),
            Err(AiError::Cancelled)
        ));
    }
}

#[test]
fn upscale_926_cpu_inference_error_joins_blender() {
    let input = input_image(91, 77, false);
    let cancel = Arc::new(AtomicBool::new(false));
    let start = std::time::Instant::now();
    let result = run_tiled_pipeline(
        &input,
        &cancel,
        ModelKind::UpscaleRealEsrganAnime6B,
        2,
        64,
        None,
        None,
        PipelinePrep {
            t_all: start,
            t_prep: start,
            route: "dml",
            scale_detect_ms: 0.0,
            scale_detect_hit: true,
        },
        false,
        |tile, cw, ch, idx, _| {
            if idx == 1 {
                Err(AiError::Ort("fake inference failure".into()))
            } else {
                fake_infer(tile, 2, cw, ch)
            }
        },
        |_, _| {},
    );
    assert!(
        matches!(result, Err(AiError::Ort(ref message)) if message == "fake inference failure")
    );
}

#[test]
fn upscale_926_unaccounted_formula_excludes_nested_and_parallel_work() {
    let mut tile = TileTiming {
        route: "trt",
        extract_ms: 1.0,
        shm_write_ms: 2.0,
        ipc_roundtrip_ms: 10.0,
        shm_read_ms: 3.0,
        post_copy_ms: 4.0,
        send_wait_ms: 5.0,
        progress_ms: 6.0,
        tensor_build_ms: 100.0,
        session_run_ms: 200.0,
        tensor_extract_ms: 300.0,
        blend_ms: 999.0,
        worker_tensor_build_ms: Some(100.0),
        worker_session_run_ms: Some(200.0),
        read_input_ms: Some(500.0),
        extract_and_write_ms: Some(600.0),
        ..Default::default()
    };
    assert_eq!(tile.accounted_ms(), 31.0);
    tile.model_load_ms = 7.0;
    assert_eq!(tile.accounted_ms(), 38.0);
    tile.model_load_ms = 0.0;
    assert_eq!(
        upscale_unaccounted_ms(100.0, 10.0, 2.0, tile.accounted_ms(), 3.0, 4.0, 5.0),
        45.0
    );
    tile.route = "trt_fallback_dml";
    assert_eq!(tile.accounted_ms(), 631.0); // failed TRT + all local DML, once.
    assert_eq!(
        upscale_unaccounted_ms(100.0, 10.0, 2.0, tile.accounted_ms(), 3.0, 4.0, 5.0),
        -555.0
    );
    tile.route = "dml";
    tile.shm_write_ms = 0.0;
    tile.ipc_roundtrip_ms = 0.0;
    tile.shm_read_ms = 0.0;
    assert_eq!(tile.accounted_ms(), 616.0);
}

mod reference {
    use super::*;
    pub(super) fn blend_tile(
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

        // ランプ幅（モデル出力ピクセル単位）
        let ramp = (TILE_OVERLAP * scale) as f32;

        let tile_full_x0 = tile.x as f64 * scale as f64;
        let tile_full_y0 = tile.y as f64 * scale as f64;
        let tile_full_x1 = tile_full_x0 + tile_out.width as f64;
        let tile_full_y1 = tile_full_y0 + tile_out.height as f64;
        let target_x0 = target_span_start(tile_full_x0, out_w, full_out_w);
        let target_y0 = target_span_start(tile_full_y0, out_h, full_out_h);
        let target_x1 = target_span_end(tile_full_x1, out_w, full_out_w);
        let target_y1 = target_span_end(tile_full_y1, out_h, full_out_h);

        for dy in target_y0..target_y1 {
            let full_y = target_pixel_to_full(dy, out_h, full_out_h);
            let sy = full_y - tile_full_y0 as f32;
            if !(0.0..=(th.saturating_sub(1) as f32)).contains(&sy) {
                continue;
            }

            // Y方向の辺からの距離
            let dist_top = if is_first_y { ramp } else { sy as f32 };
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

                // X方向の辺からの距離
                let dist_left = if is_first_x { ramp } else { sx as f32 };
                let dist_right = if is_last_x {
                    ramp
                } else {
                    tw.saturating_sub(1) as f32 - sx
                };
                let wx = (dist_left.min(dist_right) / ramp).clamp(1e-4, 1.0);

                let weight = wx * wy;
                let dst_idx = dy * out_w as usize + dx;

                accum_r[dst_idx] += sample_tile_channel(tile_out, 0, sx, sy) * weight;
                accum_g[dst_idx] += sample_tile_channel(tile_out, 1, sx, sy) * weight;
                accum_b[dst_idx] += sample_tile_channel(tile_out, 2, sx, sy) * weight;
                accum_w[dst_idx] += weight;
            }
        }
    }

    fn target_span_start(full_coord: f64, target_dim: u32, full_dim: u32) -> usize {
        let scaled = full_coord * target_dim as f64 / full_dim.max(1) as f64;
        ((scaled.floor() as i64) - 1).clamp(0, target_dim as i64) as usize
    }

    fn target_span_end(full_coord: f64, target_dim: u32, full_dim: u32) -> usize {
        let scaled = full_coord * target_dim as f64 / full_dim.max(1) as f64;
        ((scaled.ceil() as i64) + 1).clamp(0, target_dim as i64) as usize
    }

    fn target_pixel_to_full(target_pos: usize, target_dim: u32, full_dim: u32) -> f32 {
        ((target_pos as f64 + 0.5) * full_dim.max(1) as f64 / target_dim.max(1) as f64 - 0.5) as f32
    }

    fn sample_tile_channel(tile_out: &TileOutput, channel: usize, x: f32, y: f32) -> f32 {
        let w = tile_out.width as usize;
        let h = tile_out.height as usize;
        debug_assert!(w > 0 && h > 0);
        let plane_size = w * h;
        let plane = channel.min(2) * plane_size;

        let x0 = x.floor().clamp(0.0, (w - 1) as f32) as usize;
        let y0 = y.floor().clamp(0.0, (h - 1) as f32) as usize;
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let fx = (x - x0 as f32).clamp(0.0, 1.0);
        let fy = (y - y0 as f32).clamp(0.0, 1.0);

        let idx = |px: usize, py: usize| plane + py * w + px;
        let v00 = tile_out.data[idx(x0, y0)];
        let v10 = tile_out.data[idx(x1, y0)];
        let v01 = tile_out.data[idx(x0, y1)];
        let v11 = tile_out.data[idx(x1, y1)];
        let top = v00 + (v10 - v00) * fx;
        let bottom = v01 + (v11 - v01) * fx;
        top + (bottom - top) * fy
    }
}
