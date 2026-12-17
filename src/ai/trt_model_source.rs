//! Request-owned TensorRT model identity. Product construction reads only admitted snapshots.

use std::collections::HashMap;
use std::path::PathBuf;

use super::ModelKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrtModelSource {
    Builtin(ModelKind),
    MangaJaNai {
        kind: ModelKind,
        onnx_path: PathBuf,
        engine_dir: PathBuf,
    },
}

/// Source identities of the sessions owned by one worker, or its parent-side cache.
/// Replacement forgets the old identity before loading: a failed load may already
/// have unloaded the old session and must never leave a cache hit for it.
#[derive(Default)]
pub(crate) struct LoadedTrtSources {
    sources: HashMap<ModelKind, TrtModelSource>,
}

impl LoadedTrtSources {
    /// Worker ownership boundary: a parent cache hit does not prove that a live
    /// session remains after LRU eviction. Acquire a command pin on both paths.
    pub(crate) fn acquire_with<T, E>(
        &mut self,
        source: &TrtModelSource,
        session_is_loaded: impl FnOnce() -> bool,
        load: impl FnOnce() -> Result<T, E>,
        acquire_loaded: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        match self.load_if_needed(source, session_is_loaded, load)? {
            Some(acquired) => Ok(acquired),
            None => acquire_loaded(),
        }
    }

    pub(crate) fn load_if_needed<T, E>(
        &mut self,
        source: &TrtModelSource,
        session_is_loaded: impl FnOnce() -> bool,
        load: impl FnOnce() -> Result<T, E>,
    ) -> Result<Option<T>, E> {
        let kind = source.kind();
        if self.sources.get(&kind) == Some(source) && session_is_loaded() {
            return Ok(None);
        }
        self.sources.remove(&kind);
        let result = load()?;
        self.sources.insert(kind, source.clone());
        Ok(Some(result))
    }
}

impl TrtModelSource {
    pub fn from_admitted(
        kind: ModelKind,
        admitted: &crate::mangajanai_addon::MangaAdmitted,
    ) -> Option<Self> {
        if !kind.is_mangajanai() {
            return None;
        }
        Some(Self::MangaJaNai {
            kind,
            onnx_path: admitted.models.path(kind)?.to_owned(),
            engine_dir: admitted.engines.engine_dir(kind)?.to_owned(),
        })
    }

    /// Explicit-path worker diagnostics only. This intentionally needs neither an addon index
    /// nor a digest scan; it verifies the fixed filenames and presence outside the UI thread.
    pub fn for_worker_diagnostic(
        kind: ModelKind,
        onnx_path: PathBuf,
        engine_dir: PathBuf,
    ) -> Result<Self, String> {
        let model = crate::mangajanai_addon::MODELS
            .iter()
            .find(|entry| entry.kind == kind)
            .ok_or_else(|| {
                "Explicit worker source requires a concrete MangaJaNai model".to_owned()
            })?;
        let engine = crate::mangajanai_trt_addon::engine_entry(kind)
            .ok_or_else(|| "MangaJaNai engine entry is missing".to_owned())?;
        let onnx_path = onnx_path
            .canonicalize()
            .map_err(|error| format!("Resolve MangaJaNai ONNX path: {error}"))?;
        let engine_dir = engine_dir
            .canonicalize()
            .map_err(|error| format!("Resolve MangaJaNai engine directory: {error}"))?;
        if onnx_path.file_name().and_then(|name| name.to_str()) != Some(model.filename)
            || !onnx_path.is_file()
        {
            return Err(format!("Expected MangaJaNai ONNX file: {}", model.filename));
        }
        if !engine_dir.join(engine.engine_filename).is_file()
            || !engine_dir.join(engine.profile_filename).is_file()
        {
            return Err(format!("Missing MangaJaNai engine/profile for {kind:?}"));
        }
        Ok(Self::MangaJaNai {
            kind,
            onnx_path,
            engine_dir,
        })
    }

    pub(crate) fn worker_paths(&self) -> (Option<PathBuf>, Option<PathBuf>) {
        match self {
            Self::Builtin(_) => (None, None),
            Self::MangaJaNai {
                onnx_path,
                engine_dir,
                ..
            } => (Some(onnx_path.clone()), Some(engine_dir.clone())),
        }
    }

    pub fn kind(&self) -> ModelKind {
        match self {
            Self::Builtin(kind) | Self::MangaJaNai { kind, .. } => *kind,
        }
    }

