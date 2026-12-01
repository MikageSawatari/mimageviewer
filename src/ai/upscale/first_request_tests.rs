use super::*;
use std::sync::atomic::AtomicUsize;

#[test]
fn cold_trt_request_does_not_load_parent_model_or_infer_scale() {
    let crate::ai::trt_worker_lifecycle::test_support::FakePipeline {
        owner,
        infer_calls,
        starts,
        ..
    } = crate::ai::trt_worker_lifecycle::test_support::fake_pipeline();
    let runtime = AiRuntime::empty_with_lifecycle_for_test(owner.clone());
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("worker-only.onnx");
    // Deliberately invalid ONNX: any parent session preparation would fail.
    std::fs::write(&path, b"worker-only model path").unwrap();
    let kind = ModelKind::UpscaleRealEsrganAnime6B;
    let cancel = Arc::new(AtomicBool::new(false));
    let prepared = PreparedModel::prepare(&runtime, kind, path, &cancel).unwrap();
    assert!(prepared.route.uses_worker());
    // Once prepared, changing the lifecycle cannot reroute this request.
    owner.select_backend(super::super::AiBackend::DirectMl);
    let input = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
        9,
        7,
        image::Rgb([51, 102, 153]),
    ));
    let (output, timings) =
        upscale_with_timings(&runtime, prepared, &input, &cancel, Some(8)).unwrap();
    assert_eq!(output.size, [36, 28]);
    assert!(output.pixels.iter().all(|pixel| {
        let rgba = pixel.to_array();
        rgba[3] == 255
            && rgba[..3]
                .iter()
                .zip([51_u8, 102, 153])
                .all(|(&actual, expected)| actual.abs_diff(expected) <= 1)
    }));
    assert!(!runtime.is_loaded(kind));
    assert_eq!(starts.load(Ordering::Acquire), 1);
    assert_eq!(infer_calls.load(Ordering::Acquire), timings.tiles.len());
    assert!(timings.tiles.iter().all(|timing| timing.route == "trt"));
    assert_eq!(timings.scale, 4);
}

#[test]
fn prepared_model_cancel_and_missing_path_do_not_route_or_load() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("model.onnx");
    std::fs::write(&path, b"model").unwrap();
    let kind = ModelKind::UpscaleRealEsrganAnime6B;
    let cancelled = AtomicBool::new(true);
    assert!(matches!(
        PreparedModel::prepare_with(
            kind,
            path.clone(),
            &cancelled,
            || panic!("cancelled request must not route"),
            |_| panic!("cancelled request must not load")
        ),
        Err(AiError::Cancelled)
    ));
    assert!(matches!(
        PreparedModel::prepare_with(
            kind,
            directory.path().join("absent.onnx"),
            &AtomicBool::new(false),
            || panic!("missing model must not route"),
            |_| panic!("missing model must not load")
        ),
        Err(AiError::ModelNotFound(_))
    ));
    let cancel = AtomicBool::new(false);
    assert!(matches!(
        PreparedModel::prepare_with(
            kind,
            path,
            &cancel,
            || {
                cancel.store(true, Ordering::Release);
                Ok(super::super::trt_worker_lifecycle::TrtInferenceRoute::direct_ml())
            },
            |_| panic!("cancellation after route wins over loading")
        ),
        Err(AiError::Cancelled)
    ));
}

#[test]
fn unsupported_local_model_is_rejected_before_model_load() {
    let runtime = AiRuntime::empty_for_test();
    let model = PreparedModel::local(ModelKind::InpaintMiGan, PathBuf::from("unsupported.onnx"));
    let loads = AtomicUsize::new(0);
    let result = upscale_with_timings_using(
        &runtime,
        model,
        &image::DynamicImage::new_rgb8(1, 1),
        &Arc::new(AtomicBool::new(false)),
        None,
        None,
        None,
        &|_, _| {
            loads.fetch_add(1, Ordering::AcqRel);
            Ok(None)
        },
    );
    assert!(matches!(result, Err(AiError::ImageProcessing(_))));
    assert_eq!(loads.load(Ordering::Acquire), 0);
}
