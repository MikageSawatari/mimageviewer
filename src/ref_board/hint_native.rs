//! One board-thread GDI hint. No timers, capture, notice lifetime or input state.
use super::{
    board_state::{EdgeHint, Monitor},
    pointer_feedback,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::OnceLock,
};
use windows::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
    core::{Result, w},
};

struct State {
    text: Vec<u16>,
    font: HFONT,
    dpi: u32,
    width: i32,
    height: i32,
}
impl Drop for State {
    fn drop(&mut self) {
        if !self.font.0.is_null() {
            let _ = unsafe { DeleteObject(self.font.into()) };
        }
    }
}
struct StateOwner(*mut State);
impl Drop for StateOwner {
    fn drop(&mut self) {
        unsafe {
            drop(Box::from_raw(self.0));
        }
    }
}
pub(crate) struct HintWindow {
    hwnd: HWND,
    state: StateOwner,
}
fn register() -> Result<()> {
    static CLASS: OnceLock<Result<()>> = OnceLock::new();
    CLASS
        .get_or_init(|| unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: GetModuleHandleW(None)?.into(),
                lpszClassName: w!("mImageViewer.RefBoardHint"),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                Err(windows::core::Error::from_win32())
            } else {
                Ok(())
            }
        })
        .clone()
}
unsafe fn draw_text(dc: HDC, text: &mut [u16], rect: &mut RECT, flags: DRAW_TEXT_FORMAT) -> i32 {
    if text.is_empty() {
        0
    } else {
        unsafe { DrawTextW(dc, text, rect, flags) }
    }
}
impl HintWindow {
    pub(crate) fn new() -> Result<Self> {
        register()?;
        let state = StateOwner(Box::into_raw(Box::new(State {
            text: pointer_feedback::HINT_TEXT.encode_utf16().collect(),
            font: HFONT::default(),
            dpi: 0,
            width: 1,
            height: 1,
        })));
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(pointer_feedback::HINT_STYLE),
                w!("mImageViewer.RefBoardHint"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                Some(state.0.cast()),
            )?
        };
        let window = Self { hwnd, state };
        unsafe {
            SetLayeredWindowAttributes(hwnd, COLORREF(0), pointer_feedback::HINT_ALPHA, LWA_ALPHA)?;
        }
        Ok(window)
    }
    pub(crate) fn visible(&self) -> bool {
        unsafe { IsWindowVisible(self.hwnd).as_bool() }
    }
    pub(crate) fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
    pub(crate) fn keep_on_top(&self) {
        if self.visible() {
            if let Err(error) = unsafe {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SET_WINDOW_POS_FLAGS(pointer_feedback::REASSERT_FLAGS),
                )
            } {
                crate::logger::log(format!("[RefBoard] hint Z: {error}"));
            }
        }
    }
    pub(crate) fn show(&mut self, hint: &EdgeHint, monitor: &Monitor) -> Result<()> {
        if !monitor.work_area().is_valid() || !hint.point.x.is_finite() || !hint.point.y.is_finite()
        {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        unsafe {
            let state = self.state.0;
            let dpi = monitor.dpi.max(1);
            // Fixed text/font/measurement is cached until DPI actually changes.
            if (*state).dpi != dpi {
                let _timing = super::board_perf::Span::new(super::board_perf::Kind::HintMeasure);
                let font = CreateFontW(
                    -(14.0 * f64::from(dpi) / 96.0).round().max(1.0) as i32,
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
                    return Err(windows::core::Error::from_win32());
                }
                let dc = GetDC(Some(self.hwnd));
                if dc.0.is_null() {
                    let _ = DeleteObject(font.into());
                    return Err(windows::core::Error::from_win32());
                }
                let old = SelectObject(dc, font.into());
                let mut rect = RECT::default();
                let height = draw_text(
                    dc,
                    &mut (*state).text,
                    &mut rect,
                    DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT,
                );
                SelectObject(dc, old);
                ReleaseDC(Some(self.hwnd), dc);
                if height == 0 {
                    let _ = DeleteObject(font.into());
                    return Err(windows::core::Error::from_win32());
                }
                if !(*state).font.0.is_null() {
                    let _ = DeleteObject((*state).font.into());
                }
                (*state).font = font;
                (*state).dpi = dpi;
                let margin = (8.0 * f64::from(dpi) / 96.0).round().max(1.0) as i32;
                (*state).width = (rect.right - rect.left + 2 * margin).max(1);
                (*state).height = (height + 2 * margin).max(1);
            }
            let rect = pointer_feedback::hint_rect(
                hint.point,
                monitor.work_area(),
                (*state).width,
                (*state).height,
                dpi,
            );
            SetWindowPos(
                self.hwnd,
                None,
                rect.x.round() as i32,
                rect.y.round() as i32,
                rect.width.round().max(1.0) as i32,
                rect.height.round().max(1.0) as i32,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )?;
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            if !InvalidateRect(Some(self.hwnd), None, false).as_bool() {
                return Err(windows::core::Error::from_win32());
            }
        }
        Ok(())
    }
}
impl Drop for HintWindow {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
        }
        if let Err(error) = unsafe { DestroyWindow(self.hwnd) } {
            crate::logger::log(format!("[RefBoard] DestroyWindow hint: {error}"));
        }
        // StateOwner frees exactly once, after detaching even if destroy failed.
    }
}
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match catch_unwind(AssertUnwindSafe(|| unsafe {
        if message == WM_NCCREATE {
            let create = &*(lparam.0 as *const CREATESTRUCTW);
            SetLastError(WIN32_ERROR(0));
            if SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) == 0
                && GetLastError().0 != 0
            {
                return LRESULT(0);
            }
        }
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
        match message {
            WM_PAINT if !state.is_null() => {
                let _timing = super::board_perf::Span::new(super::board_perf::Kind::HintPaint);
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                if !dc.0.is_null() {
                    let mut rect = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rect);
                    FillRect(dc, &rect, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                    let old = SelectObject(dc, (*state).font.into());
                    SetTextColor(dc, COLORREF(0x00ffffff));
                    SetBkMode(dc, TRANSPARENT);
                    let height = draw_text(
                        dc,
                        &mut (*state).text,
                        &mut rect,
                        DT_SINGLELINE | DT_NOPREFIX | DT_CENTER | DT_VCENTER,
                    );
                    if height == 0 && !(&(*state).text).is_empty() {
                        crate::logger::log("[RefBoard] DrawTextW hint paint failed");
                    }
                    SelectObject(dc, old);
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    })) {
        Ok(result) => result,
        Err(_) => {
            crate::logger::log("[RefBoard] hint callback panic");
            LRESULT(0)
        }
    }
}
