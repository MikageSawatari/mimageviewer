use super::tests::{
    NoRemoteAiProgress, initialize_remote_page_edit_databases, remote_ai_test_png,
    remote_ai_test_request,
};
use super::*;
use crate::ai::trt_worker_lifecycle::{TrtRouteGeneration, TrtWorkerPhase, test_support};
use crate::settings::FavoriteEntry;
use std::sync::mpsc;
use std::time::Duration;

const KIND: crate::ai::ModelKind = crate::ai::ModelKind::UpscaleRealEsrganAnime6B;

fn fixture(
    root: &Path,
    worker: &test_support::ControlledPipeline,
) -> (Arc<ContainerEngine>, RemoteAiStartRequest, PathBuf) {
    use crate::mangajanai_addon::{InstallationState, Snapshot, SnapshotSource};
    initialize_remote_page_edit_databases();
    let source = root.join("route-cache-page.png");
    std::fs::write(&source, remote_ai_test_png(4, 3)).unwrap();
    let models = root.join("fake-worker-models");
    std::fs::create_dir(&models).unwrap();
    let runtime = Arc::new(
        crate::ai::runtime::AiRuntime::empty_with_lifecycle_for_test(worker.owner.clone()),
    );
    let manager = Arc::new(crate::hq_model_addon::test_support::manager(models));
    let model = manager.require_model_path(KIND).unwrap();
    let bridge = super::super::session::RemoteAiExecutionBridge::new(
        crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(runtime),
        manager,
        0,
        SnapshotSource::fixed(Snapshot {
            generation: 0,
            state: InstallationState::Missing,
        }),
    );
    let session = super::super::session::SessionHandle::new();
    session.install_ai_bridge(bridge);
    let mut settings = crate::settings::Settings {
        favorites: vec![FavoriteEntry::new("route-cache".into(), root.to_owned())],
        ai_feature_mode: crate::settings::AiFeatureMode::HighQuality,
        retained_final_ai_cache_max_entries: 8,
        retained_final_ai_cache_max_mib: 8,
        ..Default::default()
    };
    settings.global_preset.upscale_model = Some(KIND.as_str().into());
    let mut engine = ContainerEngine::new(settings);
    engine.session = Some(session);
    (
        Arc::new(engine),
        remote_ai_test_request(RemoteAddress::file(source.to_string_lossy())),
        model,
    )
}

