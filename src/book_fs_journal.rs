//! Crash-safe filesystem operation plans for compiled-book mutations.
//!
//! The bookmark DB owns persistence and phase transitions. This module owns the
//! deterministic filesystem steps and their idempotent forward/rollback rules.
//! A persisted `next_step` is only a hint: every step also proves its state from
//! the source/destination paths and, for copied files, a SHA-256 identity.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BookFileIdentity {
    len: u64,
    sha256: [u8; 32],
}

impl BookFileIdentity {
    pub(crate) fn read(path: &Path) -> Result<Self, String> {
        RealBookFileOps.identity(path)
    }

    fn from_reader(mut input: impl Read, path: &Path) -> Result<Self, String> {
        let mut hasher = Sha256::new();
        let mut len = 0u64;
        let mut buffer = [0u8; 128 * 1024];
        loop {
            let read = input
                .read(&mut buffer)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if read == 0 {
                break;
            }
            len = len.saturating_add(read as u64);
            hasher.update(&buffer[..read]);
        }
        Ok(Self {
            len,
            sha256: hasher.finalize().into(),
        })
    }
}

/// Stable namespace identity, without reading the contents of a large video.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BookRenameIdentity {
    volume_serial: u64,
    file_id: [u8; 16],
}

impl BookRenameIdentity {
    pub(crate) fn read(path: &Path) -> Result<Self, String> {
        if !fs::symlink_metadata(path)
            .map_err(|error| error.to_string())?
            .file_type()
            .is_file()
        {
            return Err(format!("not a regular file: {}", path.display()));
        }
        let file = open_identity_handle(path)?;
        if !file
            .metadata()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            return Err(format!("not a regular file: {}", path.display()));
        }
        rename_identity_from_handle(&file).map_err(|error| format!("{}: {error}", path.display()))
    }

    /// Use an existing directory: drive letters do not account for mount points.
    pub(crate) fn is_same_volume(&self, directory: &Path) -> Result<bool, String> {
        let file = open_identity_handle(directory)?;
        let actual = rename_identity_from_handle(&file)
            .map_err(|error| format!("{}: {error}", directory.display()))?;
        Ok(self.volume_serial == actual.volume_serial)
    }
}

#[cfg(windows)]
fn open_identity_handle(path: &Path) -> Result<fs::File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES};
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(windows)]
fn rename_identity_from_handle(file: &fs::File) -> std::io::Result<BookRenameIdentity> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx,
    };
    let mut info = FILE_ID_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    }
    .map_err(|error| std::io::Error::other(error.to_string()))?;
    if info.FileId.Identifier.iter().all(|byte| *byte == 0) {
        return Err(std::io::Error::other(
            "filesystem did not supply a stable file ID",
        ));
    }
    Ok(BookRenameIdentity {
        volume_serial: info.VolumeSerialNumber,
        file_id: info.FileId.Identifier,
    })
}

#[cfg(not(windows))]
fn open_identity_handle(path: &Path) -> Result<fs::File, String> {
    fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(unix)]
fn rename_identity_from_handle(file: &fs::File) -> std::io::Result<BookRenameIdentity> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    let mut file_id = [0; 16];
    file_id[..8].copy_from_slice(&metadata.ino().to_le_bytes());
    Ok(BookRenameIdentity {
        volume_serial: metadata.dev(),
        file_id,
    })
}

