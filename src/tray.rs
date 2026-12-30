//! タスクトレイ常駐サポート (v0.9)。
//!
//! 目的: ウィンドウ [×] ボタンでプロセス終了する代わりにタスクトレイに収め、
//! notify-rs によるファイル監視を継続することで次回起動時の再スキャン負荷を避ける。
//!
//! ## 設計上の要点 (eframe 0.33 + tray-icon 0.20 の制約)
//!
//! upstream eframe 0.33.3 では、hidden HWND へ要求した OS redraw が配送されないため、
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
//! - **一時停止**: `Arc<ActivityGate>` と `Arc<GlobalIoSemaphore>` をトレイスレッドに
//!   共有してあり、クリック即座に状態反転する。App 側は設定保存 + ツールチップ更新用に
//!   イベントも受信する (遅延反映でも OK)。
//! - **終了**: `quit_flag` を立てた後 `ShowWindow(SW_SHOW)` (update 再開保証) +
//!   `PostMessageW(hwnd, WM_CLOSE)`。winit が `CloseRequested` を発火 → `maybe_intercept_close`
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
//! - `mimv-tray` 専用スレッドで TrayIcon の隠し HWND を作成
//! - `PeekMessageW` + `DispatchMessageW` で Win32 メッセージをポンプ
//! - `MenuEvent::set_event_handler` / `TrayIconEvent::set_event_handler` でイベント受信
//! - コマンドは `cmd_rx` 経由で受信 (チェック状態更新、ツールチップ更新、shutdown)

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
    /// 一時停止トグル (muda の CheckMenuItem が自動トグルした新状態を同梱)。
    /// `pause_indexer_while_minimized` 設定とトレイ checkmark は App 側で反映する。
    /// activity_gate はトレイスレッドが既に反転済みだが、「ウィンドウ表示中は強制 false」等
    /// の統合判断は App 側で行うため、ここでは hint に留める。
    TogglePauseRequested { new_checked: bool },
    /// メニュー「終了」。quit_flag は既に true、WM_CLOSE も post 済み。
    /// App は close 経路でそのまま抜けるだけ。
    QuitRequested,
}

/// UI スレッドからトレイスレッドへの制御コマンド。
#[derive(Clone, Debug)]
enum TrayCommand {
    /// 「一時停止」メニュー項目のチェック表示を更新 (App 側から状態同期したいとき用)
    SetPausedCheck(bool),
    /// ツールチップを更新 ("mImageViewer — インデックス一時停止中" 等)
    SetTooltip(String),
    /// Drive the tray icon's Open closure from an unattended disposable smoke run.
    #[cfg(feature = "test-script")]
    OpenForSmoke,
    /// Route an approved disposable smoke shutdown through the normal tray Quit action.
    #[cfg(feature = "test-script")]
    QuitForSmoke,
    /// スレッド終了
    Shutdown,
}

/// タスクトレイ制御ハンドル。App から保持し、Drop でトレイスレッドを join する。
pub struct TrayController {
    event_rx: Receiver<TrayEvent>,
    cmd_tx: Sender<TrayCommand>,
    shutdown: Arc<AtomicBool>,
    registration_failed: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// トレイ「終了」が押されたら true。`App::maybe_intercept_close` が読み、
    /// true なら close インターセプトをスキップして通常終了経路に抜ける。
    quit_flag: Arc<AtomicBool>,
    /// CheckMenuItem (pause) の現在状態。トレイスレッドがユーザークリックで反転し、
    /// `SetPausedCheck` コマンドでも同期される (= 常に表示中の checkmark と一致)。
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
        let (cmd_tx, cmd_rx) = bounded::<TrayCommand>(16);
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
                    cmd_rx,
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
            cmd_tx,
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

    /// トレイメニュー pause の現在 checkmark を読む (Codex P3 の reconcile 用)。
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
    /// 共有 atomic を**即時**更新してから command を送る点に注意 (Codex P2)。
    /// `cmd_tx` は bounded channel + tray thread の 50ms ポーリングで遅延があるため、
    /// command 処理前に `poll_tray_events` の `reconcile_pause_state` が走ると、
    /// 古い atomic 値で `settings.pause_indexer_while_minimized` を巻き戻す race が
    /// 起きる。atomic を先に書き換えれば次フレームの reconcile は no-op になり、
    /// tray thread 側の `item_pause.set_checked` だけ遅延適用される (見た目だけ
    /// 数十ミリ秒遅れる) 形に収まる。同 atomic への二重 store は冪等。
    pub fn set_paused_check(&self, paused: bool) {
        self.pause_checked.store(paused, Ordering::Relaxed);
        let _ = self.cmd_tx.send(TrayCommand::SetPausedCheck(paused));
    }

