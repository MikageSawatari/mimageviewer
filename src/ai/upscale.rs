//! AI アップスケール推論（タイル分割方式 + オーバーラップブレンド）。
//!
//! 入力画像をオーバーラップ付きタイルに分割し、
//! 各タイルを ONNX モデルでアップスケールして結合する。
//! オーバーラップ領域は線形ブレンド（フェザリング）でタイル境界の継ぎ目を除去する。
//! Tensor properties are captured by PreparedModel before inference.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::model_catalog::{ModelPrecision, UpscaleModelRef};
use super::runtime::{AiRuntime, ModelLease};
use super::{AiError, ModelKind};
use crate::previous_run_diagnostics::checkpoint::{Dimensions, JobStage, JobUpdate};

/// A concrete model and its request-owned route. Resolve after model selection,
/// before local GPU preparation; the pipeline never acquires another route.
pub struct PreparedModel {
    pub kind: UpscaleModelRef,
    pub path: PathBuf,
    pub route: super::trt_worker_lifecycle::TrtInferenceRoute,
    pub tensors: TileTensorContract,
    /// Filled by the user-model snapshot in the registration stage.
    pub file_identity: Option<PreparedModelFileIdentity>,
    model_lease: Option<ModelLease>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreparedModelFileIdentity {
    pub size: u64,
    pub modified: std::time::SystemTime,
}

/// Request-owned tensor properties. Inference must not resolve these from an ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileTensorContract {
    pub scale: u32,
    pub tile_size: u32,
    pub input_precision: ModelPrecision,
    pub output_precision: ModelPrecision,
}

impl TileTensorContract {
    pub fn for_builtin(kind: ModelKind, backend: super::AiBackend) -> Result<Self, AiError> {
        if let Some(model) = super::model_catalog::builtin(kind) {
            return Ok(Self {
                scale: model.scale,
                tile_size: model.tile_size(backend),
                input_precision: model.input_precision,
                output_precision: model.output_precision,
            });
        }
        // MangaJaNai retains its existing addon scale table and fp16 payloads.
        if let Some(scale) = mangajanai_scale_factor(kind) {
            return Ok(Self {
                scale,
                tile_size: model_tile_size(kind, backend),
                input_precision: ModelPrecision::Fp16,
                output_precision: ModelPrecision::Fp16,
            });
        }
        Err(AiError::ImageProcessing(format!(
            "Unsupported tiled pipeline model: {kind:?}"
        )))
    }
}

fn tensor_element_type(precision: ModelPrecision) -> ort::value::TensorElementType {
    match precision {
        ModelPrecision::Fp32 => ort::value::TensorElementType::Float32,
        ModelPrecision::Fp16 => ort::value::TensorElementType::Float16,
    }
}

mod output_check;
mod tensor_contract;
pub use output_check::OutputCheckSummary;
pub(crate) use output_check::{FirstSuspectProvenance, LocalInferenceRoute};
#[cfg(all(test, windows))]
#[path = "upscale/output_check_pipeline_tests.rs"]
mod output_check_pipeline_tests;
pub(crate) use tensor_contract::validate_tile_output_shape;
pub use tensor_contract::{TileOutputError, validate_tile_output};

impl PreparedModel {
    pub fn prepare(
        runtime: &AiRuntime,
        kind: ModelKind,
        path: PathBuf,
        cancel: &AtomicBool,
    ) -> Result<Self, AiError> {
        Self::prepare_with_source(runtime, kind, path, None, cancel)
    }

    pub fn prepare_with_source(
        runtime: &AiRuntime,
        kind: ModelKind,
        path: PathBuf,
        source: Option<&super::trt_model_source::TrtModelSource>,
        cancel: &AtomicBool,
    ) -> Result<Self, AiError> {
        Self::prepare_with_backend(
            kind,
            path,
            runtime.active_backend().effective,
            cancel,
            || runtime.trt_route_or_begin(kind, source, cancel),
            |path| runtime.acquire_model(kind, path).map(Some),
        )
    }

    /// Fixture seam with a DirectML default for a local route. Callers with a
    /// runtime must use prepare_with_backend to preserve its effective backend.
    pub fn prepare_with(
        kind: ModelKind,
        path: PathBuf,
        cancel: &AtomicBool,
        route: impl FnOnce() -> Result<super::trt_worker_lifecycle::TrtInferenceRoute, AiError>,
        load: impl FnOnce(&Path) -> Result<Option<ModelLease>, AiError>,
    ) -> Result<Self, AiError> {
        Self::prepare_with_backend(kind, path, super::AiBackend::DirectMl, cancel, route, load)
    }

    /// Capture tensor properties for an explicit local backend or worker route.
    pub fn prepare_with_backend(
        kind: ModelKind,
        path: PathBuf,
        local_backend: super::AiBackend,
        cancel: &AtomicBool,
        route: impl FnOnce() -> Result<super::trt_worker_lifecycle::TrtInferenceRoute, AiError>,
        load: impl FnOnce(&Path) -> Result<Option<ModelLease>, AiError>,
    ) -> Result<Self, AiError> {
        if cancel.load(Ordering::Acquire) {
            return Err(AiError::Cancelled);
        }
        TileTensorContract::for_builtin(kind, local_backend)?;
        if !path.is_file() {
            return Err(AiError::ModelNotFound(kind));
        }
        let route = route()?;
        let backend = if route.uses_worker() {
            super::AiBackend::TensorRt
        } else {
            local_backend
        };
        let tensors = TileTensorContract::for_builtin(kind, backend)?;
        if cancel.load(Ordering::Acquire) {
            return Err(AiError::Cancelled);
        }
        let model_lease = if route.uses_worker() {
            None
        } else {
            load(&path)?
        };
        Ok(Self {
            kind: kind.into(),
            path,
            route,
            tensors,
            file_identity: None,
            model_lease,
        })
    }

    /// Worker-only: preserve the admitted file and tensor contract, then join the
    /// ordinary upscale session group. User models never request a TRT route.
    pub(crate) fn prepare_user(
        runtime: &AiRuntime,
        model: &super::user_upscale_registry::UserUpscaleModel,
        cancel: &AtomicBool,
    ) -> Result<Self, AiError> {
        if cancel.load(Ordering::Acquire) {
            return Err(AiError::Cancelled);
        }
        verify_prepared_file(&model.path, model.file_identity)?;
        let kind = UpscaleModelRef::User(model.id);
        let model_lease = Some(runtime.acquire_model(kind, &model.path)?);
        if cancel.load(Ordering::Acquire) {
            return Err(AiError::Cancelled);
        }
        Ok(Self {
            kind,
            path: model.path.clone(),
            route: super::trt_worker_lifecycle::TrtInferenceRoute::direct_ml(),
            tensors: model.tensors,
            file_identity: Some(model.file_identity),
            model_lease,
        })
    }

    /// Explicit local route for CPU-only fixtures.
    /// Product grouped-model requests must use prepare and acquire_model.
    pub fn local(kind: ModelKind, path: PathBuf) -> Result<Self, AiError> {
        Ok(Self {
            kind: kind.into(),
            path,
            route: super::trt_worker_lifecycle::TrtInferenceRoute::direct_ml(),
            tensors: TileTensorContract::for_builtin(kind, super::AiBackend::Cpu)?,
            file_identity: None,
            model_lease: None,
        })
    }
}

/// Managed model bytes are immutable for an ID. Reject a changed/missing file
/// before even reusing a loaded session; never silently run different bytes.
fn verify_prepared_file(path: &Path, identity: PreparedModelFileIdentity) -> Result<(), AiError> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file()
        || metadata.len() != identity.size
        || metadata.modified()? != identity.modified
    {
        return Err(AiError::ImageProcessing(
            "モデルのファイルが変わりました。登録し直してください".into(),
        ));
    }
    Ok(())
}

/// デフォルトのタイルサイズ（入力ピクセル）。
const TILE_SIZE: u32 = 192;

/// タイル間のオーバーラップ（入力ピクセル）。
/// スクリーントーン等の規則的パターンで境界が目立たないよう、十分な幅を確保。
const TILE_OVERLAP: u32 = 32;

#[path = "upscale_parallel.rs"]
mod parallel;

static AI_CPU_POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
static CPU_PARALLEL_WARNING: AtomicBool = AtomicBool::new(false);
const CPU_PARALLEL_WARNING_TEXT: &str = "AI 処理の並列化を使えないため、通常より時間がかかります";

fn ai_cpu_threads(logical_cores: usize) -> usize {
    (logical_cores / 2).clamp(1, 4)
}

fn ai_cpu_pool() -> Option<&'static rayon::ThreadPool> {
    AI_CPU_POOL
        .get_or_init(|| {
            let logical_cores = std::thread::available_parallelism().map_or(1, |n| n.get());
            match rayon::ThreadPoolBuilder::new()
                .num_threads(ai_cpu_threads(logical_cores))
                .thread_name(|idx| format!("ai-cpu-{idx}"))
                .build()
            {
                Ok(pool) => Some(pool),
                Err(error) => {
                    crate::logger::log(format!("[AI] {CPU_PARALLEL_WARNING_TEXT}: {error}"));
                    CPU_PARALLEL_WARNING.store(true, Ordering::Release);
                    None
                }
            }
        })
        .as_ref()
}

/// The existing AI notice poll forwards this single startup failure to feedback.
pub(crate) fn take_cpu_parallelization_warning() -> Option<&'static str> {
    CPU_PARALLEL_WARNING
        .swap(false, Ordering::AcqRel)
        .then_some(CPU_PARALLEL_WARNING_TEXT)
}

