use super::*;
use crate::addon::{ModelFile, ModelPart};
use crate::vlm_addon_download::tests::{digest, ok, server};
use std::fs;

#[test]
fn mangajanai_948_release_builder_fixed_identity_matches_rust() {
    let builder = include_str!("../../tools/mangajanai_model/build_mangajanai_trt_addon.py");
    assert!(builder.contains(&format!("MODEL_ID = \"{MODEL_ID}\"")));
    for entry in ENGINES {
        let hash = entry
            .engine_filename
            .strip_prefix("TensorrtExecutionProvider_TRTKernel_graph_main_graph_")
            .unwrap()
            .strip_suffix("_0_0_fp16_sm80+.engine")
            .unwrap();
        assert!(
            builder.contains(&format!("\"{}\": \"{hash}\"", entry.kind.as_str())),
            "release builder mapping differs for {}",
            entry.kind.as_str()
        );
    }
}
pub(crate) fn fixture() -> (ModelIndex, Vec<Vec<u8>>) {
    let names = ENGINES
        .iter()
        .flat_map(|entry| {
            [
                (entry.engine_filename, FileKind::Model),
                (entry.profile_filename, FileKind::Profile),
            ]
        })
        .chain([
            ("LICENSE", FileKind::License),
            ("LICENSE-1.0.0", FileKind::License),
            ("NOTICE", FileKind::Notice),
        ]);
    let (files, bodies) = names
        .enumerate()
        .map(|(i, (name, kind))| {
            let body = format!("trt-file-{i:02}").into_bytes();
            (
                ModelFile {
                    name: name.into(),
                    kind,
                    bytes: body.len() as u64,
                    sha256: digest(&body),
                    license: LICENSE_HISTORY.into(),
                    parts: vec![],
                },
                body,
            )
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
        pack.join(AddonKind::MangaJaNaiTrt.index_name()),
        serde_json::to_vec(&index).unwrap(),
    )
    .unwrap();
    fs::write(pack.join("INSTALL_OK"), b"1\n").unwrap();
    fs::write(
        root.join("active.json"),
        serde_json::to_vec(&serde_json::json!({"schema":1,"model_id":MODEL_ID})).unwrap(),
    )
    .unwrap();
    (index, bodies)
}
#[test]
fn fixed_table_is_bijective_and_matches_the_model_table() {
    let mut names = HashSet::new();
    for (entry, model) in ENGINES.iter().zip(crate::mangajanai_addon::MODELS) {
        assert_eq!(entry.kind, model.kind);
        assert!(names.insert(entry.engine_filename));
        assert!(names.insert(entry.profile_filename));
        assert_eq!(
            entry.engine_filename.strip_suffix(".engine"),
            entry.profile_filename.strip_suffix(".profile")
        );
        assert!(entry.engine_filename.ends_with("_0_0_fp16_sm80+.engine"));
        assert_eq!(
            engine_entry(entry.kind).unwrap().engine_filename,
            entry.engine_filename
        );
        crate::addon::validate_name_for_kind(AddonKind::MangaJaNaiTrt, entry.engine_filename)
            .unwrap();
        assert!(
            crate::addon::validate_name_for_kind(AddonKind::MangaJaNai, entry.engine_filename)
                .is_err()
        );
    }
    assert_eq!(names.len(), 28);
    assert!(
        AddonKind::MangaJaNaiTrt
            .default_base_url()
            .ends_with("/mangajanai-trt-v1")
    );
    assert_eq!(
        AddonKind::MangaJaNaiTrt.index_name(),
        "mangajanai-trt-index.json"
    );
}
#[test]
fn index_requires_exact_names_kinds_and_all_metadata() {
    let (index, _) = fixture();
    index.validate_for(AddonKind::MangaJaNaiTrt).unwrap();
    assert_eq!(serde_json::to_value(FileKind::Profile).unwrap(), "profile");
    for i in 0..31 {
        let mut bad = index.clone();
        bad.files.remove(i);
        assert!(validate_index(&bad).is_err(), "missing {i}");
        let mut bad = index.clone();
        bad.files[i].kind = FileKind::Mmproj;
        assert!(validate_index(&bad).is_err(), "kind {i}");
        let mut bad = index.clone();
        bad.files[i].parts.push(ModelPart {
            name: "part".into(),
            bytes: 1,
            sha256: "a".repeat(64),
        });
        assert!(validate_index(&bad).is_err(), "parts {i}");
        let mut bad = index.clone();
        bad.files[i].bytes = 0;
        assert!(validate_index(&bad).is_err(), "empty {i}");
        let mut bad = index.clone();
        bad.files[i].bytes = MAX_FILE_BYTES + 1;
        assert!(validate_index(&bad).is_err(), "size {i}");
        let mut bad = index.clone();
        bad.files[i].license = "CC BY-NC 4.0".into();
        assert!(validate_index(&bad).is_err(), "license {i}");
        let mut bad = index.clone();
        bad.files[i].sha256 = "z".repeat(64);
        assert!(validate_index(&bad).is_err(), "hash {i}");
    }
    for name in [
        "../escape.engine",
        "x/y.engine",
        "x\\y.engine",
        "CON",
        "active.json",
        "INSTALL_OK",
        "REMOVE_PENDING",
        "mangajanai-trt-index.json",
        "unknown.engine",
        "NOTICE-NVIDIA.txt",
    ] {
        let mut bad = index.clone();
        bad.files[0].name = name.into();
        assert!(validate_index(&bad).is_err(), "{name}");
    }
    let mut bad = index.clone();
    bad.files[1].name = bad.files[0].name.to_ascii_uppercase();
    assert!(validate_index(&bad).is_err());
    let mut bad = index.clone();
    bad.files.iter_mut().for_each(|f| f.bytes = MAX_FILE_BYTES);
    assert!(validate_index(&bad).is_err());
    let mut bad = index.clone();
    bad.schema = 2;
    assert!(validate_index(&bad).is_err());
    let mut bad = index;
    bad.model_id = "wrong-version".into();
    assert!(validate_index(&bad).is_err());
}
#[test]
fn scan_distinguishes_missing_wrong_version_removal_and_corruption() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let check = || scan(root, &AtomicBool::new(false), PackVerification::Sha256);
    assert_eq!(
        check(),
        TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
    );
    let (mut index, _) = installed_fixture(root);
    let pack = root.join("packs").join(MODEL_ID);
    let state = check();
    let TrtEngineState::Usable(engines) = state else {
        panic!("not usable")
    };
    assert_eq!(engines.bytes, index.total_bytes());
    for entry in ENGINES {
        assert_eq!(engines.engine_dir(entry.kind), Some(pack.as_path()));
    }
    reserve_removal(root).unwrap();
    assert_eq!(
        check(),
        TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending)
    );
    assert!(matches!(
        readd(root, &AtomicBool::new(false)).unwrap(),
        TrtEngineState::Usable(_)
    ));
    index.model_id = "wrong-version".into();
    fs::write(
        pack.join(AddonKind::MangaJaNaiTrt.index_name()),
        serde_json::to_vec(&index).unwrap(),
    )
    .unwrap();
    assert_eq!(
        check(),
        TrtEngineState::Unusable(TrtEngineUnavailable::VersionMismatch)
    );
    installed_fixture(root);
    fs::remove_file(pack.join(ENGINES[0].profile_filename)).unwrap();
    assert!(matches!(
        check(),
        TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(_))
    ));
}
#[test]
fn startup_checks_sizes_and_install_while_readd_rehashes_all_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (index, bodies) = installed_fixture(root);
    let pack = root.join("packs").join(MODEL_ID);
    for (file, body) in index.files.iter().zip(bodies) {
        let path = pack.join(&file.name);
        fs::write(&path, vec![b'x'; body.len()]).unwrap();
        assert!(matches!(startup(root), TrtEngineState::Usable(_)));
        reserve_removal(root).unwrap();
        assert!(readd(root, &AtomicBool::new(false)).is_err());
        assert!(!root.join(REMOVE_PENDING).exists());
        fs::write(&path, b"x").unwrap();
        assert!(matches!(
            startup(root),
            TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(_))
        ));
        fs::write(path, body).unwrap();
    }
    fs::remove_file(pack.join("INSTALL_OK")).unwrap();
    assert_eq!(
        startup(root),
        TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
    );
}
#[test]
fn shared_downloader_installs_engine_and_profile_assets() {
    let temp = tempfile::tempdir().unwrap();
    let (index, bodies) = fixture();
    let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
    responses.extend(bodies.iter().map(|body| ok(body)));
    let (base, requests, join) = server(responses);
    crate::addon::install_with_progress_for_kind(
        AddonKind::MangaJaNaiTrt,
        temp.path(),
        &base,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    join.join().unwrap();
    let requests: Vec<_> = requests.try_iter().collect();
    assert_eq!(requests.len(), 32);
    assert!(requests[0].starts_with("GET /mangajanai-trt-index.json "));
    assert!(matches!(
        scan(
            temp.path(),
            &AtomicBool::new(false),
            PackVerification::Sha256
        ),
        TrtEngineState::Usable(_)
    ));
}

#[test]
fn generic_owner_cannot_remove_or_replace_an_engine_pack() {
    let temp = tempfile::tempdir().unwrap();
    installed_fixture(temp.path());
    let mut generic =
        crate::addon::ModelAddon::new_for_kind(AddonKind::MangaJaNaiTrt, temp.path().to_owned());
    assert!(generic.start_install().is_err());
    assert!(generic.start_remove().is_err());
    assert!(matches!(startup(temp.path()), TrtEngineState::Usable(_)));
    assert!(!temp.path().join(REMOVE_PENDING).exists());
}

#[test]
fn startup_reserved_removal_removes_installed_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("addons/mangajanai-trt");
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
    assert_eq!(
        startup(&root),
        TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
    );
    assert!(!root.exists());
    assert!(root.parent().unwrap().is_dir());
}

