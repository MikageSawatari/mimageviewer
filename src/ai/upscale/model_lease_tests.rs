//! Request-owned leases through the real prepare/infer/blend/finalize pipeline.
//! Synthetic CPU graphs test ownership, not the real MangaJaNai model scale table.
//! Each ORT test runs in a separate libtest process to isolate load-dynamic globals.
use super::*;
use crate::ai::runtime::SessionExecutionProviders;
use crate::ai::trt_worker_lifecycle::TrtInferenceRoute;
use ort::session::Session;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const X: ModelKind = ModelKind::UpscaleMangaJaNai2x1200p;
const Y: ModelKind = ModelKind::UpscaleMangaJaNai2x1300p;
const Z: ModelKind = ModelKind::UpscaleMangaJaNai2x1400p;

struct InjectedTileFailure {
    runtime: *const AiRuntime,
    kind: UpscaleModelRef,
    error: AiError,
}

thread_local! {
    // Inference runs on the caller's thread; the blender alone is spawned.
    // Match the runtime and model so unrelated inference cannot consume this.
    static TILE_FAILURE: std::cell::RefCell<Option<InjectedTileFailure>> = const {
        std::cell::RefCell::new(None)
    };
}

pub(super) fn injected_tile_failure(
    runtime: &AiRuntime,
    kind: UpscaleModelRef,
) -> Result<(), AiError> {
    TILE_FAILURE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|injected| {
            std::ptr::eq(injected.runtime, runtime) && injected.kind == kind
        }) {
            Err(slot.take().unwrap().error)
        } else {
            Ok(())
        }
    })
}

fn with_tile_failure<T>(
    runtime: &AiRuntime,
    kind: ModelKind,
    error: AiError,
    run: impl FnOnce() -> T,
) -> T {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            TILE_FAILURE.with(|slot| *slot.borrow_mut() = None);
        }
    }
    TILE_FAILURE.with(|slot| {
        let mut slot = slot.borrow_mut();
        assert!(slot.is_none(), "tile failure injection must not nest");
        *slot = Some(InjectedTileFailure {
            runtime,
            kind: kind.into(),
            error,
        });
    });
    let _clear = Clear;
    let result = run();
    TILE_FAILURE.with(|slot| {
        assert!(
            slot.borrow().is_none(),
            "inference must consume the failure"
        );
    });
    result
}

fn environment() -> ort::environment::Environment {
    crate::ai::runtime::build_ort_environment(
        ort::init_from(Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/ort/onnxruntime.dll"))
            .expect("vendor ORT DLL must load"),
    )
    .expect("CPU-only lease test environment")
}

fn session(environment: &ort::environment::Environment, scale: u32) -> Session {
    let graph: &[u8] = match scale {
        1 => include_bytes!("fixtures/resize_f32_1x.onnx"),
        2 => include_bytes!("fixtures/resize_f32_2x.onnx"),
        4 => include_bytes!("fixtures/resize_f32_4x.onnx"),
        _ => panic!("unsupported synthetic scale"),
    };
    Session::builder(environment)
        .unwrap()
        .with_execution_providers([ort::ep::CPU::default().build().error_on_failure()])
        .unwrap()
        .with_intra_threads(1)
        .unwrap()
        .commit_from_memory(graph)
        .expect("synthetic CPU resize session")
}

fn acquire(
    runtime: &AiRuntime,
    environment: &ort::environment::Environment,
    kind: ModelKind,
) -> ModelLease {
    runtime
        .acquire_model_with_for_test(kind, SessionExecutionProviders::WithoutDirectMl, || {
            Ok(session(environment, kind.pipeline_scale()?))
        })
        .unwrap()
}

fn model_path(directory: &tempfile::TempDir) -> PathBuf {
    let path = directory.path().join("synthetic-resize.onnx");
    std::fs::write(&path, include_bytes!("fixtures/resize_f32_2x.onnx")).unwrap();
    path
}

fn prepare(
    runtime: &AiRuntime,
    environment: &ort::environment::Environment,
    kind: ModelKind,
    path: PathBuf,
) -> PreparedModel {
    fp32_fixture(
        PreparedModel::prepare_with(
            kind,
            path,
            &AtomicBool::new(false),
            || Ok(TrtInferenceRoute::direct_ml()),
            |_| Ok(Some(acquire(runtime, environment, kind))),
        )
        .unwrap(),
    )
}

// The lease fixtures intentionally use synthetic fp32 graphs under MangaJaNai
// IDs. Their tensor metadata is fixture-owned, independent of product payloads.
fn fp32_fixture(mut model: PreparedModel) -> PreparedModel {
    model.tensors.input_precision = ModelPrecision::Fp32;
    model.tensors.output_precision = ModelPrecision::Fp32;
    model
}

fn input() -> image::DynamicImage {
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        70,
        65,
        image::Rgba([51, 102, 153, 127]),
    ))
}

fn pipeline(
    runtime: &AiRuntime,
    prepared: PreparedModel,
    cancel: &Arc<AtomicBool>,
    progress: Option<&dyn Fn(usize, usize)>,
) -> Result<(UpscaledImage, UpscaleTimings), AiError> {
    upscale_with_timings_using(
        runtime,
        prepared,
        &input(),
        cancel,
        Some(64),
        // Exercise the actual output resampling and alpha finalization too.
        Some(80),
        progress,
        &|_, _| panic!("PreparedModel must transfer its existing lease into the pipeline"),
    )
}

