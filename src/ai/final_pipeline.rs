use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::upscale::PreparedModel;
use super::upscale_selection::{AiResultInfo, FinalAiSelection};
use super::{ModelKind, model_manager::ModelManager, runtime::AiRuntime};

pub(crate) trait FinalAiProgressSink {
    fn loading_model(&self, _kind: ModelKind) {}
    fn denoising(&self, _completed_tiles: usize, _total_tiles: usize) {}
    fn upscaling(&self, _completed_tiles: usize, _total_tiles: usize) {}
}

pub(crate) struct NoFinalAiProgress;
impl FinalAiProgressSink for NoFinalAiProgress {}

pub(crate) struct FinalAiExecutionRequest {
    pub(crate) source: Arc<egui::ColorImage>,
    pub(crate) denoise_kind: Option<ModelKind>,
    pub(crate) upscale_kind: Option<ModelKind>,
    pub(crate) background_mode: u8,
    pub(crate) snapshot: crate::mangajanai_addon::MangaAdmitted,
    pub(crate) info: AiResultInfo,
}

/// Route identity captured from each prepared request, never from completion-time state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct FinalAiRouteGenerations {
    pub(crate) denoise: Option<super::trt_worker_lifecycle::TrtRouteGeneration>,
    pub(crate) upscale: Option<super::trt_worker_lifecycle::TrtRouteGeneration>,
}

pub(crate) struct FinalAiExecutionOutput {
    pub(crate) image: egui::ColorImage,
    pub(crate) source_size: [usize; 2],
    pub(crate) used_upscale: bool,
    pub(crate) info: AiResultInfo,
    pub(crate) routes: FinalAiRouteGenerations,
}

pub(crate) enum FinalAiExecutionError {
    Cancelled,
    Failed(super::failure::FinalAiFailure),
}

/// AI stages admitted for the original input canvas. Result provenance overrides
/// `upscale` with the worker's `used_upscale`; denoise remains the input-range fact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FinalAiStages {
    pub(crate) denoise: bool,
    pub(crate) upscale: bool,
    pub(crate) info: AiResultInfo,
}

pub(crate) fn final_ai_stages_in_range(
    mode: crate::settings::AiFeatureMode,
    params: &crate::adjustment::AdjustParams,
    [width, height]: [usize; 2],
    upscale_limit: crate::ai::upscale::AiProcessSizeLimit,
    denoise_limit: crate::ai::upscale::AiProcessSizeLimit,
) -> FinalAiStages {
    FinalAiStages {
        info: AiResultInfo::default(),
        denoise: effective_denoise_request(mode, params).is_some()
            && crate::ai::upscale::should_process_rect(width as u32, height as u32, denoise_limit),
        upscale: effective_upscale_request(mode, params).is_some()
            && crate::ai::upscale::should_process_rect(width as u32, height as u32, upscale_limit),
    }
}

pub(crate) fn effective_base_upscale_request(
    mode: crate::settings::AiFeatureMode,
    params: &crate::adjustment::AdjustParams,
) -> Option<Option<ModelKind>> {
    if matches!(mode, crate::settings::AiFeatureMode::Disabled) {
        return None;
    }
    let request = params.upscale_model_kind()?;
    match request {
        None => Some(None),
        Some(kind) if mode.allows_upscale_model(kind) => Some(Some(kind)),
        Some(_) => None,
    }
}

/// Compatibility projection for candidate-only callers. Concrete resolution is worker-only.
pub(crate) fn effective_upscale_request(
    mode: crate::settings::AiFeatureMode,
    params: &crate::adjustment::AdjustParams,
) -> Option<Option<ModelKind>> {
    if super::upscale_selection::upscale_candidate(mode, params) {
        Some(effective_base_upscale_request(mode, params).flatten())
    } else {
        None
    }
}

