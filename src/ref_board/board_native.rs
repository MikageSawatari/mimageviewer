use super::super::hotkey_runtime::{
    HotkeyRegistrar, MenuAction, MenuEntry, MenuLoop, MenuSelection, finish_menu_selection,
    menu_hotkey_input,
};
use super::driver::{Driver, Platform};
use super::*;
use std::{
    cell::RefCell,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::{OnceLock, atomic::Ordering},
};
use windows::{
    Win32::{
        Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            Ole::{OleInitialize, OleUninitialize},
            Threading::GetCurrentThreadId,
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
            Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

const WAKE: u32 = WM_APP + 197;
const PERF_TIMER: usize = 9754;

struct PerfTimer(HWND);
impl Drop for PerfTimer {
    fn drop(&mut self) {
        let _ = unsafe { KillTimer(Some(self.0), PERF_TIMER) };
    }
}

#[path = "item_host.rs"]
mod item_host;
#[cfg(test)]
pub(super) fn with_test_item_window(driver: &Rc<Driver>, item: ItemId, run: impl FnOnce(HWND)) {
    item_host::with_test_item_window(driver, item, run);
}
#[path = "board_screens.rs"]
mod screens;

/// Stateless, bounded Win32 query, also used by App at placement acceptance.
pub(super) fn cursor_monitor() -> Result<Monitor, String> {
    screens::NativeScreens.cursor_monitor()
}

struct NativeRegistrar(HWND);
impl HotkeyRegistrar for NativeRegistrar {
    fn unregister(&mut self, id: i32) {
        let _ = unsafe { UnregisterHotKey(Some(self.0), id) };
    }
    fn register(&mut self, id: i32, modifiers: u32, key: u32) -> Result<(), u32> {
        unsafe { RegisterHotKey(Some(self.0), id, HOT_KEY_MODIFIERS(modifiers), key) }
            .map_err(|_| unsafe { GetLastError().0 })
    }
}

thread_local! { static DRIVER: RefCell<Option<Rc<Driver>>> = const { RefCell::new(None) }; }

fn driver() -> Option<Rc<Driver>> {
    DRIVER.with(|slot| slot.borrow().clone())
}

/// Install around every board-owned TrackPopupMenu, including P2b item menus.
/// The reducer owns the single modal menu, so hooks never need to nest.
pub(crate) struct MenuMessageFilter(HHOOK);

impl MenuMessageFilter {
    pub(crate) fn install() -> Result<Self, String> {
        unsafe { SetWindowsHookExW(WH_MSGFILTER, Some(menu_filter), None, GetCurrentThreadId()) }
            .map(Self)
            .map_err(|error| format!("SetWindowsHookExW(WH_MSGFILTER): {error:?}"))
    }
}

impl Drop for MenuMessageFilter {
    fn drop(&mut self) {
        if let Err(error) = unsafe { UnhookWindowsHookEx(self.0) } {
            crate::logger::log(format!("[RefBoard] UnhookWindowsHookEx: {error:?}"));
        }
    }
}

unsafe extern "system" fn menu_filter(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match catch_unwind(AssertUnwindSafe(|| {
        // For a negative/other hook code lParam is not ours to dereference.
        if code == MSGF_MENU as i32
            && lparam.0 != 0
            && let Some(driver) = driver()
        {
            let message = unsafe { &*(lparam.0 as *const MSG) };
            if let Some(action) = menu_hotkey_input(
                code,
                message.hwnd.0 as isize,
                driver.control_window(),
                message.message,
                message.wParam.0,
            ) {
                // Same entry as WndProc. Reducer emits CloseMenu/EndMenu first;
                // the actual command waits for MenuClosed from TrackPopupMenu.
                driver.dispatch_hotkey(action);
                return LRESULT(1);
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    })) {
        Ok(result) => result,
        Err(_) => {
            if let Some(driver) = driver() {
                driver.fail();
            }
            LRESULT(1)
        }
    }
}

pub(super) fn wake(hwnd: isize) {
    if hwnd != 0 {
        let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), WAKE, WPARAM(0), LPARAM(0)) };
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match catch_unwind(AssertUnwindSafe(|| match message {
        WAKE => {
            if let Some(driver) = driver() {
                driver.drive();
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if let Some(driver) = driver() {
                driver.hotkey(wparam.0);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == PERF_TIMER => {
            super::super::board_perf::tick();
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            // HWND_MESSAGE does not receive broadcasts. The top-level menu
            // owner remains alive even while hidden and receives this event.
            if let Some(driver) = driver() {
                driver.display_changed();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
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

fn register_class() -> Result<(), String> {
    static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();
    REGISTERED
        .get_or_init(|| unsafe {
            let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: module.into(),
                lpszClassName: w!("mImageViewer.RefBoard.Control"),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(format!("RegisterClassW: {:?}", GetLastError()));
            }
            Ok(())
        })
        .clone()
}

struct ThreadApartment;
impl Drop for ThreadApartment {
    fn drop(&mut self) {
        unsafe {
            OleUninitialize();
        }
    }
}
struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}
struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

pub(super) fn run(service: RefBoardService, receiver: mpsc::Receiver<Input>) -> Result<(), String> {
    let _perf = super::super::board_perf::Session::start();
    unsafe {
        if SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            .0
            .is_null()
        {
            return Err("board DPI awareness failed".into());
        }
        OleInitialize(None).map_err(|e| e.to_string())?;
    }
    let _apartment = ThreadApartment;
    register_class()?;
    let module = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
    let control = Window(
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("mImageViewer.RefBoard.Control"),
                w!(""),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(module.into()),
                None,
            )
        }
        .map_err(|e| e.to_string())?,
    );
    let _perf_timer = if super::super::board_perf::enabled() {
        if unsafe { SetTimer(Some(control.0), PERF_TIMER, 1000, None) } == 0 {
            crate::logger::log("[RefBoard] perf SetTimer failed");
            None
        } else {
            Some(PerfTimer(control.0))
        }
    } else {
        None
    };
    let menu = Window(
        unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("mImageViewer.RefBoard.Control"),
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module.into()),
                None,
            )
        }
        .map_err(|e| e.to_string())?,
    );
    let driver = Driver::new(
        service.clone(),
        receiver,
        Box::new(item_host::NativeItemHost::new()),
        Box::new(screens::NativeScreens),
        Box::new(NativeRegistrar(control.0)),
        Box::new(NativePlatform {
            capture: RefCell::new(Vec::new()),
            menu: menu.0,
            hint: RefCell::new(
                super::super::hint_native::HintWindow::new().map_err(|error| error.to_string())?,
            ),
            notice: RefCell::new(super::super::notice_native::NoticeWindow::new(Rc::new(
                || {
                    if let Some(driver) = driver() {
                        driver.fail();
                    }
                },
            ))?),
        }),
    );
    DRIVER.with(|slot| *slot.borrow_mut() = Some(driver.clone()));
    // Publish only after a real message-only HWND exists. The first drive also
    // drains commands sent while it was being created (PostMessage saw zero).
    service
        .0
        .hwnd
        .store(control.0.0 as isize, Ordering::Release);
    submit(&service, Request::LoadSummary, StoreReply::Initial, None);
    let result = catch_unwind(AssertUnwindSafe(|| {
        driver.drive();
        let mut message = MSG::default();
        loop {
            let result = unsafe { GetMessageW(&mut message, None, 0, 0) }.0;
            if result == -1 {
                return Err("GetMessageW failed".into());
            }
            if result == 0 {
                break;
            }
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if driver.has_panicked() {
            Err("board callback panicked".into())
        } else {
            Ok(())
        }
    }));
    // Teardown runs even after panic, before HWND/STA destruction.
    service.0.hwnd.store(0, Ordering::Release);
    driver.cleanup();
    DRIVER.with(|slot| slot.borrow_mut().take());
    result.unwrap_or_else(|_| Err("board thread panicked".into()))
}

struct NativePlatform {
    capture: RefCell<Vec<(RequestId, super::super::capture_overlay::CaptureOverlay)>>,
    menu: HWND,
    hint: RefCell<super::super::hint_native::HintWindow>,
    notice: RefCell<super::super::notice_native::NoticeWindow>,
}
impl NativePlatform {
    fn collect_capture_inputs(&self, request: Option<RequestId>) {
        let removed = {
            let mut captures = self.capture.borrow_mut();
            let mut keep = Vec::new();
            let mut removed = Vec::new();
            for entry in std::mem::take(&mut *captures) {
                if request.is_none_or(|id| id == entry.0) && entry.1.disposable() {
                    removed.push(entry);
                } else {
                    keep.push(entry);
                }
            }
            *captures = keep;
            removed
        };
        drop(removed);
    }
}
impl Platform for NativePlatform {
    fn hide_capture_feedback(&self) {
        self.notice.borrow().hide();
        self.hint.borrow().hide();
    }
    fn start_capture_read(&self, job: super::super::capture_read::ReadJob, _: &Rc<Driver>) {
        job.spawn();
    }
    fn show_capture(
        &self,
        desktop: std::sync::Arc<super::super::capture_pixels::Desktop>,
        request: RequestId,
        driver: &Rc<Driver>,
    ) -> Result<(), String> {
        self.notice.borrow().hide();
        self.hint.borrow().hide();
        let weak = Rc::downgrade(driver);
        let finished = weak.clone();
        let overlay = super::super::capture_overlay::CaptureOverlay::show(
            desktop,
            Box::new(move |fact| {
                if let Some(driver) = weak.upgrade() {
                    let event = super::super::capture_input::event(request, fact);
                    // Enqueue only: native callback never destroys its own overlay.
                    driver.post_event(event);
                }
            }),
            Box::new(move || {
                if let Some(driver) = finished.upgrade() {
                    driver.post_capture_input_finished(request);
                }
            }),
        )?;
        self.capture.borrow_mut().push((request, overlay));
        Ok(())
    }
    fn draw_capture(&self, rect: Option<super::super::capture_pixels::CaptureRect>) {
        if let Some((_, overlay)) = self
            .capture
            .borrow()
            .iter()
            .find(|(_, overlay)| overlay.selecting())
        {
            overlay.set_selection(rect);
        }
    }
    fn end_capture(&self) {
        for (_, overlay) in self.capture.borrow().iter() {
            overlay.retire();
        }
        self.collect_capture_inputs(None);
    }

    fn capture_input_finished(&self, request: RequestId) {
        self.collect_capture_inputs(Some(request));
    }

    fn start_clipboard_read(&self, job: super::super::clipboard_read::ReadJob, _: &Rc<Driver>) {
        job.spawn();
    }
    fn observe_pointer(&self, driver: &Driver) -> Result<PointerObservation, String> {
        let mut point = POINT::default();
        unsafe { GetCursorPos(&mut point) }.map_err(|error| error.to_string())?;
        let hwnd = unsafe { WindowFromPoint(point) };
        // Do not hold an engine/host borrow across either USER32 query.
        let item = driver.item_for_window(hwnd.0 as isize);
        Ok(PointerObservation {
            item,
            point: super::super::geometry::Point {
                x: f64::from(point.x),
                y: f64::from(point.y),
            },
        })
    }
    fn edge_hint(&self, hint: Option<(&EdgeHint, &Monitor)>) {
        if let Some((hint, monitor)) = hint {
            if let Err(error) = self.hint.borrow_mut().show(hint, monitor) {
                crate::logger::log(format!("[RefBoard] edge hint: {error}"));
            }
        } else {
            self.hint.borrow().hide();
        }
        self.keep_notice_on_top();
    }
    fn notices_enabled(&self) -> bool {
        true
    }
    fn keep_notice_on_top(&self) {
        if let Some((_, capture)) = self
            .capture
            .borrow()
            .iter()
            .find(|(_, overlay)| overlay.selecting())
        {
            capture.keep_on_top();
            return;
        }
        for overlay in super::super::pointer_feedback::overlay_order(
            self.hint.borrow().visible(),
            self.notice.borrow().visible(),
        ) {
            match overlay {
                super::super::pointer_feedback::Overlay::Hint => self.hint.borrow().keep_on_top(),
                super::super::pointer_feedback::Overlay::Notice => {
                    self.notice.borrow().keep_on_top()
                }
            }
        }
    }
    fn notice(
        &self,
        text: &str,
        point: super::super::geometry::Point,
        work: super::super::geometry::Rect,
        dpi: u32,
        lifetime: std::time::Duration,
    ) -> Result<(), String> {
        self.notice
            .borrow_mut()
            .show(text, point, work, dpi, lifetime)
    }
    fn show_menu(
        &self,
        entries: &[MenuEntry],
        driver: &Rc<Driver>,
        resolve: &mut dyn FnMut(u32) -> MenuSelection,
    ) -> Result<MenuSelection, String> {
        self.show_menu_timed(entries, driver, resolve, None)
    }
    fn show_menu_timed(
        &self,
        entries: &[MenuEntry],
        driver: &Rc<Driver>,
        resolve: &mut dyn FnMut(u32) -> MenuSelection,
        started: Option<std::time::Instant>,
    ) -> Result<MenuSelection, String> {
        let anchor = match driver.menu_owner() {
            Some(MenuOwner::Item { point, .. }) => Some(point),
            _ => None,
        };
        NativeMenu {
            owner: self.menu,
            anchor,
            driver,
            started,
        }
        .show(entries, resolve)
    }
    fn end_menu(&self) {
        let _ = unsafe { EndMenu() };
    }
    fn stop(&self) {
        unsafe {
            PostQuitMessage(0);
        }
    }
}

struct NativeMenu<'a> {
    started: Option<std::time::Instant>,
    driver: &'a Rc<Driver>,
    owner: HWND,
    anchor: Option<super::super::geometry::Point>,
}

fn create_menu(entries: &[MenuEntry]) -> Result<Menu, String> {
    let menu =
        Menu(unsafe { CreatePopupMenu() }.map_err(|error| format!("CreatePopupMenu: {error:?}"))?);
    for entry in entries {
        if matches!(&entry.action, MenuAction::Separator) {
            unsafe { AppendMenuW(menu.0, MF_SEPARATOR, 0, PCWSTR::null()) }
                .map_err(|error| format!("AppendMenuW separator: {error:?}"))?;
            continue;
        }
        let text: Vec<u16> = entry.label.encode_utf16().chain(Some(0)).collect();
        let flags = MF_STRING
            | if entry.checked {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        if let MenuAction::Submenu(children) = &entry.action {
            let child = create_menu(children)?;
            let flags = flags
                | MF_POPUP
                | if children.is_empty() {
                    MF_GRAYED
                } else {
                    MF_ENABLED
                };
            unsafe { AppendMenuW(menu.0, flags, child.0.0 as usize, PCWSTR(text.as_ptr())) }
                .map_err(|error| format!("AppendMenuW submenu: {error:?}"))?;
            // USER32 transfers submenu lifetime to the parent only on success.
            std::mem::forget(child);
        } else {
            let flags = flags
                | if !matches!(
                    &entry.action,
                    MenuAction::Command(_) | MenuAction::OpenMain(_)
                ) {
                    MF_GRAYED
                } else {
                    MF_ENABLED
                };
            unsafe { AppendMenuW(menu.0, flags, entry.id as usize, PCWSTR(text.as_ptr())) }
                .map_err(|error| format!("AppendMenuW item: {error:?}"))?;
        }
    }
    Ok(menu)
}

impl MenuLoop for NativeMenu<'_> {
    fn show(
        &mut self,
        entries: &[MenuEntry],
        resolve: &mut dyn FnMut(u32) -> MenuSelection,
    ) -> Result<MenuSelection, String> {
        let owner = self.owner;
        let menu = create_menu(entries)?;
        // Failure to install aborts this menu; never silently use a different
        // input path. RAII also removes the hook when unwinding a panic.
        let filter = super::MenuMessageFilter::install()?;
        let previous = unsafe { GetForegroundWindow() };
        let mut point = POINT::default();
        if let Some(anchor) = self.anchor {
            point = POINT {
                x: anchor.x as i32,
                y: anchor.y as i32,
            };
        } else {
            unsafe { GetCursorPos(&mut point) }
                .map_err(|error| format!("GetCursorPos menu: {error:?}"))?;
        }
        unsafe {
            let _ = ShowWindow(owner, SW_SHOWNOACTIVATE);
            if !SetForegroundWindow(owner).as_bool() {
                crate::logger::log("[RefBoard] SetForegroundWindow menu failed");
            }
        }
        // No engine/host/registrations borrow spans this native modal loop.
        super::super::board_perf::capture_menu_opened(self.started);
        let selected = unsafe {
            TrackPopupMenu(
                menu.0,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                Some(0),
                owner,
                None,
            )
        }
        .0 as u32;
        drop(filter);
        let selection = resolve(selected);
        finish_menu_selection(
            &selection,
            || unsafe {
                if GetForegroundWindow() == owner && IsWindow(Some(previous)).as_bool() {
                    if !SetForegroundWindow(previous).as_bool() {
                        crate::logger::log("[RefBoard] restore menu foreground failed");
                    }
                }
            },
            |kind| self.driver.request_open_main(kind),
            || unsafe {
                let _ = ShowWindow(owner, SW_HIDE);
            },
        );
        Ok(selection)
    }
}
