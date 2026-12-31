//! タスクトレイ常駐サポート (v0.9)。
//!
//! 目的: ウィンドウ [×] ボタンでプロセス終了する代わりにタスクトレイに収め、
//! notify-rs によるファイル監視を継続することで次回起動時の再スキャン負荷を避ける。
//!
//! ## 設計上の要点 (eframe 0.38 + tray-icon 0.20 の制約)
//!
//! hidden HWND へ要求した OS redraw が配送されないため、
//! repaint の期限が来ても `App::update` へ到達しない。vendored scheduler はアプリが既に
//! 要求した hidden repaint を 100 ms 以上の間隔で direct UI pass として消化するが、要求の
//! 無い window に heartbeat は作らない。トレイの open / quit と active media の cadence は
//! scheduler の repaint 有無に依存させず、トレイスレッド自身が Win32 経路で保証する。
//!
//! 解決策: generic pending work は scheduler、tray lifecycle と media clock はトレイスレッドが担う。
//!
//! - **開く (左クリック / メニュー)**: 共通 helper で非表示・最小化から復元して前面化する。
//!   トレイスレッドから直接呼ぶ。ウィンドウが可視になれば winit/eframe は `update` を
//!   再開する。同時に App 側の事後処理 (throttle/pause 解除、ログ、ツールチップ) のために
//!   イベントも送信する。
//! - **一時停止**: 共有 atomic の印をクリックで反転し、`Arc<ActivityGate>` へ即時反映する。
//!   App 側はイベントを受信し、毎回印・設定・窓の状態から pause とツールチップを同期する。
//! - **終了**: `quit_flag` を立てた後、非表示なら DWM cloak + `ShowWindow(SW_SHOWNA)`、
//!   続いて `PostMessageW(hwnd, WM_CLOSE)`。winit が `CloseRequested` を発火 → `maybe_intercept_close`
//!   が `quit_flag=true` を見て interception をスキップ → 通常の close flow で `on_exit` 実行。
//! - **常駐中の再生**: App が既存 media owner から「再生 intent または連続 EOF 遷移中」を
//!   projection している間だけ、トレイスレッドの既存 50ms pump が hidden main HWND へ
//!   `WM_PAINT` を 1 件 post する。これは winit の `RedrawRequested` を明示的に起こすための
//!   Windows bridge であり、共有 pending claim を `App::update` 入口が ack するまで次を post
//!   しない。scheduler の direct pass も同じ main thread で直列に入口を通り claim を ack するため、
//!   同時実行はなく、先に入った pass が次の bounded wake を許可する。projection は EOF resolver と
//!   typed handoff が終わるまで true のままなので、次トラック遷移は scheduler の 100ms 下限では
//!   なく bridge の 50ms cadence で進む。paused / EOF 停止 / still / 可視 window では post しない。
//!
//! ## スレッドモデル
//!
//! - §1.1442: 最初の ON で `mimv-tray` スレッドと Menu を作成し、プロセス終了まで保持
//! - ON/OFF では TrayIcon の隠し HWND だけを作成・破棄。登録失敗時はスレッドを終了
//! - `PeekMessageW` + `DispatchMessageW` で Win32 メッセージをポンプ
//! - `MenuEvent::set_event_handler` / `TrayIconEvent::set_event_handler` でイベント受信
//! - アイコン表示希望・ツールチップ・pause の最新値を 50ms ごとに読み、表示差分だけを適用
//! - `cmd_rx` は試験用の Open/Quit のみ。終了は shutdown flag

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded};

use crate::activity_gate::ActivityGate;
use crate::io_semaphore::GlobalIoSemaphore;
use crate::ref_board::service::RefBoardService;

/// Win32 `WINDOWPLACEMENT` の保存スナップショット。hide 直前にキャプチャし、
/// restore 時に `SetWindowPlacement` に戻す。マルチモニタ DPI 環境で eframe/winit が
/// ウィンドウサイズを丸める問題を回避するため (docs/dpi-multimonitor-issue.md)。
///
/// トレイスレッドと UI スレッド間で共有する必要があるので Send+Sync 前提の [u8; N] 表現。
/// 非 Windows ではフィールドは空で機能しない。
#[derive(Clone, Copy, Debug)]
pub struct SavedWindowPlacement {
    #[cfg(windows)]
    bytes: [u8; std::mem::size_of::<windows::Win32::UI::WindowsAndMessaging::WINDOWPLACEMENT>()],
}

/// A regular hide saves native placement; first tray startup can instead ask
/// the restore owner to maximize using the then-current normal placement.
#[derive(Clone, Copy, Debug)]
pub enum TrayPlacement {
    Saved(SavedWindowPlacement),
    MaximizeOnShow,
    MaximizedOnShow,
}

/// 共有プレースメントスロット。hide 側がセット、show 側が take する。
pub type PlacementSlot = Arc<Mutex<Option<TrayPlacement>>>;

pub fn new_placement_slot() -> PlacementSlot {
    Arc::new(Mutex::new(None))
}

#[cfg(windows)]
pub fn capture_window_placement(hwnd_raw: isize) -> Option<SavedWindowPlacement> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, WINDOWPLACEMENT};
    unsafe {
        let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
        wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(HWND(hwnd_raw as *mut _), &mut wp).is_err() {
            return None;
        }
        // `[u8; N]` に書き写して Send+Sync な値として保持する (WINDOWPLACEMENT 自体は
        // 内部に Point/Rect を持つだけで opaque ハンドル等は含まない)。
        let mut out = [0u8; std::mem::size_of::<WINDOWPLACEMENT>()];
        std::ptr::copy_nonoverlapping(
            (&wp as *const WINDOWPLACEMENT) as *const u8,
            out.as_mut_ptr(),
            std::mem::size_of::<WINDOWPLACEMENT>(),
        );
        Some(SavedWindowPlacement { bytes: out })
    }
}

#[cfg(windows)]
pub(crate) fn restore_window_placement(hwnd_raw: isize, saved: &SavedWindowPlacement) {
    restore_window_placement_with_policy(
        hwnd_raw,
        saved,
        crate::window_activation::MainRestorePolicy::Activate,
    );
}

#[cfg(windows)]
pub(crate) fn restore_window_placement_with_policy(
    hwnd_raw: isize,
    saved: &SavedWindowPlacement,
    policy: crate::window_activation::MainRestorePolicy,
) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{SetWindowPlacement, WINDOWPLACEMENT};
    unsafe {
        // `[u8; N]` は alignment=1 なので `*const WINDOWPLACEMENT` への dereference は UB。
        // `read_unaligned` で安全に読む。
        let mut wp = std::ptr::read_unaligned(saved.bytes.as_ptr() as *const WINDOWPLACEMENT);
        if !policy.requests_focus() {
            // Tray hide retains the window's normal/maximized state. SW_SHOWNA
            // restores visibility at that state without taking foreground.
            wp.showCmd = windows::Win32::UI::WindowsAndMessaging::SW_SHOWNA.0 as u32;
        }
        if let Err(e) = SetWindowPlacement(HWND(hwnd_raw as *mut _), &wp) {
            crate::logger::log(format!("tray: SetWindowPlacement failed: {e:?}"));
        }
    }
}

#[cfg(windows)]
pub(crate) fn show_maximized_from_current_placement(
    hwnd_raw: isize,
) -> Result<(), windows::core::Error> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, SW_SHOWMAXIMIZED, SetWindowPlacement, WINDOWPLACEMENT,
    };
    let hwnd = HWND(hwnd_raw as *mut _);
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    unsafe {
        GetWindowPlacement(hwnd, &mut placement)?;
    }
    placement.showCmd = SW_SHOWMAXIMIZED.0 as u32;
    unsafe { SetWindowPlacement(hwnd, &placement) }
}

