//! AI モデルのパス管理。
//!
//! 同梱モデルだけを初回起動時に models/ へ展開する。
//! 高画質の追加モデルは hq_model_addon の組単位の解決を使い、旧原本は変更しない。

use std::path::PathBuf;
use std::sync::OnceLock;

use super::ModelKind;

#[cfg(test)]
#[path = "embedded_model_pins.rs"]
mod pins;

#[cfg(not(feature = "portable"))]
fn extraction_span(stage: miv_startup::Stage) -> miv_startup::Span {
    miv_startup::span(miv_startup::Lane::Core, stage).watched_optional(miv_startup::watch_handle(
        miv_startup::WatchSlot::CoreStartup,
    ))
}

/// 同梱物の識別子。検出器は TensorRT 等の固定 ModelKind 表に加えない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EmbeddedAsset {
    Model(ModelKind),
    FaceDetectorYuNet,
}

/// 埋め込みモデルの定義。
#[derive(Clone, Copy)]
struct EmbeddedModel {
    asset: EmbeddedAsset,
    filename: &'static str,
    // portable ビルドでは埋め込まず、exe 隣の `models/` から loose 読みするため bytes を持たない。
    #[cfg(not(feature = "portable"))]
    bytes: &'static [u8],
}

/// exe に埋め込まれた全モデル。
static EMBEDDED_MODELS: &[EmbeddedModel] = &[
    EmbeddedModel {
        asset: EmbeddedAsset::Model(ModelKind::InpaintMiGan),
        filename: "migan.onnx",
        #[cfg(not(feature = "portable"))]
        bytes: include_bytes!("../../vendor/models/migan.onnx"),
    },
    EmbeddedModel {
        asset: EmbeddedAsset::FaceDetectorYuNet,
        filename: "face_detection_yunet_2026may.onnx",
        #[cfg(not(feature = "portable"))]
        bytes: include_bytes!("../../vendor/models/face_detection_yunet_2026may.onnx"),
    },
    // 被写体マット (ModelKind::SubjectMatte = BiRefNet) は本体に埋め込まず、
    // 編集用追加パック (editing_addon) からダウンロードして供給する。
    // u2netp.onnx の埋め込みは v1.1.0 開発中に廃止 (spec §9: pack 導入時のみ有効化)。
];

fn embedded_models() -> impl Iterator<Item = EmbeddedModel> {
    super::model_catalog::BUILTIN_MODELS
        .iter()
        .filter_map(|entry| {
            let super::model_catalog::ModelLocation::Embedded(filename) = entry.location else {
                return None;
            };
            Some(EmbeddedModel {
                asset: EmbeddedAsset::Model(entry.kind),
                filename,
                #[cfg(not(feature = "portable"))]
                bytes: entry.embedded_bytes,
            })
        })
        .chain(EMBEDDED_MODELS.iter().copied())
}

/// 展開済みモデルディレクトリのキャッシュ。
static MODELS_DIR: OnceLock<PathBuf> = OnceLock::new();

/// 同梱の 4 モデルだけを `%APPDATA%\mimageviewer\models\` に展開する。
/// サイズが一致すれば展開をスキップする（PDFium DLL と同じパターン）。
///
/// portable ビルドではモデルを埋め込まず exe 隣の `models/` に loose 同梱するため、
/// body 全体が `#[cfg(not(feature = "portable"))]` で消え no-op になる (呼び出し側 main.rs は
/// 無条件に呼ぶので関数自体は両ビルドで存在させる)。
pub fn ensure_models_extracted() {
    ensure_models_extracted_at(&models_dir());
}