#[test]
fn user_prepared_model_keeps_snapshot_contract_identity_and_releases_lease() {
    if isolated("user_prepared_model_keeps_snapshot_contract_identity_and_releases_lease") {
        return;
    }
    use crate::ai::model_catalog::UserModelId;
    use crate::ai::user_upscale_registry::UserUpscaleModel;
    let environment = environment();
    let directory = tempfile::tempdir().unwrap();
    let path = model_path(&directory);
    let metadata = std::fs::metadata(&path).unwrap();
    let id = UserModelId([17; 16]);
    let kind = UpscaleModelRef::User(id);
    let model = UserUpscaleModel {
        id,
        name: "Synthetic user resize".into(),
        memo: String::new(),
        path: path.clone(),
        tensors: TileTensorContract {
            scale: 2,
            tile_size: 64,
            input_precision: ModelPrecision::Fp32,
            output_precision: ModelPrecision::Fp32,
        },
        file_identity: PreparedModelFileIdentity {
            size: metadata.len(),
            modified: metadata.modified().unwrap(),
        },
        unavailable: None,
    };
    let runtime = AiRuntime::cpu_with_session_for_test(
        kind,
        SessionExecutionProviders::WithoutDirectMl,
        session(&environment, 2),
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let prepared = PreparedModel::prepare_user(&runtime, &model, &cancel).unwrap();
    assert_eq!(prepared.kind, kind);
    assert_eq!(prepared.tensors, model.tensors);
    assert_eq!(prepared.file_identity, Some(model.file_identity));
    assert!(!prepared.route.uses_worker());
    assert_eq!(runtime.model_lease_count_for_test(kind), 1);
    let (result, _) = pipeline(&runtime, prepared, &cancel, None).unwrap();
    assert!(result.used_upscale);
    assert_eq!(runtime.model_lease_count_for_test(kind), 0);
    let mut changed_time = model.clone();
    changed_time.file_identity.modified += Duration::from_secs(1);
    assert!(matches!(
        PreparedModel::prepare_user(&runtime, &changed_time, &cancel),
        Err(AiError::ImageProcessing(_))
    ));
    assert_eq!(runtime.model_lease_count_for_test(kind), 0);
    assert!(matches!(
        PreparedModel::prepare_user(&runtime, &model, &AtomicBool::new(true)),
        Err(AiError::Cancelled)
    ));
    // A cache hit must still reject changed managed bytes before acquiring a pin.
    std::fs::write(&path, b"changed bytes").unwrap();
    assert!(matches!(
        PreparedModel::prepare_user(&runtime, &model, &cancel),
        Err(AiError::ImageProcessing(_))
    ));
    assert_eq!(runtime.model_lease_count_for_test(kind), 0);
}

#[test]
fn nomosuni_fixture_produces_two_times_dimensions_without_trt() {
    if isolated("nomosuni_fixture_produces_two_times_dimensions_without_trt") {
        return;
    }
    let environment = environment();
    let runtime = AiRuntime::empty_for_test();
    let directory = tempfile::tempdir().unwrap();
    let prepared = prepare(
        &runtime,
        &environment,
        ModelKind::UpscaleNomosUni2x,
        model_path(&directory),
    );
    assert_eq!(prepared.tensors.scale, 2);
    assert!(!prepared.route.uses_worker());
    let (output, _) = upscale_with_timings_using(
        &runtime,
        prepared,
        &input(),
        &Arc::new(AtomicBool::new(false)),
        Some(64),
        None,
        None,
        &|_, _| panic!("fixture must retain its acquired lease"),
    )
    .unwrap();
    assert_eq!(output.image.resolution(), [140, 130]);
    assert_eq!(
        runtime.model_lease_count_for_test(ModelKind::UpscaleNomosUni2x),
        0
    );
}

#[test]
fn prepared_request_is_pinned_before_inference_and_through_last_tile() {
    if isolated("prepared_request_is_pinned_before_inference_and_through_last_tile") {
        return;
    }
    let environment = environment();
    let runtime = AiRuntime::empty_for_test();
    let directory = tempfile::tempdir().unwrap();
    let prepared = prepare(&runtime, &environment, X, model_path(&directory));
    assert_eq!(runtime.model_lease_count_for_test(X), 1);
    drop(acquire(&runtime, &environment, Y));
    drop(acquire(&runtime, &environment, Z));
    assert!(runtime.is_loaded(X));
    assert!(!runtime.is_loaded(Y));
    assert!(runtime.is_loaded(Z));

    let progress_calls = AtomicUsize::new(0);
    let (output, timings) = pipeline(
        &runtime,
        prepared,
        &Arc::new(AtomicBool::new(false)),
        Some(&|_, _| {
            assert_eq!(runtime.model_lease_count_for_test(X), 1);
            // Progress runs outside the session callback: the lock is available.
            runtime.with_typed_session(X, |_, _| Ok(())).unwrap();
            progress_calls.fetch_add(1, Ordering::Relaxed);
        }),
    )
    .unwrap();
    assert!(timings.tiles.len() > 1);
    assert_eq!(
        progress_calls.load(Ordering::Relaxed),
        timings.tiles.len() + 1
    );
    assert_eq!(runtime.model_lease_count_for_test(X), 0);
    assert_eq!(output.image.resolution(), [80, 74]);
    let expected = egui::Color32::from_rgba_unmultiplied(51, 102, 153, 127).to_array();
    assert!(output.image.pixels().iter().all(|pixel| {
        pixel
            .to_array()
            .iter()
            .zip(expected)
            .all(|(&actual, expected)| actual.abs_diff(expected) <= 1)
    }));
}

#[test]
fn cpu_session_does_not_start_gpu_pressure_monitor_with_directml_or_trt_runtime() {
    if isolated("cpu_session_does_not_start_gpu_pressure_monitor_with_directml_or_trt_runtime") {
        return;
    }
    let environment = environment();
    for runtime in [
        AiRuntime::empty_for_test(),
        AiRuntime::attached_trt_for_test(),
    ] {
        assert_ne!(
            runtime.active_backend().effective,
            super::super::AiBackend::Cpu
        );
        let directory = tempfile::tempdir().unwrap();
        let prepared = prepare(&runtime, &environment, X, model_path(&directory));
        runtime
            .with_typed_session_and_providers(X, |_, _, providers| {
                assert_eq!(
                    providers,
                    super::super::runtime::SessionExecutionProviders::WithoutDirectMl
                );
                Ok(())
            })
            .unwrap();
        let (result, starts) = super::super::gpu_pressure::with_test_monitor(|| {
            pipeline(&runtime, prepared, &Arc::new(AtomicBool::new(false)), None)
        });
        let (output, timings) = result.unwrap();
        assert_eq!(output.image.resolution(), [80, 74]);
        assert!(!timings.tiles.is_empty());
        assert_eq!(starts, 0, "actual CPU session must not query DXGI");
        assert_eq!(runtime.model_lease_count_for_test(X), 0);
    }
}

#[test]
fn another_thread_can_evict_between_tiles_without_removing_request_model() {
    if isolated("another_thread_can_evict_between_tiles_without_removing_request_model") {
        return;
    }
    let environment = environment();
    let runtime = Arc::new(AiRuntime::empty_for_test());
    let directory = tempfile::tempdir().unwrap();
    let prepared = prepare(&runtime, &environment, X, model_path(&directory));
    let (paused_tx, paused_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let request_runtime = runtime.clone();
    let request = std::thread::spawn(move || {
        pipeline(
            &request_runtime,
            prepared,
            &Arc::new(AtomicBool::new(false)),
            Some(&|completed, total| {
                assert_eq!(request_runtime.model_lease_count_for_test(X), 1);
                if completed == 1 {
                    assert!(total > 1);
                    paused_tx.send(()).unwrap();
                    resume_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
            }),
        )
    });
    paused_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    drop(acquire(&runtime, &environment, Y));
    drop(acquire(&runtime, &environment, Z));
    assert!(runtime.is_loaded(X));
    assert!(!runtime.is_loaded(Y));
    assert!(runtime.is_loaded(Z));
    assert_eq!(runtime.model_lease_count_for_test(X), 1);
    resume_tx.send(()).unwrap();
    let (output, timings) = request.join().unwrap().unwrap();
    assert_eq!(output.image.resolution(), [80, 74]);
    assert!(timings.tiles.len() > 1);
    assert_eq!(runtime.model_lease_count_for_test(X), 0);
}

#[test]
fn request_releases_lease_on_cancellation_tile_error_and_panic() {
    if isolated("request_releases_lease_on_cancellation_tile_error_and_panic") {
        return;
    }
    let environment = environment();
    let directory = tempfile::tempdir().unwrap();
    let path = model_path(&directory);

    let runtime = AiRuntime::empty_for_test();
    let prepared = prepare(&runtime, &environment, X, path.clone());
    let cancel = Arc::new(AtomicBool::new(false));
    let result = pipeline(
        &runtime,
        prepared,
        &cancel,
        Some(&|completed, total| {
            assert_eq!(runtime.model_lease_count_for_test(X), 1);
            if completed == 1 {
                assert!(total > 1);
                cancel.store(true, Ordering::Release);
            }
        }),
    );
    assert!(matches!(result, Err(AiError::Cancelled)));
    assert_eq!(runtime.model_lease_count_for_test(X), 0);

    // Cancellation at the entry also returns ownership held by PreparedModel.
    let prepared = prepare(&runtime, &environment, X, path.clone());
    assert!(matches!(
        pipeline(&runtime, prepared, &cancel, None),
        Err(AiError::Cancelled)
    ));
    assert_eq!(runtime.model_lease_count_for_test(X), 0);

    let bad_kind = ModelKind::UpscaleMangaJaNai4x1200p;
    let prepared = PreparedModel::prepare_with(
        bad_kind,
        path.clone(),
        &AtomicBool::new(false),
        || Ok(TrtInferenceRoute::direct_ml()),
        |_| {
            runtime
                .acquire_model_with_for_test(
                    bad_kind,
                    SessionExecutionProviders::WithoutDirectMl,
                    || Ok(session(&environment, 2)),
                )
                .map(Some)
        },
    )
    .unwrap();
    // Real ORT inference succeeds, then product tile-shape validation fails.
    let prepared = fp32_fixture(prepared);
    assert!(pipeline(&runtime, prepared, &Arc::new(AtomicBool::new(false)), None).is_err());
    assert_eq!(runtime.model_lease_count_for_test(bad_kind), 0);

    let prepared = prepare(&runtime, &environment, X, path);
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = pipeline(
            &runtime,
            prepared,
            &Arc::new(AtomicBool::new(false)),
            Some(&|completed, _| {
                assert_eq!(runtime.model_lease_count_for_test(X), 1);
                if completed == 1 {
                    panic!("injected panic between real ORT tiles");
                }
            }),
        );
    }));
    assert!(panic.is_err());
    assert_eq!(runtime.model_lease_count_for_test(X), 0);
    runtime.with_typed_session(X, |_, _| Ok(())).unwrap();
}

