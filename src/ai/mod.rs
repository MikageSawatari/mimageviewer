//! AI 機能モジュール。
//!
//! ONNX Runtime (ort crate) + DirectML を使い、
//! 画像タイプ分類・アップスケール・Inpainting を提供する。
//!
//! Inpainting は消しゴムツール (`ui_erase`) からのみ呼ばれる
//! (`ModelKind::InpaintMiGan`)。見開きページ中央の AI 補完機能は
//! 精度不足とアーティファクトの問題により削除された
//! (タグ `v0.6.0-with-spread-inpaint` 参照)。

#[cfg(windows)]
pub mod asr_worker;
#[cfg(windows)]
pub(crate) mod auto_tag_job_worker;
pub(crate) mod backend_display;
#[cfg(windows)]
pub(crate) mod caption_job_worker;
pub mod classify;
pub mod denoise;
pub mod detect;
pub(crate) mod detector_catalog;
pub(crate) mod diagnostic_observation;
pub(crate) mod display_probe;
pub(crate) mod failure;
pub(crate) mod failure_notice;
pub mod final_pipeline;
pub(crate) mod gpu_pressure;
pub mod idle_release;
mod inference_failure;
pub(crate) use inference_failure::{failed_due_to_device_loss, inference_lost_device};
#[cfg(windows)]
pub(crate) mod chat_worker;
#[cfg(windows)]
pub(crate) mod image_job_input;
pub(crate) mod job_item_timing;
pub mod model_catalog;
pub mod model_footprint;
pub mod model_manager;
pub mod runtime;
pub(crate) mod sana_colorize;
pub mod tagger;
pub mod tensorrt_builder;
pub mod tensorrt_installer;
pub mod tensorrt_pack;
#[cfg(windows)]
pub mod transcript_audio;
#[cfg(windows)]
pub(crate) mod transcript_job_worker;
pub mod transcript_postprocess;
pub mod trt_engine_table;
pub mod trt_model_source;
pub mod trt_worker_lifecycle;
pub mod trt_worker_pool;
pub mod trt_worker_proto;
pub mod trt_worker_runtime;
#[cfg(windows)]
pub mod trt_worker_shm;
pub mod upscale;
pub mod upscale_selection;
pub mod upscale_slots;
pub mod user_upscale_registry;
#[cfg(windows)]
pub mod vlm_worker;
#[cfg(windows)]
mod worker_gpu;
#[cfg(windows)]
mod worker_transport;

use std::fmt;

/// AI 推論で使用する Execution Provider グループ。
///
/// `ort::init_from()` がプロセス内 1 回限りなので、バックエンド切り替えは
/// アプリ再起動が必要。Settings に保存され、起動時に解決される。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AiBackend {
    /// DirectML EP (デフォルト、全 GPU 対応、Microsoft.ML.OnnxRuntime.DirectML)
    DirectMl,
    /// TensorRT + CUDA EP (NVIDIA GPU 専用、別途 pack ダウンロード必要)
    TensorRt,
    /// CPU 専用フォールバック (デバッグ用)
    Cpu,
}

impl Default for AiBackend {
    fn default() -> Self {
        AiBackend::DirectMl
    }
}

impl AiBackend {
    /// 設定保存用の文字列表現。
    pub fn as_str(&self) -> &'static str {
        match self {
            AiBackend::DirectMl => "directml",
            AiBackend::TensorRt => "tensorrt",
            AiBackend::Cpu => "cpu",
        }
    }

    /// 設定文字列からバックエンド種別を復元する。未知の値は None。
    pub fn from_str(s: &str) -> Option<AiBackend> {
        match s {
            "directml" => Some(AiBackend::DirectMl),
            "tensorrt" => Some(AiBackend::TensorRt),
            "cpu" => Some(AiBackend::Cpu),
            _ => None,
        }
    }

    /// UI 表示用ラベル。
    pub fn display_label(&self) -> &'static str {
        match self {
            AiBackend::DirectMl => "DirectML (デフォルト)",
            AiBackend::TensorRt => "TensorRT (NVIDIA 専用、高速)",
            AiBackend::Cpu => "CPU (デバッグ用)",
        }
    }
}

