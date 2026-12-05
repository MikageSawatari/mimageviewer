//! Persisted preferences retain invalid input; only validated hotkeys reach consumers.
use super::hotkey::{Hotkey, HotkeyError, Hotkeys};
use serde::{Deserialize, Serialize};

/// Keep the original JSON even when it cannot be used as a hotkey. Reading or
/// saving unrelated preferences must not repair a hand-edited settings value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(crate) struct StoredHotkey(serde_json::Value);

impl StoredHotkey {
    fn from_raw(raw: serde_json::Value) -> Self {
        let value = Self(raw);
        if let Err(error) = value.parse() {
            crate::logger::log(format!(
                "[RefBoard] Invalid hotkey {:?}: {error:?}; using none, retaining stored value",
                value.0
            ));
        }
        value
    }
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
        Ok(Self::from_raw(serde_json::Value::deserialize(
            deserializer,
        )?))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct HotkeyEntry {
    pub enabled: bool,
    pub key: StoredHotkey,
}
impl HotkeyEntry {
    pub fn effective(&self) -> Hotkey {
        self.key.effective()
    }
    pub fn set(&mut self, key: Hotkey) {
        self.key.set(key);
    }
    fn active(&self) -> Hotkey {
        if self.enabled {
            self.effective()
        } else {
            Hotkey::None
        }
    }
    fn candidate(key: &str) -> Self {
        Self {
            enabled: false,
            key: key.parse::<Hotkey>().unwrap().into(),
        }
    }
    fn read(value: Option<&serde_json::Value>, default: Self) -> Self {
        match value {
            Some(serde_json::Value::Object(map)) => {
                match (map.get("enabled").and_then(|v| v.as_bool()), map.get("key")) {
                    (Some(enabled), Some(key)) => Self {
                        enabled,
                        key: StoredHotkey::from_raw(key.clone()),
                    },
                    _ => default,
                }
            }
            _ => default,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RefBoardHotkeys {
    pub menu: HotkeyEntry,
    pub toggle_display: HotkeyEntry,
    pub capture_region: HotkeyEntry,
    pub toggle_mode: HotkeyEntry,
    pub next_board: HotkeyEntry,
    pub previous_board: HotkeyEntry,
}

impl<'de> Deserialize<'de> for RefBoardHotkeys {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Self::normalize_legacy(serde_json::Value::deserialize(deserializer)?);
        let defaults = Self::default();
        // Read each entry independently; a malformed sibling must not reset Settings.
        Ok(Self {
            menu: HotkeyEntry::read(value.get("menu"), defaults.menu),
            toggle_display: HotkeyEntry::read(value.get("toggle_display"), defaults.toggle_display),
            capture_region: HotkeyEntry::read(value.get("capture_region"), defaults.capture_region),
            toggle_mode: HotkeyEntry::read(value.get("toggle_mode"), defaults.toggle_mode),
            next_board: HotkeyEntry::read(value.get("next_board"), defaults.next_board),
            previous_board: HotkeyEntry::read(value.get("previous_board"), defaults.previous_board),
        })
    }
}

impl Default for RefBoardHotkeys {
    fn default() -> Self {
        Self {
            menu: HotkeyEntry::candidate("Ctrl+Shift+Alt+Z"),
            toggle_display: HotkeyEntry::candidate("Ctrl+Shift+Alt+X"),
            capture_region: HotkeyEntry::candidate("Ctrl+Shift+Alt+C"),
            toggle_mode: HotkeyEntry::candidate("Ctrl+Shift+Alt+V"),
            next_board: HotkeyEntry::candidate("Ctrl+Shift+Alt+S"),
            previous_board: HotkeyEntry::candidate("Ctrl+Shift+Alt+A"),
        }
    }
}

impl RefBoardHotkeys {
    /// The single legacy conversion for ordinary load, transfer and MCP.
    /// Only the complete old five-string layout may omit capture_region in
    /// strict writers. New incomplete objects remain incomplete for validation.
    pub(crate) fn normalize_legacy(mut value: serde_json::Value) -> serde_json::Value {
        const OLD: [&str; 5] = [
            "menu",
            "toggle_display",
            "toggle_mode",
            "next_board",
            "previous_board",
        ];
        let defaults = serde_json::to_value(Self::default()).expect("hotkey defaults serialize");
        let Some(map) = value.as_object_mut() else {
            return value;
        };
        let complete_old = OLD
            .iter()
            .all(|key| map.get(*key).is_some_and(|v| v.is_string()));
        for key in OLD.into_iter().chain(["capture_region"]) {
            if let Some(raw @ serde_json::Value::String(_)) = map.get_mut(key) {
                *raw = if raw.as_str() == Some("none") {
                    defaults[key].clone()
                } else {
                    serde_json::json!({"enabled":true, "key":raw.clone()})
                };
            }
        }
        if complete_old && !map.contains_key("capture_region") {
            map.insert("capture_region".into(), defaults["capture_region"].clone());
        }
        value
    }
    pub fn is_valid(&self) -> bool {
        [
            &self.menu,
            &self.toggle_display,
            &self.capture_region,
            &self.toggle_mode,
            &self.next_board,
            &self.previous_board,
        ]
        .into_iter()
        .all(|value| value.key.parse().is_ok())
    }

    pub fn resolved(&self) -> Hotkeys {
        Hotkeys {
            menu: self.menu.active(),
            toggle_display: self.toggle_display.active(),
            capture_region: self.capture_region.active(),
            toggle_mode: self.toggle_mode.active(),
            next_board: self.next_board.active(),
            previous_board: self.previous_board.active(),
        }
    }
}

#[cfg(test)]
#[path = "hotkey_preferences_tests.rs"]
mod tests;