/// モデルごとの最適タイルサイズ (RTX 4090 で実測、`bench_ai --tile-size` 参照)。
///
/// - 固定入力サイズのモデルはそのサイズでしか動かない (例: RealPLKSR 256)。
/// - それ以外のモデルは本来任意サイズで動くが、ONNX ランタイム/GPU の実行効率が
///   特定サイズでピークになる。
/// - DirectML: per-call overhead が super-linear に増えるため 192 が最適 (軽量
///   モデル UpscaleRealEsrGeneralV3 のみ 512 で 18% 高速)。
///   白黒漫画モデルは例外: 192 で網点が灰色のまだらになり、2 倍は大きいほど速い
///   という計測から、全バックエンドで 2 倍は 512、4 倍は 256 に固定する。
///   根拠・計測は docs/mangajanai-trt-948-plan.md §7.3.2。重なりは 32 のまま。
/// - TensorRT (白黒漫画モデル以外): 256 が最適 (192/384/512 をスイープして比較。256 比 384 は +20-47%、
///   512 は +11-44% 遅い)。原因は L2 キャッシュ飽和と TRT のカーネル最適化が
///   power-of-2 単位 (256) でピークになる特性。per-pixel 時間で見ても 256 が
///   最小なので、画像が大きくなっても 256 優位は維持される (4K/8K でも検証済み)。
/// エンジン作成ツールもこの値を使い、実行時の入力形と一致させる。
pub fn model_tile_size(kind: ModelKind, backend: super::AiBackend) -> u32 {
    if let Some(model) = super::model_catalog::builtin(kind) {
        return model.tile_size(backend);
    }
    match mangajanai_scale_factor(kind) {
        Some(2) => return 512,
        Some(4) => return 256,
        _ => {}
    }
    match backend {
        // TensorRT は大タイルが効く (per-tile overhead 削減 + GPU 飽和)
        super::AiBackend::TensorRt => 256,
        // DirectML / CPU は 192 (DirectML 256 はかえって遅い)
        _ => TILE_SIZE,
    }
}

/// アップスケール要求の結果。
pub struct UpscaleResult {
    pub idx: usize,
    pub image: egui::ColorImage,
}

/// final pipeline 向けのアップスケール結果。
pub struct UpscaledImage {
    pub image: egui::ColorImage,
    pub used_upscale: bool,
}

/// The f32 path preserves its owned array and borrowed output. Only fp16 converts.
pub fn tile_input_tensor(
    input: ndarray::Array4<f32>,
    element_type: Option<ort::value::TensorElementType>,
) -> Result<ort::value::DynTensor, AiError> {
    use ort::value::{Tensor, TensorElementType};
    match element_type {
        Some(TensorElementType::Float32) => Tensor::from_array(input).map(|tensor| tensor.upcast()),
        Some(TensorElementType::Float16) => {
            Tensor::from_array(to_fp16(&input)).map(|tensor| tensor.upcast())
        }
        _ => {
            return Err(AiError::Ort(format!(
                "Unsupported tile input type: {element_type:?}"
            )));
        }
    }
    .map_err(|e| AiError::ort_status(&e, format!("Tensor: {e}")))
}

fn to_fp16(input: &ndarray::Array4<f32>) -> ndarray::Array4<half::f16> {
    input.mapv(half::f16::from_f32)
}

fn from_fp16(raw: &[half::f16]) -> Vec<f32> {
    raw.iter().map(|value| value.to_f32()).collect()
}

pub fn tile_output_tensor(
    value: &ort::value::DynValue,
) -> Result<(Vec<i64>, std::borrow::Cow<'_, [f32]>), AiError> {
    use ort::value::{TensorElementType, ValueType};
    if matches!(
        value.dtype(),
        ValueType::Tensor {
            ty: TensorElementType::Float16,
            ..
        }
    ) {
        let (shape, raw) = value
            .try_extract_tensor::<half::f16>()
            .map_err(|e| AiError::ort_status(&e, format!("extract fp16: {e}")))?;
        Ok((shape.to_vec(), std::borrow::Cow::Owned(from_fp16(raw))))
    } else {
        let (shape, raw) = value
            .try_extract_tensor::<f32>()
            .map_err(|e| AiError::ort_status(&e, format!("extract: {e}")))?;
        Ok((shape.to_vec(), std::borrow::Cow::Borrowed(raw)))
    }
}

/// Check the model's original element type before fp16 conversion erases it.
pub fn checked_tile_output_tensor(
    value: &ort::value::DynValue,
    contract: TileTensorContract,
) -> Result<(Vec<i64>, std::borrow::Cow<'_, [f32]>), AiError> {
    let element_type = match value.dtype() {
        ort::value::ValueType::Tensor { ty, .. } => Some(*ty),
        _ => None,
    };
    if element_type != Some(tensor_element_type(contract.output_precision)) {
        return Err(AiError::InvalidTileOutput(TileOutputError::ElementType {
            expected: contract.output_precision,
            actual: element_type,
        }));
    }
    let (dims, raw) = tile_output_tensor(value)?;
    validate_tile_output(contract, &dims, element_type, raw.len())
        .map_err(AiError::InvalidTileOutput)?;
    Ok((dims, raw))
}

/// 1 タイル分のタイミング内訳（ベンチマーク用）。
#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct TileTiming {
    pub route: &'static str,
    #[serde(skip)]
    pub session_serial: Option<u64>,
    #[serde(skip)]
    pub session_run: u64,
    #[serde(skip)]
    pub session_target: Option<super::runtime::directml::RegistrationRoute>,
    /// Diagnostic work on the concurrent blender, excluded from inference time.
    pub output_check_ms: f64,
    pub ms: f64,
    /// RgbImage → Array4<f32> コピー (CPU)
    pub extract_ms: f64,
    /// `run_tile_inference` 全体。内訳と重なる参考値で、全体へ加算しない。
    pub infer_ms: f64,
    /// `ort::value::Tensor::from_array` (CPU, ndarray → ORT tensor)
    pub tensor_build_ms: f64,
    /// `session.run(...)` (GPU 計算 + host↔device 転送を含む)
    pub session_run_ms: f64,
    /// `outputs[0].try_extract_tensor::<f32>()` (CPU, ORT tensor → 参照取得)
    pub tensor_extract_ms: f64,
    /// 出力テンソルから `data: Vec<f32>` へのスカラ変換コピー (CPU)
    pub post_copy_ms: f64,
    /// 累積バッファへの blend (CPU、Case B 以降は別スレッドで並列実行)
    pub blend_ms: f64,
    /// Conversion on the concurrent blender, excluded from inference wall time.
    pub convert_ms: f64,
    /// Waiting for one of this request's four raw output buffers.
    pub pool_wait_ms: f64,
    /// Worker model readiness (cached check or initial load), before Infer IPC.
    pub model_load_ms: f64,
    pub shm_write_ms: f64,
    pub ipc_roundtrip_ms: f64,
    pub shm_read_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_input_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_tensor_build_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_session_run_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extract_and_write_ms: Option<f64>,
    pub send_wait_ms: f64,
    pub progress_ms: f64,
}

impl TileTiming {
    /// Only nonoverlapping intervals on the inference thread. Worker breakdown
    /// is nested in IPC; blend runs concurrently and must not be added here.
    pub fn accounted_ms(&self) -> f64 {
        let local = if self.route == "trt" {
            0.0
        } else {
            self.tensor_build_ms + self.session_run_ms + self.tensor_extract_ms
        };
        self.extract_ms
            + self.model_load_ms
            + self.shm_write_ms
            + self.ipc_roundtrip_ms
            + self.shm_read_ms
            + self.pool_wait_ms
            + local
            + self.post_copy_ms
            + self.send_wait_ms
            + self.progress_ms
    }
}

/// Signed residual; neither worker subintervals nor concurrent blend belong in
/// `tiles_ms`. `prep_ms` includes allocation and excludes alpha.
pub fn upscale_unaccounted_ms(
    total_ms: f64,
    prep_ms: f64,
    alpha_ms: f64,
    tiles_ms: f64,
    blend_wait_ms: f64,
    finalize_ms: f64,
    cleanup_ms: f64,
) -> f64 {
    total_ms - (prep_ms + alpha_ms + tiles_ms + blend_wait_ms + finalize_ms + cleanup_ms)
}

/// `upscale_with_timings` が返す全体タイミング内訳。
#[derive(Debug, Clone, serde::Serialize)]
pub struct UpscaleTimings {
    pub output_check: OutputCheckSummary,
    pub route: &'static str,
    pub total_ms: f64,
    pub prep_ms: f64,
    pub prep_rgb_ms: f64,
    pub alpha_ms: f64,
    /// Compatibility timing fields: fixed table lookup, never inference.
    pub scale_detect_ms: f64,
    pub scale_detect_hit: bool,
    pub alloc_ms: f64,
    pub blend_ms_sum: f64,
    pub convert_ms_sum: f64,
    pub cleanup_ms: f64,
    pub unaccounted_ms: f64,
    pub alpha_resample_ms: f64,
    pub finalize_ms: f64,
    /// GPU 推論ループ完了後に blender スレッドの残タスクを待った時間。
    /// 0 に近いほど blend がボトルネックになっていない (推論と並走できている)。
    pub blend_wait_ms: f64,
    pub tiles: Vec<TileTiming>,
    pub tile_size: u32,
    pub scale: u32,
    pub in_w: u32,
    pub in_h: u32,
}

/// AI 処理対象サイズの上限 (長辺 / 短辺で指定)。
///
/// 「長辺 < `long_edge_px` かつ 短辺 < `short_edge_px`」の画像のみ AI 処理対象。
/// 旧来の単一しきい値 `N` (`width < N && height < N`) は `N x N` と等価
/// (`max(w,h) < N` と同値) なので、`square(N)` で読み替えられる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AiProcessSizeLimit {
    pub long_edge_px: u32,
    pub short_edge_px: u32,
}

impl AiProcessSizeLimit {
    /// 旧単一しきい値 `N` を `N x N` として読み替える。
    pub fn square(px: u32) -> Self {
        Self {
            long_edge_px: px,
            short_edge_px: px,
        }
    }

