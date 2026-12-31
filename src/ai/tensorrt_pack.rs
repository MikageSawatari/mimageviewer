//! TensorRT 高速化パックの管理。
//!
//! TensorRT EP に必要な NVIDIA ランタイム DLL 群 (CUDA Runtime / cuDNN /
//! TensorRT / Microsoft.ML.OnnxRuntime.Gpu) と事前作成エンジンは取得量が約2.36 GBあり、本体 exe に
//! 埋め込めない。ユーザーが設定で TensorRT を有効化したときに別途
//! GitHub Releases からダウンロードして `%APPDATA%/mimageviewer/tensorrt/` に
//! 展開する。
//!
//! パックの互換版の判定と、宣言・固定名のファイルから使える標準モデルを計算する。
//! UIの標準モデルの対応案内は、lifecycleが背景で計算した結果を読む。
//!
//! 互換性のため、本モジュールで使う定数 (DLL 名一覧、sentinel ファイル名、
//! ディレクトリ構造) はワーカープロセス側と
//! ランタイム側 (`runtime.rs`) の両方から参照する。

use std::fs;
use std::path::{Path, PathBuf};

/// 対応 pack バージョン。pack 内 INSTALL_OK の version と一致する必要がある。
/// CUDA / cuDNN / TensorRT / ort のいずれかが更新されたら bump する。
///
/// - v1 (Apr 28): 取り下げ済 (DLL trim 過剰で CPU fallback、worker crash 多発)
/// - v2 (Apr 29): trim test を `session_run min < 200ms` 判定に強化、4 個 DLL を REQUIRED へ
/// - v3: DLL の互換版。初期配布は5種のエンジン。
///   trt-pack-v3-r2 はDLLを変えず標準7種を収録し、engine_set: 2 で区別する。
///   旧パックでも従来5種は使える。経路はBuiltinEngineSetの宣言とファイルで決める。
#[allow(dead_code)]
pub const EXPECTED_TRT_PACK_VERSION: u32 = 3;

/// pack 展開先ルートディレクトリ。
/// `%APPDATA%/mimageviewer/tensorrt/`
pub fn pack_dir() -> PathBuf {
    crate::data_dir::get().join("tensorrt")
}

/// TensorRT エンジンキャッシュのルートディレクトリ。
/// `%APPDATA%/mimageviewer/tensorrt-engines/`
///
/// モデルごとにサブディレクトリを作って、TRT EP の engine cache path に渡す。
#[allow(dead_code)]
pub fn engine_cache_dir() -> PathBuf {
    crate::data_dir::get().join("tensorrt-engines")
}

// Keep this list in sync with scripts/upload-trt-pack.ps1 (except manifest.json,
// which the installer reads in memory). Keep previously distributed names in this list.
pub(super) const PACK_ASSETS: &[&str] = &[
    "NOTICE-NVIDIA.txt",
    "LICENSE-onnxruntime.txt",
    "NOTICE-models.txt",
    "LICENSE-models.txt",
    "cudart64_12.dll",
    "cublas64_12.dll",
    "cublasLt64_12.dll",
    "cufft64_11.dll",
    "cudnn64_9.dll",
    "cudnn_graph64_9.dll",
    "cudnn_ops64_9.dll",
    "nvJitLink_120_0.dll",
    "nvrtc64_120_0.dll",
    "nvrtc-builtins64_129.dll",
    "nvinfer_10.dll",
    "nvinfer_plugin_10.dll",
    "nvonnxparser_10.dll",
    "onnxruntime.dll",
    "onnxruntime_providers_shared.dll",
    "onnxruntime_providers_cuda.dll",
    "onnxruntime_providers_tensorrt.dll",
    "engines-ampere_plus.zip",
];
fn owned_asset_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    PACK_ASSETS.iter().any(|asset| {
        let asset = asset.to_ascii_lowercase();
        if name == asset {
            return true;
        }
        let Some(suffix) = name
            .strip_prefix(&asset)
            .and_then(|rest| rest.strip_prefix('.'))
        else {
            return false;
        };
        suffix == "partial"
            || suffix.strip_suffix(".partial").is_some_and(|hash| {
                hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    })
}

fn is_owned_file_name(name: &str) -> bool {
    is_sentinel_name(name) || owned_asset_name(name)
}

fn is_sentinel_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("INSTALL_OK") || name.eq_ignore_ascii_case("INSTALL_OK.tmp")
}