/// AI 処理で発生しうるエラー。
#[derive(Debug)]
pub enum AiError {
    /// ONNX Runtime エラー
    Ort(String),
    /// Preserve a typed ORT status before detailed formatting discards its code.
    OrtStatus { code: i32, detail: String },
    /// The session was retired after a device-loss observation, before inference.
    SessionDiscardedAfterDeviceLoss,
    /// モデルファイルが見つからない
    ModelNotFound(ModelKind),
    /// A fixed builtin engine/profile is absent; never ask ORT to build it.
    BuiltinTrtEngineMissing(ModelKind),
    /// The tile output differs from the prepared tensor contract.
    InvalidTileOutput(upscale::TileOutputError),
    /// 画像処理エラー
    ImageProcessing(String),
    /// IO エラー
    Io(std::io::Error),
    /// キャンセルされた
    Cancelled,
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AiError::Ort(e) => write!(f, "ONNX Runtime error: {e}"),
            AiError::OrtStatus { detail, .. } => write!(f, "ONNX Runtime error: {detail}"),
            AiError::SessionDiscardedAfterDeviceLoss => {
                write!(
                    f,
                    "AI session discarded after device loss; acquire a new session"
                )
            }
            AiError::ModelNotFound(k) => write!(f, "Model not found: {k:?}"),
            AiError::BuiltinTrtEngineMissing(k) => {
                write!(f, "TensorRT engine/profile missing: {k:?}")
            }
            AiError::InvalidTileOutput(e) => write!(f, "Invalid tile output: {e}"),
            AiError::ImageProcessing(e) => write!(f, "Image processing error: {e}"),
            AiError::Io(e) => write!(f, "IO error: {e}"),
            AiError::Cancelled => write!(f, "Cancelled"),
        }
    }
}

impl From<std::io::Error> for AiError {
    fn from(e: std::io::Error) -> Self {
        AiError::Io(e)
    }
}

impl AiError {
    pub(crate) fn log_detail(&self) -> mimageviewer_safe_log::SafeText {
        match self {
            Self::Ort(detail) => crate::safe_format!("Ort detail_chars={}", detail.chars().count()),
            Self::OrtStatus { code, detail } => {
                crate::safe_format!(
                    "OrtStatus code={code} detail_chars={}",
                    detail.chars().count()
                )
            }
            Self::SessionDiscardedAfterDeviceLoss => {
                crate::safe_format!("SessionDiscardedAfterDeviceLoss")
            }
            Self::ModelNotFound(model) => {
                crate::safe_format!("ModelNotFound model={}", model.as_str())
            }
            Self::BuiltinTrtEngineMissing(model) => {
                crate::safe_format!("BuiltinTrtEngineMissing model={}", model.as_str())
            }
            Self::InvalidTileOutput(error) => {
                crate::safe_format!("InvalidTileOutput {}", error.log_detail())
            }
            Self::ImageProcessing(detail) => crate::safe_format!("ImageProcessing detail={detail}"),
            Self::Io(error) => crate::safe_format!("Io {error}"),
            Self::Cancelled => crate::safe_format!("Cancelled"),
        }
    }

    pub(crate) fn ort_status<R>(error: &ort::Error<R>, detail: String) -> Self {
        let code: ort::sys::OrtErrorCode = error.code().into();
        Self::OrtStatus {
            code: code as i32,
            detail,
        }
    }
}

#[test]
fn ort_log_detail_keeps_only_code_and_character_count() {
    let detail = "\u{79d8}\u{5bc6}/path.onnx";
    let ort = AiError::Ort(detail.into());
    let status = AiError::OrtStatus {
        code: 6,
        detail: detail.into(),
    };
    assert_eq!(
        ort.log_detail().as_str(),
        format!("Ort detail_chars={}", detail.chars().count())
    );
    assert_eq!(
        status.log_detail().as_str(),
        format!("OrtStatus code=6 detail_chars={}", detail.chars().count())
    );
    assert!(ort.to_string().contains(detail));
    assert!(status.to_string().contains(detail));
}

