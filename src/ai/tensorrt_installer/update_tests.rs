use super::super::trt_engine_table;
use super::update::{apply_update, partial_path, prepare_partial, prepare_update};
use super::*;
use std::io::Cursor;

struct MemorySource {
    manifest: serde_json::Value,
    bodies: BTreeMap<String, Vec<u8>>,
    downloads: Vec<(String, u64)>,
    cancel_download: bool,
    sentinel: PathBuf,
    expected_sentinel: Option<Vec<u8>>,
}

impl InstallSource for MemorySource {
    fn manifest(&mut self, _: &Arc<AtomicBool>) -> Result<Manifest, String> {
        serde_json::from_value(self.manifest.clone()).map_err(|e| e.to_string())
    }
    fn download(
        &mut self,
        asset: &AssetEntry,
        partial: &Path,
        cancel: &Arc<AtomicBool>,
        _: &mpsc::Sender<InstallProgress>,
    ) -> Result<(), String> {
        assert_eq!(
            fs::read(&self.sentinel).ok(),
            self.expected_sentinel,
            "INSTALL_OK must remain untouched throughout preparation"
        );
        let offset = fs::metadata(partial).map(|m| m.len()).unwrap_or(0);
        self.downloads.push((asset.name.clone(), offset));
        let body = self.bodies.get(&asset.name).unwrap();
        let mut output = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(partial)
            .unwrap();
        if self.cancel_download {
            output
                .write_all(&body[offset as usize..body.len().div_ceil(2)])
                .unwrap();
            cancel.store(true, Ordering::SeqCst);
            return Err(CANCEL_MESSAGE.into());
        }
        if offset > 0 {
            assert_eq!(fs::read(partial).unwrap(), body[..offset as usize]);
        }
        output.write_all(&body[offset as usize..]).unwrap();
        Ok(())
    }
}

fn asset(name: &str, body: &[u8]) -> serde_json::Value {
    serde_json::json!({"name": name, "bytes": body.len(), "sha256": hex_encode(&Sha256::digest(body))})
}

fn engine_bodies() -> BTreeMap<String, Vec<u8>> {
    let mut bodies = BTreeMap::new();
    for entry in trt_engine_table::ENGINES {
        for name in std::iter::once(entry.engine_filename).chain(entry.profile_filename) {
            bodies.insert(
                format!("{}/{}", entry.kind.as_str(), name),
                format!("fixture:{name}").into_bytes(),
            );
        }
    }
    bodies
}