    /// UI 表示用の「長辺 x 短辺」ラベル (例: `4096 x 2048`)。
    pub fn label(&self) -> String {
        format!("{} x {}", self.long_edge_px, self.short_edge_px)
    }
}

/// 画像の長辺・短辺がどちらもサイズ上限未満か (上限以上ならスキップ)。
/// 縦横どちら向きでも同じ判定になるよう、画像側も上限側も長辺/短辺へ正規化して比べる。
pub fn should_process_rect(width: u32, height: u32, limit: AiProcessSizeLimit) -> bool {
    let long = width.max(height);
    let short = width.min(height);
    let limit_long = limit.long_edge_px.max(limit.short_edge_px);
    let limit_short = limit.long_edge_px.min(limit.short_edge_px);
    long < limit_long && short < limit_short
}

/// 指定寸法の画像に AI (アップスケール / デノイズ) が実効適用されるか。
/// = 設定 ON かつ寸法がどちらかのサイズ上限内。判定には **実際のピクセル寸法**
/// (final AI ゲートが見る `fs_cache` の pixels.resolution() と同じ意味の値) を渡す。
pub fn ai_would_apply_at_dims(
    w: u32,
    h: u32,
    upscale_on: bool,
    upscale_limit: AiProcessSizeLimit,
    denoise_on: bool,
    denoise_limit: AiProcessSizeLimit,
) -> bool {
    (upscale_on && should_process_rect(w, h, upscale_limit))
        || (denoise_on && should_process_rect(w, h, denoise_limit))
}

/// 入力寸法とモデル倍率から、`max_dim` に収まる最終アップスケール寸法を返す。
///
/// 4x 全面を作ってから GPU 上限へ縮小する旧経路の丸め (`round`) と揃える。
pub fn upscale_target_size_for_max_dim(
    in_w: u32,
    in_h: u32,
    scale: u32,
    max_dim: u32,
) -> (u32, u32) {
    let max_dim = max_dim.max(1);
    let full_w = in_w.saturating_mul(scale).max(1);
    let full_h = in_h.saturating_mul(scale).max(1);
    if full_w <= max_dim && full_h <= max_dim {
        return (full_w, full_h);
    }
    let shrink = max_dim as f64 / full_w.max(full_h) as f64;
    let target_w = ((full_w as f64 * shrink).round() as u32)
        .max(1)
        .min(max_dim);
    let target_h = ((full_h as f64 * shrink).round() as u32)
        .max(1)
        .min(max_dim);
    (target_w, target_h)
}

/// PDF raster の現行表示レンダが、AI 入力に使う native 寸法へ収束済みかを判定する。
/// 初回は viewport-fit のため native より小さい場合も、大きい場合もあり得る。どちらも
/// そのまま AI へ流すと native 再レンダ完了時に捨てるため、±10% の外なら保留する。
pub fn pdf_render_differs_from_native_ai_target(
    native_w: u32,
    native_h: u32,
    cur_w: u32,
    cur_h: u32,
    upscale_on: bool,
    upscale_limit: AiProcessSizeLimit,
    denoise_on: bool,
    denoise_limit: AiProcessSizeLimit,
) -> bool {
    let ai_at_native = ai_would_apply_at_dims(
        native_w,
        native_h,
        upscale_on,
        upscale_limit,
        denoise_on,
        denoise_limit,
    );
    let native_target_long = native_w.max(native_h).max(1);
    let cur_long = cur_w.max(cur_h);
    let ratio = cur_long as f32 / native_target_long as f32;
    ai_at_native && !(0.9..=1.1).contains(&ratio)
}

/// 画像をアップスケールする。
///
/// タイル分割 + オーバーラップ線形ブレンドで VRAM オーバーフローを防止し、
/// タイル境界の継ぎ目を除去する。
pub fn upscale(
    runtime: &AiRuntime,
    model: PreparedModel,
    input: &image::DynamicImage,
    cancel: &Arc<AtomicBool>,
) -> Result<egui::ColorImage, AiError> {
    upscale_with_timings(runtime, model, input, cancel, None).map(|(img, _)| img)
}

pub(crate) fn upscale_with_progress(
    runtime: &AiRuntime,
    model: PreparedModel,
    input: &image::DynamicImage,
    cancel: &Arc<AtomicBool>,
    progress: Option<&dyn Fn(usize, usize)>,
) -> Result<egui::ColorImage, AiError> {
    upscale_with_timings_impl(runtime, model, input, cancel, None, None, progress)
        .map(|(result, _)| result.image)
}

/// final pipeline 用: 4x 全面の中間画像を作らず、GPU テクスチャ上限内の
/// ターゲットサイズへ直接合成する。
pub fn upscale_to_max_dim(
    runtime: &AiRuntime,
    model: PreparedModel,
    input: &image::DynamicImage,
    cancel: &Arc<AtomicBool>,
    max_dim: u32,
) -> Result<UpscaledImage, AiError> {
    upscale_with_timings_impl(runtime, model, input, cancel, None, Some(max_dim), None)
        .map(|(result, _)| result)
}

pub fn upscale_to_max_dim_with_progress(
    runtime: &AiRuntime,
    model: PreparedModel,
    input: &image::DynamicImage,
    cancel: &Arc<AtomicBool>,
    max_dim: u32,
    progress: Option<&dyn Fn(usize, usize)>,
) -> Result<UpscaledImage, AiError> {
    upscale_with_timings_impl(runtime, model, input, cancel, None, Some(max_dim), progress)
        .map(|(result, _)| result)
}

/// `upscale` のタイミング計測版。ベンチマーク用。
///
/// `tile_size_override` で既定タイルサイズを上書きできる。
/// 固定入力サイズの ONNX モデル (例: RealPLKSR 256) では override すると推論が失敗する。
pub fn upscale_with_timings(
    runtime: &AiRuntime,
    model: PreparedModel,
    input: &image::DynamicImage,
    cancel: &Arc<AtomicBool>,
    tile_size_override: Option<u32>,
) -> Result<(egui::ColorImage, UpscaleTimings), AiError> {
    upscale_with_timings_impl(
        runtime,
        model,
        input,
        cancel,
        tile_size_override,
        None,
        None,
    )
    .map(|(result, timings)| (result.image, timings))
}

/// Benchmark the same capped-output pipeline used by the final AI stage.
pub fn upscale_with_timings_to_max_dim(
    runtime: &AiRuntime,
    model: PreparedModel,
    input: &image::DynamicImage,
    cancel: &Arc<AtomicBool>,
    tile_size_override: Option<u32>,
    target_max_dim: u32,
) -> Result<(egui::ColorImage, UpscaleTimings), AiError> {
    upscale_with_timings_impl(
        runtime,
        model,
        input,
        cancel,
        tile_size_override,
        Some(target_max_dim),
        None,
    )
    .map(|(result, timings)| (result.image, timings))
}

fn upscale_with_timings_impl(
    runtime: &AiRuntime,
    model: PreparedModel,
    input: &image::DynamicImage,
    cancel: &Arc<AtomicBool>,
    tile_size_override: Option<u32>,
    target_max_dim: Option<u32>,
    progress: Option<&dyn Fn(usize, usize)>,
) -> Result<(UpscaledImage, UpscaleTimings), AiError> {
    upscale_with_timings_using(
        runtime,
        model,
        input,
        cancel,
        tile_size_override,
        target_max_dim,
        progress,
        &|kind, path| runtime.acquire_model(kind, path).map(Some),
    )
}

// The seam includes model preparation and the complete tiled request;
// CPU tests can observe local loading without creating a GPU session.
fn upscale_with_timings_using(
    runtime: &AiRuntime,
    model: PreparedModel,
    input: &image::DynamicImage,
    cancel: &Arc<AtomicBool>,
    tile_size_override: Option<u32>,
    target_max_dim: Option<u32>,
    progress: Option<&dyn Fn(usize, usize)>,
    load: &(dyn Fn(UpscaleModelRef, &Path) -> Result<Option<ModelLease>, AiError> + Sync),
) -> Result<(UpscaledImage, UpscaleTimings), AiError> {
    let t_all = std::time::Instant::now();
    let t_prep = t_all;
    // One route lease per request; fallback stays one-way for subsequent tiles.
    if cancel.load(Ordering::Acquire) {
        return Err(AiError::Cancelled);
    }
    let PreparedModel {
        kind: model_kind,
        path: model_path,
        route: mut inference_route,
        mut model_lease,
        mut tensors,
        file_identity,
    } = model;
    if let Some(identity) = file_identity {
        verify_prepared_file(&model_path, identity)?;
    }
    if super::runtime::model_requires_lease(model_kind)
        && !inference_route.uses_worker()
        && model_lease.is_none()
        && runtime.active_backend().effective != super::AiBackend::Cpu
    {
        return Err(AiError::ImageProcessing(
            "Grouped models require a prepared model lease".into(),
        ));
    }
    let route = if inference_route.uses_worker() {
        "trt"
    } else {
        "dml"
    };
    let scale = tensors.scale;
    let scale_detect_hit = true;
    let scale_detect_ms = 0.0;
    if !inference_route.uses_worker() && model_lease.is_none() {
        model_lease = load(model_kind, &model_path)?;
    }
    // Benchmark/fixture override is still request-owned and shared by both
    // inference routes. A fallback retains this exact tile geometry.
    if let Some(tile_size) = tile_size_override {
        tensors.tile_size = tile_size;
    }
    let tile_size = tensors.tile_size;
    let full_w = input.width().saturating_mul(scale).max(1);
    let full_h = input.height().saturating_mul(scale).max(1);
    let (out_w, out_h) = target_max_dim.map_or((full_w, full_h), |max_dim| {
        upscale_target_size_for_max_dim(input.width(), input.height(), scale, max_dim)
    });
    // This named request local outlives the inference closure and the blender.
    // In particular it is dropped only after the session callback released its lock.
    let request_lease = &mut model_lease;
    run_tiled_pipeline(
        input,
        cancel,
        model_kind,
        scale,
        tile_size,
        target_max_dim,
        progress,
        PipelinePrep {
            t_all,
            t_prep,
            route,
            scale_detect_ms,
            scale_detect_hit,
        },
        crate::perf::is_enabled(),
        ai_cpu_pool(),
        move |tile_input, crop_w, crop_h, tile_idx, tiles_len, buffers| {
            run_tile_inference(
                runtime,
                &mut inference_route,
                model_kind,
                &model_path,
                tensors,
                tile_input,
                crop_w,
                crop_h,
                buffers,
                JobUpdate {
                    stage: JobStage::TileRun,
                    backend: None,
                    model: Some(model_kind.into()),
                    output: Some(Dimensions {
                        width: out_w,
                        height: out_h,
                    }),
                    tile: Some(Dimensions {
                        width: tile_size,
                        height: tile_size,
                    }),
                    tile_index: u32::try_from(tile_idx + 1).ok(),
                    tile_total: u32::try_from(tiles_len).ok(),
                },
                load,
                request_lease,
            )
        },
        |last_route, tiles_len| {
            super::diagnostic_observation::publish(JobUpdate {
                stage: JobStage::Blend,
                backend: Some(
                    if last_route == "trt" {
                        super::AiBackend::TensorRt
                    } else {
                        runtime.active_backend().effective
                    }
                    .into(),
                ),
                model: Some(model_kind.into()),
                output: Some(Dimensions {
                    width: out_w,
                    height: out_h,
                }),
                tile: None,
                tile_index: u32::try_from(tiles_len).ok(),
                tile_total: u32::try_from(tiles_len).ok(),
            });
        },
    )
}

