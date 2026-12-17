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

fn reject_default_data_dir(path: &Path, forbidden: &[PathBuf]) -> Result<(), String> {
    let key = path_key(&absolute_normalized(path)?);
    for default in forbidden {
        let default_key = path_key(&absolute_normalized(default)?);
        if key == default_key || key.starts_with(&format!("{default_key}/")) {
            return Err("--data-dir must be outside the default mImageViewer profile".into());
        }
    }
    Ok(())
}

/// Resolve existing ancestors too, so a junction/alias cannot hide the real profile.
/// The textual default check happens first and never opens the default directory.
pub fn isolated_data_dir(path: &Path, forbidden: &[PathBuf]) -> Result<PathBuf, String> {
    let path = absolute_normalized(path)?;
    reject_default_data_dir(&path, forbidden)?;
    let resolved = resolve_existing_ancestor(&path)?;
    reject_default_data_dir(&resolved, forbidden)?;
    Ok(resolved)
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
