//! Main HWND activation shared by tray, second-instance requests and accepted App capture events.
//! Native close is shared by tray Quit and single-instance shutdown.
//! Viewer routing and App restore synchronization remain with their existing owners.

/// Let winit process its normal close/update path even when the main window is tray-hidden.
#[cfg(windows)]
pub(crate) fn post_main_window_close(hwnd_raw: isize, reason: &'static str) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::{
        IsWindowVisible, PostMessageW, SW_SHOWNA, WM_CLOSE,
    };

    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            // Cloak before making the window visible to Win32, to avoid a flash.
            let cloak_true: i32 = 1;
            let cloak_ok = DwmSetWindowAttribute(
                hwnd,
                DWMWA_CLOAK,
                &cloak_true as *const _ as *const _,
                std::mem::size_of::<i32>() as u32,
            )
            .is_ok();
            crate::presentation_observer::observe_dwm_cloak(
                hwnd,
                crate::presentation_observer::WindowRole::Main,
                true,
                reason,
                cloak_ok,
            );
            // SW_SHOWNA preserves maximized/minimized state without activation, keeping
            // the final update's geometry/state consistent with the window before quit.
            let _ = crate::presentation_observer::show_window(
                hwnd,
                SW_SHOWNA,
                crate::presentation_observer::WindowRole::Main,
                reason,
            );
        }
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActivationState {
    TrayHidden,
    Minimized,
    Visible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MainRestorePolicy {
    Activate,
    PreserveForeground,
}

impl MainRestorePolicy {
    pub(crate) fn requests_focus(self) -> bool {
        self == Self::Activate
    }
}

fn activation_state(hidden: bool, iconic: bool) -> ActivationState {
    if hidden {
        ActivationState::TrayHidden
    } else if iconic {
        ActivationState::Minimized
    } else {
        ActivationState::Visible
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MainRestoreAction {
    RestoreTray,
    RestoreMinimized,
    KeepMinimized,
    KeepVisible,
}

fn main_restore_action(state: ActivationState, policy: MainRestorePolicy) -> MainRestoreAction {
    match (state, policy) {
        (ActivationState::TrayHidden, _) => MainRestoreAction::RestoreTray,
        (ActivationState::Minimized, MainRestorePolicy::Activate) => {
            MainRestoreAction::RestoreMinimized
        }
        (ActivationState::Minimized, MainRestorePolicy::PreserveForeground) => {
            MainRestoreAction::KeepMinimized
        }
        (ActivationState::Visible, _) => MainRestoreAction::KeepVisible,
    }
}

pub(crate) fn main_window_is_minimized(hwnd_raw: isize) -> bool {
    #[cfg(windows)]
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::IsIconic(windows::Win32::Foundation::HWND(
            hwnd_raw as *mut _,
        ))
        .as_bool()
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd_raw;
        false
    }
}

/// SW_MINIMIZE activates another window. This operation deliberately does not.
pub(crate) fn minimize_main_without_activation(hwnd_raw: isize, reason: &'static str) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{IsIconic, SW_SHOWMINNOACTIVE},
        };
        let hwnd = HWND(hwnd_raw as *mut _);
        let _ = crate::presentation_observer::show_window(
            hwnd,
            SW_SHOWMINNOACTIVE,
            crate::presentation_observer::WindowRole::Main,
            reason,
        );
        if !IsIconic(hwnd).as_bool() {
            crate::logger::log(format!("{reason}: SW_SHOWMINNOACTIVE failed"));
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd_raw, reason);
    }
}

/// Restores only the main native window. The caller publishes its UI event and App
/// retains `sync_after_restore`; this helper never switches viewer contexts.
pub(crate) fn activate_main_window(
    hwnd_raw: isize,
    placement_slot: &crate::tray::PlacementSlot,
    ctx: &eframe::egui::Context,
    reason: &'static str,
) -> ActivationState {
    restore_main_window_with_policy(
        hwnd_raw,
        placement_slot,
        ctx,
        reason,
        MainRestorePolicy::Activate,
    )
}

