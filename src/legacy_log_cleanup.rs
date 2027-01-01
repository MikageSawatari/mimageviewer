use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_READ, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK,
    FileDispositionInfo, GetFileInformationByHandle, GetFileType, GetFinalPathNameByHandleW,
    SetFileInformationByHandle, VOLUME_NAME_DOS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Location {
    Core,
    Startup,
    Remote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryKind {
    Log,
    Lock,
}

fn positive_digits(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && !value.starts_with('0')
        && value.bytes().all(|b| b.is_ascii_digit())
}

fn name_kind(location: Location, name: &str) -> Option<EntryKind> {
    let name = name.to_ascii_lowercase();
    match location {
        Location::Core => {
            if matches!(
                name.as_str(),
                "mimageviewer.log"
                    | "settings.log"
                    | "panic.log"
                    | "startup-windows.log"
                    | "musicvideo.log"
                    | "musicvideo.log.1"
                    | "musicvideo-panic.log"
                    | "trt-worker.log"
                    | "browser-view.log"
                    | "miv-sound-migration-probe.log"
                    | "perf_events.jsonl"
                    | "mimageviewer.log.prev"
                    | "panic.log.bak"
            ) {
                return Some(EntryKind::Log);
            }
            if [
                "mimageviewer.log",
                "trt-worker.log",
                "browser-view.log",
                "miv-sound-migration-probe.log",
            ]
            .iter()
            .any(|base| {
                name.strip_prefix(*base)
                    .and_then(|rest| rest.strip_prefix(".bak"))
                    .is_some_and(|suffix| matches!(suffix, "" | "1" | "2" | "3" | "4"))
            }) {
                return Some(EntryKind::Log);
            }
            if name
                .strip_prefix("perf_events.")
                .and_then(|part| part.strip_suffix(".jsonl"))
                .is_some_and(|number| matches!(number, "1" | "2" | "3" | "4"))
            {
                return Some(EntryKind::Log);
            }
        }
        Location::Startup => {
            let (stem, kind) = if let Some(stem) = name.strip_suffix(".jsonl") {
                (stem, EntryKind::Log)
            } else if let Some(stem) = name.strip_suffix(".lock") {
                (stem, EntryKind::Lock)
            } else {
                return None;
            };
            let mut parts = stem.split('-');
            let run = parts.next()?;
            let role = parts.next()?;
            let pid = parts.next()?;
            if run.len() == 16
                && run.bytes().all(|b| b.is_ascii_hexdigit())
                && matches!(role, "launcher" | "core")
                && positive_digits(pid, 10)
                && pid.parse::<u32>().is_ok()
                && parts.next().is_none()
            {
                return Some(kind);
            }
        }
        Location::Remote => {
            if name == "remote-web-log.jsonl"
                || name
                    .strip_prefix("remote-web-log.")
                    .and_then(|part| part.strip_suffix(".jsonl"))
                    .is_some_and(|number| matches!(number, "1" | "2" | "3" | "4"))
            {
                return Some(EntryKind::Log);
            }
        }
    }
    None
}

pub(crate) struct CleanupPaths {
    core: PathBuf,
    startup: Option<PathBuf>,
    remote: Option<PathBuf>,
}

pub(crate) fn plan(
    primary_mutex_valid: bool,
    bypass: bool,
    explicit_data_dir: bool,
    explicit_perf_path: bool,
    data: &Path,
    startup: Option<PathBuf>,
) -> Option<CleanupPaths> {
    if !primary_mutex_valid
        || bypass
        || explicit_data_dir
        || explicit_perf_path
        || !data.is_absolute()
    {
        return None;
    }
    Some(CleanupPaths {
        core: data.join("logs"),
        startup: startup.filter(|path| path.is_absolute()),
        remote: crate::data_dir::remote_service_log_dir(data)
            .ok()
            .filter(|path| path.is_absolute()),
    })
}

#[derive(Default, Debug)]
struct Counts {
    deleted: u64,
    remaining: u64,
    failed: u64,
}

fn handle(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

fn information(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(handle(file), &mut info) }
        .map_err(|error| io::Error::other(error.to_string()))?;
    if unsafe { GetFileType(handle(file)) } != FILE_TYPE_DISK {
        return Err(io::Error::other("not a disk file"));
    }
    Ok(info)
}

fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let length =
        unsafe { GetFinalPathNameByHandleW(handle(file), &mut buffer, VOLUME_NAME_DOS) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(io::Error::other("final path unavailable"));
    }
    Ok(PathBuf::from(std::ffi::OsString::from_wide(
        &buffer[..length],
    )))
}