#[cfg(not(any(unix, windows)))]
fn rename_identity_from_handle(_file: &fs::File) -> std::io::Result<BookRenameIdentity> {
    Err(std::io::Error::other("file object identity is unsupported"))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum BookFsStep {
    /// The directory did not exist when the plan was prepared, so rollback may
    /// remove it after all later steps have been restored.
    CreateDir { path: PathBuf },
    /// Rename a file or a directory. Unique persisted temporary names make
    /// swap/cycle operations unambiguous after a crash.
    Rename { from: PathBuf, to: PathBuf },
    /// Direct same-volume move with identity checks on execution and recovery.
    /// Legacy Rename retains its original serialization and semantics.
    RenameFile {
        from: PathBuf,
        to: PathBuf,
        identity: BookRenameIdentity,
    },
    /// Copy a page while retaining the source.
    CopyFile {
        from: PathBuf,
        to: PathBuf,
        /// Sibling staging file reserved by this journal. `None` is accepted
        /// only so pre-fix journals can be retained with a diagnostic instead
        /// of being deserialized as an unsafe direct-to-destination copy.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        staging: Option<PathBuf>,
        identity: BookFileIdentity,
    },
    /// Move a page through a durable sibling staging file. Rollback has its
    /// own staging file beside `from`, so it is also safe across volumes.
    MoveFile {
        from: PathBuf,
        to: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        staging: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rollback_staging: Option<PathBuf>,
        identity: BookFileIdentity,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct BookFsOperationPlan {
    pub(crate) steps: Vec<BookFsStep>,
}

impl BookFsOperationPlan {
    pub(crate) fn new(steps: Vec<BookFsStep>) -> Self {
        Self { steps }
    }

    pub(crate) fn len(&self) -> usize {
        self.steps.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BookFsRunError {
    /// Prefix that may have been changed and must be considered by rollback.
    pub(crate) affected_steps: usize,
    pub(crate) message: String,
}

impl std::fmt::Display for BookFsRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Continue a plan from its durable progress marker. A crash between the
/// filesystem call and `record_progress` is safe because the step itself is
/// idempotent and proves whether it already happened.
pub(crate) fn execute_forward(
    plan: &BookFsOperationPlan,
    next_step: usize,
    mut record_progress: impl FnMut(usize) -> Result<(), String>,
) -> Result<(), BookFsRunError> {
    execute_forward_with(&RealBookFileOps, plan, next_step, &mut record_progress)
}

/// Roll back the possibly-applied prefix `[0, remaining_steps)`. Progress moves
/// downward and is persisted after every proven inverse step.
pub(crate) fn execute_rollback(
    plan: &BookFsOperationPlan,
    remaining_steps: usize,
    mut record_progress: impl FnMut(usize) -> Result<(), String>,
) -> Result<(), BookFsRunError> {
    execute_rollback_with(
        &RealBookFileOps,
        plan,
        remaining_steps,
        &mut record_progress,
    )
}

fn execute_forward_with<O: BookFileOps>(
    ops: &O,
    plan: &BookFsOperationPlan,
    next_step: usize,
    record_progress: &mut impl FnMut(usize) -> Result<(), String>,
) -> Result<(), BookFsRunError> {
    if next_step > plan.steps.len() {
        return Err(BookFsRunError {
            affected_steps: plan.steps.len(),
            message: format!(
                "filesystem journal progress is out of range: {next_step} > {}",
                plan.steps.len()
            ),
        });
    }
    verify_completed_direct_renames(ops, plan, next_step).map_err(|message| BookFsRunError {
        affected_steps: next_step,
        message,
    })?;
    for (idx, step) in plan.steps.iter().enumerate().skip(next_step) {
        if let Err(error) = apply_step(ops, step) {
            // Every step can fail after its namespace mutation while flushing
            // the parent directory. Include the current step so rollback (or
            // startup recovery) proves the actual paths before deciding what
            // remains to be undone.
            let affected_steps = idx + 1;
            return Err(BookFsRunError {
                affected_steps,
                message: format!("filesystem journal step {idx} failed: {error}"),
            });
        }
        if let Err(error) = record_progress(idx + 1) {
            return Err(BookFsRunError {
                affected_steps: idx + 1,
                message: format!("filesystem journal progress {idx} failed: {error}"),
            });
        }
    }
    Ok(())
}

/// Durable progress does not prove that a file still belongs to the journal.
/// Follow subsequent namespace moves in the completed prefix before checking,
/// since swaps may have moved the same object more than once.
fn verify_completed_direct_renames<O: BookFileOps>(
    ops: &O,
    plan: &BookFsOperationPlan,
    next_step: usize,
) -> Result<(), String> {
    let moved_destination = |step: &BookFsStep, path: &Path| match step {
        BookFsStep::Rename { from, to }
        | BookFsStep::RenameFile { from, to, .. }
        | BookFsStep::MoveFile { from, to, .. }
            if from == path =>
        {
            Some(to.clone())
        }
        _ => None,
    };
    for (index, step) in plan.steps.iter().enumerate().take(next_step) {
        let BookFsStep::RenameFile { to, identity, .. } = step else {
            continue;
        };
        let mut current = to.clone();
        for later in &plan.steps[index + 1..next_step] {
            if let Some(destination) = moved_destination(later, &current) {
                current = destination;
            }
        }
        // A crash may have applied the next step without recording progress.
        // Accept that step's destination only after proving the same identity.
        if ops.state(&current)? == PathState::Missing {
            if let Some(destination) = plan
                .steps
                .get(next_step)
                .and_then(|step| moved_destination(step, &current))
            {
                current = destination;
            }
        }
        if ops.state(&current)? != PathState::File || ops.rename_identity(&current)? != *identity {
            return Err(format!(
                "completed rename file identity changed: {}",
                current.display()
            ));
        }
    }
    Ok(())
}

fn execute_rollback_with<O: BookFileOps>(
    ops: &O,
    plan: &BookFsOperationPlan,
    remaining_steps: usize,
    record_progress: &mut impl FnMut(usize) -> Result<(), String>,
) -> Result<(), BookFsRunError> {
    if remaining_steps > plan.steps.len() {
        return Err(BookFsRunError {
            affected_steps: remaining_steps,
            message: format!(
                "filesystem rollback progress is out of range: {remaining_steps} > {}",
                plan.steps.len()
            ),
        });
    }
    let mut durable_remaining = remaining_steps;
    for idx in (0..remaining_steps).rev() {
        // Never cross a failed inverse or progress write: lower steps may reuse
        // names belonging to the failed step (especially swaps).
        if let Err(error) = rollback_step(ops, &plan.steps[idx]) {
            return Err(BookFsRunError {
                affected_steps: durable_remaining,
                message: format!("filesystem journal rollback failed: step {idx}: {error}"),
            });
        }
        if let Err(error) = record_progress(idx) {
            return Err(BookFsRunError {
                affected_steps: durable_remaining,
                message: format!("filesystem journal rollback failed: progress {idx}: {error}"),
            });
        }
        durable_remaining = idx;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PathState {
    Missing,
    File,
    Directory,
    Other,
}

trait BookFileOps {
    fn rename_identity(&self, path: &Path) -> Result<BookRenameIdentity, String> {
        BookRenameIdentity::read(path)
    }
    fn rename_file_if_identity(
        &self,
        from: &Path,
        to: &Path,
        identity: &BookRenameIdentity,
    ) -> Result<(), String> {
        rename_file_if_identity(from, to, identity)
    }
    fn state(&self, path: &Path) -> Result<PathState, String>;
    fn create_dir(&self, path: &Path) -> Result<(), String>;
    fn rename_no_replace(&self, from: &Path, to: &Path) -> Result<(), std::io::Error>;
    fn publish_file_no_replace(&self, from: &Path, to: &Path) -> Result<(), std::io::Error>;
    fn copy_create_new(&self, from: &Path, to: &Path) -> Result<(), String>;
    fn remove_file(&self, path: &Path) -> Result<(), String>;
    /// Remove only the exact file represented by `expected`. Implementations
    /// must bind verification and deletion to the same file object; a second
    /// path lookup after verification reintroduces a replacement race.
    fn remove_file_if_identity(
        &self,
        path: &Path,
        expected: &BookFileIdentity,
    ) -> Result<IdentityRemoval, String>;
    fn remove_dir(&self, path: &Path) -> Result<(), String>;
    fn identity(&self, path: &Path) -> Result<BookFileIdentity, String>;
    fn sync_dir(&self, path: &Path) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdentityRemoval {
    Missing,
    Removed,
    Mismatch,
}

struct RealBookFileOps;

impl BookFileOps for RealBookFileOps {
    fn state(&self, path: &Path) -> Result<PathState, String> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_file() => Ok(PathState::File),
            Ok(meta) if meta.file_type().is_dir() => Ok(PathState::Directory),
            Ok(_) => Ok(PathState::Other),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(PathState::Missing),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    fn create_dir(&self, path: &Path) -> Result<(), String> {
        fs::create_dir(path).map_err(|error| format!("{}: {error}", path.display()))
    }

    fn rename_no_replace(&self, from: &Path, to: &Path) -> Result<(), std::io::Error> {
        rename_no_replace(from, to)
    }

    fn publish_file_no_replace(&self, from: &Path, to: &Path) -> Result<(), std::io::Error> {
        publish_file_no_replace(from, to)
    }

    fn copy_create_new(&self, from: &Path, to: &Path) -> Result<(), String> {
        let mut input =
            fs::File::open(from).map_err(|error| format!("{}: {error}", from.display()))?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to)
            .map_err(|error| format!("{}: {error}", to.display()))?;
        std::io::copy(&mut input, &mut output)
            .map_err(|error| format!("{}: {error}", to.display()))?;
        output
            .flush()
            .and_then(|_| output.sync_all())
            .map_err(|error| format!("{}: {error}", to.display()))
    }

    fn remove_file(&self, path: &Path) -> Result<(), String> {
        fs::remove_file(path).map_err(|error| format!("{}: {error}", path.display()))
    }

    fn remove_file_if_identity(
        &self,
        path: &Path,
        expected: &BookFileIdentity,
    ) -> Result<IdentityRemoval, String> {
        remove_file_if_identity(path, expected)
    }

    fn remove_dir(&self, path: &Path) -> Result<(), String> {
        fs::remove_dir(path).map_err(|error| format!("{}: {error}", path.display()))
    }

    fn identity(&self, path: &Path) -> Result<BookFileIdentity, String> {
        let input = fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
        BookFileIdentity::from_reader(input, path)
    }

    fn sync_dir(&self, path: &Path) -> Result<(), String> {
        sync_directory(path).map_err(|error| format!("{}: {error}", path.display()))
    }
}

/// Open without sharing, hash through that handle, then mark that same handle
/// for deletion. With sharing disabled, another process cannot replace the
/// pathname between verification and `FileDispositionInfo`; closing the handle
/// completes deletion of the verified file object.
#[cfg(windows)]
pub(crate) fn remove_file_if_identity(
    path: &Path,
    expected: &BookFileIdentity,
) -> Result<IdentityRemoval, String> {
    remove_file_if_identity_with_hook(path, expected, || {})
}

#[cfg(windows)]
fn remove_file_if_identity_with_hook(
    path: &Path,
    expected: &BookFileIdentity,
    before_delete: impl FnOnce(),
) -> Result<IdentityRemoval, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        DELETE, FILE_DISPOSITION_INFO, FILE_GENERIC_READ, FileDispositionInfo,
        SetFileInformationByHandle,
    };

    let mut file = match OpenOptions::new()
        .access_mode(FILE_GENERIC_READ.0 | DELETE.0)
        .share_mode(0)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(IdentityRemoval::Missing);
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let actual = BookFileIdentity::from_reader(&mut file, path)?;
    if &actual != expected {
        return Ok(IdentityRemoval::Mismatch);
    }

    // Test hook deliberately runs at the old race point. The exclusive handle
    // must make replacement fail before deletion is requested on this handle.
    before_delete();
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    }
    .map_err(|error| format!("{}: {error}", path.display()))?;
    drop(file);
    Ok(IdentityRemoval::Removed)
}

#[cfg(not(windows))]
pub(crate) fn remove_file_if_identity(
    path: &Path,
    expected: &BookFileIdentity,
) -> Result<IdentityRemoval, String> {
    let actual = match BookFileIdentity::read(path) {
        Ok(actual) => actual,
        Err(_) if !path.exists() => return Ok(IdentityRemoval::Missing),
        Err(error) => return Err(error),
    };
    if &actual != expected {
        return Ok(IdentityRemoval::Mismatch);
    }
    fs::remove_file(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(IdentityRemoval::Removed)
}

/// Windows needs `FILE_FLAG_BACKUP_SEMANTICS` to open a directory. A write
/// handle is intentional: `FlushFileBuffers` rejects a read-only directory
/// handle, while the namespace mutation already proves write permission on the
/// parent. On Unix, `File::sync_all` on the directory is the fsync barrier.
#[cfg(windows)]
fn sync_directory(path: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

    OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)?
        .sync_all()
}

#[cfg(not(windows))]
fn sync_directory(path: &Path) -> std::io::Result<()> {
    fs::File::open(path)?.sync_all()
}

/// Journal renames never replace an existing destination. On Windows,
/// `MOVEFILE_WRITE_THROUGH` also asks the filesystem to complete the move on
/// disk before returning; parent-directory sync below remains the common
/// commit barrier for create/rename/delete recovery.
#[cfg(windows)]
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    use windows::core::PCWSTR;

    let from_wide = from
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let to_wide = to.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    unsafe {
        MoveFileExW(
            PCWSTR(from_wide.as_ptr()),
            PCWSTR(to_wide.as_ptr()),
            MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|error| std::io::Error::other(error.to_string()))
}

#[cfg(not(windows))]
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    // The shipping platform uses the atomic Windows implementation above.
    // Preserve the pre-existing POSIX behavior for directory rename steps;
    // final file publication uses the no-clobber hard-link path below.
    fs::rename(from, to)
}

#[cfg(windows)]
pub(crate) fn publish_file_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    rename_no_replace(from, to)
}

#[cfg(not(windows))]
pub(crate) fn publish_file_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    // link(2) is atomic and fails with EEXIST instead of replacing `to`.
    // Removing the journal-owned staging link afterwards completes the move.
    fs::hard_link(from, to)?;
    fs::remove_file(from)
}

/// Verification and rename use the same handle. Denying delete sharing keeps
/// another process from replacing the checked pathname before this call ends;
/// read/write sharing still permits compatible readers of the page.
#[cfg(windows)]
fn rename_file_if_identity(
    from: &Path,
    to: &Path,
    identity: &BookRenameIdentity,
) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        DELETE, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FileRenameInfo, SetFileInformationByHandle,
    };
    let file = OpenOptions::new()
        .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .open(from)
        .map_err(|error| format!("{}: {error}", from.display()))?;
    if rename_identity_from_handle(&file).as_ref().ok() != Some(identity) {
        return Err(format!(
            "file identity changed; refusing to move unrelated file: {}",
            from.display()
        ));
    }
    let absolute = if to.is_absolute() {
        to.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join(to)
    };
    let mut name: Vec<u16> = absolute.as_os_str().encode_wide().collect();
    if name.is_empty() || name.contains(&0) {
        return Err("invalid journal rename destination".into());
    }
    let name_bytes = name
        .len()
        .checked_mul(2)
        .and_then(|bytes| u32::try_from(bytes).ok())
        .ok_or_else(|| "journal rename destination is too long".to_string())?;
    name.push(0);
    let bytes = (std::mem::offset_of!(FILE_RENAME_INFO, FileName) + name.len() * 2)
        .max(std::mem::size_of::<FILE_RENAME_INFO>());
    let mut storage = vec![0usize; bytes.div_ceil(std::mem::size_of::<usize>())];
    let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).RootDirectory = HANDLE::default();
        (*info).FileNameLength = name_bytes;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            name.len(),
        );
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfo,
            info.cast(),
            bytes as u32,
        )
    }
    .map_err(|error| format!("{} -> {}: {error}", from.display(), to.display()))
}

