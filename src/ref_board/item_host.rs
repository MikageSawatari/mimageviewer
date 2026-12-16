//! Windows executor for item_window operations. WndProc only reports facts to
//! Driver; it never borrows this host or owns a second gesture/view/z policy.
use super::*;
use crate::ref_board::{
    display_materials::MaterialStatus,
    display_pixels::DisplayPixels,
    draw_batch::{self, DirtyItems, Frame, Target, physical},
    geometry::{GripMetrics, ItemWindowGeometry, Point, Rect, WindowGeometry},
    item_input::{self, InputState, Message},
    item_render::{Device, ItemSurface, RenderScene, is_device_lost},
    item_window::{WindowModel, WindowOp, WindowStyle},
    memo_native::MemoWindow,
    window_order::{self, PairAfter, Part},
};
use std::{cell::Cell, collections::HashMap, rc::Weak};
use windows::{
    Win32::{
        Foundation::{COLORREF, E_UNEXPECTED, RECT, SetLastError, WIN32_ERROR},
        Graphics::Gdi::{ClientToScreen, ValidateRect},
        UI::{
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{
                GetCapture, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT,
                TrackMouseEvent, VK_CONTROL, VK_SHIFT,
            },
        },
    },
    core::{Error, Result as WinResult},
};

#[path = "item_drop.rs"]
mod item_drop;

struct WindowData {
    item: ItemId,
    driver: Weak<Driver>,
    capture: Cell<Option<CaptureToken>>,
    input: Cell<InputState>,
}
/// USER32 keeps this raw pointer for the registration period. Only this guard
/// reconstructs the Box, after ItemWindow detaches and destroys its HWND.
struct WindowDataOwner(*mut WindowData);
impl Drop for WindowDataOwner {
    fn drop(&mut self) {
        // Also frees the allocation when CreateWindowExW fails before the
        // guard is transferred into an ItemWindow.
        unsafe {
            drop(Box::from_raw(self.0));
        }
    }
}
struct ItemWindow {
    hwnd: HWND,
    data: WindowDataOwner,
    drop_target: Option<item_drop::Registration>,
}
impl Drop for ItemWindow {
    fn drop(&mut self) {
        // OLE releases its reference while HWND and its callback data are live.
        drop(self.drop_target.take());
        // A failed DestroyWindow must never leave a live HWND with a dangling
        // pointer. The data owner frees it only after detaching and this destroy
        // attempt, so teardown messages cannot observe released data.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
        }
        if let Err(error) = unsafe { DestroyWindow(self.hwnd) } {
            crate::logger::log(format!("[RefBoard] DestroyWindow: {error:?}"));
        }
    }
}
struct NativeItem {
    memo: Option<MemoWindow>,
    surface: ItemSurface,
    window: ItemWindow,
    applied: WindowGeometry,
    drawn_marks: Option<crate::ref_board::marks::DrawnMarks>,
}

