//! A single board-thread-owned, nonactivating GDI notice. No renderer dependency.
use super::geometry::{Point, Rect};
use super::notice_input::{self, Input, Presses};
use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::{Rc, Weak},
    sync::OnceLock,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{COLORREF, GetLastError, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const HIDE_TIMER: usize = 1;
const HOOK_TIMER: usize = 2;
const HOOK_POLL_MS: u32 = 250;
const MOUSE_RELEASED: u32 = WM_APP + 1;
const HIDE_NOTICE: usize = 1;
const REMOVE_HOOK: usize = 2;

// Discovery only: WindowState owns the Rc. The hook never touches WindowState,
// NoticeWindow, host or engine, including while those are borrowed by USER32 callers.
thread_local! {
    static MOUSE_OWNER: RefCell<Weak<MouseHook>> = const { RefCell::new(Weak::new()) };
}

struct MouseHook {
    hwnd: Cell<HWND>,
    presses: Cell<Presses>,
    handle: Cell<Option<HHOOK>>,
    unhook: Box<dyn Fn(HHOOK) -> windows::core::Result<()>>,
    callback_error: Cell<Option<HookError>>,
}
#[derive(Clone, Copy)]
enum HookError {
    Post(i32),
    Panic,
}
impl MouseHook {
    fn notice_down(self: &Rc<Self>, message: u32) {
        let decision = notice_input::transition(self.presses.get(), Input::NoticeDown(message));
        self.presses.set(decision.presses);
        if !decision.install || self.handle.get().is_some() {
            return;
        }
        MOUSE_OWNER.with(|slot| *slot.borrow_mut() = Rc::downgrade(self));
        // No RefCell borrow or exclusive state reference crosses either API.
        match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0) } {
            Ok(handle) => {
                self.handle.set(Some(handle));
                // A release/teardown may have reentered during installation.
                self.remove_if_idle();
                if self.handle.get().is_some() {
                    if unsafe { SetTimer(Some(self.hwnd.get()), HOOK_TIMER, HOOK_POLL_MS, None) }
                        == 0
                    {
                        crate::logger::log(format!(
                            "[RefBoard] {}",
                            win32_error("SetTimer notice hook")
                        ));
                        // Without the bounded reconciliation lifetime, do not
                        // leave an input hook running. No retry/fallback hook.
                        self.stop();
                    }
                    self.remove_if_idle();
                }
            }
            Err(error) => {
                crate::logger::log(format!(
                    "[RefBoard] {}",
                    api_error("SetWindowsHookExW notice", error)
                ));
                self.stop();
            }
        }
    }
    fn remove_if_idle(&self) -> bool {
        if self.presses.get() == Presses::Idle {
            self.stop()
        } else {
            false
        }
    }
    fn finish_release(&self, hide_notice: bool, remove_hook: bool) -> bool {
        self.report_callback_error();
        if hide_notice {
            unsafe {
                hide(self.hwnd.get());
            }
        }
        remove_hook && self.remove_if_idle()
    }
    fn notice_up(&self, message: u32) {
        let decision = notice_input::transition(self.presses.get(), Input::NoticeUp(message));
        self.presses.set(decision.presses);
        self.finish_release(decision.hide, decision.uninstall);
    }
    fn reconcile(&self) {
        self.report_callback_error();
        if self.handle.get().is_none() {
            return;
        }
        let mut physical = 0;
        for (bit, key) in [
            (notice_input::LEFT, VK_LBUTTON),
            (notice_input::RIGHT, VK_RBUTTON),
            (notice_input::MIDDLE, VK_MBUTTON),
        ] {
            if unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0 {
                physical |= bit;
            }
        }
        let down = notice_input::logical_buttons_from_physical(
            physical,
            unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0,
        );
        let decision = notice_input::transition(self.presses.get(), Input::Reconcile { down });
        self.presses.set(decision.presses);
        if self.finish_release(decision.hide, decision.uninstall) {
            crate::logger::log(
                "[RefBoard] notice mouse hook removed after button-state reconciliation",
            );
        }
    }
    fn report_callback_error(&self) {
        // Logging is only on the normal message/teardown path, never in WH_MOUSE_LL.
        match self.callback_error.take() {
            Some(HookError::Post(code)) => crate::logger::log(format!(
                "[RefBoard] PostMessageW notice release: HRESULT=0x{:08x}",
                code as u32
            )),
            Some(HookError::Panic) => crate::logger::log("[RefBoard] notice mouse hook panicked"),
            None => {}
        }
    }
    fn stop(&self) -> bool {
        let decision = notice_input::transition(self.presses.get(), Input::Stop);
        self.presses.set(decision.presses);
        MOUSE_OWNER.with(|slot| {
            let ours = std::ptr::eq(slot.borrow().as_ptr(), self);
            if ours {
                *slot.borrow_mut() = Weak::new();
            }
        });
        let handle = self.handle.take();
        unsafe {
            let _ = KillTimer(Some(self.hwnd.get()), HOOK_TIMER);
        }
        let removed = if let Some(handle) = handle {
            match (self.unhook)(handle) {
                Ok(()) => true,
                Err(error) => {
                    crate::logger::log(format!(
                        "[RefBoard] {}",
                        api_error("UnhookWindowsHookEx notice", error)
                    ));
                    false
                }
            }
        } else {
            false
        };
        self.report_callback_error();
        removed
    }
}

