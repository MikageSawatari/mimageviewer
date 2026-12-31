use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::addon::{PackScanError, reject_pack_links};

fn log_label(label: &str) -> &'static str {
    match label {
        "browser registration" => "browser_registration",
        "editing pack" => "editing_pack",
        "metadata export" => "metadata_export",
        "user upscale model" => "user_upscale_model",
        "MangaJaNai TensorRT" => "MangaJaNai_TensorRT",
        "Sana Colorize" => "Sana_Colorize",
        "Light V6 Colorize" => "Light_V6_Colorize",
        "HQ models" => "HQ_models",
        "VLM" => "VLM",
        "Depth" => "Depth",
        "ASR" => "ASR",
        "MangaJaNai" => "MangaJaNai",
        "Tagger" => "Tagger",
        "TensorRT" => "TensorRT",
        "VideoUpscale" => "VideoUpscale",
        _ => "owned_files",
    }
}

pub(crate) fn is_safe_relative(relative: &Path) -> bool {
    !(relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        || relative
            .as_os_str()
            .as_encoded_bytes()
            .split(|byte| *byte == b'/' || *byte == b'\\')
            .any(|part| {
                part.is_empty()
                    || part.ends_with(b".")
                    || part.ends_with(b" ")
                    || part.contains(&b':')
            }))
}

fn check_relative(label: &str, root: &Path, relative: &Path) -> Result<(), String> {
    if !is_safe_relative(relative) {
        return Err(format!(
            "{label} path has invalid components: {}",
            relative.display()
        ));
    }
    reject_pack_links(label, root, &root.join(relative)).map_err(PackScanError::message)
}

/// A manifest identifies either its original directory or an mIV retirement name.
pub(crate) fn matches_pack_version(pack: &Path, version: &str) -> bool {
    let Some(name) = pack.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name == version
        || !version.is_empty()
            && name
                .strip_prefix(version)
                .and_then(|suffix| suffix.strip_prefix(".old-"))
                .is_some_and(|timestamp| {
                    let bytes = timestamp.as_bytes();
                    bytes.len() == 16
                        && bytes[8] == b'T'
                        && bytes[15] == b'Z'
                        && bytes[..8]
                            .iter()
                            .chain(&bytes[9..15])
                            .all(u8::is_ascii_digit)
                })
}

/// Remove only listed files, then their parents and explicit directories, deepest first.
pub(crate) fn remove_listed(
    label: &str,
    root: &Path,
    files: &[PathBuf],
    dirs: &[PathBuf],
) -> Result<(), String> {
    reject_pack_links(label, root, root).map_err(PackScanError::message)?;
    let mut parents = Vec::new();
    for path in files.iter().chain(dirs) {
        check_relative(label, root, path)?;
        parents.extend(
            path.ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf),
        );
    }
    parents.extend_from_slice(dirs);
    parents.sort_by(|a, b| {
        b.components()
            .count()
            .cmp(&a.components().count())
            .then_with(|| a.cmp(b))
    });
    parents.dedup();

    for relative in files {
        let path = root.join(relative);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {
                crate::log!(
                    "[{}] Keeping directory {}",
                    log_label(label),
                    path.display()
                );
                parents.retain(|parent| parent != relative);
                continue;
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("Check {label} file {}: {e}", path.display())),
        }
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Remove {label} file {}: {e}", path.display())),
        }
    }
    for relative in parents {
        remove_empty_root(label, &root.join(relative));
    }
    Ok(())
}

/// Remove the root only if it is an empty, ordinary directory.
pub(crate) fn remove_empty_root(label: &str, root: &Path) {
    if let Err(error) = reject_pack_links(label, root, root) {
        crate::log!(
            "[{} addon] Keeping root {} after removal: stage=check_links kind={}",
            log_label(label),
            root.display(),
            match error {
                PackScanError::Invalid(_) => "invalid",
                PackScanError::Unreadable(_) => "unreadable",
            }
        );
        return;
    }
    if let Err(error) = fs::remove_dir(root) {
        if error.kind() != std::io::ErrorKind::NotFound {
            crate::log!(
                "[{} addon] Keeping root {} after removal: stage=remove_dir kind={:?} os={:?}",
                log_label(label),
                root.display(),
                error.kind(),
                error.raw_os_error()
            );
        }
    }
}

/// Retire the destination, publish staging, and restore the old directory if publishing fails.
pub(crate) fn replace_dir(
    label: &str,
    staging: &Path,
    destination: &Path,
) -> Result<Option<PathBuf>, String> {
    let parent = destination
        .parent()
        .ok_or_else(|| format!("{label} destination has no parent"))?;
    let name = destination
        .file_name()
        .ok_or_else(|| format!("{label} destination has no name"))?
        .to_string_lossy();
    fs::create_dir_all(parent).map_err(|e| format!("Create {label} packs root: {e}"))?;
    reject_pack_links(label, destination, destination).map_err(PackScanError::message)?;
    let backup = if destination
        .try_exists()
        .map_err(|e| format!("Check {label} destination: {e}"))?
    {
        // Two repairs in the same second may leave the first backup behind.
        // Choose a free timestamp without replacing a previous backup.
        let mut secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let backup = loop {
            let (y, mo, d, h, mi, s) = unix_to_ymdhms(secs);
            let candidate = destination.with_file_name(format!(
                "{name}.old-{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z"
            ));
            match fs::symlink_metadata(&candidate) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break candidate,
                Err(e) => return Err(format!("Check {label} backup: {e}")),
                Ok(_) => secs += 1,
            }
        };
        fs::rename(destination, &backup)
            .map_err(|e| format!("Backup old {label} pack dir: {e}"))?;
        Some(backup)
    } else {
        None
    };
    if let Err(e) = fs::rename(staging, destination) {
        if let Some(backup) = &backup {
            let _ = fs::rename(backup, destination);
        }
        return Err(format!("Install {label} (rename staging): {e}"));
    }
    Ok(backup)
}

