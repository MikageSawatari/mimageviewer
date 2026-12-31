//! シングルインスタンス検出 + 起動要求 (v0.9)。
//!
//! 目的:
//! 1. トレイ常駐中に exe が 2 重起動されても 2 個並列には動かないこと
//!    (同じ APPDATA 配下の SQLite DB に別々の writer が付くのを避ける)。
//! 2. インストーラ (Inno Setup) の `SignalAppShutdown` と名前を合わせ、
//!    終了要求後に mutex が消えるまで待てるようにする。
//! 3. 2 重起動しようとしたときに、既存インスタンスのウィンドウを復帰させる
//!    (= タスクトレイ常駐中でも "再度 mIV を起動" でウィンドウが戻ってくる体験)。
//!
//! ## 動作
//!
//! 起動直後に Windows の Named Mutex (`Global\mImageViewerInstance_v1`) を作成する。
//! 既に存在していた場合 (= 別プロセスが掴んでいる) は、2 重起動と判断して
//! `is_first_instance() = false` が返る。その guard はすぐ破棄し、共通の
//! instance 判定で activate event が無ければ終了処理の完了を待つ。
//! mutex が無くなれば取り直して起動し、event があれば既存インスタンスに要求を渡す。
//!
//! 既存インスタンス側では `spawn_activation_listener(hwnd)` で waiter スレッドを
//! 起動しておく。SetEvent で起床して `ShowWindow + SetForegroundWindow` を直接呼ぶ。
//! `on_exit` の最初に停止を知らせ、待ち受けスレッドが activate / shutdown event を閉じる。
//! mutex は main の最後まで保持する。
//!
//! ## 名前の互換性
//!
//! - Mutex / shutdown event 名: `installer/launcher_swap.iss` と一致必須
//! - Activate event 名: launcher と core で共有
//!
//! ## 非 Windows
//!
//! 非 Windows では常に「1 個目」扱いにして機能を no-op 化する。

pub(crate) mod browser_view;

/// 1 個目でプロセス終了まで保持する単一インスタンスガード。
/// 1 個目のインスタンスは mutex + activate event の両方を取得し、2 個目以降は
/// 既存 mutex の handle を取得して `is_first_instance() = false` となる。
pub struct SingleInstanceGuard {
    #[cfg(windows)]
    _mutex: windows::Win32::Foundation::HANDLE,
    is_first: bool,
}

/// 1 個目のインスタンスが `SingleInstanceGuard::acquire` 内で作成した
/// activate event の生 HANDLE 値を保持する process-wide スロット。
/// `spawn_activation_listener` が読んで待機に使う。
///
/// mutex 取得に続けて作る。間の短い隙間は起動側の再判定で扱う。
#[cfg(windows)]
static ACTIVATE_EVENT_RAW: std::sync::OnceLock<isize> = std::sync::OnceLock::new();

/// Inno Setup インストーラから呼ばれ、既存インスタンスにクリーン終了を要求するための
/// shutdown event の生 HANDLE。トレイ常駐中でも、インストーラが `SetEvent` すれば
/// アプリは tray "終了" と同じ on_exit 経由で抜けるので、ユーザが手動でトレイを
/// 操作しなくても次ステップに進めるようになる。
#[cfg(windows)]
static SHUTDOWN_EVENT_RAW: std::sync::OnceLock<isize> = std::sync::OnceLock::new();

/// `data_dir` ごとに分離した実行時名。`SingleInstanceGuard::acquire` より前に
/// `data_dir::init()` が済んでいることを前提に、プロセス内では一度だけ確定する。
static PROCESS_NAMES: std::sync::OnceLock<ProcessNames> = std::sync::OnceLock::new();

/// インストーラの `SignalAppShutdown` が確認する mutex 名。
///
/// - `Global\` プレフィックス: ターミナルサービス (リモートデスクトップ) 配下でも
///   全セッションを通じて一意にする。管理者権限なしでも作成可能。
/// - `_v1`: 将来の破壊的変更時に名前空間を切り替える余地。
///
/// portable ビルドは別名前空間 (`_portable_v1`) にして、インストール版がトレイ常駐中でも
/// ポータブル版を独立起動できるようにする (別 data_dir なので DB 衝突なし)。
/// ⚠ **非 portable の定義を先に置くこと**: launcher の `build.rs` (`extract_const`) が
/// 最初の `pub const MUTEX_NAME` 行を拾う。launcher は常に非 portable なので非 portable 名が
/// 先頭でないと埋め込み名がずれる。ACTIVATE_EVENT_NAME も同様。
#[cfg(not(feature = "portable"))]
pub const MUTEX_NAME: &str = "Global\\mImageViewerInstance_v1";
#[cfg(feature = "portable")]
pub const MUTEX_NAME: &str = "Global\\mImageViewerInstance_portable_v1";

impl SingleInstanceGuard {
    /// `MUTEX_NAME` で Named Mutex を作成する。既存なら `is_first_instance() = false`。
    /// 1 個目の場合は activate event も一緒に作成して後段の listener が使えるようにする。
    pub fn acquire() -> Self {
        #[cfg(windows)]
        {
            use windows::Win32::System::Threading::CreateEventW;
            use windows::core::PCWSTR;

            let names = process_names();
            let guard = Self::acquire_mutex(&names.mutex);

            // Minimize the gap between creating the mutex and publishing its events.
            if guard.is_first_instance() {
                let activate_wide: Vec<u16> =
                    names.activate_event.encode_utf16().chain([0]).collect();
                // auto-reset (`bManualReset=false`) + 初期 non-signaled
                match unsafe { CreateEventW(None, false, false, PCWSTR(activate_wide.as_ptr())) } {
                    Ok(h) => {
                        let _ = ACTIVATE_EVENT_RAW.set(h.0 as isize);
                    }
                    Err(e) => {
                        crate::logger::log(format!(
                            "single_instance: CreateEventW(activate) failed: {e:?}"
                        ));
                    }
                }
                let shutdown_wide: Vec<u16> =
                    names.shutdown_event.encode_utf16().chain([0]).collect();
                match unsafe { CreateEventW(None, false, false, PCWSTR(shutdown_wide.as_ptr())) } {
                    Ok(h) => {
                        let _ = SHUTDOWN_EVENT_RAW.set(h.0 as isize);
                    }
                    Err(e) => {
                        crate::logger::log(format!(
                            "single_instance: CreateEventW(shutdown) failed: {e:?}"
                        ));
                    }
                }
            }

            guard
        }
        #[cfg(not(windows))]
        {
            SingleInstanceGuard { is_first: true }
        }
    }

