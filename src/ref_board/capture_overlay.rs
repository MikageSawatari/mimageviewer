//! Board-thread GDI overlay host. The reducer owns the capture session and
//! selection. Callbacks only enqueue physical input facts; they must not drive
//! or destroy this host inline from a window procedure.
use super::{
    capture_input::{self, InputLifetime},
    capture_pixels::{CapturePoint, CaptureRect, Desktop, Output},
};
use std::{
    cell::Cell,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::{Arc, OnceLock},
};
use windows::{
    Win32::{
        Foundation::{
            GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, SetLastError, WIN32_ERROR, WPARAM,
        },
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{GetCapture, GetFocus, ReleaseCapture, SetCapture, SetFocus},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

pub(super) use super::capture_input::Fact as CaptureOverlayEvent;
type Callback = Rc<dyn Fn(CaptureOverlayEvent)>;

fn api(operation: &str, error: windows::core::Error) -> String {
    format!(
        "{operation}: HRESULT=0x{:08x}: {error}",
        error.code().0 as u32
    )
}
fn last_error(operation: &str) -> String {
    format!("{operation}: GetLastError={}", unsafe { GetLastError().0 })
}

/// One static, top-down bitmap per monitor. No second darkened pixel copy.
struct Bitmap {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}
impl Bitmap {
    fn new(output: &Output) -> Result<Self, String> {
        // Desktop::validate has already checked the whole batch before any
        // native allocation. The sum of these DIBs is at most 256 MiB.
        let mut bitmap = Self {
            dc: unsafe { CreateCompatibleDC(None) },
            bitmap: HBITMAP::default(),
            previous: HGDIOBJ::default(),
        };
        if bitmap.dc.0.is_null() {
            return Err(last_error("CreateCompatibleDC capture"));
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: output.rect.width as i32,
                biHeight: -(output.rect.height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        bitmap.bitmap =
            unsafe { CreateDIBSection(Some(bitmap.dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
                .map_err(|e| api("CreateDIBSection capture", e))?;
        if bits.is_null() {
            return Err("capture DIB data is null".into());
        }
        let previous = unsafe { SelectObject(bitmap.dc, bitmap.bitmap.into()) };
        if previous.0.is_null() || previous.0 as isize == -1 {
            return Err(last_error("SelectObject capture bitmap"));
        }
        bitmap.previous = previous;
        unsafe {
            std::ptr::copy_nonoverlapping(
                output.bgra.as_ptr(),
                bits.cast::<u8>(),
                output.bgra.len(),
            )
        };
        Ok(bitmap)
    }
}
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            if !self.bitmap.0.is_null() {
                if !self.previous.0.is_null() {
                    SelectObject(self.dc, self.previous);
                }
                let _ = DeleteObject(self.bitmap.into());
            }
            if !self.dc.0.is_null() {
                let _ = DeleteDC(self.dc);
            }
        }
    }
}

struct State {
    output: usize,
    rect: CaptureRect,
    bitmap: Bitmap,
    callback: Callback,
    selection: Cell<Option<CaptureRect>>,
    /// One shared native lease across every monitor window in this overlay.
    input: Rc<Cell<InputLifetime>>,
    input_finished: Rc<dyn Fn()>,
}
struct Owner(*mut State);
impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            drop(Box::from_raw(self.0));
        }
    }
}
struct Window {
    hwnd: HWND,
    state: Owner,
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            // Detach first: ReleaseCapture/DestroyWindow may synchronously send
            // window messages. The allocation stays at its into_raw address.
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
            if let Err(e) = DestroyWindow(self.hwnd) {
                crate::logger::log(format!("[RefBoard] {}", api("DestroyWindow capture", e)));
            }
        }
    }
}

pub(super) struct CaptureOverlay {
    windows: Vec<Window>,
    input: Rc<Cell<InputLifetime>>,
}

fn register() -> Result<(), String> {
    static CLASS: OnceLock<Result<(), String>> = OnceLock::new();
    CLASS
        .get_or_init(|| unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: GetModuleHandleW(None)
                    .map_err(|e| api("GetModuleHandleW capture", e))?
                    .into(),
                lpszClassName: w!("mImageViewer.RefBoard.Capture"),
                hCursor: LoadCursorW(None, IDC_CROSS).map_err(|e| api("LoadCursorW capture", e))?,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                Err(last_error("RegisterClassW capture"))
            } else {
                Ok(())
            }
        })
        .clone()
}