    pub(crate) fn for_route(
        kind: ModelKind,
        source: Option<&Self>,
        engines: Option<&super::tensorrt_pack::BuiltinEngineSet>,
    ) -> Option<Self> {
        if super::trt_worker_lifecycle::model_uses_trt_worker(kind)
            && engines.is_some_and(|engines| engines.contains(kind))
        {
            Some(Self::Builtin(kind))
        } else if kind.is_mangajanai() {
            source.filter(|source| matches!(source, Self::MangaJaNai { kind: source_kind, .. } if *source_kind == kind)).cloned()
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_948_admitted_model_and_engine_states_are_the_only_product_source() {
        use crate::mangajanai_addon::{InstallationState, MangaAdmitted, Snapshot};
        use crate::mangajanai_trt_addon::{
            TrtEngineSnapshot, TrtEngineState, TrtEngineUnavailable,
        };
        use std::sync::Arc;

        let installed = Snapshot::installed_for_test(7);
        let usable = TrtEngineSnapshot::usable_for_test(8);
        for model in crate::mangajanai_addon::MODELS {
            let admitted = MangaAdmitted {
                models: Arc::new(installed.clone()),
                engines: Arc::new(usable.clone()),
            };
            let source = TrtModelSource::from_admitted(model.kind, &admitted).unwrap();
            assert_eq!(source.kind(), model.kind);
            assert_eq!(
                source,
                TrtModelSource::MangaJaNai {
                    kind: model.kind,
                    onnx_path: installed.path(model.kind).unwrap().to_owned(),
                    engine_dir: usable.engine_dir(model.kind).unwrap().to_owned(),
                }
            );
            for state in [
                InstallationState::Checking,
                InstallationState::Missing,
                InstallationState::RemovalPending,
            ] {
                let unavailable = MangaAdmitted {
                    models: Arc::new(Snapshot {
                        generation: 9,
                        state,
                    }),
                    engines: Arc::new(usable.clone()),
                };
                assert!(TrtModelSource::from_admitted(model.kind, &unavailable).is_none());
            }
            let checking = MangaAdmitted {
                models: Arc::new(installed.clone()),
                engines: Arc::new(TrtEngineSnapshot {
                    generation: 9,
                    state: TrtEngineState::Checking,
                }),
            };
            assert!(TrtModelSource::from_admitted(model.kind, &checking).is_none());
            for reason in [
                TrtEngineUnavailable::Missing,
                TrtEngineUnavailable::VersionMismatch,
                TrtEngineUnavailable::RemovalPending,
                TrtEngineUnavailable::Corrupt("test".to_owned()),
            ] {
                let unavailable = MangaAdmitted {
                    models: Arc::new(installed.clone()),
                    engines: Arc::new(TrtEngineSnapshot {
                        generation: 10,
                        state: TrtEngineState::Unusable(reason),
                    }),
                };
                assert!(TrtModelSource::from_admitted(model.kind, &unavailable).is_none());
            }
        }
    }

    #[test]
    fn worker_948_source_routes_only_matching_manga_and_preserves_builtin_seven() {
        let engines = super::super::tensorrt_pack::BuiltinEngineSet::for_test(Some(2));
        for entry in crate::mangajanai_addon::MODELS {
            let source = TrtModelSource::MangaJaNai {
                kind: entry.kind,
                onnx_path: PathBuf::from(entry.filename),
                engine_dir: PathBuf::from("admitted-engines"),
            };
            assert!(TrtModelSource::for_route(entry.kind, None, Some(&engines)).is_none());
            assert_eq!(
                TrtModelSource::for_route(entry.kind, Some(&source), Some(&engines)),
                Some(source.clone())
            );
            assert_eq!(
                TrtModelSource::for_route(entry.kind, Some(&source), None),
                Some(source.clone())
            );
            for other in crate::mangajanai_addon::MODELS {
                assert_eq!(
                    TrtModelSource::for_route(other.kind, Some(&source), Some(&engines)).is_some(),
                    entry.kind == other.kind
                );
            }
            for builtin in super::super::trt_worker_lifecycle::TRT_WORKER_MODEL_KINDS {
                assert!(TrtModelSource::for_route(builtin, Some(&source), None).is_none());
                assert_eq!(
                    TrtModelSource::for_route(builtin, Some(&source), Some(&engines)),
                    Some(TrtModelSource::Builtin(builtin))
                );
            }
            assert!(
                TrtModelSource::for_route(ModelKind::InpaintMiGan, Some(&source), Some(&engines))
                    .is_none()
            );
        }
    }

    #[test]
    fn worker_948_diagnostic_checks_fixed_names_and_required_files() {
        let temp = tempfile::tempdir().unwrap();
        for model in crate::mangajanai_addon::MODELS {
            let entry = crate::mangajanai_trt_addon::engine_entry(model.kind).unwrap();
            let onnx = temp.path().join(model.filename);
            std::fs::write(&onnx, b"onnx").unwrap();
            assert!(
                TrtModelSource::for_worker_diagnostic(
                    model.kind,
                    onnx.clone(),
                    temp.path().to_owned()
                )
                .is_err()
            );
            std::fs::write(temp.path().join(entry.engine_filename), b"engine").unwrap();
            assert!(
                TrtModelSource::for_worker_diagnostic(
                    model.kind,
                    onnx.clone(),
                    temp.path().to_owned()
                )
                .is_err()
            );
            std::fs::write(temp.path().join(entry.profile_filename), b"profile").unwrap();
            assert!(
                TrtModelSource::for_worker_diagnostic(model.kind, onnx, temp.path().to_owned())
                    .is_ok()
            );
            let wrong = temp.path().join("renamed.onnx");
            std::fs::write(&wrong, b"onnx").unwrap();
            assert!(
                TrtModelSource::for_worker_diagnostic(model.kind, wrong, temp.path().to_owned())
                    .is_err()
            );
        }
    }
}
