//! OS-global hotkey values, independent of Settings, keymap and Win32 calls.
use std::{fmt, str::FromStr};

macro_rules! keys {
    ($($key:ident = $vk:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u32)]
        pub(crate) enum Key { $($key = $vk),+ }

        impl Key {
            pub const ALL: &'static [Self] = &[$(Self::$key),+];

            pub fn virtual_key(self) -> u32 { self as u32 }

            pub fn is_function(self) -> bool { self.virtual_key() >= 0x70 }
        }

        impl fmt::Display for Key {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(match self { $(Self::$key => stringify!($key)),+ })
            }
        }

        impl FromStr for Key {
            type Err = HotkeyError;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                match text { $(stringify!($key) => Ok(Self::$key)),+, _ => Err(HotkeyError::InvalidText) }
            }
        }
    };
}

keys! {
    A = 0x41, B = 0x42, C = 0x43, D = 0x44, E = 0x45, F = 0x46,
    G = 0x47, H = 0x48, I = 0x49, J = 0x4a, K = 0x4b, L = 0x4c,
    M = 0x4d, N = 0x4e, O = 0x4f, P = 0x50, Q = 0x51, R = 0x52,
    S = 0x53, T = 0x54, U = 0x55, V = 0x56, W = 0x57, X = 0x58,
    Y = 0x59, Z = 0x5a,
    D0 = 0x30, D1 = 0x31, D2 = 0x32, D3 = 0x33, D4 = 0x34,
    D5 = 0x35, D6 = 0x36, D7 = 0x37, D8 = 0x38, D9 = 0x39,
    F1 = 0x70, F2 = 0x71, F3 = 0x72, F4 = 0x73, F5 = 0x74,
    F6 = 0x75, F7 = 0x76, F8 = 0x77, F9 = 0x78, F10 = 0x79, F11 = 0x7a,
    F13 = 0x7c, F14 = 0x7d, F15 = 0x7e, F16 = 0x7f, F17 = 0x80,
    F18 = 0x81, F19 = 0x82, F20 = 0x83, F21 = 0x84, F22 = 0x85,
    F23 = 0x86, F24 = 0x87,
}