/// 使用可能な AI モデルの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelKind {
    /// Real-ESRGAN x4plus（写真・CG、ノイズ除去強）
    UpscaleRealEsrganX4Plus,
    /// Real-ESRGAN Anime 6B（イラスト・アニメ、線画シャープ）
    UpscaleRealEsrganAnime6B,
    /// realesr-general-x4v3（高速軽量汎用）
    UpscaleRealEsrGeneralV3,
    /// Real-CUGAN 4x conservative（漫画、スクリーントーン保持）
    UpscaleRealCugan4x,
    /// 4x-NMKD-Siax-200k（写真、質感・テクスチャ保持）
    UpscaleNmkdSiax4x,
    /// 2xNomosUni ESRGAN multijpg (追加取得、fp32、2倍)
    UpscaleNomosUni2x,
    /// JPEG ノイズ除去 (RealPLKSR)
    DenoiseRealplksr,
    /// MI-GAN Inpainting
    InpaintMiGan,
    /// 被写体マット (BiRefNet, 編集用追加パックから供給。fp32 I/O, 1024², 出力は sigmoid 適用前ロジット)
    SubjectMatte,
    /// 3D 写真用 DA3 Mono-Large (追加アドオン、fp16 内部計算・fp32 I/O、固定 504²)。
    DepthDa3MonoLarge,
    /// MangaJaNai V1 (追加パック、fp16 RGB 入出力)。
    UpscaleMangaJaNai2x1200p,
    UpscaleMangaJaNai2x1300p,
    UpscaleMangaJaNai2x1400p,
    UpscaleMangaJaNai2x1500p,
    UpscaleMangaJaNai2x1600p,
    UpscaleMangaJaNai2x1920p,
    UpscaleMangaJaNai2x2048p,
    UpscaleMangaJaNai4x1200p,
    UpscaleMangaJaNai4x1300p,
    UpscaleMangaJaNai4x1400p,
    UpscaleMangaJaNai4x1500p,
    UpscaleMangaJaNai4x1600p,
    UpscaleMangaJaNai4x1920p,
    UpscaleMangaJaNai4x2048p,
}

impl ModelKind {
    /// 固定のアップスケール / デノイズ pipeline が使う出力倍率。
    ///
    /// 経路の選択や初回推論で倍率を変えず、対象外のモデルは明示的に拒否する。
    pub fn pipeline_scale(self) -> Result<u32, AiError> {
        if let Some(entry) = model_catalog::builtin(self) {
            return Ok(entry.scale);
        }
        match self {
            Self::UpscaleMangaJaNai4x1200p
            | Self::UpscaleMangaJaNai4x1300p
            | Self::UpscaleMangaJaNai4x1400p
            | Self::UpscaleMangaJaNai4x1500p
            | Self::UpscaleMangaJaNai4x1600p
            | Self::UpscaleMangaJaNai4x1920p
            | Self::UpscaleMangaJaNai4x2048p => Ok(4),
            Self::UpscaleMangaJaNai2x1200p
            | Self::UpscaleMangaJaNai2x1300p
            | Self::UpscaleMangaJaNai2x1400p
            | Self::UpscaleMangaJaNai2x1500p
            | Self::UpscaleMangaJaNai2x1600p
            | Self::UpscaleMangaJaNai2x1920p
            | Self::UpscaleMangaJaNai2x2048p => Ok(2),
            Self::InpaintMiGan | Self::SubjectMatte | Self::DepthDa3MonoLarge => {
                Err(AiError::ImageProcessing(format!(
                    "Model {self:?} is not supported by the upscale pipeline"
                )))
            }
            Self::UpscaleRealEsrganX4Plus
            | Self::UpscaleRealEsrganAnime6B
            | Self::UpscaleRealEsrGeneralV3
            | Self::UpscaleRealCugan4x
            | Self::UpscaleNmkdSiax4x
            | Self::UpscaleNomosUni2x
            | Self::DenoiseRealplksr => unreachable!("built-in catalog entry"),
        }
    }