pub(super) struct NativeItemHost {
    dirty: DirtyItems,
    editor: Option<MemoWindow>,
    model: WindowModel,
    windows: HashMap<ItemId, NativeItem>,
    device: Option<Device>,
    capture: Option<ItemId>,
    failure: Option<HostFailure>,
}
impl NativeItemHost {
    pub fn new() -> Self {
        Self {
            dirty: DirtyItems::default(),
            editor: None,
            model: WindowModel::default(),
            windows: HashMap::new(),
            device: None,
            capture: None,
            failure: None,
        }
    }
    fn record(&mut self, operation: &'static str, error: Error) {
        if self.failure.is_none() {
            self.failure = Some(HostFailure {
                kind: if is_device_lost(&error) {
                    RenderFailure::DeviceLost
                } else {
                    RenderFailure::Unavailable
                },
                operation,
                code: error.code().0,
            });
        }
    }
    fn run(&mut self, ops: Vec<WindowOp>, driver: Option<&Rc<Driver>>) {
        let timing = if crate::ref_board::board_perf::enabled()
            && ops.iter().any(|op| matches!(op, WindowOp::Create { .. }))
        {
            Some(crate::ref_board::board_perf::Span::new(
                crate::ref_board::board_perf::Kind::WindowCreateBatch,
            ))
        } else {
            None
        };
        let mut creates = 0_usize;
        let counter = if timing.is_some() {
            Some(&mut creates)
        } else {
            None
        };
        if let Err(error) = draw_batch::run(
            &mut Presentation {
                host: self,
                driver,
                creates: counter,
            },
            ops,
        ) {
            self.record("item window/render operation", error);
        }
        if let Some(timing) = timing {
            timing.finish(|| vec![("windows", creates.into())]);
        }
    }
    fn pair_window(&self, part: Part) -> Option<HWND> {
        match part {
            Part::Image(item) => self.windows.get(&item).map(|native| native.window.hwnd),
            Part::Memo(item) => self
                .editor
                .as_ref()
                .filter(|editor| editor.session().is_some_and(|edit| edit.item == item))
                .map(|editor| editor.hwnd)
                .or_else(|| self.windows.get(&item)?.memo.as_ref().map(|memo| memo.hwnd)),
        }
    }
    fn position_pair(&self, item: ItemId, after: PairAfter) -> WinResult<()> {
        for (part, after) in
            window_order::pair(item, after, self.pair_window(Part::Memo(item)).is_some())
        {
            let Some(hwnd) = self.pair_window(part) else {
                continue;
            };
            let after = match after {
                PairAfter::Window(part) => self.pair_window(part).ok_or(E_UNEXPECTED)?,
                PairAfter::Top => HWND_TOP,
                PairAfter::Topmost => HWND_TOPMOST,
                PairAfter::NormalBand => HWND_NOTOPMOST,
            };
            unsafe {
                SetWindowPos(
                    hwnd,
                    Some(after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                )?;
            }
        }
        Ok(())
    }
    fn restore_pair(&self, item: ItemId) -> WinResult<()> {
        let Some(after) = self.model.insertion(item) else {
            return Ok(());
        };
        self.position_pair(item, after.into())
    }
    fn memo_operation(&mut self, op: WindowOp, driver: Option<&Rc<Driver>>) -> WinResult<()> {
        match op {
            WindowOp::BeginMemo {
                edit,
                text,
                monitor,
            } => {
                let driver = driver.ok_or(E_UNEXPECTED)?;
                let result = (|| -> WinResult<()> {
                    let native = self.windows.get(&edit.item).ok_or(E_UNEXPECTED)?;
                    let shown = self.model.item(edit.item).ok_or(E_UNEXPECTED)?;
                    let mut editor =
                        MemoWindow::new(native.window.hwnd, Rc::downgrade(driver), Some(edit))?;
                    let dpi = match unsafe { GetDpiForWindow(native.window.hwnd) } {
                        0 => 96,
                        dpi => dpi,
                    };
                    let dpi = edit.target.editor_dpi(dpi, monitor.dpi);
                    editor.sync(
                        &text,
                        crate::ref_board::memo::editor_image(
                            edit.target,
                            native.applied.rect,
                            &shown.shown.view,
                            dpi,
                        ),
                        dpi,
                        shown.shown.view.opacity,
                        Some(monitor.work_area()),
                    )?;
                    if let Some(memo) = &native.memo {
                        memo.hide();
                    }
                    // Install owner before focus can synchronously send notifications.
                    self.editor = Some(editor);
                    self.editor.as_mut().unwrap().begin_editor(&text)?;
                    self.position_pair(edit.item, self.model.front_band().into())
                })();
                if let Err(error) = result {
                    crate::logger::log(format!("[RefBoard] memo editor: {error}"));
                    driver.memo_failed(edit, &error.to_string());
                }
            }
            WindowOp::ReadMemo(session) => {
                if let Some(driver) = driver {
                    let result: WinResult<String> = self
                        .editor
                        .as_ref()
                        .filter(|editor| {
                            editor.session().is_some_and(|edit| edit.session == session)
                        })
                        .ok_or(E_UNEXPECTED.into())
                        .and_then(MemoWindow::text);
                    // This bounded effect always returns a synchronous terminal
                    // result, ahead of any queued up. WndProc focus facts still post.
                    let event = match result {
                        Ok(text) => Event::MemoFinished {
                            session,
                            text: Some(text),
                        },
                        Err(error) => {
                            crate::logger::log(format!("[RefBoard] memo read text: {error}"));
                            Event::MemoFailed {
                                session,
                                error: error.to_string(),
                            }
                        }
                    };
                    driver.window_event(event);
                }
            }
            WindowOp::EndMemo(session) => {
                let item = self
                    .editor
                    .as_ref()
                    .and_then(|editor| editor.session())
                    .filter(|edit| edit.session == session)
                    .map(|edit| edit.item);
                if let Some(item) = item {
                    self.editor = None;
                    self.restore_pair(item)?;
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }
    fn draw(&mut self, frame: Frame) -> WinResult<()> {
        let editing = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.session().is_some_and(|edit| edit.item == frame.item));
        let native = self.windows.get_mut(&frame.item).ok_or(E_UNEXPECTED)?;
        let mut changed_pair = false;
        if frame.memo.is_empty() {
            changed_pair = native.memo.take().is_some();
        } else {
            if native.memo.is_none() {
                let driver = unsafe { (*native.window.data.0).driver.clone() };
                native.memo = Some(MemoWindow::new(native.window.hwnd, driver, None)?);
                changed_pair = true;
            }
            let memo = native.memo.as_mut().unwrap();
            memo.sync(
                &frame.memo,
                frame.window.rect,
                frame.dpi,
                frame.view.opacity,
                None,
            )?;
            if !editing && unsafe { IsWindowVisible(native.window.hwnd) }.as_bool() {
                changed_pair |= memo.show();
            } else {
                memo.hide();
            }
        }
        if let Some(editor) = self.editor.as_mut().filter(|_| editing) {
            // Query the same ScreenSource as creation; no saved/editor position.
            let driver = unsafe { (*native.window.data.0).driver.upgrade() }.ok_or(E_UNEXPECTED)?;
            let edit = editor.session().ok_or(E_UNEXPECTED)?;
            match driver.monitor_for_editor(edit, frame.window) {
                Ok(monitor) => {
                    let dpi = edit.target.editor_dpi(frame.dpi, monitor.dpi);
                    editor.sync(
                        &frame.memo,
                        crate::ref_board::memo::editor_image(
                            edit.target,
                            frame.window.rect,
                            &frame.view,
                            dpi,
                        ),
                        dpi,
                        frame.view.opacity,
                        Some(monitor.work_area()),
                    )?;
                }
                Err(error) => {
                    crate::logger::log(format!("[RefBoard] memo monitor: {error}"));
                    driver.memo_failed(editor.session().unwrap(), &error);
                }
            }
        }
        if changed_pair {
            self.restore_pair(frame.item)?;
        }

        let Some(native) = self.windows.get_mut(&frame.item) else {
            return Ok(());
        };
        let Some(device) = &mut self.device else {
            return Ok(());
        };
        let scene = RenderScene {
            image_hash: frame.image_hash,
            image_size: frame.image_size,
            marks: &frame.marks,
            mark_preview: frame.mark_preview.as_ref(),
            revision: frame.revision,
            toolbar: frame.toolbar,
            view: &frame.view,
            preview: frame.preview,
            border: frame.border,
            permanent_border: frame.permanent_border,
            status: frame.status,
            width: frame.window.rect.width as u32,
            height: frame.window.rect.height as u32,
            dpi: frame.dpi,
            grips: frame.grips,
        };
        native.drawn_marks = None;
        native.drawn_marks = Some(device.draw(&mut native.surface, scene)?);
        Ok(())
    }
    fn apply(&mut self, op: WindowOp, driver: Option<&Rc<Driver>>) -> WinResult<()> {
        match op {
            op @ (WindowOp::BeginMemo { .. } | WindowOp::ReadMemo(_) | WindowOp::EndMemo(_)) => {
                self.memo_operation(op, driver)?
            }
            WindowOp::Create {
                item,
                window,
                style,
                flash,
            } => {
                register_item_class()?;
                if self.device.is_none() {
                    self.device = Some(Device::new()?);
                }
                let driver = driver.ok_or(E_UNEXPECTED)?;
                let applied = physical(window);
                let module = unsafe { GetModuleHandleW(None) }?;
                let data = WindowDataOwner(Box::into_raw(Box::new(WindowData {
                    item,
                    driver: Rc::downgrade(driver),
                    capture: Cell::new(None),
                    input: Cell::new(InputState::default()),
                })));
                let hwnd = unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(style.extended_bits()),
                        w!("mImageViewer.RefBoard.Item"),
                        w!(""),
                        WS_POPUP,
                        applied.rect.x as i32,
                        applied.rect.y as i32,
                        applied.rect.width as i32,
                        applied.rect.height as i32,
                        None,
                        None,
                        Some(module.into()),
                        Some(data.0.cast()),
                    )
                }?;
                let mut window = ItemWindow {
                    hwnd,
                    data,
                    drop_target: None,
                };
                window.drop_target = Some(item_drop::Registration::new(hwnd, driver)?);
                if style.mode == OperationMode::ViewOnly {
                    unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) }?;
                }
                let surface = self.device.as_ref().unwrap().create_surface(
                    hwnd,
                    applied.rect.width as u32,
                    applied.rect.height as u32,
                    flash,
                )?;
                self.windows.insert(
                    item,
                    NativeItem {
                        memo: None,
                        drawn_marks: None,
                        surface,
                        window,
                        applied,
                    },
                );
            }
            WindowOp::Show(item) => {
                if let Some(native) = self.windows.get(&item) {
                    let _ = unsafe { ShowWindow(native.window.hwnd, SW_SHOWNOACTIVATE) };
                    if let Some(memo) = &native.memo {
                        if memo.show() {
                            self.restore_pair(item)?;
                        }
                    }
                }
            }
            WindowOp::Destroy(item) => {
                if self
                    .editor
                    .as_ref()
                    .is_some_and(|editor| editor.session().is_some_and(|edit| edit.item == item))
                {
                    self.editor = None;
                }
                if self.capture == Some(item) {
                    self.capture = None;
                }
                self.windows.remove(&item);
            }
            WindowOp::Position { item, after } => self.position_pair(item, after.into())?,
            WindowOp::Focus(item) => {
                if let Some(native) = self.windows.get(&item) {
                    if !unsafe { SetForegroundWindow(native.window.hwnd) }.as_bool() {
                        crate::logger::log(format!(
                            "[RefBoard] SetForegroundWindow item {item:?} failed"
                        ));
                    }
                    self.position_pair(item, self.model.front_band().into())?;
                }
            }
            WindowOp::NormalBand(item) => self.position_pair(item, PairAfter::NormalBand)?,
            WindowOp::SetWindow { item, window } => {
                if let Some(item) = self.windows.get_mut(&item) {
                    let applied = physical(window);
                    unsafe {
                        SetWindowPos(
                            item.window.hwnd,
                            None,
                            applied.rect.x as i32,
                            applied.rect.y as i32,
                            applied.rect.width as i32,
                            applied.rect.height as i32,
                            SWP_NOACTIVATE | SWP_NOZORDER,
                        )
                    }?;
                    item.applied = applied;
                }
            }
            WindowOp::Style { item, style } => {
                if let Some(item) = self.windows.get(&item) {
                    apply_style(item.window.hwnd, style)?;
                }
            }
            WindowOp::Redraw(_) => unreachable!("draw_batch owns redraw staging"),
            WindowOp::ReleaseMaterial(hash) => {
                if let Some(device) = &mut self.device {
                    device.release(hash);
                }
            }
            WindowOp::ClearMaterials => {
                if let Some(device) = &mut self.device {
                    device.clear_materials();
                }
            }
            WindowOp::AcquireCapture { item, token } => {
                if let Some(native) = self.windows.get(&item) {
                    unsafe {
                        (*native.window.data.0).capture.set(Some(token));
                    }
                    self.capture = Some(item);
                    unsafe {
                        SetCapture(native.window.hwnd);
                    }
                }
            }
            WindowOp::ReleaseCapture => {
                if let Some(item) = self.capture.take() {
                    if let Some(item) = self.windows.get(&item) {
                        // An unexpected WM_CAPTURECHANGED already ended ownership.
                        // Do not release a sibling/foreign window's capture.
                        if unsafe { (*item.window.data.0).capture.get() }.is_some()
                            && unsafe { GetCapture() } == item.window.hwnd
                        {
                            unsafe { ReleaseCapture() }?;
                        }
                        unsafe {
                            (*item.window.data.0).capture.set(None);
                        }
                    }
                }
            }
        }
        Ok(())
    }
    fn effect_with(&mut self, effect: &Effect, driver: Option<&Rc<Driver>>) {
        if matches!(effect, Effect::CloseAllItems | Effect::ResetRenderer) {
            self.editor = None;
            self.dirty.clear();
        }
        if matches!(effect, Effect::ResetRenderer) {
            self.device = None;
            return;
        }
        let ops = self.model.effect(effect);
        self.run(ops, driver);
    }
}
impl ItemWindowHost for NativeItemHost {
    fn redraw_items(&mut self) {
        for item in self.windows.keys() {
            self.dirty.mark(*item);
        }
    }
    fn has_pending_draws(&self) -> bool {
        self.dirty.is_dirty()
    }
    fn discard_draws(&mut self) {
        self.dirty.clear();
    }
    fn flush_draws(&mut self, driver: &Rc<Driver>) {
        if let Err(error) = draw_batch::flush(&mut Presentation {
            host: self,
            driver: Some(driver),
            creates: None,
        }) {
            self.record("item drawing batch", error);
        }
    }
    fn item_for_window(&self, hwnd: isize) -> Option<ItemId> {
        self.windows
            .iter()
            .find_map(|(item, native)| (native.window.hwnd.0 as isize == hwnd).then_some(*item))
    }
    fn effect(&mut self, effect: &Effect) {
        self.effect_with(effect, None);
    }
    fn execute(&mut self, effect: &Effect, driver: &Rc<Driver>) {
        self.effect_with(effect, Some(driver));
    }
    fn begin_memo(
        &mut self,
        edit: crate::ref_board::memo::Edit,
        text: String,
        monitor: Monitor,
        driver: &Rc<Driver>,
    ) {
        let ops = self.model.begin_memo(edit, text, monitor);
        self.run(ops, Some(driver));
    }
    fn take_failure(&mut self) -> Option<HostFailure> {
        self.failure.take()
    }
    fn loaded(&mut self, _: WorkspaceId, _: Ticket, rows: &[ItemRow]) {
        self.model.loaded(rows);
    }
    fn order(&mut self, items: &[ItemId]) {
        self.model.order(items);
    }
    fn hit_mark(&self, item: ItemId, point: Point, revision: u64) -> Option<usize> {
        let native = self.windows.get(&item)?;
        native.drawn_marks.as_ref()?.hit_revision(
            revision,
            Point {
                x: point.x - native.applied.rect.x,
                y: point.y - native.applied.rect.y,
            },
        )
    }
    fn maximum_bitmap_size(&self) -> u32 {
        self.device
            .as_ref()
            .map(Device::maximum_bitmap_size)
            .unwrap_or(8192)
    }
    fn material(&mut self, hash: ImageHash, status: MaterialStatus, image: Option<DisplayPixels>) {
        if let Some(image) = image
            && let Some(device) = &mut self.device
        {
            if let Err(error) = device.upload(hash, image) {
                self.record("display bitmap upload", error);
                return;
            }
        }
        let ops = self.model.material(hash, status);
        self.run(ops, None);
    }
    fn current_windows(&self) -> Vec<ItemWindowGeometry> {
        self.model
            .current_windows()
            .into_iter()
            .filter_map(|item| {
                self.windows
                    .get(&item.item)
                    .map(|native| ItemWindowGeometry {
                        item: item.item,
                        window: native.applied,
                    })
            })
            .collect()
    }
}