/// The fourteen source model contracts have a fixed scale, independent of tile size.
pub fn mangajanai_scale_factor(kind: ModelKind) -> Option<u32> {
    crate::mangajanai_addon::MODELS
        .iter()
        .position(|entry| entry.kind == kind)
        .map(|index| if index < 7 { 2 } else { 4 })
}

struct PipelinePrep {
    t_all: std::time::Instant,
    t_prep: std::time::Instant,
    route: &'static str,
    scale_detect_ms: f64,
    scale_detect_hit: bool,
}

/// CPU-only seam: inference owns the route; this request owns its raw buffers.
/// Tiling, channel capacity, crop/blend order and cancellation stay here.
fn run_tiled_pipeline(
    input: &image::DynamicImage,
    cancel: &Arc<AtomicBool>,
    model_kind: impl Into<UpscaleModelRef>,
    scale: u32,
    tile_size: u32,
    target_max_dim: Option<u32>,
    progress: Option<&dyn Fn(usize, usize)>,
    prep: PipelinePrep,
    perf_enabled: bool,
    cpu_pool: Option<&rayon::ThreadPool>,
    mut infer: impl FnMut(
        ndarray::Array4<f32>,
        usize,
        usize,
        usize,
        usize,
        &mut TileBufferPool,
    ) -> Result<(TileMessage, InferBreakdown), AiError>,
    before_blend: impl FnOnce(&'static str, usize),
) -> Result<(UpscaledImage, UpscaleTimings), AiError> {
    let model_kind = model_kind.into();
    let mangajanai = matches!(model_kind, UpscaleModelRef::Builtin(kind) if kind.is_mangajanai());
    let PipelinePrep {
        t_all,
        t_prep,
        route,
        scale_detect_ms,
        scale_detect_hit,
    } = prep;
    let (in_w, in_h) = (input.width(), input.height());

    let full_out_w = in_w.saturating_mul(scale).max(1);
    let full_out_h = in_h.saturating_mul(scale).max(1);
    let (out_w, out_h) = target_max_dim.map_or((full_out_w, full_out_h), |max_dim| {
        upscale_target_size_for_max_dim(in_w, in_h, scale, max_dim)
    });
    let used_upscale = scale > 1;

    crate::logger::log(format!(
        "[AI] Upscaling {}x{} → model {}x{} ({}x) → target {}x{} with {}, tile={}px overlap={}px",
        in_w,
        in_h,
        full_out_w,
        full_out_h,
        scale,
        out_w,
        out_h,
        model_kind.as_saved(),
        tile_size,
        TILE_OVERLAP
    ));

    let t_rgb = std::time::Instant::now();
    let rgb = input.to_rgb8();
    let prep_rgb_ms = t_rgb.elapsed().as_secs_f64() * 1000.0;

    // 透明度を持つ画像はアルファを別途 Lanczos3 でリサイズして再結合する。
    // AI モデル (Real-ESRGAN 等) は RGB 3ch 専用で、アルファを直接扱えないため。
    let t_alpha = std::time::Instant::now();
    let alpha_resized: Option<Vec<u8>> = if input.color().has_alpha() {
        let rgba = input.to_rgba8();
        let any_transparent = rgba.pixels().any(|p| p.0[3] < 255);
        if any_transparent {
            let alpha_data: Vec<u8> = rgba.pixels().map(|p| p.0[3]).collect();
            let alpha_img = image::GrayImage::from_raw(in_w, in_h, alpha_data)
                .expect("alpha buffer dimensions match");
            let resized = image::imageops::resize(
                &alpha_img,
                out_w,
                out_h,
                image::imageops::FilterType::Lanczos3,
            );
            crate::logger::log(format!(
                "[AI] Upscale: alpha channel resampled via Lanczos3 ({}x{} → {}x{})",
                in_w, in_h, out_w, out_h
            ));
            Some(resized.into_raw())
        } else {
            None
        }
    } else {
        None
    };
    let alpha_resample_ms = t_alpha.elapsed().as_secs_f64() * 1000.0;

    let tiles = compute_tiles(in_w, in_h, tile_size, TILE_OVERLAP);
    if let Some(progress) = progress {
        progress(0, tiles.len());
    }
    let t_upscale = std::time::Instant::now();
    if perf_enabled {
        crate::perf::event(
            "ai",
            "upscale_begin",
            None,
            0,
            &[
                (
                    "model",
                    serde_json::Value::from(format!("{:?}", model_kind)),
                ),
                ("in_w", serde_json::Value::from(in_w)),
                ("in_h", serde_json::Value::from(in_h)),
                ("scale", serde_json::Value::from(scale)),
                ("full_out_w", serde_json::Value::from(full_out_w)),
                ("full_out_h", serde_json::Value::from(full_out_h)),
                ("target_w", serde_json::Value::from(out_w)),
                ("target_h", serde_json::Value::from(out_h)),
                ("tiles", serde_json::Value::from(tiles.len())),
                ("tile_size", serde_json::Value::from(tile_size)),
                ("route", serde_json::Value::from(route)),
                ("prep_rgb_ms", serde_json::Value::from(prep_rgb_ms)),
                ("alpha_ms", serde_json::Value::from(alpha_resample_ms)),
                ("scale_detect_ms", serde_json::Value::from(scale_detect_ms)),
                (
                    "scale_detect_hit",
                    serde_json::Value::from(scale_detect_hit),
                ),
            ],
        );
    }

    // 出力バッファ: RGB float 累積 + 重み累積（ブレンド用）
    // final pipeline では target_max_dim を指定し、4x 全面ではなく最終クランプ後の
    // サイズへ直接蓄積する。ベンチ/旧経路は従来どおり full_out を target にする。
    let t_alloc = std::time::Instant::now();
    let npixels = (out_w * out_h) as usize;
    let mut accum_r = vec![0.0f32; npixels];
    let mut accum_g = vec![0.0f32; npixels];
    let mut accum_b = vec![0.0f32; npixels];
    let mut accum_w = vec![0.0f32; npixels];
    let alloc_ms = t_alloc.elapsed().as_secs_f64() * 1000.0;
    let prep_ms = t_prep.elapsed().as_secs_f64() * 1000.0 - alpha_resample_ms;

    // パイプライン: 推論スレッド (メイン) が GPU 推論を回し、タイル出力を
    // blender スレッドへ mpsc で流す。blender が累積バッファに blend_tile する。
    // これにより GPU 推論中に前タイルの blend が走り、GPU アイドルを削減。
    //
    // Blender submits one tile at a time; the bounded AI pool only splits that
    // tile into disjoint row bands, preserving additions to each pixel.
    // One metadata allocation, as in stage 0; no pixel work is done under it.
    let timing_slots = Mutex::new(vec![TileTiming::default(); tiles.len()]);
    let (return_tx, mut buffers) = if route == "trt" {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<f32>>(RAW_BUFFER_LIMIT);
        (Some(tx), TileBufferPool::new(rx))
    } else {
        (None, TileBufferPool::Retired)
    };
    let (blend_wait_ms, mut output_check) = std::thread::scope(|s| -> Result<_, AiError> {
        type Msg = (usize, TileRect, TileMessage);
        let (tx, rx) = std::sync::mpsc::sync_channel::<Msg>(2);
        let accum_r_ref = &mut accum_r;
        let accum_g_ref = &mut accum_g;
        let accum_b_ref = &mut accum_b;
        let accum_w_ref = &mut accum_w;
        let slots_ref = &timing_slots;
        let rgb_ref = &rgb;
        let blender = s.spawn(move || -> Result<OutputCheckSummary, AiError> {
            let mut output_check = OutputCheckSummary::default();
            let mut check_scratch = output_check::Scratch::default();
            let mut scratch = TileOutput {
                data: Vec::new(),
                width: 0,
                height: 0,
            };
            let max_samples = 3
                * (tile_size.min(in_w) as usize * scale as usize)
                * (tile_size.min(in_h) as usize * scale as usize);
            let mut blend = |idx: usize, tile: &TileRect, output: &TileOutput, convert_ms: f64| {
                let t_check = std::time::Instant::now();
                output_check.record(
                    idx,
                    output_check::check(rgb_ref, tile, output, scale, &mut check_scratch),
                    mangajanai,
                );
                let output_check_ms = t_check.elapsed().as_secs_f64() * 1000.0;
                let t_blend = std::time::Instant::now();
                parallel::blend_tile(
                    cpu_pool,
                    accum_r_ref,
                    accum_g_ref,
                    accum_b_ref,
                    accum_w_ref,
                    out_w,
                    out_h,
                    output,
                    tile,
                    scale,
                    in_w,
                    in_h,
                    full_out_w,
                    full_out_h,
                );
                let blend_ms = t_blend.elapsed().as_secs_f64() * 1000.0;
                let mut slots = slots_ref.lock().unwrap();
                slots[idx].output_check_ms = output_check_ms;
                slots[idx].blend_ms = blend_ms;
                slots[idx].convert_ms = convert_ms;
            };
            while let Ok((idx, tile, message)) = rx.recv() {
                match message {
                    TileMessage::Converted(output) => blend(idx, &tile, &output, 0.0),
                    TileMessage::Raw {
                        data,
                        shape,
                        crop_w,
                        crop_h,
                    } => {
                        let start = std::time::Instant::now();
                        if scratch.data.capacity() < max_samples {
                            scratch.data.reserve_exact(max_samples - scratch.data.len());
                        }
                        build_tile_output_into(&data, &shape, crop_w, crop_h, &mut scratch)?;
                        let convert_ms = start.elapsed().as_secs_f64() * 1000.0;
                        blend(idx, &tile, &scratch, convert_ms);
                        if perf_enabled {
                            // Separate clock domain: the producer's tile event may
                            // already have been emitted while this conversion ran.
                            crate::perf::event(
                                "ai",
                                "upscale_tile_convert",
                                None,
                                0,
                                &[
                                    ("tile", serde_json::Value::from(idx)),
                                    ("route", serde_json::Value::from("trt")),
                                    ("convert_ms", serde_json::Value::from(convert_ms)),
                                ],
                            );
                        }
                        // At most four raw buffers exist. Capacity four therefore
                        // cannot fill while another buffer is owned here. Never
                        // block on return, including producer cancellation/error.
                        if let Some(sender) = &return_tx {
                            let _ = sender.try_send(data);
                        }
                    }
                }
            }
            Ok(output_check)
        });
        let loop_result = (|| -> Result<(), AiError> {
            let mut last_route = route;
            for (tile_idx, tile) in tiles.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    if perf_enabled {
                        crate::perf::event(
                            "ai",
                            "upscale_cancel",
                            None,
                            0,
                            &[("after_tile", serde_json::Value::from(tile_idx))],
                        );
                    }
                    return Err(AiError::Cancelled);
                }
                let tile_t0 = std::time::Instant::now();
                let tile_input = extract_tile(&rgb, tile, tile_size);
                let crop_w = (tile.w * scale) as usize;
                let crop_h = (tile.h * scale) as usize;
                let t_infer_begin = std::time::Instant::now();
                let extract_ms = t_infer_begin.duration_since(tile_t0).as_secs_f64() * 1000.0;
                let (tile_out, mut timing) = infer(
                    tile_input,
                    crop_w,
                    crop_h,
                    tile_idx,
                    tiles.len(),
                    &mut buffers,
                )?;
                let t_send = std::time::Instant::now();
                timing.infer_ms = t_send.duration_since(t_infer_begin).as_secs_f64() * 1000.0;
                tx.send((tile_idx, tile.clone(), tile_out))
                    .map_err(|_| AiError::Ort("blender thread died".into()))?;
                timing.send_wait_ms = t_send.elapsed().as_secs_f64() * 1000.0;
                let t_progress = std::time::Instant::now();
                if let Some(progress) = progress {
                    progress(tile_idx + 1, tiles.len());
                }
                timing.progress_ms = t_progress.elapsed().as_secs_f64() * 1000.0;
                timing.extract_ms = extract_ms;
                timing.ms = tile_t0.elapsed().as_secs_f64() * 1000.0;
                last_route = timing.route;
                {
                    let mut slots = timing_slots.lock().unwrap();
                    timing.output_check_ms = slots[tile_idx].output_check_ms;
                    timing.blend_ms = slots[tile_idx].blend_ms;
                    timing.convert_ms = slots[tile_idx].convert_ms;
                    slots[tile_idx] = timing;
                }
                if perf_enabled {
                    emit_tile_timing(tile_idx, &timing);
                }
                if (tile_idx + 1) % 10 == 0 {
                    crate::logger::log(format!(
                        "[AI] Upscale progress: {}/{} tiles",
                        tile_idx + 1,
                        tiles.len()
                    ));
                }
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(AiError::Cancelled);
            }
            before_blend(last_route, tiles.len());
            Ok(())
        })();
        let t_wait_begin = std::time::Instant::now();
        drop(tx);
        let blender_result = blender
            .join()
            .map_err(|_| AiError::Ort("blender thread panicked".into()))
            .and_then(|result| result);
        let wait_ms = t_wait_begin.elapsed().as_secs_f64() * 1000.0;
        // Cancellation keeps its existing public result; all other blender
        // errors take precedence over a derived send/disconnected-pool error.
        if matches!(&loop_result, Err(AiError::Cancelled))
            || (loop_result.is_ok() && cancel.load(Ordering::Relaxed))
        {
            return Err(AiError::Cancelled);
        }
        let output_check = blender_result?;
        loop_result?;
        Ok((wait_ms, output_check))
    })?;

    // The inference callbacks have returned; no session lock is held here.
    let query_device = output_check.finish(&timing_slots.lock().unwrap());
    if query_device {
        let (log, result) =
            super::runtime::directml::output_check_device_query(output_check.query_target.unwrap());
        output_check.device_removed_reason = Some(log);
        output_check.device_query = Some(result);
    }
    crate::logger::log(output_check.complete_line(scale, &model_kind.as_saved()));
    if let Some(line) = output_check.suspect_line(&model_kind.as_saved()) {
        crate::logger::log(line);
    }
    if perf_enabled {
        let total_ms = t_upscale.elapsed().as_secs_f64() * 1000.0;
        crate::perf::event(
            "ai",
            "upscale_end",
            None,
            0,
            &[
                (
                    "model",
                    serde_json::Value::from(format!("{:?}", model_kind)),
                ),
                ("tiles", serde_json::Value::from(tiles.len())),
                ("out_w", serde_json::Value::from(out_w)),
                ("out_h", serde_json::Value::from(out_h)),
                ("full_out_w", serde_json::Value::from(full_out_w)),
                ("full_out_h", serde_json::Value::from(full_out_h)),
                ("total_ms", serde_json::Value::from(total_ms)),
            ],
        );
    }

    // 累積バッファを正規化して RGBA ColorImage に変換
    let t_finalize = std::time::Instant::now();
    let pixels = parallel::finalize(
        cpu_pool,
        &accum_r,
        &accum_g,
        &accum_b,
        &accum_w,
        alpha_resized.as_deref(),
        out_w,
        out_h,
    );
    let finalize_ms = t_finalize.elapsed().as_secs_f64() * 1000.0;

    let color_image = egui::ColorImage::new([out_w as usize, out_h as usize], pixels);
    let t_cleanup = std::time::Instant::now();
    drop((
        accum_r,
        accum_g,
        accum_b,
        accum_w,
        rgb,
        alpha_resized,
        tiles,
    ));
    // Release the route lease, idle raw buffers and the return queue explicitly.
    drop(infer);
    drop(buffers);
    let tile_timings = timing_slots.into_inner().unwrap();
    let cleanup_ms = t_cleanup.elapsed().as_secs_f64() * 1000.0;
    let total_ms = t_all.elapsed().as_secs_f64() * 1000.0;
    let blend_ms_sum = tile_timings.iter().map(|t| t.blend_ms).sum();
    let convert_ms_sum = tile_timings.iter().map(|t| t.convert_ms).sum();
    let output_check_ms_sum: f64 = tile_timings.iter().map(|t| t.output_check_ms).sum();
    let tiles_ms = tile_timings.iter().map(TileTiming::accounted_ms).sum();
    let unaccounted_ms = upscale_unaccounted_ms(
        total_ms,
        prep_ms,
        alpha_resample_ms,
        tiles_ms,
        blend_wait_ms,
        finalize_ms,
        cleanup_ms,
    );
    if perf_enabled {
        crate::perf::event(
            "ai",
            "upscale_finalize",
            None,
            0,
            &[
                ("route", serde_json::Value::from(route)),
                ("tiles", serde_json::Value::from(tile_timings.len())),
                ("prep_ms", serde_json::Value::from(prep_ms)),
                ("alpha_ms", serde_json::Value::from(alpha_resample_ms)),
                ("alloc_ms", serde_json::Value::from(alloc_ms)),
                ("blend_ms_sum", serde_json::Value::from(blend_ms_sum)),
                ("convert_ms_sum", serde_json::Value::from(convert_ms_sum)),
                (
                    "output_check_ms_sum",
                    serde_json::Value::from(output_check_ms_sum),
                ),
                ("blend_wait_ms", serde_json::Value::from(blend_wait_ms)),
                ("finalize_ms", serde_json::Value::from(finalize_ms)),
                ("cleanup_ms", serde_json::Value::from(cleanup_ms)),
                ("total_ms", serde_json::Value::from(total_ms)),
                ("unaccounted_ms", serde_json::Value::from(unaccounted_ms)),
            ],
        );
    }

    super::failure_notice::offer(&output_check, model_kind, scale, in_w, in_h);

    let timings = UpscaleTimings {
        output_check,
        route,
        prep_rgb_ms,
        alpha_ms: alpha_resample_ms,
        scale_detect_ms,
        scale_detect_hit,
        alloc_ms,
        blend_ms_sum,
        convert_ms_sum,
        cleanup_ms,
        unaccounted_ms,
        total_ms,
        prep_ms,
        alpha_resample_ms,
        finalize_ms,
        blend_wait_ms,
        tiles: tile_timings,
        tile_size,
        scale,
        in_w,
        in_h,
    };

    Ok((
        UpscaledImage {
            image: color_image,
            used_upscale,
        },
        timings,
    ))
}