impl CaptureOverlay {
    pub fn show(
        desktop: Arc<Desktop>,
        callback: Box<dyn Fn(CaptureOverlayEvent)>,
        input_finished: Box<dyn Fn()>,
    ) -> Result<Self, String> {
        desktop.validate()?;
        register()?;
        let callback: Callback = Rc::from(callback);
        let input_finished: Rc<dyn Fn()> = Rc::from(input_finished);
        let input = Rc::new(Cell::new(InputLifetime::default()));
        let mut host = Self {
            windows: Vec::new(),
            input: input.clone(),
        };
        // Finish all static bitmap/window preparation before making any visible.
        for (output_index, output) in desktop.outputs.iter().enumerate() {
            let state = Owner(Box::into_raw(Box::new(State {
                output: output_index,
                rect: output.rect,
                bitmap: Bitmap::new(output)?,
                callback: callback.clone(),
                selection: Cell::new(None),
                input: input.clone(),
                input_finished: input_finished.clone(),
            })));
            let rect = output.rect;
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                    w!("mImageViewer.RefBoard.Capture"),
                    w!(""),
                    WS_POPUP,
                    rect.x,
                    rect.y,
                    rect.width as i32,
                    rect.height as i32,
                    None,
                    None,
                    Some(
                        GetModuleHandleW(None)
                            .map_err(|e| api("GetModuleHandleW capture", e))?
                            .into(),
                    ),
                    Some(state.0.cast()),
                )
            }
            .map_err(|e| api("CreateWindowExW capture", e))?;
            host.windows.push(Window { hwnd, state });
        }
        let mut cursor = POINT::default();
        let have_cursor = unsafe { GetCursorPos(&mut cursor) }.is_ok();
        let mut focus = host.windows[0].hwnd;
        for window in &host.windows {
            unsafe {
                let rect = (*window.state.0).rect;
                if have_cursor
                    && cursor.x >= rect.x
                    && cursor.y >= rect.y
                    && i64::from(cursor.x) < rect.right()
                    && i64::from(cursor.y) < rect.bottom()
                {
                    focus = window.hwnd;
                }
                SetWindowPos(
                    window.hwnd,
                    Some(HWND_TOPMOST),
                    rect.x,
                    rect.y,
                    rect.width as i32,
                    rect.height as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
                .map_err(|e| api("SetWindowPos capture", e))?;
            }
        }
        unsafe {
            if !SetForegroundWindow(focus).as_bool() {
                return Err(last_error("SetForegroundWindow capture"));
            }
            // SetFocus returns the previous focus HWND, which may legitimately
            // be NULL. Verify the resulting owner instead of treating that
            // binding-level NULL return as a failure.
            let result = SetFocus(Some(focus));
            if GetFocus() != focus {
                return Err(match result {
                    Err(error) => api("SetFocus capture", error),
                    Ok(_) => "capture overlay did not receive keyboard focus".into(),
                });
            }
        }
        Ok(host)
    }

    /// Retire logical selection immediately; physical presses still own these
    /// HWNDs until their UPs. No USER32 calls/destruction under platform borrows.
    pub fn retire(&self) {
        self.input.set(self.input.get().retire());
    }
    pub fn disposable(&self) -> bool {
        self.input.get().disposable()
    }
    pub fn selecting(&self) -> bool {
        self.input.get().selecting()
    }

    /// Projection only. The reducer already chose/clamped this physical rect.
    pub fn set_selection(&self, selection: Option<CaptureRect>) {
        for window in &self.windows {
            unsafe {
                let state = &*window.state.0;
                if state.selection.replace(selection) != selection {
                    let _ = InvalidateRect(Some(window.hwnd), None, false);
                }
            }
        }
    }

    /// Accepted store replies may create/raise topmost items during selection.
    /// Use the existing native Z-order fact boundary; never transfer focus here.
    pub fn keep_on_top(&self) {
        for window in &self.windows {
            if let Err(error) = unsafe {
                SetWindowPos(
                    window.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            } {
                crate::logger::log(format!("[RefBoard] {}", api("capture Z order", error)));
                let callback = unsafe { (&(*window.state.0).callback).clone() };
                callback(CaptureOverlayEvent::Failed("capture Z order failed".into()));
            }
        }
    }
}

struct Paint {
    hwnd: HWND,
    info: PAINTSTRUCT,
    dc: HDC,
}
impl Paint {
    fn begin(hwnd: HWND) -> Self {
        let mut info = PAINTSTRUCT::default();
        let dc = unsafe { BeginPaint(hwnd, &mut info) };
        Self { hwnd, info, dc }
    }
}
impl Drop for Paint {
    fn drop(&mut self) {
        let _ = unsafe { EndPaint(self.hwnd, &self.info) };
    }
}

