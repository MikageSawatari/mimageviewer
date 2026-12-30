//! A single board-thread-owned, nonactivating GDI notice. No renderer dependency.
use super::geometry::{Point, Rect};
use super::notice_input::{self, TimerAction};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::OnceLock,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{COLORREF, GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
            },
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const HIDE_TIMER: usize = 1;

struct WindowState {
    recorded: u8,
    text: Vec<u16>,
    font: HFONT,
    dpi: u32,
    expires: Instant,
    on_panic: Rc<dyn Fn()>,
    #[cfg(test)]
    paint_calls: usize,
}

impl Drop for WindowState {
    fn drop(&mut self) {
        if !self.font.0.is_null() {
            let _ = unsafe { DeleteObject(self.font.into()) };
        }
    }
}

pub(crate) struct NoticeWindow {
    hwnd: HWND,
    state: WindowStateOwner,
}

/// Own the allocation without reborrowing/moving a Box after registering its
/// pointer with USER32. NoticeWindow detaches and destroys the HWND first.
struct WindowStateOwner(*mut WindowState);
impl Drop for WindowStateOwner {
    fn drop(&mut self) {
        // This is the sole Box reconstruction, also covering creation failure
        // before a NoticeWindow takes ownership of this guard.
        unsafe {
            drop(Box::from_raw(self.0));
        }
    }
}

fn win32_error(operation: &str) -> String {
    format!("{operation}: GetLastError={}", unsafe { GetLastError().0 })
}

fn api_error(operation: &str, error: windows::core::Error) -> String {
    format!(
        "{operation}: HRESULT=0x{:08x}: {error}",
        error.code().0 as u32
    )
}

fn scaled(value: i32, dpi: u32) -> i32 {
    (f64::from(value) * f64::from(dpi.max(96)) / 96.0).round() as i32
}

/// USER32 must never receive an empty slice's dangling pointer, even with a
/// zero character count. Share the boundary for measurement and painting.
unsafe fn draw_text(dc: HDC, text: &mut [u16], rect: &mut RECT, format: DRAW_TEXT_FORMAT) -> i32 {
    if text.is_empty() {
        return 0;
    }
    unsafe { DrawTextW(dc, text, rect, format) }
}

fn register_class() -> Result<(), String> {
    static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| unsafe {
            let module = GetModuleHandleW(None)
                .map_err(|error| api_error("GetModuleHandleW notice", error))?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: module.into(),
                lpszClassName: w!("mImageViewer.RefBoardNotice"),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(win32_error("RegisterClassW notice"));
            }
            Ok(())
        })
        .clone()
}