fn hook_message(owner: &MouseHook, message: u32, post: impl FnOnce(usize)) -> bool {
    let decision = notice_input::transition(owner.presses.get(), Input::Hook(message));
    owner.presses.set(decision.presses);
    let flags =
        usize::from(decision.hide) * HIDE_NOTICE | usize::from(decision.uninstall) * REMOVE_HOOK;
    if flags != 0 {
        post(flags);
    }
    decision.swallow
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let owner = MOUSE_OWNER.with(|slot| slot.borrow().upgrade());
            owner.is_some_and(|owner| {
                hook_message(&owner, wparam.0 as u32, |flags| {
                    if let Err(error) = unsafe {
                        PostMessageW(
                            Some(owner.hwnd.get()),
                            MOUSE_RELEASED,
                            WPARAM(flags),
                            LPARAM(0),
                        )
                    } {
                        owner
                            .callback_error
                            .set(Some(HookError::Post(error.code().0)));
                    }
                })
            })
        }));
        match result {
            Ok(true) => return LRESULT(1),
            Ok(false) => {}
            Err(_) => MOUSE_OWNER.with(|slot| {
                if let Some(owner) = slot.borrow().upgrade() {
                    owner.callback_error.set(Some(HookError::Panic));
                }
            }),
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

struct WindowState {
    mouse: Rc<MouseHook>,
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
        Self::new_with_unhook(
            on_panic,
            Box::new(|handle| unsafe { UnhookWindowsHookEx(handle) }),
        )
    }
    fn new_with_unhook(
        on_panic: Rc<dyn Fn()>,
        unhook: Box<dyn Fn(HHOOK) -> windows::core::Result<()>>,
    ) -> Result<Self, String> {
        register_class()?;
        let state = WindowStateOwner(Box::into_raw(Box::new(WindowState {
            mouse: Rc::new(MouseHook {
                hwnd: Cell::new(HWND::default()),
                presses: Cell::new(Presses::Idle),
                handle: Cell::new(None),
                unhook,
                callback_error: Cell::new(None),
            }),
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
            (&(*window.state.0).mouse).hwnd.set(hwnd);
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
            // Round up only at the USER32 millisecond boundary, so a fractional
            // lifetime cannot fire early and require another full timer period.
            let millis = (lifetime.as_secs_f64() * 1000.0)
                .ceil()
                .clamp(1.0, f64::from(u32::MAX)) as u32;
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
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            ) {
                crate::logger::log(format!(
                    "[RefBoard] {}",
                    api_error("SetWindowPos notice keep_on_top", error)
                ));
            }
        }
    }
}

impl Drop for NoticeWindow {
    fn drop(&mut self) {
        // Detach before destroying, including the rare DestroyWindow failure.
        // Teardown messages then use DefWindowProc only; state is freed by its
        // owner field after this method, once no callback can see the pointer.
        unsafe {
            let mouse = (*self.state.0).mouse.clone();
            mouse.stop();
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
        let _ = KillTimer(Some(hwnd), HIDE_TIMER);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

unsafe fn paint(hwnd: HWND, state: *mut WindowState) {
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

    #[test]
    fn notice_window_button_up_hides_and_unhooks_without_hook_delivery() {
        let panicked = Rc::new(Cell::new(false));
        for (down, up) in [
            (WM_LBUTTONDOWN, WM_LBUTTONUP),
            (WM_RBUTTONDOWN, WM_RBUTTONUP),
            (WM_MBUTTONDOWN, WM_MBUTTONUP),
        ] {
            let unhooks = Rc::new(Cell::new(0));
            let count = unhooks.clone();
            let callback = panicked.clone();
            let window = NoticeWindow::new_with_unhook(
                Rc::new(move || callback.set(true)),
                Box::new(move |_| {
                    count.set(count.get() + 1);
                    Ok(())
                }),
            )
            .unwrap();
            let mouse = unsafe { (*window.state.0).mouse.clone() };
            // Prime accepted DOWN without installing a real global hook. Deliver
            // UP to the real WndProc, as queued input preceding hook installation.
            mouse
                .presses
                .set(notice_input::transition(Presses::Idle, Input::NoticeDown(down)).presses);
            mouse.handle.set(Some(HHOOK(1 as *mut _)));
            show_zero_area(&window);
            assert_eq!(send(&window, up, 0), LRESULT(0));
            assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
            assert_eq!(mouse.presses.get(), Presses::Idle);
            assert!(mouse.handle.get().is_none());
            assert_eq!(unhooks.get(), 1);
            // A duplicate queued UP after dismissal cannot affect a new notice.
            show_zero_area(&window);
            assert_eq!(send(&window, up, 0), LRESULT(0));
            assert!(unsafe { IsWindowVisible(window.hwnd) }.as_bool());
            assert!(!hook_message(&mouse, up, |_| panic!(
                "duplicate UP must not post"
            )));
            assert_eq!(unhooks.get(), 1);
            drop(window);
            assert_eq!(unhooks.get(), 1);
        }
        assert!(!panicked.get());
    }

    #[test]
    fn notice_destroy_unhooks_once_through_substituted_api() {
        let unhooks = Rc::new(Cell::new(0));
        let count = unhooks.clone();
        let window = NoticeWindow::new_with_unhook(
            Rc::new(|| {}),
            Box::new(move |_| {
                count.set(count.get() + 1);
                Ok(())
            }),
        )
        .unwrap();
        let mouse = unsafe { (*window.state.0).mouse.clone() };
        mouse
            .presses
            .set(Presses::BeforeRelease(notice_input::RIGHT));
        // Sentinel is observed only by the substituted unhook closure. No real
        // hook is installed, and no input/focus/foreground operation is sent.
        mouse.handle.set(Some(HHOOK(1 as *mut _)));
        drop(window);
        assert_eq!(unhooks.get(), 1);
        assert_eq!(mouse.presses.get(), Presses::Idle);
        assert!(mouse.handle.get().is_none());
        mouse.stop();
        assert_eq!(
            unhooks.get(),
            1,
            "teardown and repeated cleanup cannot unhook twice"
        );
    }

    #[test]
    fn notice_release_post_hides_and_expiry_preserves_owned_buttons_without_capture() {
        let panicked = Rc::new(Cell::new(false));
        let callback = panicked.clone();
        let window = NoticeWindow::new(Rc::new(move || callback.set(true))).unwrap();
        assert_eq!(
            send(&window, WM_MOUSEACTIVATE, 0),
            LRESULT(MA_NOACTIVATE as isize)
        );
        let mouse = unsafe { (*window.state.0).mouse.clone() };
        // Never install a real hook or send desktop input. Prime through the
        // same pure transitions used by the native DOWN adapter.
        mouse.presses.set(
            notice_input::transition(Presses::Idle, Input::NoticeDown(WM_RBUTTONDOWN)).presses,
        );
        mouse.presses.set(
            notice_input::transition(mouse.presses.get(), Input::NoticeDown(WM_LBUTTONDOWN))
                .presses,
        );
        show_zero_area(&window);
        assert!(hook_message(&mouse, WM_LBUTTONUP, |flags| {
            assert_eq!(flags, HIDE_NOTICE);
            assert!(unsafe { IsWindowVisible(window.hwnd) }.as_bool());
            send(&window, MOUSE_RELEASED, flags);
        }));
        assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        assert!(hook_message(&mouse, WM_RBUTTONUP, |flags| {
            assert_eq!(flags, REMOVE_HOOK);
            send(&window, MOUSE_RELEASED, flags);
        }));
        assert_eq!(mouse.presses.get(), Presses::Idle);

        mouse.presses.set(
            notice_input::transition(Presses::Idle, Input::NoticeDown(WM_MBUTTONDOWN)).presses,
        );
        let pending = mouse.presses.get();
        show_zero_area(&window);
        unsafe {
            (*window.state.0).expires = Instant::now();
        }
        send(&window, WM_TIMER, HIDE_TIMER);
        assert!(!unsafe { IsWindowVisible(window.hwnd) }.as_bool());
        assert_eq!(mouse.presses.get(), pending);
        assert!(hook_message(&mouse, WM_MBUTTONUP, |flags| {
            assert_eq!(flags, HIDE_NOTICE | REMOVE_HOOK);
            // A new press before the posted cleanup must survive that cleanup.
            mouse.presses.set(
                notice_input::transition(mouse.presses.get(), Input::NoticeDown(WM_RBUTTONDOWN))
                    .presses,
            );
            send(&window, MOUSE_RELEASED, flags);
            assert_ne!(mouse.presses.get(), Presses::Idle);
        }));
        drop(window);
        assert_eq!(
            mouse.presses.get(),
            Presses::Idle,
            "teardown retires outstanding input"
        );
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
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
                let mouse = (*state).mouse.clone();
                mouse.notice_down(message);
                LRESULT(0)
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
                let mouse = (*state).mouse.clone();
                mouse.notice_up(message);
                LRESULT(0)
            }
            MOUSE_RELEASED => {
                let mouse = (*state).mouse.clone();
                mouse.finish_release(wparam.0 & HIDE_NOTICE != 0, wparam.0 & REMOVE_HOOK != 0);
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == HIDE_TIMER => {
                if Instant::now() >= (*state).expires {
                    // Expiry does not retire the hook: held releases remain ours.
                    hide(hwnd);
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == HOOK_TIMER => {
                let mouse = (*state).mouse.clone();
                mouse.reconcile();
                LRESULT(0)
            }
            WM_CLOSE => {
                hide(hwnd);
                LRESULT(0)
            }
            WM_NCDESTROY => {
                let mouse = (*state).mouse.clone();
                mouse.stop();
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
