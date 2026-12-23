use crate::previous_run_diagnostics::{PreviousRunReport, PreviousRunReportHandle};

/// Process-wide notice; viewer open/switch/close does not consume it.
#[derive(Default)]
pub(crate) enum PreviousRunNotice {
    Waiting(PreviousRunReportHandle),
    Visible(PreviousRunReport),
    #[default]
    Closed,
}

impl PreviousRunNotice {
    fn poll(&mut self, drawable: bool) {
        if drawable
            && let Self::Waiting(handle) = self
            && let Some(report) = handle.take_report()
        {
            *self = Self::Visible(report);
        }
    }

    fn draw(&mut self, ctx: &egui::Context, drawable: bool) {
        self.poll(drawable);
        if drawable
            && let Self::Visible(body) = self
            && crate::ui_previous_run_notice::draw(ctx, body)
        {
            *self = Self::Closed;
        }
    }
}

impl super::App {
    pub(crate) fn install_previous_run_notice(
        &mut self,
        handle: Option<PreviousRunReportHandle>,
        ctx: &egui::Context,
    ) {
        self.previous_run_notice = match handle {
            Some(handle) => {
                handle.set_repaint_context(ctx);
                PreviousRunNotice::Waiting(handle)
            }
            None => PreviousRunNotice::Closed,
        };
    }

    pub(super) fn show_previous_run_notice(&mut self, ctx: &egui::Context) {
        let drawable = self.process_notice_drawable(ctx);
        self.previous_run_notice.draw(ctx, drawable);
    }

    fn process_notice_drawable(&self, ctx: &egui::Context) -> bool {
        !self.indexer_init.overlay_active()
            && self.window_visible
            && !ctx.input(|input| input.viewport().minimized.unwrap_or(false))
            && !self.startup_notice_viewer_open()
            && !self.common_modal_dialog_open()
    }

    pub(super) fn show_ai_failure_notice(
        &mut self,
        ctx: &egui::Context,
        report: Option<&crate::ai::failure_notice::AiFailureReport>,
    ) {
        // The previous-run notice has already polled this frame. Waiting without
        // a report (including a normal previous exit) must not block this notice.
        if self.ai_failure_notice_drawable(ctx) {
            self.ai_failure_notice_closed =
                crate::ui_previous_run_notice::draw_ai_failure(ctx, report);
        }
    }

