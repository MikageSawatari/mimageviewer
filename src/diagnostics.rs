//! 診断ZIPの非同期書き出し。UIは要求と結果の投影だけを扱う。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[derive(Clone, Debug)]
pub(crate) struct SavedExport {
    pub path: PathBuf,
    pub evidence_incomplete: bool,
}

/// PreferencesStateへの投影。worker/結果の所有者はAppだけ。
#[derive(Clone, Debug, Default)]
pub(crate) enum ExportView {
    #[default]
    Idle,
    Running,
    Finished(Result<SavedExport, String>),
}

#[derive(Default)]
pub(crate) enum ExportOwner {
    #[default]
    Idle,
    Running {
        receiver: mpsc::Receiver<Result<SavedExport, String>>,
        retired: Arc<AtomicBool>,
    },
    Finished(Result<SavedExport, String>),
}

impl ExportOwner {
    pub fn view(&self) -> ExportView {
        match self {
            Self::Idle => ExportView::Idle,
            Self::Running { .. } => ExportView::Running,
            Self::Finished(result) => ExportView::Finished(result.clone()),
        }
    }

    pub fn submit(&mut self, ctx: &egui::Context) {
        self.submit_worker(ctx, export_diagnostics_zip);
    }

    fn submit_worker(
        &mut self,
        ctx: &egui::Context,
        work: impl FnOnce(&AtomicBool) -> Result<SavedExport, String> + Send + 'static,
    ) {
        if matches!(self, Self::Running { .. }) {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let retired = Arc::new(AtomicBool::new(false));
        let worker_retired = retired.clone();
        let ctx = ctx.clone();
        match std::thread::Builder::new()
            .name("diagnostics-export".into())
            .spawn(move || {
                let result = work(&worker_retired);
                if !worker_retired.load(Ordering::Acquire) {
                    let _ = sender.send(result);
                    ctx.request_repaint();
                }
            }) {
            Ok(_) => *self = Self::Running { receiver, retired },
            Err(error) => {
                *self = Self::Finished(Err(format!("書き出しworkerを開始できません: {error}")))
            }
        }
    }

    pub fn poll(&mut self) {
        if let Self::Running { receiver, .. } = self {
            match receiver.try_recv() {
                Ok(result) => *self = Self::Finished(result),
                Err(mpsc::TryRecvError::Disconnected) => {
                    *self = Self::Finished(Err("書き出しworkerが終了しました".into()));
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    pub fn retire(&mut self) {
        if let Self::Running { retired, .. } = self {
            retired.store(true, Ordering::Release);
        }
        *self = Self::Idle;
    }
}

/// Worker専用。barrier失敗時は出力作成・ログ読取りに進まない。
fn export_diagnostics_zip(retired: &AtomicBool) -> Result<SavedExport, String> {
    #[cfg(all(feature = "test-script", windows))]
    if crate::log_names::directory().is_some() {
        return Err("名前を含む試験ログは書き出せません。".into());
    }
    let logs_dir = crate::data_dir::logs_dir();
    if let Some(parent) = logs_dir.parent() {
        if std::fs::symlink_metadata(parent).is_ok_and(|metadata| is_reparse(&metadata)) {
            return Err(
                "ログの保存完了を確認できないため、書き出しに失敗しました: linked log directory"
                    .into(),
            );
        }
    }
    if std::fs::symlink_metadata(&logs_dir).is_ok_and(|metadata| is_reparse(&metadata)) {
        return Err(
            "ログの保存完了を確認できないため、書き出しに失敗しました: linked log directory".into(),
        );
    }
    let snapshot = crate::log_writer::diagnostics_snapshot().map_err(|error| {
        format!("ログの保存完了を確認できないため、書き出しに失敗しました: {error}")
    })?;
    let out_dir = desktop_dir().unwrap_or_else(|| logs_dir.clone());
    static NEXT_EXPORT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let zip_path = out_dir.join(format!(
        "mImageViewer_diag_{}_{}_{}.zip",
        local_timestamp(),
        std::process::id(),
        NEXT_EXPORT.fetch_add(1, Ordering::Relaxed)
    ));
    export_diagnostics_zip_from(
        &logs_dir,
        &crate::data_dir::get().join("logs"),
        &zip_path,
        snapshot,
        retired,
    )
}

struct PartialArchive<'a> {
    path: &'a Path,
    complete: bool,
}
impl Drop for PartialArchive<'_> {
    fn drop(&mut self) {
        if !self.complete {
            let _ = std::fs::remove_file(self.path);
        }
    }
}

/// 必須ログはwriterが確定した同一fileのprefixだけを保存する。
fn export_diagnostics_zip_from(
    logs_dir: &Path,
    native_logs_dir: &Path,
    zip_path: &Path,
    snapshot: crate::log_writer::ExportSnapshot,
    retired: &AtomicBool,
) -> Result<SavedExport, String> {
    if retired.load(Ordering::Acquire) {
        return Err("書き出しを終了しました".into());
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(zip_path)
        .map_err(|e| format!("zip ファイルを作成できません ({}): {e}", zip_path.display()))?;
    let mut partial = PartialArchive {
        path: zip_path,
        complete: false,
    };
    let mut zw = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let opts: zip::write::FileOptions<'static, ()> = zip::write::FileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let incomplete = snapshot.checkpoint.evidence_incomplete();
    let manifest = serde_json::json!({
        "schema": 1,
        "evidence_status": if incomplete { "incomplete" } else { "complete" },
        "incomplete_reasons": if incomplete { vec!["session_records_dropped"] } else { vec![] },
        "checkpoint": snapshot.checkpoint,
        "snapshots": {
            "normal": {"entry": "logs/mimageviewer.log", "length": snapshot.normal.len},
            "perf": snapshot.perf.as_ref().map(|perf| serde_json::json!({"entry": "logs/perf_events.jsonl", "length": perf.len})),
        },
        "perf_witness_required": snapshot.perf.is_some(),
    });
    zw.start_file("delivery_manifest.json", opts)
        .map_err(|e| format!("zip 書き込み失敗: {e}"))?;
    serde_json::to_writer_pretty(&mut zw, &manifest)
        .map_err(|e| format!("manifest 書き込み失敗: {e}"))?;
    zw.start_file("system_info.txt", opts)
        .map_err(|e| format!("zip 書き込み失敗: {e}"))?;
    zw.write_all(system_info_text().as_bytes())
        .map_err(|e| format!("zip 書き込み失敗: {e}"))?;

    fn write_snapshot<W: Write + std::io::Seek>(
        zw: &mut zip::ZipWriter<W>,
        name: &str,
        snapshot: crate::log_writer::SnapshotFile,
        opts: zip::write::FileOptions<'static, ()>,
    ) -> Result<(), String> {
        zw.start_file(name, opts)
            .map_err(|e| format!("zip 書き込み失敗: {e}"))?;
        let copied = std::io::copy(&mut snapshot.file.take(snapshot.len), zw)
            .map_err(|e| format!("必須ログの読み取り・保存に失敗しました: {e}"))?;
        if copied != snapshot.len {
            return Err("必須ログの確定範囲を読み取れませんでした".into());
        }
        Ok(())
    }
    let normal_path = snapshot.normal.path.clone();
    let perf_path = snapshot.perf.as_ref().map(|perf| perf.path.clone());
    write_snapshot(&mut zw, "logs/mimageviewer.log", snapshot.normal, opts)?;
    if let Some(perf) = snapshot.perf {
        write_snapshot(&mut zw, "logs/perf_events.jsonl", perf, opts)?;
    }

    // Supplemental logs are selected by their exact names. Stale perf files
    // never stand in for the snapshot of the current writer.
    if let Ok(entries) = ordinary_directory_entries(logs_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let path = entry.path();
            if !supplemental_log(name) || path == normal_path || perf_path.as_ref() == Some(&path) {
                continue;
            }
            append_supplemental(&mut zw, &path, name, opts)?;
        }
    }
    if ordinary_directory_entries(native_logs_dir).is_ok() {
        for name in ["native-exception.log", "native-exception.log.bak"] {
            append_supplemental(&mut zw, &native_logs_dir.join(name), name, opts)?;
        }
    }
    let mut output = zw
        .finish()
        .map_err(|e| format!("zip のクローズに失敗: {e}"))?;
    output
        .flush()
        .map_err(|e| format!("zip のflushに失敗: {e}"))?;
    drop(output);
    if retired.load(Ordering::Acquire) {
        return Err("書き出しを終了しました".into());
    }
    partial.complete = true;
    Ok(SavedExport {
        path: zip_path.to_path_buf(),
        evidence_incomplete: incomplete,
    })
}

fn ordinary_directory_entries(path: &Path) -> std::io::Result<std::fs::ReadDir> {
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.is_dir() || is_reparse(&metadata) {
        return Err(std::io::Error::other("linked log directory"));
    }
    std::fs::read_dir(path)
}

fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn supplemental_log(name: &str) -> bool {
    if matches!(
        name,
        "settings.log"
            | "panic.log"
            | "panic.log.bak"
            | "startup-windows.log"
            | "musicvideo.log"
            | "musicvideo.log.1"
            | "musicvideo-panic.log"
            | "mimageviewer.log.prev"
    ) {
        return true;
    }
    [
        "mimageviewer.log",
        "trt-worker.log",
        "browser-view.log",
        "miv-sound-migration-probe.log",
    ]
    .iter()
    .any(|base| {
        if name == *base {
            return name != "mimageviewer.log";
        }
        name.strip_prefix(*base)
            .and_then(|suffix| suffix.strip_prefix(".bak"))
            .is_some_and(|number| matches!(number, "" | "1" | "2" | "3" | "4"))
    })
}

fn append_supplemental<W: Write + std::io::Seek>(
    zw: &mut zip::ZipWriter<W>,
    path: &Path,
    name: &str,
    opts: zip::write::FileOptions<'static, ()>,
) -> Result<(), String> {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return Ok(());
    };
    if !metadata.is_file() || is_reparse(&metadata) {
        return Ok(());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    crate::logger::no_follow_log_open(&mut options);
    let Ok(mut file) = options.open(path) else {
        return Ok(());
    };
    if !crate::logger::ordinary_single_link(&file).unwrap_or(false) {
        return Ok(());
    }
    let mut bytes = Vec::new();
    if file.read_to_end(&mut bytes).is_err() {
        return Ok(());
    }
    zw.start_file(format!("logs/{name}"), opts)
        .map_err(|e| format!("zip 書き込み失敗: {e}"))?;
    zw.write_all(&bytes)
        .map_err(|e| format!("zip 書き込み失敗: {e}"))?;
    Ok(())
}

fn system_info_text() -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "mImageViewer version: {}\n",
        env!("CARGO_PKG_VERSION")
    ));
    s.push_str(&format!("exported: {}\n", local_timestamp()));
    s.push_str(&format!("os: {}\n", std::env::consts::OS));
    s.push_str(&format!("arch: {}\n", std::env::consts::ARCH));
    if let Some(vendor) = crate::gpu_info::query_primary_gpu_vendor() {
        s.push_str(&format!("gpu_vendor: {vendor:?}\n"));
    }
    if let Some(vram) = crate::gpu_info::query_vram_summary_mib() {
        s.push_str(&format!("gpu_vram_mib: {vram}\n"));
    }
    s
}

