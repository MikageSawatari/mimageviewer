//! MangaJaNai V1 pack contract and GUI-owned lifecycle.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use crate::addon::{AddonEvent, AddonKind, AddonOperation, FileKind, InstallProgress, ModelIndex};
use crate::ai::ModelKind;
use crate::mangajanai_trt_addon::{
    self as trt, TrtEngineSnapshot, TrtEngineState, TrtEngineUnavailable,
};

pub const MODEL_ID: &str = "mangajanai-v1-fp16";
// License provenance, not a choice between licenses.
pub const LICENSE_HISTORY: &str =
    "MangaJaNai V1: repository CC BY-NC 4.0; tag 1.0.0 CC BY-NC-SA 4.0";
pub const REMOVE_PENDING: &str = "REMOVE_PENDING";
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct ModelEntry {
    pub kind: ModelKind,
    pub filename: &'static str,
}
pub const MODELS: [ModelEntry; 14] = [
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1200p,
        filename: "2x_MangaJaNai_1200p_V1_ESRGAN_70k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1300p,
        filename: "2x_MangaJaNai_1300p_V1_ESRGAN_75k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1400p,
        filename: "2x_MangaJaNai_1400p_V1_ESRGAN_70k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1500p,
        filename: "2x_MangaJaNai_1500p_V1_ESRGAN_90k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1600p,
        filename: "2x_MangaJaNai_1600p_V1_ESRGAN_90k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai2x1920p,
        filename: "2x_MangaJaNai_1920p_V1_ESRGAN_70k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai2x2048p,
        filename: "2x_MangaJaNai_2048p_V1_ESRGAN_95k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1200p,
        filename: "4x_MangaJaNai_1200p_V1_ESRGAN_70k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1300p,
        filename: "4x_MangaJaNai_1300p_V1_ESRGAN_75k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1400p,
        filename: "4x_MangaJaNai_1400p_V1_ESRGAN_105k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1500p,
        filename: "4x_MangaJaNai_1500p_V1_ESRGAN_105k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1600p,
        filename: "4x_MangaJaNai_1600p_V1_ESRGAN_70k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai4x1920p,
        filename: "4x_MangaJaNai_1920p_V1_ESRGAN_105k_fp16.onnx",
    },
    ModelEntry {
        kind: ModelKind::UpscaleMangaJaNai4x2048p,
        filename: "4x_MangaJaNai_2048p_V1_ESRGAN_70k_fp16.onnx",
    },
];

pub fn addon_root() -> PathBuf {
    crate::data_dir::get().join("addons").join("mangajanai")
}

pub fn validate_index(index: &ModelIndex) -> Result<(), String> {
    if index.schema != 1 || index.model_id != MODEL_ID {
        return Err("Unsupported MangaJaNai index identity".into());
    }
    let expected = MODELS
        .iter()
        .map(|entry| (entry.filename, FileKind::Model))
        .chain([
            ("LICENSE", FileKind::License),
            ("LICENSE-1.0.0", FileKind::License),
            ("NOTICE", FileKind::Notice),
        ]);
    if index.files.len() != 17 {
        return Err("MangaJaNai requires all 14 models and three license/notice files".into());
    }
    let mut names: HashSet<String> = [
        AddonKind::MangaJaNai.index_name(),
        "INSTALL_OK",
        "active.json",
        REMOVE_PENDING,
    ]
    .into_iter()
    .map(str::to_ascii_lowercase)
    .collect();
    let mut total = 0u64;
    for file in &index.files {
        crate::addon::validate_name_for_kind(AddonKind::MangaJaNai, &file.name)?;
        crate::addon::validate_hash_for_kind(AddonKind::MangaJaNai, &file.sha256)?;
        if !names.insert(file.name.to_ascii_lowercase())
            || !file.parts.is_empty()
            || file.license != LICENSE_HISTORY
            || file.bytes == 0
            || file.bytes > MAX_FILE_BYTES
        {
            return Err("Invalid MangaJaNai filename, parts, license or size".into());
        }
        total = total
            .checked_add(file.bytes)
            .ok_or("MangaJaNai size overflow")?;
    }
    if total > MAX_TOTAL_BYTES {
        return Err("MangaJaNai pack is too large".into());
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
                "MangaJaNai requires {name} with its fixed file kind"
            ));
        }
    }
    Ok(())
}