#[test]
fn failed_preparation_has_no_pin_and_two_prepared_requests_keep_two_pins() {
    if isolated("failed_preparation_has_no_pin_and_two_prepared_requests_keep_two_pins") {
        return;
    }
    let environment = environment();
    let runtime = AiRuntime::empty_for_test();
    let directory = tempfile::tempdir().unwrap();
    let path = model_path(&directory);
    let failed = PreparedModel::prepare_with(
        X,
        path.clone(),
        &AtomicBool::new(false),
        || Ok(TrtInferenceRoute::direct_ml()),
        |_| {
            runtime
                .acquire_model_with_for_test(X, SessionExecutionProviders::WithoutDirectMl, || {
                    Err(AiError::Ort("injected creation failure".into()))
                })
                .map(Some)
        },
    );
    assert!(failed.is_err());
    assert_eq!(runtime.model_lease_count_for_test(X), 0);
    assert!(!runtime.is_loaded(X));

    let first = prepare(&runtime, &environment, X, path.clone());
    let second = PreparedModel::prepare_with(
        X,
        path,
        &AtomicBool::new(false),
        || Ok(TrtInferenceRoute::direct_ml()),
        |_| {
            runtime
                .acquire_model_with_for_test(X, SessionExecutionProviders::WithoutDirectMl, || {
                    panic!("same model must reuse session")
                })
                .map(Some)
        },
    )
    .unwrap();
    let y = acquire(&runtime, &environment, Y);
    let second = fp32_fixture(second);
    let z = acquire(&runtime, &environment, Z);
    assert_eq!(runtime.model_lease_count_for_test(X), 2);
    drop(first);
    assert_eq!(runtime.model_lease_count_for_test(X), 1);
    assert!(runtime.is_loaded(X));
    assert!(runtime.is_loaded(Y));
    assert!(runtime.is_loaded(Z));
    // X remains protected despite the cache temporarily exceeding its limit.
    pipeline(&runtime, second, &Arc::new(AtomicBool::new(false)), None).unwrap();
    assert_eq!(runtime.model_lease_count_for_test(X), 0);
    assert!(!runtime.is_loaded(X));
    drop(y);
    drop(z);
}

