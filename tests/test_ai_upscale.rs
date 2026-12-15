//! AI アップスケール機能の統合テスト。
//!
//! 全モデルがサンプル画像で正常に動作することを確認する。
//!
//! 実行方法:
//!   cargo test -p mimageviewer --test integration test_ai_upscale:: -- --nocapture
//!
//! 環境変数 TEST_IMAGE_PATH でテスト用画像を指定できる:
//!   TEST_IMAGE_PATH="D:\path\to\image.jpg" cargo test -p mimageviewer --test integration test_ai_upscale:: -- --nocapture

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use mimageviewer::ai::upscale::PreparedModel;

use crate::test_gpu_group;

/// テスト用画像のパスを返す。
/// 環境変数 TEST_IMAGE_PATH があればそれを使い、なければデフォルトのテスト画像を生成。
fn get_test_image() -> image::DynamicImage {
    if let Ok(path) = std::env::var("TEST_IMAGE_PATH") {
        let p = PathBuf::from(&path);
        assert!(p.is_file(), "TEST_IMAGE_PATH not found: {}", p.display());
        return image::open(&p).expect("Failed to open test image");
    }

    // 100x75 のグラデーション画像を生成
    println!("Using generated 100x75 gradient test image");
    let mut img = image::RgbImage::new(100, 75);
    for y in 0..75u32 {
        for x in 0..100u32 {
            let r = (x * 255 / 100) as u8;
            let g = (y * 255 / 75) as u8;
            let b = 128;
            img.put_pixel(x, y, image::Rgb([r, g, b]));
        }
    }
    image::DynamicImage::ImageRgb8(img)
}

/// モデルファイルのディレクトリを探す。
fn find_models_dir() -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/models");
    assert!(
        directory.is_dir(),
        "Development model originals missing: {}",
        directory.display()
    );
    directory
}

/// Explicit developer original, never a profile lookup or a missing-model skip.
#[test]
fn test_nomosuni_2x_real_model_dimensions() {
    test_gpu_group::assert_gpu_test_group();
    let path = find_models_dir().join("2xNomosUni_esrgan_multijpg_fp32_opset17.onnx");
    assert!(
        path.is_file(),
        "Required development model missing: {}",
        path.display()
    );
    let runtime = mimageviewer::ai::runtime::AiRuntime::new().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let prepared = PreparedModel::prepare(
        &runtime,
        mimageviewer::ai::ModelKind::UpscaleNomosUni2x,
        path,
        &cancel,
    )
    .unwrap();
    let input = get_test_image().resize_exact(70, 65, image::imageops::FilterType::Triangle);
    let output = mimageviewer::ai::upscale::upscale(&runtime, prepared, &input, &cancel).unwrap();
    assert_eq!(output.resolution(), [140, 130]);
}

/// ONNX Runtime + DirectML で各モデルをロードし、タイル1枚で推論できるか確認。
#[test]
fn test_runtime_and_model_loading() {
    let models_dir = find_models_dir();
    println!("Models directory: {}", models_dir.display());

    test_gpu_group::assert_gpu_test_group();
    let runtime = mimageviewer::ai::runtime::AiRuntime::new().expect("Failed to create AiRuntime");

    // 全推論モデルのロードテスト
    let models = [
        (
            mimageviewer::ai::ModelKind::UpscaleRealEsrganX4Plus,
            "realesrgan_x4plus.onnx",
        ),
        (
            mimageviewer::ai::ModelKind::UpscaleRealEsrganAnime6B,
            "realesrgan_x4plus_anime_6b.onnx",
        ),
        (
            mimageviewer::ai::ModelKind::UpscaleRealEsrGeneralV3,
            "realesr_general_x4v3.onnx",
        ),
        (
            mimageviewer::ai::ModelKind::UpscaleRealCugan4x,
            "realcugan_4x_conservative.onnx",
        ),
        (
            mimageviewer::ai::ModelKind::DenoiseRealplksr,
            "dejpg_realplksr_otf.onnx",
        ),
        (mimageviewer::ai::ModelKind::InpaintMiGan, "migan.onnx"),
    ];

    for (kind, filename) in &models {
        let path = models_dir.join(filename);
        assert!(
            path.is_file(),
            "Required development model missing: {}",
            path.display()
        );
        print!("Loading {:?} ({})... ", kind, filename);
        match runtime.acquire_model(*kind, &path) {
            Ok(_lease) => println!("OK"),
            Err(e) => {
                println!("FAIL: {}", e);
                panic!("Model load failed for {:?}: {}", kind, e);
            }
        }
    }
}

/// ヒューリスティック分類: モノクロ画像は漫画として扱う。
#[test]
fn test_classify_heuristic_grayscale_is_comic() {
    let mut img = image::RgbImage::new(64, 64);
    for y in 0..64u32 {
        for x in 0..64u32 {
            let v = ((x + y) * 255 / 126) as u8;
            img.put_pixel(x, y, image::Rgb([v, v, v]));
        }
    }

    let category =
        mimageviewer::ai::classify::classify_heuristic(&image::DynamicImage::ImageRgb8(img));
    assert_eq!(category, mimageviewer::ai::ImageCategory::Comic);
}

