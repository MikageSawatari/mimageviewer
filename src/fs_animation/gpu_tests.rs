//! §1.1082: isolated measurements through the product decode and texture paths.
//! No App, settings, user profile, window, or desktop input is used.

use super::*;
use crate::canonical_image_loader::{
    AnimationPolicy, CanonicalDecodeOptions, CanonicalImageDecode, CanonicalImageSource, RawStage,
    decode_canonical_image,
};
use crate::egui037_stage4_gpu_tests::OffscreenGpu;
use serde_json::{Value, json};
use std::path::PathBuf;

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn decode_measurement(
    started_at: Instant,
    elapsed: Duration,
    frames: &[(egui::ColorImage, f64)],
    stats: &AnimationDecodeStats,
) -> Value {
    let [w, h] = frames
        .first()
        .expect("animated fixture has frames")
        .0
        .resolution();
    json!({
        "ms": ms(elapsed),
        "frames": frames.len(),
        "first_frame_ms": stats.first_frame_at.map(|at| ms(at.duration_since(started_at))),
        "second_frame_ms": stats.second_frame_at.map(|at| ms(at.duration_since(started_at))),
        "decode_iter_ms": ms(stats.decode_iter),
        "convert_ms": ms(stats.convert),
        "source_dims": stats.source_dims,
        "frame_dims": stats.frame_dims,
        "w": w,
        "h": h,
    })
}

fn emit(file: &Path, phase: &str, repeat: usize, repeats: usize, mut fields: Value) {
    fields["file"] = json!(file.file_name().unwrap().to_string_lossy());
    fields["phase"] = json!(phase);
    if repeats > 1 {
        fields["repeat"] = json!(repeat);
    }
    println!("MEASURE1082 {fields}");
}

fn wait_for_upload(gpu: &OffscreenGpu) {
    gpu.queue.submit([]);
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("§1.1082 GPU upload completion");
}

fn warm_up(gpu: &mut OffscreenGpu) {
    let ctx = egui::Context::default();
    // Context::default also queues an empty font atlas; this test uploads only frames.
    ctx.tex_manager().write().take_delta().clear();
    let loaded = load_animation_textures(
        &ctx,
        0,
        vec![(egui::ColorImage::filled([2, 2], egui::Color32::WHITE), 0.1)],
    );
    let mut delta = ctx.tex_manager().write().take_delta();
    for (texture, _) in &loaded.textures {
        for change in &delta.set[&texture.id()] {
            gpu.renderer
                .update_texture(&gpu.device, &gpu.queue, texture.id(), change);
        }
    }
    wait_for_upload(gpu);
    for (texture, _) in &loaded.textures {
        gpu.renderer.free_texture(&texture.id());
    }
    delta.clear();
}