#[test]
fn session_callback_blocks_acquisition_and_eviction_until_it_returns() {
    if isolated("session_callback_blocks_acquisition_and_eviction_until_it_returns") {
        return;
    }
    let environment = environment();
    let runtime = Arc::new(AiRuntime::empty_for_test());
    drop(acquire(&runtime, &environment, X));
    drop(acquire(&runtime, &environment, Y));
    let (held_tx, held_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let callback_runtime = runtime.clone();
    let callback = std::thread::spawn(move || {
        callback_runtime
            .with_typed_session(X, |_, _| {
                held_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(())
            })
            .unwrap();
    });
    held_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    // Build outside the runtime mutex so only cache acquisition is being tested.
    let replacement = session(&environment, 2);
    let (started_tx, started_rx) = mpsc::channel();
    let (created_tx, created_rx) = mpsc::channel();
    let acquisition_runtime = runtime.clone();
    let acquisition = std::thread::spawn(move || {
        started_tx.send(()).unwrap();
        acquisition_runtime
            .acquire_model_with_for_test(Z, SessionExecutionProviders::WithoutDirectMl, || {
                created_tx.send(()).unwrap();
                Ok(replacement)
            })
            .unwrap()
    });
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(
        created_rx.recv_timeout(Duration::from_millis(100)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    release_tx.send(()).unwrap();
    callback.join().unwrap();
    created_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    drop(acquisition.join().unwrap());
    assert!(!runtime.is_loaded(X));
    assert!(runtime.is_loaded(Y));
    assert!(runtime.is_loaded(Z));
}

#[test]
fn poisoned_session_callback_unwinds_before_request_lease_drop_without_second_panic() {
    if isolated("poisoned_session_callback_unwinds_before_request_lease_drop_without_second_panic")
    {
        return;
    }
    let environment = environment();
    let runtime = AiRuntime::empty_for_test();
    let directory = tempfile::tempdir().unwrap();
    let prepared = prepare(&runtime, &environment, X, model_path(&directory));
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // The request owner is outside the session closure. The mutex guard
        // unwinds first; dropping the owner must recover its poisoned mutex.
        let _request = prepared;
        let _: Result<(), AiError> = runtime.with_typed_session(X, |_, _| {
            panic!("injected panic while the ORT session lock is held");
        });
    }));
    assert!(panic.is_err());
    assert_eq!(runtime.model_lease_count_for_test(X), 0);
}

#[test]
fn alternating_color_and_mono_pipeline_requests_create_each_session_once() {
    if isolated("alternating_color_and_mono_pipeline_requests_create_each_session_once") {
        return;
    }
    let environment = environment();
    let runtime = AiRuntime::empty_for_test();
    let directory = tempfile::tempdir().unwrap();
    let path = model_path(&directory);
    let color = ModelKind::UpscaleRealEsrganAnime6B;
    let color_creations = AtomicUsize::new(0);
    let mono_creations = AtomicUsize::new(0);
    for kind in [color, X, color, X] {
        let prepared = PreparedModel::prepare_with(
            kind,
            path.clone(),
            &AtomicBool::new(false),
            || Ok(TrtInferenceRoute::direct_ml()),
            |_| {
                runtime
                    .acquire_model_with_for_test(
                        kind,
                        SessionExecutionProviders::WithoutDirectMl,
                        || {
                            if kind == color {
                                color_creations.fetch_add(1, Ordering::Relaxed);
                            } else {
                                mono_creations.fetch_add(1, Ordering::Relaxed);
                            }
                            Ok(session(&environment, kind.pipeline_scale()?))
                        },
                    )
                    .map(Some)
            },
        )
        .unwrap();
        let prepared = fp32_fixture(prepared);
        pipeline(&runtime, prepared, &Arc::new(AtomicBool::new(false)), None).unwrap();
        assert_eq!(runtime.model_lease_count_for_test(kind), 0);
    }
    assert_eq!(color_creations.load(Ordering::Relaxed), 1);
    assert_eq!(mono_creations.load(Ordering::Relaxed), 1);
    assert!(runtime.is_loaded(color));
    assert!(runtime.is_loaded(X));
}

