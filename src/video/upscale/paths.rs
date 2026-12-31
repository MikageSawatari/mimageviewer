use std::path::{Path, PathBuf};

pub const WORK_DIR_SUFFIX: &str = "miv.work";
pub const MANIFEST_FILE_NAME: &str = "job.miv-upscale.json";
pub const SEGMENTS_DIR_NAME: &str = "segments";

/// Filename ownership only; content identity is validated separately at run time.
/// All callers must run on a worker because this reads the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkDirOwnership {
    NoData,
    Own,
    Other(String),
    Unreadable,
}

pub fn work_dir_ownership(work_dir: &Path, source_path: &Path) -> WorkDirOwnership {
    match super::manifest::JobManifest::load(&work_dir.join(MANIFEST_FILE_NAME)) {
        Ok(manifest) => {
            let name = source_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            if manifest.source.file_name.to_lowercase() == name.to_lowercase() {
                WorkDirOwnership::Own
            } else {
                WorkDirOwnership::Other(manifest.source.file_name)
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => WorkDirOwnership::NoData,
        Err(_) => WorkDirOwnership::Unreadable,
    }
}

pub fn other_work_dir_message(file_name: &str) -> String {
    format!(
        "同じ名前の別の動画「{file_name}」の途中データがあるため開始できません。そちらを完了するか、そちらで「この動画のアップスケールを削除」を行ってから再試行してください"
    )
}

pub fn check_work_dir_owner_for_start(source_path: &Path) -> Result<(), String> {
    if let WorkDirOwnership::Other(name) =
        work_dir_ownership(&work_dir_for(source_path), source_path)
    {
        return Err(other_work_dir_message(&name));
    }
    Ok(())
}

/// Shared by completion, cancellation and explicit artifact deletion.
/// Returns the observed owner so UI callers can distinguish retained data.
pub fn cleanup_owned_work_dir(
    work_dir: &Path,
    source_path: &Path,
) -> Result<WorkDirOwnership, String> {
    let owner = work_dir_ownership(work_dir, source_path);
    match &owner {
        WorkDirOwnership::NoData | WorkDirOwnership::Own => {
            let mut files: Vec<_> = listed_segment_files(work_dir)?
                .into_iter()
                .map(|name| Path::new(SEGMENTS_DIR_NAME).join(name))
                .collect();
            files.extend([
                "final.mkv.part".into(),
                format!("{MANIFEST_FILE_NAME}.tmp").into(),
                MANIFEST_FILE_NAME.into(),
            ]);
            crate::owned_files::remove_listed(
                "VideoUpscale",
                work_dir,
                &files,
                &[SEGMENTS_DIR_NAME.into()],
            )?;
            crate::owned_files::remove_empty_root("VideoUpscale", work_dir);
        }
        WorkDirOwnership::Other(_) | WorkDirOwnership::Unreadable => {
            crate::logger::log(format!(
                "[VideoUpscale] work directory retained: {} owner={owner:?}",
                work_dir.display()
            ));
        }
    }
    Ok(owner)
}

pub fn work_dir_for(source_path: &Path) -> PathBuf {
    source_path.with_file_name(format!("{}.{}", source_stem(source_path), WORK_DIR_SUFFIX))
}

pub fn manifest_path_for(source_path: &Path) -> PathBuf {
    work_dir_for(source_path).join(MANIFEST_FILE_NAME)
}

pub fn segments_dir_for(work_dir: &Path) -> PathBuf {
    work_dir.join(SEGMENTS_DIR_NAME)
}

fn owned_segment_name(name: &str) -> bool {
    let Some((index, suffix)) = name.split_once(".mkv") else {
        return false;
    };
    if index.len() < 6 || !index.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    suffix.is_empty()
        || suffix == ".part"
        || suffix.strip_prefix(".part.").is_some_and(|tail| {
            let parts: Vec<_> = tail.split('-').collect();
            parts.len() == 3
                && parts
                    .iter()
                    .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        })
}

pub(super) fn listed_segment_files(work_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let dir = segments_dir_for(work_dir);
    crate::addon::reject_pack_links("VideoUpscale", work_dir, &dir)
        .map_err(crate::addon::PackScanError::message)?;
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut files = Vec::new();
    for entry in entries {
        let name = entry.map_err(|e| e.to_string())?.file_name();
        if name.to_str().is_some_and(owned_segment_name) {
            files.push(PathBuf::from(name));
        }
    }
    Ok(files)
}

pub fn segment_file_name(index: u32) -> String {
    format!("{index:06}.mkv")
}

pub fn segment_part_file_name(index: u32) -> String {
    format!("{}.part", segment_file_name(index))
}

pub fn segment_path(work_dir: &Path, index: u32) -> PathBuf {
    segments_dir_for(work_dir).join(segment_file_name(index))
}

pub fn segment_part_path(work_dir: &Path, index: u32) -> PathBuf {
    segments_dir_for(work_dir).join(segment_part_file_name(index))
}

pub fn final_output_path_for(source_path: &Path) -> PathBuf {
    source_path.with_file_name(format!("{}.miv.mkv", source_stem(source_path)))
}

pub fn final_part_path_for(source_path: &Path) -> PathBuf {
    source_path.with_file_name(format!("{}.miv.mkv.part", source_stem(source_path)))
}

pub fn final_sidecar_path_for(source_path: &Path) -> PathBuf {
    source_path.with_file_name(format!("{}.miv.json", source_stem(source_path)))
}

pub fn internal_final_part_path(work_dir: &Path) -> PathBuf {
    work_dir.join("final.mkv.part")
}

pub fn is_path_inside(parent: &Path, child: &Path) -> bool {
    if let (Ok(parent), Ok(child)) = (parent.canonicalize(), child.canonicalize()) {
        return child.starts_with(parent);
    }

    if has_parent_dir(parent) || has_parent_dir(child) {
        return false;
    }

    let parent_components = normalized_components(parent);
    let child_components = normalized_components(child);
    child_components.len() >= parent_components.len()
        && parent_components
            .iter()
            .zip(child_components.iter())
            .all(|(parent, child)| path_component_eq(parent, child))
}

pub fn has_work_dir_suffix(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".miv.work"))
}