/// Constructed from a validated pack: sizes at startup, full hashes after install/re-add.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledModels {
    pub model_id: String,
    pub bytes: u64,
    paths: HashMap<ModelKind, PathBuf>,
}
impl InstalledModels {
    pub fn path(&self, kind: ModelKind) -> Option<&Path> {
        self.paths.get(&kind).map(PathBuf::as_path)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallationState {
    Checking,
    Installed(InstalledModels),
    Missing,
    RemovalPending,
}

/// Capture once at admission. Cloning never performs I/O; old requests keep old paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub generation: u64,
    pub state: InstallationState,
}
impl Snapshot {
    #[cfg(test)]
    pub(crate) fn installed_for_test(generation: u64) -> Self {
        Self {
            generation,
            state: InstallationState::Installed(InstalledModels {
                model_id: MODEL_ID.into(),
                bytes: 14,
                paths: MODELS
                    .iter()
                    .map(|entry| {
                        (
                            entry.kind,
                            PathBuf::from("verified-test-pack").join(entry.filename),
                        )
                    })
                    .collect(),
            }),
        }
    }
    /// File-backed fixtures for real preparation/queue paths with fake inference only.
    #[cfg(test)]
    pub(crate) fn installed_at_for_test(generation: u64, root: &Path) -> Self {
        std::fs::create_dir_all(root).unwrap();
        let paths = MODELS
            .iter()
            .map(|entry| {
                let path = root.join(entry.filename);
                std::fs::write(&path, b"fake worker model; never load through ORT").unwrap();
                (entry.kind, path)
            })
            .collect();
        Self {
            generation,
            state: InstallationState::Installed(InstalledModels {
                model_id: MODEL_ID.into(),
                bytes: 14,
                paths,
            }),
        }
    }

    pub fn path(&self, kind: ModelKind) -> Option<&Path> {
        match &self.state {
            InstallationState::Installed(models) => models.path(kind),
            _ => None,
        }
    }
}

/// One atomic capture of independently versioned immutable resources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MangaAdmitted {
    pub models: Arc<Snapshot>,
    pub engines: Arc<TrtEngineSnapshot>,
}
impl MangaAdmitted {
    pub fn models_only(models: Arc<Snapshot>) -> Self {
        Self {
            models,
            engines: Arc::new(TrtEngineSnapshot::missing()),
        }
    }
}
impl From<Arc<Snapshot>> for MangaAdmitted {
    fn from(models: Arc<Snapshot>) -> Self {
        Self::models_only(models)
    }
}
/// A scan demand is not an AI job queue. Consumers only wait for model readiness.
#[derive(Clone)]
pub struct SnapshotSource {
    shared: Arc<(std::sync::Mutex<MangaAdmitted>, std::sync::Condvar)>,
    demand: mpsc::SyncSender<()>,
    repaint: Arc<std::sync::Mutex<Option<egui::Context>>>,
}
#[derive(Clone)]
pub enum AdmissionSnapshot {
    Ready(MangaAdmitted),
    Preparing(SnapshotSource),
}
impl AdmissionSnapshot {
    pub fn capture(source: SnapshotSource) -> Self {
        let admitted = source.admitted();
        if matches!(admitted.models.state, InstallationState::Checking) {
            Self::Preparing(source)
        } else {
            Self::Ready(admitted)
        }
    }
    pub fn admit(
        &self,
        params: &crate::adjustment::AdjustParams,
        mode: crate::settings::AiFeatureMode,
        cancel: &AtomicBool,
    ) -> Option<MangaAdmitted> {
        match self {
            Self::Ready(admitted) => Some(admitted.clone()),
            Self::Preparing(source) => source.admit(params, mode, cancel),
        }
    }
}
impl SnapshotSource {
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.admitted().models
    }
    pub fn admitted(&self) -> MangaAdmitted {
        self.shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn request_scan(&self) {
        let _ = self.demand.try_send(());
        let ctx = self
            .repaint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }
    /// Worker only. Engine Checking never extends the model readiness wait.
    pub fn admit(
        &self,
        params: &crate::adjustment::AdjustParams,
        mode: crate::settings::AiFeatureMode,
        cancel: &AtomicBool,
    ) -> Option<MangaAdmitted> {
        let admitted = self.admitted();
        if params.manga_overlay().is_none()
            || mode != crate::settings::AiFeatureMode::HighQuality
            || !matches!(admitted.models.state, InstallationState::Checking)
        {
            return Some(admitted);
        }
        self.request_scan();
        let (lock, changed) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while matches!(state.models.state, InstallationState::Checking) {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            state = changed
                .wait_timeout(state, std::time::Duration::from_millis(100))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        (!cancel.load(Ordering::Acquire)).then(|| state.clone())
    }
    #[cfg(test)]
    pub(crate) fn fixed(snapshot: Snapshot) -> Self {
        Self::fixed_admitted(MangaAdmitted::models_only(Arc::new(snapshot)))
    }
    #[cfg(test)]
    pub(crate) fn fixed_admitted(admitted: MangaAdmitted) -> Self {
        let (demand, _) = mpsc::sync_channel(1);
        Self {
            shared: Arc::new((std::sync::Mutex::new(admitted), std::sync::Condvar::new())),
            demand,
            repaint: Default::default(),
        }
    }
}

/// Read-only worker scan. Never consumes a removal marker (headless callers cannot delete).
fn scan(root: &Path, cancel: &AtomicBool) -> Result<InstallationState, String> {
    scan_with_verification(root, cancel, crate::addon::PackVerification::Sha256)
}

fn scan_with_verification(
    root: &Path,
    cancel: &AtomicBool,
    verification: crate::addon::PackVerification,
) -> Result<InstallationState, String> {
    match crate::addon::scan_pack(AddonKind::MangaJaNai, root, cancel, verification)? {
        None => Ok(InstallationState::Missing),
        Some((index, pack)) => Ok(InstallationState::Installed(InstalledModels {
            model_id: index.model_id,
            bytes: index.files.iter().map(|file| file.bytes).sum(),
            paths: MODELS
                .iter()
                .map(|entry| (entry.kind, pack.join(entry.filename)))
                .collect(),
        })),
    }
}

fn marker(root: &Path) -> Result<PathBuf, String> {
    let path = root.join(REMOVE_PENDING);
    crate::addon::reject_links_for_kind(AddonKind::MangaJaNai, root, &path)?;
    Ok(path)
}

/// GUI startup worker only. Consume removal first; otherwise check markers,
/// index and file sizes without reading model contents.
fn startup(root: &Path) -> Result<InstallationState, crate::addon::StartupError> {
    let pending = marker(root).map_err(crate::addon::StartupError::Check)?;
    if !pending
        .try_exists()
        .map_err(|e| crate::addon::StartupError::Check(format!("Check MangaJaNai removal: {e}")))?
    {
        return Ok(scan_with_verification(
            root,
            &AtomicBool::new(false),
            crate::addon::PackVerification::FileSizes,
        )
        .unwrap_or_else(|message| {
            // Startup inconsistencies are logged once, without a UI notification.
            crate::logger::log(format!("[MangaJaNai addon] Startup pack check: {message}"));
            InstallationState::Missing
        }));
    }
    // Keep the marker until all other files have been removed successfully.
    // A failed deletion stays reserved for the next startup; no recovery loop.
    for name in ["active.json", "active.json.tmp"] {
        remove_file(root, &root.join(name)).map_err(crate::addon::StartupError::Removal)?;
    }
    for name in ["packs", "downloads"] {
        crate::addon::remove_tree(AddonKind::MangaJaNai, root, &root.join(name))
            .map_err(crate::addon::StartupError::Removal)?;
    }
    remove_file(root, &pending).map_err(crate::addon::StartupError::Removal)?;
    crate::addon::remove_empty_root(AddonKind::MangaJaNai, root);
    Ok(InstallationState::Missing)
}

fn remove_file(root: &Path, path: &Path) -> Result<(), String> {
    crate::addon::reject_links_for_kind(AddonKind::MangaJaNai, root, path)?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Remove MangaJaNai file: {e}")),
    }
}