    fn ai_failure_notice_drawable(&self, ctx: &egui::Context) -> bool {
        !self.ai_failure_notice_closed
            && self.process_notice_drawable(ctx)
            && !matches!(self.previous_run_notice, PreviousRunNotice::Visible(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    fn ai_notice_env() -> crate::app::AppTestEnvForTest {
        let mut env = crate::app::setup_app_for_test();
        env.app.indexer_init = crate::app::IndexerInit::Unavailable;
        env.app.window_visible = true;
        env.app.show_whats_new = false;
        env.app.show_mouse_nav_migration_prompt = false;
        env.app.network_data_dir_notice = None;
        env
    }

    fn notice_harness(
        env: crate::app::AppTestEnvForTest,
    ) -> Harness<'static, crate::app::AppTestEnvForTest> {
        let report = crate::ai::failure_notice::AiFailureReport {
            body: "AI notice lifecycle report".into(),
        };
        crate::test_ui::builder()
            .with_size(egui::vec2(1093.0, 614.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |ui, env: &mut crate::app::AppTestEnvForTest| {
                    let ctx = ui.ctx();
                    // Match the production order, including the poll that may
                    // promote the previous-run report to Visible this frame.
                    env.app.show_previous_run_notice(ctx);
                    env.app.show_ai_failure_notice(ctx, Some(&report));
                },
                env,
            )
    }

    fn assert_ai_displayed(h: &Harness<'_, crate::app::AppTestEnvForTest>, displayed: bool) {
        assert_eq!(
            h.query_by_label(crate::ai::failure_notice::DESCRIPTION)
                .is_some(),
            displayed,
            "assert actual notice widgets, not only the eligibility predicate"
        );
    }

    #[test]
    fn ai_1201_notice_waits_for_main_list_and_other_dialogs_without_consumption() {
        let mut env = ai_notice_env();
        let app = &mut env.app;
        let ctx = egui::Context::default();
        assert!(app.process_notice_drawable(&ctx));
        assert!(app.ai_failure_notice_drawable(&ctx));

        app.fullscreen_idx = Some(0);
        assert!(!app.ai_failure_notice_drawable(&ctx));
        assert!(!app.process_notice_drawable(&ctx));
        app.show_ai_failure_notice(&ctx, None);
        assert!(!app.ai_failure_notice_closed);
        app.fullscreen_idx = None;
        assert!(app.ai_failure_notice_drawable(&ctx));

        app.window_visible = false;
        assert!(!app.ai_failure_notice_drawable(&ctx));
        app.window_visible = true;
        app.show_preferences = true;
        assert!(!app.ai_failure_notice_drawable(&ctx));
        app.show_preferences = false;
        assert!(app.ai_failure_notice_drawable(&ctx));

        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .minimized = Some(true);
        ctx.run_ui(input, |ui| {
            assert!(!app.ai_failure_notice_drawable(ui.ctx()));
            app.show_ai_failure_notice(ui.ctx(), None);
        })
        .drop_without_applying_deltas();
        assert!(!app.ai_failure_notice_closed);
    }

    #[test]
    fn ai_1201_notice_waiting_without_report_and_no_diagnostics_allow_display() {
        for normal_previous_exit in [false, true] {
            let mut env = ai_notice_env();
            env.app.previous_run_notice = if normal_previous_exit {
                // A normal previous exit leaves Waiting with no report. It
                // must not need to become Closed before the AI notice appears.
                let handle = crate::previous_run_diagnostics::test_support::report_handle();
                assert!(handle.take_report().is_some());
                PreviousRunNotice::Waiting(handle)
            } else {
                PreviousRunNotice::Closed
            };
            let mut h = notice_harness(env);
            h.run_steps(12);
            assert_ai_displayed(&h, true);
            assert!(!h.state().app.ai_failure_notice_closed);
            assert_eq!(
                matches!(
                    h.state().app.previous_run_notice,
                    PreviousRunNotice::Waiting(_)
                ),
                normal_previous_exit
            );
        }
    }

    #[test]
    fn ai_1201_notice_previous_run_polls_first_and_closed_ai_never_reopens() {
        let mut env = ai_notice_env();
        let handle = crate::previous_run_diagnostics::test_support::report_handle();
        env.app.previous_run_notice = PreviousRunNotice::Waiting(handle);
        let mut h = notice_harness(env);
        h.run_steps(12);
        assert!(matches!(
            h.state().app.previous_run_notice,
            PreviousRunNotice::Visible(_)
        ));
        assert!(h.query_by_label("前回の終了について").is_some());
        assert_ai_displayed(&h, false);
        assert!(!h.state().app.ai_failure_notice_closed);

        // Close each real window through its UI. Assigning Closed or the AI
        // bool here would miss a lost draw return value in the App owner.
        h.get_by_label("閉じる").click();
        h.run_steps(12);
        assert!(matches!(
            h.state().app.previous_run_notice,
            PreviousRunNotice::Closed
        ));
        assert!(h.query_by_label("前回の終了について").is_none());
        assert_ai_displayed(&h, true);
        h.get_by_label("閉じる").click();
        h.run_steps(12);
        assert!(h.state().app.ai_failure_notice_closed);
        assert_ai_displayed(&h, false);
        for fullscreen in [Some(0), None, Some(1), None] {
            h.state_mut().app.fullscreen_idx = fullscreen;
            h.run_steps(12);
            assert!(h.state().app.ai_failure_notice_closed);
            assert_ai_displayed(&h, false);
        }
    }

    #[test]
    fn ai_1201_notice_fullscreen_to_list_draws_the_retained_report() {
        let mut env = ai_notice_env();
        env.app.previous_run_notice = PreviousRunNotice::Closed;
        env.app.fullscreen_idx = Some(0);
        let mut h = notice_harness(env);
        h.run_steps(12);
        assert_ai_displayed(&h, false);
        assert!(!h.state().app.ai_failure_notice_closed);

        h.state_mut().app.fullscreen_idx = None;
        h.run_steps(12);
        assert_ai_displayed(&h, true);
        assert!(!h.state().app.ai_failure_notice_closed);
    }

    #[test]
    fn hidden_notice_keeps_the_worker_report_until_it_can_be_shown() {
        let handle = crate::previous_run_diagnostics::test_support::report_handle();
        let mut notice = PreviousRunNotice::Waiting(handle.clone());
        for _ in 0..3 {
            notice.poll(false);
            assert!(matches!(notice, PreviousRunNotice::Waiting(_)));
        }
        notice.poll(true);
        let PreviousRunNotice::Visible(body) = &notice else {
            panic!("missing report")
        };
        assert!(
            body.summary()
                .contains("前回の正常終了を確認できませんでした")
        );
        assert!(
            handle.take_report().is_none(),
            "one owner consumes the immutable report once"
        );
        let saved = body.clone();
        notice.poll(true);
        assert!(matches!(&notice, PreviousRunNotice::Visible(body) if body == &saved));
    }

    #[test]
    fn visible_report_survives_hidden_frames_and_is_immutable() {
        let body = PreviousRunReport::from_sections(
            "前回の正常終了を確認できませんでした。".into(),
            "詳細".into(),
        );
        let mut notice = PreviousRunNotice::Visible(body.clone());
        let ctx = egui::Context::default();
        for _ in 0..3 {
            notice.draw(&ctx, false);
            assert!(matches!(&notice, PreviousRunNotice::Visible(saved) if saved == &body));
        }
        notice = PreviousRunNotice::Closed;
        notice.poll(true);
        assert!(matches!(notice, PreviousRunNotice::Closed));
    }
}
