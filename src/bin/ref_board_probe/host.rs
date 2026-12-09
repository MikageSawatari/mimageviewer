use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs::File,
    io::Write,
    mem::size_of,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler},
            Diagnostics::Debug::{
                FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS, FormatMessageW,
            },
            LibraryLoader::GetModuleHandleW,
            Ole::{IDropTarget, OleInitialize, OleUninitialize, RegisterDragDrop, RevokeDragDrop},
            SystemInformation::OSVERSIONINFOW,
            Threading::{
                GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{BOOL, PCWSTR, PWSTR, w},
};

#[path = "drop_target.rs"]
mod drop_target;
#[path = "render.rs"]
mod render;
#[path = "zorder.rs"]
mod zorder;

const PING: u32 = WM_APP + 1;
const COMMAND: u32 = WM_APP + 2;
const RENDER: u32 = WM_APP + 3;
const QUIT: u32 = WM_APP + 4;
const MENU: usize = 1;
const MODE: usize = 2;
const VISIBILITY: usize = 3;
const EXIT: usize = 4;
const TOPMOST: usize = 5;
static CONTROL: AtomicIsize = AtomicIsize::new(0);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlGetVersion(version: *mut OSVERSIONINFOW) -> i32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Dcomp,
    Layered,
}

struct Options {
    mode: Mode,
    show_topmost: bool,
    log: PathBuf,
}
impl Options {
    fn parse() -> Result<Self, String> {
        let mut result = Self {
            mode: Mode::Dcomp,
            show_topmost: false,
            log: std::env::current_exe()
                .map_err(|e| e.to_string())?
                .with_file_name("ref_board_probe.log"),
        };
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            if arg == "--mode" {
                result.mode = match args.next().as_deref().and_then(|s| s.to_str()) {
                    Some("dcomp") => Mode::Dcomp,
                    Some("layered") => Mode::Layered,
                    _ => return Err("--mode requires dcomp or layered".into()),
                };
            } else if arg == "--log" {
                result.log = args.next().ok_or("--log requires a path")?.into();
            } else if arg == "--show-topmost" {
                result.show_topmost = true;
            } else {
                return Err(format!(
                    "unknown argument: {} (usage: --mode dcomp|layered --log <path> [--show-topmost])",
                    arg.to_string_lossy()
                ));
            }
        }
        Ok(result)
    }
}

#[derive(Clone)]
struct Trace {
    start: Instant,
    tx: mpsc::Sender<String>,
}
impl Trace {
    fn event(&self, name: &str, fields: impl AsRef<str>) {
        let _ = self.tx.send(format!(
            "{} {} {}",
            self.start.elapsed().as_millis(),
            name,
            fields.as_ref()
        ));
    }
    fn result<T: std::fmt::Debug>(&self, name: &str, result: &windows::core::Result<T>) {
        self.event(name, format!("result={}", quoted(win_result(result))));
    }
}
fn win_error(error: &windows::core::Error) -> String {
    // Do not use Error's Display/Debug message: obtain Unicode directly from the
    // system message table, then let the log writer write Rust's UTF-8 bytes.
    let code = error.code().0 as u32;
    let message_id = if code & 0xffff0000 == 0x80070000 {
        code & 0xffff
    } else {
        code
    };
    let mut buffer = [0u16; 4096];
    let len = unsafe {
        FormatMessageW(
            FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
            None,
            message_id,
            0,
            PWSTR(buffer.as_mut_ptr()),
            buffer.len() as u32,
            None,
        )
    } as usize;
    let message = if len == 0 {
        "system message unavailable".into()
    } else {
        String::from_utf16_lossy(&buffer[..len]).trim().to_owned()
    };
    format!("HRESULT=0x{code:08X} message={message}")
}
fn win_result<T: std::fmt::Debug>(result: &windows::core::Result<T>) -> String {
    match result {
        Ok(value) => format!("Ok({value:?})"),
        Err(error) => format!("Err({})", win_error(error)),
    }
}
fn win32_detail(error: WIN32_ERROR) -> String {
    if error.0 == 0 {
        "none".into()
    } else {
        win_error(&windows::core::Error::from_hresult(
            windows::core::HRESULT::from_win32(error.0),
        ))
    }
}
fn quoted(value: impl AsRef<str>) -> String {
    // JSON escaping keeps paths, Unicode and error strings on one physical log line.
    serde_json::to_string(value.as_ref()).unwrap_or_else(|_| "\"encoding_error\"".into())
}
fn handle(hwnd: HWND) -> String {
    format!("0x{:x}", hwnd.0 as usize)
}
fn rectangle(r: RECT) -> String {
    format!("{},{},{},{}", r.left, r.top, r.right, r.bottom)
}

#[derive(Clone, Copy, Debug)]
enum Gesture {
    Idle,
    Drag {
        hwnd: HWND,
        cursor: POINT,
        origin: RECT,
    },
}

