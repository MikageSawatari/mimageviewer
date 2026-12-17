use super::*;
use crate::vlm_addon_download::tests::{ok, server};
use std::cell::Cell;
use std::fs;

use super::test_support::{downloaded, index};

fn local_files(local: &Path) {
    fs::create_dir_all(local).unwrap();
    for model in models().filter(|model| model.legacy) {
        fs::File::create(local.join(model.name))
            .unwrap()
            .set_len(model.identity.bytes)
            .unwrap();
    }
}

fn expected_hash(path: &Path) -> Result<String, String> {
    Ok(models()
        .find(|model| path.file_name().unwrap() == model.name)
        .unwrap()
        .identity
        .sha256
        .into())
}

#[test]
fn hq_index_rejects_every_identity_and_member_mismatch() {
    let good = index();
    assert_eq!(models().count(), 5);
    assert_eq!(models().filter(|model| model.legacy).count(), 4);
    assert_eq!(good.files.len(), 7);
    validate_index(&good).unwrap();
    for change in 0..12 {
        let mut bad = good.clone();
        match change {
            0 => bad.files[0].name = "../escape.onnx".into(),
            1 => bad.files[0].bytes += 1,
            2 => bad.files[0].sha256 = "0".repeat(64),
            3 => bad.files[0].kind = FileKind::Mmproj,
            4 => bad.files[0].license = "unknown".into(),
            5 => bad.model_id = "other".into(),
            6 => bad.schema += 1,
            7 => {
                bad.files.pop();
            }
            8 => bad.files.push(bad.files[0].clone()),
            9 => bad.files[1] = bad.files[0].clone(),
            10 => bad.files.last_mut().unwrap().name = "INSTALL_OK".into(),
            _ => bad.files.last_mut().unwrap().sha256 = "x".repeat(64),
        }
        assert!(validate_index(&bad).is_err(), "change {change}");
    }
    assert_eq!(KIND.index_name(), "hq-model-index.json");
    assert!(KIND.default_base_url().ends_with("/hq-model-v1"));
    assert_eq!(download_bytes(), 219_829_990);
    assert_eq!(download_size_label(), "約 210 MB");
    assert!(
        mode_choice_label(AiFeatureMode::HighQuality, Admission::Missing)
            .contains(&download_size_label())
    );
    assert_ne!(MODEL_ID, LOCAL_EXPECTATIONS_ID);
}

#[test]
fn hq_mode_choice_labels_offer_download_only_without_verified_models() {
    for admission in [
        Admission::Missing,
        Admission::Local,
        Admission::Downloaded,
        Admission::Incomplete,
    ] {
        let verified = matches!(admission, Admission::Local | Admission::Downloaded);
        assert_eq!(admission.has_verified_models(), verified);
        for &mode in AiFeatureMode::all() {
            let base = format!("{} - {}", mode.label(), mode.description());
            let expected = if mode == AiFeatureMode::HighQuality && !verified {
                format!("{base} (追加モデル{} を取得)", download_size_label())
            } else {
                base
            };
            assert_eq!(
                mode_choice_label(mode, admission),
                expected,
                "{admission:?} {mode:?}"
            );
            // Display knowledge must not tighten the existing admission policy.
            assert_eq!(
                mode_requires_download(mode, admission.allows_high_quality()),
                mode == AiFeatureMode::HighQuality && admission == Admission::Missing,
            );
        }
    }
}

#[test]
fn hq_local_hashes_once_and_rehashes_only_changed_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data/addons/hq-models");
    let local = tmp.path().join("read-only-distribution/models");
    local_files(&local);
    let calls = Cell::new(0);
    let hash = |path: &Path| {
        calls.set(calls.get() + 1);
        expected_hash(path)
    };
    assert!(
        resolve(&root, &local).is_none(),
        "children never hash or create records"
    );
    assert!(!root.exists());
    assert_eq!(
        prepare_startup_with_hash(&root, &local, &hash)
            .installed()
            .cloned()
            .unwrap()
            .source,
        Source::Local
    );
    assert_eq!(calls.get(), 4);
    prepare_startup_with_hash(&root, &local, &hash)
        .installed()
        .cloned()
        .unwrap();
    assert_eq!(calls.get(), 4);
    let first = models().next().unwrap();
    let path = local.join(first.name);
    let mut time = fs::metadata(&path).unwrap().modified().unwrap();
    time += std::time::Duration::from_secs(2);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(time))
        .unwrap();
    assert!(resolve(&root, &local).is_none());
    prepare_startup_with_hash(&root, &local, &hash)
        .installed()
        .cloned()
        .unwrap();
    assert_eq!(calls.get(), 5);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(first.identity.bytes - 1)
        .unwrap();
    assert!(prepare_startup_with_hash(&root, &local, &hash).is_missing());
    assert_eq!(calls.get(), 5);
    fs::remove_file(&path).unwrap();
    assert!(prepare_startup_with_hash(&root, &local, &hash).is_missing());
    assert_eq!(calls.get(), 5);
}