    #[cfg(windows)]
    fn acquire_mutex(name: &str) -> Self {
        use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
        use windows::Win32::System::Threading::CreateMutexW;
        use windows::core::PCWSTR;

        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let (_mutex, is_first) = match unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) } {
            Ok(handle) => (handle, unsafe { GetLastError() } != ERROR_ALREADY_EXISTS),
            Err(error) => {
                crate::logger::log(format!(
                    "single_instance: CreateMutexW failed: {error:?} — continuing as first"
                ));
                (HANDLE::default(), true)
            }
        };
        Self { _mutex, is_first }
    }

    /// 今のプロセスが 1 個目 (mutex の新規作成者) か。
    /// false のときは既にもう 1 つ mImageViewer が動いている。
    pub fn is_first_instance(&self) -> bool {
        self.is_first
    }
}

pub(crate) fn acquire_for_startup() -> Result<Option<SingleInstanceGuard>, &'static str> {
    #[cfg(windows)]
    {
        use std::time::Instant;

        let names = process_names();
        let mut wait_started = None;
        let result = acquire_or_settle(
            SingleInstanceGuard::acquire,
            || probe_existing_instance(&names.mutex, &names.activate_event),
            Instant::now,
            |duration| {
                wait_started.get_or_insert_with(Instant::now);
                std::thread::sleep(duration);
            },
        );
        if let Some(start) = wait_started {
            miv_startup::record_detail(
                "instance_wait_ms",
                &start.elapsed().as_millis().to_string(),
            );
        }
        result
    }
    #[cfg(not(windows))]
    {
        Ok(Some(SingleInstanceGuard::acquire()))
    }
}

#[cfg(windows)]
fn probe_existing_instance(
    mutex: &str,
    event: &str,
) -> mimageviewer_browser_view_ipc::instance::InstanceState {
    use mimageviewer_browser_view_ipc::instance::{self, InstanceState};

    // CreateMutexW has already reported an existing instance.
    instance::probe(mutex, event).unwrap_or_else(|error| {
        miv_startup::record_detail("instance_probe", &error.to_string());
        InstanceState::Running
    })
}

#[cfg(windows)]
fn acquire_or_settle(
    mut acquire: impl FnMut() -> SingleInstanceGuard,
    mut probe: impl FnMut() -> mimageviewer_browser_view_ipc::instance::InstanceState,
    mut now: impl FnMut() -> std::time::Instant,
    mut sleep: impl FnMut(std::time::Duration),
) -> Result<Option<SingleInstanceGuard>, &'static str> {
    use mimageviewer_browser_view_ipc::instance::{self, SettledState};

    let deadline = now() + instance::EXIT_TIMEOUT;
    let guard = acquire();
    if guard.is_first_instance() {
        return Ok(Some(guard));
    }
    // A secondary handle would keep the exiting instance's mutex alive.
    drop(guard);

    loop {
        match instance::settle(deadline, || Ok(probe()), &mut now, &mut sleep)
            .map_err(|_| instance::EXIT_TIMEOUT_MESSAGE)?
        {
            SettledState::Running => return Ok(None),
            SettledState::Absent => {
                let guard = acquire();
                if guard.is_first_instance() {
                    return Ok(Some(guard));
                }
                drop(guard);
                instance::wait_for_reprobe(deadline, &mut now, &mut sleep)
                    .map_err(|_| instance::EXIT_TIMEOUT_MESSAGE)?;
            }
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::CloseHandle;
            unsafe {
                if !self._mutex.is_invalid() {
                    let _ = CloseHandle(self._mutex);
                }
            }
            // activate event は listener が CloseHandle するので触らない。
        }
    }
}

/// 2 重起動時に既存インスタンスに投げる「起きて前面に来い」シグナルの Named Event 名。
///
/// Global\ プレフィックスで全セッション共有。Auto-reset (マニュアル reset=FALSE) に
/// することで、シグナルが届いた瞬間に自動で non-signaled に戻る → 連続再トリガ可能。
/// portable は別名前空間にして、インストール版の activate event を叩かないようにする。
#[cfg(not(feature = "portable"))]
pub const ACTIVATE_EVENT_NAME: &str = "Global\\mImageViewerActivate_v1";
#[cfg(feature = "portable")]
pub const ACTIVATE_EVENT_NAME: &str = "Global\\mImageViewerActivate_portable_v1";

/// 2 重起動されたプロセスから既存インスタンスへ「このパスを開いてほしい」を渡す
/// Named Pipe。activate event は値を運べないので、ウィンドウ復帰通知とは別に
/// 小さな byte stream IPC を使う。
#[cfg(not(feature = "portable"))]
pub const OPEN_PATH_PIPE_NAME: &str = r"\\.\pipe\mImageViewerOpenPath_v1";
#[cfg(feature = "portable")]
pub const OPEN_PATH_PIPE_NAME: &str = r"\\.\pipe\mImageViewerOpenPath_portable_v1";

/// インストーラ (Inno Setup `[Code]` / `SignalAppShutdown`) が、既存の mIV インスタンスに
/// クリーン終了を要求するための Named Event 名。トレイ常駐中のインスタンスでも
/// この event を拾うと `on_exit` 経由で DB 書き出し + 設定保存してから抜けるので、
/// 「インストール時にトレイの "終了" を手動で押す」手順が要らなくなる。
#[cfg(not(feature = "portable"))]
pub const SHUTDOWN_EVENT_NAME: &str = "Global\\mImageViewerShutdown_v1";
// portable はインストーラ非経由なので shutdown event 連携は使わないが、名前空間は分離しておく。
#[cfg(feature = "portable")]
pub const SHUTDOWN_EVENT_NAME: &str = "Global\\mImageViewerShutdown_portable_v1";

#[derive(Clone, Debug, Eq, PartialEq)]
struct ProcessNames {
    mutex: String,
    activate_event: String,
    open_path_pipe: String,
    browser_view_pipe: String,
    shutdown_event: String,
}

impl ProcessNames {
    fn for_data_dir(data_dir: &std::path::Path, flavor_default: &std::path::Path) -> Self {
        let suffix = data_dir_namespace_suffix(data_dir, flavor_default).unwrap_or_default();
        Self {
            mutex: format!("{MUTEX_NAME}{suffix}"),
            activate_event: format!("{ACTIVATE_EVENT_NAME}{suffix}"),
            open_path_pipe: format!("{OPEN_PATH_PIPE_NAME}{suffix}"),
            browser_view_pipe: format!(
                "{}{suffix}",
                if cfg!(feature = "portable") {
                    mimageviewer_browser_view_ipc::PORTABLE_PIPE_NAME
                } else {
                    mimageviewer_browser_view_ipc::PIPE_NAME
                }
            ),
            shutdown_event: format!("{SHUTDOWN_EVENT_NAME}{suffix}"),
        }
    }
}

