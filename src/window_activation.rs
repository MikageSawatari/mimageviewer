//! Main HWND activation shared by tray, second-instance requests and accepted App capture events.
//! Viewer routing and App restore synchronization remain with their existing owners.

#[cfg(windows)]
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(windows)]
#[derive(Default)]
struct MainWindowRestoreActivity {
    active: AtomicUsize,
}

#[cfg(windows)]
impl MainWindowRestoreActivity {
    fn begin(&self) -> MainWindowRestoreGuard<'_> {
        self.active.fetch_add(1, Ordering::AcqRel);
        MainWindowRestoreGuard(self)
    }

    fn in_progress(&self) -> bool {
        self.active.load(Ordering::Acquire) != 0
    }
}

#[cfg(windows)]
struct MainWindowRestoreGuard<'a>(&'a MainWindowRestoreActivity);

#[cfg(windows)]
impl Drop for MainWindowRestoreGuard<'_> {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(windows)]
static MAIN_WINDOW_RESTORE_ACTIVITY: MainWindowRestoreActivity = MainWindowRestoreActivity {
    active: AtomicUsize::new(0),
};

pub(crate) fn main_window_restore_in_progress() -> bool {
    #[cfg(windows)]
    {
        MAIN_WINDOW_RESTORE_ACTIVITY.in_progress()
    }
    #[cfg(not(windows))]
    {
        false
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
        MAIN_WINDOW_RESTORE_ACTIVITY.restore_main_window_with_policy(
            hwnd_raw,
            placement_slot,
            ctx,
            reason,
            policy,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd_raw, placement_slot, reason, policy);
        ctx.request_repaint();
        ActivationState::Visible
    }
}

#[cfg(windows)]
impl MainWindowRestoreActivity {
    fn restore_main_window_with_policy(
        &self,
        hwnd_raw: isize,
        placement_slot: &crate::tray::PlacementSlot,
        ctx: &eframe::egui::Context,
        reason: &'static str,
        policy: MainRestorePolicy,
    ) -> ActivationState {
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
        // A hidden HWND becomes visible before its first WM_SIZE is delivered.
        // Keep startup maximize pending until the native restore returns.
        let restore = self.begin();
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
        drop(restore);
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

    #[cfg(windows)]
    #[test]
    fn tray_start_1417_overlapping_restore_guards_keep_activity_until_last_exit() {
        let activity = super::MainWindowRestoreActivity::default();
        let first = activity.begin();
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let second = activity.begin();
                    drop(first);
                    assert!(activity.in_progress());
                    drop(second);
                })
                .join()
                .unwrap();
        });
        assert!(!activity.in_progress());
    }

    #[cfg(windows)]
    #[test]
    fn tray_start_1417_native_first_size_arrives_during_restore() {
        use super::{MainRestorePolicy, MainWindowRestoreActivity};
        use std::{cell::Cell, sync::Arc, sync::mpsc};
        use windows::Win32::{
            Foundation::{HWND, LPARAM, LRESULT, WPARAM},
            System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::*,
        };
        use windows::core::w;

        struct Probe {
            activity: Arc<MainWindowRestoreActivity>,
            first_size: Cell<Option<(bool, bool)>>,
        }

        unsafe extern "system" fn window_proc(
            hwnd: HWND,
            message: u32,
            wparam: WPARAM,
            lparam: LPARAM,
        ) -> LRESULT {
            if message == WM_SIZE {
                let probe = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Probe;
                if let Some(probe) = unsafe { probe.as_ref() }
                    && probe.first_size.get().is_none()
                {
                    probe.first_size.set(Some((
                        unsafe { IsWindowVisible(hwnd) }.as_bool(),
                        probe.activity.in_progress(),
                    )));
                }
            } else if message == WM_DESTROY {
                unsafe { PostQuitMessage(0) };
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }

        struct CloseWindow(HWND);
        impl Drop for CloseWindow {
            fn drop(&mut self) {
                let _ = unsafe { PostMessageW(Some(self.0), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
        }

        // Use the same restore implementation with a fixture-owned counter, so
        // unrelated native restore tests cannot keep this probe's count nonzero.
        let activity = Arc::new(MainWindowRestoreActivity::default());
        let (ready_tx, ready_rx) = mpsc::channel();
        let window_activity = Arc::clone(&activity);
        std::thread::scope(|scope| {
            let window_thread = scope.spawn(move || unsafe {
                let class_name = w!("mImageViewer.TrayStart1417RestoreProbe");
                let module = GetModuleHandleW(None).unwrap();
                let class = WNDCLASSW {
                    lpfnWndProc: Some(window_proc),
                    hInstance: module.into(),
                    lpszClassName: class_name,
                    ..Default::default()
                };
                assert_ne!(RegisterClassW(&class), 0);
                let probe = Probe {
                    activity: window_activity,
                    first_size: Cell::new(None),
                };
                let hwnd = CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    class_name,
                    w!("mIV tray restore test"),
                    WS_OVERLAPPEDWINDOW,
                    -30000,
                    -30000,
                    64,
                    64,
                    None,
                    None,
                    Some(module.into()),
                    None,
                )
                .unwrap();
                // Ignore creation-time size messages. Observe the first size
                // delivered after the hidden HWND is ready for restoration.
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, &probe as *const Probe as isize);
                if ready_tx.send(hwnd.0 as isize).is_ok() {
                    let mut message = MSG::default();
                    loop {
                        let result = GetMessageW(&mut message, None, 0, 0).0;
                        if result <= 0 {
                            break;
                        }
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
                if IsWindow(Some(hwnd)).as_bool() {
                    DestroyWindow(hwnd).unwrap();
                }
                UnregisterClassW(class_name, Some(module.into())).unwrap();
                probe.first_size.get()
            });
            let hwnd_raw = ready_rx.recv().unwrap();
            let hwnd = HWND(hwnd_raw as *mut _);
            let close = CloseWindow(hwnd);
            assert!(!unsafe { IsWindowVisible(hwnd) }.as_bool());
            let slot = crate::tray::PlacementSlot::default();
            let ctx = eframe::egui::Context::default();
            let state = activity.restore_main_window_with_policy(
                hwnd_raw,
                &slot,
                &ctx,
                "tray_start_1417 native test",
                MainRestorePolicy::PreserveForeground,
            );
            assert_eq!(state, ActivationState::TrayHidden);
            assert!(unsafe { IsWindowVisible(hwnd) }.as_bool());
            assert!(!activity.in_progress());
            drop(close);
            assert_eq!(window_thread.join().unwrap(), Some((true, true)));
        });
    }
}