fn paint(hwnd: HWND, state: &State) -> Result<(), String> {
    let paint = Paint::begin(hwnd);
    if paint.dc.0.is_null() {
        return Err(last_error("BeginPaint capture"));
    }
    let rect = state.rect;
    let client = RECT {
        left: 0,
        top: 0,
        right: rect.width as i32,
        bottom: rect.height as i32,
    };
    unsafe {
        if FillRect(paint.dc, &client, HBRUSH(GetStockObject(BLACK_BRUSH).0)) == 0 {
            return Err(last_error("FillRect capture"));
        }
        // Constant alpha ignores desktop alpha. The only permanent pixel copy
        // is the prepared DIB; each paint darkens it over a black destination.
        if !GdiAlphaBlend(
            paint.dc,
            0,
            0,
            client.right,
            client.bottom,
            state.bitmap.dc,
            0,
            0,
            client.right,
            client.bottom,
            BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 150,
                AlphaFormat: 0,
            },
        )
        .as_bool()
        {
            return Err(last_error("GdiAlphaBlend capture"));
        }
        if let Some(selected) = state
            .selection
            .get()
            .and_then(|selection| rect.intersection(selection))
        {
            let x = (i64::from(selected.x) - i64::from(rect.x)) as i32;
            let y = (i64::from(selected.y) - i64::from(rect.y)) as i32;
            BitBlt(
                paint.dc,
                x,
                y,
                selected.width as i32,
                selected.height as i32,
                Some(state.bitmap.dc),
                x,
                y,
                SRCCOPY,
            )
            .map_err(|e| api("BitBlt capture selection", e))?;
            let outline = RECT {
                left: x,
                top: y,
                right: x + selected.width as i32,
                bottom: y + selected.height as i32,
            };
            if FrameRect(paint.dc, &outline, HBRUSH(GetStockObject(WHITE_BRUSH).0)) == 0 {
                return Err(last_error("FrameRect capture selection"));
            }
        }
    }
    Ok(())
}

fn pointer(hwnd: HWND, lparam: LPARAM) -> Result<CapturePoint, String> {
    // Use the message's signed client coordinates, preserving a queued press's
    // original anchor even if the pointer has moved before dispatch. Converting
    // from client space also preserves negative desktop monitor origins.
    let mut point = POINT {
        x: (lparam.0 as u16 as i16) as i32,
        y: ((lparam.0 >> 16) as u16 as i16) as i32,
    };
    if !unsafe { ClientToScreen(hwnd, &mut point) }.as_bool() {
        return Err(last_error("ClientToScreen capture"));
    }
    Ok(CapturePoint {
        x: point.x,
        y: point.y,
    })
}
fn emit(state: *mut State, event: CaptureOverlayEvent) {
    // No borrow of State is held across a caller callback/USER32 reentrancy.
    let callback = unsafe { (&(*state).callback).clone() };
    callback(event);
}
fn input_finished(state: *mut State) {
    let callback = unsafe { (&(*state).input_finished).clone() };
    callback();
}
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| unsafe {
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
        if state.is_null() {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        if let Some(input) = capture_input::pointer_message(message) {
            let step = input.step((&(*state).input).get());
            (&(*state).input).set(step.lifetime);
            if step.acquire {
                SetCapture(hwnd);
                if GetCapture() != hwnd {
                    let lifetime = (&(*state).input).get().capture_lost();
                    (&(*state).input).set(lifetime);
                    crate::logger::log("[RefBoard] capture SetCapture rejected");
                    emit(
                        state,
                        CaptureOverlayEvent::Failed("capture SetCapture rejected".into()),
                    );
                    if lifetime.disposable() {
                        input_finished(state);
                    }
                    return LRESULT(0);
                }
            }
            if step.dispatch {
                let point = if input.needs_point() {
                    pointer(hwnd, lparam)
                } else {
                    Ok(CapturePoint { x: 0, y: 0 })
                };
                match point {
                    Ok(point) => {
                        if let Some(fact) = input.fact((*state).output, point) {
                            emit(state, fact);
                        }
                    }
                    Err(error) => {
                        crate::logger::log(format!("[RefBoard] {error}"));
                        emit(state, CaptureOverlayEvent::Failed(error));
                    }
                }
            }
            // Clear held buttons first, so the synchronous capture-change
            // message for a normal release is not another logical cancellation.
            if step.release && GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            if step.completed {
                input_finished(state);
            }
            return LRESULT(0);
        }
        if let Some(fact) = capture_input::control_message(message, wparam.0) {
            emit(state, fact);
            return LRESULT(0);
        }
        match message {
            WM_PAINT => {
                if let Err(error) = paint(hwnd, &*state) {
                    crate::logger::log(format!("[RefBoard] {error}"));
                    emit(state, CaptureOverlayEvent::Failed(error));
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_CAPTURECHANGED => {
                let lifetime = (&(*state).input).get();
                if lifetime.held() {
                    let next = lifetime.capture_lost();
                    (&(*state).input).set(next);
                    if lifetime.selecting() {
                        emit(state, CaptureOverlayEvent::Cancel);
                    } else {
                        input_finished(state);
                    }
                }
                LRESULT(0)
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }));
    match result {
        Ok(result) => result,
        Err(_) => {
            crate::logger::log("[RefBoard] capture window callback panic");
            let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State };
            if !state.is_null() {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    emit(
                        state,
                        CaptureOverlayEvent::Failed("capture window callback panic".into()),
                    )
                }));
            }
            LRESULT(0)
        }
    }
}