fn reserve_removal(root: &Path) -> Result<InstallationState, String> {
    let pending = marker(root)?;
    std::fs::create_dir_all(root).map_err(|e| format!("Create MangaJaNai directory: {e}"))?;
    std::fs::write(pending, b"1\n").map_err(|e| format!("Reserve MangaJaNai removal: {e}"))?;
    Ok(InstallationState::RemovalPending)
}

fn readd(root: &Path, cancel: &AtomicBool) -> Result<InstallationState, String> {
    remove_file(root, &marker(root)?)?;
    scan(root, cancel)
}

#[derive(Clone, Copy)]
enum Task {
    Startup,
    Scan,
    EngineStartup,
    EngineScan,
    Install,
    ReserveRemoval,
    Readd,
    EngineInstall,
    EngineReadd,
    EngineReserveRemoval,
}
impl Task {
    fn is_engine(self) -> bool {
        matches!(
            self,
            Self::EngineStartup
                | Self::EngineScan
                | Self::EngineInstall
                | Self::EngineReadd
                | Self::EngineReserveRemoval
        )
    }
    fn is_install(self) -> bool {
        matches!(self, Self::Install | Self::EngineInstall)
    }
}
/// Completion target is explicit even when the same worker serves both packs.
pub enum MangaAddonEvent {
    Models(AddonEvent),
    Engines(AddonEvent),
}
enum Message {
    Progress(InstallProgress),
    ModelsReady(InstallationState),
    Complete {
        models: Option<InstallationState>,
        engines: Option<TrtEngineState>,
        event: MangaAddonEvent,
    },
}
struct Running {
    task: Task,
    rx: mpsc::Receiver<Message>,
    cancel: Arc<AtomicBool>,
    next: mpsc::Sender<ScheduledTask>,
}
struct ScheduledTask {
    task: Task,
    cancel: Arc<AtomicBool>,
}
enum Worker {
    Unstarted,
    Idle,
    Running(Running),
    /// One accepted model operation, dispatched only after engine I/O ends.
    DrainingFor {
        running: Running,
        next: ScheduledTask,
    },
}

