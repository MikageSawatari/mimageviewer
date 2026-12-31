/// シンプルなファイルロガー（パフォーマンス分析用）
///
/// ログは mimageviewer.log に出力される。
/// 書式: [経過秒数][スレッドID] メッセージ
use mimageviewer_safe_log::{SafeText, legacy_text, safe_format};
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static CONFIGURED: OnceLock<()> = OnceLock::new();

#[cfg(test)]
std::thread_local! {
    static CAPTURED_LINES: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

/// Observe existing logger messages on this test thread without replacing the
/// process writer, changing its configuration, or collecting another test's logs.
#[cfg(test)]
pub(crate) fn capture_for_test<T>(run: impl FnOnce() -> T) -> (T, Vec<String>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            CAPTURED_LINES.with_borrow_mut(|lines| *lines = None);
        }
    }
    CAPTURED_LINES.with_borrow_mut(|lines| {
        assert!(lines.is_none(), "nested logger capture");
        *lines = Some(Vec::new());
    });
    let _reset = Reset;
    let result = run();
    let lines = CAPTURED_LINES.with_borrow_mut(|lines| lines.take().unwrap());
    (result, lines)
}

/// Forward selected dependency diagnostics to the existing asynchronous sink.
/// Keep Tantivy's normal segment activity and unrelated renderer diagnostics out of the log.
struct ProductDiagnostics;
static PRODUCT_DIAGNOSTICS: ProductDiagnostics = ProductDiagnostics;
impl log::Log for ProductDiagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        dependency_enabled(
            metadata.level(),
            metadata.target(),
            metadata.level() == log::Level::Error
                && crate::gpu_startup_diagnostics::is_gpu_target(metadata.target())
                && crate::gpu_startup_diagnostics::capturing(),
        )
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            let gpu_body = if record.level() == log::Level::Error
                && crate::gpu_startup_diagnostics::is_gpu_target(record.target())
            {
                let mut body = String::new();
                let _ = std::fmt::write(&mut body, *record.args());
                let line = format!("[{}] {}: {body}", record.level(), record.target());
                crate::gpu_startup_diagnostics::error_line(&line);
                Some(body)
            } else {
                None
            };
            let target = record.target();
            let component = if target.starts_with("tantivy::") {
                "tantivy"
            } else if target == "egui_winit::pointer_input_observer::diagnostic" {
                "egui_winit::pointer_input_observer::diagnostic"
            } else if target == "eframe::native_window_input::diagnostic" {
                "eframe::native_window_input::diagnostic"
            } else if target == "egui_wgpu::surface_window_limit" {
                "egui_wgpu::surface_window_limit"
            } else if target == "wgpu_hal" || target.starts_with("wgpu_hal::") {
                "wgpu_hal"
            } else if target == "wgpu_core" || target.starts_with("wgpu_core::") {
                "wgpu_core"
            } else {
                "gpu_allocator"
            };
            let level = record.level().as_str();
            crate::log!(
                "[{level}] {component}: {}",
                match gpu_body {
                    Some(body) if record.args().as_str().is_none() =>
                        mimageviewer_safe_log::dependency_length(body.chars().count()),
                    _ => mimageviewer_safe_log::dependency_message(*record.args()),
                }
            );
        }
    }
    fn flush(&self) {}
}

fn dependency_enabled(level: log::Level, target: &str, gpu_startup: bool) -> bool {
    (level == log::Level::Info
        && matches!(
            target,
            "egui_winit::pointer_input_observer::diagnostic"
                | "eframe::native_window_input::diagnostic"
        ))
        || (level <= log::Level::Warn
            && (target.starts_with("tantivy::") || target == "egui_wgpu::surface_window_limit"))
        || (gpu_startup
            && level == log::Level::Error
            && crate::gpu_startup_diagnostics::is_gpu_target(target))
}