/// Only Ctrl/Shift/Alt are representable; Win and arbitrary native bits are not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Self = Self(0);

    pub const fn new(ctrl: bool, shift: bool, alt: bool) -> Self {
        Self((ctrl as u8) | ((shift as u8) << 1) | ((alt as u8) << 2))
    }

    pub fn ctrl(self) -> bool {
        self.0 & 1 != 0
    }
    pub fn shift(self) -> bool {
        self.0 & 2 != 0
    }
    pub fn alt(self) -> bool {
        self.0 & 4 != 0
    }

    fn registration_bits(self) -> u32 {
        // MOD_CONTROL=2, MOD_SHIFT=4, MOD_ALT=1, MOD_NOREPEAT=0x4000.
        0x4000
            | if self.ctrl() { 2 } else { 0 }
            | if self.shift() { 4 } else { 0 }
            | if self.alt() { 1 } else { 0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Hotkey {
    #[default]
    None,
    Chord {
        modifiers: Modifiers,
        key: Key,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HotkeyError {
    ModifierRequired,
    InvalidText,
}

/// The single semantic validation entry point for UI, import and registration.
pub(crate) fn validate(hotkey: Hotkey) -> Result<(), HotkeyError> {
    match hotkey {
        Hotkey::Chord {
            modifiers: Modifiers::NONE,
            key,
        } if !key.is_function() => Err(HotkeyError::ModifierRequired),
        _ => Ok(()),
    }
}

impl Hotkey {
    /// Numeric (fsModifiers, vk) for RegisterHotKey, with autorepeat disabled.
    pub fn registration(self) -> Result<Option<(u32, u32)>, HotkeyError> {
        validate(self)?;
        Ok(match self {
            Self::None => None,
            Self::Chord { modifiers, key } => {
                Some((modifiers.registration_bits(), key.virtual_key()))
            }
        })
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("none"),
            Self::Chord { modifiers, key } => {
                if modifiers.ctrl() {
                    f.write_str("Ctrl+")?;
                }
                if modifiers.shift() {
                    f.write_str("Shift+")?;
                }
                if modifiers.alt() {
                    f.write_str("Alt+")?;
                }
                write!(f, "{key}")
            }
        }
    }
}

impl FromStr for Hotkey {
    type Err = HotkeyError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text == "none" {
            return Ok(Self::None);
        }
        let mut parts = text.split('+').collect::<Vec<_>>();
        let key = parts.pop().ok_or(HotkeyError::InvalidText)?.parse()?;
        let mut bits = 0;
        for part in parts {
            let bit = match part {
                "Ctrl" => 1,
                "Shift" => 2,
                "Alt" => 4,
                _ => return Err(HotkeyError::InvalidText),
            };
            if bits & bit != 0 {
                return Err(HotkeyError::InvalidText);
            }
            bits |= bit;
        }
        let hotkey = Self::Chord {
            modifiers: Modifiers(bits),
            key,
        };
        validate(hotkey)?;
        Ok(hotkey)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hotkeys {
    pub menu: Hotkey,
    pub toggle_display: Hotkey,
    pub capture_region: Hotkey,
    pub toggle_mode: Hotkey,
    pub next_board: Hotkey,
    pub previous_board: Hotkey,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            menu: Hotkey::None,
            toggle_display: Hotkey::None,
            capture_region: Hotkey::None,
            toggle_mode: Hotkey::None,
            next_board: Hotkey::None,
            previous_board: Hotkey::None,
        }
    }
}

impl Hotkeys {
    pub fn any_enabled(self) -> bool {
        [
            self.menu,
            self.toggle_display,
            self.capture_region,
            self.toggle_mode,
            self.next_board,
            self.previous_board,
        ]
        .iter()
        .any(|key| *key != Hotkey::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_defaults_are_all_disabled() {
        let defaults = Hotkeys::default();
        assert_eq!(defaults.menu, Hotkey::None);
        assert!(!defaults.any_enabled());
        assert_eq!(
            [
                defaults.toggle_display,
                defaults.capture_region,
                defaults.toggle_mode,
                defaults.next_board,
                defaults.previous_board
            ],
            [Hotkey::None; 5]
        );
        assert!(
            !Hotkeys {
                menu: Hotkey::None,
                ..defaults
            }
            .any_enabled()
        );
    }

    #[test]
    fn validation_requires_modifiers_only_for_letters_and_digits() {
        for &key in Key::ALL {
            assert_eq!(
                validate(Hotkey::Chord {
                    modifiers: Modifiers::NONE,
                    key
                })
                .is_ok(),
                key.is_function()
            );
            assert!(
                validate(Hotkey::Chord {
                    modifiers: Modifiers::new(true, false, false),
                    key
                })
                .is_ok()
            );
        }
        assert!("F1".parse::<Hotkey>().is_ok());
        assert_eq!("A".parse::<Hotkey>(), Err(HotkeyError::ModifierRequired));
        assert_eq!("D0".parse::<Hotkey>(), Err(HotkeyError::ModifierRequired));
    }

    #[test]
    fn registration_maps_native_numbers_and_always_disables_repeat() {
        assert_eq!(
            "Ctrl+Shift+Alt+Z".parse::<Hotkey>().unwrap().registration(),
            Ok(Some((0x4007, 0x5a)))
        );
        assert_eq!(
            "F1".parse::<Hotkey>().unwrap().registration(),
            Ok(Some((0x4000, 0x70)))
        );
        assert_eq!(
            "Alt+D9".parse::<Hotkey>().unwrap().registration(),
            Ok(Some((0x4001, 0x39)))
        );
        assert_eq!(
            "Ctrl+F24".parse::<Hotkey>().unwrap().registration(),
            Ok(Some((0x4002, 0x87)))
        );
        assert_eq!(Hotkey::None.registration(), Ok(None));
        assert_eq!(
            Hotkey::Chord {
                modifiers: Modifiers::NONE,
                key: Key::Z
            }
            .registration(),
            Err(HotkeyError::ModifierRequired)
        );
        for (index, &key) in Key::ALL[..26].iter().enumerate() {
            assert_eq!(key.virtual_key(), 0x41 + index as u32);
        }
        for (index, &key) in Key::ALL[26..36].iter().enumerate() {
            assert_eq!(key.virtual_key(), 0x30 + index as u32);
        }
        let functions = Key::ALL[36..]
            .iter()
            .map(|key| key.virtual_key())
            .collect::<Vec<_>>();
        assert_eq!(
            functions,
            (0x70..=0x87).filter(|vk| *vk != 0x7b).collect::<Vec<_>>()
        );
    }

    #[test]
    fn all_allowed_keys_and_modifier_combinations_roundtrip() {
        assert_eq!("none".parse::<Hotkey>(), Ok(Hotkey::None));
        assert_eq!(Hotkey::None.to_string(), "none");
        assert_eq!(Key::ALL.len(), 59);
        for &key in Key::ALL {
            for bits in 0..8 {
                let hotkey = Hotkey::Chord {
                    modifiers: Modifiers(bits),
                    key,
                };
                if validate(hotkey).is_ok() {
                    assert_eq!(hotkey.to_string().parse::<Hotkey>(), Ok(hotkey));
                }
            }
        }
        assert_eq!(
            "Alt+Ctrl+F13".parse::<Hotkey>().unwrap().to_string(),
            "Ctrl+Alt+F13"
        );
    }

    #[test]
    fn invalid_text_reserved_and_layout_dependent_keys_are_rejected() {
        for text in [
            "",
            "None",
            " none",
            "Ctrl+",
            "Ctrl++Z",
            "+F1",
            "Ctrl+Ctrl+Z",
            "Z+Ctrl",
            "Win+Z",
            "Ctrl+Shift+Alt+F12",
            "F12",
            "Ctrl+Num0",
            "Ctrl+0",
            "Ctrl+;",
            "Ctrl+Enter",
            "Ctrl+z",
            "Ctrl+F0",
            "Ctrl+F25",
            "F01",
            "Ctrl +Z",
            "Alt+none",
        ] {
            assert!(text.parse::<Hotkey>().is_err(), "accepted {text:?}");
        }
    }
}