/// One GUI owner and one exclusive I/O worker for both independently versioned packs.
pub struct MangaJaNaiAddon {
    root: PathBuf,
    engine_root: PathBuf,
    source: SnapshotSource,
    demand_rx: mpsc::Receiver<()>,
    worker: Worker,
    progress: InstallProgress,
    #[cfg(test)]
    _test_root: Option<tempfile::TempDir>,
}
impl Default for MangaJaNaiAddon {
    fn default() -> Self {
        #[cfg(not(test))]
        {
            Self::new_with_roots(addon_root(), trt::addon_root())
        }
        #[cfg(test)]
        {
            let root = tempfile::tempdir().expect("MangaJaNai test profile");
            let mut owner = Self::new_with_roots(
                root.path().join("mangajanai"),
                root.path().join("mangajanai-trt"),
            );
            owner._test_root = Some(root);
            owner
        }
    }
}
impl MangaJaNaiAddon {
    #[cfg(test)]
    pub(crate) fn set_state_for_test(&mut self, state: InstallationState) {
        self.worker = Worker::Idle;
        self.publish(state);
    }
    #[cfg(test)]
    pub(crate) fn set_engine_state_for_test(&mut self, state: TrtEngineState) {
        self.worker = Worker::Idle;
        self.publish_pair(None, Some(state));
    }
    pub fn new(root: PathBuf) -> Self {
        let engine_root = root.with_file_name("mangajanai-trt");
        Self::new_with_roots(root, engine_root)
    }
    pub fn new_with_roots(root: PathBuf, engine_root: PathBuf) -> Self {
        let admitted = MangaAdmitted {
            models: Arc::new(Snapshot {
                generation: 0,
                state: InstallationState::Checking,
            }),
            engines: Arc::new(TrtEngineSnapshot {
                generation: 0,
                state: TrtEngineState::Checking,
            }),
        };
        let (demand, demand_rx) = mpsc::sync_channel(1);
        Self {
            root,
            engine_root,
            source: SnapshotSource {
                shared: Arc::new((std::sync::Mutex::new(admitted), std::sync::Condvar::new())),
                demand,
                repaint: Default::default(),
            },
            demand_rx,
            worker: Worker::Unstarted,
            progress: InstallProgress::Idle,
            #[cfg(test)]
            _test_root: None,
        }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn engine_root(&self) -> &Path {
        &self.engine_root
    }
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.source.snapshot()
    }
    pub fn engine_snapshot(&self) -> Arc<TrtEngineSnapshot> {
        self.source.admitted().engines
    }
    pub fn snapshot_source(&self) -> SnapshotSource {
        self.source.clone()
    }
    pub fn set_repaint_context(&self, ctx: &egui::Context) {
        *self
            .source
            .repaint
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
    }
    pub fn progress(&self) -> &InstallProgress {
        &self.progress
    }
    pub fn engine_progress(&self) -> &InstallProgress {
        &self.progress
    }
    pub fn is_busy(&self) -> bool {
        match &self.worker {
            Worker::Idle => false,
            Worker::Running(running) => !running.task.is_engine(),
            Worker::Unstarted | Worker::DrainingFor { .. } => true,
        }
    }
    pub fn engine_is_busy(&self) -> bool {
        !matches!(self.worker, Worker::Idle)
    }
    pub fn operation(&self) -> AddonOperation {
        self.operation_for(false)
    }
    pub fn engine_operation(&self) -> AddonOperation {
        self.operation_for(true)
    }
    fn operation_for(&self, engines: bool) -> AddonOperation {
        let (task, cancelling) = match &self.worker {
            Worker::Running(running) => (running.task, running.cancel.load(Ordering::Relaxed)),
            Worker::DrainingFor { next, .. } if !engines => {
                (next.task, next.cancel.load(Ordering::Relaxed))
            }
            Worker::DrainingFor { running, .. } => {
                (running.task, running.cancel.load(Ordering::Relaxed))
            }
            _ => return AddonOperation::None,
        };
        if task.is_engine() != engines {
            return AddonOperation::None;
        }
        match task {
            Task::Install | Task::EngineInstall if cancelling => AddonOperation::Cancelling,
            Task::Install | Task::EngineInstall => AddonOperation::Installing,
            Task::ReserveRemoval | Task::EngineReserveRemoval => AddonOperation::Removing,
            _ => AddonOperation::None,
        }
    }
    fn publish(&mut self, state: InstallationState) {
        self.publish_pair(Some(state), None);
    }
    fn publish_pair(&mut self, models: Option<InstallationState>, engines: Option<TrtEngineState>) {
        let mut current = self
            .source
            .shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(state) = models {
            if current.models.state != state {
                current.models = Arc::new(Snapshot {
                    generation: current.models.generation + 1,
                    state,
                });
            }
        }
        if let Some(state) = engines {
            if current.engines.state != state {
                current.engines = Arc::new(TrtEngineSnapshot {
                    generation: current.engines.generation + 1,
                    state,
                });
            }
        }
        self.source.shared.1.notify_all();
    }
    pub fn request_scan(&mut self) -> Result<(), String> {
        // A model demand must never rescan a settled model because only its
        // independent engine resource is Checking (notably during readd confirm).
        if !matches!(self.snapshot().state, InstallationState::Checking) {
            return Ok(());
        }
        let result = match &self.worker {
            Worker::Unstarted => self.start(Task::Startup),
            Worker::Idle => self.start(Task::Scan),
            Worker::Running(_) | Worker::DrainingFor { .. } => Ok(()),
        };
        if result.is_err() {
            self.publish(InstallationState::Missing);
        }
        result
    }
    pub fn request_engine_scan(&mut self) -> Result<(), String> {
        if !matches!(self.engine_snapshot().state, TrtEngineState::Checking) {
            return Ok(());
        }
        let result = match &self.worker {
            Worker::Unstarted => self.start(Task::Startup),
            Worker::Idle => self.start(Task::EngineScan),
            Worker::Running(_) | Worker::DrainingFor { .. } => Ok(()),
        };
        if let Err(message) = &result {
            self.publish_pair(
                None,
                Some(TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(
                    message.clone(),
                ))),
            );
        }
        result
    }
    pub fn rescan(&mut self) -> Result<(), String> {
        self.ensure_model_available(false)?;
        if matches!(self.snapshot().state, InstallationState::RemovalPending) {
            return Ok(());
        }
        self.start(Task::Scan)?;
        self.publish_pair(
            Some(InstallationState::Checking),
            Some(TrtEngineState::Checking),
        );
        Ok(())
    }
    pub fn start_install(&mut self) -> Result<(), String> {
        let task = match self.snapshot().state {
            InstallationState::RemovalPending => Task::Readd,
            InstallationState::Missing => Task::Install,
            InstallationState::Installed(_) => return Ok(()),
            InstallationState::Checking => {
                return Err("MangaJaNai verification is not complete".into());
            }
        };
        self.ensure_model_available(false)?;
        self.start(task)?;
        if matches!(task, Task::Readd) {
            self.publish(InstallationState::Checking);
        }
        Ok(())
    }
    pub fn start_remove(&mut self) -> Result<(), String> {
        self.ensure_model_available(true)?;
        self.start(Task::ReserveRemoval)?;
        self.publish_pair(
            Some(InstallationState::RemovalPending),
            Some(TrtEngineState::Unusable(
                TrtEngineUnavailable::RemovalPending,
            )),
        );
        Ok(())
    }
    pub fn start_engine_install(&mut self) -> Result<(), String> {
        self.ensure_idle()?;
        if !matches!(self.snapshot().state, InstallationState::Installed(_)) {
            return Err("Install MangaJaNai models before its TensorRT engines".into());
        }
        let task = match self.engine_snapshot().state {
            TrtEngineState::Usable(_) => return Ok(()),
            TrtEngineState::Checking => {
                return Err("MangaJaNai TensorRT verification is not complete".into());
            }
            TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending) => Task::EngineReadd,
            TrtEngineState::Unusable(_) => Task::EngineInstall,
        };
        self.start(task)?;
        if matches!(task, Task::EngineReadd) {
            self.publish_pair(None, Some(TrtEngineState::Checking));
        }
        Ok(())
    }
    pub fn start_engine_remove(&mut self) -> Result<(), String> {
        self.ensure_idle()?;
        self.start(Task::EngineReserveRemoval)?;
        self.publish_pair(
            None,
            Some(TrtEngineState::Unusable(
                TrtEngineUnavailable::RemovalPending,
            )),
        );
        Ok(())
    }
    pub fn cancel(&mut self) {
        match &self.worker {
            Worker::Running(running) if matches!(running.task, Task::Install) => {
                running.cancel.store(true, Ordering::Relaxed)
            }
            Worker::DrainingFor { next, .. } if matches!(next.task, Task::Install) => {
                next.cancel.store(true, Ordering::Relaxed)
            }
            _ => {}
        }
    }
    pub fn engine_cancel(&mut self) {
        if let Worker::Running(running) | Worker::DrainingFor { running, .. } = &self.worker {
            if matches!(running.task, Task::EngineInstall) {
                running.cancel.store(true, Ordering::Relaxed);
            }
        }
    }
    fn ensure_model_available(&self, removing: bool) -> Result<(), String> {
        match &self.worker {
            Worker::Idle => Ok(()),
            Worker::Running(running)
                if matches!(running.task, Task::EngineStartup | Task::EngineScan)
                    || (removing && running.task.is_engine()) =>
            {
                Ok(())
            }
            _ => Err("MangaJaNai addon worker is busy".into()),
        }
    }
    fn ensure_idle(&self) -> Result<(), String> {
        if matches!(self.worker, Worker::Idle) {
            Ok(())
        } else {
            Err("MangaJaNai addon worker is busy".into())
        }
    }
    fn start(&mut self, task: Task) -> Result<(), String> {
        let cancel = Arc::new(AtomicBool::new(false));
        if matches!(&self.worker, Worker::Running(running) if running.task.is_engine()) {
            if let Worker::Running(running) = &self.worker {
                // Transfer accepted work now, so closing the UI cannot lose a
                // removal reservation while engine I/O is still draining.
                running
                    .next
                    .send(ScheduledTask {
                        task,
                        cancel: cancel.clone(),
                    })
                    .map_err(|_| {
                        "MangaJaNai addon worker stopped before accepting the model operation"
                            .to_owned()
                    })?;
            }
            let Worker::Running(running) = std::mem::replace(&mut self.worker, Worker::Idle) else {
                unreachable!()
            };
            // Parent removal supersedes the dependent download. Superseded
            // verification may stop too; keep still-applicable engine results
            // when an ordinary model install/readd follows it.
            if (matches!(running.task, Task::EngineScan)
                && matches!(task, Task::ReserveRemoval | Task::Scan))
                || (matches!(task, Task::ReserveRemoval)
                    && matches!(running.task, Task::EngineInstall))
            {
                running.cancel.store(true, Ordering::Relaxed);
            }
            self.worker = Worker::DrainingFor {
                running,
                next: ScheduledTask { task, cancel },
            };
            return Ok(());
        }
        self.launch(task, cancel)
    }
    fn launch(&mut self, task: Task, cancel: Arc<AtomicBool>) -> Result<(), String> {
        let (tx, rx) = mpsc::sync_channel(8);
        let (next, requests) = mpsc::channel();
        let worker_cancel = cancel.clone();
        let root = self.root.clone();
        let engine_root = self.engine_root.clone();
        std::thread::Builder::new()
            .name("mangajanai-addon".into())
            .spawn(move || {
                run_worker_tasks(
                    ScheduledTask {
                        task,
                        cancel: worker_cancel,
                    },
                    &root,
                    &engine_root,
                    tx,
                    requests,
                );
            })
            .map_err(|e| format!("Start MangaJaNai worker: {e}"))?;
        self.worker = Worker::Running(Running {
            task,
            rx,
            cancel,
            next,
        });
        if task.is_install() {
            self.progress = InstallProgress::FetchingIndex;
        }
        Ok(())
    }
    pub fn poll(&mut self) -> Option<MangaAddonEvent> {
        if self.demand_rx.try_recv().is_ok() {
            if let Err(message) = self.request_scan() {
                return Some(MangaAddonEvent::Models(log_error(message)));
            }
        }
        if matches!(self.worker, Worker::Unstarted) {
            if let Err(message) = self.start(Task::Startup) {
                self.worker = Worker::Idle;
                self.publish_pair(
                    Some(InstallationState::Missing),
                    Some(TrtEngineState::Unusable(TrtEngineUnavailable::Missing)),
                );
                return Some(MangaAddonEvent::Models(log_error(message)));
            }
        }
        for _ in 0..16 {
            let running = match &self.worker {
                Worker::Running(running) | Worker::DrainingFor { running, .. } => running,
                _ => return None,
            };
            match running.rx.try_recv() {
                Ok(Message::Progress(progress)) => self.progress = progress,
                Ok(Message::ModelsReady(state)) => {
                    // End the model-owned phase before publishing readiness. The
                    // remaining work belongs only to engines, even on disconnect.
                    if let Worker::Running(running) = &mut self.worker {
                        running.task = match running.task {
                            Task::Startup => Task::EngineStartup,
                            Task::Scan => Task::EngineScan,
                            _ => unreachable!("model readiness belongs to a model scan"),
                        };
                    }
                    self.publish(state);
                }
                Ok(Message::Complete {
                    models,
                    engines,
                    event,
                }) => {
                    if let Some(event) = self.finish_running(models, engines, event) {
                        return Some(event);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let task = running.task;
                    let engine_state = TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(
                        "MangaJaNai worker stopped unexpectedly".into(),
                    ));
                    let (models, engines) = if task.is_engine() {
                        (None, Some(engine_state))
                    } else {
                        let state = if matches!(task, Task::ReserveRemoval) {
                            InstallationState::RemovalPending
                        } else {
                            InstallationState::Missing
                        };
                        (
                            Some(state),
                            matches!(task, Task::Startup | Task::Scan | Task::ReserveRemoval)
                                .then_some(engine_state),
                        )
                    };
                    let event = log_error("MangaJaNai worker stopped unexpectedly".into());
                    let event = if task.is_engine() {
                        MangaAddonEvent::Engines(event)
                    } else {
                        MangaAddonEvent::Models(event)
                    };
                    if let Some(event) = self.finish_running(models, engines, event) {
                        return Some(event);
                    }
                }
            }
        }
        None
    }
    fn finish_running(
        &mut self,
        models: Option<InstallationState>,
        engines: Option<TrtEngineState>,
        event: MangaAddonEvent,
    ) -> Option<MangaAddonEvent> {
        let previous = std::mem::replace(&mut self.worker, Worker::Idle);
        self.progress = InstallProgress::Idle;
        if let Worker::DrainingFor { running, next } = previous {
            // The accepted parent transition already owns these snapshots.
            // In particular an engine Installed result must not undo removal.
            if !matches!(next.task, Task::ReserveRemoval | Task::Scan) {
                self.publish_pair(models, engines);
            }
            // The same worker already owns the accepted command. This is only
            // UI bookkeeping; no new worker or I/O is started by receiving it.
            self.worker = Worker::Running(Running {
                task: next.task,
                cancel: next.cancel,
                rx: running.rx,
                next: running.next,
            });
            if next.task.is_install() {
                self.progress = InstallProgress::FetchingIndex;
            }
            // The displaced engine completion must not change the parent dialog
            // or emit a late Installed notification after removal was accepted.
            None
        } else {
            self.publish_pair(models, engines);
            Some(event)
        }
    }
}
impl Drop for MangaJaNaiAddon {
    fn drop(&mut self) {
        match &self.worker {
            Worker::Running(running) => running.cancel.store(true, Ordering::Relaxed),
            Worker::DrainingFor { running, next } => {
                running.cancel.store(true, Ordering::Relaxed);
                next.cancel.store(true, Ordering::Relaxed);
            }
            _ => {}
        }
    }
}

