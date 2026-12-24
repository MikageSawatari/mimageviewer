//! Shared staging ownership and append commit boundary for animation exports.
use crate::anim_export::check_cancel;
use crate::book_fs_journal::{BookFileIdentity, IdentityRemoval, remove_file_if_identity};
use crate::depth_export::ExportFailure;
use std::path::{Path, PathBuf};
use std::sync::{atomic::AtomicBool, mpsc::Sender};

pub(crate) struct BookExportTarget {
    pub root: PathBuf,
    pub name: String,
    pub tx: Sender<Result<crate::books::BookOpResult, String>>,
}

pub(crate) struct ExportTempDir(pub(crate) PathBuf, pub(crate) &'static str);
impl Drop for ExportTempDir {
    fn drop(&mut self) {
        // Encoder partials are owned by mvexport::PartialOutput (TempPath),
        // which removes them on failure/unwind. Never enumerate and delete here.
        if let Err(error) = std::fs::remove_dir(&self.0) {
            crate::logger::log(format!(
                "[{}] 一時フォルダが残っています: {}: {error}",
                self.1,
                self.0.display()
            ));
        }
    }
}

pub(crate) struct ExportTempFile {
    tool: &'static str,
    path: PathBuf,
    identity: BookFileIdentity,
}

impl ExportTempFile {
    pub(crate) fn capture(path: PathBuf, tool: &'static str) -> Result<Self, ExportFailure> {
        let identity = BookFileIdentity::read(&path).map_err(|error| {
            crate::logger::log(format!(
                "[{}] 一時ファイルの所有を確認できないため残します: {}: {error}",
                tool,
                path.display()
            ));
            error
        })?;
        Ok(Self {
            path,
            identity,
            tool,
        })
    }
}

impl Drop for ExportTempFile {
    fn drop(&mut self) {
        match remove_file_if_identity(&self.path, &self.identity) {
            Ok(IdentityRemoval::Missing | IdentityRemoval::Removed) => {}
            Ok(IdentityRemoval::Mismatch) => crate::logger::log(format!(
                "[{}] 一時ファイルが差し替わっているため残します: {}",
                self.tool,
                self.path.display()
            )),
            Err(error) => crate::logger::log(format!(
                "[{}] 一時ファイルの所有を確認して削除できないため残します: {}: {error}",
                self.tool,
                self.path.display()
            )),
        }
    }
}

/// Encode in an exclusive staging directory, then publish through the existing
/// append owner. The final rename is the cancellation commit point.
pub(crate) fn encode_to_book(
    data: &Path,
    target: &BookExportTarget,
    filename: &str,
    extension: &str,
    tool: &'static str,
    temporary_prefix: &str,
    cancel: &AtomicBool,
    encode: impl FnOnce(&Path) -> Result<(PathBuf, bool), ExportFailure>,
) -> Result<Box<crate::books::BookAppendSummary>, ExportFailure> {
    check_cancel(cancel)?;
    let directory = data.join(format!("{temporary_prefix}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(data).map_err(|error| error.to_string())?;
    std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
    let temporary = directory.join(format!("output.{extension}"));
    let _directory_cleanup = ExportTempDir(directory, tool);
    let (encoded, _) = encode(&temporary)?;
    let _output_cleanup = ExportTempFile::capture(encoded.clone(), tool)?;
    check_cancel(cancel)?;
    crate::books::append_exported_file(
        data.to_owned(),
        target.root.clone(),
        target.name.clone(),
        encoded,
        filename.to_owned(),
        cancel,
    )
    .map(Box::new)
    .map_err(|error| {
        if error == crate::books::EXPORT_APPEND_CANCELLED {
            ExportFailure::Cancelled
        } else {
            error.into()
        }
    })
}
