//! Preserve the preferences and menu interfaces without the Windows-only job worker.
use crate::app::App;
use eframe::egui;
use std::path::PathBuf;

const UNAVAILABLE_REASON: &str = "AI タグ付けは Windows 版で利用できます。";

#[derive(Default)]
pub(crate) struct TaggerSetup;

impl TaggerSetup {
    pub(crate) fn modal_open(&self) -> bool {
        false
    }

    pub(crate) fn finishing_operation(&self) -> bool {
        false
    }

    pub(crate) fn blocks_auto_tag_deletion(&self) -> bool {
        false
    }
}

#[derive(Clone, Default)]
pub(crate) struct TaggerPreferencesView {
    pub status: String,
    pub size: String,
    pub path: PathBuf,
    pub busy: bool,
    pub activity: String,
    pub can_remove: bool,
}

impl App {
    pub(crate) fn auto_tag_creation_disabled_reason(
        &self,
        _background: bool,
    ) -> Option<&'static str> {
        Some(UNAVAILABLE_REASON)
    }

    pub(crate) fn auto_tag_removal_disabled_reason(
        &self,
        _background: bool,
    ) -> Option<&'static str> {
        Some(UNAVAILABLE_REASON)
    }

    pub(crate) fn request_auto_tags_from_ui(&mut self, _ctx: &egui::Context, _background: bool) {
        self.show_feedback_result(
            UNAVAILABLE_REASON.into(),
            crate::feedback::FeedbackKind::Info,
        );
    }

    pub(crate) fn request_remove_auto_tags(&mut self, _ctx: &egui::Context, _background: bool) {
        self.show_feedback_result(
            UNAVAILABLE_REASON.into(),
            crate::feedback::FeedbackKind::Info,
        );
    }
    pub(crate) fn finish_auto_tag_removal(&mut self, _result: Result<usize, String>) {}

    pub(crate) fn request_tagger_addon_setup(&mut self, _ctx: &egui::Context) {}
    pub(crate) fn poll_tagger_setup(&mut self, _ctx: &egui::Context) {}
    pub(crate) fn show_tagger_setup_dialog(&mut self, _ctx: &egui::Context) {}
    pub(crate) fn refresh_tagger_preferences(&mut self, _ctx: &egui::Context) {}
    pub(crate) fn process_tagger_preferences_requests(&mut self, _ctx: &egui::Context) {}
    pub(crate) fn stop_tagger_setup_for_exit(&mut self) {}
    pub(crate) fn open_auto_tag_dictionary_folder(&mut self, _ctx: &egui::Context) {}
}

pub(super) fn draw_preferences(
    ui: &mut egui::Ui,
    _view: &TaggerPreferencesView,
) -> (bool, bool, bool) {
    ui.label(UNAVAILABLE_REASON);
    (false, false, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn auto_tag_unavailable_preferences_keep_the_page_without_model_actions() {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                |ui, requests| {
                    *requests = draw_preferences(ui, &TaggerPreferencesView::default());
                },
                (true, true, true),
            );
        harness.run();
        harness.get_by_label(UNAVAILABLE_REASON);
        assert_eq!(*harness.state(), (false, false, false));
        let setup = TaggerSetup;
        assert!(!setup.modal_open());
        assert!(!setup.finishing_operation());
        assert!(!setup.blocks_auto_tag_deletion());
    }
}
