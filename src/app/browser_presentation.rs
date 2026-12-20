//! Request-owned creation values; existing runtimes remain the sole placement store.
use super::detached_window_manager::{DetachedPlacementOrigin, DetachedWindowPurpose};
use super::external_open::MainReturn;
use super::*;

#[derive(Clone, Copy, Debug)]
pub(crate) struct DetachedWindowSeed {
    pub(crate) purpose: DetachedWindowPurpose,
    pub(crate) main_return: MainReturn,
    pub(crate) placement_origin: DetachedPlacementOrigin,
    pub(crate) placement: Option<crate::detached_window_geometry::PhysicalWindowPlacement>,
}

impl DetachedWindowSeed {
    fn placement_origin(
        placement: Option<crate::detached_window_geometry::PhysicalWindowPlacement>,
    ) -> DetachedPlacementOrigin {
        if placement.is_some() {
            DetachedPlacementOrigin::Requested
        } else {
            DetachedPlacementOrigin::Saved
        }
    }

    pub(crate) fn normal(
        placement: Option<crate::detached_window_geometry::PhysicalWindowPlacement>,
    ) -> Self {
        Self {
            purpose: DetachedWindowPurpose::Normal,
            main_return: MainReturn::Keep,
            placement,
            placement_origin: Self::placement_origin(placement),
        }
    }

    pub(crate) fn for_adoption(adoption: ViewerOpenAdoption) -> Self {
        match adoption.request().map(|request| request.intent) {
            Some(ViewerOpenIntent::ExternalView {
                placement,
                main_return,
            }) => Self {
                purpose: DetachedWindowPurpose::BrowserView,
                placement,
                main_return,
                placement_origin: Self::placement_origin(placement),
            },
            Some(ViewerOpenIntent::ExternalViewReceived { .. }) => {
                panic!("external view reached window creation before adoption")
            }
            _ => Self::normal(None),
        }
    }
}

impl App {
    /// The caller has passed all refusal/requeue gates and acquired its path lease.
    /// Until this boundary the received request contains no return policy.
    pub(super) fn adopt_external_view_request(
        &mut self,
        request: ViewerOpenRequest,
        source: StartupOpenPathSource,
        ctx: &egui::Context,
    ) -> ViewerOpenRequest {
        if matches!(source, StartupOpenPathSource::Bookmark) {
            return request; // the first bookmark admission already relinquished it
        }
        let inherited = self.detached_window_manager.relinquish_main_return();
        if !matches!(
            request.intent,
            ViewerOpenIntent::ExternalViewReceived { .. }
        ) {
            return request;
        }
        let main_return = if matches!(source, StartupOpenPathSource::InitialStartup) {
            MainReturn::NotRunning
        } else {
            inherited.unwrap_or_else(|| self.external_view_main_return_now(ctx))
        };
        request.adopt_external_view(main_return)
    }

    pub(super) fn external_view_main_return_now(&self, ctx: &egui::Context) -> MainReturn {
        if !self.window_visible {
            MainReturn::Tray
        } else if self.main_hwnd.map_or_else(
            || {
                ctx.input(|input| {
                    input
                        .raw
                        .viewports
                        .get(&egui::ViewportId::ROOT)
                        .and_then(|viewport| viewport.minimized)
                        .unwrap_or(false)
                })
            },
            crate::window_activation::main_window_is_minimized,
        ) {
            MainReturn::Minimize
        } else {
            MainReturn::Keep
        }
    }

    pub(super) fn install_detached_window_seed(
        &mut self,
        id: u64,
        linked: bool,
        seed: DetachedWindowSeed,
    ) -> Result<(), detached_window_manager::DetachedWindowCreationConflict> {
        self.detached_window_manager.create_with_purpose(
            id,
            linked,
            seed.purpose,
            seed.main_return,
            seed.placement_origin,
        )?;
        if let Some(placement) = seed.placement {
            let placement = if Self::detached_window_runtime_placement_is_usable(placement) {
                placement
            } else {
                self.detached_viewer_window_placement()
            };
            self.set_detached_window_runtime_placement(id, placement, "request_creation_seed");
        }
        Ok(())
    }

    /// Every production creation site checks the contract; a release build logs a
    /// programming error without rewriting the already-created runtime's purpose.
    pub(super) fn checked_install_detached_window_seed(
        &mut self,
        id: u64,
        linked: bool,
        seed: DetachedWindowSeed,
    ) {
        let result = self.install_detached_window_seed(id, linked, seed);
        if let Err(error) = result {
            crate::logger::log(format!(
                "detached_creation_contract_mismatch error={error:?}"
            ));
            debug_assert!(false, "detached creation contract mismatch: {error:?}");
        }
    }

    pub(super) fn browser_linked_viewer_session(&self) -> bool {
        self.viewer_session_is_detached()
            && self
                .detached_viewer_window_id()
                .and_then(|id| self.detached_window_manager.runtime(id))
                .is_some_and(|runtime| {
                    runtime.linked && runtime.purpose() == DetachedWindowPurpose::BrowserView
                })
    }