    /// 設定保存用の文字列表現。
    pub fn as_str(&self) -> &'static str {
        if let Some(entry) = model_catalog::builtin(*self) {
            return entry.id;
        }
        match self {
            ModelKind::InpaintMiGan => "inpaint_migan",
            ModelKind::SubjectMatte => "subject_matte",
            ModelKind::DepthDa3MonoLarge => "depth_da3_mono_large",
            ModelKind::UpscaleMangaJaNai2x1200p => "mangajanai_2x_1200p",
            ModelKind::UpscaleMangaJaNai2x1300p => "mangajanai_2x_1300p",
            ModelKind::UpscaleMangaJaNai2x1400p => "mangajanai_2x_1400p",
            ModelKind::UpscaleMangaJaNai2x1500p => "mangajanai_2x_1500p",
            ModelKind::UpscaleMangaJaNai2x1600p => "mangajanai_2x_1600p",
            ModelKind::UpscaleMangaJaNai2x1920p => "mangajanai_2x_1920p",
            ModelKind::UpscaleMangaJaNai2x2048p => "mangajanai_2x_2048p",
            ModelKind::UpscaleMangaJaNai4x1200p => "mangajanai_4x_1200p",
            ModelKind::UpscaleMangaJaNai4x1300p => "mangajanai_4x_1300p",
            ModelKind::UpscaleMangaJaNai4x1400p => "mangajanai_4x_1400p",
            ModelKind::UpscaleMangaJaNai4x1500p => "mangajanai_4x_1500p",
            ModelKind::UpscaleMangaJaNai4x1600p => "mangajanai_4x_1600p",
            ModelKind::UpscaleMangaJaNai4x1920p => "mangajanai_4x_1920p",
            ModelKind::UpscaleMangaJaNai4x2048p => "mangajanai_4x_2048p",
            ModelKind::UpscaleRealEsrganX4Plus
            | ModelKind::UpscaleRealEsrganAnime6B
            | ModelKind::UpscaleRealEsrGeneralV3
            | ModelKind::UpscaleRealCugan4x
            | ModelKind::UpscaleNmkdSiax4x
            | ModelKind::UpscaleNomosUni2x
            | ModelKind::DenoiseRealplksr => unreachable!("built-in catalog entry"),
        }
    }

    /// UI 表示用のラベル（用途ベース命名）。
    pub fn display_label(&self) -> &'static str {
        if let Some(entry) = model_catalog::builtin(*self) {
            return entry.label;
        }
        match self {
            ModelKind::InpaintMiGan => "補完 (MI-GAN)",
            ModelKind::SubjectMatte => "被写体マット (BiRefNet)",
            ModelKind::DepthDa3MonoLarge => "3D 写真 (DA3 Mono-Large)",
            ModelKind::UpscaleMangaJaNai2x1200p => "MangaJaNai 2 倍 1200p",
            ModelKind::UpscaleMangaJaNai2x1300p => "MangaJaNai 2 倍 1300p",
            ModelKind::UpscaleMangaJaNai2x1400p => "MangaJaNai 2 倍 1400p",
            ModelKind::UpscaleMangaJaNai2x1500p => "MangaJaNai 2 倍 1500p",
            ModelKind::UpscaleMangaJaNai2x1600p => "MangaJaNai 2 倍 1600p",
            ModelKind::UpscaleMangaJaNai2x1920p => "MangaJaNai 2 倍 1920p",
            ModelKind::UpscaleMangaJaNai2x2048p => "MangaJaNai 2 倍 2048p",
            ModelKind::UpscaleMangaJaNai4x1200p => "MangaJaNai 4 倍 1200p",
            ModelKind::UpscaleMangaJaNai4x1300p => "MangaJaNai 4 倍 1300p",
            ModelKind::UpscaleMangaJaNai4x1400p => "MangaJaNai 4 倍 1400p",
            ModelKind::UpscaleMangaJaNai4x1500p => "MangaJaNai 4 倍 1500p",
            ModelKind::UpscaleMangaJaNai4x1600p => "MangaJaNai 4 倍 1600p",
            ModelKind::UpscaleMangaJaNai4x1920p => "MangaJaNai 4 倍 1920p",
            ModelKind::UpscaleMangaJaNai4x2048p => "MangaJaNai 4 倍 2048p",
            ModelKind::UpscaleRealEsrganX4Plus
            | ModelKind::UpscaleRealEsrganAnime6B
            | ModelKind::UpscaleRealEsrGeneralV3
            | ModelKind::UpscaleRealCugan4x
            | ModelKind::UpscaleNmkdSiax4x
            | ModelKind::UpscaleNomosUni2x
            | ModelKind::DenoiseRealplksr => unreachable!("built-in catalog entry"),
        }
    }

    /// 設定文字列からモデル種別を復元する。
    pub fn from_str(s: &str) -> Option<ModelKind> {
        if let Some(entry) = model_catalog::builtin_from_id(s) {
            return Some(entry.kind);
        }
        match s {
            // "waifu2x_cunet" は廃止。旧設定ファイルに存在する場合は無視
            // "inpaint_lama" は旧設定ファイルとの互換用
            "inpaint_migan" | "inpaint_lama" => Some(ModelKind::InpaintMiGan),
            // "subject_u2netp" は旧名 (v1.1.0 開発中の埋め込み U²-Netp)。BiRefNet 移行後の互換用。
            "subject_matte" | "subject_u2netp" => Some(ModelKind::SubjectMatte),
            "depth_da3_mono_large" => Some(ModelKind::DepthDa3MonoLarge),
            "mangajanai_2x_1200p" => Some(ModelKind::UpscaleMangaJaNai2x1200p),
            "mangajanai_2x_1300p" => Some(ModelKind::UpscaleMangaJaNai2x1300p),
            "mangajanai_2x_1400p" => Some(ModelKind::UpscaleMangaJaNai2x1400p),
            "mangajanai_2x_1500p" => Some(ModelKind::UpscaleMangaJaNai2x1500p),
            "mangajanai_2x_1600p" => Some(ModelKind::UpscaleMangaJaNai2x1600p),
            "mangajanai_2x_1920p" => Some(ModelKind::UpscaleMangaJaNai2x1920p),
            "mangajanai_2x_2048p" => Some(ModelKind::UpscaleMangaJaNai2x2048p),
            "mangajanai_4x_1200p" => Some(ModelKind::UpscaleMangaJaNai4x1200p),
            "mangajanai_4x_1300p" => Some(ModelKind::UpscaleMangaJaNai4x1300p),
            "mangajanai_4x_1400p" => Some(ModelKind::UpscaleMangaJaNai4x1400p),
            "mangajanai_4x_1500p" => Some(ModelKind::UpscaleMangaJaNai4x1500p),
            "mangajanai_4x_1600p" => Some(ModelKind::UpscaleMangaJaNai4x1600p),
            "mangajanai_4x_1920p" => Some(ModelKind::UpscaleMangaJaNai4x1920p),
            "mangajanai_4x_2048p" => Some(ModelKind::UpscaleMangaJaNai4x2048p),
            _ => None,
        }
    }

    /// Inference-only models, excluded from the ordinary model selection menu.
    pub fn is_mangajanai(self) -> bool {
        crate::mangajanai_addon::MODELS
            .iter()
            .any(|entry| entry.kind == self)
    }

    /// デノイズ用モデル一覧（UI プルダウンに表示するもの）。
    pub fn denoise_models() -> &'static [ModelKind] {
        &model_catalog::DENOISE_MODELS
    }

    /// アップスケール用モデル一覧（UI プルダウンに表示するもの）。
    /// 順序は: 自動選択対象 3 モデル (写真/イラスト/漫画) → 補助モデル (質感保持/2倍/高速汎用)
    pub fn upscale_models() -> &'static [ModelKind] {
        &model_catalog::UPSCALE_MODELS
    }
}

