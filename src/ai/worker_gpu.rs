//! DXGI/Vulkan の列挙だけを共有し、使用可否は役割ごとに判断する。
use super::worker_transport::{MAX_FRAME, WorkerError, worker_executable};
use crate::job_process::{self, StdinMode};
use serde::Deserialize;
use serde_json::Value;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Adapter {
    pub name: String,
    pub luid: String,
    pub dedicated_bytes: u64,
    pub software: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Device {
    pub name: String,
    pub luid: String,
    pub physical_index: u32,
    pub dxgi: Adapter,
}

/// 列挙の結果のみ process 共通。役割の client / model / state は共有しない。
pub(crate) fn inventory() -> Result<Option<Value>, WorkerError> {
    inventory_while(&|| false).expect("uncancellable inventory")
}

// A cancelled caller must not publish a failed probe. The shared inventory
// remains immutable after the first probe actually starts (or loader absent).
pub(crate) fn inventory_while(
    interrupted: &dyn Fn() -> bool,
) -> Option<Result<Option<Value>, WorkerError>> {
    static INVENTORY: std::sync::OnceLock<Result<Option<Value>, WorkerError>> =
        std::sync::OnceLock::new();
    static INIT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    inventory_cached(
        &INVENTORY,
        &INIT,
        interrupted,
        system_vulkan_loader_available,
        || worker_executable().map_err(WorkerError::from),
        |path| probe_inventory(path, Duration::from_secs(30)),
    )
}
fn inventory_cached(
    inventory: &std::sync::OnceLock<Result<Option<Value>, WorkerError>>,
    init: &std::sync::Mutex<()>,
    interrupted: &dyn Fn() -> bool,
    loader: impl FnOnce() -> bool,
    executable: impl FnOnce() -> Result<std::path::PathBuf, WorkerError>,
    probe: impl FnOnce(&Path) -> Result<Value, WorkerError>,
) -> Option<Result<Option<Value>, WorkerError>> {
    if let Some(result) = inventory.get() {
        return Some(result.clone());
    }
    let _guard = init.lock().unwrap();
    if let Some(result) = inventory.get() {
        return Some(result.clone());
    }
    if interrupted() {
        return None;
    }
    let result = if !loader() {
        Ok(None)
    } else {
        let executable = executable();
        if interrupted() {
            return None;
        }
        executable.and_then(|path| probe(&path)).map(Some)
    };
    let _ = inventory.set(result.clone());
    Some(result)
}

#[cfg(test)]
#[test]
fn idle_prepare_gpu_inventory_caches_executable_io_error() {
    let cache = std::sync::OnceLock::new();
    let init = std::sync::Mutex::new(());
    let expected = WorkerError::Io("fictional executable unavailable".into());
    let result = inventory_cached(
        &cache,
        &init,
        &|| false,
        || true,
        || {
            Err(std::io::Error::other("fictional executable unavailable"))
                .map_err(WorkerError::from)
        },
        |_| panic!("must not launch after executable error"),
    );
    assert_eq!(result, Some(Err(expected.clone())));
    assert_eq!(cache.get(), Some(&Err(expected.clone())));
    assert_eq!(
        inventory_cached(
            &cache,
            &init,
            &|| false,
            || panic!("cached"),
            || panic!("cached"),
            |_| panic!("cached"),
        ),
        Some(Err(expected))
    );
}

#[cfg(test)]
#[test]
fn idle_prepare_gpu_inventory_cancel_during_executable_preparation_is_not_cached() {
    use crate::idle_prepare::db::IdlePrepareDb;
    use crate::idle_prepare::decision::{
        Failure, Kind, KindSet, Observation, Policy, Power, WaitReason,
    };
    use crate::idle_prepare::owner::{
        Admission, CreateOutcome, IdlePrepareOwner, Preparation, Search, Status, Work,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Instant;

    struct Probe {
        cache: Arc<OnceLock<Result<Option<Value>, WorkerError>>>,
        entered: Option<Sender<()>>,
        resume: Receiver<()>,
        launches: Arc<AtomicUsize>,
        ready: bool,
        done: bool,
    }
    impl Work for Probe {
        type Candidate = ();
        fn observe(&mut self, _: &Policy, now: Instant) -> Observation {
            Observation {
                idle_until: now,
                power: Power::Ac,
                drive_problem: None,
            }
        }
        fn preparation(&self, _: Kind) -> Option<Preparation> {
            self.ready.then_some(Preparation::Ready)
        }
        fn prepare(&mut self, _: Kind, admission: &Admission) -> Result<Preparation, Failure> {
            let result = inventory_cached(
                &self.cache,
                &Mutex::new(()),
                &|| admission.flag().load(Ordering::Acquire),
                || true,
                || {
                    if let Some(entered) = self.entered.take() {
                        entered.send(()).unwrap();
                        self.resume.recv_timeout(Duration::from_secs(10)).unwrap();
                    }
                    Ok(crate::ai::vlm_worker::fake_worker_for_test().to_owned())
                },
                |path| {
                    self.launches.fetch_add(1, Ordering::SeqCst);
                    probe_inventory(path, Duration::from_secs(5))
                },
            );
            match result {
                None => Ok(Preparation::Interrupted),
                Some(result) => {
                    assert!(result.unwrap().is_some());
                    self.ready = true;
                    Ok(Preparation::Ready)
                }
            }
        }
        fn reset_plan(&mut self, _: KindSet, _: &mut IdlePrepareDb) -> Result<(), Failure> {
            Ok(())
        }
        fn discard_checks(&mut self) {}
        fn find_step(&mut self, _: Kind, _: &mut IdlePrepareDb) -> Result<Search<()>, Failure> {
            Ok(if self.done {
                Search::Exhausted
            } else {
                Search::Found(())
            })
        }
        fn create(
            &mut self,
            _: Kind,
            _: (),
            _: &Admission,
            _: &mut IdlePrepareDb,
        ) -> Result<CreateOutcome, Failure> {
            self.done = true;
            Ok(CreateOutcome::Created)
        }
    }
    let cache = Arc::new(OnceLock::new());
    let launches = Arc::new(AtomicUsize::new(0));
    let (entered, at_executable) = channel();
    let (resume, resume_rx) = channel();
    let owner = IdlePrepareOwner::new(
        Policy {
            enabled: true,
            wait_for_gpu: false,
            ..Policy::default()
        },
        &[Kind::Caption],
    );
    let dir = tempfile::tempdir().unwrap();
    // Build the fake executable before starting the controlled stage.
    crate::ai::vlm_worker::fake_worker_for_test();
    owner
        .start(
            Probe {
                cache: cache.clone(),
                entered: Some(entered),
                resume: resume_rx,
                launches: launches.clone(),
                ready: false,
                done: false,
            },
            dir.path().to_owned(),
        )
        .unwrap();
    at_executable.recv_timeout(Duration::from_secs(10)).unwrap();
    let hold = owner.hold();
    let (quiet, quiet_rx) = channel();
    hold.notify_when_quiet(move || quiet.send(()).unwrap());
    resume.send(()).unwrap();
    quiet_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(cache.get().is_none());
    assert_eq!(launches.load(Ordering::SeqCst), 0);
    drop(hold);
    owner.wait_for_status_for_test(|status| {
        matches!(
            status,
            Status::Waiting {
                reason: WaitReason::NoRemaining,
                ..
            }
        )
    });
    assert!(cache.get().unwrap().as_ref().unwrap().is_some());
    assert_eq!(launches.load(Ordering::SeqCst), 1);
    // The non-cancelling caller receives the same result without another launch.
    assert!(
        inventory_cached(
            &cache,
            &Mutex::new(()),
            &|| false,
            || panic!("cached"),
            || panic!("cached"),
            |_| panic!("cached")
        )
        .unwrap()
        .unwrap()
        .is_some()
    );
    owner.stop();
    owner.wait_for_status_for_test(|status| *status == Status::Stopped);
}
pub(crate) fn system_vulkan_loader_available() -> bool {
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    let Some(path) = system_vulkan_loader_path() else {
        return false;
    };
    // Use an absolute path as well as SYSTEM32: a bare name can reuse an
    // already-loaded app-local module before the directory search runs.
    let Ok(module) = (unsafe {
        LoadLibraryExW(
            windows::core::PCWSTR(path.as_ptr()),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    }) else {
        return false;
    };
    let _ = unsafe { FreeLibrary(module) };
    true
}

pub(crate) fn system_vulkan_loader_path() -> Option<Vec<u16>> {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut directory = vec![0u16; 32768];
    let length = unsafe { GetSystemDirectoryW(Some(&mut directory)) } as usize;
    if length == 0 || length >= directory.len() {
        return None;
    }
    directory.truncate(length);
    directory.extend("\\vulkan-1.dll".encode_utf16());
    directory.push(0);
    Some(directory)
}

pub(crate) fn probe_inventory(executable: &Path, timeout: Duration) -> Result<Value, WorkerError> {
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::WaitForSingleObject;
    let start = std::time::Instant::now();
    let mut child = job_process::spawn(
        executable,
        &[OsString::from("--list-devices")],
        &std::env::vars_os().collect::<Vec<_>>(),
        StdinMode::Null,
    )?;
    let stdout = child.take_stdout()?;
    let stderr = child.take_stderr()?;
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("vlm-device-stdout".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let result = stdout
                .take(MAX_FRAME as u64 + 1)
                .read_to_end(&mut bytes)
                .map(|_| bytes);
            let _ = tx.send(result);
        })?;
    std::thread::Builder::new()
        .name("vlm-device-stderr".into())
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            loop {
                let mut chunk = Vec::new();
                match reader.by_ref().take(8192).read_until(b'\n', &mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => crate::logger::log(format!(
                        "vlm_device: {}",
                        String::from_utf8_lossy(&chunk).trim_end()
                    )),
                }
            }
        })?;
    let bytes = rx.recv_timeout(timeout).map_err(|e| match e {
        mpsc::RecvTimeoutError::Timeout => WorkerError::Timeout,
        mpsc::RecvTimeoutError::Disconnected => WorkerError::Unavailable,
    })??;
    if bytes.len() > MAX_FRAME {
        return Err(WorkerError::Protocol("device inventory too large".into()));
    }
    let remaining = timeout
        .saturating_sub(start.elapsed())
        .as_millis()
        .min(u32::MAX as u128 - 1) as u32;
    if unsafe { WaitForSingleObject(HANDLE(child.process_handle().as_raw_handle()), remaining) }
        != WAIT_OBJECT_0
    {
        return Err(WorkerError::Timeout);
    }
    if child.exit_code()? != 0 {
        return Err(WorkerError::Fatal("device probe failed".into()));
    }
    serde_json::from_slice(&bytes).map_err(|e| WorkerError::Protocol(e.to_string()))
}
