//! Selection and per-model route transfer at the final AI worker boundary.
use super::*;
use crate::ai::trt_worker_lifecycle::{TrtWorkerLifecycleOwner, TrtWorkerPhase, test_support};
use crate::ai::upscale::AiProcessSizeLimit;
use crate::mangajanai_addon::{InstallationState, Snapshot};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Default)]
struct LoadingProgress(Mutex<Vec<ModelKind>>);

impl FinalAiProgressSink for LoadingProgress {
    fn loading_model(&self, kind: UpscaleModelRef) {
        self.0
            .lock()
            .unwrap()
            .push(kind.builtin().expect("builtin route fixture"));
    }
}

fn selection(snapshot: Snapshot) -> FinalAiSelection {
    FinalAiSelection {
        upscale: crate::ai::upscale_slots::AdmittedUpscaleSelection::builtin(
            crate::ai::upscale_selection::UpscaleRequest::Model(
                ModelKind::UpscaleRealEsrganAnime6B.into(),
            ),
        ),
        params: crate::adjustment::AdjustParams {
            denoise_model: Some(ModelKind::DenoiseRealplksr.as_str().into()),
            upscale_model: Some(ModelKind::UpscaleRealEsrganAnime6B.as_str().into()),
            manga_upscale: Some("all:2x".into()),
            ..Default::default()
        },
        mode: crate::settings::AiFeatureMode::HighQuality,
        upscale_limit: AiProcessSizeLimit::square(4096),
        manga_upscale_limit: AiProcessSizeLimit::square(4096),
        denoise_limit: AiProcessSizeLimit::square(4096),
        snapshot: Arc::new(snapshot).into(),
    }
}

fn prepare_selected(
    kind: ModelKind,
    path: PathBuf,
    owner: &Arc<TrtWorkerLifecycleOwner>,
    progress: &LoadingProgress,
    local_loads: &Mutex<Vec<(ModelKind, PathBuf)>>,
) -> PreparedModel {
    let cancel = AtomicBool::new(false);
    load_requested_model_with(
        Some(kind),
        progress,
        |resolved_kind| {
            assert_eq!(resolved_kind, kind);
            assert_eq!(progress.0.lock().unwrap().last(), Some(&kind));
            Some(path.clone())
        },
        |prepared_kind, prepared_path| {
            assert_eq!(prepared_kind, kind);
            assert_eq!(prepared_path, path);
            PreparedModel::prepare_with(
                prepared_kind,
                prepared_path,
                &cancel,
                || {
                    assert_eq!(progress.0.lock().unwrap().last(), Some(&kind));
                    owner.request_route(prepared_kind, None, &cancel)
                },
                |loaded_path: &Path| {
                    local_loads
                        .lock()
                        .unwrap()
                        .push((prepared_kind, loaded_path.to_owned()));
                    // Route/path transfer only; no inference or cache access in this seam.
                    Ok(None)
                },
            )
        },
    )
    .unwrap_or_else(|error| panic!("prepare selected model: {error}"))
    .expect("selected model must be prepared")
}

#[test]
fn nomosuni_selection_without_engine_set_uses_local_route_without_starting_the_fake_trt_worker() {
    let test_support::FakePipeline { owner, starts, .. } = test_support::fake_pipeline();
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("nomosuni.onnx");
    std::fs::write(&path, b"route fixture only").unwrap();
    let progress = LoadingProgress::default();
    let local_loads = Mutex::new(Vec::new());
    let prepared = prepare_selected(
        ModelKind::UpscaleNomosUni2x,
        path.clone(),
        &owner,
        &progress,
        &local_loads,
    );
    assert_eq!(prepared.tensors.scale, 2);
    assert!(!prepared.route.uses_worker());
    assert_eq!(prepared.tensors.tile_size, 192);
    assert_eq!(
        *local_loads.lock().unwrap(),
        vec![(ModelKind::UpscaleNomosUni2x, path)]
    );
    assert_eq!(starts.load(Ordering::Acquire), 0);
    assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
}