fn make_zip(bodies: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in bodies {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

struct Fixture {
    _temp: tempfile::TempDir,
    paths: InstallPaths,
    source: MemorySource,
    cancel: Arc<AtomicBool>,
    tx: mpsc::Sender<InstallProgress>,
    rx: mpsc::Receiver<InstallProgress>,
}

impl Fixture {
    fn new(installed: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let paths = InstallPaths::new(temp.path());
        fs::create_dir_all(&paths.pack).unwrap();
        let mut bodies = BTreeMap::new();
        let mut common = Vec::new();
        let dlls = std::iter::once("onnxruntime.dll").chain(
            tensorrt_pack::PACK_ASSETS
                .iter()
                .copied()
                .filter(|name| name.ends_with(".dll") && *name != "onnxruntime.dll"),
        );
        for (index, name) in dlls.enumerate() {
            let name = name.to_owned();
            let body = format!("runtime-bytes:{index}").into_bytes();
            common.push(asset(&name, &body));
            if installed {
                fs::write(paths.pack.join(&name), &body).unwrap();
            }
            bodies.insert(name, body);
        }
        let mut notices = Vec::new();
        for name in [
            "LICENSE-onnxruntime.txt",
            "NOTICE-NVIDIA.txt",
            "NOTICE-models.txt",
            "LICENSE-models.txt",
        ] {
            let body = format!("r2 notice:{name}").into_bytes();
            notices.push(asset(name, &body));
            if installed {
                fs::write(
                    paths.pack.join(name),
                    if name == "LICENSE-onnxruntime.txt" {
                        body.as_slice()
                    } else {
                        b"old notice"
                    },
                )
                .unwrap();
            }
            bodies.insert(name.into(), body);
        }
        let engine_files = engine_bodies();
        if installed {
            for entry in trt_engine_table::engines_for_set(None) {
                for name in std::iter::once(entry.engine_filename).chain(entry.profile_filename) {
                    let relative = format!("{}/{}", entry.kind.as_str(), name);
                    let path = paths.engines.join(&relative);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, &engine_files[&relative]).unwrap();
                }
            }
        }
        let zip_name = "engines-ampere_plus.zip";
        let zip = make_zip(&engine_files);
        let zip_asset = asset(zip_name, &zip);
        bodies.insert(zip_name.into(), zip);
        if installed {
            fs::write(paths.pack.join(zip_name), b"old v3 zip").unwrap();
        }
        let sentinel = paths.pack.join("INSTALL_OK");
        if installed {
            fs::write(&sentinel, b"{\"version\":3}").unwrap();
        }
        let source = MemorySource {
            manifest: serde_json::json!({
                "manifest_format":3, "pack_version":3, "versions":{}, "common":common,
                "notices":notices, "engines":[{"id":"ampere_plus", "compute_capability_min":80,
                    "human_label":"Ampere+", "engine_set":2, "files":[zip_asset]}],
                "common_total_bytes":0, "created_at":"fixture"
            }),
            bodies,
            downloads: Vec::new(),
            cancel_download: false,
            expected_sentinel: fs::read(&sentinel).ok(),
            sentinel,
        };
        let (tx, rx) = mpsc::channel();
        Self {
            _temp: temp,
            paths,
            source,
            cancel: Arc::new(AtomicBool::new(false)),
            tx,
            rx,
        }
    }
    fn run(&mut self, operation: InstallOperation) -> InstallOutcome {
        run_install_at(
            &self.paths,
            None,
            operation,
            &self.cancel,
            &self.tx,
            &mut self.source,
        )
    }
    fn active(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn collect(path: &Path, result: &mut BTreeMap<PathBuf, Vec<u8>>) {
            if !path.exists() {
                return;
            }
            for entry in fs::read_dir(path).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    collect(&path, result);
                } else if !path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .ends_with(".partial")
                {
                    result.insert(path.clone(), fs::read(path).unwrap());
                }
            }
        }
        let mut result = BTreeMap::new();
        collect(&self.paths.pack, &mut result);
        collect(&self.paths.engines, &mut result);
        result
    }
    fn parsed(&mut self) -> Manifest {
        let mut manifest = self.source.manifest(&self.cancel).unwrap();
        validate_manifest(&mut manifest).unwrap();
        manifest
    }
}

fn assert_removed_components_and_fresh_install(f: &mut Fixture) {
    let remaining: BTreeMap<_, _> = fs::read_dir(&f.paths.pack)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().into_string().unwrap(),
                fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        remaining,
        BTreeMap::from([("memo.txt".to_owned(), b"user".to_vec())])
    );
    fs::remove_dir_all(&f.paths.engines).unwrap();
    f.source.expected_sentinel = None;
    assert_eq!(
        f.run(InstallOperation::Install),
        InstallOutcome::Success(InstallSuccess::Installed)
    );
    let downloaded: BTreeMap<_, _> = f.source.downloads.iter().cloned().collect();
    assert_eq!(
        downloaded,
        f.source
            .bodies
            .keys()
            .map(|name| (name.clone(), 0))
            .collect::<BTreeMap<_, _>>()
    );
    assert_eq!(f.source.downloads.len(), f.source.bodies.len());
}

#[test]
fn reinstall_after_owned_components_removed_preserves_unknown_files() {
    let mut f = Fixture::new(true);
    fs::write(f.paths.pack.join("memo.txt"), b"user").unwrap();
    tensorrt_pack::remove_pack_files(&f.paths.pack).unwrap();
    assert_eq!(
        tensorrt_pack::pack_status_at(&f.paths.pack),
        tensorrt_pack::PackStatus::Missing
    );
    assert_removed_components_and_fresh_install(&mut f);
    assert_eq!(
        tensorrt_pack::pack_status_at(&f.paths.pack),
        tensorrt_pack::PackStatus::Valid
    );
    assert_eq!(fs::read(f.paths.pack.join("memo.txt")).unwrap(), b"user");
}