/// UI スレッドが受け取るトレイイベント (状態同期用、重要な副作用は既にトレイスレッドで完了済)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// One notification of the terminal registration failure. Availability is
    /// owned by the controller, independently of event delivery.
    RegistrationFailed,
    /// 左クリック or メニュー「開く」。ShowWindow はトレイスレッドが既に実行済み。
    /// App は window_visible フラグ更新 + throttle 解除ログ + ツールチップ更新のみ。
    OpenRequested,
    /// 一時停止トグル (共有 atomic を反転した新状態を同梱)。
    /// `pause_indexer_while_minimized` 設定は App 側で反映し、checkmark はトレイスレッドで同期する。
    /// activity_gate はトレイスレッドが既に反転済みだが、「ウィンドウ表示中は強制 false」等
    /// の統合判断は App 側で行うため、ここでは hint に留める。
    TogglePauseRequested { new_checked: bool },
    /// メニュー「終了」。quit_flag は既に true、WM_CLOSE も post 済み。
    /// App は close 経路でそのまま抜けるだけ。
    QuitRequested,
}

/// 試験用の操作だけを配送する。通常の表示更新は最新値を共有する。
#[cfg(any(test, feature = "test-script"))]
#[derive(Clone, Debug)]
enum TrayCommand {
    /// Drive the tray icon's Open closure from an unattended disposable smoke run.
    #[cfg(feature = "test-script")]
    OpenForSmoke,
    /// Route an approved disposable smoke shutdown through the normal tray Quit action.
    #[cfg(feature = "test-script")]
    QuitForSmoke,
}

#[derive(Clone)]
struct TrayDisplayRequest {
    visible: bool,
    tooltip: String,
}

impl TrayDisplayRequest {
    fn new(visible: bool) -> Self {
        Self {
            visible,
            tooltip: "mImageViewer".into(),
        }
    }
}

