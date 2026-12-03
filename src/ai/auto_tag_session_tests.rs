//! Fake-session lifetimes through the product auto-tag receive/exit boundary.
use super::*;
use crate::ai::auto_tag_job_worker::{
    AutoTagCommand, AutoTagEvent, AutoTagOutcome, receive_commands,
};
use crate::ai::caption_job_worker::CaptionTarget;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

fn test_timing() -> crate::ai::job_item_timing::JobItemTiming {
    crate::ai::job_item_timing::JobItemTiming::new(
        "auto_tag",
        "auto_tag_job_test",
        std::time::Instant::now(),
    )
}

struct Probe(Arc<AtomicUsize>);
impl Probe {
    fn new(live: &Arc<AtomicUsize>) -> Self {
        live.fetch_add(1, Ordering::SeqCst);
        Self(live.clone())
    }
}
impl Drop for Probe {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Clone)]
struct Fixture {
    cache: Arc<Mutex<ExternalModelCache<Probe>>>,
    tagger_live: Arc<AtomicUsize>,
    detector_live: Arc<AtomicUsize>,
    tagger_loads: Arc<AtomicUsize>,
}
impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            cache: Arc::new(Mutex::new(ExternalModelCache::new())),
            tagger_live: Arc::default(),
            detector_live: Arc::default(),
            tagger_loads: Arc::default(),
        };
        fixture
            .cache
            .lock()
            .unwrap()
            .get_or_load(key("detector.onnx", 1), || {
                Ok::<_, String>(Probe::new(&fixture.detector_live))
            })
            .unwrap();
        fixture
    }
    fn infer(&self) {
        self.cache
            .lock()
            .unwrap()
            .get_or_load(key("tagger.onnx", 1), || {
                self.tagger_loads.fetch_add(1, Ordering::SeqCst);
                Ok::<_, String>(Probe::new(&self.tagger_live))
            })
            .unwrap();
    }
    fn release(&self) {
        self.cache
            .lock()
            .unwrap()
            .remove_path(Path::new("tagger.onnx"));
    }
    fn assert_released(&self) {
        assert_eq!(self.tagger_live.load(Ordering::SeqCst), 0);
        assert_eq!(self.detector_live.load(Ordering::SeqCst), 1);
        let cache = self.cache.lock().unwrap();
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries[0].0.path, Path::new("detector.onnx"));
    }
}
fn key(path: &str, size: u64) -> ExternalModelKey {
    ExternalModelKey {
        path: path.into(),
        size,
        modified: SystemTime::UNIX_EPOCH,
    }
}
fn item() -> AutoTagCommand {
    AutoTagCommand::Item(CaptionTarget::Image("image.png".into()))
}
fn event(events: &Receiver<AutoTagEvent>) -> AutoTagEvent {
    events.recv_timeout(Duration::from_secs(5)).unwrap()
}
fn finished(events: &Receiver<AutoTagEvent>, success: bool) {
    let AutoTagEvent::Finished(result) = event(events) else {
        panic!("expected Finished");
    };
    assert_eq!(result.is_ok(), success);
}
fn spawn_job(
    fixture: Fixture,
    cancel: Arc<AtomicBool>,
    process: impl FnMut(&CaptionTarget) -> Result<AutoTagOutcome, String> + Send + 'static,
) -> (
    Sender<AutoTagCommand>,
    Receiver<AutoTagEvent>,
    std::thread::JoinHandle<()>,
) {
    let (commands, requests) = mpsc::channel();
    let (events_tx, events) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        let result = receive_commands(
            requests,
            &cancel,
            &events_tx,
            &egui::Context::default(),
            test_timing(),
            process,
            || fixture.release(),
        );
        fixture.assert_released();
        events_tx.send(AutoTagEvent::Finished(result)).unwrap();
    });
    (commands, events, worker)
}

#[test]
fn auto_tag_job_finish_and_channel_close_release_before_finished_and_next_job_reloads() {
    let fixture = Fixture::new();
    for explicit_finish in [true, false] {
        let infer = fixture.clone();
        let (commands, events, worker) = spawn_job(
            fixture.clone(),
            Arc::new(AtomicBool::new(false)),
            move |_| {
                infer.infer();
                Ok(AutoTagOutcome::AlreadyCreated)
            },
        );
        commands.send(item()).unwrap();
        if explicit_finish {
            commands.send(AutoTagCommand::Finish).unwrap();
        }
        drop(commands);
        assert!(matches!(
            event(&events),
            AutoTagEvent::ItemDone(AutoTagOutcome::AlreadyCreated)
        ));
        finished(&events, true);
        worker.join().unwrap();
        fixture.assert_released();
    }
    assert_eq!(fixture.tagger_loads.load(Ordering::SeqCst), 2);
}

