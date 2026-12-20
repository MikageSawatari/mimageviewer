//! Terminal decisions are values captured before teardown can remove a runtime.
use super::detached_window_manager::{DetachedPlacementOrigin, DetachedWindowPurpose};
use super::external_open::MainReturn;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DetachedCloseFocus {
    Existing,
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DetachedClosePolicy {
    pub(crate) save_placement: bool,
    pub(crate) main_focus: DetachedCloseFocus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DetachedCloseOwner {
    pub(crate) lease: DetachedSessionLease,
    pub(crate) purpose: DetachedWindowPurpose,
    pub(crate) placement_origin: DetachedPlacementOrigin,
    pub(crate) cause: ViewerCloseCause,
    pub(crate) main_return: MainReturn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MainReturnAction {
    HideToTray,
    Minimize,
}

#[cfg(test)]
thread_local! {
    static RETURN_EFFECTS: std::cell::RefCell<Option<Vec<MainReturnAction>>> = const { std::cell::RefCell::new(None) };
}

/// Replaces desktop operations for a test thread; no App state or desktop is touched.
#[cfg(test)]
pub(crate) struct MainReturnEffectsGuard;
#[cfg(test)]
impl MainReturnEffectsGuard {
    pub(crate) fn install() -> Self {
        RETURN_EFFECTS.with(|effects| {
            assert!(effects.borrow().is_none());
            *effects.borrow_mut() = Some(Vec::new());
        });
        Self
    }
    pub(crate) fn actions(&self) -> Vec<MainReturnAction> {
        RETURN_EFFECTS.with(|effects| effects.borrow().as_ref().unwrap().clone())
    }
}
#[cfg(test)]
impl Drop for MainReturnEffectsGuard {
    fn drop(&mut self) {
        RETURN_EFFECTS.with(|effects| *effects.borrow_mut() = None);
    }
}

impl DetachedCloseOwner {
    pub(crate) fn policy(self) -> DetachedClosePolicy {
        DetachedClosePolicy {
            save_placement: self.purpose == DetachedWindowPurpose::Normal
                || (self.purpose == DetachedWindowPurpose::BrowserView
                    && self.placement_origin == DetachedPlacementOrigin::Saved),
            // Existing means permission for the existing caller's focus path,
            // not a new focus request during Remote, settings changes or exit.
            main_focus: if self.cause == ViewerCloseCause::BrowserReplacement
                || (self.purpose == DetachedWindowPurpose::BrowserView
                    && matches!(
                        self.cause,
                        ViewerCloseCause::User | ViewerCloseCause::DetachedToggle
                    )) {
                DetachedCloseFocus::Skip
            } else {
                DetachedCloseFocus::Existing
            },
        }
    }
}

impl App {
    /// This query is deliberately independent of pointer/menu and sidecar loading gates.
    pub(super) fn main_waits_for_user_response(&self) -> bool {
        self.modal_dialog_block_reason_filtered(false, false)
            .is_some()
            || self.omitted_entries_dialog_visible()
    }

    /// Consume one completed close dispatch after leaving every detached projection.
    /// True means this batch owns return policy (including the modal no-op), so its
    /// callers must not send the ordinary-window Focus as well.
    pub(crate) fn apply_detached_close_batch(
        &mut self,
        ctx: &egui::Context,
        owners: &[DetachedCloseOwner],
        reason: &'static str,
    ) -> bool {
        let mut responsible = owners.iter().filter(|owner| {
            owner.cause == ViewerCloseCause::User && owner.main_return != MainReturn::Keep
        });
        let Some(owner) = responsible.next() else {
            return false;
        };
        let extra_owner = responsible.next();
        debug_assert!(
            extra_owner.is_none(),
            "multiple return owners in a close batch"
        );
        debug_assert_eq!(
            self.projected_viewer_context_id(),
            self.viewer_context_main()
        );
        if self.main_waits_for_user_response() {
            return true;
        }
        let action = match owner.main_return {
            MainReturn::Keep => unreachable!(),
            MainReturn::Tray | MainReturn::NotRunning
                if self.settings.minimize_to_tray_on_close
                    && self.detached_window_manager.is_empty()
                    && !self.tray_resident_media_session_present() =>
            {
                MainReturnAction::HideToTray
            }
            _ => MainReturnAction::Minimize,
        };
        #[cfg(test)]
        if RETURN_EFFECTS.with(|effects| {
            let mut effects = effects.borrow_mut();
            if let Some(actions) = effects.as_mut() {
                actions.push(action);
                true
            } else {
                false
            }
        }) {
            return true;
        }
        match action {
            MainReturnAction::HideToTray => self.hide_to_tray(ctx),
            MainReturnAction::Minimize => {
                if let Some(hwnd) = self.main_hwnd {
                    crate::window_activation::minimize_main_without_activation(hwnd, reason);
                }
            }
        }
        true
    }

    pub(crate) fn capture_detached_close_owner(
        &self,
        lease: DetachedSessionLease,
        cause: ViewerCloseCause,
    ) -> Option<DetachedCloseOwner> {
        let runtime = self.detached_window_manager.runtime(lease.window_id)?;
        Some(DetachedCloseOwner {
            lease,
            purpose: runtime.purpose(),
            placement_origin: runtime.placement_origin(),
            main_return: runtime.main_return(),
            cause,
        })
    }

    pub(super) fn projected_detached_close_owner(
        &self,
        cause: ViewerCloseCause,
    ) -> Option<DetachedCloseOwner> {
        self.detached_viewer_window_id().and_then(|id| {
            self.capture_detached_close_owner(Self::detached_session_lease(id), cause)
        })
    }

    pub(crate) fn focus_main_after_detached_close_if_idle(
        &self,
        ctx: &egui::Context,
        owner: DetachedCloseOwner,
        reason: &'static str,
    ) {
        if owner.policy().main_focus == DetachedCloseFocus::Existing {
            self.focus_main_after_detached_window_close_if_idle(ctx, reason);
        }
    }

    pub(super) fn begin_detached_close_owner(
        &mut self,
        owner: DetachedCloseOwner,
        reason: &'static str,
    ) {
        if self.active_detached_window_id() == Some(owner.lease.window_id) {
            self.begin_active_detached_session_close(reason);
        } else if self.detached_window_state(owner.lease.window_id).is_some() {
            self.transition_detached_window_state(
                owner.lease.window_id,
                DetachedWindowState::Closing,
                reason,
            );
        }
    }

    pub(super) fn finish_detached_close_owner(
        &mut self,
        owner: DetachedCloseOwner,
        reason: &'static str,
    ) {
        if self.active_detached_window_id() == Some(owner.lease.window_id) {
            self.finish_active_detached_session_close_owned(Some(owner), reason);
        } else {
            self.retire_terminal_detached_viewport_identity_owned(owner, reason);
        }
    }

    /// Resolve the window this action would switch. A mounted viewer owns its
    /// own lease; a root action with no reader targets the active at-rest window.
    pub(super) fn detached_toggle_target_lease(&self) -> Option<DetachedSessionLease> {
        let id = self.detached_viewer_window_id().or_else(|| {
            (self.projected_viewer_context_id() == self.viewer_context_main()
                && self.fullscreen_idx.is_none())
            .then(|| self.active_detached_window_id())
            .flatten()
        })?;
        self.detached_window_manager
            .reusable_session_lease(id)
            .then_some(Self::detached_session_lease(id))
    }

    pub(crate) fn browser_view_blocks_detached_toggle(&self) -> bool {
        self.detached_toggle_target_lease()
            .and_then(|lease| self.detached_window_manager.runtime(lease.window_id))
            .is_some_and(|runtime| runtime.purpose() == DetachedWindowPurpose::BrowserView)
    }

    pub(super) fn browser_view_detached_toggle_warning(&self) -> String {
        let key = self
            .keymap
            .first_chord_label(crate::keymap::KeyAction::ToggleDetachedViewerMode);
        let action = key.as_deref().unwrap_or("別ウィンドウ表示の切り替え");
        format!("外部から開いた窓では {action} は使えません")
    }
}

pub(crate) const BROWSER_VIEW_TOGGLE_DISABLED_REASON: &str =
    "外部から開いた窓では別ウィンドウ表示の切り替えは使えません";
