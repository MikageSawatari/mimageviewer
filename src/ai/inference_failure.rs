//! Narrow inference-time classification, shared by session owners.
use super::AiError;

/// Stop this request for both an observed failure and a rejected stale session.
pub(crate) fn failed_due_to_device_loss(error: &AiError) -> bool {
    inference_lost_device(error) || matches!(error, AiError::SessionDiscardedAfterDeviceLoss)
}

pub(crate) fn inference_lost_device(error: &AiError) -> bool {
    let detail = match error {
        AiError::OrtStatus { code, .. }
            if *code == ort::sys::OrtErrorCode::ORT_DEVICE_RESET as i32 =>
        {
            return true;
        }
        AiError::OrtStatus { detail, .. } | AiError::Ort(detail) => detail,
        _ => return false,
    };
    let detail = detail.to_ascii_lowercase();
    [
        "887a0005",
        "887a0006",
        "887a0007",
        "887a0020",
        "dxgi_error_device_removed",
        "dxgi_error_device_hung",
        "dxgi_error_device_reset",
        "dxgi_error_driver_internal_error",
    ]
    .iter()
    .any(|marker| detail.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_1126_discarded_session_is_device_loss_without_an_ort_observation() {
        let error = AiError::SessionDiscardedAfterDeviceLoss;
        assert!(!inference_lost_device(&error));
        assert!(failed_due_to_device_loss(&error));
        assert!(!error.to_string().contains("ONNX Runtime error"));
        assert!(failed_due_to_device_loss(&AiError::Ort("887A0005".into())));
        assert!(!failed_due_to_device_loss(&AiError::Ort(
            "invalid shape".into()
        )));
    }

    #[test]
    fn ai_1126_device_loss_classification_is_narrow() {
        for marker in [
            "887A0005",
            "887a0006",
            "887A0007",
            "887a0020",
            "DXGI_ERROR_DEVICE_REMOVED",
            "dxgi_error_device_hung",
            "DXGI_ERROR_DEVICE_RESET",
            "DXGI_ERROR_DRIVER_INTERNAL_ERROR",
        ] {
            let detail =
                format!("ORT failure: {marker} The GPU device instance has been suspended");
            assert!(inference_lost_device(&AiError::Ort(detail.clone())));
            assert!(inference_lost_device(&AiError::OrtStatus {
                code: ort::sys::OrtErrorCode::ORT_EP_FAIL as i32,
                detail,
            }));
        }
        assert!(inference_lost_device(&AiError::OrtStatus {
            code: ort::sys::OrtErrorCode::ORT_DEVICE_RESET as i32,
            detail: "reset".into(),
        }));
        for detail in [
            "ExecutionProviderFailure",
            "failed in \\dml\\operator.cpp",
            "out of memory",
            "shape mismatch",
            "cudaErrorIllegalAddress illegal memory access",
            "cudaErrorLaunchFailure unspecified launch failure",
            "cudaErrorDevicesUnavailable",
        ] {
            assert!(!inference_lost_device(&AiError::OrtStatus {
                code: ort::sys::OrtErrorCode::ORT_EP_FAIL as i32,
                detail: detail.into(),
            }));
        }
        assert!(!inference_lost_device(&AiError::ImageProcessing(
            "887A0005".into()
        )));
    }
}