fn process_names() -> &'static ProcessNames {
    PROCESS_NAMES.get_or_init(|| {
        ProcessNames::for_data_dir(&crate::data_dir::get(), &crate::data_dir::flavor_default())
    })
}

fn data_dir_namespace_suffix(
    data_dir: &std::path::Path,
    flavor_default: &std::path::Path,
) -> Option<String> {
    use sha2::{Digest, Sha256};

    let data_key = resolved_data_dir_key(data_dir);
    if data_key == resolved_data_dir_key(flavor_default) {
        return None;
    }
    let digest = Sha256::digest(data_key.as_bytes());
    let mut short = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(short, "{byte:02x}");
    }
    Some(format!("_data_{short}"))
}

/// 相対 path、`.` / `..`、既存 symlink/junction、Windows verbatim prefix、区切り文字、
/// 大文字小文字の表記差を同じ名前空間キーへ寄せる。data directory 自体がまだ無い場合は、
/// 最も深い既存の親だけ canonicalize して、未作成の末尾を戻す。
pub(crate) fn resolved_data_dir_key(path: &std::path::Path) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let resolved = canonicalize_existing_prefix(&absolute);
    let mut key = resolved.to_string_lossy().replace('\\', "/");
    if let Some(rest) = key.strip_prefix("//?/UNC/") {
        key = format!("//{rest}");
    } else if let Some(rest) = key.strip_prefix("//?/") {
        key = rest.to_owned();
    }
    while key.len() > 1 && key.ends_with('/') {
        key.pop();
    }
    key.to_lowercase()
}

fn canonicalize_existing_prefix(path: &std::path::Path) -> std::path::PathBuf {
    let mut cursor = path;
    let mut missing = Vec::new();
    loop {
        if let Ok(mut resolved) = std::fs::canonicalize(cursor) {
            for component in missing.iter().rev() {
                resolved.push(component);
            }
            return resolved;
        }
        let Some(name) = cursor.file_name() else {
            return path.to_path_buf();
        };
        missing.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            return path.to_path_buf();
        };
        cursor = parent;
    }
}

/// 既存インスタンスに「ウィンドウを復帰させろ」と通知する。Windows 専用。
/// 2 重起動検出時に呼び、既存プロセスが応答してから自プロセスを終了する想定。
pub fn signal_activate_existing() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
        use windows::core::PCWSTR;

        let name_wide: Vec<u16> = process_names()
            .activate_event
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            match OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name_wide.as_ptr())) {
                Ok(handle) => {
                    let ok = SetEvent(handle).is_ok();
                    let _ = CloseHandle(handle);
                    if !ok {
                        crate::logger::log("single_instance: SetEvent failed");
                    }
                    ok
                }
                Err(e) => {
                    crate::logger::log(format!(
                        "single_instance: OpenEventW failed (existing instance may not be ready): {e:?}"
                    ));
                    false
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Request the same orderly exit as the installer, in the current data-dir namespace.
/// Open a fresh handle: the listener can already have closed its original handle.
#[cfg(windows)]
pub(crate) fn signal_shutdown() -> bool {
    signal_named_shutdown_event(&process_names().shutdown_event)
}

#[cfg(windows)]
fn signal_named_shutdown_event(name: &str) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
    use windows::core::PCWSTR;

    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    unsafe {
        match OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wide.as_ptr())) {
            Ok(handle) => {
                let result = SetEvent(handle);
                let _ = CloseHandle(handle);
                result.is_ok()
            }
            Err(_) => false,
        }
    }
}

#[cfg(windows)]
const OPEN_PATH_MAX_U16: usize = 32_767;
#[cfg(windows)]
const OPEN_PATH_PIPE_BUFFER_BYTES: u32 = 64 * 1024;
#[cfg(windows)]
const OPEN_PATH_CONNECT_ATTEMPTS: usize = 20;
#[cfg(windows)]
const OPEN_PATH_NOT_FOUND_RETRY_MS: u64 = 25;
#[cfg(windows)]
const OPEN_PATH_BUSY_WAIT_MS: u32 = 50;

/// 2 重起動時に既存インスタンスへ「開くパス」を送る。Windows 専用。
/// 成否に関わらず呼び出し側は `signal_activate_existing()` で前面化も要求する。
pub fn send_open_path_to_existing(path: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        let Some(message) = encode_open_path_message(path) else {
            crate::logger::log(format!(
                "single_instance: open path is too long or empty: {}",
                path.display()
            ));
            return false;
        };
        send_open_path_message_to_existing(&message, true)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

#[cfg(windows)]
fn encode_open_path_message(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::os::windows::ffi::OsStrExt;

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide.len() > OPEN_PATH_MAX_U16 {
        return None;
    }
    let mut message = Vec::with_capacity(4 + wide.len() * 2);
    message.extend_from_slice(&(wide.len() as u32).to_le_bytes());
    for unit in wide {
        message.extend_from_slice(&unit.to_le_bytes());
    }
    Some(message)
}

#[cfg(windows)]
fn decode_open_path_message(message: &[u8]) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;

    if message.len() < 4 {
        return None;
    }
    let len = u32::from_le_bytes(message[0..4].try_into().ok()?) as usize;
    if len == 0 || len > OPEN_PATH_MAX_U16 {
        return None;
    }
    let body_len = len.checked_mul(2)?;
    if message.len() != 4 + body_len {
        return None;
    }
    let mut units = Vec::with_capacity(len);
    for chunk in message[4..].chunks_exact(2) {
        units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
    }
    Some(std::path::PathBuf::from(std::ffi::OsString::from_wide(
        &units,
    )))
}

#[cfg(windows)]
fn open_path_pipe_name_wide() -> Vec<u16> {
    process_names()
        .open_path_pipe
        .encode_utf16()
        .chain([0])
        .collect()
}