/// Size of the files eligible for pack removal, excluding folders and links.
pub(crate) fn owned_pack_size_bytes(root: &Path) -> u64 {
    let Ok(directory) = root.canonicalize() else {
        return 0;
    };
    let Ok(entries) = fs::read_dir(&directory) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            if !name.to_str().is_some_and(is_owned_file_name) {
                return None;
            }
            let path = entry.path();
            if crate::addon::reject_pack_links("TensorRT", &directory, &path).is_err() {
                return None;
            }
            let metadata = fs::symlink_metadata(path).ok()?;
            metadata.is_file().then_some(metadata.len())
        })
        .fold(0_u64, u64::saturating_add)
}

/// Remove distributed components only. The root itself may be a user-managed junction.
pub(crate) fn remove_pack_files(root: &Path) -> Result<(), String> {
    let directory = match root.canonicalize() {
        Ok(directory) => directory,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Resolve TensorRT pack root: {e}")),
    };
    let root_is_link = crate::addon::reject_pack_links("TensorRT", root, root).is_err();
    let mut sentinels = Vec::new();
    let mut assets = Vec::new();
    for entry in fs::read_dir(&directory).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        if let Some(text) = name.to_str() {
            if is_owned_file_name(text) {
                if is_sentinel_name(text) {
                    sentinels.push(PathBuf::from(name));
                } else {
                    assets.push(PathBuf::from(name));
                }
            }
        }
    }
    sentinels.sort_by_key(|name| !name.to_string_lossy().eq_ignore_ascii_case("INSTALL_OK"));
    sentinels.extend(assets);
    crate::owned_files::remove_listed("TensorRT", &directory, &sentinels, &[])?;
    if !root_is_link {
        crate::owned_files::remove_empty_root("TensorRT", &directory);
    }
    Ok(())
}

#[cfg(test)]
mod removal_tests {
    use super::*;

    #[test]
    fn distribution_assets_match_upload_script() {
        let script = include_str!("../../scripts/upload-trt-pack.ps1");
        let assets = script
            .split_once("$Assets = @(")
            .unwrap()
            .1
            .split_once(')')
            .unwrap()
            .0;
        let mut names: Vec<_> = assets
            .lines()
            .map(str::trim)
            .map(|line| line.trim_end_matches(',').trim_matches('\''))
            .filter(|name| !name.is_empty() && *name != "manifest.json")
            .collect();
        names.sort_unstable();
        let mut listed = PACK_ASSETS.to_vec();
        listed.sort_unstable();
        assert_eq!(names, listed);
    }

    fn check_removal(root: &Path) {
        let user_files = [
            "memo.txt",
            "my.dll",
            "photo.partial",
            "onnxruntime.dll.txt",
            "onnxruntime.dll.zz.partial",
            "manifest.json",
            "curand64_10.dll",
            "curand64_10.dll.partial",
        ];
        let expected: std::collections::BTreeMap<_, _> = user_files
            .into_iter()
            .map(|name| {
                let bytes = format!("user:{name}").into_bytes();
                fs::write(root.join(name), &bytes).unwrap();
                (name.to_owned(), bytes)
            })
            .collect();
        for name in PACK_ASSETS
            .iter()
            .copied()
            .chain(["INSTALL_OK", "INSTALL_OK.tmp"])
        {
            fs::write(root.join(name), b"owned").unwrap();
            if !name.starts_with("INSTALL_OK") {
                fs::write(root.join(format!("{name}.partial")), b"owned").unwrap();
                fs::write(
                    root.join(format!("{name}.0123456789abcdef.partial")),
                    b"owned",
                )
                .unwrap();
            }
        }
        assert_eq!(
            owned_pack_size_bytes(root),
            ((PACK_ASSETS.len() * 3 + 2) * b"owned".len()) as u64
        );
        remove_pack_files(root).unwrap();
        let remaining: std::collections::BTreeMap<_, _> = fs::read_dir(root)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (
                    entry.file_name().into_string().unwrap(),
                    fs::read(entry.path()).unwrap(),
                )
            })
            .collect();
        assert_eq!(remaining, expected);
        assert_eq!(owned_pack_size_bytes(root), 0);
        assert_eq!(pack_status_at(root), PackStatus::Missing);
    }

    #[test]
    fn deletes_only_distributed_assets() {
        let temp = tempfile::tempdir().unwrap();
        check_removal(temp.path());
        remove_pack_files(&temp.path().join("missing")).unwrap();
    }

    #[test]
    fn capacity_ignores_a_directory_with_an_owned_name() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("onnxruntime.dll")).unwrap();
        fs::write(root.join("onnxruntime.dll/memo.txt"), b"user").unwrap();
        fs::write(root.join("INSTALL_OK"), b"owned").unwrap();
        assert_eq!(owned_pack_size_bytes(root), b"owned".len() as u64);
        remove_pack_files(root).unwrap();
        assert_eq!(
            fs::read(root.join("onnxruntime.dll/memo.txt")).unwrap(),
            b"user"
        );
        assert!(!root.join("INSTALL_OK").exists());
    }

    #[cfg(windows)]
    #[test]
    fn removes_assets_through_root_junction() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("link");
        let target = temp.path().join("target");
        fs::create_dir(&target).unwrap();
        let _junction = crate::addon::TestJunction::new(&root, &target);
        check_removal(&root);
        use std::os::windows::fs::MetadataExt;
        assert_ne!(
            fs::symlink_metadata(&root).unwrap().file_attributes() & 0x400,
            0
        );
        assert!(target.join("memo.txt").is_file());
    }
}