fn ensure_models_extracted_at(dir: &std::path::Path) {
    #[cfg(feature = "portable")]
    let _ = dir;
    #[cfg(not(feature = "portable"))]
    {
        let mkdir = extraction_span(miv_startup::Stage::AssetWrite).detail(crate::safe_format!(
            "models-directory path={}",
            dir.display()
        ));
        let mkdir_result = std::fs::create_dir_all(&dir);
        mkdir.finish(if mkdir_result.is_ok() {
            miv_startup::Outcome::Ok
        } else {
            miv_startup::Outcome::Error
        });
        if let Err(e) = mkdir_result {
            crate::logger::log(format!("[AI] Failed to create models dir: {e}"));
            return;
        }

        for model in embedded_models() {
            let path = dir.join(model.filename);
            let model_span =
                extraction_span(miv_startup::Stage::AiModel).detail(crate::safe_format!(
                    "model={} bytes={} path={}",
                    model.filename,
                    model.bytes.len(),
                    path.display()
                ));
            // 防御: 埋め込みバイト列が空 (vendor/models/ が未セットアップの worktree でビルドされた場合)
            // は既存の実体ファイルを 0 バイトで上書きしないようにスキップする
            if model.bytes.is_empty() {
                model_span.finish(miv_startup::Outcome::Skipped);
                continue;
            }
            let verify =
                extraction_span(miv_startup::Stage::AssetVerify).detail(crate::safe_format!(
                    "model={} size-compare bytes={} path={}",
                    model.filename,
                    model.bytes.len(),
                    path.display()
                ));
            let metadata = std::fs::metadata(&path);
            let needs_extract = match &metadata {
                Ok(meta) => meta.len() != model.bytes.len() as u64,
                Err(_) => true,
            };
            verify.finish(match &metadata {
                Ok(_) => miv_startup::Outcome::Ok,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    miv_startup::Outcome::Skipped
                }
                Err(_) => miv_startup::Outcome::Error,
            });
            let mut outcome = miv_startup::Outcome::Skipped;
            if needs_extract {
                let write =
                    extraction_span(miv_startup::Stage::AssetWrite).detail(crate::safe_format!(
                        "model={} bytes={} path={}",
                        model.filename,
                        model.bytes.len(),
                        path.display()
                    ));
                let result = std::fs::write(&path, model.bytes);
                outcome = if result.is_ok() {
                    miv_startup::Outcome::Ok
                } else {
                    miv_startup::Outcome::Error
                };
                write.finish(outcome);
                match result {
                    Ok(()) => {
                        crate::logger::log(format!(
                            "[AI] Model extracted: {} ({} bytes)",
                            model.filename,
                            model.bytes.len(),
                        ));
                    }
                    Err(e) => {
                        crate::logger::log(format!(
                            "[AI] Failed to extract {}: {e}",
                            model.filename,
                        ));
                    }
                }
            }
            model_span
                .detail(if needs_extract {
                    crate::safe_format!("extraction-attempted")
                } else {
                    crate::safe_format!("reused-size-match")
                })
                .finish(outcome);
        }
    }
}

/// モデルディレクトリを返す。
/// 通常: `<data_dir>/models` (= 展開先)。portable: `<exe_dir>/models` (= loose 同梱先)。
pub(crate) fn models_dir() -> PathBuf {
    MODELS_DIR
        .get_or_init(|| {
            #[cfg(feature = "portable")]
            {
                crate::native_assets::bundled_root().join("models")
            }
            #[cfg(not(feature = "portable"))]
            {
                crate::data_dir::get().join("models")
            }
        })
        .clone()
}

/// モデル管理マネージャ。
pub struct ModelManager {
    models_dir: PathBuf,
    hq_root: PathBuf,
}

impl ModelManager {
    /// 新しい ModelManager を作成する。
    pub fn new() -> Self {
        ModelManager {
            models_dir: models_dir(),
            hq_root: crate::hq_model_addon::addon_root(),
        }
    }

