//! A single board-thread-owned, nonactivating GDI notice. No renderer dependency.
use super::geometry::{Point, Rect};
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
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const HIDE_TIMER: usize = 1;
const LIFETIME_MS: u32 = 8_000;

struct WindowState {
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
            (*state).expires = Instant::now() + Duration::from_millis(u64::from(LIFETIME_MS));
            if SetTimer(Some(self.hwnd), HIDE_TIMER, LIFETIME_MS, None) == 0 {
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
            log::error!("[RefBoard] {}", api_error("DestroyWindow notice", error));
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
            log::error!("[RefBoard] {}", win32_error("BeginPaint notice"));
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
            log::error!("[RefBoard] {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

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
            WM_TIMER if wparam.0 == HIDE_TIMER => {
                if Instant::now() >= (*state).expires {
                    hide(hwnd);
                }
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
            log::error!("[RefBoard] notice window callback panicked");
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
