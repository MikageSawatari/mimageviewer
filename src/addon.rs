//! Shared model-addon transfer, placement and single worker owner.
//!
//! UI entry points only start workers or read cached results. Installing,
//! cancelling and removing remain exclusive until their completion is polled.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(test)]
use crate::vlm_addon_download::CANCELLED;
use crate::vlm_addon_download::{self as http};

pub(crate) const INDEX_NAME: &str = "vlm-model-index.json";
const DEFAULT_BASE_URL: &str =
    "https://github.com/MikageSawatari/mimageviewer/releases/download/vlm-model-v1";
pub(crate) const MAX_MODEL_BYTES: u64 = 16 * 1024 * 1024 * 1024;
pub(crate) const MAX_PART_BYTES: u64 = 2 * 1024 * 1024 * 1024 - 1;

#[cfg(test)]
mod asr_tests {
    use super::*;
    use crate::asr_addon::{AsrAddon, tests::fixture};
    use crate::vlm_addon_download::tests::{ok, server, server_with_hook};
    use std::time::{Duration, Instant};

    fn wait(owner: &mut AsrAddon) -> AddonEvent {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(event) = owner.poll() {
                return event;
            }
            assert!(Instant::now() < deadline, "ASR worker did not complete");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn asr_install_verifies_all_files_before_publishing() {
        let dir = tempfile::tempdir().unwrap();
        let (index, bodies) = fixture();
        let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
        responses.extend(bodies.iter().map(|body| ok(body)));
        let (base, requests, join) = server(responses);
        let (tx, _rx) = mpsc::sync_channel(8);
        install_for_kind(
            AddonKind::Asr,
            dir.path(),
            &base,
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap();
        join.join().unwrap();
        let requested: Vec<_> = requests
            .try_iter()
            .map(|request| request.lines().next().unwrap().to_owned())
            .collect();
        assert_eq!(
            requested,
            [
                "GET /asr-model-index.json HTTP/1.1",
                "GET /ggml-large-v3-turbo-q5_0.bin HTTP/1.1",
                "GET /LICENSE HTTP/1.1",
                "GET /NOTICE HTTP/1.1",
            ]
        );
        let scan = || scan_for_kind(AddonKind::Asr, dir.path(), &AtomicBool::new(false));
        assert!(matches!(
            scan(),
            AddonStatus::Valid {
                mmproj_path: None,
                ..
            }
        ));
        let pack = dir.path().join("packs").join(&index.model_id);
        assert!(pack.join("INSTALL_OK").exists());
        assert!(pack.join("asr-model-index.json").exists());
        assert!(!pack.join(INDEX_NAME).exists());
        for (file, body) in index.files.iter().zip(&bodies) {
            let path = pack.join(&file.name);
            fs::write(&path, vec![b'x'; body.len()]).unwrap();
            assert!(
                matches!(scan(), AddonStatus::Corrupt(_)),
                "{} hash",
                file.name
            );
            fs::write(&path, b"x").unwrap();
            assert!(
                matches!(scan(), AddonStatus::Corrupt(_)),
                "{} size",
                file.name
            );
            fs::remove_file(&path).unwrap();
            assert!(
                matches!(scan(), AddonStatus::Corrupt(_)),
                "{} missing",
                file.name
            );
            fs::write(&path, body).unwrap();
        }
        assert!(matches!(scan(), AddonStatus::Valid { .. }));
        fs::remove_file(pack.join("INSTALL_OK")).unwrap();
        assert_eq!(scan(), AddonStatus::Missing);
    }

    #[test]
    fn asr_wrong_index_or_download_never_publishes() {
        for invalid_index in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let (mut index, _) = fixture();
            if invalid_index {
                index.files[0].name = "../escape.bin".into();
            }
            let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
            if !invalid_index {
                responses.push(ok(b"bad-model!"));
            }
            let (base, requests, join) = server(responses);
            let (tx, _rx) = mpsc::sync_channel(8);
            assert!(
                install_for_kind(
                    AddonKind::Asr,
                    dir.path(),
                    &base,
                    &AtomicBool::new(false),
                    &tx
                )
                .is_err()
            );
            join.join().unwrap();
            assert_eq!(
                requests.try_iter().count(),
                if invalid_index { 1 } else { 2 }
            );
            assert!(!dir.path().join("active.json").exists());
            assert_eq!(
                scan_for_kind(AddonKind::Asr, dir.path(), &AtomicBool::new(false)),
                AddonStatus::Missing
            );
            if invalid_index {
                assert!(!dir.path().join("downloads").exists());
            }
        }
    }

    #[test]
    fn asr_resume_uses_shared_range_download() {
        let dir = tempfile::tempdir().unwrap();
        let (index, bodies) = fixture();
        let downloads = dir.path().join("downloads").join(&index.model_id);
        fs::create_dir_all(&downloads).unwrap();
        fs::write(
            downloads.join(format!("{}.partial", index.files[0].name)),
            &bodies[0][..4],
        )
        .unwrap();
        let mut range = format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes 4-{}/{}\r\nConnection: close\r\n\r\n",
            bodies[0].len() - 4, bodies[0].len() - 1, bodies[0].len()).into_bytes();
        range.extend(&bodies[0][4..]);
        let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap()), range];
        responses.extend(bodies[1..].iter().map(|body| ok(body)));
        let (base, requests, join) = server(responses);
        let (tx, _rx) = mpsc::sync_channel(8);
        install_for_kind(
            AddonKind::Asr,
            dir.path(),
            &base,
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap();
        join.join().unwrap();
        let requests: Vec<_> = requests.try_iter().collect();
        assert!(requests[1].to_ascii_lowercase().contains("range: bytes=4-"));
        assert!(matches!(
            scan_for_kind(AddonKind::Asr, dir.path(), &AtomicBool::new(false)),
            AddonStatus::Valid { .. }
        ));
    }

    #[test]
    fn asr_cancel_keeps_staged_model_for_resume() {
        let dir = tempfile::tempdir().unwrap();
        let (index, bodies) = fixture();
        let cancel = Arc::new(AtomicBool::new(false));
        let server_cancel = cancel.clone();
        let (base, _, join) = server_with_hook(
            vec![
                ok(&serde_json::to_vec(&index).unwrap()),
                ok(&bodies[0]),
                ok(&bodies[1]),
            ],
            move |ordinal| {
                if ordinal == 2 {
                    server_cancel.store(true, Ordering::Relaxed);
                }
            },
        );
        let (tx, _rx) = mpsc::sync_channel(8);
        assert_eq!(
            install_for_kind(AddonKind::Asr, dir.path(), &base, &cancel, &tx).unwrap_err(),
            AddonKind::Asr.cancelled()
        );
        join.join().unwrap();
        assert!(!dir.path().join("active.json").exists());
        let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
        responses.extend(bodies[1..].iter().map(|body| ok(body)));
        let (base, requests, join) = server(responses);
        install_for_kind(
            AddonKind::Asr,
            dir.path(),
            &base,
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap();
        join.join().unwrap();
        assert_eq!(requests.try_iter().count(), 3);
        assert!(matches!(
            scan_for_kind(AddonKind::Asr, dir.path(), &AtomicBool::new(false)),
            AddonStatus::Valid { .. }
        ));
    }

    #[test]
    fn asr_cached_owner_and_removal_preserve_siblings_and_transcripts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("addons/asr");
        let (index, bodies) = fixture();
        let pack = root.join("packs").join(&index.model_id);
        fs::create_dir_all(&pack).unwrap();
        for (file, body) in index.files.iter().zip(&bodies) {
            fs::write(pack.join(&file.name), body).unwrap();
        }
        fs::write(
            pack.join("asr-model-index.json"),
            serde_json::to_vec(&index).unwrap(),
        )
        .unwrap();
        fs::write(pack.join("INSTALL_OK"), b"1\n").unwrap();
        fs::write(
            root.join("active.json"),
            serde_json::to_vec(&ActivePointer {
                schema: 1,
                model_id: index.model_id.clone(),
            })
            .unwrap(),
        )
        .unwrap();
        let vlm = dir.path().join("addons/vlm");
        fs::create_dir_all(&vlm).unwrap();
        fs::write(vlm.join("active.json"), b"sibling").unwrap();
        fs::write(dir.path().join("transcript.db"), b"user transcripts").unwrap();
        let mut owner = AsrAddon::new(root.clone());
        assert!(!owner.is_scanning());
        owner.request_scan();
        assert!(owner.is_scanning());
        assert!(owner.start_remove().is_err());
        assert!(owner.start_install().is_err());
        assert!(matches!(wait(&mut owner), AddonEvent::StatusChanged));
        assert_eq!(
            owner.installed_model_path(),
            Some(pack.join(&index.files[0].name).as_path())
        );
        owner.request_scan();
        assert!(!owner.is_scanning());
        owner.start_remove().unwrap();
        assert_eq!(owner.operation(), AddonOperation::Removing);
        assert!(owner.start_install().is_err());
        assert!(matches!(wait(&mut owner), AddonEvent::Removed));
        assert!(owner.installed_model_path().is_none());
        assert!(!root.exists());
        assert_eq!(fs::read(vlm.join("active.json")).unwrap(), b"sibling");
        assert_eq!(
            fs::read(dir.path().join("transcript.db")).unwrap(),
            b"user transcripts"
        );
    }
}

#[cfg(test)]
mod depth_tests {
    use super::*;
    use crate::depth_addon::tests::fixture;
    use crate::vlm_addon_download::tests::{ok, server};

    #[test]
    fn depth_install_verifies_all_files_and_uses_its_own_index() {
        let dir = tempfile::tempdir().unwrap();
        let (index, bodies) = fixture();
        let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
        responses.extend(bodies.iter().map(|body| ok(body)));
        let (base, requests, join) = server(responses);
        let (tx, _rx) = mpsc::sync_channel(8);
        install_for_kind(
            AddonKind::Depth,
            dir.path(),
            &base,
            &AtomicBool::new(false),
            &tx,
        )
        .unwrap();
        join.join().unwrap();
        let requested: Vec<_> = requests
            .try_iter()
            .map(|request| request.lines().next().unwrap().to_owned())
            .collect();
        assert_eq!(
            requested,
            [
                "GET /depth-model-index.json HTTP/1.1",
                "GET /da3mono_large_fp16_504.onnx HTTP/1.1",
                "GET /LICENSE HTTP/1.1",
                "GET /NOTICE HTTP/1.1",
            ]
        );
        let status = scan_for_kind(AddonKind::Depth, dir.path(), &AtomicBool::new(false));
        assert!(matches!(
            status,
            AddonStatus::Valid {
                mmproj_path: None,
                ..
            }
        ));
        let pack = dir.path().join("packs").join(&index.model_id);
        assert!(pack.join("INSTALL_OK").exists());
        assert!(!pack.join(INDEX_NAME).exists());
        fs::write(pack.join("NOTICE"), b"broken").unwrap();
        assert!(matches!(
            scan_for_kind(AddonKind::Depth, dir.path(), &AtomicBool::new(false)),
            AddonStatus::Corrupt(_)
        ));
        // Equal byte length above isolates SHA-256 validation. Missing indexed
        // assets and a truncated asset independently reject installation too.
        fs::write(pack.join("NOTICE"), &bodies[2]).unwrap();
        fs::remove_file(pack.join("LICENSE")).unwrap();
        assert!(matches!(
            scan_for_kind(AddonKind::Depth, dir.path(), &AtomicBool::new(false)),
            AddonStatus::Corrupt(_)
        ));
        fs::write(pack.join("LICENSE"), b"short").unwrap();
        assert!(matches!(
            scan_for_kind(AddonKind::Depth, dir.path(), &AtomicBool::new(false)),
            AddonStatus::Corrupt(_)
        ));
        fs::write(pack.join("LICENSE"), &bodies[1]).unwrap();
        assert!(matches!(
            scan_for_kind(AddonKind::Depth, dir.path(), &AtomicBool::new(false)),
            AddonStatus::Valid { .. }
        ));
        fs::remove_file(pack.join("INSTALL_OK")).unwrap();
        assert_eq!(
            scan_for_kind(AddonKind::Depth, dir.path(), &AtomicBool::new(false)),
            AddonStatus::Missing
        );
    }

    #[test]
    fn depth_rejects_wrong_index_before_requesting_assets() {
        let dir = tempfile::tempdir().unwrap();
        let (mut index, _) = fixture();
        index.files[0].name = "../escape.onnx".into();
        let (base, requests, join) = server(vec![ok(&serde_json::to_vec(&index).unwrap())]);
        let (tx, _rx) = mpsc::sync_channel(8);
        assert!(
            install_for_kind(
                AddonKind::Depth,
                dir.path(),
                &base,
                &AtomicBool::new(false),
                &tx
            )
            .is_err()
        );
        join.join().unwrap();
        assert_eq!(requests.try_iter().count(), 1);
        assert!(!dir.path().join("downloads").exists());
        assert!(!dir.path().join("active.json").exists());
    }

    #[test]
    fn depth_removal_preserves_sibling_addon_and_user_data() {
        let dir = tempfile::tempdir().unwrap();
        let depth = dir.path().join("addons").join("depth");
        let vlm = dir.path().join("addons").join("vlm");
        let (index, _) = fixture();
        let downloads = depth.join("downloads").join(&index.model_id);
        fs::create_dir_all(&downloads).unwrap();
        fs::write(
            downloads.join(format!("{}.partial", index.files[0].name)),
            b"unfinished",
        )
        .unwrap();
        fs::create_dir_all(&vlm).unwrap();
        fs::write(vlm.join("active.json"), b"sibling").unwrap();
        fs::write(dir.path().join("settings.db"), b"user data").unwrap();
        remove_for_kind(AddonKind::Depth, &depth).unwrap();
        assert!(!depth.exists());
        assert_eq!(fs::read(vlm.join("active.json")).unwrap(), b"sibling");
        assert_eq!(
            fs::read(dir.path().join("settings.db")).unwrap(),
            b"user data"
        );
    }

