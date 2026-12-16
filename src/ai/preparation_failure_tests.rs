//! Preparation failures exercise the final request without ORT or GPU sessions.
use super::*;
use crate::ai::AiError;
use crate::ai::trt_worker_lifecycle::test_support;
use crate::mangajanai_addon::{MangaAdmitted, Snapshot};
use crate::mangajanai_trt_addon::TrtEngineSnapshot;

const DENOISE: ModelKind = ModelKind::DenoiseRealplksr;
const UPSCALE: ModelKind = ModelKind::UpscaleRealEsrganAnime6B;

#[test]
fn ai_1126_missing_user_snapshot_keeps_model_unavailable_diagnostic() {
    let directory = tempfile::tempdir().unwrap();
    let manager = ModelManager::at_for_test(directory.path().to_owned());
    let runtime = AiRuntime::empty_for_test();
    let result = execute_selected_final_ai(
        &runtime,
        &manager,
        FinalAiExecutionRequest {
            source: Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::WHITE)),
            denoise_kind: None,
            upscale_kind: Some(UpscaleModelRef::User(
                crate::ai::model_catalog::UserModelId([19; 16]),
            )),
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
        &NoFinalAiProgress,
    );
    let Err(FinalAiExecutionError::Failed(failure)) = result else {
        panic!("missing user snapshot must fail before preparation");
    };
    assert_eq!(
        failure.to_string(),
        "Registered upscale model is missing from the admitted snapshot"
    );
    assert_eq!(
        failure.diagnostic().kind,
        crate::ai::failure::FailureKind::ModelLoad
    );
    assert_eq!(failure.diagnostic().ort_code, None);
}

thread_local! {
    static FAILURE: std::cell::RefCell<Option<(UpscaleModelRef, AiError)>> = const {
        std::cell::RefCell::new(None)
    };
}

pub(super) fn inject_preparation_error(kind: UpscaleModelRef) -> Result<(), AiError> {
    FAILURE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(|(target, _)| *target == kind) {
            Err(slot.take().unwrap().1)
        } else {
            Ok(())
        }
    })
}

fn run_failure(
    kind: ModelKind,
    error: AiError,
) -> (Result<FinalAiExecutionOutput, FinalAiExecutionError>, usize) {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            FAILURE.with(|slot| *slot.borrow_mut() = None);
        }
    }
    let directory = tempfile::tempdir().unwrap();
    let manager = crate::hq_model_addon::test_support::manager(directory.path().to_owned());
    let pipeline = test_support::fake_pipeline();
    let runtime = AiRuntime::empty_with_lifecycle_for_test(pipeline.owner);
    FAILURE.with(|slot| {
        assert!(slot.borrow().is_none());
        *slot.borrow_mut() = Some((kind.into(), error));
    });
    let _clear = Clear;
    let result = execute_selected_final_ai(
        &runtime,
        &manager,
        FinalAiExecutionRequest {
            source: Arc::new(egui::ColorImage::filled([32, 32], egui::Color32::WHITE)),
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
        &NoFinalAiProgress,
    );
    FAILURE.with(|slot| {
        assert!(
            slot.borrow().is_none(),
            "preparation must consume the error"
        )
    });
    (result, pipeline.infer_calls.load(Ordering::Acquire))
}

#[test]
fn ai_1126_final_preparation_device_loss_aborts_either_stage_before_inference() {
    for kind in [DENOISE, UPSCALE] {
        for error in [
            AiError::SessionDiscardedAfterDeviceLoss,
            AiError::OrtStatus {
                code: ort::sys::OrtErrorCode::ORT_EP_FAIL as i32,
                detail: "preparation-1126 HRESULT 887A0005".into(),
            },
            AiError::Ort("preparation-1126 DXGI_ERROR_DEVICE_REMOVED".into()),
        ] {
            let detail = error.to_string();
            let code = match &error {
                AiError::OrtStatus { code, .. } => Some(*code),
                _ => None,
            };
            let (result, calls) = run_failure(kind, error);
            let Err(FinalAiExecutionError::Failed(failure)) = result else {
                panic!("device-lost preparation must fail the entire request");
            };
            assert_eq!(failure.to_string(), detail);
            assert_eq!(
                failure.diagnostic().kind,
                crate::ai::failure::FailureKind::Inference
            );
            assert_eq!(failure.diagnostic().ort_code, code);
            assert_eq!(calls, 0);
        }
    }
}

#[test]
fn ai_1126_final_ordinary_preparation_failure_keeps_other_stage_success() {
    for kind in [DENOISE, UPSCALE] {
        let (result, calls) =
            run_failure(kind, AiError::ImageProcessing("invalid model graph".into()));
        let output =
            result.unwrap_or_else(|_| panic!("ordinary load failure must retain the other stage"));
        assert_eq!(output.used_upscale, kind == DENOISE);
        assert_eq!(calls, 1);
    }
}