struct Note {
    id: usize,
    hwnd: HWND,
    opacity: u8,
    dpi: Cell<u32>,
    renderer: RefCell<Option<render::Renderer>>,
    drop_target: RefCell<Option<IDropTarget>>,
}
struct Board {
    log: Trace,
    mode: Mode,
    show_topmost: bool,
    control: Cell<HWND>,
    menu_hwnd: Cell<HWND>,
    notes: RefCell<Vec<Rc<Note>>>,
    readonly: Cell<bool>,
    shown: Cell<bool>,
    gesture: Cell<Gesture>,
    menu_active: Cell<bool>,
    menu_evidence: RefCell<Vec<String>>,
    pending: RefCell<VecDeque<usize>>,
    stopping: Cell<bool>,
    hotkeys: RefCell<Vec<i32>>,
}
thread_local! {
    static BOARD: RefCell<Option<Rc<Board>>> = const { RefCell::new(None) };
}
fn board() -> Option<Rc<Board>> {
    BOARD.with(|b| b.borrow().clone())
}

unsafe fn window_process(hwnd: HWND) -> (u32, String) {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(process) => {
                let mut text = vec![0u16; 32768];
                let mut len = text.len() as u32;
                let result = QueryFullProcessImageNameW(
                    process,
                    PROCESS_NAME_WIN32,
                    PWSTR(text.as_mut_ptr()),
                    &mut len,
                );
                let _ = CloseHandle(process);
                match result {
                    Ok(()) => String::from_utf16_lossy(&text[..len as usize]),
                    Err(e) => format!("unavailable:{}", win_error(&e)),
                }
            }
            Err(e) => format!("unavailable:{}", win_error(&e)),
        };
        (pid, process)
    }
}
unsafe fn foreground() -> String {
    unsafe {
        let hwnd = GetForegroundWindow();
        let (pid, process) = window_process(hwnd);
        format!(
            "foreground={} pid={} process={}",
            handle(hwnd),
            pid,
            quoted(process)
        )
    }
}

#[derive(Clone)]
struct Monitor {
    rect: RECT,
    work: RECT,
    primary: bool,
    dpi: (u32, u32),
    detail: String,
}
unsafe extern "system" fn monitor_callback(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let result = catch_unwind(AssertUnwindSafe(|| unsafe {
        let list = &mut *(data.0 as *mut Vec<Monitor>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let ok = GetMonitorInfoW(monitor, &mut info.monitorInfo).as_bool();
        let mut x = 0;
        let mut y = 0;
        let dpi_result = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let len = info
            .szDevice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.szDevice.len());
        list.push(Monitor {
            rect: info.monitorInfo.rcMonitor,
            work: info.monitorInfo.rcWork,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
            dpi: (x, y),
            detail: format!(
                "device:{};rect:{};work:{};dpi:{},{};primary:{};info_ok:{};dpi_result:{}",
                String::from_utf16_lossy(&info.szDevice[..len]),
                rectangle(info.monitorInfo.rcMonitor),
                rectangle(info.monitorInfo.rcWork),
                x,
                y,
                info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                ok,
                win_result(&dpi_result)
            ),
        });
    }));
    BOOL::from(result.is_ok())
}

impl Board {
    fn notes(&self) -> Vec<Rc<Note>> {
        self.notes.borrow().clone()
    }
    fn note(&self, hwnd: HWND) -> Option<Rc<Note>> {
        self.notes.borrow().iter().find(|n| n.hwnd == hwnd).cloned()
    }

    unsafe fn cancel_gesture(&self, reason: &str) {
        unsafe {
            let previous = self.gesture.replace(Gesture::Idle);
            if let Gesture::Drag { hwnd, .. } = previous {
                self.log.event(
                    "gesture_idle",
                    format!(
                        "hwnd={} reason={} before_release=true",
                        handle(hwnd),
                        reason
                    ),
                );
                if GetCapture() == hwnd {
                    self.log.result("release_capture", &ReleaseCapture());
                }
            }
        }
    }

    unsafe fn show(&self, shown: bool) {
        unsafe {
            self.cancel_gesture("visibility");
            self.shown.set(shown);
            self.log
                .event("show_before", format!("shown={} {}", shown, foreground()));
            for note in self.notes() {
                let was_visible =
                    ShowWindow(note.hwnd, if shown { SW_SHOWNOACTIVATE } else { SW_HIDE });
                self.log.event(
                    "show_window",
                    format!(
                        "id={} hwnd={} requested={} was_visible={} visible={}",
                        note.id,
                        handle(note.hwnd),
                        shown,
                        was_visible.as_bool(),
                        IsWindowVisible(note.hwnd).as_bool()
                    ),
                );
            }
            if shown && self.show_topmost {
                self.reapply_topmost("show");
            }
            self.log
                .event("show_after", format!("shown={} {}", shown, foreground()));
            if shown {
                zorder::snapshot(self, "show");
            }
        }
    }