#[cfg(not(windows))]
fn rename_file_if_identity(
    from: &Path,
    to: &Path,
    identity: &BookRenameIdentity,
) -> Result<(), String> {
    if BookRenameIdentity::read(from).as_ref().ok() != Some(identity) {
        return Err(format!("file identity changed: {}", from.display()));
    }
    publish_file_no_replace(from, to)
        .map_err(|error| format!("{} -> {}: {error}", from.display(), to.display()))
}

fn apply_identity_rename<O: BookFileOps>(
    ops: &O,
    from: &Path,
    to: &Path,
    identity: &BookRenameIdentity,
) -> Result<(), String> {
    match (ops.state(from)?, ops.state(to)?) {
        (PathState::File, PathState::Missing) => {
            ops.rename_file_if_identity(from, to, identity)?;
        }
        (PathState::Missing, PathState::File) => {
            if ops.rename_identity(to)? != *identity {
                return Err(format!(
                    "file identity changed; refusing to move unrelated file: {}",
                    to.display()
                ));
            }
        }
        _ => {
            return Err(format!(
                "identity rename requires exactly one regular file: {} -> {}",
                from.display(),
                to.display()
            ));
        }
    }
    sync_rename_parents(ops, from, to)
}

fn apply_step<O: BookFileOps>(ops: &O, step: &BookFsStep) -> Result<(), String> {
    match step {
        BookFsStep::CreateDir { path } => match ops.state(path)? {
            PathState::Missing => {
                ops.create_dir(path)?;
                sync_parent(ops, path)
            }
            PathState::Directory => sync_parent(ops, path),
            _ => Err(format!(
                "directory destination is occupied: {}",
                path.display()
            )),
        },
        BookFsStep::Rename { from, to } => match (ops.state(from)?, ops.state(to)?) {
            (PathState::Missing, PathState::Missing) => Err(format!(
                "rename source and destination are both missing: {} -> {}",
                from.display(),
                to.display()
            )),
            (PathState::Missing, _) => sync_rename_parents(ops, from, to),
            (_, PathState::Missing) => {
                ops.rename_no_replace(from, to)
                    .map_err(|error| format!("{} -> {}: {error}", from.display(), to.display()))?;
                sync_rename_parents(ops, from, to)
            }
            _ => Err(format!(
                "rename source and destination both exist: {} -> {}",
                from.display(),
                to.display()
            )),
        },
        BookFsStep::RenameFile { from, to, identity } => {
            apply_identity_rename(ops, from, to, identity)
        }
        BookFsStep::CopyFile {
            from,
            to,
            staging,
            identity,
        } => apply_copy(ops, from, to, staging.as_deref(), identity),
        BookFsStep::MoveFile {
            from,
            to,
            staging,
            rollback_staging,
            identity,
        } => apply_move(
            ops,
            from,
            to,
            staging.as_deref(),
            rollback_staging.as_deref(),
            identity,
        ),
    }
}

fn rollback_step<O: BookFileOps>(ops: &O, step: &BookFsStep) -> Result<(), String> {
    match step {
        BookFsStep::CreateDir { path } => match ops.state(path)? {
            PathState::Missing => sync_parent(ops, path),
            PathState::Directory => {
                ops.remove_dir(path)?;
                sync_parent(ops, path)
            }
            _ => Err(format!(
                "rollback directory path is occupied: {}",
                path.display()
            )),
        },
        BookFsStep::Rename { from, to } => match (ops.state(from)?, ops.state(to)?) {
            (PathState::Missing, PathState::Missing) => Err(format!(
                "rollback rename source and destination are both missing: {} <- {}",
                from.display(),
                to.display()
            )),
            (_, PathState::Missing) => sync_rename_parents(ops, from, to),
            (PathState::Missing, _) => {
                ops.rename_no_replace(to, from)
                    .map_err(|error| format!("{} -> {}: {error}", to.display(), from.display()))?;
                sync_rename_parents(ops, from, to)
            }
            _ => Err(format!(
                "rollback rename source and destination both exist: {} <- {}",
                from.display(),
                to.display()
            )),
        },
        BookFsStep::RenameFile { from, to, identity } => {
            apply_identity_rename(ops, to, from, identity)
        }
        BookFsStep::CopyFile {
            from,
            to,
            staging,
            identity,
        } => rollback_copy(ops, from, to, staging.as_deref(), identity),
        BookFsStep::MoveFile {
            from,
            to,
            staging,
            rollback_staging,
            identity,
        } => rollback_move(
            ops,
            from,
            to,
            staging.as_deref(),
            rollback_staging.as_deref(),
            identity,
        ),
    }
}