#[test]
#[ignore = "§1.1082 measurement; needs generated fixtures and a GPU"]
fn measure_1082_animated_decode_and_upload() {
    let fixture_dir = std::env::var_os("MIV_1082_FIXTURE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/anim-webp-1082"));
    let generate_hint = "run python scripts/gen_anim_webp_fixtures_1082.py";
    let mut files: Vec<PathBuf> = std::fs::read_dir(&fixture_dir)
        .unwrap_or_else(|error| panic!("{}: {error}; {generate_hint}", fixture_dir.display()))
        .map(|entry| entry.expect("read fixture directory entry"))
        .filter(|entry| entry.file_type().expect("fixture file type").is_file())
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    matches!(
                        extension.to_ascii_lowercase().as_str(),
                        "webp" | "gif" | "png"
                    )
                })
        })
        .collect();
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    assert!(
        !files.is_empty(),
        "no animated fixtures in {}; {generate_hint}",
        fixture_dir.display()
    );
    let repeats = std::env::var("MIV_1082_REPEAT")
        .map(|value| {
            value
                .parse::<usize>()
                .expect("MIV_1082_REPEAT must be a positive integer")
        })
        .unwrap_or(1);
    assert!(repeats > 0, "MIV_1082_REPEAT must be positive");

    // OffscreenGpu::new asserts nextest GPU-group membership before touching the driver.
    let mut gpu = OffscreenGpu::new();
    warm_up(&mut gpu);
    for repeat in 1..=repeats {
        for file in &files {
            // Read once before the first timed phase to exclude cold disk I/O.
            let bytes = std::fs::read(file).expect("warm fixture OS cache");
            let started_at = Instant::now();
            let decoded = decode_canonical_image(
                CanonicalImageSource::File {
                    path: file,
                    verified_bytes: None,
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FullFrames, RawStage::Full),
            )
            .expect("decode animated fixture from file");
            let elapsed = started_at.elapsed();
            let CanonicalImageDecode::Animated { frames, stats, .. } = decoded else {
                panic!("{} must be animated", file.display());
            };
            emit(
                file,
                "decode_file",
                repeat,
                repeats,
                decode_measurement(started_at, elapsed, &frames, &stats),
            );

            let extension = file
                .extension()
                .unwrap()
                .to_str()
                .unwrap()
                .to_ascii_lowercase();
            let started_at = Instant::now();
            let decoded_bytes = match extension.as_str() {
                "webp" => decode_webp_frames_from_bytes_cancellable(&bytes, None, None),
                "gif" => decode_gif_frames_from_bytes_cancellable(&bytes, None, None),
                "png" => decode_apng_frames_from_bytes_cancellable(&bytes, None, None),
                _ => unreachable!(),
            };
            let elapsed = started_at.elapsed();
            let AnimationDecodeResult::Frames {
                frames: byte_frames,
                stats,
            } = decoded_bytes
            else {
                panic!("{} must decode animated bytes", file.display());
            };
            emit(
                file,
                "decode_bytes",
                repeat,
                repeats,
                decode_measurement(started_at, elapsed, &byte_frames, &stats),
            );
            drop(byte_frames);
            drop(bytes);

            let started_at = Instant::now();
            let first_frame = decode_canonical_image(
                CanonicalImageSource::File {
                    path: file,
                    verified_bytes: None,
                },
                CanonicalDecodeOptions::fullscreen(AnimationPolicy::FirstFrameOnly, RawStage::Full),
            )
            .expect("decode first frame only");
            let elapsed = started_at.elapsed();
            let CanonicalImageDecode::Static(first_frame) = first_frame else {
                panic!("FirstFrameOnly must return a static image");
            };
            emit(
                file,
                "first_frame_only",
                repeat,
                repeats,
                json!({
                    "ms": ms(elapsed),
                    "w": first_frame.image.width(),
                    "h": first_frame.image.height(),
                }),
            );
            drop(first_frame);

            let ctx = egui::Context::default();
            // Match the product's GPU clamp instead of egui's default 2048 input limit.
            ctx.input_mut(|input| input.max_texture_side = crate::app::MAX_TEXTURE_DIM);
            ctx.tex_manager().write().take_delta().clear();
            let started_at = Instant::now();
            let LoadedAnimationTextures {
                textures,
                frame_pixels,
                stats,
            } = load_animation_textures(&ctx, 0, frames);
            let elapsed = started_at.elapsed();
            emit(
                file,
                "ui_register",
                repeat,
                repeats,
                json!({
                    "ms": ms(elapsed),
                    "clone_ms": ms(stats.clone),
                    "load_texture_ms": ms(stats.load_texture),
                    "frames": stats.frames,
                    "w": stats.w,
                    "h": stats.h,
                    "bytes": stats.bytes,
                }),
            );
            // Retained CPU pixels are no longer needed; keep only the upload delta copies.
            drop(frame_pixels);
            let mut delta = ctx.tex_manager().write().take_delta();
            let mut update_texture = Duration::ZERO;
            let mut max_one_update = Duration::ZERO;
            // The vendored delta is a map; follow texture order for reproducible measurements.
            for (texture, _) in &textures {
                for change in &delta.set[&texture.id()] {
                    let started_at = Instant::now();
                    gpu.renderer
                        .update_texture(&gpu.device, &gpu.queue, texture.id(), change);
                    let elapsed = started_at.elapsed();
                    update_texture += elapsed;
                    max_one_update = max_one_update.max(elapsed);
                }
            }
            let started_at = Instant::now();
            wait_for_upload(&gpu);
            let gpu_wait = started_at.elapsed();
            emit(
                file,
                "gpu_upload",
                repeat,
                repeats,
                json!({
                    "update_texture_ms": ms(update_texture),
                    "max_one_update_ms": ms(max_one_update),
                    "gpu_wait_ms": ms(gpu_wait),
                    "frames": stats.frames,
                    "bytes": stats.bytes,
                }),
            );
            for (texture, _) in &textures {
                gpu.renderer.free_texture(&texture.id());
            }
            delta.clear();
            drop(delta);
            drop(textures);
            drop(ctx);
        }
    }
}