fn location_matches(parent: &Path, expected_name: &OsStr, actual: &Path) -> bool {
    actual.parent() == Some(parent)
        && expected_name
            .to_str()
            .zip(actual.file_name().and_then(OsStr::to_str))
            .is_some_and(|(expected, actual)| expected.eq_ignore_ascii_case(actual))
}

fn open_directory(path: &Path) -> io::Result<(File, PathBuf)> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
        .open(path)?;
    let info = information(&file)?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    {
        return Err(io::Error::other("linked or non-directory log root"));
    }
    let path = final_path(&file)?;
    Ok((file, path))
}

fn open_candidate(parent: &Path, name: &OsStr, startup: bool) -> io::Result<File> {
    // LockFileEx needs read access on startup records. No file contents are read.
    let access = DELETE.0 | FILE_READ_ATTRIBUTES.0 | if startup { FILE_GENERIC_READ.0 } else { 0 };
    let file = OpenOptions::new()
        .access_mode(access)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(parent.join(name))?;
    let info = information(&file)?;
    if info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
        || info.nNumberOfLinks != 1
        || !location_matches(parent, name, &final_path(&file)?)
    {
        return Err(io::Error::other("unsafe log file"));
    }
    if startup && !miv_startup::try_retention_lock(&file)? {
        return Err(io::Error::other("startup record is locked"));
    }
    Ok(file)
}

fn dispose(file: &File) -> io::Result<()> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            handle(file),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(|error| io::Error::other(error.to_string()))
}

fn record(result: io::Result<()>, counts: &mut Counts) -> bool {
    if result.is_ok() {
        counts.deleted += 1;
        true
    } else {
        counts.failed += 1;
        counts.remaining += 1;
        false
    }
}

fn clean_directory(path: &Path, location: Location, counts: &mut Counts) {
    let (_directory, parent) = match open_directory(path) {
        Ok(directory) => directory,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                counts.failed += 1;
            }
            return;
        }
    };
    let entries = match std::fs::read_dir(&parent) {
        Ok(entries) => entries,
        Err(_) => {
            counts.failed += 1;
            return;
        }
    };
    let mut candidates = Vec::new();
    let mut startup = BTreeMap::<String, (Vec<std::ffi::OsString>, Vec<std::ffi::OsString>)>::new();
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                counts.failed += 1;
                continue;
            }
        };
        let name = entry.file_name();
        let Some(text) = name.to_str() else {
            continue;
        };
        let Some(kind) = name_kind(location, text) else {
            continue;
        };
        if location == Location::Startup {
            let stem = text.rsplit_once('.').unwrap().0.to_ascii_lowercase();
            let pair = startup.entry(stem).or_default();
            match kind {
                EntryKind::Log => pair.0.push(name),
                EntryKind::Lock => pair.1.push(name),
            }
        } else {
            candidates.push(name);
        }
    }
    for name in candidates {
        record(
            open_candidate(&parent, &name, false).and_then(|file| dispose(&file)),
            counts,
        );
    }
    for (_, (logs, locks)) in startup {
        // Ambiguous case variants must never cause a sidecar to be removed early.
        if logs.len() > 1 || locks.len() > 1 {
            counts.remaining += (logs.len() + locks.len()) as u64;
            continue;
        }
        let lock = match locks.first() {
            Some(name) => match open_candidate(&parent, name, true).and_then(|file| {
                let empty = file.metadata()?.len() == 0;
                Ok((file, empty))
            }) {
                Ok(lock) => Some(lock),
                Err(error) => {
                    record(Err(error), counts);
                    counts.remaining += logs.len() as u64;
                    continue;
                }
            },
            None => None,
        };
        if let Some(name) = logs.first() {
            if !record(
                open_candidate(&parent, name, true).and_then(|file| dispose(&file)),
                counts,
            ) {
                counts.remaining += locks.len() as u64;
                continue;
            }
        }
        if let Some((lock, empty)) = lock {
            if !empty {
                counts.remaining += 1;
                continue;
            }
            if logs.is_empty() {
                // A failed directory enumeration or a newly published log must
                // not turn its lease into an orphan.
                let paired = parent.join(locks[0].as_os_str()).with_extension("jsonl");
                if !std::fs::symlink_metadata(paired)
                    .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
                {
                    counts.remaining += 1;
                    continue;
                }
            }
            record(dispose(&lock), counts);
        }
    }
}