impl NoticeWindow {
    pub(crate) fn new(on_panic: Rc<dyn Fn()>) -> Result<Self, String> {
        register_class()?;
        let state = WindowStateOwner(Box::into_raw(Box::new(WindowState {
            recorded: 0,
            text: Vec::new(),
            font: HFONT::default(),
            dpi: 96,
            expires: Instant::now(),
            on_panic,
            #[cfg(test)]
            paint_calls: 0,
        })));
        let hwnd = unsafe {
            let module = GetModuleHandleW(None)
                .map_err(|error| api_error("GetModuleHandleW notice", error))?;
            CreateWindowExW(
                WINDOW_EX_STYLE(super::notices::NOTICE_EXTENDED_STYLE),
                w!("mImageViewer.RefBoardNotice"),
                w!("付箋ボード"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(module.into()),
                Some(state.0.cast()),
            )
            .map_err(|error| api_error("CreateWindowExW notice", error))?
        };
        let window = Self { hwnd, state };
        unsafe {
            SetLayeredWindowAttributes(hwnd, COLORREF(0), super::notices::NOTICE_ALPHA, LWA_ALPHA)
                .map_err(|error| api_error("SetLayeredWindowAttributes notice", error))?;
        }
        Ok(window)
    }

    /// `anchor` is beside a shown item or on the cursor monitor, chosen by the host.
    /// The host supplies fresh monitor geometry; all placement stays inside its work area.
    pub(crate) fn show(
        &mut self,
        text: &str,
        anchor: Point,
        work_area: Rect,
        dpi: u32,
        lifetime: Duration,
    ) -> Result<(), String> {
        let _timing = super::board_perf::Span::new(super::board_perf::Kind::NoticeShow);
        if !work_area.is_valid() || !anchor.x.is_finite() || !anchor.y.is_finite() {
            return Err("invalid notice monitor geometry".into());
        }
        unsafe {
            let state = self.state.0;
            let font = CreateFontW(
                -scaled(14, dpi),
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Yu Gothic UI"),
            );
            if font.0.is_null() {
                return Err(win32_error("CreateFontW notice"));
            }
            if !(*state).font.0.is_null() {
                let _ = DeleteObject((*state).font.into());
            }
            (*state).font = font;
            (*state).dpi = dpi.max(96);
            (*state).text = text.encode_utf16().collect();
            let margin = scaled(16, dpi);
            let width = scaled(480, dpi).min(work_area.width.floor() as i32).max(1);
            let dc = GetDC(Some(self.hwnd));
            if dc.0.is_null() {
                return Err(win32_error("GetDC notice"));
            }
            let old = SelectObject(dc, font.into());
            let mut measured = RECT {
                left: 0,
                top: 0,
                right: (width - 2 * margin).max(1),
                bottom: 0,
            };
            let measured_height = draw_text(
                dc,
                &mut (*state).text,
                &mut measured,
                DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT,
            );
            let measure_error = (measured_height == 0 && !(*state).text.is_empty())
                .then(|| win32_error("DrawTextW measure notice"));
            SelectObject(dc, old);
            ReleaseDC(Some(self.hwnd), dc);
            if let Some(error) = measure_error {
                return Err(error);
            }
            let height = (measured_height + 2 * margin)
                .min(work_area.height.floor() as i32)
                .max(1);
            let x = anchor.x.clamp(
                work_area.x,
                (work_area.x + work_area.width - f64::from(width)).max(work_area.x),
            );
            let y = anchor.y.clamp(
                work_area.y,
                (work_area.y + work_area.height - f64::from(height)).max(work_area.y),
            );
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x.round() as i32,
                y.round() as i32,
                width,
                height,
                SWP_NOACTIVATE,
            )
            .map_err(|error| api_error("SetWindowPos notice", error))?;
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            if !InvalidateRect(Some(self.hwnd), None, false).as_bool() {
                let error = win32_error("InvalidateRect notice");
                self.hide();
                return Err(error);
            }
            // Replacing an existing timer resets its lifetime for the latest text.
            // An already queued WM_TIMER from the previous notice cannot hide it.
            (*state).expires = Instant::now() + lifetime;
            let millis = notice_input::timer_millis(lifetime);
            if SetTimer(Some(self.hwnd), HIDE_TIMER, millis, None) == 0 {
                let error = win32_error("SetTimer notice");
                self.hide();
                return Err(error);
            }
        }
        Ok(())
    }

    pub(crate) fn hide(&self) {
        unsafe {
            hide(self.hwnd);
        }
    }

    pub(crate) fn keep_on_top(&self) {
        unsafe {
            if !IsWindowVisible(self.hwnd).as_bool() {
                return;
            }
            if let Err(error) = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SET_WINDOW_POS_FLAGS(super::pointer_feedback::REASSERT_FLAGS),
            ) {
                crate::logger::log(format!(
                    "[RefBoard] {}",
                    api_error("SetWindowPos notice keep_on_top", error)
                ));
            }
        }
    }
    pub(crate) fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }
}

impl Drop for NoticeWindow {
    fn drop(&mut self) {
        // Detach before destroying, including the rare DestroyWindow failure.
        // Teardown messages then use DefWindowProc only; state is freed by its
        // owner field after this method, once no callback can see the pointer.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
        }
        if let Err(error) = unsafe { DestroyWindow(self.hwnd) } {
            crate::logger::log(format!(
                "[RefBoard] {}",
                api_error("DestroyWindow notice", error)
            ));
        }
    }
}

