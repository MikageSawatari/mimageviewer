//! Device-loss ownership tests; synthetic CPU graphs, no GPU or product profile.
use super::*;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc;
use std::time::Duration;

fn lost() -> AiError {
    AiError::OrtStatus {
        code: ort::sys::OrtErrorCode::ORT_DEVICE_RESET as i32,
        detail: "injected device loss".into(),
    }
}

fn assert_stores_cleaned(runtime: &AiRuntime) {
    let epoch = runtime.device_epoch.load(Ordering::Acquire);
    assert_eq!(
        runtime.store_epochs_and_counts_for_test(),
        ((epoch, 0), (epoch, 0)),
        "cleanup must finish before returning, without another syncing entry"
    );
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

#[test]
fn ai_1126_external_epoch_drops_old_sessions_and_keeps_current_entries() {
    let live = Arc::new(AtomicUsize::new(0));
    let key = ExternalModelKey {
        path: "fake-detector.onnx".into(),
        size: 1,
        modified: SystemTime::UNIX_EPOCH,
    };
    let mut cache = ExternalModelCache::new();
    cache
        .get_or_load(key.clone(), || Ok::<_, ()>(Probe::new(&live)))
        .unwrap();
    cache.sync(1);
    assert_eq!(live.load(Ordering::SeqCst), 0);
    cache
        .get_or_load(key.clone(), || Ok::<_, ()>(Probe::new(&live)))
        .unwrap();
    cache.sync(1);
    assert_eq!(live.load(Ordering::SeqCst), 1);
    cache.remove_path(&key.path);
    assert_eq!(live.load(Ordering::SeqCst), 0);
}

#[test]
fn ai_1126_transient_observation_advances_only_its_runtime_epoch() {
    let runtime = AiRuntime::empty_for_test();
    let other = AiRuntime::empty_for_test();
    let result = runtime.run_transient_session_with(
        ModelKind::SubjectMatte,
        &AtomicBool::new(false),
        || Ok(()),
        |_| Err::<(), _>(lost()),
    );
    assert!(matches!(result, Err(AiError::OrtStatus { .. })));
    assert_eq!(runtime.device_epoch.load(Ordering::Acquire), 1);
    assert_stores_cleaned(&runtime);
    assert_eq!(other.device_epoch.load(Ordering::Acquire), 0);
}

#[test]
fn ai_1126_transient_creation_race_discards_before_inference_without_rebumping_epoch() {
    let runtime = AiRuntime::empty_for_test();
    let live = Arc::new(AtomicUsize::new(0));
    let called = AtomicBool::new(false);
    let result = runtime.run_transient_session_with(
        ModelKind::SubjectMatte,
        &AtomicBool::new(false),
        || {
            let session = Probe::new(&live);
            let _other_store = runtime.lock_external_sessions();
            assert!(runtime.note_inference_failure(&lost()));
            Ok(session)
        },
        |_| {
            called.store(true, Ordering::Release);
            Ok(())
        },
    );
    assert!(matches!(
        result,
        Err(AiError::SessionDiscardedAfterDeviceLoss)
    ));
    assert!(!called.load(Ordering::Acquire));
    assert_eq!(live.load(Ordering::Acquire), 0);
    assert_stores_cleaned(&runtime);
    let _store = runtime.lock_sessions();
    assert!(!runtime.note_inference_failure(&AiError::SessionDiscardedAfterDeviceLoss));
    assert_eq!(runtime.device_epoch.load(Ordering::Acquire), 1);
}

#[test]
fn ai_1126_normal_store_entries_do_not_recover_poisoned_state() {
    for external in [false, true] {
        let runtime = AiRuntime::empty_for_test();
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if external {
                let _guard = runtime.lock_external_sessions();
                panic!("injected external-store panic");
            } else {
                let _guard = runtime.lock_sessions();
                panic!("injected shared-store panic");
            }
        }));
        assert!(poisoned.is_err());
        let entered = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if external {
                drop(runtime.lock_external_sessions());
            } else {
                drop(runtime.lock_sessions());
            }
        }));
        assert!(entered.is_err(), "normal entries must preserve poison");
    }
}