/// pack インストール完了 sentinel ファイル。展開完了時に最後に書き込まれる。
/// 中身は JSON で `{"version": N, "trt_version": "10.x", ...}` を保持。
#[allow(dead_code)]
pub fn install_sentinel_path() -> PathBuf {
    pack_dir().join("INSTALL_OK")
}

/// pack 内の onnxruntime.dll (Microsoft.ML.OnnxRuntime.Gpu 版) のパス。
/// `ort::init_from()` の引数になる。
pub fn pack_ort_dll_path() -> PathBuf {
    pack_dir().join("onnxruntime.dll")
}

/// TensorRT pack のインストール状態 (T46 / Codex R-AI-001、2026-05-16)。
///
/// `is_pack_installed()` の bool では区別できなかった「version mismatch」「JSON 壊れ」
/// を UI / runtime 側で分岐できるよう細分化する。`Stale` の場合は再 install を促す
/// バナーを出す、`Corrupt` の場合は手動削除を案内する、等の使い分けが可能になる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackStatus {
    /// sentinel・DLL 揃いかつ INSTALL_OK の version が EXPECTED_TRT_PACK_VERSION と一致。
    Valid,
    /// sentinel か必須 DLL が無い。
    Missing,
    /// version mismatch (INSTALL_OK の version != EXPECTED_TRT_PACK_VERSION)。
    /// pack v(N) を入れて mIV を更新した場合に発生。再 install で復旧。
    Stale(u32),
    /// INSTALL_OK JSON のパース失敗、または必須フィールド欠落。
    Corrupt(String),
}

/// pack の現状を返す (T46)。`is_pack_installed()` はこの結果を bool 化したラッパー。
pub fn pack_status() -> PackStatus {
    pack_status_at(&pack_dir())
}

pub(crate) fn pack_status_at(directory: &std::path::Path) -> PackStatus {
    let sentinel = directory.join("INSTALL_OK");
    let ort_dll = directory.join("onnxruntime.dll");
    if !sentinel.exists() || !ort_dll.exists() {
        return PackStatus::Missing;
    }
    let raw = match std::fs::read_to_string(&sentinel) {
        Ok(s) => s,
        Err(e) => return PackStatus::Corrupt(format!("INSTALL_OK read failed: {e}")),
    };
    let value: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => return PackStatus::Corrupt(format!("INSTALL_OK JSON parse failed: {e}")),
    };
    let version = match value.get("version").and_then(|v| v.as_u64()) {
        Some(v) => v as u32,
        None => return PackStatus::Corrupt("INSTALL_OK missing 'version' field".to_owned()),
    };
    if version != EXPECTED_TRT_PACK_VERSION {
        return PackStatus::Stale(version);
    }
    PackStatus::Valid
}

/// TensorRT pack がインストール済みかを判定する。
///
/// T46: 旧 phase 1 (sentinel + DLL 存在のみ) では pack v(N) を入れた状態で
/// mIV を更新したときに stale pack をロードしようとして「spawn failed」になっていた。
/// 現実装は `pack_status() == Valid` をチェックする。
pub fn is_pack_installed() -> bool {
    matches!(pack_status(), PackStatus::Valid)
}

