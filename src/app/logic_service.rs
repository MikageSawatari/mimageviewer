//! App-global service progress. No UI input, presentation adoption, or UI mounts.
use super::App;

impl App {
    #[cfg(windows)]
    pub(crate) fn schedule_settings_save(&mut self, ctx: &egui::Context, now: std::time::Instant) {
        let delay = std::time::Duration::from_secs(1);
        self.settings_save_due_at = Some(now + delay);
        ctx.request_repaint_after_for(delay, egui::ViewportId::ROOT);
    }

    #[cfg(test)]
    pub(crate) fn scheduled_settings_save_deadline_for_test(&self) -> Option<std::time::Instant> {
        self.settings_save_due_at
    }

    pub(crate) fn poll_scheduled_settings_save(
        &mut self,
        ctx: &egui::Context,
        now: std::time::Instant,
    ) {
        if let Some(deadline) = self.settings_save_due_at {
            if now >= deadline {
                self.settings_save_due_at = None;
                self.settings.save();
            } else {
                ctx.request_repaint_after_for(deadline - now, egui::ViewportId::ROOT);
            }
        }
    }

    pub(super) fn sync_normalize_boost_level(&self) {
        self.normalize_boost_level
            .set(self.settings.audio_normalize_boost_level.min(100));
    }

    #[cfg(windows)]
    pub(crate) fn sync_part_configuration(&mut self) {
        let mut configuration =
            super::stem_preparation::StemConfiguration::from_settings(&self.settings);
        configuration.states = self.stem_control.configuration.states;
        if configuration != self.stem_control.configuration {
            self.change_stem_configuration(configuration);
        } else {
            configuration.write_settings(&mut self.settings);
        }
    }

    pub(super) fn service_app_logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let default_waited_for_open =
            self.default_startup_target_pending && self.accepted_open_pending();
        // Capture modal ownership before any receipt/terminal changes it.
        let lifecycle = self.accept_root_lifecycle_before_frame(ctx);
        self.poll_scheduled_settings_save(ctx, std::time::Instant::now());
        self.diagnostics_export.poll();
        self.edit_preview_repaint_ctx = Some(ctx.clone());
        self.poll_cover_rotation_cache(ctx);
        self.service_capture_main_window(ctx, frame);
        self.poll_ref_board_main_request(ctx);
        self.service_tray_requests(ctx);
        self.poll_startup_registration();
        self.service_root_lifecycle_tray_checkpoint(ctx, lifecycle);
        self.service_folder_pane_visibility(ctx);
        self.sync_tray_resident_media_wake();

        self.service_book_order(ctx);
        self.poll_composition_editor_save_receipts(ctx);
        self.resume_composition_editor_root_close(ctx);
        self.service_settings_family_operation(ctx);
        self.sync_normalize_boost_level();
        #[cfg(windows)]
        self.sync_part_configuration();
        self.poll_stem_setup(ctx);
        self.poll_browser_integration(ctx);
        self.poll_agent_permission_saver();
        self.service_image_folder_zip_exit(ctx);
        self.service_discarded_sidecar_restore(ctx);
        self.poll_spread_shift_service();
        self.poll_book_resume_meters(ctx);
        self.poll_book_bookmark_service_responses();
        self.service_cancelled_ai_terminals();
        self.poll_hq_model_setup(ctx);
        if ctx.current_pass_index() == 0 {
            self.poll_trt_install(ctx);
        }
        self.poll_user_upscale_models(ctx);
        self.service_sana_colorize_setup(ctx);
        self.reconcile_sana_colorize_service(ctx);
        self.poll_loop_anim_tail(ctx);
        self.service_remote_session(ctx);
        if self.book_export_service_pending() {
            self.poll_book_op_pending(ctx);
        }
        self.service_folder_watch(ctx);
        self.service_periodic_folder_work(ctx);
        self.drain_gamepad_physical_input(ctx, std::time::Instant::now());
        // A service-only pass can consume the last open receipt without entering UI.
        // Wake the ROOT dispatch checkpoint once when that wait becomes eligible.
        if default_waited_for_open && self.default_startup_target_ready() {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
}
