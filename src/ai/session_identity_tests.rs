//! Isolated CPU ORT test of the actual cache locks and callback boundaries.
use super::*;

#[test]
fn ai_1128_session_runs_locked_and_recreation_changes_serial() {
    const TEST: &str = "ai::runtime::session_identity_tests::ai_1128_session_runs_locked_and_recreation_changes_serial";
    const CHILD: &str = "MIV_AI_1128_CPU_CHILD";
    if std::env::var(CHILD).ok().as_deref() != Some(TEST) {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture"])
            .env(CHILD, TEST)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(60);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                return;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("isolated CPU identity test timed out");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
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
    let runtime = AiRuntime::cpu_with_session_for_test(
        ModelKind::UpscaleMangaJaNai2x1200p,
        SessionExecutionProviders::WithoutDirectMl,
        make_session(),
    );
    let user = UpscaleModelRef::User(
        super::super::model_catalog::UserModelId::parse("0123456789abcdef0123456789abcdef")
            .unwrap(),
    );
    let kinds = [ModelKind::UpscaleMangaJaNai2x1200p.into(), user];
    let mut serials = Vec::new();
    for kind in kinds {
        runtime.insert_session_for_test(
            kind,
            SessionExecutionProviders::WithoutDirectMl,
            make_session(),
        );
        let first = runtime
            .with_session_identity(kind, None, |_, _, _, identity| {
                assert!(runtime.sessions.try_lock().is_err());
                assert_eq!(identity.runs, 1);
                Ok(identity)
            })
            .unwrap();
        let lease = runtime
            .acquire_model_with_for_test(kind, SessionExecutionProviders::WithoutDirectMl, || {
                panic!("cached session must be reused")
            })
            .unwrap();
        runtime
            .with_leased_session(&lease, |_, _, _| {
                assert!(runtime.sessions.try_lock().is_err());
                Ok(())
            })
            .unwrap();
        let third = runtime
            .with_session_identity(kind, Some(&lease), |_, _, _, identity| Ok(identity))
            .unwrap();
        assert_eq!(third.serial, first.serial);
        assert_eq!(third.runs, 3);
        drop(lease);
        runtime.unload_model(kind);
        runtime.insert_session_for_test(
            kind,
            SessionExecutionProviders::WithoutDirectMl,
            make_session(),
        );
        let replacement = runtime
            .with_session_identity(kind, None, |_, _, _, identity| Ok(identity))
            .unwrap();
        assert!(replacement.serial > first.serial);
        assert_eq!(replacement.runs, 1);
        serials.extend([first.serial, replacement.serial]);
    }

    let key = ExternalModelKey {
        path: PathBuf::from("identity-fixture.onnx"),
        size: 1,
        modified: SystemTime::UNIX_EPOCH,
    };
    let invoke = || {
        runtime
            .with_external_session_prepared(
                key.clone(),
                ExternalSessionPreparePerf::new("ai_1128"),
                |_| {
                    Ok(ModelSession::new(
                        make_session(),
                        SessionExecutionProviders::WithoutDirectMl,
                    ))
                },
                |_| {
                    assert!(runtime.external_sessions.try_lock().is_err());
                    Ok(())
                },
            )
            .unwrap()
    };
    invoke();
    let first = runtime.lock_external_sessions().entries[0].1.identity;
    assert_eq!(first.runs, 1);
    invoke();
    let second = runtime.lock_external_sessions().entries[0].1.identity;
    assert_eq!(second.serial, first.serial);
    assert_eq!(second.runs, 2);
    runtime.lock_external_sessions().remove_path(&key.path);
    invoke();
    let replacement = runtime.lock_external_sessions().entries[0].1.identity;
    assert!(replacement.serial > first.serial);
    assert_eq!(replacement.runs, 1);
    assert!(!serials.contains(&replacement.serial));
    assert!(!serials.contains(&first.serial));
}
