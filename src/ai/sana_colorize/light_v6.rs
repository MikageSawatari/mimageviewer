//! One independently owned Light V6 generator session; no upstream inference code.
use std::path::Path;

use ort::{session::Session, value::Tensor};

use super::{
    AiColorizeResult,
    input::{AiColorizeInputKind, SanaInput},
    service::{SanaInferError, SanaRunner},
    session::SessionLoadError,
    tags::AiColorizeTags,
};
use crate::ai::{AiError, runtime::directml};

/// Fixed by the caller before opening admission. A DirectML failure never
/// changes this choice to CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LightV6ExecutionTarget {
    DirectMl,
    Cpu,
}

pub(super) struct LightV6Runner {
    target: LightV6ExecutionTarget,
    session: Option<Session>,
}

type EnvironmentInitializer = fn() -> Result<&'static ort::environment::Environment, AiError>;

fn environment_initializer(target: LightV6ExecutionTarget) -> EnvironmentInitializer {
    match target {
        LightV6ExecutionTarget::DirectMl | LightV6ExecutionTarget::Cpu => {
            crate::ai::runtime::sana_ort_environment
        }
    }
}

/// The process runtime is initialized independently of the per-session target.
/// Only the session factory may select CPU; initialization failure closes admission.
fn load_session_with<E, S>(
    target: LightV6ExecutionTarget,
    initialize: impl FnOnce() -> Result<E, AiError>,
    create_session: impl FnOnce(E, LightV6ExecutionTarget) -> Result<S, SessionLoadError>,
) -> Result<S, SessionLoadError> {
    let environment =
        initialize().map_err(|error| SessionLoadError::DirectMlUnavailable(error.to_string()))?;
    create_session(environment, target)
}

impl LightV6Runner {
    pub(super) fn new(target: LightV6ExecutionTarget) -> Self {
        Self {
            target,
            session: None,
        }
    }

    fn load(&mut self, model_dir: &Path, profile: Option<&Path>) -> Result<(), SessionLoadError> {
        let path = model_dir.join("v6_generator.onnx");
        self.session = Some(load_session_with(
            self.target,
            environment_initializer(self.target),
            |environment, target| match target {
                LightV6ExecutionTarget::DirectMl => {
                    directml::create_session_directml_only_profiled(environment, &path, profile)
                        .map_err(SessionLoadError::from)
                }
                LightV6ExecutionTarget::Cpu => {
                    directml::create_session_cpu_only_profiled(environment, &path, profile)
                        .map_err(|error| SessionLoadError::Failed(error.to_string()))
                }
            },
        )?);
        Ok(())
    }