#[cfg(test)]
#[test]
fn gpu_startup_dependency_filter_is_temporary_and_preserves_existing_targets() {
    for active in [false, true] {
        assert!(dependency_enabled(
            log::Level::Warn,
            "tantivy::index",
            active
        ));
        assert!(dependency_enabled(
            log::Level::Error,
            "egui_wgpu::surface_window_limit",
            active
        ));
        assert!(!dependency_enabled(
            log::Level::Info,
            "tantivy::index",
            active
        ));
        assert!(!dependency_enabled(log::Level::Error, "other", active));
        for target in ["wgpu_hal", "wgpu_hal::dx12", "wgpu_core", "gpu_allocator"] {
            assert_eq!(
                dependency_enabled(log::Level::Error, target, active),
                active
            );
            assert!(!dependency_enabled(log::Level::Warn, target, active));
        }
    }
}

#[cfg(test)]
#[test]
fn gpu_startup_fake_logger_routes_complete_lines_but_attributes_only_root_thread() {
    use crate::gpu_startup_diagnostics as gpu;
    use log::Log as _;
    gpu::begin(crate::wgpu_backend_policy::GpuBackendRequest::Auto);
    let metadata = log::Metadata::builder()
        .level(log::Level::Error)
        .target("wgpu_hal")
        .build();
    assert!(PRODUCT_DIAGNOSTICS.enabled(&metadata));
    PRODUCT_DIAGNOSTICS.log(
        &log::Record::builder()
            .level(log::Level::Error)
            .target("wgpu_hal")
            .args(format_args!("enumeration failure before device"))
            .build(),
    );
    std::thread::spawn(|| {
        // This is enabled and reaches the asynchronous sink, but has no root attribution.
        PRODUCT_DIAGNOSTICS.log(
            &log::Record::builder()
                .level(log::Level::Error)
                .target("wgpu_core::device")
                .args(format_args!("other thread HUD failure"))
                .build(),
        );
    })
    .join()
    .unwrap();
    struct Counted<'a>(&'a std::cell::Cell<usize>);
    impl std::fmt::Display for Counted<'_> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            self.0.set(self.0.get() + 1);
            f.write_str("\u{79d8}\u{5bc6}")
        }
    }
    let calls = std::cell::Cell::new(0);
    let (_, lines) = capture_for_test(|| {
        PRODUCT_DIAGNOSTICS.log(
            &log::Record::builder()
                .level(log::Level::Error)
                .target("wgpu_hal")
                .args(format_args!("{}", Counted(&calls)))
                .build(),
        );
    });
    assert_eq!(calls.get(), 1);
    assert_eq!(lines, ["[ERROR] wgpu_hal: <v n2>"]);
    let snapshot = gpu::stop_snapshot();
    assert_eq!(
        snapshot.lines,
        [
            "[ERROR] wgpu_hal: enumeration failure before device",
            "[ERROR] wgpu_hal: \u{79d8}\u{5bc6}"
        ]
    );
    assert!(!PRODUCT_DIAGNOSTICS.enabled(&metadata));
    gpu::begin(crate::wgpu_backend_policy::GpuBackendRequest::Auto);
    gpu::observe(&egui_wgpu::StartupDiagnosticEvent::RootPresented {
        frame: 1,
        normal: false,
    });
    assert!(!PRODUCT_DIAGNOSTICS.enabled(&metadata));
    assert!(
        PRODUCT_DIAGNOSTICS.enabled(
            &log::Metadata::builder()
                .level(log::Level::Warn)
                .target("tantivy::index")
                .build()
        )
    );
}

