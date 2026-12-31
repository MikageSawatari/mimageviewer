//! Isolation checks shared by development-only TensorRT tools.
use std::path::{Component, Path, PathBuf};

pub fn forbidden_data_dirs() -> Result<Vec<PathBuf>, String> {
    let paths = vec![
        PathBuf::from(
            std::env::var_os("APPDATA")
                .ok_or("APPDATA is required to identify the forbidden normal profile")?,
        )
        .join("mimageviewer"),
    ];
    #[cfg(feature = "portable")]
    let paths = {
        let mut paths = paths;
        paths.push(
            std::env::current_exe()
                .map_err(|e| e.to_string())?
                .parent()
                .ok_or("Missing exe parent")?
                .join("data"),
        );
        paths
    };
    Ok(paths)
}

pub fn local_pack_base_url(value: &str) -> Result<String, String> {
    let invalid = || "--base-url must be http://127.0.0.1:<port>/".to_string();
    let port = value
        .strip_prefix("http://127.0.0.1:")
        .and_then(|s| s.strip_suffix('/'))
        .ok_or_else(invalid)?;
    if port.is_empty()
        || !port.bytes().all(|b| b.is_ascii_digit())
        || port.parse::<u16>().ok().is_none_or(|n| n == 0)
    {
        return Err(invalid());
    }
    Ok(value.trim_end_matches('/').to_owned())
}

fn absolute_normalized(path: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut result = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            _ => result.push(component.as_os_str()),
        }
    }
    Ok(result)
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("//?/")
        .trim_end_matches('/')
        .to_lowercase()
}

/// Prepared once per tool invocation. Traversal only compares cached keys.
pub struct Isolation {
    forbidden_keys: Vec<String>,
}
impl Isolation {
    pub fn for_path(path: &Path, forbidden: &[PathBuf]) -> Result<Self, String> {
        let mut keys: Vec<_> = forbidden
            .iter()
            .map(|p| absolute_normalized(p).map(|p| path_key(&p)))
            .collect::<Result<_, _>>()?;
        Self {
            forbidden_keys: keys.clone(),
        }
        .reject(path)?;
        for default in forbidden {
            match std::fs::symlink_metadata(default) {
                Ok(_) => keys.push(path_key(
                    &std::fs::canonicalize(default)
                        .map_err(|e| format!("Resolve forbidden profile: {e}"))?,
                )),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("Inspect forbidden profile: {e}")),
            }
        }
        Ok(Self {
            forbidden_keys: keys,
        })
    }
    fn reject(&self, path: &Path) -> Result<(), String> {
        let key = path_key(&absolute_normalized(path)?);
        if self
            .forbidden_keys
            .iter()
            .any(|root| key == *root || key.starts_with(&format!("{root}/")))
        {
            return Err("Write path reaches the default mImageViewer profile".into());
        }
        Ok(())
    }
    pub fn data_dir(&self, path: &Path) -> Result<PathBuf, String> {
        self.resolve_data_dir(path)
    }
    pub fn output_dir(&self, path: &Path) -> Result<PathBuf, String> {
        self.resolve_output_dir(path)
    }
}

/// Resolve existing ancestors too, so a junction/alias cannot hide the real profile.
/// The textual default check happens first and never opens the default directory.
pub fn isolated_data_dir(path: &Path, forbidden: &[PathBuf]) -> Result<PathBuf, String> {
    Isolation::for_path(path, forbidden)?.data_dir(path)
}

impl Isolation {
    fn resolve_data_dir(&self, path: &Path) -> Result<PathBuf, String> {
        let path = absolute_normalized(path)?;
        self.reject(&path)?;
        let resolved = resolve_existing_ancestor(&path)?;
        self.reject(&resolved)?;
        for name in ["tensorrt", "tensorrt-engines", "logs"] {
            validate_write_tree(
                &resolved.join(name),
                &resolved,
                self,
                &mut std::collections::HashSet::new(),
            )?;
        }
        // Runtime fallback can extract DirectML files before the builder rejects fallback.
        for dll in [
            "onnxruntime.dll",
            "onnxruntime_providers_shared.dll",
            "DirectML.dll",
        ] {
            for suffix in ["", ".tmp", ".sha256", ".sha256.tmp"] {
                validate_write_tree(
                    &resolved.join(format!("{dll}{suffix}")),
                    &resolved,
                    self,
                    &mut std::collections::HashSet::new(),
                )?;
            }
        }
        Ok(resolved)
    }
}

