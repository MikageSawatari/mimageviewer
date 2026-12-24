//! Browser and XButton input for the additional assignment screens.
use super::*;
impl App {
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
    ) -> bool {
        if !self.added_screen_navigation_receiver(ctx) {
            return false;
        }
        let (back, forward) = crate::take_pending_mouse_nav();
        self.dispatch_added_screen_mouse_navigation_with_screens(ctx, back, forward, opened)
    }
    fn assigned_navigation_screen(&self) -> Option<crate::keymap::OperationScreenId> {
        self.assigned_edit_screen().or_else(|| {
            self.page_overview
                .session()
                .is_some()
                .then_some(crate::keymap::OperationScreenId::PageOverview)
        })
    }

    pub(crate) fn added_screen_has_navigation_assignments(&self) -> bool {
        use crate::assigned_route::{AssignmentSlot, AssignmentSource};
        let Some(screen) = self.assigned_navigation_screen() else {
            return false;
        };
        use crate::ring_shortcut::MouseButtonSlot;
        let opened = crate::assigned_route::NEW_ASSIGNMENT_SCREENS;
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
    ) -> bool {
        use crate::assigned_route::{AssignmentSlot, AssignmentSource};
        let Some(screen) = self.assigned_navigation_screen() else {
            return false;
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
            return false;
        };
        let resolved = crate::assigned_route::resolve(
            &self.settings.ring_shortcuts,
            screen,
            AssignmentSlot::Button(slot),
            opened,
        );
        if resolved.source != AssignmentSource::Screen {
            return false;
        }
        if crate::keyboard_input::keyboard_input_permits(ctx)
            .current_level
            .is_none()
            || self.ime_input_active(ctx)
            || self
                .keyboard_owner_for_pass(ctx)
                .blocks_legacy_keymap_shortcuts()
        {
            return true;
        }
        self.dispatch_mouse_button_with_repeat_and_screens(
            ctx,
            slot,
            crate::app::ActionSurface::Viewer,
            "page-overview-mouse",
            repeat,
            opened,
        );
        true
    }
}
