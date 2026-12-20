//! Main HWND activation shared by tray, second-instance requests and accepted App capture events.
//! Viewer routing and App restore synchronization remain with their existing owners.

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