#[test]
fn hq_local_remembers_bad_hash_without_repeated_hashing_or_original_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data/addons/hq-models");
    let local = tmp.path().join("models");
    local_files(&local);
    let before: Vec<_> = models()
        .filter(|model| model.legacy)
        .map(|model| (model.name, stamp(&local.join(model.name)).unwrap()))
        .collect();
    let calls = Cell::new(0);
    let hash = |path: &Path| {
        calls.set(calls.get() + 1);
        if path.file_name().unwrap() == models().next().unwrap().name {
            Ok("0".repeat(64))
        } else {
            expected_hash(path)
        }
    };
    assert!(prepare_startup_with_hash(&root, &local, &hash).is_missing());
    assert_eq!(calls.get(), 4);
    assert!(prepare_startup_with_hash(&root, &local, &hash).is_missing());
    assert_eq!(calls.get(), 4);
    assert!(resolve(&root, &local).is_none());
    for (name, before) in before {
        assert_eq!(stamp(&local.join(name)).unwrap(), before);
    }
}

#[test]
fn hq_record_identity_location_missing_and_separate_data_dirs_force_verification() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data-a/addons/hq-models");
    let second = tmp.path().join("data-b/addons/hq-models");
    let local = tmp.path().join("portable-exe/models");
    local_files(&local);
    let calls = Cell::new(0);
    let hash = |path: &Path| {
        calls.set(calls.get() + 1);
        expected_hash(path)
    };
    prepare_startup_with_hash(&root, &local, &hash)
        .installed()
        .cloned()
        .unwrap();
    prepare_startup_with_hash(&second, &local, &hash)
        .installed()
        .cloned()
        .unwrap();
    assert_eq!(calls.get(), 8);
    for change in 0..3 {
        let record_path = root.join(LOCAL_RECORD);
        if change == 2 {
            fs::remove_file(&record_path).unwrap();
        } else {
            let mut record: LocalVerification =
                serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
            if change == 0 {
                record.expectations_id = "old-expectations".into();
            } else {
                record.models_dir = tmp.path().join("other-location");
            }
            fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
        }
        assert!(resolve(&root, &local).is_none());
        prepare_startup_with_hash(&root, &local, &hash)
            .installed()
            .cloned()
            .unwrap();
        assert_eq!(calls.get(), 8 + (change + 1) * 4);
    }
    assert_eq!(resolve(&second, &local).unwrap().source, Source::Local);
}

#[test]
fn hq_downloaded_precedes_local_and_sources_never_mix_and_manager_sees_later_install() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("addons/hq-models");
    let local = tmp.path().join("models");
    local_files(&local);
    prepare_startup_with_hash(&root, &local, &expected_hash)
        .installed()
        .cloned()
        .unwrap();
    let manager =
        crate::ai::model_manager::ModelManager::with_hq_root_for_test(local.clone(), root.clone());
    let first = model_catalog::BUILTIN_MODELS
        .iter()
        .find(|entry| matches!(entry.location, ModelLocation::HqPack(_)))
        .unwrap();
    let name = models().next().unwrap().name;
    let extra = crate::ai::ModelKind::UpscaleNomosUni2x;
    assert!(manager.model_path(extra).is_none());
    assert_eq!(
        manager.model_path(first.kind),
        Some(local.canonicalize().unwrap().join(name))
    );
    let pack = downloaded(&root);
    assert_eq!(
        manager.model_path(extra),
        Some(pack.join("2xNomosUni_esrgan_multijpg_fp32_opset17.onnx"))
    );
    assert_eq!(
        manager.model_path(first.kind),
        Some(pack.join(name)),
        "same child manager, next LoadModel"
    );
    fs::remove_file(pack.join(name)).unwrap();
    for model in models().filter(|model| model.legacy) {
        assert_eq!(
            resolve(&root, &local).unwrap().root,
            local.canonicalize().unwrap()
        );
        assert!(local.join(model.name).exists());
    }
    fs::remove_file(local.join(models().nth(1).unwrap().name)).unwrap();
    assert!(
        resolve(&root, &local).is_none(),
        "complementary incomplete sets cannot merge"
    );
    assert!(manager.model_path(first.kind).is_none());
    assert_eq!(
        manager.require_model_path(first.kind).unwrap_err(),
        MISSING_GUIDANCE
    );
    assert!(
        root.join(LOCAL_RECORD).exists(),
        "worker resolution never writes/removes the record"
    );
}

