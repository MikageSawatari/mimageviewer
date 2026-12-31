//! Small launcher for the distributable `mimageviewer.exe`.
//!
//! The real application binary (`mimageviewer-core.exe`) imports FFmpeg DLLs at
//! process load time and starts the remote service, EPUB worker and music-video editor
//! from its own directory. The launcher extracts these executables, the browser host, FFmpeg DLLs,
//! app-local VC runtime and the complete EffeTune bundle into
//! `%APPDATA%/mimageviewer/runtime/<version>/` first, then spawns the core there.
//! A leading `--mcp` extracts only the MCP executable and proxies its stdio and
//! lifetime without entering GUI startup or startup diagnostics.

#![windows_subsystem = "windows"]

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use miv_startup::{Lane, Outcome, Role, Stage, WatchSlot};
use sha2::{Digest, Sha256};

#[path = "../../../config/miv-sound.rs"]
mod miv_sound_config;

mod browser_view;
#[path = "../../../src/effetune/bundle_location.rs"]
mod bundle_location;
mod bundle_paths;
mod effetune_bundle;
mod mcp_launch;
#[path = "../../../src/runtime_locks.rs"]
mod runtime_locks;
include!(concat!(env!("OUT_DIR"), "/effetune_files.rs"));

#[cfg(test)]
mod build_const_parser;
#[cfg(test)]
#[path = "../build_effetune_source.rs"]
mod build_effetune_source;
#[cfg(test)]
mod build_output_paths;

const VERSION: &str = env!("CARGO_PKG_VERSION");

static CORE_EXE: &[u8] = include_bytes!(env!("MIMV_CORE_EXE"));
static REMOTE_EXE: &[u8] = include_bytes!(env!("MIMV_REMOTE_EXE"));
static EPUB_PDF_EXE: &[u8] = include_bytes!(env!("MIMV_EPUB_PDF_EXE"));
static MCP_EXE: &[u8] = include_bytes!(env!("MIMV_MCP_EXE"));
static BROWSER_HOST_EXE: &[u8] = include_bytes!(env!("MIMV_BROWSER_HOST_EXE"));
const MCP_ASSET: (&str, &[u8], &str) =
    ("mimageviewer-mcp.exe", MCP_EXE, env!("MIMV_MCP_EXE_SHA256"));
static MUSICVIDEO_EXE: &[u8] = include_bytes!(env!("MIMV_MUSICVIDEO_EXE"));
static AVCODEC_DLL: &[u8] = include_bytes!(env!("MIMV_AVCODEC_DLL"));
static AVFORMAT_DLL: &[u8] = include_bytes!(env!("MIMV_AVFORMAT_DLL"));
static AVUTIL_DLL: &[u8] = include_bytes!(env!("MIMV_AVUTIL_DLL"));
static AVFILTER_DLL: &[u8] = include_bytes!(env!("MIMV_AVFILTER_DLL"));
static SWSCALE_DLL: &[u8] = include_bytes!(env!("MIMV_SWSCALE_DLL"));
static SWRESAMPLE_DLL: &[u8] = include_bytes!(env!("MIMV_SWRESAMPLE_DLL"));
static MSVCP140_DLL: &[u8] = include_bytes!(env!("MIMV_MSVCP140_DLL"));
static MSVCP140_1_DLL: &[u8] = include_bytes!(env!("MIMV_MSVCP140_1_DLL"));
static VCRUNTIME140_DLL: &[u8] = include_bytes!(env!("MIMV_VCRUNTIME140_DLL"));
static VCRUNTIME140_1_DLL: &[u8] = include_bytes!(env!("MIMV_VCRUNTIME140_1_DLL"));

const ASSETS: &[(&str, &[u8], &str)] = &[
    (
        "msvcp140.dll",
        MSVCP140_DLL,
        env!("MIMV_MSVCP140_DLL_SHA256"),
    ),
    (
        "msvcp140_1.dll",
        MSVCP140_1_DLL,
        env!("MIMV_MSVCP140_1_DLL_SHA256"),
    ),
    (
        "vcruntime140.dll",
        VCRUNTIME140_DLL,
        env!("MIMV_VCRUNTIME140_DLL_SHA256"),
    ),
    (
        "vcruntime140_1.dll",
        VCRUNTIME140_1_DLL,
        env!("MIMV_VCRUNTIME140_1_DLL_SHA256"),
    ),
    ("avutil-59.dll", AVUTIL_DLL, env!("MIMV_AVUTIL_DLL_SHA256")),
    (
        "swresample-5.dll",
        SWRESAMPLE_DLL,
        env!("MIMV_SWRESAMPLE_DLL_SHA256"),
    ),
    (
        "swscale-8.dll",
        SWSCALE_DLL,
        env!("MIMV_SWSCALE_DLL_SHA256"),
    ),
    (
        "avfilter-10.dll",
        AVFILTER_DLL,
        env!("MIMV_AVFILTER_DLL_SHA256"),
    ),
    (
        "avcodec-61.dll",
        AVCODEC_DLL,
        env!("MIMV_AVCODEC_DLL_SHA256"),
    ),
    (
        "avformat-61.dll",
        AVFORMAT_DLL,
        env!("MIMV_AVFORMAT_DLL_SHA256"),
    ),
    (
        "mimageviewer-core.exe",
        CORE_EXE,
        env!("MIMV_CORE_EXE_SHA256"),
    ),
    (
        "mimageviewer-remote.exe",
        REMOTE_EXE,
        env!("MIMV_REMOTE_EXE_SHA256"),
    ),
    (
        "mimageviewer-epub-pdf.exe",
        EPUB_PDF_EXE,
        env!("MIMV_EPUB_PDF_EXE_SHA256"),
    ),
    MCP_ASSET,
    (
        "mimageviewer-browser-host.exe",
        BROWSER_HOST_EXE,
        env!("MIMV_BROWSER_HOST_EXE_SHA256"),
    ),
    (
        "mimageviewer-musicvideo.exe",
        MUSICVIDEO_EXE,
        env!("MIMV_MUSICVIDEO_EXE_SHA256"),
    ),
];

fn main() {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if let Some(args) = mcp_launch::arguments(&args) {
        // Dispatch before diagnostics/help/activation: stdout belongs to MCP,
        // and this lane must never start a path-bearing startup log or popup.
        let result = mcp_launch::run(
            args,
            appdata_runtime_dir,
            mcp_launch::Marker::create,
            |command| command.spawn(),
            |line| eprintln!("{line}"),
        );
        std::process::exit(mcp_launch::complete(result, |line| eprintln!("{line}")));
    }
    miv_startup::init_process(Role::Launcher, VERSION, false);
    let code = complete_launcher(run(), show_error);
    if code != 0 {
        std::process::exit(code);
    }
}

fn complete_launcher(result: Result<&str, String>, present_error: impl FnOnce(&str)) -> i32 {
    let (code, error) = match result {
        Ok(reason) => {
            miv_startup::record_detail(
                "launcher_terminal",
                mimageviewer_safe_log::safe_format!("{reason}"),
            );
            miv_startup::terminal(Outcome::Ok);
            (0, None)
        }
        Err(error) => {
            miv_startup::record_detail(
                "launcher_terminal",
                mimageviewer_safe_log::safe_format!("launcher-error"),
            );
            miv_startup::terminal(Outcome::Error);
            (1, Some(error))
        }
    };
    // Final process boundary, after all launcher producers. Never join a stalled owner.
    let _ =
        miv_startup::shutdown_until(std::time::Instant::now() + std::time::Duration::from_secs(2));
    if let Some(error) = error {
        present_error(&error);
    }
    code
}

