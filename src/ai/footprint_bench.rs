//! Developer-only access to the product inference functions and registration result.
//! Observation is thread-local: bench_ai loads one session synchronously, then reads
//! its route. This records EP registration, not per-node execution placement.
use std::cell::Cell;
use std::path::Path;
use std::sync::{Arc, atomic::AtomicBool};

use super::AiRuntime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationRoute {
    DirectMlSelected(i32),
    OrtDefault,
    Cpu,
    TensorRt,
    Cuda,
}

impl RegistrationRoute {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DirectMlSelected(_) => "directml_selected",
            Self::OrtDefault => "ort_default",
            Self::Cpu => "cpu",
            Self::TensorRt => "tensorrt",
            Self::Cuda => "cuda",
        }
    }
}

thread_local! {
    static OBSERVING: Cell<bool> = const { Cell::new(false) };
    static ROUTE: Cell<Option<RegistrationRoute>> = const { Cell::new(None) };
}

/// Scope observation to one cold session creation; never retry a measurement.
pub fn observe_load<T>(load: impl FnOnce() -> T) -> (T, Option<RegistrationRoute>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            OBSERVING.set(false);
        }
    }
    assert!(!OBSERVING.replace(true), "nested footprint observation");
    let _reset = Reset;
    ROUTE.set(None);
    let result = load();
    (result, ROUTE.get())
}

pub(super) fn is_observing() -> bool {
    OBSERVING.get()
}

pub(super) fn record_route(route: RegistrationRoute) {
    if is_observing() {
        ROUTE.set(Some(route));
    }
}

/// Bench-only equivalent of ORT's fail-silently provider loop. Use the same
/// configured providers, order and recovered builder; observe each return value
/// instead of inferring success from the requested backend. Product calls still
/// use the original combined with_execution_providers call.
pub(super) fn register_providers(
    mut builder: ort::session::builder::SessionBuilder,
    trt: ort::ep::ExecutionProviderDispatch,
    cuda: ort::ep::ExecutionProviderDispatch,
) -> ort::session::builder::SessionBuilder {
    let mut route = RegistrationRoute::Cpu;
    for (provider, candidate) in [
        (trt, RegistrationRoute::TensorRt),
        (cuda, RegistrationRoute::Cuda),
    ] {
        builder = match builder.with_execution_providers([provider.error_on_failure()]) {
            Ok(builder) => {
                if route == RegistrationRoute::Cpu {
                    route = candidate;
                }
                builder
            }
            Err(error) => {
                crate::logger::log(format!(
                    "[bench_ai] {candidate:?} registration failed: {error}"
                ));
                error.recover()
            }
        };
    }
    record_route(route);
    builder
}

pub fn infer_erase(
    runtime: &AiRuntime,
    source: &egui::ColorImage,
    mask: &[bool],
    cancel: &Arc<AtomicBool>,
) -> Result<egui::ColorImage, String> {
    let lease = runtime
        .acquire_loaded_model(crate::ai::ModelKind::InpaintMiGan)
        .map_err(|error| error.to_string())?;
    crate::ui_erase::inpaint_migan(
        runtime,
        &lease,
        source,
        mask,
        source.resolution()[0],
        source.resolution()[1],
        None,
        cancel,
        None,
    )
    .map_err(|error| error.to_string())
}

/// Since §1.952 §3.4 this is the transient product path: each call creates,
/// infers and drops the session under the matte-only lock.
pub fn infer_matte(
    runtime: Arc<AiRuntime>,
    path: &Path,
    source: Arc<egui::ColorImage>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    crate::ui_adjustment_panel::run_local_adjust_subject_segmentation(
        runtime,
        path.to_path_buf(),
        source,
        cancel,
    )
    .map(drop)
}

/// Same fixed-input inference function used by the depth worker. The caller
/// supplies the 504² RGBA readback equivalent; no viewer/GPU renderer is started.
pub fn infer_depth(
    runtime: &AiRuntime,
    rgba_504: &[u8],
    cancel: &AtomicBool,
) -> Result<(), String> {
    crate::depth_estimation::infer_disparity(runtime, None, rgba_504, cancel).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footprint_observation_is_scoped_and_clears_the_previous_route() {
        record_route(RegistrationRoute::Cpu);
        let (value, route) = observe_load(|| {
            record_route(RegistrationRoute::DirectMlSelected(3));
            42
        });
        assert_eq!(value, 42);
        assert_eq!(route, Some(RegistrationRoute::DirectMlSelected(3)));
        assert!(!is_observing());
        assert_eq!(observe_load(|| ()).1, None);
        assert!(!is_observing());
    }
}
