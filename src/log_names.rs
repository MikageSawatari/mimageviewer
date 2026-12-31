use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_OPEN_REPARSE_POINT, GetFileInformationByHandle,
};

static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn directory() -> Option<&'static Path> {
    DIRECTORY.get().map(PathBuf::as_path)
}

pub(crate) fn activate(directory: PathBuf) {
    DIRECTORY
        .set(directory)
        .expect("names directory chosen once");
}

#[doc(hidden)]
pub fn scope() -> Option<mimageviewer_safe_log::test_names::Scope> {
    directory().map(|_| mimageviewer_safe_log::test_names::scope())
}

fn requested_data(args: &[String]) -> Result<Option<PathBuf>, String> {
    if !args
        .iter()
        .skip(1)
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--log-names")
    {
        return Ok(None);
    }
    if args.iter().any(|arg| arg == "--perf-log-path")
        || args
            .windows(2)
            .any(|pair| pair[0] == "--perf-log" && !pair[1].starts_with("--"))
    {
        return Err("a separate performance log path is forbidden".into());
    }
    let mut data = args
        .iter()
        .enumerate()
        .filter(|(_, arg)| *arg == "--data-dir");
    let (index, _) = data.next().ok_or("--data-dir is required")?;
    if args[..index].iter().any(|arg| arg == "--") {
        return Err("--data-dir must precede --".into());
    }
    if data.next().is_some() {
        return Err("duplicate --data-dir".into());
    }
    let value = args
        .get(index + 1)
        .filter(|value| !value.is_empty() && !value.starts_with("--"))
        .ok_or("missing --data-dir value")?;
    // Reject a names switch consumed as the value of a different option.
    if args
        .windows(2)
        .any(|pair| pair[1] == "--log-names" && crate::cli_flag_takes_value(&pair[0]))
    {
        return Err("--log-names cannot be an option value".into());
    }
    let path = PathBuf::from(value);
    if path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err("parent components are forbidden".into());
    }
    std::path::absolute(path)
        .map(Some)
        .map_err(|error| error.to_string())
}

fn plain_directories(path: &Path) -> Result<(), String> {
    let ancestors: Vec<_> = path.ancestors().collect();
    for ancestor in ancestors.into_iter().rev() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) if metadata.file_attributes() & 0x400 != 0 || !metadata.is_dir() => {
                return Err("log directory or ancestor is a link or non-directory".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(())
}

fn plain_log_files(directory: &Path) -> Result<(), String> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    for entry in entries {
        let path = entry.map_err(|error| error.to_string())?.path();
        let metadata = std::fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
        if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
            return Err("log file is a link or non-file".into());
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
            .map_err(|error| error.to_string())?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
            .map_err(|error| error.to_string())?;
        if info.nNumberOfLinks != 1 || info.dwFileAttributes & 0x400 != 0 {
            return Err("log file is linked".into());
        }
    }
    Ok(())
}

pub(crate) fn validate_directory(
    data: &Path,
    exe: &Path,
    forbidden: &[PathBuf],
) -> Result<PathBuf, String> {
    let directory = data.join("logs").join("names");
    plain_directories(&directory)?;
    // The default portable profile is permitted only with the existing smoke marker.
    if let Err(error) = crate::dev_tool_paths::isolated_data_dir(data, forbidden) {
        crate::test_script::release_checks::validate_log_names_data(exe, data)
            .map_err(|_| error)?;
        crate::dev_tool_paths::isolated_data_dir(data, &forbidden[..forbidden.len().min(1)])?;
    }
    plain_log_files(&directory)?;
    Ok(directory)
}

pub(crate) fn validate_startup() -> Result<Option<PathBuf>, String> {
    let args: Vec<_> = std::env::args().collect();
    let Some(data) = requested_data(&args)? else {
        return Ok(None);
    };
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let forbidden = crate::dev_tool_paths::forbidden_data_dirs()?;
    validate_directory(&data, &exe, &forbidden).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn names_requires_explicit_data_and_no_perf_override() {
        for values in [
            vec!["core", "--log-names"],
            vec!["core", "--log-names", "--data-dir"],
            vec!["core", "--data-dir", "--log-names"],
            vec![
                "core",
                "--log-names",
                "--data-dir",
                "data",
                "--perf-log-path",
                "file",
            ],
            vec![
                "core",
                "--log-names",
                "--data-dir",
                "data",
                "--perf-log",
                "file",
            ],
        ] {
            assert!(requested_data(&args(&values)).is_err());
        }
        assert!(
            requested_data(&args(&[
                "core",
                "--log-names",
                "--data-dir",
                "data",
                "--perf-log"
            ]))
            .unwrap()
            .is_some()
        );
        assert!(
            requested_data(&args(&["core", "--", "--log-names"]))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn names_validation_does_not_write_and_rejects_hard_links() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("isolated");
        let forbidden = temp.path().join("normal");
        let exe = temp.path().join("core.exe");
        let directory = validate_directory(&data, &exe, std::slice::from_ref(&forbidden)).unwrap();
        assert_eq!(directory, data.join("logs/names"));
        assert!(!data.exists());
        assert!(validate_directory(&forbidden, &exe, std::slice::from_ref(&forbidden)).is_err());
        assert!(!forbidden.exists());
        std::fs::create_dir_all(&directory).unwrap();
        let original = temp.path().join("original");
        std::fs::write(&original, "preserve").unwrap();
        std::fs::hard_link(&original, directory.join("mimageviewer.log")).unwrap();
        assert!(validate_directory(&data, &exe, &[]).is_err());
        assert_eq!(std::fs::read_to_string(original).unwrap(), "preserve");
    }

    #[test]
    fn names_rejects_a_junction_without_touching_its_target() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("isolated");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let link = data.join("logs");
        let output = std::process::Command::new("cmd")
            .args(["/D", "/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result = validate_directory(&data, &temp.path().join("core.exe"), &[]);
        std::fs::remove_dir(&link).unwrap();
        assert!(result.is_err());
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
    }

    #[test]
    fn portable_smoke_layout_requires_marker() {
        let temp = tempfile::tempdir().unwrap();
        let sandbox = temp.path().join("target/portable-smoke");
        let data = sandbox.join("data");
        let exe = sandbox.join("mimageviewer.exe");
        let normal = temp.path().join("normal");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(&exe, "").unwrap();
        let forbidden = [normal, data.clone()];
        assert!(validate_directory(&data, &exe, &forbidden).is_err());
        std::fs::write(sandbox.join(".test-script-build.json"), "{}").unwrap();
        std::fs::write(
            data.join(".disposable-smoke-data"),
            "mimageviewer-disposable-smoke-v1;test-script=true",
        )
        .unwrap();
        assert_eq!(
            validate_directory(&data, &exe, &forbidden).unwrap(),
            data.join("logs/names")
        );
        assert!(!data.join("logs").exists());
    }
}