struct Presentation<'a> {
    host: &'a mut NativeItemHost,
    driver: Option<&'a Rc<Driver>>,
    creates: Option<&'a mut usize>,
}
impl Target for Presentation<'_> {
    type Error = Error;
    fn dirty(&mut self) -> &mut DirtyItems {
        &mut self.host.dirty
    }
    fn frame(&self, item: ItemId) -> Option<Frame> {
        let native = self.host.windows.get(&item)?;
        let dpi = match unsafe { GetDpiForWindow(native.window.hwnd) } {
            0 => 96,
            dpi => dpi,
        };
        let grips = self
            .driver
            .map(|driver| driver.grip_metrics(dpi))
            .unwrap_or_else(|| GripMetrics::assumed(dpi));
        let permanent = self.driver.is_none_or(|driver| driver.permanent_border());
        self.host
            .model
            .frame(item, native.applied, dpi, grips, permanent)
    }
    fn apply(&mut self, op: WindowOp) -> WinResult<()> {
        if matches!(&op, WindowOp::Create { .. })
            && let Some(count) = &mut self.creates
        {
            **count += 1;
        }
        self.host.apply(op, self.driver)
    }
    fn draw(&mut self, frame: Frame) -> WinResult<()> {
        self.host.draw(frame)
    }
    fn commit(&mut self) -> WinResult<()> {
        self.host.device.as_ref().ok_or(E_UNEXPECTED)?.commit()
    }
    fn drawing_allowed(&self) -> bool {
        !self.driver.is_some_and(|driver| driver.has_panicked())
    }
}
fn apply_style(hwnd: HWND, style: WindowStyle) -> WinResult<()> {
    unsafe {
        SetLastError(WIN32_ERROR(0));
        let previous = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style.extended_bits() as isize);
        if previous == 0 && GetLastError().0 != 0 {
            return Err(Error::from_win32());
        }
        if style.mode == OperationMode::ViewOnly {
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
        }
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )?;
    }
    Ok(())
}
fn register_item_class() -> WinResult<()> {
    static CLASS: OnceLock<WinResult<()>> = OnceLock::new();
    CLASS
        .get_or_init(|| unsafe {
            let module = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(item_proc),
                hInstance: module.into(),
                lpszClassName: w!("mImageViewer.RefBoard.Item"),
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

/// A hidden real item WndProc, without renderer/OLE/foreground operations.
#[cfg(test)]
pub(super) fn with_test_item_window(driver: &Rc<Driver>, item: ItemId, run: impl FnOnce(HWND)) {
    register_item_class().unwrap();
    let data = WindowDataOwner(Box::into_raw(Box::new(WindowData {
        item,
        driver: Rc::downgrade(driver),
        capture: Cell::new(None),
        input: Cell::new(InputState::default()),
    })));
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("mImageViewer.RefBoard.Item"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(GetModuleHandleW(None).unwrap().into()),
            Some(data.0.cast()),
        )
        .unwrap()
    };
    let window = ItemWindow {
        hwnd,
        data,
        drop_target: None,
    };
    run(window.hwnd);
}

unsafe extern "system" fn item_proc(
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
        let data = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowData).as_ref();
        if let Some(data) = data
            && matches!(
                message,
                WM_LBUTTONDOWN
                    | WM_LBUTTONDBLCLK
                    | WM_MBUTTONDOWN
                    | WM_MBUTTONDBLCLK
                    | WM_RBUTTONDOWN
                    | WM_RBUTTONDBLCLK
                    | WM_MOUSEMOVE
                    | item_input::MOUSE_LEAVE
                    | WM_LBUTTONUP
                    | WM_RBUTTONUP
                    | WM_MBUTTONUP
                    | WM_MOUSEWHEEL
                    | WM_KEYDOWN
            )
        {
            // Copy every callback-owned value before dispatch: the reducer may
            // close this HWND while executing a command. No WindowData/host
            // borrow is used after the first dispatch.
            let item = data.item;
            let driver = data.driver.upgrade();
            if message == WM_MOUSEMOVE {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    ..Default::default()
                };
                if let Err(error) = TrackMouseEvent(&mut track) {
                    crate::logger::log(format!("[RefBoard] TrackMouseEvent: {error}"));
                }
            }
            let point = if message == WM_KEYDOWN {
                Ok(Point { x: 0.0, y: 0.0 })
            } else {
                message_point(hwnd, message, lparam)
            };
            let point = match point {
                Ok(point) => point,
                Err(error) => {
                    crate::logger::log(format!("[RefBoard] ClientToScreen: {error:?}"));
                    if let Some(driver) = driver {
                        driver.report_placement_failure(
                            crate::ref_board::notices::NoticeSource::Item(data.item),
                            &format!("ClientToScreen: {error:?}"),
                        );
                    }
                    return LRESULT(0);
                }
            };
            let modifiers = if message == WM_KEYDOWN {
                Modifiers {
                    ctrl: GetKeyState(i32::from(VK_CONTROL.0)) < 0,
                    shift: GetKeyState(i32::from(VK_SHIFT.0)) < 0,
                }
            } else {
                item_input::mouse_modifiers(wparam.0)
            };
            let mut input = data.input.get();
            let commands = input.commands_with_lparam(
                item,
                Message {
                    id: message,
                    wparam: wparam.0,
                    point,
                    modifiers,
                },
                lparam.0,
            );
            data.input.set(input);
            if let Some(commands) = commands {
                if let Some(driver) = driver {
                    for command in commands {
                        driver.dispatch_event(Event::Command(command));
                    }
                }
                return LRESULT(0);
            }
        }
        match message {
            WM_WINDOWPOSCHANGED => {
                if lparam.0 != 0 && (*(lparam.0 as *const WINDOWPOS)).flags.0 & SWP_NOZORDER.0 == 0
                {
                    // An OS Z-order fact, including activation outside our op
                    // batches. Never borrow the host/engine while executing it.
                    let driver = data.and_then(|data| data.driver.upgrade());
                    if let Some(driver) = driver {
                        driver.keep_notice_on_top();
                    }
                }
                // Preserve USER32's normal WM_SIZE/WM_MOVE processing.
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_MOUSEACTIVATE => {
                if let Some(button) = item_input::mouse_press_button(lparam.0)
                    && !data
                        .and_then(|data| {
                            data.driver
                                .upgrade()
                                .map(|driver| driver.press_activates(data.item, button))
                        })
                        .unwrap_or(false)
                {
                    return LRESULT(MA_NOACTIVATE as isize);
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            WM_DPICHANGED => {
                if let Some(data) = data
                    && let Some(driver) = data.driver.upgrade()
                    && lparam.0 != 0
                {
                    let rect = *(lparam.0 as *const RECT);
                    let suggested = Rect {
                        x: f64::from(rect.left),
                        y: f64::from(rect.top),
                        width: f64::from(rect.right) - f64::from(rect.left),
                        height: f64::from(rect.bottom) - f64::from(rect.top),
                    };
                    match screens::NativeScreens.monitor_for(WindowGeometry {
                        rect: suggested,
                        scale: 1.0,
                    }) {
                        Ok(monitor) => driver.window_event(Event::DpiChanged {
                            item: data.item,
                            suggested,
                            monitor,
                        }),
                        Err(error) => driver.report_placement_failure(
                            crate::ref_board::notices::NoticeSource::Item(data.item),
                            &error,
                        ),
                    }
                }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                if let Some(data) = data
                    && let Some(token) = data.capture.take()
                    && let Some(driver) = data.driver.upgrade()
                {
                    driver.window_event(Event::CaptureLost { token });
                }
                LRESULT(0)
            }
            WM_SETCURSOR => {
                let mut point = POINT::default();
                let kind = if let Some(data) = data
                    && let Some(driver) = data.driver.upgrade()
                {
                    match GetCursorPos(&mut point) {
                        Ok(()) => driver.cursor_for(
                            data.item,
                            Point {
                                x: f64::from(point.x),
                                y: f64::from(point.y),
                            },
                        ),
                        Err(error) => {
                            crate::logger::log(format!("[RefBoard] GetCursorPos: {error:?}"));
                            CursorKind::Arrow
                        }
                    }
                } else {
                    CursorKind::Arrow
                };
                let resource = match kind {
                    CursorKind::Arrow => IDC_ARROW,
                    CursorKind::Move => IDC_SIZEALL,
                    CursorKind::Horizontal => IDC_SIZEWE,
                    CursorKind::Vertical => IDC_SIZENS,
                    CursorKind::DiagonalDown => IDC_SIZENWSE,
                    CursorKind::DiagonalUp => IDC_SIZENESW,
                    CursorKind::Cross => IDC_CROSS,
                };
                match LoadCursorW(None, resource) {
                    Ok(cursor) => {
                        SetCursor(Some(cursor));
                    }
                    Err(error) => crate::logger::log(format!("[RefBoard] LoadCursorW: {error:?}")),
                }
                LRESULT(1)
            }
            WM_PAINT => {
                if !ValidateRect(Some(hwnd), None).as_bool() {
                    crate::logger::log(format!("[RefBoard] ValidateRect: {:?}", GetLastError()));
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_CLOSE => LRESULT(0), // Removal is a reducer intent in P2b-2.
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    })) {
        Ok(result) => result,
        Err(_) => {
            if let Some(driver) = driver() {
                driver.fail();
            }
            LRESULT(0)
        }
    }
}

/// Mouse messages except WM_MOUSEWHEEL carry signed client coordinates. Wheel
/// messages already carry screen coordinates (including negative monitors).
fn message_point(hwnd: HWND, message: u32, lparam: LPARAM) -> WinResult<Point> {
    let (x, y) = item_input::signed_coordinates(lparam.0);
    let mut point = POINT { x, y };
    if item_input::client_coordinates(message)
        && !unsafe { ClientToScreen(hwnd, &mut point) }.as_bool()
    {
        return Err(Error::from_win32());
    }
    Ok(Point {
        x: f64::from(point.x),
        y: f64::from(point.y),
    })
}