    unsafe fn reapply_topmost(&self, reason: &str) {
        unsafe {
            self.log.event(
                "topmost_before",
                format!("reason={} {}", reason, foreground()),
            );
            for note in self.notes() {
                let result = SetWindowPos(
                    note.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                self.log.event(
                    "topmost_reapply",
                    format!(
                        "id={} hwnd={} reason={} result={}",
                        note.id,
                        handle(note.hwnd),
                        reason,
                        quoted(win_result(&result))
                    ),
                );
            }
            self.log.event(
                "topmost_after",
                format!("reason={} {}", reason, foreground()),
            );
        }
    }

    unsafe fn set_mode(&self, readonly: bool) {
        unsafe {
            self.cancel_gesture("mode");
            self.readonly.set(readonly);
            self.log.event(
                "mode_before",
                format!("readonly={} {}", readonly, foreground()),
            );
            for note in self.notes() {
                let old = GetWindowLongPtrW(note.hwnd, GWL_EXSTYLE) as u32;
                let mut style = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
                if self.mode == Mode::Dcomp {
                    style |= WS_EX_NOREDIRECTIONBITMAP;
                }
                if self.mode == Mode::Layered || readonly {
                    style |= WS_EX_LAYERED;
                }
                if readonly {
                    style |= WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
                }
                // ULW must never be used after SLA until the layered bit has been reset.
                // Layered candidate doesn't use SLA. DComp removes the bit on return.
                SetLastError(WIN32_ERROR(0));
                let previous = SetWindowLongPtrW(note.hwnd, GWL_EXSTYLE, style.0 as isize);
                let error = GetLastError();
                self.log.event("exstyle", format!("id={} readonly={} old=0x{:08x} requested=0x{:08x} actual=0x{:08x} previous=0x{:x} last_error={} last_error_detail={}",
                    note.id, readonly, old, style.0, GetWindowLongPtrW(note.hwnd, GWL_EXSTYLE) as u32, previous, error.0, quoted(win32_detail(error))));
                if readonly && self.mode == Mode::Dcomp {
                    self.log.result(
                        "layered_attributes",
                        &SetLayeredWindowAttributes(note.hwnd, COLORREF(0), 255, LWA_ALPHA),
                    );
                }
                self.log.result(
                    "style_frame_changed",
                    &SetWindowPos(
                        note.hwnd,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    ),
                );
                self.log.result(
                    "render_post",
                    &PostMessageW(Some(note.hwnd), RENDER, WPARAM(0), LPARAM(0)),
                );
            }
            self.log.event(
                "mode_after",
                format!("readonly={} {}", readonly, foreground()),
            );
        }
    }

    unsafe fn position(&self, note: &Note, rect: RECT, reason: &str) {
        unsafe {
            self.log.event(
                "position_before",
                format!(
                    "id={} reason={} requested={} {}",
                    note.id,
                    reason,
                    rectangle(rect),
                    foreground()
                ),
            );
            self.log.result(
                "set_window_pos",
                &SetWindowPos(
                    note.hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                ),
            );
            let mut actual = RECT::default();
            let result = GetWindowRect(note.hwnd, &mut actual);
            if reason != "drag" {
                self.log.result(
                    "render_post",
                    &PostMessageW(Some(note.hwnd), RENDER, WPARAM(0), LPARAM(0)),
                );
            }
            self.log.event(
                "position_after",
                format!(
                    "id={} reason={} rect={} rect_result={} {}",
                    note.id,
                    reason,
                    rectangle(actual),
                    quoted(win_result(&result)),
                    foreground()
                ),
            );
        }
    }

    unsafe fn request(&self, command: usize) {
        unsafe {
            if self.stopping.get() {
                return;
            }
            self.pending.borrow_mut().push_back(command);
            if self.menu_active.get() {
                self.menu_evidence
                    .borrow_mut()
                    .push(format!("command:{command}"));
                self.log.result("end_menu", &EndMenu());
            } else {
                self.log.result(
                    "command_post",
                    &PostMessageW(Some(self.control.get()), COMMAND, WPARAM(0), LPARAM(0)),
                );
            }
        }
    }

    unsafe fn commands(&self) {
        unsafe {
            if self.menu_active.get() || self.stopping.get() {
                return;
            }
            // Pop under a short borrow; never retain a RefCell borrow over USER32/COM.
            loop {
                let command = self.pending.borrow_mut().pop_front();
                let Some(command) = command else {
                    break;
                };
                self.log.event("command", format!("id={command}"));
                match command {
                    MENU => self.popup(None),
                    MODE => self.set_mode(!self.readonly.get()),
                    VISIBILITY => self.show(!self.shown.get()),
                    TOPMOST => {
                        self.reapply_topmost("hotkey_t");
                        zorder::snapshot(self, "hotkey_t");
                    }
                    EXIT => {
                        self.stopping.set(true);
                        PostQuitMessage(0);
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    unsafe fn popup(&self, note: Option<HWND>) {
        unsafe {
            if self.menu_active.get() {
                return;
            }
            self.cancel_gesture("menu");
            let menu = match CreatePopupMenu() {
                Ok(menu) => menu,
                Err(e) => {
                    self.log
                        .event("menu_error", format!("error={}", quoted(win_error(&e))));
                    return;
                }
            };
            let built = (|| -> windows::core::Result<()> {
                AppendMenuW(
                    menu,
                    MF_STRING,
                    VISIBILITY,
                    if self.shown.get() {
                        w!("隠す (&H)")
                    } else {
                        w!("出す (&H)")
                    },
                )?;
                AppendMenuW(
                    menu,
                    MF_STRING,
                    MODE,
                    if self.readonly.get() {
                        w!("動かせる (&M)")
                    } else {
                        w!("見るだけ (&M)")
                    },
                )?;
                AppendMenuW(menu, MF_STRING, EXIT, w!("終了 (&Q)"))
            })();
            if let Err(e) = built {
                self.log
                    .event("menu_error", format!("error={}", quoted(win_error(&e))));
                let _ = DestroyMenu(menu);
                return;
            }
            let saved = GetForegroundWindow();
            let owner = note.unwrap_or(self.menu_hwnd.get());
            self.menu_active.set(true);
            self.menu_evidence.borrow_mut().clear();
            self.log.event(
                "menu_before",
                format!(
                    "source={} owner={} {}",
                    if note.is_some() { "note" } else { "hotkey" },
                    handle(owner),
                    foreground()
                ),
            );
            if note.is_none() {
                let _ = ShowWindow(owner, SW_SHOWNOACTIVATE);
            }
            let activated = SetForegroundWindow(owner).as_bool();
            self.log.event(
                "menu_foreground",
                format!(
                    "requested={} api_result={} {}",
                    handle(owner),
                    activated,
                    foreground()
                ),
            );
            let hook =
                SetWindowsHookExW(WH_MSGFILTER, Some(menu_filter), None, GetCurrentThreadId());
            self.log.result("menu_hook", &hook);
            let mut pt = POINT::default();
            self.log.result("menu_cursor", &GetCursorPos(&mut pt));
            SetLastError(WIN32_ERROR(0));
            let selected = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                None,
                owner,
                None,
            )
            .0 as usize;
            let error = GetLastError();
            if let Ok(hook) = hook {
                self.log.result("menu_unhook", &UnhookWindowsHookEx(hook));
            }
            self.menu_active.set(false);
            let evidence = self.menu_evidence.borrow().join(",");
            self.log.event(
                "menu_closed",
                format!(
                    "selected={} last_error={} last_error_detail={} close={} evidence={} {}",
                    selected,
                    error.0,
                    quoted(win32_detail(error)),
                    if selected != 0 {
                        "selection"
                    } else {
                        "cancel_or_api_failure"
                    },
                    quoted(evidence),
                    foreground()
                ),
            );
            // Only the dedicated menu host restores foreground, once, under both guards.
            if note.is_none() && GetForegroundWindow() == owner && IsWindow(Some(saved)).as_bool() {
                let result = SetForegroundWindow(saved).as_bool();
                self.log.event(
                    "foreground_restore",
                    format!(
                        "attempted=true target={} api_result={} {}",
                        handle(saved),
                        result,
                        foreground()
                    ),
                );
            } else {
                self.log.event(
                    "foreground_restore",
                    format!(
                        "attempted=false saved={} saved_valid={} {}",
                        handle(saved),
                        IsWindow(Some(saved)).as_bool(),
                        foreground()
                    ),
                );
            }
            if note.is_none() {
                let _ = ShowWindow(owner, SW_HIDE);
            }
            self.log.result("menu_destroy", &DestroyMenu(menu));
            // Required by TrackPopupMenu's notification-area menu guidance.
            let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
            zorder::snapshot(self, "menu_closed");
            // Requests delivered during the modal loop stay in arrival order.
            if selected != 0 {
                self.pending.borrow_mut().push_back(selected);
            }
            let _ = PostMessageW(Some(self.control.get()), COMMAND, WPARAM(0), LPARAM(0));
        }
    }

    unsafe fn sample(&self, sequence: usize, sent_ms: isize) {
        unsafe {
            self.log.event(
                "heartbeat",
                format!(
                    "sequence={} sent_ms={} received_ms={} menu_active={} readonly={} shown={} {}",
                    sequence,
                    sent_ms,
                    self.log.start.elapsed().as_millis(),
                    self.menu_active.get(),
                    self.readonly.get(),
                    self.shown.get(),
                    foreground()
                ),
            );
            for note in self.notes() {
                let mut r = RECT::default();
                let result = GetWindowRect(note.hwnd, &mut r);
                let opaque_point = POINT {
                    x: r.left + (r.right - r.left) / 10,
                    y: r.top + (r.bottom - r.top) / 2,
                };
                let hole_point = POINT {
                    x: (r.left + r.right) / 2,
                    y: (r.top + r.bottom) / 2,
                };
                let opaque = WindowFromPoint(opaque_point);
                let hole = WindowFromPoint(hole_point);
                self.log.event("window_sample", format!("id={} hwnd={} rect={} rect_result={} dpi={} visible={} owner={} exstyle=0x{:08x} opaque_hit={} hole_hit={} above={} compositor_visibility=not_inferred",
                    note.id, handle(note.hwnd), rectangle(r), quoted(win_result(&result)), GetDpiForWindow(note.hwnd), IsWindowVisible(note.hwnd).as_bool(),
                    handle(GetWindow(note.hwnd, GW_OWNER).unwrap_or_default()), GetWindowLongPtrW(note.hwnd, GWL_EXSTYLE) as u32, handle(opaque), handle(hole),
                    handle(GetWindow(note.hwnd, GW_HWNDPREV).unwrap_or_default())));
                // Raw desktop readback is evidence, not proof that an exclusive
                // fullscreen application's compositor surface was captured.
                let dc = GetDC(None);
                if !dc.is_invalid() {
                    for (kind, point) in [
                        ("opaque", opaque_point),
                        ("hole", hole_point),
                        (
                            "translucent",
                            POINT {
                                x: r.left + (r.right - r.left) * 3 / 4,
                                y: r.top + (r.bottom - r.top) / 2,
                            },
                        ),
                    ] {
                        let color = GetPixel(dc, point.x, point.y).0;
                        self.log.event("screen_pixel", format!("id={} kind={} point={},{} colorref=0x{:08x} valid={} backend=desktop_gdi",
                            note.id, kind, point.x, point.y, color, color != u32::MAX));
                    }
                    ReleaseDC(None, dc);
                } else {
                    self.log.event(
                        "screen_pixel_error",
                        format!("id={} error={}", note.id, GetLastError().0),
                    );
                }
            }
        }
    }

    unsafe fn cleanup(&self) {
        unsafe {
            self.cancel_gesture("shutdown");
            CONTROL.store(0, Ordering::Release);
            for id in std::mem::take(&mut *self.hotkeys.borrow_mut()) {
                let result = UnregisterHotKey(Some(self.control.get()), id);
                self.log.event(
                    "hotkey_unregister",
                    format!("id={} result={}", id, quoted(win_result(&result))),
                );
            }
            for note in self.notes() {
                let target = note.drop_target.borrow_mut().take();
                if target.is_some() {
                    self.log.result("drop_revoke", &RevokeDragDrop(note.hwnd));
                }
                drop(target);
                let renderer = note.renderer.borrow_mut().take();
                drop(renderer);
                self.log.event(
                    "window_destroy_begin",
                    format!("id={} hwnd={}", note.id, handle(note.hwnd)),
                );
                self.log.result("window_destroy", &DestroyWindow(note.hwnd));
            }
            for hwnd in [self.menu_hwnd.get(), self.control.get()] {
                if !hwnd.is_invalid() {
                    self.log.result("host_destroy", &DestroyWindow(hwnd));
                }
            }
            self.notes.borrow_mut().clear();
        }
    }
}

unsafe extern "system" fn menu_filter(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| unsafe {
        if code == MSGF_MENU as i32
            && let Some(board) = board()
        {
            let msg = &*(lp.0 as *const MSG);
            let evidence = match msg.message {
                WM_KEYDOWN if msg.wParam.0 == VK_ESCAPE.0 as usize => Some("escape_key"),
                WM_SYSKEYDOWN if msg.wParam.0 == VK_TAB.0 as usize => Some("alt_tab_key"),
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => {
                    Some("mouse_button")
                }
                _ => None,
            };
            if let Some(evidence) = evidence {
                board.menu_evidence.borrow_mut().push(evidence.into());
                board.log.event(
                    "menu_input",
                    format!(
                        "kind={} hwnd={} message=0x{:x} point={},{}",
                        evidence,
                        handle(msg.hwnd),
                        msg.message,
                        msg.pt.x,
                        msg.pt.y
                    ),
                );
            }
            // Menu loops may filter WM_HOTKEY instead of dispatching it. Consume and
            // route it here once; all other HWND messages use normal dispatch.
            if msg.message == WM_HOTKEY && msg.hwnd == board.control.get() {
                board.log.event(
                    "hotkey",
                    format!("id={} menu_active=true route=msgfilter", msg.wParam.0),
                );
                board.request(msg.wParam.0);
                return LRESULT(1);
            }
        }
        CallNextHookEx(None, code, wp, lp)
    }));
    result.unwrap_or_else(|_| {
        callback_panic("menu_filter");
        LRESULT(0)
    })
}

fn callback_panic(origin: &str) {
    if let Some(board) = board() {
        board
            .log
            .event("callback_panic", format!("origin={origin}"));
        unsafe {
            let _ = EndMenu();
            PostQuitMessage(1);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    catch_unwind(AssertUnwindSafe(|| unsafe { dispatch(hwnd, msg, wp, lp) })).unwrap_or_else(|_| {
        callback_panic("wndproc");
        LRESULT(0)
    })
}

unsafe fn dispatch(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let Some(b) = board() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_HOTKEY => {
                b.log.event(
                    "hotkey",
                    format!(
                        "id={} menu_active={} route=wndproc",
                        wp.0,
                        b.menu_active.get()
                    ),
                );
                b.request(wp.0);
                return LRESULT(0);
            }
            PING => {
                b.sample(wp.0, lp.0);
                return LRESULT(0);
            }
            COMMAND => {
                b.commands();
                return LRESULT(0);
            }
            QUIT | WM_CLOSE => {
                b.log.event("exit_request", format!("message=0x{msg:x}"));
                b.request(EXIT);
                return LRESULT(0);
            }
            WM_DISPLAYCHANGE => {
                b.log.event(
                    "display_change",
                    format!(
                        "hwnd={} bits={} size={}x{}",
                        handle(hwnd),
                        wp.0,
                        lp.0 as u32 & 0xffff,
                        (lp.0 as u32 >> 16) & 0xffff
                    ),
                );
            }
            WM_ACTIVATE | WM_SETFOCUS | WM_KILLFOCUS | WM_SHOWWINDOW => {
                b.log.event(
                    "window_event",
                    format!(
                        "hwnd={} message=0x{:x} wparam={} lparam={} {}",
                        handle(hwnd),
                        msg,
                        wp.0,
                        lp.0,
                        foreground()
                    ),
                );
            }
            WM_CANCELMODE => {
                b.cancel_gesture("WM_CANCELMODE");
            }
            WM_CAPTURECHANGED => {
                let state = b.gesture.get();
                b.log.event(
                    "capture_changed",
                    format!(
                        "hwnd={} new_capture={} state={}",
                        handle(hwnd),
                        handle(HWND(lp.0 as *mut _)),
                        quoted(format!("{state:?}"))
                    ),
                );
                if matches!(state, Gesture::Drag { hwnd: owner, .. } if owner == hwnd) {
                    b.gesture.set(Gesture::Idle);
                }
                return LRESULT(0);
            }
            _ => {}
        }
        let Some(note) = b.note(hwnd) else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
                let _ = PostMessageW(Some(hwnd), RENDER, WPARAM(0), LPARAM(0));
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SIZE => {
                // The geometry owner queues redraw after wheel/DPI changes.
                // Do not feed UpdateLayeredWindow's size notifications back into it.
                b.log.event(
                    "window_size",
                    format!(
                        "id={} size={}x{}",
                        note.id,
                        lp.0 as u32 & 0xffff,
                        lp.0 as u32 >> 16
                    ),
                );
                LRESULT(0)
            }
            RENDER => {
                // Drawing does not call a nested message pump. No product renderer.
                if let Some(renderer) = note.renderer.borrow().as_ref() {
                    let result = renderer.draw(hwnd, note.opacity, &b.log);
                    b.log.event(
                        "render_result",
                        format!(
                            "id={} hwnd={} result={}",
                            note.id,
                            handle(hwnd),
                            quoted(win_result(&result))
                        ),
                    );
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN if !b.readonly.get() && !b.menu_active.get() => {
                b.cancel_gesture("new_drag");
                let mut cursor = POINT::default();
                let mut origin = RECT::default();
                if GetCursorPos(&mut cursor).is_ok() && GetWindowRect(hwnd, &mut origin).is_ok() {
                    b.gesture.set(Gesture::Drag {
                        hwnd,
                        cursor,
                        origin,
                    });
                    let previous = SetCapture(hwnd);
                    b.log.event(
                        "drag_begin",
                        format!(
                            "id={} cursor={},{} rect={} previous_capture={} capture={}",
                            note.id,
                            cursor.x,
                            cursor.y,
                            rectangle(origin),
                            handle(previous),
                            handle(GetCapture())
                        ),
                    );
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                if let Gesture::Drag {
                    hwnd: owner,
                    cursor,
                    origin,
                } = b.gesture.get()
                    && owner == hwnd
                {
                    let mut now = POINT::default();
                    if GetCursorPos(&mut now).is_ok() {
                        let dx = now.x - cursor.x;
                        let dy = now.y - cursor.y;
                        b.position(
                            &note,
                            RECT {
                                left: origin.left + dx,
                                top: origin.top + dy,
                                right: origin.right + dx,
                                bottom: origin.bottom + dy,
                            },
                            "drag",
                        );
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                b.cancel_gesture("button_up");
                LRESULT(0)
            }
            WM_MOUSEWHEEL if !b.readonly.get() && !b.menu_active.get() => {
                b.cancel_gesture("wheel");
                let delta = ((wp.0 >> 16) as u16) as i16;
                let cursor = POINT {
                    x: (lp.0 as u16) as i16 as i32,
                    y: ((lp.0 as u32 >> 16) as u16) as i16 as i32,
                };
                let mut old = RECT::default();
                if GetWindowRect(hwnd, &mut old).is_ok() {
                    let factor = 1.1_f64.powf(delta as f64 / 120.0);
                    // Bound disposable allocations, especially for the CPU candidate.
                    let width =
                        (((old.right - old.left) as f64 * factor).round() as i32).clamp(80, 2400);
                    let height = (width as f64 * render::HEIGHT as f64 / render::WIDTH as f64)
                        .round() as i32;
                    let ratio = width as f64 / (old.right - old.left).max(1) as f64;
                    let left = cursor.x - ((cursor.x - old.left) as f64 * ratio).round() as i32;
                    let top = cursor.y - ((cursor.y - old.top) as f64 * ratio).round() as i32;
                    b.log.event(
                        "wheel",
                        format!(
                            "id={} delta={} cursor={},{}",
                            note.id, delta, cursor.x, cursor.y
                        ),
                    );
                    b.position(
                        &note,
                        RECT {
                            left,
                            top,
                            right: left + width,
                            bottom: top + height,
                        },
                        "wheel",
                    );
                }
                LRESULT(0)
            }
            WM_CONTEXTMENU if !b.readonly.get() && !b.menu_active.get() => {
                b.popup(Some(hwnd));
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let recommended = *(lp.0 as *const RECT);
                let dpi = wp.0 as u32 & 0xffff;
                b.log.event(
                    "dpi_changed",
                    format!(
                        "id={} old_dpi={} new_dpi={},{} recommended={}",
                        note.id,
                        note.dpi.replace(dpi),
                        dpi,
                        wp.0 as u32 >> 16,
                        rectangle(recommended)
                    ),
                );
                b.position(&note, recommended, "dpi");
                if matches!(b.gesture.get(), Gesture::Drag { hwnd: owner, .. } if owner == hwnd) {
                    let mut cursor = POINT::default();
                    let mut origin = RECT::default();
                    if GetCursorPos(&mut cursor).is_ok() && GetWindowRect(hwnd, &mut origin).is_ok()
                    {
                        b.gesture.set(Gesture::Drag {
                            hwnd,
                            cursor,
                            origin,
                        });
                        b.log.event(
                            "drag_dpi_rebase",
                            format!(
                                "id={} cursor={},{} rect={}",
                                note.id,
                                cursor.x,
                                cursor.y,
                                rectangle(origin)
                            ),
                        );
                    }
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

unsafe fn create(
    instance: HINSTANCE,
    title: PCWSTR,
    ex: WINDOW_EX_STYLE,
    rect: RECT,
    parent: Option<HWND>,
) -> windows::core::Result<HWND> {
    unsafe {
        CreateWindowExW(
            ex,
            w!("RefBoardProbe975"),
            title,
            WS_POPUP,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            parent,
            None,
            Some(instance),
            None,
        )
    }
}

unsafe fn board_thread(
    mode: Mode,
    show_topmost: bool,
    log: Trace,
    ready: mpsc::Sender<isize>,
) -> windows::core::Result<()> {
    unsafe {
        SetLastError(WIN32_ERROR(0));
        let previous_dpi = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let dpi_error = GetLastError();
        let mut monitors = Vec::<Monitor>::new();
        let enumerated = EnumDisplayMonitors(
            None,
            None,
            Some(monitor_callback),
            LPARAM(&mut monitors as *mut _ as isize),
        );
        let mut version = OSVERSIONINFOW {
            dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        let version_status = RtlGetVersion(&mut version);
        log.event("startup", format!("mode={:?} show_topmost={} os={}.{}.{} os_status={} monitors={} enum_ok={} dpi_context_ok={} dpi_error={} dpi_error_detail={} board_thread={} unix_ms={}",
            mode, show_topmost, version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber, version_status,
            quoted(monitors.iter().map(|m| m.detail.as_str()).collect::<Vec<_>>().join("|")), enumerated.as_bool(),
            !previous_dpi.0.is_null(), dpi_error.0, quoted(win32_detail(dpi_error)), GetCurrentThreadId(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()));
        // -1 is the valid UNAWARE context, despite the generated is_invalid helper.
        if previous_dpi.0.is_null() {
            return Err(E_FAIL.into());
        }
        let initialized = OleInitialize(None);
        log.result("ole_initialize", &initialized);
        if let Err(e) = initialized {
            let _ = SetThreadDpiAwarenessContext(previous_dpi);
            return Err(e);
        }
        let b = Rc::new(Board {
            log: log.clone(),
            mode,
            show_topmost,
            control: Cell::new(HWND::default()),
            menu_hwnd: Cell::new(HWND::default()),
            notes: RefCell::new(Vec::new()),
            readonly: Cell::new(false),
            shown: Cell::new(false),
            gesture: Cell::new(Gesture::Idle),
            menu_active: Cell::new(false),
            menu_evidence: RefCell::new(Vec::new()),
            pending: RefCell::new(VecDeque::new()),
            stopping: Cell::new(false),
            hotkeys: RefCell::new(Vec::new()),
        });
        BOARD.with(|slot| *slot.borrow_mut() = Some(b.clone()));
        let result = (|| -> windows::core::Result<()> {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                lpszClassName: w!("RefBoardProbe975"),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(windows::core::Error::from_win32());
            }
            b.control.set(create(
                instance,
                w!("RefBoardProbe control"),
                WINDOW_EX_STYLE(0),
                RECT::default(),
                Some(HWND_MESSAGE),
            )?);
            b.menu_hwnd.set(create(
                instance,
                w!("RefBoardProbe menu"),
                WS_EX_TOOLWINDOW,
                RECT {
                    left: 0,
                    top: 0,
                    right: 1,
                    bottom: 1,
                },
                None,
            )?);
            log.event(
                "hosts_created",
                format!(
                    "control={} menu={}",
                    handle(b.control.get()),
                    handle(b.menu_hwnd.get())
                ),
            );
            for (id, key) in [
                (MENU, b'Z'),
                (MODE, b'X'),
                (VISIBILITY, b'C'),
                (TOPMOST, b'T'),
            ] {
                let result = RegisterHotKey(
                    Some(b.control.get()),
                    id as i32,
                    MOD_CONTROL | MOD_SHIFT | MOD_ALT | MOD_NOREPEAT,
                    key as u32,
                );
                log.event(
                    "hotkey_register",
                    format!(
                        "id={} key={} modifiers=ctrl+shift+alt+norepeat result={}",
                        id,
                        key as char,
                        quoted(win_result(&result))
                    ),
                );
                if result.is_ok() {
                    b.hotkeys.borrow_mut().push(id as i32);
                }
            }
            let primary = monitors
                .iter()
                .find(|m| m.primary)
                .or(monitors.first())
                .ok_or(E_FAIL)?;
            let secondary = monitors.iter().find(|m| !m.primary).unwrap_or(primary);
            for (id, scale, opacity) in [(0, 1.0, 255), (1, 0.8, 204), (2, 1.2, 128)] {
                let monitor = if id == 0 { primary } else { secondary };
                let width = (render::WIDTH as f32 * scale) as i32;
                let height = (render::HEIGHT as f32 * scale) as i32;
                let single_monitor_offset = if id == 1 && monitor.primary { 210 } else { 0 };
                let x = monitor.work.left + 40 + if id == 2 { 370 } else { single_monitor_offset };
                let y = monitor.work.top + 60 + if id == 2 { 190 } else { single_monitor_offset };
                let ex = WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | if mode == Mode::Dcomp {
                        WS_EX_NOREDIRECTIONBITMAP
                    } else {
                        WS_EX_LAYERED
                    };
                let hwnd = create(
                    instance,
                    w!("RefBoardProbe note"),
                    ex,
                    RECT {
                        left: x,
                        top: y,
                        right: x + width,
                        bottom: y + height,
                    },
                    None,
                )?;
                // Install ownership before fallible renderer/OLE setup so cleanup is complete.
                let note = Rc::new(Note {
                    id,
                    hwnd,
                    opacity,
                    dpi: Cell::new(GetDpiForWindow(hwnd)),
                    renderer: RefCell::new(None),
                    drop_target: RefCell::new(None),
                });
                b.notes.borrow_mut().push(note.clone());
                log.event("note_created", format!("id={} hwnd={} scale={} opacity={} owner={} monitor={} monitor_dpi={},{} monitor_rect={}",
                    id, handle(hwnd), scale, opacity, handle(GetWindow(hwnd, GW_OWNER).unwrap_or_default()),
                    quoted(&monitor.detail), monitor.dpi.0, monitor.dpi.1, rectangle(monitor.rect)));
                *note.renderer.borrow_mut() = Some(render::Renderer::new(hwnd, mode)?);
                let target = drop_target::new(id);
                let registered = RegisterDragDrop(hwnd, &target);
                log.event(
                    "drop_register",
                    format!("id={} result={}", id, quoted(win_result(&registered))),
                );
                registered?;
                *note.drop_target.borrow_mut() = Some(target);
                if let Some(renderer) = note.renderer.borrow().as_ref() {
                    renderer.draw(hwnd, opacity, &log)?;
                }
            }
            b.show(true);
            CONTROL.store(b.control.get().0 as isize, Ordering::Release);
            let _ = ready.send(b.control.get().0 as isize);
            if INTERRUPTED.load(Ordering::Acquire) {
                b.request(EXIT);
            }
            let mut msg = MSG::default();
            loop {
                let got = GetMessageW(&mut msg, None, 0, 0).0;
                if got == -1 {
                    return Err(windows::core::Error::from_win32());
                }
                if got == 0 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            log.event("message_loop_exit", format!("code={}", msg.wParam.0));
            if msg.wParam.0 != 0 {
                return Err(E_FAIL.into());
            }
            Ok(())
        })();
        b.cleanup();
        BOARD.with(|slot| *slot.borrow_mut() = None);
        OleUninitialize();
        log.event("ole_uninitialize", "completed=true");
        let _ = SetThreadDpiAwarenessContext(previous_dpi);
        log.result("board_exit", &result);
        result
    }
}

unsafe extern "system" fn console_handler(event: u32) -> BOOL {
    if event == CTRL_C_EVENT || event == CTRL_BREAK_EVENT {
        INTERRUPTED.store(true, Ordering::Release);
        let hwnd = CONTROL.load(Ordering::Acquire);
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), QUIT, WPARAM(0), LPARAM(0));
            }
        }
        BOOL(1)
    } else {
        BOOL(0)
    }
}

pub(super) fn run() -> Result<(), String> {
    let options = Options::parse()?;
    let mut file =
        File::create(&options.log).map_err(|e| format!("{}: {e}", options.log.display()))?;
    eprintln!(
        "ref_board_probe {:?}; log: {}\nCtrl+Shift+Alt+Z: menu, X: view/move, C: hide/show, T: reapply topmost. Ctrl+C: exit.",
        options.mode,
        options.log.display()
    );
    let (tx, rx) = mpsc::channel::<String>();
    let log = Trace {
        start: Instant::now(),
        tx,
    };
    let writer = thread::Builder::new()
        .name("probe-log".into())
        .spawn(move || -> std::io::Result<()> {
            for line in rx {
                writeln!(file, "{line}")?;
                file.flush()?;
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;
    unsafe {
        SetConsoleCtrlHandler(Some(console_handler), true).map_err(|e| win_error(&e))?;
    }
    let (ready_tx, ready_rx) = mpsc::channel();
    let board_log = log.clone();
    let (done_tx, done_rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("ref-board-probe".into())
        .spawn(move || {
            let result =
                unsafe { board_thread(options.mode, options.show_topmost, board_log, ready_tx) }
                    .map_err(|e| win_error(&e));
            let _ = done_tx.send(());
            result
        })
        .map_err(|e| e.to_string())?;
    if let Ok(raw) = ready_rx.recv() {
        let mut sequence = 0;
        loop {
            match done_rx.recv_timeout(Duration::from_secs(1)) {
                Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    sequence += 1;
                    let sent_ms = log.start.elapsed().as_millis() as isize;
                    let posted = unsafe {
                        PostMessageW(
                            Some(HWND(raw as *mut _)),
                            PING,
                            WPARAM(sequence),
                            LPARAM(sent_ms),
                        )
                    };
                    log.event(
                        "heartbeat_post",
                        format!(
                            "sequence={} sent_ms={} result={}",
                            sequence,
                            sent_ms,
                            quoted(win_result(&posted))
                        ),
                    );
                    if INTERRUPTED.load(Ordering::Acquire) {
                        unsafe {
                            let _ =
                                PostMessageW(Some(HWND(raw as *mut _)), QUIT, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            }
        }
    }
    let result = worker
        .join()
        .map_err(|_| "board thread panicked".to_owned())?;
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(console_handler), false);
    }
    log.event(
        "shutdown",
        format!(
            "interrupted={} result={}",
            INTERRUPTED.load(Ordering::Acquire),
            quoted(format!("{result:?}"))
        ),
    );
    drop(log);
    let written = writer
        .join()
        .map_err(|_| "log thread panicked".to_owned())?;
    written.map_err(|e| format!("log write: {e}"))?;
    result
}