/// Observe the existing operation at its ownership boundary; diagnostics never
/// changes its result or adds a wait for the writer.
fn trace<T, E: 'static>(
    stage: Stage,
    detail: mimageviewer_safe_log::SafeText,
    operation: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let span = miv_startup::span(Lane::Launcher, stage)
        .detail(detail)
        .watched_optional(miv_startup::watch_handle(WatchSlot::Launcher));
    let result = operation();
    let span = if let Err(error) = &result {
        let error = error as &dyn std::any::Any;
        let detail = if let Some(error) = error.downcast_ref::<std::io::Error>() {
            mimageviewer_safe_log::safe_format!(
                "io-error kind={:?} os={:?}",
                error.kind(),
                error.raw_os_error()
            )
        } else {
            #[cfg(windows)]
            let native = error
                .downcast_ref::<windows::core::Error>()
                .map(|error| error.code().0);
            #[cfg(not(windows))]
            let native = None::<i32>;
            match native {
                Some(code) => mimageviewer_safe_log::safe_format!("windows-error os={code}"),
                None => mimageviewer_safe_log::safe_format!("operation-error"),
            }
        };
        span.detail(detail)
    } else {
        span
    };
    span.finish(if result.is_ok() {
        Outcome::Ok
    } else {
        Outcome::Error
    });
    result
}

fn run() -> Result<&'static str, String> {
    let user_args = trace(
        Stage::Args,
        mimageviewer_safe_log::safe_format!("launcher arguments"),
        || Ok::<_, String>(std::env::args_os().skip(1).collect::<Vec<OsString>>()),
    )?;
    let browser_request =
        mimageviewer_browser_view_ipc::parse_cli(&user_args).map_err(|error| {
            miv_startup::record_detail(
                "browser_view",
                mimageviewer_safe_log::safe_format!("invalid-external-view-arguments {error}"),
            );
            format!("Invalid external-view arguments: {error}")
        })?;

    // --version / -V / --help / -h: 版 / usage を表示して終了 (core を spawn しない)。
    // 既存インスタンスの activate より前に処理する。
    if browser_request.is_none()
        && trace(
            Stage::Args,
            mimageviewer_safe_log::safe_format!("help/version decision"),
            || Ok::<_, String>(maybe_handle_version_or_help(&user_args)),
        )?
    {
        return Ok("help_or_version");
    }

    // `--data-dir` 指定時の mutex / event / open-path pipe 名は core が解決済み path から
    // 導出する。launcher は基底名しか埋め込んでいないため、ここでは先回りせず core に渡す。
    #[cfg(windows)]
    if let Some(request) = &browser_request {
        if !has_data_dir_option(&user_args)
            && trace(
                Stage::Instance,
                mimageviewer_safe_log::safe_format!("existing instance"),
                || browser_view::try_existing(request),
            )? == mimageviewer_browser_view_ipc::StartupRoute::Forwarded
        {
            return Ok("browser_view_forwarded");
        }
    } else if !has_data_dir_option(&user_args)
        && trace(
            Stage::Instance,
            mimageviewer_safe_log::safe_format!("existing instance"),
            || try_activate_existing(&user_args),
        )?
    {
        return Ok("existing_instance_activated");
    }

    let runtime_dir = trace(
        Stage::RuntimePath,
        mimageviewer_safe_log::safe_format!("APPDATA runtime"),
        appdata_runtime_dir,
    )?;
    miv_startup::record_detail(
        "runtime_path",
        mimageviewer_safe_log::safe_format!("present {runtime_dir}"),
    );
    let runtime_parent = runtime_dir.parent().ok_or("runtime has no parent")?;
    // Mirror core's existing data-dir argument choice without resolving paths or
    // querying the filesystem merely for diagnostics.
    let explicit_data_dir = user_args
        .windows(2)
        .find(|pair| pair[0] == std::ffi::OsStr::new("--data-dir"))
        .map(|pair| PathBuf::from(&pair[1]));
    if let Some(path) = explicit_data_dir.as_deref() {
        miv_startup::record_data_dir(path, "explicit", Some(&runtime_dir));
    } else if let Some(path) = runtime_parent.parent() {
        miv_startup::record_data_dir(path, "normal APPDATA", Some(&runtime_dir));
    }
    trace(
        Stage::RuntimeParentCreate,
        mimageviewer_safe_log::safe_format!("runtime parent"),
        || std::fs::create_dir_all(runtime_parent),
    )
    .map_err(|e| format!("create runtime parent failed: {e}"))?;
    // Lock before creating the deletable version directory. A concurrent
    // collector must not remove a directory we created before acquiring its lease.
    // Lease the real resource while preserving existing redirected APPDATA use.
    // Cleanup's reparse refusal must not turn a runnable install into an error.
    let lock_dir = trace(
        Stage::RuntimeCanonicalize,
        mimageviewer_safe_log::safe_format!("runtime identity"),
        || std::fs::canonicalize(runtime_parent),
    )
    .map_err(|e| format!("runtime identity failed: {e}"))?
    .join(VERSION);
    let _runtime_lease = trace(
        Stage::RuntimeLease,
        mimageviewer_safe_log::safe_format!("runtime in-use lease"),
        || {
            effetune_bundle::wait_for_shared_lock(
                runtime_locks::open(&lock_dir, runtime_locks::IN_USE)?,
                std::time::Duration::from_secs(60),
            )
        },
    )
    .map_err(|e| format!("runtime lease failed: {e}"))?;
    trace(
        Stage::RuntimeVersionDir,
        mimageviewer_safe_log::safe_format!("version directory"),
        || std::fs::create_dir_all(&runtime_dir),
    )
    .map_err(|e| format!("create runtime dir failed ({}): {e}", runtime_dir.display()))?;
    // Main assets had no extraction lock before this change. Serialize writers,
    // and share this lock with the collector of other versions.
    let extraction = trace(
        Stage::RuntimeExtractionLock,
        mimageviewer_safe_log::safe_format!("asset extraction lock"),
        || {
            effetune_bundle::wait_for_publish_lock(
                runtime_locks::open(&lock_dir, runtime_locks::EXTRACTION)?,
                std::time::Duration::from_secs(60),
            )
        },
    )
    .map_err(|e| format!("extraction lock failed: {e}"))?;

    extract_assets(&runtime_dir)?;
    // EffeTune preparation is optional to application startup. Never run a
    // damaged/old bundle silently when this launcher's preparation failed.
    let (effetune_lease, effetune) = match trace(
        Stage::EffeTunePrepare,
        mimageviewer_safe_log::safe_format!("optional EffeTune preparation"),
        || effetune_bundle::ensure_pinned_bundle(&runtime_dir, EFFETUNE_FILES, EFFETUNE_MANIFEST),
    ) {
        Ok(pin) => {
            let path = pin.path.clone();
            (Some(pin), Ok(path))
        }
        Err(error) => (None, Err(error)),
    };

    let core_path = runtime_dir.join("mimageviewer-core.exe");
    let launcher_path = std::env::current_exe().ok();

    let mut cmd = core_command(&core_path, &user_args);
    #[cfg(windows)]
    let handoff = trace(
        Stage::RuntimeHandoff,
        mimageviewer_safe_log::safe_format!("handoff setup"),
        runtime_locks::Handoff::new,
    )
    .map_err(|e| format!("runtime handoff: {e}"))?;
    #[cfg(windows)]
    handoff.configure(&mut cmd);
    configure_effetune_command(&mut cmd, effetune);
    if let Some(path) = launcher_path {
        cmd.env("MIV_LAUNCHER_EXE_PATH", path);
    }
    let spawn = miv_startup::span(Lane::Launcher, Stage::CoreSpawn)
        .watched_optional(miv_startup::watch_handle(WatchSlot::Launcher));
    if let Some(snapshot) = miv_startup::inherited_snapshot() {
        cmd.env(miv_startup::HANDOFF_ENV, snapshot);
    } else {
        cmd.env_remove(miv_startup::HANDOFF_ENV);
    }
    let child_result = cmd.spawn();
    let spawn = if let Err(error) = &child_result {
        spawn.detail(mimageviewer_safe_log::safe_format!(
            "spawn-core error={error}"
        ))
    } else {
        spawn
    };
    spawn.finish(if child_result.is_ok() {
        Outcome::Ok
    } else {
        Outcome::Error
    });
    let mut child =
        child_result.map_err(|e| format!("spawn core failed ({}): {e}", core_path.display()))?;
    #[cfg(windows)]
    if browser_request.is_some() {
        mimageviewer_browser_view_ipc::grant_child_foreground(
            child.id(),
            mimageviewer_browser_view_ipc::transport::allow_foreground,
            browser_view::foreground_log,
        );
    }
    drop(extraction);
    miv_startup::record_detail(
        "child_pid",
        mimageviewer_safe_log::safe_format!("{}", child.id()),
    );
    #[cfg(windows)]
    trace(
        Stage::RuntimeHandoff,
        mimageviewer_safe_log::safe_format!("runtime lease handoff"),
        || handoff.wait(&mut child),
    )
    .map_err(|e| format!("runtime handoff: {e}"))?;
    #[cfg(not(windows))]
    trace(
        Stage::RuntimeHandoff,
        mimageviewer_safe_log::safe_format!("wait core"),
        || child.wait(),
    )
    .map_err(|e| format!("wait core: {e}"))?;
    drop(effetune_lease);

    Ok(if is_worker_invocation(&user_args) {
        "worker_handoff"
    } else {
        "core_handoff"
    })
}

