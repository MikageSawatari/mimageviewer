//! The worker owns registration files. UI calls only exchange small immutable snapshots.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use super::model_catalog::UserModelId;
use super::upscale::{PreparedModelFileIdentity, TileTensorContract};

mod inspection;
mod scanner;
mod storage;

#[derive(Debug, Clone)]
pub(crate) struct UserUpscaleModel {
    pub id: UserModelId,
    pub name: String,
    pub memo: String,
    pub path: PathBuf,
    pub tensors: TileTensorContract,
    pub file_identity: PreparedModelFileIdentity,
    pub unavailable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RegistryPhase {
    Loading,
    Ready,
    ReadOnly(String),
}

#[derive(Debug, Clone)]
pub(crate) struct InspectedModel {
    pub id: UserModelId,
    pub default_name: String,
    pub sha256: String,
    pub size: u64,
    pub tensors: TileTensorContract,
}

#[derive(Debug, Clone)]
pub(crate) enum RegistryOperation {
    Idle,
    Inspecting,
    Review(InspectedModel),
    Saving,
    Cancelling,
}

#[derive(Debug, Clone)]
pub(crate) struct UserRegistrySnapshot {
    pub revision: u64,
    pub phase: RegistryPhase,
    pub operation: RegistryOperation,
    pub items: Vec<UserUpscaleModel>,
}

#[derive(Debug)]
pub(crate) enum RegistryEvent {
    Published { deleted: Option<UserModelId> },
    Error(String),
    AlreadyRegistered(String),
    Cancelled,
}

enum Command {
    Inspect(PathBuf),
    Register(String, String),
    Rename(UserModelId, String, String),
    Delete(UserModelId),
    Cancel,
    Shutdown,
}

#[derive(Default)]
struct Cancellation {
    requested: AtomicBool,
    run: Mutex<Option<Arc<ort::session::RunOptions>>>,
}

impl Cancellation {
    fn check(&self) -> Result<(), String> {
        if self.requested.load(Ordering::Acquire) {
            Err("取消しました".into())
        } else {
            Ok(())
        }
    }

    fn request(&self) {
        self.requested.store(true, Ordering::Release);
        if let Some(run) = self.run.lock().unwrap().as_ref() {
            let _ = run.terminate();
        }
    }
}

struct Shared {
    snapshot: Mutex<Arc<UserRegistrySnapshot>>,
    events: Mutex<VecDeque<RegistryEvent>>,
    cancel: Cancellation,
    ctx: egui::Context,
}

impl Shared {
    fn transition(&self, f: impl FnOnce(&mut UserRegistrySnapshot), event: RegistryEvent) {
        let mut snapshot = self.snapshot.lock().unwrap();
        f(Arc::make_mut(&mut snapshot));
        self.events.lock().unwrap().push_back(event);
        drop(snapshot);
        self.ctx.request_repaint();
    }

    fn unavailable(&self, error: String) {
        self.transition(
            |state| {
                state.revision = state.revision.wrapping_add(1);
                state.phase = RegistryPhase::ReadOnly(error.clone());
                state.operation = RegistryOperation::Idle;
            },
            RegistryEvent::Published { deleted: None },
        );
        self.event(RegistryEvent::Error(format!(
            "モデルの登録表を読み込めません: {error}"
        )));
    }

    fn event(&self, event: RegistryEvent) {
        self.events.lock().unwrap().push_back(event);
        self.ctx.request_repaint();
    }

    fn update(&self, f: impl FnOnce(&mut UserRegistrySnapshot)) {
        let mut snapshot = self.snapshot.lock().unwrap();
        f(Arc::make_mut(&mut snapshot));
        drop(snapshot);
        self.ctx.request_repaint();
    }
}

/// One worker and one in-flight operation; no I/O, ORT call or join occurs on the UI thread.
pub(crate) struct UserUpscaleRegistry {
    shared: Arc<Shared>,
    sender: mpsc::Sender<Command>,
}

impl UserUpscaleRegistry {
    #[cfg(all(test, windows))]
    pub(crate) fn for_typing_test(snapshot: UserRegistrySnapshot) -> Self {
        let (sender, _) = mpsc::channel();
        Self {
            sender,
            shared: Arc::new(Shared {
                snapshot: Mutex::new(Arc::new(snapshot)),
                events: Mutex::new(VecDeque::new()),
                cancel: Cancellation::default(),
                ctx: egui::Context::default(),
            }),
        }
    }