pub(crate) fn restore_main_window_with_policy(
    hwnd_raw: isize,
    placement_slot: &crate::tray::PlacementSlot,
    ctx: &eframe::egui::Context,
    reason: &'static str,
    policy: MainRestorePolicy,
) -> ActivationState {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            IsIconic, IsWindowVisible, PostMessageW, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE,
            WM_PAINT,
        };
        let hwnd = HWND(hwnd_raw as *mut _);
        // Win32 can reenter window procedures or wait for the UI thread. Never
        // hold this slot's mutex while invoking any native window operation.
        let saved = placement_slot.lock().unwrap().take();
        let was_hidden = unsafe { !IsWindowVisible(hwnd).as_bool() };
        let state = activation_state(was_hidden, unsafe { IsIconic(hwnd).as_bool() });
        match main_restore_action(state, policy) {
            MainRestoreAction::RestoreTray => {
                if let Some(saved) = saved {
                    // Saved placement already includes the correct showCmd.
                    // Avoid SW_RESTORE here to preserve the tray flash/DPI fix.
                    if policy.requests_focus() {
                        crate::tray::restore_window_placement(hwnd_raw, &saved);
                    } else {
                        crate::tray::restore_window_placement_with_policy(hwnd_raw, &saved, policy);
                    }
                } else {
                    // Existing behavior when GetWindowPlacement failed at hide:
                    // the HWND is still hidden and must be made visible.
                    crate::logger::log(format!("{reason}: hidden window has no saved placement"));
                    unsafe {
                        let _ = crate::presentation_observer::show_window(
                            hwnd,
                            if policy.requests_focus() {
                                SW_SHOW
                            } else {
                                SW_SHOWNOACTIVATE
                            },
                            crate::presentation_observer::WindowRole::Main,
                            reason,
                        );
                    }
                }
            }
            MainRestoreAction::RestoreMinimized => unsafe {
                let _ = crate::presentation_observer::show_window(
                    hwnd,
                    SW_RESTORE,
                    crate::presentation_observer::WindowRole::Main,
                    reason,
                );
            },
            MainRestoreAction::KeepMinimized => {
                crate::logger::log(format!("{reason}: preserving minimized main window"));
            }
            MainRestoreAction::KeepVisible => {}
        }
        let foregrounded = !policy.requests_focus()
            || unsafe {
                crate::presentation_observer::set_foreground_window(
                    hwnd,
                    crate::presentation_observer::WindowRole::Main,
                    reason,
                )
            };
        if !foregrounded {
            crate::logger::log(format!("{reason}: SetForegroundWindow failed"));
        }
        if was_hidden
            && let Err(error) = unsafe { PostMessageW(Some(hwnd), WM_PAINT, WPARAM(0), LPARAM(0)) }
        {
            crate::logger::log(format!("{reason}: restore WM_PAINT post failed: {error:?}"));
        }
        ctx.request_repaint();
        state
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd_raw, placement_slot, reason, policy);
        ctx.request_repaint();
        ActivationState::Visible
    }
}

#[cfg(test)]
mod tests {
    use super::{ActivationState, activation_state};

    #[test]
    fn section1119_restore_policy_table() {
        use super::{MainRestoreAction::*, MainRestorePolicy::*, main_restore_action};
        for (state, active, preserve) in [
            (ActivationState::TrayHidden, RestoreTray, RestoreTray),
            (ActivationState::Minimized, RestoreMinimized, KeepMinimized),
            (ActivationState::Visible, KeepVisible, KeepVisible),
        ] {
            assert_eq!(main_restore_action(state, Activate), active);
            assert_eq!(main_restore_action(state, PreserveForeground), preserve);
        }
    }

    #[test]
    fn main_activation_distinguishes_tray_minimized_and_visible() {
        assert_eq!(activation_state(true, false), ActivationState::TrayHidden);
        assert_eq!(activation_state(true, true), ActivationState::TrayHidden);
        assert_eq!(activation_state(false, true), ActivationState::Minimized);
        assert_eq!(activation_state(false, false), ActivationState::Visible);
    }
}