    fn run(
        &mut self,
        input: &SanaInput,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AiColorizeResult>, AiError> {
        if cancelled() {
            return Ok(None);
        }
        if input.kind != AiColorizeInputKind::LightV6
            || !input.valid()
            || (input.w, input.h) != (512, 512)
        {
            return Err(AiError::ImageProcessing("Invalid Light V6 input".into()));
        }
        let (w, h) = (input.w, input.h);
        let tensor = |shape: Vec<i64>, data: Vec<f32>| {
            Tensor::from_array((shape, data))
                .map_err(|e| AiError::ort_status(&e, format!("Light V6 input tensor: {e}")))
        };
        let luma = tensor(
            vec![1, 1, h as i64, w as i64],
            input
                .luma
                .iter()
                .map(|&v| f32::from(v) / 127.5 - 1.)
                .collect(),
        )?;
        let sam0 = tensor(
            vec![1, 256, (h / 16) as i64, (w / 16) as i64],
            vec![0.; 256 * (h / 16) * (w / 16)],
        )?;
        let sam1 = tensor(
            vec![1, 256, (h / 32) as i64, (w / 32) as i64],
            vec![0.; 256 * (h / 32) * (w / 32)],
        )?;
        let wd14 = tensor(vec![1, 1024], vec![0.; 1024])?;
        let inputs = ort::inputs!["L_bw" => luma, "sam_level0" => sam0,
            "sam_level1" => sam1, "wd14_embedding" => wd14];
        let outputs = {
            let _guard = (self.target == LightV6ExecutionTarget::DirectMl)
                .then(crate::ai::gpu_pressure::GpuInferenceGuard::new);
            self.session
                .as_mut()
                .expect("sessions loaded by worker")
                .run(inputs)
                .map_err(|e| AiError::ort_status(&e, format!("Light V6 generator: {e}")))?
        };
        if cancelled() {
            return Ok(None);
        }
        let value = outputs
            .get("rgb_pred")
            .ok_or_else(|| AiError::ImageProcessing("Light V6 missing rgb_pred".into()))?;
        let (shape, data) = value
            .try_extract_tensor::<f32>()
            .map_err(|e| AiError::ort_status(&e, format!("Light V6 output: {e}")))?;
        let rgb = rgb_bytes(shape, data, w, h)?;
        Ok(Some(AiColorizeResult { w, h, rgb }))
    }
}

fn rgb_bytes(shape: &[i64], data: &[f32], w: usize, h: usize) -> Result<Vec<u8>, AiError> {
    let pixels = w * h;
    if shape != [1, 3, h as i64, w as i64]
        || data.len() != pixels * 3
        || data.iter().any(|v| !v.is_finite())
    {
        return Err(AiError::ImageProcessing(
            "Light V6 invalid or non-finite rgb_pred".into(),
        ));
    }
    let mut rgb = Vec::with_capacity(pixels * 3);
    for i in 0..pixels {
        for channel in 0..3 {
            rgb.push(
                ((data[channel * pixels + i] + 1.) * 127.5)
                    .round()
                    .clamp(0., 255.) as u8,
            );
        }
    }
    Ok(rgb)
}

impl SanaRunner for LightV6Runner {
    fn diagnostic_backend(&self) -> crate::previous_run_diagnostics::checkpoint::DiagnosticBackend {
        use crate::previous_run_diagnostics::checkpoint::DiagnosticBackend;
        match self.target {
            LightV6ExecutionTarget::DirectMl => DiagnosticBackend::DirectMl,
            LightV6ExecutionTarget::Cpu => DiagnosticBackend::Cpu,
        }
    }
    fn load_sessions(&mut self, model_dir: &Path) -> Result<(), SessionLoadError> {
        self.load(model_dir, None)
    }
    fn release_sessions(&mut self) {
        self.session = None;
    }
    fn infer(
        &mut self,
        input: &SanaInput,
        _tags: AiColorizeTags,
        cancelled: &mut dyn FnMut() -> bool,
    ) -> Result<Option<AiColorizeResult>, SanaInferError> {
        self.run(input, cancelled).map_err(SanaInferError::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn light_v6_targets_use_sana_process_environment_initializer() {
        for target in [
            LightV6ExecutionTarget::DirectMl,
            LightV6ExecutionTarget::Cpu,
        ] {
            assert!(std::ptr::fn_addr_eq(
                environment_initializer(target),
                crate::ai::runtime::sana_ort_environment as EnvironmentInitializer,
            ));
        }
    }

    #[test]
    fn light_v6_runtime_initialization_errors_close_admission_for_both_targets() {
        for target in [
            LightV6ExecutionTarget::DirectMl,
            LightV6ExecutionTarget::Cpu,
        ] {
            for error in [
                AiError::Ort("runtime initialization failed".into()),
                AiError::OrtStatus {
                    code: 1,
                    detail: "typed runtime failure".into(),
                },
                AiError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "missing runtime DLL",
                )),
            ] {
                let expected = error.to_string();
                let result: Result<(), SessionLoadError> = load_session_with(
                    target,
                    || Err::<(), _>(error),
                    |_, _| panic!("session creation must not run after runtime failure"),
                );
                assert!(
                    matches!(result, Err(SessionLoadError::DirectMlUnavailable(reason)) if reason == expected)
                );
            }
        }
    }