fn is_worker_invocation(args: &[OsString]) -> bool {
    args.iter()
        .take_while(|arg| arg.as_os_str() != std::ffi::OsStr::new("--"))
        .any(|arg| {
            matches!(
                arg.to_str(),
                Some("--pdf-worker" | "--tensorrt-build" | "--tensorrt-infer-worker")
            )
        })
}

fn extract_assets(runtime_dir: &Path) -> Result<(), String> {
    for asset in ASSETS {
        extract_asset(runtime_dir, asset)?;
    }
    Ok(())
}

/// The new-instance route forwards all options unchanged for the core to validate.
fn core_command(core_path: &Path, user_args: &[OsString]) -> Command {
    let mut command = Command::new(core_path);
    command.args(user_args);
    command
}

fn configure_effetune_command(
    cmd: &mut Command,
    result: Result<PathBuf, effetune_bundle::PreparationError>,
) {
    cmd.env_remove(bundle_location::PREPARATION_ERROR_ENV);
    cmd.env_remove(bundle_location::GENERATION_ENV);
    cmd.env_remove(bundle_location::REJECTED_GENERATION_ENV);
    match result {
        Ok(root) => {
            cmd.env(bundle_location::GENERATION_ENV, root.file_name().unwrap());
        }
        Err(error) => {
            eprintln!("{error}");
            cmd.env(bundle_location::PREPARATION_ERROR_ENV, error.to_string());
            if let Some(generation) = error.rejected_generation {
                cmd.env(bundle_location::REJECTED_GENERATION_ENV, generation);
            }
        }
    }
}

fn prepare_effetune(
    runtime_dir: &Path,
) -> Result<std::path::PathBuf, effetune_bundle::PreparationError> {
    effetune_bundle::ensure_bundle(runtime_dir, EFFETUNE_FILES, EFFETUNE_MANIFEST).map_err(
        |mut e| {
            e.reason = std::io::Error::new(
                e.reason.kind(),
                format!(
                    "extract EffeTune {EFFETUNE_VERSION} failed: {e}\n(runtime dir: {})",
                    runtime_dir.display()
                ),
            );
            e
        },
    )
}

fn extract_asset(runtime_dir: &Path, asset: &(&str, &[u8], &str)) -> Result<(), String> {
    let (name, bytes, expected_hash) = *asset;
    let path = runtime_dir.join(name);
    let span = miv_startup::span(Lane::Launcher, Stage::AssetVerify)
        .detail(mimageviewer_safe_log::safe_format!(
            "asset={name} bytes={}",
            bytes.len()
        ))
        .watched_optional(miv_startup::watch_handle(WatchSlot::Launcher));
    let result = ensure_asset(
        &path,
        bytes,
        expected_hash,
        requires_content_hash_on_launch(name),
    );
    let disposition = match &result {
        Ok(true) => "reused",
        Ok(false) => "extracted",
        Err(_) => "error",
    };
    span.detail(mimageviewer_safe_log::safe_format!(
        "asset={name} bytes={} {disposition}",
        bytes.len()
    ))
    .finish(if result.is_ok() {
        Outcome::Ok
    } else {
        Outcome::Error
    });
    result.map(|_| ()).map_err(|e| {
        format!(
            "extract {name} failed: {e}\n(runtime dir: {})",
            runtime_dir.display()
        )
    })
}

fn has_data_dir_option(args: &[OsString]) -> bool {
    args.iter()
        .take_while(|arg| arg.as_os_str() != std::ffi::OsStr::new("--"))
        .any(|arg| arg.as_os_str() == std::ffi::OsStr::new("--data-dir"))
}

/// `--version` / `-V` / `--help` / `-h` を処理する。該当すれば文面を親コンソールへ
/// 出力して `true` を返す (呼び出し側は core を spawn せず終了する)。GUI exe でも
/// `mimageviewer.exe --version` でバージョンを CLI から確認できるようにする。
fn maybe_handle_version_or_help(args: &[OsString]) -> bool {
    let (mut want_version, mut want_help) = (false, false);
    for a in args {
        match a.to_str() {
            // `--` 以降は位置引数 (パス) 扱い。startup-path パーサの `--` デリミタ対応と
            // 整合させ、`mimageviewer.exe -- --version` をパス指定として扱う (Codex P3)。
            Some("--") => break,
            Some("--version") | Some("-V") => want_version = true,
            Some("--help") | Some("-h") => want_help = true,
            _ => {}
        }
    }
    if want_help {
        write_to_parent_console(&format!(
            "mImageViewer {VERSION}\n\
             \n\
             Usage: mimageviewer.exe [OPTIONS] [PATH]\n\
             \n\
             Options:\n  \
             -V, --version  Print version and exit\n  \
             -h, --help     Print this help and exit\n  \
             --gpu-backend auto|dx12|vulkan  Select the startup graphics API\n\
             \n\
             PATH  Open the given image file or folder on startup.\n"
        ));
        true
    } else if want_version {
        write_to_parent_console(&format!("mImageViewer {VERSION}\n"));
        true
    } else {
        false
    }
}

/// 親プロセス (cmd / PowerShell) のコンソールへ文字列を出力する。GUI exe
/// (`windows_subsystem="windows"`) は既定でコンソールを持たないため、
/// `AttachConsole(ATTACH_PARENT_PROCESS)` で親コンソールに接続してから、
/// `GetStdHandle(STD_OUTPUT_HANDLE)` の handle へ `WriteFile` する。`WriteFile` は
/// console / file / pipe いずれにも書けるので `--version > ver.txt` のリダイレクトでも拾える
/// (出力は ASCII)。親コンソールなし・リダイレクトなしのときは handle 無効で何も出さない。
#[cfg(windows)]
fn write_to_parent_console(msg: &str) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::WriteFile;
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        let handle: HANDLE = match GetStdHandle(STD_OUTPUT_HANDLE) {
            Ok(h) if !h.is_invalid() => h,
            _ => return,
        };
        let mut written = 0u32;
        let _ = WriteFile(
            handle,
            Some(msg.as_bytes()),
            Some(&mut written as *mut u32),
            None,
        );
    }
}

#[cfg(not(windows))]
fn write_to_parent_console(msg: &str) {
    print!("{msg}");
}

fn appdata_runtime_dir() -> Result<PathBuf, String> {
    let appdata = std::env::var_os("APPDATA")
        .ok_or_else(|| "APPDATA environment variable not set".to_string())?;
    Ok(PathBuf::from(appdata)
        .join("mimageviewer")
        .join("runtime")
        .join(VERSION))
}