#[test]
fn hq_startup_g3_changes_only_high_quality_and_not_saved_model_choices() {
    for initial in [
        AiFeatureMode::Disabled,
        AiFeatureMode::Light,
        AiFeatureMode::HighQuality,
    ] {
        for available in [false, true] {
            let check = if available {
                StartupCheck::Available(InstalledModels {
                    source: Source::Local,
                    root: "unused".into(),
                })
            } else {
                StartupCheck::Missing
            };
            let mut mode = initial;
            let changed = reconcile_startup_mode(&mut mode, &check);
            assert_eq!(changed, initial == AiFeatureMode::HighQuality && !available);
            assert_eq!(
                mode,
                if changed {
                    AiFeatureMode::Light
                } else {
                    initial
                }
            );
            assert!(
                !reconcile_startup_mode(&mut mode, &check),
                "one notification per rewritten boot"
            );
        }
    }
}

#[test]
fn hq_fake_server_rejects_wrong_index_before_fetching_any_asset() {
    let tmp = tempfile::tempdir().unwrap();
    let mut bad = index();
    bad.files[0].bytes += 1;
    let (base, requests, join) = server(vec![ok(&serde_json::to_vec(&bad).unwrap())]);
    assert!(
        crate::addon::install_with_progress_for_kind(
            KIND,
            tmp.path(),
            &base,
            &AtomicBool::new(false),
            &|_| {}
        )
        .is_err()
    );
    join.join().unwrap();
    assert_eq!(requests.try_iter().count(), 1);
    assert!(!tmp.path().join("active.json").exists());
}

#[test]
fn hq_fake_server_real_identities_resume_install_and_corrupt_download_never_publishes() {
    // Required development originals, no GPU/ORT and no external network.
    let tmp = tempfile::tempdir().unwrap();
    let index = index();
    let bodies: Vec<_> = index
        .files
        .iter()
        .map(|file| {
            if file.kind == FileKind::Model {
                fs::read(
                    Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("vendor/models")
                        .join(&file.name),
                )
                .unwrap()
            } else {
                b"fixture".to_vec()
            }
        })
        .collect();
    let downloads = tmp.path().join("downloads").join(MODEL_ID);
    fs::create_dir_all(&downloads).unwrap();
    fs::write(
        downloads.join(format!("{}.partial", index.files[0].name)),
        &bodies[0][..4],
    )
    .unwrap();
    let mut range = format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes 4-{}/{}\r\nConnection: close\r\n\r\n", bodies[0].len()-4, bodies[0].len()-1, bodies[0].len()).into_bytes();
    range.extend_from_slice(&bodies[0][4..]);
    let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap()), range];
    responses.extend(bodies[1..].iter().map(|body| ok(body)));
    let (base, requests, join) = server(responses);
    crate::addon::install_with_progress_for_kind(
        KIND,
        tmp.path(),
        &base,
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    join.join().unwrap();
    let requests: Vec<_> = requests.try_iter().collect();
    assert!(requests[1].to_ascii_lowercase().contains("range: bytes=4-"));
    assert_eq!(requests.len(), index.files.len() + 1);
    assert_eq!(
        resolve(tmp.path(), &tmp.path().join("absent-local"))
            .unwrap()
            .source,
        Source::Downloaded
    );
    let bad_tmp = tempfile::tempdir().unwrap();
    let wrong_hash = vec![b'x'; bodies[0].len()];
    let (base, _, join) = server(vec![
        ok(&serde_json::to_vec(&index).unwrap()),
        ok(&wrong_hash),
    ]);
    assert!(
        crate::addon::install_with_progress_for_kind(
            KIND,
            bad_tmp.path(),
            &base,
            &AtomicBool::new(false),
            &|_| {}
        )
        .is_err()
    );
    join.join().unwrap();
    assert!(!bad_tmp.path().join("active.json").exists());
}

