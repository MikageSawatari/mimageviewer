//! SubjectMatte request lifetimes without ORT, GPUs, model files or UI input.
use super::*;
use std::sync::mpsc;
use std::time::Duration;

const MATTE: ModelKind = ModelKind::SubjectMatte;
const WAIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Lifetime {
    live: usize,
    peak: usize,
    events: Vec<(&'static str, &'static str)>,
}

struct FakeSession {
    name: &'static str,
    lifetime: Arc<Mutex<Lifetime>>,
}
impl FakeSession {
    fn new(name: &'static str, lifetime: &Arc<Mutex<Lifetime>>) -> Self {
        let mut counts = lifetime.lock().unwrap();
        counts.live += 1;
        counts.peak = counts.peak.max(counts.live);
        counts.events.push((name, "create"));
        Self {
            name,
            lifetime: lifetime.clone(),
        }
    }
    fn infer(&self) {
        assert_eq!(self.lifetime.lock().unwrap().live, 1);
        self.lifetime
            .lock()
            .unwrap()
            .events
            .push((self.name, "infer"));
    }
}
impl Drop for FakeSession {
    fn drop(&mut self) {
        let mut counts = self.lifetime.lock().unwrap();
        counts.live -= 1;
        counts.events.push((self.name, "drop"));
    }
}
fn run_fake(
    runtime: &AiRuntime,
    lifetime: &Arc<Mutex<Lifetime>>,
    name: &'static str,
    cancel: &AtomicBool,
    infer: impl FnOnce(&mut FakeSession) -> Result<(), AiError>,
) -> Result<(), AiError> {
    runtime.run_transient_session_with(
        MATTE,
        cancel,
        || Ok(FakeSession::new(name, lifetime)),
        infer,
    )
}

#[test]
fn matte_transient_reloads_and_drops_after_success_failure_and_inflight_cancel() {
    let runtime = AiRuntime::empty_for_test();
    let lifetime = Arc::new(Mutex::new(Lifetime::default()));
    // The two successful requests must each construct a fresh session.
    for outcome in [0, 0, 1, 2] {
        let cancel = AtomicBool::new(false);
        let result = run_fake(&runtime, &lifetime, "request", &cancel, |session| {
            session.infer();
            assert!(runtime.subject_matte_lock.try_lock().is_err());
            assert!(!runtime.is_loaded(MATTE));
            match outcome {
                1 => Err(AiError::Ort("injected inference failure".into())),
                2 => {
                    // Once inference started it finishes normally even if its
                    // viewer disappeared. Destruction still precedes return.
                    cancel.store(true, Ordering::Release);
                    Ok(())
                }
                _ => Ok(()),
            }
        });
        assert_eq!(result.is_err(), outcome == 1);
        assert_eq!(lifetime.lock().unwrap().live, 0);
        assert!(!runtime.is_loaded(MATTE));
        assert!(runtime.subject_matte_lock.try_lock().is_ok());
    }
    assert_eq!(
        lifetime
            .lock()
            .unwrap()
            .events
            .iter()
            .filter(|(_, e)| *e == "create")
            .count(),
        4
    );
    assert_eq!(lifetime.lock().unwrap().peak, 1);
    assert!(matches!(
        runtime.run_transient_session_with(
            MATTE,
            &AtomicBool::new(true),
            || -> Result<FakeSession, AiError> { panic!("cancelled request must not create") },
            |_| -> Result<(), AiError> { panic!("cancelled request must not infer") },
        ),
        Err(AiError::Cancelled)
    ));
    assert!(
        runtime
            .run_transient_session_with(
                MATTE,
                &AtomicBool::new(false),
                || Err::<FakeSession, _>(AiError::Ort("creation failure".into())),
                |_| -> Result<(), AiError> { panic!("failed creation must not infer") },
            )
            .is_err()
    );
    assert!(runtime.subject_matte_lock.try_lock().is_ok());
    assert_eq!(lifetime.lock().unwrap().live, 0);
}

