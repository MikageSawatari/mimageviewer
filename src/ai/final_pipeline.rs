use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::model_catalog::UpscaleModelRef;
use super::upscale::PreparedModel;
use super::upscale_selection::{AiResultInfo, FinalAiSelection, UpscaleRequest};
use super::{ModelKind, model_manager::ModelManager, runtime::AiRuntime};

pub(crate) trait FinalAiProgressSink {
    fn loading_model(&self, _kind: UpscaleModelRef) {}
    fn denoising(&self, _completed_tiles: usize, _total_tiles: usize) {}
    fn upscaling(&self, _completed_tiles: usize, _total_tiles: usize) {}
}

pub(crate) struct NoFinalAiProgress;
impl FinalAiProgressSink for NoFinalAiProgress {}

pub(crate) struct FinalAiExecutionRequest {
    pub(crate) source: Arc<egui::ColorImage>,
    pub(crate) denoise_kind: Option<ModelKind>,
    pub(crate) upscale_kind: Option<UpscaleModelRef>,
    pub(crate) background_mode: u8,
    pub(crate) manga_levels_strength: u8,
    pub(crate) snapshot: crate::mangajanai_addon::MangaAdmitted,
    pub(crate) info: AiResultInfo,
    pub(crate) upscale_snapshot: Option<Arc<super::upscale_slots::UpscaleSelectionSnapshot>>,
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
    manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit,
    denoise_limit: crate::ai::upscale::AiProcessSizeLimit,
    snapshot: &crate::mangajanai_addon::Snapshot,
) -> FinalAiStages {
    let limits = super::upscale_selection::admission_size_limits(
        upscale_limit,
        manga_upscale_limit,
        denoise_limit,
        params.manga_overlay(),
        mode,
        snapshot,
    );
    let width = u32::try_from(width).unwrap_or(u32::MAX);
    let height = u32::try_from(height).unwrap_or(u32::MAX);
    FinalAiStages {
        info: AiResultInfo::default(),
        denoise: effective_denoise_request(mode, params).is_some()
            && crate::ai::upscale::should_process_rect(width, height, limits.denoise),
        upscale: super::upscale_selection::upscale_candidate(mode, params)
            && (crate::ai::upscale::should_process_rect(width, height, limits.upscale)
                || super::upscale_selection::admit_overlay(params.manga_overlay(), mode, snapshot)
                    == super::upscale_selection::OverlayAdmission::Preparing),
    }
}

