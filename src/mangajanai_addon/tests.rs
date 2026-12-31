use super::*;
use crate::addon::{ModelFile, ModelPart};
use crate::vlm_addon_download::tests::{digest, ok, response, server};
use std::fs;
use std::time::{Duration, Instant};

#[test]
fn mangajanai_size_limit_checking_wait_is_only_for_high_quality_overlay() {
    use crate::settings::AiFeatureMode;

    let source = SnapshotSource::fixed(Snapshot {
        generation: 969,
        state: InstallationState::Checking,
    });
    // Cancellation makes the waiting branch terminate deterministically; modes
    // which cannot use MangaJaNai must admit their ordinary-model snapshot first.
    let cancel = AtomicBool::new(true);
    for overlay in [
        None,
        Some("unknown:auto"),
        Some("mono:auto"),
        Some("all:2x"),
    ] {
        let params = crate::adjustment::AdjustParams {
            manga_upscale: overlay.map(str::to_owned),
            ..Default::default()
        };
        for mode in [
            AiFeatureMode::Disabled,
            AiFeatureMode::Light,
            AiFeatureMode::HighQuality,
        ] {
            let admitted = source.admit(&params, mode, &cancel);
            let should_wait =
                mode == AiFeatureMode::HighQuality && params.manga_overlay().is_some();
            assert_eq!(admitted.is_none(), should_wait, "{overlay:?} / {mode:?}");
            if let Some(admitted) = admitted {
                assert_eq!(admitted.models.generation, 969);
                assert!(matches!(admitted.models.state, InstallationState::Checking));
            }
        }
    }
}

fn test_owner(root: PathBuf) -> MangaJaNaiAddon {
    MangaJaNaiAddon::new_with_roots(root.clone(), root.join("test-engine-addon"))
}

fn fixture() -> (ModelIndex, Vec<Vec<u8>>) {
    let names = MODELS
        .iter()
        .map(|entry| (entry.filename, FileKind::Model))
        .chain([
            ("LICENSE", FileKind::License),
            ("LICENSE-1.0.0", FileKind::License),
            ("NOTICE", FileKind::Notice),
        ]);
    let (files, bodies) = names
        .enumerate()
        .map(|(i, (name, kind))| {
            let body = format!("tiny-file-{i:02}").into_bytes();
            let file = ModelFile {
                name: name.into(),
                kind,
                bytes: body.len() as u64,
                sha256: digest(&body),
                license: LICENSE_HISTORY.into(),
                parts: vec![],
            };
            (file, body)
        })
        .unzip();
    (
        ModelIndex {
            schema: 1,
            model_id: MODEL_ID.into(),
            files,
        },
        bodies,
    )
}

pub(crate) fn installed_fixture(root: &Path) -> (ModelIndex, Vec<Vec<u8>>) {
    let (index, bodies) = fixture();
    let pack = root.join("packs").join(MODEL_ID);
    fs::create_dir_all(&pack).unwrap();
    for (file, body) in index.files.iter().zip(&bodies) {
        fs::write(pack.join(&file.name), body).unwrap();
    }
    fs::write(
        pack.join(AddonKind::MangaJaNai.index_name()),
        serde_json::to_vec(&index).unwrap(),
    )
    .unwrap();
    fs::write(pack.join("INSTALL_OK"), b"1\n").unwrap();
    fs::write(
        root.join("active.json"),
        serde_json::to_vec(&serde_json::json!({"schema": 1, "model_id": MODEL_ID})).unwrap(),
    )
    .unwrap();
    (index, bodies)
}

