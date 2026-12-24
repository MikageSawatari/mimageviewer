//! Browser and XButton input for the additional assignment screens.
use super::*;
pub(super) type AddedScreenNavigationIdentity = (
    PresentationDestination,
    Option<usize>,
    u64,
    Option<crate::keymap::OperationScreenId>,
    bool,
    bool,
    bool,
    bool,
);
impl App {
    pub(super) fn added_screen_navigation_identity(&self) -> AddedScreenNavigationIdentity {
        #[cfg(windows)]
        let transitioning = self.video_presentation_transition.is_transitioning();
        #[cfg(not(windows))]
        let transitioning = false;
        (
            self.page_turn_destination(),
            self.fullscreen_idx,
            self.items_generation,
            self.assigned_navigation_screen(),
            self.any_modal_dialog_open_for_fullscreen_keys(),
            self.pending_return_to_parent.is_pending(),
            self.fs_navigation_sequence_blocks_new_target(),
            transitioning,
        )
    }
    pub(crate) fn added_screen_navigation_receiver(&self, ctx: &egui::Context) -> bool {
        let viewport = if matches!(
            self.viewer_chrome_surface(),
            crate::ui_helpers::ViewerChromeSurface::MainEmbedded
        ) {
            egui::ViewportId::ROOT
        } else {
            self.fullscreen_viewport_id()
        };
        ctx.viewport_id() == viewport
    }
    pub(crate) fn drain_added_screen_navigation_with_screens(
        &mut self,
        ctx: &egui::Context,
        opened: &[crate::keymap::OperationScreenId],
    ) -> Option<crate::app::gamepad_input::MouseButtonDispatchResult> {
        if !self.added_screen_navigation_receiver(ctx) {
            return None;
        }
        let (back, forward) = crate::take_pending_mouse_nav();
        self.dispatch_added_screen_mouse_navigation_with_screens(ctx, back, forward, opened)
    }
    pub(super) fn merge_added_screen_navigation(
        &mut self,
        before: AddedScreenNavigationIdentity,
        result: crate::app::gamepad_input::MouseButtonDispatchResult,
        action: &mut FsKeyAction,
    ) {
        let terminal = result.navigation.is_some()
            || result.script_slot.is_some()
            || !result.close_results.is_empty()
            || before != self.added_screen_navigation_identity();
        action.mouse_nav = result.navigation;
        action.script_slot = result.script_slot;
        #[cfg(windows)]
        {
            for owner in result.close_results.detached {
                debug_assert!(
                    action
                        .detached_close_owner
                        .is_none_or(|known| known == owner)
                );
                action.detached_close_owner = Some(owner);
            }
        }
        action.page_transition = match self.fullscreen_idx {
            None => FsKeyPageTransition::Closed,
            Some(idx) if terminal => FsKeyPageTransition::Rebased { idx },
            Some(_) => FsKeyPageTransition::Unchanged,
        };
    }
    pub(super) fn finish_added_screen_navigation(
        &mut self,
        ctx: &egui::Context,
        before: AddedScreenNavigationIdentity,
        result: crate::app::gamepad_input::MouseButtonDispatchResult,
    ) -> bool {
        let terminal = result.navigation.is_some()
            || result.script_slot.is_some()
            || !result.close_results.is_empty();
        if let Some(nav) = result.navigation {
            self.mouse_ring_nav = Some(Box::new(nav));
        }
        #[cfg(windows)]
        self.apply_detached_close_batch(
            ctx,
            &result.close_results.detached,
            "assigned_screen_navigation",
        );
        terminal || before != self.added_screen_navigation_identity()
    }
    fn assigned_navigation_screen(&self) -> Option<crate::keymap::OperationScreenId> {
        self.page_overview
            .session()
            .is_some()
            .then_some(crate::keymap::OperationScreenId::PageOverview)
            .or_else(|| self.assigned_edit_screen())
    }

    pub(crate) fn added_screen_has_navigation_assignments(&self) -> bool {
        self.added_screen_has_navigation_assignments_with_screens(
            crate::assigned_route::NEW_ASSIGNMENT_SCREENS,
        )
    }
    pub(super) fn added_screen_has_navigation_assignments_with_screens(
        &self,
        opened: &[crate::keymap::OperationScreenId],
    ) -> bool {
        use crate::assigned_route::{AssignmentSlot, AssignmentSource};
        let Some(screen) = self.assigned_navigation_screen() else {
            return false;
        };
        use crate::ring_shortcut::MouseButtonSlot;
        opened.contains(&screen)
            && [MouseButtonSlot::Back, MouseButtonSlot::Forward]
                .into_iter()
                .any(|slot| {
                    crate::assigned_route::resolve(
                        &self.settings.ring_shortcuts,
                        screen,
                        AssignmentSlot::Button(slot),
                        opened,
                    )
                    .source
                        == AssignmentSource::Screen
                })
    }

    /// Same forward precedence and Browser/XButton coalescing as the image path.
    pub(crate) fn dispatch_added_screen_mouse_navigation_with_screens(
        &mut self,
        ctx: &egui::Context,
        back: crate::MouseNavPresses,
        forward: crate::MouseNavPresses,
        opened: &[crate::keymap::OperationScreenId],
    ) -> Option<crate::app::gamepad_input::MouseButtonDispatchResult> {
        use crate::assigned_route::{AssignmentSlot, AssignmentSource};
        let Some(screen) = self.assigned_navigation_screen() else {
            return None;
        };
        use crate::ring_shortcut::MouseButtonSlot;
        let mouse_back = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra1));
        let mouse_forward = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Extra2));
        let (slot, repeat) = if mouse_forward || forward.count > 0 {
            (
                MouseButtonSlot::Forward,
                !(mouse_forward || forward.has_non_repeat),
            )
        } else if mouse_back || back.count > 0 {
            (MouseButtonSlot::Back, !(mouse_back || back.has_non_repeat))
        } else {
            return None;
        };
        let resolved = crate::assigned_route::resolve(
            &self.settings.ring_shortcuts,
            screen,
            AssignmentSlot::Button(slot),
            opened,
        );
        if resolved.source != AssignmentSource::Screen {
            return None;
        }
        if crate::keyboard_input::keyboard_input_permits(ctx)
            .current_level
            .is_none()
            || (!(screen.is_edit()
                && matches!(resolved.action, crate::ring_shortcut::RingActionId::Key(_)))
                && (self.ime_input_active(ctx)
                    || self
                        .keyboard_owner_for_pass(ctx)
                        .blocks_legacy_keymap_shortcuts()))
        {
            return None;
        }
        if screen.is_edit() {
            self.prepare_edit_key_pass(ctx);
        }
        let result = self.dispatch_mouse_button_with_repeat_and_screens(
            ctx,
            slot,
            crate::app::ActionSurface::Viewer,
            "page-overview-mouse",
            repeat,
            opened,
        );
        result.dispatched_action.is_some().then_some(result)
    }
}
