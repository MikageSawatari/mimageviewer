//! Transfer approved child lifetimes at their existing application owner.
use super::App;

/// Authority for an existing egui registration and its root command sink.
/// Capturing never creates a registration; taking this value transfers approval once.
#[cfg(windows)]
#[derive(Debug, Clone)]
pub(super) struct ViewportCommandBinding {
    context: egui::Context,
    registration: egui::ViewportRegistration,
    popup_close: Option<ViewportPopupCloseRequest>,
}

/// One command owned by this exact viewport lifetime, dropped with its binding.
#[cfg(windows)]
#[derive(Debug, Clone, Copy)]
struct ViewportPopupCloseRequest {
    registration: egui::ViewportRegistration,
    popup_id: egui::Id,
}

#[cfg(windows)]
impl ViewportCommandBinding {
    pub(super) fn capture(context: &egui::Context, id: egui::ViewportId) -> Option<Self> {
        context.viewport_registration(id).map(|registration| Self {
            context: context.clone(),
            registration,
            popup_close: None,
        })
    }
    pub(super) fn viewport_id(&self) -> egui::ViewportId {
        self.registration.viewport_id()
    }
    pub(super) fn registration(&self) -> egui::ViewportRegistration {
        self.registration
    }
    pub(super) fn transfer_retirement(self) {
        self.context.approve_viewport_retirement(self.registration);
    }
}

impl App {
    /// The existing rendered binding is authoritative for ROOT forwarding.
    /// Embedded input and direct handler calls use their current viewport.
    pub(crate) fn fullscreen_popup_display_viewport(
        &self,
        ctx: &egui::Context,
    ) -> egui::ViewportId {
        #[cfg(windows)]
        if ctx.viewport_id() == egui::ViewportId::ROOT
            && !self.fullscreen_embedded_still_active()
            && let Some(binding) = &self.fullscreen_viewport_binding
        {
            return binding.viewport_id();
        }
        ctx.viewport_id()
    }

    pub(crate) fn close_fullscreen_popup_in_display_viewport(
        &mut self,
        ctx: &egui::Context,
        popup_id: egui::Id,
    ) {
        let display = self.fullscreen_popup_display_viewport(ctx);
        if display == ctx.viewport_id() {
            egui::Popup::close_id(ctx, popup_id);
            return;
        }
        #[cfg(windows)]
        if let Some(binding) = &mut self.fullscreen_viewport_binding {
            binding.popup_close = Some(ViewportPopupCloseRequest {
                registration: binding.registration,
                popup_id,
            });
            ctx.request_repaint_of(display);
        }
    }