fn emit_tile_timing(tile_idx: usize, timing: &TileTiming) {
    // Allocation/serialization happens only behind the caller's perf gate.
    let Ok(serde_json::Value::Object(object)) = serde_json::to_value(timing) else {
        return;
    };
    let mut fields: Vec<(&str, serde_json::Value)> = object
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "blend_ms" | "convert_ms" | "output_check_ms"))
        .map(|(key, value)| (key.as_str(), value.clone()))
        .collect();
    fields.push(("tile", serde_json::Value::from(tile_idx)));
    crate::perf::event("ai", "upscale_tile", None, 0, &fields);
}

#[cfg(test)]
#[path = "upscale_926_tests.rs"]
mod upscale_926_tests;

#[derive(Debug, Clone)]
struct TileRect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

fn compute_tiles(img_w: u32, img_h: u32, tile_size: u32, overlap: u32) -> Vec<TileRect> {
    let mut tiles = Vec::new();
    let step = tile_size.saturating_sub(overlap).max(1);

    let mut y = 0u32;
    loop {
        let ty = y;
        let th = tile_size.min(img_h.saturating_sub(ty));
        if th == 0 {
            break;
        }

        let mut x = 0u32;
        loop {
            let tx = x;
            let tw = tile_size.min(img_w.saturating_sub(tx));
            if tw == 0 {
                break;
            }
            tiles.push(TileRect {
                x: tx,
                y: ty,
                w: tw,
                h: th,
            });

            if tx + tw >= img_w {
                break;
            }
            x += step;
            if x + tile_size > img_w {
                x = img_w.saturating_sub(tile_size);
            }
        }

        if ty + th >= img_h {
            break;
        }
        y += step;
        if y + tile_size > img_h {
            y = img_h.saturating_sub(tile_size);
        }
    }

    tiles
}