fn requires_content_hash_on_launch(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "mimageviewer-epub-pdf.exe"
            | "mimageviewer-mcp.exe"
            | "mimageviewer-browser-host.exe"
            | "mimageviewer-musicvideo.exe"
            | "msvcp140.dll"
            | "msvcp140_1.dll"
            | "vcruntime140.dll"
            | "vcruntime140_1.dll"
    )
}

fn ensure_asset(
    path: &Path,
    bytes: &[u8],
    expected_hash: &str,
    always_verify_contents: bool,
) -> std::io::Result<bool> {
    let hash_path = sidecar_hash_path(path);

    if let Ok(meta) = trace(
        Stage::AssetVerify,
        mimageviewer_safe_log::safe_format!("present {path}"),
        || std::fs::metadata(path),
    ) {
        if meta.len() == bytes.len() as u64
            && asset_hash_matches(path, &hash_path, expected_hash, always_verify_contents)?
        {
            return Ok(true);
        }
    }

    write_atomic(path, bytes)?;
    write_atomic(&hash_path, expected_hash.as_bytes())?;
    Ok(false)
}

fn asset_hash_matches(
    path: &Path,
    hash_path: &Path,
    expected_hash: &str,
    always_verify_contents: bool,
) -> std::io::Result<bool> {
    trace(
        Stage::AssetHash,
        mimageviewer_safe_log::safe_format!("present {path}"),
        || {
            // Core, remote, and FFmpeg assets retain the versioned sidecar shortcut. The EPUB
            // worker, MCP, editor, browser host and four loader-critical app-local CRT files are hashed on every launch, so a
            // current sidecar cannot bless same-length corruption in those assets.
            if !always_verify_contents && let Ok(stored) = std::fs::read_to_string(hash_path) {
                return Ok(stored.trim().eq_ignore_ascii_case(expected_hash));
            }

            let actual_hash = sha256_file_hex(path)?;
            if actual_hash.eq_ignore_ascii_case(expected_hash) {
                let sidecar_is_current = std::fs::read_to_string(hash_path)
                    .is_ok_and(|stored| stored.trim().eq_ignore_ascii_case(expected_hash));
                if !sidecar_is_current {
                    write_atomic(hash_path, expected_hash.as_bytes())?;
                }
                return Ok(true);
            }
            Ok(false)
        },
    )
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp_path = tmp_path_for(path);
    trace(
        Stage::AssetWrite,
        mimageviewer_safe_log::safe_format!(
            "{} bytes={}",
            path.display(),
            mimageviewer_safe_log::RoundedBytes::new(bytes.len() as u64)
        ),
        || std::fs::write(&tmp_path, bytes),
    )?;

    // T57 (Codex P2 / 2026-05-16): 旧コードは `remove_file(path)` → `rename(tmp, path)` の
    // 2 ステップで、削除と rename の間に他プロセスが path を開くと「ファイル無し」を見る
    // race window があった。`data_dir.rs` は同じ pattern を 65bde65c で削除済。`std::fs::
    // rename` は Windows でも同名既存ファイルを atomic replace するので remove_file は不要
    // (version-scoped runtime dir のおかげで発火確率は低かったが、他所で修正済の旧パターン
    // を残さないために統一する)。
    trace(
        Stage::AssetRename,
        mimageviewer_safe_log::safe_format!("present {path}"),
        || std::fs::rename(&tmp_path, path),
    )?;
    Ok(())
}

fn tmp_path_for(path: &Path) -> PathBuf {
    let mut tmp_path = path.to_path_buf();
    let mut tmp_name = tmp_path
        .file_name()
        .map(|n| n.to_owned())
        .unwrap_or_else(|| OsString::from("unknown"));
    tmp_name.push(".tmp");
    tmp_path.set_file_name(tmp_name);
    tmp_path
}

fn sidecar_hash_path(path: &Path) -> PathBuf {
    let mut hash_path = path.to_path_buf();
    let mut name = hash_path
        .file_name()
        .map(|n| n.to_owned())
        .unwrap_or_else(|| OsString::from("unknown"));
    name.push(".sha256");
    hash_path.set_file_name(name);
    hash_path
}

fn sha256_file_hex(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(windows)]
fn settle_existing() -> Result<
    mimageviewer_browser_view_ipc::instance::SettledState,
    mimageviewer_browser_view_ipc::instance::SettleError,
> {
    use mimageviewer_browser_view_ipc::instance;
    use std::time::Instant;

    let mut wait_started = None;
    let result = instance::settle(
        Instant::now() + instance::EXIT_TIMEOUT,
        || instance::probe(env!("MIMV_MUTEX_NAME"), env!("MIMV_ACTIVATE_EVENT_NAME")),
        Instant::now,
        |duration| {
            wait_started.get_or_insert_with(Instant::now);
            std::thread::sleep(duration);
        },
    );
    if let Some(start) = wait_started {
        miv_startup::record_detail(
            "instance_wait_ms",
            mimageviewer_safe_log::safe_format!("{}", start.elapsed().as_millis()),
        );
    }
    result
}

#[cfg(windows)]
fn try_activate_existing(user_args: &[OsString]) -> Result<bool, String> {
    activate_existing_after_settle(
        user_args,
        settle_existing,
        |path| {
            trace(
                Stage::Ipc,
                mimageviewer_safe_log::safe_format!("existing-instance open path"),
                || {
                    if send_open_path_to_existing(path) {
                        Ok(())
                    } else {
                        Err(())
                    }
                },
            )
            .is_ok()
        },
        signal_activate_existing,
    )
}

#[cfg(windows)]
fn activate_existing_after_settle(
    user_args: &[OsString],
    settle: impl FnOnce() -> Result<
        mimageviewer_browser_view_ipc::instance::SettledState,
        mimageviewer_browser_view_ipc::instance::SettleError,
    >,
    send_path: impl FnOnce(&Path) -> bool,
    activate: impl FnOnce() -> bool,
) -> Result<bool, String> {
    use mimageviewer_browser_view_ipc::instance::{
        EXIT_TIMEOUT_MESSAGE, SettleError, SettledState,
    };

    match settle() {
        Ok(SettledState::Absent) => return Ok(false),
        Err(SettleError::Probe(error)) => {
            miv_startup::record_detail(
                "instance_probe",
                mimageviewer_safe_log::safe_format!("{}", error),
            );
            return Ok(false);
        }
        Err(SettleError::TimedOut) => return Err(EXIT_TIMEOUT_MESSAGE.to_owned()),
        Ok(SettledState::Running) => {}
    }
    let path = match existing_instance_activation(user_args) {
        ExistingInstanceActivation::Noop => {
            eprintln!("[tray-start] already running; exiting without activation");
            return Ok(true);
        }
        ExistingInstanceActivation::Activate(path) => path,
    };
    if let Some(path) = path.map(absolutize_startup_open_path) {
        let _ = send_path(&path);
    }
    let _ = activate();
    Ok(true)
}

#[cfg(windows)]
fn signal_activate_existing() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
    use windows::core::PCWSTR;

    let event_wide = wide_nul(env!("MIMV_ACTIVATE_EVENT_NAME"));
    if let Ok(event_handle) =
        unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(event_wide.as_ptr())) }
    {
        unsafe {
            let signaled = SetEvent(event_handle).is_ok();
            let _ = CloseHandle(event_handle);
            signaled
        }
    } else {
        false
    }
}

#[cfg(windows)]
#[derive(Debug, PartialEq, Eq)]
enum ExistingInstanceActivation {
    Noop,
    Activate(Option<PathBuf>),
}