#[test]
fn startup_reserved_removal_removes_uninstalled_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("addons/mangajanai-trt");
    reserve_removal(&root).unwrap();
    assert!(root.join(REMOVE_PENDING).is_file());
    assert_eq!(
        startup(&root),
        TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
    );
    assert!(!root.exists());
    assert!(root.parent().unwrap().is_dir());
}

#[test]
fn startup_reserved_removal_keeps_unknown_root_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("addons/mangajanai-trt");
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
    assert_eq!(
        startup(&root),
        TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
    );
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
    let root = link.join("data/addons/mangajanai-trt");
    for installed in [false, true] {
        if installed {
            installed_fixture(&root);
        }
        reserve_removal(&root).unwrap();
        assert_eq!(
            startup(&root),
            TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
        );
        assert!(!root.exists());
        assert!(!real.join("data/addons/mangajanai-trt").exists());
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
        TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(_))
    ));
    assert!(reserve_removal(&root).is_err());
    assert!(outside.join(REMOVE_PENDING).is_file());
    assert!(outside.join("active.json").is_file());
    assert!(outside.join("packs").is_dir());
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"keep");
    assert!(fs::symlink_metadata(&root).is_ok());
}

#[cfg(windows)]
#[test]
fn startup_parent_junction_allows_engine_checks_and_reserved_removal() {
    let temp = tempfile::tempdir().unwrap();
    let real = temp.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::write(real.join("keep"), b"keep").unwrap();
    let link = temp.path().join("link");
    let _junction = crate::addon::TestJunction::new(&link, &real);
    let root = link.join("data/addons/mangajanai-trt");
    assert_eq!(
        startup(&root),
        TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
    );
    installed_fixture(&root);
    assert!(matches!(startup(&root), TrtEngineState::Usable(_)));
    reserve_removal(&root).unwrap();
    assert_eq!(
        startup(&root),
        TrtEngineState::Unusable(TrtEngineUnavailable::Missing)
    );
    assert!(!root.join("packs").exists());
    assert!(!root.join(REMOVE_PENDING).exists());
    assert_eq!(fs::read(real.join("keep")).unwrap(), b"keep");
}

#[cfg(windows)]
#[test]
fn startup_marker_check_failure_is_corrupt_but_failed_confirmed_removal_stays_pending() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("data/addons/mangajanai-trt");
    installed_fixture(&root);
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep"), b"keep").unwrap();
    {
        let _junction = crate::addon::TestJunction::new(&root.join(REMOVE_PENDING), &outside);
        assert!(matches!(
            startup(&root),
            TrtEngineState::Unusable(TrtEngineUnavailable::Corrupt(_))
        ));
    }
    reserve_removal(&root).unwrap();
    let _junction = crate::addon::TestJunction::new(&root.join("downloads"), &outside);
    assert_eq!(
        startup(&root),
        TrtEngineState::Unusable(TrtEngineUnavailable::RemovalPending)
    );
    assert!(root.join(REMOVE_PENDING).exists());
    assert_eq!(fs::read(outside.join("keep")).unwrap(), b"keep");
}