    #[test]
    fn light_v6_rgb_round_clamp_and_reject_nonfinite() {
        assert_eq!(
            rgb_bytes(&[1, 3, 1, 2], &[-2., 0., 1., 0.5, -1., 2.], 2, 1).unwrap(),
            [0, 255, 0, 128, 191, 255]
        );
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(rgb_bytes(&[1, 3, 1, 1], &[bad, 0., 0.], 1, 1).is_err());
        }
        assert!(rgb_bytes(&[1, 1, 1, 3], &[0.; 3], 1, 1).is_err());
    }
    #[test]
    fn light_v6_cancel_before_run_needs_no_session_and_counts_no_steps() {
        let mut runner = LightV6Runner::new(LightV6ExecutionTarget::Cpu);
        let input = SanaInput::from_edit_result_with_kind(
            &eframe::egui::ColorImage::filled([1, 1], eframe::egui::Color32::WHITE),
            AiColorizeInputKind::LightV6,
        );
        assert!(
            runner
                .infer(&input, AiColorizeTags::default(), &mut || true)
                .unwrap()
                .is_none()
        );
        assert_eq!(runner.step_counts(), (0, 0));
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;

    fn compare(target: LightV6ExecutionTarget) {
        let (Some(models), Some(refs), Some(pages)) = (
            std::env::var_os("MIV_LIGHT_V6_MODEL_DIR"),
            std::env::var_os("MIV_LIGHT_V6_REF_DIR"),
            std::env::var_os("MIV_LIGHT_V6_PAGES_DIR"),
        ) else {
            eprintln!(
                "Light V6 comparison skipped: set MIV_LIGHT_V6_MODEL_DIR, MIV_LIGHT_V6_REF_DIR and MIV_LIGHT_V6_PAGES_DIR"
            );
            return;
        };
        crate::test_gpu_group::assert_gpu_test_group();
        let _lock = crate::data_dir::test_override_lock();
        let scratch = tempfile::tempdir().expect("isolated Light V6 runtime scratch");
        crate::data_dir::set_test_override(Some(scratch.path().to_path_buf()));
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::data_dir::set_test_override(None);
            }
        }
        let _restore = Restore;
        let mut runner = LightV6Runner::new(target);
        runner
            .load(Path::new(&models), Some(&scratch.path().join("v6-profile")))
            .expect("Light V6 session load");
        for page in ["bj1_007", "bj1_025"] {
            let source = image::open(Path::new(&pages).join(format!("{page}.png")))
                .unwrap()
                .to_rgba8();
            let input = SanaInput::from_edit_result_with_kind(
                &eframe::egui::ColorImage::from_rgba_unmultiplied(
                    [source.width() as usize, source.height() as usize],
                    source.as_raw(),
                ),
                AiColorizeInputKind::LightV6,
            );
            let actual = runner.run(&input, &mut || false).unwrap().unwrap();
            assert_eq!((actual.w, actual.h), (512, 512));
            let expected = image::open(Path::new(&refs).join(format!("{page}__raw512.png")))
                .unwrap()
                .to_rgb8();
            assert_eq!(expected.dimensions(), (512, 512));
            let mad = actual
                .rgb
                .iter()
                .zip(expected.as_raw())
                .map(|(&a, &b)| (f64::from(a) - f64::from(b)).abs())
                .sum::<f64>()
                / actual.rgb.len() as f64;
            assert!(mad < 1., "{target:?} {page}: MAD={mad}");
            eprintln!("Light V6 {target:?} {page}: MAD={mad}");
        }
        let profile = runner.session.as_mut().unwrap().end_profiling().unwrap();
        let events: serde_json::Value =
            serde_json::from_slice(&std::fs::read(profile).unwrap()).unwrap();
        let expected_provider = match target {
            LightV6ExecutionTarget::DirectMl => "DmlExecutionProvider",
            LightV6ExecutionTarget::Cpu => "CPUExecutionProvider",
        };
        assert!(
            events
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["args"]["provider"].as_str() == Some(expected_provider)),
            "no executed {expected_provider} kernel in profile"
        );
        if target == LightV6ExecutionTarget::Cpu {
            assert!(
                !events
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["args"]["provider"].as_str() == Some("DmlExecutionProvider"))
            );
        }
    }

    #[test]
    fn light_v6_directml_matches_raw512_reference_when_configured() {
        compare(LightV6ExecutionTarget::DirectMl);
    }
    #[test]
    fn light_v6_cpu_matches_raw512_reference_when_configured() {
        compare(LightV6ExecutionTarget::Cpu);
    }
}