#[cfg(windows)]
fn send_open_path_message_to_existing(message: &[u8], retry_not_found: bool) -> bool {
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GetLastError,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows::Win32::System::Pipes::WaitNamedPipeW;
    use windows::core::PCWSTR;

    let name_wide = open_path_pipe_name_wide();
    let max_attempts = if retry_not_found {
        OPEN_PATH_CONNECT_ATTEMPTS
    } else {
        1
    };
    for attempt in 0..max_attempts {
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
                let ok = write_pipe_all(handle, message);
                unsafe {
                    let _ = CloseHandle(handle);
                }
                if !ok {
                    crate::logger::log("single_instance: open path pipe write failed");
                }
                return ok;
            }
            Err(e) => {
                let last = unsafe { GetLastError() };
                if last == ERROR_PIPE_BUSY {
                    unsafe {
                        let _ = WaitNamedPipeW(PCWSTR(name_wide.as_ptr()), OPEN_PATH_BUSY_WAIT_MS);
                    }
                    continue;
                }
                if retry_not_found && last == ERROR_FILE_NOT_FOUND && attempt + 1 < max_attempts {
                    std::thread::sleep(std::time::Duration::from_millis(
                        OPEN_PATH_NOT_FOUND_RETRY_MS,
                    ));
                    continue;
                }
                crate::logger::log(format!(
                    "single_instance: open path pipe connect failed: {e:?}"
                ));
                return false;
            }
        }
    }
    crate::logger::log("single_instance: open path pipe connect timed out");
    false
}

#[cfg(windows)]
fn write_pipe_all(handle: windows::Win32::Foundation::HANDLE, mut bytes: &[u8]) -> bool {
    use windows::Win32::Storage::FileSystem::WriteFile;

    while !bytes.is_empty() {
        let mut written = 0_u32;
        if unsafe { WriteFile(handle, Some(bytes), Some(&mut written), None) }.is_err()
            || written == 0
        {
            return false;
        }
        bytes = &bytes[written as usize..];
    }
    true
}

#[cfg(windows)]
fn poke_open_path_listener() {
    let message = 0_u32.to_le_bytes();
    let _ = send_open_path_message_to_existing(&message, false);
}

#[cfg(windows)]
fn spawn_open_path_listener(
    stop_event_raw: isize,
    egui_ctx: eframe::egui::Context,
    open_path_tx: std::sync::mpsc::Sender<ActivationOpenPath>,
    remote_session: Option<crate::remote_ipc::session::SessionHandle>,
) -> Option<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("mimv-open-path-listener".into())
        .spawn(move || {
            open_path_listener_loop(stop_event_raw, egui_ctx, open_path_tx, remote_session)
        })
        .ok()
}

#[cfg(windows)]
fn open_path_listener_loop(
    stop_event_raw: isize,
    egui_ctx: eframe::egui::Context,
    open_path_tx: std::sync::mpsc::Sender<ActivationOpenPath>,
    remote_session: Option<crate::remote_ipc::session::SessionHandle>,
) {
    use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, HANDLE};
    use windows::Win32::Storage::FileSystem::PIPE_ACCESS_INBOUND;
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, NAMED_PIPE_MODE,
        PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows::core::PCWSTR;

    let stop_event = HANDLE(stop_event_raw as *mut _);
    let name_wide = open_path_pipe_name_wide();
    loop {
        if stop_event_is_set(stop_event) {
            break;
        }

        // PIPE_REJECT_REMOTE_CLIENTS: named pipe は既定で SMB 経由のリモート接続も
        // 受け付けるが、これは同一マシン内の単一インスタンス連携専用なのでリモート
        // クライアントを拒否して攻撃面を縮小する (post-v1.3.0 backlog 堅牢化)。
        let pipe_mode = NAMED_PIPE_MODE(
            PIPE_TYPE_BYTE.0 | PIPE_READMODE_BYTE.0 | PIPE_WAIT.0 | PIPE_REJECT_REMOTE_CLIENTS.0,
        );
        let pipe = unsafe {
            CreateNamedPipeW(
                PCWSTR(name_wide.as_ptr()),
                PIPE_ACCESS_INBOUND,
                pipe_mode,
                1,
                0,
                OPEN_PATH_PIPE_BUFFER_BYTES,
                0,
                None,
            )
        };
        if pipe.is_invalid() {
            crate::logger::log("single_instance: CreateNamedPipeW(open path) failed");
            break;
        }

        let connected = unsafe {
            ConnectNamedPipe(pipe, None).is_ok() || GetLastError() == ERROR_PIPE_CONNECTED
        };
        if !connected {
            unsafe {
                let _ = CloseHandle(pipe);
            }
            continue;
        }

        // Classify immediately after the complete pipe message is read, before cleanup or UI
        // scheduling can let a Remote return change the phase seen by this request.
        let request = read_open_path_message(pipe)
            .map(|path| ActivationOpenPath::received(path, remote_session.as_ref()));
        unsafe {
            let _ = DisconnectNamedPipe(pipe);
            let _ = CloseHandle(pipe);
        }

        if stop_event_is_set(stop_event) {
            break;
        }
        let Some(request) = request else {
            continue;
        };
        crate::logger::log(format!(
            "single_instance: received open path: {}",
            request.path.display()
        ));
        if open_path_tx.send(request).is_err() {
            break;
        }
        egui_ctx.request_repaint();
    }
    crate::logger::log("single_instance: open path listener thread exiting");
}

#[cfg(windows)]
fn stop_event_is_set(stop_event: windows::Win32::Foundation::HANDLE) -> bool {
    use windows::Win32::Foundation::WAIT_OBJECT_0;
    use windows::Win32::System::Threading::WaitForSingleObject;

    unsafe { WaitForSingleObject(stop_event, 0) == WAIT_OBJECT_0 }
}

#[cfg(windows)]
fn read_open_path_message(pipe: windows::Win32::Foundation::HANDLE) -> Option<std::path::PathBuf> {
    let mut message = read_pipe_exact(pipe, 4)?;
    let len = u32::from_le_bytes(message[0..4].try_into().ok()?) as usize;
    if len == 0 {
        return None;
    }
    if len > OPEN_PATH_MAX_U16 {
        crate::logger::log(format!(
            "single_instance: open path message too long: {len} u16"
        ));
        return None;
    }
    let body = read_pipe_exact(pipe, len.checked_mul(2)?)?;
    message.extend_from_slice(&body);
    decode_open_path_message(&message)
}

#[cfg(windows)]
fn read_pipe_exact(handle: windows::Win32::Foundation::HANDLE, len: usize) -> Option<Vec<u8>> {
    use windows::Win32::Storage::FileSystem::ReadFile;

    let mut buf = vec![0_u8; len];
    let mut offset = 0;
    while offset < len {
        let mut read = 0_u32;
        if unsafe { ReadFile(handle, Some(&mut buf[offset..]), Some(&mut read), None) }.is_err()
            || read == 0
        {
            return None;
        }
        offset += read as usize;
    }
    Some(buf)
}