fn clean(core: &Path, startup: Option<&Path>, remote: Option<&Path>) -> Counts {
    let mut counts = Counts::default();
    clean_directory(core, Location::Core, &mut counts);
    if let Some(path) = startup {
        let under_core = path
            .components()
            .zip(core.components())
            .all(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
            && path.components().count() >= core.components().count();
        if under_core {
            if let Ok((_directory, _)) = open_directory(core) {
                clean_directory(path, Location::Startup, &mut counts);
            }
        } else {
            clean_directory(path, Location::Startup, &mut counts);
        }
    }
    if let Some(path) = remote {
        clean_directory(path, Location::Remote, &mut counts);
    }
    counts
}

pub(crate) fn spawn(paths: CleanupPaths) {
    let _ = std::thread::Builder::new()
        .name("legacy-log-cleanup".into())
        .spawn(move || {
            let counts = clean(
                &paths.core,
                paths.startup.as_deref(),
                paths.remote.as_deref(),
            );
            crate::log!(
                "legacy log cleanup deleted={} remaining={} failed={}",
                counts.deleted,
                counts.remaining,
                counts.failed
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const CORE_NAMES: &[&str] = &[
        "mimageviewer.log",
        "settings.log",
        "panic.log",
        "startup-windows.log",
        "musicvideo.log",
        "musicvideo.log.1",
        "musicvideo-panic.log",
        "trt-worker.log",
        "browser-view.log",
        "miv-sound-migration-probe.log",
        "perf_events.jsonl",
        "perf_events.1.jsonl",
        "perf_events.4.jsonl",
        "mimageviewer.log.prev",
        "panic.log.bak",
        "mimageviewer.log.bak",
        "mimageviewer.log.bak2",
        "trt-worker.log.bak",
        "trt-worker.log.bak2",
        "browser-view.log.bak",
        "browser-view.log.bak4",
        "miv-sound-migration-probe.log.bak",
        "miv-sound-migration-probe.log.bak1",
        "MIMAGEVIEWER.LOG.BAK3",
    ];
    const KEEP: &[&str] = &[
        "stack-script.txt",
        "perf_events.9999.jsonl",
        "perf_events.5.jsonl",
        "perf_events.2024.jsonl",
        "browser-view.log.bak9999",
        "mimageviewer.log.bak5",
        "mimageviewer.log.bak2025",
        "native-exception.log",
        "native-exception.log.bak",
        "old.zip",
        "my-mimageviewer.log",
        "mimageviewer.log.txt",
        "mimageviewer.log.bakup",
        "mimageviewer.log.bak01",
        "settings.log.bak",
        "perf_events.a.jsonl",
        "perf_events..jsonl",
        "trt-worker2.log",
        "perf_events.１.jsonl",
        "perf_events.10000.jsonl",
        "mimageviewer.log.bak0",
        "panic.log.bak2",
        "musicvideo.log.2",
        "musicvideo.log.bak",
        "startup-windows.log.bak",
        "settings.log.prev",
        "trt-worker.log.prev",
        "mimageviewer.lock",
        "foo.lock",
    ];

    #[test]
    fn exact_names_and_generations_only() {
        for name in CORE_NAMES {
            assert_eq!(
                name_kind(Location::Core, name),
                Some(EntryKind::Log),
                "{name}"
            );
        }
        for name in KEEP
            .iter()
            .copied()
            .chain(["mimageviewer.log ", "perf_events.01.jsonl"])
        {
            assert_eq!(name_kind(Location::Core, name), None, "{name}");
        }
        for name in [
            "0000000000000001-core-1.jsonl",
            "ABCDEF0123456789-LAUNCHER-1234567890.JSONL",
            "0000000000000001-core-4294967295.jsonl",
        ] {
            assert_eq!(name_kind(Location::Startup, name), Some(EntryKind::Log));
        }
        assert_eq!(
            name_kind(Location::Startup, "0000000000000001-core-1.lock"),
            Some(EntryKind::Lock)
        );
        for name in [
            "mimageviewer.lock",
            "foo.lock",
            "000000000000001-core-1.lock",
            "0000000000000001-core-01.lock",
            "0000000000000001-core-12345678901.jsonl",
            "0000000000000001-core-4294967296.jsonl",
            "0000000000000001-core-0.lock",
            "0000000000000001-other-1.jsonl",
        ] {
            assert_eq!(name_kind(Location::Startup, name), None, "{name}");
        }
        for name in ["remote-web-log.jsonl", "remote-web-log.4.jsonl"] {
            assert_eq!(name_kind(Location::Remote, name), Some(EntryKind::Log));
        }
        for name in [
            "remote-web-log-v2.jsonl",
            "remote-web-log.5.jsonl",
            "remote-web-log.9999.jsonl",
        ] {
            assert_eq!(name_kind(Location::Remote, name), None);
        }
    }

    #[test]
    fn deletes_only_old_files_and_continues_after_a_locked_file() {
        let temp = tempfile::tempdir().unwrap();
        let core = temp.path().join("logs");
        let startup = temp.path().join("startup");
        let remote = temp.path().join("remote");
        for path in [&core, &startup, &remote] {
            fs::create_dir(path).unwrap();
        }
        for name in CORE_NAMES.iter().chain(KEEP) {
            if *name != "browser-view.log" {
                fs::write(core.join(name), b"fixture").unwrap();
            }
        }
        for sub in ["v2", "gui-runs-v1", "nested"] {
            fs::create_dir(core.join(sub)).unwrap();
            fs::write(core.join(sub).join("mimageviewer.log"), b"keep").unwrap();
        }
        fs::create_dir(core.join("browser-view.log")).unwrap();
        let locked = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(core.join("settings.log"))
            .unwrap();
        let old = "0000000000000001-core-1";
        let busy = "0000000000000002-launcher-2";
        for stem in [old, busy] {
            for ext in ["jsonl", "lock"] {
                fs::write(startup.join(format!("{stem}.{ext}")), b"").unwrap();
            }
        }
        let busy_lock = OpenOptions::new()
            .read(true)
            .write(true)
            .open(startup.join(format!("{busy}.lock")))
            .unwrap();
        assert!(miv_startup::try_retention_lock(&busy_lock).unwrap());
        fs::write(startup.join("0000000000000003-core-3.lock"), b"").unwrap();
        for name in [
            "foo.lock",
            "mimageviewer.lock",
            "000000000000001-core-1.lock",
        ] {
            fs::write(startup.join(name), b"").unwrap();
        }
        for name in ["v2", "gui-runs-v1"] {
            let folder = startup.join(name);
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("0000000000000001-core-1.jsonl"), b"keep").unwrap();
            fs::write(folder.join("0000000000000001-core-1.lock"), b"").unwrap();
        }
        for name in [
            "remote-web-log.jsonl",
            "remote-web-log.1.jsonl",
            "remote-web-log.2.jsonl",
            "remote-web-log.3.jsonl",
            "remote-web-log.4.jsonl",
            "remote-web-log-v2.jsonl",
            "remote-web-log-v2.1.jsonl",
            "remote-web-log.01.jsonl",
            "remote-web-log.5.jsonl",
            "remote-web-log.9999.jsonl",
        ] {
            fs::write(remote.join(name), b"fixture").unwrap();
        }
        let counts = clean(&core, Some(&startup), Some(&remote));
        assert!(counts.failed >= 2);
        assert_eq!(counts.remaining, 4);
        drop(locked);
        drop(busy_lock);
        for name in CORE_NAMES {
            assert_eq!(
                core.join(name).exists(),
                matches!(*name, "settings.log" | "browser-view.log"),
                "{name}"
            );
        }
        for name in KEEP {
            assert!(core.join(name).exists(), "{name}");
        }
        for sub in ["v2", "gui-runs-v1", "nested"] {
            assert!(core.join(sub).join("mimageviewer.log").exists());
        }
        for ext in ["jsonl", "lock"] {
            assert!(!startup.join(format!("{old}.{ext}")).exists());
            assert!(startup.join(format!("{busy}.{ext}")).exists());
        }
        assert!(!startup.join("0000000000000003-core-3.lock").exists());
        for name in [
            "foo.lock",
            "mimageviewer.lock",
            "000000000000001-core-1.lock",
        ] {
            assert!(startup.join(name).exists());
        }
        for name in ["v2", "gui-runs-v1"] {
            assert!(
                startup
                    .join(name)
                    .join("0000000000000001-core-1.jsonl")
                    .exists()
            );
            assert!(
                startup
                    .join(name)
                    .join("0000000000000001-core-1.lock")
                    .exists()
            );
        }
        assert!(!remote.join("remote-web-log.jsonl").exists());
        for generation in 1..=4 {
            assert!(
                !remote
                    .join(format!("remote-web-log.{generation}.jsonl"))
                    .exists()
            );
        }
        assert!(remote.join("remote-web-log-v2.jsonl").exists());
        assert!(remote.join("remote-web-log-v2.1.jsonl").exists());
        assert!(remote.join("remote-web-log.01.jsonl").exists());
        assert!(remote.join("remote-web-log.5.jsonl").exists());
        assert!(remote.join("remote-web-log.9999.jsonl").exists());
        // A previous-version run can write these names again after an upgrade.
        fs::write(core.join("mimageviewer.log"), b"old version again").unwrap();
        fs::remove_dir(core.join("browser-view.log")).unwrap();
        fs::write(core.join("browser-view.log"), b"old worker").unwrap();
        clean(&core, Some(&startup), Some(&remote));
        assert!(!core.join("mimageviewer.log").exists());
        assert!(!core.join("browser-view.log").exists());
        assert!(!core.join("settings.log").exists());
        assert!(!startup.join(format!("{busy}.jsonl")).exists());
        assert!(!startup.join(format!("{busy}.lock")).exists());
        assert!(core.join("v2/mimageviewer.log").exists());
    }

    #[test]
    fn hard_links_and_final_path_mismatch_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let logs = temp.path().join("logs");
        fs::create_dir(&logs).unwrap();
        let target = temp.path().join("private");
        fs::write(&target, b"preserve").unwrap();
        fs::hard_link(&target, logs.join("panic.log")).unwrap();
        clean(&logs, None, None);
        assert_eq!(fs::read(&target).unwrap(), b"preserve");
        assert!(logs.join("panic.log").exists());
        assert!(!location_matches(&logs, OsStr::new("panic.log"), &target));
        assert!(!location_matches(
            &logs,
            OsStr::new("panic.log"),
            &logs.join("settings.log")
        ));
    }

    #[test]
    fn file_symlink_and_directory_junction_are_not_followed() {
        use std::os::windows::fs::symlink_file;
        let temp = tempfile::tempdir().unwrap();
        let outside = temp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let target = outside.join("panic.log");
        fs::write(&target, b"preserve").unwrap();
        let logs = temp.path().join("logs");
        fs::create_dir(&logs).unwrap();
        let link = logs.join("panic.log");
        match symlink_file(&target, &link) {
            Ok(()) => {
                clean(&logs, None, None);
                assert!(fs::symlink_metadata(&link).is_ok());
                assert_eq!(fs::read(&target).unwrap(), b"preserve");
            }
            Err(error)
                if error.kind() == io::ErrorKind::PermissionDenied
                    || error.raw_os_error() == Some(1314) => {}
            Err(error) => panic!("symlink fixture: {error}"),
        }
        let junction = temp.path().join("junction");
        create_junction(&junction, &outside);
        let rejected = open_directory(&junction).is_err();
        clean(&junction, None, None);
        let remains = fs::symlink_metadata(&junction).is_ok();
        // Remove the junction itself before the temporary directory is dropped.
        fs::remove_dir(&junction).unwrap();
        assert!(
            rejected,
            "a junction must fail the directory admission itself"
        );
        assert!(remains);
        assert_eq!(fs::read(&target).unwrap(), b"preserve");
    }

    #[test]
    fn data_parent_junction_can_resolve_ordinary_log_directory() {
        let temp = tempfile::tempdir().unwrap();
        let destination = temp.path().join("disposable-data");
        let logs = destination.join("logs");
        fs::create_dir_all(logs.join("v2")).unwrap();
        fs::write(logs.join("panic.log"), b"old").unwrap();
        fs::write(logs.join("v2/panic.log"), b"new").unwrap();
        let link = temp.path().join("data-link");
        create_junction(&link, &destination);
        let counts = clean(&link.join("logs"), None, None);
        fs::remove_dir(&link).unwrap();
        assert_eq!(counts.deleted, 1);
        assert!(!logs.join("panic.log").exists());
        assert_eq!(fs::read(logs.join("v2/panic.log")).unwrap(), b"new");
    }

    fn create_junction(junction: &Path, outside: &Path) {
        use std::os::windows::ffi::OsStrExt;
        // Build a mount-point reparse buffer directly, without launching a shell.
        fs::create_dir(junction).unwrap();
        let mut substitute: Vec<u16> = r"\??\".encode_utf16().collect();
        substitute.extend(outside.as_os_str().encode_wide());
        let print: Vec<u16> = outside.as_os_str().encode_wide().collect();
        let substitute_len = (substitute.len() * 2) as u16;
        let print_len = (print.len() * 2) as u16;
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&0xA0000003u32.to_le_bytes());
        buffer.extend_from_slice(&(8 + substitute_len + print_len + 4).to_le_bytes());
        buffer.extend_from_slice(&0u16.to_le_bytes());
        for field in [0, substitute_len, substitute_len + 2, print_len] {
            buffer.extend_from_slice(&field.to_le_bytes());
        }
        for unit in substitute.into_iter().chain([0]).chain(print).chain([0]) {
            buffer.extend_from_slice(&unit.to_le_bytes());
        }
        let file = OpenOptions::new()
            .write(true)
            .share_mode(0)
            .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
            .open(junction)
            .unwrap();
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn DeviceIoControl(
                file: *mut std::ffi::c_void,
                code: u32,
                input: *const std::ffi::c_void,
                input_size: u32,
                output: *mut std::ffi::c_void,
                output_size: u32,
                returned: *mut u32,
                overlapped: *mut std::ffi::c_void,
            ) -> i32;
        }
        let mut returned = 0;
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                0x000900A4,
                buffer.as_ptr().cast(),
                buffer.len() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        drop(file);
    }

    #[test]
    fn portable_startup_under_logs_junction_is_not_cleaned() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let outside = temp.path().join("outside");
        fs::create_dir(&data).unwrap();
        fs::create_dir_all(outside.join("startup")).unwrap();
        let log = outside.join("startup/0000000000000001-core-1.jsonl");
        let lease = log.with_extension("lock");
        fs::write(&log, b"preserve").unwrap();
        fs::write(&lease, b"").unwrap();
        let core = data.join("logs");
        create_junction(&core, &outside);
        let paths = plan(true, false, false, false, &data, Some(core.join("startup"))).unwrap();
        clean(
            &paths.core,
            paths.startup.as_deref(),
            paths.remote.as_deref(),
        );
        fs::remove_dir(&core).unwrap();
        assert_eq!(fs::read(&log).unwrap(), b"preserve");
        assert!(lease.exists());
    }

    #[test]
    fn nonempty_startup_locks_are_retained() {
        let root = tempfile::tempdir().unwrap();
        let paired = root.path().join("0000000000000001-core-1.lock");
        let lone = root.path().join("0000000000000002-core-2.lock");
        let jsonl = paired.with_extension("jsonl");
        for lock in [&paired, &lone] {
            fs::write(lock, b"preserve").unwrap();
        }
        fs::write(&jsonl, b"fixture").unwrap();
        let mut counts = Counts::default();
        clean_directory(root.path(), Location::Startup, &mut counts);
        assert!(!jsonl.exists());
        for lock in [&paired, &lone] {
            assert_eq!(fs::read(lock).unwrap(), b"preserve");
        }
        assert_eq!((counts.deleted, counts.remaining, counts.failed), (1, 2, 0));
    }

    #[test]
    fn startup_pair_is_retained_when_jsonl_is_busy() {
        let root = tempfile::tempdir().unwrap();
        let stem = "0000000000000001-core-1";
        let log = root.path().join(format!("{stem}.jsonl"));
        let lease = root.path().join(format!("{stem}.lock"));
        fs::write(&log, b"fixture").unwrap();
        fs::write(&lease, b"").unwrap();
        let busy = OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&log)
            .unwrap();
        clean_directory(root.path(), Location::Startup, &mut Counts::default());
        drop(busy);
        assert!(log.exists() && lease.exists());
    }

    #[test]
    fn plans_only_default_primary_paths() {
        let temp = tempfile::tempdir().unwrap();
        let normal = temp.path().join("mimageviewer");
        let local = temp.path().join("local/mimageviewer/startup-logs");
        let portable = temp.path().join("data");
        for (data, startup, remote) in [
            (&normal, local, temp.path().join("mimageviewer-remote")),
            (
                &portable,
                portable.join("logs/startup"),
                temp.path().join("data-remote"),
            ),
        ] {
            let paths = plan(true, false, false, false, data, Some(startup.clone())).unwrap();
            assert_eq!(paths.core, data.join("logs"));
            assert_eq!(paths.startup, Some(startup));
            assert_eq!(paths.remote, Some(remote));
        }
        for (primary, bypass, explicit_data, explicit_perf) in [
            (false, false, false, false),
            (true, true, false, false),
            (true, false, true, false),
            (true, false, false, true),
        ] {
            assert!(plan(primary, bypass, explicit_data, explicit_perf, &normal, None).is_none());
        }
        assert!(plan(true, false, false, false, Path::new("relative"), None).is_none());
        let paths = plan(
            true,
            false,
            false,
            false,
            &normal,
            Some(PathBuf::from("relative/startup")),
        )
        .unwrap();
        assert_eq!(paths.core, normal.join("logs"));
        assert_eq!(paths.startup, None);
        assert_eq!(paths.remote, Some(temp.path().join("mimageviewer-remote")));
    }

    #[test]
    fn cleanup_entry_requires_primary_guard_and_excludes_bypass_modes() {
        let source = include_str!("lib.rs");
        let (before, call) = source
            .split_once("if let Some(paths) = legacy_log_cleanup::plan(")
            .unwrap();
        let (gate, after) = call
            .split_once("legacy_log_cleanup::spawn(paths);")
            .unwrap();
        assert!(before.contains("single_instance::acquire_for_startup"));
        assert!(gate.contains("guard.valid_primary_mutex()"));
        assert!(
            gate.contains("skip_single_instance || scripted_run || play_test_config.is_some()")
        );
        assert!(gate.contains("data_dir::explicit_override().is_some()"));
        assert!(gate.contains("perf_log_path.is_some()"));
        assert!(!after.contains("legacy_log_cleanup::spawn("));
        assert!(!before.contains("legacy_log_cleanup::spawn("));
    }
}