    pub fn start(data_dir: PathBuf, ctx: egui::Context) -> Self {
        let shared = Arc::new(Shared {
            snapshot: Mutex::new(Arc::new(UserRegistrySnapshot {
                revision: 0,
                phase: RegistryPhase::Loading,
                operation: RegistryOperation::Idle,
                items: Vec::new(),
            })),
            events: Mutex::new(VecDeque::new()),
            cancel: Cancellation::default(),
            ctx,
        });
        let (sender, receiver) = mpsc::channel();
        let worker_shared = shared.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("user-upscale-registry".into())
            .spawn(move || {
                let stopped = worker_shared.clone();
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    worker(data_dir, receiver, worker_shared);
                }))
                .is_err()
                {
                    log::error!("user upscale registry worker stopped unexpectedly");
                    stopped
                        .unavailable("モデルの処理が停止しました。mIV を再起動してください".into());
                }
            })
        {
            shared.unavailable(error.to_string());
        }
        Self { shared, sender }
    }

    pub fn snapshot(&self) -> Arc<UserRegistrySnapshot> {
        self.shared.snapshot.lock().unwrap().clone()
    }

    /// Events and their projection are consumed together. Holding the projection
    /// guard through the event drain prevents pairing a deletion with older items.
    pub fn drain(&self) -> (Arc<UserRegistrySnapshot>, Vec<RegistryEvent>) {
        let snapshot = self.shared.snapshot.lock().unwrap();
        let events = self.shared.events.lock().unwrap().drain(..).collect();
        (snapshot.clone(), events)
    }

    #[cfg(test)]
    pub fn poll_event(&self) -> Option<RegistryEvent> {
        self.shared.events.lock().unwrap().pop_front()
    }

    fn submit(&self, command: Command, review: bool) -> Result<(), String> {
        {
            let mut state = self.shared.snapshot.lock().unwrap();
            if state.phase != RegistryPhase::Ready {
                return Err("モデルの登録表を利用できません".into());
            }
            if !matches!(
                (&state.operation, review),
                (RegistryOperation::Idle, false) | (RegistryOperation::Review(_), true)
            ) {
                return Err("モデルの処理が終わるまでお待ちください".into());
            }
            self.shared.cancel.requested.store(false, Ordering::Release);
            Arc::make_mut(&mut state).operation = if matches!(command, Command::Inspect(_)) {
                RegistryOperation::Inspecting
            } else {
                RegistryOperation::Saving
            };
        }
        self.sender.send(command).map_err(|_| {
            self.shared.update(|state| {
                state.phase = RegistryPhase::ReadOnly("モデルの処理を開始できません".into());
                state.operation = RegistryOperation::Idle;
            });
            "モデルの処理を開始できません".into()
        })
    }

    pub fn inspect(&self, path: PathBuf) -> Result<(), String> {
        self.submit(Command::Inspect(path), false)
    }

    pub fn register(&self, name: String, memo: String) -> Result<(), String> {
        storage::validate_text(&name, &memo)?;
        self.submit(Command::Register(name, memo), true)
    }

    pub fn rename(&self, id: UserModelId, name: String, memo: String) -> Result<(), String> {
        storage::validate_text(&name, &memo)?;
        self.submit(Command::Rename(id, name, memo), false)
    }

    pub fn delete(&self, id: UserModelId) -> Result<(), String> {
        self.submit(Command::Delete(id), false)
    }

    pub fn cancel(&self) {
        let active = {
            let mut state = self.shared.snapshot.lock().unwrap();
            if matches!(
                state.operation,
                RegistryOperation::Inspecting | RegistryOperation::Review(_)
            ) {
                Arc::make_mut(&mut state).operation = RegistryOperation::Cancelling;
                true
            } else {
                false
            }
        };
        if active {
            self.shared.cancel.request();
            let _ = self.sender.send(Command::Cancel);
        }
    }
}

impl Drop for UserUpscaleRegistry {
    fn drop(&mut self) {
        self.shared.cancel.request();
        let _ = self.sender.send(Command::Shutdown);
    }
}