#[test]
fn first_request_950_updated_pack_routes_nomosuni_with_worker_tile_and_scale() {
    let test_support::FakePipeline { owner, starts, .. } = test_support::fake_pipeline();
    let cancel = AtomicBool::new(false);
    owner
        .request_route(ModelKind::UpscaleRealEsrganAnime6B, None, &cancel)
        .unwrap();
    owner.pack_updated(crate::ai::tensorrt_pack::BuiltinEngineSet::for_test(Some(
        2,
    )));
    let files = tempfile::tempdir().unwrap();
    let path = files.path().join("nomosuni.onnx");
    std::fs::write(&path, b"route fixture only").unwrap();
    let progress = LoadingProgress::default();
    let local_loads = Mutex::new(Vec::new());
    let prepared = prepare_selected(
        ModelKind::UpscaleNomosUni2x,
        path,
        &owner,
        &progress,
        &local_loads,
    );
    assert!(prepared.route.uses_worker());
    assert_eq!(prepared.tensors.tile_size, 256);
    assert_eq!(prepared.tensors.scale, 2);
    assert!(local_loads.lock().unwrap().is_empty());
    assert_eq!(starts.load(Ordering::Acquire), 1);
}

#[test]
fn first_request_950_denoise_and_manga_keep_distinct_model_paths_and_routes() {
    let test_support::FakePipeline {
        owner,
        fail: _fail,
        infer_calls: infers,
        starts,
    } = test_support::fake_pipeline();
    let source = Arc::new(egui::ColorImage::filled([2, 6], egui::Color32::WHITE));
    let choice = selection(Snapshot::installed_for_test(1));
    let (_, selected) = prepare_final_ai(source, false, &choice);
    assert_eq!(selected.denoise, Some(ModelKind::DenoiseRealplksr));
    assert_eq!(
        selected.upscale,
        Some(ModelKind::UpscaleMangaJaNai2x1200p.into())
    );
    assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
    assert_eq!(starts.load(Ordering::Acquire), 0);

    let files = tempfile::tempdir().unwrap();
    let denoise_path = files.path().join("denoise.onnx");
    let manga_path = files.path().join("manga.onnx");
    std::fs::write(&denoise_path, b"not loaded on the worker route").unwrap();
    std::fs::write(&manga_path, b"injected local model loader").unwrap();
    let progress = LoadingProgress::default();
    let local_loads = Mutex::new(Vec::new());
    let denoise = prepare_selected(
        selected.denoise.unwrap(),
        denoise_path.clone(),
        &owner,
        &progress,
        &local_loads,
    );
    let manga = prepare_selected(
        selected.upscale.unwrap().builtin().unwrap(),
        manga_path.clone(),
        &owner,
        &progress,
        &local_loads,
    );

    assert_eq!(denoise.kind, ModelKind::DenoiseRealplksr.into());
    assert_eq!(denoise.path, denoise_path);
    assert!(denoise.route.uses_worker());
    assert_eq!(manga.kind, ModelKind::UpscaleMangaJaNai2x1200p.into());
    assert_eq!(manga.path, manga_path);
    assert!(!manga.route.uses_worker());
    assert_eq!(starts.load(Ordering::Acquire), 1);
    assert_eq!(infers.load(Ordering::Acquire), 0);
    assert_eq!(
        *local_loads.lock().unwrap(),
        vec![(ModelKind::UpscaleMangaJaNai2x1200p, manga_path)]
    );
    assert_eq!(
        *progress.0.lock().unwrap(),
        vec![
            ModelKind::DenoiseRealplksr,
            ModelKind::UpscaleMangaJaNai2x1200p
        ]
    );
}

