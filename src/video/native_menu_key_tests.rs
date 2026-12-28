//! Hidden production presenter with real USER32 default key handling (1.1371).
//! No application launch, foreground change, or global input injection.
use super::super::native_channel_fault::NativeChannelFaults;
use super::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, SetFocus, VK_F4, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, SC_CLOSE, SC_KEYMENU, SendMessageW, WM_SYSCHAR, WS_EX_TOOLWINDOW,
};

struct TestRootWindow(HWND);

impl Drop for TestRootWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

// Only these hidden test HWNDs are subclassed. Never enter a menu loop or
// close a window while observing USER32's default key handling.
thread_local! {
    static MENU_KEY_COMMANDS: std::cell::RefCell<Vec<(usize, u32)>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

unsafe extern "system" fn menu_key_test_subclass(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_SYSCOMMAND {
        MENU_KEY_COMMANDS.with_borrow_mut(|commands| {
            commands.push((hwnd.0 as usize, wparam.0 as u32 & 0xfff0));
        });
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

struct MenuKeyTestWindow {
    // Drop the production child before its parent, including on assertion failure.
    presenter: NativeVideoWindow,
    root: TestRootWindow,
    receiver: NativeWindowEventReceiver,
    _pump_receiver: NativeWindowEventReceiver,
    faults: Arc<NativeChannelFaults>,
}

impl MenuKeyTestWindow {
    fn new() -> Self {
        MENU_KEY_COMMANDS.with_borrow_mut(Vec::clear);
        let root = TestRootWindow(unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("hidden menu key test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                64,
                64,
                None,
                None,
                Some(HINSTANCE(GetModuleHandleW(None).unwrap().0)),
                None,
            )
            .unwrap()
        });
        assert!(unsafe { SetWindowSubclass(root.0, Some(menu_key_test_subclass), 1, 0) }.as_bool());
        let faults = Arc::new(NativeChannelFaults::default());
        let (pump, pump_receiver) = native_window_event_route(32, Arc::clone(&faults));
        let (render, receiver) = native_window_event_route(32, Arc::clone(&faults));
        let presenter = NativeVideoWindow::create(NativeVideoWindowConfig {
            mode: NativeVideoWindowMode::Child {
                rect: RECT {
                    left: 0,
                    top: 0,
                    right: 32,
                    bottom: 32,
                },
            },
            owner_hwnd: root.0.0 as usize as u64,
            initially_visible: false,
            activate_on_show: false,
            close_on_escape: false,
            event_sink: Some(NativeVideoWindowEventSink::new(
                1,
                1,
                NativeVideoWindowSource::Presenter,
                pump,
                render,
            )),
            generation: 1,
        })
        .expect("create hidden production video child");
        assert!(
            unsafe { SetWindowSubclass(presenter.hwnd(), Some(menu_key_test_subclass), 1, 0) }
                .as_bool()
        );
        // The production state: the root is this thread's active window and the child
        // holds the focus. USER32 sends Alt+F4 to the active window only, so without
        // this the command goes nowhere. The windows stay hidden and in the background.
        unsafe { SetFocus(Some(presenter.hwnd())) }.expect("focus the hidden child");
        assert_eq!(unsafe { GetActiveWindow() }, root.0);
        assert_eq!(unsafe { GetFocus() }, presenter.hwnd());
        assert!(!unsafe { IsWindowVisible(root.0).as_bool() });
        assert!(!unsafe { IsWindowVisible(presenter.hwnd()).as_bool() });
        receiver.drain();
        pump_receiver.drain();
        Self {
            presenter,
            root,
            receiver,
            _pump_receiver: pump_receiver,
            faults,
        }
    }

    fn send(&self, msg: u32, vk: u32, bits: LPARAM) -> LRESULT {
        unsafe {
            SendMessageW(
                self.presenter.hwnd(),
                msg,
                Some(WPARAM(vk as usize)),
                Some(bits),
            )
        }
    }
}

/// USER32 may post a system command instead of sending it (Alt+F4 does). Deliver
/// what is already queued on this thread to the capturing subclass, then take all.
fn take_menu_key_commands() -> Vec<(usize, u32)> {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, WM_SYSCOMMAND, WM_SYSCOMMAND, PM_REMOVE) }.as_bool()
    {
        assert_eq!(msg.message, WM_SYSCOMMAND);
        unsafe { DispatchMessageW(&msg) };
    }
    MENU_KEY_COMMANDS.with_borrow_mut(std::mem::take)
}

fn menu_key_test_lparam(scan: u32, alt: bool, released: bool, extended: bool) -> LPARAM {
    LPARAM(
        (1_u32
            | (scan << 16)
            | (u32::from(extended) << 24)
            | (u32::from(alt) << 29)
            | if released { (1 << 30) | (1 << 31) } else { 0 }) as isize,
    )
}