#[cfg(test)]
pub(crate) fn install_test_clock(start: Instant) {
    assert!(START.set(start).is_ok());
}
const DEFAULT_MAX_LOG_BYTES: u64 = 16 * 1024 * 1024;
const DEBUG_MAX_LOG_BYTES: u64 = 256 * 1024 * 1024;
const DEFAULT_ROTATED_GENERATIONS: usize = 1;
const DEBUG_ROTATED_GENERATIONS: usize = 4;
const DEBUG_RETENTION_ENV_VARS: &[&str] = &[
    "MIV_CURSOR_DEBUG",
    "MIV_DETACHED_WINDOW_DEBUG",
    "MIV_DETAILS_LAYOUT_DEBUG",
    "MIV_LOG_RETENTION_DEBUG",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LogRetention {
    max_bytes: u64,
    rotated_generations: usize,
    debug_env: Option<&'static str>,
}

impl LogRetention {
    fn from_environment() -> Self {
        let debug_env = DEBUG_RETENTION_ENV_VARS
            .iter()
            .copied()
            .find(|name| std::env::var(name).ok().as_deref() == Some("1"));
        if let Some(debug_env) = debug_env {
            Self {
                max_bytes: DEBUG_MAX_LOG_BYTES,
                rotated_generations: DEBUG_ROTATED_GENERATIONS,
                debug_env: Some(debug_env),
            }
        } else {
            Self {
                max_bytes: DEFAULT_MAX_LOG_BYTES,
                rotated_generations: DEFAULT_ROTATED_GENERATIONS,
                debug_env: None,
            }
        }
    }

    fn description(self) -> SafeText {
        if let Some(env) = self.debug_env {
            safe_format!(
                "logger: debug retention mode ({}MB x{} generations) via {env}",
                self.max_bytes / 1024 / 1024,
                self.rotated_generations
            )
        } else {
            safe_format!(
                "logger: normal retention mode ({}MB x{} generation)",
                self.max_bytes / 1024 / 1024,
                self.rotated_generations
            )
        }
    }
}

pub(crate) struct LogFile {
    pub(crate) path: PathBuf,
    file: Option<std::fs::File>,
    bytes_written: u64,
    total_written_bytes: u64,
    retention: LogRetention,
}

impl LogFile {
    #[cfg(test)]
    pub(crate) fn needs_rotation(&self, incoming: usize) -> bool {
        self.bytes_written.saturating_add(incoming as u64) > self.retention.max_bytes
    }
    #[cfg(test)]
    pub(crate) fn set_test_retention(&mut self, bytes: u64, generations: usize) {
        self.retention.max_bytes = bytes;
        self.retention.rotated_generations = generations;
    }
    fn rotate_if_needed(&mut self, incoming_bytes: usize) -> std::io::Result<()> {
        if self.bytes_written + incoming_bytes as u64 <= self.retention.max_bytes {
            return Ok(());
        }
        if let Some(mut f) = self.file.take() {
            f.flush()?;
        }
        rotate_log_files(&self.path, self.retention.rotated_generations)?;
        match open_log_path(&self.path, true) {
            Ok(f) => {
                self.file = Some(f);
                self.bytes_written = 0;
                Ok(())
            }
            Err(error) => {
                self.file = None;
                Err(error)
            }
        }
    }
}

/// メインプロセス用 logger 初期化。`mimageviewer.log` を truncate して書き始める。
pub fn init() {
    init_inner("mimageviewer.log", /* truncate = */ true);
}

/// ワーカープロセス用 logger 初期化。**メインの mimageviewer.log を truncate せず**、
/// ワーカー専用ファイル `<worker_kind>.log` に append する。
///
/// 以前は worker も `init()` を呼んでいたため、parent が書いた直近の mimageviewer.log
/// を truncate で消し飛ばしてしまい、起動失敗時のデバッグ情報が消えていた
/// (Codex P3 指摘 / Apr 28-29 の trt_worker 死亡解析でも実害)。
///
/// `worker_kind` は識別用の短い名前 (例: "trt-worker", "pdf-worker")。複数のワーカーが
/// 並走しても別ファイルに書き分けられる。
pub fn init_for_worker(worker_kind: &str) {
    init_inner(&format!("{worker_kind}.log"), /* truncate = */ false);
}

fn init_inner(file_name: &str, truncate: bool) {
    START.set(Instant::now()).ok();
    if CONFIGURED.set(()).is_err() {
        return;
    }
    crate::log_writer::configure_normal(crate::log_writer::NormalConfig {
        path: crate::data_dir::logs_dir().join(file_name),
        truncate,
    });
    if log::set_logger(&PRODUCT_DIAGNOSTICS).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    write(crate::__log_format!(
        LogRetention::from_environment().description()
    ));
}

impl LogFile {
    pub(crate) fn open(path: &std::path::Path, truncate: bool) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = if truncate {
            open_truncated_log(path, true)?
        } else {
            open_log_path(path, false)?
        };
        let bytes_written = if truncate { 0 } else { file.metadata()?.len() };
        Ok(Self {
            path: path.to_owned(),
            file: Some(file),
            bytes_written,
            total_written_bytes: 0,
            retention: LogRetention::from_environment(),
        })
    }
    pub(crate) fn write(
        &mut self,
        line: crate::log_writer::AcceptedLine<'_>,
    ) -> std::io::Result<()> {
        let line = line.as_bytes();
        self.rotate_if_needed(line.len())?;
        self.file
            .as_mut()
            .ok_or_else(|| std::io::Error::other("rotation failed"))?
            .write_all(line)?;
        self.bytes_written += line.len() as u64;
        self.total_written_bytes += line.len() as u64;
        Ok(())
    }
    pub(crate) fn total_written_bytes(&self) -> u64 {
        self.total_written_bytes
    }
    pub(crate) fn flush(&mut self) -> std::io::Result<()> {
        self.file
            .as_mut()
            .ok_or_else(|| std::io::Error::other("log unavailable"))?
            .flush()
    }
}

