//! Worker-thread-only content-addressed extraction; old workers remain untouched.
use sha2::{Digest, Sha256};
use std::io;
use std::path::{Path, PathBuf};

static WORKER: &[u8] = include_bytes!("../../vendor/vlm-worker/mimageviewer-vlm.exe");

pub(super) fn worker_executable() -> io::Result<PathBuf> {
    prepare_serialized(&crate::data_dir::get(), WORKER)
}

fn prepare_serialized(data_dir: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    // ASR と VLM は同じexeを使う。初回の同時展開で、先に公開・起動された
    // exeを別のtempfileが置換しないよう、検査から公開までを一か所で所有する。
    // worker threadだけが待つ。毎回の照合・破損修復は従来どおり維持する。
    static EXTRACTION: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = EXTRACTION
        .lock()
        .map_err(|_| io::Error::other("AI worker extraction lock poisoned"))?;
    prepare(data_dir, bytes)
}

fn prepare(data_dir: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    use crate::video::dsp::extract::{ensure_bytes, plain_directory};
    let data_dir = std::path::absolute(data_dir)?;
    // The data directory (and its parents) may be relocated through a junction.
    // The worker-owned root starts at vlm; keep its existing plain-path checks.
    std::fs::create_dir_all(&data_dir)?;
    let base = data_dir.join("vlm");
    plain_directory(&base)?;
    let workers = base.join("workers");
    plain_directory(&workers)?;
    let directory = workers.join(format!("{:x}", Sha256::digest(bytes)));
    plain_directory(&directory)?;
    let executable = directory.join("mimageviewer-vlm.exe");
    ensure_bytes(&executable, bytes)?;
    Ok(executable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_roles_publish_once_while_earlier_callers_hold_the_worker_open() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
        let temp = tempfile::tempdir().unwrap();
        let bytes = vec![0xa5; 4 * 1024 * 1024];
        let barrier = std::sync::Barrier::new(17);
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..16)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        let path = prepare_serialized(temp.path(), &bytes).unwrap();
                        // 実行中exeと同様に置換を拒否する。ほかの呼出しの終了まで保持する。
                        let held = std::fs::OpenOptions::new()
                            .read(true)
                            .share_mode(FILE_SHARE_READ.0)
                            .open(&path)
                            .unwrap();
                        assert_eq!(std::fs::read(&path).unwrap(), bytes);
                        (held, path)
                    })
                })
                .collect();
            barrier.wait();
            let held: Vec<_> = threads
                .into_iter()
                .map(|thread| thread.join().unwrap())
                .collect();
            assert!(held.iter().all(|(_, path)| path == &held[0].1));
        });
    }

    #[test]
    fn extraction_reuses_repairs_and_keeps_older_versions() {
        let temp = tempfile::tempdir().unwrap();
        let first = prepare(temp.path(), b"worker one").unwrap();
        let modified = std::fs::metadata(&first).unwrap().modified().unwrap();
        assert_eq!(prepare(temp.path(), b"worker one").unwrap(), first);
        assert_eq!(
            std::fs::metadata(&first).unwrap().modified().unwrap(),
            modified
        );
        std::fs::write(&first, b"corrupt").unwrap();
        prepare(temp.path(), b"worker one").unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"worker one");
        let second = prepare(temp.path(), b"worker two").unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(first).unwrap(), b"worker one");
        assert_eq!(std::fs::read(second).unwrap(), b"worker two");
    }

    #[test]
    fn extraction_rejects_non_directory_and_non_file_targets() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("vlm"), b"blocked").unwrap();
        assert!(prepare(temp.path(), b"worker").is_err());
        std::fs::remove_file(temp.path().join("vlm")).unwrap();
        let path = prepare(temp.path(), b"worker").unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(prepare(temp.path(), b"worker").is_err());
    }

    #[test]
    fn extraction_allows_parent_junctions_but_rejects_worker_root_junctions() {
        for location in ["parent", "data", "root"] {
            let temp = tempfile::tempdir().unwrap();
            let destination = temp.path().join("outside");
            std::fs::create_dir(&destination).unwrap();
            let nested = location == "root";
            let link = temp.path().join(if nested { "vlm" } else { "alias" });
            let _junction = crate::addon::TestJunction::new(&link, &destination);
            let base = if nested {
                temp.path().to_owned()
            } else if location == "data" {
                link.clone()
            } else {
                link.join("new-data")
            };
            let result = prepare(&base, b"worker");
            if nested {
                assert!(result.is_err());
                assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 0);
            } else {
                let executable = result.unwrap();
                let relative = executable.strip_prefix(&base).unwrap();
                assert_eq!(std::fs::read(&executable).unwrap(), b"worker");
                let real_data = if location == "data" {
                    destination.clone()
                } else {
                    destination.join("new-data")
                };
                assert_eq!(std::fs::read(real_data.join(relative)).unwrap(), b"worker");
            }
        }
    }
}
