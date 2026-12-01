//! Synchronous, logger-independent evidence at the process exit boundary.
//! This module is only built on Windows with the test-script feature.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
static CLAIMED: AtomicBool = AtomicBool::new(false);
static EXIT_OWNER: Mutex<()> = Mutex::new(());

pub(super) fn configure(directory: PathBuf) {
    // A failed capture setup must not let this independent writer bypass the
    // existing evidence layout/reparse contract by falling back to a raw path.
    if let Ok(directory) =
        super::evidence_path::validate_directory(Path::new(env!("CARGO_MANIFEST_DIR")), &directory)
    {
        let _ = DIRECTORY.set(directory);
    }
}

fn finished_kind(exit_code: Option<i32>) -> Option<&'static str> {
    match exit_code {
        Some(0) => Some("Success"),
        Some(super::EXIT_SCRIPT_FAILURE) => Some("ScriptFailure"),
        Some(super::EXIT_ENVIRONMENT_FAILURE) => Some("EnvironmentFailure"),
        _ => None,
    }
}

pub(super) fn exit(path: &str, exit_code: i32, trigger: Option<&str>) -> ! {
    with_exit_owner(&EXIT_OWNER, || {
        if let Some(directory) = DIRECTORY.get() {
            // No retry or exit-code changes: missing evidence is an environment
            // failure for the runner, never an assumed successful shutdown.
            let _ = write_record(
                directory,
                &CLAIMED,
                path,
                exit_code,
                super::process_exit_code(),
                trigger,
            );
        }
        std::process::exit(exit_code);
    })
}

fn with_exit_owner<T>(owner: &Mutex<()>, finish: impl FnOnce() -> T) -> T {
    // Own publication AND process exit. A competing shutdown thread must not
    // call process::exit while the first thread is still writing its record.
    // This lock is only entered at the final exit boundary, never during UI
    // work, and is deliberately held until the process terminates.
    let _owner = owner.lock().unwrap_or_else(|error| error.into_inner());
    finish()
}