/// Pipe request with the Remote owner observed when the path was received.
pub(crate) struct ActivationOpenPath {
    pub(crate) path: std::path::PathBuf,
    pub(crate) request: crate::app::ViewerOpenRequest,
    pub(crate) remote_owned_at_receive: bool,
    pub(crate) acquisition_sequence_at_receive: Option<u64>,
    pub(crate) received_at: std::time::Instant,
}

impl ActivationOpenPath {
    pub(crate) fn received(
        path: std::path::PathBuf,
        remote_session: Option<&crate::remote_ipc::session::SessionHandle>,
    ) -> Self {
        Self::received_with_request(
            path,
            remote_session,
            crate::app::ViewerOpenRequest::preferences(),
        )
    }

    pub(crate) fn received_with_request(
        path: std::path::PathBuf,
        remote_session: Option<&crate::remote_ipc::session::SessionHandle>,
        request: crate::app::ViewerOpenRequest,
    ) -> Self {
        let snapshot = remote_session.map(crate::remote_ipc::session::SessionHandle::snapshot);
        Self {
            path,
            request,
            remote_owned_at_receive: snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.phase.blocks_local_control()),
            acquisition_sequence_at_receive: snapshot.map(|snapshot| snapshot.acquisition_sequence),
            received_at: std::time::Instant::now(),
        }
    }

    pub(crate) fn rejected_for_remote(&self, current_acquisition_sequence: Option<u64>) -> bool {
        self.remote_owned_at_receive
            || self.acquisition_sequence_at_receive != current_acquisition_sequence
    }
}

/// アクティベーションリスナースレッドのハンドル。
/// Drop でシャットダウン: `stop_event` を signal → waiter スレッドが抜ける。
pub struct ActivationListener {
    #[cfg(windows)]
    browser_listener: Option<browser_view::Listener>,
    #[cfg(windows)]
    stop_event: windows::Win32::Foundation::HANDLE,
    thread: Option<std::thread::JoinHandle<()>>,
    #[cfg(windows)]
    path_thread: Option<std::thread::JoinHandle<()>>,
}

impl ActivationListener {
    pub(crate) fn request_stop(&self) {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::System::Threading::SetEvent(self.stop_event);
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActivationSignal {
    Activate,
    Shutdown,
}

#[cfg(windows)]
fn wait_for_activation(
    stop: windows::Win32::Foundation::HANDLE,
    activate: windows::Win32::Foundation::HANDLE,
    shutdown: Option<windows::Win32::Foundation::HANDLE>,
) -> Option<ActivationSignal> {
    use windows::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{INFINITE, WaitForMultipleObjects};

    // Windows returns the lowest index when multiple events are signaled.
    let handles = [stop, activate, shutdown.unwrap_or_default()];
    let handles = &handles[..if shutdown.is_some() { 3 } else { 2 }];
    loop {
        let result = unsafe { WaitForMultipleObjects(handles, false, INFINITE) };
        if result == WAIT_OBJECT_0 {
            return None;
        } else if result.0 == WAIT_OBJECT_0.0 + 1 {
            return Some(ActivationSignal::Activate);
        } else if result.0 == WAIT_OBJECT_0.0 + 2 {
            return Some(ActivationSignal::Shutdown);
        } else if result == WAIT_FAILED {
            crate::logger::log("single_instance: WaitForMultipleObjects failed");
            return None;
        }
    }
}

#[cfg(windows)]
fn run_activation_waiter(
    stop: windows::Win32::Foundation::HANDLE,
    activate: windows::Win32::Foundation::HANDLE,
    shutdown: Option<windows::Win32::Foundation::HANDLE>,
    mut on_signal: impl FnMut(ActivationSignal),
) {
    use windows::Win32::Foundation::CloseHandle;

    while let Some(signal) = wait_for_activation(stop, activate, shutdown) {
        on_signal(signal);
    }
    unsafe {
        let _ = CloseHandle(activate);
        if let Some(shutdown) = shutdown {
            let _ = CloseHandle(shutdown);
        }
    }
}

#[cfg(windows)]
fn request_shutdown(
    hwnd_raw: isize,
    shutdown_requested: &std::sync::atomic::AtomicBool,
    ref_board_service: &crate::ref_board::service::RefBoardService,
    egui_ctx: &eframe::egui::Context,
) {
    ref_board_service.cancel_open_main_request();
    crate::logger::log("single_instance: shutdown event signaled — requesting clean exit");
    shutdown_requested.store(true, std::sync::atomic::Ordering::SeqCst);
    crate::window_activation::post_main_window_close(hwnd_raw, "single_instance::shutdown");
    egui_ctx.request_repaint();
}

/// メインプロセス側のシングルインスタンスリスナーを起動する。3 種のイベントを待機:
/// - **activate**: 2 重起動を試みた別プロセスが `signal_activate_existing()` を呼んだら、
///   `placement_slot` (あれば) を復元 + `ShowWindow` + `SetForegroundWindow` で前面に戻す
/// - **shutdown**: インストーラ (`SignalAppShutdown`) が発火したら、`shutdown_requested`
///   を立てて WM_CLOSE を投げ、tray 右クリック「終了」と同じクリーン終了経路に合流
///   (トレイ常駐で非表示なら DWM cloak を併用してフラッシュを抑える)
/// - **stop**: on_exit / Drop から待ち受けの停止を知らせる内部用
///
/// - `placement_slot`: トレイ hide 時に保存された `WINDOWPLACEMENT`。ある場合は
///   `SetWindowPlacement` で DPI 丸めを回避しつつ元のサイズ・位置で復元する。
/// - `shutdown_requested`: shutdown event を受けたときに `true` を書き込む共有フラグ。
///   `App::maybe_intercept_close` が見て「このクローズは本当に終了」と判断する。
///
/// activate / shutdown event は `SingleInstanceGuard::acquire` が OnceLock に既に登録
/// しているのでここで作成は不要。
pub(crate) fn spawn_activation_listener(
    hwnd_raw: isize,
    egui_ctx: eframe::egui::Context,
    placement_slot: crate::tray::PlacementSlot,
    shutdown_requested: std::sync::Arc<std::sync::atomic::AtomicBool>,
    open_path_tx: std::sync::mpsc::Sender<ActivationOpenPath>,
    remote_session: Option<crate::remote_ipc::session::SessionHandle>,
    ref_board_service: crate::ref_board::service::RefBoardService,
) -> Option<ActivationListener> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Threading::CreateEventW;
        use windows::core::PCWSTR;

        let Some(&activate_event_raw) = ACTIVATE_EVENT_RAW.get() else {
            crate::logger::log(
                "single_instance: ACTIVATE_EVENT_RAW not set (guard did not create event) — skipping listener",
            );
            return None;
        };
        // shutdown event は None でも activate listener 自体は動かせるように扱う
        // (古い DLL / まれに CreateEvent 失敗した場合のフォールバック)。
        let shutdown_event_raw = SHUTDOWN_EVENT_RAW.get().copied().unwrap_or(0);
        let stop_event: HANDLE = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
            Ok(h) => h,
            Err(e) => {
                crate::logger::log(format!("single_instance: CreateEventW(stop) failed: {e:?}"));
                return None;
            }
        };