pub(crate) fn effective_denoise_request(
    mode: crate::settings::AiFeatureMode,
    params: &crate::adjustment::AdjustParams,
) -> Option<ModelKind> {
    mode.allows_denoise()
        .then(|| params.denoise_model_kind())
        .flatten()
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SelectedFinalAiModels {
    pub(crate) denoise: Option<ModelKind>,
    pub(crate) upscale: Option<ModelKind>,
    pub(crate) info: AiResultInfo,
}

/// `category_override` は「表示側が既に分類済みならその答えを使う」ための入口。
/// auto upscale のモデル選択は分類結果に依存するので、同じページの別経路 (Ctrl+E の
/// プリセット再合成など) が表示と違うモデルを選ばないようにする。`None` ならここで分類する。
pub(crate) fn select_final_ai_models(
    source: &egui::ColorImage,
    params: &crate::adjustment::AdjustParams,
    mode: crate::settings::AiFeatureMode,
    upscale_limit: crate::ai::upscale::AiProcessSizeLimit,
    denoise_limit: crate::ai::upscale::AiProcessSizeLimit,
    category_override: Option<crate::ai::ImageCategory>,
    snapshot: impl Into<crate::mangajanai_addon::MangaAdmitted>,
) -> Option<SelectedFinalAiModels> {
    let selection = FinalAiSelection {
        params: params.clone(),
        mode,
        upscale_limit,
        denoise_limit,
        snapshot: snapshot.into(),
    };
    assert!(
        !selection.preparing(),
        "AI admission must await MangaJaNai verification"
    );
    let stages = final_ai_stages_in_range(mode, params, source.size, upscale_limit, denoise_limit);
    let denoise = stages
        .denoise
        .then(|| effective_denoise_request(mode, params))
        .flatten();
    let info = super::upscale_selection::resolve_upscale(source, &selection, category_override);
    (denoise.is_some() || info.upscale_model.is_some() || info.manga_unavailable.is_some())
        .then_some(SelectedFinalAiModels {
            denoise,
            upscale: info.upscale_model,
            info,
        })
}

/// All inputs are logical until this worker boundary. Pixel-dependent selection is
/// made after color adjustment, before background compositing and denoise.
pub(crate) fn prepare_final_ai(
    source: Arc<egui::ColorImage>,
    adjust_before_ai: bool,
    selection: &FinalAiSelection,
) -> (Arc<egui::ColorImage>, SelectedFinalAiModels) {
    let source = if adjust_before_ai && !selection.params.is_color_identity() {
        Arc::new(crate::adjustment::apply_adjustments_fast(
            &source,
            &selection.params,
        ))
    } else {
        source
    };
    let models = select_final_ai_models(
        &source,
        &selection.params,
        selection.mode,
        selection.upscale_limit,
        selection.denoise_limit,
        None,
        selection.snapshot.clone(),
    )
    .unwrap_or_default();
    (source, models)
}

pub(crate) fn execute_selected_final_ai(
    runtime: &AiRuntime,
    manager: &ModelManager,
    request: FinalAiExecutionRequest,
    cancel: &Arc<AtomicBool>,
    progress: &dyn FinalAiProgressSink,
) -> Result<FinalAiExecutionOutput, FinalAiExecutionError> {
    if cancel.load(Ordering::Acquire) {
        return Err(FinalAiExecutionError::Cancelled);
    }
    let source_size = request.source.size;
    let trt_source = request.upscale_kind.and_then(|kind| {
        super::trt_model_source::TrtModelSource::from_admitted(kind, &request.snapshot)
    });
    let denoise_load = load_requested_model(
        runtime,
        manager,
        request.denoise_kind,
        &request.snapshot.models,
        cancel,
        progress,
        None,
    );
    if cancel.load(Ordering::Acquire) {
        return Err(FinalAiExecutionError::Cancelled);
    }
    let upscale_load = load_requested_model(
        runtime,
        manager,
        request.upscale_kind,
        &request.snapshot.models,
        cancel,
        progress,
        trt_source.as_ref(),
    );
    if cancel.load(Ordering::Acquire) {
        return Err(FinalAiExecutionError::Cancelled);
    }
    let denoise_model = denoise_load
        .as_ref()
        .ok()
        .and_then(|m| m.as_ref())
        .map(|m| m.kind);
    let upscale_model = upscale_load
        .as_ref()
        .ok()
        .and_then(|m| m.as_ref())
        .map(|m| m.kind);
    let routes = FinalAiRouteGenerations {
        denoise: denoise_load
            .as_ref()
            .ok()
            .and_then(|model| model.as_ref())
            .map(|model| model.route.generation()),
        upscale: upscale_load
            .as_ref()
            .ok()
            .and_then(|model| model.as_ref())
            .map(|model| model.route.generation()),
    };
    if request.upscale_kind.is_some_and(ModelKind::is_mangajanai) && upscale_model.is_none() {
        return Err(FinalAiExecutionError::Failed(
            upscale_load.err().unwrap_or_else(|| {
                super::failure::FinalAiFailure::model_unavailable(
                    "verified MangaJaNai model is unavailable",
                )
            }),
        ));
    }
    let mut info = request.info;
    info.upscale_model = upscale_model;
    if denoise_model.is_none()
        && upscale_model.is_none()
        && request.denoise_kind.is_none()
        && request.upscale_kind.is_none()
    {
        return Ok(FinalAiExecutionOutput {
            image: (*request.source).clone(),
            source_size,
            used_upscale: false,
            info,
            routes,
        });
    }
    if denoise_model.is_none() && upscale_model.is_none() {
        return Err(FinalAiExecutionError::Failed(
            denoise_load
                .err()
                .or_else(|| upscale_load.err())
                .unwrap_or_else(|| {
                    super::failure::FinalAiFailure::model_unavailable(
                        "no usable AI model (load failed)",
                    )
                }),
        ));
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(FinalAiExecutionError::Cancelled);
    }
    let source = request.source;
    let background = if request.background_mode == 1 {
        [255, 255, 255]
    } else {
        [0, 0, 0]
    };
    let mut image = final_ai_input(&source, upscale_model.is_some(), background);

    if let Some(model) = denoise_load.ok().flatten() {
        let tile_progress = |completed, total| progress.denoising(completed, total);
        match crate::ai::denoise::denoise_with_progress(
            runtime,
            model,
            &image,
            cancel,
            Some(&tile_progress),
        ) {
            Ok(denoised) if upscale_model.is_some() => {
                image = crate::app::color_image_to_dynamic(&denoised);
            }
            Ok(denoised) => {
                return Ok(FinalAiExecutionOutput {
                    image: denoised,
                    source_size,
                    used_upscale: false,
                    info,
                    routes,
                });
            }
            Err(_error) if cancel.load(Ordering::Relaxed) => {
                return Err(FinalAiExecutionError::Cancelled);
            }
            Err(error) if upscale_model.is_none() => {
                return Err(FinalAiExecutionError::Failed(error.into()));
            }
            Err(error) => {
                crate::logger::log(format!("[AI] Final denoise failed: {error}"));
            }
        }
    }

    let Some(model) = upscale_load.ok().flatten() else {
        return Err(FinalAiExecutionError::Failed(
            super::failure::FinalAiFailure::model_unavailable("no upscale model after denoise"),
        ));
    };
    let kind = model.kind;
    let tile_progress = |completed, total| progress.upscaling(completed, total);
    match crate::ai::upscale::upscale_to_max_dim_with_progress(
        runtime,
        model,
        &image,
        cancel,
        crate::canonical_image_loader::CANONICAL_RASTER_MAX_LONG_EDGE,
        Some(&tile_progress),
    ) {
        Ok(result) => Ok(FinalAiExecutionOutput {
            image: crate::app::clamp_color_image_for_gpu(result.image),
            source_size,
            used_upscale: result.used_upscale,
            routes,
            info: AiResultInfo {
                upscale_model: result.used_upscale.then_some(kind),
                ..info
            },
        }),
        Err(_) if cancel.load(Ordering::Relaxed) => Err(FinalAiExecutionError::Cancelled),
        Err(error) => Err(FinalAiExecutionError::Failed(error.into())),
    }
}

pub(crate) fn final_ai_input(
    source: &egui::ColorImage,
    upscale: bool,
    background: [u8; 3],
) -> image::DynamicImage {
    if upscale {
        crate::app::color_image_to_dynamic_composited(source, background)
    } else {
        crate::app::color_image_to_dynamic(source)
    }
}

pub(crate) fn model_path_for_request(
    manager: &ModelManager,
    kind: ModelKind,
    snapshot: &crate::mangajanai_addon::Snapshot,
) -> Option<std::path::PathBuf> {
    if kind.is_mangajanai() {
        snapshot.path(kind).map(std::path::Path::to_path_buf)
    } else {
        manager.model_path(kind)
    }
}

fn load_requested_model(
    runtime: &AiRuntime,
    manager: &ModelManager,
    kind: Option<ModelKind>,
    snapshot: &crate::mangajanai_addon::Snapshot,
    cancel: &AtomicBool,
    progress: &dyn FinalAiProgressSink,
    trt_source: Option<&super::trt_model_source::TrtModelSource>,
) -> Result<Option<PreparedModel>, super::failure::FinalAiFailure> {
    load_requested_model_with(
        kind,
        progress,
        |kind| model_path_for_request(manager, kind, snapshot),
        |kind, path| PreparedModel::prepare_with_source(runtime, kind, path, trt_source, cancel),
    )
}

fn load_requested_model_with(
    kind: Option<ModelKind>,
    progress: &dyn FinalAiProgressSink,
    resolve: impl FnOnce(ModelKind) -> Option<std::path::PathBuf>,
    prepare: impl FnOnce(ModelKind, std::path::PathBuf) -> Result<PreparedModel, super::AiError>,
) -> Result<Option<PreparedModel>, super::failure::FinalAiFailure> {
    let Some(kind) = kind else {
        return Ok(None);
    };
    progress.loading_model(kind);
    let path = resolve(kind);
    let Some(path) = path else {
        return Ok(None);
    };
    match prepare(kind, path) {
        Ok(model) => Ok(Some(model)),
        Err(error) => {
            crate::logger::log(format!(
                "[AI] Final model load failed kind={kind:?}: {error}"
            ));
            Err(super::failure::FinalAiFailure::model_load(error))
        }
    }
}

#[cfg(test)]
#[path = "first_request_950_tests.rs"]
mod first_request_950_tests;