/// One pass over the latest desired display. The icon owns its last requested
/// tooltip; absent icons have no applied display state. Native calls are supplied
/// by the tray thread and can be replaced by in-memory operations in tests.
#[cfg(any(windows, test))]
fn sync_tray_icon<T>(
    tray: &mut Option<(T, String)>,
    desired: &TrayDisplayRequest,
    create: impl FnOnce(&str) -> Result<T, ()>,
    set_tooltip: impl FnOnce(&T, &str),
) -> Result<(), ()> {
    if !desired.visible {
        *tray = None;
    } else if let Some((icon, tooltip)) = tray {
        if *tooltip != desired.tooltip {
            set_tooltip(icon, &desired.tooltip);
            tooltip.clone_from(&desired.tooltip);
        }
    } else {
        *tray = Some((create(&desired.tooltip)?, desired.tooltip.clone()));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn sync_tray_checkmark(
    pause_checked: &AtomicBool,
    displayed: bool,
    set_checked: impl FnOnce(bool),
) {
    let desired = pause_checked.load(Ordering::Relaxed);
    if displayed != desired {
        set_checked(desired);
    }
}

#[cfg(windows)]
fn toggle_tray_pause(
    pause_checked: &AtomicBool,
    activity_gate: &ActivityGate,
    event_tx: &Sender<TrayEvent>,
    ctx: &eframe::egui::Context,
) {
    // muda has already toggled the visible checkmark. Only this atomic owns
    // the logical value; the next pass projects it back to the menu.
    let new_checked = !pause_checked.fetch_xor(true, Ordering::Relaxed);
    activity_gate.set_paused(new_checked);
    let _ = event_tx.try_send(TrayEvent::TogglePauseRequested { new_checked });
    ctx.request_repaint();
    crate::logger::log(format!("tray: Pause toggled → new_checked = {new_checked}"));
}

/// タスクトレイ制御ハンドル。App から保持し、Drop でトレイスレッドを join する。
pub struct TrayController {
    event_rx: Receiver<TrayEvent>,
    #[cfg(any(test, feature = "test-script"))]
    cmd_tx: Sender<TrayCommand>,
    display_request: Arc<Mutex<TrayDisplayRequest>>,
    shutdown: Arc<AtomicBool>,
    registration_failed: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// トレイ「終了」が押されたら true。`App::maybe_intercept_close` が読み、
    /// true なら close インターセプトをスキップして通常終了経路に抜ける。
    quit_flag: Arc<AtomicBool>,
    /// 一時停止の印の正本。UI が設定値を store し、クリック時はトレイスレッドが反転する。
    /// CheckMenuItem はトレイスレッドがこの値に表示を合わせる。
    /// App 側は `TogglePauseRequested` イベントの取りこぼし対策としてこれを reconcile
    /// ソースに使う (bounded(16) で drop されても設定が stale にならない)。
    pause_checked: Arc<AtomicBool>,
    /// hidden residency 中に UI-owned media state machine を進める必要があるか。
    /// App の既存 player / EOF transition owner から導出した projection であり、
    /// tray residency 自体や detached window の有無を wake 条件にはしない。
    resident_media_wake_enabled: Arc<AtomicBool>,
    /// true while one posted WM_PAINT wake has not yet entered App::update.
    resident_media_wake_pending: Arc<AtomicBool>,
}

impl TrayController {
    /// トレイスレッドを起動してコントローラを返す。Windows 以外では `None`。
    ///
    /// - `icon_rgba` / `icon_w` / `icon_h`: 埋め込みアイコンの RGBA ピクセル列
    /// - `egui_ctx`: UI スレッドを起こすための Context (request_repaint 用)
    /// - `main_hwnd`: メインウィンドウの HWND (raw isize)。
    ///   `ShowWindow` / `SetForegroundWindow` / `PostMessageW(WM_CLOSE)` で直接操作する。
    /// - `activity_gate`: 一時停止トグルを即座に適用するため共有
    /// - `io_sem`: 任意。トレイ常駐中の I/O throttle 制御用
    /// - `ref_board_service`: App の更新を待たずに付箋ボードへ操作を送る clone
    #[cfg(windows)]
    pub(crate) fn start(
        icon_rgba: Vec<u8>,
        icon_w: u32,
        icon_h: u32,
        egui_ctx: eframe::egui::Context,
        main_hwnd: isize,
        activity_gate: Arc<ActivityGate>,
        io_sem: Option<Arc<GlobalIoSemaphore>>,
        placement_slot: PlacementSlot,
        ref_board_service: RefBoardService,
    ) -> Option<Self> {
        let (event_tx, event_rx) = bounded::<TrayEvent>(16);
        #[cfg(any(test, feature = "test-script"))]
        let (cmd_tx, cmd_rx) = bounded::<TrayCommand>(16);
        #[cfg(all(test, not(feature = "test-script")))]
        drop(cmd_rx);
        // App が設定値と tooltip を置いてから表示を要求する。
        let display_request = Arc::new(Mutex::new(TrayDisplayRequest::new(false)));
        let display_request_th = Arc::clone(&display_request);
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_th = Arc::clone(&shutdown);
        let registration_failed = Arc::new(AtomicBool::new(false));
        let registration_failed_th = Arc::clone(&registration_failed);
        let quit_flag = Arc::new(AtomicBool::new(false));
        let quit_flag_th = Arc::clone(&quit_flag);
        let pause_checked = Arc::new(AtomicBool::new(false));
        let pause_checked_th = Arc::clone(&pause_checked);
        let resident_media_wake_enabled = Arc::new(AtomicBool::new(false));
        let resident_media_wake_enabled_th = Arc::clone(&resident_media_wake_enabled);
        let resident_media_wake_pending = Arc::new(AtomicBool::new(false));
        let resident_media_wake_pending_th = Arc::clone(&resident_media_wake_pending);

        let spawn_failure_repaint_ctx = egui_ctx.clone();
        let failure_event_tx = event_tx.clone();
        let spawn_failure_event_tx = event_tx.clone();
        let thread = std::thread::Builder::new()
            .name("mimv-tray".into())
            .spawn(move || {
                let failure_repaint_ctx = egui_ctx.clone();
                if run_tray_thread(
                    icon_rgba,
                    icon_w,
                    icon_h,
                    event_tx,
                    #[cfg(feature = "test-script")]
                    cmd_rx,
                    display_request_th,
                    shutdown_th,
                    egui_ctx,
                    main_hwnd,
                    activity_gate,
                    io_sem,
                    quit_flag_th,
                    placement_slot,
                    pause_checked_th,
                    resident_media_wake_enabled_th,
                    resident_media_wake_pending_th,
                    ref_board_service,
                )
                .is_err()
                {
                    // The receiver has already been dropped by the failed worker.
                    publish_registration_failure(
                        &registration_failed_th,
                        &failure_event_tx,
                        &failure_repaint_ctx,
                    );
                }
            });
        let thread = match thread {
            Ok(thread) => Some(thread),
            Err(error) => {
                crate::logger::log(format!("tray: controller thread spawn failed: {error}"));
                publish_registration_failure(
                    &registration_failed,
                    &spawn_failure_event_tx,
                    &spawn_failure_repaint_ctx,
                );
                None
            }
        };

        Some(Self {
            event_rx,
            #[cfg(any(test, feature = "test-script"))]
            cmd_tx,
            display_request,
            shutdown,
            registration_failed,
            thread,
            quit_flag,
            pause_checked,
            resident_media_wake_enabled,
            resident_media_wake_pending,
        })
    }

    #[cfg(not(windows))]
    pub(crate) fn start(
        _: Vec<u8>,
        _: u32,
        _: u32,
        _: eframe::egui::Context,
        _: isize,
        _: Arc<ActivityGate>,
        _: Option<Arc<GlobalIoSemaphore>>,
        _: PlacementSlot,
        _: RefBoardService,
    ) -> Option<Self> {
        None
    }

    /// Registration may still be in progress; a failed worker is terminal.
    pub fn is_available(&self) -> bool {
        !self.registration_failed.load(Ordering::Acquire)
    }

    pub(crate) fn wants_icon(&self) -> bool {
        self.display_request.lock().unwrap().visible
    }

    pub(crate) fn set_icon_wanted(&self, visible: bool) {
        self.display_request.lock().unwrap().visible = visible;
    }

    /// 一時停止の印の正本を読む。
    /// `TogglePauseRequested` イベントが bounded channel overflow でドロップされても、
    /// App はこれを見て `settings.pause_indexer_while_minimized` に反映できる。
    pub fn pause_checked_snapshot(&self) -> bool {
        self.pause_checked.load(Ordering::Relaxed)
    }

    /// ノンブロッキングでイベントを受信。無ければ None。毎フレーム呼ぶ想定。
    pub fn try_recv(&self) -> Option<TrayEvent> {
        self.event_rx.try_recv().ok()
    }

    /// 「一時停止」メニュー項目のチェック状態を更新。
    /// App 側から設定ページなど経由で paused が変化したときの同期用。
    ///
    /// 共有 atomic を即時更新する。トレイスレッドは表示だけを後で合わせる。
    pub fn set_paused_check(&self, paused: bool) {
        self.pause_checked.store(paused, Ordering::Relaxed);
    }

    /// ツールチップを更新。「mImageViewer — インデックス一時停止中」等の表示に使う。
    pub fn set_tooltip(&self, text: &str) {
        let mut request = self.display_request.lock().unwrap();
        if request.tooltip != text {
            text.clone_into(&mut request.tooltip);
        }
    }

    #[cfg(feature = "test-script")]
    pub(crate) fn open_for_smoke(&self) -> Result<(), String> {
        self.cmd_tx
            .try_send(TrayCommand::OpenForSmoke)
            .map_err(|error| format!("tray Open smoke command could not be queued: {error}"))
    }

    /// トレイ「終了」メニューが押されたか。`App::maybe_intercept_close` が判定用に読む。
    pub fn is_quit_requested(&self) -> bool {
        self.quit_flag.load(Ordering::SeqCst)
    }

    /// Queue the same action as the tray's Quit menu without changing UI lifecycle ownership.
    #[cfg(feature = "test-script")]
    pub(crate) fn quit_for_smoke(&self) -> Result<(), String> {
        self.cmd_tx
            .try_send(TrayCommand::QuitForSmoke)
            .map_err(|error| format!("tray smoke quit command unavailable: {error}"))
    }

    /// UI-owned media state machine needs explicit hidden-window ticks only while playback or
    /// its continuous-EOF handoff is active. This is a latest-value projection; the tray thread
    /// samples it from its existing 50ms pump without adding another timer or worker.
    pub(crate) fn set_resident_media_wake_enabled(&self, enabled: bool) -> bool {
        let changed = self
            .resident_media_wake_enabled
            .swap(enabled, Ordering::AcqRel)
            != enabled;
        if !enabled {
            self.resident_media_wake_pending
                .store(false, Ordering::Release);
        }
        changed
    }

    /// App::update entry is the consumption boundary for one posted hidden-window wake.
    pub(crate) fn acknowledge_resident_media_wake(&self) -> bool {
        self.resident_media_wake_pending
            .swap(false, Ordering::AcqRel)
    }
}

#[cfg(windows)]
fn publish_registration_failure(
    registration_failed: &AtomicBool,
    event_tx: &Sender<TrayEvent>,
    ctx: &eframe::egui::Context,
) {
    registration_failed.store(true, Ordering::Release);
    let _ = event_tx.try_send(TrayEvent::RegistrationFailed);
    ctx.request_repaint_of(eframe::egui::ViewportId::ROOT);
}

fn resident_media_wake_transition(
    main_window_visible: bool,
    resident_media_wake_enabled: bool,
    wake_pending: bool,
) -> (bool, bool) {
    if main_window_visible || !resident_media_wake_enabled {
        (false, false)
    } else if wake_pending {
        (false, true)
    } else {
        (true, true)
    }
}

#[cfg(test)]
impl TrayController {
    /// テスト専用: 実トレイスレッドを起動せずに、共有値 + channel だけ持つ ON の
    /// コントローラを組み立てる。
    /// 返り値の `Sender<TrayEvent>` は test 側で `_event_tx` として束縛しておくこと
    /// (drop すると `event_rx` 側が disconnected になるが、テスト本体はチャネル受信を
    /// しないので影響は無い。leak 回避目的で明示的に持つ)。
    fn new_for_test() -> (Self, Receiver<TrayCommand>, Sender<TrayEvent>) {
        let (event_tx, event_rx) = bounded::<TrayEvent>(16);
        let (cmd_tx, cmd_rx) = bounded::<TrayCommand>(16);
        let ctrl = Self {
            event_rx,
            cmd_tx,
            display_request: Arc::new(Mutex::new(TrayDisplayRequest::new(true))),
            shutdown: Arc::new(AtomicBool::new(false)),
            registration_failed: Arc::new(AtomicBool::new(false)),
            thread: None,
            quit_flag: Arc::new(AtomicBool::new(false)),
            pause_checked: Arc::new(AtomicBool::new(false)),
            resident_media_wake_enabled: Arc::new(AtomicBool::new(false)),
            resident_media_wake_pending: Arc::new(AtomicBool::new(false)),
        };
        (ctrl, cmd_rx, event_tx)
    }

    pub(crate) fn controller_for_test() -> Self {
        let (controller, _commands, _events) = Self::new_for_test();
        controller
    }

    pub(crate) fn fail_registration_for_test(&self) {
        self.registration_failed.store(true, Ordering::Release);
    }

    pub(crate) fn quitting_controller_for_test() -> Self {
        let controller = Self::controller_for_test();
        controller.quit_flag.store(true, Ordering::SeqCst);
        controller
    }

    pub(crate) fn controller_with_events_for_test() -> (Self, Sender<TrayEvent>) {
        let (controller, _commands, events) = Self::new_for_test();
        (controller, events)
    }

    pub(crate) fn tooltip_for_test(&self) -> String {
        self.display_request.lock().unwrap().tooltip.clone()
    }
}

/// 起動時に固定したアイコンを返す。トレイの OFF/ON でも現在の設定は読み直さない。
pub fn load_embedded_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    Some(crate::app_icon::process_tray_rgba())
}

impl Drop for TrayController {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(th) = self.thread.take() {
            th.thread().unpark();
            let _ = th.join();
        }
    }
}

