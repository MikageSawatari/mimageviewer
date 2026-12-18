//! App-global service progress. No UI input, presentation adoption, or UI mounts.
use super::App;

impl App {
    pub(super) fn service_app_logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // Capture modal ownership before any receipt/terminal changes it.
        let lifecycle = self.accept_root_lifecycle_before_frame(ctx);
        self.diagnostics_export.poll();
        self.edit_preview_repaint_ctx = Some(ctx.clone());
        self.poll_cover_rotation_cache(ctx);
        self.service_capture_main_window(ctx, frame);
        self.poll_ref_board_main_request(ctx);
        if self.settings.minimize_to_tray_on_close || self.tray_controller.is_some() {
            self.service_tray_requests(ctx);
        }
        self.service_root_lifecycle_tray_checkpoint(ctx, lifecycle);
        self.service_folder_pane_visibility(ctx);
        self.sync_tray_resident_media_wake();

        self.service_book_order(ctx);
        self.poll_composition_editor_save_receipts(ctx);
        self.resume_composition_editor_root_close(ctx);
        self.service_settings_family_operation(ctx);
        self.poll_browser_integration(ctx);
        self.poll_agent_permission_saver();
        self.service_image_folder_zip_exit(ctx);
        self.service_discarded_sidecar_restore(ctx);
        self.poll_spread_shift_service();
        self.poll_book_resume_meters(ctx);
        self.poll_book_bookmark_service_responses();
        self.service_cancelled_ai_terminals();
        self.poll_hq_model_setup(ctx);
        self.poll_user_upscale_models(ctx);
        self.service_sana_colorize_setup(ctx);
        self.light_v6_colorize_addon.set_repaint_context(ctx);
        if let Err(message) = self.light_v6_colorize_addon.request_scan() {
            crate::logger::log(format!("[V6 colorize] scan failed: {message}"));
            self.show_feedback_warning(format!("V6 着色の確認に失敗しました: {message}"));
        }
        if let Some(crate::addon::AddonEvent::Error { message }) =
            self.light_v6_colorize_addon.poll()
        {
            crate::logger::log(format!("[V6 colorize] addon failed: {message}"));
            self.show_feedback_warning(message);
        }
        if self.light_v6_colorize_addon.is_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.reconcile_sana_colorize_service(ctx);
        self.poll_loop_anim_tail(ctx);
        self.service_remote_session(ctx);
        self.service_folder_watch(ctx);
        self.service_periodic_folder_work(ctx);
        self.drain_gamepad_physical_input(ctx, std::time::Instant::now());
    }
}
