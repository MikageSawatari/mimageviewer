//! Light V6 pack contract and GUI-owned, asynchronous lifecycle.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};

use crate::addon::{
    AddonEvent, AddonKind, AddonOperation, FileKind, InstallProgress, ModelIndex, PackVerification,
};

pub const MODEL_ID: &str = "light-v6-colorize-v1";
pub const LICENSE: &str = "CC-BY-NC-SA-4.0";
pub const REMOVE_PENDING: &str = "REMOVE_PENDING";
const KIND: AddonKind = AddonKind::LightV6Colorize;
const MAX_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 600 * 1024 * 1024;
pub const MODEL_FILES: [&str; 1] = ["v6_generator.onnx"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Graph {
    Generator,
}
impl Graph {
    pub const ALL: [Self; 1] = [Self::Generator];
    pub fn filename(self) -> &'static str {
        "v6_generator.onnx"
    }
}

pub fn addon_root() -> PathBuf {
    crate::data_dir::get()
        .join("addons")
        .join("light-v6-colorize")
}
pub fn validate_index(index: &ModelIndex) -> Result<(), String> {
    if index.schema != 1 || index.model_id != MODEL_ID {
        return Err("Unsupported Light V6 Colorize index identity".into());
    }
    if index.files.len() != 3 {
        return Err("Light V6 Colorize requires one model file, LICENSE and NOTICE".into());
    }
    let mut names = HashSet::new();
    let mut total = 0u64;
    for file in &index.files {
        crate::addon::validate_name_for_kind(KIND, &file.name)?;
        crate::addon::validate_hash_for_kind(KIND, &file.sha256)?;
        let expected = if MODEL_FILES.contains(&file.name.as_str()) {
            FileKind::Model
        } else if file.name == "LICENSE" {
            FileKind::License
        } else if file.name == "NOTICE" {
            FileKind::Notice
        } else {
            return Err("Unexpected Light V6 Colorize filename".into());
        };
        if !names.insert(file.name.to_ascii_lowercase())
            || file.kind != expected
            || !file.parts.is_empty()
            || file.license != LICENSE
            || file.bytes == 0
            || file.bytes > MAX_FILE_BYTES
        {
            return Err(
                "Invalid Light V6 Colorize file kind, duplicate, parts, license or size".into(),
            );
        }
        total = total
            .checked_add(file.bytes)
            .ok_or("Light V6 Colorize size overflow")?;
    }
    if total > MAX_TOTAL_BYTES {
        return Err("Light V6 Colorize pack is too large".into());
    }
    Ok(())
}

/// Immutable paths from one verified pack. Cloning a snapshot never performs I/O.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledModels {
    pub model_id: String,
    pub bytes: u64,
    root: PathBuf,
}
impl InstalledModels {
    pub fn path(&self, graph: Graph) -> PathBuf {
        self.root.join(graph.filename())
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallationState {
    Checking,
    Installed(InstalledModels),
    Missing,
    RemovalPending,
}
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
                bytes: 0,
                root: PathBuf::from("light-v6-colorize-test-models"),
            }),
        }
    }

    pub fn path(&self, graph: Graph) -> Option<PathBuf> {
        match &self.state {
            InstallationState::Installed(models) => Some(models.path(graph)),
            _ => None,
        }
    }
}
#[derive(Clone)]
pub struct SnapshotSource {
    shared: Arc<(Mutex<Arc<Snapshot>>, Condvar)>,
    demand: mpsc::SyncSender<()>,
    repaint: Arc<Mutex<Option<egui::Context>>>,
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
        if let Some(ctx) = self
            .repaint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            ctx.request_repaint();
        }
    }
    /// Worker only. UI keeps polling the owner and never waits for the startup scan.
    pub fn wait_ready(&self, cancel: &AtomicBool) -> Option<Arc<Snapshot>> {
        self.request_scan();
        let (lock, changed) = &*self.shared;
        let mut snapshot = lock.lock().unwrap_or_else(|e| e.into_inner());
        while matches!(snapshot.state, InstallationState::Checking) {
            if cancel.load(Ordering::Acquire) {
                return None;
            }
            snapshot = changed
                .wait_timeout(snapshot, std::time::Duration::from_millis(100))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        (!cancel.load(Ordering::Acquire)).then(|| snapshot.clone())
    }
}