#[test]
fn runtime_can_drop_before_outstanding_model_lease() {
    if isolated("runtime_can_drop_before_outstanding_model_lease") {
        return;
    }
    let environment = environment();
    let runtime = AiRuntime::empty_for_test();
    let lease = acquire(&runtime, &environment, X);
    assert_eq!(runtime.model_lease_count_for_test(X), 1);
    drop(runtime);
    // ModelLease contains a weak reference. Its late Drop must be harmless;
    // fake-session store tests separately count destruction of all sessions.
    drop(lease);
}

#[test]
fn ordinary_video_frame_continues_tiles_and_finish_under_still_image_eviction_pressure() {
    if isolated(
        "ordinary_video_frame_continues_tiles_and_finish_under_still_image_eviction_pressure",
    ) {
        return;
    }
    let environment = environment();
    let runtime = Arc::new(AiRuntime::empty_for_test());
    let directory = tempfile::tempdir().unwrap();
    let video = crate::video::upscale::job::VideoUpscaleOptions::default()
        .normalized_for_video_export()
        .model
        .model_kind();
    let prepared = prepare(&runtime, &environment, video, model_path(&directory));
    assert_eq!(runtime.model_lease_count_for_test(video), 1);
    let (paused_tx, paused_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let request_runtime = runtime.clone();
    let frame = std::thread::spawn(move || {
        pipeline(
            &request_runtime,
            prepared,
            &Arc::new(AtomicBool::new(false)),
            Some(&|completed, total| {
                assert_eq!(request_runtime.model_lease_count_for_test(video), 1);
                if completed == 1 {
                    assert!(total > 1);
                    paused_tx.send(()).unwrap();
                    resume_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
            }),
        )
    });
    paused_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    for &kind in ModelKind::upscale_models() {
        if kind != video {
            drop(acquire(&runtime, &environment, kind));
        }
    }
    assert!(runtime.is_loaded(video));
    let pressure: Vec<_> = ModelKind::upscale_models()
        .iter()
        .copied()
        .filter(|&kind| kind != video)
        .map(|kind| acquire(&runtime, &environment, kind))
        .collect();
    assert!(
        ModelKind::upscale_models()
            .iter()
            .all(|&kind| runtime.is_loaded(kind))
    );
    resume_tx.send(()).unwrap();
    let (output, timings) = frame.join().unwrap().unwrap();
    assert!(timings.tiles.len() > 1);
    assert_eq!(output.image.resolution(), [80, 74]);
    assert_eq!(runtime.model_lease_count_for_test(video), 0);
    assert!(
        !runtime.is_loaded(video),
        "release trims the completed frame under all-pinned pressure"
    );
    drop(pressure);
    // The next video frame reacquires; pinning remains per frame, not per job.
    let next = prepare(&runtime, &environment, video, model_path(&directory));
    pipeline(&runtime, next, &Arc::new(AtomicBool::new(false)), None).unwrap();
    assert_eq!(runtime.model_lease_count_for_test(video), 0);
}

#[test]
fn ordinary_prepared_requests_release_on_success_cancel_error_and_panic() {
    if isolated("ordinary_prepared_requests_release_on_success_cancel_error_and_panic") {
        return;
    }
    let environment = environment();
    let directory = tempfile::tempdir().unwrap();
    for &kind in ModelKind::upscale_models() {
        let runtime = AiRuntime::empty_for_test();
        let path = model_path(&directory);
        let first = prepare(&runtime, &environment, kind, path.clone());
        let second = prepare(&runtime, &environment, kind, path.clone());
        assert_eq!(runtime.model_lease_count_for_test(kind), 2);
        drop(first);
        assert_eq!(runtime.model_lease_count_for_test(kind), 1);
        pipeline(
            &runtime,
            second,
            &Arc::new(AtomicBool::new(false)),
            Some(&|_, _| {
                assert_eq!(runtime.model_lease_count_for_test(kind), 1);
            }),
        )
        .unwrap();
        assert_eq!(runtime.model_lease_count_for_test(kind), 0);
        let prepared = prepare(&runtime, &environment, kind, path.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(matches!(
            pipeline(
                &runtime,
                prepared,
                &cancel,
                Some(&|done, _| {
                    if done == 1 {
                        cancel.store(true, Ordering::Release);
                    }
                })
            ),
            Err(AiError::Cancelled)
        ));
        assert_eq!(runtime.model_lease_count_for_test(kind), 0);
        let prepared = prepare(&runtime, &environment, kind, path.clone());
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = pipeline(
                    &runtime,
                    prepared,
                    &Arc::new(AtomicBool::new(false)),
                    Some(&|done, _| {
                        if done == 1 {
                            panic!("ordinary tile panic");
                        }
                    }),
                );
            }))
            .is_err()
        );
        assert_eq!(runtime.model_lease_count_for_test(kind), 0);
        // A deliberately wrong graph reaches real tile-output validation.
        // A larger output is accepted/cropped; use a strictly smaller scale.
        let wrong_scale = if kind.pipeline_scale().unwrap() == 2 {
            1
        } else {
            2
        };
        assert!(wrong_scale < kind.pipeline_scale().unwrap());
        let bad_runtime = AiRuntime::empty_for_test();
        let prepared = PreparedModel::prepare_with(
            kind,
            path,
            &AtomicBool::new(false),
            || Ok(TrtInferenceRoute::direct_ml()),
            |_| {
                bad_runtime
                    .acquire_model_with_for_test(
                        kind,
                        SessionExecutionProviders::WithoutDirectMl,
                        || Ok(session(&environment, wrong_scale)),
                    )
                    .map(Some)
            },
        )
        .unwrap();
        assert!(
            pipeline(
                &bad_runtime,
                prepared,
                &Arc::new(AtomicBool::new(false)),
                None
            )
            .is_err()
        );
        assert_eq!(bad_runtime.model_lease_count_for_test(kind), 0);
    }
}