unsafe fn hide(hwnd: HWND) {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState;
        if !state.is_null() {
            (*state).recorded = 0;
        }
        let _ = KillTimer(Some(hwnd), HIDE_TIMER);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn current_logical_buttons() -> u8 {
    let mut physical = 0;
    for (bit, key) in [
        (notice_input::LEFT, VK_LBUTTON),
        (notice_input::RIGHT, VK_RBUTTON),
        (notice_input::MIDDLE, VK_MBUTTON),
        (notice_input::X1, VK_XBUTTON1),
        (notice_input::X2, VK_XBUTTON2),
    ] {
        if unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0 {
            physical |= bit;
        }
    }
    notice_input::logical_buttons_from_physical(
        physical,
        unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0,
    )
}

/// Execute the timer decision through the same boundary in WndProc and tests.
/// Values are snapshots: no WindowState reference crosses a native call.
fn handle_hide_timer(
    expires: Instant,
    recorded: u8,
    now: impl FnOnce() -> Instant,
    buttons: impl FnOnce() -> u8,
    set_timer: impl FnOnce(u32) -> Result<(), String>,
    hide_notice: impl FnOnce(),
    log: impl FnOnce(mimageviewer_safe_log::SafeText),
) {
    let now = now();
    let down = if now >= expires { buttons() } else { 0 };
    match notice_input::timer_action(now, expires, recorded, down) {
        TimerAction::Hide => hide_notice(),
        TimerAction::Rearm(millis) | TimerAction::Recheck(millis) => {
            if let Err(error) = set_timer(millis) {
                log(crate::safe_format!("[RefBoard] {error}"));
                hide_notice();
            }
        }
    }
}

unsafe fn paint(hwnd: HWND, state: *mut WindowState) {
    let _timing = super::board_perf::Span::new(super::board_perf::Kind::NoticePaint);
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        if dc.0.is_null() {
            crate::logger::log(format!("[RefBoard] {}", win32_error("BeginPaint notice")));
            return;
        }
        let mut client = RECT::default();
        let result = (|| -> Result<(), String> {
            GetClientRect(hwnd, &mut client)
                .map_err(|error| api_error("GetClientRect notice", error))?;
            let brush = CreateSolidBrush(COLORREF(0x002b2b2b));
            if brush.0.is_null() {
                return Err(win32_error("CreateSolidBrush notice"));
            }
            let filled = FillRect(dc, &client, brush);
            let fill_error = (filled == 0).then(|| win32_error("FillRect notice"));
            let _ = DeleteObject(brush.into());
            if let Some(error) = fill_error {
                return Err(error);
            }
            let old = SelectObject(dc, (*state).font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00f5f5f5));
            let margin = scaled(16, (*state).dpi);
            let mut rect = RECT {
                left: margin,
                top: margin,
                right: client.right - margin,
                bottom: client.bottom - margin,
            };
            let drawn = draw_text(
                dc,
                &mut (*state).text,
                &mut rect,
                DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            #[cfg(test)]
            {
                (*state).paint_calls += 1;
            }
            let draw_error =
                (drawn == 0 && !(*state).text.is_empty()).then(|| win32_error("DrawTextW notice"));
            SelectObject(dc, old);
            if let Some(error) = draw_error {
                return Err(error);
            }
            Ok(())
        })();
        let _ = EndPaint(hwnd, &ps);
        if let Err(error) = result {
            crate::logger::log(format!("[RefBoard] {error}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// WS_VISIBLE with zero client/window area exercises real visibility and
    /// messages without showing pixels, changing foreground, or sending input.
    fn show_zero_area(window: &NoticeWindow) {
        unsafe {
            SetWindowPos(
                window.hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            )
            .unwrap();
            let mut rect = RECT::default();
            GetWindowRect(window.hwnd, &mut rect).unwrap();
            assert_eq!(rect.right - rect.left, 0);
            assert_eq!(rect.bottom - rect.top, 0);
            assert!(IsWindowVisible(window.hwnd).as_bool());
        }
    }
    fn send(window: &NoticeWindow, message: u32, value: usize) -> LRESULT {
        unsafe { SendMessageW(window.hwnd, message, Some(WPARAM(value)), Some(LPARAM(0))) }
    }

    fn timer_window(recorded: u8, expires: Instant) -> NoticeWindow {
        let window = NoticeWindow::new(Rc::new(|| {})).unwrap();
        unsafe {
            (*window.state.0).recorded = recorded;
            (*window.state.0).expires = expires;
            // Register a real timer only to verify existing hide() removes it.
            // No message pump, waiting, desktop input, or timing assertion.
            assert_ne!(SetTimer(Some(window.hwnd), HIDE_TIMER, 60_000, None), 0);
        }
        show_zero_area(&window);
        window
    }

    #[test]
    fn hide_timer_rearms_latest_deadline_without_hiding() {
        let start = Instant::now();
        let old_deadline = start + Duration::from_millis(2900);
        let window = timer_window(notice_input::LEFT, old_deadline);
        // New notice replaces the deadline before the old queued WM_TIMER runs.
        unsafe {
            (*window.state.0).expires = start + Duration::from_secs(5);
        }
        let millis = Cell::new(0);
        handle_hide_timer(
            unsafe { (*window.state.0).expires },
            unsafe { (*window.state.0).recorded },
            || old_deadline,
            || panic!("before deadline must not query physical input"),
            |value| {
                millis.set(value);
                Ok(())
            },
            || panic!("Rearm must not hide"),
            |_| panic!("successful timer must not log an error"),
        );
        assert_eq!(millis.get(), 2100);
        assert!(unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        assert_eq!(unsafe { (*window.state.0).recorded }, notice_input::LEFT);
    }

    #[test]
    fn hide_timer_rechecks_held_buttons_without_clearing_record() {
        let expires = Instant::now();
        let recorded = notice_input::LEFT | notice_input::RIGHT;
        let window = timer_window(recorded, expires);
        let millis = Cell::new(0);
        let reads = Cell::new(0);
        handle_hide_timer(
            unsafe { (*window.state.0).expires },
            unsafe { (*window.state.0).recorded },
            || expires + Duration::from_millis(1),
            || {
                reads.set(reads.get() + 1);
                notice_input::RIGHT
            },
            |value| {
                millis.set(value);
                Ok(())
            },
            || panic!("Recheck must not hide"),
            |_| panic!("successful timer must not log an error"),
        );
        assert_eq!(millis.get(), 100);
        assert_eq!(reads.get(), 1);
        assert!(unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        assert_eq!(unsafe { (*window.state.0).recorded }, recorded);
    }

    #[test]
    fn hide_timer_hides_clears_record_and_stops_timer_after_release() {
        let expires = Instant::now();
        let window = timer_window(notice_input::LEFT, expires);
        let hides = Cell::new(0);
        handle_hide_timer(
            unsafe { (*window.state.0).expires },
            unsafe { (*window.state.0).recorded },
            || expires,
            || 0,
            |_| panic!("released buttons must not rearm the timer"),
            || {
                hides.set(hides.get() + 1);
                unsafe {
                    hide(window.hwnd);
                }
            },
            |_| panic!("hide must not log a timer error"),
        );
        assert_eq!(hides.get(), 1);
        assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        assert_eq!(unsafe { (*window.state.0).recorded }, 0);
        // KillTimer succeeds only if the timer still exists. This also cleans
        // up if a regression forgets to stop it; no elapsed-time test is needed.
        assert!(unsafe { KillTimer(Some(window.hwnd), HIDE_TIMER) }.is_err());
    }

    #[test]
    fn hide_timer_set_timer_failure_logs_and_hides() {
        use std::cell::RefCell;
        let expires = Instant::now();
        // Both rearming paths use the same failure handling.
        for (now, down, expected_ms) in [
            (expires - Duration::from_millis(1), 0, 1),
            (expires, notice_input::LEFT, 100),
        ] {
            let window = timer_window(notice_input::LEFT, expires);
            let events = RefCell::new(Vec::new());
            handle_hide_timer(
                unsafe { (*window.state.0).expires },
                unsafe { (*window.state.0).recorded },
                || now,
                || down,
                |millis| {
                    events.borrow_mut().push(format!("set:{millis}"));
                    Err("SetTimer notice: injected failure".into())
                },
                || {
                    events.borrow_mut().push("hide".into());
                    unsafe {
                        hide(window.hwnd);
                    }
                },
                |message| events.borrow_mut().push(message.into_string()),
            );
            assert_eq!(
                *events.borrow(),
                vec![
                    format!("set:{expected_ms}"),
                    crate::safe_format!(
                        "[RefBoard] {}",
                        String::from("SetTimer notice: injected failure")
                    )
                    .into_string(),
                    "hide".into(),
                ]
            );
            assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
            assert_eq!(unsafe { (*window.state.0).recorded }, 0);
            assert!(unsafe { KillTimer(Some(window.hwnd), HIDE_TIMER) }.is_err());
        }
    }

    #[test]
    fn notice_window_buttons_record_down_and_hide_on_up_without_activation() {
        let panicked = Rc::new(Cell::new(false));
        let callback = panicked.clone();
        let window = NoticeWindow::new(Rc::new(move || callback.set(true))).unwrap();
        assert_eq!(
            send(&window, WM_MOUSEACTIVATE, 0),
            LRESULT(MA_NOACTIVATE as isize)
        );
        for (down, up, wparam, button, result) in [
            (WM_LBUTTONDOWN, WM_LBUTTONUP, 0, notice_input::LEFT, 0),
            (WM_RBUTTONDOWN, WM_RBUTTONUP, 0, notice_input::RIGHT, 0),
            (WM_MBUTTONDOWN, WM_MBUTTONUP, 0, notice_input::MIDDLE, 0),
            (WM_XBUTTONDOWN, WM_XBUTTONUP, 1 << 16, notice_input::X1, 1),
            (WM_XBUTTONDOWN, WM_XBUTTONUP, 2 << 16, notice_input::X2, 1),
        ] {
            show_zero_area(&window);
            assert_eq!(send(&window, down, wparam), LRESULT(result));
            assert!(unsafe { IsWindowVisible(window.hwnd) }.as_bool());
            assert_eq!(unsafe { (*window.state.0).recorded }, button);
            // Immediate paired messages, with no clock wait or desktop input.
            assert_eq!(send(&window, up, wparam), LRESULT(result));
            assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
            assert_eq!(unsafe { (*window.state.0).recorded }, 0);
            // UP without a recorded DOWN must also dismiss.
            show_zero_area(&window);
            assert_eq!(send(&window, up, wparam), LRESULT(result));
            assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        }
        show_zero_area(&window);
        send(&window, WM_LBUTTONDOWN, 0);
        send(&window, WM_RBUTTONDOWN, 0);
        assert_eq!(
            unsafe { (*window.state.0).recorded },
            notice_input::LEFT | notice_input::RIGHT
        );
        send(&window, WM_LBUTTONUP, 0);
        assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        assert_eq!(unsafe { (*window.state.0).recorded }, 0);
        drop(window);
        assert!(!panicked.get());
    }

    #[test]
    fn hidden_notice_window_paints_empty_text_synchronously() {
        let panicked = Rc::new(Cell::new(false));
        let callback = panicked.clone();
        let window = NoticeWindow::new(Rc::new(move || callback.set(true))).unwrap();
        let state = window.state.0;
        assert!(unsafe { (*state).text.is_empty() });
        assert_eq!(
            unsafe { GetWindowLongPtrW(window.hwnd, GWLP_USERDATA) } as *mut WindowState,
            state
        );
        assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        let before = unsafe { (*state).paint_calls };
        // A hidden HWND need not have an update region. SendMessageW directly
        // enters its real WM_PAINT handler on this owning test thread, without
        // a message loop, window visibility, focus changes, or timing waits.
        let result =
            unsafe { SendMessageW(window.hwnd, WM_PAINT, Some(WPARAM(0)), Some(LPARAM(0))) };
        assert_eq!(result, LRESULT(0));
        assert_eq!(unsafe { (*state).paint_calls }, before + 1);
        assert!(!panicked.get());
        assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        drop(window);
        assert!(!panicked.get());
        assert_eq!(
            Rc::strong_count(&panicked),
            1,
            "the state and its callback were freed exactly once"
        );
    }

    struct MemoryDc(HDC);
    impl Drop for MemoryDc {
        fn drop(&mut self) {
            let _ = unsafe { DeleteDC(self.0) };
        }
    }

    #[test]
    fn draw_text_empty_and_nonempty_buffers_on_memory_dc() {
        let dc = unsafe { CreateCompatibleDC(None) };
        assert!(!dc.0.is_null());
        let dc = MemoryDc(dc);
        for format in [DT_NOPREFIX, DT_NOPREFIX | DT_CALCRECT] {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 200,
                bottom: 100,
            };
            let original = rect;
            assert_eq!(unsafe { draw_text(dc.0, &mut [], &mut rect, format) }, 0);
            assert_eq!(
                rect, original,
                "empty text does not reach USER32 or change the rectangle"
            );
        }
        // Measure only: the compatible DC's default 1x1 bitmap suffices and
        // neither test needs any screen or offscreen drawing bitmap allocation.
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 200,
            bottom: 0,
        };
        let mut text: Vec<u16> = "Notice".encode_utf16().collect();
        assert!(unsafe { draw_text(dc.0, &mut text, &mut rect, DT_NOPREFIX | DT_CALCRECT) } > 0);
        assert!(rect.bottom > rect.top);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let outcome = catch_unwind(AssertUnwindSafe(|| unsafe {
        if message == WM_NCCREATE {
            let create = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState;
        if state.is_null() {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        match message {
            WM_PAINT => {
                paint(hwnd, state);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_LBUTTONUP
            | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
                if let Some(decision) =
                    notice_input::button_message((*state).recorded, message, wparam.0)
                {
                    (*state).recorded = decision.recorded;
                    if decision.hide {
                        hide(hwnd);
                    }
                }
                // Do not generate WM_CONTEXTMENU. X button messages require TRUE.
                LRESULT(if matches!(message, WM_XBUTTONDOWN | WM_XBUTTONUP) {
                    1
                } else {
                    0
                })
            }
            WM_TIMER if wparam.0 == HIDE_TIMER => {
                handle_hide_timer(
                    (*state).expires,
                    (*state).recorded,
                    Instant::now,
                    current_logical_buttons,
                    |millis| {
                        if SetTimer(Some(hwnd), HIDE_TIMER, millis, None) == 0 {
                            Err(win32_error("SetTimer notice"))
                        } else {
                            Ok(())
                        }
                    },
                    || hide(hwnd),
                    crate::logger::write,
                );
                LRESULT(0)
            }
            WM_CLOSE => {
                hide(hwnd);
                LRESULT(0)
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }));
    match outcome {
        Ok(result) => result,
        Err(_) => {
            crate::logger::log("[RefBoard] notice window callback panicked");
            // Drop the raw-state access before invoking the driver's terminal route;
            // it may synchronously destroy this HWND and its state.
            let callback = unsafe {
                let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowState;
                (!state.is_null()).then(|| (*state).on_panic.clone())
            };
            if let Some(callback) = callback {
                let _ = catch_unwind(AssertUnwindSafe(|| callback()));
            }
            LRESULT(0)
        }
    }
}