#[test]
fn native_menu_key_releases_do_not_send_keymenu_and_keep_key_events() {
    for (vk, scan, alt, extended, release) in [
        (VK_MENU.0, 0x38, true, false, WM_SYSKEYUP),
        (VK_LMENU.0, 0x38, true, false, WM_SYSKEYUP),
        (VK_RMENU.0, 0x38, true, true, WM_SYSKEYUP),
        (VK_F10.0, 0x44, false, false, WM_SYSKEYUP),
        (VK_F10.0, 0x44, false, false, WM_KEYUP),
    ] {
        let fixture = MenuKeyTestWindow::new();
        fixture.send(
            WM_SYSKEYDOWN,
            vk as u32,
            menu_key_test_lparam(scan, alt, false, extended),
        );
        assert_eq!(
            fixture.send(
                release,
                vk as u32,
                menu_key_test_lparam(scan, false, true, extended)
            ),
            LRESULT(0)
        );
        let commands = take_menu_key_commands();
        assert!(
            !commands.iter().any(|(_, command)| *command == SC_KEYMENU),
            "vk={vk:#x}: {commands:?}"
        );
        let events = fixture.receiver.drain();
        let keys: Vec<_> = events
            .iter()
            .filter_map(|envelope| match &envelope.event {
                NativeVideoWindowEvent::KeyDown(key) => Some((true, key)),
                NativeVideoWindowEvent::KeyUp(key) => Some((false, key)),
                _ => None,
            })
            .collect();
        assert_eq!(keys.len(), 2, "vk={vk:#x}");
        for ((down, key), expected_down) in keys.iter().zip([true, false]) {
            assert_eq!(*down, expected_down);
            assert_eq!(key.virtual_key, vk as u32);
            assert_eq!(key.scan_code, scan as u16);
            assert_eq!(key.extended, extended);
        }
        assert!(fixture.faults.snapshot().is_empty());
    }
}

#[test]
fn native_menu_key_fix_preserves_alt_f4_default_close_command() {
    let fixture = MenuKeyTestWindow::new();
    fixture.send(
        WM_SYSKEYDOWN,
        VK_F4.0 as u32,
        menu_key_test_lparam(0x3e, true, false, false),
    );
    let root = fixture.root.0.0 as usize;
    assert_eq!(take_menu_key_commands(), [(root, SC_CLOSE)]);
    assert!(fixture.faults.snapshot().is_empty());
}

#[test]
fn native_menu_key_fix_keeps_default_handling_of_other_alt_keys() {
    let mut cases = vec![
        // Alt+Space, Alt+U and Alt+Enter also arrive as characters.
        (WM_SYSCHAR, 0x20, 0x39),
        (WM_SYSCHAR, u32::from(b'u'), 0x16),
        (WM_SYSCHAR, 0x0d, 0x1c),
    ];
    for (vk, scan) in [
        (u32::from(VK_SPACE.0), 0x39),
        (u32::from(b'U'), 0x16),
        (u32::from(VK_RETURN.0), 0x1c),
        (u32::from(VK_LEFT.0), 0x4b),
        (u32::from(VK_RIGHT.0), 0x4d),
    ] {
        cases.push((WM_SYSKEYDOWN, vk, scan));
        cases.push((WM_SYSKEYUP, vk, scan));
    }
    for (msg, value, scan) in cases {
        let fixture = MenuKeyTestWindow::new();
        let bits = menu_key_test_lparam(scan, true, msg == WM_SYSKEYUP, false);
        // Use USER32 itself as the baseline rather than guessing what a hidden
        // child does. Both paths intercept any system command.
        let expected =
            unsafe { DefWindowProcW(fixture.presenter.hwnd(), msg, WPARAM(value as usize), bits) };
        let expected_commands = take_menu_key_commands();
        assert_eq!(
            fixture.send(msg, value, bits),
            expected,
            "msg={msg:#x} value={value:#x}"
        );
        assert_eq!(
            take_menu_key_commands(),
            expected_commands,
            "msg={msg:#x} value={value:#x}"
        );
        assert!(fixture.faults.snapshot().is_empty());
    }
}

// Alt+Enter and Alt+Tab can move the focus while Alt is down, so one window sees
// only the press and another only the release. No held state pairs them: a lone
// release is still delivered once, and every key event carries its own modifiers.
#[test]
fn native_menu_key_release_without_its_press_is_delivered_once() {
    for (vk, scan, msg) in [
        (VK_MENU.0, 0x38, WM_SYSKEYUP),
        (VK_MENU.0, 0x38, WM_KEYUP),
        (VK_F10.0, 0x44, WM_SYSKEYUP),
    ] {
        let pressed = MenuKeyTestWindow::new();
        pressed.send(
            WM_SYSKEYDOWN,
            vk as u32,
            menu_key_test_lparam(scan, vk == VK_MENU.0, false, false),
        );
        let released = MenuKeyTestWindow::new();
        assert_eq!(
            released.send(
                msg,
                vk as u32,
                menu_key_test_lparam(scan, false, true, false)
            ),
            LRESULT(0)
        );
        let commands = take_menu_key_commands();
        assert!(
            !commands.iter().any(|(_, command)| *command == SC_KEYMENU),
            "vk={vk:#x}: {commands:?}"
        );
        let count = |fixture: &MenuKeyTestWindow, down: bool| {
            fixture
                .receiver
                .drain()
                .iter()
                .filter(|envelope| match &envelope.event {
                    NativeVideoWindowEvent::KeyDown(_) => down,
                    NativeVideoWindowEvent::KeyUp(_) => !down,
                    _ => false,
                })
                .count()
        };
        assert_eq!(count(&pressed, true), 1);
        assert_eq!(count(&released, false), 1);
    }
}