    #[test]
    fn addon_kinds_keep_published_urls_and_storage_names_separate() {
        assert_eq!(AddonKind::Vlm.index_name(), "vlm-model-index.json");
        assert!(AddonKind::Vlm.default_base_url().ends_with("/vlm-model-v1"));
        assert_eq!(AddonKind::Depth.index_name(), "depth-model-index.json");
        assert!(
            AddonKind::Depth
                .default_base_url()
                .ends_with("/depth-model-v1")
        );
        assert_eq!(AddonKind::Asr.index_name(), "asr-model-index.json");
        assert_eq!(
            AddonKind::Asr.default_base_url(),
            "https://github.com/MikageSawatari/mimageviewer/releases/download/asr-model-v1"
        );
    }

    #[test]
    fn addon_thread_names_preserve_vlm_contract_and_identify_depth() {
        assert_eq!(AddonKind::Vlm.scan_thread_name(), "vlm-model-scan");
        assert_eq!(AddonKind::Vlm.install_thread_name(), "vlm-model-install");
        assert_eq!(AddonKind::Vlm.remove_thread_name(), "vlm-model-remove");
        assert_eq!(AddonKind::Depth.scan_thread_name(), "depth-model-scan");
        assert_eq!(
            AddonKind::Depth.install_thread_name(),
            "depth-model-install"
        );
        assert_eq!(AddonKind::Depth.remove_thread_name(), "depth-model-remove");
        assert_eq!(AddonKind::Asr.scan_thread_name(), "asr-model-scan");
        assert_eq!(AddonKind::Asr.install_thread_name(), "asr-model-install");
        assert_eq!(AddonKind::Asr.remove_thread_name(), "asr-model-remove");
    }

    #[test]
    fn addon_scan_diagnostics_preserve_vlm_in_lower_error_text() {
        let dir = tempfile::tempdir().unwrap();
        let raw = br#"{"schema":1,"model_id":"VLM-id","VLM_detail":"VLM-source"}"#;
        fs::write(dir.path().join("active.json"), raw).unwrap();
        let source = serde_json::from_slice::<ActivePointer>(raw)
            .err()
            .unwrap()
            .to_string();
        assert!(source.contains("VLM_detail"));
        for (kind, label) in [
            (AddonKind::Vlm, "VLM"),
            (AddonKind::Depth, "Depth"),
            (AddonKind::Asr, "ASR"),
        ] {
            assert_eq!(
                scan_for_kind(kind, dir.path(), &AtomicBool::new(false)),
                AddonStatus::Corrupt(format!("Invalid {label} active.json: {source}"))
            );
        }
    }

    #[test]
    fn addon_scan_diagnostics_preserve_vlm_in_user_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("VLM-user-data");
        let pack = root.join("packs").join("VLM-model");
        fs::create_dir_all(&pack).unwrap();
        fs::write(
            root.join("active.json"),
            br#"{"schema":1,"model_id":"VLM-model"}"#,
        )
        .unwrap();
        fs::write(pack.join("INSTALL_OK"), b"1").unwrap();
        for kind in [AddonKind::Vlm, AddonKind::Depth, AddonKind::Asr] {
            let path = pack.join(kind.index_name());
            let source = File::open(&path).err().unwrap();
            let expected = format!("Open {}: {source}", path.display());
            assert_eq!(
                scan_for_kind(kind, &root, &AtomicBool::new(false)),
                AddonStatus::Corrupt(expected)
            );
        }
    }

    #[test]
    fn shared_validator_diagnostics_keep_exact_vlm_text() {
        assert_eq!(validate_hash("invalid").unwrap_err(), "Invalid VLM SHA-256");
        assert_eq!(
            validate_hash_for_kind(AddonKind::Depth, "invalid").unwrap_err(),
            "Invalid Depth SHA-256"
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddonKind {
    Vlm,
    Depth,
    Asr,
    MangaJaNai,
    MangaJaNaiTrt,
    SanaColorize,
    LightV6Colorize,
    Tagger,
    HqModels,
    StemVocal,
    StemFour,
}

impl AddonKind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::StemVocal => "Stem Vocal",
            Self::StemFour => "Stem Four",
            Self::Vlm => "VLM",
            Self::Depth => "Depth",
            Self::Asr => "ASR",
            Self::MangaJaNai => "MangaJaNai",
            Self::MangaJaNaiTrt => "MangaJaNai TensorRT",
            Self::SanaColorize => "Sana Colorize",
            Self::LightV6Colorize => "Light V6 Colorize",
            Self::Tagger => "Tagger",
            Self::HqModels => "HQ models",
        }
    }
    pub(crate) fn cancelled(self) -> &'static str {
        match self {
            Self::StemVocal => "Stem Vocal installation cancelled",
            Self::StemFour => "Stem Four installation cancelled",
            Self::Vlm => http::CANCELLED,
            Self::Depth => "Depth installation cancelled",
            Self::Asr => "ASR installation cancelled",
            Self::MangaJaNai => "MangaJaNai installation cancelled",
            Self::MangaJaNaiTrt => "MangaJaNai TensorRT installation cancelled",
            Self::SanaColorize => "Sana Colorize installation cancelled",
            Self::LightV6Colorize => "Light V6 Colorize installation cancelled",
            Self::Tagger => "Tagger installation cancelled",
            Self::HqModels => "HQ models installation cancelled",
        }
    }
    fn scan_thread_name(self) -> &'static str {
        match self {
            Self::StemVocal => "stem-vocal-model-scan",
            Self::StemFour => "stem-four-model-scan",
            Self::Vlm => "vlm-model-scan",
            Self::Depth => "depth-model-scan",
            Self::Asr => "asr-model-scan",
            Self::MangaJaNai => "mangajanai-model-scan",
            Self::MangaJaNaiTrt => "mangajanai-trt-scan",
            Self::SanaColorize => "sana-colorize-model-scan",
            Self::LightV6Colorize => "light-v6-colorize-model-scan",
            Self::Tagger => "tagger-model-scan",
            Self::HqModels => "hq-model-scan",
        }
    }
    fn install_thread_name(self) -> &'static str {
        match self {
            Self::StemVocal => "stem-vocal-model-install",
            Self::StemFour => "stem-four-model-install",
            Self::Vlm => "vlm-model-install",
            Self::Depth => "depth-model-install",
            Self::Asr => "asr-model-install",
            Self::MangaJaNai => "mangajanai-model-install",
            Self::MangaJaNaiTrt => "mangajanai-trt-install",
            Self::SanaColorize => "sana-colorize-model-install",
            Self::LightV6Colorize => "light-v6-colorize-model-install",
            Self::Tagger => "tagger-model-install",
            Self::HqModels => "hq-model-install",
        }
    }
    fn remove_thread_name(self) -> &'static str {
        match self {
            Self::StemVocal => "stem-vocal-model-remove",
            Self::StemFour => "stem-four-model-remove",
            Self::Vlm => "vlm-model-remove",
            Self::Depth => "depth-model-remove",
            Self::Asr => "asr-model-remove",
            Self::MangaJaNai => "mangajanai-model-remove",
            Self::MangaJaNaiTrt => "mangajanai-trt-remove",
            Self::SanaColorize => "sana-colorize-model-remove",
            Self::LightV6Colorize => "light-v6-colorize-model-remove",
            Self::Tagger => "tagger-model-remove",
            Self::HqModels => "hq-model-remove",
        }
    }
    pub fn index_name(self) -> &'static str {
        match self {
            Self::StemVocal => "stem-vocal-model-index.json",
            Self::StemFour => "stem-four-model-index.json",
            Self::Vlm => INDEX_NAME,
            Self::Depth => "depth-model-index.json",
            Self::Asr => "asr-model-index.json",
            Self::MangaJaNai => "mangajanai-model-index.json",
            Self::MangaJaNaiTrt => "mangajanai-trt-index.json",
            Self::SanaColorize => "sana-colorize-model-index.json",
            Self::LightV6Colorize => "light-v6-colorize-model-index.json",
            Self::Tagger => "tagger-model-index.json",
            Self::HqModels => "hq-model-index.json",
        }
    }
    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::StemVocal => {
                "https://github.com/MikageSawatari/mimageviewer/releases/download/stem-vocal-model-v1"
            }
            Self::StemFour => {
                "https://github.com/MikageSawatari/mimageviewer/releases/download/stem-four-model-v1"
            }
            Self::Vlm => DEFAULT_BASE_URL,
            Self::Depth => {
                "https://github.com/MikageSawatari/mimageviewer/releases/download/depth-model-v1"
            }
            Self::Asr => {
                "https://github.com/MikageSawatari/mimageviewer/releases/download/asr-model-v1"
            }
            Self::MangaJaNai => {
                "https://github.com/MikageSawatari/mimageviewer/releases/download/mangajanai-model-v1"
            }
            Self::MangaJaNaiTrt => {
                "https://github.com/MikageSawatari/mimageviewer/releases/download/mangajanai-trt-v1"
            }
            Self::SanaColorize => {
                "https://github.com/MikageSawatari/mimageviewer/releases/download/sana-colorize-model-v1"
            }
            Self::LightV6Colorize => {
                "https://github.com/MikageSawatari/mimageviewer/releases/download/light-v6-colorize-model-v1"
            }
            Self::Tagger => {
                "https://github.com/MikageSawatari/mimageviewer/releases/download/tagger-model-v1"
            }
            Self::HqModels => {
                "https://github.com/MikageSawatari/mimageviewer/releases/download/hq-model-v1"
            }
        }
    }
    pub(crate) fn base_url(self) -> String {
        let variable = match self {
            Self::StemVocal => "MIV_STEM_VOCAL_MODEL_BASE_URL",
            Self::StemFour => "MIV_STEM_FOUR_MODEL_BASE_URL",
            Self::Vlm => "MIV_VLM_MODEL_BASE_URL",
            Self::Depth => "MIV_DEPTH_MODEL_BASE_URL",
            Self::Asr => "MIV_ASR_MODEL_BASE_URL",
            Self::MangaJaNai => "MIV_MANGAJANAI_MODEL_BASE_URL",
            Self::MangaJaNaiTrt => "MIV_MANGAJANAI_TRT_MODEL_BASE_URL",
            Self::SanaColorize => "MIV_SANA_COLORIZE_MODEL_BASE_URL",
            Self::LightV6Colorize => "MIV_LIGHT_V6_COLORIZE_MODEL_BASE_URL",
            Self::Tagger => "MIV_TAGGER_MODEL_BASE_URL",
            Self::HqModels => "MIV_HQ_MODEL_BASE_URL",
        };
        #[cfg(debug_assertions)]
        if let Ok(value) = std::env::var(variable) {
            if !value.trim().is_empty() {
                return value.trim().trim_end_matches('/').into();
            }
        }
        #[cfg(not(debug_assertions))]
        let _ = variable;
        self.default_base_url().into()
    }
}

/// The published schema. Unsplit files use an empty `parts` list and their own
/// name as the release asset name. Split assets are concatenated in list order.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelIndex {
    pub schema: u32,
    pub model_id: String,
    pub files: Vec<ModelFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Model,
    Mmproj,
    /// TensorRT profile data is executable model metadata, not a model or notice.
    Profile,
    License,
    Notice,
    Vocabulary,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelFile {
    pub name: String,
    pub kind: FileKind,
    pub bytes: u64,
    pub sha256: String,
    pub license: String,
    #[serde(default)]
    pub parts: Vec<ModelPart>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPart {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

impl ModelIndex {
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }

    pub fn validate_for(&self, kind: AddonKind) -> Result<(), String> {
        match kind {
            AddonKind::StemVocal | AddonKind::StemFour => {
                crate::stem_addon::validate_index(kind, self)
            }
            AddonKind::Vlm => self.validate(),
            AddonKind::Depth => crate::depth_addon::validate_index(self),
            AddonKind::Asr => crate::asr_addon::validate_index(self),
            AddonKind::MangaJaNai => crate::mangajanai_addon::validate_index(self),
            AddonKind::MangaJaNaiTrt => crate::mangajanai_trt_addon::validate_index(self),
            AddonKind::SanaColorize => crate::sana_colorize_addon::validate_index(self),
            AddonKind::LightV6Colorize => crate::light_v6_colorize_addon::validate_index(self),
            AddonKind::Tagger => crate::tagger_addon::validate_index(self),
            AddonKind::HqModels => crate::hq_model_addon::validate_index(self),
        }
    }

    pub(crate) fn file(&self, kind: FileKind) -> &ModelFile {
        self.files
            .iter()
            .find(|f| f.kind == kind)
            .expect("validated VLM index")
    }
}

pub(crate) fn validate_hash(hash: &str) -> Result<(), String> {
    validate_hash_for_kind(AddonKind::Vlm, hash)
}

pub(crate) fn validate_hash_for_kind(kind: AddonKind, hash: &str) -> Result<(), String> {
    let label = kind.label();
    if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("Invalid {label} SHA-256"));
    }
    Ok(())
}

pub(crate) fn validate_name(name: &str) -> Result<(), String> {
    validate_name_for_kind(AddonKind::Vlm, name)
}