/// Declared set and usable kinds. Compute only on background/request threads,
/// with no lifecycle locks held. UI consumers read the lifecycle snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuiltinEngineSet {
    pub engine_set: Option<u32>,
    pub usable_kinds: Vec<super::ModelKind>,
}

impl BuiltinEngineSet {
    pub fn contains(&self, kind: super::ModelKind) -> bool {
        self.usable_kinds.contains(&kind)
    }

    pub fn compute() -> Self {
        Self::compute_at(
            &pack_status(),
            &install_sentinel_path(),
            &engine_cache_dir(),
        )
    }

    pub(crate) fn compute_at(
        status: &PackStatus,
        sentinel: &std::path::Path,
        root: &std::path::Path,
    ) -> Self {
        if *status != PackStatus::Valid {
            crate::logger::log(format!(
                "[AI] TRT pack unavailable ({status:?}); using DirectML"
            ));
            return Self::default();
        }
        let value = match std::fs::read(sentinel)
            .map_err(|error| error.to_string())
            .and_then(|raw| {
                serde_json::from_slice::<serde_json::Value>(&raw).map_err(|error| error.to_string())
            }) {
            Ok(value) => value,
            Err(error) => {
                crate::logger::log(format!("[AI] TRT engine set read failed: {error}"));
                return Self::default();
            }
        };
        let engine_set = declared_engine_set(&value);
        if let Some(declared) = engine_set
            && declared != super::trt_engine_table::ENGINE_SET_ALL_STANDARD
        {
            crate::logger::log(format!(
                "[AI] TRT unknown engine_set={declared}; using the five published v3 engines"
            ));
        }
        let usable_kinds = super::trt_engine_table::engines_for_set(engine_set)
            .filter(|entry| {
                builtin_engine_files_present(entry.kind, &root.join(entry.kind.as_str()))
            })
            .map(|entry| entry.kind)
            .collect();
        Self {
            engine_set,
            usable_kinds,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(engine_set: Option<u32>) -> Self {
        Self {
            engine_set,
            usable_kinds: super::trt_engine_table::engines_for_set(engine_set)
                .map(|entry| entry.kind)
                .collect(),
        }
    }
}

/// Optional metadata does not affect pack_status/version compatibility.
pub fn declared_engine_set(value: &serde_json::Value) -> Option<u32> {
    value
        .get("engine_set")
        .and_then(serde_json::Value::as_u64)
        .and_then(|number| u32::try_from(number).ok())
}

pub(crate) fn builtin_engine_files_present(
    kind: super::ModelKind,
    directory: &std::path::Path,
) -> bool {
    super::trt_engine_table::entry(kind).is_some_and(|entry| {
        required_engine_file(&directory.join(entry.engine_filename))
            && entry
                .profile_filename
                .is_none_or(|name| required_engine_file(&directory.join(name)))
    })
}

fn required_engine_file(path: &std::path::Path) -> bool {
    match std::fs::metadata(path) {
        Ok(metadata) => metadata.is_file(),
        Err(error) => {
            if error.kind() != std::io::ErrorKind::NotFound {
                crate::logger::log(format!(
                    "[AI] TRT engine stat failed ({}): {error}",
                    path.display()
                ));
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_pack_version_matches_runtime() {
        let script = include_str!("../../scripts/setup-tensorrt-pack.ps1");
        for field in ["version", "manifest_format"] {
            let marker = format!("\"{field}\":");
            let values: Vec<u32> = script
                .lines()
                .filter_map(|line| line.trim().strip_prefix(marker.as_str()))
                .map(|value| value.trim().trim_end_matches(',').parse().unwrap())
                .collect();
            assert_eq!(values, [EXPECTED_TRT_PACK_VERSION], "{field}");
        }
    }
}

#[cfg(test)]
mod builtin_engine_set_tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn builtin_engine_set_matrix_pack_declaration_and_required_files() {
        use super::super::ModelKind::*;

        let temp = tempfile::tempdir().unwrap();
        let sentinel = temp.path().join("INSTALL_OK");
        let root = temp.path().join("engines");
        let legacy = [
            UpscaleRealEsrganX4Plus,
            UpscaleRealEsrganAnime6B,
            UpscaleRealCugan4x,
            UpscaleNmkdSiax4x,
            DenoiseRealplksr,
        ];
        let all_standard = [
            UpscaleRealEsrganX4Plus,
            UpscaleRealEsrganAnime6B,
            UpscaleRealCugan4x,
            UpscaleNmkdSiax4x,
            DenoiseRealplksr,
            UpscaleRealEsrGeneralV3,
            UpscaleNomosUni2x,
        ];
        // Literal inputs and expected sets must not depend on the product parser.
        for (metadata, expected_declaration, expected_kinds) in [
            (serde_json::json!({"version": 3}), None, legacy.as_slice()),
            (
                serde_json::json!({"version": 3, "engine_set": 2}),
                Some(2),
                all_standard.as_slice(),
            ),
            (
                serde_json::json!({"version": 3, "engine_set": 999}),
                Some(999),
                legacy.as_slice(),
            ),
            (
                serde_json::json!({"version": 3, "engine_set": "2"}),
                None,
                legacy.as_slice(),
            ),
        ] {
            std::fs::write(&sentinel, metadata.to_string()).unwrap();
            for entry in super::super::trt_engine_table::ENGINES {
                let directory = root.join(entry.kind.as_str());
                std::fs::create_dir_all(&directory).unwrap();
                std::fs::write(directory.join(entry.engine_filename), b"not hashed").unwrap();
                if let Some(profile) = entry.profile_filename {
                    std::fs::write(directory.join(profile), b"not hashed").unwrap();
                }
            }
            let complete = BuiltinEngineSet::compute_at(&PackStatus::Valid, &sentinel, &root);
            assert_eq!(complete.engine_set, expected_declaration, "{metadata}");
            assert_eq!(
                complete.usable_kinds.len(),
                expected_kinds.len(),
                "{metadata}"
            );
            assert_eq!(
                complete
                    .usable_kinds
                    .iter()
                    .copied()
                    .collect::<HashSet<_>>(),
                expected_kinds.iter().copied().collect::<HashSet<_>>(),
                "{metadata}"
            );
            for entry in super::super::trt_engine_table::ENGINES {
                let directory = root.join(entry.kind.as_str());
                std::fs::create_dir_all(&directory).unwrap();
                for missing in ["none", "engine", "profile"] {
                    let engine = directory.join(entry.engine_filename);
                    std::fs::write(&engine, b"not hashed").unwrap();
                    if let Some(profile) = entry.profile_filename {
                        std::fs::write(directory.join(profile), b"not hashed").unwrap();
                    }
                    if missing == "engine" {
                        std::fs::remove_file(&engine).unwrap();
                    } else if missing == "profile" {
                        if let Some(profile) = entry.profile_filename {
                            std::fs::remove_file(directory.join(profile)).unwrap();
                        }
                    }
                    for status in [PackStatus::Valid, PackStatus::Missing, PackStatus::Stale(2)] {
                        let set = BuiltinEngineSet::compute_at(&status, &sentinel, &root);
                        let expected = status == PackStatus::Valid
                            && expected_kinds.contains(&entry.kind)
                            && missing != "engine"
                            && (missing != "profile" || entry.profile_filename.is_none());
                        assert_eq!(
                            set.contains(entry.kind),
                            expected,
                            "{:?} {metadata} {missing} {status:?}",
                            entry.kind
                        );
                        assert_eq!(
                            set.engine_set,
                            if status == PackStatus::Valid {
                                expected_declaration
                            } else {
                                None
                            }
                        );
                        let route = super::super::trt_model_source::TrtModelSource::for_route(
                            entry.kind,
                            None,
                            Some(&set),
                        );
                        assert_eq!(route.is_some(), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn builtin_engine_set_missing_metadata_and_read_failure_are_safe() {
        let temp = tempfile::tempdir().unwrap();
        let sentinel = temp.path().join("INSTALL_OK");
        assert_eq!(
            BuiltinEngineSet::compute_at(&PackStatus::Valid, &sentinel, temp.path()),
            BuiltinEngineSet::default()
        );
        for raw in ["{}", "{\"version\":3}", "invalid"] {
            std::fs::write(&sentinel, raw).unwrap();
            assert_eq!(
                BuiltinEngineSet::compute_at(&PackStatus::Valid, &sentinel, temp.path()),
                BuiltinEngineSet::default()
            );
        }
    }
}