#[cfg(windows)]
#[test]
fn reinstall_after_owned_components_removed_through_root_junction() {
    let mut f = Fixture::new(true);
    let target = f._temp.path().join("pack-target");
    fs::rename(&f.paths.pack, &target).unwrap();
    let _junction = crate::addon::TestJunction::new(&f.paths.pack, &target);
    fs::write(f.paths.pack.join("memo.txt"), b"user").unwrap();
    tensorrt_pack::remove_pack_files(&f.paths.pack).unwrap();
    assert_eq!(
        tensorrt_pack::pack_status_at(&f.paths.pack),
        tensorrt_pack::PackStatus::Missing
    );
    use std::os::windows::fs::MetadataExt;
    assert_ne!(
        fs::symlink_metadata(&f.paths.pack)
            .unwrap()
            .file_attributes()
            & 0x400,
        0
    );
    assert_removed_components_and_fresh_install(&mut f);
    assert_eq!(
        tensorrt_pack::pack_status_at(&target),
        tensorrt_pack::PackStatus::Valid
    );
    assert_eq!(fs::read(target.join("memo.txt")).unwrap(), b"user");
    assert_ne!(
        fs::symlink_metadata(&f.paths.pack)
            .unwrap()
            .file_attributes()
            & 0x400,
        0
    );
}

#[test]
fn update_keeps_install_ok_during_preparation_and_promotes_legacy_five_to_seven() {
    let mut f = Fixture::new(true);
    assert_eq!(f.paths.engine_set().usable_kinds.len(), 5);
    assert_eq!(f.paths.engine_set().engine_set, None);
    let result = f.run(InstallOperation::Update);
    let InstallOutcome::Success(InstallSuccess::Updated(set)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(set.engine_set, Some(2));
    assert_eq!(set.usable_kinds.len(), 7);
    assert_eq!(
        tensorrt_pack::pack_status_at(&f.paths.pack),
        tensorrt_pack::PackStatus::Valid
    );
    assert_eq!(f.source.downloads.len(), 4); // zip and three changed/new notices, no DLLs
    assert!(
        f.source
            .downloads
            .iter()
            .all(|(name, _)| !name.ends_with(".dll"))
    );
    let events: Vec<_> = f.rx.try_iter().collect();
    assert!(matches!(events[1], InstallProgress::CheckingRuntime));
    let total = events
        .iter()
        .find_map(|e| match e {
            InstallProgress::ManifestFetched { total_bytes, .. } => Some(*total_bytes),
            _ => None,
        })
        .unwrap();
    let expected: u64 = f
        .source
        .downloads
        .iter()
        .map(|(name, _)| f.source.bodies[name].len() as u64)
        .sum();
    assert_eq!(total, expected);
}

#[test]
fn update_runtime_hash_mismatch_changes_nothing() {
    for name in [
        "onnxruntime_providers_tensorrt.dll",
        "LICENSE-onnxruntime.txt",
    ] {
        let mut f = Fixture::new(true);
        fs::write(f.paths.pack.join(name), b"tampered").unwrap();
        let before = f.active();
        assert!(
            matches!(f.run(InstallOperation::Update), InstallOutcome::Failed(message) if message.contains(REINSTALL_MESSAGE))
        );
        assert_eq!(f.active(), before);
        assert!(f.source.downloads.is_empty());
    }
}

#[test]
fn update_usable_engine_or_profile_mismatch_never_applies() {
    for profile in [false, true] {
        let mut f = Fixture::new(true);
        let entry = &trt_engine_table::ENGINES[0];
        let name = if profile {
            entry.profile_filename.unwrap()
        } else {
            entry.engine_filename
        };
        fs::write(
            f.paths.engines.join(entry.kind.as_str()).join(name),
            b"tampered",
        )
        .unwrap();
        let before = f.active();
        assert!(
            matches!(f.run(InstallOperation::Update), InstallOutcome::Failed(message) if message.contains(REINSTALL_MESSAGE))
        );
        assert_eq!(f.active(), before);
        assert!(
            !f.rx
                .try_iter()
                .any(|p| matches!(p, InstallProgress::ApplyingUpdate))
        );
    }
}

#[test]
fn update_cancel_preserves_valid_legacy_pack_and_staged_resume() {
    let mut f = Fixture::new(true);
    let before = f.active();
    f.source.cancel_download = true;
    assert_eq!(f.run(InstallOperation::Update), InstallOutcome::Cancelled);
    assert_eq!(f.active(), before);
    assert_eq!(
        tensorrt_pack::pack_status_at(&f.paths.pack),
        tensorrt_pack::PackStatus::Valid
    );
    assert_eq!(f.paths.engine_set().engine_set, None);
    assert_eq!(f.paths.engine_set().usable_kinds.len(), 5);
    f.source.cancel_download = false;
    f.cancel.store(false, Ordering::SeqCst);
    assert!(matches!(
        f.run(InstallOperation::Update),
        InstallOutcome::Success(_)
    ));
    assert!(f.source.downloads.iter().any(|(_, offset)| *offset > 0));
}

#[test]
fn update_apply_ignores_late_cancel_and_never_writes_usable_engines() {
    let mut f = Fixture::new(true);
    let before = f.active();
    let manifest = f.parsed();
    let prepared = prepare_update(
        &f.paths,
        &manifest,
        &manifest.engines[0],
        &f.cancel,
        &f.tx,
        &mut f.source,
    )
    .unwrap();
    // Windows denies both write and delete/rename while still allowing hash reads.
    #[cfg(windows)]
    let _locks: Vec<_> = {
        use std::os::windows::fs::OpenOptionsExt;
        before
            .keys()
            .filter(|path| path.starts_with(&f.paths.engines))
            .map(|path| {
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(path)
                    .unwrap()
            })
            .collect()
    };
    f.cancel.store(true, Ordering::SeqCst);
    let set = apply_update(&f.paths, &manifest, prepared, &f.tx).unwrap();
    assert_eq!(set.usable_kinds.len(), 7);
    for (path, bytes) in before
        .iter()
        .filter(|(path, _)| path.starts_with(&f.paths.engines))
    {
        assert_eq!(&fs::read(path).unwrap(), bytes);
    }
    assert_eq!(f.paths.engine_set().engine_set, Some(2));
}

#[test]
fn update_repairs_set_two_missing_profile_and_skips_identical_unusable_engine() {
    let mut f = Fixture::new(true);
    for (relative, body) in engine_bodies() {
        let path = f.paths.engines.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    fs::write(
        f.paths.pack.join("INSTALL_OK"),
        b"{\"version\":3,\"engine_set\":2}",
    )
    .unwrap();
    f.source.expected_sentinel = fs::read(f.paths.pack.join("INSTALL_OK")).ok();
    let entry = &trt_engine_table::ENGINES[6];
    let engine = f
        .paths
        .engines
        .join(entry.kind.as_str())
        .join(entry.engine_filename);
    let profile = f
        .paths
        .engines
        .join(entry.kind.as_str())
        .join(entry.profile_filename.unwrap());
    fs::remove_file(&profile).unwrap();
    assert_eq!(f.paths.engine_set().usable_kinds.len(), 6);
    #[cfg(windows)]
    let _lock = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&engine)
            .unwrap()
    };
    let before = fs::read(&engine).unwrap();
    assert!(matches!(
        f.run(InstallOperation::Update),
        InstallOutcome::Success(_)
    ));
    assert_eq!(fs::read(&engine).unwrap(), before);
    assert!(profile.is_file());
    assert_eq!(f.paths.engine_set().usable_kinds.len(), 7);
}