fn scan(
    root: &Path,
    cancel: &AtomicBool,
    verification: PackVerification,
) -> Result<InstallationState, String> {
    match crate::addon::scan_pack(KIND, root, cancel, verification)? {
        None => Ok(InstallationState::Missing),
        Some((index, pack)) => Ok(InstallationState::Installed(InstalledModels {
            model_id: index.model_id,
            bytes: index.files.iter().map(|f| f.bytes).sum(),
            root: pack,
        })),
    }
}
fn marker(root: &Path) -> Result<PathBuf, String> {
    let path = root.join(REMOVE_PENDING);
    crate::addon::reject_links_for_kind(KIND, root, &path)?;
    Ok(path)
}
fn remove_file(root: &Path, path: &Path) -> Result<(), String> {
    crate::addon::reject_links_for_kind(KIND, root, path)?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Remove Light V6 Colorize file: {e}")),
    }
}
fn startup(root: &Path) -> Result<InstallationState, crate::addon::StartupError> {
    let pending = marker(root).map_err(crate::addon::StartupError::Check)?;
    if !pending.try_exists().map_err(|e| {
        crate::addon::StartupError::Check(format!("Check Light V6 Colorize removal: {e}"))
    })? {
        return Ok(
            scan(root, &AtomicBool::new(false), PackVerification::FileSizes).unwrap_or_else(
                |message| {
                    crate::logger::log(format!(
                        "[Light V6 Colorize addon] Startup pack check: {message}"
                    ));
                    InstallationState::Missing
                },
            ),
        );
    }
    crate::addon::remove_installed_files(KIND, root)
        .map_err(crate::addon::StartupError::Removal)?;
    remove_file(root, &pending).map_err(crate::addon::StartupError::Removal)?;
    crate::addon::remove_empty_root(KIND, root);
    Ok(InstallationState::Missing)
}
fn reserve_removal(root: &Path) -> Result<InstallationState, String> {
    let pending = marker(root)?;
    std::fs::create_dir_all(root)
        .map_err(|e| format!("Create Light V6 Colorize directory: {e}"))?;
    std::fs::write(pending, b"1\n")
        .map_err(|e| format!("Reserve Light V6 Colorize removal: {e}"))?;
    Ok(InstallationState::RemovalPending)
}
fn readd(root: &Path, cancel: &AtomicBool) -> Result<InstallationState, String> {
    remove_file(root, &marker(root)?)?;
    scan(root, cancel, PackVerification::Sha256)
}
#[derive(Clone, Copy)]
enum Task {
    Startup,
    Scan,
    Install,
    ReserveRemoval,
    Readd,
}
enum Message {
    Progress(InstallProgress),
    Complete(InstallationState, AddonEvent),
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

/// One GUI owner and at most one worker. Removal is reserved for the next startup.
pub struct LightV6ColorizeAddon {
    root: PathBuf,
    source: SnapshotSource,
    demand_rx: mpsc::Receiver<()>,
    worker: Worker,
    progress: InstallProgress,
    #[cfg(test)]
    _test_root: Option<tempfile::TempDir>,
    #[cfg(test)]
    check_worker_spawn: fn() -> std::io::Result<()>,
}
impl Default for LightV6ColorizeAddon {
    fn default() -> Self {
        #[cfg(not(test))]
        {
            Self::new(addon_root())
        }
        #[cfg(test)]
        {
            let root = tempfile::tempdir().expect("Light V6 addon test root");
            let mut owner = Self::new(root.path().join("light-v6-colorize"));
            owner._test_root = Some(root);
            owner
        }
    }
}
impl LightV6ColorizeAddon {
    #[cfg(test)]
    pub(crate) fn queue_completion_for_test(&mut self, state: InstallationState) {
        assert!(!matches!(self.worker, Worker::Running(_)));
        assert!(matches!(self.snapshot().state, InstallationState::Checking));
        let (tx, rx) = mpsc::channel();
        tx.send(Message::Complete(state, AddonEvent::StatusChanged))
            .unwrap();
        self.worker = Worker::Running(Running {
            task: Task::Startup,
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
        });
    }
    /// An inert running installer for GUI admission tests; never spawns or downloads.
    #[cfg(test)]
    pub(crate) fn running_install_for_test(&mut self) -> Arc<AtomicBool> {
        let (_tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.worker = Worker::Running(Running {
            task: Task::Install,
            rx,
            cancel: cancel.clone(),
        });
        cancel
    }

    pub fn new(root: PathBuf) -> Self {
        let (demand, demand_rx) = mpsc::sync_channel(1);
        Self {
            root,
            source: SnapshotSource {
                shared: Arc::new((
                    Mutex::new(Arc::new(Snapshot {
                        generation: 0,
                        state: InstallationState::Checking,
                    })),
                    Condvar::new(),
                )),
                demand,
                repaint: Default::default(),
            },
            demand_rx,
            worker: Worker::Unstarted,
            progress: InstallProgress::Idle,
            #[cfg(test)]
            _test_root: None,
            #[cfg(test)]
            check_worker_spawn: || Ok(()),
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
            Worker::Running(r) => match r.task {
                Task::Install if r.cancel.load(Ordering::Relaxed) => AddonOperation::Cancelling,
                Task::Install => AddonOperation::Installing,
                Task::ReserveRemoval => AddonOperation::Removing,
                _ => AddonOperation::None,
            },
            _ => AddonOperation::None,
        }
    }
    #[cfg(test)]
    pub(crate) fn set_state_for_test(&mut self, state: InstallationState) {
        self.publish(state);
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
        }
        self.source.shared.1.notify_all();
    }
    pub fn request_scan(&mut self) -> Result<(), String> {
        if !matches!(self.snapshot().state, InstallationState::Checking) {
            return Ok(());
        }
        let result = match self.worker {
            Worker::Unstarted => self.start(Task::Startup),
            Worker::Idle => self.start(Task::Scan),
            Worker::Running(_) => Ok(()),
        };
        if result.is_err() {
            self.publish(InstallationState::Missing);
        }
        result
    }
    fn ensure_idle(&self) -> Result<(), String> {
        if matches!(self.worker, Worker::Idle) {
            Ok(())
        } else {
            Err("Light V6 Colorize addon worker is busy".into())
        }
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
                return Err("Light V6 Colorize verification is not complete".into());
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
        self.publish(InstallationState::RemovalPending);
        Ok(())
    }
    pub fn cancel(&mut self) {
        if let Worker::Running(r) = &self.worker {
            if matches!(r.task, Task::Install) {
                r.cancel.store(true, Ordering::Relaxed);
            }
        }
    }
    fn start(&mut self, task: Task) -> Result<(), String> {
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let root = self.root.clone();
        let source = self.source.clone();
        let (tx, rx) = mpsc::sync_channel(8);
        let result = self.spawn_worker(move || {
            let progress = |value| {
                let _ = tx.send(Message::Progress(value));
                if let Some(ctx) = source
                    .repaint
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                {
                    ctx.request_repaint();
                }
            };
            let (state, event) = run_task(task, &root, &worker_cancel, &progress);
            let _ = tx.send(Message::Complete(state, event));
            if let Some(ctx) = source
                .repaint
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
            {
                ctx.request_repaint();
            }
        });
        if let Err(error) = result {
            // A failed first spawn consumes Unstarted just like any terminal
            // worker result. Missing must never leave the owner busy forever.
            self.worker = Worker::Idle;
            return Err(format!("Start Light V6 Colorize worker: {error}"));
        }
        self.worker = Worker::Running(Running { task, rx, cancel });
        if matches!(task, Task::Install) {
            self.progress = InstallProgress::FetchingIndex;
        }
        Ok(())
    }
    fn spawn_worker(&self, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
        #[cfg(test)]
        (self.check_worker_spawn)()?;
        std::thread::Builder::new()
            .name("light-v6-colorize-addon".into())
            .spawn(work)
            .map(|_| ())
    }
    fn apply_message(&mut self, message: Message) -> Option<AddonEvent> {
        match message {
            Message::Progress(value) => {
                self.progress = value;
                None
            }
            Message::Complete(state, event) => {
                self.worker = Worker::Idle;
                self.progress = InstallProgress::Idle;
                self.publish(state);
                Some(event)
            }
        }
    }
    pub fn poll(&mut self) -> Option<AddonEvent> {
        if self.demand_rx.try_recv().is_ok() || matches!(self.worker, Worker::Unstarted) {
            if let Err(message) = self.request_scan() {
                return Some(log_error(message));
            }
        }
        for _ in 0..16 {
            let Worker::Running(running) = &self.worker else {
                return None;
            };
            let result = running.rx.try_recv();
            match result {
                Ok(message) => {
                    if let Some(event) = self.apply_message(message) {
                        return Some(event);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let state = if matches!(running.task, Task::ReserveRemoval) {
                        InstallationState::RemovalPending
                    } else {
                        InstallationState::Missing
                    };
                    self.worker = Worker::Idle;
                    self.progress = InstallProgress::Idle;
                    self.publish(state);
                    return Some(log_error(
                        "Light V6 Colorize worker stopped unexpectedly".into(),
                    ));
                }
            }
        }
        None
    }
}
impl Drop for LightV6ColorizeAddon {
    fn drop(&mut self) {
        if let Worker::Running(running) = &self.worker {
            running.cancel.store(true, Ordering::Relaxed);
        }
    }
}
fn log_error(message: String) -> AddonEvent {
    crate::logger::log(format!("[Light V6 Colorize addon] {message}"));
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
        Task::Scan => scan(root, cancel, PackVerification::Sha256),
        Task::ReserveRemoval => reserve_removal(root),
        Task::Readd => readd(root, cancel),
        Task::Install => crate::addon::install_with_progress_for_kind(
            KIND,
            root,
            &KIND.base_url(),
            cancel,
            progress,
        )
        .and_then(|_| scan(root, &AtomicBool::new(false), PackVerification::Sha256)),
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
            let event = if message == KIND.cancelled() {
                AddonEvent::Cancelled
            } else {
                log_error(message)
            };
            (state, event)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addon::{ModelFile, ModelPart};
    use sha2::{Digest, Sha256};
    fn fixture() -> (ModelIndex, Vec<Vec<u8>>) {
        let files: Vec<_> = MODEL_FILES
            .into_iter()
            .map(|name| (name, FileKind::Model))
            .chain([("LICENSE", FileKind::License), ("NOTICE", FileKind::Notice)])
            .collect();
        let bodies: Vec<_> = files
            .iter()
            .map(|(name, _)| format!("fake {name}").into_bytes())
            .collect();
        (
            ModelIndex {
                schema: 1,
                model_id: MODEL_ID.into(),
                files: files
                    .iter()
                    .zip(&bodies)
                    .map(|((name, kind), body)| ModelFile {
                        name: (*name).into(),
                        kind: *kind,
                        bytes: body.len() as u64,
                        sha256: format!("{:x}", Sha256::digest(body)),
                        license: LICENSE.into(),
                        parts: vec![],
                    })
                    .collect(),
            },
            bodies,
        )
    }
    fn write_pack(root: &Path) -> (ModelIndex, PathBuf) {
        let (index, bodies) = fixture();
        let pack = root.join("packs").join(MODEL_ID);
        std::fs::create_dir_all(&pack).unwrap();
        for (file, body) in index.files.iter().zip(bodies) {
            std::fs::write(pack.join(&file.name), body).unwrap();
        }
        std::fs::write(
            pack.join(KIND.index_name()),
            serde_json::to_vec(&index).unwrap(),
        )
        .unwrap();
        std::fs::write(pack.join("INSTALL_OK"), b"1\n").unwrap();
        std::fs::write(
            root.join("active.json"),
            serde_json::to_vec(&serde_json::json!({"schema":1,"model_id":MODEL_ID})).unwrap(),
        )
        .unwrap();
        (index, pack)
    }
    #[test]
    fn light_v6_index_rejects_identity_names_kinds_parts_license_hash_and_limits() {
        let (index, _) = fixture();
        validate_index(&index).unwrap();
        let mut variants = vec![];
        let mut c = index.clone();
        c.schema = 2;
        variants.push(c);
        let mut c = index.clone();
        c.model_id = "other".into();
        variants.push(c);
        let mut c = index.clone();
        c.files.pop();
        variants.push(c);
        let mut c = index.clone();
        let mut extra = c.files[0].clone();
        extra.name = "extra.onnx".into();
        c.files.push(extra);
        variants.push(c);
        let mut c = index.clone();
        c.files[0].name = "../v6_generator.onnx".into();
        variants.push(c);
        let mut c = index.clone();
        c.files[0].name = "V6_GENERATOR.ONNX".into();
        variants.push(c);
        let mut c = index.clone();
        c.files[1] = c.files[0].clone();
        variants.push(c);
        let mut c = index.clone();
        c.files[0].kind = FileKind::License;
        variants.push(c);
        let mut c = index.clone();
        c.files[0].license = "MIT".into();
        variants.push(c);
        let mut c = index.clone();
        c.files[0].sha256 = "00".into();
        variants.push(c);
        let mut c = index.clone();
        c.files[0].bytes = 0;
        variants.push(c);
        let mut c = index.clone();
        c.files[0].bytes = MAX_FILE_BYTES + 1;
        variants.push(c);
        let mut c = index.clone();
        c.files[0].bytes = MAX_FILE_BYTES;
        c.files[1].bytes = MAX_FILE_BYTES;
        variants.push(c);
        let mut c = index.clone();
        c.files[0].parts.push(ModelPart {
            name: "a.part".into(),
            bytes: 1,
            sha256: "0".repeat(64),
        });
        variants.push(c);
        for c in variants {
            assert!(validate_index(&c).is_err(), "{c:?}");
        }
    }
    #[test]
    fn light_v6_startup_checks_sizes_readd_checks_hashes_and_removal_waits_for_restart() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("light-v6");
        let (index, pack) = write_pack(&root);
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            startup(&root).unwrap(),
            InstallationState::Installed(_)
        ));
        let model = pack.join("v6_generator.onnx");
        std::fs::write(&model, vec![b'x'; index.files[0].bytes as usize]).unwrap();
        assert!(matches!(
            startup(&root).unwrap(),
            InstallationState::Installed(_)
        ));
        assert!(scan(&root, &cancel, PackVerification::Sha256).is_err());
        reserve_removal(&root).unwrap();
        assert!(model.exists());
        assert!(readd(&root, &cancel).is_err());
        assert!(!root.join(REMOVE_PENDING).exists());
        reserve_removal(&root).unwrap();
        let sibling = dir.path().join("other");
        std::fs::write(&sibling, b"keep").unwrap();
        assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
        assert!(!pack.exists());
        assert_eq!(std::fs::read(sibling).unwrap(), b"keep");
    }
    #[test]
    fn light_v6_startup_reserved_removal_removes_installed_root() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("addons/light-v6-colorize");
        let (index, _) = write_pack(&root);
        std::fs::write(root.join("active.json.tmp"), b"temporary").unwrap();
        let downloads = root.join("downloads").join(&index.model_id);
        let file = &index.files[0];
        let asset = file
            .parts
            .first()
            .map_or(file.name.as_str(), |part| part.name.as_str());
        std::fs::create_dir_all(&downloads).unwrap();
        std::fs::write(downloads.join(format!("{asset}.partial")), b"partial").unwrap();
        reserve_removal(&root).unwrap();
        assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
        assert!(!root.exists());
        assert!(root.parent().unwrap().is_dir());
    }

    #[test]
    fn light_v6_startup_reserved_removal_removes_uninstalled_root() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("addons/light-v6-colorize");
        reserve_removal(&root).unwrap();
        assert!(root.join(REMOVE_PENDING).is_file());
        assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
        assert!(!root.exists());
        assert!(root.parent().unwrap().is_dir());
    }

    #[test]
    fn light_v6_startup_reserved_removal_keeps_unknown_root_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("addons/light-v6-colorize");
        write_pack(&root);
        std::fs::write(root.join("unknown"), b"keep").unwrap();
        let pack = std::fs::read_dir(root.join("packs"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        std::fs::write(pack.join("memo.txt"), b"user").unwrap();
        std::fs::create_dir_all(root.join("downloads")).unwrap();
        std::fs::write(root.join("downloads/partial"), b"user").unwrap();
        reserve_removal(&root).unwrap();
        assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
        assert!(root.is_dir());
        assert_eq!(std::fs::read(root.join("unknown")).unwrap(), b"keep");
        assert!(!root.join(REMOVE_PENDING).exists());
        assert_eq!(std::fs::read(pack.join("memo.txt")).unwrap(), b"user");
        let names: Vec<_> = std::fs::read_dir(&pack)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("memo.txt")]);
        assert_eq!(
            std::fs::read(root.join("downloads/partial")).unwrap(),
            b"user"
        );
        assert!(!root.join("active.json").exists());
    }

    #[cfg(windows)]
    #[test]
    fn light_v6_startup_reserved_removal_through_parent_junction_removes_only_root() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("keep"), b"keep").unwrap();
        let link = temp.path().join("link");
        let _junction = crate::addon::TestJunction::new(&link, &real);
        let root = link.join("data/addons/light-v6-colorize");
        for installed in [false, true] {
            if installed {
                write_pack(&root);
            }
            reserve_removal(&root).unwrap();
            assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
            assert!(!root.exists());
            assert!(!real.join("data/addons/light-v6-colorize").exists());
            assert!(real.join("data/addons").is_dir());
            assert!(std::fs::symlink_metadata(&link).is_ok());
            assert_eq!(std::fs::read(real.join("keep")).unwrap(), b"keep");
        }
    }

    #[cfg(windows)]
    #[test]
    fn light_v6_startup_root_junction_refuses_reserved_removal_and_preserves_target() {
        let temp = tempfile::tempdir().unwrap();
        let outside = temp.path().join("outside");
        write_pack(&outside);
        std::fs::write(outside.join("keep"), b"keep").unwrap();
        reserve_removal(&outside).unwrap();
        let root = temp.path().join("root");
        let _junction = crate::addon::TestJunction::new(&root, &outside);
        assert!(matches!(
            startup(&root),
            Err(crate::addon::StartupError::Check(_))
        ));
        assert!(reserve_removal(&root).is_err());
        assert!(outside.join(REMOVE_PENDING).is_file());
        assert!(outside.join("active.json").is_file());
        assert!(outside.join("packs").is_dir());
        assert_eq!(std::fs::read(outside.join("keep")).unwrap(), b"keep");
        assert!(std::fs::symlink_metadata(&root).is_ok());
    }

    #[test]
    fn light_v6_startup_rejects_missing_sentinel_and_size_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let (index, pack) = write_pack(dir.path());
        let model = pack.join(&index.files[0].name);
        let original = std::fs::read(&model).unwrap();
        std::fs::write(&model, b"x").unwrap();
        assert_eq!(startup(dir.path()).unwrap(), InstallationState::Missing);
        std::fs::write(&model, original).unwrap();
        assert!(matches!(
            startup(dir.path()).unwrap(),
            InstallationState::Installed(_)
        ));
        std::fs::remove_file(pack.join("INSTALL_OK")).unwrap();
        assert_eq!(startup(dir.path()).unwrap(), InstallationState::Missing);
    }

    #[test]
    fn light_v6_generic_owner_cannot_remove_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let (_, pack) = write_pack(dir.path());
        std::fs::write(dir.path().join("keep"), b"keep").unwrap();
        reserve_removal(dir.path()).unwrap();
        let mut owner = crate::addon::ModelAddon::new_for_kind(KIND, dir.path().to_owned());
        assert_eq!(
            owner.start_remove().unwrap_err(),
            "Use the GUI Light V6 Colorize addon owner"
        );
        assert!(dir.path().join("active.json").exists());
        assert!(dir.path().join(REMOVE_PENDING).exists());
        assert!(pack.join("INSTALL_OK").exists());
        assert_eq!(std::fs::read(dir.path().join("keep")).unwrap(), b"keep");
    }

    #[test]
    fn light_v6_generic_owner_cannot_install() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("light-v6-colorize");
        let mut owner = crate::addon::ModelAddon::new_for_kind(KIND, root.clone());
        assert_eq!(
            owner.start_install().unwrap_err(),
            "Use the GUI Light V6 Colorize addon owner"
        );
        assert!(!root.exists());
    }
    #[test]
    fn light_v6_startup_spawn_failure_is_terminal_and_not_retried_by_poll_or_demand() {
        use std::sync::atomic::AtomicUsize;
        static SPAWNS: AtomicUsize = AtomicUsize::new(0);
        fn fail_spawn() -> std::io::Result<()> {
            SPAWNS.fetch_add(1, Ordering::Relaxed);
            Err(std::io::Error::other("injected spawn failure"))
        }

        // No directory is created and no worker body can run in this test.
        let mut owner = LightV6ColorizeAddon::new(PathBuf::from("unused-light-v6-test-root"));
        owner.check_worker_spawn = fail_spawn;
        let source = owner.snapshot_source();
        assert!(owner.is_busy());
        assert!(matches!(owner.poll(), Some(AddonEvent::Error { message })
            if message.contains("injected spawn failure")));
        let failed = owner.snapshot();
        assert_eq!(failed.state, InstallationState::Missing);
        assert!(matches!(owner.worker, Worker::Idle));
        assert!(matches!(owner.progress(), InstallProgress::Idle));
        assert!(!owner.is_busy());
        for _ in 0..3 {
            assert!(owner.poll().is_none());
            source.request_scan();
            assert!(owner.poll().is_none());
            owner.request_scan().unwrap();
            assert!(Arc::ptr_eq(&failed, &owner.snapshot()));
            assert!(!owner.is_busy());
        }
        assert_eq!(SPAWNS.load(Ordering::Relaxed), 1);

        // A caller that explicitly asks for the first scan gets the same
        // terminal state; failure cannot strand Unstarted outside poll().
        let mut direct = LightV6ColorizeAddon::new(PathBuf::from("unused-light-v6-test-root"));
        direct.check_worker_spawn = fail_spawn;
        assert!(direct.request_scan().is_err());
        assert_eq!(direct.snapshot().state, InstallationState::Missing);
        assert!(!direct.is_busy());
        assert!(direct.poll().is_none());
        assert_eq!(SPAWNS.load(Ordering::Relaxed), 2);

        // Explicit later operations keep their prior snapshot when spawning
        // fails; none publishes Checking or a removal reservation prematurely.
        for task in [Task::Scan, Task::Install, Task::Readd, Task::ReserveRemoval] {
            let state = if matches!(task, Task::Readd) {
                InstallationState::RemovalPending
            } else {
                InstallationState::Missing
            };
            direct.publish(state);
            let previous = direct.snapshot();
            let result = match task {
                Task::Scan => direct.rescan(),
                Task::Install | Task::Readd => direct.start_install(),
                Task::ReserveRemoval => direct.start_remove(),
                Task::Startup => unreachable!(),
            };
            assert!(result.is_err());
            assert!(Arc::ptr_eq(&previous, &direct.snapshot()));
            assert!(matches!(direct.progress(), InstallProgress::Idle));
            assert!(!direct.is_busy());
            assert!(direct.poll().is_none());
        }
        assert_eq!(SPAWNS.load(Ordering::Relaxed), 6);
    }

    fn wait(owner: &mut LightV6ColorizeAddon) -> AddonEvent {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        if let Some(event) = owner.poll() {
            return event;
        }
        loop {
            let Worker::Running(running) = &owner.worker else {
                panic!("Light V6 addon worker is not running");
            };
            let message = running
                .rx
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("Light V6 addon worker did not complete");
            if let Some(event) = owner.apply_message(message) {
                return event;
            }
        }
    }
    #[test]
    fn light_v6_owner_publishes_immutable_snapshots_and_keeps_removal_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let (_, pack) = write_pack(dir.path());
        let mut owner = LightV6ColorizeAddon::new(dir.path().to_owned());
        let initial = owner.snapshot();
        assert_eq!(initial.state, InstallationState::Checking);
        assert!(matches!(wait(&mut owner), AddonEvent::StatusChanged));
        let installed = owner.snapshot();
        assert!(matches!(installed.state, InstallationState::Installed(_)));
        assert_eq!(initial.state, InstallationState::Checking);
        owner.request_scan().unwrap();
        assert!(!owner.is_busy());
        assert!(Arc::ptr_eq(&installed, &owner.snapshot()));
        owner.start_remove().unwrap();
        assert_eq!(owner.snapshot().state, InstallationState::RemovalPending);
        assert!(owner.start_install().is_err());
        assert!(owner.rescan().is_err());
        assert!(matches!(installed.state, InstallationState::Installed(_)));
        assert!(matches!(wait(&mut owner), AddonEvent::Removed));
        assert!(pack.exists());
        owner.start_install().unwrap();
        assert_eq!(owner.snapshot().state, InstallationState::Checking);
        assert!(matches!(wait(&mut owner), AddonEvent::Installed { .. }));
        assert!(matches!(
            owner.snapshot().state,
            InstallationState::Installed(_)
        ));
        assert!(!dir.path().join(REMOVE_PENDING).exists());
        assert!(owner.snapshot().generation > installed.generation);
    }
    #[test]
    fn light_v6_verification_reads_every_model_license_and_notice() {
        let dir = tempfile::tempdir().unwrap();
        let (index, pack) = write_pack(dir.path());
        let (_, bodies) = fixture();
        let cancel = AtomicBool::new(false);
        for (file, body) in index.files.iter().zip(bodies) {
            let path = pack.join(&file.name);
            std::fs::write(&path, vec![b'x'; body.len()]).unwrap();
            assert!(matches!(
                startup(dir.path()).unwrap(),
                InstallationState::Installed(_)
            ));
            assert!(
                scan(dir.path(), &cancel, PackVerification::Sha256).is_err(),
                "{} hash",
                file.name
            );
            std::fs::write(&path, body).unwrap();
        }
        reserve_removal(dir.path()).unwrap();
        assert!(matches!(
            scan(dir.path(), &cancel, PackVerification::Sha256).unwrap(),
            InstallationState::Installed(_)
        ));
        assert!(dir.path().join(REMOVE_PENDING).exists());
    }
    #[test]
    fn light_v6_worker_readiness_wait_observes_cancellation() {
        let dir = tempfile::tempdir().unwrap();
        let owner = LightV6ColorizeAddon::new(dir.path().to_owned());
        assert!(
            owner
                .snapshot_source()
                .wait_ready(&AtomicBool::new(true))
                .is_none()
        );
    }
    #[cfg(windows)]
    #[test]
    fn light_v6_startup_parent_junction_allows_missing_installed_and_reserved_removal() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        std::fs::create_dir(&real).unwrap();
        std::fs::write(real.join("keep"), b"keep").unwrap();
        let link = temp.path().join("link");
        let _junction = crate::addon::TestJunction::new(&link, &real);
        let root = link.join("data/addons/light-v6-colorize");
        let cancel = AtomicBool::new(false);
        let (state, event) = run_task(Task::Startup, &root, &cancel, &|_| {});
        assert_eq!(state, InstallationState::Missing);
        assert!(matches!(event, AddonEvent::StatusChanged));
        let (_, pack) = write_pack(&root);
        assert!(matches!(
            startup(&root).unwrap(),
            InstallationState::Installed(_)
        ));
        reserve_removal(&root).unwrap();
        assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
        assert!(!pack.exists());
        assert!(!root.join(REMOVE_PENDING).exists());
        assert_eq!(std::fs::read(real.join("keep")).unwrap(), b"keep");
    }

    #[cfg(windows)]
    #[test]
    fn light_v6_startup_marker_check_failure_is_missing_but_failed_confirmed_removal_stays_pending()
    {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("data/addons/light-v6-colorize");
        write_pack(&root);
        let outside = temp.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("keep"), b"keep").unwrap();
        let cancel = AtomicBool::new(false);
        {
            let _junction = crate::addon::TestJunction::new(&root.join(REMOVE_PENDING), &outside);
            assert!(matches!(
                startup(&root),
                Err(crate::addon::StartupError::Check(_))
            ));
            let (state, event) = run_task(Task::Startup, &root, &cancel, &|_| {});
            assert_eq!(state, InstallationState::Missing);
            assert!(matches!(event, AddonEvent::Error { .. }));
            let (state, event) = run_task(Task::ReserveRemoval, &root, &cancel, &|_| {});
            assert_eq!(state, InstallationState::RemovalPending);
            assert!(matches!(event, AddonEvent::Error { .. }));
        }
        reserve_removal(&root).unwrap();
        let _junction = crate::addon::TestJunction::new(&root.join("downloads"), &outside);
        assert!(matches!(
            startup(&root),
            Err(crate::addon::StartupError::Removal(_))
        ));
        let (state, event) = run_task(Task::Startup, &root, &cancel, &|_| {});
        assert_eq!(state, InstallationState::RemovalPending);
        assert!(matches!(event, AddonEvent::Error { .. }));
        assert!(root.join(REMOVE_PENDING).exists());
        assert_eq!(std::fs::read(outside.join("keep")).unwrap(), b"keep");
    }

    #[test]
    fn light_v6_startup_disconnect_is_missing_and_reserve_removal_disconnect_stays_pending() {
        for task in [Task::Startup, Task::ReserveRemoval] {
            let temp = tempfile::tempdir().unwrap();
            let mut owner = LightV6ColorizeAddon::new(temp.path().to_owned());
            let (tx, rx) = mpsc::sync_channel(8);
            owner.worker = Worker::Running(Running {
                task,
                rx,
                cancel: Arc::new(AtomicBool::new(false)),
            });
            drop(tx);
            assert!(matches!(owner.poll(), Some(AddonEvent::Error { .. })));
            let expected = if matches!(task, Task::Startup) {
                InstallationState::Missing
            } else {
                InstallationState::RemovalPending
            };
            assert_eq!(owner.snapshot().state, expected);
        }
    }
}