/// 画像カテゴリ（分類器の出力）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageCategory {
    /// カラーイラスト
    Illustration,
    /// 漫画（モノクロ）
    Comic,
    /// 3D CG
    ThreeD,
    /// 実写写真
    RealLife,
}

impl ImageCategory {
    /// カテゴリに最適なアップスケールモデルを返す。
    pub fn preferred_upscale_model(&self) -> ModelKind {
        model_catalog::auto_model(crate::settings::AiFeatureMode::HighQuality, *self)
            .expect("every image category has a built-in high-quality model")
    }

    /// UI 表示用ラベル。
    pub fn display_label(&self) -> &'static str {
        match self {
            ImageCategory::Illustration => "イラスト",
            ImageCategory::Comic => "漫画",
            ImageCategory::ThreeD => "3D CG",
            ImageCategory::RealLife => "写真",
        }
    }
}

#[cfg(test)]
mod pipeline_scale_tests {
    use super::{AiError, ModelKind};

    #[test]
    fn pipeline_scale_covers_bundled_upscale_and_denoise_models() {
        assert_eq!(ModelKind::upscale_models().len(), 6);
        for &kind in ModelKind::upscale_models() {
            let expected = if kind == ModelKind::UpscaleNomosUni2x {
                2
            } else {
                4
            };
            assert_eq!(kind.pipeline_scale().unwrap(), expected, "{kind:?}");
        }
        assert_eq!(ModelKind::DenoiseRealplksr.pipeline_scale().unwrap(), 1);
    }

    #[test]
    fn pipeline_scale_matches_all_fourteen_mangajanai_catalog_entries() {
        let mut two_x = 0;
        let mut four_x = 0;
        for entry in crate::mangajanai_addon::MODELS {
            let expected = if entry.filename.starts_with("2x_") {
                two_x += 1;
                2
            } else {
                assert!(entry.filename.starts_with("4x_"));
                four_x += 1;
                4
            };
            assert_eq!(entry.kind.pipeline_scale().unwrap(), expected, "{entry:?}");
        }
        assert_eq!((two_x, four_x), (7, 7));
    }

    #[test]
    fn pipeline_scale_rejects_models_outside_upscale_pipeline() {
        for kind in [
            ModelKind::InpaintMiGan,
            ModelKind::SubjectMatte,
            ModelKind::DepthDa3MonoLarge,
        ] {
            let error = kind.pipeline_scale().unwrap_err();
            assert!(matches!(error, AiError::ImageProcessing(_)), "{kind:?}");
            assert!(error.to_string().contains(&format!("{kind:?}")));
        }
    }
}

pub(crate) mod worker_lifetime;