#[cfg(all(test, windows))]
pub(crate) mod quit_test_window {
    use std::cell::RefCell;
    use std::sync::OnceLock;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Dwm::{DWM_CLOAKED_APP, DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;

    thread_local! {
        static MESSAGES: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if matches!(msg, WM_SIZE | WM_SHOWWINDOW | WM_CLOSE) {
            MESSAGES.with(|messages| messages.borrow_mut().push((msg, wp.0)));
        }
        if msg == WM_CLOSE {
            // Count the actual delivery; keep the HWND alive for geometry assertions.
            LRESULT(0)
        } else {
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
    }

    /// One real top-level HWND per test thread, with an empty region so even
    /// maximizing it cannot display pixels. No activation or desktop input.
    pub(crate) struct QuitWindow(HWND);

    impl QuitWindow {
        pub(crate) fn new() -> Self {
            let module = unsafe { GetModuleHandleW(None) }.unwrap();
            static CLASS: OnceLock<()> = OnceLock::new();
            CLASS.get_or_init(|| {
                let class = WNDCLASSW {
                    lpfnWndProc: Some(window_proc),
                    hInstance: module.into(),
                    lpszClassName: w!("mIV.Test.QuitMaximized1439"),
                    ..Default::default()
                };
                assert_ne!(unsafe { RegisterClassW(&class) }, 0);
            });
            let window = Self(unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    w!("mIV.Test.QuitMaximized1439"),
                    w!(""),
                    WS_OVERLAPPEDWINDOW | WS_DISABLED,
                    60,
                    80,
                    500,
                    400,
                    None,
                    None,
                    Some(module.into()),
                    None,
                )
                .unwrap()
            });
            let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
            assert!(!region.is_invalid());
            let assigned = unsafe { SetWindowRgn(window.0, Some(region), false) };
            if assigned == 0 {
                let _ = unsafe { DeleteObject(region.into()) };
            }
            assert_ne!(assigned, 0);
            window.show(SW_SHOWNA);
            window
        }

        pub(crate) fn raw(&self) -> isize {
            self.0.0 as isize
        }

        pub(crate) fn show(&self, command: SHOW_WINDOW_CMD) {
            let _ = unsafe { ShowWindow(self.0, command) };
        }

        fn placement(&self) -> WINDOWPLACEMENT {
            let mut placement = WINDOWPLACEMENT {
                length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            unsafe { GetWindowPlacement(self.0, &mut placement) }.unwrap();
            placement
        }

        pub(crate) fn normal_rect(&self) -> (i32, i32, i32, i32) {
            let r = self.placement().rcNormalPosition;
            (r.left, r.top, r.right, r.bottom)
        }

        fn cloaked(&self) -> u32 {
            let mut cloaked = 0_u32;
            unsafe {
                DwmGetWindowAttribute(
                    self.0,
                    DWMWA_CLOAKED,
                    &mut cloaked as *mut u32 as *mut _,
                    std::mem::size_of::<u32>() as u32,
                )
            }
            .unwrap();
            cloaked
        }

        fn drain_messages(&self) {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, Some(self.0), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
        }

        pub(crate) fn clear_messages(&self) {
            self.drain_messages();
            MESSAGES.with(|messages| messages.borrow_mut().clear());
        }

        fn take_close_messages(&self) -> Vec<(u32, usize)> {
            self.drain_messages();
            let messages = MESSAGES.with(|messages| std::mem::take(&mut *messages.borrow_mut()));
            assert_eq!(
                messages.iter().filter(|(msg, _)| *msg == WM_CLOSE).count(),
                1
            );
            messages
        }

        pub(crate) fn assert_maximized_and_cloaked(&self, normal_rect: (i32, i32, i32, i32)) {
            assert!(unsafe { IsZoomed(self.0) }.as_bool());
            assert!(unsafe { IsWindowVisible(self.0) }.as_bool());
            assert_ne!(self.cloaked() & DWM_CLOAKED_APP, 0);
            assert_eq!(self.normal_rect(), normal_rect);
            let messages = self.take_close_messages();
            let size_kinds: Vec<_> = messages
                .iter()
                .filter_map(|&(msg, kind)| (msg == WM_SIZE).then_some(kind))
                .collect();
            eprintln!("quit_maximized_1439 WM_SIZE kinds: {size_kinds:?}");
            assert!(
                !size_kinds.contains(&(SIZE_RESTORED as usize)),
                "WM_SIZE after quit: {size_kinds:?}"
            );
        }
    }

    impl Drop for QuitWindow {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn quit_maximized_1439_hidden_maximized_preserves_state() {
        let window = QuitWindow::new();
        let normal = window.normal_rect();
        window.show(SW_MAXIMIZE);
        assert!(unsafe { IsZoomed(window.0) }.as_bool());
        window.show(SW_HIDE);
        assert!(!unsafe { IsWindowVisible(window.0) }.as_bool());
        assert_eq!(window.normal_rect(), normal);
        window.clear_messages();
        super::post_main_window_close(window.raw(), "tray::quit");
        window.assert_maximized_and_cloaked(normal);
    }

    #[test]
    fn quit_maximized_1439_hidden_normal_preserves_state() {
        let window = QuitWindow::new();
        let normal = window.normal_rect();
        window.show(SW_HIDE);
        assert!(!unsafe { IsWindowVisible(window.0) }.as_bool());
        window.clear_messages();
        super::post_main_window_close(window.raw(), "tray::quit");
        assert!(!unsafe { IsZoomed(window.0) }.as_bool());
        assert!(!unsafe { IsIconic(window.0) }.as_bool());
        assert!(unsafe { IsWindowVisible(window.0) }.as_bool());
        assert_ne!(window.cloaked() & DWM_CLOAKED_APP, 0);
        assert_eq!(window.normal_rect(), normal);
        window.take_close_messages();
    }

    #[test]
    fn quit_maximized_1439_visible_window_only_receives_close() {
        for maximized in [false, true] {
            let window = QuitWindow::new();
            let normal = window.normal_rect();
            if maximized {
                window.show(SW_MAXIMIZE);
            }
            assert!(unsafe { IsWindowVisible(window.0) }.as_bool());
            assert_eq!(unsafe { IsZoomed(window.0) }.as_bool(), maximized);
            assert_eq!(window.cloaked(), 0);
            window.clear_messages();
            super::post_main_window_close(window.raw(), "tray::quit");
            assert_eq!(window.cloaked(), 0);
            assert!(unsafe { IsWindowVisible(window.0) }.as_bool());
            assert_eq!(unsafe { IsZoomed(window.0) }.as_bool(), maximized);
            assert_eq!(window.normal_rect(), normal);
            assert_eq!(window.take_close_messages(), vec![(WM_CLOSE, 0)]);
        }
    }

    #[test]
    fn quit_maximized_1439_hidden_minimized_restores_to_maximized() {
        let window = QuitWindow::new();
        let normal = window.normal_rect();
        window.show(SW_MAXIMIZE);
        assert!(unsafe { IsZoomed(window.0) }.as_bool());
        window.show(SW_SHOWMINNOACTIVE);
        assert!(unsafe { IsIconic(window.0) }.as_bool());
        window.show(SW_HIDE);
        assert!(!unsafe { IsWindowVisible(window.0) }.as_bool());
        let restore_to_max = WPF_RESTORETOMAXIMIZED.0;
        assert_ne!(window.placement().flags.0 & restore_to_max, 0);
        window.clear_messages();
        super::post_main_window_close(window.raw(), "tray::quit");
        assert!(unsafe { IsWindowVisible(window.0) }.as_bool());
        assert!(unsafe { IsIconic(window.0) }.as_bool());
        assert_ne!(window.cloaked() & DWM_CLOAKED_APP, 0);
        assert_ne!(window.placement().flags.0 & restore_to_max, 0);
        assert_eq!(window.normal_rect(), normal);
        window.take_close_messages();
    }
}