#[test]
fn auto_tag_job_empty_queue_keeps_tagger_until_more_items_and_finish() {
    let fixture = Fixture::new();
    let infer = fixture.clone();
    let (commands, events, worker) = spawn_job(
        fixture.clone(),
        Arc::new(AtomicBool::new(false)),
        move |_| {
            infer.infer();
            Ok(AutoTagOutcome::AlreadyCreated)
        },
    );
    commands.send(item()).unwrap();
    assert!(matches!(event(&events), AutoTagEvent::ItemDone(_)));
    // No command is queued and the producer still owns admission. No sleep or
    // timing assumption: completion of item one precedes admission of item two.
    assert_eq!(fixture.tagger_live.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.tagger_loads.load(Ordering::SeqCst), 1);
    commands.send(item()).unwrap();
    assert!(matches!(event(&events), AutoTagEvent::ItemDone(_)));
    assert_eq!(fixture.tagger_loads.load(Ordering::SeqCst), 1);
    commands.send(AutoTagCommand::Finish).unwrap();
    finished(&events, true);
    worker.join().unwrap();
    fixture.assert_released();
}

#[test]
fn auto_tag_job_cancel_waits_for_inflight_inference_then_releases_only_tagger() {
    let fixture = Fixture::new();
    let infer = fixture.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let (entered_tx, entered_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let (commands, events, worker) = spawn_job(fixture.clone(), cancel.clone(), move |_| {
        infer.infer();
        entered_tx.send(()).unwrap();
        resume_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(infer.tagger_live.load(Ordering::SeqCst), 1);
        Ok(AutoTagOutcome::Cancelled)
    });
    commands.send(item()).unwrap();
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    cancel.store(true, Ordering::Release);
    assert_eq!(fixture.tagger_live.load(Ordering::SeqCst), 1);
    assert!(events.try_recv().is_err());
    resume_tx.send(()).unwrap();
    assert!(matches!(
        event(&events),
        AutoTagEvent::ItemDone(AutoTagOutcome::Cancelled)
    ));
    finished(&events, true); // cancellation exits without needing another command
    worker.join().unwrap();
    fixture.assert_released();
}

#[test]
fn auto_tag_job_failure_and_event_disconnect_still_release_tagger() {
    for fail_process in [true, false] {
        let fixture = Fixture::new();
        let infer = fixture.clone();
        let (commands, events, worker) = spawn_job(
            fixture.clone(),
            Arc::new(AtomicBool::new(false)),
            move |_| {
                infer.infer();
                if fail_process {
                    Err("injected database failure".into())
                } else {
                    Ok(AutoTagOutcome::Created)
                }
            },
        );
        commands.send(item()).unwrap();
        // Close command admission as well so the worker always reaches terminal.
        drop(commands);
        if fail_process {
            finished(&events, false);
            worker.join().unwrap();
        } else {
            assert!(matches!(event(&events), AutoTagEvent::Changed { .. }));
            assert!(matches!(event(&events), AutoTagEvent::ItemDone(_)));
            finished(&events, true);
            worker.join().unwrap();
        }
        fixture.assert_released();
    }
    // Losing the App receiver during a completed item takes the same release path.
    let fixture = Fixture::new();
    let infer = fixture.clone();
    let (commands, requests) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    drop(rx);
    commands.send(item()).unwrap();
    assert!(
        receive_commands(
            requests,
            &AtomicBool::new(false),
            &tx,
            &egui::Context::default(),
            test_timing(),
            move |_| {
                infer.infer();
                Ok(AutoTagOutcome::Created)
            },
            || fixture.release()
        )
        .is_ok()
    );
    fixture.assert_released();
}

#[test]
fn external_release_removes_only_requested_path_including_changed_file_versions() {
    let live = Arc::default();
    let mut cache = ExternalModelCache::new();
    for size in [1, 2] {
        cache
            .get_or_load(key("tagger.onnx", size), || Ok::<_, ()>(Probe::new(&live)))
            .unwrap();
    }
    assert_eq!(live.load(Ordering::SeqCst), 2);
    cache.remove_path(Path::new("tagger.onnx"));
    assert_eq!(live.load(Ordering::SeqCst), 0);
    cache.remove_path(Path::new("missing.onnx"));
    assert!(cache.entries.is_empty());
}