/// Check an existing write tree without following an escaping reparse point.
/// Files are checked too (sentinels, partial files and engine outputs can be links).
fn validate_write_tree(
    path: &Path,
    boundary: &Path,
    isolation: &Isolation,
    visited: &mut std::collections::HashSet<String>,
) -> Result<(), String> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("Inspect {}: {e}", path.display())),
    };
    let resolved =
        std::fs::canonicalize(path).map_err(|e| format!("Resolve {}: {e}", path.display()))?;
    let key = path_key(&resolved);
    let root = path_key(boundary);
    if key != root && !key.starts_with(&format!("{root}/")) {
        return Err(format!("Write path escapes isolation: {}", path.display()));
    }
    isolation.reject(&resolved)?;
    if !visited.insert(key) {
        return Ok(());
    }
    if metadata.is_dir() || resolved.is_dir() {
        for entry in std::fs::read_dir(&resolved).map_err(|e| e.to_string())? {
            validate_write_tree(
                &entry.map_err(|e| e.to_string())?.path(),
                boundary,
                isolation,
                visited,
            )?;
        }
    }
    Ok(())
}

/// Builder output may intentionally be outside data_dir, but never inside a normal profile.
pub fn isolated_output_dir(path: &Path, forbidden: &[PathBuf]) -> Result<PathBuf, String> {
    Isolation::for_path(path, forbidden)?.output_dir(path)
}
impl Isolation {
    fn resolve_output_dir(&self, path: &Path) -> Result<PathBuf, String> {
        let absolute = absolute_normalized(path)?;
        self.reject(&absolute)?;
        let resolved = resolve_existing_ancestor(&absolute)?;
        self.reject(&resolved)?;
        // No recursive traversal: the builder requires an empty output directory.
        match std::fs::read_dir(&resolved) {
            Ok(mut entries) => match entries.next() {
                None => {}
                Some(Ok(_)) => {
                    return Err(
                        "--out must be nonexistent or empty (including hidden files)".into(),
                    );
                }
                Some(Err(e)) => return Err(e.to_string()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Read --out: {e}")),
        }
        Ok(resolved)
    }
}

fn resolve_existing_ancestor(path: &Path) -> Result<PathBuf, String> {
    match std::fs::canonicalize(path) {
        Ok(path) => Ok(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let parent = path.parent().ok_or_else(|| e.to_string())?;
            let name = path.file_name().ok_or_else(|| e.to_string())?;
            Ok(resolve_existing_ancestor(parent)?.join(name))
        }
        Err(e) => Err(format!("Resolve {}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_data_dir_rejects_default_spellings_and_descendants() {
        let temp = tempfile::tempdir().unwrap();
        let default = temp.path().join("mimageviewer");
        let forbidden = [default.clone()];
        for path in [
            default.clone(),
            default.join("."),
            default.join("../mimageviewer"),
            default.join("child"),
            PathBuf::from(default.to_string_lossy().to_uppercase()),
        ] {
            assert!(isolated_data_dir(&path, &forbidden).is_err(), "{path:?}");
        }
        assert!(isolated_data_dir(&temp.path().join("isolated/data"), &forbidden).is_ok());
        assert!(
            !default.exists(),
            "validation must not create the normal profile"
        );
    }

    #[test]
    fn local_pack_base_url_accepts_only_numeric_ipv4_loopback_root() {
        assert_eq!(
            local_pack_base_url("http://127.0.0.1:8000/").unwrap(),
            "http://127.0.0.1:8000"
        );
        for value in [
            "https://127.0.0.1:8000/",
            "http://localhost:8000/",
            "http://127.0.0.2:8000/",
            "http://[::1]:8000/",
            "http://127.0.0.1/",
            "http://127.0.0.1:0/",
            "http://127.0.0.1:65536/",
            "http://127.0.0.1:8000",
            "http://127.0.0.1:8000//",
            "http://127.0.0.1:8000/pack/",
            "http://127.0.0.1:8000/?a=b",
            "http://127.0.0.1:8000/#fragment",
            "http://127.0.0.1:8000@evil.example/",
            "http://127.0.0.1:８０００/",
            " http://127.0.0.1:8000/",
        ] {
            assert!(local_pack_base_url(value).is_err(), "{value}");
        }
    }
}

#[cfg(all(test, windows))]
mod junction_tests {
    use super::*;

    #[derive(Default)]
    struct Junctions(Vec<PathBuf>);
    impl Junctions {
        fn create(&mut self, link: &Path, target: &Path) {
            let output = std::process::Command::new("cmd")
                .args(["/D", "/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .expect("run mklink /J");
            assert!(
                output.status.success(),
                "mklink failed: {} {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            self.0.push(link.to_path_buf());
        }
    }
    impl Drop for Junctions {
        fn drop(&mut self) {
            for path in self.0.iter().rev() {
                // Remove the junction itself, never recursively traverse its target.
                std::fs::remove_dir(path).expect("remove test junction");
            }
        }
    }

    #[test]
    fn isolation_rejects_logs_junction_before_logger_can_write() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let outside = temp.path().join("outside");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let original = outside.join("mimageviewer.log");
        std::fs::write(&original, b"preserve").unwrap();
        let mut junctions = Junctions::default();
        junctions.create(&data.join("logs"), &outside);
        assert!(isolated_data_dir(&data, &[]).is_err());
        assert_eq!(std::fs::read(original).unwrap(), b"preserve");
    }

    #[test]
    fn isolation_rejects_log_file_and_fallback_dll_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        std::fs::create_dir_all(data.join("logs/v2")).unwrap();
        let outside = temp.path().join("original");
        std::fs::write(&outside, b"preserve").unwrap();
        for relative in [
            "logs/mimageviewer.log",
            "logs/mimageviewer.log.prev",
            "logs/mimageviewer.log.bak",
            "logs/v2/mimageviewer.log",
            "DirectML.dll.tmp",
            "onnxruntime.dll.sha256.tmp",
        ] {
            let link = relative
                .split('/')
                .fold(data.clone(), |p, name| p.join(name));
            match std::os::windows::fs::symlink_file(&outside, &link) {
                Ok(()) => {}
                Err(e)
                    if e.kind() == std::io::ErrorKind::PermissionDenied
                        || e.raw_os_error() == Some(1314) =>
                {
                    eprintln!("[skip] file symlink privilege unavailable: {e}");
                    return;
                }
                Err(e) => panic!("create file symlink: {e}"),
            }
            let result = isolated_data_dir(&data, &[]);
            std::fs::remove_file(link).unwrap();
            assert!(result.is_err(), "{relative}");
            assert_eq!(std::fs::read(&outside).unwrap(), b"preserve");
        }
    }

    #[test]
    fn isolation_reuses_forbidden_snapshot_and_rejects_nonempty_output_before_walk() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let forbidden = temp.path().join("default");
        std::fs::create_dir_all(&forbidden).unwrap();
        let isolation = Isolation::for_path(&data, std::slice::from_ref(&forbidden)).unwrap();
        assert_eq!(isolation.forbidden_keys.len(), 2);
        // Removing the forbidden path cannot make traversal re-resolve it.
        std::fs::remove_dir(&forbidden).unwrap();
        assert!(isolation.data_dir(&data).is_ok());
        let output = temp.path().join("output");
        std::fs::create_dir_all(&output).unwrap();
        let mut junctions = Junctions::default();
        junctions.create(&output.join("child"), temp.path());
        let error = isolation.output_dir(&output).unwrap_err();
        assert!(error.contains("empty"), "{error}");
    }

    #[test]
    fn isolation_rejects_pack_and_nested_engine_junction_escapes() {
        let temp = tempfile::tempdir().unwrap();
        for relative in [
            "tensorrt",
            "tensorrt-engines",
            "tensorrt-engines/model",
            "tensorrt/INSTALL_OK",
        ] {
            let case = temp.path().join(relative.replace('/', "-"));
            let data = case.join("data");
            let outside = case.join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            // mklink treats a "/" inside an argument as a switch, so build native separators.
            let link = relative
                .split('/')
                .fold(data.clone(), |path, part| path.join(part));
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            let mut junctions = Junctions::default();
            junctions.create(&link, &outside);
            assert!(isolated_data_dir(&data, &[]).is_err(), "{relative}");
            assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
        }
    }

    #[test]
    fn isolation_rejects_physical_target_of_forbidden_profile_junction() {
        let temp = tempfile::tempdir().unwrap();
        let physical = temp.path().join("physical");
        std::fs::create_dir_all(&physical).unwrap();
        let default = temp.path().join("default");
        let mut junctions = Junctions::default();
        junctions.create(&default, &physical);
        for path in [physical.clone(), physical.join("child"), default.clone()] {
            assert!(isolated_data_dir(&path, std::slice::from_ref(&default)).is_err());
            assert!(isolated_output_dir(&path, std::slice::from_ref(&default)).is_err());
        }
        assert!(std::fs::read_dir(&physical).unwrap().next().is_none());
    }

    #[test]
    fn isolation_allows_internal_junction_and_rejects_nonempty_builder_output() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let internal = data.join("internal");
        let output = temp.path().join("output");
        let outside = temp.path().join("outside");
        for path in [&internal, &output, &outside] {
            std::fs::create_dir_all(path).unwrap();
        }
        let mut junctions = Junctions::default();
        junctions.create(&data.join("tensorrt-engines"), &internal);
        assert!(isolated_data_dir(&data, &[]).is_ok());
        junctions.create(&output.join("model"), &outside);
        assert!(isolated_output_dir(&output, &[]).is_err());
    }
}
