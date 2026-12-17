//! One process-owned serial writer. The UI only enqueues and polls notifications.
use super::{
    model::{LoopAnimDoc, LoopAnimSource},
    store,
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};
pub(crate) const SAVE_FAILURE: &str =
    "作業を保存できませんでした。最後に保存できた時点より後の変更は、この画面を閉じると失われます";
type Reply = mpsc::Sender<Result<Option<LoopAnimDoc>, store::DraftReadError>>;
#[derive(Clone)]
enum Mutation {
    Save(Arc<LoopAnimDoc>, Arc<AtomicBool>),
    Delete,
}
enum ReadBasis {
    Stored,
    Pending(Mutation),
}
enum Command {
    Mutate(String, Mutation),
    Read(String, LoopAnimSource, ReadBasis, Reply),
}
#[derive(Default)]
struct State {
    queue: VecDeque<Command>,
    active: bool,
    closed: bool,
}
struct Shared {
    state: Mutex<State>,
    ready: Condvar,
    errors: Mutex<mpsc::Receiver<String>>,
    repaint: Mutex<Option<egui::Context>>,
}
#[derive(Clone)]
pub(crate) struct LoopAnimDraftWriter(Arc<Shared>);
pub(crate) struct LoopAnimDraftProcessOwner {
    writer: LoopAnimDraftWriter,
    thread: Option<JoinHandle<()>>,
}
impl LoopAnimDraftProcessOwner {
    pub(crate) fn start(data: PathBuf) -> Result<Self, String> {
        Self::start_after(data, || {})
    }
    fn start_after(data: PathBuf, before: impl FnOnce() + Send + 'static) -> Result<Self, String> {
        let (errors, rx) = mpsc::channel();
        let writer = LoopAnimDraftWriter(Arc::new(Shared {
            state: Mutex::new(State::default()),
            ready: Condvar::new(),
            errors: Mutex::new(rx),
            repaint: Mutex::new(None),
        }));
        let worker = writer.clone();
        let thread = std::thread::Builder::new()
            .name("loop-anim-drafts".into())
            .spawn(move || {
                before();
                worker.run(data, errors)
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            writer,
            thread: Some(thread),
        })
    }
    #[cfg(test)]
    pub(crate) fn paused(data: PathBuf) -> (Self, mpsc::Sender<()>) {
        let (tx, rx) = mpsc::channel();
        (
            Self::start_after(data, move || {
                let _ = rx.recv();
            })
            .unwrap(),
            tx,
        )
    }
    pub(crate) fn client(&self) -> LoopAnimDraftWriter {
        self.writer.clone()
    }
    pub(crate) fn shutdown_and_join(&mut self) {
        self.writer.retire();
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                crate::logger::log("loop_anim: draft writer panicked");
            }
        }
    }
}
impl Drop for LoopAnimDraftProcessOwner {
    fn drop(&mut self) {
        self.shutdown_and_join();
    }
}
impl LoopAnimDraftWriter {
    pub(crate) fn set_repaint_context(&self, ctx: egui::Context) {
        *self.0.repaint.lock().unwrap() = Some(ctx);
    }
    pub(crate) fn is_busy(&self) -> bool {
        let state = self.0.state.lock().unwrap();
        state.active || !state.queue.is_empty()
    }
    pub(crate) fn retire(&self) {
        self.0.state.lock().unwrap().closed = true;
        self.0.ready.notify_all();
    }
    fn mutate(&self, key: String, value: Mutation) -> Result<(), String> {
        let mut state = self.0.state.lock().unwrap();
        if state.closed {
            return Err("アプリを終了しています".into());
        }
        // A queued Read retains the pending value even if its preceding write
        // finishes (or fails) before it runs. Later mutations refresh that value.
        for command in &mut state.queue {
            if let Command::Read(read_key, _, basis, _) = command {
                if read_key == &key {
                    *basis = ReadBasis::Pending(value.clone());
                }
            }
        }
        if let Some(command) = state
            .queue
            .iter_mut()
            .find(|c| matches!(c,Command::Mutate(k,_) if k==&key))
        {
            *command = Command::Mutate(key, value);
        } else {
            state.queue.push_back(Command::Mutate(key, value));
        }
        self.0.ready.notify_one();
        Ok(())
    }
    pub(crate) fn save(
        &self,
        key: String,
        doc: Arc<LoopAnimDoc>,
        notice: Arc<AtomicBool>,
    ) -> Result<(), String> {
        self.mutate(key, Mutation::Save(doc, notice))
    }
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Delete shares the serial queue; reset persists its empty document"
        )
    )]
    pub(crate) fn delete(&self, key: String) -> Result<(), String> {
        self.mutate(key, Mutation::Delete)
    }
    pub(crate) fn read(
        &self,
        key: String,
        source: LoopAnimSource,
    ) -> Result<mpsc::Receiver<Result<Option<LoopAnimDoc>, store::DraftReadError>>, String> {
        let (tx, rx) = mpsc::channel();
        let mut state = self.0.state.lock().unwrap();
        if state.closed {
            return Err("アプリを終了しています".into());
        }
        let basis = state
            .queue
            .iter()
            .find_map(|command| match command {
                Command::Mutate(pending_key, value) if pending_key == &key => Some(value.clone()),
                _ => None,
            })
            .map_or(ReadBasis::Stored, ReadBasis::Pending);
        state.queue.push_back(Command::Read(key, source, basis, tx));
        self.0.ready.notify_one();
        Ok(rx)
    }
    pub(crate) fn errors(&self) -> Vec<String> {
        self.0.errors.lock().unwrap().try_iter().collect()
    }
    fn run(&self, data: PathBuf, errors: mpsc::Sender<String>) {
        loop {
            let command = {
                let mut state = self.0.state.lock().unwrap();
                while state.queue.is_empty() && !state.closed {
                    state = self.0.ready.wait(state).unwrap();
                }
                let Some(command) = state.queue.pop_front() else {
                    break;
                };
                state.active = true;
                command
            };
            match command {
                Command::Mutate(key, value) => {
                    let result = match &value {
                        Mutation::Save(doc, _) => store::save_draft(&data, &key, doc),
                        Mutation::Delete => store::delete_draft(&data, &key),
                    };
                    if let Err(error) = result {
                        crate::logger::log(format!("loop_anim: draft write failed: {error}"));
                        if let Mutation::Save(_, once) = value {
                            if !once.swap(true, Ordering::Relaxed) {
                                let _ = errors.send(SAVE_FAILURE.into());
                            }
                        }
                    }
                }
                Command::Read(key, source, basis, reply) => {
                    let pending = {
                        let state = self.0.state.lock().unwrap();
                        state
                            .queue
                            .iter()
                            .find_map(|c| match c {
                                Command::Mutate(k, v) if k == &key => Some(v.clone()),
                                _ => None,
                            })
                            .or_else(|| match basis {
                                ReadBasis::Stored => None,
                                ReadBasis::Pending(value) => Some(value),
                            })
                    };
                    let result = match pending {
                        Some(Mutation::Save(doc, _)) => doc
                            .to_draft_json()
                            .and_then(|json| LoopAnimDoc::from_draft_json(&json, source))
                            .map(Some)
                            .map_err(|e| store::DraftReadError::Invalid(e.to_string())),
                        Some(Mutation::Delete) => Ok(None),
                        None => store::read_draft(&data, &key, source),
                    };
                    let _ = reply.send(result);
                }
            }
            self.0.state.lock().unwrap().active = false;
            if let Some(ctx) = &*self.0.repaint.lock().unwrap() {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        }
    }
}

#[cfg(test)]
mod tests;