#[cfg(windows)]
fn existing_instance_activation(user_args: &[OsString]) -> ExistingInstanceActivation {
    // --view is routed by run before reaching this ordinary activation lane.
    let path = parse_startup_open_path_arg_from(user_args);
    if mimageviewer_browser_view_ipc::secondary_tray_start_is_noop(
        mimageviewer_browser_view_ipc::start_in_tray_requested(user_args),
        path.is_some(),
    ) {
        ExistingInstanceActivation::Noop
    } else {
        ExistingInstanceActivation::Activate(path)
    }
}

#[cfg(windows)]
fn parse_startup_open_path_arg_from(args: &[OsString]) -> Option<PathBuf> {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg.as_os_str() == std::ffi::OsStr::new("--") {
            return args.get(i + 1).map(|arg| PathBuf::from(arg.as_os_str()));
        }

        if let Some(flag) = arg.to_str()
            && flag.starts_with("--")
        {
            if flag == "--perf-log"
                && args
                    .get(i + 1)
                    .and_then(|next| next.to_str())
                    .is_some_and(|next| !next.starts_with("--"))
            {
                i += 2;
                continue;
            }
            i += if cli_flag_takes_value(flag) { 2 } else { 1 };
            continue;
        }

        return Some(PathBuf::from(arg.as_os_str()));
    }
    None
}

#[cfg(windows)]
fn absolutize_startup_open_path(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        return path;
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(&path))
        .unwrap_or(path)
}

#[cfg(windows)]
fn cli_flag_takes_value(flag: &str) -> bool {
    mimageviewer_browser_view_ipc::option_takes_value(flag)
}

#[cfg(windows)]
fn send_open_path_to_existing(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GetLastError,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING, WriteFile,
    };
    use windows::Win32::System::Pipes::WaitNamedPipeW;
    use windows::core::PCWSTR;

    const OPEN_PATH_MAX_U16: usize = 32_767;
    const OPEN_PATH_PIPE_NAME: &str = env!("MIMV_OPEN_PATH_PIPE_NAME");
    const OPEN_PATH_CONNECT_ATTEMPTS: usize = 20;
    const OPEN_PATH_NOT_FOUND_RETRY_MS: u64 = 25;
    const OPEN_PATH_BUSY_WAIT_MS: u32 = 50;

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.len() > OPEN_PATH_MAX_U16 {
        return false;
    }
    let mut message = Vec::with_capacity(4 + wide.len() * 2);
    message.extend_from_slice(&(wide.len() as u32).to_le_bytes());
    for unit in wide {
        message.extend_from_slice(&unit.to_le_bytes());
    }

    let name_wide = wide_nul(OPEN_PATH_PIPE_NAME);
    for attempt in 0..OPEN_PATH_CONNECT_ATTEMPTS {
        let handle = unsafe {
            CreateFileW(
                PCWSTR(name_wide.as_ptr()),
                FILE_GENERIC_WRITE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        };
        match handle {
            Ok(handle) => {
                let mut bytes = message.as_slice();
                let mut ok = true;
                while !bytes.is_empty() {
                    let mut written = 0_u32;
                    if unsafe { WriteFile(handle, Some(bytes), Some(&mut written), None) }.is_err()
                        || written == 0
                    {
                        ok = false;
                        break;
                    }
                    bytes = &bytes[written as usize..];
                }
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return ok;
            }
            Err(_) => {
                let last = unsafe { GetLastError() };
                if last == ERROR_PIPE_BUSY {
                    unsafe {
                        let _ = WaitNamedPipeW(PCWSTR(name_wide.as_ptr()), OPEN_PATH_BUSY_WAIT_MS);
                    }
                    continue;
                }
                if last == ERROR_FILE_NOT_FOUND && attempt + 1 < OPEN_PATH_CONNECT_ATTEMPTS {
                    std::thread::sleep(std::time::Duration::from_millis(
                        OPEN_PATH_NOT_FOUND_RETRY_MS,
                    ));
                    continue;
                }
                return false;
            }
        }
    }
    false
}

