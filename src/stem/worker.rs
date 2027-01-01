//! The single, lazy separation worker. The mailbox contains only the latest job.
use super::{
    StemData, StemError, StemMode,
    model::{FourPartModel, StemModel, VocalModel},
    store::StemKey,
};
use crate::video::normalize_scanner::NormalizeScanProgress;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub(crate) struct StemWork {
    pub started_at: Instant,
    pub id: u64,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<NormalizeScanProgress>,
    pub rx: mpsc::Receiver<(u64, Result<(StemKey, Arc<StemData>), StemError>)>,
}

pub(crate) struct StemWorkRequest {
    pub source: PathBuf,
    pub stream: usize,
    pub mode: StemMode,
    pub model_path: PathBuf,
    pub version: String,
    pub wake: Arc<crate::video::VideoUiWake>,
    pub activity: Box<dyn FnOnce() -> crate::app::LocalAiActivityLease + Send>,
}

struct Job {
    id: u64,
    request: StemWorkRequest,
    cancel: Arc<AtomicBool>,
    progress: Arc<NormalizeScanProgress>,
    tx: mpsc::Sender<(u64, Result<(StemKey, Arc<StemData>), StemError>)>,
}

pub(super) type ModelLoader =
    Box<dyn FnMut(&Path, StemMode) -> Result<Box<dyn StemModel>, StemError> + Send>;

#[derive(Default)]
pub(crate) struct StemWorker {
    next_id: u64,
    mailbox: Option<(Arc<Mutex<Option<Job>>>, crossbeam_channel::Sender<()>)>,
    #[cfg(test)]
    test_loader: Option<ModelLoader>,
}

impl StemWorker {
    #[cfg(test)]
    pub(crate) fn is_started_for_test(&self) -> bool {
        self.mailbox.is_some()
    }
    #[cfg(test)]
    pub(crate) fn use_fake_model_for_test(&mut self) {
        self.test_loader = Some(Box::new(|_, mode| {
            Ok(Box::new(super::test_support::FakeModel(mode)))
        }));
    }
    #[cfg(test)]
    pub(crate) fn block_model_load_for_test(
        &mut self,
    ) -> (mpsc::Receiver<StemMode>, mpsc::Sender<()>) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        self.test_loader = Some(Box::new(move |_, mode| {
            let _ = entered_tx.send(mode);
            let _ = release_rx.recv();
            Err(StemError::Model)
        }));
        (entered_rx, release_tx)
    }

    pub fn start(&mut self, request: StemWorkRequest) -> Result<StemWork, StemError> {
        if self.mailbox.is_none() {
            let load: ModelLoader =
                Box::new(|path, mode| -> Result<Box<dyn StemModel>, StemError> {
                    match mode {
                        StemMode::Vocals => Ok(Box::new(VocalModel::load(path)?)),
                        StemMode::Four => Ok(Box::new(FourPartModel::load(path)?)),
                    }
                });
            #[cfg(test)]
            let load = self.test_loader.take().unwrap_or(load);
            self.spawn(load, Duration::from_secs(60), StemKey::capture)?;
        }
        let (slot, wake) = self.mailbox.as_ref().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(NormalizeScanProgress::default());
        progress.indeterminate.store(true, Ordering::Release);
        let (tx, rx) = mpsc::channel();
        self.next_id = self.next_id.wrapping_add(1);
        let job = Job {
            id: self.next_id,
            request,
            cancel: cancel.clone(),
            progress: progress.clone(),
            tx,
        };
        if let Some(old) = slot.lock().unwrap().replace(job) {
            old.cancel.store(true, Ordering::Release);
        }
        match wake.try_send(()) {
            Ok(()) | Err(crossbeam_channel::TrySendError::Full(_)) => {}
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
                slot.lock().unwrap().take();
                return Err(StemError::other("stem worker stopped"));
            }
        }
        Ok(StemWork {
            started_at: Instant::now(),
            id: self.next_id,
            cancel,
            progress,
            rx,
        })
    }

    pub(super) fn spawn(
        &mut self,
        mut load: ModelLoader,
        idle_timeout: Duration,
        mut capture_key: impl FnMut(&Path, usize, StemMode, String) -> std::io::Result<StemKey>
        + Send
        + 'static,
    ) -> Result<(), StemError> {
        let slot = Arc::new(Mutex::new(None::<Job>));
        let worker_slot = slot.clone();
        let (wake, rx) = crossbeam_channel::bounded(1);
        std::thread::Builder::new()
            .name("stem-separate".into())
            .spawn(move || {
                let mut model: Option<(PathBuf, String, StemMode, Box<dyn StemModel>)> = None;
                let mut last_used = Instant::now();
                loop {
                    let signal = if model.is_some() {
                        rx.recv_timeout(idle_timeout.saturating_sub(last_used.elapsed()))
                    } else {
                        rx.recv()
                            .map_err(|_| crossbeam_channel::RecvTimeoutError::Disconnected)
                    };
                    match signal {
                        Ok(()) => {}
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                            model = None;
                            continue;
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
                    }
                    let Some(job) = worker_slot.lock().unwrap().take() else {
                        continue;
                    };
                    let Job {
                        id,
                        request,
                        cancel,
                        progress,
                        tx,
                    } = job;
                    let StemWorkRequest {
                        source,
                        stream,
                        mode,
                        model_path,
                        version,
                        wake,
                        activity,
                    } = request;
                    let result = (|| {
                        super::check_cancel(&cancel)?;
                        let _activity = activity();
                        super::check_cancel(&cancel)?;
                        let key = capture_key(&source, stream, mode, version.clone())
                            .map_err(|error| StemError::Other(error.to_string()))?;
                        super::check_cancel(&cancel)?;
                        if !model.as_ref().is_some_and(|(path, ver, kind, _)| {
                            path == &model_path && ver == &version && *kind == mode
                        }) {
                            model = None;
                            super::check_cancel(&cancel)?;
                            model = Some((
                                model_path.clone(),
                                version.clone(),
                                mode,
                                load(&model_path, mode)?,
                            ));
                        }
                        let result = super::separate_file(
                            &source,
                            stream,
                            model.as_mut().unwrap().3.as_mut(),
                            &cancel,
                            |p| {
                                progress
                                    .pts_processed_ms
                                    .store((p.processed_secs * 1000.0) as u64, Ordering::Release);
                                if let Some(total) = p.total_secs {
                                    progress
                                        .duration_ms
                                        .store((total * 1000.0) as u64, Ordering::Release);
                                    progress.indeterminate.store(false, Ordering::Release);
                                }
                                wake.wake();
                            },
                        );
                        last_used = Instant::now();
                        let data = result?;
                        Ok((key, Arc::new(data)))
                    })();
                    let _ = tx.send((id, result));
                    wake.wake();
                }
            })
            .map_err(|error| StemError::Other(error.to_string()))?;
        self.mailbox = Some((slot, wake));
        Ok(())
    }
}

impl Drop for StemWorker {
    fn drop(&mut self) {
        if let Some((slot, _wake)) = self.mailbox.take() {
            if let Some(job) = slot.lock().unwrap().take() {
                job.cancel.store(true, Ordering::Release);
            }
        }
        // The active job's owner cancels it. Never join a GPU call here.
    }
}