#[test]
fn tensorrt_builder_lease_covers_warmup_and_returns_after_callback_on_error() {
    if isolated("tensorrt_builder_lease_covers_warmup_and_returns_after_callback_on_error") {
        return;
    }
    use crate::ai::tensorrt_builder::warmup_with_lease;
    let environment = environment();
    let runtime = AiRuntime::empty_for_test();
    let kind = ModelKind::UpscaleRealEsrganX4Plus;
    for fail in [false, true] {
        let result = warmup_with_lease(
            || Ok::<_, AiError>(acquire(&runtime, &environment, kind)),
            || {
                assert_eq!(runtime.model_lease_count_for_test(kind), 1);
                for &other in ModelKind::upscale_models() {
                    if other != kind {
                        drop(acquire(&runtime, &environment, other));
                    }
                }
                runtime.with_session(kind, |session| {
                    let input =
                        ort::value::Tensor::from_array(ndarray::Array4::<f32>::zeros((1, 3, 2, 2)))
                            .map_err(|e| AiError::Ort(e.to_string()))?;
                    session
                        .run(ort::inputs![input])
                        .map_err(|e| AiError::Ort(e.to_string()))?;
                    if fail {
                        Err(AiError::Ort("warmup failure".into()))
                    } else {
                        Ok(())
                    }
                })
            },
        );
        assert_eq!(result.is_err(), fail);
        assert_eq!(runtime.model_lease_count_for_test(kind), 0);
        runtime.with_session(kind, |_| Ok(())).unwrap();
    }
    assert!(
        warmup_with_lease(
            || Err::<ModelLease, _>("creation failure"),
            || { panic!("warmup must not run after failed acquisition") }
        )
        .is_err()
    );
}

#[test]
fn runtime_resident_limit_change_is_deferred_and_shared_with_request_release() {
    if isolated("runtime_resident_limit_change_is_deferred_and_shared_with_request_release") {
        return;
    }
    let environment = environment();
    let runtime = AiRuntime::empty_for_test();
    runtime.set_upscale_resident_limit(5);
    let released: Vec<_> = ModelKind::upscale_models()
        .iter()
        .copied()
        .filter(|&kind| kind != ModelKind::UpscaleNomosUni2x)
        .collect();
    for &kind in &released {
        drop(acquire(&runtime, &environment, kind));
    }
    assert!(released.iter().all(|&kind| runtime.is_loaded(kind)));
    runtime.set_upscale_resident_limit(1);
    assert!(
        released.iter().all(|&kind| runtime.is_loaded(kind)),
        "setter must not evict"
    );
    let newest = *ModelKind::upscale_models().last().unwrap();
    let lease = acquire(&runtime, &environment, newest);
    assert_eq!(runtime.model_lease_count_for_test(newest), 1);
    drop(lease);
    for &kind in ModelKind::upscale_models() {
        assert_eq!(runtime.is_loaded(kind), kind == newest);
    }
}