fn wait(owner: &mut MangaJaNaiAddon) -> AddonEvent {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(event) = owner.poll() {
            return match event {
                MangaAddonEvent::Models(event) => event,
                MangaAddonEvent::Engines(_) => panic!("unexpected engine event"),
            };
        }
        assert!(
            Instant::now() < deadline,
            "MangaJaNai worker did not complete"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn mangajanai_concrete_models_roundtrip_and_stay_out_of_the_menu_and_trt() {
    let mut names = HashSet::new();
    let mut kinds = HashSet::new();
    for entry in MODELS {
        assert!(names.insert(entry.filename));
        assert!(kinds.insert(entry.kind));
        assert!(entry.kind.is_mangajanai());
        assert_eq!(ModelKind::from_str(entry.kind.as_str()), Some(entry.kind));
        assert!(entry.kind.display_label().contains("MangaJaNai"));
        assert!(!ModelKind::upscale_models().contains(&entry.kind));
        assert!(!crate::ai::trt_worker_lifecycle::model_uses_trt_worker(
            entry.kind
        ));
        assert!(!crate::ai::tensorrt_builder::supports_model(entry.kind));
        let diagnostic: crate::previous_run_diagnostics::checkpoint::DiagnosticModel =
            entry.kind.into();
        assert_eq!(
            serde_json::to_value(diagnostic).unwrap(),
            format!("{:?}", entry.kind)
        );
    }
    assert_eq!(ModelKind::upscale_models().len(), 6);
    assert_eq!(
        crate::ai::trt_worker_lifecycle::TRT_WORKER_MODEL_KINDS,
        [
            ModelKind::UpscaleRealEsrganX4Plus,
            ModelKind::UpscaleRealEsrganAnime6B,
            ModelKind::UpscaleRealEsrGeneralV3,
            ModelKind::UpscaleRealCugan4x,
            ModelKind::UpscaleNmkdSiax4x,
            ModelKind::UpscaleNomosUni2x,
            ModelKind::DenoiseRealplksr,
        ]
    );
    for kind in crate::ai::trt_worker_lifecycle::TRT_WORKER_MODEL_KINDS {
        assert!(!kind.is_mangajanai());
        assert!(crate::ai::tensorrt_builder::supports_model(kind));
    }
    assert_eq!(
        AddonKind::MangaJaNai.index_name(),
        "mangajanai-model-index.json"
    );
    assert!(
        AddonKind::MangaJaNai
            .default_base_url()
            .ends_with("/mangajanai-model-v1")
    );
}

#[test]
fn mangajanai_index_requires_the_exact_seventeen_name_kind_pairs() {
    let (index, _) = fixture();
    validate_index(&index).unwrap();
    assert!(index.validate_for(AddonKind::Depth).is_err());
    for i in 0..17 {
        let mut bad = index.clone();
        bad.files[i].kind = FileKind::Mmproj;
        assert!(validate_index(&bad).is_err(), "wrong kind {i}");
        let mut bad = index.clone();
        bad.files.remove(i);
        assert!(validate_index(&bad).is_err(), "missing {i}");
        let mut bad = index.clone();
        let file = &mut bad.files[i];
        file.parts.push(ModelPart {
            name: "other".into(),
            bytes: file.bytes,
            sha256: file.sha256.clone(),
        });
        assert!(validate_index(&bad).is_err(), "split file {i}");
    }
    for name in [
        "../escape.onnx",
        "/absolute.onnx",
        "dir\\x.onnx",
        "CON.onnx",
        "active.json",
        "INSTALL_OK",
        "REMOVE_PENDING",
        "mangajanai-model-index.json",
        "LICENSE",
        "unknown.onnx",
    ] {
        let mut bad = index.clone();
        bad.files[0].name = name.into();
        assert!(validate_index(&bad).is_err(), "{name}");
    }
    for change in 0..9 {
        let mut bad = index.clone();
        match change {
            0 => bad.schema = 2,
            1 => bad.model_id = "unexpected".into(),
            2 => bad.files[0].sha256 = "x".repeat(64),
            3 => bad.files[0].sha256 = "f".repeat(63),
            4 => bad.files[0].license = "CC-BY-NC-4.0 OR CC-BY-NC-SA-4.0".into(),
            5 => bad.files[0].bytes = 0,
            6 => bad.files[0].bytes = MAX_FILE_BYTES + 1,
            7 => bad
                .files
                .iter_mut()
                .for_each(|file| file.bytes = MAX_FILE_BYTES),
            _ => bad.files.push(bad.files[0].clone()),
        }
        assert!(validate_index(&bad).is_err(), "case {change}");
    }
}

#[test]
fn mangajanai_install_and_scan_rehash_all_seventeen_files() {
    let dir = tempfile::tempdir().unwrap();
    let (index, bodies) = fixture();
    let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
    responses.extend(bodies.iter().map(|body| ok(body)));
    let (base, requests, join) = server(responses);
    crate::addon::install_with_progress_for_kind(
        AddonKind::MangaJaNai,
        dir.path(),
        &base,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    join.join().unwrap();
    let requests: Vec<_> = requests.try_iter().collect();
    assert!(requests[0].starts_with("GET /mangajanai-model-index.json "));
    assert_eq!(requests.len(), 18);
    let pack = dir.path().join("packs").join(MODEL_ID);
    let check = || scan(dir.path(), &AtomicBool::new(false));
    let InstallationState::Installed(models) = check().unwrap() else {
        panic!("not installed")
    };
    assert_eq!(models.paths.len(), 14);
    for entry in MODELS {
        assert_eq!(
            models.path(entry.kind),
            Some(pack.join(entry.filename).as_path())
        );
    }
    for (file, body) in index.files.iter().zip(&bodies) {
        let path = pack.join(&file.name);
        fs::write(&path, vec![b'x'; body.len()]).unwrap();
        assert!(check().is_err(), "{} hash", file.name);
        fs::write(&path, b"x").unwrap();
        assert!(check().is_err(), "{} bytes", file.name);
        fs::remove_file(&path).unwrap();
        assert!(check().is_err(), "{} missing", file.name);
        fs::write(&path, body).unwrap();
    }
    assert!(matches!(check().unwrap(), InstallationState::Installed(_)));
    fs::remove_file(pack.join("INSTALL_OK")).unwrap();
    assert_eq!(check().unwrap(), InstallationState::Missing);
}

#[test]
fn mangajanai_invalid_index_size_or_hash_never_publishes() {
    for mode in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let (mut index, bodies) = fixture();
        if mode == 0 {
            index.files[0].kind = FileKind::Notice;
        }
        let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
        if mode == 1 {
            responses.push(ok(b"x"));
        }
        if mode == 2 {
            responses.push(ok(&vec![b'x'; bodies[0].len()]));
        }
        let (base, requests, join) = server(responses);
        assert!(
            crate::addon::install_with_progress_for_kind(
                AddonKind::MangaJaNai,
                dir.path(),
                &base,
                &AtomicBool::new(false),
                &|_| {}
            )
            .is_err()
        );
        join.join().unwrap();
        assert_eq!(requests.try_iter().count(), if mode == 0 { 1 } else { 2 });
        assert!(!dir.path().join("active.json").exists());
    }
}

#[test]
fn mangajanai_cancel_and_resume_uses_verified_partial_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (index, bodies) = fixture();
    let downloads = dir.path().join("downloads").join(MODEL_ID);
    fs::create_dir_all(&downloads).unwrap();
    let first = &bodies[0];
    fs::write(
        downloads.join(format!("{}.partial", index.files[0].name)),
        &first[..3],
    )
    .unwrap();
    let cancel = AtomicBool::new(false);
    let (base, _, join) = server(vec![ok(&serde_json::to_vec(&index).unwrap())]);
    let result = crate::addon::install_with_progress_for_kind(
        AddonKind::MangaJaNai,
        dir.path(),
        &base,
        &cancel,
        &|_| {
            cancel.store(true, Ordering::Relaxed);
        },
    );
    assert_eq!(result.unwrap_err(), AddonKind::MangaJaNai.cancelled());
    join.join().unwrap();
    assert!(!dir.path().join("active.json").exists());
    let mut responses = vec![
        ok(&serde_json::to_vec(&index).unwrap()),
        response(
            "206 Partial Content",
            &format!(
                "Content-Length: {}\r\nContent-Range: bytes 3-{}/{}\r\n",
                first.len() - 3,
                first.len() - 1,
                first.len()
            ),
            &first[3..],
        ),
    ];
    responses.extend(bodies[1..].iter().map(|body| ok(body)));
    let (base, requests, join) = server(responses);
    crate::addon::install_with_progress_for_kind(
        AddonKind::MangaJaNai,
        dir.path(),
        &base,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    join.join().unwrap();
    assert!(
        requests
            .try_iter()
            .nth(1)
            .unwrap()
            .to_ascii_lowercase()
            .contains("range: bytes=3-")
    );
    assert!(matches!(
        scan(dir.path(), &AtomicBool::new(false)).unwrap(),
        InstallationState::Installed(_)
    ));
}

#[test]
fn mangajanai_startup_accepts_same_size_hash_mismatches_without_scanning_again() {
    let temp = tempfile::tempdir().unwrap();
    let (index, _) = installed_fixture(temp.path());
    let pack = temp.path().join("packs").join(MODEL_ID);
    for file in &index.files {
        fs::write(pack.join(&file.name), vec![b'x'; file.bytes as usize]).unwrap();
    }
    let mut owner = test_owner(temp.path().to_owned());
    assert!(matches!(wait(&mut owner), AddonEvent::StatusChanged));
    let snapshot = owner.snapshot();
    let InstallationState::Installed(models) = &snapshot.state else {
        panic!("startup must trust install markers and matching sizes")
    };
    assert_eq!(models.model_id, MODEL_ID);
    assert_eq!(models.bytes, index.total_bytes());
    assert_eq!(models.paths.len(), MODELS.len());
    for entry in MODELS {
        assert_eq!(
            models.path(entry.kind),
            Some(pack.join(entry.filename).as_path())
        );
    }
    owner.request_scan().unwrap();
    assert!(!owner.is_busy());
    // The asynchronous demand channel used by consumers is also a no-op once ready.
    owner.snapshot_source().request_scan();
    assert!(owner.poll().is_none());
    assert!(!owner.is_busy());
    assert!(Arc::ptr_eq(&snapshot, &owner.snapshot()));
}

#[test]
fn mangajanai_startup_requires_active_pointer_and_install_sentinel() {
    for missing in ["active.json", "INSTALL_OK"] {
        let temp = tempfile::tempdir().unwrap();
        installed_fixture(temp.path());
        let path = if missing == "active.json" {
            temp.path().join(missing)
        } else {
            temp.path().join("packs").join(MODEL_ID).join(missing)
        };
        fs::remove_file(path).unwrap();
        let (state, event) = run_task(Task::Startup, temp.path(), &AtomicBool::new(false), &|_| {});
        assert_eq!(state, InstallationState::Missing, "{missing}");
        assert!(matches!(event, AddonEvent::StatusChanged));
    }
}

#[test]
fn mangajanai_startup_rejects_missing_or_wrong_size_files_without_notification() {
    for missing in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let (index, _) = installed_fixture(temp.path());
        let pack = temp.path().join("packs").join(MODEL_ID);
        // Check all indexed files, including licenses and notice.
        for file in &index.files {
            let path = pack.join(&file.name);
            if missing {
                fs::remove_file(&path).unwrap();
            } else {
                fs::write(&path, b"x").unwrap();
            }
            let (state, event) =
                run_task(Task::Startup, temp.path(), &AtomicBool::new(false), &|_| {});
            assert_eq!(
                state,
                InstallationState::Missing,
                "{} missing={missing}",
                file.name
            );
            assert!(matches!(event, AddonEvent::StatusChanged));
            fs::write(&path, vec![b'x'; file.bytes as usize]).unwrap();
        }
    }
}

#[test]
fn mangajanai_startup_validates_index_and_pointer_without_notification() {
    for case in 0..5 {
        let temp = tempfile::tempdir().unwrap();
        let (mut index, _) = installed_fixture(temp.path());
        let pack = temp.path().join("packs").join(MODEL_ID);
        match case {
            0 => fs::remove_file(pack.join(AddonKind::MangaJaNai.index_name())).unwrap(),
            1 => fs::write(
                pack.join(AddonKind::MangaJaNai.index_name()),
                b"invalid json",
            )
            .unwrap(),
            2 | 3 => {
                if case == 2 {
                    index.schema = 2;
                } else {
                    index.model_id = "other-model".into();
                }
                fs::write(
                    pack.join(AddonKind::MangaJaNai.index_name()),
                    serde_json::to_vec(&index).unwrap(),
                )
                .unwrap();
            }
            _ => {
                // The index is valid for MangaJaNai but does not match the pointer.
                let other = temp.path().join("packs/other-model");
                fs::rename(&pack, other).unwrap();
                fs::write(
                    temp.path().join("active.json"),
                    br#"{"schema":1,"model_id":"other-model"}"#,
                )
                .unwrap();
            }
        }
        let (state, event) = run_task(Task::Startup, temp.path(), &AtomicBool::new(false), &|_| {});
        assert_eq!(state, InstallationState::Missing, "case {case}");
        assert!(matches!(event, AddonEvent::StatusChanged));
    }
}

#[test]
fn mangajanai_explicit_rescan_rehashes_after_lightweight_startup() {
    let temp = tempfile::tempdir().unwrap();
    let (index, _) = installed_fixture(temp.path());
    fs::write(
        temp.path()
            .join("packs")
            .join(MODEL_ID)
            .join(&index.files[0].name),
        vec![b'x'; index.files[0].bytes as usize],
    )
    .unwrap();
    let mut owner = test_owner(temp.path().to_owned());
    wait(&mut owner);
    assert!(matches!(
        owner.snapshot().state,
        InstallationState::Installed(_)
    ));
    owner.rescan().unwrap();
    assert!(matches!(
        owner.snapshot().state,
        InstallationState::Checking
    ));
    assert!(matches!(wait(&mut owner), AddonEvent::Error { .. }));
    assert_eq!(owner.snapshot().state, InstallationState::Missing);
}

#[test]
fn mangajanai_owner_snapshot_reservation_readd_and_next_startup() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("mangajanai");
    let (index, bodies) = installed_fixture(&root);
    let mut owner = test_owner(root.clone());
    assert!(matches!(
        owner.snapshot().state,
        InstallationState::Checking
    ));
    assert!(matches!(wait(&mut owner), AddonEvent::StatusChanged));
    // Startup publishes installed paths without waiting for first use.
    assert!(matches!(
        owner.snapshot().state,
        InstallationState::Installed(_)
    ));
    let admitted = owner.snapshot();
    let kind = MODELS[0].kind;
    let path = admitted.path(kind).unwrap().to_owned();
    assert_eq!(fs::read(&path).unwrap(), bodies[0]);
    owner.request_scan().unwrap();
    assert!(!owner.is_busy());
    assert!(Arc::ptr_eq(&admitted, &owner.snapshot()));
    owner.start_remove().unwrap();
    let reserved = owner.snapshot();
    assert!(matches!(reserved.state, InstallationState::RemovalPending));
    assert!(reserved.path(kind).is_none());
    assert!(reserved.generation > admitted.generation);
    assert!(owner.start_install().is_err()); // Reservation and re-add cannot overlap.
    assert!(matches!(wait(&mut owner), AddonEvent::Removed));
    assert!(root.join(REMOVE_PENDING).exists());
    // Read-only scans cannot consume the marker or remove a running request's file.
    assert!(matches!(
        scan(&root, &AtomicBool::new(false)).unwrap(),
        InstallationState::Installed(_)
    ));
    assert!(root.join(REMOVE_PENDING).exists());
    assert_eq!(admitted.path(kind), Some(path.as_path()));
    assert_eq!(fs::read(&path).unwrap(), bodies[0]);
    owner.start_install().unwrap();
    assert!(matches!(
        owner.snapshot().state,
        InstallationState::Checking
    ));
    assert!(matches!(wait(&mut owner), AddonEvent::Installed { .. }));
    assert!(!root.join(REMOVE_PENDING).exists());
    assert_eq!(owner.snapshot().path(kind), Some(path.as_path()));
    for (file, body) in index.files.iter().zip(&bodies) {
        assert_eq!(
            fs::read(root.join("packs").join(MODEL_ID).join(&file.name)).unwrap(),
            *body
        );
    }
    owner.start_remove().unwrap();
    wait(&mut owner);
    drop(owner);
    // Startup consumes the reservation before it can publish installed paths.
    let mut next = test_owner(root.clone());
    assert!(next.snapshot().path(kind).is_none());
    wait(&mut next);
    assert!(matches!(next.snapshot().state, InstallationState::Missing));
    assert!(!path.exists());
    assert!(!root.join(REMOVE_PENDING).exists());
}