    /// Apply before this display pass's early close/key handlers. Its input
    /// snapshot still retains the popup, so a child Escape twin is owned too.
    pub(crate) fn apply_fullscreen_popup_close_request(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        if let Some(binding) = &mut self.fullscreen_viewport_binding
            && binding.viewport_id() == ctx.viewport_id()
            && let Some(request) = binding.popup_close.take()
            && ctx.viewport_registration(ctx.viewport_id()) == Some(request.registration)
        {
            egui::Popup::close_id(ctx, request.popup_id);
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    #[cfg(windows)]
    pub(crate) fn accept_active_detached_window_close(
        &mut self,
        ctx: &egui::Context,
        window_id: u64,
        reason: &'static str,
    ) -> Option<(bool, Option<super::DetachedCloseOwner>)> {
        let is_active = self
            .active_detached_session
            .is_some_and(|session| session.window_id == window_id);
        if !is_active {
            return None;
        }
        if self.sidecar_restore_target_window_id() == Some(window_id) {
            return Some((false, None));
        }
        let allowed = match self.with_window_viewer_context_state(window_id, |app| {
            !app.viewer_mutation_modal_active()
                && !app.depth_independent_modal_owned_by(app.edit_request_owner_context())
        }) {
            Ok(allowed) => allowed,
            Err(error) => {
                crate::logger::log(format!(
                    "detached_close_owner_unavailable window_id={window_id} error={error:?}"
                ));
                return Some((false, None));
            }
        };
        if !allowed {
            return Some((false, None));
        }
        let close_owner = self.capture_detached_close_owner(
            Self::detached_session_lease(window_id),
            super::ViewerCloseCause::User,
        );
        if self.active_detached_context_is_at_rest() {
            let accepted = self.close_current_active_viewer_context(ctx);
            return Some((accepted, accepted.then_some(close_owner).flatten()));
        }
        self.transfer_terminal_close_return(
            self.projected_viewer_context_id(),
            super::ViewerCloseCause::User,
        );
        self.begin_active_detached_session_close(reason);
        self.finish_active_detached_session_close_owned(close_owner, reason);
        if let Err(error) = self.close_fullscreen_to_completion(ctx) {
            crate::logger::log(format!(
                "detached_close_terminal_failed window_id={window_id} error={error:?}"
            ));
        }
        Some((true, close_owner))
    }

    pub(super) fn accept_viewport_close_request(
        &mut self,
        ctx: &egui::Context,
        viewport_id: egui::ViewportId,
    ) -> eframe::ViewportCloseResponse {
        use eframe::ViewportCloseResponse;
        #[cfg(windows)]
        if let Some(window_id) = self
            .detached_window_manager
            .ids()
            .into_iter()
            .find(|id| Self::detached_image_window_viewport_id(*id) == viewport_id)
        {
            // This backend lifecycle hook runs after output commands were
            // processed, including native Close before the next root input.
            // App-originated closes inside an output use the shared close owner
            // directly and must retain their still-undelivered mode command.
            self.detached_window_manager
                .retire_mode_command_after_output(window_id);
            // A real backend request may be the first callback for this existing
            // owner. Capture its existing registration before the owner is removed.
            self.capture_detached_viewport_registration(ctx, window_id);
            let (accepted, owners) = self.request_detached_image_window_close_by_ids_owned(
                ctx,
                &[window_id],
                "viewport_close_request",
                None,
            );
            // The backend consumes retirement approval immediately after this hook.
            // Apply main's return while the real main context is projected, before
            // handing that approval back to the backend.
            self.finish_detached_user_close_batch(ctx, &owners, "viewport_close_request");
            return if accepted {
                ViewportCloseResponse::RetirementTransferred
            } else {
                ViewportCloseResponse::Cancel
            };
        }
        // The standalone fullscreen surface has its own existing owner. Other
        // application/tool viewports retain the backend's UI delegation contract.
        #[cfg(windows)]
        if let Some(output @ super::ShownViewportOutput::Standalone { owner, .. }) =
            self.fs_viewport_output
            && self
                .fs_viewport_output
                .is_some_and(|output| output.viewport_id() == viewport_id)
        {
            let allowed = self
                .with_viewer_context(owner, |app| {
                    !app.viewer_mutation_modal_active()
                        && !app.sidecar_restore_blocks_projected_context()
                })
                .unwrap_or(false);
            if !allowed {
                return ViewportCloseResponse::Cancel;
            }
            // The backend callback can precede the first UI capture. Capture only
            // an existing registration; a different stored binding is not ours to take.
            let binding = if self
                .fullscreen_viewport_binding
                .as_ref()
                .is_some_and(|binding| binding.viewport_id() == viewport_id)
            {
                self.fullscreen_viewport_binding.take()
            } else {
                ViewportCommandBinding::capture(ctx, viewport_id)
            };
            let Some(binding) = binding else {
                return ViewportCloseResponse::DelegateToUi;
            };
            self.transfer_terminal_close_return(owner, super::ViewerCloseCause::User);
            binding.transfer_retirement();
            let result =
                self.with_viewer_context(owner, |app| app.close_fullscreen_to_completion(ctx));
            match result {
                Err(error) => crate::logger::log(format!(
                    "fullscreen_viewport_close_owner_failed error={error:?}"
                )),
                Ok(Err(error)) => {
                    crate::logger::log(format!("fullscreen_viewport_close_failed error={error:?}"))
                }
                Ok(Ok(())) => {}
            }
            // Retirement may already have consumed this exact lifetime.
            self.release_shown_standalone_output(output, false);
            return ViewportCloseResponse::RetirementTransferred;
        }
        ViewportCloseResponse::DelegateToUi
    }
}

#[cfg(all(test, windows))]
mod section1463_retirement_tests {
    use super::*;
    use crate::app::detached_close::{MainReturnAction, MainReturnEffectsGuard};
    use crate::app::detached_window_manager::DetachedWindowPurpose;
    use crate::app::external_open::MainReturn;
    use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
    use crate::app::{DetachedSource, ViewerCloseCause, ViewerPresentation};
    use crate::fs_animation::FsCacheEntry;
    use crate::grid_item::GridItem;

    const ACTIVE: u64 = 1_463_951;
    const PASSIVE: u64 = ACTIVE + 1;
    const SIBLING: u64 = ACTIVE + 2;

    fn fixture(ctx: &egui::Context) -> AppTestEnv {
        let mut app = setup_app();
        app.window_visible = true;
        app.fs_cache.insert(91, FsCacheEntry::Failed);
        app.detached_window_manager
            .create_with_purpose(
                ACTIVE,
                true,
                DetachedWindowPurpose::BrowserView,
                MainReturn::Minimize,
                crate::app::detached_window_manager::DetachedPlacementOrigin::Requested,
            )
            .unwrap();
        app.build_active_context_for_test(Some(ACTIVE), DetachedSource::Image, |viewer| {
            viewer.items = vec![GridItem::Image(std::path::PathBuf::from("close-test.png"))];
            viewer.visible_indices = vec![0];
            viewer.selected = Some(0);
            viewer.fullscreen_idx = Some(0);
            viewer.fs_cache.insert(0, FsCacheEntry::Failed);
            viewer.viewer_presentation = ViewerPresentation::DetachedWindow;
        });
        app.fs_viewport_output =
            Some(crate::app::ShownViewportOutput::Detached { window_id: ACTIVE });
        for id in [ACTIVE, PASSIVE] {
            if id == PASSIVE {
                app.detached_window_manager
                    .create_with_purpose(
                        id,
                        false,
                        DetachedWindowPurpose::Normal,
                        MainReturn::Keep,
                        crate::app::detached_window_manager::DetachedPlacementOrigin::Saved,
                    )
                    .unwrap();
                app.build_window_context_for_test(id, |viewer| {
                    viewer.fs_cache.insert(92, FsCacheEntry::Failed);
                });
            }
            ctx.set_embed_viewports(false);
            ctx.show_viewport_deferred(
                App::detached_image_window_viewport_id(id),
                Default::default(),
                |_, _| {},
            );
            app.capture_detached_viewport_registration(ctx, id);
        }
        app
    }

    fn focus_count(output: &egui::FullOutput) -> usize {
        output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(0, |viewport| {
                viewport
                    .commands
                    .iter()
                    .filter(|command| matches!(command, egui::ViewportCommand::Focus))
                    .count()
            })
    }

    #[test]
    fn section1463_active_passive_batch_returns_owners_then_applies_once_outside_projection() {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        app.detached_window_manager
            .create_with_purpose(
                SIBLING,
                false,
                DetachedWindowPurpose::Normal,
                MainReturn::Keep,
                crate::app::detached_window_manager::DetachedPlacementOrigin::Saved,
            )
            .unwrap();
        let sibling = app.build_window_context_for_test(SIBLING, |viewer| {
            viewer.fs_cache.insert(93, FsCacheEntry::Failed);
        });
        let effects = MainReturnEffectsGuard::install();
        let output = ctx.run_pass(Default::default(), |ctx| {
            let (accepted, owners) = app.request_detached_image_window_close_by_ids_owned(
                ctx,
                &[ACTIVE, PASSIVE],
                "section1463_mixed_batch",
                None,
            );
            assert!(accepted);
            assert_eq!(owners.len(), 2);
            assert!(
                owners
                    .iter()
                    .all(|owner| owner.cause == ViewerCloseCause::User)
            );
            assert!(app.detached_window_manager.runtime(ACTIVE).is_none());
            assert!(app.detached_window_manager.runtime(PASSIVE).is_none());
            assert_eq!(app.projected_viewer_context_id(), app.viewer_context_main());
            assert!(
                effects.actions().is_empty(),
                "owned close does not apply main return"
            );
            app.finish_detached_user_close_batch(ctx, &owners, "section1463_mixed_batch");
            assert_eq!(effects.actions(), vec![MainReturnAction::Minimize]);
        });
        assert_eq!(focus_count(&output), 0);
        assert!(app.fs_cache.contains_key(&91));
        assert!(
            app.with_viewer_context_ref(sibling, |viewer| viewer.fs_cache().contains_key(&93))
                .unwrap()
        );
        assert!(app.detached_window_manager.runtime(SIBLING).is_some());
        output.drop_without_applying_deltas();
    }

    #[test]
    fn section1463_close_hook_returns_main_before_backend_consumes_retirement_approval() {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        let viewport = App::detached_image_window_viewport_id(ACTIVE);
        let registration = ctx.viewport_registration(viewport).unwrap();
        let effects = MainReturnEffectsGuard::install();
        let response = app.accept_viewport_close_request(&ctx, viewport);
        assert!(matches!(
            response,
            eframe::ViewportCloseResponse::RetirementTransferred
        ));
        assert_eq!(effects.actions(), vec![MainReturnAction::Minimize]);
        assert_eq!(app.projected_viewer_context_id(), app.viewer_context_main());
        assert!(app.detached_window_manager.runtime(ACTIVE).is_none());
        assert_eq!(ctx.viewport_registration(viewport), Some(registration));
        assert!(
            ctx.has_pending_viewport_retirements(),
            "approval waits until the hook returns"
        );
        let approvals = ctx.take_approved_viewport_retirements();
        assert!(
            approvals
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::RetireApproved(_)))
        );
        assert_eq!(
            effects.actions().len(),
            1,
            "backend transfer does not replay main return"
        );
    }