fn run_worker_tasks(
    mut request: ScheduledTask,
    root: &Path,
    engine_root: &Path,
    tx: mpsc::SyncSender<Message>,
    requests: mpsc::Receiver<ScheduledTask>,
) {
    loop {
        let started = std::time::Instant::now();
        let (models, engines, event) = run_owner_task(
            request.task,
            root,
            engine_root,
            &request.cancel,
            &|progress| {
                let _ = tx.try_send(Message::Progress(progress));
            },
            &|state| {
                let _ = tx.send(Message::ModelsReady(state));
            },
        );
        crate::perf::event(
            "addon",
            "mangajanai_operation",
            None,
            0,
            &[(
                "ms",
                serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
            )],
        );
        // A disconnected UI must not discard a command already accepted by this
        // worker (especially a removal reservation, which ignores cancellation).
        let _ = tx.send(Message::Complete {
            models,
            engines,
            event,
        });
        match requests.recv() {
            Ok(next) => request = next,
            Err(_) => break,
        }
    }
}

fn run_owner_task(
    task: Task,
    root: &Path,
    engine_root: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(InstallProgress),
    models_ready: &dyn Fn(InstallationState),
) -> (
    Option<InstallationState>,
    Option<TrtEngineState>,
    MangaAddonEvent,
) {
    if task.is_engine() {
        let result = match task {
            Task::EngineStartup => Ok(trt::startup(engine_root)),
            Task::EngineScan => Ok(trt::scan(
                engine_root,
                cancel,
                crate::addon::PackVerification::Sha256,
            )),
            Task::EngineReserveRemoval => trt::reserve_removal(engine_root)
                .map(|_| TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending)),
            Task::EngineReadd => trt::readd(engine_root, cancel),
            Task::EngineInstall => crate::addon::install_with_progress_for_kind(
                AddonKind::MangaJaNaiTrt,
                engine_root,
                &AddonKind::MangaJaNaiTrt.base_url(),
                cancel,
                progress,
            )
            .and_then(|_| {
                trt::require_usable(trt::scan(
                    engine_root,
                    &AtomicBool::new(false),
                    crate::addon::PackVerification::Sha256,
                ))
            }),
            _ => unreachable!(),
        };
        let (state, event) = match result {
            Ok(state) => {
                let event = if matches!(task, Task::EngineStartup | Task::EngineScan) {
                    AddonEvent::StatusChanged
                } else if matches!(task, Task::EngineReserveRemoval) {
                    AddonEvent::Removed
                } else {
                    AddonEvent::Installed {
                        model_id: trt::MODEL_ID.into(),
                    }
                };
                (state, event)
            }
            Err(message) => {
                let cancelled = message == AddonKind::MangaJaNaiTrt.cancelled();
                let reason = if matches!(task, Task::EngineReserveRemoval) {
                    TrtEngineUnavailable::RemovalPending
                } else if cancelled {
                    TrtEngineUnavailable::Missing
                } else {
                    TrtEngineUnavailable::Corrupt(message.clone())
                };
                let event = if cancelled {
                    AddonEvent::Cancelled
                } else {
                    log_error(message)
                };
                (TrtEngineState::Unusable(reason), event)
            }
        };
        return (None, Some(state), MangaAddonEvent::Engines(event));
    }
    // Also link pre-existing parent markers before startup consumes either pack.
    let linked = if matches!(task, Task::ReserveRemoval)
        || (matches!(task, Task::Startup)
            && marker(root)
                .and_then(|path| path.try_exists().map_err(|e| e.to_string()))
                .unwrap_or(false))
    {
        trt::reserve_removal(engine_root)
    } else {
        Ok(())
    };
    let (state, mut event) = run_task(task, root, cancel, progress);
    if let Err(message) = linked {
        event = log_error(message);
    }
    if matches!(task, Task::Startup | Task::Scan) {
        // Models become admissible before the separate engine check finishes.
        models_ready(state);
        let engines = if matches!(task, Task::Startup) {
            trt::startup(engine_root)
        } else {
            trt::scan(engine_root, cancel, crate::addon::PackVerification::Sha256)
        };
        return (None, Some(engines), MangaAddonEvent::Models(event));
    }
    let engines = matches!(task, Task::ReserveRemoval).then_some(TrtEngineState::Unusable(
        TrtEngineUnavailable::RemovalPending,
    ));
    (Some(state), engines, MangaAddonEvent::Models(event))
}