pub(crate) fn unix_to_ymdhms(mut secs: u64) -> (u32, u32, u32, u32, u32, u32) {
    let sec = (secs % 60) as u32;
    secs /= 60;
    let min = (secs % 60) as u32;
    secs /= 60;
    let hour = (secs % 24) as u32;
    secs /= 24;
    let mut days = secs;
    let mut year: u32 = 1970;
    loop {
        let dy: u64 = if is_leap(year) { 366 } else { 365 };
        if days < dy {
            break;
        }
        days -= dy;
        year += 1;
    }
    let leap = is_leap(year);
    let mdays: [u32; 12] = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month: u32 = 1;
    let mut day = days as u32 + 1;
    for &dm in &mdays {
        if day <= dm {
            break;
        }
        day -= dm;
        month += 1;
    }
    (year, month, day, hour, min, sec)
}

fn is_leap(y: u32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_log_keeps_fixed_label_and_os_error() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("日本語 空白🙂\u{202e}2024.jpg cafe");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("keep"), b"fixture").unwrap();
        let error = fs::remove_dir(&root).unwrap_err();
        let (_, lines) =
            crate::logger::capture_for_test(|| remove_empty_root("editing pack", &root));
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("[editing_pack addon] Keeping root <p "));
        assert!(lines[0].contains(&format!(
            "stage=remove_dir kind={:?} os={:?}",
            error.kind(),
            error.raw_os_error()
        )));
        let plain = crate::log_privacy_tests::without_text_numbers(&lines[0]);
        for marker in ["日本語", "空白", "🙂", "cafe", "2024.jpg", "\u{202e}"] {
            assert!(!plain.contains(marker));
        }
        assert!(root.join("keep").is_file());
    }

    #[test]
    fn listed_removal_retains_unknown_files_and_directories() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("a/b/c")).unwrap();
        fs::write(root.join("a/b/c/known"), b"owned").unwrap();
        fs::write(root.join("a/memo"), b"user").unwrap();
        fs::create_dir_all(root.join("same-name")).unwrap();
        fs::create_dir_all(root.join("empty/sub")).unwrap();
        remove_listed(
            "test",
            root,
            &["a/b/c/known".into(), "same-name".into()],
            &["empty/sub".into()],
        )
        .unwrap();
        assert!(!root.join("a/b").exists());
        assert!(!root.join("empty").exists());
        assert!(root.join("same-name").is_dir());
        assert!(root.join("a/memo").is_file());
        assert!(root.is_dir());
    }

    #[test]
    fn unsafe_relative_paths_fail_before_removal() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("known"), b"owned").unwrap();
        fs::write(temp.path().join("outside"), b"user").unwrap();
        for invalid in ["../outside", "./known", "known/.", "C:/outside", "/outside"] {
            assert!(remove_listed("test", &root, &["known".into(), invalid.into()], &[]).is_err());
            assert!(root.join("known").is_file());
            assert!(temp.path().join("outside").is_file());
        }
    }

    #[cfg(windows)]
    #[test]
    fn links_below_or_at_root_are_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let outside = temp.path().join("outside");
        let root = temp.path().join("root");
        fs::create_dir(&outside).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(outside.join("known"), b"user").unwrap();
        let link = root.join("link");
        let _junction = crate::addon::TestJunction::new(&link, &outside);
        assert!(remove_listed("test", &root, &["link/known".into()], &[]).is_err());
        assert!(remove_listed("test", &link, &["known".into()], &[]).is_err());
        remove_empty_root("test", &link);
        use std::os::windows::fs::MetadataExt;
        assert_ne!(
            fs::symlink_metadata(&link).unwrap().file_attributes() & 0x400,
            0
        );
        assert!(outside.join("known").is_file());
    }

    #[test]
    fn replace_dir_publishes_and_restores_on_failure() {
        let temp = tempfile::tempdir().unwrap();
        let staging = temp.path().join("staging");
        let destination = temp.path().join("pack");
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("new"), b"new").unwrap();
        assert!(
            replace_dir("test", &staging, &destination)
                .unwrap()
                .is_none()
        );
        assert!(destination.join("new").is_file());
        fs::create_dir(&staging).unwrap();
        fs::write(staging.join("latest"), b"latest").unwrap();
        let backup = replace_dir("test", &staging, &destination)
            .unwrap()
            .unwrap();
        assert!(backup.join("new").is_file());
        assert!(destination.join("latest").is_file());
        assert!(replace_dir("test", &staging, &destination).is_err());
        assert!(destination.join("latest").is_file());
        assert!(backup.join("new").is_file());
    }
}