/// `extract_tile` 第 3 引数: `tile_size` (= 物理 tile サイズ、tile.w/.h より大きいことがある)。
/// 画像端の不完全 tile (= img_w/h < tile_size のとき発生) でも、テンソルは常に
/// `tile_size × tile_size` の形状で生成し、不足領域はゼロ詰めする。
///
/// なぜ必要か (Apr 29 ユーザー報告):
///   pre-built TRT engine は warmup shape (例: 512×512) で固定されている。
///   640×480 画像を tile_size=512 で処理すると th=480 の不完全 tile が出来、
///   shape (1,3,480,512) でセッション実行 → engine と不一致 → TRT が再 build を
///   試みるが pack に builder_resource が無いため `TensorRT EP failed to create
///   engine from network` エラー。常に shape を tile_size に揃えれば回避できる。
///
/// 出力テンソルの不要領域 (tile.w..tile_size の右端、tile.h..tile_size の下端) は
/// 後段の `build_tile_output` で `tile.w * scale × tile.h * scale` に crop して
/// 捨てるので、最終画像には混入しない。pad は zero (= 黒)。
fn extract_tile(rgb: &image::RgbImage, tile: &TileRect, tile_size: u32) -> ndarray::Array4<f32> {
    let canvas = tile_size as usize;
    let tw = tile.w as usize;
    let th = tile.h as usize;
    debug_assert!(tw <= canvas && th <= canvas, "tile larger than tile_size");
    let mut tensor = ndarray::Array4::<f32>::zeros((1, 3, canvas, canvas));

    // 実データ領域 (左上 [0..th, 0..tw]) を埋める。残りは zeros のまま。
    for dy in 0..th {
        for dx in 0..tw {
            let px = rgb.get_pixel(tile.x + dx as u32, tile.y + dy as u32);
            for c in 0..3 {
                tensor[[0, c, dy, dx]] = px.0[c] as f32 / 255.0;
            }
        }
    }

    tensor
}

struct TileOutput {
    /// RGB float [0, 255] のピクセルデータ（3チャンネル平面: [R..., G..., B...])
    data: Vec<f32>,
    width: u32,
    height: u32,
}

/// The DirectML output is already converted from its borrowed ORT tensor.
/// TensorRT transfers ownership of a request-local raw buffer to the blender.
enum TileMessage {
    Converted(TileOutput),
    Raw {
        data: Vec<f32>,
        shape: Vec<i64>,
        crop_w: usize,
        crop_h: usize,
    },
}

const RAW_BUFFER_LIMIT: usize = 4;

enum TileBufferPool {
    Active {
        free: Vec<Vec<f32>>,
        allocated: usize,
        returned: std::sync::mpsc::Receiver<Vec<f32>>,
    },
    Retired,
}

impl TileBufferPool {
    fn new(returned: std::sync::mpsc::Receiver<Vec<f32>>) -> Self {
        Self::Active {
            free: Vec::with_capacity(RAW_BUFFER_LIMIT),
            allocated: 0,
            returned,
        }
    }

    fn take(&mut self) -> Result<(Vec<f32>, f64), AiError> {
        let Self::Active {
            free,
            allocated,
            returned,
        } = self
        else {
            return Err(AiError::Ort(
                "raw output requested after DirectML fallback".into(),
            ));
        };
        while let Ok(buffer) = returned.try_recv() {
            free.push(buffer);
        }
        if let Some(buffer) = free.pop() {
            return Ok((buffer, 0.0));
        }
        if *allocated < RAW_BUFFER_LIMIT {
            *allocated += 1;
            return Ok((Vec::new(), 0.0));
        }
        // The sole return sender belongs to the blender. Its failure closes
        // this channel, waking the producer so it can join and recover the error.
        let start = std::time::Instant::now();
        let buffer = returned.recv().map_err(|_| {
            AiError::Ort("blender thread died while waiting for an output buffer".into())
        })?;
        Ok((buffer, start.elapsed().as_secs_f64() * 1000.0))
    }

    fn retire(&mut self) {
        // Fallback is one-way. Release idle buffers and the receiver now; raw
        // tiles already in flight are dropped when the blender returns them.
        // This avoids retaining a TRT cache alongside DirectML's output queue.
        *self = Self::Retired;
    }
}

type InferBreakdown = TileTiming;

/// 出力 raw f32 (model 出力、値域 [0,1]) と shape から TileOutput を構築する。
/// 戻り値は (TileOutput, post_copy_ms)。
///
/// NCHW の RGB 出力だけを変換する。不足チャンネルはエラーにする。
///
/// `crop_w` / `crop_h` は出力テンソル (`raw`) を上から **crop_w × crop_h** に切り出す
/// (= extract_tile が tile_size 固定で zero-pad した不要領域を捨てる)。
/// 通常は `dims[3]` / `dims[2]` をそのまま使うが、入力を pad した場合は呼び出し側で
/// `tile.w * scale` / `tile.h * scale` を渡す。
fn validate_tile_crop_shape(
    dims: &[i64],
    element_count: usize,
    crop_w: usize,
    crop_h: usize,
) -> Result<(usize, usize, usize), AiError> {
    let (out_ch, actual_out_h, actual_out_w) =
        if dims.len() == 4 && dims[0] == 1 && dims[1] == 3 && dims[2] > 0 && dims[3] > 0 {
            (dims[1] as usize, dims[2] as usize, dims[3] as usize)
        } else {
            return Err(AiError::InvalidTileOutput(TileOutputError::Shape {
                expected: [1, 3, crop_h as i64, crop_w as i64],
                actual: dims.to_vec(),
            }));
        };
    let expected = actual_out_h
        .checked_mul(actual_out_w)
        .and_then(|plane| plane.checked_mul(3))
        .ok_or(AiError::InvalidTileOutput(TileOutputError::InvalidContract))?;
    if element_count != expected {
        return Err(AiError::InvalidTileOutput(TileOutputError::ElementCount {
            expected,
            actual: element_count,
        }));
    }
    if crop_w > actual_out_w || crop_h > actual_out_h {
        return Err(AiError::InvalidTileOutput(TileOutputError::InvalidCrop {
            width: crop_w,
            height: crop_h,
            output: dims.to_vec(),
        }));
    }
    Ok((out_ch, actual_out_h, actual_out_w))
}

fn build_tile_output(
    raw: &[f32],
    dims: &[i64],
    crop_w: usize,
    crop_h: usize,
) -> Result<(TileOutput, f64), AiError> {
    let mut output = TileOutput {
        data: Vec::new(),
        width: 0,
        height: 0,
    };
    let post_copy_ms = build_tile_output_into(raw, dims, crop_w, crop_h, &mut output)?;
    Ok((output, post_copy_ms))
}

/// Same scalar conversion as stage 0, with caller-owned storage for the blender.
fn build_tile_output_into(
    raw: &[f32],
    dims: &[i64],
    crop_w: usize,
    crop_h: usize,
    output: &mut TileOutput,
) -> Result<f64, AiError> {
    let (out_ch, actual_out_h, actual_out_w) =
        validate_tile_crop_shape(dims, raw.len(), crop_w, crop_h)?;
    let t_copy = std::time::Instant::now();
    let in_plane_size = actual_out_h * actual_out_w;
    let out_plane_size = crop_h * crop_w;
    output.data.resize(3 * out_plane_size, 0.0);
    for c in 0..out_ch {
        for y in 0..crop_h {
            for x in 0..crop_w {
                let in_idx = c * in_plane_size + y * actual_out_w + x;
                let out_idx = c * out_plane_size + y * crop_w + x;
                let v = raw[in_idx];
                output.data[out_idx] = (v * 255.0).clamp(0.0, 255.0);
            }
        }
    }
    output.width = crop_w as u32;
    output.height = crop_h as u32;
    Ok(t_copy.elapsed().as_secs_f64() * 1000.0)
}