    /// Isolated model paths for fake-worker tests; never uses the process data_dir.
    #[cfg(test)]
    pub(crate) fn at_for_test(models_dir: PathBuf) -> Self {
        let hq_root = models_dir.join("isolated-test-hq-addon");
        Self {
            models_dir,
            hq_root,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_hq_root_for_test(models_dir: PathBuf, hq_root: PathBuf) -> Self {
        Self {
            models_dir,
            hq_root,
        }
    }

    /// Standalone development CLI only, after it has resolved an explicit data_dir.
    /// GUI-launched TRT children must continue to use metadata-only model_path.
    pub fn prepare_cli_models(&self) -> Result<(), String> {
        match crate::hq_model_addon::prepare_startup(&self.hq_root, &self.models_dir) {
            crate::hq_model_addon::StartupCheck::Incomplete(message) => Err(message),
            crate::hq_model_addon::StartupCheck::Available(_)
            | crate::hq_model_addon::StartupCheck::Missing => Ok(()),
        }
    }

    /// モデルファイルのパスを返す。
    /// 深度は追加アドオンを worker 側で検証する。未導入・不正なら None。
    /// 高画質は毎回メタデータで組を解決し、その他は同梱モデルを参照する。
    /// ファイル I/O があるため UI から呼ばないこと。
    pub fn model_path(&self, kind: ModelKind) -> Option<PathBuf> {
        if kind == ModelKind::DepthDa3MonoLarge {
            return crate::depth_addon::model_path();
        }
        if let Some(entry) = super::model_catalog::builtin(kind) {
            match entry.location {
                super::model_catalog::ModelLocation::HqPack(name) => {
                    return crate::hq_model_addon::resolve(&self.hq_root, &self.models_dir)
                        .map(|models| models.root.join(name));
                }
                super::model_catalog::ModelLocation::HqPackExtra(name) => {
                    return crate::hq_model_addon::resolve(&self.hq_root, &self.models_dir)
                        .filter(|models| models.source == crate::hq_model_addon::Source::Downloaded)
                        .map(|models| models.root.join(name));
                }
                _ => {}
            }
        }
        let filename = Self::model_filename(kind)?;
        let path = self.models_dir.join(filename);
        if path.exists() { Some(path) } else { None }
    }

    /// CLI admission before creating a runtime. Does not hash or write records.
    pub fn require_model_path(&self, kind: ModelKind) -> Result<PathBuf, String> {
        self.model_path(kind).ok_or_else(|| {
            match super::model_catalog::builtin(kind).map(|entry| entry.location) {
                Some(
                    super::model_catalog::ModelLocation::HqPack(_)
                    | super::model_catalog::ModelLocation::HqPackExtra(_),
                ) => crate::hq_model_addon::MISSING_GUIDANCE.to_owned(),
                _ => format!("model file not found for {kind:?}"),
            }
        })
    }

    /// 同梱 YuNet のパス。通常版は展開先、portable 版は exe 隣の models。
    /// ファイルの存在を確認するため worker から呼ぶこと。
    pub fn face_detector_yunet_path(&self) -> Option<PathBuf> {
        let filename = Self::asset_filename(EmbeddedAsset::FaceDetectorYuNet)?;
        let path = self.models_dir.join(filename);
        if path.exists() { Some(path) } else { None }
    }

    /// ModelKind に対応するファイル名を返す。
    fn model_filename(kind: ModelKind) -> Option<&'static str> {
        Self::asset_filename(EmbeddedAsset::Model(kind))
    }

    fn asset_filename(asset: EmbeddedAsset) -> Option<&'static str> {
        embedded_models()
            .find(|m| m.asset == asset)
            .map(|m| m.filename)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_1210_embedded_models_match_the_pins() {
        use sha2::{Digest, Sha256};
        let models: Vec<_> = embedded_models().collect();
        assert_eq!(models.len(), pins::EMBEDDED_MODEL_PINS.len());
        for model in &models {
            assert_eq!(
                pins::EMBEDDED_MODEL_PINS
                    .iter()
                    .filter(|pin| pin.filename == model.filename)
                    .count(),
                1,
                "pin count for {}",
                model.filename
            );
        }
        for pin in pins::EMBEDDED_MODEL_PINS {
            assert_eq!(
                models
                    .iter()
                    .filter(|model| model.filename == pin.filename)
                    .count(),
                1,
                "embedded model count for {}",
                pin.filename
            );
            #[cfg(not(feature = "portable"))]
            let bytes = models
                .iter()
                .find(|model| model.filename == pin.filename)
                .unwrap()
                .bytes;
            #[cfg(feature = "portable")]
            let bytes = std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("vendor/models")
                    .join(pin.filename),
            )
            .unwrap();
            assert_eq!(bytes.len() as u64, pin.bytes, "{} size", pin.filename);
            assert_eq!(
                format!("{:x}", Sha256::digest(&bytes)),
                pin.sha256,
                "{} SHA-256",
                pin.filename
            );
        }
    }

    #[test]
    fn embedded_asset_yunet_path_and_existing_model_paths() {
        let temp = tempfile::tempdir().unwrap();
        // The manager receives the resolved normal/portable models directory.
        let manager = ModelManager::at_for_test(temp.path().join("models"));
        std::fs::create_dir_all(&manager.models_dir).unwrap();
        assert!(manager.face_detector_yunet_path().is_none());
        let face = manager.models_dir.join("face_detection_yunet_2026may.onnx");
        std::fs::write(&face, b"fixture").unwrap();
        assert_eq!(manager.face_detector_yunet_path(), Some(face));
        for (kind, name) in [
            (
                ModelKind::UpscaleRealEsrGeneralV3,
                "realesr_general_x4v3.onnx",
            ),
            (
                ModelKind::UpscaleRealCugan4x,
                "realcugan_4x_conservative.onnx",
            ),
            (ModelKind::InpaintMiGan, "migan.onnx"),
        ] {
            let path = manager.models_dir.join(name);
            std::fs::write(&path, b"fixture").unwrap();
            assert_eq!(manager.model_path(kind), Some(path));
        }
        assert_eq!(ModelManager::model_filename(ModelKind::SubjectMatte), None);
        // MangaJaNai resolves exclusively from an admitted addon snapshot or an
        // explicit bench path. The generic manager never scans its addon root.
        for entry in crate::mangajanai_addon::MODELS {
            assert_eq!(ModelManager::model_filename(entry.kind), None);
            assert_eq!(manager.model_path(entry.kind), None);
        }
    }

    #[test]
    fn extraction_preserves_existing_hq_files_without_moving_or_writing() {
        let temp = tempfile::tempdir().unwrap();
        let before: Vec<_> = crate::hq_model_addon::models()
            .map(|model| {
                let path = temp.path().join(model.name);
                // Deliberately unlike the distributed bytes: size repair must not touch these.
                std::fs::write(&path, b"legacy user copy").unwrap();
                let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
                (path, modified)
            })
            .collect();
        ensure_models_extracted_at(temp.path());
        for (path, modified) in before {
            assert_eq!(std::fs::read(&path).unwrap(), b"legacy user copy");
            assert_eq!(
                std::fs::metadata(&path).unwrap().modified().unwrap(),
                modified
            );
        }
        assert_eq!(embedded_models().count(), 4);
        assert!(!embedded_models().any(|entry| {
            crate::hq_model_addon::models().any(|model| model.name == entry.filename)
        }));
    }
}