    pub(super) fn browser_overlay_adoption(adoption: ViewerOpenAdoption) -> bool {
        adoption
            .request()
            .is_some_and(|request| request.intent.is_adopted_external_view())
    }

    pub(super) fn external_view_adoption_for_target(
        &mut self,
        adoption: ViewerOpenAdoption,
        supports_session: bool,
        ctx: &egui::Context,
    ) -> ViewerOpenAdoption {
        assert!(
            !matches!(
                adoption.request().map(|request| request.intent),
                Some(ViewerOpenIntent::ExternalViewReceived { .. })
            ),
            "external view reached presentation before adoption"
        );
        if Self::browser_overlay_adoption(adoption) && !supports_session {
            self.foreground_browser_open_refusal(adoption.request().unwrap().intent, ctx);
            adoption.with_preferences()
        } else {
            adoption
        }
    }

    /// Finish the old reader without inspecting an incoming list index. DirectMedia callers
    /// retain the prepared target path/request until this handoff completes, then install it.
    pub(super) fn prepare_browser_overlay_open(&mut self, ctx: &egui::Context) -> bool {
        self.restore_for_browser_overlay(ctx);
        if !self.settings.detached_viewer_open_images_in_window {
            let linked = self
                .detached_window_manager
                .ids()
                .into_iter()
                .filter(|id| {
                    self.detached_window_manager
                        .runtime(*id)
                        .is_some_and(|runtime| runtime.linked)
                })
                .collect::<Vec<_>>();
            for id in linked {
                let Some(owner) = self.capture_detached_close_owner(
                    Self::detached_session_lease(id),
                    ViewerCloseCause::BrowserReplacement,
                ) else {
                    continue;
                };
                if self.detached_viewer_window_id() == Some(id) {
                    self.begin_detached_close_owner(owner, "browser_replacement");
                    if self.close_fullscreen_to_completion(ctx).is_err() {
                        return false;
                    }
                    self.finish_detached_close_owner(owner, "browser_replacement");
                } else {
                    self.close_detached_image_windows_by_ids_with_cause(
                        ctx,
                        &[id],
                        "browser_replacement",
                        None,
                        ViewerCloseCause::BrowserReplacement,
                    );
                }
            }
        }
        // External targets use the existing independent/media
        // handoff before their reader is built, without looking up an incoming idx.
        if self.active_detached_context_exists()
            && !self.park_and_close_current_active_detached_viewer(ctx)
        {
            return false;
        }
        if !self.viewer_session_is_detached()
            && (self.fullscreen_idx.is_some() || self.direct_media_reader_active())
            && self.close_fullscreen_to_completion(ctx).is_err()
        {
            return false;
        }
        // Browser requests always create a decorated window, never inherit F11.
        self.clear_detached_viewer_borderless_fullscreen_state("browser_creation");
        true
    }

    /// Consumed list terminals retain the adopted request; replaced owners never call this.
    pub(crate) fn foreground_external_view_terminal(
        &mut self,
        adoption: ViewerOpenAdoption,
        ctx: &egui::Context,
    ) {
        if let Some(request) = adoption.request()
            && request.intent.is_adopted_external_view()
        {
            #[cfg(test)]
            if super::external_view_dialog::test_effects::intercept(
                self.external_view_main_return_now(ctx),
                egui::ViewportId::ROOT,
            ) {
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
                return;
            }
            self.foreground_browser_open_refusal(request.intent, ctx);
        }
    }

    pub(super) fn foreground_browser_open_refusal(
        &mut self,
        intent: ViewerOpenIntent,
        ctx: &egui::Context,
    ) {
        if intent.is_browser_overlay() {
            if let (Some(hwnd), Some(slot)) = (self.main_hwnd, self.placement_slot.as_ref()) {
                let state = crate::window_activation::activate_main_window(
                    hwnd,
                    slot,
                    ctx,
                    "browser open refusal",
                );
                if state == crate::window_activation::ActivationState::TrayHidden {
                    self.sync_after_restore(ctx);
                }
            }
            // The main UI command belongs to this same refusal, including headless tests.
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
        }
    }

    // Reveal a tray-hidden main without taking foreground; preserve minimization.
    // Retiring prior show focus and synchronizing tray state retain their owners.
    pub(super) fn restore_for_browser_overlay(&mut self, ctx: &egui::Context) {
        use crate::window_activation::MainRestorePolicy;
        for id in self.detached_window_manager.ids() {
            self.detached_window_manager
                .relinquish_pending_show_focus(id);
        }
        if let (Some(hwnd), Some(slot)) = (self.main_hwnd, self.placement_slot.as_ref()) {
            crate::window_activation::restore_main_window_with_policy(
                hwnd,
                slot,
                ctx,
                "browser overlay",
                MainRestorePolicy::PreserveForeground,
            );
        }
        self.sync_after_restore_with_policy(ctx, MainRestorePolicy::PreserveForeground);
    }
}