#[test]
fn matte_transient_serializes_two_requests_and_drops_before_next_creation() {
    let runtime = Arc::new(AiRuntime::empty_for_test());
    let lifetime = Arc::new(Mutex::new(Lifetime::default()));
    let (entered_tx, entered_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let first_runtime = runtime.clone();
    let first_lifetime = lifetime.clone();
    let first = std::thread::spawn(move || {
        run_fake(
            &first_runtime,
            &first_lifetime,
            "A",
            &AtomicBool::new(false),
            |session| {
                session.infer();
                entered_tx.send(()).unwrap();
                resume_rx.recv_timeout(WAIT).unwrap();
                Ok(())
            },
        )
    });
    entered_rx.recv_timeout(WAIT).unwrap();
    let (waiting_tx, waiting_rx) = mpsc::channel();
    let next_runtime = runtime.clone();
    let next_lifetime = lifetime.clone();
    let next = std::thread::spawn(move || {
        waiting_tx.send(()).unwrap();
        run_fake(
            &next_runtime,
            &next_lifetime,
            "B",
            &AtomicBool::new(false),
            |session| {
                session.infer();
                Ok(())
            },
        )
    });
    waiting_rx.recv_timeout(WAIT).unwrap();
    assert_eq!(lifetime.lock().unwrap().live, 1);
    assert!(!runtime.is_loaded(MATTE));
    resume_tx.send(()).unwrap();
    first.join().unwrap().unwrap();
    next.join().unwrap().unwrap();
    let counts = lifetime.lock().unwrap();
    assert_eq!(counts.peak, 1);
    assert_eq!(counts.live, 0);
    assert_eq!(
        counts.events,
        [
            ("A", "create"),
            ("A", "infer"),
            ("A", "drop"),
            ("B", "create"),
            ("B", "infer"),
            ("B", "drop")
        ]
    );
}

#[test]
fn matte_transient_cancelled_waiter_creates_nothing_and_next_request_succeeds() {
    let runtime = Arc::new(AiRuntime::empty_for_test());
    let lifetime = Arc::new(Mutex::new(Lifetime::default()));
    let (entered_tx, entered_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let active_runtime = runtime.clone();
    let active_lifetime = lifetime.clone();
    let active = std::thread::spawn(move || {
        run_fake(
            &active_runtime,
            &active_lifetime,
            "A",
            &AtomicBool::new(false),
            |session| {
                session.infer();
                entered_tx.send(()).unwrap();
                resume_rx.recv_timeout(WAIT).unwrap();
                Ok(())
            },
        )
    });
    entered_rx.recv_timeout(WAIT).unwrap();
    let cancelled = Arc::new(AtomicBool::new(false));
    let (waiting_tx, waiting_rx) = mpsc::channel();
    let waiting_runtime = runtime.clone();
    let waiting_lifetime = lifetime.clone();
    let waiting_cancel = cancelled.clone();
    let (finished_tx, finished_rx) = mpsc::channel();
    let waiting = std::thread::spawn(move || {
        waiting_tx.send(()).unwrap();
        let result = run_fake(
            &waiting_runtime,
            &waiting_lifetime,
            "B",
            &waiting_cancel,
            |_| panic!("a cancelled waiter must not infer"),
        );
        finished_tx.send(()).unwrap();
        result
    });
    waiting_rx.recv_timeout(WAIT).unwrap();
    cancelled.store(true, Ordering::Release);
    // The cancellation decision belongs after lock acquisition: B cannot
    // return while A still holds the lock, even though B is now cancelled.
    assert!(matches!(
        finished_rx.recv_timeout(Duration::from_millis(100)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    let next_runtime = runtime.clone();
    let next_lifetime = lifetime.clone();
    let next = std::thread::spawn(move || {
        run_fake(
            &next_runtime,
            &next_lifetime,
            "C",
            &AtomicBool::new(false),
            |session| {
                session.infer();
                Ok(())
            },
        )
    });
    resume_tx.send(()).unwrap();
    active.join().unwrap().unwrap();
    assert!(matches!(waiting.join().unwrap(), Err(AiError::Cancelled)));
    next.join().unwrap().unwrap();
    let counts = lifetime.lock().unwrap();
    assert_eq!(counts.live, 0);
    assert_eq!(counts.peak, 1);
    assert_eq!(
        counts.events,
        [
            ("A", "create"),
            ("A", "infer"),
            ("A", "drop"),
            ("C", "create"),
            ("C", "infer"),
            ("C", "drop")
        ]
    );
}

#[test]
fn matte_transient_never_accesses_shared_store_and_does_not_block_upscale() {
    let runtime = Arc::new(AiRuntime::empty_for_test());
    let lifetime = Arc::new(Mutex::new(Lifetime::default()));
    // Holding the actual shared cache mutex throughout creation/inference/drop
    // proves the transient path cannot access or mutate any of its model entries.
    runtime.hold_sessions_for_test(|| {
        run_fake(
            &runtime,
            &lifetime,
            "independent",
            &AtomicBool::new(false),
            |session| {
                session.infer();
                assert!(runtime.sessions.try_lock().is_err());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(lifetime.lock().unwrap().live, 0);
    });
    let (entered_tx, entered_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let worker_runtime = runtime.clone();
    let worker_lifetime = lifetime.clone();
    let worker = std::thread::spawn(move || {
        run_fake(
            &worker_runtime,
            &worker_lifetime,
            "active",
            &AtomicBool::new(false),
            |session| {
                session.infer();
                entered_tx.send(()).unwrap();
                resume_rx.recv_timeout(WAIT).unwrap();
                Ok(())
            },
        )
    });
    entered_rx.recv_timeout(WAIT).unwrap();
    for kind in [
        ModelKind::UpscaleRealEsrganX4Plus,
        ModelKind::UpscaleMangaJaNai2x1200p,
    ] {
        let created = AtomicBool::new(false);
        let result = runtime.acquire_model_with(kind, || {
            created.store(true, Ordering::Relaxed);
            Err(AiError::ModelNotFound(kind)) // replace native creation, keep real acquisition/lock
        });
        assert!(created.load(Ordering::Relaxed));
        assert!(matches!(result, Err(AiError::ModelNotFound(k)) if k == kind));
        assert_eq!(runtime.model_lease_count_for_test(kind), 0);
    }
    assert!(runtime.subject_matte_lock.try_lock().is_err());
    resume_tx.send(()).unwrap();
    worker.join().unwrap().unwrap();
    assert!(!runtime.is_loaded(MATTE));
}

#[test]
fn matte_shared_cache_entries_reject_before_io_or_shared_lock() {
    let runtime = AiRuntime::empty_for_test();
    let path = Path::new("must-not-be-opened.onnx");
    let engine_dir = Path::new("must-not-be-created");
    runtime.hold_sessions_for_test(|| {
        assert!(matches!(
            runtime.load_model(MATTE, path),
            Err(AiError::ImageProcessing(_))
        ));
        assert!(matches!(
            runtime.load_model_cpu(MATTE, path),
            Err(AiError::ImageProcessing(_))
        ));
        assert!(matches!(
            runtime.acquire_model(MATTE, path),
            Err(AiError::ImageProcessing(_))
        ));
        assert!(matches!(
            runtime.acquire_model_with_trt_engine_dir(MATTE, path, engine_dir),
            Err(AiError::ImageProcessing(_))
        ));
        assert!(matches!(
            runtime.acquire_loaded_model(MATTE),
            Err(AiError::ImageProcessing(_))
        ));
        assert!(matches!(
            runtime.acquire_model_with(MATTE, || panic!("must not create")),
            Err(AiError::ImageProcessing(_))
        ));
    });
    let mut store = runtime.sessions.lock().unwrap();
    assert!(matches!(
        runtime.acquire_model_locked(&mut store, MATTE, || panic!("must not create")),
        Err(AiError::ImageProcessing(_))
    ));
    assert!(!store.contains_key(&MATTE));
    drop(store);
    for kind in [
        ModelKind::UpscaleRealEsrganX4Plus,
        ModelKind::DenoiseRealplksr,
        ModelKind::DepthDa3MonoLarge,
    ] {
        assert!(matches!(
            runtime.run_transient_session(kind, path, &AtomicBool::new(false), |_| Ok(())),
            Err(AiError::ImageProcessing(_))
        ));
    }
}

#[cfg(windows)]
#[test]
fn refresh_subject_matte_path_never_waits_for_shared_or_matte_lock() {
    let mut app = crate::app::setup_app_for_test();
    let runtime = Arc::new(AiRuntime::empty_for_test());
    app.ai_runtime_init = AiRuntimeInitOwner::ready_for_test(runtime.clone());
    app.subject_matte_path = Some(PathBuf::from("old-path.onnx"));
    let expected = crate::editing_addon::subject_matte_model_path();
    let (held_tx, held_rx) = mpsc::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let locked_runtime = runtime.clone();
    let worker = std::thread::spawn(move || {
        let _shared = locked_runtime.sessions.lock().unwrap();
        let _matte = locked_runtime.subject_matte_lock.lock().unwrap();
        held_tx.send(()).unwrap();
        // A regression waits here until timeout, then fails the assertions on
        // the caller. No real desktop, native inference or timing threshold.
        resume_rx.recv_timeout(WAIT)
    });
    held_rx.recv_timeout(WAIT).unwrap();
    app.refresh_subject_matte_path();
    assert_eq!(app.subject_matte_path, expected);
    assert!(runtime.sessions.try_lock().is_err());
    assert!(runtime.subject_matte_lock.try_lock().is_err());
    resume_tx.send(()).unwrap();
    worker.join().unwrap().unwrap();
}