fn execute(
    engine: &ContainerEngine,
    request: &RemoteAiStartRequest,
    progress: &dyn super::super::ai_job::RemoteAiProgressSink,
) {
    let outcomes = engine
        .execute_remote_ai_inner(
            "route-cache-owner",
            request,
            progress,
            &Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
    assert!(matches!(outcomes.as_slice(),
        [super::super::ai_job::RemoteAiPageExecutionOutcome::Ready(_, info)]
        if info.upscale_model == Some(KIND.into())));
}

fn spawn_request(
    engine: Arc<ContainerEngine>,
    request: RemoteAiStartRequest,
    progress: Arc<dyn super::super::ai_job::RemoteAiProgressSink>,
) -> (std::thread::JoinHandle<()>, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    let join = std::thread::spawn(move || {
        execute(&engine, &request, progress.as_ref());
        tx.send(()).unwrap();
    });
    (join, rx)
}

fn finish(join: std::thread::JoinHandle<()>, done: mpsc::Receiver<()>) {
    done.recv_timeout(Duration::from_secs(5)).unwrap();
    join.join().unwrap();
}

fn stored_epoch(engine: &ContainerEngine) -> RemoteAiModelEpoch {
    engine
        .remote_ai_native_cache
        .lock()
        .unwrap()
        .entries
        .back()
        .unwrap()
        .key
        .model_epoch
}

struct OnLastTile<F> {
    callback: F,
    fired: AtomicBool,
}

impl<F: Fn() + Send + Sync> super::super::ai_job::RemoteAiProgressSink for OnLastTile<F> {
    fn update(
        &self,
        state: mimageviewer_ipc::RemoteAiJobState,
        progress: Option<mimageviewer_ipc::RemoteAiProgress>,
    ) {
        if state == mimageviewer_ipc::RemoteAiJobState::Upscaling
            && progress.is_some_and(|p| {
                p.completed_tiles.is_some_and(|n| n > 0) && p.completed_tiles == p.total_tiles
            })
            && !self.fired.swap(true, Ordering::AcqRel)
        {
            (self.callback)();
        }
    }
}

#[test]
fn first_request_950_cold_remote_result_is_cached_under_acquired_worker_generation() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let worker = test_support::controlled_pipeline();
    let (engine, request, _) = fixture(data.path(), &worker);
    let lookup_generation = worker.owner.route_generation(KIND, None);
    assert!(matches!(
        lookup_generation,
        TrtRouteGeneration::DirectMl { .. }
    ));
    let (join, done) = spawn_request(
        engine.clone(),
        request.clone(),
        Arc::new(NoRemoteAiProgress),
    );
    worker.wait_for_start();
    assert!(matches!(
        done.recv_timeout(Duration::from_millis(20)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    worker.run_start();
    finish(join, done);
    let actual = worker.owner.route_generation(KIND, None);
    assert!(matches!(actual, TrtRouteGeneration::Worker { .. }));
    assert_eq!(stored_epoch(&engine).routes.upscale, Some(actual));
    assert_ne!(
        Some(lookup_generation),
        stored_epoch(&engine).routes.upscale
    );
    assert_eq!(worker.infer_calls.load(Ordering::Acquire), 1);
    execute(&engine, &request, &NoRemoteAiProgress);
    assert_eq!(
        worker.infer_calls.load(Ordering::Acquire),
        1,
        "second request must reuse completed TRT pixels"
    );
    assert_eq!(worker.starts.load(Ordering::Acquire), 1);
}

#[test]
fn idle_release_1308_remote_cache_hit_keeps_worker_eligible_without_starting() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let worker = test_support::controlled_pipeline();
    let (engine, request, _) = fixture(data.path(), &worker);
    let (join, done) = spawn_request(
        engine.clone(),
        request.clone(),
        Arc::new(NoRemoteAiProgress),
    );
    worker.wait_for_start();
    worker.run_start();
    finish(join, done);
    let stored_key = engine
        .remote_ai_native_cache
        .lock()
        .unwrap()
        .entries
        .back()
        .unwrap()
        .key
        .clone();
    let generation = worker.owner.route_generation(KIND, None);
    let tracker = worker.owner.ai_use_tracker();
    assert_eq!(tracker.active_count_for_test(), 0);
    tracker.request_early_release();
    assert!(tracker.consume_release_for_test());
    assert!(worker.owner.release_idle_worker());
    assert_eq!(worker.owner.snapshot().phase, TrtWorkerPhase::Eligible);
    assert_eq!(worker.owner.route_generation(KIND, None), generation);

    // A cache miss would wait for a queued fake startup. Completing without running
    // that task proves the normal Remote lookup reused the completed pixels.
    let (join, done) = spawn_request(engine.clone(), request, Arc::new(NoRemoteAiProgress));
    finish(join, done);
    assert_eq!(worker.owner.snapshot().phase, TrtWorkerPhase::Eligible);
    assert_eq!(worker.starts.load(Ordering::Acquire), 1);
    assert_eq!(worker.infer_calls.load(Ordering::Acquire), 1);
    assert_eq!(tracker.active_count_for_test(), 0);
    assert!(
        engine
            .remote_ai_native_cache
            .lock()
            .unwrap()
            .entries
            .back()
            .unwrap()
            .key
            == stored_key
    );
}

#[test]
fn idle_release_1308_remote_non_worker_model_epoch_does_not_change() {
    use crate::ai::final_pipeline::SelectedFinalAiModels;
    use crate::mangajanai_addon::{InstallationState, MangaAdmitted, Snapshot};
    let data = crate::data_dir::TestDataDirGuard::new();
    let worker = test_support::controlled_pipeline();
    let runtime =
        crate::ai::runtime::AiRuntime::empty_with_lifecycle_for_test(worker.owner.clone());
    let manager = crate::hq_model_addon::test_support::manager(data.path().join("models"));
    // This HQ model exists in the manager, but is outside the fake worker's
    // original engine set. Its DirectML epoch must stay independent of the pool.
    let kind = crate::ai::ModelKind::UpscaleNomosUni2x;
    manager.require_model_path(kind).unwrap();
    let selected = SelectedFinalAiModels {
        upscale: Some(kind.into()),
        ..Default::default()
    };
    let manga = MangaAdmitted::models_only(Arc::new(Snapshot {
        generation: 0,
        state: InstallationState::Missing,
    }));
    worker.owner.select_backend(crate::ai::AiBackend::TensorRt);
    worker.run_start();
    let before = remote_ai_model_epoch(&runtime, &manager, selected, &manga, None);
    assert!(matches!(
        before.routes.upscale,
        Some(TrtRouteGeneration::DirectMl { .. })
    ));
    let tracker = worker.owner.ai_use_tracker();
    tracker.request_early_release();
    assert!(tracker.consume_release_for_test());
    assert!(worker.owner.release_idle_worker());
    assert_eq!(
        before,
        remote_ai_model_epoch(&runtime, &manager, selected, &manga, None)
    );
    assert_eq!(worker.starts.load(Ordering::Acquire), 1);
    assert_eq!(worker.infer_calls.load(Ordering::Acquire), 0);
    assert_eq!(worker.owner.snapshot().phase, TrtWorkerPhase::Eligible);
}

#[test]
fn first_request_950_old_pool_completion_cannot_hit_during_same_revision_restart() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let worker = Arc::new(test_support::controlled_pipeline());
    let (engine, request, _) = fixture(data.path(), &worker);
    let retiring = worker.clone();
    let progress = Arc::new(OnLastTile {
        callback: move || retiring.report_worker_death(),
        fired: AtomicBool::new(false),
    });
    let (join, done) = spawn_request(engine.clone(), request.clone(), progress);
    worker.wait_for_start();
    worker.run_start();
    finish(join, done);
    worker.wait_for_start();
    assert_eq!(worker.owner.snapshot().phase, TrtWorkerPhase::Starting);
    let stored = stored_epoch(&engine).routes.upscale.unwrap();
    let pending = worker.owner.route_generation(KIND, None);
    assert!(matches!(stored, TrtRouteGeneration::Worker { .. }));
    assert!(matches!(pending, TrtRouteGeneration::DirectMl { .. }));
    assert_ne!(
        stored, pending,
        "old completion must not poll the pending lifecycle state"
    );
    assert_eq!(worker.infer_calls.load(Ordering::Acquire), 1);

    let (join, done) = spawn_request(
        engine.clone(),
        request.clone(),
        Arc::new(NoRemoteAiProgress),
    );
    assert!(
        matches!(
            done.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ),
        "an old pool result must miss while its replacement is starting"
    );
    worker.run_start();
    finish(join, done);
    let replacement = worker.owner.route_generation(KIND, None);
    match (stored, replacement) {
        (
            TrtRouteGeneration::Worker {
                revision: a,
                pool_id: old,
            },
            TrtRouteGeneration::Worker {
                revision: b,
                pool_id: new,
            },
        ) => {
            assert_eq!(a, b);
            assert_ne!(old, new);
        }
        _ => panic!("both completed requests must have worker provenance"),
    }
    assert_eq!(stored_epoch(&engine).routes.upscale, Some(replacement));
    assert_eq!(worker.infer_calls.load(Ordering::Acquire), 2);
    execute(&engine, &request, &NoRemoteAiProgress);
    assert_eq!(worker.infer_calls.load(Ordering::Acquire), 2);
    assert_eq!(worker.starts.load(Ordering::Acquire), 2);
}

#[test]
fn first_request_950_storage_keeps_pre_execution_model_file_identity() {
    let data = crate::data_dir::TestDataDirGuard::new();
    let worker = test_support::controlled_pipeline();
    let (engine, request, model) = fixture(data.path(), &worker);
    // Pause after the pre-execution key has been sampled, before any tile.
    let (join, done) = spawn_request(
        engine.clone(),
        request.clone(),
        Arc::new(NoRemoteAiProgress),
    );
    worker.wait_for_start();
    // Keep the complete pack valid while deterministically changing its cache identity.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&model)
        .unwrap();
    let modified = file.metadata().unwrap().modified().unwrap();
    file.set_modified(modified + Duration::from_secs(2))
        .unwrap();
    drop(file);
    worker.run_start();
    finish(join, done);
    let before = stored_epoch(&engine);
    // A second request sees the changed model identity and must execute again.
    execute(&engine, &request, &NoRemoteAiProgress);
    let after = stored_epoch(&engine);
    assert_eq!(before.routes, after.routes);
    assert_ne!(before.model_identity, after.model_identity);
    assert_eq!(worker.infer_calls.load(Ordering::Acquire), 2);
}

#[test]
fn builtin_engine_cache_update_changes_remote_route_without_replacing_pool() {
    use crate::ai::tensorrt_pack::BuiltinEngineSet;
    use crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner;
    let owner = TrtWorkerLifecycleOwner::attached_for_route_test();
    let before = owner.snapshot();
    let existing = owner.route_generation(KIND, None);
    let kind = crate::ai::ModelKind::UpscaleNomosUni2x;
    assert!(matches!(
        owner.route_generation(kind, None),
        TrtRouteGeneration::DirectMl { .. }
    ));
    owner.pack_updated(BuiltinEngineSet::for_test(Some(2)));
    assert_eq!(owner.snapshot(), before);
    assert_eq!(owner.route_generation(KIND, None), existing);
    assert_eq!(owner.route_generation(kind, None), existing);
}