pub(crate) fn effective_base_upscale_request(
    mode: crate::settings::AiFeatureMode,
    params: &crate::adjustment::AdjustParams,
) -> UpscaleRequest {
    if matches!(mode, crate::settings::AiFeatureMode::Disabled) {
        return UpscaleRequest::None;
    }
    match params.upscale_request() {
        UpscaleRequest::Model(kind)
            if !kind.allows_upscale(mode)
                && !UpscaleRequest::Model(kind).needs_selection_snapshot() =>
        {
            UpscaleRequest::None
        }
        request => request,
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
    pub(crate) upscale: Option<UpscaleModelRef>,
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
    manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit,
    denoise_limit: crate::ai::upscale::AiProcessSizeLimit,
    category_override: Option<crate::ai::ImageCategory>,
    snapshot: impl Into<crate::mangajanai_addon::MangaAdmitted>,
    upscale: super::upscale_slots::AdmittedUpscaleSelection,
) -> Option<SelectedFinalAiModels> {
    let selection = FinalAiSelection {
        params: params.clone(),
        mode,
        upscale_limit,
        manga_upscale_limit,
        denoise_limit,
        snapshot: snapshot.into(),
        upscale,
    };
    assert!(
        !selection.preparing(),
        "AI admission must await MangaJaNai verification"
    );
    let stages = final_ai_stages_in_range(
        mode,
        params,
        source.resolution(),
        upscale_limit,
        manga_upscale_limit,
        denoise_limit,
        &selection.snapshot.models,
    );
    let denoise = stages
        .denoise
        .then(|| effective_denoise_request(mode, params))
        .flatten();
    let info = super::upscale_selection::resolve_upscale(source, &selection, category_override);
    (denoise.is_some()
        || info.upscale_model.is_some()
        || info.manga_unavailable.is_some()
        || info.upscale_unselected.is_some()
        || info.upscale_size_limited)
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
        selection.manga_upscale_limit,
        selection.denoise_limit,
        None,
        selection.snapshot.clone(),
        selection.upscale.clone(),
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
    let source_size = request.source.resolution();
    let trt_source = request.upscale_kind.and_then(|kind| {
        kind.builtin().and_then(|kind| {
            super::trt_model_source::TrtModelSource::from_admitted(kind, &request.snapshot)
        })
    });
    let denoise_load = load_requested_model(
        runtime,
        manager,
        request.denoise_kind.map(Into::into),
        &request.snapshot.models,
        request.upscale_snapshot.as_deref(),
        cancel,
        progress,
        None,
    );
    let denoise_load = preparation_result(denoise_load)?;
    if cancel.load(Ordering::Acquire) {
        return Err(FinalAiExecutionError::Cancelled);
    }
    if let Some(UpscaleModelRef::User(id)) = request.upscale_kind {
        if request
            .upscale_snapshot
            .as_deref()
            .and_then(|snapshot| snapshot.user_model(id))
            .is_none()
        {
            return Err(FinalAiExecutionError::Failed(
                super::failure::FinalAiFailure::model_unavailable(
                    "Registered upscale model is missing from the admitted snapshot",
                ),
            ));
        }
    }
    let upscale_load = load_requested_model(
        runtime,
        manager,
        request.upscale_kind,
        &request.snapshot.models,
        request.upscale_snapshot.as_deref(),
        cancel,
        progress,
        trt_source.as_ref(),
    );
    let upscale_load = preparation_result(upscale_load)?;
    if cancel.load(Ordering::Acquire) {
        return Err(FinalAiExecutionError::Cancelled);
    }
    // Registry admission already chose a concrete immutable file. A failure to
    // prepare that file must stay visible even when denoise could run alone.
    let upscale_load = match upscale_load {
        Err(error) if matches!(request.upscale_kind, Some(UpscaleModelRef::User(_))) => {
            return Err(FinalAiExecutionError::Failed(error));
        }
        result => result,
    };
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
    if request
        .upscale_kind
        .is_some_and(|kind| kind.builtin().is_some_and(ModelKind::is_mangajanai))
        && upscale_model.is_none()
    {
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
            Err(error) if upscale_model.is_none() || super::failed_due_to_device_loss(&error) => {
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
    if kind.builtin().is_some_and(ModelKind::is_mangajanai) {
        apply_manga_levels(&mut image, &source, request.manga_levels_strength, cancel)
            .ok_or(FinalAiExecutionError::Cancelled)?;
    }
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

/// Normalize the actual upscale input, after compositing and optional denoise.
/// Denoise preserves coordinates; only the original alpha controls sampling.
fn apply_manga_levels(
    image: &mut image::DynamicImage,
    source: &egui::ColorImage,
    strength: u8,
    cancel: &AtomicBool,
) -> Option<()> {
    use rayon::prelude::*;

    let strength = strength.min(100);
    if strength == 0 {
        return Some(());
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let started = crate::perf::is_enabled().then(std::time::Instant::now);
    let mut rgb = image.to_rgb8();
    debug_assert_eq!(
        source.resolution(),
        [rgb.width() as usize, rgb.height() as usize]
    );
    let luma: Vec<u8> = rgb
        .as_raw()
        .par_chunks_exact(3)
        .map(|pixel| {
            (0.299 * f32::from(pixel[0])
                + 0.587 * f32::from(pixel[1])
                + 0.114 * f32::from(pixel[2]))
            .round()
            .clamp(0.0, 255.0) as u8
        })
        .collect();
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let bounds =
        crate::colorize::density_bounds_from_luma(&luma, |index| source.pixels()[index].a() >= 16);
    let mix = f32::from(strength) / 100.0;
    rgb.as_mut()
        .par_chunks_exact_mut(3)
        .zip(luma.par_iter())
        .for_each(|(pixel, &value)| {
            let value = if let Some((black, white)) = bounds {
                let original = f32::from(value);
                let normalized = ((original - f32::from(black)) / f32::from(white - black))
                    .clamp(0.0, 1.0)
                    * 255.0;
                (original * (1.0 - mix) + normalized * mix)
                    .round()
                    .clamp(0.0, 255.0) as u8
            } else {
                value
            };
            pixel.fill(value);
        });
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    if let Some(started) = started {
        crate::perf::event(
            "ai",
            "manga_levels",
            None,
            0,
            &[
                ("ms", (started.elapsed().as_secs_f64() * 1000.0).into()),
                ("strength", strength.into()),
                ("w", rgb.width().into()),
                ("h", rgb.height().into()),
                ("black", bounds.map(|(black, _)| black).into()),
                ("white", bounds.map(|(_, white)| white).into()),
            ],
        );
    }
    *image = image::DynamicImage::ImageRgb8(rgb);
    Some(())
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

pub(crate) fn upscale_model_path_for_request(
    manager: &ModelManager,
    kind: UpscaleModelRef,
    snapshot: &crate::mangajanai_addon::Snapshot,
    upscale_snapshot: Option<&super::upscale_slots::UpscaleSelectionSnapshot>,
) -> Option<std::path::PathBuf> {
    match kind {
        UpscaleModelRef::Builtin(kind) => model_path_for_request(manager, kind, snapshot),
        UpscaleModelRef::User(id) => upscale_snapshot?
            .user_model(id)
            .map(|model| model.path.clone()),
    }
}

fn load_requested_model(
    runtime: &AiRuntime,
    manager: &ModelManager,
    kind: Option<UpscaleModelRef>,
    snapshot: &crate::mangajanai_addon::Snapshot,
    upscale_snapshot: Option<&super::upscale_slots::UpscaleSelectionSnapshot>,
    cancel: &AtomicBool,
    progress: &dyn FinalAiProgressSink,
    trt_source: Option<&super::trt_model_source::TrtModelSource>,
) -> Result<Option<PreparedModel>, super::AiError> {
    let user_model = match kind {
        Some(UpscaleModelRef::User(id)) => Some(
            upscale_snapshot
                .and_then(|snapshot| snapshot.user_model(id))
                .ok_or_else(|| {
                    super::AiError::ImageProcessing(
                        "Registered upscale model is missing from the admitted snapshot".into(),
                    )
                })?,
        ),
        _ => None,
    };
    load_requested_model_with(
        kind,
        progress,
        |kind| upscale_model_path_for_request(manager, kind, snapshot, upscale_snapshot),
        |kind, path| match kind {
            UpscaleModelRef::Builtin(kind) => {
                PreparedModel::prepare_with_source(runtime, kind, path, trt_source, cancel)
            }
            UpscaleModelRef::User(_) => PreparedModel::prepare_user(
                runtime,
                user_model.expect("validated user request"),
                cancel,
            ),
        },
    )
}

fn load_requested_model_with<K: Copy + Into<UpscaleModelRef> + std::fmt::Debug>(
    kind: Option<K>,
    progress: &dyn FinalAiProgressSink,
    resolve: impl FnOnce(K) -> Option<std::path::PathBuf>,
    prepare: impl FnOnce(K, std::path::PathBuf) -> Result<PreparedModel, super::AiError>,
) -> Result<Option<PreparedModel>, super::AiError> {
    let Some(kind) = kind else {
        return Ok(None);
    };
    progress.loading_model(kind.into());
    let Some(path) = resolve(kind) else {
        return Ok(None);
    };
    let result = (|| {
        #[cfg(test)]
        preparation_failure_tests::inject_preparation_error(kind.into())?;
        prepare(kind, path)
    })();
    result.map(Some).map_err(|error| {
        crate::logger::log(format!(
            "[AI] Final model load failed kind={kind:?}: {error}"
        ));
        error
    })
}

/// Device-loss preparation failures end the request before optional-stage fallback.
fn preparation_result<T>(
    result: Result<T, super::AiError>,
) -> Result<Result<T, super::failure::FinalAiFailure>, FinalAiExecutionError> {
    match result {
        Err(error) if super::failed_due_to_device_loss(&error) => {
            Err(FinalAiExecutionError::Failed(error.into()))
        }
        result => Ok(result.map_err(super::failure::FinalAiFailure::model_load)),
    }
}

#[cfg(test)]
#[path = "preparation_failure_tests.rs"]
mod preparation_failure_tests;

#[cfg(test)]
#[path = "first_request_950_tests.rs"]
mod first_request_950_tests;

#[cfg(test)]
mod manga_levels_tests {
    use super::*;
    use crate::ai::trt_worker_lifecycle::test_support;
    use crate::ai::upscale::AiProcessSizeLimit;
    use crate::mangajanai_addon::{MangaAdmitted, Snapshot};
    use crate::mangajanai_trt_addon::TrtEngineSnapshot;
    use egui::{Color32, ColorImage};
    use std::sync::Mutex;

    const MANGA: ModelKind = ModelKind::UpscaleMangaJaNai2x1200p;
    const BASE: ModelKind = ModelKind::UpscaleRealEsrganAnime6B;
    const DENOISE: ModelKind = ModelKind::DenoiseRealplksr;

    fn fixture() -> (tempfile::TempDir, ModelManager, MangaAdmitted) {
        let directory = tempfile::tempdir().unwrap();
        let admitted = MangaAdmitted {
            models: Arc::new(Snapshot::installed_at_for_test(3, directory.path())),
            engines: Arc::new(TrtEngineSnapshot::usable_for_test(4)),
        };
        let manager = crate::hq_model_addon::test_support::manager(directory.path().to_path_buf());
        (directory, manager, admitted)
    }

    fn source(colored: bool) -> ColorImage {
        ColorImage::new(
            [32, 32],
            (0..1024)
                .map(|index| {
                    if colored {
                        [Color32::RED, Color32::GREEN, Color32::BLUE, Color32::YELLOW]
                            [(index / 8 + index / 256) % 4]
                    } else {
                        Color32::from_gray(if index % 32 < 16 { 28 } else { 232 })
                    }
                })
                .collect(),
        )
    }

    fn request(
        source: ColorImage,
        denoise_kind: Option<ModelKind>,
        upscale_kind: Option<UpscaleModelRef>,
        strength: u8,
        admitted: &MangaAdmitted,
    ) -> FinalAiExecutionRequest {
        FinalAiExecutionRequest {
            source: Arc::new(source),
            denoise_kind,
            upscale_kind,
            upscale_snapshot: None,
            background_mode: 0,
            manga_levels_strength: strength,
            snapshot: admitted.clone(),
            info: AiResultInfo {
                upscale_model: upscale_kind,
                ..Default::default()
            },
        }
    }

    fn input_rgb(input: &ndarray::Array4<f32>, size: [usize; 2]) -> Vec<[u8; 3]> {
        (0..size[1])
            .flat_map(|y| {
                (0..size[0]).map(move |x| {
                    std::array::from_fn(|channel| (input[[0, channel, y, x]] * 255.0).round() as u8)
                })
            })
            .collect()
    }

    fn rgb_pixels(image: &image::DynamicImage) -> Vec<[u8; 3]> {
        image.to_rgb8().pixels().map(|pixel| pixel.0).collect()
    }

    #[test]
    fn manga_levels_zero_preserves_rgb_and_image_representation() {
        let source = source(true);
        let mut image = crate::app::color_image_to_dynamic(&source);
        let original = image.clone();
        apply_manga_levels(&mut image, &source, 0, &AtomicBool::new(false)).unwrap();
        assert_eq!(image, original);
    }

    #[test]
    fn manga_levels_full_partial_and_clamped_strength_use_quantized_luminance() {
        let values = [[28, 28, 28], [100, 150, 200], [232, 232, 232]];
        let source = ColorImage::filled([30, 1], Color32::WHITE);
        let original = image::RgbImage::from_fn(30, 1, |x, _| image::Rgb(values[x as usize / 10]));
        for strength in [1, 50, 100, 255] {
            let mut image = image::DynamicImage::ImageRgb8(original.clone());
            apply_manga_levels(&mut image, &source, strength, &AtomicBool::new(false)).unwrap();
            let mix = f32::from(strength.min(100)) / 100.0;
            for (index, pixel) in image.to_rgb8().pixels().enumerate() {
                // 0.299*100 + 0.587*150 + 0.114*200 = 140.75 -> 141.
                let original = [28.0_f32, 141.0, 232.0][index / 10];
                let normalized = (original - 28.0) / 204.0 * 255.0;
                let expected = (original * (1.0 - mix) + normalized * mix).round() as u8;
                assert_eq!(pixel.0, [expected; 3], "strength={strength} index={index}");
            }
        }
    }

    #[test]
    fn manga_levels_flat_and_insufficient_samples_still_become_grayscale() {
        for count in [7, 8, 30] {
            let source = ColorImage::filled([count, 1], Color32::WHITE);
            let mut image = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(
                count as u32,
                1,
                |x, _| image::Rgb([100 + (x % 2) as u8 * 10, 100, 110]),
            ));
            let original = rgb_pixels(&image);
            apply_manga_levels(&mut image, &source, 100, &AtomicBool::new(false)).unwrap();
            for (pixel, original) in rgb_pixels(&image).iter().zip(original) {
                let expected = (0.299 * f32::from(original[0])
                    + 0.587 * f32::from(original[1])
                    + 0.114 * f32::from(original[2]))
                .round() as u8;
                assert_eq!(*pixel, [expected; 3]);
            }
        }
    }

    #[test]
    fn manga_levels_uses_original_alpha_threshold_after_both_backgrounds() {
        let mut pixels = vec![Color32::TRANSPARENT; 8];
        pixels.extend(std::iter::repeat_n(
            Color32::from_rgba_unmultiplied(255, 255, 255, 15),
            8,
        ));
        pixels.extend(std::iter::repeat_n(Color32::from_gray(28), 8));
        pixels.extend(std::iter::repeat_n(Color32::from_gray(232), 8));
        let source = ColorImage::new([32, 1], pixels);
        for background in [[0; 3], [255; 3]] {
            let mut image = final_ai_input(&source, true, background);
            apply_manga_levels(&mut image, &source, 100, &AtomicBool::new(false)).unwrap();
            let pixels = rgb_pixels(&image);
            assert!(pixels[16..24].iter().all(|pixel| *pixel == [0; 3]));
            assert!(pixels[24..].iter().all(|pixel| *pixel == [255; 3]));
        }
        // Alpha 16 must be counted, using the actual post-denoise RGB, not the
        // premultiplied source channel values.
        let source = ColorImage::new(
            [16, 1],
            (0..16)
                .map(|_| Color32::from_rgba_unmultiplied(200, 80, 10, 16))
                .collect(),
        );
        let mut image = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(16, 1, |x, _| {
            image::Rgb([if x < 8 { 28 } else { 232 }; 3])
        }));
        apply_manga_levels(&mut image, &source, 100, &AtomicBool::new(false)).unwrap();
        assert_eq!(rgb_pixels(&image)[0], [0; 3]);
        assert_eq!(rgb_pixels(&image)[15], [255; 3]);
    }

    #[test]
    fn manga_levels_cancelled_conversion_does_not_publish_pixels() {
        let source = source(true);
        let mut image = final_ai_input(&source, true, [0; 3]);
        let original = image.clone();
        assert!(apply_manga_levels(&mut image, &source, 100, &AtomicBool::new(true)).is_none());
        assert_eq!(image, original);
    }

    #[test]
    fn manga_levels_runtime_scope_and_color_matrix_uses_original_selection() {
        let (_directory, manager, admitted) = fixture();
        for scope in ["all:2x", "mono:2x"] {
            for colored in [false, true] {
                let source = source(colored);
                assert_eq!(
                    crate::colorize::is_near_monochrome(
                        &source,
                        crate::adjustment::default_manga_mono_tolerance(),
                    ),
                    !colored,
                    "pipeline fixture must match its intended monochrome/color classification",
                );
                let selection = FinalAiSelection {
                    upscale: super::super::upscale_slots::AdmittedUpscaleSelection::builtin(
                        UpscaleRequest::Model(BASE.into()),
                    ),
                    params: crate::adjustment::AdjustParams {
                        manga_upscale: Some(scope.into()),
                        upscale_model: Some(BASE.as_str().into()),
                        ..Default::default()
                    },
                    mode: crate::settings::AiFeatureMode::HighQuality,
                    upscale_limit: AiProcessSizeLimit::square(4096),
                    manga_upscale_limit: crate::ai::upscale::AiProcessSizeLimit {
                        long_edge_px: 4096,
                        short_edge_px: 2048,
                    },
                    denoise_limit: AiProcessSizeLimit::square(4096),
                    snapshot: admitted.clone(),
                };
                let (_, models) = prepare_final_ai(Arc::new(source.clone()), false, &selection);
                let manga = scope == "all:2x" || !colored;
                assert_eq!(
                    models.upscale,
                    Some(UpscaleModelRef::from(if manga { MANGA } else { BASE }))
                );
                for strength in [0, 100] {
                    let observed = Arc::new(Mutex::new(Vec::new()));
                    let captured = observed.clone();
                    let pipeline = test_support::observed_pipeline(move |kind, input, _, _| {
                        captured
                            .lock()
                            .unwrap()
                            .push((kind, input_rgb(input, [32, 32])));
                        Ok(())
                    });
                    let runtime = AiRuntime::empty_with_lifecycle_for_test(pipeline.owner);
                    let output = execute_selected_final_ai(
                        &runtime,
                        &manager,
                        request(source.clone(), None, models.upscale, strength, &admitted),
                        &Arc::new(AtomicBool::new(false)),
                        &NoFinalAiProgress,
                    )
                    .unwrap_or_else(|_| panic!("matrix inference failed"));
                    let mut expected = final_ai_input(&source, true, [0; 3]);
                    if manga {
                        apply_manga_levels(
                            &mut expected,
                            &source,
                            strength,
                            &AtomicBool::new(false),
                        )
                        .unwrap();
                    }
                    assert_eq!(
                        *observed.lock().unwrap(),
                        vec![(
                            models.upscale.unwrap().builtin().unwrap(),
                            rgb_pixels(&expected)
                        )]
                    );
                    assert_eq!(output.info.upscale_model, models.upscale);
                    assert!(output.used_upscale);
                }
            }
        }
    }

    #[test]
    fn manga_levels_runtime_normalizes_once_after_colored_denoise_output() {
        let (_directory, manager, admitted) = fixture();
        let source = source(false);
        let observed = Arc::new(Mutex::new(Vec::new()));
        let captured = observed.clone();
        let pipeline = test_support::observed_pipeline(move |kind, input, output, _| {
            captured
                .lock()
                .unwrap()
                .push((kind, input_rgb(input, [32, 32])));
            if kind == DENOISE {
                let (_, _, height, width) = input.dim();
                let plane = height * width;
                // Inject a real color shift: preprocessing before denoise would
                // leave this shift visible to MangaJaNai.
                for value in &mut output[..plane] {
                    *value = 80.0 / 255.0;
                }
                for value in &mut output[plane..2 * plane] {
                    *value = 130.0 / 255.0;
                }
                for value in &mut output[2 * plane..] {
                    *value = 180.0 / 255.0;
                }
            }
            Ok(())
        });
        let runtime = AiRuntime::empty_with_lifecycle_for_test(pipeline.owner);
        execute_selected_final_ai(
            &runtime,
            &manager,
            request(
                source.clone(),
                Some(DENOISE),
                Some(MANGA.into()),
                50,
                &admitted,
            ),
            &Arc::new(AtomicBool::new(false)),
            &NoFinalAiProgress,
        )
        .unwrap_or_else(|_| panic!("denoise + manga inference failed"));
        let observed = observed.lock().unwrap();
        assert_eq!(observed.len(), 2);
        assert_eq!(
            observed[0],
            (DENOISE, rgb_pixels(&final_ai_input(&source, true, [0; 3])))
        );
        assert_eq!(observed[1].0, MANGA);
        // 0.299*80 + 0.587*130 + 0.114*180 = 120.75 -> 121;
        // the narrow range skips stretching but must still remove the color.
        assert!(observed[1].1.iter().all(|pixel| *pixel == [121; 3]));
    }

    #[test]
    fn manga_levels_runtime_denoise_only_preserves_pixels_and_transparency() {
        let (_directory, manager, admitted) = fixture();
        let mut source = source(true);
        source.pixels_mut()[0] = Color32::from_rgba_unmultiplied(100, 150, 200, 128);
        let mut outputs = Vec::new();
        for strength in [0, 100] {
            let pipeline = test_support::fake_pipeline();
            let runtime = AiRuntime::empty_with_lifecycle_for_test(pipeline.owner);
            let output = execute_selected_final_ai(
                &runtime,
                &manager,
                request(source.clone(), Some(DENOISE), None, strength, &admitted),
                &Arc::new(AtomicBool::new(false)),
                &NoFinalAiProgress,
            )
            .unwrap_or_else(|_| panic!("denoise-only inference failed"));
            assert!(!output.used_upscale);
            assert_eq!(output.image.pixels()[0].a(), 128);
            outputs.push(output.image);
        }
        assert_eq!(outputs[0], outputs[1]);
        assert!(
            outputs[0]
                .pixels()
                .iter()
                .any(|pixel| pixel.r() != pixel.g())
        );
    }

    #[test]
    fn manga_levels_runtime_denoise_failure_normalizes_composited_input() {
        let (_directory, manager, admitted) = fixture();
        for background_mode in [0, 1] {
            let mut source = source(false);
            source.pixels_mut()[..256].fill(Color32::TRANSPARENT);
            let observed = Arc::new(Mutex::new(Vec::new()));
            let captured = observed.clone();
            let pipeline = test_support::observed_pipeline(move |kind, input, _, shape| {
                captured
                    .lock()
                    .unwrap()
                    .push((kind, input_rgb(input, [32, 32])));
                if kind == DENOISE {
                    shape.clear();
                } // Invalid inference shape, no local fallback.
                Ok(())
            });
            let runtime = AiRuntime::empty_with_lifecycle_for_test(pipeline.owner);
            let mut req = request(
                source.clone(),
                Some(DENOISE),
                Some(MANGA.into()),
                50,
                &admitted,
            );
            req.background_mode = background_mode;
            let output = execute_selected_final_ai(
                &runtime,
                &manager,
                req,
                &Arc::new(AtomicBool::new(false)),
                &NoFinalAiProgress,
            )
            .unwrap_or_else(|_| panic!("manga must continue after denoise failure"));
            let mut expected = final_ai_input(
                &source,
                true,
                [if background_mode == 1 { 255 } else { 0 }; 3],
            );
            apply_manga_levels(&mut expected, &source, 50, &AtomicBool::new(false)).unwrap();
            let observed = observed.lock().unwrap();
            assert_eq!(observed.len(), 2);
            assert_eq!(observed[1], (MANGA, rgb_pixels(&expected)));
            // 50% must be applied once: black 28 -> 14, rather than 7.
            assert_eq!(observed[1].1[8 * 32], [14; 3]);
            assert!(output.used_upscale);
        }
    }

    #[test]
    fn manga_levels_runtime_load_and_inference_failures_never_publish_preprocessed_pixels() {
        let (_directory, manager, admitted) = fixture();
        let source = source(false);
        // Failed denoise alone is still a failure, not levels-processed source.
        for upscale in [None, Some(MANGA.into())] {
            let pipeline = test_support::observed_pipeline(|_, _, _, shape| {
                shape.clear();
                Ok(())
            });
            let runtime = AiRuntime::empty_with_lifecycle_for_test(pipeline.owner);
            assert!(matches!(
                execute_selected_final_ai(
                    &runtime,
                    &manager,
                    request(source.clone(), Some(DENOISE), upscale, 100, &admitted),
                    &Arc::new(AtomicBool::new(false)),
                    &NoFinalAiProgress
                ),
                Err(FinalAiExecutionError::Failed(_))
            ));
        }
        // A verified model file disappearing fails at load, before inference.
        let path = admitted.models.path(MANGA).unwrap();
        std::fs::remove_file(path).unwrap();
        let pipeline = test_support::fake_pipeline();
        let runtime = AiRuntime::empty_with_lifecycle_for_test(pipeline.owner);
        assert!(matches!(
            execute_selected_final_ai(
                &runtime,
                &manager,
                request(source.clone(), None, Some(MANGA.into()), 100, &admitted),
                &Arc::new(AtomicBool::new(false)),
                &NoFinalAiProgress
            ),
            Err(FinalAiExecutionError::Failed(_))
        ));
        assert_eq!(pipeline.infer_calls.load(Ordering::Acquire), 0);
    }

    #[test]
    fn manga_levels_runtime_cancellation_during_upscale_discards_result() {
        let (_directory, manager, admitted) = fixture();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = cancel.clone();
        let observed = Arc::new(Mutex::new(Vec::new()));
        let captured = observed.clone();
        let pipeline = test_support::observed_pipeline(move |_, input, _, _| {
            captured.lock().unwrap().extend(input_rgb(input, [32, 32]));
            cancelled.store(true, Ordering::Release);
            Ok(())
        });
        let runtime = AiRuntime::empty_with_lifecycle_for_test(pipeline.owner);
        assert!(matches!(
            execute_selected_final_ai(
                &runtime,
                &manager,
                request(source(false), None, Some(MANGA.into()), 100, &admitted),
                &cancel,
                &NoFinalAiProgress
            ),
            Err(FinalAiExecutionError::Cancelled)
        ));
        assert!(
            observed
                .lock()
                .unwrap()
                .iter()
                .any(|pixel| *pixel == [0; 3])
        );
    }
}
