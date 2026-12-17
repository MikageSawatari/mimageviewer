use super::App;
use crate::ui_dialogs::preferences::PreferencesOpenRequest;

pub(crate) enum MainWindowDialogRequest {
    Preferences(PreferencesOpenRequest),
    FavoritesEditor,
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
    /// ROOT の面の所有を、要求元とは別に読む。context の mount は変更しない。
    fn main_context_viewer_occupies_root(&self) -> bool {
        #[cfg(windows)]
        {
            if self.projected_viewer_context_id() == self.viewer_context_main() {
                return self.viewer_session_blocks_main_window();
            }
            self.with_viewer_context_ref(self.viewer_context_main(), |main| {
                main.fullscreen_idx().is_some()
                    && main.presentation() != super::ViewerPresentation::DetachedWindow
            }) == Some(true)
        }
        #[cfg(not(windows))]
        {
            self.viewer_session_blocks_main_window()
        }
    }

    pub(crate) fn request_main_window_dialog_from_viewer(
        &mut self,
        request: MainWindowDialogRequest,
    ) -> MainWindowDialogOpen {
        if !self.dialog_entry_allowed() {
            return MainWindowDialogOpen::Refused;
        }
        let close_requester = self.viewer_session_blocks_main_window();
        if !close_requester
            && self.current_viewer_session_is_detached_or_switching()
            && self.main_context_viewer_occupies_root()
        {
            self.show_feedback_toast("メインの窓の閲覧を閉じてから開いてください".into());
            return MainWindowDialogOpen::Refused;
        }
        match request {
            MainWindowDialogRequest::Preferences(request) => {
                if !self.open_preferences_request(request) {
                    return MainWindowDialogOpen::Refused;
                }
            }
            MainWindowDialogRequest::FavoritesEditor => self.show_favorites_editor = true,
        }
        if close_requester {
            MainWindowDialogOpen::OpenedCloseViewer
        } else {
            MainWindowDialogOpen::Opened
        }
    }
}