#[test]
fn update_zip_hash_or_file_inventory_mismatch_never_applies() {
    for corrupt_hash in [true, false] {
        let mut f = Fixture::new(true);
        let zip_name = "engines-ampere_plus.zip";
        if corrupt_hash {
            f.source.bodies.insert(zip_name.into(), b"bad zip".to_vec());
        } else {
            let mut bodies = engine_bodies();
            bodies.pop_first();
            let zip = make_zip(&bodies);
            f.source.manifest["engines"][0]["files"][0] = asset(zip_name, &zip);
            f.source.bodies.insert(zip_name.into(), zip);
        }
        let before = f.active();
        assert!(matches!(
            f.run(InstallOperation::Update),
            InstallOutcome::Failed(_)
        ));
        assert_eq!(f.active(), before);
        assert!(
            !f.rx
                .try_iter()
                .any(|p| matches!(p, InstallProgress::ApplyingUpdate))
        );
    }
}

#[test]
fn update_reuses_verified_zip_final_or_partial_and_zero_download_skips_fetch_phase() {
    for staged in [false, true] {
        let mut f = Fixture::new(true);
        let manifest = f.parsed();
        for asset in manifest.notices.iter().chain(&manifest.engines[0].files) {
            let path = if staged {
                partial_path(&f.paths.pack, asset)
            } else {
                f.paths.pack.join(&asset.name)
            };
            fs::write(path, &f.source.bodies[&asset.name]).unwrap();
        }
        assert!(matches!(
            f.run(InstallOperation::Update),
            InstallOutcome::Success(_)
        ));
        assert!(f.source.downloads.is_empty());
        let events: Vec<_> = f.rx.try_iter().collect();
        assert!(
            events
                .iter()
                .any(|p| matches!(p, InstallProgress::CheckingEngines))
        );
        assert!(!events.iter().any(|p| matches!(
            p,
            InstallProgress::ManifestFetched { .. } | InstallProgress::StartingFile { .. }
        )));
    }
}