        struct HandleSet {
            activate: isize,
            shutdown: isize,
            stop: isize,
        }
        let handles = HandleSet {
            activate: activate_event_raw,
            shutdown: shutdown_event_raw,
            stop: stop_event.0 as isize,
        };
        let path_thread = spawn_open_path_listener(
            stop_event.0 as isize,
            egui_ctx.clone(),
            open_path_tx.clone(),
            remote_session.clone(),
        );
        let browser_listener =
            browser_view::Listener::start(egui_ctx.clone(), open_path_tx, remote_session)
                .map_err(|error| {
                    crate::logger::log(format!("browser_view: listener start failed: {error}"))
                })
                .ok();

        let thread = std::thread::Builder::new()
            .name("mimv-activate-listener".into())
            .spawn(move || {
                let activate = HANDLE(handles.activate as *mut _);
                let stop = HANDLE(handles.stop as *mut _);
                let shutdown = (handles.shutdown != 0).then(|| HANDLE(handles.shutdown as *mut _));
                run_activation_waiter(stop, activate, shutdown, |signal| {
                    if signal == ActivationSignal::Activate {
                        crate::logger::log(
                            "single_instance: activate event signaled — restoring window",
                        );
                        crate::window_activation::activate_main_window(
                            hwnd_raw,
                            &placement_slot,
                            &egui_ctx,
                            "single_instance::activate",
                        );
                    } else {
                        request_shutdown(
                            hwnd_raw,
                            &shutdown_requested,
                            &ref_board_service,
                            &egui_ctx,
                        );
                    }
                });
                crate::logger::log("single_instance: listener thread exiting");
            })
            .ok()?;

        Some(ActivationListener {
            browser_listener,
            stop_event,
            thread: Some(thread),
            path_thread,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (
            hwnd_raw,
            egui_ctx,
            placement_slot,
            shutdown_requested,
            open_path_tx,
            remote_session,
            ref_board_service,
        );
        None
    }
}

impl Drop for ActivationListener {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::CloseHandle;
            self.request_stop();
            poke_open_path_listener();
            drop(self.browser_listener.take());
            if let Some(th) = self.thread.take() {
                let _ = th.join();
            }
            if let Some(th) = self.path_thread.take() {
                let _ = th.join();
            }
            unsafe {
                let _ = CloseHandle(self.stop_event);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use mimageviewer_browser_view_ipc::instance::{self, InstanceState};
    use std::cell::{Cell, RefCell};
    use std::time::Instant;
    use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE};
    use windows::Win32::System::Threading::{
        CreateEventW, EVENT_MODIFY_STATE, OpenEventW, ResetEvent, SetEvent,
    };
    use windows::core::PCWSTR;

    #[test]
    fn session_end_1448_named_shutdown_event_present_and_gone() {
        use windows::Win32::Foundation::WAIT_OBJECT_0;
        use windows::Win32::System::Threading::WaitForSingleObject;
        let (_, _, name) = section1425_test_names();
        assert!(!signal_named_shutdown_event(&name));
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let event = unsafe { CreateEventW(None, false, false, PCWSTR(wide.as_ptr())) }.unwrap();
        assert!(signal_named_shutdown_event(&name));
        assert_eq!(unsafe { WaitForSingleObject(event, 0) }, WAIT_OBJECT_0);
        unsafe { CloseHandle(event) }.unwrap();
        assert!(!signal_named_shutdown_event(&name));
    }

    fn section1425_test_names() -> (String, String, String) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = format!(
            "Local\\miv-core-1425-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        (
            format!("{base}-mutex"),
            format!("{base}-activate"),
            format!("{base}-shutdown"),
        )
    }

    fn test_event(name: &str, signaled: bool) -> HANDLE {
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        unsafe { CreateEventW(None, false, signaled, PCWSTR(wide.as_ptr())).unwrap() }
    }

    #[test]
    fn quit_maximized_1439_shutdown_event_posts_close() {
        use crate::window_activation::quit_test_window::QuitWindow;
        use std::sync::atomic::{AtomicBool, Ordering};
        use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_MAXIMIZE};