fn isolated(name: &str) -> bool {
    const CHILD_ENV: &str = "MIV_AI_MODEL_LEASE_CPU_TEST_CHILD";
    let test_name = format!("ai::upscale::model_lease_tests::{name}");
    if std::env::var(CHILD_ENV).ok().as_deref() == Some(test_name.as_str()) {
        return false;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name.as_str(), "--nocapture"])
        .env(CHILD_ENV, &test_name)
        .spawn()
        .expect("spawn isolated lease CPU ORT test");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = child.try_wait().expect("poll lease CPU ORT test") {
            assert!(
                status.success(),
                "isolated lease CPU ORT test failed: {status}"
            );
            return true;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("isolated lease CPU ORT test timed out: {test_name}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn retained_model_leases_survive_idle_sweep_before_inference_and_reload_after_return() {
    if isolated("retained_model_leases_survive_idle_sweep_before_inference_and_reload_after_return")
    {
        return;
    }
    let environment = environment();
    for kind in [
        ModelKind::InpaintMiGan,
        ModelKind::DepthDa3MonoLarge,
        ModelKind::DenoiseRealplksr,
    ] {
        let runtime = AiRuntime::empty_for_test();
        // Synthetic CPU inference checks the same lease boundary used by the
        // erase tiles and depth inference, independently of their graph formats.
        let lease = runtime
            .acquire_model_with_for_test(kind, SessionExecutionProviders::WithoutDirectMl, || {
                Ok(session(&environment, 1))
            })
            .unwrap();
        let second = runtime.acquire_loaded_model(kind).unwrap();
        assert_eq!(runtime.model_lease_count_for_test(kind), 2);
        assert!(runtime.release_unpinned_for_test().is_empty());
        let infer = |lease: &ModelLease| {
            runtime
                .with_leased_session(lease, |session, _, _| {
                    let input =
                        ort::value::Tensor::from_array(([1usize, 3, 2, 2], vec![0.25f32; 12]))
                            .map_err(|error| AiError::Ort(error.to_string()))?;
                    let outputs = session
                        .run(ort::inputs![input])
                        .map_err(|error| AiError::Ort(error.to_string()))?;
                    let (_, values) = outputs[0]
                        .try_extract_tensor::<f32>()
                        .map_err(|error| AiError::Ort(error.to_string()))?;
                    assert_eq!(values, &[0.25f32; 12]);
                    Ok(())
                })
                .unwrap();
        };
        infer(&lease);
        drop(lease);
        assert!(runtime.release_unpinned_for_test().is_empty());
        assert_eq!(runtime.model_lease_count_for_test(kind), 1);
        infer(&second);
        drop(second);
        assert_eq!(runtime.release_unpinned_for_test(), vec![kind.into()]);
        assert!(
            matches!(runtime.acquire_loaded_model(kind), Err(AiError::ModelNotFound(missing)) if missing == kind)
        );
        let reloaded = runtime
            .acquire_model_with_for_test(kind, SessionExecutionProviders::WithoutDirectMl, || {
                Ok(session(&environment, 1))
            })
            .unwrap();
        infer(&reloaded);
        assert_eq!(runtime.model_lease_count_for_test(kind), 1);
        drop(reloaded);
        assert_eq!(runtime.release_unpinned_for_test(), vec![kind.into()]);
    }
}

#[test]
fn denoise_request_keeps_retained_lease_through_idle_sweep_between_tiles() {
    if isolated("denoise_request_keeps_retained_lease_through_idle_sweep_between_tiles") {
        return;
    }
    let environment = environment();
    let runtime = AiRuntime::empty_for_test();
    let directory = tempfile::tempdir().unwrap();
    let kind = ModelKind::DenoiseRealplksr;
    let prepared = prepare(&runtime, &environment, kind, model_path(&directory));
    assert!(runtime.release_unpinned_for_test().is_empty());
    let boundaries = AtomicUsize::new(0);
    let (output, timings) = pipeline(
        &runtime,
        prepared,
        &Arc::new(AtomicBool::new(false)),
        Some(&|_, _| {
            assert_eq!(runtime.model_lease_count_for_test(kind), 1);
            assert!(runtime.release_unpinned_for_test().is_empty());
            boundaries.fetch_add(1, Ordering::Relaxed);
        }),
    )
    .unwrap();
    assert!(timings.tiles.len() > 1);
    assert_eq!(boundaries.load(Ordering::Relaxed), timings.tiles.len() + 1);
    assert_eq!(output.image.resolution(), [70, 65]);
    assert_eq!(runtime.model_lease_count_for_test(kind), 0);
    assert_eq!(runtime.release_unpinned_for_test(), vec![kind.into()]);
}

#[test]
fn ai_1126_upscale_stale_lease_stops_before_borrowing_recreated_session() {
    if isolated("ai_1126_upscale_stale_lease_stops_before_borrowing_recreated_session") {
        return;
    }
    let environment = environment();
    let runtime = AiRuntime::empty_for_test();
    let directory = tempfile::tempdir().unwrap();
    let prepared = prepare(&runtime, &environment, X, model_path(&directory));
    let recreated = Mutex::new(None);
    let result = pipeline(
        &runtime,
        prepared,
        &Arc::new(AtomicBool::new(false)),
        Some(&|done, total| {
            if done == 0 {
                return;
            }
            assert!(total > 1);
            assert_eq!(done, 1, "a stale request must not finish another tile");
            let error = runtime.with_session(X, |_| {
                Err::<(), _>(AiError::OrtStatus {
                    code: ort::sys::OrtErrorCode::ORT_DEVICE_RESET as i32,
                    detail: "injected device loss between tiles".into(),
                })
            });
            assert!(error.is_err());
            *recreated.lock().unwrap() = Some(acquire(&runtime, &environment, X));
        }),
    );
    assert!(matches!(
        result,
        Err(AiError::SessionDiscardedAfterDeviceLoss)
    ));
    assert_eq!(runtime.model_lease_count_for_test(X), 1);
    drop(recreated);
    assert_eq!(runtime.model_lease_count_for_test(X), 0);
}

#[test]
fn ai_1126_final_denoise_device_loss_does_not_continue_upscale() {
    if isolated("ai_1126_final_denoise_device_loss_does_not_continue_upscale") {
        return;
    }
    use crate::ai::final_pipeline::*;
    use crate::mangajanai_addon::{MangaAdmitted, Snapshot};
    use crate::mangajanai_trt_addon::TrtEngineSnapshot;
    const DENOISE: ModelKind = ModelKind::DenoiseRealplksr;
    const UPSCALE: ModelKind = ModelKind::UpscaleRealEsrganAnime6B;
    struct Progress<'a>(&'a AiRuntime);
    impl FinalAiProgressSink for Progress<'_> {
        fn denoising(&self, done: usize, total: usize) {
            if done == 0 {
                return;
            }
            assert!(total > 1);
            assert_eq!(done, 1);
            self.0
                .with_session(DENOISE, |_| {
                    Err::<(), _>(AiError::OrtStatus {
                        code: ort::sys::OrtErrorCode::ORT_DEVICE_RESET as i32,
                        detail: "injected device loss after denoise tile".into(),
                    })
                })
                .unwrap_err();
        }
        fn upscaling(&self, _: usize, _: usize) {
            panic!("device-lost denoise must stop before upscale");
        }
    }
    let environment = environment();
    let runtime = AiRuntime::cpu_with_session_for_test(
        DENOISE,
        SessionExecutionProviders::WithoutDirectMl,
        session(&environment, 1),
    );
    runtime.insert_session_for_test(
        UPSCALE,
        SessionExecutionProviders::WithoutDirectMl,
        session(&environment, 4),
    );
    let directory = tempfile::tempdir().unwrap();
    let manager = crate::hq_model_addon::test_support::manager(directory.path().to_owned());
    let result = execute_selected_final_ai(
        &runtime,
        &manager,
        FinalAiExecutionRequest {
            source: Arc::new(egui::ColorImage::filled([300, 300], egui::Color32::GRAY)),
            denoise_kind: Some(DENOISE),
            upscale_kind: Some(UPSCALE.into()),
            background_mode: 0,
            manga_levels_strength: 0,
            snapshot: MangaAdmitted {
                models: Arc::new(Snapshot::installed_at_for_test(3, directory.path())),
                engines: Arc::new(TrtEngineSnapshot::usable_for_test(4)),
            },
            info: Default::default(),
            upscale_snapshot: None,
        },
        &Arc::new(AtomicBool::new(false)),
        &Progress(&runtime),
    );
    let Err(FinalAiExecutionError::Failed(error)) = result else {
        panic!("device-lost denoise must fail the final request");
    };
    assert_eq!(
        error.diagnostic().kind,
        crate::ai::failure::FailureKind::Inference
    );
    assert_eq!(error.diagnostic().ort_code, None);
    assert_eq!(
        error.to_string(),
        AiError::SessionDiscardedAfterDeviceLoss.to_string()
    );
    assert!(!runtime.is_loaded(UPSCALE));
}