fn rotated_log_path(path: &std::path::Path, generation: usize) -> PathBuf {
    let mut rotated = path.to_path_buf();
    let mut name = path
        .file_name()
        .map(|n| n.to_owned())
        .unwrap_or_else(|| std::ffi::OsString::from("mimageviewer.log"));
    name.push(format!(".bak{generation}"));
    rotated.set_file_name(name);
    rotated
}

fn rotate_log_files(path: &std::path::Path, generations: usize) -> std::io::Result<()> {
    rotate_generations(generations, |generation| {
        if generation == 0 {
            path.to_owned()
        } else if generations == 1 {
            path.with_extension("log.bak")
        } else {
            rotated_log_path(path, generation)
        }
    })
}

/// Shared retention operation; generation zero is the current file. The caller
/// closes its writer first and supplies the sink's existing naming convention.
pub(crate) fn rotate_generations(
    generations: usize,
    path_for: impl Fn(usize) -> PathBuf,
) -> std::io::Result<()> {
    if generations == 0 {
        return Ok(());
    }
    remove_old_generation(&path_for(generations))?;
    for generation in (0..generations).rev() {
        let from = path_for(generation);
        if from.exists() {
            std::fs::rename(from, path_for(generation + 1))?;
        }
    }
    Ok(())
}

pub(crate) fn remove_old_generation(path: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn open_log_path(path: &std::path::Path, truncate: bool) -> std::io::Result<std::fs::File> {
    if truncate {
        return open_truncated_log(path, false);
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true);
    allow_live_log_reading(&mut opts);
    opts.append(true);
    opts.open(path)
}

pub(crate) fn no_follow_log_open(opts: &mut std::fs::OpenOptions) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x00200000 | 0x02000000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(not(any(windows, unix)))]
    let _ = opts;
}

pub(crate) fn ordinary_single_link(file: &std::fs::File) -> std::io::Result<bool> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Ok(false);
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
            .map_err(std::io::Error::other)?;
        Ok(info.nNumberOfLinks == 1 && info.dwFileAttributes & 0x400 == 0)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(metadata.nlink() == 1)
    }
    #[cfg(not(any(windows, unix)))]
    Ok(false)
}

fn remove_log_name(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Remove a directory reparse point itself, without traversing it.
        if std::fs::symlink_metadata(path)
            .is_ok_and(|metadata| metadata.file_attributes() & (0x400 | 0x10) == (0x400 | 0x10))
        {
            return std::fs::remove_dir(path);
        }
    }
    remove_old_generation(path)
}

fn open_truncated_log(
    path: &std::path::Path,
    keep_previous: bool,
) -> std::io::Result<std::fs::File> {
    use std::io::{Seek, SeekFrom};
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true);
    no_follow_log_open(&mut opts);
    allow_live_log_reading(&mut opts);
    match opts.open(path) {
        Ok(mut file) if ordinary_single_link(&file)? => {
            if keep_previous {
                let mut name = path.as_os_str().to_os_string();
                name.push(".prev");
                let previous = PathBuf::from(name);
                let _ = (|| -> std::io::Result<()> {
                    remove_log_name(&previous)?;
                    let mut copy = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(previous)?;
                    std::io::copy(&mut file, &mut copy)?;
                    Ok(())
                })();
            }
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            return Ok(file);
        }
        Ok(file) => {
            drop(file);
            remove_log_name(path)?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => remove_log_name(path)?,
        Err(error) => return Err(error),
    }
    opts.create_new(true).open(path)
}

