//! Fixed properties of the ordinary upscalers and DeJPG.
//! Distribution, feature eligibility, and session residency are independent properties.

use super::{AiBackend, ImageCategory, ModelKind};
use crate::keymap::KeyAction;
use crate::settings::AiFeatureMode;

/// Stable identity for one immutable registered file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UserModelId(pub [u8; 16]);

/// Keeps built-in static labels and IDs separate from snapshot-owned user metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UpscaleModelRef {
    Builtin(ModelKind),
    User(UserModelId),
}

impl UserModelId {
    pub fn parse(value: &str) -> Option<Self> {
        if value.len() != 32
            || !value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return None;
        }
        let mut bytes = [0; 16];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16).ok()?;
        }
        Some(Self(bytes))
    }

    pub fn hex(self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl UpscaleModelRef {
    pub fn from_saved(value: &str) -> Option<Self> {
        if let Some(id) = value.strip_prefix("user:") {
            return UserModelId::parse(id).map(Self::User);
        }
        ModelKind::from_str(value).map(Self::Builtin)
    }

    pub fn as_saved(self) -> String {
        match self {
            Self::Builtin(kind) => kind.as_str().to_owned(),
            Self::User(id) => format!("user:{}", id.hex()),
        }
    }

    pub(crate) fn log_label(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Builtin(kind) => std::borrow::Cow::Borrowed(kind.as_str()),
            Self::User(_) => std::borrow::Cow::Owned(self.as_saved()),
        }
    }

    pub fn builtin(self) -> Option<ModelKind> {
        match self {
            Self::Builtin(kind) => Some(kind),
            Self::User(_) => None,
        }
    }

    /// Fallback only; user-facing names are resolved from the selection snapshot.
    pub fn display_label(self) -> &'static str {
        match self {
            Self::Builtin(kind) => kind.display_label(),
            Self::User(_) => "持ち込みのモデル",
        }
    }

    pub fn allows_upscale(self, mode: AiFeatureMode) -> bool {
        match self {
            Self::Builtin(kind) => mode.allows_upscale_model(kind),
            Self::User(_) => mode == AiFeatureMode::HighQuality,
        }
    }
}

impl From<ModelKind> for UpscaleModelRef {
    fn from(kind: ModelKind) -> Self {
        Self::Builtin(kind)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, Hash)]
pub enum ModelPrecision {
    Fp32,
    Fp16,
}