#[test]
fn mangajanai_scan_requested_once_during_startup_settles_by_polling_only() {
    for installed in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        if installed {
            let (index, _) = installed_fixture(temp.path());
            // A demand during startup must not upgrade it to a hash scan.
            fs::write(
                temp.path()
                    .join("packs")
                    .join(MODEL_ID)
                    .join(&index.files[0].name),
                vec![b'x'; index.files[0].bytes as usize],
            )
            .unwrap();
        }
        let mut owner = test_owner(temp.path().to_owned());
        owner.start(Task::Startup).unwrap();
        // Do not poll before admission: the owner still has Startup running,
        // even if its lightweight completion has already reached the channel.
        assert!(
            matches!(&owner.worker, Worker::Running(running) if matches!(running.task, Task::Startup))
        );
        owner.request_scan().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while owner.is_busy() {
            if let Some(MangaAddonEvent::Models(AddonEvent::Error { message })) = owner.poll() {
                panic!("startup/scan failed: {message}");
            }
            assert!(
                Instant::now() < deadline,
                "one scan request was lost at startup"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        match &owner.snapshot().state {
            InstallationState::Installed(models) if installed => {
                assert_eq!(models.paths.len(), 14);
            }
            InstallationState::Missing if !installed => {}
            state => panic!("unexpected settled state: {state:?}"),
        }
    }
}

#[test]
fn mangajanai_startup_removal_failure_preserves_marker_and_siblings() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("addons/mangajanai");
    let (index, _) = installed_fixture(&root);
    fs::write(root.join("active.json"), b"unreadable json").unwrap();
    assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
    let depth = temp.path().join("addons/depth");
    fs::create_dir_all(&depth).unwrap();
    fs::write(depth.join("active.json"), b"sibling").unwrap();
    fs::write(temp.path().join("settings.db"), b"user data").unwrap();
    reserve_removal(&root).unwrap();
    // A directory named like an owned file is kept, not an error, so hold a
    // listed file open without sharing to make its deletion fail.
    let model = root.join("packs").join(MODEL_ID).join(&index.files[0].name);
    let held = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&model)
            .unwrap()
    };
    let (state, event) = run_task(Task::Startup, &root, &AtomicBool::new(false), &|_| {});
    assert_eq!(state, InstallationState::RemovalPending);
    assert!(matches!(event, AddonEvent::Error { .. }));
    assert!(root.join(REMOVE_PENDING).exists());
    assert!(model.exists());
    drop(held);
    assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
    assert!(!model.exists());
    assert!(!root.join(REMOVE_PENDING).exists());
    assert_eq!(fs::read(depth.join("active.json")).unwrap(), b"sibling");
    assert_eq!(
        fs::read(temp.path().join("settings.db")).unwrap(),
        b"user data"
    );
}