fn sync_parent<O: BookFileOps>(ops: &O, path: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("filesystem path has no parent: {}", path.display()))?;
    ops.sync_dir(parent).map_err(|error| {
        format!(
            "parent directory sync failed for {}: {error}",
            path.display()
        )
    })
}

fn sync_rename_parents<O: BookFileOps>(ops: &O, from: &Path, to: &Path) -> Result<(), String> {
    sync_parent(ops, from)?;
    if from.parent() != to.parent() {
        sync_parent(ops, to)?;
    }
    Ok(())
}

fn require_identity<O: BookFileOps>(
    ops: &O,
    path: &Path,
    expected: &BookFileIdentity,
) -> Result<(), String> {
    let actual = ops.identity(path)?;
    if &actual == expected {
        Ok(())
    } else {
        Err(format!("file identity changed: {}", path.display()))
    }
}

fn expected_file_present<O: BookFileOps>(
    ops: &O,
    path: &Path,
    expected: &BookFileIdentity,
    role: &str,
) -> Result<bool, String> {
    match ops.state(path)? {
        PathState::Missing => Ok(false),
        PathState::File if ops.identity(path).as_ref() == Ok(expected) => Ok(true),
        PathState::File => Err(format!(
            "{role} identity differs; refusing to replace or delete unrelated file: {}",
            path.display()
        )),
        _ => Err(format!(
            "{role} is occupied by a non-file: {}",
            path.display()
        )),
    }
}

fn required_staging<'a>(
    staging: Option<&'a Path>,
    anchor: &Path,
    role: &str,
) -> Result<&'a Path, String> {
    let staging = staging.ok_or_else(|| {
        format!("legacy {role} plan has no journal staging path; retained for manual recovery")
    })?;
    let valid_name = staging
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(".miv-book-op-"));
    if staging == anchor || staging.parent() != anchor.parent() || !valid_name {
        return Err(format!(
            "invalid {role} journal staging path: {} (anchor {})",
            staging.display(),
            anchor.display()
        ));
    }
    Ok(staging)
}

fn prepare_staging<O: BookFileOps>(
    ops: &O,
    source: &Path,
    staging: &Path,
    identity: &BookFileIdentity,
) -> Result<(), String> {
    require_identity(ops, source, identity)?;
    match ops.state(staging)? {
        PathState::Missing => {}
        PathState::File if ops.identity(staging).as_ref() == Ok(identity) => {
            // Recovery may observe the create-new copy after file sync but
            // before the parent-directory barrier.
            return sync_parent(ops, staging);
        }
        PathState::File => {
            // Only the UUID-namespaced journal staging path may contain a
            // partial copy. It is never the user-visible final destination.
            ops.remove_file(staging)?;
            sync_parent(ops, staging)?;
        }
        _ => {
            return Err(format!(
                "journal staging path is occupied by a non-file: {}",
                staging.display()
            ));
        }
    }
    ops.copy_create_new(source, staging)?;
    require_identity(ops, staging, identity)?;
    sync_parent(ops, staging)
}

fn cleanup_owned_staging<O: BookFileOps>(ops: &O, staging: &Path) -> Result<(), String> {
    match ops.state(staging)? {
        PathState::Missing => sync_parent(ops, staging),
        PathState::File => {
            ops.remove_file(staging)?;
            sync_parent(ops, staging)
        }
        _ => Err(format!(
            "journal staging path is occupied by a non-file: {}",
            staging.display()
        )),
    }
}

fn publish_staging<O: BookFileOps>(
    ops: &O,
    staging: &Path,
    to: &Path,
    identity: &BookFileIdentity,
) -> Result<(), String> {
    // The final path was checked immediately before this call, but only the OS
    // no-clobber primitive closes the race with another process.
    ops.publish_file_no_replace(staging, to)
        .map_err(|error| format!("{} -> {}: {error}", staging.display(), to.display()))?;
    sync_rename_parents(ops, staging, to)?;
    require_identity(ops, to, identity)
}

fn remove_expected_file<O: BookFileOps>(
    ops: &O,
    path: &Path,
    identity: &BookFileIdentity,
    role: &str,
) -> Result<(), String> {
    match ops.remove_file_if_identity(path, identity)? {
        IdentityRemoval::Missing | IdentityRemoval::Removed => sync_parent(ops, path),
        IdentityRemoval::Mismatch => Err(format!(
            "{role} identity differs; refusing to delete unrelated file: {}",
            path.display()
        )),
    }
}

fn apply_copy<O: BookFileOps>(
    ops: &O,
    from: &Path,
    to: &Path,
    staging: Option<&Path>,
    identity: &BookFileIdentity,
) -> Result<(), String> {
    let staging = required_staging(staging, to, "copy")?;
    if expected_file_present(ops, to, identity, "copy destination")? {
        sync_parent(ops, to)?;
        cleanup_owned_staging(ops, staging)?;
        return Ok(());
    }
    if !expected_file_present(ops, from, identity, "copy source")? {
        return Err(format!("copy source is missing: {}", from.display()));
    }
    prepare_staging(ops, from, staging, identity)?;
    publish_staging(ops, staging, to, identity)
}

fn rollback_copy<O: BookFileOps>(
    ops: &O,
    _from: &Path,
    to: &Path,
    staging: Option<&Path>,
    identity: &BookFileIdentity,
) -> Result<(), String> {
    let staging = required_staging(staging, to, "copy rollback")?;
    // Validate the user-visible final path before touching even journal-owned
    // staging. A conflict must remain byte-for-byte intact with a diagnostic.
    let final_present = expected_file_present(ops, to, identity, "rollback copy destination")?;
    if !matches!(ops.state(staging)?, PathState::Missing | PathState::File) {
        return Err(format!(
            "journal staging path is occupied by a non-file: {}",
            staging.display()
        ));
    }
    if final_present {
        remove_expected_file(ops, to, identity, "rollback copy destination")?;
    } else {
        sync_parent(ops, to)?;
    }
    cleanup_owned_staging(ops, staging)
}

fn apply_move<O: BookFileOps>(
    ops: &O,
    from: &Path,
    to: &Path,
    staging: Option<&Path>,
    rollback_staging: Option<&Path>,
    identity: &BookFileIdentity,
) -> Result<(), String> {
    let staging = required_staging(staging, to, "move")?;
    // Validate the reverse path up front as well. A malformed legacy/tampered
    // journal must stop before forward mutation, not discover this on rollback.
    let _ = required_staging(rollback_staging, from, "move rollback")?;
    let final_present = expected_file_present(ops, to, identity, "move destination")?;
    let source_present = expected_file_present(ops, from, identity, "move source")?;
    if final_present {
        cleanup_owned_staging(ops, staging)?;
        sync_parent(ops, to)?;
        if source_present {
            remove_expected_file(ops, from, identity, "move source")?;
        } else {
            sync_parent(ops, from)?;
        }
        return Ok(());
    }

    if source_present {
        prepare_staging(ops, from, staging, identity)?;
    } else if expected_file_present(ops, staging, identity, "move staging")? {
        sync_parent(ops, staging)?;
    } else {
        return Err(format!(
            "move source, staging, and destination are all missing: {} -> {}",
            from.display(),
            to.display()
        ));
    }
    publish_staging(ops, staging, to, identity)?;
    if source_present {
        remove_expected_file(ops, from, identity, "move source")?;
    } else {
        sync_parent(ops, from)?;
    }
    Ok(())
}

