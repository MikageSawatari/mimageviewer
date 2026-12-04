//! Persisted preferences retain invalid input; only validated hotkeys reach consumers.
use super::hotkey::{Hotkey, HotkeyError, Hotkeys};
use serde::{Deserialize, Serialize};

/// Keep the original JSON even when it cannot be used as a hotkey. Reading or
/// saving unrelated preferences must not repair a hand-edited settings value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(crate) struct StoredHotkey(serde_json::Value);

impl StoredHotkey {
    fn parse(&self) -> Result<Hotkey, HotkeyError> {
        self.0.as_str().ok_or(HotkeyError::InvalidText)?.parse()
    }

    pub fn effective(&self) -> Hotkey {
        self.parse().unwrap_or(Hotkey::None)
    }

    pub fn set(&mut self, value: Hotkey) {
        super::hotkey::validate(value).expect("UI must produce a valid board hotkey");
        self.0 = value.to_string().into();
    }
}

impl From<Hotkey> for StoredHotkey {
    fn from(value: Hotkey) -> Self {
        let mut stored = Self(serde_json::Value::Null);
        stored.set(value);
        stored
    }
}

impl<'de> Deserialize<'de> for StoredHotkey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Self(serde_json::Value::deserialize(deserializer)?);
        if let Err(error) = value.parse() {
            crate::logger::log(format!(
                "[RefBoard] Invalid hotkey {:?}: {error:?}; using none, retaining stored value",
                value.0
            ));
        }
        Ok(value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RefBoardHotkeys {
    pub menu: StoredHotkey,
    pub toggle_display: StoredHotkey,
    pub toggle_mode: StoredHotkey,
    pub next_board: StoredHotkey,
    pub previous_board: StoredHotkey,
}

impl Default for RefBoardHotkeys {
    fn default() -> Self {
        let defaults = Hotkeys::default();
        Self {
            menu: defaults.menu.into(),
            toggle_display: defaults.toggle_display.into(),
            toggle_mode: defaults.toggle_mode.into(),
            next_board: defaults.next_board.into(),
            previous_board: defaults.previous_board.into(),
        }
    }
}

impl RefBoardHotkeys {
    pub fn is_valid(&self) -> bool {
        [
            &self.menu,
            &self.toggle_display,
            &self.toggle_mode,
            &self.next_board,
            &self.previous_board,
        ]
        .into_iter()
        .all(|value| value.parse().is_ok())
    }

    pub fn resolved(&self) -> Hotkeys {
        Hotkeys {
            menu: self.menu.effective(),
            toggle_display: self.toggle_display.effective(),
            toggle_mode: self.toggle_mode.effective(),
            next_board: self.next_board.effective(),
            previous_board: self.previous_board.effective(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use serde_json::json;

    #[test]
    fn ref_board_hotkeys_defaults_roundtrip_and_preferences_own_the_edited_value() {
        let missing: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.ref_board_hotkeys.resolved(), Hotkeys::default());
        let missing_children: Settings =
            serde_json::from_value(json!({"ref_board_hotkeys": {}})).unwrap();
        assert_eq!(
            missing_children.ref_board_hotkeys,
            missing.ref_board_hotkeys
        );
        let mut draft = missing.clone();
        draft.ref_board_hotkeys.menu.set(Hotkey::None);
        draft
            .ref_board_hotkeys
            .toggle_display
            .set("Ctrl+D1".parse().unwrap());
        draft
            .ref_board_hotkeys
            .toggle_mode
            .set("F13".parse().unwrap());
        draft
            .ref_board_hotkeys
            .next_board
            .set("Alt+F24".parse().unwrap());
        draft
            .ref_board_hotkeys
            .previous_board
            .set("Shift+A".parse().unwrap());
        let expected = json!({"menu": "none", "toggle_display": "Ctrl+D1", "toggle_mode": "F13", "next_board": "Alt+F24", "previous_board": "Shift+A"});
        let roundtrip: Settings =
            serde_json::from_value(serde_json::to_value(&draft).unwrap()).unwrap();
        assert_eq!(
            serde_json::to_value(&roundtrip.ref_board_hotkeys).unwrap(),
            expected
        );
        let mut live = missing;
        draft.overwrite_non_preferences_from(&mut live);
        assert_eq!(draft.ref_board_hotkeys, roundtrip.ref_board_hotkeys);
    }

    #[test]
    fn ref_board_hotkeys_invalid_values_are_disabled_without_rewriting_saved_input() {
        for invalid in [
            json!("A"),
            json!("D0"),
            json!("F12"),
            json!("Ctrl+F12"),
            json!("Ctrl+Unknown"),
            json!(null),
            json!(42),
        ] {
            for operation in [
                "menu",
                "toggle_display",
                "toggle_mode",
                "next_board",
                "previous_board",
            ] {
                let mut raw = serde_json::to_value(RefBoardHotkeys::default()).unwrap();
                raw[operation] = invalid.clone();
                let settings: Settings =
                    serde_json::from_value(json!({"ref_board_hotkeys": raw})).unwrap();
                assert!(!settings.ref_board_hotkeys.is_valid());
                let resolved = settings.ref_board_hotkeys.resolved();
                let actual = match operation {
                    "menu" => resolved.menu,
                    "toggle_display" => resolved.toggle_display,
                    "toggle_mode" => resolved.toggle_mode,
                    "next_board" => resolved.next_board,
                    _ => resolved.previous_board,
                };
                assert_eq!(actual, Hotkey::None);
                if operation != "menu" {
                    assert_eq!(resolved.menu, Hotkeys::default().menu);
                }
                assert_eq!(
                    serde_json::to_value(&settings).unwrap()["ref_board_hotkeys"],
                    raw
                );
            }
        }
    }
}