#[test]
fn hq_fake_server_cancellation_never_publishes_or_modifies_local_originals() {
    use std::sync::{Arc, atomic::Ordering};
    let tmp = tempfile::tempdir().unwrap();
    let local = tmp.path().join("models");
    local_files(&local);
    let root = tmp.path().join("addons/hq-models");
    let index = index();
    let cancel = Arc::new(AtomicBool::new(false));
    let server_cancel = cancel.clone();
    let (base, requests, join) = crate::vlm_addon_download::tests::server_with_hook(
        vec![
            ok(&serde_json::to_vec(&index).unwrap()),
            ok(b"not installed"),
        ],
        move |ordinal| {
            if ordinal == 1 {
                server_cancel.store(true, Ordering::Relaxed);
            }
        },
    );
    let error = crate::addon::install_with_progress_for_kind(KIND, &root, &base, &cancel, &|_| {})
        .unwrap_err();
    join.join().unwrap();
    assert!(cancel.load(Ordering::Relaxed));
    assert_eq!(requests.try_iter().count(), 2);
    assert_eq!(error, KIND.cancelled());
    assert!(!root.join("active.json").exists());
    for model in models().filter(|model| model.legacy) {
        assert_eq!(
            fs::metadata(local.join(model.name)).unwrap().len(),
            model.identity.bytes
        );
    }
}

#[test]
fn hq_local_readonly_files_are_used_in_place_from_independent_data_roots() {
    let tmp = tempfile::tempdir().unwrap();
    let local = tmp.path().join("distribution/models");
    local_files(&local);
    let mut originals = Vec::new();
    for model in models().filter(|model| model.legacy) {
        let path = local.join(model.name);
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        originals.push((path.clone(), permissions.clone()));
        permissions.set_readonly(true);
        fs::set_permissions(path, permissions).unwrap();
    }
    for data in ["first-data-drive", "second-data-drive"] {
        let root = tmp.path().join(data).join("addons/hq-models");
        let resolved = prepare_startup_with_hash(&root, &local, &expected_hash)
            .installed()
            .cloned()
            .unwrap();
        assert_eq!(resolved.root, local.canonicalize().unwrap());
        assert_eq!(resolved.source, Source::Local);
        assert!(root.join(LOCAL_RECORD).is_file());
    }
    for (path, permissions) in originals {
        fs::set_permissions(path, permissions).unwrap();
    }
}