    #[test]
    fn section1463_ui_deferred_close_delivers_owner_before_the_same_run_leaves_projection() {
        let ctx = egui::Context::default();
        let mut app = fixture(&ctx);
        let effects = MainReturnEffectsGuard::install();
        let mut captured = None;
        let results = app
            .with_active_viewer_context(|viewer| {
                let owner = viewer
                    .projected_detached_close_owner(ViewerCloseCause::User)
                    .unwrap();
                captured = Some(owner);
                viewer
                    .video_presentation_transition
                    .reset_stable(ViewerPresentation::DetachedWindow);
                viewer.video_presentation_transition.request_transition(
                    ViewerPresentation::MainWindow,
                    false,
                    false,
                    0,
                    None,
                    None,
                );
                let mut results = viewer.handle_fs_navigation(
                    &ctx,
                    true,
                    false,
                    None,
                    None,
                    None,
                    crate::ui_fullscreen::FsPageNav::None,
                    None,
                    0,
                );
                assert!(results.is_empty());
                assert!(
                    viewer
                        .video_presentation_transition
                        .has_pending_terminal_close()
                );
                assert!(effects.actions().is_empty());
                results.detached.extend(
                    viewer
                        .execute_video_presentation_transition_effects_owned(&ctx)
                        .detached_close_owner,
                );
                assert!(viewer.fullscreen_idx.is_none());
                assert!(
                    !viewer
                        .video_presentation_transition
                        .has_pending_terminal_close()
                );
                assert_eq!(results.detached, vec![owner]);
                results
            })
            .unwrap();
        assert_eq!(app.projected_viewer_context_id(), app.viewer_context_main());
        assert!(
            effects.actions().is_empty(),
            "main is untouched inside the viewer projection"
        );
        assert_eq!(results.detached, vec![captured.unwrap()]);
        app.finish_detached_user_close_batch(&ctx, &results.detached, "section1463_same_run");
        assert_eq!(effects.actions(), vec![MainReturnAction::Minimize]);
    }
}
