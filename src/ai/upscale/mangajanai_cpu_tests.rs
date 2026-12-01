//! Synthetic CPU-only ORT regression tests. The parent isolates load-dynamic
//! globals in a libtest child, following runtime::tests' vendor-DLL convention.
use super::*;
use crate::ai::AiBackend;
use ort::session::Session;
use ort::value::TensorElementType;
use std::borrow::Cow;
use std::path::Path;
use std::time::{Duration, Instant};

#[test]
fn mangajanai_cpu_tensor_io_scale_detection_and_cache() {
    const CHILD_ENV: &str = "MIV_MANGAJANAI_CPU_TEST_CHILD";
    if std::env::var_os(CHILD_ENV).is_none() {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "ai::upscale::mangajanai_cpu_tests::mangajanai_cpu_tensor_io_scale_detection_and_cache",
                "--nocapture",
            ])
            .env(CHILD_ENV, "1")
            .spawn()
            .expect("spawn isolated CPU ORT test");
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(status) = child.try_wait().expect("poll CPU ORT test") {
                assert!(status.success(), "isolated CPU ORT test failed: {status}");
                return;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("isolated CPU ORT test did not finish within thirty seconds");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    // No product data_dir, embedded DLL extraction, ORT_INIT or GPU EP is used.
    // CPU-only sessions are outside nextest's GPU-device/session group.
    let dll = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/ort/onnxruntime.dll");
    let environment = ort::init_from(dll)
        .expect("vendor ORT DLL must load")
        .with_telemetry(false)
        .build()
        .expect("CPU test environment");
    assert!(SCALE_CACHE.lock().unwrap().is_empty());
    let cases: [(ModelKind, &[u8], u32, TensorElementType); 4] = [
        (
            ModelKind::UpscaleMangaJaNai2x1200p,
            include_bytes!("fixtures/resize_fp16_2x.onnx"),
            2,
            TensorElementType::Float16,
        ),
        (
            ModelKind::UpscaleMangaJaNai4x1200p,
            include_bytes!("fixtures/resize_fp16_4x.onnx"),
            4,
            TensorElementType::Float16,
        ),
        (
            ModelKind::UpscaleRealEsrganX4Plus,
            include_bytes!("fixtures/resize_f32_2x.onnx"),
            2,
            TensorElementType::Float32,
        ),
        (
            ModelKind::UpscaleRealEsrganAnime6B,
            include_bytes!("fixtures/resize_f32_4x.onnx"),
            4,
            TensorElementType::Float32,
        ),
    ];
    let input = ndarray::Array4::from_shape_vec(
        (1, 3, 2, 3),
        vec![
            0.0, 0.1, 0.25, 0.5, 0.75, 1.0, 0.3333, 0.9, 0.01, -0.25, 1.25, 0.125, 0.2, 0.3, 0.4,
            0.6, 0.7, 0.8,
        ],
    )
    .unwrap();
    for (ordinal, &(kind, model, scale, expected_type)) in cases.iter().enumerate() {
        let session = Session::builder(&environment)
            .unwrap()
            .with_execution_providers([ort::ep::CPU::default().build()])
            .unwrap()
            .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Disable)
            .unwrap()
            .with_intra_threads(1)
            .unwrap()
            .commit_from_memory(model)
            .expect("synthetic CPU model");
        // This inserts a real Session through the production ModelSession constructor,
        // so input-type selection is read from ONNX metadata, never supplied by the test.
        let runtime = AiRuntime::cpu_with_session_for_test(kind, session);
        assert_eq!(runtime.active_backend().effective, AiBackend::Cpu);
        let expected: Vec<f32> = input
            .iter()
            .map(|&value| {
                if expected_type == TensorElementType::Float16 {
                    half::f16::from_f32(value).to_f32()
                } else {
                    value
                }
            })
            .collect();
        runtime
            .with_typed_session(kind, |session, element_type| {
                assert_eq!(element_type, Some(expected_type));
                let tensor = tile_input_tensor(input.clone(), element_type)?;
                if expected_type == TensorElementType::Float16 {
                    let (_, raw) = tensor.try_extract_tensor::<half::f16>().unwrap();
                    assert_eq!(
                        raw.iter().map(|value| value.to_f32()).collect::<Vec<_>>(),
                        expected
                    );
                    assert!(tensor.try_extract_tensor::<f32>().is_err());
                } else {
                    let (_, raw) = tensor.try_extract_tensor::<f32>().unwrap();
                    assert_eq!(raw, input.as_slice().unwrap());
                    assert!(tensor.try_extract_tensor::<half::f16>().is_err());
                }
                let outputs = session
                    .run(ort::inputs![tensor])
                    .map_err(|e| AiError::ort_status(&e, format!("synthetic resize: {e}")))?;
                let (dims, raw) = tile_output_tensor(&outputs[0])?;
                assert_eq!(dims, [1, 3, 2 * i64::from(scale), 3 * i64::from(scale)]);
                if kind.is_mangajanai() {
                    assert_eq!(mangajanai_scale_factor(kind), Some((dims[2] / 2) as u32));
                }
                assert_eq!(
                    matches!(&raw, Cow::Borrowed(_)),
                    expected_type == TensorElementType::Float32
                );
                assert_nearest_values(&raw, &expected, scale, false);
                Ok(())
            })
            .unwrap();

        // Also cover the production tile entry, which must use the same conversion.
        let mut route = runtime.trt_route_or_begin(kind, None);
        assert!(!route.uses_worker());
        // The CPU route never uses the TensorRT worker, so no raw buffer pool is needed.
        let mut buffers = TileBufferPool::Retired;
        let (message, _) = run_tile_inference(
            &runtime,
            &mut route,
            kind,
            input.clone(),
            3 * scale as usize,
            2 * scale as usize,
            &mut buffers,
            JobUpdate::default(),
            None,
        )
        .unwrap();
        let TileMessage::Converted(tile) = message else {
            panic!("the local CPU route must return a converted tile");
        };
        assert_eq!((tile.width, tile.height), (3 * scale, 2 * scale));
        assert_nearest_values(&tile.data, &expected, scale, true);

        // MangaJaNai derives scale from its contract (already compared with real
        // output above). Other models retain their runtime probe/cache behavior.
        assert!(!SCALE_CACHE.lock().unwrap().contains_key(&kind));
        assert_eq!(
            detect_scale_factor(&runtime, kind, AiBackend::Cpu).unwrap(),
            (scale, kind.is_mangajanai())
        );
        assert_eq!(
            SCALE_CACHE.lock().unwrap().len(),
            cases[..=ordinal]
                .iter()
                .filter(|(kind, _, _, _)| !kind.is_mangajanai())
                .count()
        );
        for &(cached_kind, _, cached_scale, _) in &cases[..=ordinal] {
            assert_eq!(
                SCALE_CACHE.lock().unwrap().get(&cached_kind).copied(),
                (!cached_kind.is_mangajanai()).then_some(cached_scale)
            );
        }
        runtime.unload_model(kind);
        assert!(!runtime.is_loaded(kind));
        // With the session gone this succeeds only through the production cache.
        assert_eq!(
            detect_scale_factor(&runtime, kind, AiBackend::Cpu).unwrap(),
            (scale, true)
        );
    }
}

fn assert_nearest_values(raw: &[f32], input: &[f32], scale: u32, as_rgb: bool) {
    let scale = scale as usize;
    let (out_h, out_w) = (2 * scale, 3 * scale);
    assert_eq!(raw.len(), 3 * out_h * out_w);
    for channel in 0..3 {
        for y in 0..out_h {
            for x in 0..out_w {
                let value = input[channel * 6 + y / scale * 3 + x / scale];
                let expected = if as_rgb {
                    (value * 255.0).clamp(0.0, 255.0)
                } else {
                    value
                };
                assert_eq!(
                    raw[channel * out_h * out_w + y * out_w + x],
                    expected,
                    "channel={channel}, y={y}, x={x}, scale={scale}"
                );
            }
        }
    }
}