#[test]
fn startup_reserved_removal_removes_installed_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("addons/mangajanai");
    let (index, _) = installed_fixture(&root);
    fs::write(root.join("active.json.tmp"), b"temporary").unwrap();
    let downloads = root.join("downloads").join(&index.model_id);
    let file = &index.files[0];
    let asset = file
        .parts
        .first()
        .map_or(file.name.as_str(), |part| part.name.as_str());
    fs::create_dir_all(&downloads).unwrap();
    fs::write(downloads.join(format!("{asset}.partial")), b"partial").unwrap();
    reserve_removal(&root).unwrap();
    assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
    assert!(!root.exists());
    assert!(root.parent().unwrap().is_dir());
}

#[test]
fn startup_reserved_removal_removes_uninstalled_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("addons/mangajanai");
    reserve_removal(&root).unwrap();
    assert!(root.join(REMOVE_PENDING).is_file());
    assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
    assert!(!root.exists());
    assert!(root.parent().unwrap().is_dir());
}

#[test]
fn startup_reserved_removal_keeps_unknown_root_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("addons/mangajanai");
    installed_fixture(&root);
    fs::write(root.join("unknown"), b"keep").unwrap();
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
    assert_eq!(fs::read(root.join("unknown")).unwrap(), b"keep");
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
fn startup_reserved_removal_through_parent_junction_removes_only_root() {
    let temp = tempfile::tempdir().unwrap();
    let real = temp.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::write(real.join("keep"), b"keep").unwrap();
    let link = temp.path().join("link");
    let _junction = crate::addon::TestJunction::new(&link, &real);
    let root = link.join("data/addons/mangajanai");
    for installed in [false, true] {
        if installed {
            installed_fixture(&root);
        }
        reserve_removal(&root).unwrap();
        assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
        assert!(!root.exists());
        assert!(!real.join("data/addons/mangajanai").exists());
        assert!(real.join("data/addons").is_dir());
        assert!(fs::symlink_metadata(&link).is_ok());
        assert_eq!(fs::read(real.join("keep")).unwrap(), b"keep");
    }
}

#[cfg(windows)]
#[test]
fn startup_root_junction_refuses_reserved_removal_and_preserves_target() {
    let temp = tempfile::tempdir().unwrap();
    let outside = temp.path().join("outside");
    installed_fixture(&outside);
    fs::write(outside.join("keep"), b"keep").unwrap();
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
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"keep");
    assert!(fs::symlink_metadata(&root).is_ok());
}

#[test]
fn mangajanai_readd_only_rescans_even_when_the_pack_is_broken() {
    let temp = tempfile::tempdir().unwrap();
    let (index, _) = installed_fixture(temp.path());
    reserve_removal(temp.path()).unwrap();
    let path = temp
        .path()
        .join("packs")
        .join(MODEL_ID)
        .join(MODELS[13].filename);
    let broken = vec![b'x'; index.files[13].bytes as usize];
    fs::write(&path, &broken).unwrap();
    let (state, event) = run_task(Task::Readd, temp.path(), &AtomicBool::new(false), &|_| {
        panic!("must not download")
    });
    assert_eq!(state, InstallationState::Missing);
    assert!(matches!(event, AddonEvent::Error { .. }));
    assert_eq!(fs::read(path).unwrap(), broken);
    assert!(!temp.path().join(REMOVE_PENDING).exists());
}

#[test]
fn mangajanai_generic_owner_cannot_replace_or_remove_an_admitted_pack() {
    let temp = tempfile::tempdir().unwrap();
    installed_fixture(temp.path());
    let mut generic =
        crate::addon::ModelAddon::new_for_kind(AddonKind::MangaJaNai, temp.path().to_owned());
    assert!(generic.start_install().is_err());
    assert!(generic.start_remove().is_err());
    assert!(matches!(
        scan(temp.path(), &AtomicBool::new(false)).unwrap(),
        InstallationState::Installed(_)
    ));
    assert!(!temp.path().join(REMOVE_PENDING).exists());
}

