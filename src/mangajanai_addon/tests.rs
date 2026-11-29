use super::*;
use crate::addon::{ModelFile, ModelPart};
use crate::vlm_addon_download::tests::{digest, ok, response, server};
use std::fs;
use std::time::{Duration, Instant};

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
            return event;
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
    assert_eq!(ModelKind::upscale_models().len(), 5);
    assert_eq!(
        crate::ai::trt_worker_lifecycle::TRT_WORKER_MODEL_KINDS,
        [
            ModelKind::UpscaleRealEsrganX4Plus,
            ModelKind::UpscaleRealEsrganAnime6B,
            ModelKind::UpscaleRealCugan4x,
            ModelKind::UpscaleNmkdSiax4x,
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
    let mut owner = MangaJaNaiAddon::new(temp.path().to_owned());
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
    let mut owner = MangaJaNaiAddon::new(temp.path().to_owned());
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
    let mut owner = MangaJaNaiAddon::new(root.clone());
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
    let mut next = MangaJaNaiAddon::new(root.clone());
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
        let mut owner = MangaJaNaiAddon::new(temp.path().to_owned());
        owner.start(Task::Startup).unwrap();
        // Do not poll before admission: the owner still has Startup running,
        // even if its lightweight completion has already reached the channel.
        assert!(
            matches!(&owner.worker, Worker::Running(running) if matches!(running.task, Task::Startup))
        );
        owner.request_scan().unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while owner.is_busy() {
            if let Some(AddonEvent::Error { message }) = owner.poll() {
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
    installed_fixture(&root);
    fs::write(root.join("active.json"), b"unreadable json").unwrap();
    assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
    let depth = temp.path().join("addons/depth");
    fs::create_dir_all(&depth).unwrap();
    fs::write(depth.join("active.json"), b"sibling").unwrap();
    fs::write(temp.path().join("settings.db"), b"user data").unwrap();
    reserve_removal(&root).unwrap();
    // Force deletion failure without links or OS-specific file locks.
    fs::remove_file(root.join("active.json")).unwrap();
    fs::create_dir(root.join("active.json")).unwrap();
    let (state, event) = run_task(Task::Startup, &root, &AtomicBool::new(false), &|_| {});
    assert_eq!(state, InstallationState::RemovalPending);
    assert!(matches!(event, AddonEvent::Error { .. }));
    assert!(root.join(REMOVE_PENDING).exists());
    fs::remove_dir(root.join("active.json")).unwrap();
    assert_eq!(startup(&root).unwrap(), InstallationState::Missing);
    assert_eq!(fs::read(depth.join("active.json")).unwrap(), b"sibling");
    assert_eq!(
        fs::read(temp.path().join("settings.db")).unwrap(),
        b"user data"
    );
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
    let mut owner = MangaJaNaiAddon::new(dir.path().to_owned());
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
    assert!(matches!(accepted.state, InstallationState::Installed(_)));
    let path = accepted.path(MODELS[0].kind).unwrap().to_owned();
    owner.start_remove().unwrap();
    wait(&mut owner);
    assert!(matches!(
        owner.snapshot().state,
        InstallationState::RemovalPending
    ));
    assert_eq!(accepted.path(MODELS[0].kind), Some(path.as_path()));
    assert!(path.exists());
}