pub(crate) fn allow_live_log_reading(opts: &mut std::fs::OpenOptions) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;

        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_WRITE: u32 = 0x0000_0002;
        const FILE_SHARE_DELETE: u32 = 0x0000_0004;

        opts.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
    }
    #[cfg(not(windows))]
    let _ = opts;
}

pub fn is_enabled() -> bool {
    #[cfg(test)]
    if crate::log_cost_bench::discarding() || CAPTURED_LINES.with_borrow(|lines| lines.is_some()) {
        return true;
    }
    crate::log_writer::is_enabled(crate::log_writer::Sink::Normal)
}

#[track_caller]
pub fn log(msg: impl AsRef<str>) {
    if is_enabled() {
        #[cfg(all(feature = "test-script", windows))]
        if crate::log_names::directory().is_some() {
            write(crate::__log_format!(
                mimageviewer_safe_log::test_names::text(msg.as_ref())
            ));
            return;
        }
        write(legacy_text(
            std::panic::Location::caller(),
            msg.as_ref().chars().count(),
        ));
    }
}

/// ```compile_fail
/// mimageviewer::logger::write(String::from("unredacted"));
/// ```
#[track_caller]
pub fn write(msg: SafeText) {
    #[cfg(test)]
    if crate::log_cost_bench::discarding() {
        std::hint::black_box(msg);
        return;
    }
    #[cfg(test)]
    CAPTURED_LINES.with_borrow_mut(|lines| {
        if let Some(lines) = lines {
            lines.push(msg.as_ref().to_owned());
        }
    });
    let Some(publication) = crate::log_writer::publication(crate::log_writer::Sink::Normal) else {
        return;
    };
    let elapsed = START
        .get()
        .map(|s| s.elapsed().as_secs_f64())
        .unwrap_or(0.0);
    let tid = current_thread_id_num().unwrap_or(0);
    publication.submit(
        if tid == 0 {
            safe_format!("[{elapsed:>8.3}s][t  ?] {msg}\n")
        } else {
            safe_format!("[{elapsed:>8.3}s][t{tid:>3}] {msg}\n")
        },
        elapsed,
        tid,
        std::panic::Location::caller(),
    );
}