fn log_error(message: String) -> AddonEvent {
    crate::logger::log(format!("[MangaJaNai addon] {message}"));
    AddonEvent::Error { message }
}

fn run_task(
    task: Task,
    root: &Path,
    cancel: &AtomicBool,
    progress: &dyn Fn(InstallProgress),
) -> (InstallationState, AddonEvent) {
    let result = match task {
        Task::Startup => match startup(root) {
            Ok(state) => Ok(state),
            Err(crate::addon::StartupError::Check(message)) => {
                return (InstallationState::Missing, log_error(message));
            }
            Err(crate::addon::StartupError::Removal(message)) => Err(message),
        },
        Task::Scan => scan(root, cancel),
        Task::ReserveRemoval => reserve_removal(root),
        Task::Readd => readd(root, cancel),
        Task::EngineStartup
        | Task::EngineScan
        | Task::EngineInstall
        | Task::EngineReadd
        | Task::EngineReserveRemoval => {
            unreachable!("Engine task uses run_owner_task")
        }
        Task::Install => crate::addon::install_with_progress_for_kind(
            AddonKind::MangaJaNai,
            root,
            &AddonKind::MangaJaNai.base_url(),
            cancel,
            progress,
        )
        .and_then(|_| scan(root, &AtomicBool::new(false))),
    };
    match result {
        Ok(state) => {
            let event = match task {
                Task::Install | Task::Readd if matches!(state, InstallationState::Installed(_)) => {
                    AddonEvent::Installed {
                        model_id: MODEL_ID.into(),
                    }
                }
                Task::ReserveRemoval => AddonEvent::Removed,
                _ => AddonEvent::StatusChanged,
            };
            (state, event)
        }
        Err(message) => {
            let state = if matches!(task, Task::Startup | Task::ReserveRemoval) {
                InstallationState::RemovalPending
            } else {
                InstallationState::Missing
            };
            if message == AddonKind::MangaJaNai.cancelled() {
                (state, AddonEvent::Cancelled)
            } else {
                (state, log_error(message))
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