#[cfg(windows)]
pub(crate) fn local_timestamp() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

#[cfg(not(windows))]
pub(crate) fn local_timestamp() -> String {
    // 非 Windows は開発用ビルドのみ。epoch 秒でファイル名がユニークになれば十分。
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

#[cfg(windows)]
fn desktop_dir() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        // OneDrive 等でリダイレクトされたデスクトップも正しく解決するため、
        // USERPROFILE 連結ではなく Known Folder API を使う。
        let pwstr = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let path = pwstr.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
        path.filter(|p| p.is_dir())
    }
}

#[cfg(not(windows))]
fn desktop_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Desktop"))
        .filter(|p| p.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(feature = "test-script", windows))]
    #[test]
    fn names_mode_writes_only_to_names_and_refuses_export() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "diagnostics::tests::names_mode_writer_child",
                "--ignored",
                "--nocapture",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(all(feature = "test-script", windows))]
    #[test]
    #[ignore = "isolated real log writer"]
    fn names_mode_writer_child() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let directory = crate::log_names::validate_directory(
            &data,
            &temp.path().join("core.exe"),
            &[temp.path().join("normal")],
        )
        .unwrap();
        crate::log_names::activate(directory.clone());
        assert_eq!(crate::data_dir::logs_dir(), directory);
        let writer = crate::log_writer::test_support::writer(&directory, 64, 65536);
        crate::log_writer::test_support::install_global(&writer);
        let marker = "日本語 空白🙂 2024.jpg cafe".to_owned();
        crate::log!("marker={marker}");
        crate::perf_event!("image", "ready", key = marker, {"message": marker.as_str()});
        let error = export_diagnostics_zip(&AtomicBool::new(false))
            .err()
            .unwrap();
        assert_eq!(error, "名前を含む試験ログは書き出せません。");
        assert!(writer.shutdown());
        let normal = std::fs::read_to_string(directory.join("mimageviewer.log")).unwrap();
        assert!(normal.contains(&marker));
        let perf = std::fs::read_to_string(directory.join("perf_events.jsonl")).unwrap();
        let event = perf
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .find(|row| row["kind"] == "ready")
            .unwrap();
        assert_eq!(event["key"], marker);
        assert_eq!(event["message"], marker);
        assert!(!data.join("logs/mimageviewer.log").exists());
        assert!(!data.join("logs/perf_events.jsonl").exists());
        // The app macro keeps names here because values are built before the log call.
        assert!(crate::safe_format!("{marker}").as_str().contains(&marker));
        // The scope ends with each call: the shared macro hides the name again.
        assert!(
            !mimageviewer_safe_log::safe_format!("{marker}")
                .as_str()
                .contains(&marker)
        );
    }

    fn read_entry<R: std::io::Read + std::io::Seek>(
        archive: &mut zip::ZipArchive<R>,
        name: &str,
    ) -> String {
        let mut text = String::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    #[test]
    fn zip_real_delivery_preserves_tail_witness_checkpoint_and_snapshot_prefix() {
        let tmp = tempfile::tempdir().unwrap();
        let logs = tmp.path().join("logs/v2");
        std::fs::create_dir_all(&logs).unwrap();
        let writer = crate::log_writer::test_support::writer(&logs, 32, 65536);
        let enqueue = writer.pause_dequeue();
        assert!(writer.submit_normal(crate::safe_format!("normal_before_export")));
        let marker = tmp.path().join("日本語 空白🙂\u{202e}2024.jpg cafe");
        assert!(writer.submit_normal(crate::safe_format!("export fixture={marker}")));
        assert!(
            writer.submit_perf(crate::perf_fields!("cat":"grid", "kind":"buffered_before_export"))
        );
        drop(enqueue);
        let snapshot = writer.snapshot().unwrap();
        let normal_len = snapshot.normal.len;
        let perf_len = snapshot.perf.as_ref().unwrap().len;
        let request_id = snapshot.checkpoint.request_id.clone();
        // Later appends are outside the sealed archive prefix.
        let enqueue = writer.pause_dequeue();
        assert!(writer.submit_normal(crate::safe_format!("normal_after_export")));
        assert!(writer.submit_perf(crate::perf_fields!("cat":"grid", "kind":"after_export")));
        drop(enqueue);
        let after = writer.snapshot().unwrap();
        assert!(after.normal.len > normal_len);
        assert!(after.perf.as_ref().unwrap().len > perf_len);
        drop(after);
        std::fs::write(logs.join("perf_events.1.jsonl"), "old generation").unwrap();
        std::fs::write(logs.join("panic.log"), "independent panic evidence").unwrap();
        std::fs::write(tmp.path().join("logs/panic.log"), "private cafe 2024.jpg").unwrap();
        std::fs::write(logs.join("arbitrary.txt"), "private cafe 2024.jpg").unwrap();
        std::fs::write(logs.join("previous.zip"), "private cafe 2024.jpg").unwrap();
        let script_output = tmp.path().join("logs/script-output");
        std::fs::create_dir_all(&script_output).unwrap();
        std::fs::write(
            script_output.join("stack-script.txt"),
            "stack-script-output-private-name.jpg",
        )
        .unwrap();
        for name in [
            "mimageviewer.log.bak4",
            "mimageviewer.log.bak5",
            "trt-worker.log.bak2025",
        ] {
            std::fs::write(logs.join(name), "rotation fixture").unwrap();
        }
        std::fs::hard_link(logs.join("arbitrary.txt"), logs.join("settings.log")).unwrap();
        std::fs::create_dir(logs.join("trt-worker.log")).unwrap();
        std::fs::write(
            tmp.path().join("logs/native-exception.log"),
            "native evidence",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("logs/native-exception.log.bak"),
            "native previous evidence",
        )
        .unwrap();
        #[cfg(windows)]
        {
            let link = logs.join("startup-windows.log");
            match std::os::windows::fs::symlink_file(logs.join("arbitrary.txt"), &link) {
                Ok(()) => {}
                Err(error)
                    if error.kind() == std::io::ErrorKind::PermissionDenied
                        || error.raw_os_error() == Some(1314) => {}
                Err(error) => panic!("symlink fixture: {error}"),
            }
        }
        let path = tmp.path().join("diagnostics.zip");
        let saved = export_diagnostics_zip_from(
            &logs,
            &tmp.path().join("logs"),
            &path,
            snapshot,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(!saved.evidence_incomplete);
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let normal = read_entry(&mut zip, "logs/mimageviewer.log");
        let perf = read_entry(&mut zip, "logs/perf_events.jsonl");
        assert_eq!(normal.len() as u64, normal_len);
        assert_eq!(perf.len() as u64, perf_len);
        assert!(normal.contains("normal_before_export"));
        assert!(!normal.contains("normal_after_export"));
        assert!(normal.contains(&request_id));
        assert!(perf.contains("buffered_before_export"));
        assert!(perf.contains("export_requested"));
        assert!(perf.contains(&request_id));
        assert!(perf.contains("drain_checkpoint"));
        assert!(!perf.contains("after_export"));
        assert!(zip.by_name("logs/perf_events.1.jsonl").is_err());
        assert!(read_entry(&mut zip, "logs/panic.log").contains("independent panic evidence"));
        let manifest: serde_json::Value =
            serde_json::from_str(&read_entry(&mut zip, "delivery_manifest.json")).unwrap();
        assert_eq!(manifest["evidence_status"], "complete");
        assert!(manifest["snapshots"]["normal"].get("path").is_none());
        assert!(manifest["snapshots"]["perf"].get("path").is_none());
        assert_eq!(
            read_entry(&mut zip, "logs/native-exception.log"),
            "native evidence"
        );
        assert!(zip.by_name("logs/arbitrary.txt").is_err());
        assert!(zip.by_name("logs/previous.zip").is_err());
        assert!(zip.by_name("logs/mimageviewer.log.bak4").is_ok());
        assert!(zip.by_name("logs/mimageviewer.log.bak5").is_err());
        assert!(zip.by_name("logs/trt-worker.log.bak2025").is_err());
        assert!(zip.by_name("logs/settings.log").is_err());
        assert!(zip.by_name("logs/startup-windows.log").is_err());
        assert_eq!(
            read_entry(&mut zip, "logs/native-exception.log.bak"),
            "native previous evidence"
        );
        let absolute = regex::Regex::new(r"(?i)[a-z]:[\\/]|\\\\[^\\]").unwrap();
        let identifiers = regex::Regex::new(
            r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b",
        )
        .unwrap();
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).unwrap();
            assert!(!absolute.is_match(entry.name()));
            assert!(!entry.name().contains("script-output"));
            assert!(!entry.name().contains("stack-script.txt"));
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            assert!(!text.contains("stack-script-output-private-name.jpg"));
            let text = identifiers.replace_all(&text, "");
            let text = crate::log_privacy_tests::without_text_numbers(&text);
            assert!(!absolute.is_match(&text), "{}", entry.name());
            for marker in [
                "private",
                "日本語",
                "空白",
                "🙂",
                "\u{202e}",
                "2024.jpg",
                "cafe",
            ] {
                assert!(!entry.name().contains(marker));
                assert!(!text.contains(marker), "{}", entry.name());
            }
        }
        assert!(zip.by_name("logs/trt-worker.log").is_err());
        assert_eq!(manifest["checkpoint"]["request_id"], request_id);
        assert!(writer.shutdown());
    }

    #[test]
    fn zip_real_delivery_prior_drop_saves_warning_and_short_snapshot_fails_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let logs = tmp.path().join("logs/v2");
        std::fs::create_dir_all(&logs).unwrap();
        let writer = crate::log_writer::test_support::writer(&logs, 32, 65536);
        writer.force_drop();
        let snapshot = writer.snapshot().unwrap();
        assert!(snapshot.checkpoint.evidence_incomplete());
        let path = tmp.path().join("incomplete.zip");
        let saved = export_diagnostics_zip_from(
            &logs,
            &tmp.path().join("logs"),
            &path,
            snapshot,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(saved.evidence_incomplete);
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_str(&read_entry(&mut zip, "delivery_manifest.json")).unwrap();
        assert_eq!(manifest["evidence_status"], "incomplete");

        let mut snapshot = writer.snapshot().unwrap();
        snapshot.normal.len += 1_000_000;
        let failed_path = tmp.path().join("failed.zip");
        assert!(
            export_diagnostics_zip_from(
                &logs,
                &tmp.path().join("logs"),
                &failed_path,
                snapshot,
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert!(!failed_path.exists(), "worker removes partial archives");
        assert!(writer.shutdown());
    }

    #[test]
    fn supplemental_names_are_allowlisted() {
        for name in [
            "mimageviewer.log.prev",
            "trt-worker.log.bak2",
            "panic.log.bak",
            "settings.log",
        ] {
            assert!(supplemental_log(name), "{name}");
        }
        for name in [
            "perf_events.1.jsonl",
            "mimageviewer.log",
            "settings.log.bak",
            "foo.zip",
            "trt-worker.log.bak01",
            "trt-worker.log.bak5",
            "mimageviewer.log.bak2025",
            "private.txt",
        ] {
            assert!(!supplemental_log(name), "{name}");
        }
    }

    #[test]
    fn linked_current_and_previous_logs_do_not_copy_external_contents() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mimageviewer.log");
        let previous = directory.path().join("mimageviewer.log.prev");
        let outside = directory.path().join("outside.txt");
        let marker = "private cafe 2024.jpg";
        std::fs::write(&outside, marker).unwrap();
        std::fs::hard_link(&outside, &path).unwrap();
        drop(crate::logger::LogFile::open(&path, true).unwrap());
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), marker);
        assert!(!previous.exists());
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        append_supplemental(
            &mut zip,
            &previous,
            "mimageviewer.log.prev",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        let mut archive = zip::ZipArchive::new(zip.finish().unwrap()).unwrap();
        assert!(archive.by_name("logs/mimageviewer.log.prev").is_err());

        std::fs::write(&path, "ordinary log").unwrap();
        std::fs::hard_link(&outside, &previous).unwrap();
        drop(crate::logger::LogFile::open(&path, true).unwrap());
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), marker);
        assert_eq!(std::fs::read_to_string(&previous).unwrap(), "ordinary log");
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        append_supplemental(
            &mut zip,
            &previous,
            "mimageviewer.log.prev",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        let mut archive = zip::ZipArchive::new(zip.finish().unwrap()).unwrap();
        assert_eq!(
            read_entry(&mut archive, "logs/mimageviewer.log.prev"),
            "ordinary log"
        );
    }

    #[test]
    fn export_owner_polls_without_preferences_and_retirement_discards_late_result() {
        let (sender, receiver) = mpsc::channel();
        let retired = Arc::new(AtomicBool::new(false));
        let mut owner = ExportOwner::Running {
            receiver,
            retired: retired.clone(),
        };
        owner.poll();
        assert!(matches!(owner.view(), ExportView::Running));
        sender
            .send(Ok(SavedExport {
                path: PathBuf::from("diagnostics.zip"),
                evidence_incomplete: true,
            }))
            .unwrap();
        owner.poll();
        assert!(matches!(
            owner.view(),
            ExportView::Finished(Ok(SavedExport {
                evidence_incomplete: true,
                ..
            }))
        ));

        let (sender, receiver) = mpsc::channel();
        let mut owner = ExportOwner::Running {
            receiver,
            retired: retired.clone(),
        };
        owner.retire();
        assert!(retired.load(Ordering::Acquire));
        assert!(sender.send(Err("late".into())).is_err());
        owner.poll();
        assert!(matches!(owner.view(), ExportView::Idle));
    }

    #[test]
    fn export_owner_rejects_duplicate_and_reports_worker_disconnect() {
        let (sender, receiver) = mpsc::channel();
        let mut owner = ExportOwner::Running {
            receiver,
            retired: Arc::new(AtomicBool::new(false)),
        };
        owner.submit_worker(&egui::Context::default(), |_| {
            panic!("duplicate must not run")
        });
        assert!(matches!(owner.view(), ExportView::Running));
        drop(sender);
        owner.poll();
        assert!(matches!(owner.view(), ExportView::Finished(Err(_))));
    }
}