// ---------------------------------------------------------------------------
// Windows 実装
// ---------------------------------------------------------------------------

/// The tray's board actions are independent of the hidden main window's update loop.
/// Keep the production event handler callable without creating a native menu in tests.
#[cfg(windows)]
fn ref_board_menu_event_handler(
    service: RefBoardService,
    toggle_display_id: tray_icon::menu::MenuId,
    movable_id: tray_icon::menu::MenuId,
    bring_id: tray_icon::menu::MenuId,
) -> impl Fn(&tray_icon::menu::MenuEvent) -> bool + Send + Sync + 'static {
    move |event| {
        let command = if event.id == toggle_display_id {
            crate::ref_board::service::ServiceCommand::ToggleDisplay
        } else if event.id == movable_id {
            crate::ref_board::service::ServiceCommand::SetMode(
                crate::ref_board::model::OperationMode::Movable,
            )
        } else if event.id == bring_id {
            crate::ref_board::service::ServiceCommand::BringToFront
        } else {
            return false;
        };
        if !service.send_from(command, crate::ref_board::notices::NoticeSource::Board) {
            crate::logger::log("tray: ref board command was not accepted");
        }
        true
    }
}

#[cfg(windows)]
fn sync_ref_board_bring_menu(
    menu: &tray_icon::menu::Menu,
    item: &tray_icon::menu::MenuItem,
    snapshot: &crate::ref_board::service::RefBoardSnapshot,
) -> tray_icon::menu::Result<()> {
    let present = menu.items().iter().any(|entry| entry.id() == item.id());
    match (snapshot.can_bring_to_front(), present) {
        (true, false) => menu.insert(item, 4),
        (false, true) => menu.remove(item),
        _ => Ok(()),
    }
}