#[cfg(windows)]
#[test]
fn ai_1126_cpu_wrappers_invalidate_both_stores_reject_old_leases_and_keep_errors() {
    const TEST: &str = "ai::runtime::device_loss_tests::ai_1126_cpu_wrappers_invalidate_both_stores_reject_old_leases_and_keep_errors";
    const CHILD: &str = "MIV_AI_1126_CPU_CHILD";
    if std::env::var(CHILD).ok().as_deref() != Some(TEST) {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, TEST)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                return;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("isolated CPU device-loss test timed out");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let environment = build_ort_environment(
        ort::init_from(Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/ort/onnxruntime.dll"))
            .unwrap(),
    )
    .unwrap();
    let make_session = || {
        Session::builder(&environment)
            .unwrap()
            .with_execution_providers([ort::ep::CPU::default().build().error_on_failure()])
            .unwrap()
            .with_intra_threads(1)
            .unwrap()
            .commit_from_memory(include_bytes!("upscale/fixtures/resize_f32_2x.onnx"))
            .unwrap()
    };
    let runtime = Arc::new(AiRuntime::empty_for_test());
    let kind = ModelKind::UpscaleMangaJaNai2x1200p;
    let acquire = || {
        runtime
            .acquire_model_with_for_test(kind, SessionExecutionProviders::WithoutDirectMl, || {
                Ok(make_session())
            })
            .unwrap()
    };
    let lease = acquire();
    let test_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    std::fs::create_dir_all(&test_root).unwrap();
    let directory = tempfile::tempdir_in(test_root).unwrap();
    let path = directory.path().join("detector.onnx");
    std::fs::write(&path, include_bytes!("upscale/fixtures/resize_f32_2x.onnx")).unwrap();
    let key = ExternalModelKey::read(&path).unwrap();
    let seed_external = || {
        runtime
            .lock_external_sessions()
            .get_or_load(key.clone(), || {
                Ok::<_, AiError>(ModelSession::new(
                    make_session(),
                    SessionExecutionProviders::WithoutDirectMl,
                ))
            })
            .unwrap();
    };
    seed_external();
    let ordinary = runtime.with_leased_session(&lease, |_, _, _| {
        Err::<(), _>(AiError::Ort("shape mismatch".into()))
    });
    assert!(ordinary.is_err());
    assert!(runtime.is_loaded(kind));
    assert_eq!(runtime.lock_external_sessions().entries.len(), 1);
    let ordinary_external = runtime.with_external_session(&path, |_| {
        Err::<(), _>(AiError::Ort("shape mismatch".into()))
    });
    assert!(ordinary_external.is_err());
    assert!(runtime.is_loaded(kind));
    assert_eq!(runtime.lock_external_sessions().entries.len(), 1);

    // A caller admitted while inference owns the mutex cannot borrow the old session.
    let (started_tx, started_rx) = mpsc::channel();
    let waiter_runtime = runtime.clone();
    let mut waiter = None;
    let result = runtime.with_leased_session(&lease, |_, _, _| {
        waiter = Some(std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            waiter_runtime.with_session(kind, |_| -> Result<(), AiError> {
                panic!("old session was borrowed")
            })
        }));
        started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        Err::<(), _>(lost())
    });
    assert!(
        matches!(result, Err(AiError::OrtStatus { code, .. }) if code == ort::sys::OrtErrorCode::ORT_DEVICE_RESET as i32)
    );
    assert_stores_cleaned(&runtime);
    assert!(waiter.unwrap().join().unwrap().is_err());
    assert!(!runtime.is_loaded(kind));
    assert!(runtime.lock_external_sessions().entries.is_empty());
    let replacement = acquire();
    let epoch = runtime.device_epoch.load(Ordering::Acquire);
    assert!(matches!(
        runtime.with_leased_session(&lease, |_, _, _| -> Result<(), AiError> {
            panic!("stale lease used replacement")
        }),
        Err(AiError::SessionDiscardedAfterDeviceLoss)
    ));
    assert_eq!(runtime.device_epoch.load(Ordering::Acquire), epoch);
    drop(lease);
    assert_eq!(runtime.model_lease_count_for_test(kind), 1);
    runtime.sync_all_stores();
    assert!(runtime.is_loaded(kind));
    runtime
        .with_leased_session(&replacement, |_, _, _| Ok(()))
        .unwrap();

    // Both detector routes use the same nested-result observer, inside the lock.
    seed_external();
    let result = runtime.with_external_session_traced(&path, "ai_1126", |_| {
        Ok(crate::ai::detect::observe_inference_result(
            &runtime,
            Err::<(), _>(crate::ai::detect::DetectError::InferenceFailed(lost())),
        ))
    });
    assert!(matches!(
        result,
        Ok(Err(crate::ai::detect::DetectError::InferenceFailed(
            AiError::OrtStatus { .. }
        )))
    ));
    assert_stores_cleaned(&runtime);
    assert!(runtime.lock_external_sessions().entries.is_empty());
    assert!(!runtime.is_loaded(kind));

    // A plain external inference error follows the same cleanup and preserves status.
    let _new_lease = acquire();
    seed_external();
    let result = runtime.with_external_session(&path, |_| Err::<(), _>(lost()));
    assert!(matches!(result, Err(AiError::OrtStatus { .. })));
    assert_stores_cleaned(&runtime);
    assert!(!runtime.is_loaded(kind));
    assert!(runtime.lock_external_sessions().entries.is_empty());

    // Explicit release and read-only queries also synchronize before accessing a store.
    let _new_lease = acquire();
    seed_external();
    let second_path = directory.path().join("second-detector.onnx");
    std::fs::write(
        &second_path,
        include_bytes!("upscale/fixtures/resize_f32_2x.onnx"),
    )
    .unwrap();
    runtime
        .lock_external_sessions()
        .get_or_load(ExternalModelKey::read(&second_path).unwrap(), || {
            Ok::<_, AiError>(ModelSession::new(
                make_session(),
                SessionExecutionProviders::WithoutDirectMl,
            ))
        })
        .unwrap();
    assert_eq!(runtime.store_epochs_and_counts_for_test().1.1, 2);
    {
        let _store = runtime.lock_sessions();
        assert!(runtime.note_inference_failure(&lost()));
    }
    runtime.release_external_session(&path).unwrap();
    assert_eq!(
        runtime.store_epochs_and_counts_for_test().1,
        (runtime.device_epoch.load(Ordering::Acquire), 0),
    );
    assert!(!runtime.is_loaded(kind));

    // A model-loading error stays a loading error, not an inference observation.
    let epoch = runtime.device_epoch.load(Ordering::Acquire);
    let result = crate::ai::detect::observe_inference_result::<()>(
        &runtime,
        Err(crate::ai::detect::DetectError::LoadFailed(lost())),
    );
    assert!(matches!(
        result,
        Err(crate::ai::detect::DetectError::LoadFailed(_))
    ));
    assert_eq!(runtime.device_epoch.load(Ordering::Acquire), epoch);

    // A transient inference failure must also release both populated caches
    // before it returns, rather than relying on the next cache entry.
    let _new_lease = acquire();
    seed_external();
    let live = Arc::new(AtomicUsize::new(0));
    let result = runtime.run_transient_session_with(
        ModelKind::SubjectMatte,
        &AtomicBool::new(false),
        || Ok(Probe::new(&live)),
        |_| Err::<(), _>(lost()),
    );
    assert!(matches!(result, Err(AiError::OrtStatus { .. })));
    assert_stores_cleaned(&runtime);
    assert_eq!(live.load(Ordering::Acquire), 0);

    // Creating under one store's lock can overlap device loss in the other.
    // The final admission check must discard the just-created external session.
    let called = AtomicBool::new(false);
    let result = runtime.with_external_session_prepared(
        key.clone(),
        ExternalSessionPreparePerf::new("ai_1126_create_race"),
        |_| {
            let session = make_session();
            let _other_store = runtime.lock_sessions();
            assert!(runtime.note_inference_failure(&lost()));
            Ok(ModelSession::new(
                session,
                SessionExecutionProviders::WithoutDirectMl,
            ))
        },
        |_| {
            called.store(true, Ordering::Release);
            Ok(())
        },
    );
    assert!(matches!(
        result,
        Err(AiError::SessionDiscardedAfterDeviceLoss)
    ));
    assert!(!called.load(Ordering::Acquire));
    assert_stores_cleaned(&runtime);

    // The shared creation route must not publish a lease for the old epoch.
    let result = runtime.acquire_model_with_for_test(
        kind,
        SessionExecutionProviders::WithoutDirectMl,
        || {
            let session = make_session();
            let _other_store = runtime.lock_external_sessions();
            assert!(runtime.note_inference_failure(&lost()));
            Ok(session)
        },
    );
    assert!(matches!(
        result,
        Err(AiError::SessionDiscardedAfterDeviceLoss)
    ));
    let epoch = runtime.device_epoch.load(Ordering::Acquire);
    assert_eq!(runtime.store_epochs_and_counts_for_test().0, (epoch, 0));
    assert_eq!(runtime.model_lease_count_for_test(kind), 0);
    let result = runtime.with_session(kind, |_| -> Result<(), AiError> {
        panic!("session created in the old epoch was borrowed")
    });
    assert!(matches!(result, Err(AiError::ModelNotFound(_))));
}