    /// ツールチップを更新。「mImageViewer — インデックス一時停止中」等の表示に使う。
    pub fn set_tooltip(&self, text: String) {
        let _ = self.cmd_tx.send(TrayCommand::SetTooltip(text));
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
    /// テスト専用: 実トレイスレッドを起動せずに、atomic + channel だけ持つコントローラを
    /// 組み立てる。`set_paused_check` の atomic 即時更新セマンティクス検証用。
    /// 返り値の `Sender<TrayEvent>` は test 側で `_event_tx` として束縛しておくこと
    /// (drop すると `event_rx` 側が disconnected になるが、テスト本体はチャネル受信を
    /// しないので影響は無い。leak 回避目的で明示的に持つ)。
    fn new_for_test() -> (Self, Receiver<TrayCommand>, Sender<TrayEvent>) {
        let (event_tx, event_rx) = bounded::<TrayEvent>(16);
        let (cmd_tx, cmd_rx) = bounded::<TrayCommand>(16);
        let ctrl = Self {
            event_rx,
            cmd_tx,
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
}

/// 起動時に固定したアイコンを返す。トレイの OFF/ON でも現在の設定は読み直さない。
pub fn load_embedded_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    Some(crate::app_icon::process_tray_rgba())
}

impl Drop for TrayController {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let _ = self.cmd_tx.send(TrayCommand::Shutdown);
        if let Some(th) = self.thread.take() {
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
#[allow(clippy::too_many_arguments)]
fn run_tray_thread(
    icon_rgba: Vec<u8>,
    icon_w: u32,
    icon_h: u32,
    event_tx: Sender<TrayEvent>,
    cmd_rx: Receiver<TrayCommand>,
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
        SW_SHOWNOACTIVATE, TranslateMessage, WM_CLOSE, WM_PAINT,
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
    let item_ref_board_movable = MenuItem::new("動かせるようにする", true, None);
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
    // 持ち込めないので、checkmark の現状態を Send+Sync な AtomicBool (TrayController から
    // 共有) で並行追跡する。App 側はこれを snapshot して設定値と reconcile できる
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
            ref_board_service.cancel_open_main_request();
            quit_flag.store(true, Ordering::SeqCst);
            let hwnd = make_hwnd(hwnd_raw);
            // 常に eframe の通常 close 経路を通って on_exit / Drop を走らせる。
            // 非表示状態では winit が hidden window に対して `update` を回さないため
            // close_requested が処理されない。そこで以下の手順で「winit は可視と見るが
            // 画面には出ない」状態に持っていく:
            //   1. DWM の DWMWA_CLOAK を有効化 → コンポジットされないので画面に出ない
            //   2. ShowWindow(SW_SHOWNOACTIVATE) → Win32 的に可視に (winit が update を回す)
            //   3. PostMessage(WM_CLOSE) → 通常の close フロー
            // 結果として黒フラッシュ / 復元アニメーションを完全に抑制しつつ、インデクサや
            // tag writer 等の graceful shutdown を保証できる。
            unsafe {
                use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
                if !IsWindowVisible(hwnd).as_bool() {
                    let cloak_true: i32 = 1;
                    let cloak_ok = DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_CLOAK,
                        &cloak_true as *const _ as *const _,
                        std::mem::size_of::<i32>() as u32,
                    )
                    .is_ok();
                    crate::presentation_observer::observe_dwm_cloak(
                        hwnd,
                        crate::presentation_observer::WindowRole::Main,
                        true,
                        "tray::quit",
                        cloak_ok,
                    );
                    let _ = crate::presentation_observer::show_window(
                        hwnd,
                        SW_SHOWNOACTIVATE,
                        crate::presentation_observer::WindowRole::Main,
                        "tray::quit",
                    );
                }
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            let _ = event_tx.try_send(TrayEvent::QuitRequested);
            ctx.request_repaint();
            crate::logger::log("tray: Quit → DWM cloak + SW_SHOWNOACTIVATE + WM_CLOSE");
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
                // muda が CheckMenuItem を既にトグル済み。item_pause は !Send なので
                // 直接参照できないが、AtomicBool で反転を追跡する (SetPausedCheck
                // コマンドとも同期される)。`fetch_xor` で原子的に反転し、反転前の値の
                // 否定が新値。これで高速連打や SetPausedCheck との競合でも状態が drift
                // しない。
                let prev = pause_checked.fetch_xor(true, Ordering::Relaxed);
                let new_checked = !prev;
                activity_gate.set_paused(new_checked);
                // try_send ドロップに備え、App は `pause_checked_snapshot` で reconcile する。
                let _ = event_tx.try_send(TrayEvent::TogglePauseRequested { new_checked });
                ctx.request_repaint();
                crate::logger::log(format!("tray: Pause toggled → new_checked = {new_checked}"));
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

    // 左クリックでメニューは出さない (直接ウィンドウ復帰)。右クリックだけメニュー表示。
    let tray = match TrayIconBuilder::new()
        .with_menu(Box::new(menu.clone()))
        .with_menu_on_left_click(false)
        .with_tooltip("mImageViewer")
        .with_icon(icon)
        .build()
    {
        Ok(t) => t,
        Err(e) => {
            crate::logger::log(format!("tray: build failed: {e}"));
            // set_event_handler で登録した global handler が生き残ったままになるので
            // 明示的にクリアしてから return する (無効な HWND への send を避ける)。
            MenuEvent::set_event_handler(None::<fn(MenuEvent)>);
            TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
            return Err(());
        }
    };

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

        // UI からのコマンド処理
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                TrayCommand::SetPausedCheck(p) => {
                    item_pause.set_checked(p);
                    pause_checked.store(p, Ordering::Relaxed);
                }
                TrayCommand::SetTooltip(t) => {
                    if let Err(e) = tray.set_tooltip(Some(t)) {
                        crate::logger::log(format!("tray: set_tooltip failed: {e}"));
                    }
                }
                #[cfg(feature = "test-script")]
                TrayCommand::OpenForSmoke => do_show_window(),
                #[cfg(feature = "test-script")]
                TrayCommand::QuitForSmoke => do_quit(),
                TrayCommand::Shutdown => {
                    MenuEvent::set_event_handler(None::<fn(MenuEvent)>);
                    TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
                    drop(tray);
                    crate::logger::log("tray: controller thread exiting");
                    return Ok(());
                }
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
        if iter.is_multiple_of(600) {
            crate::logger::log(format!("tray: thread alive (iter={iter})"));
        }

        std::thread::sleep(Duration::from_millis(50));
    }

    MenuEvent::set_event_handler(None::<fn(MenuEvent)>);
    TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
    drop(tray);
    crate::logger::log("tray: controller thread exiting (shutdown flag)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_start_1417_failed_controller_commands_are_disconnected() {
        let controller = TrayController::controller_for_test();
        controller.fail_registration_for_test();
        assert!(!controller.is_available());
        // controller_for_test has dropped the receiver. More than the bounded
        // channel capacity must return immediately, including Drop's Shutdown.
        for _ in 0..32 {
            controller.set_paused_check(true);
            controller.set_tooltip("test".into());
        }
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

    /// `set_paused_check` は **atomic を即時更新してから** command を送信すること。
    /// 順序が逆転すると、command 送信〜tray スレッドの 50ms ポーリング待機の間に
    /// `App::reconcile_pause_state` が古い atomic を読んで `settings` を巻き戻す
    /// race が再発する (Codex P2 修正)。
    ///
    /// 本テストはコマンド送信先 receiver を test 側で保持し、`set_paused_check`
    /// 直後に `pause_checked_snapshot()` が新しい値を返していることを assert する
    /// (= atomic store が同期的に終わっている)。
    #[test]
    fn set_paused_check_updates_atomic_synchronously_before_send() {
        let (ctrl, cmd_rx, _event_tx) = TrayController::new_for_test();
        assert!(!ctrl.pause_checked_snapshot(), "初期は false");

        ctrl.set_paused_check(true);
        // 同スレッドからの load: store が return より前に実行されているはず。
        assert!(
            ctrl.pause_checked_snapshot(),
            "set_paused_check return 直後に atomic は新しい値を反映していること"
        );
        // command も channel に積まれている (= 後段の tray thread が読み取り可能)。
        match cmd_rx.try_recv() {
            Ok(TrayCommand::SetPausedCheck(true)) => {}
            other => panic!("SetPausedCheck(true) コマンドが届かない: {other:?}"),
        }

        // 反転も同様
        ctrl.set_paused_check(false);
        assert!(!ctrl.pause_checked_snapshot());
        match cmd_rx.try_recv() {
            Ok(TrayCommand::SetPausedCheck(false)) => {}
            other => panic!("SetPausedCheck(false) が届かない: {other:?}"),
        }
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

    /// 同じ値で 2 回叩いても冪等 (atomic への二重 store は無害、command 2 通は届く)。
    #[test]
    fn set_paused_check_is_idempotent_for_same_value() {
        let (ctrl, cmd_rx, _event_tx) = TrayController::new_for_test();
        ctrl.set_paused_check(true);
        ctrl.set_paused_check(true);
        assert!(ctrl.pause_checked_snapshot());
        // command channel には 2 個積まれている
        let mut count = 0;
        while cmd_rx.try_recv().is_ok() {
            count += 1;
        }
        assert_eq!(count, 2, "同値でも command 2 通は積まれる");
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