pub(crate) fn validate_name_for_kind(kind: AddonKind, name: &str) -> Result<(), String> {
    let label = kind.label();
    crate::editing_addon::validate_safe_filename(name)?;
    // Also reject Windows device names, ADS, trailing dots and URL metacharacters.
    if !name.bytes().all(|c| {
        c.is_ascii_alphanumeric()
            || b"-_.".contains(&c)
            || (kind == AddonKind::MangaJaNaiTrt && c == b'+')
    }) || name.ends_with('.')
    {
        return Err(format!("Invalid {label} filename characters"));
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        return Err("Reserved Windows filename".into());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddonStatus {
    Valid {
        model_id: String,
        bytes: u64,
        model_path: PathBuf,
        mmproj_path: Option<PathBuf>,
    },
    Missing,
    Corrupt(String),
}

impl AddonStatus {
    pub fn is_installed(&self) -> bool {
        matches!(self, Self::Valid { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddonOperation {
    None,
    Installing,
    Cancelling,
    Removing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallStage {
    Downloading,
    Verifying,
    Concatenating,
    Installing,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum InstallProgress {
    #[default]
    Idle,
    FetchingIndex,
    Transfer {
        stage: InstallStage,
        bytes_done: u64,
        bytes_total: u64,
    },
}

#[derive(Debug, Clone)]
pub enum AddonEvent {
    StatusChanged,
    Installed { model_id: String },
    Cancelled,
    Removed,
    Error { message: String },
}

enum WorkerMessage {
    Progress(InstallProgress),
    Complete {
        status: AddonStatus,
        event: AddonEvent,
    },
}

struct Running {
    rx: Receiver<WorkerMessage>,
    cancel: Arc<AtomicBool>,
}

enum WorkerState {
    Idle,
    Scanning(Running),
    Installing(Running),
    Cancelling(Running),
    Removing(Running),
}

impl WorkerState {
    fn running(&self) -> Option<&Running> {
        match self {
            Self::Idle => None,
            Self::Scanning(running)
            | Self::Installing(running)
            | Self::Cancelling(running)
            | Self::Removing(running) => Some(running),
        }
    }
}

fn idle_kind_for_addon(kind: AddonKind) -> Option<crate::idle_prepare::decision::Kind> {
    use crate::idle_prepare::decision::Kind;
    match kind {
        AddonKind::Vlm => Some(Kind::Caption),
        AddonKind::Tagger => Some(Kind::AutoTag),
        _ => None,
    }
}

fn invalidate_idle_after_addon(
    kind: AddonKind,
    hold: Option<&crate::idle_prepare::owner::IdleHold>,
    event: &AddonEvent,
) {
    if matches!(event, AddonEvent::Installed { .. } | AddonEvent::Removed)
        && let (Some(hold), Some(kind)) = (hold, idle_kind_for_addon(kind))
    {
        hold.model_changed(crate::idle_prepare::decision::KindSet::one(kind));
    }
}

#[cfg(test)]
mod idle_prepare_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn tagger_terminal_installed_requests_review_even_after_cancel_was_requested() {
        for event in [
            AddonEvent::Installed {
                model_id: "fiction".into(),
            },
            AddonEvent::Cancelled,
            AddonEvent::Error {
                message: "fiction".into(),
            },
        ] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            let hold = app.idle_prepare.owner.hold();
            app.idle_prepare.stop();
            release.send(()).unwrap();
            exit.recv_timeout(Duration::from_secs(10)).unwrap();
            invalidate_idle_after_addon(AddonKind::Tagger, Some(&hold), &event);
            assert_eq!(
                app.idle_prepare.owner.auto_tag_reset_pending_for_test(),
                matches!(event, AddonEvent::Installed { .. })
            );
            assert!(!app.idle_prepare.owner.reset_pending_for_test());
            drop(hold);
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        }
    }

    #[test]
    fn model_remove_waits_and_invalidates_only_its_kind_before_completion() {
        for (kind, review) in [
            (
                AddonKind::Tagger,
                crate::idle_prepare::decision::Kind::AutoTag,
            ),
            (AddonKind::Vlm, crate::idle_prepare::decision::Kind::Caption),
        ] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            let root = app.tmp.path().join("fictional-tagger");
            std::fs::create_dir(&root).unwrap();
            std::fs::write(root.join("active.json"), b"fiction").unwrap();
            let mut addon = ModelAddon::new_for_kind(kind, root.clone());
            addon
                .start_remove_with_idle_hold(Some(app.idle_prepare.owner.hold()))
                .unwrap();
            app.idle_prepare.owner.wait_for_hold_waiter_for_test();
            assert!(root.join("active.json").exists());
            assert!(addon.state.running().unwrap().rx.try_recv().is_err());
            app.idle_prepare.stop();
            release.send(()).unwrap();
            assert!(matches!(
                addon
                    .state
                    .running()
                    .unwrap()
                    .rx
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap(),
                WorkerMessage::Complete {
                    event: AddonEvent::Removed,
                    ..
                }
            ));
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
            assert!(
                app.idle_prepare
                    .owner
                    .review_pending_for_test(crate::idle_prepare::decision::KindSet::one(review))
            );
            assert!(!app.idle_prepare.owner.reset_pending_for_test());
            assert!(!root.exists());
            exit.recv_timeout(Duration::from_secs(10)).unwrap();
        }
    }

    #[test]
    fn tagger_install_cancel_while_waiting_never_fetches_and_other_addon_has_no_hold() {
        let mut app = crate::app::setup_app_for_test();
        let (release, exit) = app.start_blocked_idle_prepare_for_test();
        let root = app.tmp.path().join("fictional-tagger");
        let mut addon = ModelAddon::new_for_kind(AddonKind::Tagger, root.clone());
        addon
            .start_install_with_idle_hold(Some(app.idle_prepare.owner.hold()))
            .unwrap();
        app.idle_prepare.owner.wait_for_hold_waiter_for_test();
        addon.cancel();
        let other_root = app.tmp.path().join("fictional-vlm");
        std::fs::create_dir(&other_root).unwrap();
        let mut other = ModelAddon::new_for_kind(AddonKind::Vlm, other_root);
        other.start_remove().unwrap();
        assert!(matches!(
            other
                .state
                .running()
                .unwrap()
                .rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap(),
            WorkerMessage::Complete {
                event: AddonEvent::Removed,
                ..
            }
        ));
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
        app.idle_prepare.stop();
        release.send(()).unwrap();
        assert!(matches!(
            addon
                .state
                .running()
                .unwrap()
                .rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap(),
            WorkerMessage::Complete {
                event: AddonEvent::Cancelled,
                ..
            }
        ));
        assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
        assert!(!root.exists());
        exit.recv_timeout(Duration::from_secs(10)).unwrap();
    }
}

/// One UI-owned model lifecycle. No join, disk reads or HTTP on its caller.
pub type VlmAddon = ModelAddon;

pub struct ModelAddon {
    kind: AddonKind,
    root: PathBuf,
    status: AddonStatus,
    state: WorkerState,
    progress: InstallProgress,
    scanned: bool,
    completion_wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Default for ModelAddon {
    fn default() -> Self {
        Self::new(crate::data_dir::get().join("addons").join("vlm"))
    }
}

impl ModelAddon {
    #[cfg(test)]
    pub(crate) fn with_test_status(root: PathBuf, status: AddonStatus) -> Self {
        let mut addon = Self::new(root);
        addon.set_status_for_test(status);
        addon
    }

    /// A lifecycle fixture with no worker, HTTP, or filesystem activity.
    #[cfg(test)]
    pub(crate) fn with_test_operation(root: PathBuf, operation: AddonOperation) -> Self {
        let mut addon = Self::with_test_status(root, AddonStatus::Missing);
        addon.set_operation_for_test(operation);
        addon
    }

    #[cfg(test)]
    pub(crate) fn set_operation_for_test(&mut self, operation: AddonOperation) {
        let running = Running {
            rx: std::sync::mpsc::sync_channel(1).1,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        self.state = match operation {
            AddonOperation::None => WorkerState::Idle,
            AddonOperation::Installing => WorkerState::Installing(running),
            AddonOperation::Cancelling => WorkerState::Cancelling(running),
            AddonOperation::Removing => WorkerState::Removing(running),
        };
    }

    #[cfg(test)]
    pub(crate) fn pending_install_for_test(&mut self, status: AddonStatus) -> Box<dyn FnOnce()> {
        self.pending_install_event_for_test(
            status,
            AddonEvent::Installed {
                model_id: "fake".into(),
            },
        )
    }

    #[cfg(test)]
    pub(crate) fn pending_install_event_for_test(
        &mut self,
        status: AddonStatus,
        event: AddonEvent,
    ) -> Box<dyn FnOnce()> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.state = WorkerState::Installing(Running {
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
        });
        Box::new(move || {
            tx.send(WorkerMessage::Complete { status, event }).unwrap();
        })
    }

    /// A scan that is still running; the returned call completes it.
    #[cfg(test)]
    pub(crate) fn pending_scan_for_test(&mut self, status: AddonStatus) -> Box<dyn FnOnce()> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.scanned = false;
        self.state = WorkerState::Scanning(Running {
            rx,
            cancel: Arc::new(AtomicBool::new(false)),
        });
        Box::new(move || {
            let event = AddonEvent::StatusChanged;
            tx.send(WorkerMessage::Complete { status, event }).unwrap();
        })
    }

    #[cfg(test)]
    pub(crate) fn set_status_for_test(&mut self, status: AddonStatus) {
        self.status = status;
        self.scanned = true;
    }

    pub fn new(root: PathBuf) -> Self {
        Self::new_for_kind(AddonKind::Vlm, root)
    }

    pub fn new_for_kind(kind: AddonKind, root: PathBuf) -> Self {
        Self {
            kind,
            root,
            status: AddonStatus::Missing,
            state: WorkerState::Idle,
            progress: InstallProgress::Idle,
            scanned: false,
            completion_wake: None,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn bind_completion_wake(&mut self, ctx: &egui::Context) {
        if self.completion_wake.is_none() {
            let ctx = ctx.clone();
            self.completion_wake = Some(Arc::new(move || {
                ctx.request_repaint_of(egui::ViewportId::ROOT)
            }));
        }
    }
    pub fn status(&self) -> &AddonStatus {
        &self.status
    }
    pub fn operation(&self) -> AddonOperation {
        match self.state {
            WorkerState::Idle | WorkerState::Scanning(_) => AddonOperation::None,
            WorkerState::Installing(_) => AddonOperation::Installing,
            WorkerState::Cancelling(_) => AddonOperation::Cancelling,
            WorkerState::Removing(_) => AddonOperation::Removing,
        }
    }
    pub fn progress(&self) -> &InstallProgress {
        &self.progress
    }
    pub(crate) fn has_scanned(&self) -> bool {
        self.scanned
    }

    pub fn is_scanning(&self) -> bool {
        matches!(self.state, WorkerState::Scanning(_))
    }

    /// Lazy startup scan: repeated UI draws do not repeatedly hash gigabytes.
    pub fn request_scan(&mut self) {
        if self.scanned || self.state.running().is_some() {
            return;
        }
        let kind = self.kind;
        match self.spawn(kind.scan_thread_name(), move |root, cancel, _| {
            (
                scan_for_kind(kind, &root, &cancel),
                AddonEvent::StatusChanged,
            )
        }) {
            Ok(running) => self.state = WorkerState::Scanning(running),
            Err(message) => {
                self.scanned = true;
                self.status = AddonStatus::Corrupt(message);
            }
        }
    }

    pub fn start_install(&mut self) -> Result<(), String> {
        self.start_install_with_idle_hold(None)
    }

    pub(crate) fn start_install_with_idle_hold(
        &mut self,
        hold: Option<crate::idle_prepare::owner::IdleHold>,
    ) -> Result<(), String> {
        self.start_install_inner(hold, None)
    }

    pub(crate) fn start_install_with_publish_hold(
        &mut self,
        hold: impl FnOnce() -> crate::idle_prepare::owner::IdleHold + Send + 'static,
    ) -> Result<(), String> {
        self.start_install_inner(None, Some(Box::new(hold)))
    }

    fn start_install_inner(
        &mut self,
        hold: Option<crate::idle_prepare::owner::IdleHold>,
        publish_hold: Option<Box<dyn FnOnce() -> crate::idle_prepare::owner::IdleHold + Send>>,
    ) -> Result<(), String> {
        self.ensure_idle()?;
        if matches!(self.kind, AddonKind::MangaJaNai | AddonKind::MangaJaNaiTrt) {
            return Err("Use the GUI MangaJaNai addon owner".into());
        }
        if matches!(
            self.kind,
            AddonKind::SanaColorize | AddonKind::LightV6Colorize
        ) {
            return Err(format!("Use the GUI {} addon owner", self.kind.label()));
        }
        let kind = self.kind;
        let previous_status = self.status.clone();
        let running = self.spawn(kind.install_thread_name(), move |root, cancel, tx| {
            if hold
                .as_ref()
                .is_some_and(|hold| !hold.wait_until_quiet(|| cancel.load(Ordering::Acquire)))
            {
                return (previous_status, AddonEvent::Cancelled);
            }
            let result = install_with_publish_hold(
                kind,
                &root,
                &kind.base_url(),
                &cancel,
                &|progress| {
                    let _ = tx.try_send(WorkerMessage::Progress(progress));
                },
                publish_hold,
            );
            let status = scan_for_kind(kind, &root, &AtomicBool::new(false));
            let event = match result {
                Ok(model_id) => AddonEvent::Installed { model_id },
                Err(error) if error == kind.cancelled() => AddonEvent::Cancelled,
                Err(message) => AddonEvent::Error { message },
            };
            invalidate_idle_after_addon(kind, hold.as_ref(), &event);
            (status, event)
        })?;
        self.state = WorkerState::Installing(running);
        self.progress = InstallProgress::FetchingIndex;
        Ok(())
    }

    pub fn cancel(&mut self) {
        match std::mem::replace(&mut self.state, WorkerState::Idle) {
            WorkerState::Installing(running) => {
                running.cancel.store(true, Ordering::Relaxed);
                self.state = WorkerState::Cancelling(running);
            }
            other => self.state = other,
        }
    }

    pub fn start_remove(&mut self) -> Result<(), String> {
        self.start_remove_with_idle_hold(None)
    }

    pub(crate) fn start_remove_with_idle_hold(
        &mut self,
        hold: Option<crate::idle_prepare::owner::IdleHold>,
    ) -> Result<(), String> {
        self.ensure_idle()?;
        if matches!(self.kind, AddonKind::MangaJaNai | AddonKind::MangaJaNaiTrt) {
            return Err("Use the GUI MangaJaNai addon owner".into());
        }
        if matches!(
            self.kind,
            AddonKind::SanaColorize | AddonKind::LightV6Colorize
        ) {
            return Err(format!("Use the GUI {} addon owner", self.kind.label()));
        }
        let kind = self.kind;
        let previous_status = self.status.clone();
        let running = self.spawn(kind.remove_thread_name(), move |root, cancel, _| {
            if hold
                .as_ref()
                .is_some_and(|hold| !hold.wait_until_quiet(|| cancel.load(Ordering::Acquire)))
            {
                return (previous_status, AddonEvent::Cancelled);
            }
            let event = match remove_for_kind(kind, &root) {
                Ok(()) => AddonEvent::Removed,
                Err(message) => AddonEvent::Error { message },
            };
            let status = scan_for_kind(kind, &root, &AtomicBool::new(false));
            invalidate_idle_after_addon(kind, hold.as_ref(), &event);
            (status, event)
        })?;
        self.state = WorkerState::Removing(running);
        Ok(())
    }

    fn ensure_idle(&self) -> Result<(), String> {
        if self.state.running().is_some() {
            Err("前の処理を片付けています".into())
        } else {
            Ok(())
        }
    }

    fn spawn(
        &self,
        name: &str,
        work: impl FnOnce(
            PathBuf,
            Arc<AtomicBool>,
            &mpsc::SyncSender<WorkerMessage>,
        ) -> (AddonStatus, AddonEvent)
        + Send
        + 'static,
    ) -> Result<Running, String> {
        let (tx, rx) = mpsc::sync_channel(8);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let root = self.root.clone();
        let wake = self.completion_wake.clone();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let (status, event) = work(root, worker_cancel, &tx);
                // No filesystem work after this message: receipt is the completion barrier.
                let _ = tx.send(WorkerMessage::Complete { status, event });
                if let Some(wake) = wake {
                    wake();
                }
            })
            .map_err(|e| format!("Start {} worker: {e}", self.kind.label()))?;
        Ok(Running { rx, cancel })
    }

    pub fn poll(&mut self) -> Option<AddonEvent> {
        for _ in 0..16 {
            let result = self.state.running()?.rx.try_recv();
            match result {
                Ok(WorkerMessage::Progress(progress)) => self.progress = progress,
                Ok(WorkerMessage::Complete { status, event }) => {
                    self.status = status;
                    self.finish();
                    return Some(event);
                }
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let message = format!("{} worker stopped unexpectedly", self.kind.label());
                    self.status = AddonStatus::Corrupt(message.clone());
                    self.finish();
                    return Some(AddonEvent::Error { message });
                }
            }
        }
        None
    }

    fn finish(&mut self) {
        self.state = WorkerState::Idle;
        self.scanned = true;
        self.progress = InstallProgress::Idle;
    }
}

impl Drop for ModelAddon {
    fn drop(&mut self) {
        if let Some(running) = self.state.running() {
            running.cancel.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivePointer {
    schema: u32,
    model_id: String,
}

/// Test-owned junction: unlink only the junction before TempDir recurses.
#[cfg(all(test, windows))]
pub(crate) struct TestJunction(PathBuf);

#[cfg(all(test, windows))]
impl TestJunction {
    pub(crate) fn new(link: &Path, destination: &Path) -> Self {
        use std::os::windows::process::CommandExt;
        // cmd.exe reads "/name" inside a path as a switch: pass backslashes only.
        let native =
            |path: &Path| PathBuf::from(path.as_os_str().to_string_lossy().replace('/', "\\"));
        let output = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(native(link))
            .arg(native(destination))
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        Self(link.to_path_buf())
    }
}

#[cfg(all(test, windows))]
impl Drop for TestJunction {
    fn drop(&mut self) {
        use std::os::windows::fs::MetadataExt;
        assert_ne!(
            fs::symlink_metadata(&self.0)
                .expect("test junction must remain")
                .file_attributes()
                & 0x400,
            0,
            "test junction must remain a reparse point"
        );
        fs::remove_dir(&self.0).expect("unlink test junction before recursive cleanup");
    }
}

/// Startup may reserve deletion only after observing the removal marker.
#[derive(Debug)]
pub(crate) enum StartupError {
    Check(String),
    Removal(String),
}

/// Reject reparse points from the addon root down, including the root itself.
/// Ancestors above that deletion boundary may be user-managed junctions.
pub(crate) fn reject_links_for_kind(
    kind: AddonKind,
    root: &Path,
    path: &Path,
) -> Result<(), String> {
    reject_pack_links(kind.label(), root, path).map_err(PackScanError::message)
}

/// Startup must distinguish unreadable data from evidence of a missing/invalid pack.
#[derive(Debug)]
pub(crate) enum PackScanError {
    Invalid(String),
    Unreadable(String),
}

impl PackScanError {
    pub(crate) fn message(self) -> String {
        match self {
            Self::Invalid(message) | Self::Unreadable(message) => message,
        }
    }

    fn io(context: String, error: std::io::Error) -> Self {
        let message = format!("{context}: {error}");
        if error.kind() == std::io::ErrorKind::NotFound {
            Self::Invalid(message)
        } else {
            Self::Unreadable(message)
        }
    }
}

impl From<String> for PackScanError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

pub(crate) fn reject_pack_links(
    label: &str,
    root: &Path,
    path: &Path,
) -> Result<(), PackScanError> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| format!("{label} path is outside its addon root: {}", path.display()))?;
    // Components normalizes away interior/trailing dots. Locate the boundary in
    // the raw spelling too: dots above it belong to the caller's root, whereas
    // root/./file and root/. must be rejected. Split only on ASCII separators so
    // non-Unicode Windows names remain lossless.
    let separator = |byte: &u8| std::path::is_separator(char::from(*byte));
    let mut parts = path
        .as_os_str()
        .as_encoded_bytes()
        .split(separator)
        .filter(|part| !part.is_empty())
        .peekable();
    for part in root
        .as_os_str()
        .as_encoded_bytes()
        .split(separator)
        .filter(|part| !part.is_empty())
    {
        if part == b"." {
            if parts.peek() == Some(&part) {
                parts.next();
            }
        } else {
            while parts.peek() == Some(&b".".as_slice()) {
                parts.next();
            }
            // strip_prefix already compared the platform path components.
            if parts.next().is_none() {
                return Err(format!("{label} path does not match its addon root").into());
            }
        }
    }
    if relative
        .components()
        .any(|part| !matches!(part, std::path::Component::Normal(_)))
        || parts.any(|part| part == b".")
    {
        return Err(format!("{label} path has invalid components: {}", path.display()).into());
    }
    // Walk outward from the trusted boundary before inspecting any child.
    let mut checked = root.to_path_buf();
    for component in std::iter::once(root.to_path_buf()).chain(relative.components().map(|part| {
        checked.push(part.as_os_str());
        checked.clone()
    })) {
        match fs::symlink_metadata(&component) {
            Ok(metadata) => {
                let mut link = metadata.file_type().is_symlink();
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    link |= metadata.file_attributes() & 0x400 != 0;
                }
                if link {
                    return Err(PackScanError::Invalid(format!(
                        "{label} path contains a reparse point: {}",
                        component.display()
                    )));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(PackScanError::io(format!("Check {label} path"), error)),
        }
    }
    Ok(())
}

pub(crate) fn read_bounded_for_kind(
    kind: AddonKind,
    root: &Path,
    path: &Path,
) -> Result<Vec<u8>, String> {
    read_pack_manifest(kind, root, path).map_err(PackScanError::message)
}

fn read_pack_manifest(kind: AddonKind, root: &Path, path: &Path) -> Result<Vec<u8>, PackScanError> {
    let label = kind.label();
    reject_pack_links(kind.label(), root, path)?;
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|e| PackScanError::io(format!("Open {}", path.display()), e))?
        .take(256 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| PackScanError::io(format!("Read {label} manifest"), e))?;
    if bytes.len() > 256 * 1024 {
        return Err(PackScanError::Invalid(format!(
            "{label} manifest is too large"
        )));
    }
    Ok(bytes)
}

#[cfg(test)]
fn scan(root: &Path, cancel: &AtomicBool) -> AddonStatus {
    scan_for_kind(AddonKind::Vlm, root, cancel)
}

pub(crate) fn scan_for_kind(kind: AddonKind, root: &Path, cancel: &AtomicBool) -> AddonStatus {
    match scan_inner(kind, root, cancel) {
        Ok(Some(status)) => status,
        Ok(None) => AddonStatus::Missing,
        Err(message) => AddonStatus::Corrupt(message),
    }
}

fn scan_inner(
    kind: AddonKind,
    root: &Path,
    cancel: &AtomicBool,
) -> Result<Option<AddonStatus>, String> {
    let result = match kind {
        AddonKind::StemVocal | AddonKind::StemFour => {
            scan_pack(kind, root, cancel, PackVerification::FileSizes)
        }
        _ => scan_verified_pack(kind, root, cancel),
    };
    let Some((index, pack)) = result? else {
        return Ok(None);
    };
    Ok(Some(AddonStatus::Valid {
        model_id: index.model_id.clone(),
        bytes: index.total_bytes(),
        model_path: pack.join(&index.file(FileKind::Model).name),
        mmproj_path: index
            .files
            .iter()
            .find(|file| file.kind == FileKind::Mmproj)
            .map(|file| pack.join(&file.name)),
    }))
}
/// Worker-only verification of every indexed file, without consuming removal markers.
pub(crate) fn scan_verified_pack(
    kind: AddonKind,
    root: &Path,
    cancel: &AtomicBool,
) -> Result<Option<(ModelIndex, PathBuf)>, String> {
    scan_pack(kind, root, cancel, PackVerification::Sha256)
}

#[derive(Clone, Copy)]
pub(crate) enum PackVerification {
    FileSizes,
    Sha256,
}

/// Worker-only pack validation. FileSizes trusts the install markers and does
/// not read indexed file contents; Sha256 also verifies every file's digest.
pub(crate) fn scan_pack(
    kind: AddonKind,
    root: &Path,
    cancel: &AtomicBool,
    verification: PackVerification,
) -> Result<Option<(ModelIndex, PathBuf)>, String> {
    scan_pack_for_startup(kind, root, cancel, verification).map_err(PackScanError::message)
}

pub(crate) fn scan_pack_for_startup(
    kind: AddonKind,
    root: &Path,
    cancel: &AtomicBool,
    verification: PackVerification,
) -> Result<Option<(ModelIndex, PathBuf)>, PackScanError> {
    let label = kind.label();
    reject_pack_links(kind.label(), root, root)?;
    // Downloads are part of the same owned tree even for a read-only scan.
    reject_pack_links(kind.label(), root, &root.join("downloads"))?;
    let pointer_path = root.join("active.json");
    reject_pack_links(kind.label(), root, &pointer_path)?;
    if !pointer_path
        .try_exists()
        .map_err(|e| PackScanError::io(format!("Read active {label}"), e))?
    {
        return Ok(None);
    }
    let pointer: ActivePointer =
        serde_json::from_slice(&read_pack_manifest(kind, root, &pointer_path)?)
            .map_err(|e| format!("Invalid {label} active.json: {e}"))?;
    if pointer.schema != 1 {
        return Err(PackScanError::Invalid(format!(
            "Unsupported {label} active pointer"
        )));
    }
    validate_name_for_kind(kind, &pointer.model_id)?;
    let pack = root.join("packs").join(&pointer.model_id);
    let sentinel = pack.join("INSTALL_OK");
    reject_pack_links(kind.label(), root, &sentinel)?;
    if !sentinel
        .try_exists()
        .map_err(|e| PackScanError::io(format!("Read {label} sentinel"), e))?
    {
        return Ok(None);
    }
    let index: ModelIndex = serde_json::from_slice(&read_pack_manifest(
        kind,
        root,
        &pack.join(kind.index_name()),
    )?)
    .map_err(|e| format!("Invalid installed {label} index: {e}"))?;
    index.validate_for(kind)?;
    if index.model_id != pointer.model_id {
        return Err(PackScanError::Invalid(format!(
            "{label} model pointer mismatch"
        )));
    }
    for file in &index.files {
        let path = pack.join(&file.name);
        reject_pack_links(kind.label(), root, &path)?;
        let metadata = fs::metadata(&path)
            .map_err(|e| PackScanError::io(format!("{label} file missing"), e))?;
        if !metadata.is_file()
            || metadata.len() != file.bytes
            || (matches!(verification, PackVerification::Sha256)
                && !http::sha256_file_for_kind(kind, &path, cancel)?
                    .eq_ignore_ascii_case(&file.sha256))
        {
            return Err(PackScanError::Invalid(format!(
                "{label} file is corrupt: {}",
                file.name
            )));
        }
    }
    Ok(Some((index, pack)))
}

/// Finish reserved removal without recursing into unknown files in the root.
pub(crate) fn remove_empty_root(kind: AddonKind, root: &Path) {
    crate::owned_files::remove_empty_root(kind.label(), root);
}

/// Inspect the dedicated staging tree before any installed files are removed.
fn check_staging_tree(kind: AddonKind, root: &Path, path: &Path) -> Result<(), String> {
    reject_links_for_kind(kind, root, path)?;
    for entry in fs::read_dir(path).map_err(|e| format!("Read {} directory: {e}", kind.label()))? {
        let entry = entry.map_err(|e| format!("Read {} entry: {e}", kind.label()))?;
        reject_links_for_kind(kind, root, &entry.path())?;
        if entry
            .file_type()
            .map_err(|e| format!("Read {} type: {e}", kind.label()))?
            .is_dir()
        {
            check_staging_tree(kind, root, &entry.path())?;
        }
    }
    Ok(())
}

/// Delete only the dedicated staging directory (or a remnant within it).
fn remove_tree(kind: AddonKind, root: &Path, path: &Path) -> Result<(), String> {
    let label = kind.label();
    reject_links_for_kind(kind, root, path)?;
    if !path
        .try_exists()
        .map_err(|e| format!("Check {label} directory: {e}"))?
    {
        return Ok(());
    }
    // Do not recurse through reparse points, even if an unexpected one was placed
    // inside a failed download directory.
    for entry in fs::read_dir(path).map_err(|e| format!("Read {label} directory: {e}"))? {
        let entry = entry.map_err(|e| format!("Read {label} entry: {e}"))?;
        let path = entry.path();
        reject_links_for_kind(kind, root, &path)?;
        if entry
            .file_type()
            .map_err(|e| format!("Read {label} type: {e}"))?
            .is_dir()
        {
            remove_tree(kind, root, &path)?;
        } else {
            fs::remove_file(path).map_err(|e| format!("Remove {label} file: {e}"))?;
        }
    }
    fs::remove_dir(path).map_err(|e| format!("Remove {label} directory: {e}"))
}

/// Collect the files belonging to one installed or retired pack.
fn listed_pack_files(kind: AddonKind, pack: &Path) -> Result<Option<Vec<PathBuf>>, String> {
    let path = pack.join(kind.index_name());
    reject_links_for_kind(kind, pack, &path)?;
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Check {} index: {e}", kind.label())),
    }
    let mut files = vec![PathBuf::from("INSTALL_OK")];
    let bytes = match read_pack_manifest(kind, pack, &path) {
        Ok(bytes) => Some(bytes),
        Err(PackScanError::Invalid(_)) => None,
        Err(PackScanError::Unreadable(message)) => return Err(message),
    };
    let index = bytes
        .as_ref()
        .and_then(|bytes| serde_json::from_slice::<ModelIndex>(bytes).ok());
    // Even a malformed list may still identify another version.
    let identity = bytes
        .as_ref()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok());
    let model_id = index
        .as_ref()
        .map(|index| index.model_id.as_str())
        .or_else(|| {
            identity
                .as_ref()
                .and_then(|value| value.get("model_id"))
                .and_then(serde_json::Value::as_str)
        });
    if let Some(model_id) = model_id {
        if !crate::owned_files::matches_pack_version(pack, model_id) {
            crate::log!(
                "[{} addon] Keeping pack with mismatched model ID: {}",
                kind.label(),
                pack.display()
            );
            return Ok(None);
        }
    }
    if let Some(index) = index.filter(|index| {
        validate_name_for_kind(kind, &index.model_id).is_ok()
            && index.files.iter().all(|file| {
                validate_name_for_kind(kind, &file.name).is_ok()
                    && file
                        .parts
                        .iter()
                        .all(|part| validate_name_for_kind(kind, &part.name).is_ok())
            })
    }) {
        files.extend(
            index
                .files
                .into_iter()
                .filter(|file| {
                    !file.name.eq_ignore_ascii_case(kind.index_name())
                        && !file.name.eq_ignore_ascii_case("INSTALL_OK")
                })
                .map(|file| PathBuf::from(file.name)),
        );
    } else {
        crate::log!(
            "[{} addon] Keeping unlisted files in {}",
            kind.label(),
            pack.display()
        );
    }
    files.push(PathBuf::from(kind.index_name()));
    Ok(Some(files))
}

/// Collect every deletion target before removing the active pointer.
pub(crate) fn remove_installed_files(kind: AddonKind, root: &Path) -> Result<(), String> {
    let label = kind.label();
    let mut files = vec![
        PathBuf::from("active.json"),
        PathBuf::from("active.json.tmp"),
    ];
    let mut installed = Vec::new();
    let mut partials = Vec::new();
    let mut dirs = vec![PathBuf::from("packs"), PathBuf::from("downloads")];
    let mut staging = Vec::new();
    for parent in ["packs", "downloads"] {
        let directory = root.join(parent);
        reject_links_for_kind(kind, root, &directory)?;
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Read {label} directory: {e}")),
        };
        for entry in entries {
            let entry = entry.map_err(|e| format!("Read {label} entry: {e}"))?;
            if parent == "downloads"
                && !entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| validate_name_for_kind(kind, name).is_ok())
            {
                continue;
            }
            let path = entry.path();
            reject_links_for_kind(kind, root, &path)?;
            if !entry
                .file_type()
                .map_err(|e| format!("Read {label} type: {e}"))?
                .is_dir()
            {
                continue;
            }
            let relative = Path::new(parent).join(entry.file_name());
            if parent == "packs" {
                if let Some(listed) = listed_pack_files(kind, &path)? {
                    let (sentinel, listed) =
                        listed.split_first().expect("listed pack includes sentinel");
                    files.push(relative.join(sentinel));
                    installed.extend(listed.iter().map(|file| relative.join(file)));
                    dirs.push(relative);
                }
            } else {
                for child in
                    fs::read_dir(&path).map_err(|e| format!("Read {label} directory: {e}"))?
                {
                    let child = child.map_err(|e| format!("Read {label} entry: {e}"))?;
                    let name = child.file_name();
                    if name == "staging" {
                        reject_links_for_kind(kind, root, &child.path())?;
                        if child
                            .file_type()
                            .map_err(|e| format!("Read {label} type: {e}"))?
                            .is_dir()
                        {
                            check_staging_tree(kind, root, &child.path())?;
                            staging.push(child.path());
                        }
                    } else if name
                        .to_str()
                        .and_then(|name| name.strip_suffix(".partial"))
                        .is_some_and(|name| validate_name_for_kind(kind, name).is_ok())
                    {
                        partials.push(relative.join(name));
                    }
                }
                dirs.push(relative);
            }
        }
    }
    files.extend(installed);
    files.extend(partials);
    crate::owned_files::remove_listed(label, root, &files, &[])?;
    for path in staging {
        remove_tree(kind, root, &path)?;
    }
    crate::owned_files::remove_listed(label, root, &[], &dirs)
}

fn remove_for_kind(kind: AddonKind, root: &Path) -> Result<(), String> {
    remove_installed_files(kind, root)?;
    remove_empty_root(kind, root);
    Ok(())
}

#[cfg(test)]
fn install_for_kind(
    kind: AddonKind,
    root: &Path,
    base: &str,
    cancel: &AtomicBool,
    tx: &mpsc::SyncSender<WorkerMessage>,
) -> Result<String, String> {
    install_with_progress_for_kind(kind, root, base, cancel, &|progress| {
        let _ = tx.try_send(WorkerMessage::Progress(progress));
    })
}

pub(crate) fn install_with_progress_for_kind(
    kind: AddonKind,
    root: &Path,
    base: &str,
    cancel: &AtomicBool,
    progress: &dyn Fn(InstallProgress),
) -> Result<String, String> {
    install_with_publish_hold(kind, root, base, cancel, progress, None)
}

fn install_with_publish_hold(
    kind: AddonKind,
    root: &Path,
    base: &str,
    cancel: &AtomicBool,
    progress: &dyn Fn(InstallProgress),
    publish_hold: Option<Box<dyn FnOnce() -> crate::idle_prepare::owner::IdleHold + Send>>,
) -> Result<String, String> {
    let label = kind.label();
    let (index, raw) = fetch_validated_index_for_kind(kind, base, cancel)?;
    reject_links_for_kind(kind, root, root)?;
    let downloads = root.join("downloads").join(&index.model_id);
    reject_links_for_kind(kind, root, &downloads)?;
    fs::create_dir_all(&downloads).map_err(|e| format!("Create {label} downloads: {e}"))?;
    let staging = downloads.join("staging");
    reject_links_for_kind(kind, root, &staging)?;
    fs::create_dir_all(&staging).map_err(|e| format!("Create {label} staging: {e}"))?;
    // Completed files remain useful when cancellation happens in a later file.
    // Keep only this validated index's outputs; never publish unrelated remnants.
    for entry in fs::read_dir(&staging).map_err(|e| format!("Read {label} staging: {e}"))? {
        let entry = entry.map_err(|e| format!("Read {label} staging entry: {e}"))?;
        let path = entry.path();
        reject_links_for_kind(kind, root, &path)?;
        if !index
            .files
            .iter()
            .any(|file| entry.file_name() == file.name.as_str())
        {
            if entry
                .file_type()
                .map_err(|e| format!("Read {label} staging type: {e}"))?
                .is_dir()
            {
                remove_tree(kind, root, &path)?;
            } else {
                fs::remove_file(path)
                    .map_err(|e| format!("Remove {label} staging remnant: {e}"))?;
            }
        }
    }
    let bytes_total = index.total_bytes();
    let report_progress = |stage, bytes_done| {
        progress(InstallProgress::Transfer {
            stage,
            bytes_done,
            bytes_total,
        });
    };
    let mut done = 0;
    for file in &index.files {
        let staged_file = staging.join(&file.name);
        reject_links_for_kind(kind, root, &staged_file)?;
        report_progress(InstallStage::Verifying, done);
        match fs::metadata(&staged_file) {
            Ok(metadata) if metadata.is_file() && metadata.len() == file.bytes => {
                if http::sha256_file_for_kind(kind, &staged_file, cancel)?
                    .eq_ignore_ascii_case(&file.sha256)
                {
                    // A cancellation at concatenation's last checkpoint can leave
                    // both a complete output and its verified source partials.
                    // Reclaim only this file's declared assets after revalidation.
                    let names: Vec<_> = if file.parts.is_empty() {
                        vec![file.name.as_str()]
                    } else {
                        file.parts.iter().map(|part| part.name.as_str()).collect()
                    };
                    for name in names {
                        let partial = downloads.join(format!("{name}.partial"));
                        reject_links_for_kind(kind, root, &partial)?;
                        match fs::remove_file(partial) {
                            Ok(()) => {}
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                            Err(error) => {
                                return Err(format!("Remove verified {label} part: {error}"));
                            }
                        }
                    }
                    done += file.bytes;
                    report_progress(InstallStage::Downloading, done);
                    continue;
                }
            }
            Ok(metadata) if metadata.is_dir() => {
                return Err(format!("{label} staging file is a directory"));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("Check staged {label} file: {error}")),
        }
        let mut sources = Vec::new();
        let assets: Vec<_> = if file.parts.is_empty() {
            vec![(file.name.as_str(), file.bytes, file.sha256.as_str())]
        } else {
            file.parts
                .iter()
                .map(|p| (p.name.as_str(), p.bytes, p.sha256.as_str()))
                .collect()
        };
        for (name, bytes, hash) in assets {
            let partial = downloads.join(format!("{name}.partial"));
            let mut last_progress = std::time::Instant::now();
            let mut current_done = 0;
            http::download_for_kind(
                kind,
                root,
                &format!("{base}/{name}"),
                &partial,
                bytes,
                hash,
                cancel,
                |current| {
                    // A retry can restart at zero when the server ignores Range.
                    // Keep the reported amount monotonic without changing transfer I/O.
                    current_done = current_done.max(current);
                    if current == bytes
                        || last_progress.elapsed() >= std::time::Duration::from_millis(50)
                    {
                        report_progress(InstallStage::Downloading, done + current_done);
                        last_progress = std::time::Instant::now();
                    }
                },
            )?;
            done += bytes;
            sources.push(partial);
        }
        report_progress(InstallStage::Concatenating, done);
        concatenate_for_kind(kind, root, &sources, &staged_file, file, cancel)?;
        // Verified source assets can be removed only after the whole file matches.
        for source in sources {
            fs::remove_file(source).map_err(|e| format!("Remove {label} part: {e}"))?;
        }
    }
    http::check_cancel_for_kind(kind, cancel)?;
    fs::write(staging.join(kind.index_name()), &raw)
        .map_err(|e| format!("Save {label} index: {e}"))?;
    let packs = root.join("packs");
    reject_links_for_kind(kind, root, &packs)?;
    fs::create_dir_all(&packs).map_err(|e| format!("Create {label} packs: {e}"))?;
    let destination = packs.join(&index.model_id);
    // A repair of this immutable model replaces only its own directory. No other
    // pack or user-authored caption data is touched.
    http::check_cancel_for_kind(kind, cancel)?;
    let hold = publish_hold.map(|acquire| acquire());
    if let Some(hold) = &hold {
        if !hold.wait_until_quiet(|| cancel.load(Ordering::Acquire)) {
            return Err(kind.cancelled().into());
        }
        http::check_cancel_for_kind(kind, cancel)?;
    }
    // Commit boundary: once replacing the destination starts, finish publishing
    // rather than allowing cancellation to leave the old pointer without a pack.
    let result = (|| {
        reject_links_for_kind(kind, root, &destination)?;
        report_progress(InstallStage::Installing, bytes_total);
        let backup = crate::owned_files::replace_dir(label, &staging, &destination)?;
        fs::write(destination.join("INSTALL_OK"), b"1\n")
            .map_err(|e| format!("Write {label} sentinel: {e}"))?;
        let pointer = serde_json::to_vec(&ActivePointer {
            schema: 1,
            model_id: index.model_id.clone(),
        })
        .map_err(|e| format!("Encode {label} pointer: {e}"))?;
        let temporary = root.join("active.json.tmp");
        reject_links_for_kind(kind, root, &temporary)?;
        reject_links_for_kind(kind, root, &root.join("active.json"))?;
        fs::write(&temporary, pointer).map_err(|e| format!("Write {label} pointer: {e}"))?;
        fs::rename(temporary, root.join("active.json"))
            .map_err(|e| format!("Publish {label} pointer: {e}"))?;
        if let Some(backup) = backup {
            let cleanup = listed_pack_files(kind, &backup).and_then(|files| {
                crate::owned_files::remove_listed(label, &backup, &files.unwrap_or_default(), &[])
            });
            match cleanup {
                Ok(()) => crate::owned_files::remove_empty_root(label, &backup),
                Err(error) => crate::log!(
                    "[{label} addon] Keeping backup {}: {error}",
                    backup.display()
                ),
            }
        }
        Ok(index.model_id)
    })();
    if let (Some(hold), Some(kind)) = (hold, idle_kind_for_addon(kind)) {
        hold.model_changed(crate::idle_prepare::decision::KindSet::one(kind));
    }
    result
}

/// Worker-only metadata request, also used by the download confirmation screen.
pub(crate) fn fetch_validated_index_for_kind(
    kind: AddonKind,
    base: &str,
    cancel: &AtomicBool,
) -> Result<(ModelIndex, Vec<u8>), String> {
    let raw = http::fetch_index_for_kind(kind, &format!("{base}/{}", kind.index_name()), cancel)?;
    let index: ModelIndex =
        serde_json::from_slice(&raw).map_err(|e| format!("Invalid {} index: {e}", kind.label()))?;
    index.validate_for(kind)?;
    Ok((index, raw))
}

fn concatenate_for_kind(
    kind: AddonKind,
    root: &Path,
    sources: &[PathBuf],
    output: &Path,
    file: &ModelFile,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let label = kind.label();
    reject_links_for_kind(kind, root, output)?;
    let mut target = File::create(output).map_err(|e| format!("Create {label} model: {e}"))?;
    let mut hash = Sha256::new();
    let mut total = 0u64;
    let mut buffer = vec![0; 256 * 1024];
    for source in sources {
        reject_links_for_kind(kind, root, source)?;
        let mut source = File::open(source).map_err(|e| format!("Open {label} part: {e}"))?;
        loop {
            http::check_cancel_for_kind(kind, cancel)?;
            let n = source
                .read(&mut buffer)
                .map_err(|e| format!("Read {label} part: {e}"))?;
            if n == 0 {
                break;
            }
            if n as u64 > file.bytes.saturating_sub(total) {
                return Err(format!("{label} concatenation exceeds declared size"));
            }
            target
                .write_all(&buffer[..n])
                .map_err(|e| format!("Write {label} model: {e}"))?;
            hash.update(&buffer[..n]);
            total += n as u64;
        }
    }
    target
        .flush()
        .map_err(|e| format!("Flush {label} model: {e}"))?;
    if total != file.bytes || !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(&file.sha256) {
        return Err(format!(
            "Concatenated {label} file size or SHA-256 does not match"
        ));
    }
    Ok(())
}

#[cfg(test)]
fn concatenate(
    sources: &[PathBuf],
    output: &Path,
    file: &ModelFile,
    cancel: &AtomicBool,
) -> Result<(), String> {
    concatenate_for_kind(
        AddonKind::Vlm,
        output.parent().unwrap(),
        sources,
        output,
        file,
        cancel,
    )
}

#[cfg(test)]
fn install(
    root: &Path,
    base: &str,
    cancel: &AtomicBool,
    tx: &mpsc::SyncSender<WorkerMessage>,
) -> Result<String, String> {
    install_for_kind(AddonKind::Vlm, root, base, cancel, tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vlm_addon_download::tests::{digest, ok, server};
    use std::time::{Duration, Instant};

    fn stem_fixture(kind: crate::stem_addon::StemModelKind) -> (ModelIndex, Vec<Vec<u8>>) {
        let mut specs = vec![(kind.filename(), FileKind::Model, b"fake model".as_slice())];
        specs.extend_from_slice(kind.documents());
        let bodies: Vec<Vec<u8>> = specs.iter().map(|(_, _, bytes)| bytes.to_vec()).collect();
        let files = specs
            .into_iter()
            .zip(&bodies)
            .map(|((name, kind, _), bytes)| ModelFile {
                name: name.into(),
                kind,
                bytes: bytes.len() as u64,
                sha256: digest(bytes),
                license: "MIT".into(),
                parts: vec![],
            })
            .collect();
        (
            ModelIndex {
                schema: 1,
                model_id: kind.model_id().into(),
                files,
            },
            bodies,
        )
    }

    #[test]
    fn stem_1406_install_scan_cancel_remove_and_partial_tree() {
        use crate::stem_addon::{StemModelKind, with_test_model_identity};
        use crate::vlm_addon_download::tests::server_with_hook;
        let temp = tempfile::tempdir().unwrap();
        for kind in StemModelKind::ALL {
            let root = temp.path().join(kind.directory());
            let sibling = temp.path().join("sibling");
            fs::write(&sibling, b"keep").unwrap();
            let (index, bodies) = stem_fixture(kind);
            with_test_model_identity(index.files[0].bytes, &index.files[0].sha256, || {
                let cancel = Arc::new(AtomicBool::new(false));
                let signal = cancel.clone();
                let (base, requests, join) = server_with_hook(
                    vec![ok(&serde_json::to_vec(&index).unwrap()), ok(&bodies[0])],
                    move |ordinal| {
                        if ordinal == 1 {
                            signal.store(true, Ordering::Relaxed);
                        }
                    },
                );
                let (tx, _rx) = mpsc::sync_channel(8);
                assert_eq!(
                    install_for_kind(kind.addon(), &root, &base, &cancel, &tx).unwrap_err(),
                    kind.addon().cancelled()
                );
                join.join().unwrap();
                assert_eq!(requests.try_iter().count(), 2);
                assert!(root.join("downloads").exists());
                assert_eq!(
                    scan_for_kind(kind.addon(), &root, &AtomicBool::new(false)),
                    AddonStatus::Missing
                );
                remove_for_kind(kind.addon(), &root).unwrap();
                assert!(!root.exists());

                let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
                responses.extend(bodies.iter().map(|body| ok(body)));
                let (base, requests, join) = server(responses);
                let (tx, _rx) = mpsc::sync_channel(8);
                let cancel = AtomicBool::new(false);
                assert_eq!(
                    install_for_kind(kind.addon(), &root, &base, &cancel, &tx).unwrap(),
                    kind.model_id()
                );
                join.join().unwrap();
                assert_eq!(requests.try_iter().count(), index.files.len() + 1);
                let status = scan_for_kind(kind.addon(), &root, &cancel);
                assert!(
                    matches!(status, AddonStatus::Valid { model_id, .. } if model_id == kind.model_id())
                );
                let pack = root.join("packs").join(kind.model_id());
                fs::write(pack.join(kind.filename()), b"Fake model").unwrap();
                assert!(matches!(
                    scan_for_kind(kind.addon(), &root, &cancel),
                    AddonStatus::Valid { .. }
                ));
                assert!(scan_verified_pack(kind.addon(), &root, &cancel).is_err());
                fs::write(pack.join("NOTICE"), b"broken").unwrap();
                assert!(matches!(
                    scan_for_kind(kind.addon(), &root, &cancel),
                    AddonStatus::Corrupt(_)
                ));
                remove_for_kind(kind.addon(), &root).unwrap();
                assert!(!root.exists());
                assert_eq!(fs::read(&sibling).unwrap(), b"keep");
            });
        }
    }

    fn fixture() -> (ModelIndex, Vec<Vec<u8>>) {
        let bodies = vec![
            b"abcdef".to_vec(),
            b"vision".to_vec(),
            b"license".to_vec(),
            b"notice".to_vec(),
        ];
        let files = [
            ("model.gguf", FileKind::Model),
            ("mmproj.gguf", FileKind::Mmproj),
            ("LICENSE", FileKind::License),
            ("NOTICE", FileKind::Notice),
        ]
        .into_iter()
        .zip(&bodies)
        .map(|((name, kind), body)| ModelFile {
            name: name.into(),
            kind,
            bytes: body.len() as u64,
            sha256: digest(body),
            license: "Apache-2.0".into(),
            parts: Vec::new(),
        })
        .collect();
        (
            ModelIndex {
                schema: 1,
                model_id: format!("qwen3.5-4b-miv-q4km-{}", &digest(&bodies[0])[..12]),
                files,
            },
            bodies,
        )
    }

    #[test]
    fn idle_prepare_caption_install_holds_only_at_publish_and_cancel_preserves_pack() {
        use crate::idle_prepare::decision::{Kind, KindSet};
        for cancelled in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let (release, exit) = app.start_blocked_idle_prepare_for_test();
            let root = app.tmp.path().join("fictional-vlm");
            let index = write_pack(&root);
            let old_pointer = fs::read(root.join("active.json")).unwrap();
            let pack = root.join("packs").join(&index.model_id);
            fs::write(pack.join("old-pack-sentinel"), b"old").unwrap();
            let (_, bodies) = fixture();
            let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
            responses.extend(bodies.iter().map(|body| ok(body)));
            let (base, _, server) = server(responses);
            let acquire = app.idle_prepare.owner.delayed_hold();
            let worker_root = root.clone();
            let cancel = Arc::new(AtomicBool::new(false));
            let worker_cancel = cancel.clone();
            let (progress_tx, progress_rx) = mpsc::channel();
            let (continue_tx, continue_rx) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let first = std::cell::Cell::new(true);
                install_with_publish_hold(
                    AddonKind::Vlm,
                    &worker_root,
                    &base,
                    &worker_cancel,
                    &|_| {
                        if first.replace(false) {
                            progress_tx.send(()).unwrap();
                            continue_rx.recv().unwrap();
                        }
                    },
                    Some(Box::new(acquire)),
                )
            });
            progress_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
            continue_tx.send(()).unwrap();
            app.idle_prepare.owner.wait_for_hold_waiter_for_test();
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 1);
            assert!(pack.join("old-pack-sentinel").exists());
            cancel.store(cancelled, Ordering::Release);
            app.idle_prepare.stop();
            release.send(()).unwrap();
            let result = worker.join().unwrap();
            server.join().unwrap();
            exit.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(app.idle_prepare.owner.hold_count_for_test(), 0);
            if cancelled {
                assert_eq!(result.unwrap_err(), AddonKind::Vlm.cancelled());
                assert_eq!(fs::read(root.join("active.json")).unwrap(), old_pointer);
                assert!(pack.join("old-pack-sentinel").exists());
                assert!(
                    !app.idle_prepare
                        .owner
                        .review_pending_for_test(KindSet::one(Kind::Caption))
                );
            } else {
                assert_eq!(result.unwrap(), index.model_id);
                assert!(!pack.join("old-pack-sentinel").exists());
                assert!(
                    fs::read_dir(root.join("packs")).unwrap().any(|entry| entry
                        .unwrap()
                        .path()
                        .join("old-pack-sentinel")
                        .is_file())
                );
                assert!(
                    app.idle_prepare
                        .owner
                        .review_pending_for_test(KindSet::one(Kind::Caption))
                );
            }
        }
    }

    fn assert_transfer_progress(
        index: &ModelIndex,
        progress: &[InstallProgress],
        staged_files: usize,
    ) {
        let mut previous = 0;
        let mut verifying = Vec::new();
        let mut downloading = Vec::new();
        let mut concatenating = Vec::new();
        let mut installing = Vec::new();
        for event in progress {
            let InstallProgress::Transfer {
                stage,
                bytes_done,
                bytes_total,
            } = event
            else {
                panic!("expected transfer progress: {event:?}");
            };
            assert_eq!(*bytes_total, index.total_bytes());
            assert!(
                *bytes_done >= previous,
                "progress went backwards: {event:?}"
            );
            assert!(*bytes_done <= *bytes_total);
            previous = *bytes_done;
            match stage {
                InstallStage::Verifying => verifying.push(*bytes_done),
                InstallStage::Downloading => downloading.push(*bytes_done),
                InstallStage::Concatenating => concatenating.push(*bytes_done),
                InstallStage::Installing => installing.push(*bytes_done),
            }
        }
        let mut done = 0;
        let mut expected_verifying = Vec::new();
        let mut expected_concatenating = Vec::new();
        for (i, file) in index.files.iter().enumerate() {
            expected_verifying.push(done);
            if i < staged_files || file.parts.is_empty() {
                done += file.bytes;
                assert!(downloading.contains(&done));
            } else {
                for part in &file.parts {
                    done += part.bytes;
                    assert!(downloading.contains(&done));
                }
            }
            if i >= staged_files {
                expected_concatenating.push(done);
            }
        }
        assert!(index.files.len() >= 2);
        assert_eq!(verifying, expected_verifying);
        assert_eq!(concatenating, expected_concatenating);
        assert_eq!(installing, [index.total_bytes()]);
        assert_eq!(previous, index.total_bytes());
    }

    fn write_pack(root: &Path) -> ModelIndex {
        let (index, bodies) = fixture();
        let pack = root.join("packs").join(&index.model_id);
        fs::create_dir_all(&pack).unwrap();
        for (file, body) in index.files.iter().zip(bodies) {
            fs::write(pack.join(&file.name), body).unwrap();
        }
        fs::write(pack.join(INDEX_NAME), serde_json::to_vec(&index).unwrap()).unwrap();
        fs::write(pack.join("INSTALL_OK"), b"1").unwrap();
        fs::write(
            root.join("active.json"),
            serde_json::to_vec(&ActivePointer {
                schema: 1,
                model_id: index.model_id.clone(),
            })
            .unwrap(),
        )
        .unwrap();
        index
    }

    fn wait(owner: &mut VlmAddon) -> AddonEvent {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(event) = owner.poll() {
                return event;
            }
            assert!(Instant::now() < until, "VLM worker did not complete");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// The index published as the `vlm-model-v1` release asset must pass the same
    /// validation the installer runs.
    #[test]
    fn published_v1_index_validates() {
        let raw = include_str!("../scripts/vlm-eval/vlm-model-index.v1.json");
        let index: ModelIndex = serde_json::from_str(raw).unwrap();
        index.validate().unwrap();
        assert_eq!(index.model_id, "qwen3.5-4b-miv-q4km-777d8abc7e8f");
        assert_eq!(index.file(FileKind::Model).parts.len(), 2);
    }

    #[test]
    fn index_rejects_unsafe_names_duplicate_roles_and_invalid_hashes() {
        let (index, _) = fixture();
        index.validate().unwrap();
        for bad in [
            "../model.gguf",
            "C:model.gguf",
            "CON.gguf",
            "model.gguf.",
            "model?x.gguf",
            ".hidden",
            "foo..gguf",
        ] {
            let mut changed = index.clone();
            changed.files[0].name = bad.into();
            assert!(changed.validate().is_err(), "{bad}");
        }
        let mut changed = index.clone();
        changed.files[1].name = "MODEL.GGUF".into();
        assert!(changed.validate().is_err());
        let mut changed = index.clone();
        changed.files[1].kind = FileKind::Model;
        assert!(changed.validate().is_err());
        let mut changed = index.clone();
        changed.files[0].sha256 = "x".repeat(64);
        assert!(changed.validate().is_err());
        let mut changed = index;
        changed.schema = 0;
        assert!(changed.validate().is_err());
    }

    #[test]
    fn index_requires_sizes_licenses_and_content_identified_model() {
        let (index, _) = fixture();
        for change in 0..4 {
            let mut changed = index.clone();
            match change {
                0 => changed.files[0].bytes = 0,
                1 => changed.files[0].bytes = MAX_MODEL_BYTES + 1,
                2 => changed.files[0].license = "unknown".into(),
                _ => changed.model_id = "qwen3.5-4b-miv-q4km-000000000000".into(),
            }
            assert!(changed.validate().is_err());
        }
        let mut changed = index;
        changed.files[0].parts = vec![ModelPart {
            name: "part01".into(),
            bytes: 5,
            sha256: digest(b"abcde"),
        }];
        assert!(changed.validate().is_err());
        changed.files[0].parts[0].bytes = 6;
        changed.files[0].parts[0].name = "mmproj.gguf".into();
        assert!(changed.validate().is_err());
    }

    #[test]
    fn link_checks_reject_paths_outside_root_and_non_normal_components() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("data/addons/vlm");
        for path in [
            temp.path().join("outside"),
            root.join("../outside"),
            root.join("packs/../../outside"),
            root.join("packs/./file"),
            root.join("."),
        ] {
            assert!(
                reject_links_for_kind(AddonKind::Vlm, &root, &path).is_err(),
                "{path:?}"
            );
        }
        reject_links_for_kind(AddonKind::Vlm, &root, &root).unwrap();
        reject_links_for_kind(AddonKind::Vlm, &root, &root.join("packs/model")).unwrap();
        // Root spelling must not provide a dot allowance for descendants.
        let dotted_root = temp.path().join("data/./addons/vlm");
        reject_links_for_kind(AddonKind::Vlm, &dotted_root, &root.join("packs/model")).unwrap();
        assert!(
            reject_links_for_kind(AddonKind::Vlm, &dotted_root, &root.join("packs/./model"))
                .is_err()
        );
        reject_links_for_kind(
            AddonKind::Vlm,
            &dotted_root,
            &dotted_root.join("packs/model"),
        )
        .unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn parent_junction_allows_scan_install_and_removal_without_touching_sentinels() {
        let temp = tempfile::tempdir().unwrap();
        let real = temp.path().join("real");
        let outside = temp.path().join("outside");
        fs::create_dir(&real).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(real.join("keep"), b"real").unwrap();
        fs::write(outside.join("keep"), b"outside").unwrap();
        let link = temp.path().join("link");
        let _junction = TestJunction::new(&link, &real);
        let root = link.join("data/addons/vlm");
        let index = write_pack(&root);
        let cancel = AtomicBool::new(false);
        for verification in [PackVerification::FileSizes, PackVerification::Sha256] {
            assert!(
                scan_pack(AddonKind::Vlm, &root, &cancel, verification)
                    .unwrap()
                    .is_some()
            );
        }
        assert!(matches!(
            scan_for_kind(AddonKind::Vlm, &root, &cancel),
            AddonStatus::Valid { .. }
        ));
        remove_for_kind(AddonKind::Vlm, &root).unwrap();
        assert!(!root.exists());
        let (_, bodies) = fixture();
        let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
        responses.extend(bodies.iter().map(|body| ok(body)));
        let (base, _, server) = server(responses);
        install_with_progress_for_kind(AddonKind::Vlm, &root, &base, &cancel, &|_| {}).unwrap();
        server.join().unwrap();
        assert!(matches!(
            scan_for_kind(AddonKind::Vlm, &root, &cancel),
            AddonStatus::Valid { .. }
        ));
        assert!(real.join("data/addons/vlm/active.json").is_file());
        remove_for_kind(AddonKind::Vlm, &root).unwrap();
        assert!(!real.join("data/addons/vlm").exists());
        assert_eq!(fs::read(real.join("keep")).unwrap(), b"real");
        assert_eq!(fs::read(outside.join("keep")).unwrap(), b"outside");
    }

    #[cfg(windows)]
    #[test]
    fn owned_junctions_reject_scan_removal_and_install_and_preserve_targets() {
        for location in ["pack", "downloads", "root"] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("data/addons/vlm");
            let outside = temp.path().join("outside");
            let index = write_pack(&root);
            let link = match location {
                "pack" => root.join("packs").join(&index.model_id),
                "downloads" => root.join("downloads"),
                _ => root.clone(),
            };
            if link.exists() {
                fs::rename(&link, &outside).unwrap();
            } else {
                fs::create_dir(&outside).unwrap();
            }
            fs::write(outside.join("keep"), b"outside").unwrap();
            let _junction = TestJunction::new(&link, &outside);
            let cancel = AtomicBool::new(false);
            assert!(
                scan_pack(AddonKind::Vlm, &root, &cancel, PackVerification::FileSizes).is_err(),
                "{location}"
            );
            assert!(
                scan_pack(AddonKind::Vlm, &root, &cancel, PackVerification::Sha256).is_err(),
                "{location}"
            );
            assert!(matches!(
                scan_for_kind(AddonKind::Vlm, &root, &cancel),
                AddonStatus::Corrupt(_)
            ));
            // Pack replacement is checked at publication; download/root links
            // fail immediately after fetching the index.
            let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
            if location == "pack" {
                let (_, bodies) = fixture();
                responses.extend(bodies.iter().map(|body| ok(body)));
            }
            let (base, _, server) = server(responses);
            assert!(
                install_with_progress_for_kind(AddonKind::Vlm, &root, &base, &cancel, &|_| {})
                    .is_err(),
                "{location}"
            );
            server.join().unwrap();
            assert!(
                remove_for_kind(AddonKind::Vlm, &root).is_err(),
                "{location}"
            );
            assert_eq!(fs::read(outside.join("keep")).unwrap(), b"outside");
            if location == "pack" {
                assert_eq!(fs::read(outside.join("model.gguf")).unwrap(), b"abcdef");
                assert!(outside.join(INDEX_NAME).is_file());
                assert!(outside.join("INSTALL_OK").is_file());
            } else if location == "root" {
                assert!(outside.join("active.json").is_file());
                let pack = outside.join("packs").join(&index.model_id);
                assert_eq!(fs::read(pack.join("model.gguf")).unwrap(), b"abcdef");
                assert!(pack.join(INDEX_NAME).is_file());
                assert!(pack.join("INSTALL_OK").is_file());
            }
        }
    }

    #[test]
    fn missing_corrupt_and_valid_states_are_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(scan(dir.path(), &cancel), AddonStatus::Missing);
        fs::write(dir.path().join("active.json"), b"broken").unwrap();
        assert!(matches!(scan(dir.path(), &cancel), AddonStatus::Corrupt(_)));
        let index = write_pack(dir.path());
        assert!(matches!(
            scan(dir.path(), &cancel),
            AddonStatus::Valid { .. }
        ));
        let pack = dir.path().join("packs").join(&index.model_id);
        fs::write(pack.join("unlisted.gguf"), b"untrusted").unwrap();
        assert!(matches!(
            scan(dir.path(), &cancel),
            AddonStatus::Valid { .. }
        ));
        fs::write(pack.join("model.gguf"), b"xxxxxx").unwrap();
        assert!(matches!(scan(dir.path(), &cancel), AddonStatus::Corrupt(_)));
        fs::remove_file(pack.join("INSTALL_OK")).unwrap();
        assert_eq!(scan(dir.path(), &cancel), AddonStatus::Missing);
    }

    #[test]
    fn unsafe_active_pointer_cannot_escape_pack_directory() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("active.json"),
            br#"{"schema":1,"model_id":"../outside"}"#,
        )
        .unwrap();
        assert!(matches!(
            scan(dir.path(), &AtomicBool::new(false)),
            AddonStatus::Corrupt(_)
        ));
    }

    #[test]
    fn concatenation_checks_part_order_total_size_and_overall_hash() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::write(&a, b"abc").unwrap();
        fs::write(&b, b"def").unwrap();
        let (index, _) = fixture();
        let output = dir.path().join("model");
        let cancel = AtomicBool::new(false);
        concatenate(&[a.clone(), b.clone()], &output, &index.files[0], &cancel).unwrap();
        assert_eq!(fs::read(&output).unwrap(), b"abcdef");
        assert!(concatenate(&[b.clone(), a.clone()], &output, &index.files[0], &cancel).is_err());
        fs::write(&b, b"defextra").unwrap();
        assert!(concatenate(&[a, b], &output, &index.files[0], &cancel).is_err());
        assert!(fs::metadata(output).unwrap().len() <= 6);
    }

    #[test]
    fn split_install_downloads_and_publishes_only_verified_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vlm");
        let (mut index, bodies) = fixture();
        index.files[0].parts = vec![
            ModelPart {
                name: "model.gguf.part01".into(),
                bytes: 3,
                sha256: digest(b"abc"),
            },
            ModelPart {
                name: "model.gguf.part02".into(),
                bytes: 3,
                sha256: digest(b"def"),
            },
        ];
        let mut responses = vec![
            ok(&serde_json::to_vec(&index).unwrap()),
            ok(b"abc"),
            ok(b"def"),
        ];
        responses.extend(bodies[1..].iter().map(|body| ok(body)));
        let (base, requests, join) = server(responses);
        let progress = std::cell::RefCell::new(Vec::new());
        assert_eq!(
            install_with_progress_for_kind(
                AddonKind::Vlm,
                &root,
                &base,
                &AtomicBool::new(false),
                &|event| progress.borrow_mut().push(event),
            )
            .unwrap(),
            index.model_id
        );
        join.join().unwrap();
        assert_transfer_progress(&index, &progress.into_inner(), 0);
        let paths: Vec<_> = requests
            .try_iter()
            .map(|r| r.lines().next().unwrap().to_string())
            .collect();
        assert_eq!(paths.len(), 6);
        assert_eq!(paths[0], "GET /vlm-model-index.json HTTP/1.1");
        assert_eq!(paths[1], "GET /model.gguf.part01 HTTP/1.1");
        assert!(matches!(
            scan(&root, &AtomicBool::new(false)),
            AddonStatus::Valid { .. }
        ));
        assert!(
            !root
                .join("downloads")
                .join(&index.model_id)
                .join("model.gguf.part01.partial")
                .exists()
        );
        assert!(
            root.join("packs")
                .join(&index.model_id)
                .join("INSTALL_OK")
                .exists()
        );
    }

    #[test]
    fn corrupt_part_never_publishes_an_active_model() {
        let dir = tempfile::tempdir().unwrap();
        let (index, _) = fixture();
        let (base, _, join) = server(vec![
            ok(&serde_json::to_vec(&index).unwrap()),
            ok(b"xxxxxx"),
        ]);
        let (tx, _rx) = mpsc::sync_channel(8);
        assert!(install(dir.path(), &base, &AtomicBool::new(false), &tx).is_err());
        join.join().unwrap();
        assert!(!dir.path().join("active.json").exists());
        assert_eq!(
            scan(dir.path(), &AtomicBool::new(false)),
            AddonStatus::Missing
        );
    }

    #[test]
    fn cancellation_after_model_staging_resumes_without_redownloading_model() {
        let dir = tempfile::tempdir().unwrap();
        let (index, bodies) = fixture();
        let cancel = Arc::new(AtomicBool::new(false));
        let server_cancel = cancel.clone();
        let (base, _, join) = crate::vlm_addon_download::tests::server_with_hook(
            vec![
                ok(&serde_json::to_vec(&index).unwrap()),
                ok(&bodies[0]),
                ok(&bodies[1]),
            ],
            move |ordinal| {
                if ordinal == 2 {
                    server_cancel.store(true, Ordering::Relaxed);
                }
            },
        );
        let (tx, _rx) = mpsc::sync_channel(8);
        assert_eq!(
            install(dir.path(), &base, &cancel, &tx).unwrap_err(),
            CANCELLED
        );
        join.join().unwrap();
        let staged = dir
            .path()
            .join("downloads")
            .join(&index.model_id)
            .join("staging")
            .join("model.gguf");
        assert_eq!(fs::read(staged).unwrap(), bodies[0]);
        let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
        responses.extend(bodies[1..].iter().map(|body| ok(body)));
        let (base, requests, join) = server(responses);
        install(dir.path(), &base, &AtomicBool::new(false), &tx).unwrap();
        join.join().unwrap();
        let requests: Vec<_> = requests.try_iter().collect();
        assert_eq!(requests.len(), 4);
        assert!(
            !requests
                .iter()
                .any(|request| request.starts_with("GET /model.gguf "))
        );
        assert!(matches!(
            scan(dir.path(), &AtomicBool::new(false)),
            AddonStatus::Valid { .. }
        ));
    }

    #[test]
    fn resumed_complete_staging_reclaims_its_declared_source_parts() {
        let dir = tempfile::tempdir().unwrap();
        let (mut index, bodies) = fixture();
        index.files[0].parts = vec![
            ModelPart {
                name: "model.part01".into(),
                bytes: 3,
                sha256: digest(b"abc"),
            },
            ModelPart {
                name: "model.part02".into(),
                bytes: 3,
                sha256: digest(b"def"),
            },
        ];
        let downloads = dir.path().join("downloads").join(&index.model_id);
        let staging = downloads.join("staging");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("model.gguf"), &bodies[0]).unwrap();
        fs::write(downloads.join("model.part01.partial"), b"abc").unwrap();
        fs::write(downloads.join("model.part02.partial"), b"def").unwrap();
        let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
        responses.extend(bodies[1..].iter().map(|body| ok(body)));
        let (base, requests, join) = server(responses);
        let progress = std::cell::RefCell::new(Vec::new());
        install_with_progress_for_kind(
            AddonKind::Vlm,
            dir.path(),
            &base,
            &AtomicBool::new(false),
            &|event| progress.borrow_mut().push(event),
        )
        .unwrap();
        join.join().unwrap();
        assert_transfer_progress(&index, &progress.into_inner(), 1);
        assert_eq!(requests.try_iter().count(), 4);
        assert!(!downloads.join("model.part01.partial").exists());
        assert!(!downloads.join("model.part02.partial").exists());
        assert!(matches!(
            scan(dir.path(), &AtomicBool::new(false)),
            AddonStatus::Valid { .. }
        ));
    }

    #[test]
    fn another_model_staging_is_not_reused_for_current_install() {
        let dir = tempfile::tempdir().unwrap();
        let (index, bodies) = fixture();
        let mut other_index = index.clone();
        let mut other_bodies = bodies.clone();
        other_bodies[0] = b"older!".to_vec();
        other_index.files[0].sha256 = digest(&other_bodies[0]);
        other_index.model_id =
            format!("qwen3.5-4b-miv-q4km-{}", &other_index.files[0].sha256[..12]);
        other_index.validate().unwrap();
        assert_ne!(other_index.model_id, index.model_id);
        let other_staging = dir
            .path()
            .join("downloads")
            .join(&other_index.model_id)
            .join("staging");
        fs::create_dir_all(&other_staging).unwrap();
        for (file, body) in other_index.files.iter().zip(&other_bodies) {
            fs::write(other_staging.join(&file.name), body).unwrap();
        }
        // Three outputs have identical hashes across the two models. Ownership
        // still requires fetching their current model's assets, not borrowing
        // another model_id's completed outputs.
        let mut responses = vec![ok(&serde_json::to_vec(&index).unwrap())];
        responses.extend(bodies.iter().map(|body| ok(body)));
        let (base, requests, join) = server(responses);
        let (tx, _rx) = mpsc::sync_channel(8);
        assert_eq!(
            install(dir.path(), &base, &AtomicBool::new(false), &tx).unwrap(),
            index.model_id
        );
        join.join().unwrap();
        let requested: Vec<_> = requests
            .try_iter()
            .map(|request| request.lines().next().unwrap().to_string())
            .collect();
        assert_eq!(
            requested,
            [
                "GET /vlm-model-index.json HTTP/1.1",
                "GET /model.gguf HTTP/1.1",
                "GET /mmproj.gguf HTTP/1.1",
                "GET /LICENSE HTTP/1.1",
                "GET /NOTICE HTTP/1.1",
            ]
        );
        for (file, body) in other_index.files.iter().zip(&other_bodies) {
            assert_eq!(fs::read(other_staging.join(&file.name)).unwrap(), *body);
        }
        match scan(dir.path(), &AtomicBool::new(false)) {
            AddonStatus::Valid { model_id, .. } => assert_eq!(model_id, index.model_id),
            status => panic!("current model was not installed: {status:?}"),
        }
    }

    #[test]
    fn startup_scan_is_lazy_cached_and_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        write_pack(dir.path());
        let mut owner = VlmAddon::new(dir.path().into());
        assert!(!owner.is_scanning());
        owner.request_scan();
        assert!(owner.is_scanning());
        assert!(owner.start_remove().is_err());
        assert!(owner.start_install().is_err());
        assert!(matches!(wait(&mut owner), AddonEvent::StatusChanged));
        assert!(owner.status().is_installed());
        owner.request_scan();
        assert!(!owner.is_scanning());
    }

    #[test]
    fn cancellation_does_not_release_exclusivity_before_completion_is_consumed() {
        let dir = tempfile::tempdir().unwrap();
        let mut owner = VlmAddon::new(dir.path().into());
        let (release_tx, release_rx) = mpsc::channel();
        let running = owner
            .spawn("vlm-test-cancel", move |_, cancel, _| {
                release_rx.recv().unwrap();
                assert!(cancel.load(Ordering::Relaxed));
                (AddonStatus::Missing, AddonEvent::Cancelled)
            })
            .unwrap();
        owner.state = WorkerState::Installing(running);
        owner.cancel();
        assert_eq!(owner.operation(), AddonOperation::Cancelling);
        assert!(owner.start_install().is_err());
        assert!(owner.start_remove().is_err());
        release_tx.send(()).unwrap();
        assert!(owner.start_install().is_err());
        assert!(matches!(wait(&mut owner), AddonEvent::Cancelled));
        assert_eq!(owner.operation(), AddonOperation::None);
    }

    fn install_fixture(kind: AddonKind, root: &Path, index: &ModelIndex, bodies: &[Vec<u8>]) {
        let mut responses = vec![ok(&serde_json::to_vec(index).unwrap())];
        responses.extend(bodies.iter().map(|body| ok(body)));
        let (base, _, server) = server(responses);
        install_with_progress_for_kind(kind, root, &base, &AtomicBool::new(false), &|_| {})
            .unwrap();
        server.join().unwrap();
        assert!(matches!(
            scan_for_kind(kind, root, &AtomicBool::new(false)),
            AddonStatus::Valid { .. }
        ));
    }

    #[test]
    fn removal_and_reinstall_retain_unknown_files_for_shared_addons() {
        for (kind, (index, bodies)) in [
            (AddonKind::Vlm, fixture()),
            (AddonKind::Depth, crate::depth_addon::tests::fixture()),
            (AddonKind::Asr, crate::asr_addon::tests::fixture()),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().join("addon");
            install_fixture(kind, &root, &index, &bodies);
            let pack = root.join("packs").join(&index.model_id);
            let downloads = root.join("downloads").join(&index.model_id);
            fs::create_dir_all(&downloads).unwrap();
            let partial = downloads.join(format!("{}.partial", index.files[0].name));
            fs::write(&partial, b"owned").unwrap();
            fs::write(root.join("downloads/partial"), b"user").unwrap();
            for dir in [
                &root,
                &root.join("packs"),
                &pack,
                &root.join("downloads"),
                &downloads,
            ] {
                fs::write(dir.join("memo.txt"), b"user").unwrap();
            }
            let old = root.join("packs/previous-version");
            let retired = root.join("packs/previous-version.old-20261231T000000Z");
            let mut old_index = index.clone();
            old_index.model_id = "previous-version".into();
            for dir in [&old, &retired] {
                fs::create_dir(dir).unwrap();
                fs::write(
                    dir.join(kind.index_name()),
                    serde_json::to_vec(&old_index).unwrap(),
                )
                .unwrap();
                fs::write(dir.join(&old_index.files[0].name), b"old").unwrap();
                fs::write(dir.join("INSTALL_OK"), b"1").unwrap();
            }
            remove_for_kind(kind, &root).unwrap();
            assert_eq!(
                scan_for_kind(kind, &root, &AtomicBool::new(false)),
                AddonStatus::Missing
            );
            for dir in [
                &root,
                &root.join("packs"),
                &pack,
                &root.join("downloads"),
                &downloads,
            ] {
                assert_eq!(fs::read(dir.join("memo.txt")).unwrap(), b"user");
            }
            assert!(!partial.exists());
            assert_eq!(fs::read(root.join("downloads/partial")).unwrap(), b"user");
            assert!(!pack.join(kind.index_name()).exists());
            assert!(!pack.join(&index.files[0].name).exists());
            assert!(!old.exists());
            assert!(!retired.exists());
            fs::write(pack.join(&index.files[0].name), b"user same name").unwrap();
            let unknown_pack = root.join("packs/unlisted");
            fs::create_dir(&unknown_pack).unwrap();
            install_fixture(kind, &root, &index, &bodies);
            let backup = fs::read_dir(root.join("packs"))
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .find(|path| path.join("memo.txt").is_file())
                .unwrap();
            assert!(
                backup
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .contains(".old-")
            );
            assert_eq!(
                fs::read(backup.join(&index.files[0].name)).unwrap(),
                b"user same name"
            );
            install_fixture(kind, &root, &index, &bodies);
            let retired: Vec<_> = fs::read_dir(root.join("packs"))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| {
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .contains(".old-")
                })
                .collect();
            assert_eq!(retired, vec![backup.clone()]);
            remove_for_kind(kind, &root).unwrap();
            assert_eq!(fs::read(backup.join("memo.txt")).unwrap(), b"user");
            assert!(unknown_pack.is_dir());
            let clean_root = temp.path().join("clean");
            install_fixture(kind, &clean_root, &index, &bodies);
            remove_for_kind(kind, &clean_root).unwrap();
            assert!(!clean_root.exists());
        }
    }

    #[test]
    fn tagger_removal_preserves_unknown_files_at_every_level() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("tagger");
        let kind = AddonKind::Tagger;
        let (mut index, _) = fixture();
        index.model_id = crate::tagger_addon::MODEL_ID.into();
        index.files[0].name = crate::tagger_addon::MODEL_FILENAME.into();
        index.files[1].name = crate::tagger_addon::METADATA_FILENAME.into();
        let pack = root.join("packs").join(&index.model_id);
        let downloads = root.join("downloads").join(&index.model_id);
        fs::create_dir_all(&pack).unwrap();
        fs::create_dir_all(downloads.join("staging")).unwrap();
        for file in &index.files {
            fs::write(pack.join(&file.name), b"owned").unwrap();
        }
        fs::write(
            pack.join(kind.index_name()),
            serde_json::to_vec(&index).unwrap(),
        )
        .unwrap();
        fs::write(pack.join("INSTALL_OK"), b"1").unwrap();
        fs::write(root.join("active.json"), b"owned").unwrap();
        fs::write(
            downloads.join(format!("{}.partial", index.files[0].name)),
            b"owned",
        )
        .unwrap();
        fs::write(downloads.join("staging/remnant"), b"owned").unwrap();
        for dir in [
            &root,
            &root.join("packs"),
            &pack,
            &root.join("downloads"),
            &downloads,
        ] {
            fs::write(dir.join("memo.txt"), b"user").unwrap();
        }
        remove_for_kind(kind, &root).unwrap();
        assert_eq!(
            scan_for_kind(kind, &root, &AtomicBool::new(false)),
            AddonStatus::Missing
        );
        for dir in [
            &root,
            &root.join("packs"),
            &pack,
            &root.join("downloads"),
            &downloads,
        ] {
            assert_eq!(fs::read(dir.join("memo.txt")).unwrap(), b"user");
        }
        assert_eq!(fs::read_dir(&pack).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&downloads).unwrap().count(), 1);
    }

    #[test]
    fn tagger_and_invalid_old_indexes_remove_only_owned_names() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("tagger");
        let kind = AddonKind::Tagger;
        for (version, invalid) in [
            ("old-valid", 0),
            ("broken", 1),
            ("mismatched", 2),
            ("unsafe", 3),
        ] {
            let pack = root.join("packs").join(version);
            fs::create_dir_all(&pack).unwrap();
            let (mut index, _) = fixture();
            index.model_id = version.into();
            index.files.truncate(1);
            index.files[0].name = crate::tagger_addon::MODEL_FILENAME.into();
            fs::write(pack.join(&index.files[0].name), b"owned if listed").unwrap();
            fs::write(pack.join("INSTALL_OK"), b"1").unwrap();
            fs::write(pack.join("memo.txt"), b"user").unwrap();
            if invalid == 2 {
                index.model_id = "different".into();
            }
            if invalid == 3 {
                let mut unsafe_file = index.files[0].clone();
                unsafe_file.name = "../outside".into();
                index.files.push(unsafe_file);
            }
            let bytes = if invalid == 1 {
                b"broken".to_vec()
            } else {
                serde_json::to_vec(&index).unwrap()
            };
            fs::write(pack.join(kind.index_name()), bytes).unwrap();
        }
        fs::write(root.join("active.json"), b"owned").unwrap();
        remove_for_kind(kind, &root).unwrap();
        assert_eq!(
            scan_for_kind(kind, &root, &AtomicBool::new(false)),
            AddonStatus::Missing
        );
        for version in ["old-valid", "broken", "mismatched", "unsafe"] {
            let pack = root.join("packs").join(version);
            assert_eq!(pack.join("INSTALL_OK").exists(), version == "mismatched");
            assert_eq!(
                pack.join(kind.index_name()).exists(),
                version == "mismatched"
            );
            assert_eq!(fs::read(pack.join("memo.txt")).unwrap(), b"user");
            assert_eq!(
                pack.join(crate::tagger_addon::MODEL_FILENAME).exists(),
                version != "old-valid"
            );
        }
    }

    #[test]
    fn removal_finishes_before_reinstall_is_accepted_and_preserves_captions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("addons").join("vlm");
        write_pack(&root);
        let captions = dir.path().join("ai_caption.db");
        fs::write(&captions, b"user captions").unwrap();
        let mut owner = VlmAddon::new(root.clone());
        owner.start_remove().unwrap();
        assert_eq!(owner.operation(), AddonOperation::Removing);
        assert!(owner.start_install().is_err());
        assert!(owner.start_remove().is_err());
        assert!(matches!(wait(&mut owner), AddonEvent::Removed));
        assert_eq!(owner.status(), &AddonStatus::Missing);
        assert!(!root.exists());
        assert_eq!(fs::read(captions).unwrap(), b"user captions");
        // A second no-op removal proves mutation admission reopened without HTTP.
        owner.start_remove().unwrap();
        assert!(matches!(wait(&mut owner), AddonEvent::Removed));
    }
}