        let window = QuitWindow::new();
        let normal = window.normal_rect();
        window.show(SW_MAXIMIZE);
        window.show(SW_HIDE);
        window.clear_messages();
        let (_, activate_name, shutdown_name) = section1425_test_names();
        let activate = test_event(&activate_name, false);
        let shutdown = test_event(&shutdown_name, false);
        let stop = unsafe { CreateEventW(None, true, false, PCWSTR::null()).unwrap() };
        let shutdown_requested = AtomicBool::new(false);
        let service = crate::ref_board::service::RefBoardService::inert();
        let ctx = eframe::egui::Context::default();
        unsafe { SetEvent(shutdown).unwrap() };
        run_activation_waiter(stop, activate, Some(shutdown), |signal| {
            assert_eq!(signal, ActivationSignal::Shutdown);
            request_shutdown(window.raw(), &shutdown_requested, &service, &ctx);
            unsafe { SetEvent(stop).unwrap() };
        });
        unsafe { CloseHandle(stop).unwrap() };
        assert!(shutdown_requested.load(Ordering::SeqCst));
        window.assert_maximized_and_cloaked(normal);
    }

    #[test]
    fn section1425_core_drops_secondary_handle_before_wait() {
        let (mutex, event, _) = section1425_test_names();
        let mut owner = Some(SingleInstanceGuard::acquire_mutex(&mutex));
        assert!(owner.as_ref().unwrap().is_first_instance());
        // Closing the owner alone cannot remove a mutex with a secondary handle.
        let secondary = SingleInstanceGuard::acquire_mutex(&mutex);
        assert!(!secondary.is_first_instance());
        drop(owner.take());
        assert_eq!(
            instance::probe(&mutex, &event).unwrap(),
            InstanceState::Exiting
        );
        drop(secondary);
        assert_eq!(
            instance::probe(&mutex, &event).unwrap(),
            InstanceState::Absent
        );
        owner = Some(SingleInstanceGuard::acquire_mutex(&mutex));

        let clock = Cell::new(Instant::now());
        let guard = acquire_or_settle(
            || SingleInstanceGuard::acquire_mutex(&mutex),
            || probe_existing_instance(&mutex, &event),
            || clock.get(),
            |duration| {
                assert_eq!(duration, instance::POLL_INTERVAL);
                drop(owner.take().expect("one wait before reacquire"));
                assert_eq!(
                    instance::probe(&mutex, &event).unwrap(),
                    InstanceState::Absent
                );
                clock.set(clock.get() + duration);
            },
        )
        .unwrap()
        .unwrap();
        assert!(guard.is_first_instance());
    }

    #[test]
    fn section1425_core_drops_secondary_handle_before_forward_or_notice() {
        for running in [true, false] {
            let (mutex, event, _) = section1425_test_names();
            let owner = SingleInstanceGuard::acquire_mutex(&mutex);
            assert!(owner.is_first_instance());
            let activate = running.then(|| test_event(&event, false));
            let start = Instant::now();
            let clock = Cell::new(start);
            let result = acquire_or_settle(
                || SingleInstanceGuard::acquire_mutex(&mutex),
                || probe_existing_instance(&mutex, &event),
                || clock.get(),
                |duration| clock.set(clock.get() + duration),
            );
            if running {
                assert!(matches!(result, Ok(None)));
                assert_eq!(clock.get(), start);
            } else {
                assert!(
                    matches!(result, Err(message) if message == instance::EXIT_TIMEOUT_MESSAGE)
                );
                assert_eq!(clock.get() - start, instance::EXIT_TIMEOUT);
            }
            drop(owner);
            assert_eq!(
                instance::probe(&mutex, &event).unwrap(),
                InstanceState::Absent
            );
            if let Some(activate) = activate {
                unsafe { CloseHandle(activate).unwrap() };
            }
        }
    }

    #[test]
    fn section1425_core_probe_failure_routes_to_running_without_wait() {
        let (mutex, event, wrong_type) = section1425_test_names();
        let owner = SingleInstanceGuard::acquire_mutex(&mutex);
        assert!(owner.is_first_instance());
        let wrong_handle = test_event(&wrong_type, false);
        assert!(instance::probe(&wrong_type, &event).is_err());
        let result = acquire_or_settle(
            || SingleInstanceGuard::acquire_mutex(&mutex),
            || probe_existing_instance(&wrong_type, &event),
            Instant::now,
            |_| panic!("probe failure must not wait"),
        );
        assert!(matches!(result, Ok(None)));
        drop(owner);
        assert_eq!(
            instance::probe(&mutex, &event).unwrap(),
            InstanceState::Absent
        );
        unsafe { CloseHandle(wrong_handle).unwrap() };
    }

    #[test]
    fn section1425_core_reacquire_lost_race_routes_to_running() {
        let (mutex, event, _) = section1425_test_names();
        let owner = RefCell::new(Some(SingleInstanceGuard::acquire_mutex(&mutex)));
        let acquire_count = Cell::new(0);
        let start = Instant::now();
        let clock = Cell::new(start);
        let activate = Cell::new(None);
        let result = acquire_or_settle(
            || {
                acquire_count.set(acquire_count.get() + 1);
                if acquire_count.get() == 2 {
                    let winner = SingleInstanceGuard::acquire_mutex(&mutex);
                    assert!(winner.is_first_instance());
                    *owner.borrow_mut() = Some(winner);
                    activate.set(Some(test_event(&event, false)));
                }
                SingleInstanceGuard::acquire_mutex(&mutex)
            },
            || {
                if acquire_count.get() == 1 {
                    drop(owner.borrow_mut().take());
                }
                probe_existing_instance(&mutex, &event)
            },
            || clock.get(),
            |duration| {
                assert_eq!(duration, instance::POLL_INTERVAL);
                clock.set(clock.get() + duration);
            },
        );
        assert!(matches!(result, Ok(None)));
        assert_eq!(acquire_count.get(), 2);
        assert_eq!(clock.get() - start, instance::POLL_INTERVAL);
        drop(owner.into_inner());
        assert_eq!(
            instance::probe(&mutex, &event).unwrap(),
            InstanceState::Absent
        );
        unsafe { CloseHandle(activate.get().unwrap()).unwrap() };
    }

    #[test]
    fn section1425_core_reacquire_uses_original_deadline() {
        let start = Instant::now();
        let clock = Cell::new(start);
        let acquired = Cell::new(0);
        let result = acquire_or_settle(
            || {
                acquired.set(acquired.get() + 1);
                SingleInstanceGuard {
                    _mutex: HANDLE::default(),
                    is_first: false,
                }
            },
            || {
                let elapsed = clock.get() - start;
                if elapsed == instance::EXIT_TIMEOUT - instance::POLL_INTERVAL {
                    InstanceState::Absent
                } else {
                    InstanceState::Exiting
                }
            },
            || clock.get(),
            |duration| clock.set(clock.get() + duration),
        );
        assert!(matches!(result, Err(message) if message == instance::EXIT_TIMEOUT_MESSAGE));
        assert_eq!(clock.get() - start, instance::EXIT_TIMEOUT);
        assert_eq!(acquired.get(), 2);
    }

    #[test]
    fn section1425_waiter_stop_has_priority_with_or_without_shutdown() {
        let (_, event, shutdown) = section1425_test_names();
        let activate = test_event(&event, true);
        let shutdown = test_event(&shutdown, true);
        let stop = unsafe { CreateEventW(None, true, true, PCWSTR::null()).unwrap() };
        assert_eq!(wait_for_activation(stop, activate, Some(shutdown)), None);
        assert_eq!(wait_for_activation(stop, activate, None), None);
        unsafe { ResetEvent(stop).unwrap() };
        assert_eq!(
            wait_for_activation(stop, activate, Some(shutdown)),
            Some(ActivationSignal::Activate)
        );
        assert_eq!(
            wait_for_activation(stop, activate, Some(shutdown)),
            Some(ActivationSignal::Shutdown)
        );
        unsafe {
            SetEvent(activate).unwrap();
            assert_eq!(
                wait_for_activation(stop, activate, None),
                Some(ActivationSignal::Activate)
            );
            CloseHandle(stop).unwrap();
            CloseHandle(activate).unwrap();
            CloseHandle(shutdown).unwrap();
        }
    }

    #[test]
    fn section1425_request_stop_closes_named_events_before_join_and_returns_immediately() {
        use std::mem::ManuallyDrop;
        use std::sync::mpsc;
        use std::time::Duration;

        let (mutex, event, shutdown_name) = section1425_test_names();
        let owner = SingleInstanceGuard::acquire_mutex(&mutex);
        let activate = test_event(&event, false).0 as isize;
        let shutdown = test_event(&shutdown_name, false).0 as isize;
        let stop = unsafe { CreateEventW(None, true, false, PCWSTR::null()).unwrap() };
        let stop_raw = stop.0 as isize;
        let (closed_tx, closed_rx) = mpsc::channel();
        let (finish_tx, finish_rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            run_activation_waiter(
                HANDLE(stop_raw as *mut _),
                HANDLE(activate as *mut _),
                Some(HANDLE(shutdown as *mut _)),
                |_| panic!("no window action after stop"),
            );
            closed_tx.send(()).unwrap();
            finish_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        });
        // Drop would poke the production pipe. This fixture only owns test events.
        let mut listener = ManuallyDrop::new(ActivationListener {
            browser_listener: None,
            stop_event: stop,
            thread: Some(thread),
            path_thread: None,
        });
        assert_eq!(
            instance::probe(&mutex, &event).unwrap(),
            InstanceState::Running
        );
        listener.request_stop();
        listener.request_stop();
        closed_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!listener.thread.as_ref().unwrap().is_finished());
        assert_eq!(
            instance::probe(&mutex, &event).unwrap(),
            InstanceState::Exiting
        );
        let wide: Vec<u16> = shutdown_name.encode_utf16().chain([0]).collect();
        let error =
            unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wide.as_ptr())) }.unwrap_err();
        assert_eq!(error.code(), ERROR_FILE_NOT_FOUND.to_hresult());
        finish_tx.send(()).unwrap();
        listener.thread.take().unwrap().join().unwrap();
        unsafe { CloseHandle(stop).unwrap() };
        drop(owner);
    }

    #[test]
    fn section1425_on_exit_requests_stop_before_any_cleanup() {
        let body = include_str!("app.rs")
            .split_once("fn on_exit(&mut self) {")
            .unwrap()
            .1;
        let first = body
            .split_once("self.ref_board_service.retire();")
            .unwrap()
            .0;
        assert_eq!(
            first.split_whitespace().collect::<Vec<_>>().join(" "),
            "if let Some(listener) = &self.activation_listener { listener.request_stop(); }"
        );
    }

    #[test]
    fn default_data_dir_keeps_all_legacy_names_exactly() {
        let default = std::path::Path::new(r"C:\Users\tester\AppData\Roaming\mimageviewer");
        let names = ProcessNames::for_data_dir(default, default);
        assert_eq!(names.mutex, MUTEX_NAME);
        assert_eq!(names.activate_event, ACTIVATE_EVENT_NAME);
        assert_eq!(names.open_path_pipe, OPEN_PATH_PIPE_NAME);
        assert_eq!(names.shutdown_event, SHUTDOWN_EVENT_NAME);
    }

    #[test]
    fn browser818_ipc_pipe_namespace_tracks_flavor_and_data_dir_without_changing_legacy_names() {
        let default = std::path::Path::new(r"C:\Users\tester\AppData\Roaming\mimageviewer");
        let base = if cfg!(feature = "portable") {
            mimageviewer_browser_view_ipc::PORTABLE_PIPE_NAME
        } else {
            mimageviewer_browser_view_ipc::PIPE_NAME
        };
        let normal = ProcessNames::for_data_dir(default, default);
        assert_eq!(normal.browser_view_pipe, base);
        let isolated = ProcessNames::for_data_dir(std::path::Path::new(r"C:\isolated"), default);
        let suffix = isolated.mutex.strip_prefix(MUTEX_NAME).unwrap();
        assert_eq!(isolated.browser_view_pipe, format!("{base}{suffix}"));
        assert_ne!(normal.browser_view_pipe, isolated.browser_view_pipe);
        assert_eq!(normal.open_path_pipe, OPEN_PATH_PIPE_NAME);
        assert_eq!(normal.activate_event, ACTIVATE_EVENT_NAME);
    }

    #[test]
    fn isolated_data_dir_changes_all_four_names() {
        let default = std::path::Path::new(r"C:\Users\tester\AppData\Roaming\mimageviewer");
        let isolated = std::path::Path::new(r"C:\work\miv-verification-data");
        let names = ProcessNames::for_data_dir(isolated, default);
        assert_ne!(names.mutex, MUTEX_NAME);
        assert_ne!(names.activate_event, ACTIVATE_EVENT_NAME);
        assert_ne!(names.open_path_pipe, OPEN_PATH_PIPE_NAME);
        assert_ne!(names.shutdown_event, SHUTDOWN_EVENT_NAME);

        let suffix = names.mutex.strip_prefix(MUTEX_NAME).unwrap();
        assert!(suffix.starts_with("_data_"));
        assert_eq!(suffix.len(), "_data_".len() + 16);
        assert_eq!(
            names.activate_event,
            format!("{ACTIVATE_EVENT_NAME}{suffix}")
        );
        assert_eq!(
            names.open_path_pipe,
            format!("{OPEN_PATH_PIPE_NAME}{suffix}")
        );
        assert_eq!(
            names.shutdown_event,
            format!("{SHUTDOWN_EVENT_NAME}{suffix}")
        );
    }

    #[test]
    fn data_dir_names_are_stable_and_distinguish_directories() {
        let default = std::path::Path::new(r"C:\Users\tester\AppData\Roaming\mimageviewer");
        let first_path = std::path::Path::new(r"C:\work\miv-verification-data");
        let second_path = std::path::Path::new(r"C:\work\miv-other-data");
        let first = ProcessNames::for_data_dir(first_path, default);
        assert_eq!(first, ProcessNames::for_data_dir(first_path, default));
        assert_ne!(first, ProcessNames::for_data_dir(second_path, default));
    }

    #[test]
    fn namespace_key_is_stable_when_data_dir_is_created_after_first_resolution() {
        let temp = tempfile::tempdir().unwrap();
        let data_dir = temp.path().join("future-data");
        let before = resolved_data_dir_key(&data_dir);
        std::fs::create_dir(&data_dir).unwrap();
        let after = resolved_data_dir_key(&data_dir);
        assert_eq!(before, after);
    }

    #[test]
    fn open_path_message_round_trips_unicode_path() {
        let path = std::path::PathBuf::from(r"C:\books\日本語\book.cbr");
        let message = encode_open_path_message(&path).expect("encoded");
        assert_eq!(decode_open_path_message(&message), Some(path));
    }

    #[test]
    fn open_path_message_rejects_empty_wake_message() {
        assert_eq!(decode_open_path_message(&0_u32.to_le_bytes()), None);
    }
}
