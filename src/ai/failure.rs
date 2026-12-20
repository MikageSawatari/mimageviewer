//! Allowlisted failure information travels separately from local detailed text.
use super::AiError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FailureKind {
    Inference,
    ModelLoad,
    ImageProcessing,
    Io,
    Unknown,
}
impl FailureKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Inference => "推論エラー",
            Self::ModelLoad => "モデル読込",
            Self::ImageProcessing => "画像処理",
            Self::Io => "入出力",
            Self::Unknown => "詳細不明",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FailureDiagnostic {
    pub(crate) kind: FailureKind,
    pub(crate) ort_code: Option<i32>,
}

pub(crate) struct FinalAiFailure {
    detail: String,
    diagnostic: FailureDiagnostic,
    observed_at: Option<crate::diagnostic_time::LocalDateTime>,
}
impl FinalAiFailure {
    pub(crate) fn observed_at(&self) -> Option<crate::diagnostic_time::LocalDateTime> {
        self.observed_at
    }
    pub(crate) fn diagnostic(&self) -> FailureDiagnostic {
        self.diagnostic
    }
    pub(crate) fn model_load(error: AiError) -> Self {
        let mut failure = Self::from(error);
        failure.diagnostic.kind = FailureKind::ModelLoad;
        // load_requested_model already logged the original error. Preserve the
        // former public pipeline summary for Remote/materialization consumers.
        failure.detail = "no usable AI model (load failed)".into();
        failure
    }
    pub(crate) fn model_unavailable(detail: &'static str) -> Self {
        Self {
            detail: detail.into(),
            observed_at: crate::diagnostic_time::LocalDateTime::now(),
            diagnostic: FailureDiagnostic {
                kind: FailureKind::ModelLoad,
                ort_code: None,
            },
        }
    }
}
impl From<AiError> for FinalAiFailure {
    fn from(error: AiError) -> Self {
        let (kind, ort_code) = match &error {
            AiError::OrtStatus { code, .. } => (FailureKind::Inference, Some(*code)),
            AiError::Ort(_)
            | AiError::InvalidTileOutput(_)
            | AiError::SessionDiscardedAfterDeviceLoss => (FailureKind::Inference, None),
            AiError::ModelNotFound(_) | AiError::BuiltinTrtEngineMissing(_) => {
                (FailureKind::ModelLoad, None)
            }
            AiError::ImageProcessing(_) => (FailureKind::ImageProcessing, None),
            AiError::Io(_) => (FailureKind::Io, None),
            AiError::Cancelled => (FailureKind::Unknown, None),
        };
        Self {
            detail: error.to_string(),
            observed_at: crate::diagnostic_time::LocalDateTime::now(),
            diagnostic: FailureDiagnostic { kind, ort_code },
        }
    }
}
impl From<String> for FinalAiFailure {
    fn from(detail: String) -> Self {
        Self {
            detail,
            observed_at: crate::diagnostic_time::LocalDateTime::now(),
            diagnostic: FailureDiagnostic {
                kind: FailureKind::Unknown,
                ort_code: None,
            },
        }
    }
}
impl std::fmt::Display for FinalAiFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ai_1126_discarded_session_diagnostic_has_no_synthetic_ort_code() {
        let error = AiError::SessionDiscardedAfterDeviceLoss;
        let detail = error.to_string();
        let failure = FinalAiFailure::from(error);
        assert_eq!(
            failure.diagnostic(),
            FailureDiagnostic {
                kind: FailureKind::Inference,
                ort_code: None,
            }
        );
        assert_eq!(failure.to_string(), detail);
    }
    #[test]
    fn invalid_tile_output_is_an_inference_failure_without_an_ort_code() {
        let error = AiError::InvalidTileOutput(crate::ai::upscale::TileOutputError::ElementCount {
            expected: 48,
            actual: 16,
        });
        let detail = error.to_string();
        let failure = FinalAiFailure::from(error);
        assert_eq!(
            failure.diagnostic(),
            FailureDiagnostic {
                kind: FailureKind::Inference,
                ort_code: None,
            }
        );
        assert_eq!(failure.to_string(), detail);
    }
    #[test]
    fn ai_failure_diagnostic_classifies_types_without_parsing_raw_messages() {
        let raw = r"OOM C:\private\secret.zip file.png search=query driver DEVICE_REMOVED";
        for (error, kind, code) in [
            (AiError::Ort(raw.into()), FailureKind::Inference, None),
            (
                AiError::OrtStatus {
                    code: 15,
                    detail: raw.into(),
                },
                FailureKind::Inference,
                Some(15),
            ),
            (
                AiError::ImageProcessing(raw.into()),
                FailureKind::ImageProcessing,
                None,
            ),
            (
                AiError::Io(std::io::Error::other(raw)),
                FailureKind::Io,
                None,
            ),
        ] {
            let failure = FinalAiFailure::from(error);
            assert_eq!(
                failure.diagnostic(),
                FailureDiagnostic {
                    kind,
                    ort_code: code
                }
            );
            assert!(
                failure.to_string().contains(raw),
                "local detailed text is retained"
            );
        }
        let unknown = FinalAiFailure::from(raw.to_owned());
        assert_eq!(unknown.diagnostic().kind, FailureKind::Unknown);
        let load = FinalAiFailure::model_load(AiError::OrtStatus {
            code: 3,
            detail: raw.into(),
        });
        assert_eq!(
            load.diagnostic(),
            FailureDiagnostic {
                kind: FailureKind::ModelLoad,
                ort_code: Some(3)
            }
        );
        assert_eq!(load.to_string(), "no usable AI model (load failed)");
    }
}
