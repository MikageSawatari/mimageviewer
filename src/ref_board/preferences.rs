//! The entire board-preferences draft and partial-save payload, never Settings.
use super::{hotkey_preferences::RefBoardHotkeys, image_history};
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RefBoardPreferences {
    pub hotkeys: RefBoardHotkeys,
    pub history_enabled: bool,
    pub border_enabled: bool,
    pub history_dir: Option<std::path::PathBuf>,
}
impl RefBoardPreferences {
    pub fn from_settings(settings: &crate::settings::Settings) -> Self {
        Self {
            hotkeys: settings.ref_board_hotkeys.clone(),
            history_enabled: settings.ref_board_history_enabled,
            border_enabled: settings.ref_board_border_enabled,
            history_dir: settings.ref_board_history_dir.clone(),
        }
    }
    pub fn install(self, settings: &mut crate::settings::Settings) {
        settings.ref_board_hotkeys = self.hotkeys;
        settings.ref_board_history_enabled = self.history_enabled;
        settings.ref_board_border_enabled = self.border_enabled;
        settings.ref_board_history_dir = self.history_dir;
    }
    pub fn history(&self) -> image_history::Config {
        if !self.history_enabled {
            image_history::Config::Disabled
        } else {
            image_history::Config::Enabled(self.history_dir.clone().map_or(
                image_history::Destination::Default,
                image_history::Destination::Explicit,
            ))
        }
    }
}