fn rollback_move<O: BookFileOps>(
    ops: &O,
    from: &Path,
    to: &Path,
    staging: Option<&Path>,
    rollback_staging: Option<&Path>,
    identity: &BookFileIdentity,
) -> Result<(), String> {
    let staging = required_staging(staging, to, "move")?;
    let rollback_staging = required_staging(rollback_staging, from, "move rollback")?;

    // The final destination is the only path that may have been replaced by a
    // user after the crash. Validate it before any cleanup and stop on a
    // mismatch; never infer ownership merely because the original source is
    // present.
    let final_present = expected_file_present(ops, to, identity, "rollback move destination")?;
    let source_present = expected_file_present(ops, from, identity, "rollback move source")?;
    for path in [staging, rollback_staging] {
        if !matches!(ops.state(path)?, PathState::Missing | PathState::File) {
            return Err(format!(
                "journal staging path is occupied by a non-file: {}",
                path.display()
            ));
        }
    }

    if !source_present {
        let rollback_ready = matches!(ops.state(rollback_staging)?, PathState::File)
            && ops.identity(rollback_staging).as_ref() == Ok(identity);
        if !rollback_ready {
            let restore_source = if final_present {
                to
            } else if matches!(ops.state(staging)?, PathState::File)
                && ops.identity(staging).as_ref() == Ok(identity)
            {
                staging
            } else {
                return Err(format!(
                    "rollback move has no intact journal-owned copy: {} <- {}",
                    from.display(),
                    to.display()
                ));
            };
            prepare_staging(ops, restore_source, rollback_staging, identity)?;
        } else {
            sync_parent(ops, rollback_staging)?;
        }
        publish_staging(ops, rollback_staging, from, identity)?;
    } else {
        sync_parent(ops, from)?;
        cleanup_owned_staging(ops, rollback_staging)?;
    }

    if final_present {
        remove_expected_file(ops, to, identity, "rollback move destination")?;
    } else {
        sync_parent(ops, to)?;
    }
    cleanup_owned_staging(ops, staging)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[derive(Clone, Copy)]
    enum Fault {
        Rename,
        Delete,
        Copy,
        Sync,
    }

    struct FaultOps {
        fault: Fault,
        failures: Cell<usize>,
    }

    impl FaultOps {
        fn new(fault: Fault) -> Self {
            Self {
                fault,
                failures: Cell::new(0),
            }
        }

        fn fail(&self, message: &str) -> String {
            self.failures.set(self.failures.get() + 1);
            message.to_string()
        }
    }

    impl BookFileOps for FaultOps {
        fn state(&self, path: &Path) -> Result<PathState, String> {
            RealBookFileOps.state(path)
        }

        fn create_dir(&self, path: &Path) -> Result<(), String> {
            RealBookFileOps.create_dir(path)
        }

        fn rename_no_replace(&self, from: &Path, to: &Path) -> Result<(), std::io::Error> {
            match self.fault {
                Fault::Rename => {
                    self.failures.set(self.failures.get() + 1);
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "injected rename failure",
                    ))
                }
                _ => RealBookFileOps.rename_no_replace(from, to),
            }
        }

        fn rename_file_if_identity(
            &self,
            from: &Path,
            to: &Path,
            identity: &BookRenameIdentity,
        ) -> Result<(), String> {
            if matches!(self.fault, Fault::Rename) {
                Err(self.fail("injected rename failure"))
            } else {
                RealBookFileOps.rename_file_if_identity(from, to, identity)
            }
        }

        fn publish_file_no_replace(&self, from: &Path, to: &Path) -> Result<(), std::io::Error> {
            self.rename_no_replace(from, to)
        }

        fn copy_create_new(&self, from: &Path, to: &Path) -> Result<(), String> {
            if matches!(self.fault, Fault::Copy) {
                Err(self.fail("injected copy failure"))
            } else {
                RealBookFileOps.copy_create_new(from, to)
            }
        }

        fn remove_file(&self, path: &Path) -> Result<(), String> {
            if matches!(self.fault, Fault::Delete) {
                Err(self.fail("injected delete failure"))
            } else {
                RealBookFileOps.remove_file(path)
            }
        }

        fn remove_file_if_identity(
            &self,
            path: &Path,
            expected: &BookFileIdentity,
        ) -> Result<IdentityRemoval, String> {
            if matches!(self.fault, Fault::Delete) {
                Err(self.fail("injected delete failure"))
            } else {
                RealBookFileOps.remove_file_if_identity(path, expected)
            }
        }

        fn remove_dir(&self, path: &Path) -> Result<(), String> {
            RealBookFileOps.remove_dir(path)
        }

        fn identity(&self, path: &Path) -> Result<BookFileIdentity, String> {
            RealBookFileOps.identity(path)
        }

        fn sync_dir(&self, path: &Path) -> Result<(), String> {
            if matches!(self.fault, Fault::Sync) {
                Err(self.fail("injected directory sync failure"))
            } else {
                RealBookFileOps.sync_dir(path)
            }
        }
    }

    fn file_step(move_file: bool) -> (tempfile::TempDir, BookFsOperationPlan) {
        let temp = tempfile::tempdir().unwrap();
        let from = temp.path().join("from.jpg");
        let to = temp.path().join("to.jpg");
        let staging = temp.path().join(".miv-book-op-test-forward.tmp");
        let rollback_staging = temp.path().join(".miv-book-op-test-rollback.tmp");
        std::fs::write(&from, b"identity").unwrap();
        let identity = BookFileIdentity::read(&from).unwrap();
        let step = if move_file {
            BookFsStep::MoveFile {
                from,
                to,
                staging: Some(staging),
                rollback_staging: Some(rollback_staging),
                identity,
            }
        } else {
            BookFsStep::CopyFile {
                from,
                to,
                staging: Some(staging),
                identity,
            }
        };
        let plan = BookFsOperationPlan::new(vec![step]);
        execute_forward_with(&RealBookFileOps, &plan, 0, &mut |_| Ok(())).unwrap();
        (temp, plan)
    }

    #[test]
    fn transfer_rollback_propagates_rename_copy_and_delete_failures() {
        let (_temp, rename_plan) = file_step(true);
        let rename_ops = FaultOps::new(Fault::Rename);
        let error = execute_rollback_with(&rename_ops, &rename_plan, 1, &mut |_| Ok(()))
            .expect_err("rename rollback must fail");
        assert!(error.message.contains("injected rename failure"));

        let (_temp, copy_plan) = file_step(true);
        let copy_ops = FaultOps::new(Fault::Copy);
        let error = execute_rollback_with(&copy_ops, &copy_plan, 1, &mut |_| Ok(()))
            .expect_err("cross-device copy rollback must fail");
        assert!(error.message.contains("injected copy failure"));

        let (_temp, delete_plan) = file_step(false);
        let delete_ops = FaultOps::new(Fault::Delete);
        let error = execute_rollback_with(&delete_ops, &delete_plan, 1, &mut |_| Ok(()))
            .expect_err("copy destination delete rollback must fail");
        assert!(error.message.contains("injected delete failure"));
    }

    #[test]
    fn conflicting_final_file_is_never_deleted_by_forward_or_rollback() {
        for move_file in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let from = temp.path().join("from.jpg");
            let to = temp.path().join("to.jpg");
            let staging = temp.path().join(".miv-book-op-conflict-forward.tmp");
            let rollback_staging = temp.path().join(".miv-book-op-conflict-rollback.tmp");
            std::fs::write(&from, b"planned").unwrap();
            std::fs::write(&to, b"external").unwrap();
            let identity = BookFileIdentity::read(&from).unwrap();
            let step = if move_file {
                BookFsStep::MoveFile {
                    from: from.clone(),
                    to: to.clone(),
                    staging: Some(staging.clone()),
                    rollback_staging: Some(rollback_staging),
                    identity,
                }
            } else {
                BookFsStep::CopyFile {
                    from: from.clone(),
                    to: to.clone(),
                    staging: Some(staging.clone()),
                    identity,
                }
            };
            let plan = BookFsOperationPlan::new(vec![step]);
            let error = execute_forward_with(&RealBookFileOps, &plan, 0, &mut |_| Ok(()))
                .expect_err("external destination must block forward recovery");
            assert!(error.message.contains("unrelated file"));
            assert_eq!(std::fs::read(&to).unwrap(), b"external");
            assert_eq!(std::fs::read(&from).unwrap(), b"planned");
            assert!(!staging.exists());

            let error = execute_rollback_with(&RealBookFileOps, &plan, 1, &mut |_| Ok(()))
                .expect_err("external destination must block rollback recovery");
            assert!(error.message.contains("unrelated file"));
            assert_eq!(std::fs::read(&to).unwrap(), b"external");
            assert_eq!(std::fs::read(&from).unwrap(), b"planned");
        }

        for move_file in [false, true] {
            let (temp, plan) = file_step(move_file);
            let from = temp.path().join("from.jpg");
            let to = temp.path().join("to.jpg");
            std::fs::remove_file(&to).unwrap();
            std::fs::write(&to, b"external-after-crash").unwrap();

            let error = execute_rollback_with(&RealBookFileOps, &plan, 1, &mut |_| Ok(()))
                .expect_err("external replacement must block applied-step rollback");
            assert!(error.message.contains("unrelated file"));
            assert_eq!(std::fs::read(&to).unwrap(), b"external-after-crash");
            assert_eq!(from.exists(), !move_file);
        }
    }

    #[cfg(windows)]
    #[test]
    fn identity_checked_delete_blocks_mock_replacement_at_delete_boundary() {
        use std::cell::RefCell;

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("destination.jpg");
        let displaced = temp.path().join("displaced.jpg");
        std::fs::write(&path, b"journal-owned").unwrap();
        let identity = BookFileIdentity::read(&path).unwrap();
        let replacement_attempt = RefCell::new(None);

        let outcome = remove_file_if_identity_with_hook(&path, &identity, || {
            // This hook is exactly where the former implementation closed the
            // checked handle and called path-based remove_file. Mock an external
            // replacement there; the exclusive verified handle must reject it.
            let result = std::fs::rename(&path, &displaced)
                .and_then(|_| std::fs::write(&path, b"unrelated replacement"));
            *replacement_attempt.borrow_mut() = Some(result);
        })
        .unwrap();

        assert_eq!(outcome, IdentityRemoval::Removed);
        assert!(
            replacement_attempt
                .into_inner()
                .expect("replacement hook ran")
                .is_err(),
            "an external replacement must not pass the exclusive verified handle"
        );
        assert!(!path.exists());
        assert!(!displaced.exists());
    }

    #[test]
    fn final_publication_uses_persisted_staging_and_never_exposes_partial_copy() {
        let temp = tempfile::tempdir().unwrap();
        let from = temp.path().join("from.jpg");
        let to = temp.path().join("to.jpg");
        let staging = temp.path().join(".miv-book-op-partial-forward.tmp");
        std::fs::write(&from, b"complete-source").unwrap();
        std::fs::write(&staging, b"partial").unwrap();
        let identity = BookFileIdentity::read(&from).unwrap();
        let plan = BookFsOperationPlan::new(vec![BookFsStep::CopyFile {
            from,
            to: to.clone(),
            staging: Some(staging.clone()),
            identity,
        }]);

        execute_forward_with(&RealBookFileOps, &plan, 0, &mut |_| Ok(())).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"complete-source");
        assert!(!staging.exists());
        let json = serde_json::to_string(&plan).unwrap();
        assert!(json.contains(".miv-book-op-partial-forward.tmp"));
    }

    #[test]
    fn namespace_sync_failure_keeps_current_step_out_of_durable_progress() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("created");
        let plan = BookFsOperationPlan::new(vec![BookFsStep::CreateDir { path: path.clone() }]);
        let ops = FaultOps::new(Fault::Sync);
        let mut progress = Vec::new();
        let error = execute_forward_with(&ops, &plan, 0, &mut |next| {
            progress.push(next);
            Ok(())
        })
        .expect_err("directory barrier failure must block progress");
        assert!(error.message.contains("injected directory sync failure"));
        assert_eq!(error.affected_steps, 1);
        assert!(progress.is_empty());
        assert!(path.is_dir(), "mutation may precede the failed barrier");

        let rename_temp = tempfile::tempdir().unwrap();
        let from = rename_temp.path().join("from");
        let to = rename_temp.path().join("to");
        std::fs::write(&from, b"rename").unwrap();
        let rename_plan = BookFsOperationPlan::new(vec![BookFsStep::Rename {
            from: from.clone(),
            to: to.clone(),
        }]);
        let mut progress = Vec::new();
        execute_forward_with(&ops, &rename_plan, 0, &mut |next| {
            progress.push(next);
            Ok(())
        })
        .expect_err("rename barrier failure must block progress");
        assert!(progress.is_empty());
        assert!(!from.exists() && to.exists());

        let (copy_temp, copy_plan) = file_step(false);
        let copy_to = copy_temp.path().join("to.jpg");
        let mut progress = Vec::new();
        execute_rollback_with(&ops, &copy_plan, 1, &mut |next| {
            progress.push(next);
            Ok(())
        })
        .expect_err("remove-file barrier failure must block rollback progress");
        assert!(progress.is_empty());
        assert!(!copy_to.exists());

        let remove_dir_temp = tempfile::tempdir().unwrap();
        let created = remove_dir_temp.path().join("created");
        std::fs::create_dir(&created).unwrap();
        let remove_dir_plan = BookFsOperationPlan::new(vec![BookFsStep::CreateDir {
            path: created.clone(),
        }]);
        let mut progress = Vec::new();
        execute_rollback_with(&ops, &remove_dir_plan, 1, &mut |next| {
            progress.push(next);
            Ok(())
        })
        .expect_err("remove-dir barrier failure must block rollback progress");
        assert!(progress.is_empty());
        assert!(!created.exists());
    }

    #[test]
    fn direct_rename_checks_source_and_recovery_identity_without_touching_replacements() {
        for forward_applied in [false, true] {
            for rollback in [false, true] {
                let temp = tempfile::tempdir().unwrap();
                let from = temp.path().join("from.mp4");
                let to = temp.path().join("to.mp4");
                fs::write(&from, b"original").unwrap();
                let identity = BookRenameIdentity::read(&from).unwrap();
                assert!(identity.is_same_volume(temp.path()).unwrap());
                let plan = BookFsOperationPlan::new(vec![BookFsStep::RenameFile {
                    from: from.clone(),
                    to: to.clone(),
                    identity,
                }]);
                if forward_applied {
                    execute_forward(&plan, 0, |_| Ok(())).unwrap();
                }
                let occupied = if forward_applied { &to } else { &from };
                // Keep the original object alive so the filesystem cannot
                // immediately recycle its ID for the replacement.
                let displaced = temp.path().join("displaced");
                fs::rename(occupied, &displaced).unwrap();
                fs::write(occupied, b"replacement").unwrap();
                let result = if rollback {
                    execute_rollback(&plan, 1, |_| Ok(()))
                } else {
                    execute_forward(&plan, 0, |_| Ok(()))
                };
                assert!(result.unwrap_err().message.contains("identity changed"));
                assert_eq!(fs::read(occupied).unwrap(), b"replacement");
                assert_eq!(fs::read(&displaced).unwrap(), b"original");
                assert_eq!(from.exists(), !forward_applied);
                assert_eq!(to.exists(), forward_applied);
            }
        }
    }

    #[test]
    fn direct_rename_is_idempotent_and_does_not_replace_destination() {
        let temp = tempfile::tempdir().unwrap();
        let from = temp.path().join("from.mp4");
        let to = temp.path().join("to.mp4");
        fs::write(&from, b"video").unwrap();
        let identity = BookRenameIdentity::read(&from).unwrap();
        let plan = BookFsOperationPlan::new(vec![BookFsStep::RenameFile {
            from: from.clone(),
            to: to.clone(),
            identity: identity.clone(),
        }]);
        fs::write(&to, b"external").unwrap();
        assert!(execute_forward(&plan, 0, |_| Ok(())).is_err());
        assert_eq!(fs::read(&from).unwrap(), b"video");
        assert_eq!(fs::read(&to).unwrap(), b"external");
        fs::remove_file(&to).unwrap();
        let serialized = serde_json::to_string(&plan).unwrap();
        let plan: BookFsOperationPlan = serde_json::from_str(&serialized).unwrap();
        execute_forward(&plan, 0, |_| Ok(())).unwrap();
        execute_forward(&plan, 0, |_| Ok(())).unwrap();
        assert_eq!(BookRenameIdentity::read(&to).unwrap(), identity);
        execute_rollback(&plan, 1, |_| Ok(())).unwrap();
        execute_rollback(&plan, 1, |_| Ok(())).unwrap();
        assert_eq!(BookRenameIdentity::read(&from).unwrap(), identity);
    }

    #[test]
    fn completed_direct_rename_prefix_rejects_replaced_target_before_continuation() {
        let temp = tempfile::tempdir().unwrap();
        let from = temp.path().join("from.mp4");
        let to = temp.path().join("to.mp4");
        let later = temp.path().join("later");
        fs::write(&from, b"video").unwrap();
        let plan = BookFsOperationPlan::new(vec![
            BookFsStep::RenameFile {
                from: from.clone(),
                to: to.clone(),
                identity: BookRenameIdentity::read(&from).unwrap(),
            },
            BookFsStep::CreateDir {
                path: later.clone(),
            },
        ]);
        execute_forward(
            &BookFsOperationPlan::new(plan.steps[..1].to_vec()),
            0,
            |_| Ok(()),
        )
        .unwrap();
        fs::rename(&to, temp.path().join("displaced")).unwrap();
        fs::write(&to, b"unrelated").unwrap();
        for pending in [1, 2] {
            let mut progress = Vec::new();
            let error = execute_forward(&plan, pending, |next| {
                progress.push(next);
                Ok(())
            })
            .unwrap_err();
            assert!(error.message.contains("identity changed"));
            assert!(progress.is_empty());
            assert!(!from.exists() && !later.exists());
            assert_eq!(fs::read(&to).unwrap(), b"unrelated");
        }
    }

    #[test]
    fn interrupted_swap_rollback_resumes_only_its_durable_prefix() {
        for progress_failure in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let a = temp.path().join("a.mp4");
            let b = temp.path().join("b.mp4");
            let ta = temp.path().join(".a.tmp");
            let tb = temp.path().join(".b.tmp");
            fs::write(&a, b"a").unwrap();
            fs::write(&b, b"b").unwrap();
            let ia = BookRenameIdentity::read(&a).unwrap();
            let ib = BookRenameIdentity::read(&b).unwrap();
            let plan = BookFsOperationPlan::new(vec![
                BookFsStep::RenameFile {
                    from: a.clone(),
                    to: ta.clone(),
                    identity: ia.clone(),
                },
                BookFsStep::RenameFile {
                    from: b.clone(),
                    to: tb.clone(),
                    identity: ib.clone(),
                },
                BookFsStep::RenameFile {
                    from: ta.clone(),
                    to: b.clone(),
                    identity: ia,
                },
                BookFsStep::RenameFile {
                    from: tb.clone(),
                    to: a.clone(),
                    identity: ib,
                },
            ]);
            execute_forward(&plan, 0, |_| Ok(())).unwrap();
            // Resolve completed identities through later moves of the swap,
            // including a last move whose progress write was interrupted.
            execute_forward(&plan, 3, |_| Ok(())).unwrap();
            execute_forward(&plan, 4, |_| Ok(())).unwrap();
            let mut durable = 4;
            let mut progress = Vec::new();
            if progress_failure {
                // The second inverse succeeds but its DB progress write fails.
                let error = execute_rollback(&plan, 4, |remaining| {
                    if remaining == 2 {
                        return Err("injected DB failure".into());
                    }
                    durable = remaining;
                    progress.push(remaining);
                    Ok(())
                })
                .unwrap_err();
                assert_eq!(error.affected_steps, 3);
                assert_eq!(durable, 3);
                assert_eq!(progress, vec![3]);
                assert!(!a.exists() && !b.exists());
                assert_eq!(fs::read(&ta).unwrap(), b"a");
                assert_eq!(fs::read(&tb).unwrap(), b"b");
            } else {
                // Persist one inverse then simulate the next rename failing.
                rollback_step(&RealBookFileOps, &plan.steps[3]).unwrap();
                durable = 3;
                let ops = FaultOps::new(Fault::Rename);
                let error = execute_rollback_with(&ops, &plan, durable, &mut |_| {
                    panic!("no progress may be recorded after the failed inverse")
                })
                .unwrap_err();
                assert_eq!(error.affected_steps, 3);
                assert_eq!(ops.failures.get(), 1);
                assert_eq!(fs::read(&b).unwrap(), b"a");
                assert_eq!(fs::read(&tb).unwrap(), b"b");
                assert!(!a.exists() && !ta.exists());
            }
            // Startup recovery reloads the same plan and last durable marker.
            let plan: BookFsOperationPlan =
                serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
            execute_rollback(&plan, durable, |_| Ok(())).unwrap();
            assert_eq!(fs::read(&a).unwrap(), b"a");
            assert_eq!(fs::read(&b).unwrap(), b"b");
            assert!(!ta.exists() && !tb.exists());
        }
    }

    #[test]
    fn direct_move_and_ordinary_compaction_resume_interrupted_rollback() {
        for progress_failure in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let source = temp.path().join("source");
            let target = temp.path().join("target");
            fs::create_dir(&source).unwrap();
            fs::create_dir(&target).unwrap();
            let a = source.join("0001_A.jpg");
            let video = source.join("0002_B.mp4");
            let c = source.join("0003_C.jpg");
            let destination = target.join("0001_B.mp4");
            let ta = source.join(".a.tmp");
            let tc = source.join(".c.tmp");
            let final_a = source.join("0002_A.jpg");
            let final_c = source.join("0001_C.jpg");
            fs::write(&a, b"a").unwrap();
            fs::write(&video, b"video").unwrap();
            fs::write(&c, b"c").unwrap();
            let plan = BookFsOperationPlan::new(vec![
                BookFsStep::RenameFile {
                    from: video.clone(),
                    to: destination.clone(),
                    identity: BookRenameIdentity::read(&video).unwrap(),
                },
                BookFsStep::Rename {
                    from: a.clone(),
                    to: ta.clone(),
                },
                BookFsStep::Rename {
                    from: c.clone(),
                    to: tc.clone(),
                },
                BookFsStep::Rename {
                    from: ta.clone(),
                    to: final_a.clone(),
                },
                BookFsStep::Rename {
                    from: tc.clone(),
                    to: final_c.clone(),
                },
            ]);
            execute_forward(&plan, 0, |_| Ok(())).unwrap();
            let durable;
            if progress_failure {
                let mut marker = 5;
                let error = execute_rollback(&plan, 5, |remaining| {
                    if remaining == 3 {
                        return Err("injected DB failure".into());
                    }
                    marker = remaining;
                    Ok(())
                })
                .unwrap_err();
                assert_eq!(error.affected_steps, 4);
                durable = marker;
                assert!(!final_a.exists());
                assert_eq!(fs::read(&ta).unwrap(), b"a");
            } else {
                rollback_step(&RealBookFileOps, &plan.steps[4]).unwrap();
                durable = 4;
                let fault = FaultOps::new(Fault::Rename);
                let error = execute_rollback_with(&fault, &plan, durable, &mut |_| {
                    panic!("failed inverse must not record progress")
                })
                .unwrap_err();
                assert_eq!(error.affected_steps, 4);
                assert_eq!(fault.failures.get(), 1);
                assert_eq!(fs::read(&final_a).unwrap(), b"a");
            }
            assert!(!video.exists());
            assert_eq!(fs::read(&destination).unwrap(), b"video");
            assert_eq!(fs::read(&tc).unwrap(), b"c");
            let restarted: BookFsOperationPlan =
                serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
            execute_rollback(&restarted, durable, |_| Ok(())).unwrap();
            assert_eq!(fs::read(&a).unwrap(), b"a");
            assert_eq!(fs::read(&video).unwrap(), b"video");
            assert_eq!(fs::read(&c).unwrap(), b"c");
            assert!(!destination.exists() && !ta.exists() && !tc.exists());
        }
    }

    #[test]
    fn swapped_source_copy_failure_resumes_interrupted_rollback_without_swapping_twice() {
        for failed_progress in [4, 3] {
            let temp = tempfile::tempdir().unwrap();
            let a = temp.path().join("0001_same.mp4");
            let b = temp.path().join("0002_same.mp4");
            let ta = temp.path().join(".swap-a.tmp");
            let tb = temp.path().join(".swap-b.tmp");
            let destination = temp.path().join("copy.mp4");
            let staging = temp.path().join(".miv-book-op-copy-forward.tmp");
            fs::write(&a, b"original-a").unwrap();
            fs::write(&b, b"original-b").unwrap();
            let identity = BookFileIdentity::read(&b).unwrap();
            let plan = BookFsOperationPlan::new(vec![
                BookFsStep::Rename {
                    from: a.clone(),
                    to: ta.clone(),
                },
                BookFsStep::Rename {
                    from: b.clone(),
                    to: tb.clone(),
                },
                BookFsStep::Rename {
                    from: ta.clone(),
                    to: b.clone(),
                },
                BookFsStep::Rename {
                    from: tb.clone(),
                    to: a.clone(),
                },
                BookFsStep::CopyFile {
                    from: a.clone(),
                    to: destination.clone(),
                    staging: Some(staging.clone()),
                    identity,
                },
            ]);
            let copy_fault = FaultOps::new(Fault::Copy);
            let mut forward_marker = 0;
            let forward = execute_forward_with(&copy_fault, &plan, 0, &mut |next| {
                forward_marker = next;
                Ok(())
            })
            .unwrap_err();
            assert!(forward.message.contains("injected copy failure"));
            assert_eq!(forward_marker, 4);
            assert_eq!(forward.affected_steps, 5);
            assert_eq!(fs::read(&a).unwrap(), b"original-b");
            assert_eq!(fs::read(&b).unwrap(), b"original-a");
            // A real failed copy may leave partial journal-owned staging data.
            fs::write(&staging, b"partial-copy").unwrap();
            let mut durable = forward.affected_steps;
            let rollback = execute_rollback(&plan, durable, |remaining| {
                if remaining == failed_progress {
                    return Err("injected rollback progress failure".into());
                }
                durable = remaining;
                Ok(())
            })
            .unwrap_err();
            assert_eq!(rollback.affected_steps, durable);
            assert_eq!(durable, failed_progress + 1);
            assert!(!destination.exists() && !staging.exists() && !ta.exists());
            assert_eq!(fs::read(&b).unwrap(), b"original-a");
            if failed_progress == 4 {
                assert_eq!(fs::read(&a).unwrap(), b"original-b");
                assert!(!tb.exists());
            } else {
                assert!(!a.exists());
                assert_eq!(fs::read(&tb).unwrap(), b"original-b");
            }
            // Reload the durable plan and marker exactly as startup recovery does.
            let restarted: BookFsOperationPlan =
                serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
            execute_rollback(&restarted, durable, |_| Ok(())).unwrap();
            assert_eq!(fs::read(&a).unwrap(), b"original-a");
            assert_eq!(fs::read(&b).unwrap(), b"original-b");
            assert!(!destination.exists() && !staging.exists() && !ta.exists() && !tb.exists());
        }
    }

    #[test]
    fn legacy_journal_steps_still_deserialize_and_rename_recovers() {
        let temp = tempfile::tempdir().unwrap();
        let from = temp.path().join("old.jpg");
        let to = temp.path().join("new.jpg");
        let json = serde_json::json!({ "steps": [
            { "Rename": { "from": from, "to": to } },
            { "CopyFile": { "from": "x", "to": "y", "identity": {
                "len": 0, "sha256": vec![0; 32]
            } } },
            { "MoveFile": { "from": "x", "to": "y", "identity": {
                "len": 0, "sha256": vec![0; 32]
            } } }
        ] });
        let legacy: BookFsOperationPlan = serde_json::from_value(json).unwrap();
        assert!(matches!(
            legacy.steps[1],
            BookFsStep::CopyFile { staging: None, .. }
        ));
        assert!(matches!(
            legacy.steps[2],
            BookFsStep::MoveFile {
                staging: None,
                rollback_staging: None,
                ..
            }
        ));
        let plan = BookFsOperationPlan::new(vec![legacy.steps[0].clone()]);
        fs::write(&from, b"legacy").unwrap();
        execute_forward(&plan, 0, |_| Ok(())).unwrap();
        execute_rollback(&plan, 1, |_| Ok(())).unwrap();
        assert_eq!(fs::read(from).unwrap(), b"legacy");
    }

    #[test]
    fn reorder_rollback_stops_at_first_failure_and_keeps_persisted_temp_names() {
        for applied_steps in [2usize, 4usize] {
            let temp = tempfile::tempdir().unwrap();
            let a = temp.path().join("a.jpg");
            let b = temp.path().join("b.jpg");
            let temp_a = temp.path().join(".persisted-a.tmp");
            let temp_b = temp.path().join(".persisted-b.tmp");
            std::fs::write(&a, b"a").unwrap();
            std::fs::write(&b, b"b").unwrap();
            let plan = BookFsOperationPlan::new(vec![
                BookFsStep::Rename {
                    from: a.clone(),
                    to: temp_a.clone(),
                },
                BookFsStep::Rename {
                    from: b.clone(),
                    to: temp_b.clone(),
                },
                BookFsStep::Rename {
                    from: temp_a.clone(),
                    to: b,
                },
                BookFsStep::Rename {
                    from: temp_b.clone(),
                    to: a,
                },
            ]);
            let prefix = BookFsOperationPlan::new(plan.steps[..applied_steps].to_vec());
            execute_forward_with(&RealBookFileOps, &prefix, 0, &mut |_| Ok(())).unwrap();

            let fault_ops = FaultOps::new(Fault::Rename);
            let error = execute_rollback_with(&fault_ops, &plan, applied_steps, &mut |_| Ok(()))
                .expect_err("injected reorder rollback must fail");
            assert_eq!(fault_ops.failures.get(), 1, "stop at the failed inverse");
            assert_eq!(error.affected_steps, applied_steps);
            assert_eq!(error.message.matches("step ").count(), 1);
            let json = serde_json::to_string(&plan).unwrap();
            assert!(json.contains(".persisted-a.tmp"));
            assert!(json.contains(".persisted-b.tmp"));
        }
    }
}