#[test]
fn mangajanai_worker_admission_waits_for_the_owners_scan_and_freezes_its_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    installed_fixture(dir.path());
    let mut owner = test_owner(dir.path().to_owned());
    let source = owner.snapshot_source();
    let (tx, rx) = mpsc::channel();
    let join = std::thread::spawn(move || {
        let params = crate::adjustment::AdjustParams {
            manga_upscale: Some("all:auto".into()),
            ..Default::default()
        };
        tx.send(source.admit(
            &params,
            crate::settings::AiFeatureMode::HighQuality,
            &AtomicBool::new(false),
        ))
        .unwrap();
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let accepted = loop {
        owner.poll();
        if let Ok(value) = rx.try_recv() {
            break value.unwrap();
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    };
    join.join().unwrap();
    assert!(matches!(
        accepted.models.state,
        InstallationState::Installed(_)
    ));
    let path = accepted.models.path(MODELS[0].kind).unwrap().to_owned();
    owner.start_remove().unwrap();
    wait(&mut owner);
    assert!(matches!(
        owner.snapshot().state,
        InstallationState::RemovalPending
    ));
    assert_eq!(accepted.models.path(MODELS[0].kind), Some(path.as_path()));
    assert!(path.exists());
}

fn wait_target(owner: &mut MangaJaNaiAddon) -> MangaAddonEvent {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(event) = owner.poll() {
            return event;
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}
#[test]
fn startup_scans_all_model_engine_presence_combinations_on_one_owner() {
    for models_present in [false, true] {
        for engines_present in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("mangajanai");
            let engine_root = temp.path().join("mangajanai-trt");
            if models_present {
                installed_fixture(&root);
            }
            if engines_present {
                trt::tests::installed_fixture(&engine_root);
            }
            let mut owner = MangaJaNaiAddon::new_with_roots(root, engine_root);
            assert!(matches!(
                wait_target(&mut owner),
                MangaAddonEvent::Models(AddonEvent::StatusChanged)
            ));
            let pair = owner.snapshot_source().admitted();
            assert_eq!(
                matches!(pair.models.state, InstallationState::Installed(_)),
                models_present
            );
            assert_eq!(
                matches!(pair.engines.state, TrtEngineState::Usable(_)),
                engines_present
            );
        }
    }
}
#[test]
fn parent_removal_reserves_both_and_readds_clear_only_their_own_marker() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("mangajanai");
    let engine_root = temp.path().join("mangajanai-trt");
    installed_fixture(&root);
    trt::tests::installed_fixture(&engine_root);
    let mut owner = MangaJaNaiAddon::new_with_roots(root.clone(), engine_root.clone());
    wait_target(&mut owner);
    let admitted = owner.snapshot_source().admitted();
    owner.start_remove().unwrap();
    assert!(matches!(
        owner.engine_snapshot().state,
        TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending)
    ));
    assert!(matches!(
        wait_target(&mut owner),
        MangaAddonEvent::Models(AddonEvent::Removed)
    ));
    assert!(root.join(REMOVE_PENDING).exists());
    assert!(engine_root.join(REMOVE_PENDING).exists());
    assert!(admitted.models.path(MODELS[0].kind).unwrap().exists());
    assert!(
        admitted
            .engines
            .engine_dir(MODELS[0].kind)
            .unwrap()
            .exists()
    );
    owner.start_install().unwrap();
    assert!(matches!(
        wait_target(&mut owner),
        MangaAddonEvent::Models(AddonEvent::Installed { .. })
    ));
    assert!(!root.join(REMOVE_PENDING).exists());
    assert!(engine_root.join(REMOVE_PENDING).exists());
    let model_snapshot = owner.snapshot();
    owner.start_engine_install().unwrap();
    assert!(matches!(
        wait_target(&mut owner),
        MangaAddonEvent::Engines(AddonEvent::Installed { .. })
    ));
    assert!(!engine_root.join(REMOVE_PENDING).exists());
    assert!(Arc::ptr_eq(&model_snapshot, &owner.snapshot()));
    assert_eq!(model_snapshot.generation, owner.snapshot().generation);
    owner.start_engine_remove().unwrap();
    wait_target(&mut owner);
    assert!(Arc::ptr_eq(&model_snapshot, &owner.snapshot()));
    assert!(!root.join(REMOVE_PENDING).exists());
    assert!(engine_root.join(REMOVE_PENDING).exists());
    drop(owner);
    let mut next = MangaJaNaiAddon::new_with_roots(root, engine_root.clone());
    wait_target(&mut next);
    assert!(matches!(
        next.snapshot().state,
        InstallationState::Installed(_)
    ));
    assert_eq!(
        next.engine_snapshot().state,
        TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
    );
    assert!(!engine_root.join("packs").exists());
}
#[test]
fn checking_engines_never_wait_and_admission_freezes_both_resources() {
    let params = crate::adjustment::AdjustParams {
        manga_upscale: Some("all:auto".into()),
        ..Default::default()
    };
    let pair = MangaAdmitted {
        models: Arc::new(Snapshot::installed_for_test(7)),
        engines: Arc::new(TrtEngineSnapshot {
            generation: 3,
            state: TrtEngineState::Checking,
        }),
    };
    let source = SnapshotSource::fixed_admitted(pair.clone());
    let admission = AdmissionSnapshot::capture(source.clone());
    assert!(matches!(admission, AdmissionSnapshot::Ready(_)));
    // Cancel would terminate a Checking-model wait. An already settled model is
    // admitted immediately even while its independent engine snapshot is Checking.
    let admitted = source
        .admit(
            &params,
            crate::settings::AiFeatureMode::HighQuality,
            &AtomicBool::new(true),
        )
        .unwrap();
    assert!(Arc::ptr_eq(&pair.models, &admitted.models));
    assert!(Arc::ptr_eq(&pair.engines, &admitted.engines));
    {
        let mut current = source.shared.0.lock().unwrap();
        current.engines = Arc::new(TrtEngineSnapshot::usable_for_test(4));
    }
    let frozen = admission
        .admit(
            &params,
            crate::settings::AiFeatureMode::HighQuality,
            &AtomicBool::new(false),
        )
        .unwrap();
    assert_eq!(frozen.engines.state, TrtEngineState::Checking);
    assert!(Arc::ptr_eq(&frozen.models, &source.snapshot()));
    assert!(
        source
            .admitted()
            .engines
            .engine_dir(MODELS[0].kind)
            .is_some()
    );
}
#[test]
fn model_readiness_message_allows_admission_before_engine_scan_completion() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = test_owner(temp.path().to_owned());
    owner.worker = Worker::Idle;
    let (tx, rx) = mpsc::sync_channel(8);
    let (next, _requests) = mpsc::channel();
    owner.worker = Worker::Running(Running {
        task: Task::Startup,
        rx,
        cancel: Arc::new(AtomicBool::new(false)),
        next,
    });
    tx.send(Message::ModelsReady(Snapshot::installed_for_test(0).state))
        .unwrap();
    assert!(owner.poll().is_none());
    assert!(matches!(
        owner.snapshot().state,
        InstallationState::Installed(_)
    ));
    assert!(matches!(
        owner.engine_snapshot().state,
        TrtEngineState::Checking
    ));
    let params = crate::adjustment::AdjustParams {
        manga_upscale: Some("all:auto".into()),
        ..Default::default()
    };
    let admitted = owner
        .snapshot_source()
        .admit(
            &params,
            crate::settings::AiFeatureMode::HighQuality,
            &AtomicBool::new(false),
        )
        .unwrap();
    assert!(matches!(admitted.engines.state, TrtEngineState::Checking));
}
#[test]
fn mangajanai_busy_model_demand_ignores_checking_engines_for_every_settled_state() {
    for state in [
        InstallationState::Missing,
        InstallationState::RemovalPending,
        Snapshot::installed_for_test(1).state,
    ] {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = test_owner(temp.path().to_owned());
        owner.set_state_for_test(state);
        let before = owner.snapshot_source().admitted();
        owner.request_scan().unwrap();
        owner.snapshot_source().request_scan();
        assert!(owner.poll().is_none());
        assert!(!owner.is_busy());
        assert!(!owner.engine_is_busy());
        assert!(matches!(owner.worker, Worker::Idle));
        let after = owner.snapshot_source().admitted();
        assert!(Arc::ptr_eq(&before.models, &after.models));
        assert!(Arc::ptr_eq(&before.engines, &after.engines));
        assert_eq!(after.engines.state, TrtEngineState::Checking);
    }
}