#[cfg(windows)]
fn request_tray_quit(
    hwnd_raw: isize,
    quit_flag: &AtomicBool,
    ref_board_service: &RefBoardService,
    event_tx: &Sender<TrayEvent>,
    ctx: &eframe::egui::Context,
) {
    ref_board_service.cancel_open_main_request();
    quit_flag.store(true, Ordering::SeqCst);
    crate::window_activation::post_main_window_close(hwnd_raw, "tray::quit");
    let _ = event_tx.try_send(TrayEvent::QuitRequested);
    ctx.request_repaint();
    crate::logger::log("tray: Quit → WM_CLOSE (hidden: DWM cloak + SW_SHOWNA first)");
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn run_tray_thread(
    icon_rgba: Vec<u8>,
    icon_w: u32,
    icon_h: u32,
    event_tx: Sender<TrayEvent>,
    #[cfg(feature = "test-script")] cmd_rx: Receiver<TrayCommand>,
    display_request: Arc<Mutex<TrayDisplayRequest>>,
    shutdown: Arc<AtomicBool>,
    egui_ctx: eframe::egui::Context,
    main_hwnd: isize,
    activity_gate: Arc<ActivityGate>,
    io_sem: Option<Arc<GlobalIoSemaphore>>,
    quit_flag: Arc<AtomicBool>,
    placement_slot: PlacementSlot,
    pause_checked: Arc<AtomicBool>,
    resident_media_wake_enabled: Arc<AtomicBool>,
    resident_media_wake_pending: Arc<AtomicBool>,
    ref_board_service: RefBoardService,
) -> Result<(), ()> {
    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, PostMessageW,
        TranslateMessage, WM_PAINT,
    };

    // HWND (`*mut c_void`) は Send/Sync ではないので、クロージャでキャプチャするときは
    // isize のままキャプチャして各呼び出し点で HWND を再構成する。
    fn make_hwnd(raw: isize) -> HWND {
        HWND(raw as *mut _)
    }

    let icon = match Icon::from_rgba(icon_rgba, icon_w, icon_h) {
        Ok(i) => i,
        Err(e) => {
            crate::logger::log(format!("tray: icon load failed: {e}"));
            return Err(());
        }
    };

    // ボード一覧は持たず、表示と操作モードだけを service に直接送る。
    let menu = Menu::new();
    let item_open = MenuItem::new("開く", true, None);
    let item_pause = CheckMenuItem::new("常駐時のスキャンを一時停止", true, false, None);
    let item_ref_board_toggle = MenuItem::new("付箋ボードを表示 / 隠す", true, None);
    let item_ref_board_movable = MenuItem::new("付箋ボードを動かせるようにする", true, None);
    let mut item_ref_board_bring = Some(MenuItem::new("付箋を手前に出す (&F)", true, None));
    let item_sep = PredefinedMenuItem::separator();
    let item_quit = MenuItem::new("終了", true, None);
    for (r, name) in [
        (menu.append(&item_open), "open"),
        (menu.append(&item_pause), "pause"),
        (menu.append(&item_ref_board_toggle), "ref_board_toggle"),
        (menu.append(&item_ref_board_movable), "ref_board_movable"),
        (menu.append(&item_sep), "sep"),
        (menu.append(&item_quit), "quit"),
    ] {
        if let Err(e) = r {
            crate::logger::log(format!("tray: menu.append({name}) failed: {e}"));
        }
    }

    let open_id: MenuId = item_open.id().clone();
    let pause_id: MenuId = item_pause.id().clone();
    let quit_id: MenuId = item_quit.id().clone();
    let handle_ref_board_event = ref_board_menu_event_handler(
        ref_board_service.clone(),
        item_ref_board_toggle.id().clone(),
        item_ref_board_movable.id().clone(),
        item_ref_board_bring.as_ref().unwrap().id().clone(),
    );

    // CheckMenuItem (Rc<...> を含み !Send) は MenuEvent 用の 'static + Send closure に
    // 持ち込めないので、一時停止の印は Send+Sync な AtomicBool (TrayController から
    // 共有) に置く。App 側はこれを snapshot して設定値と reconcile できる
    // (bounded channel overflow で TogglePauseRequested が drop された場合の保険)。

    // --- Win32 アクションをクロージャ化してイベントハンドラから呼ぶ ---
    // HWND は Send/Sync ではないので、`main_hwnd: isize` をキャプチャして呼び出し時に
    // `make_hwnd` で再構成する。Arc<...> は Send+Sync なのでそのままキャプチャして良い。
    //
    let hwnd_raw = main_hwnd;
    let do_show_window = {
        let ctx = egui_ctx.clone();
        let activity_gate = Arc::clone(&activity_gate);
        let io_sem = io_sem.clone();
        let event_tx = event_tx.clone();
        let placement_slot = Arc::clone(&placement_slot);
        move || {
            let activation = crate::window_activation::activate_main_window(
                hwnd_raw,
                &placement_slot,
                &ctx,
                "tray::open",
            );
            if let Some(sem) = &io_sem {
                sem.set_throttled(false);
            }
            activity_gate.set_paused(false);
            // try_send: チャネルが埋まっていても(トレイ常駐中に update が drain できない等)
            // ドロップしてよい。状態変更はクロージャ内で既に適用済み。
            let _ = event_tx.try_send(TrayEvent::OpenRequested);
            ctx.request_repaint();
            crate::logger::log(format!("tray: Open → activation={activation:?}"));
        }
    };

    // One action for the released Quit menu and the test-script command. Hidden
    // windows still use the existing DWM cloak / WM_CLOSE / on_exit path.
    let do_quit = {
        let quit_flag = Arc::clone(&quit_flag);
        let ref_board_service = ref_board_service.clone();
        let event_tx = event_tx.clone();
        let ctx = egui_ctx.clone();
        move || {
            request_tray_quit(hwnd_raw, &quit_flag, &ref_board_service, &event_tx, &ctx);
        }
    };

    // メニューイベントを `set_event_handler` で受信 (receiver の race を回避)。
    {
        let event_tx = event_tx.clone();
        let ctx = egui_ctx.clone();
        let activity_gate = Arc::clone(&activity_gate);
        let do_show_window = do_show_window.clone();
        let do_quit = do_quit.clone();
        let open_id = open_id.clone();
        let pause_id = pause_id.clone();
        let quit_id = quit_id.clone();
        let pause_checked = Arc::clone(&pause_checked);
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            crate::logger::log(format!("tray: MenuEvent id={:?}", ev.id));
            if handle_ref_board_event(&ev) {
                return;
            }
            if ev.id == open_id {
                do_show_window();
            } else if ev.id == pause_id {
                toggle_tray_pause(&pause_checked, &activity_gate, &event_tx, &ctx);
            } else if ev.id == quit_id {
                do_quit();
            }
        }));
    }

    // 左クリック (Up) でのみウィンドウ復帰 (ダブルクリックも同義)
    {
        let do_show_window = do_show_window.clone();
        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            let should_open = matches!(
                &ev,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            );
            if should_open {
                crate::logger::log("tray: TrayIconEvent Left-click → ShowWindow");
                do_show_window();
            }
        }));
    }

    let mut tray = None;

    crate::logger::log(format!(
        "tray: controller thread started (hwnd={main_hwnd:#x})"
    ));

    let mut iter: u64 = 0;
    let mut resident_media_wake_post_failed = false;
    while !shutdown.load(Ordering::Relaxed) {
        iter = iter.wrapping_add(1);

        // Share the existing tray-thread cadence; do not depend on App updates.
        // The menu owns its inserted item; no second visibility flag is cached.
        if let Some(item) = &item_ref_board_bring {
            if let Err(error) =
                sync_ref_board_bring_menu(&menu, item, &ref_board_service.snapshot())
            {
                crate::logger::log(format!("tray: bring menu update failed: {error}"));
                // A rare native menu failure is logged once, never retried.
                item_ref_board_bring = None;
            }
        }

        // Win32 メッセージポンプ (メニュー表示・クリック処理のために必須)。
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // 最新値をコピーするだけ。Win32 / tray-icon / muda 呼び出し中には lock を持たない。
        let desired = display_request.lock().unwrap().clone();
        sync_tray_checkmark(&pause_checked, item_pause.is_checked(), |checked| {
            item_pause.set_checked(checked);
        });
        sync_tray_icon(
            &mut tray,
            &desired,
            |tooltip| {
                // 同じ Menu を新しい隠し HWND に取り付ける (build が subclass を登録する)。
                // 左クリックでメニューは出さず直接復帰する。
                TrayIconBuilder::new()
                    .with_menu(Box::new(menu.clone()))
                    .with_menu_on_left_click(false)
                    .with_tooltip(tooltip)
                    .with_icon(icon.clone())
                    .build()
                    .map_err(|error| {
                        crate::logger::log(format!("tray: build failed: {error}"));
                    })
            },
            |tray, tooltip| {
                if let Err(error) = tray.set_tooltip(Some(tooltip)) {
                    crate::logger::log(format!("tray: set_tooltip failed: {error}"));
                }
            },
        )?;

        // 試験用コマンドだけを処理する。
        #[cfg(feature = "test-script")]
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                TrayCommand::OpenForSmoke => do_show_window(),
                TrayCommand::QuitForSmoke => do_quit(),
            }
        }

        // winit turns WM_PAINT into RedrawRequested. The vendored scheduler can also consume an
        // app-requested hidden repaint by calling run_ui_and_paint directly, but its 100 ms floor
        // is not the media clock. Active resident playback uses this explicit 50 ms bridge through
        // EOF resolution/handoff. Both entries run serially on the winit main thread and clear the
        // same pending claim at App::update entry; at most one bridge wake remains in flight.
        // Checking IsWindowVisible here also closes the hide/show race without another App flag.
        let main_window_visible = unsafe { IsWindowVisible(make_hwnd(main_hwnd)).as_bool() };
        let pending = resident_media_wake_pending.load(Ordering::Acquire);
        let (should_post, next_pending) = resident_media_wake_transition(
            main_window_visible,
            resident_media_wake_enabled.load(Ordering::Acquire),
            pending,
        );
        if !next_pending {
            resident_media_wake_pending.store(false, Ordering::Release);
        } else if should_post
            && resident_media_wake_pending
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            let result =
                unsafe { PostMessageW(Some(make_hwnd(main_hwnd)), WM_PAINT, WPARAM(0), LPARAM(0)) };
            if let Err(error) = result {
                resident_media_wake_pending.store(false, Ordering::Release);
                if !resident_media_wake_post_failed {
                    crate::logger::log(format!("tray: resident WM_PAINT post failed: {error:?}"));
                    resident_media_wake_post_failed = true;
                }
            } else {
                resident_media_wake_post_failed = false;
            }
        }

        // 30 秒に 1 回「生きている」ログ (iter * 50ms = 600 で 30 秒)
        if tray.is_some() && iter.is_multiple_of(600) {
            crate::logger::log(format!("tray: thread alive (iter={iter})"));
        }

        // Drop の unpark で起きるので、終了時に周期の残りを待たせない。
        std::thread::park_timeout(Duration::from_millis(50));
    }

    drop(tray);
    crate::logger::log("tray: controller thread exiting (shutdown flag)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_start_1417_failed_controller_accepts_latest_values() {
        let controller = TrayController::controller_for_test();
        controller.fail_registration_for_test();
        assert!(!controller.is_available());
        // controller_for_test has dropped the receiver. More than the old
        // bounded channel capacity must still return immediately.
        for _ in 0..32 {
            controller.set_paused_check(true);
            controller.set_tooltip("test");
        }
        assert!(controller.pause_checked_snapshot());
        assert_eq!(controller.tooltip_for_test(), "test");
        drop(controller);
    }

    #[cfg(windows)]
    #[test]
    fn tray_start_1417_registration_failure_publishes_terminal_and_notice() {
        let (controller, commands, events) = TrayController::new_for_test();
        drop(commands);
        publish_registration_failure(
            &controller.registration_failed,
            &events,
            &eframe::egui::Context::default(),
        );
        assert!(!controller.is_available());
        assert_eq!(controller.try_recv(), Some(TrayEvent::RegistrationFailed));
        assert!(controller.try_recv().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn quit_maximized_1439_tray_quit_posts_close_and_event() {
        use crate::window_activation::quit_test_window::QuitWindow;
        use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_MAXIMIZE};

        let window = QuitWindow::new();
        let normal = window.normal_rect();
        window.show(SW_MAXIMIZE);
        window.show(SW_HIDE);
        window.clear_messages();
        let quit_flag = AtomicBool::new(false);
        let (event_tx, event_rx) = bounded(1);
        let service = RefBoardService::inert();
        let ctx = eframe::egui::Context::default();
        request_tray_quit(window.raw(), &quit_flag, &service, &event_tx, &ctx);
        assert!(quit_flag.load(Ordering::SeqCst));
        assert!(matches!(event_rx.try_recv(), Ok(TrayEvent::QuitRequested)));
        window.assert_maximized_and_cloaked(normal);
    }

    #[cfg(windows)]
    #[test]
    fn ref_board_tray_menu_handler_sends_directly_to_service() {
        use crate::ref_board::{model::OperationMode, service::ServiceCommand};
        use tray_icon::menu::{MenuEvent, MenuId};

        let service = RefBoardService::inert();
        let toggle_display_id = MenuId::new("ref_board_toggle");
        let movable_id = MenuId::new("ref_board_movable");
        let bring_id = MenuId::new("ref_board_bring");
        let handler = ref_board_menu_event_handler(
            service.clone(),
            toggle_display_id.clone(),
            movable_id.clone(),
            bring_id.clone(),
        );

        // No App update, native menu, or window is needed to deliver either action.
        assert!(handler(&MenuEvent {
            id: toggle_display_id,
        }));
        assert!(handler(&MenuEvent { id: movable_id }));
        assert!(handler(&MenuEvent { id: bring_id }));
        let commands = service.take_commands_for_test();
        assert!(matches!(
            commands.as_slice(),
            [
                ServiceCommand::ToggleDisplay,
                ServiceCommand::SetMode(OperationMode::Movable),
                ServiceCommand::BringToFront
            ]
        ));
        assert!(!service.started_for_test());

        assert!(!handler(&MenuEvent {
            id: MenuId::new("open"),
        }));
        assert!(service.take_commands_for_test().is_empty());

        // A stale tray clone cannot keep accepting after process shutdown begins.
        service.retire();
        assert!(handler(&MenuEvent {
            id: MenuId::new("ref_board_toggle"),
        }));
        assert!(service.take_commands_for_test().is_empty());
    }

    /// `set_paused_check` は atomic を即時更新し、コマンドの待ちを作らない。
    #[test]
    fn tray_once_1442_set_paused_check_updates_atomic_synchronously() {
        let (ctrl, cmd_rx, _event_tx) = TrayController::new_for_test();
        assert!(!ctrl.pause_checked_snapshot(), "初期は false");

        ctrl.set_paused_check(true);
        // 同スレッドからの load: store が return より前に実行されているはず。
        assert!(
            ctrl.pause_checked_snapshot(),
            "set_paused_check return 直後に atomic は新しい値を反映していること"
        );
        assert!(cmd_rx.is_empty());

        // 反転も同様
        ctrl.set_paused_check(false);
        assert!(!ctrl.pause_checked_snapshot());
        assert!(cmd_rx.is_empty());
    }

    #[test]
    fn tray_once_1442_checkmark_is_only_a_projection_of_atomic() {
        let (controller, _commands, _events) = TrayController::new_for_test();
        controller.set_paused_check(true);
        sync_tray_checkmark(&controller.pause_checked, false, |checked| {
            assert!(checked);
            // UI can publish the next setting while the tray applies its
            // sampled display value. The display must never store it back.
            controller.set_paused_check(false);
        });
        assert!(!controller.pause_checked_snapshot());
        sync_tray_checkmark(&controller.pause_checked, true, |checked| assert!(!checked));
        sync_tray_checkmark(&controller.pause_checked, false, |_| {
            panic!("already in sync")
        });
    }

    #[test]
    fn resident_media_wake_is_bounded_to_hidden_active_playback() {
        assert_eq!(
            resident_media_wake_transition(false, true, false),
            (true, true)
        );
        assert_eq!(
            resident_media_wake_transition(false, true, true),
            (false, true)
        );
        assert_eq!(
            resident_media_wake_transition(false, false, true),
            (false, false)
        );
        assert_eq!(
            resident_media_wake_transition(true, true, true),
            (false, false)
        );
    }

    #[test]
    fn resident_media_wake_ack_allows_the_next_post() {
        let (ctrl, _cmd_rx, _event_tx) = TrayController::new_for_test();
        ctrl.resident_media_wake_pending
            .store(true, Ordering::Release);
        assert!(ctrl.acknowledge_resident_media_wake());
        let pending = ctrl.resident_media_wake_pending.load(Ordering::Acquire);
        assert_eq!(
            resident_media_wake_transition(false, true, pending),
            (true, true)
        );
        ctrl.resident_media_wake_pending
            .store(true, Ordering::Release);
        ctrl.set_resident_media_wake_enabled(false);
        assert!(!ctrl.resident_media_wake_pending.load(Ordering::Acquire));
    }

    /// 同じ値で 2 回叩いても冪等で、コマンドは発生しない。
    #[test]
    fn set_paused_check_is_idempotent_for_same_value() {
        let (ctrl, cmd_rx, _event_tx) = TrayController::new_for_test();
        ctrl.set_paused_check(true);
        ctrl.set_paused_check(true);
        assert!(ctrl.pause_checked_snapshot());
        assert!(cmd_rx.is_empty());
    }

    #[test]
    fn tray_once_1442_controller_survives_off_on_without_a_consumer() {
        let mut app = crate::app::setup_app_for_test();
        let (controller, commands, _events) = TrayController::new_for_test();
        let original = Arc::clone(&controller.display_request);
        app.tray_controller = Some(controller);
        app.settings.minimize_to_tray_on_close = true;
        app.window_visible = true;
        let ctx = eframe::egui::Context::default();
        for turn in 0..64 {
            let enabled = turn % 2 != 0;
            app.settings.minimize_to_tray_on_close = enabled;
            app.settings.pause_indexer_while_minimized = enabled;
            app.sync_tray_with_settings(&ctx);
            let controller = app.tray_controller.as_ref().unwrap();
            assert!(Arc::ptr_eq(&original, &controller.display_request));
            assert_eq!(controller.wants_icon(), enabled);
            assert_eq!(app.tray_residency_available(), enabled);
            if enabled {
                assert!(controller.pause_checked_snapshot());
            }
            assert!(commands.is_empty());
            assert!(controller.cmd_tx.is_empty());
            // A second sync without a change must do nothing, even if the
            // atomic changed in the meantime (the next event poll owns it).
            controller.set_paused_check(false);
            app.sync_tray_with_settings(&ctx);
            assert!(
                !app.tray_controller
                    .as_ref()
                    .unwrap()
                    .pause_checked_snapshot()
            );
            assert!(commands.is_empty());
        }
        // The live receiver has never consumed a command, including on Drop.
        drop(app);
        assert!(commands.is_empty());
    }

    #[test]
    fn tray_once_1442_display_pass_applies_only_latest_differences() {
        let (controller, commands, _events) = TrayController::new_for_test();
        let mut shown = None;
        let snapshot = || controller.display_request.lock().unwrap().clone();
        let never_create = |_: &str| -> Result<u32, ()> { panic!("unexpected creation") };
        let never_update = |_: &u32, _: &str| panic!("unexpected tooltip update");
        controller.set_icon_wanted(false);
        sync_tray_icon(&mut shown, &snapshot(), never_create, never_update).unwrap();
        assert!(shown.is_none());

        // More than the old queue capacity without draining: only the final
        // tooltip survives. Check after each write so a queued regression fails
        // immediately, before reaching a blocking send on a full queue.
        for n in 0..64 {
            controller.set_tooltip(&format!("tooltip {n}"));
            assert!(commands.is_empty());
        }
        controller.set_icon_wanted(true);
        sync_tray_icon(
            &mut shown,
            &snapshot(),
            |text| {
                assert_eq!(text, "tooltip 63");
                Ok(1)
            },
            never_update,
        )
        .unwrap();
        sync_tray_icon(&mut shown, &snapshot(), never_create, never_update).unwrap();
        controller.set_tooltip("new");
        sync_tray_icon(&mut shown, &snapshot(), never_create, |icon, text| {
            assert_eq!((*icon, text), (1, "new"));
        })
        .unwrap();
        controller.set_icon_wanted(false);
        sync_tray_icon(&mut shown, &snapshot(), never_create, never_update).unwrap();
        assert!(shown.is_none());
        controller.set_icon_wanted(true);
        sync_tray_icon(
            &mut shown,
            &snapshot(),
            |text| {
                assert_eq!(text, "new");
                Ok(2)
            },
            never_update,
        )
        .unwrap();
        assert_eq!(shown, Some((2, "new".to_string())));
        controller.set_icon_wanted(false);
        sync_tray_icon(&mut shown, &snapshot(), never_create, never_update).unwrap();
        controller.set_icon_wanted(true);
        assert_eq!(
            sync_tray_icon(&mut shown, &snapshot(), |_| Err(()), never_update),
            Err(())
        );
        assert!(shown.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn tray_once_1442_same_menu_routes_commands_after_window_reattachment() {
        use crate::ref_board::{
            board_state::{RuntimeDisplayState, ShownPhase},
            model::{Workspace, WorkspaceId},
            service::{Availability, RefBoardSnapshot, ServiceCommand},
        };
        use tray_icon::menu::{CheckMenuItem, ContextMenu, IsMenuItem, Menu, MenuEvent, MenuItem};
        use windows::Win32::Foundation::{HWND, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SendMessageW, WINDOW_EX_STYLE, WM_COMMAND, WS_POPUP,
        };
        use windows::core::w;

        struct HiddenWindow(HWND);
        impl HiddenWindow {
            fn new() -> Self {
                Self(unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        w!("STATIC"),
                        w!(""),
                        WS_POPUP,
                        0,
                        0,
                        0,
                        0,
                        None,
                        None,
                        None,
                        None,
                    )
                    .unwrap()
                })
            }
            fn command(&self, item: &dyn IsMenuItem) {
                let id: u16 = item.id().0.parse().unwrap();
                unsafe { SendMessageW(self.0, WM_COMMAND, Some(WPARAM(id as usize)), None) };
            }
        }
        impl Drop for HiddenWindow {
            fn drop(&mut self) {
                let _ = unsafe { DestroyWindow(self.0) };
            }
        }
        // Model the native builder/drop boundary without registering a shell
        // icon. tray-icon attaches and detaches this same muda subclass.
        struct AttachedMenu<'a> {
            menu: Menu,
            window: &'a HiddenWindow,
        }
        impl<'a> AttachedMenu<'a> {
            fn new(menu: &Menu, window: &'a HiddenWindow) -> Self {
                let menu = menu.clone();
                unsafe { menu.attach_menu_subclass_for_hwnd(window.0.0 as isize) };
                Self { menu, window }
            }
        }
        impl Drop for AttachedMenu<'_> {
            fn drop(&mut self) {
                unsafe {
                    self.menu
                        .detach_menu_subclass_from_hwnd(self.window.0.0 as isize)
                };
            }
        }

        let menu = Menu::new();
        let open = MenuItem::new("open", true, None);
        let pause = CheckMenuItem::new("pause", true, false, None);
        let toggle = MenuItem::new("toggle", true, None);
        let movable = MenuItem::new("movable", true, None);
        let bring = MenuItem::new("bring", true, None);
        for item in [&open as &dyn IsMenuItem, &pause, &toggle, &movable] {
            menu.append(item).unwrap();
        }
        let board = WorkspaceId(1);
        let available = RefBoardSnapshot {
            display: Some(RuntimeDisplayState::Shown {
                workspace: board,
                phase: ShownPhase::Ready,
            }),
            availability: Availability::Available,
            workspaces: vec![Workspace {
                id: board,
                name: "test".into(),
                sort_order: 0,
                topmost: false,
            }],
            shown_item_count: 1,
            ..Default::default()
        };
        sync_ref_board_bring_menu(&menu, &bring, &available).unwrap();
        let service = RefBoardService::inert();
        let handler = ref_board_menu_event_handler(
            service.clone(),
            toggle.id().clone(),
            movable.id().clone(),
            bring.id().clone(),
        );
        // The only test using native muda menu events installs the handler
        // once, just as the production thread does. SendMessageW is synchronous.
        let (event_tx, events) = crossbeam_channel::unbounded();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            handler(&event);
            let _ = event_tx.try_send(event.id);
        }));
        let dispatch = |window: &HiddenWindow, item: &dyn IsMenuItem| {
            window.command(item);
            let id = events
                .try_recv()
                .expect("WM_COMMAND must reach the menu event handler");
            assert_eq!(&id, item.id());
            assert!(events.is_empty());
        };

        let first = HiddenWindow::new();
        let second = HiddenWindow::new();
        let mut shown = None;
        let mut desired = TrayDisplayRequest::new(true);
        let no_update = |_: &AttachedMenu<'_>, _: &str| panic!("unexpected tooltip update");
        sync_tray_icon(
            &mut shown,
            &desired,
            |_| Ok(AttachedMenu::new(&menu, &first)),
            no_update,
        )
        .unwrap();
        dispatch(&first, &toggle);
        desired.visible = false;
        sync_tray_icon(
            &mut shown,
            &desired,
            |_| panic!("unexpected creation"),
            no_update,
        )
        .unwrap();
        first.command(&toggle);
        assert!(events.is_empty());
        desired.visible = true;
        sync_tray_icon(
            &mut shown,
            &desired,
            |_| Ok(AttachedMenu::new(&menu, &second)),
            no_update,
        )
        .unwrap();
        dispatch(&second, &toggle);
        dispatch(&second, &open);
        dispatch(&second, &pause);
        assert!(pause.is_checked(), "muda toggles the displayed checkmark");
        sync_tray_checkmark(&AtomicBool::new(false), pause.is_checked(), |checked| {
            pause.set_checked(checked);
        });
        assert!(!pause.is_checked());
        first.command(&toggle);
        assert!(events.is_empty());

        dispatch(&second, &bring);
        sync_ref_board_bring_menu(&menu, &bring, &RefBoardSnapshot::default()).unwrap();
        second.command(&bring);
        assert!(events.is_empty());
        sync_ref_board_bring_menu(&menu, &bring, &available).unwrap();
        dispatch(&second, &bring);
        assert!(matches!(
            service.take_commands_for_test().as_slice(),
            [
                ServiceCommand::ToggleDisplay,
                ServiceCommand::ToggleDisplay,
                ServiceCommand::BringToFront,
                ServiceCommand::BringToFront,
            ]
        ));
        service.retire();
    }

    #[cfg(windows)]
    #[test]
    fn tray_once_1442_late_pause_click_before_reenable_converges_without_notice() {
        let mut app = crate::app::setup_app_for_test();
        let (controller, _commands, events) = TrayController::new_for_test();
        let atomic = Arc::clone(&controller.pause_checked);
        app.tray_controller = Some(controller);
        app.window_visible = true;
        app.settings.minimize_to_tray_on_close = false;
        app.settings.pause_indexer_while_minimized = false;
        let ctx = eframe::egui::Context::default();
        app.sync_tray_with_settings(&ctx);
        // Right-click menu still open after OFF. The real click path updates
        // the atomic and stops indexing before the App receives its notice.
        toggle_tray_pause(&atomic, &app.activity_gate, &events, &ctx);
        assert!(atomic.load(Ordering::Relaxed));
        assert!(app.activity_gate.is_paused());
        app.settings.minimize_to_tray_on_close = true;
        app.sync_tray_with_settings(&ctx);
        app.poll_tray_events(&ctx);
        assert!(!app.settings.pause_indexer_while_minimized);
        assert!(!atomic.load(Ordering::Relaxed));
        assert!(!app.activity_gate.is_paused());
        assert_eq!(
            app.tray_controller.as_ref().unwrap().tooltip_for_test(),
            "mImageViewer"
        );

        // A stale immediate reflection can also exist when no notice arrives
        // and the logical pause value already equals the setting.
        app.activity_gate.set_paused(true);
        app.poll_tray_events(&ctx);
        assert!(!app.activity_gate.is_paused());
    }

    #[test]
    fn tray_once_1442_pause_reconciliation_table_and_off_setting_ownership() {
        let mut app = crate::app::setup_app_for_test();
        let (controller, _commands, events) = TrayController::new_for_test();
        app.tray_controller = Some(controller);
        let ctx = eframe::egui::Context::default();
        for enabled in [false, true] {
            for visible in [false, true] {
                for pause in [false, true] {
                    app.settings.minimize_to_tray_on_close = enabled;
                    app.window_visible = visible;
                    app.settings.pause_indexer_while_minimized = pause;
                    let controller = app.tray_controller.as_ref().unwrap();
                    controller.set_icon_wanted(enabled);
                    // While OFF the settings owner may change the preference
                    // independently of the tray's stale atomic.
                    controller.set_paused_check(if enabled { pause } else { !pause });
                    if !enabled {
                        events
                            .try_send(TrayEvent::TogglePauseRequested {
                                new_checked: !pause,
                            })
                            .unwrap();
                    }
                    controller.set_tooltip("stale");
                    let expected = enabled && !visible && pause;
                    app.activity_gate.set_paused(!expected);
                    app.poll_tray_events(&ctx);
                    assert_eq!(app.settings.pause_indexer_while_minimized, pause);
                    let controller = app.tray_controller.as_ref().unwrap();
                    assert!(controller.try_recv().is_none());
                    assert_eq!(
                        controller.pause_checked_snapshot(),
                        if enabled { pause } else { !pause }
                    );
                    assert_eq!(app.activity_gate.is_paused(), expected);
                    assert_eq!(
                        controller.tooltip_for_test(),
                        if expected {
                            "mImageViewer — インデックス一時停止中"
                        } else if !visible {
                            "mImageViewer — タスクトレイ常駐中"
                        } else {
                            "mImageViewer"
                        }
                    );
                }
            }
        }
        // ON also adopts a changed atomic when the click notification was lost.
        app.settings.minimize_to_tray_on_close = true;
        app.window_visible = false;
        for pause in [true, false] {
            app.settings.pause_indexer_while_minimized = !pause;
            app.tray_controller
                .as_ref()
                .unwrap()
                .set_paused_check(pause);
            app.poll_tray_events(&ctx);
            assert_eq!(app.settings.pause_indexer_while_minimized, pause);
            assert_eq!(app.activity_gate.is_paused(), pause);
        }
        // First-start OFF has no controller and no tray pause reconciliation.
        app.tray_controller = None;
        app.settings.minimize_to_tray_on_close = false;
        app.activity_gate.set_paused(true);
        app.sync_tray_with_settings(&ctx);
        app.poll_tray_events(&ctx);
        assert!(app.tray_controller.is_none());
        assert!(app.activity_gate.is_paused());
    }

    #[test]
    fn tray_once_1442_registration_failed_while_off_and_reenabled() {
        let mut app = crate::app::setup_app_for_test();
        let (controller, _commands, events) = TrayController::new_for_test();
        app.tray_controller = Some(controller);
        let ctx = eframe::egui::Context::default();
        app.settings.minimize_to_tray_on_close = false;
        app.window_visible = true;
        app.sync_tray_with_settings(&ctx);
        app.tray_controller
            .as_ref()
            .unwrap()
            .fail_registration_for_test();
        events.try_send(TrayEvent::RegistrationFailed).unwrap();
        // OFF does not adopt a registration-failure restore or show a warning.
        app.window_visible = false;
        app.feedback_toasts_for_test.clear();
        app.poll_tray_events(&ctx);
        assert!(!app.window_visible);
        assert!(app.feedback_toasts_for_test.is_empty());
        assert!(app.tray_controller.as_ref().unwrap().try_recv().is_none());
        app.window_visible = true;
        app.settings.minimize_to_tray_on_close = true;
        app.sync_tray_with_settings(&ctx);
        assert!(!app.tray_residency_available());
        assert!(app.tray_controller.as_ref().unwrap().wants_icon());
        assert_eq!(app.feedback_toasts_for_test.len(), 1);
        assert_eq!(
            app.feedback_toasts_for_test[0].0,
            "タスクトレイに登録できませんでした"
        );
        app.sync_tray_with_settings(&ctx);
        app.poll_tray_events(&ctx);
        assert_eq!(app.feedback_toasts_for_test.len(), 1);
    }

    #[cfg(feature = "test-script")]
    #[test]
    fn smoke_open_routes_to_the_tray_thread() {
        let (ctrl, cmd_rx, _event_tx) = TrayController::new_for_test();
        ctrl.open_for_smoke().unwrap();
        assert!(matches!(cmd_rx.try_recv(), Ok(TrayCommand::OpenForSmoke)));
    }

    #[cfg(feature = "test-script")]
    #[test]
    fn smoke_quit_routes_to_the_tray_thread_without_publishing_a_fake_exit() {
        let (ctrl, cmd_rx, _event_tx) = TrayController::new_for_test();
        ctrl.quit_for_smoke().unwrap();
        assert!(matches!(cmd_rx.try_recv(), Ok(TrayCommand::QuitForSmoke)));
        assert!(
            !ctrl.is_quit_requested(),
            "the tray action owns the quit flag"
        );
        assert!(ctrl.try_recv().is_none(), "enqueue is not a completed exit");
    }

    #[cfg(feature = "test-script")]
    #[test]
    fn smoke_quit_reports_unavailable_commands_without_forcing_shutdown() {
        let (ctrl, cmd_rx, _event_tx) = TrayController::new_for_test();
        drop(cmd_rx);
        assert!(ctrl.quit_for_smoke().is_err());
        assert!(!ctrl.is_quit_requested());
        assert!(!ctrl.shutdown.load(Ordering::Relaxed));
    }
}