#[test]
fn first_request_950_missing_manga_resolves_to_trt_base_before_route_selection() {
    let test_support::FakePipeline {
        owner,
        fail: _fail,
        infer_calls: infers,
        starts,
    } = test_support::fake_pipeline();
    let source = Arc::new(egui::ColorImage::filled([2, 6], egui::Color32::WHITE));
    let choice = selection(Snapshot {
        generation: 2,
        state: InstallationState::Missing,
    });
    let (_, selected) = prepare_final_ai(source, false, &choice);
    assert_eq!(
        selected.upscale,
        Some(ModelKind::UpscaleRealEsrganAnime6B.into())
    );
    assert_eq!(
        selected.info.manga_unavailable,
        Some(crate::ai::upscale_selection::MangaUnavailable::NotInstalled)
    );
    assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
    assert_eq!(starts.load(Ordering::Acquire), 0);

    let files = tempfile::tempdir().unwrap();
    let base_path = files.path().join("anime.onnx");
    std::fs::write(&base_path, b"not loaded on the worker route").unwrap();
    let progress = LoadingProgress::default();
    let local_loads = Mutex::new(Vec::new());
    let prepared = prepare_selected(
        selected.upscale.unwrap().builtin().unwrap(),
        base_path.clone(),
        &owner,
        &progress,
        &local_loads,
    );
    assert_eq!(prepared.kind, ModelKind::UpscaleRealEsrganAnime6B.into());
    assert_eq!(prepared.path, base_path);
    assert!(prepared.route.uses_worker());
    assert!(local_loads.lock().unwrap().is_empty());
    assert_eq!(starts.load(Ordering::Acquire), 1);
    assert_eq!(infers.load(Ordering::Acquire), 0);
    assert_eq!(
        *progress.0.lock().unwrap(),
        vec![ModelKind::UpscaleRealEsrganAnime6B]
    );
}

#[test]
fn first_request_950_admitted_manga_runs_cold_worker_without_parent_session() {
    use crate::mangajanai_addon::MangaAdmitted;
    use crate::mangajanai_trt_addon::TrtEngineSnapshot;

    let directory = tempfile::tempdir().unwrap();
    let admitted = MangaAdmitted {
        models: Arc::new(Snapshot::installed_at_for_test(3, directory.path())),
        engines: Arc::new(TrtEngineSnapshot::usable_for_test(4)),
    };
    let manager = ModelManager::at_for_test(directory.path().join("unused-builtin-models"));
    for kind in [
        ModelKind::UpscaleMangaJaNai2x1200p,
        ModelKind::UpscaleMangaJaNai4x1200p,
    ] {
        let test_support::FakePipeline {
            owner,
            starts,
            infer_calls,
            ..
        } = test_support::fake_pipeline();
        let runtime = AiRuntime::empty_with_lifecycle_for_test(owner.clone());
        let progress = LoadingProgress::default();
        assert_eq!(owner.snapshot().phase, TrtWorkerPhase::Eligible);
        let output = execute_selected_final_ai(
            &runtime,
            &manager,
            FinalAiExecutionRequest {
                source: Arc::new(egui::ColorImage::filled([2, 6], egui::Color32::WHITE)),
                denoise_kind: None,
                upscale_kind: Some(kind.into()),
                upscale_snapshot: None,
                background_mode: 0,
                manga_levels_strength: 100,
                snapshot: admitted.clone(),
                info: AiResultInfo {
                    upscale_model: Some(kind.into()),
                    ..Default::default()
                },
            },
            &Arc::new(AtomicBool::new(false)),
            &progress,
        )
        .unwrap_or_else(|_| panic!("admitted MangaJaNai must complete through cold fake worker"));
        let scale = kind.pipeline_scale().unwrap() as usize;
        assert_eq!(output.image.resolution(), [2 * scale, 6 * scale]);
        assert!(output.used_upscale);
        assert_eq!(
            output.routes.upscale,
            Some(
                owner.route_generation(
                    kind,
                    super::super::trt_model_source::TrtModelSource::from_admitted(kind, &admitted)
                        .as_ref(),
                )
            )
        );
        assert_eq!(output.routes.denoise, None);
        assert!(!runtime.is_loaded(kind));
        assert_eq!(runtime.model_lease_count_for_test(kind), 0);
        assert_eq!(starts.load(Ordering::Acquire), 1);
        assert_eq!(infer_calls.load(Ordering::Acquire), 1);
        assert_eq!(*progress.0.lock().unwrap(), vec![kind]);
    }
}