struct BlockedEngineWorker {
    tx: mpsc::SyncSender<Message>,
    release: mpsc::Sender<bool>,
    worker: std::thread::JoinHandle<()>,
}
impl BlockedEngineWorker {
    fn send(&self, message: Message) -> Result<(), mpsc::SendError<Message>> {
        let complete = matches!(&message, Message::Complete { .. });
        let result = self.tx.send(message);
        if complete {
            let _ = self.release.send(true);
        }
        result
    }
    fn join(self) {
        self.worker.join().unwrap();
    }
    fn disconnect(self) {
        self.release.send(false).unwrap();
        self.worker.join().unwrap();
    }
}

fn blocked_engine_worker(
    owner: &mut MangaJaNaiAddon,
    task: Task,
) -> (BlockedEngineWorker, Arc<AtomicBool>) {
    let (tx, rx) = mpsc::sync_channel(8);
    let (next, requests) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    owner.worker = Worker::Running(Running {
        task,
        rx,
        cancel: cancel.clone(),
        next,
    });
    let root = owner.root().to_owned();
    let engine_root = owner.engine_root().to_owned();
    let worker_tx = tx.clone();
    let worker = std::thread::spawn(move || {
        // The test owns the active engine phase. After its explicit I/O barrier,
        // run accepted commands through the real production task loop.
        if gate.recv() == Ok(true) {
            if let Ok(request) = requests.recv() {
                run_worker_tasks(request, &root, &engine_root, worker_tx, requests);
            }
        }
    });
    (
        BlockedEngineWorker {
            tx,
            release,
            worker,
        },
        cancel,
    )
}

#[test]
fn mangajanai_busy_model_removal_is_accepted_before_engine_startup_finishes() {
    for phase in [Task::Startup, Task::Scan] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("models");
        let engines = temp.path().join("engines");
        installed_fixture(&root);
        trt::tests::installed_fixture(&engines);
        let mut owner = MangaJaNaiAddon::new_with_roots(root.clone(), engines.clone());
        let (tx, cancel) = blocked_engine_worker(&mut owner, phase);
        tx.send(Message::ModelsReady(
            scan(&root, &AtomicBool::new(false)).unwrap(),
        ))
        .unwrap();
        assert!(owner.poll().is_none());
        assert!(!owner.is_busy());
        assert!(owner.engine_is_busy());
        assert!(
            matches!(&owner.worker, Worker::Running(running) if matches!(running.task, Task::EngineStartup | Task::EngineScan))
        );
        owner.start_remove().unwrap();
        let pending = owner.snapshot_source().admitted();
        assert!(matches!(
            pending.models.state,
            InstallationState::RemovalPending
        ));
        assert_eq!(
            pending.engines.state,
            TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending)
        );
        assert!(owner.is_busy());
        assert_eq!(owner.operation(), AddonOperation::Removing);
        assert_eq!(
            cancel.load(Ordering::Relaxed),
            matches!(phase, Task::Scan),
            "startup cleanup drains; superseded verification cancels"
        );
        assert!(!root.join(REMOVE_PENDING).exists());
        assert!(!engines.join(REMOVE_PENDING).exists());
        tx.send(Message::Complete {
            models: None,
            engines: Some(TrtEngineSnapshot::usable_for_test(0).state),
            event: MangaAddonEvent::Models(AddonEvent::StatusChanged),
        })
        .unwrap();
        assert!(matches!(
            wait_target(&mut owner),
            MangaAddonEvent::Models(AddonEvent::Removed)
        ));
        assert!(
            Arc::ptr_eq(&pending.engines, &owner.engine_snapshot()),
            "the stale engine result must never undo removal"
        );
        assert!(root.join(REMOVE_PENDING).exists());
        assert!(engines.join(REMOVE_PENDING).exists());
        assert!(root.join("packs").exists());
        assert!(engines.join("packs").exists());
        assert!(!owner.is_busy());
        tx.join();
    }
}