pub fn is_work_dir_name(path: &Path) -> bool {
    has_work_dir_suffix(path)
}

fn source_stem(source_path: &Path) -> String {
    source_path
        .file_stem()
        .or_else(|| source_path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".to_owned())
}

fn has_parent_dir(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
}

fn normalized_components(path: &Path) -> Vec<String> {
    path.components()
        .filter(|component| !matches!(component, std::path::Component::CurDir))
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect()
}

#[cfg(windows)]
fn path_component_eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

#[cfg(not(windows))]
fn path_component_eq(a: &str, b: &str) -> bool {
    a == b
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn write_owned_work_dir(source: &Path) -> PathBuf {
        use super::super::manifest::*;
        let work = work_dir_for(source);
        std::fs::create_dir_all(segments_dir_for(&work)).unwrap();
        let mut manifest = JobManifest::new(
            uuid::Uuid::new_v4(),
            ManifestSource {
                file_name: source.file_name().unwrap().to_string_lossy().into_owned(),
                size: 1,
                mtime_unix_ms: 0,
                head_tail_sha256: "test".into(),
                time_base: TimeBase::new(1, 30),
            },
            ManifestOutput {
                final_path: final_output_path_for(source),
                sidecar_path: final_sidecar_path_for(source),
                width: 640,
                height: 480,
            },
            ManifestOptions {
                scale: 2,
                model: "test".into(),
                quality_level: 3,
                container: "mkv".into(),
                video_codec: "av1".into(),
                encoder: "libsvtav1".into(),
            },
            30,
        );
        manifest
            .save_atomic(&work.join(MANIFEST_FILE_NAME))
            .unwrap();
        std::fs::write(segment_path(&work, 0), b"owned segment").unwrap();
        work
    }

    #[test]
    fn work_dir_owner_four_states_case_insensitive_and_dotted_names() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("Movie.part.MP4");
        let work = work_dir_for(&source);
        assert_eq!(work.file_name().unwrap(), "Movie.part.miv.work");
        assert_eq!(work_dir_ownership(&work, &source), WorkDirOwnership::NoData);
        std::fs::create_dir(&work).unwrap();
        assert_eq!(work_dir_ownership(&work, &source), WorkDirOwnership::NoData);
        write_owned_work_dir(&source);
        assert_eq!(
            work_dir_ownership(&work, &dir.path().join("movie.part.mp4")),
            WorkDirOwnership::Own
        );
        assert_eq!(
            work_dir_ownership(&work, &source.with_extension("mkv")),
            WorkDirOwnership::Other("Movie.part.MP4".into())
        );
        std::fs::write(work.join(MANIFEST_FILE_NAME), b"broken").unwrap();
        assert_eq!(
            work_dir_ownership(&work, &source),
            WorkDirOwnership::Unreadable
        );
    }

    #[test]
    fn owned_cleanup_preserves_other_and_unreadable_but_removes_own_and_unclaimed() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("movie.mp4");
        let work = write_owned_work_dir(&source);
        let manifest = std::fs::read(work.join(MANIFEST_FILE_NAME)).unwrap();
        assert!(matches!(
            cleanup_owned_work_dir(&work, &source.with_extension("mkv")).unwrap(),
            WorkDirOwnership::Other(_)
        ));
        assert_eq!(
            std::fs::read(work.join(MANIFEST_FILE_NAME)).unwrap(),
            manifest
        );
        assert!(segment_path(&work, 0).exists());
        std::fs::write(work.join(MANIFEST_FILE_NAME), b"broken").unwrap();
        assert_eq!(
            cleanup_owned_work_dir(&work, &source).unwrap(),
            WorkDirOwnership::Unreadable
        );
        assert!(segment_path(&work, 0).exists());
        std::fs::write(work.join(MANIFEST_FILE_NAME), manifest).unwrap();
        assert_eq!(
            cleanup_owned_work_dir(&work, &source).unwrap(),
            WorkDirOwnership::Own
        );
        assert!(!work.exists());
        std::fs::create_dir(&work).unwrap();
        assert_eq!(
            cleanup_owned_work_dir(&work, &source).unwrap(),
            WorkDirOwnership::NoData
        );
        assert!(!work.exists());
    }

    #[test]
    fn work_cleanup_removes_owned_names_and_preserves_unknown_files() {
        for has_manifest in [true, false] {
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("movie.mp4");
            let work = write_owned_work_dir(&source);
            if !has_manifest {
                std::fs::remove_file(work.join(MANIFEST_FILE_NAME)).unwrap();
            }
            let segments = segments_dir_for(&work);
            for name in ["000007.mkv.part.12345-2-7", "000007.mkv.part", "000007.mkv"] {
                std::fs::write(segments.join(name), b"owned").unwrap();
            }
            std::fs::write(segments.join("memo.txt"), b"user").unwrap();
            std::fs::write(work.join("memo.txt"), b"user").unwrap();
            std::fs::write(work.join("final.mkv.part"), b"owned").unwrap();
            std::fs::write(work.join(format!("{MANIFEST_FILE_NAME}.tmp")), b"owned").unwrap();
            assert_eq!(
                cleanup_owned_work_dir(&work, &source).unwrap(),
                if has_manifest {
                    WorkDirOwnership::Own
                } else {
                    WorkDirOwnership::NoData
                }
            );
            assert_eq!(std::fs::read_dir(&segments).unwrap().count(), 1);
            assert_eq!(std::fs::read_dir(&work).unwrap().count(), 2);
            assert!(work.join("memo.txt").is_file());
            assert!(segments.join("memo.txt").is_file());
        }
    }

    #[test]
    fn derives_expected_work_and_output_paths() {
        let source = Path::new(r"C:\videos\movie.mp4");

        assert_eq!(
            work_dir_for(source),
            PathBuf::from(r"C:\videos\movie.miv.work")
        );
        assert_eq!(
            manifest_path_for(source),
            PathBuf::from(r"C:\videos\movie.miv.work\job.miv-upscale.json")
        );
        assert_eq!(
            final_output_path_for(source),
            PathBuf::from(r"C:\videos\movie.miv.mkv")
        );
        assert_eq!(
            final_part_path_for(source),
            PathBuf::from(r"C:\videos\movie.miv.mkv.part")
        );
        assert_eq!(
            final_sidecar_path_for(source),
            PathBuf::from(r"C:\videos\movie.miv.json")
        );
    }

    #[test]
    fn segment_paths_are_zero_padded() {
        let work = Path::new(r"C:\videos\movie.miv.work");

        assert_eq!(segment_file_name(7), "000007.mkv");
        assert_eq!(segment_part_file_name(7), "000007.mkv.part");
        assert_eq!(
            segment_part_path(work, 7),
            PathBuf::from(r"C:\videos\movie.miv.work\segments\000007.mkv.part")
        );
    }

    #[test]
    fn detects_work_dir_names() {
        assert!(has_work_dir_suffix(Path::new("movie.miv.work")));
        assert!(is_work_dir_name(Path::new("movie.miv.work")));
        assert!(!is_work_dir_name(Path::new("movie.miv.mkv")));
    }

    #[test]
    fn containment_uses_canonical_paths() {
        let dir = tempfile::tempdir().unwrap();
        let child_dir = dir.path().join("child");
        std::fs::create_dir(&child_dir).unwrap();
        let file = child_dir.join("a.txt");
        std::fs::write(&file, b"x").unwrap();

        assert!(is_path_inside(dir.path(), &file));
    }

    #[test]
    fn containment_allows_missing_child_during_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join("child").join("missing.part");

        assert!(is_path_inside(dir.path(), &child));
    }

    #[test]
    fn containment_rejects_parent_dir_escape() {
        let dir = tempfile::tempdir().unwrap();
        let child = dir.path().join("..").join("outside");

        assert!(!is_path_inside(dir.path(), &child));
    }
}
