//! CPU-only ORT tests. Synthetic graphs cover tensor processing; real models
//! independently validate the product scale table. Every ORT test isolates
//! load-dynamic globals in a libtest child, following runtime::tests.
use super::*;
use crate::ai::AiBackend;
use crate::ai::runtime::SessionExecutionProviders;
use ort::session::Session;
use ort::value::{TensorElementType, ValueType};
use std::borrow::Cow;
use std::path::Path;
use std::time::{Duration, Instant};

#[test]
fn synthetic_resize_cpu_tensor_processing() {
    if run_isolated_cpu_test(
        "ai::upscale::mangajanai_cpu_tests::synthetic_resize_cpu_tensor_processing",
        Duration::from_secs(30),
    ) {
        return;
    }

    // No product data_dir, embedded DLL extraction, ORT_INIT or GPU EP is used.
    // CPU-only sessions are outside nextest's GPU-device/session group.
    let environment = cpu_environment();
    let cases: [(&[u8], u32, TensorElementType); 4] = [
        (
            include_bytes!("fixtures/resize_fp16_2x.onnx"),
            2,
            TensorElementType::Float16,
        ),
        (
            include_bytes!("fixtures/resize_fp16_4x.onnx"),
            4,
            TensorElementType::Float16,
        ),
        (
            include_bytes!("fixtures/resize_f32_2x.onnx"),
            2,
            TensorElementType::Float32,
        ),
        (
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
    for (model, scale, expected_type) in cases {
        let mut session = Session::builder(&environment)
            .unwrap()
            .with_execution_providers([ort::ep::CPU::default().build()])
            .unwrap()
            .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Disable)
            .unwrap()
            .with_intra_threads(1)
            .unwrap()
            .commit_from_memory(model)
            .expect("synthetic CPU model");
        // A synthetic 2x graph is not registered as a product 4x ModelKind.
        // The table is validated only by the separate real-model tests below.
        let element_type = match session.inputs()[0].dtype() {
            ValueType::Tensor { ty, .. } => Some(*ty),
            other => panic!("synthetic tensor input expected: {other:?}"),
        };
        assert_eq!(element_type, Some(expected_type));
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
        let tensor = tile_input_tensor(input.clone(), element_type).unwrap();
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
            .expect("synthetic resize inference");
        let (dims, raw) = tile_output_tensor(&outputs[0]).unwrap();
        assert_eq!(dims, [1, 3, 2 * i64::from(scale), 3 * i64::from(scale)]);
        assert_eq!(
            matches!(&raw, Cow::Borrowed(_)),
            expected_type == TensorElementType::Float32
        );
        assert_nearest_values(&raw, &expected, scale, false);

        let (tile, _) =
            build_tile_output(&raw, &dims, 3 * scale as usize, 2 * scale as usize).unwrap();
        assert_eq!((tile.width, tile.height), (3 * scale, 2 * scale));
        assert_nearest_values(&tile.data, &expected, scale, true);
        drop(raw);
        drop(outputs);

        // Preserve the production typed-session and tile boundary coverage, separate
        // from validating real product models against the fixed scale table.
        let kind = if scale == 2 {
            ModelKind::UpscaleMangaJaNai2x1200p
        } else {
            ModelKind::UpscaleMangaJaNai4x1200p
        };
        let runtime = AiRuntime::cpu_with_session_for_test(
            kind,
            SessionExecutionProviders::WithoutDirectMl,
            session,
        );
        let mut route = runtime
            .trt_route_or_begin(kind, None, &AtomicBool::new(false))
            .unwrap();
        assert!(!route.uses_worker());
        let mut buffers = TileBufferPool::Retired;
        let mut padded_input = ndarray::Array4::zeros((1, 3, 3, 3));
        for c in 0..3 {
            for y in 0..2 {
                for x in 0..3 {
                    padded_input[[0, c, y, x]] = input[[0, c, y, x]];
                }
            }
        }
        let precision = if expected_type == TensorElementType::Float16 {
            ModelPrecision::Fp16
        } else {
            ModelPrecision::Fp32
        };
        let (message, _) = run_tile_inference(
            &runtime,
            &mut route,
            kind,
            Path::new("synthetic-fixture.onnx"),
            TileTensorContract {
                scale,
                tile_size: 3,
                input_precision: precision,
                output_precision: precision,
            },
            padded_input,
            3 * scale as usize,
            2 * scale as usize,
            &mut buffers,
            JobUpdate::default(),
            &|_, _| panic!("preloaded CPU fixture must not load again"),
            &mut None,
        )
        .unwrap();
        let TileMessage::Converted(tile) = message else {
            panic!("the local CPU route must return a converted tile");
        };
        assert_eq!((tile.width, tile.height), (3 * scale, 2 * scale));
        assert_nearest_values(&tile.data, &expected, scale, true);
    }
}

#[test]
fn pipeline_scale_matches_vendor_models_cpu_output_sizes() {
    if run_isolated_cpu_test(
        "ai::upscale::mangajanai_cpu_tests::pipeline_scale_matches_vendor_models_cpu_output_sizes",
        Duration::from_secs(240),
    ) {
        return;
    }
    let environment = cpu_environment();
    let models = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/models");
    for (kind, filename, input_size) in [
        (
            ModelKind::UpscaleRealEsrganX4Plus,
            "realesrgan_x4plus.onnx",
            16,
        ),
        (
            ModelKind::UpscaleRealEsrganAnime6B,
            "realesrgan_x4plus_anime_6b.onnx",
            16,
        ),
        (
            ModelKind::UpscaleRealEsrGeneralV3,
            "realesr_general_x4v3.onnx",
            16,
        ),
        (
            ModelKind::UpscaleRealCugan4x,
            "realcugan_4x_conservative.onnx",
            64,
        ),
        (ModelKind::UpscaleNmkdSiax4x, "4x_NMKD-Siax_200k.onnx", 16),
        // RealPLKSR's product graph has a fixed 256x256 input.
        (ModelKind::DenoiseRealplksr, "dejpg_realplksr_otf.onnx", 256),
    ] {
        assert_real_model_scale(&environment, kind, &models.join(filename), input_size);
    }
}

#[test]
#[ignore = "needs MIV_TEST_MANGAJANAI_DIR (14 MangaJaNai onnx)"]
fn pipeline_scale_matches_all_fourteen_mangajanai_models_cpu_output_sizes() {
    let models = std::env::var_os("MIV_TEST_MANGAJANAI_DIR")
        .expect("MIV_TEST_MANGAJANAI_DIR must contain all fourteen MangaJaNai ONNX models");
    if run_isolated_cpu_test(
        "ai::upscale::mangajanai_cpu_tests::pipeline_scale_matches_all_fourteen_mangajanai_models_cpu_output_sizes",
        Duration::from_secs(240),
    ) {
        return;
    }
    let models = Path::new(&models);
    // A configured pack must contain all fourteen real models; missing files fail.
    for entry in crate::mangajanai_addon::MODELS {
        assert!(
            models.join(entry.filename).is_file(),
            "missing {}",
            entry.filename
        );
    }
    let environment = cpu_environment();
    for entry in crate::mangajanai_addon::MODELS {
        assert_real_model_scale(&environment, entry.kind, &models.join(entry.filename), 16);
    }
}

fn assert_real_model_scale(
    environment: &ort::environment::Environment,
    kind: ModelKind,
    path: &Path,
    input_size: usize,
) {
    let session = Session::builder(environment)
        .unwrap()
        .with_execution_providers([ort::ep::CPU::default().build().error_on_failure()])
        .unwrap()
        .with_intra_threads(1)
        .unwrap()
        .commit_from_file(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    // Reuse the production metadata owner and tensor conversion on the real graph.
    let runtime = AiRuntime::cpu_with_session_for_test(
        kind,
        SessionExecutionProviders::WithoutDirectMl,
        session,
    );
    assert_eq!(runtime.active_backend().effective, AiBackend::Cpu);
    runtime
        .with_typed_session_and_providers(kind, |session, element_type, providers| {
            assert_eq!(providers, SessionExecutionProviders::WithoutDirectMl);
            let input = ndarray::Array4::from_elem((1, 3, input_size, input_size), 0.5_f32);
            let tensor = tile_input_tensor(input, element_type)?;
            let outputs = session.run(ort::inputs![tensor]).map_err(|error| {
                AiError::ort_status(&error, format!("{}: {error}", path.display()))
            })?;
            let (dims, _) = tile_output_tensor(&outputs[0])?;
            let output_size = input_size as i64 * i64::from(kind.pipeline_scale()?);
            assert_eq!(dims, [1, 3, output_size, output_size], "{}", path.display());
            eprintln!("{kind:?}: input={input_size}x{input_size}, output={dims:?}");
            Ok(())
        })
        .unwrap();
}

fn cpu_environment() -> ort::environment::Environment {
    let dll = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/ort/onnxruntime.dll");
    crate::ai::runtime::build_ort_environment(
        ort::init_from(dll).expect("vendor ORT DLL must load"),
    )
    .expect("CPU test environment")
}

#[test]
fn trt_950_t51_lazily_loads_local_session_from_request_path() {
    if run_isolated_cpu_test(
        "ai::upscale::mangajanai_cpu_tests::trt_950_t51_lazily_loads_local_session_from_request_path",
        Duration::from_secs(30),
    ) {
        return;
    }
    let environment = cpu_environment();
    for kind in [
        ModelKind::UpscaleRealEsrganAnime6B,
        ModelKind::UpscaleMangaJaNai4x1200p,
    ] {
        let crate::ai::trt_worker_lifecycle::test_support::FakePipeline {
            owner,
            fail,
            infer_calls,
            ..
        } = crate::ai::trt_worker_lifecycle::test_support::fake_pipeline();
        let runtime = AiRuntime::empty_with_lifecycle_for_test(owner);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("resolved-manager-model.onnx");
        std::fs::write(&path, include_bytes!("fixtures/resize_f32_4x.onnx")).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let source = kind.is_mangajanai().then(|| {
            super::super::trt_model_source::TrtModelSource::MangaJaNai {
                kind,
                onnx_path: path.clone(),
                engine_dir: directory.path().join("engines"),
            }
        });
        let mut prepared = PreparedModel::prepare_with_source(
            &runtime,
            kind,
            path.clone(),
            source.as_ref(),
            &cancel,
        )
        .unwrap();
        // This route/lease fixture deliberately uses a synthetic fp32 graph
        // under both IDs, independently of the product MangaJaNai fp16 payload.
        prepared.tensors.input_precision = ModelPrecision::Fp32;
        prepared.tensors.output_precision = ModelPrecision::Fp32;
        assert!(prepared.route.uses_worker());
        assert!(!runtime.is_loaded(kind));
        let loads = std::sync::atomic::AtomicUsize::new(0);
        fail.store(true, Ordering::Release);
        let (result, monitor_starts) = super::super::gpu_pressure::with_test_monitor(|| {
            upscale_with_timings_using(
                &runtime,
                prepared,
                &image::DynamicImage::new_rgb8(9, 7),
                &cancel,
                Some(8),
                None,
                Some(&|completed, _| {
                    if completed > 0 {
                        assert_eq!(runtime.model_lease_count_for_test(kind), 1);
                    }
                }),
                &|loaded_kind, loaded_path| {
                    assert_eq!(loaded_kind, kind.into());
                    assert_eq!(loaded_path, path.as_path());
                    assert_eq!(loads.fetch_add(1, Ordering::AcqRel), 0);
                    assert!(!runtime.is_loaded(kind));
                    let session = Session::builder(&environment)
                        .unwrap()
                        .with_execution_providers([ort::ep::CPU::default()
                            .build()
                            .error_on_failure()])
                        .unwrap()
                        .with_intra_threads(1)
                        .unwrap()
                        .commit_from_file(loaded_path)
                        .unwrap();
                    runtime
                        .acquire_model_with_for_test(
                            kind,
                            SessionExecutionProviders::WithoutDirectMl,
                            || Ok(session),
                        )
                        .map(Some)
                },
            )
        });
        let (output, timings) = result.unwrap();
        assert_eq!(
            monitor_starts, 0,
            "T51 CPU fallback must not start DXGI monitoring"
        );
        assert_eq!(output.image.resolution(), [36, 28]);
        assert_eq!(loads.load(Ordering::Acquire), 1);
        assert_eq!(infer_calls.load(Ordering::Acquire), 1);
        assert!(runtime.is_loaded(kind));
        assert!(timings.tiles.len() > 1);
        assert_eq!(timings.tiles[0].route, "trt_fallback_dml");
        assert!(
            timings.tiles[1..]
                .iter()
                .all(|timing| timing.route == "dml")
        );
        assert_eq!(runtime.model_lease_count_for_test(kind), 0);
    }
}

/// Returns true in the parent after the isolated test has completed.
fn run_isolated_cpu_test(test_name: &str, timeout: Duration) -> bool {
    const CHILD_ENV: &str = "MIV_AI_PIPELINE_SCALE_CPU_TEST_CHILD";
    if std::env::var(CHILD_ENV).ok().as_deref() == Some(test_name) {
        return false;
    }
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", test_name, "--nocapture"]);
    if test_name
        .ends_with("::pipeline_scale_matches_all_fourteen_mangajanai_models_cpu_output_sizes")
    {
        command.arg("--ignored");
    }
    let mut child = command
        .env(CHILD_ENV, test_name)
        .spawn()
        .expect("spawn isolated CPU ORT test");
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().expect("poll CPU ORT test") {
            assert!(status.success(), "isolated CPU ORT test failed: {status}");
            return true;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("isolated CPU ORT test exceeded {timeout:?}: {test_name}");
        }
        std::thread::sleep(Duration::from_millis(20));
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