#[test]
fn mangajanai_busy_parent_removal_cancels_engine_download_before_dispatch() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("models");
    let engines = temp.path().join("engines");
    installed_fixture(&root);
    let mut owner = MangaJaNaiAddon::new_with_roots(root.clone(), engines.clone());
    owner.set_state_for_test(scan(&root, &AtomicBool::new(false)).unwrap());
    let models = owner.snapshot();
    let (tx, cancel) = blocked_engine_worker(&mut owner, Task::EngineInstall);
    assert!(!owner.is_busy());
    assert!(owner.engine_is_busy());
    owner.start_install().unwrap(); // Installed models remain an immediate no-op.
    assert!(Arc::ptr_eq(&models, &owner.snapshot()));
    assert!(!cancel.load(Ordering::Relaxed));
    owner.start_remove().unwrap();
    assert!(cancel.load(Ordering::Relaxed));
    assert_eq!(owner.engine_operation(), AddonOperation::Cancelling);
    let pending = owner.engine_snapshot();
    assert!(!root.join(REMOVE_PENDING).exists());
    assert!(!engines.join(REMOVE_PENDING).exists());
    // Completion may already have won the cancellation race. It still cannot
    // republish Usable or emit an Installed event after the accepted removal.
    tx.send(Message::Complete {
        models: None,
        engines: Some(TrtEngineSnapshot::usable_for_test(0).state),
        event: MangaAddonEvent::Engines(AddonEvent::Installed {
            model_id: trt::MODEL_ID.into(),
        }),
    })
    .unwrap();
    assert!(matches!(
        wait_target(&mut owner),
        MangaAddonEvent::Models(AddonEvent::Removed)
    ));
    assert!(Arc::ptr_eq(&pending, &owner.engine_snapshot()));
    assert!(owner.poll().is_none());
    assert!(root.join(REMOVE_PENDING).exists());
    assert!(engines.join(REMOVE_PENDING).exists());
    tx.join();
}

#[test]
fn mangajanai_busy_queued_model_cancellation_survives_engine_scan_dispatch() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = test_owner(temp.path().to_owned());
    owner.set_state_for_test(InstallationState::Missing);
    let (tx, engine_cancel) = blocked_engine_worker(&mut owner, Task::EngineScan);
    owner.start_install().unwrap();
    assert!(!engine_cancel.load(Ordering::Relaxed));
    owner.cancel();
    assert_eq!(owner.operation(), AddonOperation::Cancelling);
    tx.send(Message::Complete {
        models: None,
        engines: Some(TrtEngineSnapshot::missing().state),
        event: MangaAddonEvent::Engines(AddonEvent::StatusChanged),
    })
    .unwrap();
    // The cancelled install must stop before fetching any index or writing files.
    assert!(matches!(
        wait_target(&mut owner),
        MangaAddonEvent::Models(AddonEvent::Cancelled)
    ));
    assert!(!temp.path().join("downloads").exists());
    assert_eq!(owner.snapshot().state, InstallationState::Missing);
    tx.join();
}

#[test]
fn mangajanai_busy_engine_disconnect_preserves_published_model_readiness() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = test_owner(temp.path().to_owned());
    let (tx, _) = blocked_engine_worker(&mut owner, Task::Startup);
    tx.send(Message::ModelsReady(Snapshot::installed_for_test(1).state))
        .unwrap();
    owner.poll();
    let models = owner.snapshot();
    tx.disconnect();
    assert!(matches!(
        owner.poll(),
        Some(MangaAddonEvent::Engines(AddonEvent::Error { .. }))
    ));
    assert!(Arc::ptr_eq(&models, &owner.snapshot()));
    assert!(!owner.is_busy());
}

#[test]
fn mangajanai_busy_drop_cancels_both_active_and_accepted_tasks() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = test_owner(temp.path().to_owned());
    owner.set_state_for_test(InstallationState::Missing);
    let (_tx, active_cancel) = blocked_engine_worker(&mut owner, Task::EngineScan);
    owner.start_install().unwrap();
    let Worker::DrainingFor { next, .. } = &owner.worker else {
        panic!("accepted model task")
    };
    let next_cancel = next.cancel.clone();
    drop(owner);
    assert!(active_cancel.load(Ordering::Relaxed));
    assert!(next_cancel.load(Ordering::Relaxed));
}

#[test]
fn mangajanai_busy_accepted_removal_survives_owner_close_before_engine_completion() {
    for task in [Task::EngineInstall, Task::EngineStartup] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("models");
        let engines = temp.path().join("engines");
        installed_fixture(&root);
        trt::tests::installed_fixture(&engines);
        let mut owner = MangaJaNaiAddon::new_with_roots(root.clone(), engines.clone());
        owner.set_state_for_test(scan(&root, &AtomicBool::new(false)).unwrap());
        let (blocked, _) = blocked_engine_worker(&mut owner, task);
        owner.start_remove().unwrap();
        assert!(!root.join(REMOVE_PENDING).exists());
        assert!(!engines.join(REMOVE_PENDING).exists());
        drop(owner);
        // Even with no result receiver, the worker must drain its already-owned
        // removal command rather than depending on another UI poll to launch it.
        assert!(
            blocked
                .send(Message::Complete {
                    models: None,
                    engines: None,
                    event: MangaAddonEvent::Engines(AddonEvent::Cancelled)
                })
                .is_err()
        );
        blocked.join();
        assert!(root.join(REMOVE_PENDING).exists());
        assert!(engines.join(REMOVE_PENDING).exists());
        assert!(root.join("packs").exists());
        assert!(engines.join("packs").exists());
    }
}

#[test]
fn mangajanai_busy_worker_drains_accepted_removal_when_results_are_closed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("models");
    let engines = temp.path().join("engines");
    installed_fixture(&root);
    trt::tests::installed_fixture(&engines);
    let (tx, results) = mpsc::sync_channel(8);
    let (commands, requests) = mpsc::channel();
    commands
        .send(ScheduledTask {
            task: Task::ReserveRemoval,
            cancel: Arc::new(AtomicBool::new(true)),
        })
        .unwrap_or_else(|_| panic!("queue removal"));
    drop(results);
    drop(commands);
    // Exercise the production loop's failed engine-completion send itself:
    // the closed GUI must not prevent receiving the buffered removal command.
    run_worker_tasks(
        ScheduledTask {
            task: Task::EngineScan,
            cancel: Arc::new(AtomicBool::new(false)),
        },
        &root,
        &engines,
        tx,
        requests,
    );
    assert!(root.join(REMOVE_PENDING).exists());
    assert!(engines.join(REMOVE_PENDING).exists());
    assert!(root.join("packs").exists());
    assert!(engines.join("packs").exists());
}

#[test]
fn mangajanai_busy_model_readd_keeps_a_still_applicable_engine_scan_result() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("models");
    let engines = temp.path().join("engines");
    installed_fixture(&root);
    trt::tests::installed_fixture(&engines);
    let mut owner = MangaJaNaiAddon::new_with_roots(root, engines.clone());
    owner.set_state_for_test(InstallationState::RemovalPending);
    let (blocked, cancel) = blocked_engine_worker(&mut owner, Task::EngineScan);
    owner.start_install().unwrap();
    assert!(!cancel.load(Ordering::Relaxed));
    let state = trt::scan(
        &engines,
        &AtomicBool::new(false),
        crate::addon::PackVerification::Sha256,
    );
    assert!(matches!(state, TrtEngineState::Usable(_)));
    blocked
        .send(Message::Complete {
            models: None,
            engines: Some(state.clone()),
            event: MangaAddonEvent::Engines(AddonEvent::StatusChanged),
        })
        .unwrap();
    assert!(matches!(
        wait_target(&mut owner),
        MangaAddonEvent::Models(AddonEvent::Installed { .. })
    ));
    assert!(matches!(
        owner.snapshot().state,
        InstallationState::Installed(_)
    ));
    assert_eq!(owner.engine_snapshot().state, state);
    blocked.join();
}

