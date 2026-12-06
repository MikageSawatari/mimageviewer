//! Board-thread GDI overlay host. The reducer owns the capture session and
//! selection. Callbacks only enqueue physical input facts; they must not drive
//! or destroy this host inline from a window procedure.
use super::{
    capture_input::{self, InputLifetime},
    capture_overlay_paint::{PaintOp, PaintPlan, PixelRect, Target, selection_damage},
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

/// A selected GDI bitmap and its DC. Static top-down DIBs are owned per monitor;
/// compatible paint buffers exist only for rcPaint and are dropped after paint.
struct Bitmap {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}
impl Bitmap {
    fn compatible(reference: HDC, width: i32, height: i32) -> Result<Self, String> {
        // PaintPlan excludes empty rectangles before allocating either object.
        let mut bitmap = Self {
            dc: unsafe { CreateCompatibleDC(Some(reference)) },
            bitmap: HBITMAP::default(),
            previous: HGDIOBJ::default(),
        };
        if bitmap.dc.0.is_null() {
            return Err(last_error("CreateCompatibleDC capture paint"));
        }
        bitmap.bitmap = unsafe { CreateCompatibleBitmap(reference, width, height) };
        if bitmap.bitmap.0.is_null() {
            return Err(last_error("CreateCompatibleBitmap capture paint"));
        }
        let previous = unsafe { SelectObject(bitmap.dc, bitmap.bitmap.into()) };
        if previous.0.is_null() || previous.0 as isize == -1 {
            return Err(last_error("SelectObject capture paint buffer"));
        }
        bitmap.previous = previous;
        Ok(bitmap)
    }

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
            let (rect, previous) = unsafe {
                let state = &*window.state.0;
                (state.rect, state.selection.replace(selection))
            };
            for damage in selection_damage(rect, previous, selection) {
                if !unsafe { InvalidateRect(Some(window.hwnd), Some(&native_rect(damage)), false) }
                    .as_bool()
                {
                    let error = last_error("InvalidateRect capture selection");
                    crate::logger::log(format!("[RefBoard] {error}"));
                    let callback = unsafe { (&(*window.state.0).callback).clone() };
                    callback(CaptureOverlayEvent::Failed(error));
                    break;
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

fn native_rect(rect: PixelRect) -> RECT {
    RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

fn paint(hwnd: HWND, state: &State) -> Result<(), String> {
    let paint = Paint::begin(hwnd);
    if paint.dc.0.is_null() {
        return Err(last_error("BeginPaint capture"));
    }
    let damage = paint.info.rcPaint;
    let Some(plan) = PaintPlan::new(
        state.rect,
        state.selection.get(),
        PixelRect {
            left: damage.left,
            top: damage.top,
            right: damage.right,
            bottom: damage.bottom,
        },
    ) else {
        return Ok(());
    };
    compose(paint.dc, &state.bitmap, &plan)
}

/// Shared by WM_PAINT and memory-DC tests. The destination is only written by
/// the final Present operation after all buffer composition has succeeded.
fn compose(destination_dc: HDC, original: &Bitmap, plan: &PaintPlan) -> Result<(), String> {
    // Only one transient rcPaint-sized bitmap. No intermediate black/dark/frame
    // writes reach the redirected window surface, including the initial paint.
    let buffer = Bitmap::compatible(destination_dc, plan.area.width(), plan.area.height())?;
    for operation in plan.operations() {
        let destination = match operation.target() {
            Target::Buffer => buffer.dc,
            Target::Window => destination_dc,
        };
        unsafe {
            match operation {
                PaintOp::Clear => {
                    if FillRect(
                        destination,
                        &native_rect(plan.buffer_rect()),
                        HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    ) == 0
                    {
                        return Err(last_error("FillRect capture paint buffer"));
                    }
                }
                PaintOp::Darken { source } => {
                    // Constant alpha ignores desktop alpha. Sample the original
                    // static DIB at the physical rcPaint origin, without scaling.
                    if !GdiAlphaBlend(
                        destination,
                        0,
                        0,
                        source.width(),
                        source.height(),
                        original.dc,
                        source.left,
                        source.top,
                        source.width(),
                        source.height(),
                        BLENDFUNCTION {
                            BlendOp: AC_SRC_OVER as u8,
                            BlendFlags: 0,
                            SourceConstantAlpha: 150,
                            AlphaFormat: 0,
                        },
                    )
                    .as_bool()
                    {
                        return Err(last_error("GdiAlphaBlend capture paint buffer"));
                    }
                }
                PaintOp::Selection {
                    source,
                    destination: rect,
                } => {
                    BitBlt(
                        destination,
                        rect.left,
                        rect.top,
                        rect.width(),
                        rect.height(),
                        Some(original.dc),
                        source.left,
                        source.top,
                        SRCCOPY,
                    )
                    .map_err(|e| api("BitBlt capture selection buffer", e))?;
                }
                PaintOp::Outline { rect } => {
                    if FrameRect(
                        destination,
                        &native_rect(rect),
                        HBRUSH(GetStockObject(WHITE_BRUSH).0),
                    ) == 0
                    {
                        return Err(last_error("FrameRect capture selection buffer"));
                    }
                }
                PaintOp::Present { destination: rect } => {
                    BitBlt(
                        destination,
                        rect.left,
                        rect.top,
                        rect.width(),
                        rect.height(),
                        Some(buffer.dc),
                        0,
                        0,
                        SRCCOPY,
                    )
                    .map_err(|e| api("BitBlt capture completed paint", e))?;
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn output(background: bool) -> Output {
        Output {
            rect: CaptureRect {
                x: -20,
                y: -30,
                width: 12,
                height: 12,
            },
            bgra: (0..12u8)
                .flat_map(|y| {
                    (0..12u8).flat_map(move |x| {
                        if background {
                            [13, 17, 23, 255]
                        } else {
                            [20 + x, 40 + y, 60 + x + y, 255]
                        }
                    })
                })
                .collect(),
        }
    }
    fn selected_plan(paint: PixelRect) -> PaintPlan {
        PaintPlan::new(
            output(false).rect,
            Some(CaptureRect {
                x: -18,
                y: -28,
                width: 8,
                height: 8,
            }),
            paint,
        )
        .unwrap()
    }
    fn color(bitmap: &Bitmap, x: i32, y: i32) -> u32 {
        let value = unsafe { GetPixel(bitmap.dc, x, y) }.0;
        assert_ne!(value, u32::MAX, "GetPixel failed");
        value
    }

    #[test]
    fn buffered_paint_preserves_outside_pixels_and_samples_nonzero_damage_origin() {
        let original = Bitmap::new(&output(false)).unwrap();
        let destination = Bitmap::new(&output(true)).unwrap();
        let plan = selected_plan(PixelRect {
            left: 1,
            top: 1,
            right: 6,
            bottom: 6,
        });
        compose(destination.dc, &original, &plan).unwrap();
        assert_eq!(color(&destination, 7, 7), 23 | (17 << 8) | (13 << 16));
        assert_eq!(color(&destination, 4, 4), color(&original, 4, 4));
        assert_eq!(color(&destination, 2, 3), 0x00ff_ffff);
        let dark = color(&destination, 1, 1);
        let source = color(&original, 1, 1);
        for shift in [0, 8, 16] {
            let actual = ((dark >> shift) & 255) as i32;
            let expected = (((source >> shift) & 255) * 150 / 255) as i32;
            assert!((actual - expected).abs() <= 1);
        }
    }

    #[test]
    fn partial_buffer_paint_does_not_turn_the_damage_boundary_into_a_selection_frame() {
        let original = Bitmap::new(&output(false)).unwrap();
        let destination = Bitmap::new(&output(true)).unwrap();
        let plan = selected_plan(PixelRect {
            left: 4,
            top: 4,
            right: 7,
            bottom: 7,
        });
        compose(destination.dc, &original, &plan).unwrap();
        for y in 4..7 {
            for x in 4..7 {
                assert_eq!(color(&destination, x, y), color(&original, x, y));
            }
        }
        assert_eq!(color(&destination, 3, 4), 23 | (17 << 8) | (13 << 16));
    }

    #[test]
    fn composition_failure_does_not_publish_a_partially_drawn_buffer() {
        let invalid_source = Bitmap {
            dc: HDC::default(),
            bitmap: HBITMAP::default(),
            previous: HGDIOBJ::default(),
        };
        let destination = Bitmap::new(&output(true)).unwrap();
        let plan = selected_plan(PixelRect {
            left: 1,
            top: 1,
            right: 6,
            bottom: 6,
        });
        assert!(compose(destination.dc, &invalid_source, &plan).is_err());
        for y in 0..12 {
            for x in 0..12 {
                assert_eq!(color(&destination, x, y), 23 | (17 << 8) | (13 << 16));
            }
        }
    }
}
