//! MangaJaNai V1 pack contract and GUI-owned lifecycle.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use crate::addon::{AddonEvent, AddonKind, AddonOperation, FileKind, InstallProgress, ModelIndex};
use crate::ai::ModelKind;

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

/// Only constructed after every indexed file has been rehashed by the shared scanner.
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
    pub fn path(&self, kind: ModelKind) -> Option<&Path> {
        match &self.state {
            InstallationState::Installed(models) => models.path(kind),
            _ => None,
        }
    }
}

/// A scan demand is not an AI job queue. Consumers await readiness before
/// admitting a request, then keep exactly one immutable snapshot throughout it.
#[derive(Clone)]
pub struct SnapshotSource {
    shared: Arc<(std::sync::Mutex<Arc<Snapshot>>, std::sync::Condvar)>,
    demand: mpsc::SyncSender<()>,
    repaint: Arc<std::sync::Mutex<Option<egui::Context>>>,
}
#[derive(Clone)]
pub enum AdmissionSnapshot {
    Ready(Arc<Snapshot>),
    Preparing(SnapshotSource),
}
impl AdmissionSnapshot {
    pub fn capture(source: SnapshotSource) -> Self {
        let snapshot = source.snapshot();
        if matches!(snapshot.state, InstallationState::Checking) {
            Self::Preparing(source)
        } else {
            Self::Ready(snapshot)
        }
    }
    pub fn admit(
        &self,
        params: &crate::adjustment::AdjustParams,
        mode: crate::settings::AiFeatureMode,
        cancel: &AtomicBool,
    ) -> Option<Arc<Snapshot>> {
        match self {
            Self::Ready(snapshot) => Some(snapshot.clone()),
            Self::Preparing(source) => source.admit(params, mode, cancel),
        }
    }
}
impl SnapshotSource {
    pub fn snapshot(&self) -> Arc<Snapshot> {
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
    /// Worker only. Cancellation bounds the condvar wait, without lock polling.
    pub fn admit(
        &self,
        params: &crate::adjustment::AdjustParams,
        mode: crate::settings::AiFeatureMode,
        cancel: &AtomicBool,
    ) -> Option<Arc<Snapshot>> {
        let snapshot = self.snapshot();
        if params.manga_overlay().is_none()
            || mode == crate::settings::AiFeatureMode::Disabled
            || !matches!(snapshot.state, InstallationState::Checking)
        {
            return Some(snapshot);
        }
        self.request_scan();
        let (lock, changed) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        while matches!(state.state, InstallationState::Checking) {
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
        let (demand, _) = mpsc::sync_channel(1);
        Self {
            shared: Arc::new((
                std::sync::Mutex::new(Arc::new(snapshot)),
                std::sync::Condvar::new(),
            )),
            demand,
            repaint: Default::default(),
        }
    }
}

/// Read-only worker scan. Never consumes a removal marker (headless callers cannot delete).
fn scan(root: &Path, cancel: &AtomicBool) -> Result<InstallationState, String> {
    match crate::addon::scan_verified_pack(AddonKind::MangaJaNai, root, cancel)? {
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
    crate::addon::reject_links_for_kind(AddonKind::MangaJaNai, &path)?;
    Ok(path)
}

/// GUI startup worker only. Do not hash models when there is no marker.
fn startup(root: &Path) -> Result<InstallationState, String> {
    let pending = marker(root)?;
    if !pending
        .try_exists()
        .map_err(|e| format!("Check MangaJaNai removal: {e}"))?
    {
        return Ok(InstallationState::Checking);
    }
    // Keep the marker until all other files have been removed successfully.
    // A failed deletion stays reserved for the next startup; no recovery loop.
    for name in ["active.json", "active.json.tmp"] {
        remove_file(&root.join(name))?;
    }
    for name in ["packs", "downloads"] {
        crate::addon::remove_tree(AddonKind::MangaJaNai, &root.join(name))?;
    }
    remove_file(&pending)?;
    Ok(InstallationState::Missing)
}

fn remove_file(path: &Path) -> Result<(), String> {
    crate::addon::reject_links_for_kind(AddonKind::MangaJaNai, path)?;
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
    remove_file(&marker(root)?)?;
    scan(root, cancel)
}

#[derive(Clone, Copy)]
enum Task {
    Startup,
    StartupAndScan,
    Scan,
    Install,
    ReserveRemoval,
    Readd,
}
enum Message {
    Progress(InstallProgress),
    Complete {
        state: InstallationState,
        event: AddonEvent,
    },
}
struct Running {
    task: Task,
    rx: mpsc::Receiver<Message>,
    cancel: Arc<AtomicBool>,
}
enum Worker {
    Unstarted,
    Idle,
    Running(Running),
}

/// App owns exactly one of these. All I/O, including the startup marker check,
/// runs on its exclusive addon worker. UI methods only publish/capture values.
pub struct MangaJaNaiAddon {
    root: PathBuf,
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
            Self::new(addon_root())
        }
        #[cfg(test)]
        {
            // App::default-based headless tests must never consume a real profile's marker.
            let root = tempfile::tempdir().expect("MangaJaNai test profile");
            let mut owner = Self::new(root.path().to_owned());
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
    pub fn new(root: PathBuf) -> Self {
        let snapshot = Arc::new(Snapshot {
            generation: 0,
            state: InstallationState::Checking,
        });
        let (demand, demand_rx) = mpsc::sync_channel(1);
        let source = SnapshotSource {
            shared: Arc::new((
                std::sync::Mutex::new(snapshot.clone()),
                std::sync::Condvar::new(),
            )),
            demand,
            repaint: Default::default(),
        };
        Self {
            root,
            source,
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
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.source.snapshot()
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
    pub fn is_busy(&self) -> bool {
        !matches!(self.worker, Worker::Idle)
    }
    pub fn operation(&self) -> AddonOperation {
        match &self.worker {
            Worker::Running(running) => match running.task {
                Task::Install if running.cancel.load(Ordering::Relaxed) => {
                    AddonOperation::Cancelling
                }
                Task::Install => AddonOperation::Installing,
                Task::ReserveRemoval => AddonOperation::Removing,
                _ => AddonOperation::None,
            },
            _ => AddonOperation::None,
        }
    }
    fn publish(&mut self, state: InstallationState) {
        let mut current = self
            .source
            .shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if current.state != state {
            *current = Arc::new(Snapshot {
                generation: current.generation + 1,
                state,
            });
            self.source.shared.1.notify_all();
        }
    }

    /// Lazy full verification, requested by first use or the AI settings page.
    /// Repeated draws do not repeat a completed scan. Explicit rescan uses rescan().
    pub fn request_scan(&mut self) -> Result<(), String> {
        if !matches!(self.snapshot().state, InstallationState::Checking) {
            return Ok(());
        }
        let result = match &mut self.worker {
            Worker::Unstarted => self.start(Task::StartupAndScan),
            Worker::Idle => self.start(Task::Scan),
            Worker::Running(running) => {
                if matches!(running.task, Task::Startup) {
                    // The running startup only checks the removal marker. Keep
                    // this demand until its completion can start full verification.
                    running.task = Task::StartupAndScan;
                }
                Ok(())
            }
        };
        if result.is_err() {
            self.publish(InstallationState::Missing);
        }
        result
    }
    pub fn rescan(&mut self) -> Result<(), String> {
        self.ensure_idle()?;
        if matches!(self.snapshot().state, InstallationState::RemovalPending) {
            return Ok(());
        }
        self.start(Task::Scan)?;
        self.publish(InstallationState::Checking);
        Ok(())
    }
    pub fn start_install(&mut self) -> Result<(), String> {
        self.ensure_idle()?;
        let task = match self.snapshot().state {
            InstallationState::RemovalPending => Task::Readd,
            InstallationState::Missing => Task::Install,
            InstallationState::Installed(_) => return Ok(()),
            InstallationState::Checking => {
                return Err("MangaJaNai verification is not complete".into());
            }
        };
        self.start(task)?;
        if matches!(task, Task::Readd) {
            self.publish(InstallationState::Checking);
        }
        Ok(())
    }
    pub fn start_remove(&mut self) -> Result<(), String> {
        self.ensure_idle()?;
        self.start(Task::ReserveRemoval)?;
        // Old admitted snapshots retain the files; new requests stop using them now.
        self.publish(InstallationState::RemovalPending);
        Ok(())
    }
    pub fn cancel(&mut self) {
        if let Worker::Running(running) = &self.worker {
            if matches!(running.task, Task::Install) {
                running.cancel.store(true, Ordering::Relaxed);
            }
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
        let (tx, rx) = mpsc::sync_channel(8);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let root = self.root.clone();
        std::thread::Builder::new()
            .name("mangajanai-addon".into())
            .spawn(move || {
                let started = std::time::Instant::now();
                let (state, event) = run_task(task, &root, &worker_cancel, &|progress| {
                    let _ = tx.try_send(Message::Progress(progress));
                });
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
                // Receipt is the completion barrier. No I/O follows publication.
                let _ = tx.send(Message::Complete { state, event });
            })
            .map_err(|e| format!("Start MangaJaNai worker: {e}"))?;
        self.worker = Worker::Running(Running { task, rx, cancel });
        if matches!(task, Task::Install) {
            self.progress = InstallProgress::FetchingIndex;
        }
        Ok(())
    }
    /// Nonblocking GUI poll; starting up checks only the removal marker.
    pub fn poll(&mut self) -> Option<AddonEvent> {
        if self.demand_rx.try_recv().is_ok() {
            if let Err(message) = self.request_scan() {
                self.publish(InstallationState::Missing);
                return Some(log_error(message));
            }
        }
        if matches!(self.worker, Worker::Unstarted) {
            if let Err(message) = self.start(Task::Startup) {
                self.worker = Worker::Idle;
                self.publish(InstallationState::Missing);
                return Some(log_error(message));
            }
        }
        for _ in 0..16 {
            let Worker::Running(running) = &self.worker else {
                return None;
            };
            match running.rx.try_recv() {
                Ok(Message::Progress(progress)) => self.progress = progress,
                Ok(Message::Complete { state, event }) => {
                    let scan_after_startup = matches!(running.task, Task::StartupAndScan)
                        && matches!(state, InstallationState::Checking);
                    self.publish(state);
                    self.worker = Worker::Idle;
                    self.progress = InstallProgress::Idle;
                    if scan_after_startup {
                        if let Err(message) = self.start(Task::Scan) {
                            self.publish(InstallationState::Missing);
                            return Some(log_error(message));
                        }
                    }
                    return Some(event);
                }
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let state = if matches!(
                        running.task,
                        Task::Startup | Task::StartupAndScan | Task::ReserveRemoval
                    ) {
                        InstallationState::RemovalPending
                    } else {
                        InstallationState::Missing
                    };
                    self.publish(state);
                    self.worker = Worker::Idle;
                    self.progress = InstallProgress::Idle;
                    return Some(log_error("MangaJaNai worker stopped unexpectedly".into()));
                }
            }
        }
        None
    }
}
impl Drop for MangaJaNaiAddon {
    fn drop(&mut self) {
        if let Worker::Running(running) = &self.worker {
            running.cancel.store(true, Ordering::Relaxed);
        }
    }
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
        Task::Startup => startup(root),
        Task::StartupAndScan => startup(root).and_then(|state| {
            if matches!(state, InstallationState::Checking) {
                scan(root, cancel)
            } else {
                Ok(state)
            }
        }),
        Task::Scan => scan(root, cancel),
        Task::ReserveRemoval => reserve_removal(root),
        Task::Readd => readd(root, cancel),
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
            let state = if matches!(
                task,
                Task::Startup | Task::StartupAndScan | Task::ReserveRemoval
            ) {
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
mod tests;