/// 各アップスケールモデルで小さいタイルを推論してみるテスト。
#[test]
fn test_upscale_all_models() {
    let models_dir = find_models_dir();
    let img = get_test_image();

    // 小さくリサイズ（テスト用に高速化）
    let small = img.resize_exact(64, 64, image::imageops::FilterType::Triangle);
    println!("Test image: {}x{}", small.width(), small.height());

    test_gpu_group::assert_gpu_test_group();
    let runtime = mimageviewer::ai::runtime::AiRuntime::new().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    let upscale_models = [
        (
            mimageviewer::ai::ModelKind::UpscaleRealEsrganX4Plus,
            "realesrgan_x4plus.onnx",
            4,
        ),
        (
            mimageviewer::ai::ModelKind::UpscaleRealEsrganAnime6B,
            "realesrgan_x4plus_anime_6b.onnx",
            4,
        ),
        (
            mimageviewer::ai::ModelKind::UpscaleRealEsrGeneralV3,
            "realesr_general_x4v3.onnx",
            4,
        ),
        (
            mimageviewer::ai::ModelKind::UpscaleRealCugan4x,
            "realcugan_4x_conservative.onnx",
            4,
        ),
    ];

    for (kind, filename, expected_scale) in &upscale_models {
        let path = models_dir.join(filename);
        assert!(
            path.is_file(),
            "Required development model missing: {}",
            path.display()
        );

        println!("\n--- Testing {:?} ({}) ---", kind, filename);
        let prepared = PreparedModel::prepare(&runtime, *kind, path, &cancel)
            .expect("Model preparation failed");

        let t0 = std::time::Instant::now();
        let result = mimageviewer::ai::upscale::upscale(&runtime, prepared, &small, &cancel);
        let elapsed = t0.elapsed();

        match result {
            Ok(upscaled) => {
                let [w, h] = upscaled.resolution();
                println!(
                    "OK: {}x{} → {}x{} in {:.2}s",
                    small.width(),
                    small.height(),
                    w,
                    h,
                    elapsed.as_secs_f64()
                );
                assert_eq!(w, small.width() as usize * expected_scale);
                assert_eq!(h, small.height() as usize * expected_scale);
            }
            Err(e) => {
                println!("FAIL: {} ({:.2}s)", e, elapsed.as_secs_f64());
                panic!("Upscale failed for {:?}: {}", kind, e);
            }
        }
    }
}

/// フルサイズ画像でのアップスケールテスト（マルチタイル）。
/// TEST_IMAGE_PATH の画像をそのままのサイズでアップスケールする。
/// 出力画像を target/test_upscale_output.png に保存して目視確認可能。
#[test]
fn test_upscale_full_size() {
    let models_dir = find_models_dir();
    let img = get_test_image();

    // フルサイズのまま（64x64にリサイズしない）
    println!("Full-size test image: {}x{}", img.width(), img.height());

    assert!(
        img.width() > 64 || img.height() > 64,
        "Image too small for the full-size test"
    );

    test_gpu_group::assert_gpu_test_group();
    let runtime = mimageviewer::ai::runtime::AiRuntime::new().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));

    let kind = mimageviewer::ai::ModelKind::UpscaleRealCugan4x;
    let model_path = models_dir.join("realcugan_4x_conservative.onnx");
    assert!(
        model_path.is_file(),
        "Required development model missing: {}",
        model_path.display()
    );
    let prepared = PreparedModel::prepare(&runtime, kind, model_path, &cancel).unwrap();

    let t0 = std::time::Instant::now();
    let result = mimageviewer::ai::upscale::upscale(&runtime, prepared, &img, &cancel);
    let elapsed = t0.elapsed();

    match result {
        Ok(upscaled) => {
            let [w, h] = upscaled.resolution();
            println!(
                "Full-size OK: {}x{} → {}x{} in {:.2}s",
                img.width(),
                img.height(),
                w,
                h,
                elapsed.as_secs_f64()
            );
            assert_eq!(w, img.width() as usize * 4);
            assert_eq!(h, img.height() as usize * 4);

            // 出力画像をファイルに保存して目視確認
            let out_path = std::path::PathBuf::from("target/test_upscale_output.png");
            let mut rgb_buf = image::RgbImage::new(w as u32, h as u32);
            for y in 0..h {
                for x in 0..w {
                    let c = upscaled.pixels()[y * w + x];
                    rgb_buf.put_pixel(x as u32, y as u32, image::Rgb([c.r(), c.g(), c.b()]));
                }
            }
            rgb_buf.save(&out_path).unwrap();
            println!("Output saved to: {}", out_path.display());
        }
        Err(e) => panic!("Full-size upscale failed: {}", e),
    }
}