fn write_record(
    directory: &Path,
    claimed: &AtomicBool,
    path: &str,
    exit_code: i32,
    outcome_code: Option<i32>,
    trigger: Option<&str>,
) -> io::Result<bool> {
    if claimed.swap(true, Ordering::AcqRel) {
        return Ok(false);
    }
    // No runtime/UI locks: the watchdog can arrive during a stuck teardown.
    let time = unsafe { windows::Win32::System::SystemInformation::GetSystemTime() };
    let written_at_utc = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        time.wYear,
        time.wMonth,
        time.wDay,
        time.wHour,
        time.wMinute,
        time.wSecond,
        time.wMilliseconds,
    );
    let record = serde_json::json!({
        "schema": 1,
        "path": path,
        "exit_code": exit_code,
        "finished_kind": finished_kind(outcome_code),
        "trigger": trigger,
        "pid": std::process::id(),
        "written_at_utc": written_at_utc,
    });
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(&mut temporary, &record)?;
    temporary.write_all(b"\n")?;
    temporary.as_file().sync_all()?;
    // On Windows persist_noclobber uses MoveFileExW without REPLACE_EXISTING:
    // readers see the complete file, and an existing record is never replaced.
    temporary
        .persist_noclobber(directory.join("exit-record.json"))
        .map_err(|error| error.error)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_record_configuration_keeps_the_existing_evidence_path_contract() {
        let rejected = tempfile::tempdir().unwrap();
        configure(rejected.path().to_path_buf());
        assert!(DIRECTORY.get().is_none());
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/ui-smoke-runs");
        std::fs::create_dir_all(&root).unwrap();
        let accepted = tempfile::Builder::new()
            .prefix("exit-record-config-")
            .tempdir_in(root)
            .unwrap();
        configure(accepted.path().to_path_buf());
        assert_eq!(
            DIRECTORY.get(),
            Some(&std::fs::canonicalize(accepted.path()).unwrap())
        );
    }

    #[test]
    fn exit_record_owner_covers_publication_and_termination() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Mutex::new(());
        let claimed = AtomicBool::new(false);
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (terminated_tx, terminated_rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let terminated_tx = &terminated_tx;
            let owner = &owner;
            let claimed = &claimed;
            let directory = dir.path();
            scope.spawn(move || {
                with_exit_owner(owner, || {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    assert!(
                        write_record(directory, claimed, "run-native-return", 0, Some(0), None)
                            .unwrap()
                    );
                    // A fake process terminator lets the test inspect the lock at
                    // the exact point where production calls process::exit.
                    assert!(matches!(
                        owner.try_lock(),
                        Err(std::sync::TryLockError::WouldBlock)
                    ));
                    terminated_tx.send("run-native-return").unwrap();
                })
            });
            started_rx.recv().unwrap();
            // Freeze the winner before publication, then start a competing
            // shutdown. It must not reach its termination callback first.
            let owned_before_publish =
                matches!(owner.try_lock(), Err(std::sync::TryLockError::WouldBlock));
            scope.spawn(move || {
                with_exit_owner(owner, || {
                    assert!(
                        !write_record(
                            directory,
                            claimed,
                            "forced-watchdog",
                            0,
                            Some(0),
                            Some("close-request")
                        )
                        .unwrap()
                    );
                    terminated_tx.send("forced-watchdog").unwrap();
                })
            });
            release_tx.send(()).unwrap();
            // Release the frozen writer even if a future ownership regression
            // makes this assertion fail, so the scoped join cannot hang.
            assert!(owned_before_publish);
        });
        assert_eq!(terminated_rx.recv().unwrap(), "run-native-return");
        assert_eq!(terminated_rx.recv().unwrap(), "forced-watchdog");
        let record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.path().join("exit-record.json")).unwrap())
                .unwrap();
        assert_eq!(record["path"], "run-native-return");
    }

    #[test]
    fn exit_record_schema_and_outcomes() {
        for (path, code, outcome, trigger, kind) in [
            ("run-native-return", 0, Some(0), None, Some("Success")),
            ("run-native-error", 2, None, None, None),
            (
                "forced-watchdog",
                1,
                Some(1),
                Some("failure-capture"),
                Some("ScriptFailure"),
            ),
            (
                "watchdog-spawn-failed",
                2,
                Some(2),
                Some("close-request"),
                Some("EnvironmentFailure"),
            ),
            ("run-native-return", 2, None, None, None),
        ] {
            let dir = tempfile::tempdir().unwrap();
            assert!(
                write_record(
                    dir.path(),
                    &AtomicBool::new(false),
                    path,
                    code,
                    outcome,
                    trigger
                )
                .unwrap()
            );
            let record: serde_json::Value = serde_json::from_slice(
                &std::fs::read(dir.path().join("exit-record.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(record.as_object().unwrap().len(), 7);
            assert_eq!(record["schema"], 1);
            assert_eq!(record["path"], path);
            assert_eq!(record["exit_code"], code);
            assert_eq!(record["finished_kind"], serde_json::json!(kind));
            assert_eq!(record["trigger"], serde_json::json!(trigger));
            assert_eq!(record["pid"], std::process::id());
            let timestamp = record["written_at_utc"].as_str().unwrap();
            assert_eq!(timestamp.len(), 24);
            assert_eq!(&timestamp[10..11], "T");
            assert!(timestamp.ends_with('Z'));
        }
    }

    #[test]
    fn exit_record_first_writer_wins_in_memory_and_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let claimed = AtomicBool::new(false);
        assert!(write_record(dir.path(), &claimed, "run-native-return", 0, Some(0), None).unwrap());
        let file = dir.path().join("exit-record.json");
        let first = std::fs::read(&file).unwrap();
        assert!(
            !write_record(
                dir.path(),
                &claimed,
                "forced-watchdog",
                1,
                Some(1),
                Some("close-request")
            )
            .unwrap()
        );
        assert_eq!(std::fs::read(&file).unwrap(), first);
        // A fresh process-local flag still cannot overwrite the published file.
        assert!(
            write_record(
                dir.path(),
                &AtomicBool::new(false),
                "forced-watchdog",
                1,
                Some(1),
                None
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&file).unwrap(), first);
    }

    #[test]
    fn exit_record_missing_directory_does_not_panic_or_retry() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");
        let claimed = AtomicBool::new(false);
        assert!(write_record(&missing, &claimed, "run-native-return", 0, Some(0), None).is_err());
        assert!(!write_record(&missing, &claimed, "run-native-return", 0, Some(0), None).unwrap());
        assert!(!missing.exists());
    }

    #[test]
    fn exit_record_concurrent_writers_publish_one_complete_record() {
        // Shared atomic: same-process race. Separate atomics: another process
        // (or a reused evidence directory) must still not replace the winner.
        for share_claim in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let shared = AtomicBool::new(false);
            let barrier = std::sync::Barrier::new(8);
            std::thread::scope(|scope| {
                let handles: Vec<_> = (0..8)
                    .map(|index| {
                        let directory = dir.path();
                        let shared = &shared;
                        let barrier = &barrier;
                        scope.spawn(move || {
                            let independent = AtomicBool::new(false);
                            barrier.wait();
                            write_record(
                                directory,
                                if share_claim { shared } else { &independent },
                                "forced-watchdog",
                                index,
                                Some(0),
                                Some("close-request"),
                            )
                        })
                    })
                    .collect();
                let published = handles
                    .into_iter()
                    .map(|handle| handle.join().unwrap())
                    .filter(|result| matches!(result, Ok(true)))
                    .count();
                assert_eq!(published, 1);
            });
            let record: serde_json::Value = serde_json::from_slice(
                &std::fs::read(dir.path().join("exit-record.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(record["path"], "forced-watchdog");
            assert_eq!(record["trigger"], "close-request");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }
}
