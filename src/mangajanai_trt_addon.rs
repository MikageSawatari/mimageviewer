//! Fixed, separately installed MangaJaNai TensorRT engines. No model identity lives here.
use crate::addon::{AddonKind, FileKind, ModelIndex, PackVerification};
use crate::ai::ModelKind;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

pub const MODEL_ID: &str = "mangajanai-v1-fp16-trtpack3-ampere-plus";
pub const LICENSE_HISTORY: &str = crate::mangajanai_addon::LICENSE_HISTORY;
pub const REMOVE_PENDING: &str = "REMOVE_PENDING";
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 5 * 1024 * 1024 * 1024 / 4;
const VERSION_MISMATCH: &str = "Unsupported MangaJaNai TensorRT model identity";

#[derive(Clone, Copy, Debug)]
pub struct EngineEntry {
    pub kind: ModelKind,
    pub engine_filename: &'static str,
    pub profile_filename: &'static str,
}
pub const ENGINES: [EngineEntry; 14] = [
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1200p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_12081459710159645459_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_12081459710159645459_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1300p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_17722784779143334295_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_17722784779143334295_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1400p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_2039076134442209826_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_2039076134442209826_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1500p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_5251614139836807780_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_5251614139836807780_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1600p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_204357297410230717_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_204357297410230717_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1920p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_10698713236227907575_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_10698713236227907575_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai2x2048p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_6992028109551541319_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_6992028109551541319_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1200p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_9507544713500499099_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_9507544713500499099_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1300p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_5207814786765582714_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_5207814786765582714_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1400p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_662530097902468469_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_662530097902468469_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1500p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_18006079883012750014_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_18006079883012750014_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1600p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_16477526482808467948_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_16477526482808467948_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1920p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_4360685101578500981_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_4360685101578500981_0_0_fp16_sm80+.profile",
    },
    EngineEntry {
        kind: ModelKind::UpscaleMangaJaNai4x2048p,
        engine_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_3033444796282096945_0_0_fp16_sm80+.engine",
        profile_filename: "TensorrtExecutionProvider_TRTKernel_graph_main_graph_3033444796282096945_0_0_fp16_sm80+.profile",
    },
];
pub fn engine_entry(kind: ModelKind) -> Option<&'static EngineEntry> {
    ENGINES.iter().find(|entry| entry.kind == kind)
}
pub fn addon_root() -> PathBuf {
    crate::data_dir::get().join("addons").join("mangajanai-trt")
}
pub fn validate_index(index: &ModelIndex) -> Result<(), String> {
    if index.schema != 1 {
        return Err("Unsupported MangaJaNai TensorRT schema".into());
    }
    if index.model_id != MODEL_ID {
        return Err(VERSION_MISMATCH.into());
    }
    // Profiles are a separate kind: ORT requires them beside the engine, but they
    // must never be mistaken for an independently loadable model by shared code.
    let expected = ENGINES
        .iter()
        .flat_map(|entry| {
            [
                (entry.engine_filename, FileKind::Model),
                (entry.profile_filename, FileKind::Profile),
            ]
        })
        .chain([
            ("LICENSE", FileKind::License),
            ("LICENSE-1.0.0", FileKind::License),
            ("NOTICE", FileKind::Notice),
        ]);
    if index.files.len() != 31 {
        return Err("MangaJaNai TensorRT requires all 14 engine/profile pairs and three license/notice files".into());
    }
    let mut names: HashSet<String> = [
        AddonKind::MangaJaNaiTrt.index_name(),
        "INSTALL_OK",
        "active.json",
        REMOVE_PENDING,
    ]
    .into_iter()
    .map(str::to_ascii_lowercase)
    .collect();
    let mut total = 0u64;
    for file in &index.files {
        crate::addon::validate_name_for_kind(AddonKind::MangaJaNaiTrt, &file.name)?;
        crate::addon::validate_hash_for_kind(AddonKind::MangaJaNaiTrt, &file.sha256)?;
        if !names.insert(file.name.to_ascii_lowercase())
            || !file.parts.is_empty()
            || file.license != LICENSE_HISTORY
            || file.bytes == 0
            || file.bytes > MAX_FILE_BYTES
        {
            return Err("Invalid MangaJaNai TensorRT filename, parts, license or size".into());
        }
        total = total
            .checked_add(file.bytes)
            .ok_or("MangaJaNai TensorRT size overflow")?;
    }
    if total > MAX_TOTAL_BYTES {
        return Err("MangaJaNai TensorRT pack is too large".into());
    }
    for (name, kind) in expected {
        if index
            .files
            .iter()
            .filter(|file| file.name == name && file.kind == kind)
            .count()
            != 1
        {
            return Err(format!(
                "MangaJaNai TensorRT requires {name} with its fixed file kind"
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledEngines {
    pub model_id: String,
    pub bytes: u64,
    dirs: HashMap<ModelKind, PathBuf>,
}
impl InstalledEngines {
    pub fn engine_dir(&self, kind: ModelKind) -> Option<&Path> {
        self.dirs.get(&kind).map(PathBuf::as_path)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrtEngineUnavailable {
    Missing,
    VersionMismatch,
    RemovalPending,
    Corrupt(String),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrtEngineState {
    Checking,
    Usable(InstalledEngines),
    Unusable(TrtEngineUnavailable),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrtEngineSnapshot {
    pub generation: u64,
    pub state: TrtEngineState,
}
impl TrtEngineSnapshot {
    #[cfg(test)]
    pub(crate) fn usable_for_test(generation: u64) -> Self {
        Self {
            generation,
            state: TrtEngineState::Usable(InstalledEngines {
                model_id: MODEL_ID.into(),
                bytes: 28,
                dirs: ENGINES
                    .iter()
                    .map(|entry| (entry.kind, PathBuf::from("verified-test-engines")))
                    .collect(),
            }),
        }
    }

    pub fn missing() -> Self {
        Self {
            generation: 0,
            state: TrtEngineState::Unusable(TrtEngineUnavailable::Missing),
        }
    }
    pub fn engine_dir(&self, kind: ModelKind) -> Option<&Path> {
        match &self.state {
            TrtEngineState::Usable(engines) => engines.engine_dir(kind),
            _ => None,
        }
    }
}
fn marker(root: &Path) -> Result<PathBuf, String> {
    let path = root.join(REMOVE_PENDING);
    crate::addon::reject_links_for_kind(AddonKind::MangaJaNaiTrt, root, &path)?;
    Ok(path)
}
fn pending(root: &Path) -> Result<bool, String> {
    marker(root)?
        .try_exists()
        .map_err(|e| format!("Check MangaJaNai TensorRT removal: {e}"))
}
pub(crate) fn scan(
    root: &Path,
    cancel: &AtomicBool,
    verification: PackVerification,
) -> TrtEngineState {
    let result: Result<TrtEngineState, String> = (|| {
        if pending(root)? {
            return Ok(TrtEngineState::Unusable(
                TrtEngineUnavailable::RemovalPending,
            ));
        }
        Ok(
            match crate::addon::scan_pack(AddonKind::MangaJaNaiTrt, root, cancel, verification)? {
                None => TrtEngineState::Unusable(TrtEngineUnavailable::Missing),
                Some((index, pack)) => TrtEngineState::Usable(InstalledEngines {
                    model_id: index.model_id,
                    bytes: index.files.iter().map(|file| file.bytes).sum(),
                    dirs: ENGINES
                        .iter()
                        .map(|entry| (entry.kind, pack.clone()))
                        .collect(),
                }),
            },
        )
    })();
    match result {
        Ok(state) => state,
        Err(message) if message == VERSION_MISMATCH => {
            TrtEngineState::Unusable(TrtEngineUnavailable::VersionMismatch)
        }
        Err(message) => TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(message)),
    }
}
pub(crate) fn reserve_removal(root: &Path) -> Result<(), String> {
    let pending = marker(root)?;
    std::fs::create_dir_all(root)
        .map_err(|e| format!("Create MangaJaNai TensorRT directory: {e}"))?;
    std::fs::write(pending, b"1\n").map_err(|e| format!("Reserve MangaJaNai TensorRT removal: {e}"))
}
fn remove_file(root: &Path, path: &Path) -> Result<(), String> {
    crate::addon::reject_links_for_kind(AddonKind::MangaJaNaiTrt, root, path)?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Remove MangaJaNai TensorRT file: {e}")),
    }
}
pub(crate) fn readd(root: &Path, cancel: &AtomicBool) -> Result<TrtEngineState, String> {
    remove_file(root, &marker(root)?)?;
    require_usable(scan(root, cancel, PackVerification::Sha256))
}
pub(crate) fn require_usable(state: TrtEngineState) -> Result<TrtEngineState, String> {
    match &state {
        TrtEngineState::Usable(_) => Ok(state),
        TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(message)) => Err(message.clone()),
        _ => Err("MangaJaNai TensorRT engines are not usable".into()),
    }
}
pub(crate) fn startup(root: &Path) -> TrtEngineState {
    let result: Result<TrtEngineState, crate::addon::StartupError> = (|| {
        if pending(root).map_err(crate::addon::StartupError::Check)? {
            for name in ["active.json", "active.json.tmp"] {
                remove_file(root, &root.join(name)).map_err(crate::addon::StartupError::Removal)?;
            }
            for name in ["packs", "downloads"] {
                crate::addon::remove_tree(AddonKind::MangaJaNaiTrt, root, &root.join(name))
                    .map_err(crate::addon::StartupError::Removal)?;
            }
            let pending = marker(root).map_err(crate::addon::StartupError::Removal)?;
            remove_file(root, &pending).map_err(crate::addon::StartupError::Removal)?;
            crate::addon::remove_empty_root(AddonKind::MangaJaNaiTrt, root);
        }
        Ok(scan(
            root,
            &AtomicBool::new(false),
            PackVerification::FileSizes,
        ))
    })();
    match result {
        Ok(state) => {
            if let TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(message)) = &state {
                crate::logger::log(format!(
                    "[MangaJaNai TensorRT addon] Startup check: {message}"
                ));
            }
            state
        }
        Err(error) => {
            let (reason, message) = match error {
                crate::addon::StartupError::Check(message) => {
                    (TrtEngineUnavailable::Corrupt(message.clone()), message)
                }
                crate::addon::StartupError::Removal(message) => {
                    (TrtEngineUnavailable::RemovalPending, message)
                }
            };
            crate::logger::log(format!(
                "[MangaJaNai TensorRT addon] Startup check: {message}"
            ));
            TrtEngineState::Unusable(reason)
        }
    }
}
#[cfg(test)]
pub(crate) mod tests;