#[test]
fn broken_engine_readd_is_unusable_and_does_not_change_model_identity() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("mangajanai");
    let engine_root = temp.path().join("mangajanai-trt");
    installed_fixture(&root);
    let (index, _) = trt::tests::installed_fixture(&engine_root);
    let mut owner = MangaJaNaiAddon::new_with_roots(root, engine_root.clone());
    wait_target(&mut owner);
    let models = owner.snapshot();
    owner.start_engine_remove().unwrap();
    wait_target(&mut owner);
    fs::write(
        engine_root
            .join("packs")
            .join(trt::MODEL_ID)
            .join(&index.files[0].name),
        vec![b'x'; index.files[0].bytes as usize],
    )
    .unwrap();
    owner.start_engine_install().unwrap();
    assert!(matches!(
        wait_target(&mut owner),
        MangaAddonEvent::Engines(AddonEvent::Error { .. })
    ));
    assert!(matches!(
        owner.engine_snapshot().state,
        TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(_))
    ));
    assert!(Arc::ptr_eq(&models, &owner.snapshot()));
}

#[test]
fn startup_links_a_preexisting_parent_marker_before_consuming_both_packs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("mangajanai");
    let engine_root = temp.path().join("mangajanai-trt");
    installed_fixture(&root);
    trt::tests::installed_fixture(&engine_root);
    reserve_removal(&root).unwrap();
    let sibling = temp.path().join("depth");
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("kept"), b"sibling").unwrap();
    let mut owner = MangaJaNaiAddon::new_with_roots(root.clone(), engine_root.clone());
    wait_target(&mut owner);
    assert_eq!(owner.snapshot().state, InstallationState::Missing);
    assert_eq!(
        owner.engine_snapshot().state,
        TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
    );
    assert!(!root.join("packs").exists());
    assert!(!engine_root.join("packs").exists());
    assert!(!root.join(REMOVE_PENDING).exists());
    assert!(!engine_root.join(REMOVE_PENDING).exists());
    assert_eq!(fs::read(sibling.join("kept")).unwrap(), b"sibling");
}

#[cfg(windows)]
#[test]
fn startup_parent_junction_preserves_states_and_links_only_confirmed_removal_to_trt() {
    let temp = tempfile::tempdir().unwrap();
    let real = temp.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::write(real.join("keep"), b"keep").unwrap();
    let link = temp.path().join("link");
    let _junction = crate::addon::TestJunction::new(&link, &real);
    let root = link.join("data/addons/mangajanai");
    let engine_root = link.join("data/addons/mangajanai-trt");
    let cancel = AtomicBool::new(false);
    let (state, event) = run_task(Task::Startup, &root, &cancel, &|_| {});
    assert_eq!(state, InstallationState::Missing);
    assert!(matches!(event, AddonEvent::StatusChanged));
    installed_fixture(&root);
    trt::tests::installed_fixture(&engine_root);
    for removal in [false, true] {
        if removal {
            reserve_removal(&root).unwrap();
        }
        let ready = std::cell::RefCell::new(None);
        let (_, engines, event) = run_owner_task(
            Task::Startup,
            &root,
            &engine_root,
            &cancel,
            &|_| {},
            &|state| *ready.borrow_mut() = Some(state),
        );
        assert!(matches!(
            event,
            MangaAddonEvent::Models(AddonEvent::StatusChanged)
        ));
        if removal {
            assert_eq!(ready.into_inner().unwrap(), InstallationState::Missing);
            assert_eq!(
                engines.unwrap(),
                TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
            );
            assert!(!root.join("packs").exists());
            assert!(!engine_root.join("packs").exists());
            assert!(!root.join(REMOVE_PENDING).exists());
            assert!(!engine_root.join(REMOVE_PENDING).exists());
        } else {
            assert!(matches!(
                ready.into_inner().unwrap(),
                InstallationState::Installed(_)
            ));
            assert!(matches!(engines.unwrap(), TrtEngineState::Usable(_)));
        }
    }
    assert_eq!(fs::read(real.join("keep")).unwrap(), b"keep");
}

#[cfg(windows)]
#[test]
fn startup_marker_check_failure_is_missing_but_failed_confirmed_removal_stays_pending() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("data/addons/mangajanai");
    let engine_root = temp.path().join("data/addons/mangajanai-trt");
    installed_fixture(&root);
    trt::tests::installed_fixture(&engine_root);
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"keep").unwrap();
    let cancel = AtomicBool::new(false);
    {
        let _junction = crate::addon::TestJunction::new(&root.join(REMOVE_PENDING), &outside);
        assert!(matches!(
            startup(&root),
            Err(crate::addon::StartupError::Check(_))
        ));
        let ready = std::cell::RefCell::new(None);
        let (_, engines, event) = run_owner_task(
            Task::Startup,
            &root,
            &engine_root,
            &cancel,
            &|_| {},
            &|state| *ready.borrow_mut() = Some(state),
        );
        assert_eq!(ready.into_inner().unwrap(), InstallationState::Missing);
        assert!(matches!(
            event,
            MangaAddonEvent::Models(AddonEvent::Error { .. })
        ));
        assert!(matches!(engines.unwrap(), TrtEngineState::Usable(_)));
        assert!(!engine_root.join(REMOVE_PENDING).exists());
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
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"keep");
}

#[test]
fn startup_disconnect_is_missing_and_reserve_removal_disconnect_stays_pending() {
    for task in [Task::Startup, Task::ReserveRemoval, Task::EngineStartup] {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = test_owner(temp.path().to_owned());
        let (tx, rx) = mpsc::sync_channel(8);
        let (next, _requests) = mpsc::channel();
        owner.worker = Worker::Running(Running {
            task,
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
            next,
        });
        drop(tx);
        assert!(matches!(
            owner.poll(),
            Some(
                MangaAddonEvent::Models(AddonEvent::Error { .. })
                    | MangaAddonEvent::Engines(AddonEvent::Error { .. })
            )
        ));
        if matches!(task, Task::ReserveRemoval) {
            assert_eq!(owner.snapshot().state, InstallationState::RemovalPending);
        } else if matches!(task, Task::Startup) {
            assert_eq!(owner.snapshot().state, InstallationState::Missing);
        }
        assert!(matches!(
            owner.engine_snapshot().state,
            TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(_))
        ));
    }
}
