//! DLL を読み込まず、初期化前処理の展開先と更新規則を検査する。
use super::*;
use sha2::{Digest, Sha256};

fn runtime_files() -> [(&'static str, &'static [u8]); 3] {
    [
        ("onnxruntime.dll", ORT_DLL_BYTES),
        (
            "onnxruntime_providers_shared.dll",
            ORT_PROVIDERS_SHARED_BYTES,
        ),
        ("DirectML.dll", DIRECTML_DLL_BYTES),
    ]
}

#[test]
fn directml_distribution_extracts_beside_ort_with_hash_sidecars() {
    let guard = crate::data_dir::TestDataDirGuard::new();
    let dir = crate::data_dir::get();
    assert_eq!(dir, guard.path());
    let ort = prepare_directml_runtime_files(&dir).unwrap();
    assert_eq!(ort, dir.join("onnxruntime.dll"));
    for (name, bytes) in runtime_files() {
        assert!(
            std::fs::read(dir.join(name)).unwrap() == bytes,
            "{name} bytes"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join(format!("{name}.sha256"))).unwrap(),
            format!("{:x}", Sha256::digest(bytes))
        );
    }
}

#[test]
fn directml_distribution_same_content_preserves_files_and_sidecars() {
    let _guard = crate::data_dir::TestDataDirGuard::new();
    let dir = crate::data_dir::get();
    prepare_directml_runtime_files(&dir).unwrap();
    let mut unchanged = Vec::new();
    for (name, _) in runtime_files() {
        for file in [name.to_owned(), format!("{name}.sha256")] {
            let path = dir.join(file);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(
                    SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000),
                )
                .unwrap();
            let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
            unchanged.push((path, modified));
        }
    }
    prepare_directml_runtime_files(&dir).unwrap();
    for (path, modified) in unchanged {
        assert_eq!(
            std::fs::metadata(path).unwrap().modified().unwrap(),
            modified
        );
    }
}

#[test]
fn directml_distribution_replaces_user_dll_with_missing_or_different_hash() {
    let _guard = crate::data_dir::TestDataDirGuard::new();
    let dir = crate::data_dir::get();
    let dll = dir.join("DirectML.dll");
    let hash = dir.join("DirectML.dll.sha256");
    // 同サイズでも、sidecar が無いか別 hash なら埋め込み版へ置き換わる。
    let user_bytes = vec![0_u8; DIRECTML_DLL_BYTES.len()];
    for has_sidecar in [false, true] {
        std::fs::write(&dll, &user_bytes).unwrap();
        if has_sidecar {
            std::fs::write(&hash, format!("{:x}", Sha256::digest(&user_bytes))).unwrap();
        }
        prepare_directml_runtime_files(&dir).unwrap();
        assert!(std::fs::read(&dll).unwrap() == DIRECTML_DLL_BYTES);
        assert_eq!(
            std::fs::read_to_string(&hash).unwrap(),
            format!("{:x}", Sha256::digest(DIRECTML_DLL_BYTES))
        );
    }
}