#[test]
fn install_writes_manifest_engine_set_two_and_four_notices() {
    let mut f = Fixture::new(false);
    assert_eq!(
        f.run(InstallOperation::Install),
        InstallOutcome::Success(InstallSuccess::Installed)
    );
    assert_eq!(f.paths.engine_set().engine_set, Some(2));
    assert_eq!(f.paths.engine_set().usable_kinds.len(), 7);
    assert_eq!(f.source.downloads.len(), 22); // 17 DLLs + zip + four notices
    for name in [
        "NOTICE-NVIDIA.txt",
        "LICENSE-onnxruntime.txt",
        "NOTICE-models.txt",
        "LICENSE-models.txt",
    ] {
        assert_eq!(
            fs::read(f.paths.pack.join(name)).unwrap(),
            f.source.bodies[name]
        );
    }
}

#[test]
fn operation_rechecks_starting_status_before_manifest_or_mutation() {
    for (installed, operation) in [
        (true, InstallOperation::Install),
        (false, InstallOperation::Update),
    ] {
        let mut f = Fixture::new(installed);
        let before = f.active();
        assert!(
            matches!(f.run(operation), InstallOutcome::Failed(message) if message.contains("環境設定を開き直してください"))
        );
        assert_eq!(f.active(), before);
        assert!(f.rx.try_iter().next().is_none());
        assert!(f.source.downloads.is_empty());
    }
}

#[test]
fn invalid_manifest_hash_fails_without_removing_sentinel_or_partials() {
    for installed in [true, false] {
        for bad in [
            "a".repeat(63),
            "g".repeat(64),
            "../".repeat(22),
            "Ａ".repeat(64),
        ] {
            let mut f = Fixture::new(installed);
            fs::write(
                f.paths
                    .pack
                    .join("NOTICE-NVIDIA.txt.0000000000000000.partial"),
                b"old partial",
            )
            .unwrap();
            fs::write(
                f.paths.pack.join("NOTICE-NVIDIA.txt.partial"),
                b"legacy partial",
            )
            .unwrap();
            f.source.manifest["engines"][0]["files"][0]["sha256"] = bad.into();
            let mut before: Vec<_> = fs::read_dir(&f.paths.pack)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            before.sort();
            let active = f.active();
            assert!(
                matches!(f.run(if installed { InstallOperation::Update } else { InstallOperation::Install }), InstallOutcome::Failed(message) if message.contains("sha256"))
            );
            let mut after: Vec<_> = fs::read_dir(&f.paths.pack)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            after.sort();
            assert_eq!(before, after);
            assert_eq!(active, f.active());
        }
    }
}

#[test]
fn sha_partials_discard_only_other_exact_hash_names_and_migrate_common_only() {
    for common in [true, false] {
        let mut f = Fixture::new(false);
        let manifest = f.parsed();
        let asset = if common {
            &manifest.common[0]
        } else {
            &manifest.engines[0].files[0]
        };
        let legacy = f.paths.pack.join(format!("{}.partial", asset.name));
        fs::write(&legacy, b"legacy prefix").unwrap();
        let old = f
            .paths
            .pack
            .join(format!("{}.{}.partial", asset.name, "0".repeat(16)));
        fs::write(&old, b"wrong version").unwrap();
        let preserved: Vec<_> = [
            "000.partial",
            "gggggggggggggggg.partial",
            "0000000000000000.partial.extra",
        ]
        .iter()
        .map(|suffix| f.paths.pack.join(format!("{}.{suffix}", asset.name)))
        .collect();
        for path in &preserved {
            fs::write(path, b"unrelated").unwrap();
        }
        let expected = prepare_partial(&f.paths.pack, asset, common).unwrap();
        assert_eq!(
            expected.file_name().unwrap().to_string_lossy(),
            format!("{}.{}.partial", asset.name, &asset.sha256[..16])
        );
        assert!(!old.exists());
        assert!(!legacy.exists());
        assert_eq!(
            fs::read(expected).ok(),
            common.then(|| b"legacy prefix".to_vec())
        );
        assert!(preserved.iter().all(|path| path.is_file()));
    }
}