#[cfg(windows)]
fn assert_incomplete_startup_preserves_saved_high_quality(read_failure: bool) {
    let mut app = crate::app::setup_app_for_test();
    app.settings.ai_feature_mode = AiFeatureMode::HighQuality;
    assert!(app.settings.save_checked());
    let local = app.tmp.path().join("models");
    let root = app.tmp.path().join("addons/hq-models");
    local_files(&local);
    let calls = Cell::new(0);
    let hash = |path: &Path| {
        calls.set(calls.get() + 1);
        if read_failure && calls.get() == 2 {
            Err("injected hash read failure".into())
        } else {
            expected_hash(path)
        }
    };
    let write = |root: &Path, record: &LocalVerification| {
        if read_failure {
            panic!("a read failure must not write any record");
        }
        let _ = (root, record);
        Err("injected record write failure".into())
    };
    let check = prepare_startup_with_io(&root, &local, &hash, &write);
    assert!(matches!(check, StartupCheck::Incomplete(_)));
    assert!(!root.join(LOCAL_RECORD).exists());
    assert!(resolve(&root, &local).is_none());
    assert!(!reconcile_startup_mode(
        &mut app.settings.ai_feature_mode,
        &check
    ));
    app.install_hq_startup(&check, check.startup_notice(false));
    app.feedback_toasts_for_test.clear();
    app.poll_hq_model_setup(&egui::Context::default());
    app.poll_hq_model_setup(&egui::Context::default());
    assert!(app.hq_setup.allows_high_quality());
    assert_eq!(app.feedback_toasts_for_test.len(), 1);
    assert_eq!(app.feedback_toasts_for_test[0].0, VERIFICATION_NOTICE);
    // Even a later ordinary save must retain the user's high-quality choice.
    assert!(app.settings.save_checked());
    let persisted = crate::settings_db::SettingsDb::open(app.tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert_eq!(persisted.ai_feature_mode, AiFeatureMode::HighQuality);
    let retries = Cell::new(0);
    let next = prepare_startup_with_hash(&root, &local, &|path| {
        retries.set(retries.get() + 1);
        expected_hash(path)
    });
    assert!(matches!(next, StartupCheck::Available(_)));
    assert_eq!(retries.get(), 4);
}

#[cfg(windows)]
#[test]
fn hq_hash_read_failure_preserves_saved_mode_and_retries_without_mismatch_record() {
    assert_incomplete_startup_preserves_saved_high_quality(true);
}

#[cfg(windows)]
#[test]
fn hq_record_write_failure_preserves_saved_mode_and_keeps_this_run_unavailable() {
    assert_incomplete_startup_preserves_saved_high_quality(false);
}

#[cfg(windows)]
#[test]
fn hq_unreadable_downloaded_manifest_preserves_saved_mode_and_does_not_resolve() {
    use std::os::windows::fs::OpenOptionsExt;
    let mut app = crate::app::setup_app_for_test();
    app.settings.ai_feature_mode = AiFeatureMode::HighQuality;
    assert!(app.settings.save_checked());
    let root = app.tmp.path().join("addons/hq-models");
    let pack = downloaded(&root);
    let local = app.tmp.path().join("no-legacy-models");
    let manager =
        crate::ai::model_manager::ModelManager::with_hq_root_for_test(local.clone(), root.clone());
    for manifest in [root.join("active.json"), pack.join(KIND.index_name())] {
        // Real sharing violation in a temporary fixture; never alter ACLs or user data.
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(manifest)
            .unwrap();
        let check = prepare_startup(&root, &local);
        assert!(matches!(check, StartupCheck::Incomplete(_)), "{check:?}");
        assert!(check.allows_high_quality());
        assert!(!reconcile_startup_mode(
            &mut app.settings.ai_feature_mode,
            &check
        ));
        assert!(
            manager
                .model_path(crate::ai::ModelKind::UpscaleRealEsrganAnime6B)
                .is_none()
        );
        assert!(app.settings.save_checked());
        assert_eq!(
            crate::settings::Settings::load().ai_feature_mode,
            AiFeatureMode::HighQuality
        );
        drop(lock);
        assert!(matches!(
            prepare_startup(&root, &local),
            StartupCheck::Available(_)
        ));
    }
}

#[test]
fn hq_missing_or_invalid_downloaded_index_is_missing_not_incomplete() {
    let temp = tempfile::tempdir().unwrap();
    let pack = downloaded(temp.path());
    let index = pack.join(KIND.index_name());
    fs::remove_file(&index).unwrap();
    let local = temp.path().join("absent-legacy-models");
    assert!(prepare_startup(temp.path(), &local).is_missing());
    fs::write(index, b"invalid index").unwrap();
    assert!(prepare_startup(temp.path(), &local).is_missing());
}

#[cfg(windows)]
#[test]
fn hq_unreadable_downloaded_index_does_not_fall_back_to_verified_local_models() {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = tempfile::tempdir().unwrap();
    let local = temp.path().join("legacy-models");
    let root = temp.path().join("addons/hq-models");
    local_files(&local);
    assert!(matches!(
        prepare_startup_with_hash(&root, &local, &expected_hash),
        StartupCheck::Available(_)
    ));
    let pack = downloaded(&root);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(pack.join(KIND.index_name()))
        .unwrap();
    assert!(matches!(
        prepare_startup(&root, &local),
        StartupCheck::Incomplete(_)
    ));
    assert!(resolve(&root, &local).is_none());
    drop(lock);
    assert_eq!(resolve(&root, &local).unwrap().source, Source::Downloaded);
}

#[test]
fn hq_complete_fake_pack_fixture_uses_real_metadata_resolution() {
    let tmp = tempfile::tempdir().unwrap();
    let manager = test_support::manager(tmp.path().join("models"));
    let entries: Vec<_> = model_catalog::BUILTIN_MODELS
        .iter()
        .filter(|entry| matches!(entry.location, ModelLocation::HqPack(_)))
        .collect();
    for entry in &entries {
        let path = manager.require_model_path(entry.kind).unwrap();
        assert_eq!(path.parent().unwrap().file_name().unwrap(), MODEL_ID);
    }
    fs::remove_file(manager.require_model_path(entries[0].kind).unwrap()).unwrap();
    for entry in entries {
        assert!(manager.model_path(entry.kind).is_none());
    }
}

#[test]
fn hq_standalone_cli_verifies_real_legacy_originals_in_its_own_data_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let local = tmp.path().join("models");
    fs::create_dir(&local).unwrap();
    for model in models().filter(|model| model.legacy) {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("vendor/models")
                .join(model.name),
            local.join(model.name),
        )
        .unwrap();
    }
    let root = tmp.path().join("addons/hq-models");
    let manager =
        crate::ai::model_manager::ModelManager::with_hq_root_for_test(local.clone(), root.clone());
    assert!(
        manager
            .model_path(crate::ai::ModelKind::DenoiseRealplksr)
            .is_none()
    );
    manager.prepare_cli_models().unwrap();
    assert!(root.join(LOCAL_RECORD).is_file());
    assert_eq!(
        manager
            .require_model_path(crate::ai::ModelKind::DenoiseRealplksr)
            .unwrap(),
        local
            .canonicalize()
            .unwrap()
            .join("dejpg_realplksr_otf.onnx")
    );
}
