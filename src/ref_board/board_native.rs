use super::super::hotkey_runtime::{
    HotkeyRegistrar, MenuEntry, MenuLoop, Registrations, apply_hotkeys, menu_entries,
    run_hotkey_menu,
};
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

struct Driver {
    engine: RefCell<Engine>,
    receiver: RefCell<mpsc::Receiver<Input>>,
    host: RefCell<Box<dyn ItemWindowHost>>,
    service: RefBoardService,
    registrations: RefCell<Registrations>,
    control: HWND,
    menu: HWND,
    panicked: std::cell::Cell<bool>,
}

thread_local! { static DRIVER: RefCell<Option<Rc<Driver>>> = const { RefCell::new(None) }; }

fn driver() -> Option<Rc<Driver>> {
    DRIVER.with(|slot| slot.borrow().clone())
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
                drive(&driver);
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            if let Some(driver) = driver() {
                if let Some(action) = wparam
                    .0
                    .checked_sub(1)
                    .and_then(|index| HotkeyAction::ALL.get(index))
                    .copied()
                {
                    driver
                        .service
                        .enqueue(Input::Event(Event::Command(action.command())));
                    drive(&driver);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    })) {
        Ok(result) => result,
        Err(_) => {
            if let Some(driver) = driver() {
                driver.panicked.set(true);
                driver.service.unavailable();
                unsafe {
                    let _ = EndMenu();
                    PostQuitMessage(1);
                }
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
    let driver = Rc::new(Driver {
        engine: RefCell::new(Engine::new()),
        receiver: RefCell::new(receiver),
        host: RefCell::new(Box::new(NullItemWindowHost)),
        service: service.clone(),
        registrations: RefCell::new(Registrations::default()),
        control: control.0,
        menu: menu.0,
        panicked: std::cell::Cell::new(false),
    });
    DRIVER.with(|slot| *slot.borrow_mut() = Some(driver.clone()));
    // Publish only after a real message-only HWND exists. The first drive also
    // drains commands sent while it was being created (PostMessage saw zero).
    service
        .0
        .hwnd
        .store(control.0.0 as isize, Ordering::Release);
    submit(&service, Request::LoadSummary, StoreReply::Initial, None);
    let result = catch_unwind(AssertUnwindSafe(|| {
        drive(&driver);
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
        if driver.panicked.get() {
            Err("board callback panicked".into())
        } else {
            Ok(())
        }
    }));
    // Teardown runs even after panic, before HWND/STA destruction.
    service.0.hwnd.store(0, Ordering::Release);
    driver
        .registrations
        .borrow_mut()
        .clear(&mut NativeRegistrar(control.0));
    let _ = catch_unwind(AssertUnwindSafe(|| {
        driver.host.borrow_mut().effect(&Effect::CloseAllItems)
    }));
    DRIVER.with(|slot| slot.borrow_mut().take());
    result.unwrap_or_else(|_| Err("board thread panicked".into()))
}

fn drive(driver: &Rc<Driver>) {
    loop {
        if driver.panicked.get() {
            return;
        }
        // Never keep these temporaries/RefMut alive across execute/USER32.
        let action = { driver.engine.borrow_mut().actions.pop_front() };
        if let Some(action) = action {
            execute(driver, action);
        } else {
            let pending = {
                let mut engine = driver.engine.borrow_mut();
                engine.discard_unused_materials();
                engine.take_pending()
            };
            let input = pending.or_else(|| driver.receiver.borrow_mut().try_recv().ok());
            let Some(input) = input else {
                break;
            };
            driver.engine.borrow_mut().accept(input, &driver.service);
        }
        if driver.panicked.get() {
            return;
        }
        let (stop, snapshot) = {
            let engine = driver.engine.borrow();
            (engine.stop, engine.snapshot.clone())
        };
        if stop {
            unsafe {
                let _ = EndMenu();
                PostQuitMessage(0);
            }
            return;
        }
        driver.service.publish(snapshot);
    }
}

fn execute(driver: &Rc<Driver>, action: Action) {
    match action {
        Action::Store(request, kind) => submit(&driver.service, request, kind, None),
        Action::Loaded(workspace, ticket, items) => {
            driver.host.borrow_mut().loaded(workspace, ticket, &items)
        }
        Action::Prepared(result) => prepared(&driver.service, result),
        Action::Hotkeys(keys) => {
            let mut snapshot = { driver.engine.borrow().snapshot.clone() };
            apply_hotkeys(
                keys,
                &mut driver.registrations.borrow_mut(),
                &mut NativeRegistrar(driver.control),
                &mut snapshot,
                &driver.service,
            );
            driver.engine.borrow_mut().snapshot.hotkeys = snapshot.hotkeys;
        }
        Action::Effect(effect) if execute_store_effect(&driver.service, &effect) => {}
        Action::Effect(Effect::PreparePlacement(placement)) => {
            let material = { driver.engine.borrow_mut().take_material(&placement) };
            if let Some((material, budget)) = material {
                driver.service.prepare(placement, material, budget);
            }
        }
        Action::Effect(Effect::CancelPreparation) => driver.service.0.preparation.cancel(false),
        Action::Effect(Effect::DrainStoreAndStop) => {
            driver.engine.borrow_mut().stop = true;
        }
        Action::Effect(Effect::Notify(notice)) => {
            driver.service.notify(RefBoardNotification::Board(notice))
        }
        Action::Effect(Effect::DispatchDeferred(events)) => {
            // Keep one event's state/effects visible until those effects finish.
            driver.engine.borrow_mut().prepend_deferred(events);
        }
        Action::Effect(Effect::OpenMenu(MenuOwner::Hotkey)) => open_menu(driver),
        Action::Effect(Effect::CloseMenu(MenuOwner::Hotkey)) => {
            let _ = unsafe { EndMenu() };
        }
        Action::Effect(effect) => driver.host.borrow_mut().effect(&effect),
    }
}

fn open_menu(driver: &Rc<Driver>) {
    let snapshot = { driver.engine.borrow().snapshot.clone() };
    let entries = menu_entries(&snapshot);
    run_hotkey_menu(&mut NativeMenu(driver), &entries, |event| {
        if !driver.panicked.get() {
            driver
                .engine
                .borrow_mut()
                .accept(Input::Event(event), &driver.service);
        }
    });
}

struct NativeMenu<'a>(&'a Rc<Driver>);
impl MenuLoop for NativeMenu<'_> {
    fn show(&mut self, entries: &[MenuEntry]) -> Result<u32, String> {
        let driver = self.0;
        let menu = Menu(unsafe { CreatePopupMenu() }.map_err(|e| e.to_string())?);
        for entry in entries {
            let text: Vec<u16> = entry.label.encode_utf16().chain(Some(0)).collect();
            let flags = MF_STRING
                | if entry.checked {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                }
                | if entry.command.is_none() {
                    MF_GRAYED
                } else {
                    MF_ENABLED
                };
            unsafe { AppendMenuW(menu.0, flags, entry.id as usize, PCWSTR(text.as_ptr())) }
                .map_err(|e| e.to_string())?;
        }
        let previous = unsafe { GetForegroundWindow() };
        let mut point = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut point);
            let _ = ShowWindow(driver.menu, SW_SHOWNOACTIVATE);
            let _ = SetForegroundWindow(driver.menu);
        }
        // No engine/host/registrations borrow spans this native modal loop.
        let selected = unsafe {
            TrackPopupMenu(
                menu.0,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                Some(0),
                driver.menu,
                None,
            )
        }
        .0 as u32;
        unsafe {
            if GetForegroundWindow() == driver.menu && IsWindow(Some(previous)).as_bool() {
                let _ = SetForegroundWindow(previous);
            }
            let _ = ShowWindow(driver.menu, SW_HIDE);
        }
        Ok(selected)
    }
}
