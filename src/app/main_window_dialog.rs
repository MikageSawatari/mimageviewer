use super::App;
use crate::ui_dialogs::preferences::PreferencesOpenRequest;

pub(crate) enum MainWindowDialogRequest {
    Preferences(PreferencesOpenRequest),
    FavoritesEditor,
    StemModelDownload(crate::stem::StemMode),
}

#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MainWindowDialogOpen {
    Refused,
    Opened,
    OpenedCloseViewer,
}

impl MainWindowDialogOpen {
    pub(crate) fn closes_viewer(self) -> bool {
        self == Self::OpenedCloseViewer
    }
}

impl App {
    pub(crate) fn request_main_window_dialog_from_viewer(
        &mut self,
        ctx: &eframe::egui::Context,
        request: MainWindowDialogRequest,
    ) -> MainWindowDialogOpen {
        if !self.dialog_entry_allowed() {
            return MainWindowDialogOpen::Refused;
        }
        let close_requester = self.viewer_session_blocks_main_window();
        match request {
            MainWindowDialogRequest::Preferences(request) => {
                if !self.open_preferences_request(request) {
                    return MainWindowDialogOpen::Refused;
                }
            }
            MainWindowDialogRequest::FavoritesEditor => self.show_favorites_editor = true,
            MainWindowDialogRequest::StemModelDownload(mode) => {
                if !self.request_stem_download_confirmation(ctx, mode) {
                    return MainWindowDialogOpen::Refused;
                }
            }
        }
        self.reveal_minimized_main_for_root_dialog(ctx);
        if close_requester {
            MainWindowDialogOpen::OpenedCloseViewer
        } else {
            MainWindowDialogOpen::Opened
        }
    }
}
