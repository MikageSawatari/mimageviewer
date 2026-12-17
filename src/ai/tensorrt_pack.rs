//! TensorRT 高速化パックの管理。
//!
//! TensorRT EP に必要な NVIDIA ランタイム DLL 群 (CUDA Runtime / cuDNN /
//! TensorRT / Microsoft.ML.OnnxRuntime.Gpu) は合計 ~1.5 GB あり、本体 exe に
//! 埋め込めない。ユーザーが設定で TensorRT を有効化したときに別途
//! GitHub Releases からダウンロードして `%APPDATA%/mimageviewer/tensorrt/` に
//! 展開する。
//!
//! Phase 1 ではこのスケルトンだけを提供し、Phase 2 で download / extract /
//! verify の本実装を入れる。Phase 1 では `is_pack_installed()` が常に false を
//! 返すため、TensorRT バックエンドが選択されても DirectML フォールバックする。
//!
//! 互換性のため、本モジュールで使う定数 (DLL 名一覧、sentinel ファイル名、
//! ディレクトリ構造) はワーカープロセス側 (`bin/tensorrt_build.rs`) と
//! ランタイム側 (`runtime.rs`) の両方から参照する。

use std::path::PathBuf;

/// 対応 pack バージョン。pack 内 INSTALL_OK の version と一致する必要がある。
/// CUDA / cuDNN / TensorRT / ort のいずれかが更新されたら bump する。
///
/// - v1 (Apr 28): 取り下げ済 (DLL trim 過剰で CPU fallback、worker crash 多発)
/// - v2 (Apr 29): trim test を `session_run min < 200ms` 判定に強化、4 個 DLL を REQUIRED へ
/// - v3 (May 02): `UpscaleRealEsrGeneralV3` を pack 同梱対象から除外 (= in-process
///   DirectML 経路に固定)。bench で TRT/DirectML がほぼ互角だったため worker IPC
///   overhead を払う価値なしと判断。詳細は
///   `docs/archive/ai/tensorrt-batching-feasibility.md` を参照。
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