#[test]
fn common_legacy_partial_never_overwrites_existing_sha_partial() {
    let mut f = Fixture::new(false);
    let manifest = f.parsed();
    let asset = &manifest.common[0];
    let expected = partial_path(&f.paths.pack, asset);
    let legacy = f.paths.pack.join(format!("{}.partial", asset.name));
    fs::write(&expected, b"new partial").unwrap();
    fs::write(&legacy, b"old partial").unwrap();
    prepare_partial(&f.paths.pack, asset, true).unwrap();
    assert_eq!(fs::read(expected).unwrap(), b"new partial");
    assert_eq!(fs::read(legacy).unwrap(), b"old partial");
}

#[test]
fn acquisition_legacy_resume_is_common_only_and_never_uses_other_sha_prefix() {
    let mut f = Fixture::new(false);
    let manifest = f.parsed();
    for asset in manifest
        .common
        .iter()
        .take(1)
        .chain(manifest.notices.iter().take(1))
        .chain(&manifest.engines[0].files)
    {
        let body = &f.source.bodies[&asset.name];
        fs::write(
            f.paths.pack.join(format!("{}.partial", asset.name)),
            &body[..3],
        )
        .unwrap();
        fs::write(
            f.paths
                .pack
                .join(format!("{}.0000000000000000.partial", asset.name)),
            b"wrong prefix",
        )
        .unwrap();
    }
    assert!(matches!(
        f.run(InstallOperation::Install),
        InstallOutcome::Success(_)
    ));
    for (name, offset) in &f.source.downloads {
        let expected = if name == &manifest.common[0].name {
            3
        } else {
            0
        };
        assert_eq!(*offset, expected, "{name}");
    }
}

#[test]
fn update_requires_engine_set_two_and_accepts_uppercase_hashes() {
    for value in [serde_json::Value::Null, serde_json::json!(1)] {
        let mut f = Fixture::new(true);
        f.source.manifest["engines"][0]["engine_set"] = value;
        let before = f.active();
        assert!(matches!(
            f.run(InstallOperation::Update),
            InstallOutcome::Failed(_)
        ));
        assert_eq!(f.active(), before);
        assert!(f.source.downloads.is_empty());
    }
    let mut f = Fixture::new(true);
    for entry in f.source.manifest["common"].as_array_mut().unwrap() {
        entry["sha256"] = entry["sha256"].as_str().unwrap().to_uppercase().into();
    }
    assert!(matches!(
        f.run(InstallOperation::Update),
        InstallOutcome::Success(_)
    ));
}

#[test]
fn install_handle_takes_success_once_even_after_cancel_with_unread_progress() {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let (finished_tx, finished_rx) = mpsc::channel();
    let join = std::thread::spawn(move || {
        for _ in 0..100 {
            tx.send(InstallProgress::CheckingEngines).unwrap();
        }
        finished_tx.send(()).unwrap();
        InstallOutcome::Success(InstallSuccess::Updated(
            tensorrt_pack::BuiltinEngineSet::for_test(Some(2)),
        ))
    });
    finished_rx.recv().unwrap();
    let mut handle = InstallHandle {
        rx,
        cancel,
        worker: InstallWorker::Running(join),
        last_progress: None,
    };
    handle.cancel();
    while !handle.is_finished() {
        std::thread::yield_now();
    }
    assert_eq!(std::iter::from_fn(|| handle.poll()).count(), 100);
    assert!(matches!(
        handle.take_result(),
        Some(InstallOutcome::Success(InstallSuccess::Updated(_)))
    ));
    assert_eq!(handle.take_result(), None);
}

