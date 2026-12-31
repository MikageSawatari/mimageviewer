//! GDI owned popup and temporary Unicode EDIT. No reducer decisions here.
//! Callback data stays at its into_raw address until both HWNDs are detached.
use super::{
    board_thread::driver::Driver,
    geometry::Rect,
    memo::{self, Edit, LayoutCache},
};
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::{Rc, Weak},
    sync::OnceLock,
};
use windows::{
    Win32::{
        Foundation::{
            COLORREF, E_UNEXPECTED, GetLastError, HWND, LPARAM, LRESULT, RECT, SIZE, SetLastError,
            WIN32_ERROR, WPARAM,
        },
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::EM_SETLIMITTEXT,
            Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL},
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{Error, PCWSTR, Result, w},
};

struct Callbacks {
    driver: Weak<Driver>,
    edit: Option<Edit>,
    composing: Cell<bool>,
}
struct Font(HFONT);
impl Drop for Font {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            let _ = unsafe { DeleteObject(self.0.into()) };
        }
    }
}
struct State {
    callbacks: Rc<Callbacks>,
    font: Rc<Font>,
    layout: LayoutCache,
    line_height: i32,
    padding: i32,
}
struct Owner(*mut State);
impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            drop(Box::from_raw(self.0));
        }
    }
}
pub(super) struct MemoWindow {
    pub hwnd: HWND,
    child: Option<HWND>,
    state: Owner,
}
impl Drop for MemoWindow {
    fn drop(&mut self) {
        unsafe {
            if let Some(child) = self.child {
                let _ = RemoveWindowSubclass(child, Some(edit_proc), 1);
            }
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            if let Err(error) = DestroyWindow(self.hwnd) {
                crate::log!("[RefBoard] memo DestroyWindow: {error}");
            }
        }
    }
}
fn register() -> Result<()> {
    static CLASS: OnceLock<Result<()>> = OnceLock::new();
    CLASS
        .get_or_init(|| unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: GetModuleHandleW(None)?.into(),
                lpszClassName: w!("mImageViewer.RefBoard.Memo"),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                Err(Error::from_win32())
            } else {
                Ok(())
            }
        })
        .clone()
}
impl MemoWindow {
    pub fn new(owner: HWND, driver: Weak<Driver>, edit: Option<Edit>) -> Result<Self> {
        register()?;
        let state = Owner(Box::into_raw(Box::new(State {
            callbacks: Rc::new(Callbacks {
                driver,
                edit,
                composing: Cell::new(false),
            }),
            font: Rc::new(Font(HFONT::default())),
            layout: LayoutCache::default(),
            line_height: 1,
            padding: 1,
        })));
        let style = WS_EX_TOOLWINDOW
            | WS_EX_LAYERED
            | if edit.is_some() {
                WINDOW_EX_STYLE(0)
            } else {
                WS_EX_TRANSPARENT | WS_EX_NOACTIVATE
            };
        let hwnd = unsafe {
            CreateWindowExW(
                style,
                w!("mImageViewer.RefBoard.Memo"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                Some(owner),
                None,
                Some(GetModuleHandleW(None)?.into()),
                Some(state.0.cast()),
            )?
        };
        Ok(Self {
            hwnd,
            child: None,
            state,
        })
    }
    /// Recompute text only for a new (body,width,DPI) key, never merely x/y.
    pub fn sync(
        &mut self,
        text: &str,
        image: Rect,
        dpi: u32,
        opacity: f32,
        editor_work: Option<Rect>,
    ) -> Result<()> {
        let width = image.width as i32;
        let dpi = dpi.max(1);
        unsafe {
            let state = self.state.0;
            if (*state).layout.needs_measure(text, width, dpi) {
                if (*state)
                    .layout
                    .key
                    .as_ref()
                    .is_none_or(|old| old.dpi != dpi)
                {
                    let font = CreateFontW(
                        -((9.0 * f64::from(dpi) / 72.0).round().max(1.0) as i32),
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
                        return Err(Error::from_win32());
                    }
                    if let Some(child) = self.child {
                        SendMessageW(
                            child,
                            WM_SETFONT,
                            Some(WPARAM(font.0 as usize)),
                            Some(LPARAM(1)),
                        );
                    }
                    (*state).font = Rc::new(Font(font));
                }
                let dc = GetDC(Some(self.hwnd));
                if dc.0.is_null() {
                    return Err(Error::from_win32());
                }
                let old = SelectObject(dc, (&(*state).font).0.into());
                let mut metrics = TEXTMETRICW::default();
                let got = GetTextMetricsW(dc, &mut metrics).as_bool();
                (*state).line_height = metrics.tmHeight.max(1);
                (*state).padding = (4.0 * f64::from(dpi) / 96.0).round().max(1.0) as i32;
                let mut failed = false;
                (*state)
                    .layout
                    .update(text, width, dpi, (*state).padding, |s| {
                        let utf16: Vec<_> = s.encode_utf16().collect();
                        let mut size = SIZE::default();
                        if !utf16.is_empty()
                            && !GetTextExtentPoint32W(dc, &utf16, &mut size).as_bool()
                        {
                            failed = true;
                        }
                        size.cx
                    });
                SelectObject(dc, old);
                ReleaseDC(Some(self.hwnd), dc);
                if !got || failed {
                    return Err(Error::from_win32());
                }

                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
            let count = if let Some(edit) = (&(*state).callbacks).edit {
                edit.target.lines()
            } else {
                (*state).layout.lines.len()
            };
            let height = (*state).line_height * count as i32 + 2 * (*state).padding;
            let rect = match editor_work {
                Some(work) => memo::editor_rect(image, height, work),
                None => memo::rect(image, height),
            };
            SetLayeredWindowAttributes(
                self.hwnd,
                COLORREF(0),
                (opacity.clamp(0.1, 1.0) * 255.0).round() as u8,
                LWA_ALPHA,
            )?;
            SetWindowPos(
                self.hwnd,
                None,
                rect.x as i32,
                rect.y as i32,
                rect.width as i32,
                rect.height as i32,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            )?;
            if let Some(child) = self.child {
                SetWindowPos(
                    child,
                    None,
                    0,
                    0,
                    rect.width as i32,
                    rect.height as i32,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )?;
            }
        }
        Ok(())
    }
    pub fn show(&self) -> bool {
        unsafe {
            if !IsWindowVisible(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                return true;
            }
        }
        false
    }
    pub fn hide(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
    pub fn begin_editor(&mut self, text: &str) -> Result<()> {
        let text: Vec<_> = text.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let mut rect = RECT::default();
            GetClientRect(self.hwnd, &mut rect)?;
            let child = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                PCWSTR(text.as_ptr()),
                WS_CHILD
                    | WS_VISIBLE
                    | WINDOW_STYLE(match self.session().map(|edit| edit.target) {
                        Some(memo::Target::TextMark { .. }) => ES_AUTOHSCROLL as u32,
                        _ => (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
                    }),
                0,
                0,
                rect.right,
                rect.bottom,
                Some(self.hwnd),
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            self.child = Some(child);
            SendMessageW(
                child,
                EM_SETLIMITTEXT,
                Some(WPARAM(
                    self.session()
                        .map(|edit| edit.target.text_limit())
                        .unwrap_or(memo::TEXT_LIMIT),
                )),
                Some(LPARAM(0)),
            );
            SendMessageW(
                child,
                WM_SETFONT,
                Some(WPARAM((&(*self.state.0).font).0.0 as usize)),
                Some(LPARAM(1)),
            );
            if !SetWindowSubclass(child, Some(edit_proc), 1, self.state.0 as usize).as_bool() {
                return Err(Error::from_win32());
            }
            self.show();
            if !SetForegroundWindow(self.hwnd).as_bool() {
                crate::log!("[RefBoard] memo SetForegroundWindow rejected");
            }
            if let Err(error) = SetFocus(Some(child)) {
                crate::log!("[RefBoard] memo SetFocus: {error}");
            }
        }
        Ok(())
    }
    pub fn session(&self) -> Option<Edit> {
        unsafe { (&(*self.state.0).callbacks).edit }
    }
    pub fn text(&self) -> Result<String> {
        read_text(
            self.child.ok_or(E_UNEXPECTED)?,
            self.session().ok_or(E_UNEXPECTED)?.target,
        )
    }
}
fn read_text(hwnd: HWND, target: memo::Target) -> Result<String> {
    // Never a zero-size buffer. EDIT enforces the same bounded UTF-16 limit.
    let mut text = vec![0; target.text_limit() + 1];
    unsafe {
        SetLastError(WIN32_ERROR(0));
    }
    let len = unsafe { GetWindowTextW(hwnd, &mut text) }.max(0) as usize;
    if len == 0 && unsafe { GetLastError().0 } != 0 {
        return Err(Error::from_win32());
    }
    Ok(String::from_utf16_lossy(&text[..len]))
}
fn post(state: &Callbacks, text: Option<String>) {
    if let Some(edit) = state.edit
        && let Some(driver) = state.driver.upgrade()
    {
        driver.post_memo_finished(edit, text);
    }
}
fn post_read(state: &Callbacks, result: Result<String>) {
    match result {
        Ok(text) => post(state, Some(text)),
        Err(error) => {
            crate::log!("[RefBoard] memo read text: {error}");
            if let Some(edit) = state.edit
                && let Some(driver) = state.driver.upgrade()
            {
                driver.memo_failed(edit, &error.to_string());
            }
        }
    }
}
unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let state = unsafe { (&(*(data as *const State)).callbacks).clone() };
    match catch_unwind(AssertUnwindSafe(|| unsafe {
        match message {
            WM_IME_STARTCOMPOSITION => state.composing.set(true),
            WM_IME_ENDCOMPOSITION => state.composing.set(false),
            WM_CHAR
                if memo::consume_char(
                    state
                        .edit
                        .map(|edit| edit.target)
                        .unwrap_or(memo::Target::Memo),
                    wparam.0 as u32,
                    state.composing.get(),
                ) =>
            {
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                if let Some(commit) = memo::edit_key_for(
                    state
                        .edit
                        .map(|edit| edit.target)
                        .unwrap_or(memo::Target::Memo),
                    wparam.0 as u32,
                    GetKeyState(VK_CONTROL.0 as i32) < 0,
                    state.composing.get(),
                ) {
                    if commit {
                        post_read(
                            &state,
                            read_text(
                                hwnd,
                                state
                                    .edit
                                    .map(|edit| edit.target)
                                    .unwrap_or(memo::Target::Memo),
                            ),
                        );
                    } else {
                        post(&state, None);
                    }
                    return LRESULT(0);
                }
            }
            WM_KILLFOCUS => {
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                // Read only AFTER EDIT/IME default focus handling. Destruction
                // can enqueue this too; the reducer's session has already ended.
                post_read(
                    &state,
                    read_text(
                        hwnd,
                        state
                            .edit
                            .map(|edit| edit.target)
                            .unwrap_or(memo::Target::Memo),
                    ),
                );
                return result;
            }
            _ => {}
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    })) {
        Ok(result) => result,
        Err(_) => {
            crate::log!("[RefBoard] memo EDIT callback panic");
            if let Some(edit) = state.edit
                && let Some(driver) = state.driver.upgrade()
            {
                driver.memo_failed(edit, "memo EDIT callback panic");
            }
            LRESULT(0)
        }
    }
}
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let raw = unsafe {
        if message == WM_NCCREATE {
            let create = &*(lparam.0 as *const CREATESTRUCTW);
            SetLastError(WIN32_ERROR(0));
            if SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) == 0
                && GetLastError().0 != 0
            {
                {
                    let __log_arg_0 = &(GetLastError());
                    crate::log!("[RefBoard] memo window data: {:?}", __log_arg_0)
                };
                return LRESULT(0);
            }
        }
        GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State
    };
    let callbacks = unsafe { raw.as_ref().map(|state| state.callbacks.clone()) };
    match catch_unwind(AssertUnwindSafe(|| unsafe {
        match message {
            WM_CTLCOLOREDIT => {
                let dc = HDC(wparam.0 as *mut _);
                SetTextColor(dc, COLORREF(0xf5f5f5));
                SetBkColor(dc, COLORREF(0x2b2b2b));
                SetDCBrushColor(dc, COLORREF(0x2b2b2b));
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            WM_WINDOWPOSCHANGED => {
                if lparam.0 != 0 && (*(lparam.0 as *const WINDOWPOS)).flags.0 & SWP_NOZORDER.0 == 0
                {
                    if let Some(driver) =
                        callbacks.as_ref().and_then(|state| state.driver.upgrade())
                    {
                        driver.keep_notice_on_top();
                    }
                }
            }
            WM_MOUSEACTIVATE if callbacks.as_ref().is_none_or(|state| state.edit.is_none()) => {
                return LRESULT(MA_NOACTIVATE as isize);
            }
            WM_PAINT => {
                let _span = super::board_perf::Span::new(super::board_perf::Kind::MemoPaint);
                // No reference into registration data spans USER32/GDI. A
                // default procedure may pump a cancellation and destroy HWNDs.
                let snapshot = raw.as_ref().map(|state| {
                    (
                        state.font.clone(),
                        state.layout.lines.clone(),
                        state.layout.key.as_ref().map_or(1, |key| key.width),
                        state.padding,
                        state.line_height,
                    )
                });
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                if !dc.0.is_null() {
                    let brush = CreateSolidBrush(COLORREF(0x2b2b2b));
                    FillRect(dc, &paint.rcPaint, brush);
                    let _ = DeleteObject(brush.into());
                    if let Some((font, lines, width, padding, line_height)) = snapshot {
                        let old = SelectObject(dc, font.0.into());
                        SetBkMode(dc, TRANSPARENT);
                        SetTextColor(dc, COLORREF(0xf5f5f5));
                        for (i, line) in lines.iter().enumerate() {
                            if line.is_empty() {
                                continue;
                            }
                            let mut line: Vec<_> = line.encode_utf16().collect();
                            let top = padding + i as i32 * line_height;
                            let mut rect = RECT {
                                left: padding,
                                top,
                                right: width - padding,
                                bottom: top + line_height,
                            };
                            DrawTextW(dc, &mut line, &mut rect, DT_SINGLELINE | DT_NOPREFIX);
                        }
                        SelectObject(dc, old);
                    }
                }
                let _ = EndPaint(hwnd, &paint);
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_CLOSE => return LRESULT(0),
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    })) {
        Ok(result) => result,
        Err(_) => {
            crate::log!("[RefBoard] memo callback panic");
            if let Some(driver) = callbacks.as_ref().and_then(|state| state.driver.upgrade()) {
                if let Some(edit) = callbacks.as_ref().and_then(|state| state.edit) {
                    driver.memo_failed(edit, "memo callback panic");
                } else {
                    driver.fail();
                }
            }
            LRESULT(0)
        }
    }
}