#[cfg(windows)]
fn wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn show_error(msg: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::PCWSTR;

    let title = wide_nul("mImageViewer ランチャーエラー");
    let body = wide_nul(msg);
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn show_error(msg: &str) {
    eprintln!("{msg}");
}

#[cfg(test)]
mod diagnostics_tests {
    #[test]
    fn embedded_companion_paths_follow_cargo_out_dir_even_with_injected_target_env() {
        let release_dir = super::build_output_paths::release_inputs_dir_from_out_dir(
            std::path::Path::new(env!("OUT_DIR")),
            "mimageviewer-launcher",
        )
        .unwrap();
        if let Some(injected) = std::env::var_os("MIV_TEST_EXPECT_INJECTED_TARGET_DIR") {
            assert_eq!(std::env::var_os("CARGO_TARGET_DIR"), Some(injected.clone()));
            assert_ne!(
                release_dir,
                std::path::PathBuf::from(injected).join("release")
            );
        }
        for (actual, name) in [
            (env!("MIMV_CORE_EXE"), "mimageviewer-core.exe"),
            (env!("MIMV_REMOTE_EXE"), "mimageviewer-remote.exe"),
            (env!("MIMV_EPUB_PDF_EXE"), "mimageviewer-epub-pdf.exe"),
            (env!("MIMV_MCP_EXE"), "mimageviewer-mcp.exe"),
            (
                env!("MIMV_BROWSER_HOST_EXE"),
                "mimageviewer-browser-host.exe",
            ),
            (env!("MIMV_MUSICVIDEO_EXE"), "mimageviewer-musicvideo.exe"),
        ] {
            assert_eq!(std::path::Path::new(actual), release_dir.join(name));
        }
    }

    #[test]
    fn asset_disposition_preserves_content_verification_and_reuse() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("asset.dll");
        let bytes = b"valid asset";
        let hash = super::hex_lower(&<sha2::Sha256 as sha2::Digest>::digest(bytes));
        assert!(!super::ensure_asset(&path, bytes, &hash, true).unwrap());
        assert!(super::ensure_asset(&path, bytes, &hash, true).unwrap());
        std::fs::write(&path, b"wrong asset").unwrap();
        assert!(!super::ensure_asset(&path, bytes, &hash, true).unwrap());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn worker_terminal_classification_respects_path_delimiter() {
        for flag in [
            "--pdf-worker",
            "--tensorrt-build",
            "--tensorrt-infer-worker",
        ] {
            assert!(super::is_worker_invocation(&[flag.into()]));
            assert!(!super::is_worker_invocation(&["--".into(), flag.into()]));
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::ffi::OsString;

    #[test]
    fn tray_start_1417b_existing_instance_activation_plan() {
        use super::{ExistingInstanceActivation as Activation, existing_instance_activation};
        use std::path::PathBuf;
        for (args, expected) in [
            (vec!["--start-in-tray"], Activation::Noop),
            (
                vec!["--start-in-tray", "image.png"],
                Activation::Activate(Some(PathBuf::from("image.png"))),
            ),
            (
                vec!["--", "--start-in-tray"],
                Activation::Activate(Some(PathBuf::from("--start-in-tray"))),
            ),
            (
                vec!["--gpu-backend", "--start-in-tray"],
                Activation::Activate(None),
            ),
            (vec![], Activation::Activate(None)),
        ] {
            let args = args.into_iter().map(OsString::from).collect::<Vec<_>>();
            assert_eq!(existing_instance_activation(&args), expected);
        }
        let args = [
            OsString::from("--start-in-tray"),
            OsString::from("--view"),
            OsString::from("image.png"),
        ];
        assert!(
            mimageviewer_browser_view_ipc::parse_cli(&args)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn tray_start_1417b_running_instance_is_left_alone_but_exiting_one_is_replaced() {
        use mimageviewer_browser_view_ipc::instance::SettledState;
        let args = [OsString::from("--start-in-tray")];
        for (state, handled) in [(SettledState::Running, true), (SettledState::Absent, false)] {
            assert_eq!(
                super::activate_existing_after_settle(
                    &args,
                    || Ok(state),
                    |_| panic!("a tray start sends no path"),
                    || panic!("a tray start does not bring the window forward"),
                ),
                Ok(handled)
            );
        }
    }

    #[test]
    fn section1425_launcher_running_sends_path_then_event_once_even_on_failure() {
        use mimageviewer_browser_view_ipc::instance::SettledState;
        use std::cell::RefCell;

        let path = std::path::Path::new(r"C:\images\ordinary.png");
        for args in [vec![path.as_os_str().to_owned()], vec![]] {
            let calls = RefCell::new(Vec::new());
            assert!(
                super::activate_existing_after_settle(
                    &args,
                    || Ok(SettledState::Running),
                    |sent| {
                        assert_eq!(sent, path);
                        calls.borrow_mut().push("path");
                        false
                    },
                    || {
                        calls.borrow_mut().push("event");
                        false
                    },
                )
                .unwrap()
            );
            let expected = if args.is_empty() {
                vec!["event"]
            } else {
                vec!["path", "event"]
            };
            assert_eq!(calls.into_inner(), expected);
        }
    }

    #[test]
    fn section1425_launcher_waits_before_sending_or_starting() {
        use mimageviewer_browser_view_ipc::instance::{self, InstanceState};
        use std::cell::{Cell, RefCell};
        use std::time::Instant;

        let args = [OsString::from(r"C:\images\ordinary.png")];
        for terminal in [InstanceState::Absent, InstanceState::Running] {
            let start = Instant::now();
            let clock = Cell::new(start);
            let calls = RefCell::new(Vec::new());
            let activated = super::activate_existing_after_settle(
                &args,
                || {
                    instance::settle(
                        start + instance::EXIT_TIMEOUT,
                        || {
                            assert!(calls.borrow().is_empty());
                            Ok(if clock.get() - start < instance::POLL_INTERVAL * 2 {
                                InstanceState::Exiting
                            } else {
                                terminal
                            })
                        },
                        || clock.get(),
                        |duration| {
                            assert!(calls.borrow().is_empty());
                            clock.set(clock.get() + duration);
                        },
                    )
                },
                |_| {
                    calls.borrow_mut().push("path");
                    true
                },
                || {
                    calls.borrow_mut().push("event");
                    true
                },
            )
            .unwrap();
            assert_eq!(clock.get() - start, instance::POLL_INTERVAL * 2);
            if terminal == InstanceState::Absent {
                assert!(!activated);
                assert!(calls.borrow().is_empty());
            } else {
                assert!(activated);
                assert_eq!(calls.into_inner(), vec!["path", "event"]);
            }
        }
    }

    #[test]
    fn section1425_launcher_timeout_is_terminal_but_probe_error_allows_start() {
        use mimageviewer_browser_view_ipc::instance::{self, InstanceState, SettleError};
        use std::cell::Cell;
        use std::time::Instant;

        let args = [OsString::from(r"C:\images\ordinary.png")];
        let start = Instant::now();
        let clock = Cell::new(start);
        let timeout = super::activate_existing_after_settle(
            &args,
            || {
                instance::settle(
                    start + instance::EXIT_TIMEOUT,
                    || Ok(InstanceState::Exiting),
                    || clock.get(),
                    |duration| clock.set(clock.get() + duration),
                )
            },
            |_| panic!("no path during exit"),
            || panic!("no activation during exit"),
        );
        assert_eq!(timeout.unwrap_err(), instance::EXIT_TIMEOUT_MESSAGE);
        assert_eq!(clock.get() - start, instance::EXIT_TIMEOUT);
        assert!(
            !super::activate_existing_after_settle(
                &args,
                || Err(SettleError::Probe(std::io::Error::other(
                    "mutex access denied"
                ))),
                |_| panic!("no path after failed probe"),
                || panic!("no activation after failed probe"),
            )
            .unwrap()
        );
    }

    #[test]
    fn gpu_option_values_are_never_existing_instance_open_paths() {
        for option in ["--gpu-backend", "--gpu-test-fail-device"] {
            for value in ["auto", "dx12", "vulkan", "DX12", "opengl"] {
                let args = [OsString::from(option), OsString::from(value)];
                assert_eq!(super::parse_startup_open_path_arg_from(&args), None);
                let with_path = [
                    args[0].clone(),
                    args[1].clone(),
                    OsString::from(r"C:\images"),
                ];
                assert_eq!(
                    super::parse_startup_open_path_arg_from(&with_path),
                    Some(std::path::PathBuf::from(r"C:\images"))
                );
                let with_delimiter = [
                    args[0].clone(),
                    args[1].clone(),
                    OsString::from("--"),
                    OsString::from("--images"),
                ];
                assert_eq!(
                    super::parse_startup_open_path_arg_from(&with_delimiter),
                    Some(std::path::PathBuf::from("--images"))
                );
                let delimiter_without_path =
                    [args[0].clone(), args[1].clone(), OsString::from("--")];
                assert_eq!(
                    super::parse_startup_open_path_arg_from(&delimiter_without_path),
                    None
                );
            }
            assert_eq!(
                super::parse_startup_open_path_arg_from(&[OsString::from(option)]),
                None
            );
        }
    }

    #[test]
    fn gpu_options_combine_and_delimiter_turns_options_into_paths() {
        let args: Vec<OsString> = [
            "--gpu-backend",
            "dx12",
            "--gpu-test-fail-device",
            "dx12",
            r"C:\images",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        assert_eq!(
            super::parse_startup_open_path_arg_from(&args),
            Some(std::path::PathBuf::from(r"C:\images"))
        );
        for option in ["--gpu-backend", "--gpu-test-fail-device"] {
            assert_eq!(
                super::parse_startup_open_path_arg_from(&[
                    OsString::from("--"),
                    OsString::from(option),
                    OsString::from("vulkan"),
                ]),
                Some(std::path::PathBuf::from(option))
            );
        }
    }

    #[test]
    fn preparation_failure_and_success_are_forwarded_without_starting_core() {
        let mut cmd = std::process::Command::new("dummy-core-never-run.exe");
        let name = format!(
            "{}-Abc123",
            "a".repeat(super::bundle_location::FINGERPRINT_LENGTH)
        );
        super::configure_effetune_command(
            &mut cmd,
            Err(super::effetune_bundle::PreparationError {
                reason: std::io::Error::other("EffeTune publish: access denied"),
                rejected_generation: Some(name.clone()),
            }),
        );
        let vars: Vec<_> = cmd.get_envs().collect();
        assert!(vars.iter().any(|(key, value)| *key
            == super::bundle_location::PREPARATION_ERROR_ENV
            && value.is_some()));
        assert!(
            vars.iter().any(
                |(key, value)| *key == super::bundle_location::GENERATION_ENV && value.is_none()
            )
        );
        assert!(vars.iter().any(|(key, value)| *key
            == super::bundle_location::REJECTED_GENERATION_ENV
            && *value == Some(std::ffi::OsStr::new(&name))));
        super::configure_effetune_command(&mut cmd, Ok(std::path::PathBuf::from(&name)));
        let vars: Vec<_> = cmd.get_envs().collect();
        assert!(vars.iter().any(|(key, value)| *key
            == super::bundle_location::PREPARATION_ERROR_ENV
            && value.is_none()));
        assert!(vars.iter().any(
            |(key, value)| *key == super::bundle_location::GENERATION_ENV
                && *value == Some(std::ffi::OsStr::new(&name))
        ));
        assert!(vars.iter().any(|(key, value)| *key
            == super::bundle_location::REJECTED_GENERATION_ENV
            && value.is_none()));
    }

    #[test]
    fn embedded_effetune_fits_long_user_profile_generation_path() {
        // Exercise every real bundle path and the longest permitted generation
        // basename without creating directories or loading the plugin.
        let profile = format!(r"C:\Users\{}", "a".repeat(40));
        let generation = format!("{}-{}", "a".repeat(12), "b".repeat(32));
        let root = std::path::PathBuf::from(profile)
            .join(r"AppData\Roaming\mimageviewer\runtime\4.3.0\effetune")
            .join(generation);
        let deepest = super::EFFETUNE_FILES
            .iter()
            .map(|file| {
                root.join(file.name)
                    .to_string_lossy()
                    .encode_utf16()
                    .count()
            })
            .max()
            .unwrap();
        assert!(deepest > 200, "exercise the deep packaged resources");
        assert!(deepest < 260);
    }

    #[test]
    fn embedded_effetune_extracts_complete_bundle_beside_core() {
        let temp = tempfile::tempdir().unwrap();
        let runtime_dir = temp.path().join("runtime").join(super::VERSION);
        std::fs::create_dir_all(&runtime_dir).unwrap();
        let root = super::effetune_bundle::ensure_bundle(
            &runtime_dir,
            super::EFFETUNE_FILES,
            super::EFFETUNE_MANIFEST,
        )
        .unwrap();
        let bundle = root.join(crate::miv_sound_config::BUNDLE_NAME);
        assert!(
            bundle
                .join(
                    std::path::Path::new("Contents/x86_64-win")
                        .join(crate::miv_sound_config::BUNDLE_NAME)
                )
                .is_file()
        );
        assert!(
            bundle
                .join("Contents/Resources/webview/plugins/dsp/NOTICE.txt")
                .is_file()
        );
        assert_eq!(
            std::fs::read_to_string(root.join("VERSION"))
                .unwrap()
                .trim(),
            super::EFFETUNE_VERSION
        );
        for file in super::EFFETUNE_FILES {
            assert_eq!(
                super::sha256_file_hex(&root.join(file.name)).unwrap(),
                file.hash,
                "{}",
                file.name
            );
        }
        assert!(super::EFFETUNE_FILES.len() > 400);
    }

    #[test]
    fn data_dir_option_defers_single_instance_routing_to_core() {
        assert!(super::has_data_dir_option(&[
            OsString::from("--data-dir"),
            OsString::from(r"D:\isolated")
        ]));
        assert!(!super::has_data_dir_option(&[
            OsString::from("--"),
            OsString::from("--data-dir")
        ]));
    }

    #[test]
    fn embedded_open_path_pipe_name_keeps_named_pipe_prefix() {
        assert_eq!(
            env!("MIMV_OPEN_PATH_PIPE_NAME"),
            r"\\.\pipe\mImageViewerOpenPath_v1"
        );
    }

    #[test]
    fn embedded_remote_extracts_into_the_versioned_core_runtime_directory() {
        let temp = tempfile::tempdir().unwrap();
        let runtime_dir = temp.path().join("runtime").join(super::VERSION);
        std::fs::create_dir_all(&runtime_dir).unwrap();
        let remote = super::ASSETS
            .iter()
            .find(|(name, _, _)| *name == "mimageviewer-remote.exe")
            .expect("remote executable must be embedded");
        assert!(
            super::ASSETS
                .iter()
                .any(|(name, _, _)| *name == "mimageviewer-core.exe")
        );

        super::extract_asset(&runtime_dir, remote).unwrap();

        let extracted = runtime_dir.join("mimageviewer-remote.exe");
        assert!(extracted.is_file());
        assert_eq!(extracted.parent(), Some(runtime_dir.as_path()));
        assert!(extracted.metadata().unwrap().len() > 0);
        assert_eq!(
            super::sha256_file_hex(&extracted).unwrap(),
            remote.2,
            "the versioned runtime copy must match the bytes embedded by the launcher"
        );
    }

    #[test]
    fn embedded_epub_worker_extracts_beside_core_and_matches_core_lookup() {
        let temp = tempfile::tempdir().unwrap();
        let runtime_dir = temp.path().join("runtime").join(super::VERSION);
        std::fs::create_dir_all(&runtime_dir).unwrap();
        super::extract_assets(&runtime_dir).unwrap();

        let core = runtime_dir.join("mimageviewer-core.exe");
        let worker = core.with_file_name("mimageviewer-epub-pdf.exe");
        let asset = super::ASSETS
            .iter()
            .find(|(name, _, _)| *name == "mimageviewer-epub-pdf.exe")
            .expect("EPUB worker must be embedded");
        assert!(core.is_file());
        assert!(worker.is_file());
        assert_eq!(super::sha256_file_hex(&worker).unwrap(), asset.2);
    }

    #[test]
    fn embedded_musicvideo_editor_extracts_beside_core_and_preserves_existing_assets() {
        let temp = tempfile::tempdir().unwrap();
        let runtime_dir = temp.path().join("runtime").join(super::VERSION);
        std::fs::create_dir_all(&runtime_dir).unwrap();
        super::extract_assets(&runtime_dir).unwrap();

        let expected_names = [
            "mimageviewer-core.exe",
            "mimageviewer-remote.exe",
            "mimageviewer-epub-pdf.exe",
            "mimageviewer-mcp.exe",
            "mimageviewer-browser-host.exe",
            "mimageviewer-musicvideo.exe",
            "avcodec-61.dll",
            "avformat-61.dll",
            "avutil-59.dll",
            "avfilter-10.dll",
            "swscale-8.dll",
            "swresample-5.dll",
            "msvcp140.dll",
            "msvcp140_1.dll",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
        ];
        assert_eq!(super::ASSETS.len(), expected_names.len());
        let editor = runtime_dir
            .join("mimageviewer-core.exe")
            .with_file_name("mimageviewer-musicvideo.exe");
        assert!(editor.is_file());
        assert_eq!(std::fs::read(&editor).unwrap(), super::MUSICVIDEO_EXE);
        assert_eq!(
            super::sha256_file_hex(&editor).unwrap(),
            env!("MIMV_MUSICVIDEO_EXE_SHA256")
        );
        // All previously embedded assets still have exactly their declared contents.
        for name in expected_names {
            let asset = super::ASSETS.iter().find(|asset| asset.0 == name).unwrap();
            let path = runtime_dir.join(name);
            assert_eq!(std::fs::read(&path).unwrap(), asset.1, "{name}");
            assert_eq!(super::sha256_file_hex(&path).unwrap(), asset.2, "{name}");
        }
    }

    #[test]
    fn browser818_bundle_host_hash_extract_and_repair_preserve_other_assets() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = temp.path().join("runtime").join(super::VERSION);
        std::fs::create_dir_all(&runtime).unwrap();
        let asset = super::ASSETS
            .iter()
            .find(|asset| asset.0 == "mimageviewer-browser-host.exe")
            .unwrap();
        let sibling = runtime.join("mimageviewer-core.exe");
        std::fs::write(&sibling, b"unchanged existing core").unwrap();
        super::extract_asset(&runtime, asset).unwrap();
        let host = runtime.join(asset.0);
        assert_eq!(std::fs::read(&host).unwrap(), asset.1);
        assert_eq!(super::sha256_file_hex(&host).unwrap(), asset.2);
        let mut corrupt = std::fs::read(&host).unwrap();
        corrupt[0] ^= 0xff;
        std::fs::write(&host, corrupt).unwrap();
        assert_eq!(
            std::fs::read_to_string(super::sidecar_hash_path(&host))
                .unwrap()
                .trim(),
            asset.2
        );
        super::extract_asset(&runtime, asset).unwrap();
        assert_eq!(std::fs::read(&host).unwrap(), asset.1);
        assert_eq!(std::fs::read(sibling).unwrap(), b"unchanged existing core");
    }

    #[test]
    fn embedded_musicvideo_editor_repairs_corruption_with_a_current_sidecar() {
        let temp = tempfile::tempdir().unwrap();
        let runtime_dir = temp.path().join("runtime").join(super::VERSION);
        std::fs::create_dir_all(&runtime_dir).unwrap();
        let asset = super::ASSETS
            .iter()
            .find(|asset| asset.0 == "mimageviewer-musicvideo.exe")
            .unwrap();
        super::extract_asset(&runtime_dir, asset).unwrap();
        let editor = runtime_dir.join(asset.0);
        let sidecar = super::sidecar_hash_path(&editor);
        let mut corrupt = std::fs::read(&editor).unwrap();
        corrupt[0] ^= 0xff;
        std::fs::write(&editor, corrupt).unwrap();
        assert_eq!(std::fs::read_to_string(&sidecar).unwrap().trim(), asset.2);
        super::extract_asset(&runtime_dir, asset).unwrap();
        assert_eq!(std::fs::read(&editor).unwrap(), asset.1);
        assert_eq!(super::sha256_file_hex(&editor).unwrap(), asset.2);
    }

    #[test]
    fn embedded_vcrt_extracts_beside_both_runtime_executables() {
        let expected = [
            "msvcp140.dll",
            "msvcp140_1.dll",
            "vcruntime140.dll",
            "vcruntime140_1.dll",
        ];
        let temp = tempfile::tempdir().unwrap();
        let runtime_dir = temp.path().join("runtime").join(super::VERSION);
        std::fs::create_dir_all(&runtime_dir).unwrap();
        for name in expected {
            let asset = super::ASSETS
                .iter()
                .find(|(asset_name, _, _)| *asset_name == name)
                .unwrap_or_else(|| panic!("{name} must be embedded"));
            super::extract_asset(&runtime_dir, asset).unwrap();
            let extracted = runtime_dir.join(name);
            assert_eq!(super::sha256_file_hex(&extracted).unwrap(), asset.2);
        }
        assert!(
            super::ASSETS
                .iter()
                .any(|(name, _, _)| *name == "mimageviewer-core.exe")
        );
        assert!(
            super::ASSETS
                .iter()
                .any(|(name, _, _)| *name == "mimageviewer-remote.exe")
        );
    }

    #[test]
    fn embedded_vcrt_repairs_same_length_corruption_even_with_a_current_sidecar() {
        let temp = tempfile::tempdir().unwrap();
        let runtime_dir = temp.path().join("runtime").join(super::VERSION);
        std::fs::create_dir_all(&runtime_dir).unwrap();
        let asset = super::ASSETS
            .iter()
            .find(|(name, _, _)| *name == "vcruntime140.dll")
            .expect("vcruntime140.dll must be embedded");
        super::extract_asset(&runtime_dir, asset).unwrap();

        let extracted = runtime_dir.join(asset.0);
        let sidecar = super::sidecar_hash_path(&extracted);
        let mut corrupt = std::fs::read(&extracted).unwrap();
        corrupt[0] ^= 0xff;
        std::fs::write(&extracted, &corrupt).unwrap();
        assert_eq!(std::fs::read_to_string(&sidecar).unwrap().trim(), asset.2);

        super::extract_asset(&runtime_dir, asset).unwrap();
        assert_eq!(std::fs::read(&extracted).unwrap(), asset.1);

        // A valid CRT is accepted without trying to replace it. Read-only is a deterministic
        // guard against an unnoticed rewrite; restore permissions so TempDir can clean up.
        let mut permissions = std::fs::metadata(&extracted).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&extracted, permissions.clone()).unwrap();
        let result = super::extract_asset(&runtime_dir, asset);
        permissions.set_readonly(false);
        std::fs::set_permissions(&extracted, permissions).unwrap();
        result.expect("a current CRT must not be rewritten");
    }

    #[test]
    fn embedded_epub_worker_repairs_same_length_corruption_even_with_a_current_sidecar() {
        let temp = tempfile::tempdir().unwrap();
        let runtime_dir = temp.path().join("runtime").join(super::VERSION);
        std::fs::create_dir_all(&runtime_dir).unwrap();
        let asset = super::ASSETS
            .iter()
            .find(|(name, _, _)| *name == "mimageviewer-epub-pdf.exe")
            .expect("EPUB worker must be embedded");
        super::extract_asset(&runtime_dir, asset).unwrap();

        let extracted = runtime_dir.join(asset.0);
        let sidecar = super::sidecar_hash_path(&extracted);
        let mut corrupt = std::fs::read(&extracted).unwrap();
        corrupt[0] ^= 0xff;
        std::fs::write(&extracted, &corrupt).unwrap();
        assert_eq!(corrupt.len(), asset.1.len());
        assert_eq!(std::fs::read_to_string(&sidecar).unwrap().trim(), asset.2);

        super::extract_asset(&runtime_dir, asset).unwrap();
        assert_eq!(super::sha256_file_hex(&extracted).unwrap(), asset.2);
    }
}

#[cfg(test)]
mod final_boundary_tests {
    #[test]
    fn launcher_success_and_error_exit_preserve_startup_tail() {
        for (outcome, code) in [("ok", 0), ("error", 1)] {
            let directory = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "final_boundary_tests::launcher_exit_child",
                    "--ignored",
                    "--nocapture",
                ])
                .env("MIV_LAUNCHER_EXIT_TEST", outcome)
                .env("LOCALAPPDATA", directory.path())
                .env_remove(miv_startup::HANDOFF_ENV)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(code), "{:?}", output);
            let log = std::fs::read_dir(directory.path().join("mimageviewer/startup-logs/v2"))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
                .unwrap();
            let rows = std::fs::read_to_string(log)
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>();
            assert!(rows.iter().any(|row| row.contains("pending-before-exit")));
            assert!(
                rows.last()
                    .unwrap()
                    .contains("\"name\":\"process.terminal\"")
            );
            let outcome = if code == 0 { "Ok" } else { "Error" };
            assert!(
                rows.last()
                    .unwrap()
                    .contains(&format!("\"outcome\":\"{outcome}\""))
            );
        }
    }
    #[test]
    #[ignore = "isolated actual launcher completion and process exit"]
    fn launcher_exit_child() {
        let outcome = std::env::var("MIV_LAUNCHER_EXIT_TEST").unwrap();
        miv_startup::init_process(miv_startup::Role::Launcher, super::VERSION, false);
        for _ in 0..512 {
            miv_startup::record_detail(
                "exit-fixture",
                mimageviewer_safe_log::safe_format!("pending-before-exit"),
            );
        }
        let result = if outcome == "ok" {
            Ok("test-success")
        } else {
            Err("test-error".to_owned())
        };
        let code = super::complete_launcher(result, |_| {});
        std::process::exit(code);
    }
    #[test]
    fn gpu_options_survive_new_instance_forwarding_with_paths_and_delimiters() {
        use std::ffi::OsString;
        for flag in ["--gpu-backend", "--gpu-test-fail-device"] {
            for value in ["auto", "dx12", "vulkan"] {
                for suffix in [
                    vec![],
                    vec![r"C:\images"],
                    vec!["--", r"C:\images"],
                    vec!["--"],
                ] {
                    let mut args: Vec<OsString> =
                        [flag, value].into_iter().map(OsString::from).collect();
                    args.extend(suffix.into_iter().map(OsString::from));
                    let command = super::core_command(std::path::Path::new("core.exe"), &args);
                    assert_eq!(command.get_program(), "core.exe");
                    assert_eq!(
                        command.get_args().collect::<Vec<_>>(),
                        args.iter().map(OsString::as_os_str).collect::<Vec<_>>()
                    );
                }
            }
        }
        let args: Vec<OsString> = ["--", "--gpu-backend", "vulkan"]
            .into_iter()
            .map(OsString::from)
            .collect();
        assert_eq!(
            super::core_command(std::path::Path::new("core.exe"), &args)
                .get_args()
                .collect::<Vec<_>>(),
            args.iter().map(OsString::as_os_str).collect::<Vec<_>>()
        );
    }
}