#[test]
fn install_set_two_rejects_legacy_missing_extra_and_duplicate_zip_entries() {
    for case in ["legacy", "extra", "duplicate"] {
        let mut f = Fixture::new(false);
        let bodies = engine_bodies();
        let files: Vec<_> = bodies.iter().collect();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let selected: Vec<_> = if case == "legacy" {
            files
                .iter()
                .copied()
                .filter(|(name, _)| {
                    trt_engine_table::engines_for_set(None)
                        .any(|e| name.starts_with(&format!("{}/", e.kind.as_str())))
                })
                .collect()
        } else {
            files.clone()
        };
        let duplicate_alias = format!("X{}", &selected[0].0[1..]);
        for (index, (name, body)) in selected.iter().enumerate() {
            let name = if case == "duplicate" && index == 1 {
                duplicate_alias.as_str()
            } else {
                name.as_str()
            };
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(body).unwrap();
        }
        if case == "extra" {
            zip.start_file(
                "extra/file.engine",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zip.write_all(b"extra").unwrap();
        }
        let mut body = zip.finish().unwrap().into_inner();
        if case == "duplicate" {
            // ZipWriter rejects duplicate names. Patch equal-length local/central
            // filename bytes to construct the malformed archive without changing offsets.
            let alias = duplicate_alias.as_bytes();
            let replacement = selected[0].0.as_bytes();
            let positions: Vec<_> = body
                .windows(alias.len())
                .enumerate()
                .filter_map(|(i, bytes)| (bytes == alias).then_some(i))
                .collect();
            assert_eq!(positions.len(), 2);
            for i in positions {
                body[i..i + alias.len()].copy_from_slice(replacement);
            }
        }
        let name = "engines-ampere_plus.zip";
        f.source.manifest["engines"][0]["files"][0] = asset(name, &body);
        f.source.bodies.insert(name.into(), body);
        assert!(
            matches!(f.run(InstallOperation::Install), InstallOutcome::Failed(_)),
            "{case}"
        );
        assert!(!f.paths.pack.join("INSTALL_OK").exists(), "{case}");
    }
}

#[test]
fn acquisition_rejects_redirect_response_statuses_without_network() {
    for status in [301, 302, 303, 307, 308] {
        assert!(require_success_status(status).is_err());
    }
    for status in [200, 206] {
        assert!(require_success_status(status).is_ok());
    }
}

#[test]
fn upload_script_preserves_prerelease_and_lookup_safety_contract() {
    let script = include_str!("../../../scripts/upload-trt-pack.ps1");
    assert!(script.is_ascii());
    let create = script.split("& gh release create $Tag").nth(1).unwrap();
    assert!(create.contains("--prerelease"));
    assert!(create.contains("--latest=false"));
    assert!(script.contains("api --paginate repos/$Repo/releases --jq .[]"));
    assert!(script.contains("if ($probeExit -ne 0)"));
    assert!(script.contains("ConvertFrom-Json -InputObject $line -ErrorAction Stop"));
    assert!(script.contains("[System.StringComparison]::Ordinal"));
    assert!(script.contains("$matchingReleases.Count -gt 1"));
    assert!(script.contains("if ($existing.draft)"));
    assert!(script.contains("--draft=false --prerelease --latest=false"));
    assert!(script.contains(
        "$probeInfo.StandardOutputEncoding = New-Object System.Text.UTF8Encoding($false)"
    ));
    assert!(script.contains(
        "$probeInfo.StandardErrorEncoding = New-Object System.Text.UTF8Encoding($false)"
    ));
}

#[test]
fn install_and_update_reject_thirteen_valid_entries_plus_duplicate_fourteenth() {
    for installed in [false, true] {
        let mut f = Fixture::new(installed);
        let bodies = engine_bodies();
        let (first, bytes) = bodies.first_key_value().unwrap();
        let alias = format!("X{}", &first[1..]);
        let mut entries = bodies.clone();
        entries.insert(alias.clone(), bytes.clone());
        let mut body = make_zip(&entries);
        let positions: Vec<_> = body
            .windows(alias.len())
            .enumerate()
            .filter_map(|(i, part)| (part == alias.as_bytes()).then_some(i))
            .collect();
        assert_eq!(positions.len(), 2);
        for i in positions {
            body[i..i + alias.len()].copy_from_slice(first.as_bytes());
        }
        let archive = zip::ZipArchive::new(Cursor::new(&body)).unwrap();
        assert_eq!(
            archive.len(),
            13,
            "zip crate has folded 14 raw entries to 13 names"
        );
        let name = "engines-ampere_plus.zip";
        f.source.manifest["engines"][0]["files"][0] = asset(name, &body);
        f.source.bodies.insert(name.into(), body);
        let before = f.active();
        let result = f.run(if installed {
            InstallOperation::Update
        } else {
            InstallOperation::Install
        });
        assert!(
            matches!(result, InstallOutcome::Failed(message) if message.contains("central directory"))
        );
        if installed {
            assert_eq!(f.active(), before);
        } else {
            assert!(!f.paths.pack.join("INSTALL_OK").exists());
        }
    }
}

fn zip64_engine_body() -> Vec<u8> {
    let mut body = make_zip(&engine_bodies());
    let end = body.len() - 22;
    assert_eq!(&body[end..end + 4], b"PK\x05\x06");
    let mut eocd = body.split_off(end);
    let size = u32::from_le_bytes(eocd[12..16].try_into().unwrap()) as u64;
    let offset = u32::from_le_bytes(eocd[16..20].try_into().unwrap()) as u64;
    body.extend_from_slice(b"PK\x06\x06");
    body.extend_from_slice(&44u64.to_le_bytes());
    body.extend_from_slice(&45u16.to_le_bytes());
    body.extend_from_slice(&45u16.to_le_bytes());
    body.extend_from_slice(&0u64.to_le_bytes()); // disk numbers
    body.extend_from_slice(&13u64.to_le_bytes());
    body.extend_from_slice(&13u64.to_le_bytes());
    body.extend_from_slice(&size.to_le_bytes());
    body.extend_from_slice(&offset.to_le_bytes());
    body.extend_from_slice(b"PK\x06\x07");
    body.extend_from_slice(&0u32.to_le_bytes());
    body.extend_from_slice(&(end as u64).to_le_bytes());
    body.extend_from_slice(&1u32.to_le_bytes());
    eocd[8..12].fill(255);
    eocd[12..20].fill(255);
    body.extend_from_slice(&eocd);
    body
}

#[test]
fn engine_archive_entry_count_supports_zip64_eocd() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("zip64.zip");
    fs::write(&path, zip64_engine_body()).unwrap();
    assert_eq!(
        super::update::checked_engine_archive(&path).unwrap().len(),
        13
    );
}