fn publish(store: &storage::Store, shared: &Shared, deleted: Option<UserModelId>) {
    // File metadata stays on the worker, outside the short snapshot lock.
    let items = store.models();
    shared.transition(
        |state| {
            state.revision = state.revision.wrapping_add(1);
            state.items = items;
            state.phase = RegistryPhase::Ready;
            state.operation = RegistryOperation::Idle;
        },
        RegistryEvent::Published { deleted },
    );
}

fn worker(data_dir: PathBuf, receiver: mpsc::Receiver<Command>, shared: Arc<Shared>) {
    let mut store = match storage::Store::load(data_dir.join("models").join("user-upscale")) {
        Ok(store) => store,
        Err(error) => {
            shared.unavailable(error);
            return;
        }
    };
    publish(&store, &shared, None);
    let mut staged: Option<(tempfile::TempPath, InspectedModel)> = None;
    while let Ok(command) = receiver.recv() {
        let result = match command {
            Command::Inspect(path) => {
                let result = store.inspect(&path, &shared.cancel);
                match result {
                    Ok(storage::Inspection::Duplicate(name)) => {
                        let report = {
                            let mut state = shared.snapshot.lock().unwrap();
                            if matches!(state.operation, RegistryOperation::Inspecting) {
                                Arc::make_mut(&mut state).operation = RegistryOperation::Idle;
                                shared
                                    .events
                                    .lock()
                                    .unwrap()
                                    .push_back(RegistryEvent::AlreadyRegistered(name));
                                true
                            } else {
                                false
                            }
                        };
                        if report {
                            shared.ctx.request_repaint();
                        }
                        Ok(())
                    }
                    Ok(storage::Inspection::Model(path, model)) => {
                        let accepted = {
                            let mut state = shared.snapshot.lock().unwrap();
                            if shared.cancel.check().is_ok()
                                && matches!(state.operation, RegistryOperation::Inspecting)
                            {
                                Arc::make_mut(&mut state).operation =
                                    RegistryOperation::Review(model.clone());
                                true
                            } else {
                                false
                            }
                        };
                        if accepted {
                            shared.ctx.request_repaint();
                            staged = Some((path, model));
                            continue;
                        }
                        drop(path);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            }
            Command::Register(name, memo) => match staged.take() {
                Some((path, model)) => store
                    .register(path, model, name, memo)
                    .map(|_| publish(&store, &shared, None)),
                None => Err("検査済みのモデルがありません".into()),
            },
            Command::Rename(id, name, memo) => store
                .rename(id, name, memo)
                .map(|_| publish(&store, &shared, None)),
            Command::Delete(id) => store.delete(id).map(|_| publish(&store, &shared, Some(id))),
            Command::Cancel => {
                staged = None;
                shared.cancel.requested.store(false, Ordering::Release);
                shared.transition(
                    |state| state.operation = RegistryOperation::Idle,
                    RegistryEvent::Cancelled,
                );
                Ok(())
            }
            Command::Shutdown => break,
        };
        if let Err(error) = result {
            let report = {
                let mut state = shared.snapshot.lock().unwrap();
                if matches!(state.operation, RegistryOperation::Cancelling) {
                    false
                } else {
                    Arc::make_mut(&mut state).operation = RegistryOperation::Idle;
                    shared
                        .events
                        .lock()
                        .unwrap()
                        .push_back(RegistryEvent::Error(error.clone()));
                    true
                }
            };
            if report {
                log::warn!("user upscale registry: {error}");
                shared.ctx.request_repaint();
            }
        }
    }
    drop(staged);
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cpu_tests;

#[cfg(test)]
pub(crate) fn snapshot_for_test(name: &str) -> UserRegistrySnapshot {
    use super::model_catalog::ModelPrecision;
    UserRegistrySnapshot {
        revision: 1,
        phase: RegistryPhase::Ready,
        operation: RegistryOperation::Idle,
        items: vec![UserUpscaleModel {
            id: UserModelId([1; 16]),
            name: name.into(),
            memo: String::new(),
            path: PathBuf::from("unused-user-model.onnx"),
            tensors: TileTensorContract {
                scale: 2,
                tile_size: 192,
                input_precision: ModelPrecision::Fp32,
                output_precision: ModelPrecision::Fp32,
            },
            file_identity: PreparedModelFileIdentity {
                size: 1,
                modified: std::time::UNIX_EPOCH,
            },
            unavailable: None,
        }],
    }
}