fn record_trt_timings(out: &mut InferBreakdown, trt: super::trt_worker_pool::TrtInferenceTimings) {
    out.model_load_ms = trt.model_load_ms;
    out.shm_write_ms = trt.shm_write_ms;
    out.ipc_roundtrip_ms = trt.ipc_roundtrip_ms;
    out.shm_read_ms = trt.shm_read_ms;
    if let Some(worker) = trt.worker {
        out.read_input_ms = Some(worker.read_input_ms);
        out.worker_tensor_build_ms = Some(worker.tensor_build_ms);
        out.worker_session_run_ms = Some(worker.session_run_ms);
        out.extract_and_write_ms = Some(worker.extract_and_write_ms);
    }
}

/// 1 タイルの推論を実行する。
///
/// request 開始時に取得した route lease が TRT worker を保持していれば worker へ、
/// そうでなければ `with_session` でローカル DirectML 推論する。同じ request の途中で
/// lifecycle state を再読せず、どちらの経路でも (TileOutput, InferBreakdown) を返す。
fn run_tile_inference(
    runtime: &AiRuntime,
    route: &mut super::trt_worker_lifecycle::TrtInferenceRoute,
    model_kind: impl Into<UpscaleModelRef>,
    model_path: &Path,
    tensors: TileTensorContract,
    input: ndarray::Array4<f32>,
    crop_w: usize,
    crop_h: usize,
    buffers: &mut TileBufferPool,
    mut observation: JobUpdate,
    load: &dyn Fn(UpscaleModelRef, &Path) -> Result<Option<ModelLease>, AiError>,
    model_lease: &mut Option<ModelLease>,
) -> Result<(TileMessage, InferBreakdown), AiError> {
    let model_kind = model_kind.into();
    let mut breakdown = InferBreakdown {
        route: "dml",
        ..Default::default()
    };
    if route.uses_worker() {
        // TRT ワーカー経路: tensor_build / extract / shm 転送はワーカー内で完結
        observation.backend = Some(super::AiBackend::TensorRt.into());
        super::diagnostic_observation::publish(observation);
        let (mut raw, pool_wait_ms) = buffers.take()?;
        breakdown.pool_wait_ms = pool_wait_ms;
        let builtin = model_kind.builtin().ok_or_else(|| {
            AiError::ImageProcessing("Registered upscale models cannot use TensorRT".into())
        })?;
        match route.infer(builtin, &input, &mut raw, true) {
            Ok((shape, timings)) => {
                record_trt_timings(&mut breakdown, timings);
                breakdown.route = "trt";
                breakdown.tensor_build_ms = breakdown.worker_tensor_build_ms.unwrap_or(0.0);
                breakdown.session_run_ms = breakdown.worker_session_run_ms.unwrap_or(0.0);
                // The worker validates the original output precision before
                // converting to the f32 wire representation. Check geometry
                // and count against this request's captured contract too.
                validate_tile_output(
                    tensors,
                    &shape,
                    Some(tensor_element_type(tensors.output_precision)),
                    raw.len(),
                )
                .map_err(AiError::InvalidTileOutput)?;
                return Ok((
                    TileMessage::Raw {
                        data: raw,
                        shape,
                        crop_w,
                        crop_h,
                    },
                    breakdown,
                ));
            }
            Err((e, timings)) => {
                drop(raw);
                buffers.retire();
                record_trt_timings(&mut breakdown, timings);
                breakdown.route = "trt_fallback_dml";
                // T51 (Codex P2 / 2026-05-16): worker 由来エラーで in-flight upscale 全体を
                // 中断するのではなく、このタイルだけ DirectML フォールバックで再 inference する。
                // worker の破棄は trt_worker_pool の exchange 境界が担当。
                // lease を DirectML へ落とし、同じ request の残りタイルもローカル経路に固定する。
                crate::logger::log(format!(
                    "[AI upscale] TRT worker failed for tile ({model_kind:?}): {e} — DirectML フォールバックを試行"
                ));
                route.fall_back_to_direct_ml();
                // T51 first prepares the local session from the resolved request path.
                // This rare fallback intentionally does not consult cancellation.
                *model_lease = load(model_kind, model_path)?;
                // fall through to the local DirectML branch below
            }
        }
    }
    {
        // ローカル DirectML 経路 (既存)
        let infer = |session: &mut ort::session::Session,
                     _element_type,
                     providers,
                     identity: super::runtime::SessionIdentity| {
            let t0 = std::time::Instant::now();
            let input_tensor =
                tile_input_tensor(input, Some(tensor_element_type(tensors.input_precision)))?;
            let tensor_build_ms = t0.elapsed().as_secs_f64() * 1000.0;
            observation.backend = Some(runtime.active_backend().effective.into());
            super::diagnostic_observation::publish(observation);
            let t_run = std::time::Instant::now();
            let outputs = {
                let _gpu_inference = super::gpu_pressure::GpuInferenceGuard::for_session(providers);
                #[cfg(all(test, windows))]
                model_lease_tests::injected_tile_failure(runtime, model_kind)?;
                session.run(ort::inputs![input_tensor])
            }
            .map_err(|e| AiError::ort_status(&e, format!("run ({model_kind:?}): {e}")))?;
            let session_run_ms = t_run.elapsed().as_secs_f64() * 1000.0;

            let t_extract = std::time::Instant::now();
            let (dims, raw) = checked_tile_output_tensor(&outputs[0], tensors)?;
            let tensor_extract_ms = t_extract.elapsed().as_secs_f64() * 1000.0;
            let (output, post_copy_ms) = build_tile_output(&raw, &dims, crop_w, crop_h)?;
            Ok((
                TileMessage::Converted(output),
                InferBreakdown {
                    session_serial: Some(identity.serial),
                    session_run: identity.runs,
                    session_target: Some(identity.registration_target),
                    tensor_build_ms,
                    session_run_ms,
                    tensor_extract_ms,
                    post_copy_ms,
                    ..breakdown
                },
            ))
        };
        runtime.with_session_identity(model_kind, model_lease.as_ref(), infer)
    }
}

/// Bounds for sampling a tile into the target output grid.
fn target_span_start(full_coord: f64, target_dim: u32, full_dim: u32) -> usize {
    let scaled = full_coord * target_dim as f64 / full_dim.max(1) as f64;
    ((scaled.floor() as i64) - 1).clamp(0, target_dim as i64) as usize
}

fn target_span_end(full_coord: f64, target_dim: u32, full_dim: u32) -> usize {
    let scaled = full_coord * target_dim as f64 / full_dim.max(1) as f64;
    ((scaled.ceil() as i64) + 1).clamp(0, target_dim as i64) as usize
}

fn target_pixel_to_full(target_pos: usize, target_dim: u32, full_dim: u32) -> f32 {
    ((target_pos as f64 + 0.5) * full_dim.max(1) as f64 / target_dim.max(1) as f64 - 0.5) as f32
}

fn sample_tile_channel(tile_out: &TileOutput, channel: usize, x: f32, y: f32) -> f32 {
    let w = tile_out.width as usize;
    let h = tile_out.height as usize;
    debug_assert!(w > 0 && h > 0);
    let plane_size = w * h;
    let plane = channel.min(2) * plane_size;

    let x0 = x.floor().clamp(0.0, (w - 1) as f32) as usize;
    let y0 = y.floor().clamp(0.0, (h - 1) as f32) as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = (x - x0 as f32).clamp(0.0, 1.0);
    let fy = (y - y0 as f32).clamp(0.0, 1.0);

    let idx = |px: usize, py: usize| plane + py * w + px;
    let v00 = tile_out.data[idx(x0, y0)];
    let v10 = tile_out.data[idx(x1, y0)];
    let v01 = tile_out.data[idx(x0, y1)];
    let v11 = tile_out.data[idx(x1, y1)];
    let top = v00 + (v10 - v00) * fx;
    let bottom = v01 + (v11 - v01) * fx;
    top + (bottom - top) * fy
}

#[cfg(all(test, windows))]
mod mangajanai_cpu_tests;

#[cfg(test)]
#[path = "upscale/first_request_tests.rs"]
mod first_request_tests;