#[test]
fn engine_archive_accepts_comment_free_thirteen_entry_distribution() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("normal.zip");
    fs::write(&path, make_zip(&engine_bodies())).unwrap();
    let archive = super::update::checked_engine_archive(&path).unwrap();
    assert_eq!(archive.len(), 13);
    assert!(archive.comment().is_empty());
    assert!(archive.zip64_comment().is_none());
}

#[test]
fn engine_archive_rejects_comments_trailing_data_and_disk_count_disagreement() {
    let normal = make_zip(&engine_bodies());
    let end = normal.len() - 22;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("invalid.zip");
    for case in ["comment", "eocd_in_comment", "trailing", "counts", "disk"] {
        let mut body = normal.clone();
        match case {
            "comment" | "eocd_in_comment" => {
                let comment = if case == "comment" {
                    b"comment".to_vec()
                } else {
                    let mut fake_end = vec![0; 22];
                    fake_end[..4].copy_from_slice(b"PK\x05\x06");
                    fake_end[8..12].copy_from_slice(&[13, 0, 13, 0]);
                    fake_end
                };
                body[end + 20..end + 22].copy_from_slice(&(comment.len() as u16).to_le_bytes());
                body.extend(comment);
            }
            "trailing" => body.extend_from_slice(b"trailing bytes"),
            "counts" => body[end + 10..end + 12].copy_from_slice(&14u16.to_le_bytes()),
            "disk" => body[end + 4..end + 6].copy_from_slice(&1u16.to_le_bytes()),
            _ => unreachable!(),
        }
        fs::write(&path, body).unwrap();
        assert!(
            super::update::checked_engine_archive(&path).is_err(),
            "{case}"
        );
    }
}

#[test]
fn engine_archive_rejects_zip64_length_location_counts_and_comments() {
    let normal = zip64_engine_body();
    let end = normal.len() - 22;
    let locator = end - 20;
    let record = locator - 56;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("invalid64.zip");
    for case in ["length", "location", "counts", "locator_disk", "comment"] {
        let mut body = normal.clone();
        match case {
            "length" => body[record + 4..record + 12].copy_from_slice(&43u64.to_le_bytes()),
            "location" => body[locator + 8..locator + 16]
                .copy_from_slice(&((record + 1) as u64).to_le_bytes()),
            "counts" => body[record + 24..record + 32].copy_from_slice(&12u64.to_le_bytes()),
            "locator_disk" => body[locator + 16..locator + 20].copy_from_slice(&2u32.to_le_bytes()),
            "comment" => {
                body[record + 4..record + 12].copy_from_slice(&45u64.to_le_bytes());
                body.insert(locator, b'x');
            }
            _ => unreachable!(),
        }
        fs::write(&path, body).unwrap();
        assert!(
            super::update::checked_engine_archive(&path).is_err(),
            "{case}"
        );
    }
}