/// Returns the same process-relative clock used by [`log`], at microsecond resolution.
/// Transition probes include this value because the ordinary log prefix is rounded to millis.
pub(crate) fn elapsed_micros() -> u64 {
    START
        .get()
        .map(|s| s.elapsed().as_micros().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// Request delivery without waiting. Callers that need durable completion use
/// the worker-only completion barrier or the final shutdown helper.
#[track_caller]
pub fn flush() {
    crate::log_writer::request_flush();
}

/// ログ行に添える現在スレッドの識別子。`logger` と `perf` の両方から参照される。
///
/// Windows では **OS の TID を使い、`std::thread::current()` を経由しない**。
/// この関数は native 例外ハンドラからも呼ばれ、そのハンドラは
/// **スレッド終了処理 (`LdrShutdownThread`) の内側でも走る**。そこでは TLS が既に
/// 破棄されており、`std::thread::current()` は thread-local を読んで落ちる。
/// 実際に `RtlFreeHeap` の一次例外を受けたハンドラがここで二次 AV を起こし、
/// **panic.log に 1 行も残らないまま一次例外の情報を失った** (backlog §1.123)。
/// `GetCurrentThreadId` は syscall だけで TLS に触れず、値はダンプや `cdb` の
/// スレッド表示とも一致するので、事後解析にもそのまま使える。
pub fn current_thread_id_num() -> Option<u64> {
    #[cfg(windows)]
    {
        Some(u64::from(unsafe {
            windows::Win32::System::Threading::GetCurrentThreadId()
        }))
    }
    #[cfg(not(windows))]
    {
        let tid = format!("{:?}", std::thread::current().id());
        tid.trim_start_matches("ThreadId(")
            .trim_end_matches(')')
            .parse::<u64>()
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previous_copy_is_made_from_an_ordinary_log_only() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("mimageviewer.log");
        let previous = directory.path().join("mimageviewer.log.prev");
        std::fs::write(&path, "previous run").unwrap();
        drop(LogFile::open(&path, true).unwrap());
        assert_eq!(std::fs::read_to_string(&previous).unwrap(), "previous run");

        #[cfg(windows)]
        {
            std::fs::remove_file(&path).unwrap();
            std::fs::remove_file(&previous).unwrap();
            let outside = directory.path().join("outside.txt");
            std::fs::write(&outside, "private cafe 2024.jpg").unwrap();
            match std::os::windows::fs::symlink_file(&outside, &path) {
                Ok(()) => {}
                // Creating a link needs a privilege that not every machine grants.
                Err(error)
                    if error.kind() == std::io::ErrorKind::PermissionDenied
                        || error.raw_os_error() == Some(1314) =>
                {
                    return;
                }
                Err(error) => panic!("symlink fixture: {error}"),
            }
            drop(LogFile::open(&path, true).unwrap());
            assert!(!previous.exists());
            assert_eq!(
                std::fs::read_to_string(&outside).unwrap(),
                "private cafe 2024.jpg"
            );
        }
    }

    #[test]
    fn realmachine55_pointer_diagnostics_reach_normal_sink() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "logger::tests::realmachine55_pointer_diagnostics_sink_child",
                "--ignored",
                "--nocapture",
            ])
            .env("MIV_RM55_LOGGER_TEST_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "isolated diagnostic sink test failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    #[ignore = "isolated helper invoked by realmachine55_pointer_diagnostics_reach_normal_sink"]
    fn realmachine55_pointer_diagnostics_sink_child() {
        use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};

        assert_eq!(std::env::var("MIV_RM55_LOGGER_TEST_CHILD").unwrap(), "1");
        let directory = tempfile::tempdir().unwrap();
        assert!(
            crate::data_dir::DATA_DIR
                .set(directory.path().to_owned())
                .is_ok()
        );
        // Use the product initialization, including the log facade's max-level
        // gate, and the real asynchronous writer with only a disposable path.
        init();

        struct NoDisplay;
        impl winit::raw_window_handle::HasDisplayHandle for NoDisplay {
            fn display_handle(
                &self,
            ) -> Result<
                winit::raw_window_handle::DisplayHandle<'_>,
                winit::raw_window_handle::HandleError,
            > {
                Err(winit::raw_window_handle::HandleError::Unavailable)
            }
        }
        let ctx = egui::Context::default();
        let mut state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &NoDisplay,
            Some(1.0),
            None,
            None,
        );
        let press = WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Left,
        };
        state.on_pointer_event(&press, 1.0);
        state.on_pointer_event(
            &WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: winit::dpi::PhysicalPosition::new(20.0, 30.0),
            },
            1.0,
        );
        state.on_pointer_event(&press, 1.0);
        // eframe's backend producer is crate-private. Exercise its dedicated
        // facade target here; its producer boundary has vendor coverage.
        log::info!(
            target: "eframe::native_window_input::diagnostic",
            "rm55 backend diagnostic"
        );
        for target in [
            "egui_winit::pointer_input_observer",
            "eframe::native_window_input",
            "egui_winit::pointer_input_observer::diagnostic::other",
            "eframe::native_window_input::diagnostics",
            "other::eframe::native_window_input::diagnostic",
            "tantivy::indexer",
            "egui_wgpu::surface_window_limit",
        ] {
            log::info!(target: target, "rm55 filtered ordinary info");
        }
        for target in [
            "egui_winit::pointer_input_observer::diagnostic",
            "eframe::native_window_input::diagnostic",
        ] {
            log::warn!(target: target, "rm55 filtered diagnostic warning");
            log::debug!(target: target, "rm55 filtered diagnostic debug");
        }
        for target in ["tantivy::indexer", "egui_wgpu::surface_window_limit"] {
            log::warn!(target: target, "rm55 retained warning {target}");
            log::error!(target: target, "rm55 retained error {target}");
        }
        crate::gpu_startup_diagnostics::begin(crate::wgpu_backend_policy::GpuBackendRequest::Auto);
        log::error!(target: "wgpu_hal::dx12", "rm55 retained startup error");
        log::warn!(target: "wgpu_hal::dx12", "rm55 filtered startup warning");
        crate::gpu_startup_diagnostics::stop_snapshot();
        log::error!(target: "wgpu_hal::dx12", "rm55 filtered post-startup error");

        assert!(crate::log_writer::shutdown_until(
            Instant::now() + std::time::Duration::from_secs(5)
        ));
        let text =
            std::fs::read_to_string(directory.path().join("logs/v2/mimageviewer.log")).unwrap();
        let pointer_lines: Vec<_> = text
            .lines()
            .filter(|line| {
                line.contains("[INFO] egui_winit::pointer_input_observer::diagnostic: <v n")
            })
            .collect();
        assert_eq!(pointer_lines.len(), 2);
        for reason in ["PointerPositionUnavailable", "ObserverNotInstalled"] {
            let expected = format!(
                "[detached-activation] boundary=normalized_input source=ClientClick decision={reason} input=Pressed(Mouse) viewport={:?} registration={:?}",
                egui::ViewportId::ROOT,
                ctx.viewport_registration(egui::ViewportId::ROOT)
            );
            assert!(
                pointer_lines
                    .iter()
                    .any(|line| line.contains(&format!("<v n{}>", expected.chars().count())))
            );
        }
        assert!(!text.contains("decision=PointerPositionUnavailable"));
        assert!(!text.contains("decision=ObserverNotInstalled"));
        assert!(
            text.contains(
                "[INFO] eframe::native_window_input::diagnostic: rm55 backend diagnostic"
            )
        );
        for (target, component) in [
            ("tantivy::indexer", "tantivy"),
            (
                "egui_wgpu::surface_window_limit",
                "egui_wgpu::surface_window_limit",
            ),
        ] {
            assert!(text.contains(&format!(
                "[WARN] {component}: <v n{}>",
                format!("rm55 retained warning {target}").len()
            )));
            assert!(text.contains(&format!(
                "[ERROR] {component}: <v n{}>",
                format!("rm55 retained error {target}").len()
            )));
        }
        assert!(text.contains("[ERROR] wgpu_hal: rm55 retained startup error"));
        assert!(
            !text.contains("rm55 filtered"),
            "unexpected vendor log:\n{text}"
        );
    }

    #[test]
    fn dependency_diagnostics_forward_only_warn_and_error() {
        use log::Log as _;
        for target in ["tantivy::indexer", "egui_wgpu::surface_window_limit"] {
            for level in [
                log::Level::Error,
                log::Level::Warn,
                log::Level::Info,
                log::Level::Debug,
                log::Level::Trace,
            ] {
                let metadata = log::Metadata::builder().target(target).level(level).build();
                assert_eq!(
                    PRODUCT_DIAGNOSTICS.enabled(&metadata),
                    level <= log::Level::Warn,
                    "{target} {level}"
                );
            }
        }
    }

    #[test]
    fn surface_window_diagnostics_require_the_exact_target() {
        use log::Log as _;
        for target in [
            "egui_wgpu",
            "egui_wgpu::winit",
            "egui_wgpu::surface_window_limit::other",
            "egui_wgpu::surface_window_limits",
            "other::egui_wgpu::surface_window_limit",
            "tantivy",
            "tantivy_other::indexer",
            "wgpu::core",
            "",
        ] {
            for level in [log::Level::Error, log::Level::Warn] {
                let metadata = log::Metadata::builder().target(target).level(level).build();
                assert!(!PRODUCT_DIAGNOSTICS.enabled(&metadata), "{target} {level}");
            }
        }
    }

    // Isolate the facade's OnceLocks from every other test in this binary.
    #[test]
    fn stalled_sink_does_not_block_facade_producer() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "logger::tests::stalled_sink_facade_producer_child",
                "--ignored",
                "--nocapture",
            ])
            .env("MIV_C1356_LOGGER_TEST_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "isolated producer test failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    #[ignore = "isolated helper invoked by stalled_sink_does_not_block_facade_producer"]
    fn stalled_sink_facade_producer_child() {
        assert_eq!(std::env::var("MIV_C1356_LOGGER_TEST_CHILD").unwrap(), "1");
        let directory = tempfile::tempdir().unwrap();
        let writer = crate::log_writer::test_support::writer(directory.path(), 32, 65536);
        crate::log_writer::test_support::install_global(&writer);
        let enqueue = writer.pause_dequeue();
        let stalled_sink = writer.pause_write();
        crate::log!("reach stalled write");
        drop(enqueue);
        stalled_sink.entered();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (finished_tx, finished_rx) = std::sync::mpsc::channel();
        let producer = std::thread::spawn(move || {
            entered_tx.send(()).unwrap();
            crate::log!("facade producer while sink is stalled");
            for (target, level, message) in [
                (
                    "egui_wgpu::surface_window_limit",
                    log::Level::Warn,
                    "Limiting test HWND",
                ),
                (
                    "egui_wgpu::surface_window_limit",
                    log::Level::Error,
                    "Failed to constrain test HWND",
                ),
                (
                    "egui_wgpu::winit",
                    log::Level::Warn,
                    "unrelated renderer warning",
                ),
                (
                    "egui_wgpu::surface_window_limit",
                    log::Level::Info,
                    "filtered informational message",
                ),
            ] {
                log::Log::log(
                    &PRODUCT_DIAGNOSTICS,
                    &log::Record::builder()
                        .target(target)
                        .level(level)
                        .args(format_args!("{message}"))
                        .build(),
                );
            }
            crate::perf_event!("test", "facade", seq = 17, {"kind": "cannot_override_reserved_field"});
            flush();
            crate::perf::flush();
            finished_tx.send(()).unwrap();
        });
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let completed_while_stalled = finished_rx
            .recv_timeout(std::time::Duration::from_millis(100))
            .is_ok();
        drop(stalled_sink);
        producer.join().unwrap();
        assert!(writer.shutdown());
        let text = std::fs::read_to_string(directory.path().join("mimageviewer.log")).unwrap();
        assert!(text.contains(&format!(
            "[WARN] egui_wgpu::surface_window_limit: <v n{}>",
            "Limiting test HWND".len()
        )));
        assert!(text.contains(&format!(
            "[ERROR] egui_wgpu::surface_window_limit: <v n{}>",
            "Failed to constrain test HWND".len()
        )));
        assert_eq!(
            text.lines()
                .filter(|line| line.contains("] [WARN] ")
                    || line.contains("] [ERROR] ")
                    || line.contains("] [INFO] ")
                    || line.contains("] [DEBUG] ")
                    || line.contains("] [TRACE] "))
                .count(),
            2
        );
        assert!(!text.contains("unrelated renderer warning"));
        assert!(!text.contains("filtered informational message"));
        assert!(
            completed_while_stalled,
            "logger::log could not finish while the sink ownership guard was held"
        );
    }

    fn unique_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "miv_logger_{name}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn debug_rotation_keeps_four_generations_with_latest_at_bak1() {
        let dir = unique_test_dir("debug_rotation");
        let log_path = dir.join("mimageviewer.log");

        for generation in 1..=5 {
            std::fs::write(&log_path, format!("current-{generation}")).unwrap();
            rotate_log_files(&log_path, DEBUG_ROTATED_GENERATIONS).unwrap();
        }

        assert_eq!(
            std::fs::read_to_string(rotated_log_path(&log_path, 1)).unwrap(),
            "current-5",
            "bak1 must be the latest rotated generation"
        );
        assert_eq!(
            std::fs::read_to_string(rotated_log_path(&log_path, 2)).unwrap(),
            "current-4"
        );
        assert_eq!(
            std::fs::read_to_string(rotated_log_path(&log_path, 3)).unwrap(),
            "current-3"
        );
        assert_eq!(
            std::fs::read_to_string(rotated_log_path(&log_path, 4)).unwrap(),
            "current-2",
            "the fifth rotation must discard the oldest generation"
        );
        assert!(
            !log_path.exists(),
            "rotation only moves the full file; the caller opens a fresh log afterwards"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn normal_rotation_keeps_legacy_single_bak_name() {
        let dir = unique_test_dir("normal_rotation");
        let log_path = dir.join("mimageviewer.log");
        std::fs::write(&log_path, "normal-current").unwrap();

        rotate_log_files(&log_path, DEFAULT_ROTATED_GENERATIONS).unwrap();

        assert_eq!(
            std::fs::read_to_string(log_path.with_extension("log.bak")).unwrap(),
            "normal-current"
        );
        assert!(
            !rotated_log_path(&log_path, 1).exists(),
            "normal mode must keep the historical .log.bak name instead of .bak1"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