#[cfg(all(test, windows))]
#[path = "upscale/model_lease_tests.rs"]
mod model_lease_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn tile_conversion_rejects_missing_channels_and_short_data() {
        use super::*;
        assert!(matches!(
            build_tile_output(&[0.5; 4], &[1, 1, 2, 2], 2, 2),
            Err(AiError::InvalidTileOutput(TileOutputError::Shape { .. }))
        ));
        assert!(matches!(
            build_tile_output(&[0.5; 11], &[1, 3, 2, 2], 2, 2),
            Err(AiError::InvalidTileOutput(
                TileOutputError::ElementCount { .. }
            ))
        ));
    }

    #[test]
    fn mangajanai_948_scale_is_fixed_without_a_session_for_every_model() {
        for entry in crate::mangajanai_addon::MODELS {
            let expected = if entry.kind.as_str().starts_with("mangajanai_2x_") {
                2
            } else {
                4
            };
            assert_eq!(super::mangajanai_scale_factor(entry.kind), Some(expected));
            assert_eq!(entry.kind.pipeline_scale().unwrap(), expected);
        }
        assert_eq!(
            super::mangajanai_scale_factor(crate::ai::ModelKind::UpscaleRealEsrganX4Plus),
            None
        );
    }
    #[test]
    fn mangajanai_948_model_tile_sizes_are_fixed_and_other_models_unchanged() {
        use crate::ai::{AiBackend, ModelKind::*};
        let manga = [
            (UpscaleMangaJaNai2x1200p, 512),
            (UpscaleMangaJaNai2x1300p, 512),
            (UpscaleMangaJaNai2x1400p, 512),
            (UpscaleMangaJaNai2x1500p, 512),
            (UpscaleMangaJaNai2x1600p, 512),
            (UpscaleMangaJaNai2x1920p, 512),
            (UpscaleMangaJaNai2x2048p, 512),
            (UpscaleMangaJaNai4x1200p, 256),
            (UpscaleMangaJaNai4x1300p, 256),
            (UpscaleMangaJaNai4x1400p, 256),
            (UpscaleMangaJaNai4x1500p, 256),
            (UpscaleMangaJaNai4x1600p, 256),
            (UpscaleMangaJaNai4x1920p, 256),
            (UpscaleMangaJaNai4x2048p, 256),
        ];
        assert_eq!(manga.len(), crate::mangajanai_addon::MODELS.len());
        for (kind, expected) in manga {
            for backend in [AiBackend::DirectMl, AiBackend::TensorRt, AiBackend::Cpu] {
                assert_eq!(
                    super::model_tile_size(kind, backend),
                    expected,
                    "{kind:?}/{backend:?}"
                );
            }
        }
        for (kind, directml, trt) in [
            (UpscaleRealEsrganX4Plus, 192, 256),
            (UpscaleRealEsrganAnime6B, 192, 256),
            (UpscaleRealEsrGeneralV3, 512, 512),
            (UpscaleRealCugan4x, 192, 256),
            (UpscaleNmkdSiax4x, 192, 256),
            (DenoiseRealplksr, 256, 256),
            (InpaintMiGan, 192, 256),
            (SubjectMatte, 192, 256),
            (DepthDa3MonoLarge, 192, 256),
        ] {
            for (backend, expected) in [
                (AiBackend::DirectMl, directml),
                (AiBackend::Cpu, directml),
                (AiBackend::TensorRt, trt),
            ] {
                assert_eq!(
                    super::model_tile_size(kind, backend),
                    expected,
                    "{kind:?}/{backend:?}"
                );
            }
        }
        assert_eq!(super::TILE_OVERLAP, 32);
    }
    use super::*;

    /// 旧単一しきい値 `N` (`w < N && h < N`) と `square(N)` が同じ判定になる。
    #[test]
    fn square_limit_matches_legacy_threshold() {
        let limit = AiProcessSizeLimit::square(2048);
        // 旧: w < 2048 && h < 2048
        assert!(should_process_rect(2047, 2047, limit));
        assert!(!should_process_rect(2048, 2047, limit));
        assert!(!should_process_rect(2047, 2048, limit));
        assert!(!should_process_rect(4000, 100, limit));
    }

    /// 2720x1920 は 2048x2048 では対象外、4096x2048 では対象になる (計画書のテスト観点)。
    #[test]
    fn wide_image_allowed_by_long_edge_limit() {
        assert!(!should_process_rect(
            2720,
            1920,
            AiProcessSizeLimit::square(2048)
        ));
        let limit = AiProcessSizeLimit {
            long_edge_px: 4096,
            short_edge_px: 2048,
        };
        assert!(should_process_rect(2720, 1920, limit));
        // 短辺が上限以上ならスキップ (3000x3000 は長辺 4096 未満でも短辺 2048 以上)
        assert!(!should_process_rect(3000, 3000, limit));
    }

    /// 縦横が逆でも同じ判定になる。
    #[test]
    fn orientation_independent() {
        let limit = AiProcessSizeLimit {
            long_edge_px: 4096,
            short_edge_px: 2048,
        };
        assert_eq!(
            should_process_rect(2720, 1920, limit),
            should_process_rect(1920, 2720, limit)
        );
        assert_eq!(
            should_process_rect(4096, 2047, limit),
            should_process_rect(2047, 4096, limit)
        );
    }

    /// 上限側の長辺/短辺が入れ替わっていても正規化されて同じ判定になる。
    #[test]
    fn limit_fields_normalized() {
        let swapped = AiProcessSizeLimit {
            long_edge_px: 2048,
            short_edge_px: 4096,
        };
        assert!(should_process_rect(2720, 1920, swapped));
        assert!(!should_process_rect(3000, 3000, swapped));
    }

    /// 境界値: 長辺・短辺ともちょうど上限と同じならスキップ (`<` 判定)。
    #[test]
    fn boundary_is_exclusive() {
        let limit = AiProcessSizeLimit {
            long_edge_px: 4096,
            short_edge_px: 2048,
        };
        assert!(should_process_rect(4095, 2047, limit));
        assert!(!should_process_rect(4096, 2047, limit));
        assert!(!should_process_rect(4095, 2048, limit));
    }

    #[test]
    fn upscale_target_size_keeps_full_output_within_limit() {
        assert_eq!(
            upscale_target_size_for_max_dim(1000, 500, 4, 8192),
            (4000, 2000)
        );
    }

    #[test]
    fn upscale_target_size_clamps_square_to_texture_limit() {
        assert_eq!(
            upscale_target_size_for_max_dim(4096, 4096, 4, 8192),
            (8192, 8192)
        );
    }

    #[test]
    fn upscale_target_size_allows_effective_one_x_result() {
        assert_eq!(
            upscale_target_size_for_max_dim(8192, 4096, 4, 8192),
            (8192, 4096)
        );
    }

    /// `ai_would_apply_at_dims`: 設定 ON かつ寸法が range 内のときだけ true。
    #[test]
    fn ai_applies_at_dims_basic() {
        let limit = AiProcessSizeLimit::square(2048);
        // 824x1200 (range 内) + アップスケール ON。
        assert!(ai_would_apply_at_dims(824, 1200, true, limit, false, limit));
        // デノイズだけ ON でも range 内なら true。
        assert!(ai_would_apply_at_dims(824, 1200, false, limit, true, limit));
        // 両方 OFF なら false。
        assert!(!ai_would_apply_at_dims(
            824, 1200, false, limit, false, limit
        ));
        // range 外 (4096px レンダ後の 2812x4095) は ON でも false。
        assert!(!ai_would_apply_at_dims(
            2812, 4095, true, limit, true, limit
        ));
    }

    /// アップスケールとデノイズで別々のサイズ上限を持つケース。
    #[test]
    fn ai_applies_at_dims_separate_limits() {
        let upscale_limit = AiProcessSizeLimit::square(1024);
        let denoise_limit = AiProcessSizeLimit::square(2048);
        // 1500x1500: upscale 上限 1024 では range 外、denoise 上限 2048 では range 内。
        assert!(ai_would_apply_at_dims(
            1500,
            1500,
            true,
            upscale_limit,
            true,
            denoise_limit
        ));
        // upscale だけ ON なら range 外なので false。
        assert!(!ai_would_apply_at_dims(
            1500,
            1500,
            true,
            upscale_limit,
            false,
            denoise_limit
        ));
    }

    /// GitHub issue #1 中核ケース: native (824x1200, range 内) を 4096px でレンダした
    /// 結果 (2812x4095, range 外) → AI ON なら native へ落とすべき (true)。
    #[test]
    fn exceeds_when_ai_on_and_cur_over_limit() {
        let limit = AiProcessSizeLimit::square(2048);
        assert!(pdf_render_differs_from_native_ai_target(
            824, 1200, 2812, 4095, true, limit, false, limit,
        ));
    }

    /// Codex P2: 高負荷上限 (4096x4096) では cur (2812x4095) も AI 対象 (range 内) だが、
    /// native (824x1200) の方が小さいので native へ落としてから AI する (約 11.5MP の
    /// PDFium 出力ではなく原寸 1MP を AI に流す)。
    #[test]
    fn exceeds_when_cur_in_range_but_larger_than_native() {
        let limit = AiProcessSizeLimit::square(4096);
        assert!(pdf_render_differs_from_native_ai_target(
            824, 1200, 2812, 4095, true, limit, false, limit,
        ));
    }

    /// 両方 OFF (非 AI 利用) なら false (4096px 表示を保つ)。
    #[test]
    fn not_exceeds_when_ai_off() {
        let limit = AiProcessSizeLimit::square(2048);
        assert!(!pdf_render_differs_from_native_ai_target(
            824, 1200, 2812, 4095, false, limit, false, limit,
        ));
    }

    /// native もサイズ上限超なら AI はどのみち効かないので false。
    #[test]
    fn not_exceeds_when_native_over_limit() {
        let limit = AiProcessSizeLimit::square(2048);
        // native 3000x4000 は短辺 3000 ≥ 2048 で range 外。
        assert!(!pdf_render_differs_from_native_ai_target(
            3000, 4000, 3000, 4000, true, limit, true, limit,
        ));
    }

    /// 収束後 (native へ落ちて現寸法 = native target) は false。
    #[test]
    fn not_exceeds_when_already_native() {
        let limit = AiProcessSizeLimit::square(2048);
        assert!(!pdf_render_differs_from_native_ai_target(
            824, 1200, 824, 1200, true, limit, false, limit,
        ));
    }

    #[test]
    fn tiny_native_converges_at_native_cap() {
        let limit = AiProcessSizeLimit::square(2048);
        assert!(pdf_render_differs_from_native_ai_target(
            100, 200, 2048, 4096, true, limit, false, limit,
        ));
        assert!(!pdf_render_differs_from_native_ai_target(
            100, 200, 100, 200, true, limit, false, limit,
        ));
    }

    #[test]
    fn display_fit_smaller_than_native_defers_ai_until_native_rerender() {
        let limit = AiProcessSizeLimit::square(4096);
        assert!(pdf_render_differs_from_native_ai_target(
            2400, 3600, 1584, 2376, true, limit, false, limit,
        ));
    }
}