#[test]
fn ai_1126_final_denoise_inference_device_loss_preserves_original_failure() {
    if isolated("ai_1126_final_denoise_inference_device_loss_preserves_original_failure") {
        return;
    }
    use crate::ai::final_pipeline::*;
    use crate::mangajanai_addon::{MangaAdmitted, Snapshot};
    use crate::mangajanai_trt_addon::TrtEngineSnapshot;
    const DENOISE: ModelKind = ModelKind::DenoiseRealplksr;
    const UPSCALE: ModelKind = ModelKind::UpscaleRealEsrganAnime6B;
    const DETAIL: &str = "denoise-original-failure-1126: DML HRESULT 887A0005";
    struct Progress(AtomicUsize);
    impl FinalAiProgressSink for Progress {
        fn denoising(&self, done: usize, _: usize) {
            assert_eq!(done, 0, "the first denoise tile must fail inference");
            self.0.fetch_add(1, Ordering::Relaxed);
        }
        fn upscaling(&self, _: usize, _: usize) {
            panic!("device-lost denoise must stop before upscale");
        }
    }
    let environment = environment();
    let runtime = AiRuntime::cpu_with_session_for_test(
        DENOISE,
        SessionExecutionProviders::WithoutDirectMl,
        session(&environment, 1),
    );
    runtime.insert_session_for_test(
        UPSCALE,
        SessionExecutionProviders::WithoutDirectMl,
        session(&environment, 4),
    );
    let directory = tempfile::tempdir().unwrap();
    let manager = crate::hq_model_addon::test_support::manager(directory.path().to_owned());
    let original_error = AiError::OrtStatus {
        code: ort::sys::OrtErrorCode::ORT_EP_FAIL as i32,
        detail: DETAIL.into(),
    };
    let original_detail = original_error.to_string();
    let progress = Progress(AtomicUsize::new(0));
    let result = with_tile_failure(&runtime, DENOISE, original_error, || {
        execute_selected_final_ai(
            &runtime,
            &manager,
            FinalAiExecutionRequest {
                source: Arc::new(egui::ColorImage::filled([300, 300], egui::Color32::GRAY)),
                denoise_kind: Some(DENOISE),
                upscale_kind: Some(UPSCALE.into()),
                background_mode: 0,
                manga_levels_strength: 0,
                snapshot: MangaAdmitted {
                    models: Arc::new(Snapshot::installed_at_for_test(3, directory.path())),
                    engines: Arc::new(TrtEngineSnapshot::usable_for_test(4)),
                },
                info: Default::default(),
                upscale_snapshot: None,
            },
            &Arc::new(AtomicBool::new(false)),
            &progress,
        )
    });
    let Err(FinalAiExecutionError::Failed(error)) = result else {
        panic!("device-lost denoise must fail the final request");
    };
    assert_eq!(progress.0.load(Ordering::Relaxed), 1);
    assert_eq!(
        error.diagnostic().kind,
        crate::ai::failure::FailureKind::Inference
    );
    assert_eq!(
        error.diagnostic().ort_code,
        Some(ort::sys::OrtErrorCode::ORT_EP_FAIL as i32)
    );
    assert_eq!(error.to_string(), original_detail);
    assert!(error.to_string().contains(DETAIL));
    // The actual failing inference callback reached runtime invalidation.
    assert!(!runtime.is_loaded(DENOISE));
    assert!(!runtime.is_loaded(UPSCALE));
}

#[test]
fn idle_1308_model_only_release_does_not_request_repaint() {
    if isolated("idle_1308_model_only_release_does_not_request_repaint") {
        return;
    }
    let environment = environment();
    let runtime = Arc::new(AiRuntime::empty_for_test());
    drop(acquire(&runtime, &environment, X));
    let owner = crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(runtime.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    owner.set_idle_repaint_for_test(move || {
        observed.fetch_add(1, Ordering::Relaxed);
    });
    assert!(
        runtime
            .trt_worker_lifecycle()
            .ai_use_tracker()
            .consume_release_for_test()
    );
    let (models, external, worker) = owner.release_idle_resources();
    assert_eq!(models, vec![X.into()]);
    assert_eq!(external, 0);
    assert!(!worker);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
}