/// Resolving a location is a worker operation, separate from model capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelLocation {
    Embedded(&'static str),
    HqPack(&'static str),
    HqPackExtra(&'static str),
    #[allow(dead_code)] // §1.1073 stage 3: remove with user registry resolution.
    User(UserModelId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelPurpose {
    Upscale,
    Denoise,
}

/// Identity of the exact distributed bytes; filenames belong to ModelLocation.
#[derive(Clone, Copy, Debug)]
pub struct DownloadIdentity {
    pub bytes: u64,
    pub sha256: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct BuiltinModelDescriptor {
    pub kind: ModelKind,
    pub purpose: ModelPurpose,
    pub id: &'static str,
    pub label: &'static str,
    /// Attribution already shown in the software information; no acquisition is implied.
    pub source: &'static str,
    pub license: &'static str,
    pub scale: u32,
    pub input_precision: ModelPrecision,
    pub output_precision: ModelPrecision,
    /// DirectML, TensorRT, CPU, in that order.
    pub tiles: [u32; 3],
    pub location: ModelLocation,
    pub download: Option<DownloadIdentity>,
    pub menu_order: Option<usize>,
    pub allows_light: bool,
    pub upscale_session: bool,
    /// Worker capability only; the lifecycle pack snapshot decides actual routing.
    pub trt_worker: bool,
    pub direct_action: Option<KeyAction>,
    pub auto_light: &'static [ImageCategory],
    pub auto_high_quality: &'static [ImageCategory],
    pub memory_mib: f64,
    pub processing_ms: f64,
    pub footprint_conditions: &'static str,
    #[cfg(not(feature = "portable"))]
    pub embedded_bytes: &'static [u8],
}

impl BuiltinModelDescriptor {
    pub fn tile_size(&self, backend: AiBackend) -> u32 {
        self.tiles[match backend {
            AiBackend::DirectMl => 0,
            AiBackend::TensorRt => 1,
            AiBackend::Cpu => 2,
        }]
    }

    pub fn allows_upscale(&self, mode: AiFeatureMode) -> bool {
        self.purpose == ModelPurpose::Upscale
            && match mode {
                AiFeatureMode::Disabled => false,
                AiFeatureMode::Light => self.allows_light,
                AiFeatureMode::HighQuality => true,
            }
    }
}

const IMAGE: &str = "1920×1080 の画像での目安です。初回の準備の時間は含みません。";

// Extraction order is preserved; menu_order independently preserves the UI order.
// Keep this static so include_bytes! data has a single allocation;
// a const can duplicate the embedded models across codegen units.
pub static BUILTIN_MODELS: [BuiltinModelDescriptor; 7] = [
    BuiltinModelDescriptor {
        kind: ModelKind::UpscaleRealEsrganX4Plus,
        purpose: ModelPurpose::Upscale,
        id: "realesrgan_x4plus",
        label: "写真・CG (ノイズ除去強)",
        source: "Xintao / Real-ESRGAN",
        license: "BSD-3-Clause",
        scale: 4,
        input_precision: ModelPrecision::Fp32,
        output_precision: ModelPrecision::Fp32,
        tiles: [192, 256, 192],
        location: ModelLocation::HqPack("realesrgan_x4plus.onnx"),
        download: Some(DownloadIdentity {
            bytes: 33_606_180,
            sha256: "0a06c68f463a14bf5563b78d77d61ba4394024e148383c4308d6d3783eac2dc5",
        }),
        menu_order: Some(0),
        allows_light: false,
        upscale_session: true,
        trt_worker: true,
        direct_action: Some(KeyAction::FsAiModelRealEsrganX4Plus),
        auto_light: &[],
        auto_high_quality: &[ImageCategory::ThreeD, ImageCategory::RealLife],
        memory_mib: 922.0,
        processing_ms: 6817.0,
        footprint_conditions: IMAGE,
        #[cfg(not(feature = "portable"))]
        embedded_bytes: &[],
    },
    BuiltinModelDescriptor {
        kind: ModelKind::UpscaleRealEsrganAnime6B,
        purpose: ModelPurpose::Upscale,
        id: "realesrgan_anime6b",
        label: "イラスト・アニメ",
        source: "Xintao / Real-ESRGAN",
        license: "BSD-3-Clause",
        scale: 4,
        input_precision: ModelPrecision::Fp32,
        output_precision: ModelPrecision::Fp32,
        tiles: [192, 256, 192],
        location: ModelLocation::HqPack("realesrgan_x4plus_anime_6b.onnx"),
        download: Some(DownloadIdentity {
            bytes: 17_939_969,
            sha256: "407dcced349e1ca397b28b86d1c866344f4a5fa3b0ec15503500dae83233caf8",
        }),
        menu_order: Some(1),
        allows_light: false,
        upscale_session: true,
        trt_worker: true,
        direct_action: Some(KeyAction::FsAiModelRealEsrganAnime6B),
        auto_light: &[],
        auto_high_quality: &[ImageCategory::Illustration],
        memory_mib: 982.0,
        processing_ms: 3949.0,
        footprint_conditions: IMAGE,
        #[cfg(not(feature = "portable"))]
        embedded_bytes: &[],
    },
    BuiltinModelDescriptor {
        kind: ModelKind::UpscaleRealEsrGeneralV3,
        purpose: ModelPurpose::Upscale,
        id: "realesr_general_v3",
        label: "高速汎用",
        source: "Xintao / Real-ESRGAN",
        license: "BSD-3-Clause",
        scale: 4,
        input_precision: ModelPrecision::Fp32,
        output_precision: ModelPrecision::Fp32,
        tiles: [512, 512, 512],
        location: ModelLocation::Embedded("realesr_general_x4v3.onnx"),
        download: None,
        menu_order: Some(5),
        allows_light: true,
        upscale_session: true,
        trt_worker: true,
        direct_action: Some(KeyAction::FsAiModelRealEsrGeneralV3),
        auto_light: &[
            ImageCategory::Illustration,
            ImageCategory::ThreeD,
            ImageCategory::RealLife,
        ],
        auto_high_quality: &[],
        memory_mib: 353.0,
        processing_ms: 1053.0,
        footprint_conditions: IMAGE,
        #[cfg(not(feature = "portable"))]
        embedded_bytes: include_bytes!("../../vendor/models/realesr_general_x4v3.onnx"),
    },
    BuiltinModelDescriptor {
        kind: ModelKind::UpscaleRealCugan4x,
        purpose: ModelPurpose::Upscale,
        id: "realcugan_4x",
        label: "漫画 (トーン保持)",
        source: "bilibili / Real-CUGAN",
        license: "MIT",
        scale: 4,
        input_precision: ModelPrecision::Fp32,
        output_precision: ModelPrecision::Fp32,
        tiles: [192, 256, 192],
        location: ModelLocation::Embedded("realcugan_4x_conservative.onnx"),
        download: None,
        menu_order: Some(2),
        allows_light: true,
        upscale_session: true,
        trt_worker: true,
        direct_action: Some(KeyAction::FsAiModelRealCugan4x),
        auto_light: &[ImageCategory::Comic],
        auto_high_quality: &[ImageCategory::Comic],
        memory_mib: 588.0,
        processing_ms: 1406.0,
        footprint_conditions: IMAGE,
        #[cfg(not(feature = "portable"))]
        embedded_bytes: include_bytes!("../../vendor/models/realcugan_4x_conservative.onnx"),
    },
    BuiltinModelDescriptor {
        kind: ModelKind::UpscaleNmkdSiax4x,
        purpose: ModelPurpose::Upscale,
        id: "nmkd_siax_4x",
        label: "写真 (質感保持)",
        source: "Nmkd / 4x-NMKD-Siax-200k",
        license: "WTFPL",
        scale: 4,
        input_precision: ModelPrecision::Fp32,
        output_precision: ModelPrecision::Fp32,
        tiles: [192, 256, 192],
        location: ModelLocation::HqPack("4x_NMKD-Siax_200k.onnx"),
        download: Some(DownloadIdentity {
            bytes: 71_636_302,
            sha256: "0e090d7dba554acc00b2c8fdf0524b9b8acd52de5daada4aba7f5c4ec50dcd78",
        }),
        menu_order: Some(3),
        allows_light: false,
        upscale_session: true,
        trt_worker: true,
        direct_action: Some(KeyAction::FsAiModelNmkdSiax4x),
        auto_light: &[],
        auto_high_quality: &[],
        memory_mib: 1042.0,
        processing_ms: 11127.0,
        footprint_conditions: IMAGE,
        #[cfg(not(feature = "portable"))]
        embedded_bytes: &[],
    },
    BuiltinModelDescriptor {
        kind: ModelKind::UpscaleNomosUni2x,
        purpose: ModelPurpose::Upscale,
        id: "nomosuni_2x",
        label: "写真 (2 倍)",
        source: "Philip Hofmann (Phhofm) / 2xNomosUni_esrgan_multijpg",
        license: "CC-BY-4.0",
        scale: 2,
        input_precision: ModelPrecision::Fp32,
        output_precision: ModelPrecision::Fp32,
        tiles: [192, 256, 192],
        location: ModelLocation::HqPackExtra("2xNomosUni_esrgan_multijpg_fp32_opset17.onnx"),
        download: Some(DownloadIdentity {
            bytes: 67_026_730,
            sha256: "9333285920b7c37469decca91418115c4aa4e7d13390a3dd604235240df82a66",
        }),
        menu_order: Some(4),
        allows_light: false,
        upscale_session: true,
        trt_worker: true,
        direct_action: None,
        auto_light: &[],
        auto_high_quality: &[],
        // §10.1: peak 425 MiB; 1920×1080 estimate = x4plus 6817 ms × 3063/5946.
        memory_mib: 425.0,
        processing_ms: 3512.0,
        footprint_conditions: IMAGE,
        #[cfg(not(feature = "portable"))]
        embedded_bytes: &[],
    },
    BuiltinModelDescriptor {
        kind: ModelKind::DenoiseRealplksr,
        purpose: ModelPurpose::Denoise,
        id: "denoise_realplksr",
        label: "JPEG ノイズ除去 (等倍)",
        source: "Phhofm / 1xDeJPG_realplksr_otf",
        license: "CC-BY-4.0",
        scale: 1,
        input_precision: ModelPrecision::Fp32,
        output_precision: ModelPrecision::Fp32,
        tiles: [256, 256, 256],
        location: ModelLocation::HqPack("dejpg_realplksr_otf.onnx"),
        download: Some(DownloadIdentity {
            bytes: 29_620_809,
            sha256: "70832d4536202d7e83603debb7b3e47a798553f0b534e708a498a23939c905b2",
        }),
        menu_order: None,
        allows_light: false,
        upscale_session: false,
        trt_worker: true,
        direct_action: None,
        auto_light: &[],
        auto_high_quality: &[],
        memory_mib: 389.0,
        processing_ms: 6182.0,
        footprint_conditions: IMAGE,
        #[cfg(not(feature = "portable"))]
        embedded_bytes: &[],
    },
];

pub fn builtin(kind: ModelKind) -> Option<&'static BuiltinModelDescriptor> {
    BUILTIN_MODELS.iter().find(|entry| entry.kind == kind)
}

pub fn builtin_from_id(id: &str) -> Option<&'static BuiltinModelDescriptor> {
    BUILTIN_MODELS.iter().find(|entry| entry.id == id)
}

const fn ordinary_models() -> [ModelKind; 6] {
    let mut result = [ModelKind::UpscaleRealEsrganX4Plus; 6];
    let mut index = 0;
    while index < BUILTIN_MODELS.len() {
        if let Some(order) = BUILTIN_MODELS[index].menu_order {
            result[order] = BUILTIN_MODELS[index].kind;
        }
        index += 1;
    }
    result
}

pub const UPSCALE_MODELS: [ModelKind; 6] = ordinary_models();

const fn denoise_models() -> [ModelKind; 1] {
    let mut result = [ModelKind::DenoiseRealplksr; 1];
    let mut source = 0;
    let mut target = 0;
    while source < BUILTIN_MODELS.len() {
        if matches!(BUILTIN_MODELS[source].purpose, ModelPurpose::Denoise) {
            result[target] = BUILTIN_MODELS[source].kind;
            target += 1;
        }
        source += 1;
    }
    result
}

pub const DENOISE_MODELS: [ModelKind; 1] = denoise_models();

const fn worker_models() -> [ModelKind; 7] {
    let mut result = [ModelKind::UpscaleRealEsrganX4Plus; 7];
    let mut source = 0;
    let mut target = 0;
    while source < BUILTIN_MODELS.len() {
        if BUILTIN_MODELS[source].trt_worker {
            result[target] = BUILTIN_MODELS[source].kind;
            target += 1;
        }
        source += 1;
    }
    result
}

pub const TRT_WORKER_MODELS: [ModelKind; 7] = worker_models();

pub fn auto_model(mode: AiFeatureMode, category: ImageCategory) -> Option<ModelKind> {
    BUILTIN_MODELS
        .iter()
        .find(|entry| match mode {
            AiFeatureMode::Disabled => false,
            AiFeatureMode::Light => entry.auto_light.contains(&category),
            AiFeatureMode::HighQuality => entry.auto_high_quality.contains(&category),
        })
        .map(|entry| entry.kind)
}

/// Auto remains first, followed by the five released direct actions in menu order.
pub fn direct_actions() -> impl Iterator<Item = (KeyAction, Option<&'static str>, &'static str)> {
    std::iter::once((
        KeyAction::FsAiModelAuto,
        Some("auto"),
        "自動 (画像タイプ判別)",
    ))
    .chain(UPSCALE_MODELS.iter().filter_map(|&kind| {
        let entry = builtin(kind)?;
        Some((entry.direct_action?, Some(entry.id), entry.label))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomosuni_catalog_contract_and_automatic_exclusion() {
        let kind = ModelKind::UpscaleNomosUni2x;
        let entry = builtin(kind).unwrap();
        assert_eq!(kind.as_str(), "nomosuni_2x");
        assert_eq!(ModelKind::from_str(kind.as_str()), Some(kind));
        assert_eq!(kind.display_label(), entry.label);
        assert_eq!(kind.pipeline_scale().unwrap(), 2);
        assert_eq!(
            entry.location,
            ModelLocation::HqPackExtra("2xNomosUni_esrgan_multijpg_fp32_opset17.onnx")
        );
        let download = entry.download.unwrap();
        assert_eq!(download.bytes, 67_026_730);
        assert_eq!(
            download.sha256,
            "9333285920b7c37469decca91418115c4aa4e7d13390a3dd604235240df82a66"
        );
        assert_eq!(entry.input_precision, ModelPrecision::Fp32);
        assert_eq!(entry.output_precision, ModelPrecision::Fp32);
        assert_eq!(entry.tiles, [192, 256, 192]);
        assert_eq!(entry.menu_order, Some(4));
        assert_eq!((entry.memory_mib, entry.processing_ms), (425.0, 3512.0));
        assert!(!entry.allows_light);
        assert!(entry.upscale_session);
        assert!(entry.trt_worker);
        assert!(entry.direct_action.is_none());
        assert!(TRT_WORKER_MODELS.contains(&kind));
        for mode in [
            AiFeatureMode::Disabled,
            AiFeatureMode::Light,
            AiFeatureMode::HighQuality,
        ] {
            for category in [
                ImageCategory::RealLife,
                ImageCategory::Illustration,
                ImageCategory::Comic,
                ImageCategory::ThreeD,
            ] {
                assert_ne!(auto_model(mode, category), Some(kind));
            }
        }
    }

    #[test]
    fn released_catalog_properties_are_literal_regression_expectations() {
        let expected = [
            (
                ModelKind::UpscaleRealEsrganX4Plus,
                "realesrgan_x4plus",
                "写真・CG (ノイズ除去強)",
                "realesrgan_x4plus.onnx",
                4,
                [192, 256, 192],
                Some(0),
                false,
                true,
                true,
                Some(KeyAction::FsAiModelRealEsrganX4Plus),
                922.0,
                6817.0,
            ),
            (
                ModelKind::UpscaleRealEsrganAnime6B,
                "realesrgan_anime6b",
                "イラスト・アニメ",
                "realesrgan_x4plus_anime_6b.onnx",
                4,
                [192, 256, 192],
                Some(1),
                false,
                true,
                true,
                Some(KeyAction::FsAiModelRealEsrganAnime6B),
                982.0,
                3949.0,
            ),
            (
                ModelKind::UpscaleRealEsrGeneralV3,
                "realesr_general_v3",
                "高速汎用",
                "realesr_general_x4v3.onnx",
                4,
                [512, 512, 512],
                Some(5),
                true,
                true,
                true,
                Some(KeyAction::FsAiModelRealEsrGeneralV3),
                353.0,
                1053.0,
            ),
            (
                ModelKind::UpscaleRealCugan4x,
                "realcugan_4x",
                "漫画 (トーン保持)",
                "realcugan_4x_conservative.onnx",
                4,
                [192, 256, 192],
                Some(2),
                true,
                true,
                true,
                Some(KeyAction::FsAiModelRealCugan4x),
                588.0,
                1406.0,
            ),
            (
                ModelKind::UpscaleNmkdSiax4x,
                "nmkd_siax_4x",
                "写真 (質感保持)",
                "4x_NMKD-Siax_200k.onnx",
                4,
                [192, 256, 192],
                Some(3),
                false,
                true,
                true,
                Some(KeyAction::FsAiModelNmkdSiax4x),
                1042.0,
                11127.0,
            ),
            (
                ModelKind::DenoiseRealplksr,
                "denoise_realplksr",
                "JPEG ノイズ除去 (等倍)",
                "dejpg_realplksr_otf.onnx",
                1,
                [256, 256, 256],
                None,
                false,
                false,
                true,
                None,
                389.0,
                6182.0,
            ),
        ];
        assert_eq!(BUILTIN_MODELS.len(), expected.len() + 1);
        for (
            kind,
            id,
            label,
            filename,
            scale,
            tiles,
            order,
            light,
            session,
            trt,
            action,
            memory,
            ms,
        ) in expected
        {
            let entry = builtin(kind).unwrap();
            assert_eq!(entry.id, id);
            assert_eq!(entry.label, label);
            assert_eq!(
                entry.location,
                if light {
                    ModelLocation::Embedded(filename)
                } else {
                    ModelLocation::HqPack(filename)
                }
            );
            assert_eq!(entry.scale, scale);
            assert_eq!(entry.input_precision, ModelPrecision::Fp32);
            assert_eq!(entry.output_precision, ModelPrecision::Fp32);
            assert_eq!(entry.tiles, tiles);
            for (backend, expected_tile) in
                [AiBackend::DirectMl, AiBackend::TensorRt, AiBackend::Cpu]
                    .into_iter()
                    .zip(tiles)
            {
                assert_eq!(entry.tile_size(backend), expected_tile);
                assert_eq!(
                    super::super::upscale::model_tile_size(kind, backend),
                    expected_tile
                );
            }
            assert_eq!(entry.menu_order, order);
            assert_eq!(
                entry.purpose,
                if order.is_some() {
                    ModelPurpose::Upscale
                } else {
                    ModelPurpose::Denoise
                }
            );
            assert_eq!(entry.allows_light, light);
            assert_eq!(entry.upscale_session, session);
            assert_eq!(entry.trt_worker, trt);
            assert_eq!(
                super::super::trt_worker_lifecycle::model_uses_trt_worker(kind),
                trt
            );
            assert_eq!(entry.direct_action, action);
            assert_eq!((entry.memory_mib, entry.processing_ms), (memory, ms));
            assert_eq!(kind.as_str(), id);
            assert_eq!(kind.display_label(), label);
            assert_eq!(ModelKind::from_str(id), Some(kind));
            assert_eq!(kind.pipeline_scale().unwrap(), scale);
            assert!(!entry.allows_upscale(AiFeatureMode::Disabled));
            assert_eq!(entry.allows_upscale(AiFeatureMode::Light), light);
            assert_eq!(
                entry.allows_upscale(AiFeatureMode::HighQuality),
                order.is_some()
            );
            assert!(!entry.source.is_empty());
            assert!(!entry.license.is_empty());
            let footprint = super::super::model_footprint::lookup(kind);
            assert_eq!(footprint.gpu_memory_mib.unwrap().min, memory);
            match footprint.processing.unwrap() {
                super::super::model_footprint::ProcessingTime::PerImageMs(range) => {
                    assert_eq!(range.min, ms)
                }
                other => panic!("unexpected processing estimate: {other:?}"),
            }
        }
    }

    #[test]
    fn released_menu_worker_and_direct_action_orders_are_preserved() {
        use ModelKind::*;
        assert_eq!(
            UPSCALE_MODELS,
            [
                UpscaleRealEsrganX4Plus,
                UpscaleRealEsrganAnime6B,
                UpscaleRealCugan4x,
                UpscaleNmkdSiax4x,
                UpscaleNomosUni2x,
                UpscaleRealEsrGeneralV3
            ]
        );
        assert_eq!(DENOISE_MODELS, [DenoiseRealplksr]);
        assert_eq!(ModelKind::denoise_models(), &[DenoiseRealplksr]);
        assert_eq!(
            TRT_WORKER_MODELS,
            [
                UpscaleRealEsrganX4Plus,
                UpscaleRealEsrganAnime6B,
                UpscaleRealEsrGeneralV3,
                UpscaleRealCugan4x,
                UpscaleNmkdSiax4x,
                UpscaleNomosUni2x,
                DenoiseRealplksr
            ]
        );
        assert_eq!(
            direct_actions()
                .map(|(action, _, _)| action)
                .collect::<Vec<_>>(),
            vec![
                KeyAction::FsAiModelAuto,
                KeyAction::FsAiModelRealEsrganX4Plus,
                KeyAction::FsAiModelRealEsrganAnime6B,
                KeyAction::FsAiModelRealCugan4x,
                KeyAction::FsAiModelNmkdSiax4x,
                KeyAction::FsAiModelRealEsrGeneralV3
            ]
        );
    }

    #[test]
    fn released_auto_mapping_in_each_mode_is_preserved() {
        use ImageCategory::*;
        use ModelKind::*;
        for (category, light, high) in [
            (
                Illustration,
                UpscaleRealEsrGeneralV3,
                UpscaleRealEsrganAnime6B,
            ),
            (Comic, UpscaleRealCugan4x, UpscaleRealCugan4x),
            (ThreeD, UpscaleRealEsrGeneralV3, UpscaleRealEsrganX4Plus),
            (RealLife, UpscaleRealEsrGeneralV3, UpscaleRealEsrganX4Plus),
        ] {
            assert_eq!(auto_model(AiFeatureMode::Disabled, category), None);
            assert_eq!(auto_model(AiFeatureMode::Light, category), Some(light));
            assert_eq!(auto_model(AiFeatureMode::HighQuality, category), Some(high));
            assert_eq!(category.preferred_upscale_model(), high);
        }
    }

    #[test]
    fn user_diagnostic_contains_no_identity_and_footprint_is_unmeasured() {
        use crate::previous_run_diagnostics::checkpoint::DiagnosticModel;
        let first = DiagnosticModel::from(UpscaleModelRef::User(UserModelId([1; 16])));
        let second = DiagnosticModel::from(UpscaleModelRef::User(UserModelId([2; 16])));
        assert_eq!(first, DiagnosticModel::UserUpscale);
        assert_eq!(first, second);
        assert_eq!(serde_json::to_string(&first).unwrap(), "\"UserUpscale\"");
        let footprint = super::super::model_footprint::lookup_key(
            super::super::model_footprint::FootprintKey::UserUpscale,
        );
        assert!(footprint.gpu_memory_mib.is_none());
        assert!(footprint.processing.is_none());
    }
}
