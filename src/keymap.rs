use std::collections::{BTreeMap, HashMap};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KeyContext {
    Global,
    Grid,
    FsCommon,
    FsPageOverview,
    Rating,
    FsImage,
    FsVideo,
    Erase,
    Conceal,
    Crop,
    SnsSplit,
    Text,
    LocalAdjust,
}

impl KeyContext {
    pub fn ini_name(self) -> &'static str {
        match self {
            KeyContext::Global => "Global",
            KeyContext::Grid => "Grid",
            KeyContext::FsCommon => "FsCommon",
            KeyContext::FsPageOverview => "FsPageOverview",
            KeyContext::Rating => "Rating",
            KeyContext::FsImage => "FsImage",
            KeyContext::FsVideo => "FsVideo",
            KeyContext::Erase => "Erase",
            KeyContext::Conceal => "Conceal",
            KeyContext::Crop => "Crop",
            KeyContext::SnsSplit => "SnsSplit",
            KeyContext::Text => "Text",
            KeyContext::LocalAdjust => "LocalAdjust",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            KeyContext::Global => "全体共通",
            KeyContext::Grid => OperationScreenId::Grid.label(),
            KeyContext::FsCommon => "フルスクリーン共通",
            KeyContext::FsPageOverview => "ページ一覧",
            KeyContext::Rating => "レーティング",
            KeyContext::FsImage => OperationScreenId::Image.label(),
            KeyContext::FsVideo => OperationScreenId::Video.label(),
            KeyContext::Erase => "消しゴムモード",
            KeyContext::Conceal => "隠蔽加工モード",
            KeyContext::Crop => "切り取りモード",
            KeyContext::SnsSplit => "SNS 分割モード",
            KeyContext::Text => "テキスト注釈モード",
            KeyContext::LocalAdjust => "補正レイヤー",
        }
    }

    fn parse(section: &str) -> Option<Self> {
        let base = section.split('.').next().unwrap_or(section).trim();
        [
            KeyContext::Global,
            KeyContext::Grid,
            KeyContext::FsCommon,
            KeyContext::FsPageOverview,
            KeyContext::Rating,
            KeyContext::FsImage,
            KeyContext::FsVideo,
            KeyContext::Erase,
            KeyContext::Conceal,
            KeyContext::Crop,
            KeyContext::SnsSplit,
            KeyContext::Text,
            KeyContext::LocalAdjust,
        ]
        .into_iter()
        .find(|ctx| ctx.ini_name().eq_ignore_ascii_case(base))
    }
}

pub type CommandScope = KeyContext;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KeyTrigger {
    Press,
    ModifierHold,
    KeyHold,
}

/// How many times a press action may dispatch from one frame's physical edges.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PressMultiplicity {
    SinglePerFrame,
    EachPhysicalPress,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BindingPolicy {
    FullChord,
    SingleModifier,
    SinglePlainKey,
    Reserved,
    NotBindable,
}

impl BindingPolicy {
    fn for_trigger(trigger: KeyTrigger) -> Self {
        match trigger {
            KeyTrigger::Press => BindingPolicy::FullChord,
            KeyTrigger::ModifierHold => BindingPolicy::SingleModifier,
            KeyTrigger::KeyHold => BindingPolicy::SinglePlainKey,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ModKind {
    /// 左右どちらの Ctrl でもよい。既存の `Ctrl` の意味を維持する。
    Ctrl,
    /// 左右どちらの Shift でもよい。既存の `Shift` の意味を維持する。
    Shift,
    /// 左右どちらの Alt でもよい。既存の `Alt` の意味を維持する。
    Alt,
    /// 右 Ctrl だけ。
    RightCtrl,
    /// 右 Shift だけ。
    RightShift,
    /// 右 Alt だけ。
    RightAlt,
}

impl ModKind {
    pub const ALL: [Self; 6] = [
        Self::Ctrl,
        Self::Shift,
        Self::Alt,
        Self::RightCtrl,
        Self::RightShift,
        Self::RightAlt,
    ];

    pub const fn all() -> &'static [Self] {
        &Self::ALL
    }

    pub const fn settings_name(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl",
            Self::Shift => "Shift",
            Self::Alt => "Alt",
            Self::RightCtrl => "RightCtrl",
            Self::RightShift => "RightShift",
            Self::RightAlt => "RightAlt",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl",
            Self::Shift => "Shift",
            Self::Alt => "Alt",
            Self::RightCtrl => "右Ctrl",
            Self::RightShift => "右Shift",
            Self::RightAlt => "右Alt",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        if value.eq_ignore_ascii_case("ctrl") || value.eq_ignore_ascii_case("control") {
            Some(Self::Ctrl)
        } else if value.eq_ignore_ascii_case("shift") {
            Some(Self::Shift)
        } else if value.eq_ignore_ascii_case("alt") {
            Some(Self::Alt)
        } else if value.eq_ignore_ascii_case("rightctrl")
            || value.eq_ignore_ascii_case("rightcontrol")
            || value.eq_ignore_ascii_case(Self::RightCtrl.display_name())
        {
            Some(Self::RightCtrl)
        } else if value.eq_ignore_ascii_case("rightshift")
            || value.eq_ignore_ascii_case(Self::RightShift.display_name())
        {
            Some(Self::RightShift)
        } else if value.eq_ignore_ascii_case("rightalt")
            || value.eq_ignore_ascii_case(Self::RightAlt.display_name())
        {
            Some(Self::RightAlt)
        } else {
            None
        }
    }

    const fn egui_projection(self) -> Self {
        match self {
            Self::Ctrl | Self::RightCtrl => Self::Ctrl,
            Self::Shift | Self::RightShift => Self::Shift,
            Self::Alt | Self::RightAlt => Self::Alt,
        }
    }
}

/// Current physical modifier groups used by the crop-only Space-pan exception.
///
/// Broad Ctrl / Shift / Alt remain the group truth. Right-side fields refine a
/// right-only binding without changing the generic ModifierHold contract.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ModifierLevelSnapshot {
    ctrl: bool,
    shift: bool,
    alt: bool,
    right_ctrl: bool,
    right_shift: bool,
    right_alt: bool,
}

impl ModifierLevelSnapshot {
    const fn matches_only(self, kind: ModKind) -> bool {
        match kind {
            ModKind::Ctrl => self.ctrl && !self.shift && !self.alt,
            ModKind::Shift => self.shift && !self.ctrl && !self.alt,
            ModKind::Alt => self.alt && !self.ctrl && !self.shift,
            ModKind::RightCtrl => self.right_ctrl && !self.shift && !self.alt,
            ModKind::RightShift => self.right_shift && !self.ctrl && !self.alt,
            ModKind::RightAlt => self.right_alt && !self.ctrl && !self.shift,
        }
    }
}

fn crop_pan_with_force_binding_held(
    pan_chords: &[Chord],
    force_chords: &[Chord],
    modifiers: ModifierLevelSnapshot,
    mut key_held: impl FnMut(KeyName) -> bool,
) -> bool {
    force_chords
        .iter()
        .filter_map(|chord| chord.modifier_kind())
        .any(|kind| modifiers.matches_only(kind))
        && pan_chords
            .iter()
            .filter_map(|chord| chord.key_name())
            .any(&mut key_held)
}

// 左側限定は現在の利用要望がなく、右側だけを選べれば「よく触る側を避ける」用途を
// 満たせるため追加しない。Ctrl / Shift / Alt は従来どおり左右不問を表す。

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KeySlot {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    Numpad0,
    Numpad1,
    Numpad2,
    Numpad3,
    Numpad4,
    Numpad5,
    Numpad6,
    Numpad7,
    Numpad8,
    Numpad9,
    NumpadAdd,
    NumpadSubtract,
    NumpadMultiply,
    NumpadDivide,
    NumpadDecimal,
    NumpadEnter,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    F21,
    F22,
    F23,
    F24,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    Enter,
    Esc,
    Tab,
    Backspace,
    Delete,
    OpenBracket,
    CloseBracket,
    Semicolon,
    Colon,
    Comma,
    Period,
    Backslash,
    Slash,
    Minus,
    JisCaret,
    JisAt,
    IntlYen,
    IntlRo,
}

pub type KeyName = KeySlot;

impl KeySlot {
    const JIS_CARET_SCAN: u16 = 0x0d;
    const JIS_AT_SCAN: u16 = 0x1a;
    const INTL_YEN_SCAN: u16 = 0x7d;
    const INTL_RO_SCAN: u16 = 0x73;

    pub fn parse(s: &str) -> Option<Self> {
        let trimmed = s.trim();
        if matches!(trimmed, "-" | "−") {
            return Some(KeyName::Minus);
        }
        let normalized = s.trim().replace([' ', '_', '-'], "");
        let upper = normalized.to_ascii_uppercase();
        Some(match upper.as_str() {
            "A" => KeyName::A,
            "B" => KeyName::B,
            "C" => KeyName::C,
            "D" => KeyName::D,
            "E" => KeyName::E,
            "F" => KeyName::F,
            "G" => KeyName::G,
            "H" => KeyName::H,
            "I" => KeyName::I,
            "J" => KeyName::J,
            "K" => KeyName::K,
            "L" => KeyName::L,
            "M" => KeyName::M,
            "N" => KeyName::N,
            "O" => KeyName::O,
            "P" => KeyName::P,
            "Q" => KeyName::Q,
            "R" => KeyName::R,
            "S" => KeyName::S,
            "T" => KeyName::T,
            "U" => KeyName::U,
            "V" => KeyName::V,
            "W" => KeyName::W,
            "X" => KeyName::X,
            "Y" => KeyName::Y,
            "Z" => KeyName::Z,
            "0" | "NUM0" | "DIGIT0" => KeyName::Num0,
            "1" | "NUM1" | "DIGIT1" => KeyName::Num1,
            "2" | "NUM2" | "DIGIT2" => KeyName::Num2,
            "3" | "NUM3" | "DIGIT3" => KeyName::Num3,
            "4" | "NUM4" | "DIGIT4" => KeyName::Num4,
            "5" | "NUM5" | "DIGIT5" => KeyName::Num5,
            "6" | "NUM6" | "DIGIT6" => KeyName::Num6,
            "7" | "NUM7" | "DIGIT7" => KeyName::Num7,
            "8" | "NUM8" | "DIGIT8" => KeyName::Num8,
            "9" | "NUM9" | "DIGIT9" => KeyName::Num9,
            "NUMPAD0" | "NP0" => KeyName::Numpad0,
            "NUMPAD1" | "NP1" => KeyName::Numpad1,
            "NUMPAD2" | "NP2" => KeyName::Numpad2,
            "NUMPAD3" | "NP3" => KeyName::Numpad3,
            "NUMPAD4" | "NP4" => KeyName::Numpad4,
            "NUMPAD5" | "NP5" => KeyName::Numpad5,
            "NUMPAD6" | "NP6" => KeyName::Numpad6,
            "NUMPAD7" | "NP7" => KeyName::Numpad7,
            "NUMPAD8" | "NP8" => KeyName::Numpad8,
            "NUMPAD9" | "NP9" => KeyName::Numpad9,
            "NUMPADADD" | "NUMADD" | "NPADD" | "NUMPADPLUS" | "NPPLUS" => KeyName::NumpadAdd,
            "NUMPADSUBTRACT" | "NUMSUBTRACT" | "NPSUBTRACT" | "NUMPADMINUS" | "NPMINUS" => {
                KeyName::NumpadSubtract
            }
            "NUMPADMULTIPLY" | "NUMMULTIPLY" | "NPMULTIPLY" | "NUMPADASTERISK" | "NPASTERISK" => {
                KeyName::NumpadMultiply
            }
            "NUMPADDIVIDE" | "NUMDIVIDE" | "NPDIVIDE" => KeyName::NumpadDivide,
            "NUMPADDECIMAL" | "NUMDECIMAL" | "NPDECIMAL" | "NUMPADDOT" | "NPDOT" => {
                KeyName::NumpadDecimal
            }
            "NUMPADENTER" | "NUMENTER" | "NPENTER" => KeyName::NumpadEnter,
            "F1" => KeyName::F1,
            "F2" => KeyName::F2,
            "F3" => KeyName::F3,
            "F4" => KeyName::F4,
            "F5" => KeyName::F5,
            "F6" => KeyName::F6,
            "F7" => KeyName::F7,
            "F8" => KeyName::F8,
            "F9" => KeyName::F9,
            "F10" => KeyName::F10,
            "F11" => KeyName::F11,
            "F12" => KeyName::F12,
            "F13" => KeyName::F13,
            "F14" => KeyName::F14,
            "F15" => KeyName::F15,
            "F16" => KeyName::F16,
            "F17" => KeyName::F17,
            "F18" => KeyName::F18,
            "F19" => KeyName::F19,
            "F20" => KeyName::F20,
            "F21" => KeyName::F21,
            "F22" => KeyName::F22,
            "F23" => KeyName::F23,
            "F24" => KeyName::F24,
            "LEFT" | "ARROWLEFT" => KeyName::Left,
            "RIGHT" | "ARROWRIGHT" => KeyName::Right,
            "UP" | "ARROWUP" => KeyName::Up,
            "DOWN" | "ARROWDOWN" => KeyName::Down,
            "HOME" => KeyName::Home,
            "END" => KeyName::End,
            "PAGEUP" | "PGUP" => KeyName::PageUp,
            "PAGEDOWN" | "PGDN" => KeyName::PageDown,
            "SPACE" => KeyName::Space,
            "ENTER" | "RETURN" => KeyName::Enter,
            "ESC" | "ESCAPE" => KeyName::Esc,
            "TAB" => KeyName::Tab,
            "BACKSPACE" | "BS" => KeyName::Backspace,
            "DELETE" | "DEL" => KeyName::Delete,
            "[" | "OPENBRACKET" | "LBRACKET" => KeyName::OpenBracket,
            "]" | "CLOSEBRACKET" | "RBRACKET" => KeyName::CloseBracket,
            ";" | "SEMICOLON" => KeyName::Semicolon,
            ":" | "COLON" => KeyName::Colon,
            "," | "COMMA" => KeyName::Comma,
            "." | "PERIOD" | "DOT" => KeyName::Period,
            "\\" | "BACKSLASH" => KeyName::Backslash,
            "/" | "SLASH" => KeyName::Slash,
            "MINUS" => KeyName::Minus,
            "^" | "CARET" | "JISCARET" => KeyName::JisCaret,
            "@" | "AT" | "JISAT" => KeyName::JisAt,
            "YEN" | "¥" | "￥" | "INTLYEN" | "JISYEN" => KeyName::IntlYen,
            "RO" | "ろ" | "＼" | "INTLRO" | "JISRO" => KeyName::IntlRo,
            _ => return None,
        })
    }

    pub fn to_egui(self) -> Option<egui::Key> {
        Some(match self {
            KeyName::A => egui::Key::A,
            KeyName::B => egui::Key::B,
            KeyName::C => egui::Key::C,
            KeyName::D => egui::Key::D,
            KeyName::E => egui::Key::E,
            KeyName::F => egui::Key::F,
            KeyName::G => egui::Key::G,
            KeyName::H => egui::Key::H,
            KeyName::I => egui::Key::I,
            KeyName::J => egui::Key::J,
            KeyName::K => egui::Key::K,
            KeyName::L => egui::Key::L,
            KeyName::M => egui::Key::M,
            KeyName::N => egui::Key::N,
            KeyName::O => egui::Key::O,
            KeyName::P => egui::Key::P,
            KeyName::Q => egui::Key::Q,
            KeyName::R => egui::Key::R,
            KeyName::S => egui::Key::S,
            KeyName::T => egui::Key::T,
            KeyName::U => egui::Key::U,
            KeyName::V => egui::Key::V,
            KeyName::W => egui::Key::W,
            KeyName::X => egui::Key::X,
            KeyName::Y => egui::Key::Y,
            KeyName::Z => egui::Key::Z,
            KeyName::Num0 => egui::Key::Num0,
            KeyName::Num1 => egui::Key::Num1,
            KeyName::Num2 => egui::Key::Num2,
            KeyName::Num3 => egui::Key::Num3,
            KeyName::Num4 => egui::Key::Num4,
            KeyName::Num5 => egui::Key::Num5,
            KeyName::Num6 => egui::Key::Num6,
            KeyName::Num7 => egui::Key::Num7,
            KeyName::Num8 => egui::Key::Num8,
            KeyName::Num9 => egui::Key::Num9,
            KeyName::Numpad0 => egui::Key::Num0,
            KeyName::Numpad1 => egui::Key::Num1,
            KeyName::Numpad2 => egui::Key::Num2,
            KeyName::Numpad3 => egui::Key::Num3,
            KeyName::Numpad4 => egui::Key::Num4,
            KeyName::Numpad5 => egui::Key::Num5,
            KeyName::Numpad6 => egui::Key::Num6,
            KeyName::Numpad7 => egui::Key::Num7,
            KeyName::Numpad8 => egui::Key::Num8,
            KeyName::Numpad9 => egui::Key::Num9,
            KeyName::NumpadAdd
            | KeyName::NumpadSubtract
            | KeyName::NumpadMultiply
            | KeyName::NumpadDivide
            | KeyName::NumpadDecimal
            | KeyName::NumpadEnter
            | KeyName::JisCaret
            | KeyName::JisAt
            | KeyName::IntlYen
            | KeyName::IntlRo => return None,
            KeyName::F1 => egui::Key::F1,
            KeyName::F2 => egui::Key::F2,
            KeyName::F3 => egui::Key::F3,
            KeyName::F4 => egui::Key::F4,
            KeyName::F5 => egui::Key::F5,
            KeyName::F6 => egui::Key::F6,
            KeyName::F7 => egui::Key::F7,
            KeyName::F8 => egui::Key::F8,
            KeyName::F9 => egui::Key::F9,
            KeyName::F10 => egui::Key::F10,
            KeyName::F11 => egui::Key::F11,
            KeyName::F12 => egui::Key::F12,
            KeyName::F13 => egui::Key::F13,
            KeyName::F14 => egui::Key::F14,
            KeyName::F15 => egui::Key::F15,
            KeyName::F16 => egui::Key::F16,
            KeyName::F17 => egui::Key::F17,
            KeyName::F18 => egui::Key::F18,
            KeyName::F19 => egui::Key::F19,
            KeyName::F20 => egui::Key::F20,
            KeyName::F21 => egui::Key::F21,
            KeyName::F22 => egui::Key::F22,
            KeyName::F23 => egui::Key::F23,
            KeyName::F24 => egui::Key::F24,
            KeyName::Left => egui::Key::ArrowLeft,
            KeyName::Right => egui::Key::ArrowRight,
            KeyName::Up => egui::Key::ArrowUp,
            KeyName::Down => egui::Key::ArrowDown,
            KeyName::Home => egui::Key::Home,
            KeyName::End => egui::Key::End,
            KeyName::PageUp => egui::Key::PageUp,
            KeyName::PageDown => egui::Key::PageDown,
            KeyName::Space => egui::Key::Space,
            KeyName::Enter => egui::Key::Enter,
            KeyName::Esc => egui::Key::Escape,
            KeyName::Tab => egui::Key::Tab,
            KeyName::Backspace => egui::Key::Backspace,
            KeyName::Delete => egui::Key::Delete,
            KeyName::OpenBracket => egui::Key::OpenBracket,
            KeyName::CloseBracket => egui::Key::CloseBracket,
            KeyName::Semicolon => egui::Key::Semicolon,
            KeyName::Colon => egui::Key::Colon,
            KeyName::Comma => egui::Key::Comma,
            KeyName::Period => egui::Key::Period,
            KeyName::Backslash => egui::Key::Backslash,
            KeyName::Slash => egui::Key::Slash,
            KeyName::Minus => egui::Key::Minus,
        })
    }

    pub fn from_egui(key: egui::Key) -> Option<Self> {
        Some(match key {
            egui::Key::A => KeyName::A,
            egui::Key::B => KeyName::B,
            egui::Key::C => KeyName::C,
            egui::Key::D => KeyName::D,
            egui::Key::E => KeyName::E,
            egui::Key::F => KeyName::F,
            egui::Key::G => KeyName::G,
            egui::Key::H => KeyName::H,
            egui::Key::I => KeyName::I,
            egui::Key::J => KeyName::J,
            egui::Key::K => KeyName::K,
            egui::Key::L => KeyName::L,
            egui::Key::M => KeyName::M,
            egui::Key::N => KeyName::N,
            egui::Key::O => KeyName::O,
            egui::Key::P => KeyName::P,
            egui::Key::Q => KeyName::Q,
            egui::Key::R => KeyName::R,
            egui::Key::S => KeyName::S,
            egui::Key::T => KeyName::T,
            egui::Key::U => KeyName::U,
            egui::Key::V => KeyName::V,
            egui::Key::W => KeyName::W,
            egui::Key::X => KeyName::X,
            egui::Key::Y => KeyName::Y,
            egui::Key::Z => KeyName::Z,
            egui::Key::Num0 => KeyName::Num0,
            egui::Key::Num1 => KeyName::Num1,
            egui::Key::Num2 => KeyName::Num2,
            egui::Key::Num3 => KeyName::Num3,
            egui::Key::Num4 => KeyName::Num4,
            egui::Key::Num5 => KeyName::Num5,
            egui::Key::Num6 => KeyName::Num6,
            egui::Key::Num7 => KeyName::Num7,
            egui::Key::Num8 => KeyName::Num8,
            egui::Key::Num9 => KeyName::Num9,
            egui::Key::F1 => KeyName::F1,
            egui::Key::F2 => KeyName::F2,
            egui::Key::F3 => KeyName::F3,
            egui::Key::F4 => KeyName::F4,
            egui::Key::F5 => KeyName::F5,
            egui::Key::F6 => KeyName::F6,
            egui::Key::F7 => KeyName::F7,
            egui::Key::F8 => KeyName::F8,
            egui::Key::F9 => KeyName::F9,
            egui::Key::F10 => KeyName::F10,
            egui::Key::F11 => KeyName::F11,
            egui::Key::F12 => KeyName::F12,
            egui::Key::F13 => KeyName::F13,
            egui::Key::F14 => KeyName::F14,
            egui::Key::F15 => KeyName::F15,
            egui::Key::F16 => KeyName::F16,
            egui::Key::F17 => KeyName::F17,
            egui::Key::F18 => KeyName::F18,
            egui::Key::F19 => KeyName::F19,
            egui::Key::F20 => KeyName::F20,
            egui::Key::F21 => KeyName::F21,
            egui::Key::F22 => KeyName::F22,
            egui::Key::F23 => KeyName::F23,
            egui::Key::F24 => KeyName::F24,
            egui::Key::ArrowLeft => KeyName::Left,
            egui::Key::ArrowRight => KeyName::Right,
            egui::Key::ArrowUp => KeyName::Up,
            egui::Key::ArrowDown => KeyName::Down,
            egui::Key::Home => KeyName::Home,
            egui::Key::End => KeyName::End,
            egui::Key::PageUp => KeyName::PageUp,
            egui::Key::PageDown => KeyName::PageDown,
            egui::Key::Space => KeyName::Space,
            egui::Key::Enter => KeyName::Enter,
            egui::Key::Escape => KeyName::Esc,
            egui::Key::Tab => KeyName::Tab,
            egui::Key::Backspace => KeyName::Backspace,
            egui::Key::Delete => KeyName::Delete,
            egui::Key::OpenBracket => KeyName::OpenBracket,
            egui::Key::CloseBracket => KeyName::CloseBracket,
            egui::Key::Semicolon => KeyName::Semicolon,
            egui::Key::Colon => KeyName::Colon,
            egui::Key::Comma => KeyName::Comma,
            egui::Key::Period => KeyName::Period,
            egui::Key::Backslash => KeyName::Backslash,
            egui::Key::Slash => KeyName::Slash,
            egui::Key::Minus => KeyName::Minus,
            _ => return None,
        })
    }

    pub fn to_vk(self) -> u32 {
        match self {
            KeyName::A => 0x41,
            KeyName::B => 0x42,
            KeyName::C => 0x43,
            KeyName::D => 0x44,
            KeyName::E => 0x45,
            KeyName::F => 0x46,
            KeyName::G => 0x47,
            KeyName::H => 0x48,
            KeyName::I => 0x49,
            KeyName::J => 0x4A,
            KeyName::K => 0x4B,
            KeyName::L => 0x4C,
            KeyName::M => 0x4D,
            KeyName::N => 0x4E,
            KeyName::O => 0x4F,
            KeyName::P => 0x50,
            KeyName::Q => 0x51,
            KeyName::R => 0x52,
            KeyName::S => 0x53,
            KeyName::T => 0x54,
            KeyName::U => 0x55,
            KeyName::V => 0x56,
            KeyName::W => 0x57,
            KeyName::X => 0x58,
            KeyName::Y => 0x59,
            KeyName::Z => 0x5A,
            KeyName::Num0 => 0x30,
            KeyName::Num1 => 0x31,
            KeyName::Num2 => 0x32,
            KeyName::Num3 => 0x33,
            KeyName::Num4 => 0x34,
            KeyName::Num5 => 0x35,
            KeyName::Num6 => 0x36,
            KeyName::Num7 => 0x37,
            KeyName::Num8 => 0x38,
            KeyName::Num9 => 0x39,
            KeyName::Numpad0 => 0x60,
            KeyName::Numpad1 => 0x61,
            KeyName::Numpad2 => 0x62,
            KeyName::Numpad3 => 0x63,
            KeyName::Numpad4 => 0x64,
            KeyName::Numpad5 => 0x65,
            KeyName::Numpad6 => 0x66,
            KeyName::Numpad7 => 0x67,
            KeyName::Numpad8 => 0x68,
            KeyName::Numpad9 => 0x69,
            KeyName::NumpadMultiply => 0x6A,
            KeyName::NumpadAdd => 0x6B,
            KeyName::NumpadSubtract => 0x6D,
            KeyName::NumpadDecimal => 0x6E,
            KeyName::NumpadDivide => 0x6F,
            KeyName::F1 => 0x70,
            KeyName::F2 => 0x71,
            KeyName::F3 => 0x72,
            KeyName::F4 => 0x73,
            KeyName::F5 => 0x74,
            KeyName::F6 => 0x75,
            KeyName::F7 => 0x76,
            KeyName::F8 => 0x77,
            KeyName::F9 => 0x78,
            KeyName::F10 => 0x79,
            KeyName::F11 => 0x7A,
            KeyName::F12 => 0x7B,
            KeyName::F13 => 0x7C,
            KeyName::F14 => 0x7D,
            KeyName::F15 => 0x7E,
            KeyName::F16 => 0x7F,
            KeyName::F17 => 0x80,
            KeyName::F18 => 0x81,
            KeyName::F19 => 0x82,
            KeyName::F20 => 0x83,
            KeyName::F21 => 0x84,
            KeyName::F22 => 0x85,
            KeyName::F23 => 0x86,
            KeyName::F24 => 0x87,
            KeyName::Left => 0x25,
            KeyName::Right => 0x27,
            KeyName::Up => 0x26,
            KeyName::Down => 0x28,
            KeyName::Home => 0x24,
            KeyName::End => 0x23,
            KeyName::PageUp => 0x21,
            KeyName::PageDown => 0x22,
            KeyName::Space => 0x20,
            KeyName::Enter => 0x0D,
            KeyName::NumpadEnter => 0x0D,
            KeyName::Esc => 0x1B,
            KeyName::Tab => 0x09,
            KeyName::Backspace => 0x08,
            KeyName::Delete => 0x2E,
            KeyName::OpenBracket => 0xDB,
            KeyName::CloseBracket => 0xDD,
            KeyName::Semicolon => 0xBB,
            KeyName::Colon => 0xBA,
            KeyName::Comma => 0xBC,
            KeyName::Period => 0xBE,
            KeyName::Backslash => 0xDC,
            KeyName::Slash => 0xBF,
            KeyName::Minus => 0xBD,
            KeyName::JisCaret => 0xDE,
            KeyName::JisAt => 0xC0,
            KeyName::IntlYen => 0xDC,
            KeyName::IntlRo => 0xE2,
        }
    }

    /// Extended-bit discriminator for KeyHold slots whose physical identity
    /// cannot be recovered from `GetAsyncKeyState(to_vk())` alone.
    ///
    /// Main Enter and numpad Enter intentionally share VK_RETURN and already
    /// have a per-HWND held latch that preserves the extended bit. Other slots
    /// keep their existing VK fallback; this fix does not broaden that boundary.
    #[cfg(windows)]
    const fn routed_hold_extended(self) -> Option<bool> {
        match self {
            KeyName::Enter => Some(false),
            KeyName::NumpadEnter => Some(true),
            _ => None,
        }
    }

    /// Win32 edge を消費したときに、同じ物理押下から egui が生成した双子イベントを
    /// 一緒に claim するための egui Key。
    ///
    /// `to_egui` は「**照合に使ってよいか**」を表すので `NumpadEnter` は `None` になる
    /// (egui は本体 Enter と同じ `Key::Enter` へ畳むため、照合に使うと取り違える)。
    /// claim では逆に**畳まれた先を知る必要がある**: その押下は確かに `Key::Enter` を
    /// 生んでいるので、残すと後続の Enter 割り当て (`FsClose` 等) がそれを拾ってしまう。
    fn egui_twin_key_for_claim(self) -> Option<egui::Key> {
        self.to_egui().or(match self {
            KeyName::NumpadEnter => Some(egui::Key::Enter),
            _ => None,
        })
    }

    /// egui イベントだけでは、その物理スロットが押されたのか判断できないか。
    ///
    /// egui は `NumpadEnter` を `Key::Enter` へ、`Numpad0-9` を `Num0-9` へ畳む。畳まれた
    /// **先**のスロット (`Enter` / `Num0-9`) は、egui の `Key::Enter` を見ても本体キーなのか
    /// テンキーなのか区別できない。viewport が frame-active なら Win32 キューが正本なので、
    /// これらのスロットは「該当 edge が無い = 押されていない」とし、egui へ落ちない。
    ///
    /// 実害 (2026-08-05): フルスクリーン中の NumpadEnter は fullscreen viewport の Win32 edge
    /// になる一方、egui イベントは main viewport にも届く。main 側には対応する edge が無いので
    /// egui へ落ち、`Key::Enter` を `FsClose` (既定 Enter) が拾って表示が閉じていた。
    pub(crate) fn egui_event_cannot_identify_slot(self) -> bool {
        matches!(
            self,
            KeyName::Enter
                | KeyName::Num0
                | KeyName::Num1
                | KeyName::Num2
                | KeyName::Num3
                | KeyName::Num4
                | KeyName::Num5
                | KeyName::Num6
                | KeyName::Num7
                | KeyName::Num8
                | KeyName::Num9
        )
    }

    /// KeyHold の同フレーム押下+離し (fast-tap) 救済に使う egui Key。
    /// `to_egui` が**別の物理キーへ畳む**もの (Numpad0-9 → 上段 Num0-9) は None を返し、
    /// テンキー割当なのに上段数字キーのイベントを消費 / 誤発火させない
    /// (review-v2.3.0 hunt P2)。これらのキーの hold 判定は OS 直読み
    /// (`key_held_via_os` = VK_NUMPAD1 等の固有 VK) 側で正しく成立する。
    pub fn egui_key_for_hold_edges(self) -> Option<egui::Key> {
        match self {
            KeyName::Numpad0
            | KeyName::Numpad1
            | KeyName::Numpad2
            | KeyName::Numpad3
            | KeyName::Numpad4
            | KeyName::Numpad5
            | KeyName::Numpad6
            | KeyName::Numpad7
            | KeyName::Numpad8
            | KeyName::Numpad9 => None,
            other => other.to_egui(),
        }
    }

    pub fn matches_win32(self, virtual_key: u32, scan_code: u16, _extended: bool) -> bool {
        match self {
            KeyName::JisCaret => scan_code == Self::JIS_CARET_SCAN,
            KeyName::JisAt => scan_code == Self::JIS_AT_SCAN,
            KeyName::IntlYen => scan_code == Self::INTL_YEN_SCAN,
            KeyName::IntlRo => scan_code == Self::INTL_RO_SCAN,
            KeyName::Enter => virtual_key == self.to_vk() && !_extended,
            KeyName::NumpadEnter => virtual_key == self.to_vk() && _extended,
            // On JIS keyboards VK_OEM_5 is the Yen key.  Keep the legacy
            // Backslash slot for layouts that really report the US backslash
            // position, but do not let it steal the JIS Yen physical key.
            KeyName::Backslash => virtual_key == self.to_vk() && scan_code != Self::INTL_YEN_SCAN,
            _ => virtual_key == self.to_vk(),
        }
    }

    pub fn from_win32(virtual_key: u32, scan_code: u16, _extended: bool) -> Option<Self> {
        if scan_code == Self::JIS_CARET_SCAN {
            return Some(KeyName::JisCaret);
        }
        if scan_code == Self::JIS_AT_SCAN {
            return Some(KeyName::JisAt);
        }
        if scan_code == Self::INTL_YEN_SCAN {
            return Some(KeyName::IntlYen);
        }
        if scan_code == Self::INTL_RO_SCAN {
            return Some(KeyName::IntlRo);
        }
        if virtual_key == 0x0D && _extended {
            return Some(KeyName::NumpadEnter);
        }
        Some(match virtual_key {
            0x41 => KeyName::A,
            0x42 => KeyName::B,
            0x43 => KeyName::C,
            0x44 => KeyName::D,
            0x45 => KeyName::E,
            0x46 => KeyName::F,
            0x47 => KeyName::G,
            0x48 => KeyName::H,
            0x49 => KeyName::I,
            0x4A => KeyName::J,
            0x4B => KeyName::K,
            0x4C => KeyName::L,
            0x4D => KeyName::M,
            0x4E => KeyName::N,
            0x4F => KeyName::O,
            0x50 => KeyName::P,
            0x51 => KeyName::Q,
            0x52 => KeyName::R,
            0x53 => KeyName::S,
            0x54 => KeyName::T,
            0x55 => KeyName::U,
            0x56 => KeyName::V,
            0x57 => KeyName::W,
            0x58 => KeyName::X,
            0x59 => KeyName::Y,
            0x5A => KeyName::Z,
            0x30 => KeyName::Num0,
            0x31 => KeyName::Num1,
            0x32 => KeyName::Num2,
            0x33 => KeyName::Num3,
            0x34 => KeyName::Num4,
            0x35 => KeyName::Num5,
            0x36 => KeyName::Num6,
            0x37 => KeyName::Num7,
            0x38 => KeyName::Num8,
            0x39 => KeyName::Num9,
            0x60 => KeyName::Numpad0,
            0x61 => KeyName::Numpad1,
            0x62 => KeyName::Numpad2,
            0x63 => KeyName::Numpad3,
            0x64 => KeyName::Numpad4,
            0x65 => KeyName::Numpad5,
            0x66 => KeyName::Numpad6,
            0x67 => KeyName::Numpad7,
            0x68 => KeyName::Numpad8,
            0x69 => KeyName::Numpad9,
            0x6A => KeyName::NumpadMultiply,
            0x6B => KeyName::NumpadAdd,
            0x6D => KeyName::NumpadSubtract,
            0x6E => KeyName::NumpadDecimal,
            0x6F => KeyName::NumpadDivide,
            0x70 => KeyName::F1,
            0x71 => KeyName::F2,
            0x72 => KeyName::F3,
            0x73 => KeyName::F4,
            0x74 => KeyName::F5,
            0x75 => KeyName::F6,
            0x76 => KeyName::F7,
            0x77 => KeyName::F8,
            0x78 => KeyName::F9,
            0x79 => KeyName::F10,
            0x7A => KeyName::F11,
            0x7B => KeyName::F12,
            0x7C => KeyName::F13,
            0x7D => KeyName::F14,
            0x7E => KeyName::F15,
            0x7F => KeyName::F16,
            0x80 => KeyName::F17,
            0x81 => KeyName::F18,
            0x82 => KeyName::F19,
            0x83 => KeyName::F20,
            0x84 => KeyName::F21,
            0x85 => KeyName::F22,
            0x86 => KeyName::F23,
            0x87 => KeyName::F24,
            0x25 => KeyName::Left,
            0x26 => KeyName::Up,
            0x27 => KeyName::Right,
            0x28 => KeyName::Down,
            0x24 => KeyName::Home,
            0x23 => KeyName::End,
            0x21 => KeyName::PageUp,
            0x22 => KeyName::PageDown,
            0x20 => KeyName::Space,
            0x0D => KeyName::Enter,
            0x1B => KeyName::Esc,
            0x09 => KeyName::Tab,
            0x08 => KeyName::Backspace,
            0x2E => KeyName::Delete,
            0xDB => KeyName::OpenBracket,
            0xDD => KeyName::CloseBracket,
            0xBB => KeyName::Semicolon,
            0xBA => KeyName::Colon,
            0xBC => KeyName::Comma,
            0xBE => KeyName::Period,
            0xDC => KeyName::Backslash,
            0xBF => KeyName::Slash,
            0xBD => KeyName::Minus,
            _ => return None,
        })
    }

    pub fn display_name(self) -> &'static str {
        match self {
            KeyName::A => "A",
            KeyName::B => "B",
            KeyName::C => "C",
            KeyName::D => "D",
            KeyName::E => "E",
            KeyName::F => "F",
            KeyName::G => "G",
            KeyName::H => "H",
            KeyName::I => "I",
            KeyName::J => "J",
            KeyName::K => "K",
            KeyName::L => "L",
            KeyName::M => "M",
            KeyName::N => "N",
            KeyName::O => "O",
            KeyName::P => "P",
            KeyName::Q => "Q",
            KeyName::R => "R",
            KeyName::S => "S",
            KeyName::T => "T",
            KeyName::U => "U",
            KeyName::V => "V",
            KeyName::W => "W",
            KeyName::X => "X",
            KeyName::Y => "Y",
            KeyName::Z => "Z",
            KeyName::Num0 => "0",
            KeyName::Num1 => "1",
            KeyName::Num2 => "2",
            KeyName::Num3 => "3",
            KeyName::Num4 => "4",
            KeyName::Num5 => "5",
            KeyName::Num6 => "6",
            KeyName::Num7 => "7",
            KeyName::Num8 => "8",
            KeyName::Num9 => "9",
            KeyName::Numpad0 => "Numpad0",
            KeyName::Numpad1 => "Numpad1",
            KeyName::Numpad2 => "Numpad2",
            KeyName::Numpad3 => "Numpad3",
            KeyName::Numpad4 => "Numpad4",
            KeyName::Numpad5 => "Numpad5",
            KeyName::Numpad6 => "Numpad6",
            KeyName::Numpad7 => "Numpad7",
            KeyName::Numpad8 => "Numpad8",
            KeyName::Numpad9 => "Numpad9",
            KeyName::NumpadAdd => "NumpadAdd",
            KeyName::NumpadSubtract => "NumpadSubtract",
            KeyName::NumpadMultiply => "NumpadMultiply",
            KeyName::NumpadDivide => "NumpadDivide",
            KeyName::NumpadDecimal => "NumpadDecimal",
            KeyName::F1 => "F1",
            KeyName::F2 => "F2",
            KeyName::F3 => "F3",
            KeyName::F4 => "F4",
            KeyName::F5 => "F5",
            KeyName::F6 => "F6",
            KeyName::F7 => "F7",
            KeyName::F8 => "F8",
            KeyName::F9 => "F9",
            KeyName::F10 => "F10",
            KeyName::F11 => "F11",
            KeyName::F12 => "F12",
            KeyName::F13 => "F13",
            KeyName::F14 => "F14",
            KeyName::F15 => "F15",
            KeyName::F16 => "F16",
            KeyName::F17 => "F17",
            KeyName::F18 => "F18",
            KeyName::F19 => "F19",
            KeyName::F20 => "F20",
            KeyName::F21 => "F21",
            KeyName::F22 => "F22",
            KeyName::F23 => "F23",
            KeyName::F24 => "F24",
            KeyName::Left => "Left",
            KeyName::Right => "Right",
            KeyName::Up => "Up",
            KeyName::Down => "Down",
            KeyName::Home => "Home",
            KeyName::End => "End",
            KeyName::PageUp => "PageUp",
            KeyName::PageDown => "PageDown",
            KeyName::Space => "Space",
            KeyName::Enter => "Enter",
            KeyName::NumpadEnter => "NumpadEnter",
            KeyName::Esc => "Esc",
            KeyName::Tab => "Tab",
            KeyName::Backspace => "Backspace",
            KeyName::Delete => "Delete",
            KeyName::OpenBracket => "[",
            KeyName::CloseBracket => "]",
            KeyName::Semicolon => ";",
            KeyName::Colon => ":",
            KeyName::Comma => ",",
            KeyName::Period => ".",
            KeyName::Backslash => "\\",
            KeyName::Slash => "/",
            KeyName::Minus => "-",
            KeyName::JisCaret => "^",
            KeyName::JisAt => "@",
            KeyName::IntlYen => "￥",
            KeyName::IntlRo => "＼",
        }
    }

    pub fn settings_name(self) -> &'static str {
        match self {
            KeyName::IntlYen => "Yen",
            KeyName::IntlRo => "Ro",
            _ => self.display_name(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Chord {
    Key {
        ctrl: bool,
        shift: bool,
        alt: bool,
        key: KeyName,
    },
    Modifier(ModKind),
}

impl Chord {
    pub const fn new(ctrl: bool, shift: bool, alt: bool, key: KeyName) -> Self {
        Self::Key {
            ctrl,
            shift,
            alt,
            key,
        }
    }

    pub const fn key(key: KeyName) -> Self {
        Self::new(false, false, false, key)
    }

    pub const fn ctrl(key: KeyName) -> Self {
        Self::new(true, false, false, key)
    }

    pub const fn shift(key: KeyName) -> Self {
        Self::new(false, true, false, key)
    }

    pub const fn alt(key: KeyName) -> Self {
        Self::new(false, false, true, key)
    }

    pub const fn ctrl_shift(key: KeyName) -> Self {
        Self::new(true, true, false, key)
    }

    pub const fn ctrl_alt(key: KeyName) -> Self {
        Self::new(true, false, true, key)
    }

    pub const fn modifier(kind: ModKind) -> Self {
        Self::Modifier(kind)
    }

    pub(crate) const fn key_name(self) -> Option<KeyName> {
        match self {
            Self::Key { key, .. } => Some(key),
            Self::Modifier(_) => None,
        }
    }

    const fn modifier_kind(self) -> Option<ModKind> {
        match self {
            Self::Key { .. } => None,
            Self::Modifier(kind) => Some(kind),
        }
    }

    pub(crate) const fn key_modifiers(self) -> Option<(bool, bool, bool)> {
        match self {
            Self::Key {
                ctrl, shift, alt, ..
            } => Some((ctrl, shift, alt)),
            Self::Modifier(_) => None,
        }
    }

    const fn has_key_modifiers(self) -> bool {
        match self.key_modifiers() {
            Some((ctrl, shift, alt)) => ctrl || shift || alt,
            None => false,
        }
    }

    pub(crate) fn matches_egui(self, key: egui::Key, modifiers: egui::Modifiers) -> bool {
        let Self::Key {
            ctrl,
            shift,
            alt,
            key: name,
        } = self
        else {
            return false;
        };
        name.to_egui() == Some(key)
            && modifiers.ctrl == ctrl
            && modifiers.shift == shift
            && modifiers.alt == alt
            && !modifiers.mac_cmd
    }

    fn matches_modifiers(self, modifiers: egui::Modifiers) -> bool {
        let Self::Modifier(kind) = self else {
            return false;
        };
        // egui::Modifiers は左右を区別できない。非 Windows の fallback では右側限定を
        // 対応する左右不問の修飾キーへ縮退させる。
        let (ctrl, shift, alt) = match kind.egui_projection() {
            ModKind::Ctrl => (true, false, false),
            ModKind::Shift => (false, true, false),
            ModKind::Alt => (false, false, true),
            ModKind::RightCtrl | ModKind::RightShift | ModKind::RightAlt => unreachable!(),
        };
        modifiers.ctrl == ctrl
            && modifiers.shift == shift
            && modifiers.alt == alt
            && !modifiers.mac_cmd
    }

    fn matches_vk_parts(self, virtual_key: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
        let Self::Key {
            ctrl: chord_ctrl,
            shift: chord_shift,
            alt: chord_alt,
            key,
        } = self
        else {
            return false;
        };
        key.to_vk() == virtual_key && chord_ctrl == ctrl && chord_shift == shift && chord_alt == alt
    }

    fn matches_win32_parts(
        self,
        virtual_key: u32,
        scan_code: u16,
        extended: bool,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        let Self::Key {
            ctrl: chord_ctrl,
            shift: chord_shift,
            alt: chord_alt,
            key,
        } = self
        else {
            return false;
        };
        key.matches_win32(virtual_key, scan_code, extended)
            && chord_ctrl == ctrl
            && chord_shift == shift
            && chord_alt == alt
    }

    #[cfg(windows)]
    fn matches_key_edge(self, edge: crate::key_input::KeyEdge) -> bool {
        self.matches_win32_parts(
            edge.virtual_key,
            edge.scan_code,
            edge.extended,
            edge.ctrl,
            edge.shift,
            edge.alt,
        )
    }

    fn validate_for_action(self, action: KeyAction) -> Result<(), &'static str> {
        if action.trigger() == KeyTrigger::KeyHold
            && action.binding_policy() == BindingPolicy::FullChord
        {
            return if matches!(self, Self::Key { .. }) {
                Ok(())
            } else {
                Err("KeyHold actions require a normal key")
            };
        }
        self.validate_for_trigger(action.trigger())
    }

    fn validate_for_trigger(self, trigger: KeyTrigger) -> Result<(), &'static str> {
        match trigger {
            KeyTrigger::Press if matches!(self, Self::Key { .. }) => Ok(()),
            KeyTrigger::Press => Err("Press actions require a normal key"),
            KeyTrigger::ModifierHold if matches!(self, Self::Modifier(_)) => Ok(()),
            KeyTrigger::ModifierHold => Err("ModifierHold actions accept exactly one modifier key"),
            KeyTrigger::KeyHold
                if matches!(
                    self,
                    Self::Key {
                        ctrl: false,
                        shift: false,
                        alt: false,
                        ..
                    }
                ) =>
            {
                Ok(())
            }
            KeyTrigger::KeyHold => Err("KeyHold actions accept one normal key without modifiers"),
        }
    }

    pub fn display_name(self) -> String {
        self.format_name(false)
    }

    /// UI spelling is built from physical chord parts (the plus key is one part).
    fn ui_parts(self, short_backspace: bool) -> Vec<String> {
        let Self::Key {
            ctrl,
            shift,
            alt,
            key,
        } = self
        else {
            return vec![self.display_name()];
        };
        let plus = shift && key == KeyName::Semicolon;
        let question = shift && key == KeyName::Slash;
        let mut parts = Vec::new();
        if ctrl {
            parts.push("Ctrl".to_owned());
        }
        if shift && !plus && !question {
            parts.push("Shift".to_owned());
        }
        if alt {
            parts.push("Alt".to_owned());
        }
        parts.push(
            if plus {
                "+"
            } else if question {
                "?"
            } else {
                match key {
                    KeyName::Left => "←",
                    KeyName::Right => "→",
                    KeyName::Up => "↑",
                    KeyName::Down => "↓",
                    KeyName::Backspace if short_backspace => "BS",
                    _ => key.display_name(),
                }
            }
            .to_owned(),
        );
        parts
    }

    pub fn settings_name(self) -> String {
        self.format_name(true)
    }

    /// INI comment markers cannot be used as literal key names. Keep the
    /// settings/JSON spelling intact and use the parsed KeySlot alias in INI.
    fn ini_name(self) -> String {
        let settings = self.settings_name();
        if let Self::Key { key, .. } = self
            && (settings.contains(';') || settings.contains('#'))
        {
            return match settings.rsplit_once('+') {
                Some((modifiers, _)) => format!("{modifiers}+{key:?}"),
                None => format!("{key:?}"),
            };
        }
        settings
    }

    fn format_name(self, settings: bool) -> String {
        let Self::Key {
            ctrl,
            shift,
            alt,
            key,
        } = self
        else {
            let Self::Modifier(kind) = self else {
                unreachable!()
            };
            return if settings {
                kind.settings_name()
            } else {
                kind.display_name()
            }
            .to_string();
        };
        let question_mark = shift && key == KeyName::Slash;
        let plus = !settings && shift && key == KeyName::Semicolon;
        let mut parts = Vec::new();
        if ctrl {
            parts.push("Ctrl".to_string());
        }
        if shift && !question_mark && !plus {
            parts.push("Shift".to_string());
        }
        if alt {
            parts.push("Alt".to_string());
        }
        if question_mark {
            parts.push("?".to_string());
            return parts.join("+");
        }
        if plus {
            parts.push("+".to_string());
            return parts.join("+");
        }
        parts.push(if settings {
            key.settings_name().to_string()
        } else {
            key.display_name().to_string()
        });
        parts.join("+")
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ChordList {
    chords: [Option<Chord>; 3],
    len: usize,
}

impl ChordList {
    pub const EMPTY: Self = Self {
        chords: [None; 3],
        len: 0,
    };

    pub const fn one(a: Chord) -> Self {
        Self {
            chords: [Some(a), None, None],
            len: 1,
        }
    }

    pub const fn two(a: Chord, b: Chord) -> Self {
        Self {
            chords: [Some(a), Some(b), None],
            len: 2,
        }
    }

    pub const fn three(a: Chord, b: Chord, c: Chord) -> Self {
        Self {
            chords: [Some(a), Some(b), Some(c)],
            len: 3,
        }
    }

    pub fn iter(self) -> impl Iterator<Item = Chord> {
        self.chords.into_iter().take(self.len).flatten()
    }

    pub fn is_empty(self) -> bool {
        self.len == 0
    }
}

const fn digit_pair(main: KeyName, numpad: KeyName) -> ChordList {
    ChordList::two(Chord::key(main), Chord::key(numpad))
}

const fn ctrl_digit_pair(main: KeyName, numpad: KeyName) -> ChordList {
    ChordList::two(Chord::ctrl(main), Chord::ctrl(numpad))
}

const fn ctrl_alt_digit_pair(main: KeyName, numpad: KeyName) -> ChordList {
    ChordList::two(Chord::ctrl_alt(main), Chord::ctrl_alt(numpad))
}

const fn alt_digit_pair(main: KeyName, numpad: KeyName) -> ChordList {
    ChordList::two(Chord::alt(main), Chord::alt(numpad))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KeyAction {
    GlobalLocalSearch,
    GlobalFavSearch,
    GlobalMetadataSearch,
    GlobalEverythingSearch,
    GlobalOpenFolder,
    ToggleDetachedViewerMode,
    ToggleAlwaysOnTop,
    ViewCvdSimToggle,
    ViewCvdSimCycle,
    ViewCvdSimProtan,
    ViewCvdSimDeutan,
    ViewCvdSimTritan,
    ViewCvdSimAchromat,
    ToggleOtherMediaPlayback,
    ClearVideoMediaMemory,
    ClearBookResumePositions,
    UndoLastAction,
    HelpShowContextShortcuts,
    ScriptSlot1,
    ScriptSlot2,
    ScriptSlot3,
    ScriptSlot4,
    ScriptSlot5,
    ScriptSlot6,
    ScriptSlot7,
    ScriptSlot8,
    ScriptSlot9,
    ScriptSlot10,
    ScriptSlot11,
    ScriptSlot12,
    ScriptSlot13,
    ScriptSlot14,
    ScriptSlot15,
    ScriptSlot16,
    ScriptSlot17,
    ScriptSlot18,
    ScriptSlot19,
    ScriptSlot20,
    GridScriptSlot1,
    GridScriptSlot2,
    GridScriptSlot3,
    GridScriptSlot4,
    GridScriptSlot5,
    GridScriptSlot6,
    GridScriptSlot7,
    GridScriptSlot8,
    GridScriptSlot9,
    GridScriptSlot10,
    GridScriptSlot11,
    GridScriptSlot12,
    GridScriptSlot13,
    GridScriptSlot14,
    GridScriptSlot15,
    GridScriptSlot16,
    GridScriptSlot17,
    GridScriptSlot18,
    GridScriptSlot19,
    GridScriptSlot20,
    FsImageScriptSlot1,
    FsImageScriptSlot2,
    FsImageScriptSlot3,
    FsImageScriptSlot4,
    FsImageScriptSlot5,
    FsImageScriptSlot6,
    FsImageScriptSlot7,
    FsImageScriptSlot8,
    FsImageScriptSlot9,
    FsImageScriptSlot10,
    FsImageScriptSlot11,
    FsImageScriptSlot12,
    FsImageScriptSlot13,
    FsImageScriptSlot14,
    FsImageScriptSlot15,
    FsImageScriptSlot16,
    FsImageScriptSlot17,
    FsImageScriptSlot18,
    FsImageScriptSlot19,
    FsImageScriptSlot20,
    FsVideoScriptSlot1,
    FsVideoScriptSlot2,
    FsVideoScriptSlot3,
    FsVideoScriptSlot4,
    FsVideoScriptSlot5,
    FsVideoScriptSlot6,
    FsVideoScriptSlot7,
    FsVideoScriptSlot8,
    FsVideoScriptSlot9,
    FsVideoScriptSlot10,
    FsVideoScriptSlot11,
    FsVideoScriptSlot12,
    FsVideoScriptSlot13,
    FsVideoScriptSlot14,
    FsVideoScriptSlot15,
    FsVideoScriptSlot16,
    FsVideoScriptSlot17,
    FsVideoScriptSlot18,
    FsVideoScriptSlot19,
    FsVideoScriptSlot20,
    GridFavoritePrev,
    GridFavoriteNext,
    GridManageFavorites,
    GridBookPrev,
    GridBookNext,
    GridOpenActiveBook,
    GridManageBooks,
    GridCollectionPrev,
    GridCollectionNext,
    GridOpenCollectionTarget,
    GridManageCollections,
    GridOpenFavorite1,
    GridOpenFavorite2,
    GridOpenFavorite3,
    GridOpenFavorite4,
    GridOpenFavorite5,
    GridOpenFavorite6,
    GridOpenFavorite7,
    GridOpenFavorite8,
    GridOpenFavorite9,
    GridOpenFavorite10,
    GridOpenFavorite11,
    GridOpenFavorite12,
    GridOpenFavorite13,
    GridOpenFavorite14,
    GridOpenFavorite15,
    GridOpenFavorite16,
    GridOpenFavorite17,
    GridOpenFavorite18,
    GridOpenFavorite19,
    GridOpenFavorite20,
    GridOpenBook1,
    GridOpenBook2,
    GridOpenBook3,
    GridOpenBook4,
    GridOpenBook5,
    GridOpenBook6,
    GridOpenBook7,
    GridOpenBook8,
    GridOpenBook9,
    GridOpenBook10,
    GridOpenBook11,
    GridOpenBook12,
    GridOpenBook13,
    GridOpenBook14,
    GridOpenBook15,
    GridOpenBook16,
    GridOpenBook17,
    GridOpenBook18,
    GridOpenBook19,
    GridOpenBook20,
    GridOpenCollection1,
    GridOpenCollection2,
    GridOpenCollection3,
    GridOpenCollection4,
    GridOpenCollection5,
    GridOpenCollection6,
    GridOpenCollection7,
    GridOpenCollection8,
    GridOpenCollection9,
    GridOpenCollection10,
    GridOpenCollection11,
    GridOpenCollection12,
    GridOpenCollection13,
    GridOpenCollection14,
    GridOpenCollection15,
    GridOpenCollection16,
    GridOpenCollection17,
    GridOpenCollection18,
    GridOpenCollection19,
    GridOpenCollection20,
    GridOpenDriveC,
    GridOpenDriveD,
    GridOpenDriveE,
    GridOpenDriveF,
    GridOpenDriveG,
    GridOpenDriveH,
    GridOpenDriveI,
    GridOpenDriveJ,
    GridOpenDriveK,
    GridOpenDriveL,
    GridOpenDriveM,
    GridOpenDriveN,
    GridOpenDriveO,
    GridOpenDriveP,
    GridOpenDriveQ,
    GridOpenDriveR,
    GridOpenDriveS,
    GridOpenDriveT,
    GridOpenDriveU,
    GridOpenDriveV,
    GridOpenDriveW,
    GridOpenDriveX,
    GridOpenDriveY,
    GridOpenDriveZ,
    GridOpenCurrentDriveRoot,
    GridSwitchDriveC,
    GridSwitchDriveD,
    GridSwitchDriveE,
    GridSwitchDriveF,
    GridSwitchDriveG,
    GridSwitchDriveH,
    GridSwitchDriveI,
    GridSwitchDriveJ,
    GridSwitchDriveK,
    GridSwitchDriveL,
    GridSwitchDriveM,
    GridSwitchDriveN,
    GridSwitchDriveO,
    GridSwitchDriveP,
    GridSwitchDriveQ,
    GridSwitchDriveR,
    GridSwitchDriveS,
    GridSwitchDriveT,
    GridSwitchDriveU,
    GridSwitchDriveV,
    GridSwitchDriveW,
    GridSwitchDriveX,
    GridSwitchDriveY,
    GridSwitchDriveZ,
    GridOpenLocationDriveList,
    GridOpenLocationReadingHistory,
    GridOpenLocationRating1,
    GridOpenLocationRating2,
    GridOpenLocationRating3,
    GridOpenLocationRating4,
    GridOpenLocationRating5,
    GridOpenLocationBooksRoot,
    GridOpenLocationDesktop,
    GridOpenLocationPictures,
    GridOpenLocationDownloads,
    GridClearRecentFolders,
    GridClearSearchInputHistory,
    GridClearReadingHistory,
    GridClearQuickFolderSlots,
    GridTogglePinnedTag1,
    GridTogglePinnedTag2,
    GridTogglePinnedTag3,
    GridTogglePinnedTag4,
    GridTogglePinnedTag5,
    GridTogglePinnedTag6,
    GridTogglePinnedTag7,
    GridTogglePinnedTag8,
    GridTogglePinnedTag9,
    GridTogglePinnedTag10,
    GridTogglePinnedTag11,
    GridTogglePinnedTag12,
    GridTogglePinnedTag13,
    GridTogglePinnedTag14,
    GridTogglePinnedTag15,
    GridTogglePinnedTag16,
    GridTogglePinnedTag17,
    GridTogglePinnedTag18,
    GridTogglePinnedTag19,
    GridTogglePinnedTag20,
    ExternalToolPicker,
    ExternalTool1,
    ExternalTool2,
    ExternalTool3,
    ExternalTool4,
    ExternalTool5,
    ExternalTool6,
    ExternalTool7,
    ExternalTool8,
    ExternalTool9,
    ExternalTool10,
    ExternalToolForContainer,
    GridSelectAll,
    GridDeselect,
    GridCutFiles,
    GridCopyFiles,
    GridCopyPath,
    GridCopyFileName,
    GridSearchNameEverything,
    GridSearchNameMetadata,
    GridSearchNameLocal,
    GridUseNamePart,
    GridHelpAskManual,
    GridCopyImage,
    GridCopyEditedImage,
    GridOpenFolderInExplorer,
    GridJumpToFolder,
    GridJumpToBookFolder,
    GridMinimizeWindow,
    GridCloseMainWindow,
    GridQuitApplication,
    GridToggleSnapshotLock,
    GridScrollTop,
    GridScrollBottom,
    GridOpenFavoritePicker,
    GridCopyEditBundle,
    GridPasteEditBundle,
    GridRefBoardPlaceImage,
    GridOrganizeFiles,
    GridToggleCheck,
    GridDelete,
    GridRename,
    GridReload,
    GridOpenSelected,
    GridOpenSelectedAsPage,
    GridOpenSelectedAsList,
    GridOpenExternalPlayer,
    GridParentFolder,
    GridPhysicalParentFolder,
    GridHistoryBack,
    GridHistoryForward,
    GridMoveFirst,
    GridMoveLast,
    GridPagePrev,
    GridPageNext,
    GridTreeFolderPrev,
    GridTreeFolderNext,
    GridSiblingFolderPrev,
    GridSiblingFolderNext,
    GridToggleMaximize,
    GridToggleFolderTreePane,
    GridToggleStackMode,
    GridEnterFolderManualOrder,
    GridConvertEpubToPdf,
    GridTagApply,
    GridTagView,
    GridRotateCw,
    GridRotateCcw,
    GridPin,
    GridComparePin,
    GridAddToActiveBook,
    GridAddToCollectionTarget,
    GridExportSelection,
    GridCombineSelection,
    GridFlipbook,
    GridCombineReopen,
    GridColumnCount1,
    GridColumnCount2,
    GridColumnCount3,
    GridColumnCount4,
    GridColumnCount5,
    GridColumnCount6,
    GridColumnCount7,
    GridColumnCount8,
    GridColumnCount9,
    GridColumnCount10,
    GridColumnCount11,
    GridColumnCount12,
    GridColumnCount13,
    GridColumnCount14,
    GridColumnCount15,
    GridColumnCount16,
    GridColumnCount17,
    GridColumnCount18,
    GridColumnCount19,
    GridColumnCount20,
    GridToggleDetailsView,
    GridOpenPreferences,
    GridOpenOperationCustomize,
    GridAdjustSlot1,
    GridAdjustSlot2,
    GridAdjustSlot3,
    GridAdjustSlot4,
    GridAdjustSlot5,
    GridAdjustSlot6,
    GridAdjustSlot7,
    GridAdjustSlot8,
    GridAdjustSlot9,
    GridAdjustSlot10,
    GridClearAdjust,
    GridApplyErase1,
    GridApplyErase2,
    GridApplyConceal1,
    GridApplyConceal2,
    GridDeleteEraseMask,
    GridDeleteConcealMask,
    FsToggleMetadata,
    FsOpenFolderInExplorer,
    FsMinimizeWindow,
    FsQuitApplication,
    FsOpenFavoritePicker,
    FsZoomModeToggle,
    FsPageOverviewToggle,
    FsPageOverviewConfirm,
    FsPageOverviewPagePrev,
    FsPageOverviewPageNext,
    FsPageOverviewFirst,
    FsPageOverviewLast,
    FsPageOverviewColumnsLess,
    FsPageOverviewColumnsMore,
    FsClose,
    FsBackToList,
    FsToggleWindowMode,
    FsDisplayMirrorToggle,
    FsJumpFirst,
    FsJumpLast,
    FsCtrlNavPrev,
    FsCtrlNavNext,
    FsListOrderPrev,
    FsListOrderNext,
    FsSiblingPrev,
    FsSiblingNext,
    FsSiblingPrevLast,
    FsListOrderPrevLast,
    FsPagePrev,
    FsPageNext,
    FsFixedJumpPrev,
    FsFixedJumpNext,
    FsFixedJumpPrevNoRtl,
    FsFixedJumpNextNoRtl,
    FsPageJumpBackSmall,
    FsPageJumpForwardSmall,
    FsPageJumpBackMedium,
    FsPageJumpForwardMedium,
    FsPageJumpBackLarge,
    FsPageJumpForwardLarge,
    FsStackJumpPrev,
    FsStackJumpNext,
    RatingItem1,
    RatingItem2,
    RatingItem3,
    RatingItem4,
    RatingItem5,
    RatingItemClear,
    RatingItemStepUp,
    RatingItemStepDown,
    RatingContainer1,
    RatingContainer2,
    RatingContainer3,
    RatingContainer4,
    RatingContainer5,
    RatingContainerClear,
    RatingContainerStepUp,
    RatingContainerStepDown,
    RatingBookPreferred1,
    RatingBookPreferred2,
    RatingBookPreferred3,
    RatingBookPreferred4,
    RatingBookPreferred5,
    RatingBookPreferredClear,
    RatingBookPreferredStepUp,
    RatingBookPreferredStepDown,
    FsContinuousScrollForward,
    FsContinuousScrollBack,
    FsSpreadShiftLeft,
    FsSpreadShiftRight,
    FsSpreadShiftPrev,
    FsSpreadShiftNext,
    FsSpreadStepPrev,
    FsSpreadStepNext,
    FsTogglePageAfterCoverAlone,
    FsToggleLastPageAlone,
    FsSlideshow,
    FsSeekStripToggle,
    FsSpaceCheck,
    FsCapture,
    FsAddToActiveBook,
    FsAddToCollectionTarget,
    FsExport,
    FsCopyEditedImage,
    FsCopyEditBundle,
    FsPasteEditBundle,
    FsRefBoardPlaceImage,
    FsCopyFiles,
    FsCopyPath,
    FsCopyFileName,
    FsCopyImage,
    FsCopyExif,
    FsCompareToggle,
    FsCompareCycle,
    FsCompareWipe,
    FsCompareDiff,
    FsRotateCw,
    FsRotateCcw,
    FsImageAnalysis,
    FsZoomMode,
    FsScrubZoomHold,
    FsPanorama,
    FsPanoramaProjection,
    FsResetView,
    FsDepthParallax,
    FsFisheyeIn,
    FsFisheyeOut,
    FsPlaneTiltReset,
    FsNavigatorToggle,
    FsPageTurnAnimationToggle,
    FsNavigatorHold,
    FsPixelGrid,
    FsLoupeLockToggle,
    FsLoupeHold,
    FsOriginalPreviewHold,
    FsEraseMode,
    FsLocalAdjustMode,
    FsConcealMode,
    FsTextMode,
    FsSnsSplitMode,
    FsBookBookmark,
    FsBgCycle,
    FsPin,
    FsSpreadSingle,
    FsViewSpread,
    FsViewLandscapeSplit,
    FsSpreadLtr,
    FsSpreadLtrCover,
    FsSpreadRtl,
    FsSpreadRtlCover,
    FsSpreadSplitLtr,
    FsSpreadSplitRtl,
    FsReadingFlowCycle,
    FsReadingDirectionToggle,
    FsFitModeCycle,
    FsZoomIn,
    FsZoomOut,
    FsPageNScrollNext,
    FsPageNScrollPrev,
    FsPageScrollUp,
    FsPageScrollDown,
    FsPageScrollLeft,
    FsPageScrollRight,
    FsPageScrollOrTurnNext,
    FsPageScrollOrTurnPrev,
    FsAiModelNext,
    FsAiModelPrev,
    FsAiModelReset,
    FsMangaScopeCycle,
    FsMangaScaleCycle,
    FsAiModelAuto,
    FsAiModelRealEsrganX4Plus,
    FsAiModelRealEsrganAnime6B,
    FsAiModelRealCugan4x,
    FsAiModelNmkdSiax4x,
    FsAiModelRealEsrGeneralV3,
    FsDenoiseCycle,
    FsPostFilterNext,
    FsPostFilterPrev,
    FsPostFilterReset,
    FsPostFilterNearest,
    FsPostFilterUpscaleSharp,
    FsPostFilterUpscaleAnime,
    FsPostFilterUpscalePixelArt,
    FsPostFilterCrtSimple,
    FsPostFilterCrtFull,
    FsPostFilterCrtArcade,
    FsPostFilterDither1bit,
    FsPostFilterGameBoy,
    FsPostFilterPc98,
    FsPostFilterGameGear,
    FsPostFilterFamicom,
    FsPostFilterMegaDrive,
    FsPostFilterMsx2Plus,
    FsPostFilterSfc,
    FsPostFilterComboFamicomCrt,
    FsPostFilterComboPc98Crt,
    FsPostFilterComboMsx2PlusCrt,
    FsPostFilterComboMegaDriveCrt,
    FsPostFilterComboSfcCrt,
    FsPostFilterSepia,
    FsPostFilterMonoNeutral,
    FsPostFilterMonoCool,
    FsPostFilterMonoWarm,
    FsPostFilterWarmTone,
    FsPostFilterCoolTone,
    FsPostFilterTealOrange,
    FsPostFilterKodakPortra,
    FsPostFilterFujiVelvia,
    FsPostFilterBleachBypass,
    FsPostFilterCrossProcess,
    FsPostFilterVintage,
    FsPostFilterFilmGrain,
    FsPostFilterVignette,
    FsPostFilterLightLeak,
    FsPostFilterSoftFocus,
    FsPostFilterHalftone,
    FsPostFilterOilPaint,
    FsPostFilterSketch,
    FsPostFilterPseudoColor4,
    FsPostFilterPseudoColorSkin,
    FsPostFilterSharpen,
    FsAdjustSlot1,
    FsAdjustSlot2,
    FsAdjustSlot3,
    FsAdjustSlot4,
    FsAdjustSlot5,
    FsAdjustSlot6,
    FsAdjustSlot7,
    FsAdjustSlot8,
    FsAdjustSlot9,
    FsAdjustSlot10,
    FsAdjustSlotDefault1,
    FsAdjustSlotDefault2,
    FsAdjustSlotDefault3,
    FsAdjustSlotDefault4,
    FsAdjustSlotDefault5,
    FsAdjustSlotDefault6,
    FsAdjustSlotDefault7,
    FsAdjustSlotDefault8,
    FsAdjustSlotDefault9,
    FsAdjustSlotDefault10,
    FsAdjustCopyGlobalDefaultToFavorite,
    FsClearAdjust,
    FsApplyErase1,
    FsApplyErase2,
    FsApplyConceal1,
    FsApplyConceal2,
    FsDeleteEraseMask,
    FsDeleteConcealMask,
    VideoExternalPlayer,
    VideoCloseFullscreen,
    VideoPlayPause,
    VideoSeekStart,
    VideoSeekBackSmall,
    VideoSeekForwardSmall,
    VideoSeekBackMedium,
    VideoSeekForwardMedium,
    VideoSeekBackLarge,
    VideoSeekForwardLarge,
    VideoFrameStepBack,
    VideoFrameStepForward,
    VideoFrameJumpBackSmall,
    VideoFrameJumpForwardSmall,
    VideoFrameJumpBackMedium,
    VideoFrameJumpForwardMedium,
    VideoFrameJumpBackLarge,
    VideoFrameJumpForwardLarge,
    VideoVolumeUp,
    VideoVolumeDown,
    VideoNextFile,
    VideoPrevFile,
    VideoMute,
    VideoAudioEffectsToggle,
    VideoNormalizeToggle,
    VideoPartVolumeToggle,
    VideoLoop,
    VideoAbRepeat,
    VideoAbRepeatSetStart,
    VideoAbRepeatSetEnd,
    VideoAbRepeatClear,
    VideoSpeedUp,
    VideoSpeedDown,
    VideoSpeedFineUp,
    VideoSpeedFineDown,
    VideoSpeedReset,
    VideoSpeedCycle,

    VideoRotateCw,
    VideoRotateCcw,
    VideoMarkerPrev,
    VideoMarkerNext,
    VideoPin,
    VideoPerfOverlay,
    VideoTileMode,
    VideoSeekStripCycle,
    VideoSeekStripToggle,
    VideoSeekStripNone,
    VideoSeekStripThumbnails,
    VideoSeekStripWaveform,
    VideoTimelineRangeNarrower,
    VideoTimelineRangeWider,
    VideoScaleFilterNext,
    VideoAnime4kRemeasure,
    VideoBookmark,
    VideoCapture,
    VideoAddToActiveBook,
    VideoAddToCollectionTarget,
    VideoCompareToggle,
    VideoCompareCycle,
    VideoCompareWipe,
    VideoCompareDiff,
    VideoAdjustSlot1,
    VideoAdjustSlot2,
    VideoAdjustSlot3,
    VideoAdjustSlot4,
    VideoAdjustSlot5,
    VideoAdjustSlot6,
    VideoAdjustSlot7,
    VideoAdjustSlot8,
    VideoAdjustSlot9,
    VideoAdjustSlot10,
    /// 動画→音声モード (映像を消して音楽ビューで聴く、Inc 7) のトグル。動画では enter、
    /// 音声モード中は exit。音声ファイル単体では対象外 (映像が無いので no-op)。
    VideoToggleAudioMode,
    VideoNextAudioTrack,
    EraseConfirm,
    EraseConfirmPolygon,
    EraseRedo,
    EraseUndo,
    EraseDeleteShape,
    EraseToolSelect,
    EraseToolBrush,
    EraseToolBucket,
    EraseToolLasso,
    EraseToolPolygon,
    EraseToolVLine,
    EraseToolHLine,
    EraseToolLine,
    EraseToolRect,
    EraseToolEllipse,
    ErasePaintMode,
    EraseEraseMode,
    EraseSpacePan,
    EraseScrubZoomHold,
    ErasePreviewHold,
    ConcealExit,
    ConcealConfirmPolygon,
    ConcealRedo,
    ConcealUndo,
    ConcealDeleteShape,
    ConcealPixelGrid,
    ConcealTypeCycle,
    ConcealPreset1,
    ConcealPreset2,
    ConcealPreset3,
    ConcealPreset4,
    ConcealPaintMode,
    ConcealEraseMode,
    ConcealToolSelect,
    ConcealToolBrush,
    ConcealToolBucket,
    ConcealToolLasso,
    ConcealToolPolygon,
    ConcealToolLine,
    ConcealToolVLine,
    ConcealToolHLine,
    ConcealToolRect,
    ConcealToolEllipse,
    ConcealSpacePan,
    ConcealScrubZoomHold,
    ConcealPreviewHold,
    CropForceCreateHold,
    CropSpacePan,
    CropScrubZoomHold,
    CropExecute,
    SnsSplitExecute,
    TextConfirm,
    TextRedo,
    TextUndo,
    TextSpacePan,
    TextScrubZoomHold,
    LaShowSource,
    LaShowMask,
    LaPaintAdd,
    LaPaintErase,
    LaToolBrush,
    LaToolBucket,
    LaToolEdgeBrush,
    LaToolGapFill,
    LaToolLasso,
    LaToolPolygon,
    LaToolSelect,
    LaToolLine,
    LaToolVLine,
    LaToolHLine,
    LaToolRect,
    LaToolEllipse,
    LaConfirmPolygon,
    LaDeleteShape,
    LaSpacePan,
    LaScrubZoomHold,
}

/// Video adjustment-slot load actions in slot-index order.
///
/// The array length is the number of slots, and element slot_idx is the
/// action that loads that slot.
pub const VIDEO_ADJUST_SLOT_ACTIONS: [KeyAction; 10] = [
    KeyAction::VideoAdjustSlot1,
    KeyAction::VideoAdjustSlot2,
    KeyAction::VideoAdjustSlot3,
    KeyAction::VideoAdjustSlot4,
    KeyAction::VideoAdjustSlot5,
    KeyAction::VideoAdjustSlot6,
    KeyAction::VideoAdjustSlot7,
    KeyAction::VideoAdjustSlot8,
    KeyAction::VideoAdjustSlot9,
    KeyAction::VideoAdjustSlot10,
];

/// Video seek-strip actions in input-dispatch priority order.
pub const VIDEO_SEEK_STRIP_ACTIONS: [KeyAction; 5] = [
    KeyAction::VideoSeekStripCycle,
    KeyAction::VideoSeekStripToggle,
    KeyAction::VideoSeekStripNone,
    KeyAction::VideoSeekStripThumbnails,
    KeyAction::VideoSeekStripWaveform,
];

const ALL_ACTIONS: &[KeyAction] = &[
    KeyAction::GlobalLocalSearch,
    KeyAction::GlobalFavSearch,
    KeyAction::GlobalMetadataSearch,
    KeyAction::GlobalEverythingSearch,
    KeyAction::GlobalOpenFolder,
    KeyAction::ToggleDetachedViewerMode,
    KeyAction::ToggleAlwaysOnTop,
    KeyAction::ViewCvdSimToggle,
    KeyAction::ViewCvdSimCycle,
    KeyAction::ViewCvdSimProtan,
    KeyAction::ViewCvdSimDeutan,
    KeyAction::ViewCvdSimTritan,
    KeyAction::ViewCvdSimAchromat,
    KeyAction::ToggleOtherMediaPlayback,
    KeyAction::ClearVideoMediaMemory,
    KeyAction::ClearBookResumePositions,
    KeyAction::UndoLastAction,
    KeyAction::HelpShowContextShortcuts,
    KeyAction::ScriptSlot1,
    KeyAction::ScriptSlot2,
    KeyAction::ScriptSlot3,
    KeyAction::ScriptSlot4,
    KeyAction::ScriptSlot5,
    KeyAction::ScriptSlot6,
    KeyAction::ScriptSlot7,
    KeyAction::ScriptSlot8,
    KeyAction::ScriptSlot9,
    KeyAction::ScriptSlot10,
    KeyAction::ScriptSlot11,
    KeyAction::ScriptSlot12,
    KeyAction::ScriptSlot13,
    KeyAction::ScriptSlot14,
    KeyAction::ScriptSlot15,
    KeyAction::ScriptSlot16,
    KeyAction::ScriptSlot17,
    KeyAction::ScriptSlot18,
    KeyAction::ScriptSlot19,
    KeyAction::ScriptSlot20,
    KeyAction::GridScriptSlot1,
    KeyAction::GridScriptSlot2,
    KeyAction::GridScriptSlot3,
    KeyAction::GridScriptSlot4,
    KeyAction::GridScriptSlot5,
    KeyAction::GridScriptSlot6,
    KeyAction::GridScriptSlot7,
    KeyAction::GridScriptSlot8,
    KeyAction::GridScriptSlot9,
    KeyAction::GridScriptSlot10,
    KeyAction::GridScriptSlot11,
    KeyAction::GridScriptSlot12,
    KeyAction::GridScriptSlot13,
    KeyAction::GridScriptSlot14,
    KeyAction::GridScriptSlot15,
    KeyAction::GridScriptSlot16,
    KeyAction::GridScriptSlot17,
    KeyAction::GridScriptSlot18,
    KeyAction::GridScriptSlot19,
    KeyAction::GridScriptSlot20,
    KeyAction::FsImageScriptSlot1,
    KeyAction::FsImageScriptSlot2,
    KeyAction::FsImageScriptSlot3,
    KeyAction::FsImageScriptSlot4,
    KeyAction::FsImageScriptSlot5,
    KeyAction::FsImageScriptSlot6,
    KeyAction::FsImageScriptSlot7,
    KeyAction::FsImageScriptSlot8,
    KeyAction::FsImageScriptSlot9,
    KeyAction::FsImageScriptSlot10,
    KeyAction::FsImageScriptSlot11,
    KeyAction::FsImageScriptSlot12,
    KeyAction::FsImageScriptSlot13,
    KeyAction::FsImageScriptSlot14,
    KeyAction::FsImageScriptSlot15,
    KeyAction::FsImageScriptSlot16,
    KeyAction::FsImageScriptSlot17,
    KeyAction::FsImageScriptSlot18,
    KeyAction::FsImageScriptSlot19,
    KeyAction::FsImageScriptSlot20,
    KeyAction::FsVideoScriptSlot1,
    KeyAction::FsVideoScriptSlot2,
    KeyAction::FsVideoScriptSlot3,
    KeyAction::FsVideoScriptSlot4,
    KeyAction::FsVideoScriptSlot5,
    KeyAction::FsVideoScriptSlot6,
    KeyAction::FsVideoScriptSlot7,
    KeyAction::FsVideoScriptSlot8,
    KeyAction::FsVideoScriptSlot9,
    KeyAction::FsVideoScriptSlot10,
    KeyAction::FsVideoScriptSlot11,
    KeyAction::FsVideoScriptSlot12,
    KeyAction::FsVideoScriptSlot13,
    KeyAction::FsVideoScriptSlot14,
    KeyAction::FsVideoScriptSlot15,
    KeyAction::FsVideoScriptSlot16,
    KeyAction::FsVideoScriptSlot17,
    KeyAction::FsVideoScriptSlot18,
    KeyAction::FsVideoScriptSlot19,
    KeyAction::FsVideoScriptSlot20,
    KeyAction::GridFavoritePrev,
    KeyAction::GridFavoriteNext,
    KeyAction::GridManageFavorites,
    KeyAction::GridBookPrev,
    KeyAction::GridBookNext,
    KeyAction::GridOpenActiveBook,
    KeyAction::GridManageBooks,
    KeyAction::GridCollectionPrev,
    KeyAction::GridCollectionNext,
    KeyAction::GridOpenCollectionTarget,
    KeyAction::GridManageCollections,
    KeyAction::GridOpenFavorite1,
    KeyAction::GridOpenFavorite2,
    KeyAction::GridOpenFavorite3,
    KeyAction::GridOpenFavorite4,
    KeyAction::GridOpenFavorite5,
    KeyAction::GridOpenFavorite6,
    KeyAction::GridOpenFavorite7,
    KeyAction::GridOpenFavorite8,
    KeyAction::GridOpenFavorite9,
    KeyAction::GridOpenFavorite10,
    KeyAction::GridOpenFavorite11,
    KeyAction::GridOpenFavorite12,
    KeyAction::GridOpenFavorite13,
    KeyAction::GridOpenFavorite14,
    KeyAction::GridOpenFavorite15,
    KeyAction::GridOpenFavorite16,
    KeyAction::GridOpenFavorite17,
    KeyAction::GridOpenFavorite18,
    KeyAction::GridOpenFavorite19,
    KeyAction::GridOpenFavorite20,
    KeyAction::GridOpenBook1,
    KeyAction::GridOpenBook2,
    KeyAction::GridOpenBook3,
    KeyAction::GridOpenBook4,
    KeyAction::GridOpenBook5,
    KeyAction::GridOpenBook6,
    KeyAction::GridOpenBook7,
    KeyAction::GridOpenBook8,
    KeyAction::GridOpenBook9,
    KeyAction::GridOpenBook10,
    KeyAction::GridOpenBook11,
    KeyAction::GridOpenBook12,
    KeyAction::GridOpenBook13,
    KeyAction::GridOpenBook14,
    KeyAction::GridOpenBook15,
    KeyAction::GridOpenBook16,
    KeyAction::GridOpenBook17,
    KeyAction::GridOpenBook18,
    KeyAction::GridOpenBook19,
    KeyAction::GridOpenBook20,
    KeyAction::GridOpenCollection1,
    KeyAction::GridOpenCollection2,
    KeyAction::GridOpenCollection3,
    KeyAction::GridOpenCollection4,
    KeyAction::GridOpenCollection5,
    KeyAction::GridOpenCollection6,
    KeyAction::GridOpenCollection7,
    KeyAction::GridOpenCollection8,
    KeyAction::GridOpenCollection9,
    KeyAction::GridOpenCollection10,
    KeyAction::GridOpenCollection11,
    KeyAction::GridOpenCollection12,
    KeyAction::GridOpenCollection13,
    KeyAction::GridOpenCollection14,
    KeyAction::GridOpenCollection15,
    KeyAction::GridOpenCollection16,
    KeyAction::GridOpenCollection17,
    KeyAction::GridOpenCollection18,
    KeyAction::GridOpenCollection19,
    KeyAction::GridOpenCollection20,
    KeyAction::GridOpenDriveC,
    KeyAction::GridOpenDriveD,
    KeyAction::GridOpenDriveE,
    KeyAction::GridOpenDriveF,
    KeyAction::GridOpenDriveG,
    KeyAction::GridOpenDriveH,
    KeyAction::GridOpenDriveI,
    KeyAction::GridOpenDriveJ,
    KeyAction::GridOpenDriveK,
    KeyAction::GridOpenDriveL,
    KeyAction::GridOpenDriveM,
    KeyAction::GridOpenDriveN,
    KeyAction::GridOpenDriveO,
    KeyAction::GridOpenDriveP,
    KeyAction::GridOpenDriveQ,
    KeyAction::GridOpenDriveR,
    KeyAction::GridOpenDriveS,
    KeyAction::GridOpenDriveT,
    KeyAction::GridOpenDriveU,
    KeyAction::GridOpenDriveV,
    KeyAction::GridOpenDriveW,
    KeyAction::GridOpenDriveX,
    KeyAction::GridOpenDriveY,
    KeyAction::GridOpenDriveZ,
    KeyAction::GridOpenCurrentDriveRoot,
    KeyAction::GridSwitchDriveC,
    KeyAction::GridSwitchDriveD,
    KeyAction::GridSwitchDriveE,
    KeyAction::GridSwitchDriveF,
    KeyAction::GridSwitchDriveG,
    KeyAction::GridSwitchDriveH,
    KeyAction::GridSwitchDriveI,
    KeyAction::GridSwitchDriveJ,
    KeyAction::GridSwitchDriveK,
    KeyAction::GridSwitchDriveL,
    KeyAction::GridSwitchDriveM,
    KeyAction::GridSwitchDriveN,
    KeyAction::GridSwitchDriveO,
    KeyAction::GridSwitchDriveP,
    KeyAction::GridSwitchDriveQ,
    KeyAction::GridSwitchDriveR,
    KeyAction::GridSwitchDriveS,
    KeyAction::GridSwitchDriveT,
    KeyAction::GridSwitchDriveU,
    KeyAction::GridSwitchDriveV,
    KeyAction::GridSwitchDriveW,
    KeyAction::GridSwitchDriveX,
    KeyAction::GridSwitchDriveY,
    KeyAction::GridSwitchDriveZ,
    KeyAction::GridOpenLocationDriveList,
    KeyAction::GridOpenLocationReadingHistory,
    KeyAction::GridOpenLocationRating1,
    KeyAction::GridOpenLocationRating2,
    KeyAction::GridOpenLocationRating3,
    KeyAction::GridOpenLocationRating4,
    KeyAction::GridOpenLocationRating5,
    KeyAction::GridOpenLocationBooksRoot,
    KeyAction::GridOpenLocationDesktop,
    KeyAction::GridOpenLocationPictures,
    KeyAction::GridOpenLocationDownloads,
    KeyAction::GridClearRecentFolders,
    KeyAction::GridClearSearchInputHistory,
    KeyAction::GridClearReadingHistory,
    KeyAction::GridClearQuickFolderSlots,
    KeyAction::GridTogglePinnedTag1,
    KeyAction::GridTogglePinnedTag2,
    KeyAction::GridTogglePinnedTag3,
    KeyAction::GridTogglePinnedTag4,
    KeyAction::GridTogglePinnedTag5,
    KeyAction::GridTogglePinnedTag6,
    KeyAction::GridTogglePinnedTag7,
    KeyAction::GridTogglePinnedTag8,
    KeyAction::GridTogglePinnedTag9,
    KeyAction::GridTogglePinnedTag10,
    KeyAction::GridTogglePinnedTag11,
    KeyAction::GridTogglePinnedTag12,
    KeyAction::GridTogglePinnedTag13,
    KeyAction::GridTogglePinnedTag14,
    KeyAction::GridTogglePinnedTag15,
    KeyAction::GridTogglePinnedTag16,
    KeyAction::GridTogglePinnedTag17,
    KeyAction::GridTogglePinnedTag18,
    KeyAction::GridTogglePinnedTag19,
    KeyAction::GridTogglePinnedTag20,
    KeyAction::ExternalToolPicker,
    KeyAction::ExternalTool1,
    KeyAction::ExternalTool2,
    KeyAction::ExternalTool3,
    KeyAction::ExternalTool4,
    KeyAction::ExternalTool5,
    KeyAction::ExternalTool6,
    KeyAction::ExternalTool7,
    KeyAction::ExternalTool8,
    KeyAction::ExternalTool9,
    KeyAction::ExternalTool10,
    KeyAction::ExternalToolForContainer,
    KeyAction::GridSelectAll,
    KeyAction::GridDeselect,
    KeyAction::GridCutFiles,
    KeyAction::GridCopyFiles,
    KeyAction::GridCopyPath,
    KeyAction::GridCopyFileName,
    KeyAction::GridSearchNameEverything,
    KeyAction::GridSearchNameMetadata,
    KeyAction::GridSearchNameLocal,
    KeyAction::GridUseNamePart,
    KeyAction::GridHelpAskManual,
    KeyAction::GridCopyImage,
    KeyAction::GridCopyEditedImage,
    KeyAction::GridOpenFolderInExplorer,
    KeyAction::GridJumpToFolder,
    KeyAction::GridJumpToBookFolder,
    KeyAction::GridMinimizeWindow,
    KeyAction::GridCloseMainWindow,
    KeyAction::GridQuitApplication,
    KeyAction::GridToggleSnapshotLock,
    KeyAction::GridScrollTop,
    KeyAction::GridScrollBottom,
    KeyAction::GridOpenFavoritePicker,
    KeyAction::GridCopyEditBundle,
    KeyAction::GridPasteEditBundle,
    KeyAction::GridRefBoardPlaceImage,
    KeyAction::GridOrganizeFiles,
    KeyAction::GridToggleCheck,
    KeyAction::GridDelete,
    KeyAction::GridRename,
    KeyAction::GridReload,
    KeyAction::GridOpenSelected,
    KeyAction::GridOpenSelectedAsPage,
    KeyAction::GridOpenSelectedAsList,
    KeyAction::GridOpenExternalPlayer,
    KeyAction::GridParentFolder,
    KeyAction::GridPhysicalParentFolder,
    KeyAction::GridHistoryBack,
    KeyAction::GridHistoryForward,
    KeyAction::GridMoveFirst,
    KeyAction::GridMoveLast,
    KeyAction::GridPagePrev,
    KeyAction::GridPageNext,
    KeyAction::GridTreeFolderPrev,
    KeyAction::GridTreeFolderNext,
    KeyAction::GridSiblingFolderPrev,
    KeyAction::GridSiblingFolderNext,
    KeyAction::GridToggleMaximize,
    KeyAction::GridToggleFolderTreePane,
    KeyAction::GridToggleStackMode,
    KeyAction::GridEnterFolderManualOrder,
    KeyAction::GridConvertEpubToPdf,
    KeyAction::GridTagApply,
    KeyAction::GridTagView,
    KeyAction::GridRotateCw,
    KeyAction::GridRotateCcw,
    KeyAction::GridPin,
    KeyAction::GridComparePin,
    KeyAction::GridAddToActiveBook,
    KeyAction::GridAddToCollectionTarget,
    KeyAction::GridExportSelection,
    KeyAction::GridCombineSelection,
    KeyAction::GridFlipbook,
    KeyAction::GridCombineReopen,
    KeyAction::GridColumnCount1,
    KeyAction::GridColumnCount2,
    KeyAction::GridColumnCount3,
    KeyAction::GridColumnCount4,
    KeyAction::GridColumnCount5,
    KeyAction::GridColumnCount6,
    KeyAction::GridColumnCount7,
    KeyAction::GridColumnCount8,
    KeyAction::GridColumnCount9,
    KeyAction::GridColumnCount10,
    KeyAction::GridColumnCount11,
    KeyAction::GridColumnCount12,
    KeyAction::GridColumnCount13,
    KeyAction::GridColumnCount14,
    KeyAction::GridColumnCount15,
    KeyAction::GridColumnCount16,
    KeyAction::GridColumnCount17,
    KeyAction::GridColumnCount18,
    KeyAction::GridColumnCount19,
    KeyAction::GridColumnCount20,
    KeyAction::GridToggleDetailsView,
    KeyAction::GridOpenPreferences,
    KeyAction::GridOpenOperationCustomize,
    KeyAction::GridAdjustSlot1,
    KeyAction::GridAdjustSlot2,
    KeyAction::GridAdjustSlot3,
    KeyAction::GridAdjustSlot4,
    KeyAction::GridAdjustSlot5,
    KeyAction::GridAdjustSlot6,
    KeyAction::GridAdjustSlot7,
    KeyAction::GridAdjustSlot8,
    KeyAction::GridAdjustSlot9,
    KeyAction::GridAdjustSlot10,
    KeyAction::GridClearAdjust,
    KeyAction::GridApplyErase1,
    KeyAction::GridApplyErase2,
    KeyAction::GridApplyConceal1,
    KeyAction::GridApplyConceal2,
    KeyAction::GridDeleteEraseMask,
    KeyAction::GridDeleteConcealMask,
    KeyAction::FsToggleMetadata,
    KeyAction::FsOpenFolderInExplorer,
    KeyAction::FsMinimizeWindow,
    KeyAction::FsQuitApplication,
    KeyAction::FsOpenFavoritePicker,
    KeyAction::FsZoomModeToggle,
    KeyAction::FsPageOverviewToggle,
    KeyAction::FsPageOverviewConfirm,
    KeyAction::FsPageOverviewPagePrev,
    KeyAction::FsPageOverviewPageNext,
    KeyAction::FsPageOverviewFirst,
    KeyAction::FsPageOverviewLast,
    KeyAction::FsPageOverviewColumnsLess,
    KeyAction::FsPageOverviewColumnsMore,
    KeyAction::FsClose,
    KeyAction::FsBackToList,
    KeyAction::FsToggleWindowMode,
    KeyAction::FsDisplayMirrorToggle,
    KeyAction::FsJumpFirst,
    KeyAction::FsJumpLast,
    KeyAction::FsCtrlNavPrev,
    KeyAction::FsCtrlNavNext,
    KeyAction::FsListOrderPrev,
    KeyAction::FsListOrderNext,
    KeyAction::FsSiblingPrev,
    KeyAction::FsSiblingNext,
    KeyAction::FsSiblingPrevLast,
    KeyAction::FsListOrderPrevLast,
    KeyAction::FsPagePrev,
    KeyAction::FsPageNext,
    KeyAction::FsFixedJumpPrev,
    KeyAction::FsFixedJumpNext,
    KeyAction::FsFixedJumpPrevNoRtl,
    KeyAction::FsFixedJumpNextNoRtl,
    KeyAction::FsPageJumpBackSmall,
    KeyAction::FsPageJumpForwardSmall,
    KeyAction::FsPageJumpBackMedium,
    KeyAction::FsPageJumpForwardMedium,
    KeyAction::FsPageJumpBackLarge,
    KeyAction::FsPageJumpForwardLarge,
    KeyAction::FsStackJumpPrev,
    KeyAction::FsStackJumpNext,
    KeyAction::RatingItem1,
    KeyAction::RatingItem2,
    KeyAction::RatingItem3,
    KeyAction::RatingItem4,
    KeyAction::RatingItem5,
    KeyAction::RatingItemClear,
    KeyAction::RatingItemStepUp,
    KeyAction::RatingItemStepDown,
    KeyAction::RatingContainer1,
    KeyAction::RatingContainer2,
    KeyAction::RatingContainer3,
    KeyAction::RatingContainer4,
    KeyAction::RatingContainer5,
    KeyAction::RatingContainerClear,
    KeyAction::RatingContainerStepUp,
    KeyAction::RatingContainerStepDown,
    KeyAction::RatingBookPreferred1,
    KeyAction::RatingBookPreferred2,
    KeyAction::RatingBookPreferred3,
    KeyAction::RatingBookPreferred4,
    KeyAction::RatingBookPreferred5,
    KeyAction::RatingBookPreferredClear,
    KeyAction::RatingBookPreferredStepUp,
    KeyAction::RatingBookPreferredStepDown,
    KeyAction::FsContinuousScrollForward,
    KeyAction::FsContinuousScrollBack,
    KeyAction::FsSpreadShiftLeft,
    KeyAction::FsSpreadShiftRight,
    KeyAction::FsSpreadShiftPrev,
    KeyAction::FsSpreadShiftNext,
    KeyAction::FsSpreadStepPrev,
    KeyAction::FsSpreadStepNext,
    KeyAction::FsTogglePageAfterCoverAlone,
    KeyAction::FsToggleLastPageAlone,
    KeyAction::FsSlideshow,
    KeyAction::FsSeekStripToggle,
    KeyAction::FsSpaceCheck,
    KeyAction::FsCapture,
    KeyAction::FsAddToActiveBook,
    KeyAction::FsAddToCollectionTarget,
    KeyAction::FsExport,
    KeyAction::FsCopyEditedImage,
    KeyAction::FsCopyEditBundle,
    KeyAction::FsPasteEditBundle,
    KeyAction::FsRefBoardPlaceImage,
    KeyAction::FsCopyFiles,
    KeyAction::FsCopyPath,
    KeyAction::FsCopyFileName,
    KeyAction::FsCopyImage,
    KeyAction::FsCopyExif,
    KeyAction::FsCompareToggle,
    KeyAction::FsCompareCycle,
    KeyAction::FsCompareWipe,
    KeyAction::FsCompareDiff,
    KeyAction::FsRotateCw,
    KeyAction::FsRotateCcw,
    KeyAction::FsImageAnalysis,
    KeyAction::FsZoomMode,
    KeyAction::FsScrubZoomHold,
    KeyAction::FsPanorama,
    KeyAction::FsPanoramaProjection,
    KeyAction::FsResetView,
    KeyAction::FsDepthParallax,
    KeyAction::FsFisheyeIn,
    KeyAction::FsFisheyeOut,
    KeyAction::FsPlaneTiltReset,
    KeyAction::FsNavigatorToggle,
    KeyAction::FsPageTurnAnimationToggle,
    KeyAction::FsNavigatorHold,
    KeyAction::FsPixelGrid,
    KeyAction::FsLoupeLockToggle,
    KeyAction::FsLoupeHold,
    KeyAction::FsOriginalPreviewHold,
    KeyAction::FsEraseMode,
    KeyAction::FsLocalAdjustMode,
    KeyAction::FsConcealMode,
    KeyAction::FsTextMode,
    KeyAction::FsSnsSplitMode,
    KeyAction::FsBookBookmark,
    KeyAction::FsBgCycle,
    KeyAction::FsPin,
    KeyAction::FsSpreadSingle,
    KeyAction::FsViewSpread,
    KeyAction::FsViewLandscapeSplit,
    KeyAction::FsSpreadLtr,
    KeyAction::FsSpreadLtrCover,
    KeyAction::FsSpreadRtl,
    KeyAction::FsSpreadRtlCover,
    KeyAction::FsSpreadSplitLtr,
    KeyAction::FsSpreadSplitRtl,
    KeyAction::FsReadingFlowCycle,
    KeyAction::FsReadingDirectionToggle,
    KeyAction::FsFitModeCycle,
    KeyAction::FsZoomIn,
    KeyAction::FsZoomOut,
    KeyAction::FsPageNScrollNext,
    KeyAction::FsPageNScrollPrev,
    KeyAction::FsPageScrollUp,
    KeyAction::FsPageScrollDown,
    KeyAction::FsPageScrollLeft,
    KeyAction::FsPageScrollRight,
    KeyAction::FsPageScrollOrTurnNext,
    KeyAction::FsPageScrollOrTurnPrev,
    KeyAction::FsAiModelNext,
    KeyAction::FsAiModelPrev,
    KeyAction::FsAiModelReset,
    KeyAction::FsMangaScopeCycle,
    KeyAction::FsMangaScaleCycle,
    KeyAction::FsAiModelAuto,
    KeyAction::FsAiModelRealEsrganX4Plus,
    KeyAction::FsAiModelRealEsrganAnime6B,
    KeyAction::FsAiModelRealCugan4x,
    KeyAction::FsAiModelNmkdSiax4x,
    KeyAction::FsAiModelRealEsrGeneralV3,
    KeyAction::FsDenoiseCycle,
    KeyAction::FsPostFilterNext,
    KeyAction::FsPostFilterPrev,
    KeyAction::FsPostFilterReset,
    KeyAction::FsPostFilterNearest,
    KeyAction::FsPostFilterUpscaleSharp,
    KeyAction::FsPostFilterUpscaleAnime,
    KeyAction::FsPostFilterUpscalePixelArt,
    KeyAction::FsPostFilterCrtSimple,
    KeyAction::FsPostFilterCrtFull,
    KeyAction::FsPostFilterCrtArcade,
    KeyAction::FsPostFilterDither1bit,
    KeyAction::FsPostFilterGameBoy,
    KeyAction::FsPostFilterPc98,
    KeyAction::FsPostFilterGameGear,
    KeyAction::FsPostFilterFamicom,
    KeyAction::FsPostFilterMegaDrive,
    KeyAction::FsPostFilterMsx2Plus,
    KeyAction::FsPostFilterSfc,
    KeyAction::FsPostFilterComboFamicomCrt,
    KeyAction::FsPostFilterComboPc98Crt,
    KeyAction::FsPostFilterComboMsx2PlusCrt,
    KeyAction::FsPostFilterComboMegaDriveCrt,
    KeyAction::FsPostFilterComboSfcCrt,
    KeyAction::FsPostFilterSepia,
    KeyAction::FsPostFilterMonoNeutral,
    KeyAction::FsPostFilterMonoCool,
    KeyAction::FsPostFilterMonoWarm,
    KeyAction::FsPostFilterWarmTone,
    KeyAction::FsPostFilterCoolTone,
    KeyAction::FsPostFilterTealOrange,
    KeyAction::FsPostFilterKodakPortra,
    KeyAction::FsPostFilterFujiVelvia,
    KeyAction::FsPostFilterBleachBypass,
    KeyAction::FsPostFilterCrossProcess,
    KeyAction::FsPostFilterVintage,
    KeyAction::FsPostFilterFilmGrain,
    KeyAction::FsPostFilterVignette,
    KeyAction::FsPostFilterLightLeak,
    KeyAction::FsPostFilterSoftFocus,
    KeyAction::FsPostFilterHalftone,
    KeyAction::FsPostFilterOilPaint,
    KeyAction::FsPostFilterSketch,
    KeyAction::FsPostFilterPseudoColor4,
    KeyAction::FsPostFilterPseudoColorSkin,
    KeyAction::FsPostFilterSharpen,
    KeyAction::FsAdjustSlot1,
    KeyAction::FsAdjustSlot2,
    KeyAction::FsAdjustSlot3,
    KeyAction::FsAdjustSlot4,
    KeyAction::FsAdjustSlot5,
    KeyAction::FsAdjustSlot6,
    KeyAction::FsAdjustSlot7,
    KeyAction::FsAdjustSlot8,
    KeyAction::FsAdjustSlot9,
    KeyAction::FsAdjustSlot10,
    KeyAction::FsAdjustSlotDefault1,
    KeyAction::FsAdjustSlotDefault2,
    KeyAction::FsAdjustSlotDefault3,
    KeyAction::FsAdjustSlotDefault4,
    KeyAction::FsAdjustSlotDefault5,
    KeyAction::FsAdjustSlotDefault6,
    KeyAction::FsAdjustSlotDefault7,
    KeyAction::FsAdjustSlotDefault8,
    KeyAction::FsAdjustSlotDefault9,
    KeyAction::FsAdjustSlotDefault10,
    KeyAction::FsAdjustCopyGlobalDefaultToFavorite,
    KeyAction::FsClearAdjust,
    KeyAction::FsApplyErase1,
    KeyAction::FsApplyErase2,
    KeyAction::FsApplyConceal1,
    KeyAction::FsApplyConceal2,
    KeyAction::FsDeleteEraseMask,
    KeyAction::FsDeleteConcealMask,
    KeyAction::VideoExternalPlayer,
    KeyAction::VideoCloseFullscreen,
    KeyAction::VideoPlayPause,
    KeyAction::VideoSeekStart,
    KeyAction::VideoSeekBackSmall,
    KeyAction::VideoSeekForwardSmall,
    KeyAction::VideoSeekBackMedium,
    KeyAction::VideoSeekForwardMedium,
    KeyAction::VideoSeekBackLarge,
    KeyAction::VideoSeekForwardLarge,
    KeyAction::VideoFrameStepBack,
    KeyAction::VideoFrameStepForward,
    KeyAction::VideoFrameJumpBackSmall,
    KeyAction::VideoFrameJumpForwardSmall,
    KeyAction::VideoFrameJumpBackMedium,
    KeyAction::VideoFrameJumpForwardMedium,
    KeyAction::VideoFrameJumpBackLarge,
    KeyAction::VideoFrameJumpForwardLarge,
    KeyAction::VideoVolumeUp,
    KeyAction::VideoVolumeDown,
    KeyAction::VideoNextFile,
    KeyAction::VideoPrevFile,
    KeyAction::VideoMute,
    KeyAction::VideoAudioEffectsToggle,
    KeyAction::VideoNormalizeToggle,
    KeyAction::VideoPartVolumeToggle,
    KeyAction::VideoLoop,
    KeyAction::VideoAbRepeat,
    KeyAction::VideoAbRepeatSetStart,
    KeyAction::VideoAbRepeatSetEnd,
    KeyAction::VideoAbRepeatClear,
    KeyAction::VideoSpeedUp,
    KeyAction::VideoSpeedDown,
    KeyAction::VideoSpeedFineUp,
    KeyAction::VideoSpeedFineDown,
    KeyAction::VideoSpeedReset,
    KeyAction::VideoSpeedCycle,
    KeyAction::VideoRotateCw,
    KeyAction::VideoRotateCcw,
    KeyAction::VideoMarkerPrev,
    KeyAction::VideoMarkerNext,
    KeyAction::VideoPin,
    KeyAction::VideoPerfOverlay,
    KeyAction::VideoTileMode,
    KeyAction::VideoSeekStripCycle,
    KeyAction::VideoSeekStripToggle,
    KeyAction::VideoSeekStripNone,
    KeyAction::VideoSeekStripThumbnails,
    KeyAction::VideoSeekStripWaveform,
    KeyAction::VideoTimelineRangeNarrower,
    KeyAction::VideoTimelineRangeWider,
    KeyAction::VideoScaleFilterNext,
    KeyAction::VideoAnime4kRemeasure,
    KeyAction::VideoBookmark,
    KeyAction::VideoCapture,
    KeyAction::VideoAddToActiveBook,
    KeyAction::VideoAddToCollectionTarget,
    KeyAction::VideoCompareToggle,
    KeyAction::VideoCompareCycle,
    KeyAction::VideoCompareWipe,
    KeyAction::VideoCompareDiff,
    KeyAction::VideoAdjustSlot1,
    KeyAction::VideoAdjustSlot2,
    KeyAction::VideoAdjustSlot3,
    KeyAction::VideoAdjustSlot4,
    KeyAction::VideoAdjustSlot5,
    KeyAction::VideoAdjustSlot6,
    KeyAction::VideoAdjustSlot7,
    KeyAction::VideoAdjustSlot8,
    KeyAction::VideoAdjustSlot9,
    KeyAction::VideoAdjustSlot10,
    KeyAction::VideoToggleAudioMode,
    KeyAction::VideoNextAudioTrack,
    KeyAction::EraseConfirm,
    KeyAction::EraseConfirmPolygon,
    KeyAction::EraseRedo,
    KeyAction::EraseUndo,
    KeyAction::EraseDeleteShape,
    KeyAction::EraseToolSelect,
    KeyAction::EraseToolBrush,
    KeyAction::EraseToolBucket,
    KeyAction::EraseToolLasso,
    KeyAction::EraseToolPolygon,
    KeyAction::EraseToolVLine,
    KeyAction::EraseToolHLine,
    KeyAction::EraseToolLine,
    KeyAction::EraseToolRect,
    KeyAction::EraseToolEllipse,
    KeyAction::ErasePaintMode,
    KeyAction::EraseEraseMode,
    KeyAction::EraseSpacePan,
    KeyAction::EraseScrubZoomHold,
    KeyAction::ErasePreviewHold,
    KeyAction::ConcealExit,
    KeyAction::ConcealConfirmPolygon,
    KeyAction::ConcealRedo,
    KeyAction::ConcealUndo,
    KeyAction::ConcealDeleteShape,
    KeyAction::ConcealPixelGrid,
    KeyAction::ConcealTypeCycle,
    KeyAction::ConcealPreset1,
    KeyAction::ConcealPreset2,
    KeyAction::ConcealPreset3,
    KeyAction::ConcealPreset4,
    KeyAction::ConcealPaintMode,
    KeyAction::ConcealEraseMode,
    KeyAction::ConcealToolSelect,
    KeyAction::ConcealToolBrush,
    KeyAction::ConcealToolBucket,
    KeyAction::ConcealToolLasso,
    KeyAction::ConcealToolPolygon,
    KeyAction::ConcealToolLine,
    KeyAction::ConcealToolVLine,
    KeyAction::ConcealToolHLine,
    KeyAction::ConcealToolRect,
    KeyAction::ConcealToolEllipse,
    KeyAction::ConcealSpacePan,
    KeyAction::ConcealScrubZoomHold,
    KeyAction::ConcealPreviewHold,
    KeyAction::CropForceCreateHold,
    KeyAction::CropSpacePan,
    KeyAction::CropScrubZoomHold,
    KeyAction::CropExecute,
    KeyAction::SnsSplitExecute,
    KeyAction::TextConfirm,
    KeyAction::TextRedo,
    KeyAction::TextUndo,
    KeyAction::TextSpacePan,
    KeyAction::TextScrubZoomHold,
    KeyAction::LaShowSource,
    KeyAction::LaShowMask,
    KeyAction::LaPaintAdd,
    KeyAction::LaPaintErase,
    KeyAction::LaToolBrush,
    KeyAction::LaToolBucket,
    KeyAction::LaToolEdgeBrush,
    KeyAction::LaToolGapFill,
    KeyAction::LaToolLasso,
    KeyAction::LaToolPolygon,
    KeyAction::LaToolSelect,
    KeyAction::LaToolLine,
    KeyAction::LaToolVLine,
    KeyAction::LaToolHLine,
    KeyAction::LaToolRect,
    KeyAction::LaToolEllipse,
    KeyAction::LaConfirmPolygon,
    KeyAction::LaDeleteShape,
    KeyAction::LaSpacePan,
    KeyAction::LaScrubZoomHold,
];
// Keep this list in sync with `KeyAction`. The keymap tests compare the enum
// inventory and this array so newly added actions cannot silently miss ini generation.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CommandSpec {
    pub action: KeyAction,
    pub scope: CommandScope,
    pub trigger: KeyTrigger,
    pub binding_policy: BindingPolicy,
}

impl CommandSpec {
    pub fn from_action(action: KeyAction) -> Self {
        Self {
            action,
            scope: action.context(),
            trigger: action.trigger(),
            binding_policy: action.binding_policy(),
        }
    }

    pub fn ini_name(self) -> &'static str {
        self.action.ini_name()
    }

    pub fn description(self) -> &'static str {
        self.action.description()
    }
}

pub fn command_catalog() -> impl Iterator<Item = CommandSpec> {
    KeyAction::all()
        .iter()
        .copied()
        .map(CommandSpec::from_action)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum TopMenuId {
    File,
    Favorites,
    SmartFolders,
    Books,
    Collections,
    Tags,
    Tools,
    Settings,
    Help,
}

impl TopMenuId {
    pub const ALL: &'static [Self] = &[
        Self::File,
        Self::Favorites,
        Self::SmartFolders,
        Self::Books,
        Self::Collections,
        Self::Tags,
        Self::Tools,
        Self::Settings,
        Self::Help,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TopMenuId::File => "ファイル",
            TopMenuId::Favorites => "お気に入り",
            TopMenuId::SmartFolders => "スマートフォルダ",
            TopMenuId::Books => "製本",
            TopMenuId::Collections => "コレクション",
            TopMenuId::Tools => "ツール",
            TopMenuId::Tags => "タグ",
            TopMenuId::Settings => "設定",
            TopMenuId::Help => "ヘルプ",
        }
    }

    pub fn stable_name(self) -> &'static str {
        match self {
            TopMenuId::File => "File",
            TopMenuId::Favorites => "Favorites",
            TopMenuId::SmartFolders => "SmartFolders",
            TopMenuId::Books => "Books",
            TopMenuId::Collections => "Collections",
            TopMenuId::Tools => "Tools",
            TopMenuId::Tags => "Tags",
            TopMenuId::Settings => "Settings",
            TopMenuId::Help => "Help",
        }
    }

    pub fn parse_stable_name(name: &str) -> Option<Self> {
        match name {
            "File" => Some(TopMenuId::File),
            "Favorites" => Some(TopMenuId::Favorites),
            "SmartFolders" => Some(TopMenuId::SmartFolders),
            "Books" => Some(TopMenuId::Books),
            "Collections" => Some(TopMenuId::Collections),
            "Tools" => Some(TopMenuId::Tools),
            "Tags" => Some(TopMenuId::Tags),
            "Settings" => Some(TopMenuId::Settings),
            "Help" => Some(TopMenuId::Help),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum MenuCommandId {
    FileOpenFolder,
    FileReadingHistory,
    FileLocalSearch,
    GlobalEverythingSearch,
    FileReload,
    FileMetadataExport,
    FileMetadataImport,
    FileOpenCaptureFolder,
    FileOpenRecycleBin,
    FileQuit,
    FavoritesAddCurrentFolder,
    FavoritesEdit,
    FavoritesFavSearch,
    FavoritesMetadataSearch,
    SmartFoldersNew,
    SmartFoldersAddCurrent,
    SmartFoldersManage,
    BooksAddSelectionToActiveBook,
    BooksAddClipboardImage,
    BooksOpenRoot,
    BooksOpenActiveBook,
    BooksReorderCurrentBook,
    BooksManage,
    CollectionsAddSelectionToTarget,
    CollectionsOpenTarget,
    CollectionsImportCurrent,
    CollectionsExportCurrent,
    CollectionsExportAll,
    CollectionsSetOrderCurrent,
    CollectionsRelinkCurrent,
    CollectionsReorderCurrent,
    CollectionsRemoveMissingCurrent,
    CollectionsManage,
    TagsManagePinned,
    TagsTagView,
    ConvertToZip,
    ToolsCombineImages,
    ToolsFlipbook,
    ToolsCombineReopen,
    ToolsRefBoard,
    ToolsCreateAiCaptions,
    ToolsShowCaptionProgress,
    ToolsCreateAutoTags,
    ToolsShowAutoTagProgress,
    ToolsCreateTranscripts,
    ToolsShowTranscriptProgress,
    VideoRegisterUpscale,
    VideoDeleteUpscale,
    VideoShowUpscaleTasks,
    SettingsThumbnailCache,
    SettingsAlwaysOnTop,
    SettingsArchiveCache,
    SettingsStemCache,
    SettingsEpubCache,
    SettingsThumbnailQuality,
    SettingsStats,
    SettingsResetRotation,
    SettingsRestoreSettings,
    SettingsOperationCustomize,
    SettingsPreferences,
    SettingsRefBoard,
    SettingsRemoteConnection,
    SettingsAgentIntegration,
    HelpOpenManual,
    HelpAskManual,
    HelpAskAi,
    HelpOpenLogs,
    HelpShowWhatsNew,
    HelpAbout,
}

impl MenuCommandId {
    pub const ALL: &'static [Self] = &[
        Self::FileOpenFolder,
        Self::FileReadingHistory,
        Self::FileLocalSearch,
        Self::GlobalEverythingSearch,
        Self::FileReload,
        Self::FileMetadataExport,
        Self::FileMetadataImport,
        Self::FileOpenCaptureFolder,
        Self::FileOpenRecycleBin,
        Self::FileQuit,
        Self::FavoritesAddCurrentFolder,
        Self::FavoritesEdit,
        Self::FavoritesFavSearch,
        Self::FavoritesMetadataSearch,
        Self::SmartFoldersNew,
        Self::SmartFoldersAddCurrent,
        Self::SmartFoldersManage,
        Self::BooksAddSelectionToActiveBook,
        Self::BooksAddClipboardImage,
        Self::BooksOpenRoot,
        Self::BooksOpenActiveBook,
        Self::BooksReorderCurrentBook,
        Self::BooksManage,
        Self::CollectionsAddSelectionToTarget,
        Self::CollectionsOpenTarget,
        Self::CollectionsImportCurrent,
        Self::CollectionsExportCurrent,
        Self::CollectionsExportAll,
        Self::CollectionsSetOrderCurrent,
        Self::CollectionsRelinkCurrent,
        Self::CollectionsReorderCurrent,
        Self::CollectionsRemoveMissingCurrent,
        Self::CollectionsManage,
        Self::TagsManagePinned,
        Self::TagsTagView,
        Self::ConvertToZip,
        Self::ToolsCombineImages,
        Self::ToolsFlipbook,
        Self::ToolsCombineReopen,
        Self::ToolsRefBoard,
        Self::ToolsCreateAiCaptions,
        Self::ToolsShowCaptionProgress,
        Self::ToolsCreateAutoTags,
        Self::ToolsShowAutoTagProgress,
        Self::ToolsCreateTranscripts,
        Self::ToolsShowTranscriptProgress,
        Self::VideoRegisterUpscale,
        Self::VideoDeleteUpscale,
        Self::VideoShowUpscaleTasks,
        Self::SettingsThumbnailCache,
        Self::SettingsAlwaysOnTop,
        Self::SettingsArchiveCache,
        Self::SettingsStemCache,
        Self::SettingsEpubCache,
        Self::SettingsThumbnailQuality,
        Self::SettingsStats,
        Self::SettingsResetRotation,
        Self::SettingsRestoreSettings,
        Self::SettingsOperationCustomize,
        Self::SettingsPreferences,
        Self::SettingsRefBoard,
        Self::SettingsRemoteConnection,
        Self::SettingsAgentIntegration,
        Self::HelpOpenManual,
        Self::HelpAskManual,
        Self::HelpAskAi,
        Self::HelpOpenLogs,
        Self::HelpShowWhatsNew,
        Self::HelpAbout,
    ];

    pub fn stable_name(self) -> &'static str {
        match self {
            MenuCommandId::FileOpenFolder => "FileOpenFolder",
            MenuCommandId::FileReadingHistory => "FileReadingHistory",
            MenuCommandId::FileLocalSearch => "FileLocalSearch",
            MenuCommandId::GlobalEverythingSearch => "GlobalEverythingSearch",
            MenuCommandId::FileReload => "FileReload",
            MenuCommandId::FileMetadataExport => "FileMetadataExport",
            MenuCommandId::FileMetadataImport => "FileMetadataImport",
            MenuCommandId::FileOpenCaptureFolder => "FileOpenCaptureFolder",
            MenuCommandId::FileOpenRecycleBin => "FileOpenRecycleBin",
            MenuCommandId::FileQuit => "FileQuit",
            MenuCommandId::FavoritesAddCurrentFolder => "FavoritesAddCurrentFolder",
            MenuCommandId::FavoritesEdit => "FavoritesEdit",
            MenuCommandId::FavoritesFavSearch => "FavoritesFavSearch",
            MenuCommandId::FavoritesMetadataSearch => "FavoritesMetadataSearch",
            MenuCommandId::SmartFoldersNew => "SmartFoldersNew",
            MenuCommandId::SmartFoldersAddCurrent => "SmartFoldersAddCurrent",
            MenuCommandId::SmartFoldersManage => "SmartFoldersManage",
            MenuCommandId::BooksAddSelectionToActiveBook => "BooksAddSelectionToActiveBook",
            MenuCommandId::BooksAddClipboardImage => "BooksAddClipboardImage",
            MenuCommandId::BooksOpenRoot => "BooksOpenRoot",
            MenuCommandId::BooksOpenActiveBook => "BooksOpenActiveBook",
            MenuCommandId::BooksReorderCurrentBook => "BooksReorderCurrentBook",
            MenuCommandId::BooksManage => "BooksManage",
            MenuCommandId::CollectionsAddSelectionToTarget => "CollectionsAddSelectionToTarget",
            MenuCommandId::CollectionsOpenTarget => "CollectionsOpenTarget",
            MenuCommandId::CollectionsImportCurrent => "CollectionsImportCurrent",
            MenuCommandId::CollectionsExportCurrent => "CollectionsExportCurrent",
            MenuCommandId::CollectionsExportAll => "CollectionsExportAll",
            MenuCommandId::CollectionsSetOrderCurrent => "CollectionsSetOrderCurrent",
            MenuCommandId::CollectionsRelinkCurrent => "CollectionsRelinkCurrent",
            MenuCommandId::CollectionsReorderCurrent => "CollectionsReorderCurrent",
            MenuCommandId::CollectionsRemoveMissingCurrent => "CollectionsRemoveMissingCurrent",
            MenuCommandId::CollectionsManage => "CollectionsManage",
            MenuCommandId::ConvertToZip => "ConvertToZip",
            MenuCommandId::ToolsCombineImages => "ToolsCombineImages",
            MenuCommandId::ToolsFlipbook => "ToolsFlipbook",
            MenuCommandId::ToolsCombineReopen => "ToolsCombineReopen",
            MenuCommandId::ToolsRefBoard => "ToolsRefBoard",
            MenuCommandId::ToolsCreateAiCaptions => "ToolsCreateAiCaptions",
            MenuCommandId::ToolsShowCaptionProgress => "ToolsShowCaptionProgress",
            MenuCommandId::ToolsCreateAutoTags => "ToolsCreateAutoTags",
            MenuCommandId::ToolsShowAutoTagProgress => "ToolsShowAutoTagProgress",
            MenuCommandId::ToolsCreateTranscripts => "ToolsCreateTranscripts",
            MenuCommandId::ToolsShowTranscriptProgress => "ToolsShowTranscriptProgress",
            MenuCommandId::VideoRegisterUpscale => "VideoRegisterUpscale",
            MenuCommandId::VideoDeleteUpscale => "VideoDeleteUpscale",
            MenuCommandId::VideoShowUpscaleTasks => "VideoShowUpscaleTasks",
            MenuCommandId::TagsManagePinned => "TagsManagePinned",
            MenuCommandId::TagsTagView => "TagsTagView",
            MenuCommandId::SettingsThumbnailCache => "SettingsThumbnailCache",
            MenuCommandId::SettingsAlwaysOnTop => "SettingsAlwaysOnTop",
            MenuCommandId::SettingsArchiveCache => "SettingsArchiveCache",
            MenuCommandId::SettingsStemCache => "SettingsStemCache",
            MenuCommandId::SettingsEpubCache => "SettingsEpubCache",
            MenuCommandId::SettingsThumbnailQuality => "SettingsThumbnailQuality",
            MenuCommandId::SettingsStats => "SettingsStats",
            MenuCommandId::SettingsResetRotation => "SettingsResetRotation",
            MenuCommandId::SettingsRestoreSettings => "SettingsRestoreSettings",
            MenuCommandId::SettingsOperationCustomize => "SettingsOperationCustomize",
            MenuCommandId::SettingsPreferences => "SettingsPreferences",
            MenuCommandId::SettingsRefBoard => "SettingsRefBoard",
            MenuCommandId::HelpOpenManual => "HelpOpenManual",
            MenuCommandId::HelpAskManual => "HelpAskManual",
            MenuCommandId::HelpAskAi => "HelpAskAi",
            MenuCommandId::SettingsRemoteConnection => "SettingsRemoteConnection",
            MenuCommandId::SettingsAgentIntegration => "SettingsAgentIntegration",
            MenuCommandId::HelpOpenLogs => "HelpOpenLogs",
            MenuCommandId::HelpShowWhatsNew => "HelpShowWhatsNew",
            MenuCommandId::HelpAbout => "HelpAbout",
        }
    }

    pub fn parse_stable_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|id| id.stable_name() == name)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct MenuCommandSpec {
    pub id: MenuCommandId,
    pub parent: TopMenuId,
    pub label: &'static str,
    pub action: Option<KeyAction>,
}

impl MenuCommandSpec {
    pub fn description(self) -> &'static str {
        self.action
            .map(KeyAction::description)
            .unwrap_or(self.label)
    }
}

const MENU_COMMAND_SPECS: &[MenuCommandSpec] = &[
    MenuCommandSpec {
        id: MenuCommandId::FileOpenFolder,
        parent: TopMenuId::File,
        label: "フォルダを開く…",
        action: Some(KeyAction::GlobalOpenFolder),
    },
    MenuCommandSpec {
        id: MenuCommandId::FileReadingHistory,
        parent: TopMenuId::File,
        label: "閲覧履歴を開く",
        action: Some(KeyAction::GridOpenLocationReadingHistory),
    },
    MenuCommandSpec {
        id: MenuCommandId::FileLocalSearch,
        parent: TopMenuId::File,
        label: "現在地フィルタ",
        action: Some(KeyAction::GlobalLocalSearch),
    },
    MenuCommandSpec {
        id: MenuCommandId::GlobalEverythingSearch,
        parent: TopMenuId::File,
        label: "Everything ファイル名検索…",
        action: Some(KeyAction::GlobalEverythingSearch),
    },
    MenuCommandSpec {
        id: MenuCommandId::FileReload,
        parent: TopMenuId::File,
        label: "最新の情報に更新",
        action: Some(KeyAction::GridReload),
    },
    MenuCommandSpec {
        id: MenuCommandId::FileMetadataExport,
        parent: TopMenuId::File,
        label: "メタ情報をエクスポート…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::FileMetadataImport,
        parent: TopMenuId::File,
        label: "メタ情報をインポート…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::FileOpenCaptureFolder,
        parent: TopMenuId::File,
        label: "キャプチャ保存フォルダを開く",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::FileOpenRecycleBin,
        parent: TopMenuId::File,
        label: "ゴミ箱を開く",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::FileQuit,
        parent: TopMenuId::File,
        label: "終了",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::FavoritesAddCurrentFolder,
        parent: TopMenuId::Favorites,
        label: "このフォルダを追加…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::FavoritesEdit,
        parent: TopMenuId::Favorites,
        label: "編集",
        action: Some(KeyAction::GridManageFavorites),
    },
    MenuCommandSpec {
        id: MenuCommandId::FavoritesFavSearch,
        parent: TopMenuId::Favorites,
        label: "コンテナ検索",
        action: Some(KeyAction::GlobalFavSearch),
    },
    MenuCommandSpec {
        id: MenuCommandId::FavoritesMetadataSearch,
        parent: TopMenuId::Favorites,
        label: "アイテム検索",
        action: Some(KeyAction::GlobalMetadataSearch),
    },
    MenuCommandSpec {
        id: MenuCommandId::SmartFoldersNew,
        parent: TopMenuId::SmartFolders,
        label: "新しいスマートフォルダ…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SmartFoldersAddCurrent,
        parent: TopMenuId::SmartFolders,
        label: "現在のアイテム表示条件を追加",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SmartFoldersManage,
        parent: TopMenuId::SmartFolders,
        label: "スマートフォルダを管理…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::BooksAddSelectionToActiveBook,
        parent: TopMenuId::Books,
        label: "追加先の本に追加",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::BooksAddClipboardImage,
        parent: TopMenuId::Books,
        label: "クリップボードの画像を本に追加",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::BooksOpenRoot,
        parent: TopMenuId::Books,
        label: "本棚フォルダを開く",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::BooksOpenActiveBook,
        parent: TopMenuId::Books,
        label: "追加先の本を開く",
        action: Some(KeyAction::GridOpenActiveBook),
    },
    MenuCommandSpec {
        id: MenuCommandId::BooksReorderCurrentBook,
        parent: TopMenuId::Books,
        label: "この本を並べ替え…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::BooksManage,
        parent: TopMenuId::Books,
        label: "製本の管理…",
        action: Some(KeyAction::GridManageBooks),
    },
    MenuCommandSpec {
        id: MenuCommandId::CollectionsAddSelectionToTarget,
        parent: TopMenuId::Collections,
        label: "追加先のコレクションに追加",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::CollectionsOpenTarget,
        parent: TopMenuId::Collections,
        label: "追加先のコレクションを開く",
        action: Some(KeyAction::GridOpenCollectionTarget),
    },
    MenuCommandSpec {
        id: MenuCommandId::CollectionsImportCurrent,
        parent: TopMenuId::Collections,
        label: "現在のコレクションへインポート…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::CollectionsExportCurrent,
        parent: TopMenuId::Collections,
        label: "現在のコレクションをエクスポート…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::CollectionsExportAll,
        parent: TopMenuId::Collections,
        label: "すべてのコレクションをテキストで書き出す…（新規フォルダ）",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::CollectionsSetOrderCurrent,
        parent: TopMenuId::Collections,
        label: "現在のコレクションの並び順",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::CollectionsRelinkCurrent,
        parent: TopMenuId::Collections,
        label: "選択中の参照を再リンク",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::CollectionsReorderCurrent,
        parent: TopMenuId::Collections,
        label: "現在のコレクションを並べ替え…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::CollectionsRemoveMissingCurrent,
        parent: TopMenuId::Collections,
        label: "見つからない項目をすべて外す…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::CollectionsManage,
        parent: TopMenuId::Collections,
        label: "コレクションの管理…",
        action: Some(KeyAction::GridManageCollections),
    },
    MenuCommandSpec {
        id: MenuCommandId::TagsManagePinned,
        parent: TopMenuId::Tags,
        label: "ピン留めタグの管理…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::TagsTagView,
        parent: TopMenuId::Tags,
        label: "タグビュー",
        action: Some(KeyAction::GridTagView),
    },
    MenuCommandSpec {
        id: MenuCommandId::ConvertToZip,
        parent: TopMenuId::Tools,
        label: "ZIP ファイルに変換",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::ToolsCombineImages,
        parent: TopMenuId::Tools,
        label: "画像を結合...",
        action: Some(KeyAction::GridCombineSelection),
    },
    MenuCommandSpec {
        id: MenuCommandId::ToolsFlipbook,
        parent: TopMenuId::Tools,
        label: "パラパラ再生...",
        action: Some(KeyAction::GridFlipbook),
    },
    MenuCommandSpec {
        id: MenuCommandId::ToolsCombineReopen,
        parent: TopMenuId::Tools,
        label: "結合をやり直す...",
        action: Some(KeyAction::GridCombineReopen),
    },
    MenuCommandSpec {
        id: MenuCommandId::ToolsRefBoard,
        parent: TopMenuId::Tools,
        label: "付箋ボード",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::ToolsCreateAiCaptions,
        parent: TopMenuId::Tools,
        label: "AI 説明文を作る",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::ToolsShowCaptionProgress,
        parent: TopMenuId::Tools,
        label: "AI 説明文の作成状況",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::ToolsCreateAutoTags,
        parent: TopMenuId::Tools,
        label: "AI でタグを付ける",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::ToolsShowAutoTagProgress,
        parent: TopMenuId::Tools,
        label: "AI のタグ付けの作成状況",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::ToolsCreateTranscripts,
        parent: TopMenuId::Tools,
        label: "文字起こしを作る",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::ToolsShowTranscriptProgress,
        parent: TopMenuId::Tools,
        label: "文字起こしの作成状況",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::VideoRegisterUpscale,
        parent: TopMenuId::Tools,
        label: "この動画をアップスケール登録…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::VideoDeleteUpscale,
        parent: TopMenuId::Tools,
        label: "この動画のアップスケールを削除",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::VideoShowUpscaleTasks,
        parent: TopMenuId::Tools,
        label: "アップスケールタスク表示",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsAlwaysOnTop,
        parent: TopMenuId::Settings,
        label: "常に最前面",
        action: Some(KeyAction::ToggleAlwaysOnTop),
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsThumbnailCache,
        parent: TopMenuId::Settings,
        label: "サムネイルキャッシュ管理",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsArchiveCache,
        parent: TopMenuId::Settings,
        label: "変換済みアーカイブ管理",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsStemCache,
        parent: TopMenuId::Settings,
        label: "分けた音のキャッシュ管理",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsEpubCache,
        parent: TopMenuId::Settings,
        label: "EPUB 変換キャッシュ管理",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsThumbnailQuality,
        parent: TopMenuId::Settings,
        label: "サムネイル画質…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsStats,
        parent: TopMenuId::Settings,
        label: "統計…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsResetRotation,
        parent: TopMenuId::Settings,
        label: "回転情報をリセット…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsRestoreSettings,
        parent: TopMenuId::Settings,
        label: "設定の復元…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsOperationCustomize,
        parent: TopMenuId::Settings,
        label: "操作カスタマイズ…",
        action: Some(KeyAction::GridOpenOperationCustomize),
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsPreferences,
        parent: TopMenuId::Settings,
        label: "環境設定…",
        action: Some(KeyAction::GridOpenPreferences),
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsRefBoard,
        parent: TopMenuId::Settings,
        label: "付箋ボードの設定…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsRemoteConnection,
        parent: TopMenuId::Settings,
        label: "リモート接続…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::SettingsAgentIntegration,
        parent: TopMenuId::Settings,
        label: "AI 連携…",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::HelpOpenManual,
        parent: TopMenuId::Help,
        label: "ヘルプサイトを開く",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::HelpAskManual,
        parent: TopMenuId::Help,
        label: crate::help_ask::MENU_LABEL,
        action: Some(KeyAction::GridHelpAskManual),
    },
    MenuCommandSpec {
        id: MenuCommandId::HelpAskAi,
        parent: TopMenuId::Help,
        label: "AI で調べる",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::HelpOpenLogs,
        parent: TopMenuId::Help,
        label: "ログフォルダを開く",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::HelpShowWhatsNew,
        parent: TopMenuId::Help,
        label: "重要な変更点を表示",
        action: None,
    },
    MenuCommandSpec {
        id: MenuCommandId::HelpAbout,
        parent: TopMenuId::Help,
        label: "バージョン情報",
        action: None,
    },
];

pub fn menu_command_catalog() -> &'static [MenuCommandSpec] {
    MENU_COMMAND_SPECS
}

fn menu_command_is_available_in_build(id: MenuCommandId) -> bool {
    match id {
        MenuCommandId::CollectionsRelinkCurrent => false,
        MenuCommandId::FileMetadataExport | MenuCommandId::FileMetadataImport => {
            crate::metadata_transfer::UI_ENABLED
        }
        _ => true,
    }
}

pub fn menu_commands_for_parent(parent: TopMenuId) -> impl Iterator<Item = MenuCommandSpec> {
    MENU_COMMAND_SPECS
        .iter()
        .copied()
        .filter(move |spec| spec.parent == parent && menu_command_is_available_in_build(spec.id))
}

pub fn menu_command_can_be_hidden(id: MenuCommandId) -> bool {
    !matches!(id, MenuCommandId::SettingsPreferences)
}

pub fn menu_command_spec(id: MenuCommandId) -> Option<MenuCommandSpec> {
    MENU_COMMAND_SPECS
        .iter()
        .copied()
        .find(|spec| spec.id == id)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "MenuLayoutSettingsWire", into = "MenuLayoutSettingsWire")]
pub struct MenuLayoutSettings {
    /// Top menu order by `TopMenuId::stable_name()`. Missing menus are appended in default order.
    #[serde(default)]
    pub top_menu_order: Vec<String>,
    /// Per-top-menu command order by `MenuCommandId::stable_name()`.
    #[serde(default)]
    pub command_order: Vec<MenuCommandOrderSettings>,
    /// Commands hidden by `MenuCommandId::stable_name()`.
    #[serde(default)]
    pub hidden_commands: Vec<String>,
}

/// The version lives on the wire so runtime layouts retain their existing public shape.
/// All settings DB, legacy JSON and operation-share readers cross this one boundary.
#[derive(serde::Serialize, serde::Deserialize)]
struct MenuLayoutSettingsWire {
    #[serde(default)]
    format_version: u32,
    #[serde(default)]
    top_menu_order: Vec<String>,
    #[serde(default)]
    command_order: Vec<MenuCommandOrderSettings>,
    #[serde(default)]
    hidden_commands: Vec<String>,
}

impl From<MenuLayoutSettings> for MenuLayoutSettingsWire {
    fn from(settings: MenuLayoutSettings) -> Self {
        Self {
            format_version: 1,
            top_menu_order: settings.top_menu_order,
            command_order: settings.command_order,
            hidden_commands: settings.hidden_commands,
        }
    }
}

impl From<MenuLayoutSettingsWire> for MenuLayoutSettings {
    fn from(wire: MenuLayoutSettingsWire) -> Self {
        // Respect pre-versioned Tools layouts too. A new partial layout can omit Tools entirely;
        // format_version prevents reapplying this migration after its next save/restart.
        let has_tools = wire.top_menu_order.iter().any(|name| name == "Tools")
            || wire
                .command_order
                .iter()
                .any(|order| order.parent == "Tools");
        let migrate_tools = wire.format_version == 0 && !has_tools;
        let saved_settings = wire.top_menu_order.iter().any(|name| name == "Settings");
        let saved_top_order = !wire.top_menu_order.is_empty();
        let mut settings = Self {
            top_menu_order: wire.top_menu_order,
            command_order: wire.command_order,
            hidden_commands: wire.hidden_commands,
        };
        let obsolete_parent = |name: &str| matches!(name, "Convert" | "Video");
        settings
            .top_menu_order
            .retain(|name| !obsolete_parent(name));
        settings
            .command_order
            .retain(|order| !obsolete_parent(&order.parent));
        if migrate_tools {
            let moved_command = |name: &str| {
                matches!(
                    name,
                    "ConvertToZip"
                        | "VideoRegisterUpscale"
                        | "VideoDeleteUpscale"
                        | "VideoShowUpscaleTasks"
                )
            };
            settings.hidden_commands.retain(|name| !moved_command(name));
            for order in &mut settings.command_order {
                order.commands.retain(|name| !moved_command(name));
            }
            // An empty saved top order means the canonical default, not a Tools-only override.
            if saved_top_order {
                // Complete the old order first, preserving the pre-Collections insertion rule.
                if !settings
                    .top_menu_order
                    .iter()
                    .any(|name| name == "Collections")
                    && let Some(books) = settings
                        .top_menu_order
                        .iter()
                        .position(|name| name == "Books")
                {
                    settings
                        .top_menu_order
                        .insert(books + 1, "Collections".to_string());
                }
                for parent in TopMenuId::ALL
                    .iter()
                    .filter(|parent| **parent != TopMenuId::Tools)
                {
                    if !settings
                        .top_menu_order
                        .iter()
                        .any(|name| name == parent.stable_name())
                    {
                        settings
                            .top_menu_order
                            .push(parent.stable_name().to_string());
                    }
                }
                let position = if saved_settings {
                    settings
                        .top_menu_order
                        .iter()
                        .position(|name| name == "Settings")
                        .unwrap()
                } else {
                    settings.top_menu_order.len()
                };
                settings
                    .top_menu_order
                    .insert(position, "Tools".to_string());
            }
        }
        settings
    }
}

/// Released v4.11.0 wire shape, including hidden legacy menus and reordered leaves.
#[cfg(test)]
pub(crate) const V411_MENU_LAYOUT_FIXTURE: &str = r#"{
    "top_menu_order": ["Help", "Video", "Tags", "Convert", "Settings", "File", "Favorites", "SmartFolders", "Books", "Collections"],
    "command_order": [
        {"parent": "Video", "commands": ["VideoShowUpscaleTasks", "VideoDeleteUpscale", "VideoRegisterUpscale"]},
        {"parent": "Convert", "commands": ["ConvertToZip"]},
        {"parent": "Help", "commands": ["HelpAbout", "HelpOpenManual"]},
        {"parent": "File", "commands": ["FileQuit", "FileReload"]},
        {"parent": "Settings", "commands": ["SettingsPreferences", "SettingsOperationCustomize"]}
    ],
    "hidden_commands": ["ConvertToZip", "VideoRegisterUpscale", "VideoDeleteUpscale", "VideoShowUpscaleTasks", "SettingsAlwaysOnTop", "SettingsThumbnailCache", "SettingsArchiveCache", "SettingsEpubCache", "SettingsThumbnailQuality", "SettingsStats", "SettingsResetRotation", "SettingsRestoreSettings", "SettingsOperationCustomize", "SettingsPreferences", "SettingsRemoteConnection", "HelpOpenLogs", "FileReload"]
}"#;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MenuCommandOrderSettings {
    #[serde(default)]
    pub parent: String,
    #[serde(default)]
    pub commands: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedMenuLayout {
    pub menus: Vec<ResolvedTopMenu>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedTopMenu {
    pub id: TopMenuId,
    pub commands: Vec<MenuCommandId>,
}

pub fn default_menu_layout_settings() -> MenuLayoutSettings {
    MenuLayoutSettings {
        top_menu_order: TopMenuId::ALL
            .iter()
            .map(|id| id.stable_name().to_string())
            .collect(),
        command_order: TopMenuId::ALL
            .iter()
            .map(|parent| MenuCommandOrderSettings {
                parent: parent.stable_name().to_string(),
                commands: menu_commands_for_parent(*parent)
                    .map(|spec| spec.id.stable_name().to_string())
                    .collect(),
            })
            .collect(),
        hidden_commands: Vec::new(),
    }
}

pub fn resolve_menu_layout(settings: &MenuLayoutSettings) -> ResolvedMenuLayout {
    let hidden: std::collections::BTreeSet<MenuCommandId> = settings
        .hidden_commands
        .iter()
        .filter_map(|name| MenuCommandId::parse_stable_name(name))
        .filter(|id| menu_command_can_be_hidden(*id))
        .collect();

    let mut parents = Vec::with_capacity(TopMenuId::ALL.len());
    for name in &settings.top_menu_order {
        if let Some(parent) = TopMenuId::parse_stable_name(name) {
            if !parents.contains(&parent) {
                parents.push(parent);
            }
        }
    }
    // Collections was added after Books. Keep that peer relationship for saved pre-Collections
    // layouts instead of appending the new menu after Help.
    if !parents.contains(&TopMenuId::Collections)
        && let Some(books) = parents.iter().position(|id| *id == TopMenuId::Books)
    {
        parents.insert(books + 1, TopMenuId::Collections);
    }
    for &parent in TopMenuId::ALL {
        if !parents.contains(&parent) {
            parents.push(parent);
        }
    }

    let menus = parents
        .into_iter()
        .filter_map(|parent| {
            let commands = resolve_menu_commands_for_parent(settings, parent, &hidden);
            (!commands.is_empty()).then_some(ResolvedTopMenu {
                id: parent,
                commands,
            })
        })
        .collect();

    ResolvedMenuLayout { menus }
}

fn resolve_menu_commands_for_parent(
    settings: &MenuLayoutSettings,
    parent: TopMenuId,
    hidden: &std::collections::BTreeSet<MenuCommandId>,
) -> Vec<MenuCommandId> {
    let mut out = Vec::new();

    for order in &settings.command_order {
        if TopMenuId::parse_stable_name(&order.parent) != Some(parent) {
            continue;
        }
        for name in &order.commands {
            let Some(id) = MenuCommandId::parse_stable_name(name) else {
                continue;
            };
            if hidden.contains(&id) || out.contains(&id) {
                continue;
            }
            if menu_command_is_available_in_build(id)
                && menu_command_spec(id).is_some_and(|spec| spec.parent == parent)
            {
                out.push(id);
            }
        }
    }

    for spec in menu_commands_for_parent(parent) {
        if !hidden.contains(&spec.id) && !out.contains(&spec.id) {
            out.push(spec.id);
        }
    }

    pin_settings_always_on_top_command(parent, &mut out);

    out
}

/// The checked Settings item precedes the fixed controls, including for saved old menu orders.
pub fn pin_settings_always_on_top_command(parent: TopMenuId, commands: &mut Vec<MenuCommandId>) {
    if parent == TopMenuId::Settings
        && let Some(index) = commands
            .iter()
            .position(|id| *id == MenuCommandId::SettingsAlwaysOnTop)
    {
        commands.remove(index);
        commands.insert(0, MenuCommandId::SettingsAlwaysOnTop);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDisplayRow {
    pub spec: CommandSpec,
    pub shortcut_labels: Vec<String>,
}

const RATING_ITEM_ACTIONS: &[(KeyAction, u8)] = &[
    (KeyAction::RatingItem1, 1),
    (KeyAction::RatingItem2, 2),
    (KeyAction::RatingItem3, 3),
    (KeyAction::RatingItem4, 4),
    (KeyAction::RatingItem5, 5),
    (KeyAction::RatingItemClear, 0),
];

const RATING_CONTAINER_ACTIONS: &[(KeyAction, u8)] = &[
    (KeyAction::RatingContainer1, 1),
    (KeyAction::RatingContainer2, 2),
    (KeyAction::RatingContainer3, 3),
    (KeyAction::RatingContainer4, 4),
    (KeyAction::RatingContainer5, 5),
    (KeyAction::RatingContainerClear, 0),
];

const RATING_BOOK_PREFERRED_ACTIONS: &[(KeyAction, u8)] = &[
    (KeyAction::RatingBookPreferred1, 1),
    (KeyAction::RatingBookPreferred2, 2),
    (KeyAction::RatingBookPreferred3, 3),
    (KeyAction::RatingBookPreferred4, 4),
    (KeyAction::RatingBookPreferred5, 5),
    (KeyAction::RatingBookPreferredClear, 0),
];

/// The target policy requested by a rating shortcut, resolved by its input owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RatingTargetFamily {
    Item,
    Container,
    BookPreferred,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RatingStepDirection {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RatingEdit {
    Assign(u8),
    Step(RatingStepDirection),
}

/// An unrated item uses 3 only as the starting point for one step.
pub fn step_rating(current: u8, direction: RatingStepDirection) -> Option<u8> {
    let base = if current == 0 { 3 } else { current.min(5) };
    match direction {
        RatingStepDirection::Up if base < 5 => Some(base + 1),
        RatingStepDirection::Down if base > 1 => Some(base - 1),
        _ => None,
    }
}

fn rating_step_actions(family: RatingTargetFamily) -> [(KeyAction, RatingStepDirection); 2] {
    match family {
        RatingTargetFamily::Item => [
            (KeyAction::RatingItemStepUp, RatingStepDirection::Up),
            (KeyAction::RatingItemStepDown, RatingStepDirection::Down),
        ],
        RatingTargetFamily::Container => [
            (KeyAction::RatingContainerStepUp, RatingStepDirection::Up),
            (
                KeyAction::RatingContainerStepDown,
                RatingStepDirection::Down,
            ),
        ],
        RatingTargetFamily::BookPreferred => [
            (
                KeyAction::RatingBookPreferredStepUp,
                RatingStepDirection::Up,
            ),
            (
                KeyAction::RatingBookPreferredStepDown,
                RatingStepDirection::Down,
            ),
        ],
    }
}

const FAVORITE_LOCATION_ACTIONS: [KeyAction; 20] = [
    KeyAction::GridOpenFavorite1,
    KeyAction::GridOpenFavorite2,
    KeyAction::GridOpenFavorite3,
    KeyAction::GridOpenFavorite4,
    KeyAction::GridOpenFavorite5,
    KeyAction::GridOpenFavorite6,
    KeyAction::GridOpenFavorite7,
    KeyAction::GridOpenFavorite8,
    KeyAction::GridOpenFavorite9,
    KeyAction::GridOpenFavorite10,
    KeyAction::GridOpenFavorite11,
    KeyAction::GridOpenFavorite12,
    KeyAction::GridOpenFavorite13,
    KeyAction::GridOpenFavorite14,
    KeyAction::GridOpenFavorite15,
    KeyAction::GridOpenFavorite16,
    KeyAction::GridOpenFavorite17,
    KeyAction::GridOpenFavorite18,
    KeyAction::GridOpenFavorite19,
    KeyAction::GridOpenFavorite20,
];

const BOOK_LOCATION_ACTIONS: [KeyAction; 20] = [
    KeyAction::GridOpenBook1,
    KeyAction::GridOpenBook2,
    KeyAction::GridOpenBook3,
    KeyAction::GridOpenBook4,
    KeyAction::GridOpenBook5,
    KeyAction::GridOpenBook6,
    KeyAction::GridOpenBook7,
    KeyAction::GridOpenBook8,
    KeyAction::GridOpenBook9,
    KeyAction::GridOpenBook10,
    KeyAction::GridOpenBook11,
    KeyAction::GridOpenBook12,
    KeyAction::GridOpenBook13,
    KeyAction::GridOpenBook14,
    KeyAction::GridOpenBook15,
    KeyAction::GridOpenBook16,
    KeyAction::GridOpenBook17,
    KeyAction::GridOpenBook18,
    KeyAction::GridOpenBook19,
    KeyAction::GridOpenBook20,
];

const COLLECTION_LOCATION_ACTIONS: [KeyAction; 20] = [
    KeyAction::GridOpenCollection1,
    KeyAction::GridOpenCollection2,
    KeyAction::GridOpenCollection3,
    KeyAction::GridOpenCollection4,
    KeyAction::GridOpenCollection5,
    KeyAction::GridOpenCollection6,
    KeyAction::GridOpenCollection7,
    KeyAction::GridOpenCollection8,
    KeyAction::GridOpenCollection9,
    KeyAction::GridOpenCollection10,
    KeyAction::GridOpenCollection11,
    KeyAction::GridOpenCollection12,
    KeyAction::GridOpenCollection13,
    KeyAction::GridOpenCollection14,
    KeyAction::GridOpenCollection15,
    KeyAction::GridOpenCollection16,
    KeyAction::GridOpenCollection17,
    KeyAction::GridOpenCollection18,
    KeyAction::GridOpenCollection19,
    KeyAction::GridOpenCollection20,
];

pub const SAVED_GROUP_ACTIONS: &[KeyAction] = &[
    KeyAction::GridBookPrev,
    KeyAction::GridBookNext,
    KeyAction::GridOpenActiveBook,
    KeyAction::GridManageFavorites,
    KeyAction::GridManageBooks,
    KeyAction::GridCollectionPrev,
    KeyAction::GridCollectionNext,
    KeyAction::GridOpenCollectionTarget,
    KeyAction::GridManageCollections,
    KeyAction::GridOpenBook1,
    KeyAction::GridOpenBook2,
    KeyAction::GridOpenBook3,
    KeyAction::GridOpenBook4,
    KeyAction::GridOpenBook5,
    KeyAction::GridOpenBook6,
    KeyAction::GridOpenBook7,
    KeyAction::GridOpenBook8,
    KeyAction::GridOpenBook9,
    KeyAction::GridOpenBook10,
    KeyAction::GridOpenBook11,
    KeyAction::GridOpenBook12,
    KeyAction::GridOpenBook13,
    KeyAction::GridOpenBook14,
    KeyAction::GridOpenBook15,
    KeyAction::GridOpenBook16,
    KeyAction::GridOpenBook17,
    KeyAction::GridOpenBook18,
    KeyAction::GridOpenBook19,
    KeyAction::GridOpenBook20,
    KeyAction::GridOpenCollection1,
    KeyAction::GridOpenCollection2,
    KeyAction::GridOpenCollection3,
    KeyAction::GridOpenCollection4,
    KeyAction::GridOpenCollection5,
    KeyAction::GridOpenCollection6,
    KeyAction::GridOpenCollection7,
    KeyAction::GridOpenCollection8,
    KeyAction::GridOpenCollection9,
    KeyAction::GridOpenCollection10,
    KeyAction::GridOpenCollection11,
    KeyAction::GridOpenCollection12,
    KeyAction::GridOpenCollection13,
    KeyAction::GridOpenCollection14,
    KeyAction::GridOpenCollection15,
    KeyAction::GridOpenCollection16,
    KeyAction::GridOpenCollection17,
    KeyAction::GridOpenCollection18,
    KeyAction::GridOpenCollection19,
    KeyAction::GridOpenCollection20,
];

const DRIVE_LOCATION_ACTIONS: [KeyAction; 24] = [
    KeyAction::GridOpenDriveC,
    KeyAction::GridOpenDriveD,
    KeyAction::GridOpenDriveE,
    KeyAction::GridOpenDriveF,
    KeyAction::GridOpenDriveG,
    KeyAction::GridOpenDriveH,
    KeyAction::GridOpenDriveI,
    KeyAction::GridOpenDriveJ,
    KeyAction::GridOpenDriveK,
    KeyAction::GridOpenDriveL,
    KeyAction::GridOpenDriveM,
    KeyAction::GridOpenDriveN,
    KeyAction::GridOpenDriveO,
    KeyAction::GridOpenDriveP,
    KeyAction::GridOpenDriveQ,
    KeyAction::GridOpenDriveR,
    KeyAction::GridOpenDriveS,
    KeyAction::GridOpenDriveT,
    KeyAction::GridOpenDriveU,
    KeyAction::GridOpenDriveV,
    KeyAction::GridOpenDriveW,
    KeyAction::GridOpenDriveX,
    KeyAction::GridOpenDriveY,
    KeyAction::GridOpenDriveZ,
];

const SWITCH_DRIVE_LOCATION_ACTIONS: [KeyAction; 24] = [
    KeyAction::GridSwitchDriveC,
    KeyAction::GridSwitchDriveD,
    KeyAction::GridSwitchDriveE,
    KeyAction::GridSwitchDriveF,
    KeyAction::GridSwitchDriveG,
    KeyAction::GridSwitchDriveH,
    KeyAction::GridSwitchDriveI,
    KeyAction::GridSwitchDriveJ,
    KeyAction::GridSwitchDriveK,
    KeyAction::GridSwitchDriveL,
    KeyAction::GridSwitchDriveM,
    KeyAction::GridSwitchDriveN,
    KeyAction::GridSwitchDriveO,
    KeyAction::GridSwitchDriveP,
    KeyAction::GridSwitchDriveQ,
    KeyAction::GridSwitchDriveR,
    KeyAction::GridSwitchDriveS,
    KeyAction::GridSwitchDriveT,
    KeyAction::GridSwitchDriveU,
    KeyAction::GridSwitchDriveV,
    KeyAction::GridSwitchDriveW,
    KeyAction::GridSwitchDriveX,
    KeyAction::GridSwitchDriveY,
    KeyAction::GridSwitchDriveZ,
];

const PINNED_TAG_ACTIONS_ARRAY: [KeyAction; 20] = [
    KeyAction::GridTogglePinnedTag1,
    KeyAction::GridTogglePinnedTag2,
    KeyAction::GridTogglePinnedTag3,
    KeyAction::GridTogglePinnedTag4,
    KeyAction::GridTogglePinnedTag5,
    KeyAction::GridTogglePinnedTag6,
    KeyAction::GridTogglePinnedTag7,
    KeyAction::GridTogglePinnedTag8,
    KeyAction::GridTogglePinnedTag9,
    KeyAction::GridTogglePinnedTag10,
    KeyAction::GridTogglePinnedTag11,
    KeyAction::GridTogglePinnedTag12,
    KeyAction::GridTogglePinnedTag13,
    KeyAction::GridTogglePinnedTag14,
    KeyAction::GridTogglePinnedTag15,
    KeyAction::GridTogglePinnedTag16,
    KeyAction::GridTogglePinnedTag17,
    KeyAction::GridTogglePinnedTag18,
    KeyAction::GridTogglePinnedTag19,
    KeyAction::GridTogglePinnedTag20,
];

pub const PINNED_TAG_ACTIONS: &[KeyAction] = &PINNED_TAG_ACTIONS_ARRAY;

const EXTERNAL_TOOL_ACTIONS_ARRAY: [KeyAction; 10] = [
    KeyAction::ExternalTool1,
    KeyAction::ExternalTool2,
    KeyAction::ExternalTool3,
    KeyAction::ExternalTool4,
    KeyAction::ExternalTool5,
    KeyAction::ExternalTool6,
    KeyAction::ExternalTool7,
    KeyAction::ExternalTool8,
    KeyAction::ExternalTool9,
    KeyAction::ExternalTool10,
];

pub const EXTERNAL_TOOL_ACTIONS: &[KeyAction] = &EXTERNAL_TOOL_ACTIONS_ARRAY;

pub const LOCATION_NAVIGATION_ACTIONS: &[KeyAction] = &[
    KeyAction::GridFavoritePrev,
    KeyAction::GridFavoriteNext,
    KeyAction::GridOpenFavorite1,
    KeyAction::GridOpenFavorite2,
    KeyAction::GridOpenFavorite3,
    KeyAction::GridOpenFavorite4,
    KeyAction::GridOpenFavorite5,
    KeyAction::GridOpenFavorite6,
    KeyAction::GridOpenFavorite7,
    KeyAction::GridOpenFavorite8,
    KeyAction::GridOpenFavorite9,
    KeyAction::GridOpenFavorite10,
    KeyAction::GridOpenFavorite11,
    KeyAction::GridOpenFavorite12,
    KeyAction::GridOpenFavorite13,
    KeyAction::GridOpenFavorite14,
    KeyAction::GridOpenFavorite15,
    KeyAction::GridOpenFavorite16,
    KeyAction::GridOpenFavorite17,
    KeyAction::GridOpenFavorite18,
    KeyAction::GridOpenFavorite19,
    KeyAction::GridOpenFavorite20,
    KeyAction::GridOpenDriveC,
    KeyAction::GridOpenDriveD,
    KeyAction::GridOpenDriveE,
    KeyAction::GridOpenDriveF,
    KeyAction::GridOpenDriveG,
    KeyAction::GridOpenDriveH,
    KeyAction::GridOpenDriveI,
    KeyAction::GridOpenDriveJ,
    KeyAction::GridOpenDriveK,
    KeyAction::GridOpenDriveL,
    KeyAction::GridOpenDriveM,
    KeyAction::GridOpenDriveN,
    KeyAction::GridOpenDriveO,
    KeyAction::GridOpenDriveP,
    KeyAction::GridOpenDriveQ,
    KeyAction::GridOpenDriveR,
    KeyAction::GridOpenDriveS,
    KeyAction::GridOpenDriveT,
    KeyAction::GridOpenDriveU,
    KeyAction::GridOpenDriveV,
    KeyAction::GridOpenDriveW,
    KeyAction::GridOpenDriveX,
    KeyAction::GridOpenDriveY,
    KeyAction::GridOpenDriveZ,
    KeyAction::GridOpenCurrentDriveRoot,
    KeyAction::GridSwitchDriveC,
    KeyAction::GridSwitchDriveD,
    KeyAction::GridSwitchDriveE,
    KeyAction::GridSwitchDriveF,
    KeyAction::GridSwitchDriveG,
    KeyAction::GridSwitchDriveH,
    KeyAction::GridSwitchDriveI,
    KeyAction::GridSwitchDriveJ,
    KeyAction::GridSwitchDriveK,
    KeyAction::GridSwitchDriveL,
    KeyAction::GridSwitchDriveM,
    KeyAction::GridSwitchDriveN,
    KeyAction::GridSwitchDriveO,
    KeyAction::GridSwitchDriveP,
    KeyAction::GridSwitchDriveQ,
    KeyAction::GridSwitchDriveR,
    KeyAction::GridSwitchDriveS,
    KeyAction::GridSwitchDriveT,
    KeyAction::GridSwitchDriveU,
    KeyAction::GridSwitchDriveV,
    KeyAction::GridSwitchDriveW,
    KeyAction::GridSwitchDriveX,
    KeyAction::GridSwitchDriveY,
    KeyAction::GridSwitchDriveZ,
    KeyAction::GridOpenLocationDriveList,
    KeyAction::GridOpenLocationReadingHistory,
    KeyAction::GridOpenLocationRating1,
    KeyAction::GridOpenLocationRating2,
    KeyAction::GridOpenLocationRating3,
    KeyAction::GridOpenLocationRating4,
    KeyAction::GridOpenLocationRating5,
    KeyAction::GridOpenLocationBooksRoot,
    KeyAction::GridOpenLocationDesktop,
    KeyAction::GridOpenLocationPictures,
    KeyAction::GridOpenLocationDownloads,
];

fn rating_actions(family: RatingTargetFamily) -> &'static [(KeyAction, u8)] {
    match family {
        RatingTargetFamily::Item => RATING_ITEM_ACTIONS,
        RatingTargetFamily::Container => RATING_CONTAINER_ACTIONS,
        RatingTargetFamily::BookPreferred => RATING_BOOK_PREFERRED_ACTIONS,
    }
}

fn display_rating_family(container: bool) -> RatingTargetFamily {
    if container {
        RatingTargetFamily::Container
    } else {
        RatingTargetFamily::Item
    }
}

impl KeyAction {
    /// 操作一覧と割り当て候補で共用する分類。
    pub fn assignment_category(self) -> &'static str {
        use KeyAction::*;
        match self {
            GridMinimizeWindow => {
                crate::ring_shortcut::RingActionId::MinimizeWindow.assignment_category()
            }
            FsMinimizeWindow => {
                crate::ring_shortcut::RingActionId::MinimizeWindow.assignment_category()
            }
            GridCloseMainWindow => {
                crate::ring_shortcut::RingActionId::CloseMainWindow.assignment_category()
            }
            GridQuitApplication => {
                crate::ring_shortcut::RingActionId::QuitApplication.assignment_category()
            }
            FsQuitApplication => {
                crate::ring_shortcut::RingActionId::QuitApplication.assignment_category()
            }
            GridToggleSnapshotLock => {
                crate::ring_shortcut::RingActionId::GridToggleSnapshotLock.assignment_category()
            }
            GridScrollTop => {
                crate::ring_shortcut::RingActionId::GridScrollTop.assignment_category()
            }
            GridScrollBottom => {
                crate::ring_shortcut::RingActionId::GridScrollBottom.assignment_category()
            }
            GridOpenFavoritePicker => {
                crate::ring_shortcut::RingActionId::CycleFavorite.assignment_category()
            }
            FsOpenFavoritePicker => {
                crate::ring_shortcut::RingActionId::CycleFavorite.assignment_category()
            }
            FsZoomModeToggle => {
                crate::ring_shortcut::RingActionId::ImageZoomMode.assignment_category()
            }
            GlobalLocalSearch
            | GlobalFavSearch
            | GlobalMetadataSearch
            | GlobalEverythingSearch
            | GlobalOpenFolder
            | GridFavoritePrev
            | GridFavoriteNext
            | GridManageFavorites
            | GridOpenFavorite1
            | GridOpenFavorite2
            | GridOpenFavorite3
            | GridOpenFavorite4
            | GridOpenFavorite5
            | GridOpenFavorite6
            | GridOpenFavorite7
            | GridOpenFavorite8
            | GridOpenFavorite9
            | GridOpenFavorite10
            | GridOpenFavorite11
            | GridOpenFavorite12
            | GridOpenFavorite13
            | GridOpenFavorite14
            | GridOpenFavorite15
            | GridOpenFavorite16
            | GridOpenFavorite17
            | GridOpenFavorite18
            | GridOpenFavorite19
            | GridOpenFavorite20
            | GridOpenDriveC
            | GridOpenDriveD
            | GridOpenDriveE
            | GridOpenDriveF
            | GridOpenDriveG
            | GridOpenDriveH
            | GridOpenDriveI
            | GridOpenDriveJ
            | GridOpenDriveK
            | GridOpenDriveL
            | GridOpenDriveM
            | GridOpenDriveN
            | GridOpenDriveO
            | GridOpenDriveP
            | GridOpenDriveQ
            | GridOpenDriveR
            | GridOpenDriveS
            | GridOpenDriveT
            | GridOpenDriveU
            | GridOpenDriveV
            | GridOpenDriveW
            | GridOpenDriveX
            | GridOpenDriveY
            | GridOpenDriveZ
            | GridOpenCurrentDriveRoot
            | GridSwitchDriveC
            | GridSwitchDriveD
            | GridSwitchDriveE
            | GridSwitchDriveF
            | GridSwitchDriveG
            | GridSwitchDriveH
            | GridSwitchDriveI
            | GridSwitchDriveJ
            | GridSwitchDriveK
            | GridSwitchDriveL
            | GridSwitchDriveM
            | GridSwitchDriveN
            | GridSwitchDriveO
            | GridSwitchDriveP
            | GridSwitchDriveQ
            | GridSwitchDriveR
            | GridSwitchDriveS
            | GridSwitchDriveT
            | GridSwitchDriveU
            | GridSwitchDriveV
            | GridSwitchDriveW
            | GridSwitchDriveX
            | GridSwitchDriveY
            | GridSwitchDriveZ
            | GridOpenLocationDriveList
            | GridOpenLocationReadingHistory
            | GridOpenLocationRating1
            | GridOpenLocationRating2
            | GridOpenLocationRating3
            | GridOpenLocationRating4
            | GridOpenLocationRating5
            | GridOpenLocationBooksRoot
            | GridOpenLocationDesktop
            | GridOpenLocationPictures
            | GridOpenLocationDownloads
            | GridClearRecentFolders
            | GridClearSearchInputHistory
            | GridClearReadingHistory
            | GridClearQuickFolderSlots
            | GridSearchNameEverything
            | GridSearchNameMetadata
            | GridSearchNameLocal
            | GridJumpToFolder
            | GridJumpToBookFolder
            | GridParentFolder
            | GridPhysicalParentFolder
            | GridHistoryBack
            | GridHistoryForward
            | GridTreeFolderPrev
            | GridTreeFolderNext
            | GridSiblingFolderPrev
            | GridSiblingFolderNext
            | GridToggleFolderTreePane
            | GridEnterFolderManualOrder
            | FsPostFilterMegaDrive
            | FsPostFilterComboMegaDriveCrt
            | FsAdjustCopyGlobalDefaultToFavorite => "場所",
            ToggleDetachedViewerMode
            | ToggleAlwaysOnTop
            | HelpShowContextShortcuts
            | GridHelpAskManual
            | GridToggleMaximize
            | GridOpenPreferences
            | GridOpenOperationCustomize
            | FsClose
            | FsToggleWindowMode
            | VideoCloseFullscreen => "ウィンドウ",
            ViewCvdSimToggle
            | ViewCvdSimCycle
            | ViewCvdSimProtan
            | ViewCvdSimDeutan
            | ViewCvdSimTritan
            | ViewCvdSimAchromat
            | ExternalToolPicker
            | ExternalTool1
            | ExternalTool2
            | ExternalTool3
            | ExternalTool4
            | ExternalTool5
            | ExternalTool6
            | ExternalTool7
            | ExternalTool8
            | ExternalTool9
            | ExternalTool10
            | ExternalToolForContainer
            | GridSelectAll
            | GridDeselect
            | GridUseNamePart
            | GridRefBoardPlaceImage
            | GridToggleCheck
            | GridReload
            | GridOpenSelected
            | GridOpenSelectedAsList
            | GridToggleStackMode
            | GridConvertEpubToPdf
            | GridRotateCw
            | GridRotateCcw
            | GridPin
            | GridComparePin
            | GridCombineSelection
            | GridFlipbook
            | GridCombineReopen
            | GridColumnCount1
            | GridColumnCount2
            | GridColumnCount3
            | GridColumnCount4
            | GridColumnCount5
            | GridColumnCount6
            | GridColumnCount7
            | GridColumnCount8
            | GridColumnCount9
            | GridColumnCount10
            | GridColumnCount11
            | GridColumnCount12
            | GridColumnCount13
            | GridColumnCount14
            | GridColumnCount15
            | GridColumnCount16
            | GridColumnCount17
            | GridColumnCount18
            | GridColumnCount19
            | GridColumnCount20
            | GridToggleDetailsView
            | GridApplyErase1
            | GridApplyErase2
            | GridApplyConceal1
            | GridApplyConceal2
            | FsToggleMetadata
            | FsBackToList
            | FsDisplayMirrorToggle
            | FsSlideshow
            | FsSpaceCheck
            | FsCapture
            | FsRefBoardPlaceImage
            | FsCompareToggle
            | FsCompareCycle
            | FsCompareWipe
            | FsCompareDiff
            | FsRotateCw
            | FsRotateCcw
            | FsImageAnalysis
            | FsZoomMode
            | FsScrubZoomHold
            | FsPanorama
            | FsPanoramaProjection
            | FsResetView
            | FsDepthParallax
            | FsFisheyeIn
            | FsFisheyeOut
            | FsPlaneTiltReset
            | FsNavigatorToggle
            | FsNavigatorHold
            | FsPixelGrid
            | FsLoupeLockToggle
            | FsLoupeHold
            | FsEraseMode
            | FsConcealMode
            | FsTextMode
            | FsSnsSplitMode
            | FsBgCycle
            | FsPin
            | FsViewLandscapeSplit
            | FsFitModeCycle
            | FsZoomIn
            | FsZoomOut
            | FsAiModelReset
            | FsMangaScopeCycle
            | FsMangaScaleCycle
            | FsAiModelAuto
            | FsAiModelRealEsrganX4Plus
            | FsAiModelRealEsrganAnime6B
            | FsAiModelRealCugan4x
            | FsAiModelNmkdSiax4x
            | FsAiModelRealEsrGeneralV3
            | FsDenoiseCycle
            | FsPostFilterReset
            | FsPostFilterNearest
            | FsPostFilterUpscaleSharp
            | FsPostFilterUpscaleAnime
            | FsPostFilterUpscalePixelArt
            | FsPostFilterCrtSimple
            | FsPostFilterCrtFull
            | FsPostFilterCrtArcade
            | FsPostFilterDither1bit
            | FsPostFilterGameBoy
            | FsPostFilterPc98
            | FsPostFilterGameGear
            | FsPostFilterFamicom
            | FsPostFilterMsx2Plus
            | FsPostFilterSfc
            | FsPostFilterComboFamicomCrt
            | FsPostFilterComboPc98Crt
            | FsPostFilterComboMsx2PlusCrt
            | FsPostFilterComboSfcCrt
            | FsPostFilterSepia
            | FsPostFilterMonoNeutral
            | FsPostFilterMonoCool
            | FsPostFilterMonoWarm
            | FsPostFilterWarmTone
            | FsPostFilterCoolTone
            | FsPostFilterTealOrange
            | FsPostFilterKodakPortra
            | FsPostFilterFujiVelvia
            | FsPostFilterBleachBypass
            | FsPostFilterCrossProcess
            | FsPostFilterVintage
            | FsPostFilterFilmGrain
            | FsPostFilterVignette
            | FsPostFilterLightLeak
            | FsPostFilterSoftFocus
            | FsPostFilterHalftone
            | FsPostFilterOilPaint
            | FsPostFilterSketch
            | FsPostFilterPseudoColor4
            | FsPostFilterPseudoColorSkin
            | FsPostFilterSharpen
            | FsApplyErase1
            | FsApplyErase2
            | FsApplyConceal1
            | FsApplyConceal2 => "表示",
            ToggleOtherMediaPlayback
            | ClearVideoMediaMemory
            | GridOpenExternalPlayer
            | VideoExternalPlayer
            | VideoPlayPause
            | VideoSeekBackSmall
            | VideoSeekForwardSmall
            | VideoSeekBackMedium
            | VideoSeekForwardMedium
            | VideoSeekBackLarge
            | VideoSeekForwardLarge
            | VideoFrameStepBack
            | VideoFrameStepForward
            | VideoFrameJumpBackSmall
            | VideoFrameJumpForwardSmall
            | VideoFrameJumpBackMedium
            | VideoFrameJumpForwardMedium
            | VideoFrameJumpBackLarge
            | VideoFrameJumpForwardLarge
            | VideoVolumeUp
            | VideoVolumeDown
            | VideoMute
            | VideoAudioEffectsToggle
            | VideoNormalizeToggle
            | VideoPartVolumeToggle
            | VideoLoop
            | VideoAbRepeat
            | VideoAbRepeatSetEnd
            | VideoAbRepeatClear
            | VideoSpeedUp
            | VideoSpeedDown
            | VideoSpeedFineUp
            | VideoSpeedFineDown
            | VideoSpeedReset
            | VideoSpeedCycle
            | VideoRotateCw
            | VideoRotateCcw
            | VideoMarkerPrev
            | VideoMarkerNext
            | VideoPin
            | VideoPerfOverlay
            | VideoTileMode
            | VideoSeekStripCycle
            | VideoSeekStripToggle
            | VideoSeekStripNone
            | VideoSeekStripThumbnails
            | VideoTimelineRangeNarrower
            | VideoTimelineRangeWider
            | VideoSeekStripWaveform
            | VideoScaleFilterNext
            | VideoAnime4kRemeasure
            | VideoCapture
            | VideoCompareToggle
            | VideoCompareCycle
            | VideoCompareWipe
            | VideoCompareDiff
            | VideoToggleAudioMode
            | VideoNextAudioTrack => "再生",
            ClearBookResumePositions
            | GridBookPrev
            | GridBookNext
            | GridOpenActiveBook
            | GridManageBooks
            | GridCollectionPrev
            | GridCollectionNext
            | GridOpenCollectionTarget
            | GridManageCollections
            | GridOpenBook1
            | GridOpenBook2
            | GridOpenBook3
            | GridOpenBook4
            | GridOpenBook5
            | GridOpenBook6
            | GridOpenBook7
            | GridOpenBook8
            | GridOpenBook9
            | GridOpenBook10
            | GridOpenBook11
            | GridOpenBook12
            | GridOpenBook13
            | GridOpenBook14
            | GridOpenBook15
            | GridOpenBook16
            | GridOpenBook17
            | GridOpenBook18
            | GridOpenBook19
            | GridOpenBook20
            | GridOpenCollection1
            | GridOpenCollection2
            | GridOpenCollection3
            | GridOpenCollection4
            | GridOpenCollection5
            | GridOpenCollection6
            | GridOpenCollection7
            | GridOpenCollection8
            | GridOpenCollection9
            | GridOpenCollection10
            | GridOpenCollection11
            | GridOpenCollection12
            | GridOpenCollection13
            | GridOpenCollection14
            | GridOpenCollection15
            | GridOpenCollection16
            | GridOpenCollection17
            | GridOpenCollection18
            | GridOpenCollection19
            | GridOpenCollection20
            | GridAddToActiveBook
            | GridAddToCollectionTarget
            | RatingBookPreferred1
            | RatingBookPreferred2
            | RatingBookPreferred3
            | RatingBookPreferred4
            | RatingBookPreferred5
            | RatingBookPreferredClear
            | RatingBookPreferredStepUp
            | RatingBookPreferredStepDown
            | FsAddToActiveBook
            | FsAddToCollectionTarget
            | FsBookBookmark
            | VideoBookmark
            | VideoAddToActiveBook
            | VideoAddToCollectionTarget => "本とコレクション",
            GridCopyEditBundle
            | GridPasteEditBundle
            | FsCopyEditBundle
            | FsPasteEditBundle
            | UndoLastAction
            | EraseConfirm
            | EraseConfirmPolygon
            | EraseRedo
            | EraseUndo
            | EraseDeleteShape
            | EraseToolSelect
            | EraseToolBrush
            | EraseToolBucket
            | EraseToolLasso
            | EraseToolPolygon
            | EraseToolVLine
            | EraseToolHLine
            | EraseToolLine
            | EraseToolRect
            | EraseToolEllipse
            | ErasePaintMode
            | EraseEraseMode
            | EraseSpacePan
            | EraseScrubZoomHold
            | ErasePreviewHold
            | ConcealExit
            | ConcealConfirmPolygon
            | ConcealRedo
            | ConcealUndo
            | ConcealDeleteShape
            | ConcealPixelGrid
            | ConcealTypeCycle
            | ConcealPreset1
            | ConcealPreset2
            | ConcealPreset3
            | ConcealPreset4
            | ConcealPaintMode
            | ConcealEraseMode
            | ConcealToolSelect
            | ConcealToolBrush
            | ConcealToolBucket
            | ConcealToolLasso
            | ConcealToolPolygon
            | ConcealToolLine
            | ConcealToolVLine
            | ConcealToolHLine
            | ConcealToolRect
            | ConcealToolEllipse
            | ConcealSpacePan
            | ConcealScrubZoomHold
            | ConcealPreviewHold
            | CropForceCreateHold
            | CropSpacePan
            | CropScrubZoomHold
            | CropExecute
            | SnsSplitExecute
            | TextConfirm
            | TextRedo
            | TextUndo
            | TextSpacePan
            | TextScrubZoomHold
            | LaShowSource
            | LaShowMask
            | LaPaintAdd
            | LaPaintErase
            | LaToolBrush
            | LaToolBucket
            | LaToolEdgeBrush
            | LaToolGapFill
            | LaToolLasso
            | LaToolPolygon
            | LaToolSelect
            | LaToolLine
            | LaToolVLine
            | LaToolHLine
            | LaToolRect
            | LaToolEllipse
            | LaConfirmPolygon
            | LaDeleteShape
            | LaSpacePan
            | LaScrubZoomHold => "編集",
            ScriptSlot1 | ScriptSlot2 | ScriptSlot3 | ScriptSlot4 | ScriptSlot5 | ScriptSlot6
            | ScriptSlot7 | ScriptSlot8 | ScriptSlot9 | ScriptSlot10 | ScriptSlot11
            | ScriptSlot12 | ScriptSlot13 | ScriptSlot14 | ScriptSlot15 | ScriptSlot16
            | ScriptSlot17 | ScriptSlot18 | ScriptSlot19 | ScriptSlot20 | GridScriptSlot1
            | GridScriptSlot2 | GridScriptSlot3 | GridScriptSlot4 | GridScriptSlot5
            | GridScriptSlot6 | GridScriptSlot7 | GridScriptSlot8 | GridScriptSlot9
            | GridScriptSlot10 | GridScriptSlot11 | GridScriptSlot12 | GridScriptSlot13
            | GridScriptSlot14 | GridScriptSlot15 | GridScriptSlot16 | GridScriptSlot17
            | GridScriptSlot18 | GridScriptSlot19 | GridScriptSlot20 | FsImageScriptSlot1
            | FsImageScriptSlot2 | FsImageScriptSlot3 | FsImageScriptSlot4 | FsImageScriptSlot5
            | FsImageScriptSlot6 | FsImageScriptSlot7 | FsImageScriptSlot8 | FsImageScriptSlot9
            | FsImageScriptSlot10 | FsImageScriptSlot11 | FsImageScriptSlot12
            | FsImageScriptSlot13 | FsImageScriptSlot14 | FsImageScriptSlot15
            | FsImageScriptSlot16 | FsImageScriptSlot17 | FsImageScriptSlot18
            | FsImageScriptSlot19 | FsImageScriptSlot20 | FsVideoScriptSlot1
            | FsVideoScriptSlot2 | FsVideoScriptSlot3 | FsVideoScriptSlot4 | FsVideoScriptSlot5
            | FsVideoScriptSlot6 | FsVideoScriptSlot7 | FsVideoScriptSlot8 | FsVideoScriptSlot9
            | FsVideoScriptSlot10 | FsVideoScriptSlot11 | FsVideoScriptSlot12
            | FsVideoScriptSlot13 | FsVideoScriptSlot14 | FsVideoScriptSlot15
            | FsVideoScriptSlot16 | FsVideoScriptSlot17 | FsVideoScriptSlot18
            | FsVideoScriptSlot19 | FsVideoScriptSlot20 => "スクリプト",
            GridTogglePinnedTag1
            | GridTogglePinnedTag2
            | GridTogglePinnedTag3
            | GridTogglePinnedTag4
            | GridTogglePinnedTag5
            | GridTogglePinnedTag6
            | GridTogglePinnedTag7
            | GridTogglePinnedTag8
            | GridTogglePinnedTag9
            | GridTogglePinnedTag10
            | GridTogglePinnedTag11
            | GridTogglePinnedTag12
            | GridTogglePinnedTag13
            | GridTogglePinnedTag14
            | GridTogglePinnedTag15
            | GridTogglePinnedTag16
            | GridTogglePinnedTag17
            | GridTogglePinnedTag18
            | GridTogglePinnedTag19
            | GridTogglePinnedTag20
            | GridTagApply
            | GridTagView
            | RatingItem1
            | RatingItem2
            | RatingItem3
            | RatingItem4
            | RatingItem5
            | RatingItemClear
            | RatingItemStepUp
            | RatingItemStepDown
            | RatingContainer1
            | RatingContainer2
            | RatingContainer3
            | RatingContainer4
            | RatingContainer5
            | RatingContainerClear
            | RatingContainerStepUp
            | RatingContainerStepDown
            | VideoSeekStart
            | VideoAbRepeatSetStart => "タグと評価",
            GridOpenFolderInExplorer
            | FsOpenFolderInExplorer
            | GridCutFiles
            | GridCopyFiles
            | GridCopyPath
            | GridCopyFileName
            | GridCopyImage
            | GridCopyEditedImage
            | GridOrganizeFiles
            | GridDelete
            | GridRename
            | GridExportSelection
            | GridDeleteEraseMask
            | GridDeleteConcealMask
            | FsExport
            | FsCopyEditedImage
            | FsCopyFiles
            | FsCopyPath
            | FsCopyFileName
            | FsCopyImage
            | FsCopyExif
            | FsDeleteEraseMask
            | FsDeleteConcealMask
            | VideoNextFile
            | VideoPrevFile => "ファイル",
            GridOpenSelectedAsPage
            | GridMoveFirst
            | GridMoveLast
            | GridPagePrev
            | GridPageNext
            | FsPageOverviewToggle
            | FsPageOverviewConfirm
            | FsPageOverviewPagePrev
            | FsPageOverviewPageNext
            | FsPageOverviewFirst
            | FsPageOverviewLast
            | FsPageOverviewColumnsLess
            | FsPageOverviewColumnsMore
            | FsJumpFirst
            | FsJumpLast
            | FsCtrlNavPrev
            | FsCtrlNavNext
            | FsListOrderPrev
            | FsListOrderNext
            | FsSiblingPrev
            | FsSiblingNext
            | FsSiblingPrevLast
            | FsListOrderPrevLast
            | FsPagePrev
            | FsPageNext
            | FsFixedJumpPrev
            | FsFixedJumpNext
            | FsFixedJumpPrevNoRtl
            | FsFixedJumpNextNoRtl
            | FsPageJumpBackSmall
            | FsPageJumpForwardSmall
            | FsPageJumpBackMedium
            | FsPageJumpForwardMedium
            | FsPageJumpBackLarge
            | FsPageJumpForwardLarge
            | FsStackJumpPrev
            | FsStackJumpNext
            | FsContinuousScrollForward
            | FsContinuousScrollBack
            | FsTogglePageAfterCoverAlone
            | FsToggleLastPageAlone
            | FsSeekStripToggle
            | FsPageTurnAnimationToggle
            | FsOriginalPreviewHold
            | FsPageNScrollNext
            | FsPageNScrollPrev
            | FsPageScrollUp
            | FsPageScrollDown
            | FsPageScrollLeft
            | FsPageScrollRight
            | FsPageScrollOrTurnNext
            | FsPageScrollOrTurnPrev
            | FsAiModelNext
            | FsAiModelPrev
            | FsPostFilterNext
            | FsPostFilterPrev => "移動",
            GridAdjustSlot1
            | GridAdjustSlot2
            | GridAdjustSlot3
            | GridAdjustSlot4
            | GridAdjustSlot5
            | GridAdjustSlot6
            | GridAdjustSlot7
            | GridAdjustSlot8
            | GridAdjustSlot9
            | GridAdjustSlot10
            | GridClearAdjust
            | FsLocalAdjustMode
            | FsAdjustSlot1
            | FsAdjustSlot2
            | FsAdjustSlot3
            | FsAdjustSlot4
            | FsAdjustSlot5
            | FsAdjustSlot6
            | FsAdjustSlot7
            | FsAdjustSlot8
            | FsAdjustSlot9
            | FsAdjustSlot10
            | FsAdjustSlotDefault1
            | FsAdjustSlotDefault2
            | FsAdjustSlotDefault3
            | FsAdjustSlotDefault4
            | FsAdjustSlotDefault5
            | FsAdjustSlotDefault6
            | FsAdjustSlotDefault7
            | FsAdjustSlotDefault8
            | FsAdjustSlotDefault9
            | FsAdjustSlotDefault10
            | FsClearAdjust
            | VideoAdjustSlot1
            | VideoAdjustSlot2
            | VideoAdjustSlot3
            | VideoAdjustSlot4
            | VideoAdjustSlot5
            | VideoAdjustSlot6
            | VideoAdjustSlot7
            | VideoAdjustSlot8
            | VideoAdjustSlot9
            | VideoAdjustSlot10 => "補正",
            FsSpreadShiftLeft
            | FsSpreadShiftRight
            | FsSpreadShiftPrev
            | FsSpreadShiftNext
            | FsSpreadStepPrev
            | FsSpreadStepNext
            | FsSpreadSingle
            | FsViewSpread
            | FsSpreadLtr
            | FsSpreadLtrCover
            | FsSpreadRtl
            | FsSpreadRtlCover
            | FsSpreadSplitLtr
            | FsSpreadSplitRtl
            | FsReadingFlowCycle
            | FsReadingDirectionToggle => "見開き",
        }
    }

    pub fn all() -> &'static [KeyAction] {
        ALL_ACTIONS
    }

    pub fn from_ini_name(name: &str) -> Option<Self> {
        ALL_ACTIONS
            .iter()
            .copied()
            .find(|action| action.ini_name().eq_ignore_ascii_case(name.trim()))
    }

    pub fn is_user_facing(self) -> bool {
        !matches!(
            self,
            KeyAction::VideoCompareToggle
                | KeyAction::VideoCompareCycle
                | KeyAction::VideoCompareWipe
                | KeyAction::VideoCompareDiff
        )
    }

    pub fn favorite_slot_action(slot: usize) -> Option<Self> {
        FAVORITE_LOCATION_ACTIONS.get(slot.checked_sub(1)?).copied()
    }

    pub fn favorite_slot_number(self) -> Option<usize> {
        FAVORITE_LOCATION_ACTIONS
            .iter()
            .position(|action| *action == self)
            .map(|idx| idx + 1)
    }

    pub fn book_slot_number(self) -> Option<usize> {
        BOOK_LOCATION_ACTIONS
            .iter()
            .position(|action| *action == self)
            .map(|idx| idx + 1)
    }

    pub fn collection_slot_number(self) -> Option<usize> {
        COLLECTION_LOCATION_ACTIONS
            .iter()
            .position(|action| *action == self)
            .map(|idx| idx + 1)
    }

    pub fn drive_action(letter: char) -> Option<Self> {
        let upper = letter.to_ascii_uppercase();
        if !('C'..='Z').contains(&upper) {
            return None;
        }
        DRIVE_LOCATION_ACTIONS
            .get((upper as u8 - b'C') as usize)
            .copied()
    }

    pub fn drive_letter(self) -> Option<char> {
        DRIVE_LOCATION_ACTIONS
            .iter()
            .position(|action| *action == self)
            .map(|idx| (b'C' + idx as u8) as char)
    }

    pub fn switch_drive_action(letter: char) -> Option<Self> {
        let upper = letter.to_ascii_uppercase();
        if !('C'..='Z').contains(&upper) {
            return None;
        }
        SWITCH_DRIVE_LOCATION_ACTIONS
            .get((upper as u8 - b'C') as usize)
            .copied()
    }

    pub fn switch_drive_letter(self) -> Option<char> {
        SWITCH_DRIVE_LOCATION_ACTIONS
            .iter()
            .position(|action| *action == self)
            .map(|idx| (b'C' + idx as u8) as char)
    }

    pub fn pinned_tag_slot_action(slot: usize) -> Option<Self> {
        PINNED_TAG_ACTIONS_ARRAY.get(slot.checked_sub(1)?).copied()
    }

    pub fn pinned_tag_slot_number(self) -> Option<usize> {
        PINNED_TAG_ACTIONS_ARRAY
            .iter()
            .position(|action| *action == self)
            .map(|idx| idx + 1)
    }

    pub fn external_tool_slot_action(slot: usize) -> Option<Self> {
        EXTERNAL_TOOL_ACTIONS_ARRAY
            .get(slot.checked_sub(1)?)
            .copied()
    }

    pub fn external_tool_slot_number(self) -> Option<usize> {
        EXTERNAL_TOOL_ACTIONS_ARRAY
            .iter()
            .position(|action| *action == self)
            .map(|idx| idx + 1)
    }

    pub fn location_rating_stars(self) -> Option<u8> {
        match self {
            Self::GridOpenLocationRating1 => Some(1),
            Self::GridOpenLocationRating2 => Some(2),
            Self::GridOpenLocationRating3 => Some(3),
            Self::GridOpenLocationRating4 => Some(4),
            Self::GridOpenLocationRating5 => Some(5),
            _ => None,
        }
    }

    pub fn is_location_navigation_action(self) -> bool {
        LOCATION_NAVIGATION_ACTIONS.contains(&self)
    }

    pub(crate) fn menu_search_alias(self) -> &'static str {
        match self {
            Self::FsResetView => "表示 位置 拡大 縮小 回転 視点 リセット 中央 ダブルクリック 360",
            Self::FsPageJumpBackSmall
            | Self::FsPageJumpForwardSmall
            | Self::FsPageJumpBackMedium
            | Self::FsPageJumpForwardMedium
            | Self::FsPageJumpBackLarge
            | Self::FsPageJumpForwardLarge => "複数ページ ページ移動 ページジャンプ 枚数",
            Self::VideoTimelineRangeNarrower | Self::VideoTimelineRangeWider => {
                "1 行 行の長さ 波形 タイムライン シークストリップ 範囲 間隔"
            }
            Self::GridOpenFavoritePicker | Self::FsOpenFavoritePicker => {
                "お気に入りを選ぶ画面を開く お気に入り巡回"
            }
            Self::GridOpenFolderInExplorer | Self::FsOpenFolderInExplorer => "フォルダを開く",
            Self::GridCopyFileName | Self::FsCopyFileName => "ページ名をコピー",
            Self::GridCopyPath | Self::FsCopyPath => "代表画像のパスをコピー",
            _ => "",
        }
    }
    pub fn ini_name(self) -> &'static str {
        use KeyAction::*;
        if let Some(slot) = self.favorite_slot_number() {
            return match slot {
                1 => "GridOpenFavorite1",
                2 => "GridOpenFavorite2",
                3 => "GridOpenFavorite3",
                4 => "GridOpenFavorite4",
                5 => "GridOpenFavorite5",
                6 => "GridOpenFavorite6",
                7 => "GridOpenFavorite7",
                8 => "GridOpenFavorite8",
                9 => "GridOpenFavorite9",
                10 => "GridOpenFavorite10",
                11 => "GridOpenFavorite11",
                12 => "GridOpenFavorite12",
                13 => "GridOpenFavorite13",
                14 => "GridOpenFavorite14",
                15 => "GridOpenFavorite15",
                16 => "GridOpenFavorite16",
                17 => "GridOpenFavorite17",
                18 => "GridOpenFavorite18",
                19 => "GridOpenFavorite19",
                20 => "GridOpenFavorite20",
                _ => unreachable!("favorite slot is constrained to 1..=20"),
            };
        }
        if let Some(slot) = self.book_slot_number() {
            return match slot {
                1 => "GridOpenBook1",
                2 => "GridOpenBook2",
                3 => "GridOpenBook3",
                4 => "GridOpenBook4",
                5 => "GridOpenBook5",
                6 => "GridOpenBook6",
                7 => "GridOpenBook7",
                8 => "GridOpenBook8",
                9 => "GridOpenBook9",
                10 => "GridOpenBook10",
                11 => "GridOpenBook11",
                12 => "GridOpenBook12",
                13 => "GridOpenBook13",
                14 => "GridOpenBook14",
                15 => "GridOpenBook15",
                16 => "GridOpenBook16",
                17 => "GridOpenBook17",
                18 => "GridOpenBook18",
                19 => "GridOpenBook19",
                20 => "GridOpenBook20",
                _ => unreachable!("book slot is constrained to 1..=20"),
            };
        }
        if let Some(slot) = self.collection_slot_number() {
            return match slot {
                1 => "GridOpenCollection1",
                2 => "GridOpenCollection2",
                3 => "GridOpenCollection3",
                4 => "GridOpenCollection4",
                5 => "GridOpenCollection5",
                6 => "GridOpenCollection6",
                7 => "GridOpenCollection7",
                8 => "GridOpenCollection8",
                9 => "GridOpenCollection9",
                10 => "GridOpenCollection10",
                11 => "GridOpenCollection11",
                12 => "GridOpenCollection12",
                13 => "GridOpenCollection13",
                14 => "GridOpenCollection14",
                15 => "GridOpenCollection15",
                16 => "GridOpenCollection16",
                17 => "GridOpenCollection17",
                18 => "GridOpenCollection18",
                19 => "GridOpenCollection19",
                20 => "GridOpenCollection20",
                _ => unreachable!("collection slot is constrained to 1..=20"),
            };
        }
        if let Some(letter) = self.drive_letter() {
            return match letter {
                'C' => "GridOpenDriveC",
                'D' => "GridOpenDriveD",
                'E' => "GridOpenDriveE",
                'F' => "GridOpenDriveF",
                'G' => "GridOpenDriveG",
                'H' => "GridOpenDriveH",
                'I' => "GridOpenDriveI",
                'J' => "GridOpenDriveJ",
                'K' => "GridOpenDriveK",
                'L' => "GridOpenDriveL",
                'M' => "GridOpenDriveM",
                'N' => "GridOpenDriveN",
                'O' => "GridOpenDriveO",
                'P' => "GridOpenDriveP",
                'Q' => "GridOpenDriveQ",
                'R' => "GridOpenDriveR",
                'S' => "GridOpenDriveS",
                'T' => "GridOpenDriveT",
                'U' => "GridOpenDriveU",
                'V' => "GridOpenDriveV",
                'W' => "GridOpenDriveW",
                'X' => "GridOpenDriveX",
                'Y' => "GridOpenDriveY",
                'Z' => "GridOpenDriveZ",
                _ => unreachable!("drive letter is constrained to C..=Z"),
            };
        }
        if let Some(letter) = self.switch_drive_letter() {
            return match letter {
                'C' => "GridSwitchDriveC",
                'D' => "GridSwitchDriveD",
                'E' => "GridSwitchDriveE",
                'F' => "GridSwitchDriveF",
                'G' => "GridSwitchDriveG",
                'H' => "GridSwitchDriveH",
                'I' => "GridSwitchDriveI",
                'J' => "GridSwitchDriveJ",
                'K' => "GridSwitchDriveK",
                'L' => "GridSwitchDriveL",
                'M' => "GridSwitchDriveM",
                'N' => "GridSwitchDriveN",
                'O' => "GridSwitchDriveO",
                'P' => "GridSwitchDriveP",
                'Q' => "GridSwitchDriveQ",
                'R' => "GridSwitchDriveR",
                'S' => "GridSwitchDriveS",
                'T' => "GridSwitchDriveT",
                'U' => "GridSwitchDriveU",
                'V' => "GridSwitchDriveV",
                'W' => "GridSwitchDriveW",
                'X' => "GridSwitchDriveX",
                'Y' => "GridSwitchDriveY",
                'Z' => "GridSwitchDriveZ",
                _ => unreachable!("drive letter is constrained to C..=Z"),
            };
        }
        if let Some(slot) = self.pinned_tag_slot_number() {
            return match slot {
                1 => "GridTogglePinnedTag1",
                2 => "GridTogglePinnedTag2",
                3 => "GridTogglePinnedTag3",
                4 => "GridTogglePinnedTag4",
                5 => "GridTogglePinnedTag5",
                6 => "GridTogglePinnedTag6",
                7 => "GridTogglePinnedTag7",
                8 => "GridTogglePinnedTag8",
                9 => "GridTogglePinnedTag9",
                10 => "GridTogglePinnedTag10",
                11 => "GridTogglePinnedTag11",
                12 => "GridTogglePinnedTag12",
                13 => "GridTogglePinnedTag13",
                14 => "GridTogglePinnedTag14",
                15 => "GridTogglePinnedTag15",
                16 => "GridTogglePinnedTag16",
                17 => "GridTogglePinnedTag17",
                18 => "GridTogglePinnedTag18",
                19 => "GridTogglePinnedTag19",
                20 => "GridTogglePinnedTag20",
                _ => unreachable!("pinned tag slot is constrained to 1..=20"),
            };
        }
        if let Some(slot) = self.external_tool_slot_number() {
            return match slot {
                1 => "ExternalTool1",
                2 => "ExternalTool2",
                3 => "ExternalTool3",
                4 => "ExternalTool4",
                5 => "ExternalTool5",
                6 => "ExternalTool6",
                7 => "ExternalTool7",
                8 => "ExternalTool8",
                9 => "ExternalTool9",
                10 => "ExternalTool10",
                _ => unreachable!("external tool slot is constrained to 1..=10"),
            };
        }
        match self {
            GlobalLocalSearch => "GlobalLocalSearch",
            GlobalFavSearch => "GlobalFavSearch",
            GlobalMetadataSearch => "GlobalMetadataSearch",
            GlobalEverythingSearch => "GlobalEverythingSearch",
            GlobalOpenFolder => "GlobalOpenFolder",
            ToggleDetachedViewerMode => "ToggleDetachedViewerMode",
            ToggleAlwaysOnTop => "ToggleAlwaysOnTop",
            ViewCvdSimToggle => "ViewCvdSimToggle",
            ViewCvdSimCycle => "ViewCvdSimCycle",
            ViewCvdSimProtan => "ViewCvdSimProtan",
            ViewCvdSimDeutan => "ViewCvdSimDeutan",
            ViewCvdSimTritan => "ViewCvdSimTritan",
            ViewCvdSimAchromat => "ViewCvdSimAchromat",
            ToggleOtherMediaPlayback => "ToggleOtherMediaPlayback",
            ClearVideoMediaMemory => "ClearVideoMediaMemory",
            ClearBookResumePositions => "ClearBookResumePositions",
            UndoLastAction => "UndoLastAction",
            HelpShowContextShortcuts => "HelpShowContextShortcuts",
            ScriptSlot1 => "ScriptSlot1",
            ScriptSlot2 => "ScriptSlot2",
            ScriptSlot3 => "ScriptSlot3",
            ScriptSlot4 => "ScriptSlot4",
            ScriptSlot5 => "ScriptSlot5",
            ScriptSlot6 => "ScriptSlot6",
            ScriptSlot7 => "ScriptSlot7",
            ScriptSlot8 => "ScriptSlot8",
            ScriptSlot9 => "ScriptSlot9",
            ScriptSlot10 => "ScriptSlot10",
            ScriptSlot11 => "ScriptSlot11",
            ScriptSlot12 => "ScriptSlot12",
            ScriptSlot13 => "ScriptSlot13",
            ScriptSlot14 => "ScriptSlot14",
            ScriptSlot15 => "ScriptSlot15",
            ScriptSlot16 => "ScriptSlot16",
            ScriptSlot17 => "ScriptSlot17",
            ScriptSlot18 => "ScriptSlot18",
            ScriptSlot19 => "ScriptSlot19",
            ScriptSlot20 => "ScriptSlot20",
            GridScriptSlot1 => "GridScriptSlot1",
            GridScriptSlot2 => "GridScriptSlot2",
            GridScriptSlot3 => "GridScriptSlot3",
            GridScriptSlot4 => "GridScriptSlot4",
            GridScriptSlot5 => "GridScriptSlot5",
            GridScriptSlot6 => "GridScriptSlot6",
            GridScriptSlot7 => "GridScriptSlot7",
            GridScriptSlot8 => "GridScriptSlot8",
            GridScriptSlot9 => "GridScriptSlot9",
            GridScriptSlot10 => "GridScriptSlot10",
            GridScriptSlot11 => "GridScriptSlot11",
            GridScriptSlot12 => "GridScriptSlot12",
            GridScriptSlot13 => "GridScriptSlot13",
            GridScriptSlot14 => "GridScriptSlot14",
            GridScriptSlot15 => "GridScriptSlot15",
            GridScriptSlot16 => "GridScriptSlot16",
            GridScriptSlot17 => "GridScriptSlot17",
            GridScriptSlot18 => "GridScriptSlot18",
            GridScriptSlot19 => "GridScriptSlot19",
            GridScriptSlot20 => "GridScriptSlot20",
            FsImageScriptSlot1 => "FsImageScriptSlot1",
            FsImageScriptSlot2 => "FsImageScriptSlot2",
            FsImageScriptSlot3 => "FsImageScriptSlot3",
            FsImageScriptSlot4 => "FsImageScriptSlot4",
            FsImageScriptSlot5 => "FsImageScriptSlot5",
            FsImageScriptSlot6 => "FsImageScriptSlot6",
            FsImageScriptSlot7 => "FsImageScriptSlot7",
            FsImageScriptSlot8 => "FsImageScriptSlot8",
            FsImageScriptSlot9 => "FsImageScriptSlot9",
            FsImageScriptSlot10 => "FsImageScriptSlot10",
            FsImageScriptSlot11 => "FsImageScriptSlot11",
            FsImageScriptSlot12 => "FsImageScriptSlot12",
            FsImageScriptSlot13 => "FsImageScriptSlot13",
            FsImageScriptSlot14 => "FsImageScriptSlot14",
            FsImageScriptSlot15 => "FsImageScriptSlot15",
            FsImageScriptSlot16 => "FsImageScriptSlot16",
            FsImageScriptSlot17 => "FsImageScriptSlot17",
            FsImageScriptSlot18 => "FsImageScriptSlot18",
            FsImageScriptSlot19 => "FsImageScriptSlot19",
            FsImageScriptSlot20 => "FsImageScriptSlot20",
            FsVideoScriptSlot1 => "FsVideoScriptSlot1",
            FsVideoScriptSlot2 => "FsVideoScriptSlot2",
            FsVideoScriptSlot3 => "FsVideoScriptSlot3",
            FsVideoScriptSlot4 => "FsVideoScriptSlot4",
            FsVideoScriptSlot5 => "FsVideoScriptSlot5",
            FsVideoScriptSlot6 => "FsVideoScriptSlot6",
            FsVideoScriptSlot7 => "FsVideoScriptSlot7",
            FsVideoScriptSlot8 => "FsVideoScriptSlot8",
            FsVideoScriptSlot9 => "FsVideoScriptSlot9",
            FsVideoScriptSlot10 => "FsVideoScriptSlot10",
            FsVideoScriptSlot11 => "FsVideoScriptSlot11",
            FsVideoScriptSlot12 => "FsVideoScriptSlot12",
            FsVideoScriptSlot13 => "FsVideoScriptSlot13",
            FsVideoScriptSlot14 => "FsVideoScriptSlot14",
            FsVideoScriptSlot15 => "FsVideoScriptSlot15",
            FsVideoScriptSlot16 => "FsVideoScriptSlot16",
            FsVideoScriptSlot17 => "FsVideoScriptSlot17",
            FsVideoScriptSlot18 => "FsVideoScriptSlot18",
            FsVideoScriptSlot19 => "FsVideoScriptSlot19",
            FsVideoScriptSlot20 => "FsVideoScriptSlot20",
            GridOpenCurrentDriveRoot => "GridOpenCurrentDriveRoot",
            GridFavoritePrev => "GridFavoritePrev",
            GridFavoriteNext => "GridFavoriteNext",
            GridManageFavorites => "GridManageFavorites",
            GridBookPrev => "GridBookPrev",
            GridBookNext => "GridBookNext",
            GridOpenActiveBook => "GridOpenActiveBook",
            GridManageBooks => "GridManageBooks",
            GridCollectionPrev => "GridCollectionPrev",
            GridCollectionNext => "GridCollectionNext",
            GridOpenCollectionTarget => "GridOpenCollectionTarget",
            GridManageCollections => "GridManageCollections",
            GridOpenFavorite1
            | GridOpenFavorite2
            | GridOpenFavorite3
            | GridOpenFavorite4
            | GridOpenFavorite5
            | GridOpenFavorite6
            | GridOpenFavorite7
            | GridOpenFavorite8
            | GridOpenFavorite9
            | GridOpenFavorite10
            | GridOpenFavorite11
            | GridOpenFavorite12
            | GridOpenFavorite13
            | GridOpenFavorite14
            | GridOpenFavorite15
            | GridOpenFavorite16
            | GridOpenFavorite17
            | GridOpenFavorite18
            | GridOpenFavorite19
            | GridOpenFavorite20
            | GridOpenBook1
            | GridOpenBook2
            | GridOpenBook3
            | GridOpenBook4
            | GridOpenBook5
            | GridOpenBook6
            | GridOpenBook7
            | GridOpenBook8
            | GridOpenBook9
            | GridOpenBook10
            | GridOpenBook11
            | GridOpenBook12
            | GridOpenBook13
            | GridOpenBook14
            | GridOpenBook15
            | GridOpenBook16
            | GridOpenBook17
            | GridOpenBook18
            | GridOpenBook19
            | GridOpenBook20
            | GridOpenCollection1
            | GridOpenCollection2
            | GridOpenCollection3
            | GridOpenCollection4
            | GridOpenCollection5
            | GridOpenCollection6
            | GridOpenCollection7
            | GridOpenCollection8
            | GridOpenCollection9
            | GridOpenCollection10
            | GridOpenCollection11
            | GridOpenCollection12
            | GridOpenCollection13
            | GridOpenCollection14
            | GridOpenCollection15
            | GridOpenCollection16
            | GridOpenCollection17
            | GridOpenCollection18
            | GridOpenCollection19
            | GridOpenCollection20
            | GridOpenDriveC
            | GridOpenDriveD
            | GridOpenDriveE
            | GridOpenDriveF
            | GridOpenDriveG
            | GridOpenDriveH
            | GridOpenDriveI
            | GridOpenDriveJ
            | GridOpenDriveK
            | GridOpenDriveL
            | GridOpenDriveM
            | GridOpenDriveN
            | GridOpenDriveO
            | GridOpenDriveP
            | GridOpenDriveQ
            | GridOpenDriveR
            | GridOpenDriveS
            | GridOpenDriveT
            | GridOpenDriveU
            | GridOpenDriveV
            | GridOpenDriveW
            | GridOpenDriveX
            | GridOpenDriveY
            | GridOpenDriveZ
            | GridSwitchDriveC
            | GridSwitchDriveD
            | GridSwitchDriveE
            | GridSwitchDriveF
            | GridSwitchDriveG
            | GridSwitchDriveH
            | GridSwitchDriveI
            | GridSwitchDriveJ
            | GridSwitchDriveK
            | GridSwitchDriveL
            | GridSwitchDriveM
            | GridSwitchDriveN
            | GridSwitchDriveO
            | GridSwitchDriveP
            | GridSwitchDriveQ
            | GridSwitchDriveR
            | GridSwitchDriveS
            | GridSwitchDriveT
            | GridSwitchDriveU
            | GridSwitchDriveV
            | GridSwitchDriveW
            | GridSwitchDriveX
            | GridSwitchDriveY
            | GridSwitchDriveZ
            | GridTogglePinnedTag1
            | GridTogglePinnedTag2
            | GridTogglePinnedTag3
            | GridTogglePinnedTag4
            | GridTogglePinnedTag5
            | GridTogglePinnedTag6
            | GridTogglePinnedTag7
            | GridTogglePinnedTag8
            | GridTogglePinnedTag9
            | GridTogglePinnedTag10
            | GridTogglePinnedTag11
            | GridTogglePinnedTag12
            | GridTogglePinnedTag13
            | GridTogglePinnedTag14
            | GridTogglePinnedTag15
            | GridTogglePinnedTag16
            | GridTogglePinnedTag17
            | GridTogglePinnedTag18
            | GridTogglePinnedTag19
            | GridTogglePinnedTag20
            | ExternalTool1
            | ExternalTool2
            | ExternalTool3
            | ExternalTool4
            | ExternalTool5
            | ExternalTool6
            | ExternalTool7
            | ExternalTool8
            | ExternalTool9
            | ExternalTool10 => {
                unreachable!("handled by compact slot helpers")
            }
            GridOpenLocationDriveList => "GridOpenLocationDriveList",
            GridOpenLocationReadingHistory => "GridOpenLocationReadingHistory",
            GridOpenLocationRating1 => "GridOpenLocationRating1",
            GridOpenLocationRating2 => "GridOpenLocationRating2",
            GridOpenLocationRating3 => "GridOpenLocationRating3",
            GridOpenLocationRating4 => "GridOpenLocationRating4",
            GridOpenLocationRating5 => "GridOpenLocationRating5",
            GridOpenLocationBooksRoot => "GridOpenLocationBooksRoot",
            GridOpenLocationDesktop => "GridOpenLocationDesktop",
            GridOpenLocationPictures => "GridOpenLocationPictures",
            GridOpenLocationDownloads => "GridOpenLocationDownloads",
            GridClearRecentFolders => "GridClearRecentFolders",
            GridClearSearchInputHistory => "GridClearSearchInputHistory",
            GridClearReadingHistory => "GridClearReadingHistory",
            GridClearQuickFolderSlots => "GridClearQuickFolderSlots",
            ExternalToolPicker => "ExternalToolPicker",
            ExternalToolForContainer => "ExternalToolForContainer",
            GridSelectAll => "GridSelectAll",
            GridDeselect => "GridDeselect",
            GridCutFiles => "GridCutFiles",
            GridCopyFiles => "GridCopyFiles",
            GridCopyPath => "GridCopyPath",
            GridCopyFileName => "GridCopyFileName",
            GridSearchNameEverything => "GridSearchNameEverything",
            GridSearchNameMetadata => "GridSearchNameMetadata",
            GridSearchNameLocal => "GridSearchNameLocal",
            GridUseNamePart => "GridUseNamePart",
            GridHelpAskManual => "GridHelpAskManual",
            GridCopyImage => "GridCopyImage",
            GridCopyEditedImage => "GridCopyEditedImage",

            GridOpenFolderInExplorer => "GridOpenFolderInExplorer",
            GridJumpToFolder => "GridJumpToFolder",
            GridJumpToBookFolder => "GridJumpToBookFolder",
            GridMinimizeWindow => "GridMinimizeWindow",
            GridCloseMainWindow => "GridCloseMainWindow",
            GridQuitApplication => "GridQuitApplication",
            GridToggleSnapshotLock => "GridToggleSnapshotLock",
            GridScrollTop => "GridScrollTop",
            GridScrollBottom => "GridScrollBottom",
            GridOpenFavoritePicker => "GridOpenFavoritePicker",
            GridCopyEditBundle => "GridCopyEditBundle",
            GridPasteEditBundle => "GridPasteEditBundle",

            GridRefBoardPlaceImage => "GridRefBoardPlaceImage",
            GridOrganizeFiles => "GridOrganizeFiles",
            GridToggleCheck => "GridToggleCheck",
            GridDelete => "GridDelete",
            GridRename => "GridRename",
            GridReload => "GridReload",
            GridOpenSelected => "GridOpenSelected",
            GridOpenSelectedAsPage => "GridOpenSelectedAsPage",
            GridOpenSelectedAsList => "GridOpenSelectedAsList",
            GridOpenExternalPlayer => "GridOpenExternalPlayer",
            GridParentFolder => "GridParentFolder",
            GridPhysicalParentFolder => "GridPhysicalParentFolder",
            GridHistoryBack => "GridHistoryBack",
            GridHistoryForward => "GridHistoryForward",
            GridMoveFirst => "GridMoveFirst",
            GridMoveLast => "GridMoveLast",
            GridPagePrev => "GridPagePrev",
            GridPageNext => "GridPageNext",
            GridTreeFolderPrev => "GridTreeFolderPrev",
            GridTreeFolderNext => "GridTreeFolderNext",
            GridSiblingFolderPrev => "GridSiblingFolderPrev",
            GridSiblingFolderNext => "GridSiblingFolderNext",
            GridToggleMaximize => "GridToggleMaximize",
            GridToggleFolderTreePane => "GridToggleFolderTreePane",
            GridToggleStackMode => "GridToggleStackMode",
            GridEnterFolderManualOrder => "GridEnterFolderManualOrder",
            GridConvertEpubToPdf => "GridConvertEpubToPdf",
            GridTagApply => "GridTagApply",
            GridTagView => "GridTagView",
            GridRotateCw => "GridRotateCw",
            GridRotateCcw => "GridRotateCcw",
            GridPin => "GridPin",
            GridComparePin => "GridComparePin",
            GridAddToActiveBook => "GridAddToActiveBook",
            GridAddToCollectionTarget => "GridAddToCollectionTarget",
            GridExportSelection => "GridExportSelection",
            GridCombineSelection => "grid_combine_selection",
            GridFlipbook => "grid_flipbook",
            GridCombineReopen => "grid_combine_reopen",
            GridColumnCount1 => "GridColumnCount1",
            GridColumnCount2 => "GridColumnCount2",
            GridColumnCount3 => "GridColumnCount3",
            GridColumnCount4 => "GridColumnCount4",
            GridColumnCount5 => "GridColumnCount5",
            GridColumnCount6 => "GridColumnCount6",
            GridColumnCount7 => "GridColumnCount7",
            GridColumnCount8 => "GridColumnCount8",
            GridColumnCount9 => "GridColumnCount9",
            GridColumnCount10 => "GridColumnCount10",
            GridColumnCount11 => "GridColumnCount11",
            GridColumnCount12 => "GridColumnCount12",
            GridColumnCount13 => "GridColumnCount13",
            GridColumnCount14 => "GridColumnCount14",
            GridColumnCount15 => "GridColumnCount15",
            GridColumnCount16 => "GridColumnCount16",
            GridColumnCount17 => "GridColumnCount17",
            GridColumnCount18 => "GridColumnCount18",
            GridColumnCount19 => "GridColumnCount19",
            GridColumnCount20 => "GridColumnCount20",
            GridToggleDetailsView => "GridToggleDetailsView",
            GridOpenPreferences => "GridOpenPreferences",
            GridOpenOperationCustomize => "GridOpenOperationCustomize",
            GridAdjustSlot1 => "GridAdjustSlot1",
            GridAdjustSlot2 => "GridAdjustSlot2",
            GridAdjustSlot3 => "GridAdjustSlot3",
            GridAdjustSlot4 => "GridAdjustSlot4",
            GridAdjustSlot5 => "GridAdjustSlot5",
            GridAdjustSlot6 => "GridAdjustSlot6",
            GridAdjustSlot7 => "GridAdjustSlot7",
            GridAdjustSlot8 => "GridAdjustSlot8",
            GridAdjustSlot9 => "GridAdjustSlot9",
            GridAdjustSlot10 => "GridAdjustSlot10",
            GridClearAdjust => "GridClearAdjust",
            GridApplyErase1 => "GridApplyErase1",
            GridApplyErase2 => "GridApplyErase2",
            GridApplyConceal1 => "GridApplyConceal1",
            GridApplyConceal2 => "GridApplyConceal2",
            GridDeleteEraseMask => "GridDeleteEraseMask",
            GridDeleteConcealMask => "GridDeleteConcealMask",
            FsToggleMetadata => "FsToggleMetadata",

            FsOpenFolderInExplorer => "FsOpenFolderInExplorer",
            FsMinimizeWindow => "FsMinimizeWindow",
            FsQuitApplication => "FsQuitApplication",
            FsOpenFavoritePicker => "FsOpenFavoritePicker",
            FsZoomModeToggle => "FsZoomModeToggle",
            FsPageOverviewToggle => "FsPageOverviewToggle",
            FsPageOverviewConfirm => "FsPageOverviewConfirm",
            FsPageOverviewPagePrev => "FsPageOverviewPagePrev",
            FsPageOverviewPageNext => "FsPageOverviewPageNext",
            FsPageOverviewFirst => "FsPageOverviewFirst",
            FsPageOverviewLast => "FsPageOverviewLast",
            FsPageOverviewColumnsLess => "FsPageOverviewColumnsLess",
            FsPageOverviewColumnsMore => "FsPageOverviewColumnsMore",
            FsClose => "FsClose",
            FsBackToList => "FsBackToList",
            FsToggleWindowMode => "FsToggleWindowMode",
            FsDisplayMirrorToggle => "FsDisplayMirrorToggle",
            FsJumpFirst => "FsJumpFirst",
            FsJumpLast => "FsJumpLast",
            FsCtrlNavPrev => "FsCtrlNavPrev",
            FsCtrlNavNext => "FsCtrlNavNext",
            FsListOrderPrev => "FsListOrderPrev",
            FsListOrderNext => "FsListOrderNext",
            FsSiblingPrev => "FsSiblingPrev",
            FsSiblingNext => "FsSiblingNext",
            FsSiblingPrevLast => "FsSiblingPrevLast",
            FsListOrderPrevLast => "FsListOrderPrevLast",
            FsPagePrev => "FsPagePrev",
            FsPageNext => "FsPageNext",
            FsFixedJumpPrev => "FsFixedJumpPrev",
            FsFixedJumpNext => "FsFixedJumpNext",
            FsFixedJumpPrevNoRtl => "FsFixedJumpPrevNoRtl",
            FsFixedJumpNextNoRtl => "FsFixedJumpNextNoRtl",
            FsPageJumpBackSmall => "FsPageJumpBackSmall",
            FsPageJumpForwardSmall => "FsPageJumpForwardSmall",
            FsPageJumpBackMedium => "FsPageJumpBackMedium",
            FsPageJumpForwardMedium => "FsPageJumpForwardMedium",
            FsPageJumpBackLarge => "FsPageJumpBackLarge",
            FsPageJumpForwardLarge => "FsPageJumpForwardLarge",
            FsStackJumpPrev => "FsStackJumpPrev",
            FsStackJumpNext => "FsStackJumpNext",
            RatingItem1 => "RatingItem1",
            RatingItem2 => "RatingItem2",
            RatingItem3 => "RatingItem3",
            RatingItem4 => "RatingItem4",
            RatingItem5 => "RatingItem5",
            RatingItemClear => "RatingItemClear",
            RatingItemStepUp => "RatingItemStepUp",
            RatingItemStepDown => "RatingItemStepDown",
            RatingContainer1 => "RatingContainer1",
            RatingContainer2 => "RatingContainer2",
            RatingContainer3 => "RatingContainer3",
            RatingContainer4 => "RatingContainer4",
            RatingContainer5 => "RatingContainer5",
            RatingContainerClear => "RatingContainerClear",
            RatingContainerStepUp => "RatingContainerStepUp",
            RatingContainerStepDown => "RatingContainerStepDown",
            RatingBookPreferred1 => "RatingBookPreferred1",
            RatingBookPreferred2 => "RatingBookPreferred2",
            RatingBookPreferred3 => "RatingBookPreferred3",
            RatingBookPreferred4 => "RatingBookPreferred4",
            RatingBookPreferred5 => "RatingBookPreferred5",
            RatingBookPreferredClear => "RatingBookPreferredClear",
            RatingBookPreferredStepUp => "RatingBookPreferredStepUp",
            RatingBookPreferredStepDown => "RatingBookPreferredStepDown",
            FsContinuousScrollForward => "FsContinuousScrollForward",
            FsContinuousScrollBack => "FsContinuousScrollBack",
            FsSpreadShiftLeft => "FsSpreadShiftLeft",
            FsSpreadShiftRight => "FsSpreadShiftRight",
            FsSpreadShiftPrev => "FsSpreadShiftPrev",
            FsSpreadShiftNext => "FsSpreadShiftNext",
            FsSpreadStepPrev => "FsSpreadStepPrev",
            FsSpreadStepNext => "FsSpreadStepNext",
            FsTogglePageAfterCoverAlone => "FsTogglePageAfterCoverAlone",
            FsToggleLastPageAlone => "FsToggleLastPageAlone",
            FsSlideshow => "FsSlideshow",
            FsSeekStripToggle => "FsSeekStripToggle",
            FsSpaceCheck => "FsSpaceCheck",
            FsCapture => "FsCapture",
            FsAddToActiveBook => "FsAddToActiveBook",
            FsAddToCollectionTarget => "FsAddToCollectionTarget",
            FsExport => "FsExport",
            FsCopyEditedImage => "FsCopyEditedImage",

            FsCopyEditBundle => "FsCopyEditBundle",
            FsPasteEditBundle => "FsPasteEditBundle",

            FsRefBoardPlaceImage => "FsRefBoardPlaceImage",
            FsCopyFiles => "FsCopyFiles",
            FsCopyPath => "FsCopyPath",
            FsCopyFileName => "FsCopyFileName",
            FsCopyImage => "FsCopyImage",
            FsCopyExif => "FsCopyExif",
            FsCompareToggle => "FsCompareToggle",
            FsCompareCycle => "FsCompareCycle",
            FsCompareWipe => "FsCompareWipe",
            FsCompareDiff => "FsCompareDiff",
            FsRotateCw => "FsRotateCw",
            FsRotateCcw => "FsRotateCcw",
            FsImageAnalysis => "FsImageAnalysis",
            FsZoomMode => "FsZoomMode",
            FsScrubZoomHold => "FsScrubZoomHold",
            FsPanorama => "FsPanorama",
            FsPanoramaProjection => "FsPanoramaProjection",
            FsResetView => "FsResetView",
            FsDepthParallax => "FsDepthParallax",
            FsFisheyeIn => "FsFisheyeIn",
            FsFisheyeOut => "FsFisheyeOut",
            FsPlaneTiltReset => "FsPlaneTiltReset",
            FsNavigatorToggle => "FsNavigatorToggle",
            FsPageTurnAnimationToggle => "FsPageTurnAnimationToggle",
            FsNavigatorHold => "FsNavigatorHold",
            FsPixelGrid => "FsPixelGrid",
            FsLoupeLockToggle => "FsLoupeLockToggle",
            FsLoupeHold => "FsLoupeHold",
            FsOriginalPreviewHold => "FsOriginalPreviewHold",
            FsEraseMode => "FsEraseMode",
            FsLocalAdjustMode => "FsLocalAdjustMode",
            FsConcealMode => "FsConcealMode",
            FsTextMode => "FsTextMode",
            FsSnsSplitMode => "FsSnsSplitMode",
            FsBookBookmark => "FsBookBookmark",
            FsBgCycle => "FsBgCycle",
            FsPin => "FsPin",
            FsSpreadSingle => "FsSpreadSingle",
            FsViewSpread => "FsViewSpread",
            FsViewLandscapeSplit => "FsViewLandscapeSplit",
            FsSpreadLtr => "FsSpreadLtr",
            FsSpreadLtrCover => "FsSpreadLtrCover",
            FsSpreadRtl => "FsSpreadRtl",
            FsSpreadRtlCover => "FsSpreadRtlCover",
            FsSpreadSplitLtr => "FsSpreadSplitLtr",
            FsSpreadSplitRtl => "FsSpreadSplitRtl",
            FsReadingFlowCycle => "FsReadingFlowCycle",
            FsReadingDirectionToggle => "FsReadingDirectionToggle",
            FsFitModeCycle => "FsFitModeCycle",
            FsZoomIn => "FsZoomIn",
            FsZoomOut => "FsZoomOut",
            FsPageNScrollNext => "FsPageNScrollNext",
            FsPageNScrollPrev => "FsPageNScrollPrev",
            FsPageScrollUp => "FsPageScrollUp",
            FsPageScrollDown => "FsPageScrollDown",
            FsPageScrollLeft => "FsPageScrollLeft",
            FsPageScrollRight => "FsPageScrollRight",
            FsPageScrollOrTurnNext => "FsPageScrollOrTurnNext",
            FsPageScrollOrTurnPrev => "FsPageScrollOrTurnPrev",
            FsAiModelNext => "FsAiModelNext",
            FsAiModelPrev => "FsAiModelPrev",
            FsAiModelReset => "FsAiModelReset",
            FsMangaScopeCycle => "FsMangaScopeCycle",
            FsMangaScaleCycle => "FsMangaScaleCycle",
            FsAiModelAuto => "FsAiModelAuto",
            FsAiModelRealEsrganX4Plus => "FsAiModelRealEsrganX4Plus",
            FsAiModelRealEsrganAnime6B => "FsAiModelRealEsrganAnime6B",
            FsAiModelRealCugan4x => "FsAiModelRealCugan4x",
            FsAiModelNmkdSiax4x => "FsAiModelNmkdSiax4x",
            FsAiModelRealEsrGeneralV3 => "FsAiModelRealEsrGeneralV3",
            FsDenoiseCycle => "FsDenoiseCycle",
            FsPostFilterNext => "FsPostFilterNext",
            FsPostFilterPrev => "FsPostFilterPrev",
            FsPostFilterReset => "FsPostFilterReset",
            FsPostFilterNearest => "FsPostFilterNearest",
            FsPostFilterUpscaleSharp => "FsPostFilterUpscaleSharp",
            FsPostFilterUpscaleAnime => "FsPostFilterUpscaleAnime",
            FsPostFilterUpscalePixelArt => "FsPostFilterUpscalePixelArt",
            FsPostFilterCrtSimple => "FsPostFilterCrtSimple",
            FsPostFilterCrtFull => "FsPostFilterCrtFull",
            FsPostFilterCrtArcade => "FsPostFilterCrtArcade",
            FsPostFilterDither1bit => "FsPostFilterDither1bit",
            FsPostFilterGameBoy => "FsPostFilterGameBoy",
            FsPostFilterPc98 => "FsPostFilterPc98",
            FsPostFilterGameGear => "FsPostFilterGameGear",
            FsPostFilterFamicom => "FsPostFilterFamicom",
            FsPostFilterMegaDrive => "FsPostFilterMegaDrive",
            FsPostFilterMsx2Plus => "FsPostFilterMsx2Plus",
            FsPostFilterSfc => "FsPostFilterSfc",
            FsPostFilterComboFamicomCrt => "FsPostFilterComboFamicomCrt",
            FsPostFilterComboPc98Crt => "FsPostFilterComboPc98Crt",
            FsPostFilterComboMsx2PlusCrt => "FsPostFilterComboMsx2PlusCrt",
            FsPostFilterComboMegaDriveCrt => "FsPostFilterComboMegaDriveCrt",
            FsPostFilterComboSfcCrt => "FsPostFilterComboSfcCrt",
            FsPostFilterSepia => "FsPostFilterSepia",
            FsPostFilterMonoNeutral => "FsPostFilterMonoNeutral",
            FsPostFilterMonoCool => "FsPostFilterMonoCool",
            FsPostFilterMonoWarm => "FsPostFilterMonoWarm",
            FsPostFilterWarmTone => "FsPostFilterWarmTone",
            FsPostFilterCoolTone => "FsPostFilterCoolTone",
            FsPostFilterTealOrange => "FsPostFilterTealOrange",
            FsPostFilterKodakPortra => "FsPostFilterKodakPortra",
            FsPostFilterFujiVelvia => "FsPostFilterFujiVelvia",
            FsPostFilterBleachBypass => "FsPostFilterBleachBypass",
            FsPostFilterCrossProcess => "FsPostFilterCrossProcess",
            FsPostFilterVintage => "FsPostFilterVintage",
            FsPostFilterFilmGrain => "FsPostFilterFilmGrain",
            FsPostFilterVignette => "FsPostFilterVignette",
            FsPostFilterLightLeak => "FsPostFilterLightLeak",
            FsPostFilterSoftFocus => "FsPostFilterSoftFocus",
            FsPostFilterHalftone => "FsPostFilterHalftone",
            FsPostFilterOilPaint => "FsPostFilterOilPaint",
            FsPostFilterSketch => "FsPostFilterSketch",
            FsPostFilterPseudoColor4 => "FsPostFilterPseudoColor4",
            FsPostFilterPseudoColorSkin => "FsPostFilterPseudoColorSkin",
            FsPostFilterSharpen => "FsPostFilterSharpen",
            FsAdjustSlot1 => "FsAdjustSlot1",
            FsAdjustSlot2 => "FsAdjustSlot2",
            FsAdjustSlot3 => "FsAdjustSlot3",
            FsAdjustSlot4 => "FsAdjustSlot4",
            FsAdjustSlot5 => "FsAdjustSlot5",
            FsAdjustSlot6 => "FsAdjustSlot6",
            FsAdjustSlot7 => "FsAdjustSlot7",
            FsAdjustSlot8 => "FsAdjustSlot8",
            FsAdjustSlot9 => "FsAdjustSlot9",
            FsAdjustSlot10 => "FsAdjustSlot10",
            FsAdjustSlotDefault1 => "FsAdjustSlotDefault1",
            FsAdjustSlotDefault2 => "FsAdjustSlotDefault2",
            FsAdjustSlotDefault3 => "FsAdjustSlotDefault3",
            FsAdjustSlotDefault4 => "FsAdjustSlotDefault4",
            FsAdjustSlotDefault5 => "FsAdjustSlotDefault5",
            FsAdjustSlotDefault6 => "FsAdjustSlotDefault6",
            FsAdjustSlotDefault7 => "FsAdjustSlotDefault7",
            FsAdjustSlotDefault8 => "FsAdjustSlotDefault8",
            FsAdjustSlotDefault9 => "FsAdjustSlotDefault9",
            FsAdjustSlotDefault10 => "FsAdjustSlotDefault10",
            FsAdjustCopyGlobalDefaultToFavorite => "FsAdjustCopyGlobalDefaultToFavorite",
            FsClearAdjust => "FsClearAdjust",
            FsApplyErase1 => "FsApplyErase1",
            FsApplyErase2 => "FsApplyErase2",
            FsApplyConceal1 => "FsApplyConceal1",
            FsApplyConceal2 => "FsApplyConceal2",
            FsDeleteEraseMask => "FsDeleteEraseMask",
            FsDeleteConcealMask => "FsDeleteConcealMask",
            VideoExternalPlayer => "VideoExternalPlayer",
            VideoCloseFullscreen => "VideoCloseFullscreen",
            VideoPlayPause => "VideoPlayPause",
            VideoSeekStart => "VideoSeekStart",
            VideoSeekBackSmall => "VideoSeekBackSmall",
            VideoSeekForwardSmall => "VideoSeekForwardSmall",
            VideoSeekBackMedium => "VideoSeekBackMedium",
            VideoSeekForwardMedium => "VideoSeekForwardMedium",
            VideoSeekBackLarge => "VideoSeekBackLarge",
            VideoSeekForwardLarge => "VideoSeekForwardLarge",
            VideoFrameStepBack => "VideoFrameStepBack",
            VideoFrameStepForward => "VideoFrameStepForward",
            VideoFrameJumpBackSmall => "VideoFrameJumpBackSmall",
            VideoFrameJumpForwardSmall => "VideoFrameJumpForwardSmall",
            VideoFrameJumpBackMedium => "VideoFrameJumpBackMedium",
            VideoFrameJumpForwardMedium => "VideoFrameJumpForwardMedium",
            VideoFrameJumpBackLarge => "VideoFrameJumpBackLarge",
            VideoFrameJumpForwardLarge => "VideoFrameJumpForwardLarge",
            VideoVolumeUp => "VideoVolumeUp",
            VideoVolumeDown => "VideoVolumeDown",
            VideoNextFile => "VideoNextFile",
            VideoPrevFile => "VideoPrevFile",
            VideoMute => "VideoMute",
            VideoAudioEffectsToggle => "VideoAudioEffectsToggle",
            VideoNormalizeToggle => "VideoNormalizeToggle",
            VideoPartVolumeToggle => "VideoPartVolumeToggle",
            VideoLoop => "VideoLoop",
            VideoAbRepeat => "VideoAbRepeat",
            VideoAbRepeatSetStart => "VideoAbRepeatSetStart",
            VideoAbRepeatSetEnd => "VideoAbRepeatSetEnd",
            VideoAbRepeatClear => "VideoAbRepeatClear",
            VideoSpeedUp => "VideoSpeedUp",
            VideoSpeedDown => "VideoSpeedDown",
            VideoSpeedFineUp => "VideoSpeedFineUp",
            VideoSpeedFineDown => "VideoSpeedFineDown",
            VideoSpeedReset => "VideoSpeedReset",
            VideoSpeedCycle => "VideoSpeedCycle",

            VideoRotateCw => "VideoRotateCw",
            VideoRotateCcw => "VideoRotateCcw",
            VideoMarkerPrev => "VideoMarkerPrev",
            VideoMarkerNext => "VideoMarkerNext",
            VideoPin => "VideoPin",
            VideoPerfOverlay => "VideoPerfOverlay",
            VideoTileMode => "VideoTileMode",
            VideoSeekStripCycle => "VideoSeekStripCycle",
            VideoSeekStripToggle => "VideoSeekStripToggle",
            VideoSeekStripNone => "VideoSeekStripNone",
            VideoSeekStripThumbnails => "VideoSeekStripThumbnails",
            VideoSeekStripWaveform => "VideoSeekStripWaveform",
            VideoTimelineRangeNarrower => "VideoTimelineRangeNarrower",
            VideoTimelineRangeWider => "VideoTimelineRangeWider",
            VideoScaleFilterNext => "VideoScaleFilterNext",
            VideoAnime4kRemeasure => "VideoAnime4kRemeasure",
            VideoBookmark => "VideoBookmark",
            VideoCapture => "VideoCapture",
            VideoAddToActiveBook => "VideoAddToActiveBook",
            VideoAddToCollectionTarget => "VideoAddToCollectionTarget",
            VideoCompareToggle => "VideoCompareToggle",
            VideoCompareCycle => "VideoCompareCycle",
            VideoCompareWipe => "VideoCompareWipe",
            VideoCompareDiff => "VideoCompareDiff",
            VideoAdjustSlot1 => "VideoAdjustSlot1",
            VideoAdjustSlot2 => "VideoAdjustSlot2",
            VideoAdjustSlot3 => "VideoAdjustSlot3",
            VideoAdjustSlot4 => "VideoAdjustSlot4",
            VideoAdjustSlot5 => "VideoAdjustSlot5",
            VideoAdjustSlot6 => "VideoAdjustSlot6",
            VideoAdjustSlot7 => "VideoAdjustSlot7",
            VideoAdjustSlot8 => "VideoAdjustSlot8",
            VideoAdjustSlot9 => "VideoAdjustSlot9",
            VideoAdjustSlot10 => "VideoAdjustSlot10",
            VideoToggleAudioMode => "VideoToggleAudioMode",
            VideoNextAudioTrack => "VideoNextAudioTrack",
            EraseConfirm => "EraseConfirm",
            EraseConfirmPolygon => "EraseConfirmPolygon",
            EraseRedo => "EraseRedo",
            EraseUndo => "EraseUndo",
            EraseDeleteShape => "EraseDeleteShape",
            EraseToolSelect => "EraseToolSelect",
            EraseToolBrush => "EraseToolBrush",
            EraseToolBucket => "EraseToolBucket",
            EraseToolLasso => "EraseToolLasso",
            EraseToolPolygon => "EraseToolPolygon",
            EraseToolVLine => "EraseToolVLine",
            EraseToolHLine => "EraseToolHLine",
            EraseToolLine => "EraseToolLine",
            EraseToolRect => "EraseToolRect",
            EraseToolEllipse => "EraseToolEllipse",
            ErasePaintMode => "ErasePaintMode",
            EraseEraseMode => "EraseEraseMode",
            EraseSpacePan => "EraseSpacePan",
            EraseScrubZoomHold => "EraseScrubZoomHold",
            ErasePreviewHold => "ErasePreviewHold",
            ConcealPreviewHold => "ConcealPreviewHold",
            ConcealExit => "ConcealExit",
            ConcealConfirmPolygon => "ConcealConfirmPolygon",
            ConcealRedo => "ConcealRedo",
            ConcealUndo => "ConcealUndo",
            ConcealDeleteShape => "ConcealDeleteShape",
            ConcealPixelGrid => "ConcealPixelGrid",
            ConcealTypeCycle => "ConcealTypeCycle",
            ConcealPreset1 => "ConcealPreset1",
            ConcealPreset2 => "ConcealPreset2",
            ConcealPreset3 => "ConcealPreset3",
            ConcealPreset4 => "ConcealPreset4",
            ConcealPaintMode => "ConcealPaintMode",
            ConcealEraseMode => "ConcealEraseMode",
            ConcealToolSelect => "ConcealToolSelect",
            ConcealToolBrush => "ConcealToolBrush",
            ConcealToolBucket => "ConcealToolBucket",
            ConcealToolLasso => "ConcealToolLasso",
            ConcealToolPolygon => "ConcealToolPolygon",
            ConcealToolLine => "ConcealToolLine",
            ConcealToolVLine => "ConcealToolVLine",
            ConcealToolHLine => "ConcealToolHLine",
            ConcealToolRect => "ConcealToolRect",
            ConcealToolEllipse => "ConcealToolEllipse",
            ConcealSpacePan => "ConcealSpacePan",
            ConcealScrubZoomHold => "ConcealScrubZoomHold",
            CropForceCreateHold => "CropForceCreateHold",
            CropSpacePan => "CropSpacePan",
            CropScrubZoomHold => "CropScrubZoomHold",
            CropExecute => "CropExecute",
            SnsSplitExecute => "SnsSplitExecute",
            TextConfirm => "TextConfirm",
            TextRedo => "TextRedo",
            TextUndo => "TextUndo",
            TextSpacePan => "TextSpacePan",
            TextScrubZoomHold => "TextScrubZoomHold",
            LaShowSource => "LaShowSource",
            LaShowMask => "LaShowMask",
            LaPaintAdd => "LaPaintAdd",
            LaPaintErase => "LaPaintErase",
            LaToolBrush => "LaToolBrush",
            LaToolBucket => "LaToolBucket",
            LaToolEdgeBrush => "LaToolEdgeBrush",
            LaToolGapFill => "LaToolGapFill",
            LaToolLasso => "LaToolLasso",
            LaToolPolygon => "LaToolPolygon",
            LaToolSelect => "LaToolSelect",
            LaToolLine => "LaToolLine",
            LaToolVLine => "LaToolVLine",
            LaToolHLine => "LaToolHLine",
            LaToolRect => "LaToolRect",
            LaToolEllipse => "LaToolEllipse",
            LaConfirmPolygon => "LaConfirmPolygon",
            LaDeleteShape => "LaDeleteShape",
            LaSpacePan => "LaSpacePan",
            LaScrubZoomHold => "LaScrubZoomHold",
        }
    }

    pub fn parse_ini_name(name: &str) -> Option<Self> {
        Self::all()
            .iter()
            .copied()
            .find(|action| action.ini_name().eq_ignore_ascii_case(name.trim()))
    }

    pub fn description(self) -> &'static str {
        use KeyAction::*;
        if let Some(slot) = self.favorite_slot_number() {
            return match slot {
                1 => "お気に入り1を開く",
                2 => "お気に入り2を開く",
                3 => "お気に入り3を開く",
                4 => "お気に入り4を開く",
                5 => "お気に入り5を開く",
                6 => "お気に入り6を開く",
                7 => "お気に入り7を開く",
                8 => "お気に入り8を開く",
                9 => "お気に入り9を開く",
                10 => "お気に入り10を開く",
                11 => "お気に入り11を開く",
                12 => "お気に入り12を開く",
                13 => "お気に入り13を開く",
                14 => "お気に入り14を開く",
                15 => "お気に入り15を開く",
                16 => "お気に入り16を開く",
                17 => "お気に入り17を開く",
                18 => "お気に入り18を開く",
                19 => "お気に入り19を開く",
                20 => "お気に入り20を開く",
                _ => unreachable!("favorite slot is constrained to 1..=20"),
            };
        }
        if let Some(slot) = self.book_slot_number() {
            return match slot {
                1 => "本1を開く",
                2 => "本2を開く",
                3 => "本3を開く",
                4 => "本4を開く",
                5 => "本5を開く",
                6 => "本6を開く",
                7 => "本7を開く",
                8 => "本8を開く",
                9 => "本9を開く",
                10 => "本10を開く",
                11 => "本11を開く",
                12 => "本12を開く",
                13 => "本13を開く",
                14 => "本14を開く",
                15 => "本15を開く",
                16 => "本16を開く",
                17 => "本17を開く",
                18 => "本18を開く",
                19 => "本19を開く",
                20 => "本20を開く",
                _ => unreachable!("book slot is constrained to 1..=20"),
            };
        }
        if let Some(slot) = self.collection_slot_number() {
            return match slot {
                1 => "コレクション1を開く",
                2 => "コレクション2を開く",
                3 => "コレクション3を開く",
                4 => "コレクション4を開く",
                5 => "コレクション5を開く",
                6 => "コレクション6を開く",
                7 => "コレクション7を開く",
                8 => "コレクション8を開く",
                9 => "コレクション9を開く",
                10 => "コレクション10を開く",
                11 => "コレクション11を開く",
                12 => "コレクション12を開く",
                13 => "コレクション13を開く",
                14 => "コレクション14を開く",
                15 => "コレクション15を開く",
                16 => "コレクション16を開く",
                17 => "コレクション17を開く",
                18 => "コレクション18を開く",
                19 => "コレクション19を開く",
                20 => "コレクション20を開く",
                _ => unreachable!("collection slot is constrained to 1..=20"),
            };
        }
        if let Some(letter) = self.drive_letter() {
            return match letter {
                'C' => "ドライブ C:\\ のルートを開く",
                'D' => "ドライブ D:\\ のルートを開く",
                'E' => "ドライブ E:\\ のルートを開く",
                'F' => "ドライブ F:\\ のルートを開く",
                'G' => "ドライブ G:\\ のルートを開く",
                'H' => "ドライブ H:\\ のルートを開く",
                'I' => "ドライブ I:\\ のルートを開く",
                'J' => "ドライブ J:\\ のルートを開く",
                'K' => "ドライブ K:\\ のルートを開く",
                'L' => "ドライブ L:\\ のルートを開く",
                'M' => "ドライブ M:\\ のルートを開く",
                'N' => "ドライブ N:\\ のルートを開く",
                'O' => "ドライブ O:\\ のルートを開く",
                'P' => "ドライブ P:\\ のルートを開く",
                'Q' => "ドライブ Q:\\ のルートを開く",
                'R' => "ドライブ R:\\ のルートを開く",
                'S' => "ドライブ S:\\ のルートを開く",
                'T' => "ドライブ T:\\ のルートを開く",
                'U' => "ドライブ U:\\ のルートを開く",
                'V' => "ドライブ V:\\ のルートを開く",
                'W' => "ドライブ W:\\ のルートを開く",
                'X' => "ドライブ X:\\ のルートを開く",
                'Y' => "ドライブ Y:\\ のルートを開く",
                'Z' => "ドライブ Z:\\ のルートを開く",
                _ => unreachable!("drive letter is constrained to C..=Z"),
            };
        }
        if let Some(letter) = self.switch_drive_letter() {
            return match letter {
                'C' => "ドライブ C: の最後の場所へ切り替える",
                'D' => "ドライブ D: の最後の場所へ切り替える",
                'E' => "ドライブ E: の最後の場所へ切り替える",
                'F' => "ドライブ F: の最後の場所へ切り替える",
                'G' => "ドライブ G: の最後の場所へ切り替える",
                'H' => "ドライブ H: の最後の場所へ切り替える",
                'I' => "ドライブ I: の最後の場所へ切り替える",
                'J' => "ドライブ J: の最後の場所へ切り替える",
                'K' => "ドライブ K: の最後の場所へ切り替える",
                'L' => "ドライブ L: の最後の場所へ切り替える",
                'M' => "ドライブ M: の最後の場所へ切り替える",
                'N' => "ドライブ N: の最後の場所へ切り替える",
                'O' => "ドライブ O: の最後の場所へ切り替える",
                'P' => "ドライブ P: の最後の場所へ切り替える",
                'Q' => "ドライブ Q: の最後の場所へ切り替える",
                'R' => "ドライブ R: の最後の場所へ切り替える",
                'S' => "ドライブ S: の最後の場所へ切り替える",
                'T' => "ドライブ T: の最後の場所へ切り替える",
                'U' => "ドライブ U: の最後の場所へ切り替える",
                'V' => "ドライブ V: の最後の場所へ切り替える",
                'W' => "ドライブ W: の最後の場所へ切り替える",
                'X' => "ドライブ X: の最後の場所へ切り替える",
                'Y' => "ドライブ Y: の最後の場所へ切り替える",
                'Z' => "ドライブ Z: の最後の場所へ切り替える",
                _ => unreachable!("drive letter is constrained to C..=Z"),
            };
        }
        if let Some(slot) = self.pinned_tag_slot_number() {
            return match slot {
                1 => "ピン留めタグ1を付与/解除する",
                2 => "ピン留めタグ2を付与/解除する",
                3 => "ピン留めタグ3を付与/解除する",
                4 => "ピン留めタグ4を付与/解除する",
                5 => "ピン留めタグ5を付与/解除する",
                6 => "ピン留めタグ6を付与/解除する",
                7 => "ピン留めタグ7を付与/解除する",
                8 => "ピン留めタグ8を付与/解除する",
                9 => "ピン留めタグ9を付与/解除する",
                10 => "ピン留めタグ10を付与/解除する",
                11 => "ピン留めタグ11を付与/解除する",
                12 => "ピン留めタグ12を付与/解除する",
                13 => "ピン留めタグ13を付与/解除する",
                14 => "ピン留めタグ14を付与/解除する",
                15 => "ピン留めタグ15を付与/解除する",
                16 => "ピン留めタグ16を付与/解除する",
                17 => "ピン留めタグ17を付与/解除する",
                18 => "ピン留めタグ18を付与/解除する",
                19 => "ピン留めタグ19を付与/解除する",
                20 => "ピン留めタグ20を付与/解除する",
                _ => unreachable!("pinned tag slot is constrained to 1..=20"),
            };
        }
        if let Some(slot) = self.external_tool_slot_number() {
            return match slot {
                1 => "外部ツール1を起動する",
                2 => "外部ツール2を起動する",
                3 => "外部ツール3を起動する",
                4 => "外部ツール4を起動する",
                5 => "外部ツール5を起動する",
                6 => "外部ツール6を起動する",
                7 => "外部ツール7を起動する",
                8 => "外部ツール8を起動する",
                9 => "外部ツール9を起動する",
                10 => "外部ツール10を起動する",
                _ => unreachable!("external tool slot is constrained to 1..=10"),
            };
        }
        match self {
            GlobalLocalSearch => "現在地の一覧を絞り込み検索する",
            GlobalFavSearch => "お気に入りフォルダを横断検索する",
            GlobalMetadataSearch => "全フォルダのメタデータを検索する",
            GlobalEverythingSearch => "Everything でファイル名を検索する",
            GlobalOpenFolder => "フォルダを開くダイアログを表示する",
            ToggleDetachedViewerMode => "画像・動画ビューアの別ウィンドウモードを切り替える",
            ToggleAlwaysOnTop => "常に最前面を切り替える",
            ViewCvdSimToggle => "色覚シミュレーションを切り替える",
            ViewCvdSimCycle => "色覚シミュレーションの型を順に切り替える",
            ViewCvdSimProtan => "色覚シミュレーションの1 型を切り替える",
            ViewCvdSimDeutan => "色覚シミュレーションの2 型を切り替える",
            ViewCvdSimTritan => "色覚シミュレーションの3 型を切り替える",
            ViewCvdSimAchromat => "色覚シミュレーションの1 色覚を切り替える",
            ToggleOtherMediaPlayback => "音楽・動画の再生 / 一時停止 (別ウィンドウも)",
            ClearVideoMediaMemory => "再生位置・視聴済み記録と音声トラックの選択をすべてクリア",
            ClearBookResumePositions => "本の読書位置をすべてクリア",
            UndoLastAction => "直前の操作を元に戻す",
            HelpShowContextShortcuts => "現在のコンテキストで使えるショートカット一覧を表示する",
            ScriptSlot1 => "スクリプト操作 1",
            ScriptSlot2 => "スクリプト操作 2",
            ScriptSlot3 => "スクリプト操作 3",
            ScriptSlot4 => "スクリプト操作 4",
            ScriptSlot5 => "スクリプト操作 5",
            ScriptSlot6 => "スクリプト操作 6",
            ScriptSlot7 => "スクリプト操作 7",
            ScriptSlot8 => "スクリプト操作 8",
            ScriptSlot9 => "スクリプト操作 9",
            ScriptSlot10 => "スクリプト操作 10",
            ScriptSlot11 => "スクリプト操作 11",
            ScriptSlot12 => "スクリプト操作 12",
            ScriptSlot13 => "スクリプト操作 13",
            ScriptSlot14 => "スクリプト操作 14",
            ScriptSlot15 => "スクリプト操作 15",
            ScriptSlot16 => "スクリプト操作 16",
            ScriptSlot17 => "スクリプト操作 17",
            ScriptSlot18 => "スクリプト操作 18",
            ScriptSlot19 => "スクリプト操作 19",
            ScriptSlot20 => "スクリプト操作 20",
            GridScriptSlot1 => "スクリプト操作 1",
            GridScriptSlot2 => "スクリプト操作 2",
            GridScriptSlot3 => "スクリプト操作 3",
            GridScriptSlot4 => "スクリプト操作 4",
            GridScriptSlot5 => "スクリプト操作 5",
            GridScriptSlot6 => "スクリプト操作 6",
            GridScriptSlot7 => "スクリプト操作 7",
            GridScriptSlot8 => "スクリプト操作 8",
            GridScriptSlot9 => "スクリプト操作 9",
            GridScriptSlot10 => "スクリプト操作 10",
            GridScriptSlot11 => "スクリプト操作 11",
            GridScriptSlot12 => "スクリプト操作 12",
            GridScriptSlot13 => "スクリプト操作 13",
            GridScriptSlot14 => "スクリプト操作 14",
            GridScriptSlot15 => "スクリプト操作 15",
            GridScriptSlot16 => "スクリプト操作 16",
            GridScriptSlot17 => "スクリプト操作 17",
            GridScriptSlot18 => "スクリプト操作 18",
            GridScriptSlot19 => "スクリプト操作 19",
            GridScriptSlot20 => "スクリプト操作 20",
            FsImageScriptSlot1 => "スクリプト操作 1",
            FsImageScriptSlot2 => "スクリプト操作 2",
            FsImageScriptSlot3 => "スクリプト操作 3",
            FsImageScriptSlot4 => "スクリプト操作 4",
            FsImageScriptSlot5 => "スクリプト操作 5",
            FsImageScriptSlot6 => "スクリプト操作 6",
            FsImageScriptSlot7 => "スクリプト操作 7",
            FsImageScriptSlot8 => "スクリプト操作 8",
            FsImageScriptSlot9 => "スクリプト操作 9",
            FsImageScriptSlot10 => "スクリプト操作 10",
            FsImageScriptSlot11 => "スクリプト操作 11",
            FsImageScriptSlot12 => "スクリプト操作 12",
            FsImageScriptSlot13 => "スクリプト操作 13",
            FsImageScriptSlot14 => "スクリプト操作 14",
            FsImageScriptSlot15 => "スクリプト操作 15",
            FsImageScriptSlot16 => "スクリプト操作 16",
            FsImageScriptSlot17 => "スクリプト操作 17",
            FsImageScriptSlot18 => "スクリプト操作 18",
            FsImageScriptSlot19 => "スクリプト操作 19",
            FsImageScriptSlot20 => "スクリプト操作 20",
            FsVideoScriptSlot1 => "スクリプト操作 1",
            FsVideoScriptSlot2 => "スクリプト操作 2",
            FsVideoScriptSlot3 => "スクリプト操作 3",
            FsVideoScriptSlot4 => "スクリプト操作 4",
            FsVideoScriptSlot5 => "スクリプト操作 5",
            FsVideoScriptSlot6 => "スクリプト操作 6",
            FsVideoScriptSlot7 => "スクリプト操作 7",
            FsVideoScriptSlot8 => "スクリプト操作 8",
            FsVideoScriptSlot9 => "スクリプト操作 9",
            FsVideoScriptSlot10 => "スクリプト操作 10",
            FsVideoScriptSlot11 => "スクリプト操作 11",
            FsVideoScriptSlot12 => "スクリプト操作 12",
            FsVideoScriptSlot13 => "スクリプト操作 13",
            FsVideoScriptSlot14 => "スクリプト操作 14",
            FsVideoScriptSlot15 => "スクリプト操作 15",
            FsVideoScriptSlot16 => "スクリプト操作 16",
            FsVideoScriptSlot17 => "スクリプト操作 17",
            FsVideoScriptSlot18 => "スクリプト操作 18",
            FsVideoScriptSlot19 => "スクリプト操作 19",
            FsVideoScriptSlot20 => "スクリプト操作 20",
            GridFavoritePrev => "前のお気に入りへ移動する",
            GridFavoriteNext => "次のお気に入りへ移動する",
            GridManageFavorites => "お気に入りの管理を開く",
            GridBookPrev => "前の本を開く",
            GridBookNext => "次の本を開く",
            GridOpenActiveBook => "追加先の本を開く",
            GridManageBooks => "製本の管理を開く",
            GridCollectionPrev => "前のコレクションを開く",
            GridCollectionNext => "次のコレクションを開く",
            GridOpenCollectionTarget => "追加先のコレクションを開く",
            GridManageCollections => "コレクションの管理を開く",
            GridOpenCurrentDriveRoot => "現在位置のルートディレクトリを開く",
            GridOpenFavorite1
            | GridOpenFavorite2
            | GridOpenFavorite3
            | GridOpenFavorite4
            | GridOpenFavorite5
            | GridOpenFavorite6
            | GridOpenFavorite7
            | GridOpenFavorite8
            | GridOpenFavorite9
            | GridOpenFavorite10
            | GridOpenFavorite11
            | GridOpenFavorite12
            | GridOpenFavorite13
            | GridOpenFavorite14
            | GridOpenFavorite15
            | GridOpenFavorite16
            | GridOpenFavorite17
            | GridOpenFavorite18
            | GridOpenFavorite19
            | GridOpenFavorite20
            | GridOpenBook1
            | GridOpenBook2
            | GridOpenBook3
            | GridOpenBook4
            | GridOpenBook5
            | GridOpenBook6
            | GridOpenBook7
            | GridOpenBook8
            | GridOpenBook9
            | GridOpenBook10
            | GridOpenBook11
            | GridOpenBook12
            | GridOpenBook13
            | GridOpenBook14
            | GridOpenBook15
            | GridOpenBook16
            | GridOpenBook17
            | GridOpenBook18
            | GridOpenBook19
            | GridOpenBook20
            | GridOpenCollection1
            | GridOpenCollection2
            | GridOpenCollection3
            | GridOpenCollection4
            | GridOpenCollection5
            | GridOpenCollection6
            | GridOpenCollection7
            | GridOpenCollection8
            | GridOpenCollection9
            | GridOpenCollection10
            | GridOpenCollection11
            | GridOpenCollection12
            | GridOpenCollection13
            | GridOpenCollection14
            | GridOpenCollection15
            | GridOpenCollection16
            | GridOpenCollection17
            | GridOpenCollection18
            | GridOpenCollection19
            | GridOpenCollection20
            | GridOpenDriveC
            | GridOpenDriveD
            | GridOpenDriveE
            | GridOpenDriveF
            | GridOpenDriveG
            | GridOpenDriveH
            | GridOpenDriveI
            | GridOpenDriveJ
            | GridOpenDriveK
            | GridOpenDriveL
            | GridOpenDriveM
            | GridOpenDriveN
            | GridOpenDriveO
            | GridOpenDriveP
            | GridOpenDriveQ
            | GridOpenDriveR
            | GridOpenDriveS
            | GridOpenDriveT
            | GridOpenDriveU
            | GridOpenDriveV
            | GridOpenDriveW
            | GridOpenDriveX
            | GridOpenDriveY
            | GridOpenDriveZ
            | GridSwitchDriveC
            | GridSwitchDriveD
            | GridSwitchDriveE
            | GridSwitchDriveF
            | GridSwitchDriveG
            | GridSwitchDriveH
            | GridSwitchDriveI
            | GridSwitchDriveJ
            | GridSwitchDriveK
            | GridSwitchDriveL
            | GridSwitchDriveM
            | GridSwitchDriveN
            | GridSwitchDriveO
            | GridSwitchDriveP
            | GridSwitchDriveQ
            | GridSwitchDriveR
            | GridSwitchDriveS
            | GridSwitchDriveT
            | GridSwitchDriveU
            | GridSwitchDriveV
            | GridSwitchDriveW
            | GridSwitchDriveX
            | GridSwitchDriveY
            | GridSwitchDriveZ
            | GridTogglePinnedTag1
            | GridTogglePinnedTag2
            | GridTogglePinnedTag3
            | GridTogglePinnedTag4
            | GridTogglePinnedTag5
            | GridTogglePinnedTag6
            | GridTogglePinnedTag7
            | GridTogglePinnedTag8
            | GridTogglePinnedTag9
            | GridTogglePinnedTag10
            | GridTogglePinnedTag11
            | GridTogglePinnedTag12
            | GridTogglePinnedTag13
            | GridTogglePinnedTag14
            | GridTogglePinnedTag15
            | GridTogglePinnedTag16
            | GridTogglePinnedTag17
            | GridTogglePinnedTag18
            | GridTogglePinnedTag19
            | GridTogglePinnedTag20
            | ExternalTool1
            | ExternalTool2
            | ExternalTool3
            | ExternalTool4
            | ExternalTool5
            | ExternalTool6
            | ExternalTool7
            | ExternalTool8
            | ExternalTool9
            | ExternalTool10 => {
                unreachable!("handled by compact slot helpers")
            }
            GridOpenLocationDriveList => "ドライブ一覧を開く",
            GridOpenLocationReadingHistory => "閲覧履歴を開く",
            GridOpenLocationRating1 => "★1一覧を開く",
            GridOpenLocationRating2 => "★2一覧を開く",
            GridOpenLocationRating3 => "★3一覧を開く",
            GridOpenLocationRating4 => "★4一覧を開く",
            GridOpenLocationRating5 => "★5一覧を開く",
            GridOpenLocationBooksRoot => "本棚フォルダを開く",
            GridOpenLocationDesktop => "デスクトップを開く",
            GridOpenLocationPictures => "ピクチャを開く",
            GridOpenLocationDownloads => "ダウンロードを開く",
            GridClearRecentFolders => "最近開いたフォルダ履歴をクリアする",
            GridClearSearchInputHistory => "検索欄の入力履歴をすべて消去",
            GridClearReadingHistory => "閲覧履歴をすべてクリア",
            GridClearQuickFolderSlots => "A/B の記憶した場所と一覧位置をクリアする",
            ExternalToolPicker => "登録済みの外部ツールを選んで起動する",
            ExternalToolForContainer => "現在のフォルダー / 本を外部ツールで開く",
            GridSelectAll => "表示中のチェック可能な項目をすべてチェックする",
            GridDeselect => "チェックをすべて解除する",
            GridCutFiles => "選択中またはチェック済みの実ファイル/実フォルダを切り取る",
            GridCopyFiles => "選択中またはチェック済みの実ファイル/実フォルダをコピーする",
            GridCopyPath => "パスをコピー。チェックがないスタックでは代表画像のパスをコピー",
            GridCopyFileName => "ファイル名をコピー。チェックがないPDFのページではページ名をコピー",
            GridSearchNameEverything => "名前で検索: Everything で探す",
            GridSearchNameMetadata => "名前で検索: アイテム検索で探す",
            GridSearchNameLocal => "名前で検索: この場所で絞り込む",
            GridUseNamePart => "名前の一部を使う",
            GridHelpAskManual => crate::help_ask::MENU_LABEL,
            GridCopyImage => "画像をクリップボードにコピー",
            GridCopyEditedImage => "編集を反映した画像をコピー",
            GridOpenFolderInExplorer => "このフォルダをエクスプローラで開く",
            GridJumpToFolder => "フォルダに移動",
            GridJumpToBookFolder => "この本のフォルダに移動",
            GridMinimizeWindow => "ウィンドウ最小化",
            GridCloseMainWindow => "メインウィンドウを閉じる",
            GridQuitApplication => "アプリを終了する",
            GridToggleSnapshotLock => "★固定",
            GridScrollTop => "一覧の先頭へスクロール",
            GridScrollBottom => "一覧の末尾へスクロール",
            GridOpenFavoritePicker => "お気に入りを選ぶ",
            GridCopyEditBundle => "編集内容をコピー",
            GridPasteEditBundle => "編集内容を貼り付け",
            GridRefBoardPlaceImage => "付箋にする",
            GridOrganizeFiles => "選択中またはチェック済みの実ファイル/実フォルダの整理先を選ぶ",
            GridToggleCheck => "選択中の項目のチェックを切り替える",
            GridDelete => {
                "通常一覧では実ファイル/実フォルダを削除し、コレクション直下では参照登録を外す"
            }
            GridRename => "選択中の実ファイル/実フォルダの名前を変更する",
            GridReload => "現在の一覧を最新の情報に更新する",
            GridOpenSelected => "選択中の項目を開く",
            GridOpenSelectedAsPage => {
                "選択中の ZIP/PDF/対応アーカイブをページで開く（フル機能ウィンドウ）"
            }
            GridOpenSelectedAsList => "選択中の ZIP/PDF/対応アーカイブを一覧で開く",
            GridOpenExternalPlayer => "選択中の動画を外部プレイヤーで開く",
            GridParentFolder => "親フォルダへ移動する",
            GridPhysicalParentFolder => "実際の親フォルダへ移動する",
            GridHistoryBack => "フォルダ履歴を戻る",
            GridHistoryForward => "フォルダ履歴を進む",
            GridMoveFirst => "先頭の項目へ移動する",
            GridMoveLast => "末尾の項目へ移動する",
            GridPagePrev => "1ページ分前へ移動する",
            GridPageNext => "1ページ分先へ移動する",
            GridTreeFolderPrev => "ツリー順で前のフォルダへ移動する",
            GridTreeFolderNext => "ツリー順で次のフォルダへ移動する",
            GridSiblingFolderPrev => "前の兄弟フォルダへ移動する",
            GridSiblingFolderNext => "次の兄弟フォルダへ移動する",
            GridToggleMaximize => "メインウィンドウを最大化/復元する",
            GridToggleFolderTreePane => "フォルダツリーペインの表示を切り替える",
            GridToggleStackMode => "スタック表示を切り替える",
            GridEnterFolderManualOrder => "手動順に切り替え",
            GridConvertEpubToPdf => "選択中の EPUB を PDF ファイルに変換する",
            GridTagApply => "タグを付ける/外すダイアログを開く",
            GridTagView => "タグビューを開く",
            GridRotateCw => "選択中の画像を右に90度回転する",
            GridRotateCcw => "選択中の画像を左に90度回転する",
            GridPin => "選択中の項目を代表サムネイルに固定または解除する",
            GridComparePin => "選択中の画像を比較スロットに固定または解除する",
            GridAddToActiveBook => "選択中またはチェック済みのページを追加先の本へ追加する",
            GridAddToCollectionTarget => {
                "選択中またはチェック済みの実項目を追加先のコレクションへ追加する"
            }
            GridExportSelection => "選択中またはチェック済みの画像をまとめて書き出す",
            GridCombineSelection => "画像を結合...",
            GridFlipbook => "パラパラ再生...",
            GridCombineReopen => "結合をやり直す...",
            GridColumnCount1 => "サムネイル列数を1列にする",
            GridColumnCount2 => "サムネイル列数を2列にする",
            GridColumnCount3 => "サムネイル列数を3列にする",
            GridColumnCount4 => "サムネイル列数を4列にする",
            GridColumnCount5 => "サムネイル列数を5列にする",
            GridColumnCount6 => "サムネイル列数を6列にする",
            GridColumnCount7 => "サムネイル列数を7列にする",
            GridColumnCount8 => "サムネイル列数を8列にする",
            GridColumnCount9 => "サムネイル列数を9列にする",
            GridColumnCount10 => "サムネイル列数を10列にする",
            GridColumnCount11 => "サムネイル列数を11列にする",
            GridColumnCount12 => "サムネイル列数を12列にする",
            GridColumnCount13 => "サムネイル列数を13列にする",
            GridColumnCount14 => "サムネイル列数を14列にする",
            GridColumnCount15 => "サムネイル列数を15列にする",
            GridColumnCount16 => "サムネイル列数を16列にする",
            GridColumnCount17 => "サムネイル列数を17列にする",
            GridColumnCount18 => "サムネイル列数を18列にする",
            GridColumnCount19 => "サムネイル列数を19列にする",
            GridColumnCount20 => "サムネイル列数を20列にする",
            GridToggleDetailsView => "サムネイル一覧と詳細一覧を切り替える",
            GridOpenPreferences => "環境設定を開く",
            GridOpenOperationCustomize => "操作カスタマイズを開く",
            GridAdjustSlot1 => "補正プリセットスロット1を適用する",
            GridAdjustSlot2 => "補正プリセットスロット2を適用する",
            GridAdjustSlot3 => "補正プリセットスロット3を適用する",
            GridAdjustSlot4 => "補正プリセットスロット4を適用する",
            GridAdjustSlot5 => "補正プリセットスロット5を適用する",
            GridAdjustSlot6 => "補正プリセットスロット6を適用する",
            GridAdjustSlot7 => "補正プリセットスロット7を適用する",
            GridAdjustSlot8 => "補正プリセットスロット8を適用する",
            GridAdjustSlot9 => "補正プリセットスロット9を適用する",
            GridAdjustSlot10 => "補正プリセットスロット10を適用する",
            GridClearAdjust => "選択中の画像の補正を解除する",
            GridApplyErase1 => "消しゴムマスクスロット1を選択中またはチェック済み画像に適用する",
            GridApplyErase2 => "消しゴムマスクスロット2を選択中またはチェック済み画像に適用する",
            GridApplyConceal1 => "隠蔽マスクスロット1を選択中またはチェック済み画像に適用する",
            GridApplyConceal2 => "隠蔽マスクスロット2を選択中またはチェック済み画像に適用する",
            GridDeleteEraseMask => "選択中またはチェック済み画像の消しゴムマスクを削除する",
            GridDeleteConcealMask => "選択中またはチェック済み画像の隠蔽マスクを削除する",
            FsToggleMetadata => "左右パネルの表示モードを切り替える",
            FsOpenFolderInExplorer => "このフォルダをエクスプローラで開く",
            FsMinimizeWindow => "ウィンドウ最小化",
            FsQuitApplication => "アプリを終了する",
            FsOpenFavoritePicker => "お気に入りを選ぶ",
            FsZoomModeToggle => "全画面ズームモード",
            FsPageOverviewToggle => "ページ一覧の表示切替",
            FsPageOverviewConfirm => "ページ一覧で選択したページへ移動する",
            FsPageOverviewPagePrev => "ページ一覧を前の画面へ送る",
            FsPageOverviewPageNext => "ページ一覧を次の画面へ送る",
            FsPageOverviewFirst => "ページ一覧の先頭へ移動する",
            FsPageOverviewLast => "ページ一覧の末尾へ移動する",
            FsPageOverviewColumnsLess => "ページ一覧の列数を減らす",
            FsPageOverviewColumnsMore => "ページ一覧の列数を増やす",
            FsClose => "画像フルスクリーンを閉じる",
            FsBackToList => "フルスクリーンを閉じて一覧へ戻る",
            FsToggleWindowMode => "ウィンドウ表示と全画面表示を切り替える",
            FsDisplayMirrorToggle => "画像・動画を左右反転して表示する",
            FsJumpFirst => "先頭の項目へ移動する",
            FsJumpLast => "末尾の項目へ移動する",
            FsCtrlNavPrev => "前のフォルダまたは検索結果へ移動する",
            FsCtrlNavNext => "次のフォルダまたは検索結果へ移動する",
            FsListOrderPrev => "一覧の表示順で前の本を開く",
            FsListOrderNext => "一覧の表示順で次の本を開く",
            FsSiblingPrev => "前の兄弟フォルダへ移動する",
            FsSiblingNext => "次の兄弟フォルダへ移動する",
            FsSiblingPrevLast => "前の兄弟フォルダを末尾から開く",
            FsListOrderPrevLast => "一覧の表示順で前の本を末尾から開く",
            FsPagePrev => "前のページへ移動する",
            FsPageNext => "次のページへ移動する",
            FsFixedJumpPrev => "設定した量だけ前へジャンプする (右→左読みで反転)",
            FsFixedJumpNext => "設定した量だけ先へジャンプする (右→左読みで反転)",
            FsFixedJumpPrevNoRtl => "設定した量だけ前へジャンプする (右→左読みで反転しない)",
            FsFixedJumpNextNoRtl => "設定した量だけ先へジャンプする (右→左読みで反転しない)",
            FsPageJumpBackSmall => "画像を複数ページ戻す (小、右→左読みで反転しない)",
            FsPageJumpForwardSmall => "画像を複数ページ進める (小、右→左読みで反転しない)",
            FsPageJumpBackMedium => "画像を複数ページ戻す (中、右→左読みで反転しない)",
            FsPageJumpForwardMedium => "画像を複数ページ進める (中、右→左読みで反転しない)",
            FsPageJumpBackLarge => "画像を複数ページ戻す (大、右→左読みで反転しない)",
            FsPageJumpForwardLarge => "画像を複数ページ進める (大、右→左読みで反転しない)",
            FsStackJumpPrev => "前のスタックの先頭画像へジャンプする",
            FsStackJumpNext => "次のスタックの先頭画像へジャンプする",
            RatingItem1 => "星1を付ける（アイテム）",
            RatingItem2 => "星2を付ける（アイテム）",
            RatingItem3 => "星3を付ける（アイテム）",
            RatingItem4 => "星4を付ける（アイテム）",
            RatingItem5 => "星5を付ける（アイテム）",
            RatingItemClear => "レーティングを解除する（アイテム）",
            RatingItemStepUp => "評価を1段階上げる（アイテム）",
            RatingItemStepDown => "評価を1段階下げる（アイテム）",
            RatingContainer1 => "星1を付ける（コンテナ）",
            RatingContainer2 => "星2を付ける（コンテナ）",
            RatingContainer3 => "星3を付ける（コンテナ）",
            RatingContainer4 => "星4を付ける（コンテナ）",
            RatingContainer5 => "星5を付ける（コンテナ）",
            RatingContainerClear => "レーティングを解除する（コンテナ）",
            RatingContainerStepUp => "評価を1段階上げる（コンテナ）",
            RatingContainerStepDown => "評価を1段階下げる（コンテナ）",
            RatingBookPreferred1 => "星1を付ける（本を優先）",
            RatingBookPreferred2 => "星2を付ける（本を優先）",
            RatingBookPreferred3 => "星3を付ける（本を優先）",
            RatingBookPreferred4 => "星4を付ける（本を優先）",
            RatingBookPreferred5 => "星5を付ける（本を優先）",
            RatingBookPreferredClear => "レーティングを解除する（本を優先）",
            RatingBookPreferredStepUp => "評価を1段階上げる（本を優先）",
            RatingBookPreferredStepDown => "評価を1段階下げる（本を優先）",
            FsContinuousScrollForward => "連結表示中に次の画面分へスクロールする",
            FsContinuousScrollBack => "連結表示中に前の画面分へスクロールする",
            FsSpreadShiftLeft => "見開き表示を左方向へ1ページずらす",
            FsSpreadShiftRight => "見開き表示を右方向へ1ページずらす",
            FsSpreadShiftPrev => "見開き表示を前のページ方向へ1ページずらす",
            FsSpreadShiftNext => "見開き表示を次のページ方向へ1ページずらす",
            FsSpreadStepPrev => "見開きのまま 1 ページ戻る",
            FsSpreadStepNext => "見開きのまま 1 ページ進む",
            FsTogglePageAfterCoverAlone => "表紙の次のページを単独で表示",
            FsToggleLastPageAlone => "最終ページを単独で表示",
            FsSlideshow => "スライドショーの再生または停止を切り替える",
            FsSeekStripToggle => "画像フルスクリーンのサムネイル列表示を切り替える",
            FsSpaceCheck => "現在の画像のチェックを切り替える。スライドショー中は停止する",
            FsCapture => "現在の表示画像をキャプチャ保存する",
            FsAddToActiveBook => "現在のページを追加先の本へ追加する",
            FsAddToCollectionTarget => "現在の実画像を追加先のコレクションへ追加する",
            FsExport => "現在の表示結果を別ファイルへ書き出す",
            FsCopyEditedImage => "編集を反映した画像をコピー",
            FsCopyEditBundle => "編集内容をコピー",
            FsPasteEditBundle => "編集内容を貼り付け",
            FsRefBoardPlaceImage => "付箋にする",
            FsCopyFiles => "表示中の実ファイルをコピーする",
            FsCopyPath => "パスをコピー",
            FsCopyFileName => "ファイル名をコピー。PDFのページではページ名をコピー",
            FsCopyImage => "画像をクリップボードにコピー",
            FsCopyExif => "EXIF をテキストでコピー",
            FsCompareToggle => "現在の画像を比較スロットに固定または解除する",
            FsCompareCycle => "比較スロットのピン画像と現在画像を切り替えて表示する",
            FsCompareWipe => "ワイプ比較を切り替える",
            FsCompareDiff => "差分比較を切り替える",
            FsRotateCw => "現在の画像を右に90度回転する",
            FsRotateCcw => "現在の画像を左に90度回転する",
            FsImageAnalysis => "画像分析モードを開く",
            FsScrubZoomHold => "押しながら左右ドラッグで拡大・縮小する",
            FsZoomMode => "全画面ズームモード (押している間ズーム範囲を指定)",
            FsPanorama => "360度表示または通常動画の拡大表示を切り替える",
            FsPanoramaProjection => "360度パノラマの投影方式を切り替える",
            FsResetView => "移動・ズーム・自由回転を元に戻す",
            FsDepthParallax => "3D 写真の表示を切り替える",
            FsFisheyeIn => "魚眼で寄る",
            FsFisheyeOut => "魚眼で離れる",
            FsPlaneTiltReset => "写真の板の傾きを戻す",
            FsNavigatorToggle => "ナビゲータの表示を切り替える",
            FsPageTurnAnimationToggle => "ページめくりアニメーションを切り替える",
            FsNavigatorHold => "押している間だけナビゲータを表示する",
            FsPixelGrid => "ピクセルグリッド表示を切り替える",
            FsLoupeLockToggle => "ルーペの固定表示を切り替える",
            FsLoupeHold => "押している間だけルーペを表示する",
            FsOriginalPreviewHold => "押している間だけ元画像を表示する",
            FsEraseMode => "消しゴムモードを開始または確定する",
            FsLocalAdjustMode => "補正レイヤーモードを開始する",
            FsConcealMode => "隠蔽加工モードを開始または終了する",
            FsTextMode => "テキスト注釈モードを開始または終了する",
            FsSnsSplitMode => "SNS 分割モードを開始する",
            FsBookBookmark => "現在の本のページにブックマークを追加する",
            FsBgCycle => "透過背景色を切り替える",
            FsPin => "現在の項目を代表サムネイルに固定または解除する",
            FsSpreadSingle => "単ページ表示に切り替える",
            FsViewSpread => "本の読む方向で見開き表示に切り替える",
            FsViewLandscapeSplit => "本の読む方向で横長ページを分割表示する",
            FsSpreadLtr => "左開き見開き表示に切り替える",
            FsSpreadLtrCover => "左開き表紙単独の見開き表示に切り替える",
            FsSpreadRtl => "右開き見開き表示に切り替える",
            FsSpreadRtlCover => "右開き表紙単独の見開き表示に切り替える",
            FsSpreadSplitLtr => "横長ページを左半分から順に分割表示する",
            FsSpreadSplitRtl => "横長ページを右半分から順に分割表示する",
            FsReadingFlowCycle => "ページ単位/縦連結/横連結を切り替える",
            FsReadingDirectionToggle => "横方向の読み進み方向を切り替える",
            FsFitModeCycle => "ズーム/フィット方式を切り替える",
            FsZoomIn => "画像を拡大する",
            FsZoomOut => "画像を縮小する",
            FsPageNScrollNext => "ページ内を指定の順 (N 字 / Z 字) で次へ読み進める",
            FsPageNScrollPrev => "ページ内を指定の順 (N 字 / Z 字) で前へ戻る",
            FsPageScrollUp => "ページ内を上へスクロールする",
            FsPageScrollDown => "ページ内を下へスクロールする",
            FsPageScrollLeft => "ページ内を左へスクロールする",
            FsPageScrollRight => "ページ内を右へスクロールする",
            FsPageScrollOrTurnNext => "順にスクロールし、端でもう一度押すと次のページへ送る",
            FsPageScrollOrTurnPrev => "逆順にスクロールし、端でもう一度押すと前のページへ送る",
            FsAiModelNext => "AIモデルを次へ切り替える",
            FsAiModelPrev => "AIモデルを前へ切り替える",
            FsAiModelReset => "AIモデルを標準に戻す",
            FsMangaScopeCycle => "白黒漫画モデルの適用範囲を切り替える",
            FsMangaScaleCycle => "白黒漫画モデルの倍率を切り替える",
            FsAiModelAuto => "AIモデルを自動（画像タイプ判別）にする",
            FsAiModelRealEsrganX4Plus => "AIモデルを写真・CG（ノイズ除去強）にする",
            FsAiModelRealEsrganAnime6B => "AIモデルをイラスト・アニメにする",
            FsAiModelRealCugan4x => "AIモデルを漫画（トーン保持）にする",
            FsAiModelNmkdSiax4x => "AIモデルを写真（質感保持）にする",
            FsAiModelRealEsrGeneralV3 => "AIモデルを高速汎用にする",
            FsDenoiseCycle => "デノイズ設定を切り替える",
            FsPostFilterNext => "ポストフィルタを次へ切り替える",
            FsPostFilterPrev => "ポストフィルタを前へ切り替える",
            FsPostFilterReset => "ポストフィルタを標準に戻す",
            FsPostFilterNearest => "ポストフィルタをニアレスト（補間なし）にする",
            FsPostFilterUpscaleSharp => "ポストフィルタをシャープ拡大にする",
            FsPostFilterUpscaleAnime => "ポストフィルタをアニメ塗り拡大にする",
            FsPostFilterUpscalePixelArt => "ポストフィルタをドット絵拡大にする",
            FsPostFilterCrtSimple => "ポストフィルタをCRT シンプル（控えめ）にする",
            FsPostFilterCrtFull => "ポストフィルタをCRT フル（歪み+強グロー）にする",
            FsPostFilterCrtArcade => "ポストフィルタをCRT アーケード（高コントラスト）にする",
            FsPostFilterDither1bit => "ポストフィルタを1bit ディザにする",
            FsPostFilterGameBoy => "ポストフィルタをGameBoy（緑4階調）にする",
            FsPostFilterPc98 => "ポストフィルタをPC-98（16色・適応）にする",
            FsPostFilterGameGear => "ポストフィルタをゲームギア（32色・12bit）にする",
            FsPostFilterFamicom => "ポストフィルタをファミコン（52色・固定）にする",
            FsPostFilterMegaDrive => "ポストフィルタをメガドライブ（61色・9bit）にする",
            FsPostFilterMsx2Plus => "ポストフィルタをMSX2+（256色・GRB）にする",
            FsPostFilterSfc => "ポストフィルタをスーパーファミコン（256色・15bit）にする",
            FsPostFilterComboFamicomCrt => "ポストフィルタをCRT × ファミコンにする",
            FsPostFilterComboPc98Crt => "ポストフィルタをCRT × PC-98にする",
            FsPostFilterComboMsx2PlusCrt => "ポストフィルタをCRT × MSX2+にする",
            FsPostFilterComboMegaDriveCrt => "ポストフィルタをCRT × メガドライブにする",
            FsPostFilterComboSfcCrt => "ポストフィルタをCRT × スーパーファミコンにする",
            FsPostFilterSepia => "ポストフィルタをセピアにする",
            FsPostFilterMonoNeutral => "ポストフィルタをモノクロ（ニュートラル）にする",
            FsPostFilterMonoCool => "ポストフィルタをモノクロ（冷調）にする",
            FsPostFilterMonoWarm => "ポストフィルタをモノクロ（暖調）にする",
            FsPostFilterWarmTone => "ポストフィルタを暖色調にする",
            FsPostFilterCoolTone => "ポストフィルタを寒色調にする",
            FsPostFilterTealOrange => "ポストフィルタをTeal & Orange（シネマ調）にする",
            FsPostFilterKodakPortra => "ポストフィルタをKodak Portra 風にする",
            FsPostFilterFujiVelvia => "ポストフィルタをFuji Velvia 風にする",
            FsPostFilterBleachBypass => "ポストフィルタをブリーチバイパスにする",
            FsPostFilterCrossProcess => "ポストフィルタをクロスプロセスにする",
            FsPostFilterVintage => "ポストフィルタをビンテージ / 褪色にする",
            FsPostFilterFilmGrain => "ポストフィルタをフィルムグレインにする",
            FsPostFilterVignette => "ポストフィルタをビネット（周辺減光）にする",
            FsPostFilterLightLeak => "ポストフィルタをライトリークにする",
            FsPostFilterSoftFocus => "ポストフィルタをソフトフォーカスにする",
            FsPostFilterHalftone => "ポストフィルタをハーフトーン（漫画風）にする",
            FsPostFilterOilPaint => "ポストフィルタをオイルペイント風にする",
            FsPostFilterSketch => "ポストフィルタをスケッチ風にする",
            FsPostFilterPseudoColor4 => "カラー化を4色刷り（従来互換）にする",
            FsPostFilterPseudoColorSkin => "カラー化を肌色（従来互換）にする",
            FsPostFilterSharpen => "ポストフィルタをシャープ化にする",
            FsAdjustSlot1 => "補正プリセットスロット1を適用する",
            FsAdjustSlot2 => "補正プリセットスロット2を適用する",
            FsAdjustSlot3 => "補正プリセットスロット3を適用する",
            FsAdjustSlot4 => "補正プリセットスロット4を適用する",
            FsAdjustSlot5 => "補正プリセットスロット5を適用する",
            FsAdjustSlot6 => "補正プリセットスロット6を適用する",
            FsAdjustSlot7 => "補正プリセットスロット7を適用する",
            FsAdjustSlot8 => "補正プリセットスロット8を適用する",
            FsAdjustSlot9 => "補正プリセットスロット9を適用する",
            FsAdjustSlot10 => "補正プリセットスロット10を適用する",
            FsAdjustSlotDefault1 => "補正プリセットスロット1を標準設定へ読み込む",
            FsAdjustSlotDefault2 => "補正プリセットスロット2を標準設定へ読み込む",
            FsAdjustSlotDefault3 => "補正プリセットスロット3を標準設定へ読み込む",
            FsAdjustSlotDefault4 => "補正プリセットスロット4を標準設定へ読み込む",
            FsAdjustSlotDefault5 => "補正プリセットスロット5を標準設定へ読み込む",
            FsAdjustSlotDefault6 => "補正プリセットスロット6を標準設定へ読み込む",
            FsAdjustSlotDefault7 => "補正プリセットスロット7を標準設定へ読み込む",
            FsAdjustSlotDefault8 => "補正プリセットスロット8を標準設定へ読み込む",
            FsAdjustSlotDefault9 => "補正プリセットスロット9を標準設定へ読み込む",
            FsAdjustSlotDefault10 => "補正プリセットスロット10を標準設定へ読み込む",
            FsAdjustCopyGlobalDefaultToFavorite => "共通の標準を現在地のお気に入り標準へコピーする",
            FsClearAdjust => "現在の画像の補正を解除する",
            FsApplyErase1 => "消しゴムマスクスロット1を現在ページに適用する",
            FsApplyErase2 => "消しゴムマスクスロット2を現在ページに適用する",
            FsApplyConceal1 => "隠蔽マスクスロット1を現在ページに適用する",
            FsApplyConceal2 => "隠蔽マスクスロット2を現在ページに適用する",
            FsDeleteEraseMask => "現在ページの消しゴムマスクを削除する",
            FsDeleteConcealMask => "現在ページの隠蔽マスクを削除する",
            VideoExternalPlayer => "現在の動画を外部プレイヤーで開く",
            VideoCloseFullscreen => "動画フルスクリーンを閉じて一覧へ戻る",
            VideoPlayPause => "動画の再生または一時停止を切り替える",
            VideoSeekStart => "動画の先頭へ移動して再生する",
            VideoSeekBackSmall => "動画・音声を小シークで戻す",
            VideoSeekForwardSmall => "動画・音声を小シークで進める",
            VideoSeekBackMedium => "動画・音声を中シークで戻す",
            VideoSeekForwardMedium => "動画・音声を中シークで進める",
            VideoSeekBackLarge => "動画・音声を大シークで戻す",
            VideoSeekForwardLarge => "動画・音声を大シークで進める",
            VideoFrameStepBack => "動画を1フレーム戻す",
            VideoFrameStepForward => "動画を1フレーム進める",
            VideoFrameJumpBackSmall => "動画を複数フレーム戻す (小)",
            VideoFrameJumpForwardSmall => "動画を複数フレーム進める (小)",
            VideoFrameJumpBackMedium => "動画を複数フレーム戻す (中)",
            VideoFrameJumpForwardMedium => "動画を複数フレーム進める (中)",
            VideoFrameJumpBackLarge => "動画を複数フレーム戻す (大)",
            VideoFrameJumpForwardLarge => "動画を複数フレーム進める (大)",
            VideoVolumeUp => "動画音量を上げる",
            VideoVolumeDown => "動画音量を下げる",
            VideoNextFile => "次のファイルへ移動する",
            VideoPrevFile => "前のファイルへ移動する",
            VideoMute => "動画のミュートを切り替える",
            VideoAudioEffectsToggle => "音響調整 (mIV Sound・VST3) の効果を一時的にオン・オフする",
            VideoNormalizeToggle => "音量ノーマライズをオン・オフする",
            VideoPartVolumeToggle => "パート別の音量をオン・オフする",
            VideoLoop => "動画のループ方式を順に切り替える",
            VideoAbRepeat => "A-B リピートの A・B を決める / 解除する",
            VideoAbRepeatSetStart => "A-B リピートの始点 (A) を今の位置にする",
            VideoAbRepeatSetEnd => "A-B リピートの終点 (B) を今の位置にする",
            VideoAbRepeatClear => "A-B リピートを解除する",
            VideoSpeedUp => "再生速度を上げる",
            VideoSpeedDown => "再生速度を下げる",
            VideoSpeedFineUp => "再生速度を少し上げる (0.05)",
            VideoSpeedFineDown => "再生速度を少し下げる (0.05)",
            VideoSpeedReset => "再生速度を x1 に戻す",
            VideoSpeedCycle => "決めた再生速度を順に切り替える",

            VideoRotateCw => "現在の動画を右に90度回転する",
            VideoRotateCcw => "現在の動画を左に90度回転する",
            VideoMarkerPrev => "前のチャプター/ブックマーク/ピンへ移動する",
            VideoMarkerNext => "次のチャプター/ブックマーク/ピンへ移動する",
            VideoPin => "現在の再生位置を代表フレームとしてピン留めする",
            VideoPerfOverlay => "動画の性能オーバーレイを切り替える",
            VideoTileMode => "動画タイルモードを切り替える",
            VideoSeekStripCycle => {
                "動画のシークストリップの表示を順に切り替える（環境設定で通す表示を選べる）"
            }
            VideoSeekStripToggle => {
                "動画のシークストリップを表示または非表示にする（表示時は前回の種類を復元）"
            }
            VideoSeekStripNone => "動画のシークストリップを非表示にする",
            VideoSeekStripThumbnails => "動画のシークストリップをサムネイル表示にする",
            VideoSeekStripWaveform => "動画のシークストリップを音声波形表示にする",
            VideoTimelineRangeNarrower => "シークストリップ・音楽の波形の表示範囲を狭くする",
            VideoTimelineRangeWider => "シークストリップ・音楽の波形の表示範囲を広くする",
            VideoScaleFilterNext => "動画の拡大方法を順に切り替える",
            VideoAnime4kRemeasure => "動画の Anime4K の性能をもう一度測定する",
            VideoBookmark => "現在の再生位置にブックマークを追加する",
            VideoCapture => "現在の動画フレームをキャプチャ保存する",
            VideoAddToActiveBook => "現在の動画フレームを追加先の本へ追加する",
            VideoAddToCollectionTarget => {
                "現在の動画・音声ファイルを追加先のコレクションへ追加する"
            }
            VideoCompareToggle => "動画では比較表示キーを何もしない操作として消費する",
            VideoCompareCycle => "動画では比較切り替えキーを何もしない操作として消費する",
            VideoCompareWipe => "動画ではワイプ比較キーを何もしない操作として消費する",
            VideoCompareDiff => "動画では差分比較キーを何もしない操作として消費する",
            VideoAdjustSlot1 => "動画補正スロット1を読み込む",
            VideoAdjustSlot2 => "動画補正スロット2を読み込む",
            VideoAdjustSlot3 => "動画補正スロット3を読み込む",
            VideoAdjustSlot4 => "動画補正スロット4を読み込む",
            VideoAdjustSlot5 => "動画補正スロット5を読み込む",
            VideoAdjustSlot6 => "動画補正スロット6を読み込む",
            VideoAdjustSlot7 => "動画補正スロット7を読み込む",
            VideoAdjustSlot8 => "動画補正スロット8を読み込む",
            VideoAdjustSlot9 => "動画補正スロット9を読み込む",
            VideoAdjustSlot10 => "動画補正スロット10を読み込む",
            VideoToggleAudioMode => {
                "映像を消して音声モード（音楽ビュー）で聴く。音声モード中は動画表示へ戻す"
            }
            VideoNextAudioTrack => "次の音声トラックへ切り替える",
            EraseConfirm => "消しゴム処理を実行して終了する",
            EraseConfirmPolygon => "消しゴム多角形を確定する",
            EraseRedo => "消しゴム編集をやり直す",
            EraseUndo => "消しゴム編集を元に戻す",
            EraseDeleteShape => "選択中の消しゴム図形を削除する",
            EraseToolSelect => "選択ツールに切り替える",
            EraseToolBrush => "筆ツールに切り替える",
            EraseToolBucket => "バケツツールに切り替える",
            EraseToolLasso => "囲みツールに切り替える",
            EraseToolPolygon => "多角形ツールに切り替える",
            EraseToolVLine => "縦線ツールに切り替える",
            EraseToolHLine => "横線ツールに切り替える",
            EraseToolLine => "直線ツールに切り替える",
            EraseToolRect => "矩形ツールに切り替える",
            EraseToolEllipse => "楕円ツールに切り替える",
            ErasePaintMode => "描画モードに切り替える",
            EraseEraseMode => "消去モードに切り替える",
            EraseScrubZoomHold => "押しながら左右ドラッグで拡大・縮小する",
            EraseSpacePan => "押している間だけ画像をパン操作する",
            ErasePreviewHold => "押している間だけ消しゴムの結果をプレビューする",
            ConcealPreviewHold => "押している間だけ隠蔽加工の結果をプレビューする",
            ConcealExit => "隠蔽加工モードを終了する",
            ConcealConfirmPolygon => "隠蔽加工の多角形を確定する",
            ConcealRedo => "隠蔽加工編集をやり直す",
            ConcealUndo => "隠蔽加工編集を元に戻す",
            ConcealDeleteShape => "選択中の隠蔽図形を削除する",
            ConcealPixelGrid => "ピクセルグリッド表示を切り替える",
            ConcealTypeCycle => "隠蔽タイプを切り替える",
            ConcealPreset1 => "隠蔽プリセット1を呼び出す",
            ConcealPreset2 => "隠蔽プリセット2を呼び出す",
            ConcealPreset3 => "隠蔽プリセット3を呼び出す",
            ConcealPreset4 => "隠蔽プリセット4を呼び出す",
            ConcealPaintMode => "描画モードに切り替える",
            ConcealEraseMode => "消去モードに切り替える",
            ConcealToolSelect => "選択ツールに切り替える",
            ConcealToolBrush => "筆ツールに切り替える",
            ConcealToolBucket => "バケツツールに切り替える",
            ConcealToolLasso => "囲みツールに切り替える",
            ConcealToolPolygon => "多角形ツールに切り替える",
            ConcealToolLine => "直線ツールに切り替える",
            ConcealToolVLine => "縦線ツールに切り替える",
            ConcealToolHLine => "横線ツールに切り替える",
            ConcealToolRect => "矩形ツールに切り替える",
            ConcealToolEllipse => "楕円ツールに切り替える",
            ConcealScrubZoomHold => "押しながら左右ドラッグで拡大・縮小する",
            ConcealSpacePan => "押している間だけ画像をパン操作する",
            CropForceCreateHold => "押している間、ドラッグで新しい切り取り枠を作る",
            CropScrubZoomHold => "押しながら左右ドラッグで拡大・縮小する",
            CropSpacePan => "押している間だけ画像をパン操作する",
            CropExecute => "切り取りを実行する",
            SnsSplitExecute => "SNS 分割を実行する",
            TextConfirm => "テキスト注釈モードを確定または終了する",
            TextRedo => "テキスト注釈編集をやり直す",
            TextUndo => "テキスト注釈編集を元に戻す",
            TextScrubZoomHold => "押しながら左右ドラッグで拡大・縮小する",
            TextSpacePan => "押している間だけ画像をパン操作する",
            LaShowSource => "元画像表示を切り替える",
            LaShowMask => "マスク表示を切り替える",
            LaPaintAdd => "補正マスクの追加描画モードにする",
            LaPaintErase => "補正マスクの消去描画モードにする",
            LaToolBrush => "筆ツールに切り替える",
            LaToolBucket => "バケツツールに切り替える",
            LaToolEdgeBrush => "境界ブラシツールに切り替える",
            LaToolGapFill => "すき間塗りツールに切り替える",
            LaToolLasso => "囲みツールに切り替える",
            LaToolPolygon => "多角形ツールに切り替える",
            LaToolSelect => "選択ツールに切り替える",
            LaToolLine => "直線ツールに切り替える",
            LaToolVLine => "縦線ツールに切り替える",
            LaToolHLine => "横線ツールに切り替える",
            LaToolRect => "矩形ツールに切り替える",
            LaToolEllipse => "楕円ツールに切り替える",
            LaConfirmPolygon => "補正レイヤーの多角形マスクを確定する",
            LaDeleteShape => "選択中の補正図形を削除する",
            LaScrubZoomHold => "押しながら左右ドラッグで拡大・縮小する",
            LaSpacePan => "押している間だけ画像をパン操作する",
        }
    }

    pub fn context(self) -> KeyContext {
        use KeyAction::*;
        match self {
            FsScrubZoomHold => KeyContext::FsImage,
            EraseScrubZoomHold => KeyContext::Erase,
            ConcealScrubZoomHold => KeyContext::Conceal,
            CropScrubZoomHold => KeyContext::Crop,
            TextScrubZoomHold => KeyContext::Text,
            LaScrubZoomHold => KeyContext::LocalAdjust,
            GlobalLocalSearch
            | GlobalFavSearch
            | GlobalMetadataSearch
            | GlobalOpenFolder
            | ToggleDetachedViewerMode
            | ToggleAlwaysOnTop
            | ViewCvdSimToggle
            | ViewCvdSimCycle
            | ViewCvdSimProtan
            | ViewCvdSimDeutan
            | ViewCvdSimTritan
            | ViewCvdSimAchromat
            | ToggleOtherMediaPlayback
            | ClearVideoMediaMemory
            | ClearBookResumePositions
            | UndoLastAction
            | HelpShowContextShortcuts
            | ScriptSlot1
            | ScriptSlot2
            | ScriptSlot3
            | ScriptSlot4
            | ScriptSlot5
            | ScriptSlot6
            | ScriptSlot7
            | ScriptSlot8
            | ScriptSlot9
            | ScriptSlot10
            | ScriptSlot11
            | ScriptSlot12
            | ScriptSlot13
            | ScriptSlot14
            | ScriptSlot15
            | ScriptSlot16
            | ScriptSlot17
            | ScriptSlot18
            | ScriptSlot19
            | ScriptSlot20 => KeyContext::Global,
            GridScriptSlot1 | GridScriptSlot2 | GridScriptSlot3 | GridScriptSlot4
            | GridScriptSlot5 | GridScriptSlot6 | GridScriptSlot7 | GridScriptSlot8
            | GridScriptSlot9 | GridScriptSlot10 | GridScriptSlot11 | GridScriptSlot12
            | GridScriptSlot13 | GridScriptSlot14 | GridScriptSlot15 | GridScriptSlot16
            | GridScriptSlot17 | GridScriptSlot18 | GridScriptSlot19 | GridScriptSlot20 => {
                KeyContext::Grid
            }
            FsImageScriptSlot1 | FsImageScriptSlot2 | FsImageScriptSlot3 | FsImageScriptSlot4
            | FsImageScriptSlot5 | FsImageScriptSlot6 | FsImageScriptSlot7 | FsImageScriptSlot8
            | FsImageScriptSlot9 | FsImageScriptSlot10 | FsImageScriptSlot11
            | FsImageScriptSlot12 | FsImageScriptSlot13 | FsImageScriptSlot14
            | FsImageScriptSlot15 | FsImageScriptSlot16 | FsImageScriptSlot17
            | FsImageScriptSlot18 | FsImageScriptSlot19 | FsImageScriptSlot20 => {
                KeyContext::FsImage
            }
            FsVideoScriptSlot1 | FsVideoScriptSlot2 | FsVideoScriptSlot3 | FsVideoScriptSlot4
            | FsVideoScriptSlot5 | FsVideoScriptSlot6 | FsVideoScriptSlot7 | FsVideoScriptSlot8
            | FsVideoScriptSlot9 | FsVideoScriptSlot10 | FsVideoScriptSlot11
            | FsVideoScriptSlot12 | FsVideoScriptSlot13 | FsVideoScriptSlot14
            | FsVideoScriptSlot15 | FsVideoScriptSlot16 | FsVideoScriptSlot17
            | FsVideoScriptSlot18 | FsVideoScriptSlot19 | FsVideoScriptSlot20 => {
                KeyContext::FsVideo
            }
            GlobalEverythingSearch
            | GridFavoritePrev
            | GridFavoriteNext
            | GridManageFavorites
            | GridBookPrev
            | GridBookNext
            | GridOpenActiveBook
            | GridManageBooks
            | GridCollectionPrev
            | GridCollectionNext
            | GridOpenCollectionTarget
            | GridManageCollections
            | GridOpenBook1
            | GridOpenBook2
            | GridOpenBook3
            | GridOpenBook4
            | GridOpenBook5
            | GridOpenBook6
            | GridOpenBook7
            | GridOpenBook8
            | GridOpenBook9
            | GridOpenBook10
            | GridOpenBook11
            | GridOpenBook12
            | GridOpenBook13
            | GridOpenBook14
            | GridOpenBook15
            | GridOpenBook16
            | GridOpenBook17
            | GridOpenBook18
            | GridOpenBook19
            | GridOpenBook20
            | GridOpenCollection1
            | GridOpenCollection2
            | GridOpenCollection3
            | GridOpenCollection4
            | GridOpenCollection5
            | GridOpenCollection6
            | GridOpenCollection7
            | GridOpenCollection8
            | GridOpenCollection9
            | GridOpenCollection10
            | GridOpenCollection11
            | GridOpenCollection12
            | GridOpenCollection13
            | GridOpenCollection14
            | GridOpenCollection15
            | GridOpenCollection16
            | GridOpenCollection17
            | GridOpenCollection18
            | GridOpenCollection19
            | GridOpenCollection20
            | GridOpenFavorite1
            | GridOpenFavorite2
            | GridOpenFavorite3
            | GridOpenFavorite4
            | GridOpenFavorite5
            | GridOpenFavorite6
            | GridOpenFavorite7
            | GridOpenFavorite8
            | GridOpenFavorite9
            | GridOpenFavorite10
            | GridOpenFavorite11
            | GridOpenFavorite12
            | GridOpenFavorite13
            | GridOpenFavorite14
            | GridOpenFavorite15
            | GridOpenFavorite16
            | GridOpenFavorite17
            | GridOpenFavorite18
            | GridOpenFavorite19
            | GridOpenFavorite20
            | GridOpenDriveC
            | GridOpenDriveD
            | GridOpenDriveE
            | GridOpenDriveF
            | GridOpenDriveG
            | GridOpenDriveH
            | GridOpenDriveI
            | GridOpenDriveJ
            | GridOpenDriveK
            | GridOpenDriveL
            | GridOpenDriveM
            | GridOpenDriveN
            | GridOpenDriveO
            | GridOpenDriveP
            | GridOpenDriveQ
            | GridOpenDriveR
            | GridOpenDriveS
            | GridOpenDriveT
            | GridOpenDriveU
            | GridOpenDriveV
            | GridOpenDriveW
            | GridOpenDriveX
            | GridOpenDriveY
            | GridOpenDriveZ
            | GridOpenCurrentDriveRoot
            | GridSwitchDriveC
            | GridSwitchDriveD
            | GridSwitchDriveE
            | GridSwitchDriveF
            | GridSwitchDriveG
            | GridSwitchDriveH
            | GridSwitchDriveI
            | GridSwitchDriveJ
            | GridSwitchDriveK
            | GridSwitchDriveL
            | GridSwitchDriveM
            | GridSwitchDriveN
            | GridSwitchDriveO
            | GridSwitchDriveP
            | GridSwitchDriveQ
            | GridSwitchDriveR
            | GridSwitchDriveS
            | GridSwitchDriveT
            | GridSwitchDriveU
            | GridSwitchDriveV
            | GridSwitchDriveW
            | GridSwitchDriveX
            | GridSwitchDriveY
            | GridSwitchDriveZ
            | GridOpenLocationDriveList
            | GridOpenLocationReadingHistory
            | GridOpenLocationRating1
            | GridOpenLocationRating2
            | GridOpenLocationRating3
            | GridOpenLocationRating4
            | GridOpenLocationRating5
            | GridOpenLocationBooksRoot
            | GridOpenLocationDesktop
            | GridOpenLocationPictures
            | GridOpenLocationDownloads
            | GridClearRecentFolders
            | GridClearSearchInputHistory
            | GridClearReadingHistory
            | GridClearQuickFolderSlots
            | GridTogglePinnedTag1
            | GridTogglePinnedTag2
            | GridTogglePinnedTag3
            | GridTogglePinnedTag4
            | GridTogglePinnedTag5
            | GridTogglePinnedTag6
            | GridTogglePinnedTag7
            | GridTogglePinnedTag8
            | GridTogglePinnedTag9
            | GridTogglePinnedTag10
            | GridTogglePinnedTag11
            | GridTogglePinnedTag12
            | GridTogglePinnedTag13
            | GridTogglePinnedTag14
            | GridTogglePinnedTag15
            | GridTogglePinnedTag16
            | GridTogglePinnedTag17
            | GridTogglePinnedTag18
            | GridTogglePinnedTag19
            | GridTogglePinnedTag20
            | ExternalToolPicker
            | ExternalTool1
            | ExternalTool2
            | ExternalTool3
            | ExternalTool4
            | ExternalTool5
            | ExternalTool6
            | ExternalTool7
            | ExternalTool8
            | ExternalTool9
            | ExternalTool10
            | ExternalToolForContainer
            | GridSelectAll
            | GridDeselect
            | GridCutFiles
            | GridCopyFiles
            | GridCopyPath
            | GridCopyFileName
            | GridSearchNameEverything
            | GridSearchNameMetadata
            | GridSearchNameLocal
            | GridUseNamePart
            | GridHelpAskManual
            | GridCopyImage
            | GridCopyEditedImage
            | GridOpenFolderInExplorer
            | GridJumpToFolder
            | GridJumpToBookFolder
            | GridMinimizeWindow
            | GridCloseMainWindow
            | GridQuitApplication
            | GridToggleSnapshotLock
            | GridScrollTop
            | GridScrollBottom
            | GridOpenFavoritePicker
            | GridCopyEditBundle
            | GridPasteEditBundle
            | GridRefBoardPlaceImage
            | GridOrganizeFiles
            | GridToggleCheck
            | GridDelete
            | GridRename
            | GridReload
            | GridOpenSelected
            | GridOpenSelectedAsPage
            | GridOpenSelectedAsList
            | GridOpenExternalPlayer
            | GridParentFolder
            | GridPhysicalParentFolder
            | GridHistoryBack
            | GridHistoryForward
            | GridMoveFirst
            | GridMoveLast
            | GridPagePrev
            | GridPageNext
            | GridTreeFolderPrev
            | GridTreeFolderNext
            | GridSiblingFolderPrev
            | GridSiblingFolderNext
            | GridToggleMaximize
            | GridToggleFolderTreePane
            | GridToggleStackMode
            | GridEnterFolderManualOrder
            | GridConvertEpubToPdf
            | GridTagApply
            | GridTagView
            | GridRotateCw
            | GridRotateCcw
            | GridPin
            | GridComparePin
            | GridAddToActiveBook
            | GridAddToCollectionTarget
            | GridExportSelection
            | GridCombineSelection
            | GridFlipbook
            | GridCombineReopen
            | GridColumnCount1
            | GridColumnCount2
            | GridColumnCount3
            | GridColumnCount4
            | GridColumnCount5
            | GridColumnCount6
            | GridColumnCount7
            | GridColumnCount8
            | GridColumnCount9
            | GridColumnCount10
            | GridColumnCount11
            | GridColumnCount12
            | GridColumnCount13
            | GridColumnCount14
            | GridColumnCount15
            | GridColumnCount16
            | GridColumnCount17
            | GridColumnCount18
            | GridColumnCount19
            | GridColumnCount20
            | GridToggleDetailsView
            | GridOpenPreferences
            | GridOpenOperationCustomize
            | GridAdjustSlot1
            | GridAdjustSlot2
            | GridAdjustSlot3
            | GridAdjustSlot4
            | GridAdjustSlot5
            | GridAdjustSlot6
            | GridAdjustSlot7
            | GridAdjustSlot8
            | GridAdjustSlot9
            | GridAdjustSlot10
            | GridClearAdjust
            | GridApplyErase1
            | GridApplyErase2
            | GridApplyConceal1
            | GridApplyConceal2
            | GridDeleteEraseMask
            | GridDeleteConcealMask => KeyContext::Grid,
            FsToggleMetadata
            | FsOpenFolderInExplorer
            | FsMinimizeWindow
            | FsQuitApplication
            | FsOpenFavoritePicker
            | FsToggleWindowMode
            | FsDisplayMirrorToggle
            | FsBackToList
            | FsJumpFirst
            | FsJumpLast
            | FsCtrlNavPrev
            | FsCtrlNavNext
            | FsListOrderPrev
            | FsListOrderNext
            | FsSiblingPrev
            | FsSiblingNext
            | FsPanorama
            | FsPanoramaProjection
            | FsResetView
            | FsPageOverviewToggle => KeyContext::FsCommon,
            FsPageOverviewConfirm
            | FsPageOverviewPagePrev
            | FsPageOverviewPageNext
            | FsPageOverviewFirst
            | FsPageOverviewLast
            | FsPageOverviewColumnsLess
            | FsPageOverviewColumnsMore => KeyContext::FsPageOverview,
            RatingItem1
            | RatingItem2
            | RatingItem3
            | RatingItem4
            | RatingItem5
            | RatingItemClear
            | RatingItemStepUp
            | RatingItemStepDown
            | RatingContainer1
            | RatingContainer2
            | RatingContainer3
            | RatingContainer4
            | RatingContainer5
            | RatingContainerClear
            | RatingContainerStepUp
            | RatingContainerStepDown
            | RatingBookPreferred1
            | RatingBookPreferred2
            | RatingBookPreferred3
            | RatingBookPreferred4
            | RatingBookPreferred5
            | RatingBookPreferredClear
            | RatingBookPreferredStepUp
            | RatingBookPreferredStepDown => KeyContext::Rating,
            FsContinuousScrollForward
            | FsContinuousScrollBack
            | FsClose
            | FsSiblingPrevLast
            | FsListOrderPrevLast
            | FsSpreadShiftLeft
            | FsSpreadShiftRight
            | FsSpreadShiftPrev
            | FsSpreadShiftNext
            | FsSpreadStepPrev
            | FsSpreadStepNext
            | FsTogglePageAfterCoverAlone
            | FsToggleLastPageAlone
            | FsPagePrev
            | FsPageNext
            | FsFixedJumpPrev
            | FsFixedJumpNext
            | FsFixedJumpPrevNoRtl
            | FsFixedJumpNextNoRtl
            | FsPageJumpBackSmall
            | FsPageJumpForwardSmall
            | FsPageJumpBackMedium
            | FsPageJumpForwardMedium
            | FsPageJumpBackLarge
            | FsPageJumpForwardLarge
            | FsStackJumpPrev
            | FsStackJumpNext
            | FsSlideshow
            | FsSeekStripToggle
            | FsSpaceCheck
            | FsCapture
            | FsAddToActiveBook
            | FsAddToCollectionTarget
            | FsExport
            | FsCopyEditedImage
            | FsCopyEditBundle
            | FsPasteEditBundle
            | FsRefBoardPlaceImage
            | FsCopyFiles
            | FsCopyPath
            | FsCopyFileName
            | FsCopyImage
            | FsCopyExif
            | FsCompareToggle
            | FsCompareCycle
            | FsCompareWipe
            | FsCompareDiff
            | FsRotateCw
            | FsRotateCcw
            | FsImageAnalysis
            | FsZoomMode
            | FsZoomModeToggle
            | FsDepthParallax
            | FsFisheyeIn
            | FsFisheyeOut
            | FsPlaneTiltReset
            | FsNavigatorToggle
            | FsPageTurnAnimationToggle
            | FsNavigatorHold
            | FsPixelGrid
            | FsLoupeLockToggle
            | FsLoupeHold
            | FsOriginalPreviewHold
            | FsEraseMode
            | FsLocalAdjustMode
            | FsConcealMode
            | FsTextMode
            | FsSnsSplitMode
            | FsBookBookmark
            | FsBgCycle
            | FsPin
            | FsSpreadSingle
            | FsViewSpread
            | FsViewLandscapeSplit
            | FsSpreadLtr
            | FsSpreadLtrCover
            | FsSpreadRtl
            | FsSpreadRtlCover
            | FsSpreadSplitLtr
            | FsSpreadSplitRtl
            | FsReadingFlowCycle
            | FsReadingDirectionToggle
            | FsFitModeCycle
            | FsZoomIn
            | FsZoomOut
            | FsPageNScrollNext
            | FsPageNScrollPrev
            | FsPageScrollUp
            | FsPageScrollDown
            | FsPageScrollLeft
            | FsPageScrollRight
            | FsPageScrollOrTurnNext
            | FsPageScrollOrTurnPrev
            | FsAiModelNext
            | FsAiModelPrev
            | FsAiModelReset
            | FsMangaScopeCycle
            | FsMangaScaleCycle
            | FsAiModelAuto
            | FsAiModelRealEsrganX4Plus
            | FsAiModelRealEsrganAnime6B
            | FsAiModelRealCugan4x
            | FsAiModelNmkdSiax4x
            | FsAiModelRealEsrGeneralV3
            | FsDenoiseCycle
            | FsPostFilterNext
            | FsPostFilterPrev
            | FsPostFilterReset
            | FsPostFilterNearest
            | FsPostFilterUpscaleSharp
            | FsPostFilterUpscaleAnime
            | FsPostFilterUpscalePixelArt
            | FsPostFilterCrtSimple
            | FsPostFilterCrtFull
            | FsPostFilterCrtArcade
            | FsPostFilterDither1bit
            | FsPostFilterGameBoy
            | FsPostFilterPc98
            | FsPostFilterGameGear
            | FsPostFilterFamicom
            | FsPostFilterMegaDrive
            | FsPostFilterMsx2Plus
            | FsPostFilterSfc
            | FsPostFilterComboFamicomCrt
            | FsPostFilterComboPc98Crt
            | FsPostFilterComboMsx2PlusCrt
            | FsPostFilterComboMegaDriveCrt
            | FsPostFilterComboSfcCrt
            | FsPostFilterSepia
            | FsPostFilterMonoNeutral
            | FsPostFilterMonoCool
            | FsPostFilterMonoWarm
            | FsPostFilterWarmTone
            | FsPostFilterCoolTone
            | FsPostFilterTealOrange
            | FsPostFilterKodakPortra
            | FsPostFilterFujiVelvia
            | FsPostFilterBleachBypass
            | FsPostFilterCrossProcess
            | FsPostFilterVintage
            | FsPostFilterFilmGrain
            | FsPostFilterVignette
            | FsPostFilterLightLeak
            | FsPostFilterSoftFocus
            | FsPostFilterHalftone
            | FsPostFilterOilPaint
            | FsPostFilterSketch
            | FsPostFilterPseudoColor4
            | FsPostFilterPseudoColorSkin
            | FsPostFilterSharpen
            | FsAdjustSlot1
            | FsAdjustSlot2
            | FsAdjustSlot3
            | FsAdjustSlot4
            | FsAdjustSlot5
            | FsAdjustSlot6
            | FsAdjustSlot7
            | FsAdjustSlot8
            | FsAdjustSlot9
            | FsAdjustSlot10
            | FsAdjustSlotDefault1
            | FsAdjustSlotDefault2
            | FsAdjustSlotDefault3
            | FsAdjustSlotDefault4
            | FsAdjustSlotDefault5
            | FsAdjustSlotDefault6
            | FsAdjustSlotDefault7
            | FsAdjustSlotDefault8
            | FsAdjustSlotDefault9
            | FsAdjustSlotDefault10
            | FsAdjustCopyGlobalDefaultToFavorite
            | FsClearAdjust
            | FsApplyErase1
            | FsApplyErase2
            | FsApplyConceal1
            | FsApplyConceal2
            | FsDeleteEraseMask
            | FsDeleteConcealMask => KeyContext::FsImage,
            VideoExternalPlayer
            | VideoCloseFullscreen
            | VideoPlayPause
            | VideoSeekStart
            | VideoSeekBackSmall
            | VideoSeekForwardSmall
            | VideoSeekBackMedium
            | VideoSeekForwardMedium
            | VideoSeekBackLarge
            | VideoSeekForwardLarge
            | VideoFrameStepBack
            | VideoFrameStepForward
            | VideoFrameJumpBackSmall
            | VideoFrameJumpForwardSmall
            | VideoFrameJumpBackMedium
            | VideoFrameJumpForwardMedium
            | VideoFrameJumpBackLarge
            | VideoFrameJumpForwardLarge
            | VideoVolumeUp
            | VideoVolumeDown
            | VideoNextFile
            | VideoPrevFile
            | VideoMute
            | VideoAudioEffectsToggle
            | VideoNormalizeToggle
            | VideoPartVolumeToggle
            | VideoLoop
            | VideoAbRepeat
            | VideoAbRepeatSetStart
            | VideoAbRepeatSetEnd
            | VideoAbRepeatClear
            | VideoSpeedUp
            | VideoSpeedDown
            | VideoSpeedFineUp
            | VideoSpeedFineDown
            | VideoSpeedReset
            | VideoSpeedCycle
            | VideoRotateCw
            | VideoRotateCcw
            | VideoMarkerPrev
            | VideoMarkerNext
            | VideoPin
            | VideoPerfOverlay
            | VideoTileMode
            | VideoSeekStripCycle
            | VideoSeekStripToggle
            | VideoSeekStripNone
            | VideoSeekStripThumbnails
            | VideoTimelineRangeNarrower
            | VideoTimelineRangeWider
            | VideoSeekStripWaveform
            | VideoScaleFilterNext
            | VideoAnime4kRemeasure
            | VideoBookmark
            | VideoCapture
            | VideoAddToActiveBook
            | VideoAddToCollectionTarget
            | VideoCompareToggle
            | VideoCompareCycle
            | VideoCompareWipe
            | VideoCompareDiff
            | VideoAdjustSlot1
            | VideoAdjustSlot2
            | VideoAdjustSlot3
            | VideoAdjustSlot4
            | VideoAdjustSlot5
            | VideoAdjustSlot6
            | VideoAdjustSlot7
            | VideoAdjustSlot8
            | VideoAdjustSlot9
            | VideoAdjustSlot10
            | VideoToggleAudioMode => KeyContext::FsVideo,
            VideoNextAudioTrack => KeyContext::FsVideo,
            EraseConfirm | EraseConfirmPolygon | EraseRedo | EraseUndo | EraseDeleteShape
            | EraseToolSelect | EraseToolBrush | EraseToolBucket | EraseToolLasso
            | EraseToolPolygon | EraseToolVLine | EraseToolHLine | EraseToolLine
            | EraseToolRect | EraseToolEllipse | ErasePaintMode | EraseEraseMode
            | EraseSpacePan | ErasePreviewHold => KeyContext::Erase,
            ConcealExit
            | ConcealConfirmPolygon
            | ConcealRedo
            | ConcealUndo
            | ConcealDeleteShape
            | ConcealPixelGrid
            | ConcealTypeCycle
            | ConcealPreset1
            | ConcealPreset2
            | ConcealPreset3
            | ConcealPreset4
            | ConcealPaintMode
            | ConcealEraseMode
            | ConcealToolSelect
            | ConcealToolBrush
            | ConcealToolBucket
            | ConcealToolLasso
            | ConcealToolPolygon
            | ConcealToolLine
            | ConcealToolVLine
            | ConcealToolHLine
            | ConcealToolRect
            | ConcealToolEllipse
            | ConcealSpacePan
            | ConcealPreviewHold => KeyContext::Conceal,
            CropExecute | CropForceCreateHold | CropSpacePan => KeyContext::Crop,
            SnsSplitExecute => KeyContext::SnsSplit,
            TextConfirm | TextRedo | TextUndo | TextSpacePan => KeyContext::Text,
            LaShowSource | LaShowMask | LaPaintAdd | LaPaintErase | LaToolBrush | LaToolBucket
            | LaToolEdgeBrush | LaToolGapFill | LaToolLasso | LaToolPolygon | LaToolSelect
            | LaToolLine | LaToolVLine | LaToolHLine | LaToolRect | LaToolEllipse
            | LaConfirmPolygon | LaDeleteShape | LaSpacePan => KeyContext::LocalAdjust,
        }
    }

    pub fn binding_policy(self) -> BindingPolicy {
        use KeyAction::*;
        match self {
            FsScrubZoomHold | EraseScrubZoomHold | ConcealScrubZoomHold | CropScrubZoomHold
            | TextScrubZoomHold | LaScrubZoomHold => BindingPolicy::FullChord,
            _ => BindingPolicy::for_trigger(self.trigger()),
        }
    }

    pub fn trigger(self) -> KeyTrigger {
        use KeyAction::*;
        match self {
            FsScrubZoomHold | EraseScrubZoomHold | ConcealScrubZoomHold | CropScrubZoomHold
            | TextScrubZoomHold | LaScrubZoomHold => KeyTrigger::KeyHold,
            FsNavigatorHold | FsLoupeHold | FsOriginalPreviewHold | CropForceCreateHold => {
                KeyTrigger::ModifierHold
            }
            EraseSpacePan | ErasePreviewHold | ConcealSpacePan | ConcealPreviewHold
            | CropSpacePan | TextSpacePan | LaSpacePan | FsZoomMode => KeyTrigger::KeyHold,
            GlobalLocalSearch
            | GlobalFavSearch
            | GlobalMetadataSearch
            | GlobalOpenFolder
            | ToggleDetachedViewerMode
            | ToggleAlwaysOnTop
            | ViewCvdSimToggle
            | ViewCvdSimCycle
            | ViewCvdSimProtan
            | ViewCvdSimDeutan
            | ViewCvdSimTritan
            | ViewCvdSimAchromat
            | ToggleOtherMediaPlayback
            | ClearVideoMediaMemory
            | ClearBookResumePositions
            | UndoLastAction
            | HelpShowContextShortcuts
            | ScriptSlot1
            | ScriptSlot2
            | ScriptSlot3
            | ScriptSlot4
            | ScriptSlot5
            | ScriptSlot6
            | ScriptSlot7
            | ScriptSlot8
            | ScriptSlot9
            | ScriptSlot10
            | ScriptSlot11
            | ScriptSlot12
            | ScriptSlot13
            | ScriptSlot14
            | ScriptSlot15
            | ScriptSlot16
            | ScriptSlot17
            | ScriptSlot18
            | ScriptSlot19
            | ScriptSlot20
            | GridScriptSlot1
            | GridScriptSlot2
            | GridScriptSlot3
            | GridScriptSlot4
            | GridScriptSlot5
            | GridScriptSlot6
            | GridScriptSlot7
            | GridScriptSlot8
            | GridScriptSlot9
            | GridScriptSlot10
            | GridScriptSlot11
            | GridScriptSlot12
            | GridScriptSlot13
            | GridScriptSlot14
            | GridScriptSlot15
            | GridScriptSlot16
            | GridScriptSlot17
            | GridScriptSlot18
            | GridScriptSlot19
            | GridScriptSlot20
            | FsImageScriptSlot1
            | FsImageScriptSlot2
            | FsImageScriptSlot3
            | FsImageScriptSlot4
            | FsImageScriptSlot5
            | FsImageScriptSlot6
            | FsImageScriptSlot7
            | FsImageScriptSlot8
            | FsImageScriptSlot9
            | FsImageScriptSlot10
            | FsImageScriptSlot11
            | FsImageScriptSlot12
            | FsImageScriptSlot13
            | FsImageScriptSlot14
            | FsImageScriptSlot15
            | FsImageScriptSlot16
            | FsImageScriptSlot17
            | FsImageScriptSlot18
            | FsImageScriptSlot19
            | FsImageScriptSlot20
            | FsVideoScriptSlot1
            | FsVideoScriptSlot2
            | FsVideoScriptSlot3
            | FsVideoScriptSlot4
            | FsVideoScriptSlot5
            | FsVideoScriptSlot6
            | FsVideoScriptSlot7
            | FsVideoScriptSlot8
            | FsVideoScriptSlot9
            | FsVideoScriptSlot10
            | FsVideoScriptSlot11
            | FsVideoScriptSlot12
            | FsVideoScriptSlot13
            | FsVideoScriptSlot14
            | FsVideoScriptSlot15
            | FsVideoScriptSlot16
            | FsVideoScriptSlot17
            | FsVideoScriptSlot18
            | FsVideoScriptSlot19
            | FsVideoScriptSlot20
            | GlobalEverythingSearch
            | GridFavoritePrev
            | GridFavoriteNext
            | GridManageFavorites
            | GridBookPrev
            | GridBookNext
            | GridOpenActiveBook
            | GridManageBooks
            | GridCollectionPrev
            | GridCollectionNext
            | GridOpenCollectionTarget
            | GridManageCollections
            | GridOpenBook1
            | GridOpenBook2
            | GridOpenBook3
            | GridOpenBook4
            | GridOpenBook5
            | GridOpenBook6
            | GridOpenBook7
            | GridOpenBook8
            | GridOpenBook9
            | GridOpenBook10
            | GridOpenBook11
            | GridOpenBook12
            | GridOpenBook13
            | GridOpenBook14
            | GridOpenBook15
            | GridOpenBook16
            | GridOpenBook17
            | GridOpenBook18
            | GridOpenBook19
            | GridOpenBook20
            | GridOpenCollection1
            | GridOpenCollection2
            | GridOpenCollection3
            | GridOpenCollection4
            | GridOpenCollection5
            | GridOpenCollection6
            | GridOpenCollection7
            | GridOpenCollection8
            | GridOpenCollection9
            | GridOpenCollection10
            | GridOpenCollection11
            | GridOpenCollection12
            | GridOpenCollection13
            | GridOpenCollection14
            | GridOpenCollection15
            | GridOpenCollection16
            | GridOpenCollection17
            | GridOpenCollection18
            | GridOpenCollection19
            | GridOpenCollection20
            | GridOpenFavorite1
            | GridOpenFavorite2
            | GridOpenFavorite3
            | GridOpenFavorite4
            | GridOpenFavorite5
            | GridOpenFavorite6
            | GridOpenFavorite7
            | GridOpenFavorite8
            | GridOpenFavorite9
            | GridOpenFavorite10
            | GridOpenFavorite11
            | GridOpenFavorite12
            | GridOpenFavorite13
            | GridOpenFavorite14
            | GridOpenFavorite15
            | GridOpenFavorite16
            | GridOpenFavorite17
            | GridOpenFavorite18
            | GridOpenFavorite19
            | GridOpenFavorite20
            | GridOpenDriveC
            | GridOpenDriveD
            | GridOpenDriveE
            | GridOpenDriveF
            | GridOpenDriveG
            | GridOpenDriveH
            | GridOpenDriveI
            | GridOpenDriveJ
            | GridOpenDriveK
            | GridOpenDriveL
            | GridOpenDriveM
            | GridOpenDriveN
            | GridOpenDriveO
            | GridOpenDriveP
            | GridOpenDriveQ
            | GridOpenDriveR
            | GridOpenDriveS
            | GridOpenDriveT
            | GridOpenDriveU
            | GridOpenDriveV
            | GridOpenDriveW
            | GridOpenDriveX
            | GridOpenDriveY
            | GridOpenDriveZ
            | GridOpenCurrentDriveRoot
            | GridSwitchDriveC
            | GridSwitchDriveD
            | GridSwitchDriveE
            | GridSwitchDriveF
            | GridSwitchDriveG
            | GridSwitchDriveH
            | GridSwitchDriveI
            | GridSwitchDriveJ
            | GridSwitchDriveK
            | GridSwitchDriveL
            | GridSwitchDriveM
            | GridSwitchDriveN
            | GridSwitchDriveO
            | GridSwitchDriveP
            | GridSwitchDriveQ
            | GridSwitchDriveR
            | GridSwitchDriveS
            | GridSwitchDriveT
            | GridSwitchDriveU
            | GridSwitchDriveV
            | GridSwitchDriveW
            | GridSwitchDriveX
            | GridSwitchDriveY
            | GridSwitchDriveZ
            | GridOpenLocationDriveList
            | GridOpenLocationReadingHistory
            | GridOpenLocationRating1
            | GridOpenLocationRating2
            | GridOpenLocationRating3
            | GridOpenLocationRating4
            | GridOpenLocationRating5
            | GridOpenLocationBooksRoot
            | GridOpenLocationDesktop
            | GridOpenLocationPictures
            | GridOpenLocationDownloads
            | GridClearRecentFolders
            | GridClearSearchInputHistory
            | GridClearReadingHistory
            | GridClearQuickFolderSlots
            | GridTogglePinnedTag1
            | GridTogglePinnedTag2
            | GridTogglePinnedTag3
            | GridTogglePinnedTag4
            | GridTogglePinnedTag5
            | GridTogglePinnedTag6
            | GridTogglePinnedTag7
            | GridTogglePinnedTag8
            | GridTogglePinnedTag9
            | GridTogglePinnedTag10
            | GridTogglePinnedTag11
            | GridTogglePinnedTag12
            | GridTogglePinnedTag13
            | GridTogglePinnedTag14
            | GridTogglePinnedTag15
            | GridTogglePinnedTag16
            | GridTogglePinnedTag17
            | GridTogglePinnedTag18
            | GridTogglePinnedTag19
            | GridTogglePinnedTag20
            | ExternalToolPicker
            | ExternalTool1
            | ExternalTool2
            | ExternalTool3
            | ExternalTool4
            | ExternalTool5
            | ExternalTool6
            | ExternalTool7
            | ExternalTool8
            | ExternalTool9
            | ExternalTool10
            | ExternalToolForContainer
            | GridSelectAll
            | GridDeselect
            | GridCutFiles
            | GridCopyFiles
            | GridCopyPath
            | GridCopyFileName
            | GridSearchNameEverything
            | GridSearchNameMetadata
            | GridSearchNameLocal
            | GridUseNamePart
            | GridHelpAskManual
            | GridCopyImage
            | GridCopyEditedImage
            | GridOpenFolderInExplorer
            | GridJumpToFolder
            | GridJumpToBookFolder
            | GridMinimizeWindow
            | GridCloseMainWindow
            | GridQuitApplication
            | GridToggleSnapshotLock
            | GridScrollTop
            | GridScrollBottom
            | GridOpenFavoritePicker
            | GridCopyEditBundle
            | GridPasteEditBundle
            | GridRefBoardPlaceImage
            | GridOrganizeFiles
            | GridToggleCheck
            | GridDelete
            | GridRename
            | GridReload
            | GridOpenSelected
            | GridOpenSelectedAsPage
            | GridOpenSelectedAsList
            | GridOpenExternalPlayer
            | GridParentFolder
            | GridPhysicalParentFolder
            | GridHistoryBack
            | GridHistoryForward
            | GridMoveFirst
            | GridMoveLast
            | GridPagePrev
            | GridPageNext
            | GridTreeFolderPrev
            | GridTreeFolderNext
            | GridSiblingFolderPrev
            | GridSiblingFolderNext
            | GridToggleMaximize
            | GridToggleFolderTreePane
            | GridToggleStackMode
            | GridEnterFolderManualOrder
            | GridConvertEpubToPdf
            | GridTagApply
            | GridTagView
            | GridRotateCw
            | GridRotateCcw
            | GridPin
            | GridComparePin
            | GridAddToActiveBook
            | GridAddToCollectionTarget
            | GridExportSelection
            | GridCombineSelection
            | GridFlipbook
            | GridCombineReopen
            | GridColumnCount1
            | GridColumnCount2
            | GridColumnCount3
            | GridColumnCount4
            | GridColumnCount5
            | GridColumnCount6
            | GridColumnCount7
            | GridColumnCount8
            | GridColumnCount9
            | GridColumnCount10
            | GridColumnCount11
            | GridColumnCount12
            | GridColumnCount13
            | GridColumnCount14
            | GridColumnCount15
            | GridColumnCount16
            | GridColumnCount17
            | GridColumnCount18
            | GridColumnCount19
            | GridColumnCount20
            | GridToggleDetailsView
            | GridOpenPreferences
            | GridOpenOperationCustomize
            | GridAdjustSlot1
            | GridAdjustSlot2
            | GridAdjustSlot3
            | GridAdjustSlot4
            | GridAdjustSlot5
            | GridAdjustSlot6
            | GridAdjustSlot7
            | GridAdjustSlot8
            | GridAdjustSlot9
            | GridAdjustSlot10
            | GridClearAdjust
            | GridApplyErase1
            | GridApplyErase2
            | GridApplyConceal1
            | GridApplyConceal2
            | GridDeleteEraseMask
            | GridDeleteConcealMask
            | FsToggleMetadata
            | FsOpenFolderInExplorer
            | FsMinimizeWindow
            | FsQuitApplication
            | FsOpenFavoritePicker
            | FsZoomModeToggle
            | FsPageOverviewToggle
            | FsPageOverviewConfirm
            | FsPageOverviewPagePrev
            | FsPageOverviewPageNext
            | FsPageOverviewFirst
            | FsPageOverviewLast
            | FsPageOverviewColumnsLess
            | FsPageOverviewColumnsMore
            | FsClose
            | FsBackToList
            | FsToggleWindowMode
            | FsDisplayMirrorToggle
            | FsJumpFirst
            | FsJumpLast
            | FsCtrlNavPrev
            | FsCtrlNavNext
            | FsListOrderPrev
            | FsListOrderNext
            | FsSiblingPrev
            | FsSiblingNext
            | FsSiblingPrevLast
            | FsListOrderPrevLast
            | FsPagePrev
            | FsPageNext
            | FsFixedJumpPrev
            | FsFixedJumpNext
            | FsFixedJumpPrevNoRtl
            | FsFixedJumpNextNoRtl
            | FsPageJumpBackSmall
            | FsPageJumpForwardSmall
            | FsPageJumpBackMedium
            | FsPageJumpForwardMedium
            | FsPageJumpBackLarge
            | FsPageJumpForwardLarge
            | FsStackJumpPrev
            | FsStackJumpNext
            | RatingItem1
            | RatingItem2
            | RatingItem3
            | RatingItem4
            | RatingItem5
            | RatingItemClear
            | RatingItemStepUp
            | RatingItemStepDown
            | RatingContainer1
            | RatingContainer2
            | RatingContainer3
            | RatingContainer4
            | RatingContainer5
            | RatingContainerClear
            | RatingContainerStepUp
            | RatingContainerStepDown
            | RatingBookPreferred1
            | RatingBookPreferred2
            | RatingBookPreferred3
            | RatingBookPreferred4
            | RatingBookPreferred5
            | RatingBookPreferredClear
            | RatingBookPreferredStepUp
            | RatingBookPreferredStepDown
            | FsContinuousScrollForward
            | FsContinuousScrollBack
            | FsSpreadShiftLeft
            | FsSpreadShiftRight
            | FsSpreadShiftPrev
            | FsSpreadShiftNext
            | FsSpreadStepPrev
            | FsSpreadStepNext
            | FsTogglePageAfterCoverAlone
            | FsToggleLastPageAlone
            | FsSlideshow
            | FsSeekStripToggle
            | FsSpaceCheck
            | FsCapture
            | FsAddToActiveBook
            | FsAddToCollectionTarget
            | FsExport
            | FsCopyEditedImage
            | FsCopyEditBundle
            | FsPasteEditBundle
            | FsRefBoardPlaceImage
            | FsCopyFiles
            | FsCopyPath
            | FsCopyFileName
            | FsCopyImage
            | FsCopyExif
            | FsCompareToggle
            | FsCompareCycle
            | FsCompareWipe
            | FsCompareDiff
            | FsRotateCw
            | FsRotateCcw
            | FsImageAnalysis
            | FsPanorama
            | FsPanoramaProjection
            | FsResetView
            | FsDepthParallax
            | FsFisheyeIn
            | FsFisheyeOut
            | FsPlaneTiltReset
            | FsNavigatorToggle
            | FsPageTurnAnimationToggle
            | FsPixelGrid
            | FsLoupeLockToggle
            | FsEraseMode
            | FsLocalAdjustMode
            | FsConcealMode
            | FsTextMode
            | FsSnsSplitMode
            | FsBookBookmark
            | FsBgCycle
            | FsPin
            | FsSpreadSingle
            | FsViewSpread
            | FsViewLandscapeSplit
            | FsSpreadLtr
            | FsSpreadLtrCover
            | FsSpreadRtl
            | FsSpreadRtlCover
            | FsSpreadSplitLtr
            | FsSpreadSplitRtl
            | FsReadingFlowCycle
            | FsReadingDirectionToggle
            | FsFitModeCycle
            | FsZoomIn
            | FsZoomOut
            | FsPageNScrollNext
            | FsPageNScrollPrev
            | FsPageScrollUp
            | FsPageScrollDown
            | FsPageScrollLeft
            | FsPageScrollRight
            | FsPageScrollOrTurnNext
            | FsPageScrollOrTurnPrev
            | FsAiModelNext
            | FsAiModelPrev
            | FsAiModelReset
            | FsMangaScopeCycle
            | FsMangaScaleCycle
            | FsAiModelAuto
            | FsAiModelRealEsrganX4Plus
            | FsAiModelRealEsrganAnime6B
            | FsAiModelRealCugan4x
            | FsAiModelNmkdSiax4x
            | FsAiModelRealEsrGeneralV3
            | FsDenoiseCycle
            | FsPostFilterNext
            | FsPostFilterPrev
            | FsPostFilterReset
            | FsPostFilterNearest
            | FsPostFilterUpscaleSharp
            | FsPostFilterUpscaleAnime
            | FsPostFilterUpscalePixelArt
            | FsPostFilterCrtSimple
            | FsPostFilterCrtFull
            | FsPostFilterCrtArcade
            | FsPostFilterDither1bit
            | FsPostFilterGameBoy
            | FsPostFilterPc98
            | FsPostFilterGameGear
            | FsPostFilterFamicom
            | FsPostFilterMegaDrive
            | FsPostFilterMsx2Plus
            | FsPostFilterSfc
            | FsPostFilterComboFamicomCrt
            | FsPostFilterComboPc98Crt
            | FsPostFilterComboMsx2PlusCrt
            | FsPostFilterComboMegaDriveCrt
            | FsPostFilterComboSfcCrt
            | FsPostFilterSepia
            | FsPostFilterMonoNeutral
            | FsPostFilterMonoCool
            | FsPostFilterMonoWarm
            | FsPostFilterWarmTone
            | FsPostFilterCoolTone
            | FsPostFilterTealOrange
            | FsPostFilterKodakPortra
            | FsPostFilterFujiVelvia
            | FsPostFilterBleachBypass
            | FsPostFilterCrossProcess
            | FsPostFilterVintage
            | FsPostFilterFilmGrain
            | FsPostFilterVignette
            | FsPostFilterLightLeak
            | FsPostFilterSoftFocus
            | FsPostFilterHalftone
            | FsPostFilterOilPaint
            | FsPostFilterSketch
            | FsPostFilterPseudoColor4
            | FsPostFilterPseudoColorSkin
            | FsPostFilterSharpen
            | FsAdjustSlot1
            | FsAdjustSlot2
            | FsAdjustSlot3
            | FsAdjustSlot4
            | FsAdjustSlot5
            | FsAdjustSlot6
            | FsAdjustSlot7
            | FsAdjustSlot8
            | FsAdjustSlot9
            | FsAdjustSlot10
            | FsAdjustSlotDefault1
            | FsAdjustSlotDefault2
            | FsAdjustSlotDefault3
            | FsAdjustSlotDefault4
            | FsAdjustSlotDefault5
            | FsAdjustSlotDefault6
            | FsAdjustSlotDefault7
            | FsAdjustSlotDefault8
            | FsAdjustSlotDefault9
            | FsAdjustSlotDefault10
            | FsAdjustCopyGlobalDefaultToFavorite
            | FsClearAdjust
            | FsApplyErase1
            | FsApplyErase2
            | FsApplyConceal1
            | FsApplyConceal2
            | FsDeleteEraseMask
            | FsDeleteConcealMask
            | VideoExternalPlayer
            | VideoCloseFullscreen
            | VideoPlayPause
            | VideoSeekStart
            | VideoSeekBackSmall
            | VideoSeekForwardSmall
            | VideoSeekBackMedium
            | VideoSeekForwardMedium
            | VideoSeekBackLarge
            | VideoSeekForwardLarge
            | VideoFrameStepBack
            | VideoFrameStepForward
            | VideoFrameJumpBackSmall
            | VideoFrameJumpForwardSmall
            | VideoFrameJumpBackMedium
            | VideoFrameJumpForwardMedium
            | VideoFrameJumpBackLarge
            | VideoFrameJumpForwardLarge
            | VideoVolumeUp
            | VideoVolumeDown
            | VideoNextFile
            | VideoPrevFile
            | VideoMute
            | VideoAudioEffectsToggle
            | VideoNormalizeToggle
            | VideoPartVolumeToggle
            | VideoLoop
            | VideoAbRepeat
            | VideoAbRepeatSetStart
            | VideoAbRepeatSetEnd
            | VideoAbRepeatClear
            | VideoSpeedUp
            | VideoSpeedDown
            | VideoSpeedFineUp
            | VideoSpeedFineDown
            | VideoSpeedReset
            | VideoSpeedCycle
            | VideoRotateCw
            | VideoRotateCcw
            | VideoMarkerPrev
            | VideoMarkerNext
            | VideoPin
            | VideoPerfOverlay
            | VideoTileMode
            | VideoSeekStripCycle
            | VideoSeekStripToggle
            | VideoSeekStripNone
            | VideoSeekStripThumbnails
            | VideoTimelineRangeNarrower
            | VideoTimelineRangeWider
            | VideoSeekStripWaveform
            | VideoScaleFilterNext
            | VideoAnime4kRemeasure
            | VideoBookmark
            | VideoCapture
            | VideoAddToActiveBook
            | VideoAddToCollectionTarget
            | VideoCompareToggle
            | VideoCompareCycle
            | VideoCompareWipe
            | VideoCompareDiff
            | VideoAdjustSlot1
            | VideoAdjustSlot2
            | VideoAdjustSlot3
            | VideoAdjustSlot4
            | VideoAdjustSlot5
            | VideoAdjustSlot6
            | VideoAdjustSlot7
            | VideoAdjustSlot8
            | VideoAdjustSlot9
            | VideoAdjustSlot10
            | VideoToggleAudioMode
            | VideoNextAudioTrack
            | EraseConfirm
            | EraseConfirmPolygon
            | EraseRedo
            | EraseUndo
            | EraseDeleteShape
            | EraseToolSelect
            | EraseToolBrush
            | EraseToolBucket
            | EraseToolLasso
            | EraseToolPolygon
            | EraseToolVLine
            | EraseToolHLine
            | EraseToolLine
            | EraseToolRect
            | EraseToolEllipse
            | ErasePaintMode
            | EraseEraseMode
            | ConcealExit
            | ConcealConfirmPolygon
            | ConcealRedo
            | ConcealUndo
            | ConcealDeleteShape
            | ConcealPixelGrid
            | ConcealTypeCycle
            | ConcealPreset1
            | ConcealPreset2
            | ConcealPreset3
            | ConcealPreset4
            | ConcealPaintMode
            | ConcealEraseMode
            | ConcealToolSelect
            | ConcealToolBrush
            | ConcealToolBucket
            | ConcealToolLasso
            | ConcealToolPolygon
            | ConcealToolLine
            | ConcealToolVLine
            | ConcealToolHLine
            | ConcealToolRect
            | ConcealToolEllipse
            | CropExecute
            | SnsSplitExecute
            | TextConfirm
            | TextRedo
            | TextUndo
            | LaShowSource
            | LaShowMask
            | LaPaintAdd
            | LaPaintErase
            | LaToolBrush
            | LaToolBucket
            | LaToolEdgeBrush
            | LaToolGapFill
            | LaToolLasso
            | LaToolPolygon
            | LaToolSelect
            | LaToolLine
            | LaToolVLine
            | LaToolHLine
            | LaToolRect
            | LaToolEllipse
            | LaConfirmPolygon
            | LaDeleteShape => KeyTrigger::Press,
        }
    }

    /// Actions whose repeated physical presses are safe and meaningful as
    /// steps opt in here. Toggles, dialogs, destructive operations,
    /// and other one-shot commands remain single-dispatch by default.
    pub fn press_multiplicity(self) -> PressMultiplicity {
        use KeyAction::*;
        match self {
            FsCtrlNavPrev | FsCtrlNavNext | FsListOrderPrev | FsListOrderNext | FsSiblingPrev
            | FsSiblingNext => PressMultiplicity::EachPhysicalPress,
            _ => PressMultiplicity::SinglePerFrame,
        }
    }

    pub fn default_chords(self) -> ChordList {
        use KeyAction::*;
        use KeySlot::*;
        match self {
            GlobalLocalSearch => ChordList::one(Chord::ctrl(F)),
            GlobalFavSearch => ChordList::one(Chord::ctrl(S)),
            GlobalMetadataSearch => ChordList::one(Chord::ctrl(G)),
            GlobalEverythingSearch => ChordList::one(Chord::ctrl(R)),
            GlobalOpenFolder => ChordList::one(Chord::ctrl(O)),
            ToggleDetachedViewerMode => ChordList::one(Chord::key(F12)),
            ToggleOtherMediaPlayback => ChordList::one(Chord::shift(Space)),
            ViewCvdSimToggle => ChordList::one(Chord::ctrl_alt(V)),
            ToggleAlwaysOnTop
            | ViewCvdSimCycle
            | ViewCvdSimProtan
            | ViewCvdSimDeutan
            | ViewCvdSimTritan
            | ViewCvdSimAchromat
            | ClearVideoMediaMemory
            | ClearBookResumePositions
            | ScriptSlot1
            | ScriptSlot2
            | ScriptSlot3
            | ScriptSlot4
            | ScriptSlot5
            | ScriptSlot6
            | ScriptSlot7
            | ScriptSlot8
            | ScriptSlot9
            | ScriptSlot10
            | ScriptSlot11
            | ScriptSlot12
            | ScriptSlot13
            | ScriptSlot14
            | ScriptSlot15
            | ScriptSlot16
            | ScriptSlot17
            | ScriptSlot18
            | ScriptSlot19
            | ScriptSlot20
            | GridScriptSlot1
            | GridScriptSlot2
            | GridScriptSlot3
            | GridScriptSlot4
            | GridScriptSlot5
            | GridScriptSlot6
            | GridScriptSlot7
            | GridScriptSlot8
            | GridScriptSlot9
            | GridScriptSlot10
            | GridScriptSlot11
            | GridScriptSlot12
            | GridScriptSlot13
            | GridScriptSlot14
            | GridScriptSlot15
            | GridScriptSlot16
            | GridScriptSlot17
            | GridScriptSlot18
            | GridScriptSlot19
            | GridScriptSlot20
            | FsImageScriptSlot1
            | FsImageScriptSlot2
            | FsImageScriptSlot3
            | FsImageScriptSlot4
            | FsImageScriptSlot5
            | FsImageScriptSlot6
            | FsImageScriptSlot7
            | FsImageScriptSlot8
            | FsImageScriptSlot9
            | FsImageScriptSlot10
            | FsImageScriptSlot11
            | FsImageScriptSlot12
            | FsImageScriptSlot13
            | FsImageScriptSlot14
            | FsImageScriptSlot15
            | FsImageScriptSlot16
            | FsImageScriptSlot17
            | FsImageScriptSlot18
            | FsImageScriptSlot19
            | FsImageScriptSlot20
            | FsVideoScriptSlot1
            | FsVideoScriptSlot2
            | FsVideoScriptSlot3
            | FsVideoScriptSlot4
            | FsVideoScriptSlot5
            | FsVideoScriptSlot6
            | FsVideoScriptSlot7
            | FsVideoScriptSlot8
            | FsVideoScriptSlot9
            | FsVideoScriptSlot10
            | FsVideoScriptSlot11
            | FsVideoScriptSlot12
            | FsVideoScriptSlot13
            | FsVideoScriptSlot14
            | FsVideoScriptSlot15
            | FsVideoScriptSlot16
            | FsVideoScriptSlot17
            | FsVideoScriptSlot18
            | FsVideoScriptSlot19
            | FsVideoScriptSlot20 => ChordList::EMPTY,
            UndoLastAction => ChordList::one(Chord::ctrl(Z)),
            HelpShowContextShortcuts => ChordList::one(Chord::shift(Slash)),
            GridFavoritePrev
            | GridFavoriteNext
            | GridManageFavorites
            | GridBookPrev
            | GridBookNext
            | GridOpenActiveBook
            | GridManageBooks
            | GridCollectionPrev
            | GridCollectionNext
            | GridOpenCollectionTarget
            | GridManageCollections
            | GridOpenBook1
            | GridOpenBook2
            | GridOpenBook3
            | GridOpenBook4
            | GridOpenBook5
            | GridOpenBook6
            | GridOpenBook7
            | GridOpenBook8
            | GridOpenBook9
            | GridOpenBook10
            | GridOpenBook11
            | GridOpenBook12
            | GridOpenBook13
            | GridOpenBook14
            | GridOpenBook15
            | GridOpenBook16
            | GridOpenBook17
            | GridOpenBook18
            | GridOpenBook19
            | GridOpenBook20
            | GridOpenCollection1
            | GridOpenCollection2
            | GridOpenCollection3
            | GridOpenCollection4
            | GridOpenCollection5
            | GridOpenCollection6
            | GridOpenCollection7
            | GridOpenCollection8
            | GridOpenCollection9
            | GridOpenCollection10
            | GridOpenCollection11
            | GridOpenCollection12
            | GridOpenCollection13
            | GridOpenCollection14
            | GridOpenCollection15
            | GridOpenCollection16
            | GridOpenCollection17
            | GridOpenCollection18
            | GridOpenCollection19
            | GridOpenCollection20
            | GridOpenFavorite1
            | GridOpenFavorite2
            | GridOpenFavorite3
            | GridOpenFavorite4
            | GridOpenFavorite5
            | GridOpenFavorite6
            | GridOpenFavorite7
            | GridOpenFavorite8
            | GridOpenFavorite9
            | GridOpenFavorite10
            | GridOpenFavorite11
            | GridOpenFavorite12
            | GridOpenFavorite13
            | GridOpenFavorite14
            | GridOpenFavorite15
            | GridOpenFavorite16
            | GridOpenFavorite17
            | GridOpenFavorite18
            | GridOpenFavorite19
            | GridOpenFavorite20
            | GridOpenDriveC
            | GridOpenDriveD
            | GridOpenDriveE
            | GridOpenDriveF
            | GridOpenDriveG
            | GridOpenDriveH
            | GridOpenDriveI
            | GridOpenDriveJ
            | GridOpenDriveK
            | GridOpenDriveL
            | GridOpenDriveM
            | GridOpenDriveN
            | GridOpenDriveO
            | GridOpenDriveP
            | GridOpenDriveQ
            | GridOpenDriveR
            | GridOpenDriveS
            | GridOpenDriveT
            | GridOpenDriveU
            | GridOpenDriveV
            | GridOpenDriveW
            | GridOpenDriveX
            | GridOpenDriveY
            | GridOpenDriveZ
            | GridOpenCurrentDriveRoot
            | GridSwitchDriveC
            | GridSwitchDriveD
            | GridSwitchDriveE
            | GridSwitchDriveF
            | GridSwitchDriveG
            | GridSwitchDriveH
            | GridSwitchDriveI
            | GridSwitchDriveJ
            | GridSwitchDriveK
            | GridSwitchDriveL
            | GridSwitchDriveM
            | GridSwitchDriveN
            | GridSwitchDriveO
            | GridSwitchDriveP
            | GridSwitchDriveQ
            | GridSwitchDriveR
            | GridSwitchDriveS
            | GridSwitchDriveT
            | GridSwitchDriveU
            | GridSwitchDriveV
            | GridSwitchDriveW
            | GridSwitchDriveX
            | GridSwitchDriveY
            | GridSwitchDriveZ
            | GridOpenLocationDriveList
            | GridOpenLocationReadingHistory
            | GridOpenLocationRating1
            | GridOpenLocationRating2
            | GridOpenLocationRating3
            | GridOpenLocationRating4
            | GridOpenLocationRating5
            | GridOpenLocationBooksRoot
            | GridOpenLocationDesktop
            | GridOpenLocationPictures
            | GridOpenLocationDownloads
            | GridClearRecentFolders
            | GridClearSearchInputHistory
            | GridClearReadingHistory
            | GridClearQuickFolderSlots
            | GridTogglePinnedTag1
            | GridTogglePinnedTag2
            | GridTogglePinnedTag3
            | GridTogglePinnedTag4
            | GridTogglePinnedTag5
            | GridTogglePinnedTag6
            | GridTogglePinnedTag7
            | GridTogglePinnedTag8
            | GridTogglePinnedTag9
            | GridTogglePinnedTag10
            | GridTogglePinnedTag11
            | GridTogglePinnedTag12
            | GridTogglePinnedTag13
            | GridTogglePinnedTag14
            | GridTogglePinnedTag15
            | GridTogglePinnedTag16
            | GridTogglePinnedTag17
            | GridTogglePinnedTag18
            | GridTogglePinnedTag19
            | GridTogglePinnedTag20 => ChordList::EMPTY,
            // Tool registration order is user-defined, and assigning defaults for ten
            // slots would collide with existing shortcuts. Keep all picker/slot actions
            // assignable but unbound by default.
            ExternalToolPicker
            | ExternalTool1
            | ExternalTool2
            | ExternalTool3
            | ExternalTool4
            | ExternalTool5
            | ExternalTool6
            | ExternalTool7
            | ExternalTool8
            | ExternalTool9
            | ExternalTool10
            | ExternalToolForContainer => ChordList::EMPTY,
            GridSelectAll => ChordList::one(Chord::ctrl(A)),
            GridDeselect => ChordList::two(Chord::ctrl(D), Chord::ctrl_shift(A)),
            GridCutFiles => ChordList::one(Chord::ctrl(X)),
            GridCopyFiles => ChordList::one(Chord::ctrl(C)),
            GridCopyPath => ChordList::EMPTY,
            GridCopyFileName => ChordList::EMPTY,
            GridSearchNameEverything => ChordList::EMPTY,
            GridSearchNameMetadata => ChordList::EMPTY,
            GridSearchNameLocal => ChordList::EMPTY,
            GridUseNamePart => ChordList::EMPTY,
            GridHelpAskManual => ChordList::EMPTY,
            GridCopyImage => ChordList::EMPTY,
            GridCopyEditedImage => ChordList::EMPTY,
            GridOpenFolderInExplorer => ChordList::EMPTY,
            GridJumpToFolder => ChordList::EMPTY,
            GridJumpToBookFolder => ChordList::EMPTY,
            GridMinimizeWindow => ChordList::EMPTY,
            GridCloseMainWindow => ChordList::EMPTY,
            GridQuitApplication => ChordList::EMPTY,
            GridToggleSnapshotLock => ChordList::EMPTY,
            GridScrollTop => ChordList::EMPTY,
            GridScrollBottom => ChordList::EMPTY,
            GridOpenFavoritePicker => ChordList::EMPTY,
            GridCopyEditBundle => ChordList::EMPTY,
            GridPasteEditBundle => ChordList::EMPTY,

            GridRefBoardPlaceImage => ChordList::EMPTY,
            GridToggleCheck => ChordList::one(Chord::key(Space)),
            GridDelete => ChordList::one(Chord::key(Delete)),
            GridRename | GridReload | GridOrganizeFiles => ChordList::EMPTY,
            GridOpenSelected => ChordList::one(Chord::key(Enter)),
            GridOpenSelectedAsPage | GridOpenSelectedAsList => ChordList::EMPTY,
            GridOpenExternalPlayer => ChordList::one(Chord::shift(Enter)),
            GridParentFolder => ChordList::two(Chord::key(Backspace), Chord::alt(Up)),
            GridPhysicalParentFolder => ChordList::EMPTY,
            GridHistoryBack => ChordList::one(Chord::alt(Left)),
            GridHistoryForward => ChordList::one(Chord::alt(Right)),
            GridMoveFirst => ChordList::one(Chord::key(Home)),
            GridMoveLast => ChordList::one(Chord::key(End)),
            GridPagePrev => ChordList::one(Chord::key(PageUp)),
            GridPageNext => ChordList::one(Chord::key(PageDown)),
            GridTreeFolderPrev => ChordList::one(Chord::ctrl(Up)),
            GridTreeFolderNext => ChordList::one(Chord::ctrl(Down)),
            GridSiblingFolderPrev => ChordList::one(Chord::ctrl(PageUp)),
            GridSiblingFolderNext => ChordList::one(Chord::ctrl(PageDown)),
            GridToggleMaximize => ChordList::one(Chord::key(F11)),
            GridToggleFolderTreePane => ChordList::one(Chord::key(F)),
            GridToggleStackMode => ChordList::EMPTY,
            GridEnterFolderManualOrder => ChordList::EMPTY,
            GridConvertEpubToPdf => ChordList::EMPTY,
            GridTagApply => ChordList::one(Chord::key(T)),
            GridTagView => ChordList::one(Chord::ctrl(T)),
            GridRotateCw => ChordList::one(Chord::key(R)),
            GridRotateCcw => ChordList::one(Chord::key(L)),
            GridPin => ChordList::one(Chord::key(P)),
            GridComparePin => ChordList::one(Chord::key(X)),
            GridAddToActiveBook => ChordList::one(Chord::ctrl(B)),
            GridAddToCollectionTarget => ChordList::EMPTY,
            // フルスクリーンの `FsExport` と同じ既定キーだが、別 action として持つ。
            // 一方へまとめると、利用者が保存済みの上書き (action 名がキー) の意味が
            // 黙って変わる。
            GridExportSelection => ChordList::one(Chord::ctrl(E)),
            GridCombineSelection | GridFlipbook | GridCombineReopen => ChordList::EMPTY,
            GridColumnCount1 => alt_digit_pair(Num1, Numpad1),
            GridColumnCount2 => alt_digit_pair(Num2, Numpad2),
            GridColumnCount3 => alt_digit_pair(Num3, Numpad3),
            GridColumnCount4 => alt_digit_pair(Num4, Numpad4),
            GridColumnCount5 => alt_digit_pair(Num5, Numpad5),
            GridColumnCount6 => alt_digit_pair(Num6, Numpad6),
            GridColumnCount7 => alt_digit_pair(Num7, Numpad7),
            GridColumnCount8 => alt_digit_pair(Num8, Numpad8),
            GridColumnCount9 => alt_digit_pair(Num9, Numpad9),
            GridColumnCount10 => alt_digit_pair(Num0, Numpad0),
            GridColumnCount11 | GridColumnCount12 | GridColumnCount13 | GridColumnCount14
            | GridColumnCount15 | GridColumnCount16 | GridColumnCount17 | GridColumnCount18
            | GridColumnCount19 | GridColumnCount20 => ChordList::EMPTY,
            GridToggleDetailsView => ChordList::one(Chord::alt(Minus)),
            GridOpenPreferences | GridOpenOperationCustomize => ChordList::EMPTY,
            GridAdjustSlot1 => ctrl_digit_pair(Num1, Numpad1),
            GridAdjustSlot2 => ctrl_digit_pair(Num2, Numpad2),
            GridAdjustSlot3 => ctrl_digit_pair(Num3, Numpad3),
            GridAdjustSlot4 => ctrl_digit_pair(Num4, Numpad4),
            GridAdjustSlot5 => ctrl_digit_pair(Num5, Numpad5),
            GridAdjustSlot6 => ctrl_digit_pair(Num6, Numpad6),
            GridAdjustSlot7 => ctrl_digit_pair(Num7, Numpad7),
            GridAdjustSlot8 => ctrl_digit_pair(Num8, Numpad8),
            GridAdjustSlot9 => ctrl_digit_pair(Num9, Numpad9),
            GridAdjustSlot10 => ctrl_digit_pair(Num0, Numpad0),
            GridClearAdjust => ChordList::two(Chord::ctrl(Backspace), Chord::key(Q)),
            GridApplyErase1 => ChordList::one(Chord::key(F7)),
            GridApplyErase2 => ChordList::one(Chord::key(F8)),
            GridApplyConceal1 => ChordList::one(Chord::key(F9)),
            GridApplyConceal2 => ChordList::one(Chord::key(F10)),
            GridDeleteEraseMask => ChordList::two(Chord::shift(F7), Chord::shift(F8)),
            GridDeleteConcealMask => ChordList::two(Chord::shift(F9), Chord::shift(F10)),
            FsOpenFolderInExplorer => ChordList::EMPTY,
            FsMinimizeWindow => ChordList::EMPTY,
            FsQuitApplication => ChordList::EMPTY,
            FsOpenFavoritePicker => ChordList::EMPTY,
            FsZoomModeToggle => ChordList::EMPTY,
            FsToggleMetadata => ChordList::two(Chord::key(I), Chord::key(Tab)),
            FsPageOverviewToggle => ChordList::one(Chord::key(O)),
            FsPageOverviewConfirm => ChordList::one(Chord::key(Enter)),
            FsPageOverviewPagePrev => ChordList::one(Chord::key(PageUp)),
            FsPageOverviewPageNext => ChordList::one(Chord::key(PageDown)),
            FsPageOverviewFirst => ChordList::one(Chord::key(Home)),
            FsPageOverviewLast => ChordList::one(Chord::key(End)),
            FsPageOverviewColumnsLess => ChordList::EMPTY,
            FsPageOverviewColumnsMore => ChordList::EMPTY,
            FsClose => ChordList::one(Chord::key(Enter)),
            FsBackToList => ChordList::one(Chord::key(Backspace)),
            FsToggleWindowMode => ChordList::one(Chord::key(F11)),
            FsDisplayMirrorToggle => ChordList::EMPTY,
            FsJumpFirst => ChordList::one(Chord::key(Home)),
            FsJumpLast => ChordList::one(Chord::key(End)),
            FsCtrlNavPrev => ChordList::one(Chord::ctrl(Up)),
            FsCtrlNavNext => ChordList::one(Chord::ctrl(Down)),
            FsListOrderPrev => ChordList::one(Chord::ctrl_shift(Up)),
            FsListOrderNext => ChordList::one(Chord::ctrl_shift(Down)),
            FsSiblingPrev => ChordList::one(Chord::ctrl(PageUp)),
            FsSiblingNext => ChordList::one(Chord::ctrl(PageDown)),
            FsSiblingPrevLast | FsListOrderPrevLast => ChordList::EMPTY,
            FsPagePrev | FsPageNext => ChordList::EMPTY,
            FsFixedJumpPrev => ChordList::one(Chord::shift(Left)),
            FsFixedJumpNext => ChordList::one(Chord::shift(Right)),
            FsFixedJumpPrevNoRtl => ChordList::one(Chord::key(PageUp)),
            FsFixedJumpNextNoRtl => ChordList::one(Chord::key(PageDown)),
            FsPageJumpBackSmall
            | FsPageJumpForwardSmall
            | FsPageJumpBackMedium
            | FsPageJumpForwardMedium
            | FsPageJumpBackLarge
            | FsPageJumpForwardLarge => ChordList::EMPTY,
            FsStackJumpPrev => ChordList::one(Chord::shift(Up)),
            FsStackJumpNext => ChordList::one(Chord::shift(Down)),
            RatingItem1 => ChordList::one(Chord::key(F1)),
            RatingItem2 => ChordList::one(Chord::key(F2)),
            RatingItem3 => ChordList::one(Chord::key(F3)),
            RatingItem4 => ChordList::one(Chord::key(F4)),
            RatingItem5 => ChordList::one(Chord::key(F5)),
            RatingItemClear => ChordList::one(Chord::key(F6)),
            RatingItemStepUp | RatingItemStepDown => ChordList::EMPTY,
            RatingContainer1 => ChordList::one(Chord::shift(F1)),
            RatingContainer2 => ChordList::one(Chord::shift(F2)),
            RatingContainer3 => ChordList::one(Chord::shift(F3)),
            RatingContainer4 => ChordList::one(Chord::shift(F4)),
            RatingContainer5 => ChordList::one(Chord::shift(F5)),
            RatingContainerClear => ChordList::one(Chord::shift(F6)),
            RatingContainerStepUp | RatingContainerStepDown => ChordList::EMPTY,
            RatingBookPreferred1
            | RatingBookPreferred2
            | RatingBookPreferred3
            | RatingBookPreferred4
            | RatingBookPreferred5
            | RatingBookPreferredClear
            | RatingBookPreferredStepUp
            | RatingBookPreferredStepDown => ChordList::EMPTY,
            FsContinuousScrollForward => ChordList::one(Chord::key(PageDown)),
            FsContinuousScrollBack => ChordList::one(Chord::key(PageUp)),
            FsSpreadShiftLeft => ChordList::one(Chord::ctrl(Left)),
            FsSpreadShiftRight => ChordList::one(Chord::ctrl(Right)),
            FsSpreadShiftPrev | FsSpreadShiftNext | FsSpreadStepPrev | FsSpreadStepNext => {
                ChordList::EMPTY
            }
            FsTogglePageAfterCoverAlone | FsToggleLastPageAlone => ChordList::EMPTY,
            FsSlideshow => ChordList::one(Chord::key(S)),
            FsSeekStripToggle => ChordList::one(Chord::shift(S)),
            FsSpaceCheck => ChordList::one(Chord::key(Space)),
            FsCapture => ChordList::one(Chord::ctrl(S)),
            FsAddToActiveBook => ChordList::one(Chord::ctrl(B)),
            FsAddToCollectionTarget => ChordList::EMPTY,
            FsExport => ChordList::one(Chord::ctrl(E)),
            FsCopyEditedImage => ChordList::EMPTY,
            FsCopyEditBundle => ChordList::EMPTY,
            FsPasteEditBundle => ChordList::EMPTY,

            FsRefBoardPlaceImage => ChordList::EMPTY,
            FsCopyFiles => ChordList::EMPTY,
            FsCopyPath => ChordList::EMPTY,
            FsCopyFileName => ChordList::EMPTY,
            FsCopyImage => ChordList::EMPTY,
            FsCopyExif => ChordList::EMPTY,
            FsCompareToggle => ChordList::one(Chord::key(X)),
            FsCompareCycle => ChordList::one(Chord::key(C)),
            FsCompareWipe => ChordList::one(Chord::shift(C)),
            FsCompareDiff => ChordList::one(Chord::alt(C)),
            FsRotateCw => ChordList::one(Chord::key(R)),
            FsRotateCcw => ChordList::one(Chord::key(L)),
            // Z は ZipPla 風の全画面ズームモード (KeyHold) に明け渡し、画像分析モードは
            // Shift+Z へ移動・アクション名も FsImageAnalysis へ改名した (v2.0.0、旧 `FsAnalysis`
            // のカスタム割当は未知アクションとして無視され、新既定へ移行する)。
            FsImageAnalysis => ChordList::one(Chord::shift(Z)),
            FsScrubZoomHold => ChordList::one(Chord::ctrl(Space)),
            FsZoomMode => ChordList::one(Chord::key(Z)),
            FsPanorama => ChordList::one(Chord::key(V)),
            FsPanoramaProjection => ChordList::one(Chord::shift(V)),
            FsResetView => ChordList::EMPTY,
            FsDepthParallax => ChordList::one(Chord::key(D)),
            FsFisheyeIn | FsFisheyeOut | FsPlaneTiltReset => ChordList::EMPTY,
            FsNavigatorToggle => ChordList::one(Chord::alt(N)),
            FsPageTurnAnimationToggle => ChordList::EMPTY,
            FsNavigatorHold => ChordList::one(Chord::modifier(ModKind::Alt)),
            FsPixelGrid => ChordList::one(Chord::key(G)),
            FsLoupeLockToggle => ChordList::one(Chord::key(M)),
            FsLoupeHold => ChordList::one(Chord::modifier(ModKind::Shift)),
            FsOriginalPreviewHold => ChordList::one(Chord::modifier(ModKind::RightCtrl)),
            FsEraseMode => ChordList::one(Chord::key(E)),
            FsLocalAdjustMode => ChordList::one(Chord::ctrl(G)),
            FsConcealMode => ChordList::one(Chord::ctrl(M)),
            FsTextMode => ChordList::one(Chord::ctrl(T)),
            FsSnsSplitMode => ChordList::EMPTY,
            FsBookBookmark => ChordList::one(Chord::key(B)),
            FsBgCycle => ChordList::one(Chord::shift(B)),
            FsPin => ChordList::one(Chord::key(P)),
            FsSpreadSingle => digit_pair(Num1, Numpad1),
            FsViewSpread | FsViewLandscapeSplit => ChordList::EMPTY,
            FsSpreadLtr => digit_pair(Num2, Numpad2),
            FsSpreadLtrCover => digit_pair(Num3, Numpad3),
            FsSpreadRtl => digit_pair(Num4, Numpad4),
            FsSpreadRtlCover => digit_pair(Num5, Numpad5),
            FsSpreadSplitLtr => digit_pair(Num8, Numpad8),
            FsSpreadSplitRtl => digit_pair(Num9, Numpad9),
            FsReadingFlowCycle => digit_pair(Num6, Numpad6),
            FsReadingDirectionToggle => digit_pair(Num7, Numpad7),
            FsFitModeCycle => digit_pair(Num0, Numpad0),
            FsZoomIn => ChordList::two(Chord::key(Period), Chord::key(NumpadAdd)),
            FsZoomOut => ChordList::two(Chord::key(Comma), Chord::key(NumpadSubtract)),
            FsPageNScrollNext => ChordList::one(Chord::key(K)),
            FsPageNScrollPrev => ChordList::one(Chord::key(J)),
            FsPageScrollUp
            | FsPageScrollDown
            | FsPageScrollLeft
            | FsPageScrollRight
            | FsPageScrollOrTurnNext
            | FsPageScrollOrTurnPrev => ChordList::EMPTY,
            FsAiModelNext => ChordList::one(Chord::key(U)),
            FsAiModelPrev => ChordList::one(Chord::shift(U)),
            FsAiModelReset => ChordList::one(Chord::alt(U)),
            FsMangaScopeCycle | FsMangaScaleCycle => ChordList::EMPTY,
            FsAiModelAuto
            | FsAiModelRealEsrganX4Plus
            | FsAiModelRealEsrganAnime6B
            | FsAiModelRealCugan4x
            | FsAiModelNmkdSiax4x
            | FsAiModelRealEsrGeneralV3 => ChordList::EMPTY,
            FsDenoiseCycle => ChordList::one(Chord::key(N)),
            FsPostFilterNext => ChordList::one(Chord::key(T)),
            FsPostFilterPrev => ChordList::one(Chord::shift(T)),
            FsPostFilterReset => ChordList::one(Chord::alt(T)),
            FsPostFilterNearest
            | FsPostFilterUpscaleSharp
            | FsPostFilterUpscaleAnime
            | FsPostFilterUpscalePixelArt
            | FsPostFilterCrtSimple
            | FsPostFilterCrtFull
            | FsPostFilterCrtArcade
            | FsPostFilterDither1bit
            | FsPostFilterGameBoy
            | FsPostFilterPc98
            | FsPostFilterGameGear
            | FsPostFilterFamicom
            | FsPostFilterMegaDrive
            | FsPostFilterMsx2Plus
            | FsPostFilterSfc
            | FsPostFilterComboFamicomCrt
            | FsPostFilterComboPc98Crt
            | FsPostFilterComboMsx2PlusCrt
            | FsPostFilterComboMegaDriveCrt
            | FsPostFilterComboSfcCrt
            | FsPostFilterSepia
            | FsPostFilterMonoNeutral
            | FsPostFilterMonoCool
            | FsPostFilterMonoWarm
            | FsPostFilterWarmTone
            | FsPostFilterCoolTone
            | FsPostFilterTealOrange
            | FsPostFilterKodakPortra
            | FsPostFilterFujiVelvia
            | FsPostFilterBleachBypass
            | FsPostFilterCrossProcess
            | FsPostFilterVintage
            | FsPostFilterFilmGrain
            | FsPostFilterVignette
            | FsPostFilterLightLeak
            | FsPostFilterSoftFocus
            | FsPostFilterHalftone
            | FsPostFilterOilPaint
            | FsPostFilterSketch
            | FsPostFilterPseudoColor4
            | FsPostFilterPseudoColorSkin
            | FsPostFilterSharpen => ChordList::EMPTY,
            FsAdjustSlot1 => ctrl_digit_pair(Num1, Numpad1),
            FsAdjustSlot2 => ctrl_digit_pair(Num2, Numpad2),
            FsAdjustSlot3 => ctrl_digit_pair(Num3, Numpad3),
            FsAdjustSlot4 => ctrl_digit_pair(Num4, Numpad4),
            FsAdjustSlot5 => ctrl_digit_pair(Num5, Numpad5),
            FsAdjustSlot6 => ctrl_digit_pair(Num6, Numpad6),
            FsAdjustSlot7 => ctrl_digit_pair(Num7, Numpad7),
            FsAdjustSlot8 => ctrl_digit_pair(Num8, Numpad8),
            FsAdjustSlot9 => ctrl_digit_pair(Num9, Numpad9),
            FsAdjustSlot10 => ctrl_digit_pair(Num0, Numpad0),
            FsAdjustSlotDefault1 => ctrl_alt_digit_pair(Num1, Numpad1),
            FsAdjustSlotDefault2 => ctrl_alt_digit_pair(Num2, Numpad2),
            FsAdjustSlotDefault3 => ctrl_alt_digit_pair(Num3, Numpad3),
            FsAdjustSlotDefault4 => ctrl_alt_digit_pair(Num4, Numpad4),
            FsAdjustSlotDefault5 => ctrl_alt_digit_pair(Num5, Numpad5),
            FsAdjustSlotDefault6 => ctrl_alt_digit_pair(Num6, Numpad6),
            FsAdjustSlotDefault7 => ctrl_alt_digit_pair(Num7, Numpad7),
            FsAdjustSlotDefault8 => ctrl_alt_digit_pair(Num8, Numpad8),
            FsAdjustSlotDefault9 => ctrl_alt_digit_pair(Num9, Numpad9),
            FsAdjustSlotDefault10 => ctrl_alt_digit_pair(Num0, Numpad0),
            FsAdjustCopyGlobalDefaultToFavorite => {
                ChordList::two(Chord::ctrl_alt(Minus), Chord::ctrl_alt(NumpadSubtract))
            }
            FsClearAdjust => ChordList::two(Chord::ctrl(Backspace), Chord::key(Q)),
            FsApplyErase1 => ChordList::one(Chord::key(F7)),
            FsApplyErase2 => ChordList::one(Chord::key(F8)),
            FsApplyConceal1 => ChordList::one(Chord::key(F9)),
            FsApplyConceal2 => ChordList::one(Chord::key(F10)),
            FsDeleteEraseMask => ChordList::two(Chord::shift(F7), Chord::shift(F8)),
            FsDeleteConcealMask => ChordList::two(Chord::shift(F9), Chord::shift(F10)),
            VideoExternalPlayer => ChordList::one(Chord::shift(Enter)),
            VideoCloseFullscreen => ChordList::EMPTY,
            VideoPlayPause => ChordList::two(Chord::key(Space), Chord::key(Enter)),
            VideoSeekStart => ChordList::one(Chord::key(W)),
            VideoSeekBackSmall => ChordList::one(Chord::shift(Left)),
            VideoSeekForwardSmall => ChordList::one(Chord::shift(Right)),
            VideoSeekBackMedium | VideoSeekForwardMedium => ChordList::EMPTY,
            VideoSeekBackLarge => ChordList::one(Chord::ctrl(Left)),
            VideoSeekForwardLarge => ChordList::one(Chord::ctrl(Right)),
            VideoFrameStepBack => ChordList::one(Chord::ctrl_shift(Left)),
            VideoFrameStepForward => ChordList::one(Chord::ctrl_shift(Right)),
            VideoFrameJumpBackSmall
            | VideoFrameJumpForwardSmall
            | VideoFrameJumpBackMedium
            | VideoFrameJumpForwardMedium
            | VideoFrameJumpBackLarge
            | VideoFrameJumpForwardLarge => ChordList::EMPTY,
            VideoVolumeUp => ChordList::one(Chord::shift(Up)),
            VideoVolumeDown => ChordList::one(Chord::shift(Down)),
            VideoNextFile => ChordList::one(Chord::key(Down)),
            VideoPrevFile => ChordList::one(Chord::key(Up)),
            VideoMute => ChordList::one(Chord::key(M)),
            VideoAudioEffectsToggle => ChordList::one(Chord::shift(M)),
            VideoNormalizeToggle | VideoPartVolumeToggle => ChordList::EMPTY,
            VideoLoop => ChordList::one(Chord::key(L)),
            VideoAbRepeat => ChordList::one(Chord::shift(L)),
            VideoAbRepeatSetStart | VideoAbRepeatSetEnd | VideoAbRepeatClear => ChordList::EMPTY,
            VideoSpeedUp => ChordList::one(Chord::key(CloseBracket)),
            VideoSpeedDown => ChordList::one(Chord::key(OpenBracket)),
            VideoSpeedFineUp | VideoSpeedFineDown | VideoSpeedReset | VideoSpeedCycle => {
                ChordList::EMPTY
            }
            VideoRotateCw => ChordList::one(Chord::key(R)),
            VideoRotateCcw => ChordList::one(Chord::shift(R)),
            VideoMarkerPrev => ChordList::one(Chord::key(J)),
            VideoMarkerNext => ChordList::one(Chord::key(K)),
            VideoPin => ChordList::one(Chord::key(P)),
            VideoPerfOverlay => ChordList::one(Chord::key(F)),
            VideoTileMode => ChordList::one(Chord::key(S)),
            VideoSeekStripCycle => ChordList::one(Chord::shift(S)),
            VideoSeekStripToggle
            | VideoSeekStripNone
            | VideoSeekStripThumbnails
            | VideoTimelineRangeNarrower
            | VideoTimelineRangeWider
            | VideoSeekStripWaveform => ChordList::EMPTY,
            VideoScaleFilterNext => ChordList::one(Chord::key(T)),
            VideoAnime4kRemeasure => ChordList::EMPTY,
            VideoBookmark => ChordList::one(Chord::key(B)),
            VideoCapture => ChordList::one(Chord::ctrl(S)),
            VideoAddToActiveBook => ChordList::one(Chord::ctrl(B)),
            VideoAddToCollectionTarget => ChordList::EMPTY,
            VideoCompareToggle => ChordList::one(Chord::key(X)),
            VideoCompareCycle => ChordList::one(Chord::key(C)),
            VideoCompareWipe => ChordList::one(Chord::shift(C)),
            VideoCompareDiff => ChordList::one(Chord::alt(C)),
            VideoAdjustSlot1 => ctrl_digit_pair(Num1, Numpad1),
            VideoAdjustSlot2 => ctrl_digit_pair(Num2, Numpad2),
            VideoAdjustSlot3 => ctrl_digit_pair(Num3, Numpad3),
            VideoAdjustSlot4 => ctrl_digit_pair(Num4, Numpad4),
            VideoAdjustSlot5 => ctrl_digit_pair(Num5, Numpad5),
            VideoAdjustSlot6 => ctrl_digit_pair(Num6, Numpad6),
            VideoAdjustSlot7 => ctrl_digit_pair(Num7, Numpad7),
            VideoAdjustSlot8 => ctrl_digit_pair(Num8, Numpad8),
            VideoAdjustSlot9 => ctrl_digit_pair(Num9, Numpad9),
            VideoAdjustSlot10 => ctrl_digit_pair(Num0, Numpad0),
            // Z: 動画→音声モードのトグル。画像の Z (FsZoomMode) とは別コンテキスト (FsVideo) なので競合しない。
            VideoToggleAudioMode => ChordList::one(Chord::key(Z)),
            VideoNextAudioTrack => ChordList::EMPTY,
            EraseConfirm => ChordList::one(Chord::key(E)),
            EraseConfirmPolygon => ChordList::one(Chord::key(Enter)),
            EraseRedo => ChordList::two(Chord::ctrl(Y), Chord::ctrl_shift(Z)),
            EraseUndo => ChordList::one(Chord::ctrl(Z)),
            EraseDeleteShape => ChordList::one(Chord::key(Delete)),
            EraseToolSelect => ChordList::one(Chord::key(S)),
            EraseToolBrush => ChordList::one(Chord::key(B)),
            EraseToolBucket => ChordList::one(Chord::key(K)),
            EraseToolLasso => ChordList::one(Chord::key(L)),
            EraseToolPolygon => ChordList::one(Chord::key(P)),
            EraseToolVLine => ChordList::one(Chord::key(V)),
            EraseToolHLine => ChordList::one(Chord::key(H)),
            EraseToolLine => ChordList::one(Chord::key(I)),
            EraseToolRect => ChordList::one(Chord::key(R)),
            EraseToolEllipse => ChordList::one(Chord::key(O)),
            ErasePaintMode => ChordList::one(Chord::key(D)),
            EraseEraseMode => ChordList::one(Chord::key(F)),
            EraseScrubZoomHold => ChordList::one(Chord::ctrl(Space)),
            EraseSpacePan => ChordList::one(Chord::key(Space)),
            ErasePreviewHold | ConcealPreviewHold => ChordList::one(Chord::key(Tab)),
            ConcealExit => ChordList::one(Chord::ctrl(M)),
            ConcealConfirmPolygon => ChordList::one(Chord::key(Enter)),
            ConcealRedo => ChordList::two(Chord::ctrl(Y), Chord::ctrl_shift(Z)),
            ConcealUndo => ChordList::one(Chord::ctrl(Z)),
            ConcealDeleteShape => ChordList::one(Chord::key(Delete)),
            ConcealPixelGrid => ChordList::one(Chord::key(G)),
            ConcealTypeCycle => ChordList::one(Chord::key(T)),
            ConcealPreset1 => digit_pair(Num1, Numpad1),
            ConcealPreset2 => digit_pair(Num2, Numpad2),
            ConcealPreset3 => digit_pair(Num3, Numpad3),
            ConcealPreset4 => digit_pair(Num4, Numpad4),
            ConcealPaintMode => ChordList::one(Chord::key(D)),
            ConcealEraseMode => ChordList::one(Chord::key(F)),
            ConcealToolSelect => ChordList::one(Chord::key(S)),
            ConcealToolBrush => ChordList::one(Chord::key(B)),
            ConcealToolBucket => ChordList::one(Chord::key(K)),
            ConcealToolLasso => ChordList::one(Chord::key(L)),
            ConcealToolPolygon => ChordList::one(Chord::key(P)),
            ConcealToolLine => ChordList::one(Chord::key(I)),
            ConcealToolVLine => ChordList::one(Chord::key(V)),
            ConcealToolHLine => ChordList::one(Chord::key(H)),
            ConcealToolRect => ChordList::one(Chord::key(R)),
            ConcealToolEllipse => ChordList::one(Chord::key(O)),
            ConcealScrubZoomHold => ChordList::one(Chord::ctrl(Space)),
            ConcealSpacePan => ChordList::one(Chord::key(Space)),
            CropForceCreateHold => ChordList::one(Chord::modifier(ModKind::Ctrl)),
            CropScrubZoomHold => ChordList::one(Chord::ctrl(Space)),
            CropSpacePan => ChordList::one(Chord::key(Space)),
            CropExecute => ChordList::one(Chord::ctrl(E)),
            SnsSplitExecute => ChordList::EMPTY,
            TextConfirm => ChordList::one(Chord::ctrl(T)),
            TextRedo => ChordList::two(Chord::ctrl(Y), Chord::ctrl_shift(Z)),
            TextUndo => ChordList::one(Chord::ctrl(Z)),
            TextScrubZoomHold => ChordList::one(Chord::ctrl(Space)),
            TextSpacePan => ChordList::one(Chord::key(Space)),
            LaShowSource => ChordList::one(Chord::key(Q)),
            LaShowMask => ChordList::one(Chord::key(W)),
            LaPaintAdd => ChordList::one(Chord::key(D)),
            LaPaintErase => ChordList::one(Chord::key(F)),
            LaToolBrush => ChordList::one(Chord::key(B)),
            LaToolBucket => ChordList::one(Chord::key(K)),
            LaToolEdgeBrush => ChordList::one(Chord::key(A)),
            LaToolGapFill => ChordList::one(Chord::key(G)),
            LaToolLasso => ChordList::one(Chord::key(L)),
            LaToolPolygon => ChordList::one(Chord::key(P)),
            LaToolSelect => ChordList::one(Chord::key(S)),
            LaToolLine => ChordList::one(Chord::key(I)),
            LaToolVLine => ChordList::one(Chord::key(V)),
            LaToolHLine => ChordList::one(Chord::key(H)),
            LaToolRect => ChordList::one(Chord::key(R)),
            LaToolEllipse => ChordList::one(Chord::key(O)),
            LaConfirmPolygon => ChordList::one(Chord::key(Enter)),
            LaDeleteShape => ChordList::one(Chord::key(Delete)),
            LaScrubZoomHold => ChordList::one(Chord::ctrl(Space)),
            LaSpacePan => ChordList::one(Chord::key(Space)),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Keymap {
    overrides: HashMap<KeyAction, Vec<Chord>>,
    resolved_overrides: HashMap<KeyAction, Vec<Chord>>,
    warnings: Vec<String>,
    plain_arrow_candidates: [Vec<KeyAction>; 4],
}

impl Default for Keymap {
    fn default() -> Self {
        Self::with_arrow_candidates(HashMap::new(), Vec::new())
    }
}

/// The limited inputs accepted by the edit-history ownership exception.
#[derive(Clone, Copy, Debug)]
pub(crate) enum EditHistoryKey {
    Action(KeyAction),
    MetaRedo,
    PolygonVertexUndo,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DiagnosticChordPressSnapshot {
    pub viewport: egui::ViewportId,
    pub frame_active: bool,
    pub frame_had_key_down: bool,
    pub win32_viewport_key_down: bool,
    pub win32_viewport_chord_down: bool,
    pub win32_any_key_down_source: Option<egui::ViewportId>,
    pub egui_key_down: bool,
    pub egui_chord_down: bool,
    pub egui_fallback_allowed: bool,
    pub frame_active_blocks_egui_fallback: bool,
    pub result: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageTurnPressKind {
    InitialPress,
    AutoRepeat,
}

/// The edge consumed by a single-dispatch action, without a later OS key-state read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ActionPressInput {
    /// Script actions have no physical key operation.
    pub operation_id: Option<crate::key_input::KeyOperationId>,
    pub kind: PageTurnPressKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PageTurnKeyInput {
    pub operation_id: crate::key_input::KeyOperationId,
    pub kind: PageTurnPressKind,
    pub chord: Chord,
    pub still_held: bool,
    pub viewport: egui::ViewportId,
}

/// What the page-turn edge consumed in a pass said about the key still being down.
///
/// The burst that lowers page-turn quality while the reader holds a key also asks the OS whether
/// the key is down - but it asks *after* the edge has been consumed, from the code that decides
/// how the resulting move is drawn. A key released in that gap makes the two answers contradict
/// each other about one event: the move was accepted because the key was held, then presented as
/// though it were a lone press, so the page it lands on skips the stand-in and arrives at full
/// quality a quarter of a second later. Observed on a real keyboard 2026-08-15; the synthetic
/// harness never produced the gap.
///
/// The edge caused the move, so the edge's answer is the one that describes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PageTurnEdgeHold {
    frame_nr: u64,
    still_held: bool,
}

fn page_turn_edge_hold_id(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("page_turn_edge_hold", viewport))
}

/// Leave the edge's own answer to "is the key still down" where the rest of the pass can find it.
///
/// A held edge wins over a released one within a pass: if any page-turn chord was still down when
/// it was consumed, the reader is still holding a page-turn key, whatever a second chord's edge
/// said.
pub(crate) fn record_page_turn_edge_hold(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    still_held: bool,
) {
    let frame_nr = ctx.cumulative_frame_nr();
    let id = page_turn_edge_hold_id(viewport);
    ctx.data_mut(|data| {
        let still_held = still_held
            || data
                .get_temp::<PageTurnEdgeHold>(id)
                .is_some_and(|previous| previous.frame_nr == frame_nr && previous.still_held);
        data.insert_temp(
            id,
            PageTurnEdgeHold {
                frame_nr,
                still_held,
            },
        );
    });
}

/// The answer the page-turn edge gave in this pass, if a page-turn edge was consumed at all.
///
/// `None` on passes with no page-turn edge - ordinary frames, mouse and touch navigation - where
/// asking the OS directly is still the only thing to do.
pub(crate) fn page_turn_edge_hold_this_frame(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
) -> Option<bool> {
    let frame_nr = ctx.cumulative_frame_nr();
    ctx.data(|data| data.get_temp::<PageTurnEdgeHold>(page_turn_edge_hold_id(viewport)))
        .filter(|mark| mark.frame_nr == frame_nr)
        .map(|mark| mark.still_held)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PageTurnConsumeResult {
    NoMatch,
    Trigger(PageTurnKeyInput),
    DroppedReleasedRepeat(PageTurnKeyInput),
    #[cfg(all(windows, feature = "test-script"))]
    ScriptAction {
        action: KeyAction,
        viewport: egui::ViewportId,
    },
}

impl PageTurnConsumeResult {
    pub(crate) const fn should_navigate(self) -> bool {
        match self {
            Self::Trigger(_) => true,
            #[cfg(all(windows, feature = "test-script"))]
            Self::ScriptAction { .. } => true,
            Self::NoMatch | Self::DroppedReleasedRepeat(_) => false,
        }
    }
}

/// Compact operation names shared by the customization UI and agent views.
pub(crate) fn compact_key_action_label(action: KeyAction) -> String {
    let desc = action.description();
    let label = match action {
        KeyAction::GridCopyPath => "パスをコピー",
        KeyAction::GridCopyFileName | KeyAction::FsCopyFileName => "ファイル名をコピー",
        KeyAction::GlobalLocalSearch => "現在地フィルタ",
        KeyAction::GlobalFavSearch => "コンテナ検索",
        KeyAction::GlobalMetadataSearch => "アイテム検索",
        KeyAction::GlobalOpenFolder => "フォルダを開く",
        KeyAction::ClearVideoMediaMemory => "再生位置・視聴済み・音声トラック選択を全件クリア",
        KeyAction::ClearBookResumePositions => "本の読書位置を全件クリア",
        KeyAction::ToggleDetachedViewerMode => "別ウィンドウ",
        KeyAction::HelpShowContextShortcuts => "ショートカット一覧",
        KeyAction::GridSelectAll => "表示中を全チェック",
        _ => desc,
    };
    compact_operation_label(label)
}

const COMPACT_OPERATION_LABEL_SUFFIXES: &[&str] = &[
    // 「順に」の副詞だけを残さない。一般の「…にする」は簡潔なラベルとして残す。
    "を順に切り替える",
    "を切り替える",
    "に切り替える",
    "を表示する",
    "を開始または終了する",
    "を開始または確定する",
    "する",
];

pub(crate) fn compact_operation_label(label: &str) -> String {
    compact_operation_label_with_suffixes(label, COMPACT_OPERATION_LABEL_SUFFIXES)
}

pub(crate) fn compact_operation_label_with_suffixes(label: &str, suffixes: &[&str]) -> String {
    let mut compact = label
        .replace("選択中またはチェック済みの", "")
        .replace("選択中またはチェック済み画像の", "")
        .replace("選択中またはチェック済み画像に", "")
        .replace("現在の表示画像を", "")
        .replace("現在の動画フレームを", "")
        .replace("現在の動画を", "")
        .replace("現在の再生位置を", "")
        .replace("現在の画像または動画に", "")
        .replace("現在の画像または動画の", "")
        .replace("現在のフォルダまたはZIP/PDF本体に", "")
        .replace("現在のフォルダまたはZIP/PDF本体の", "")
        .replace("現在の画像の", "")
        .replace("現在の画像を", "")
        .replace("現在の項目を", "")
        .replace("現在のページを", "")
        .replace("現在ページの", "")
        .replace("現在ページに", "")
        .replace("選択中の画像を", "")
        .replace("選択中の項目を", "")
        .replace("選択中の", "")
        .replace("表示中の", "");
    for suffix in suffixes {
        if compact.ends_with(suffix) {
            let len = compact.len() - suffix.len();
            compact.truncate(len);
            break;
        }
    }
    let compact = compact.trim();
    const COMMAND_OVERVIEW_LABEL_MAX_CHARS: usize = 34;
    if compact.chars().count() <= COMMAND_OVERVIEW_LABEL_MAX_CHARS {
        compact.to_string()
    } else {
        let mut out: String = compact
            .chars()
            .take(COMMAND_OVERVIEW_LABEL_MAX_CHARS - 1)
            .collect();
        out.push('…');
        out
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KeymapSettings {
    #[serde(default)]
    pub overrides: Vec<KeyBindingOverride>,
    #[serde(default)]
    pub legacy_ini_migration_done: bool,
    #[serde(default)]
    pub legacy_ini_backup: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct KeyBindingOverride {
    pub action: String,
    #[serde(default)]
    pub chords: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LegacyKeymapIniImport {
    pub changed: bool,
    pub imported: bool,
    pub backup_path: Option<PathBuf>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IniTemplateKind {
    UserConfig,
    DefaultReference,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RatingKey {
    pub family: RatingTargetFamily,
    pub edit: RatingEdit,
}

pub const GRID_ACTIVE_SCOPES: &[CommandScope] =
    &[KeyContext::Global, KeyContext::Grid, KeyContext::Rating];

pub const FS_IMAGE_ACTIVE_SCOPES: &[CommandScope] = &[
    KeyContext::Global,
    KeyContext::FsCommon,
    KeyContext::Rating,
    KeyContext::FsImage,
];

pub const FS_VIDEO_ACTIVE_SCOPES: &[CommandScope] = &[
    KeyContext::Global,
    KeyContext::FsCommon,
    KeyContext::Rating,
    KeyContext::FsVideo,
];

/// Scope selection alone does not authorize every Global/FsCommon command in the overview.
pub const FS_PAGE_OVERVIEW_ACTIVE_SCOPES: &[CommandScope] = &[
    KeyContext::Global,
    KeyContext::FsCommon,
    KeyContext::FsPageOverview,
];

/// Potential executable actions, in dispatch priority order. Runtime presentation and
/// navigation gates may remove actions, but must not add actions outside this set.
/// Fixed Escape cancellation precedes this list; fixed cursor navigation follows it.
pub const FS_PAGE_OVERVIEW_ACTION_PRIORITY: &[KeyAction] = &[
    KeyAction::ToggleOtherMediaPlayback,
    KeyAction::HelpShowContextShortcuts,
    KeyAction::FsPageOverviewToggle,
    KeyAction::FsToggleWindowMode,
    KeyAction::ToggleDetachedViewerMode,
    KeyAction::ToggleAlwaysOnTop,
    KeyAction::ViewCvdSimToggle,
    KeyAction::ViewCvdSimCycle,
    KeyAction::ViewCvdSimProtan,
    KeyAction::ViewCvdSimDeutan,
    KeyAction::ViewCvdSimTritan,
    KeyAction::ViewCvdSimAchromat,
    KeyAction::FsCtrlNavPrev,
    KeyAction::FsCtrlNavNext,
    KeyAction::FsSiblingPrev,
    KeyAction::FsSiblingNext,
    KeyAction::FsPageOverviewConfirm,
    KeyAction::FsPageOverviewPagePrev,
    KeyAction::FsPageOverviewPageNext,
    KeyAction::FsPageOverviewFirst,
    KeyAction::FsPageOverviewLast,
    KeyAction::FsPageOverviewColumnsLess,
    KeyAction::FsPageOverviewColumnsMore,
];

pub fn page_overview_action_allowed(action: KeyAction) -> bool {
    FS_PAGE_OVERVIEW_ACTION_PRIORITY.contains(&action)
}

pub fn command_scopes_overlap(a: CommandScope, b: CommandScope) -> bool {
    a == b
        || OPERATION_SCREENS
            .iter()
            .any(|screen| screen.scopes.contains(&a) && screen.scopes.contains(&b))
}

fn native_video_shortcut_action(action: KeyAction) -> bool {
    action != KeyAction::FsPageOverviewToggle
        && (matches!(
            action.context(),
            KeyContext::FsCommon | KeyContext::FsVideo | KeyContext::Rating
        ) || matches!(
            action,
            KeyAction::ToggleDetachedViewerMode
                | KeyAction::ToggleAlwaysOnTop
                | KeyAction::ViewCvdSimToggle
                | KeyAction::ViewCvdSimCycle
                | KeyAction::ViewCvdSimProtan
                | KeyAction::ViewCvdSimDeutan
                | KeyAction::ViewCvdSimTritan
                | KeyAction::ViewCvdSimAchromat
                | KeyAction::ToggleOtherMediaPlayback
                | KeyAction::ClearVideoMediaMemory
                | KeyAction::ClearBookResumePositions
        ) || matches!(
            action,
            KeyAction::ScriptSlot1
                | KeyAction::ScriptSlot2
                | KeyAction::ScriptSlot3
                | KeyAction::ScriptSlot4
                | KeyAction::ScriptSlot5
                | KeyAction::ScriptSlot6
                | KeyAction::ScriptSlot7
                | KeyAction::ScriptSlot8
                | KeyAction::ScriptSlot9
                | KeyAction::ScriptSlot10
                | KeyAction::ScriptSlot11
                | KeyAction::ScriptSlot12
                | KeyAction::ScriptSlot13
                | KeyAction::ScriptSlot14
                | KeyAction::ScriptSlot15
                | KeyAction::ScriptSlot16
                | KeyAction::ScriptSlot17
                | KeyAction::ScriptSlot18
                | KeyAction::ScriptSlot19
                | KeyAction::ScriptSlot20
        ))
}

#[test]
fn operation_script_slots_are_native_shortcuts_without_expanding_other_globals() {
    for action in KeyAction::all()
        .iter()
        .copied()
        .filter(|action| action.ini_name().starts_with("ScriptSlot"))
    {
        assert!(native_video_shortcut_action(action), "{action:?}");
    }
    assert!(!native_video_shortcut_action(KeyAction::GlobalLocalSearch));
    assert!(!native_video_shortcut_action(
        KeyAction::FsPageOverviewToggle
    ));
    for (prefix, expected) in [
        ("GridScriptSlot", false),
        ("FsImageScriptSlot", false),
        ("FsVideoScriptSlot", true),
    ] {
        for number in 1..=20 {
            let action = KeyAction::from_ini_name(&format!("{prefix}{number}")).unwrap();
            assert_eq!(native_video_shortcut_action(action), expected, "{action:?}");
        }
    }
}

fn is_overlay_edit_scope(scope: CommandScope) -> bool {
    matches!(
        scope,
        KeyContext::Erase
            | KeyContext::Conceal
            | KeyContext::Crop
            | KeyContext::SnsSplit
            | KeyContext::Text
            | KeyContext::LocalAdjust
    )
}

fn help_context_shortcuts_overlaps_scope(action: KeyAction, scope: CommandScope) -> bool {
    action == KeyAction::HelpShowContextShortcuts && is_overlay_edit_scope(scope)
}

pub(crate) fn actions_can_overlap(first: KeyAction, second: KeyAction) -> bool {
    // Local overview actions coexist only with the finite executable set. The toggle
    // also exists in ordinary still-image viewing, but never in video or edit modes.
    if first.context() == KeyContext::FsPageOverview
        || second.context() == KeyContext::FsPageOverview
    {
        return page_overview_action_allowed(first) && page_overview_action_allowed(second);
    }
    if first == KeyAction::FsPageOverviewToggle || second == KeyAction::FsPageOverviewToggle {
        return (page_overview_action_allowed(first) && page_overview_action_allowed(second))
            || (FS_IMAGE_ACTIVE_SCOPES.contains(&first.context())
                && FS_IMAGE_ACTIVE_SCOPES.contains(&second.context()));
    }
    command_scopes_overlap(first.context(), second.context())
        || help_context_shortcuts_overlaps_scope(first, second.context())
        || help_context_shortcuts_overlaps_scope(second, first.context())
}

/// One owner for screen identity, labels and simultaneously active scopes.
/// This describes potential shortcuts, not runtime viewport admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OperationScreenId {
    Grid,
    Image,
    Video,
    PageOverview,
    Erase,
    Conceal,
    Crop,
    SnsSplit,
    Text,
    LocalAdjust,
}
impl OperationScreenId {
    pub fn name(self) -> &'static str {
        OPERATION_SCREENS
            .iter()
            .find(|s| s.id == self)
            .unwrap()
            .name
    }
    pub fn label(self) -> &'static str {
        OPERATION_SCREENS
            .iter()
            .find(|s| s.id == self)
            .unwrap()
            .label
    }
    pub fn from_name(name: &str) -> Option<Self> {
        OPERATION_SCREENS
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.id)
    }
    pub fn all() -> impl Iterator<Item = Self> {
        OPERATION_SCREENS.iter().map(|s| s.id)
    }
    pub fn is_edit(self) -> bool {
        !matches!(
            self,
            Self::Grid | Self::Image | Self::Video | Self::PageOverview
        )
    }
    /// Screens without a shipped mouse/ring field of their own (stored in `screens`).
    pub fn is_added(self) -> bool {
        !matches!(self, Self::Grid | Self::Image | Self::Video)
    }
}
pub(crate) struct OperationScreen {
    pub(crate) id: OperationScreenId,
    pub(crate) name: &'static str,
    pub(crate) label: &'static str,
    pub(crate) scopes: &'static [CommandScope],
}

pub(crate) const OPERATION_SCREENS: &[OperationScreen] = &[
    OperationScreen {
        id: OperationScreenId::Grid,
        name: "grid",
        label: "一覧",
        scopes: GRID_ACTIVE_SCOPES,
    },
    OperationScreen {
        id: OperationScreenId::Image,
        name: "image_fullscreen",
        label: "画像",
        scopes: FS_IMAGE_ACTIVE_SCOPES,
    },
    OperationScreen {
        id: OperationScreenId::Video,
        name: "video_fullscreen",
        label: "動画・音声",
        scopes: FS_VIDEO_ACTIVE_SCOPES,
    },
    OperationScreen {
        id: OperationScreenId::PageOverview,
        name: "page_overview",
        label: "ページ一覧",
        scopes: FS_PAGE_OVERVIEW_ACTIVE_SCOPES,
    },
    OperationScreen {
        id: OperationScreenId::Erase,
        name: "erase",
        label: "消しゴム",
        scopes: &[KeyContext::Erase],
    },
    OperationScreen {
        id: OperationScreenId::Conceal,
        name: "conceal",
        label: "隠蔽加工",
        scopes: &[KeyContext::Conceal],
    },
    OperationScreen {
        id: OperationScreenId::Crop,
        name: "crop",
        label: "切り取り",
        scopes: &[KeyContext::Crop],
    },
    OperationScreen {
        id: OperationScreenId::SnsSplit,
        name: "sns_split",
        label: "SNS 分割",
        scopes: &[KeyContext::SnsSplit],
    },
    OperationScreen {
        id: OperationScreenId::Text,
        name: "text",
        label: "テキスト",
        scopes: &[KeyContext::Text],
    },
    OperationScreen {
        id: OperationScreenId::LocalAdjust,
        name: "local_adjust",
        label: "補正レイヤー",
        scopes: &[KeyContext::LocalAdjust],
    },
];

pub(crate) fn action_active_on_screen(action: KeyAction, screen: &str) -> bool {
    let Some(screen) = OPERATION_SCREENS.iter().find(|entry| entry.name == screen) else {
        return false;
    };
    if matches!(
        action,
        KeyAction::FsOpenFolderInExplorer
            | KeyAction::FsMinimizeWindow
            | KeyAction::FsQuitApplication
            | KeyAction::FsOpenFavoritePicker
    ) {
        return matches!(screen.name, "image_fullscreen" | "video_fullscreen");
    }
    if matches!(
        action,
        KeyAction::FsCopyEditBundle | KeyAction::FsPasteEditBundle
    ) {
        return screen.name == "image_fullscreen";
    }
    let scopes = screen.scopes;
    if scopes.contains(&KeyContext::FsPageOverview) {
        return page_overview_action_allowed(action);
    }
    if action == KeyAction::FsPageOverviewToggle {
        return screen.name == "image_fullscreen";
    }
    scopes.contains(&action.context())
        || scopes
            .iter()
            .any(|scope| help_context_shortcuts_overlaps_scope(action, *scope))
}

pub(crate) fn reserved_labels_for_screen(chord: Chord, screen: Option<&str>) -> Vec<String> {
    RESERVED_BINDINGS
        .iter()
        .filter(|binding| {
            binding.matches_chord(chord)
                && screen.is_none_or(|screen| {
                    OPERATION_SCREENS
                        .iter()
                        .find(|entry| entry.name == screen)
                        .is_some_and(|entry| {
                            binding.scope == KeyContext::Global
                                || entry.scopes.contains(&binding.scope)
                        })
                })
        })
        .map(|binding| binding.kind.label().to_owned())
        .collect()
}

/// Lookup accepts modifier-only chords too; action-specific validation is done
/// separately for writes and conflict previews.
pub(crate) fn parse_operation_chord(text: &str) -> Result<Chord, String> {
    if text.trim().is_empty() || text.trim().eq_ignore_ascii_case("none") {
        return Err("key にキーを 1 つ指定してください".into());
    }
    parse_chord(text)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BindingConflictKind {
    Hard,
    ActiveOverlap,
    TriggerMismatch,
    Reserved,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BindingConflict {
    pub kind: BindingConflictKind,
    pub chord: Chord,
    pub action: KeyAction,
    pub other_action: Option<KeyAction>,
    pub scope: CommandScope,
    pub other_scope: CommandScope,
    pub trigger: KeyTrigger,
    pub other_trigger: KeyTrigger,
    pub reserved_kind: Option<ReservedBindingKind>,
}

impl BindingConflict {
    fn warning(self) -> String {
        let chord = self.chord.display_name();
        match self.kind {
            BindingConflictKind::Reserved => format!(
                "binding warning: '{}' uses reserved shortcut {} ({}) in overlapping scope [{}]",
                self.action.ini_name(),
                chord,
                self.reserved_kind
                    .map_or("固定入力", ReservedBindingKind::label),
                self.scope.ini_name()
            ),
            BindingConflictKind::Hard
            | BindingConflictKind::ActiveOverlap
            | BindingConflictKind::TriggerMismatch => {
                let Some(other) = self.other_action else {
                    return format!(
                        "binding warning: '{}' uses {} in overlapping scope [{}]",
                        self.action.ini_name(),
                        chord,
                        self.scope.ini_name()
                    );
                };
                format!(
                    "binding warning: '{}' and '{}' both use {} ({:?}; [{}]/{:?} vs [{}]/{:?})",
                    self.action.ini_name(),
                    other.ini_name(),
                    chord,
                    self.kind,
                    self.scope.ini_name(),
                    self.trigger,
                    self.other_scope.ini_name(),
                    self.other_trigger
                )
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct EffectiveBinding {
    action: KeyAction,
    scope: CommandScope,
    trigger: KeyTrigger,
    chord: Chord,
    customized: bool,
}

/// 固定入力の種別。表示名の所有者はこの enum だけにし、判定は表示文字列ではなく種別で行う。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ReservedBindingKind {
    EscapeNavigation,
    PlainArrowNavigation,
    GridRangeSelection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlainArrowNotice {
    None,
    Conflict,
    ReplacesNavigation,
}

impl ReservedBindingKind {
    /// 操作カスタマイズ画面と警告ログに出す表示名。
    /// 固定側は keymap から解除できないので、その事実を名前自体に含める。
    pub fn label(self) -> &'static str {
        match self {
            Self::EscapeNavigation => "Esc の固定操作（戻る / キャンセル、解除不可）",
            Self::PlainArrowNavigation => "修飾なし矢印の固定ナビゲーション（解除不可）",
            Self::GridRangeSelection => "サムネイル一覧の Shift+矢印範囲選択（解除不可）",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct ReservedBinding {
    scope: CommandScope,
    trigger: KeyTrigger,
    chord: Chord,
    kind: ReservedBindingKind,
}

impl ReservedBinding {
    fn matches_chord(self, chord: Chord) -> bool {
        if self.kind == ReservedBindingKind::EscapeNavigation {
            let Chord::Key {
                ctrl,
                shift,
                alt,
                key: KeyName::Esc,
            } = chord
            else {
                return false;
            };
            return crate::keyboard_input::fixed_escape_modifiers_match(egui::Modifiers {
                ctrl,
                shift,
                alt,
                ..Default::default()
            });
        }
        self.chord == chord
    }
}

const RESERVED_BINDINGS: &[ReservedBinding] = &[
    ReservedBinding {
        scope: KeyContext::Global,
        trigger: KeyTrigger::Press,
        chord: Chord::key(KeyName::Esc),
        kind: ReservedBindingKind::EscapeNavigation,
    },
    ReservedBinding {
        scope: KeyContext::Global,
        trigger: KeyTrigger::Press,
        chord: Chord::key(KeyName::Left),
        kind: ReservedBindingKind::PlainArrowNavigation,
    },
    ReservedBinding {
        scope: KeyContext::Global,
        trigger: KeyTrigger::Press,
        chord: Chord::key(KeyName::Right),
        kind: ReservedBindingKind::PlainArrowNavigation,
    },
    ReservedBinding {
        scope: KeyContext::Global,
        trigger: KeyTrigger::Press,
        chord: Chord::key(KeyName::Up),
        kind: ReservedBindingKind::PlainArrowNavigation,
    },
    ReservedBinding {
        scope: KeyContext::Global,
        trigger: KeyTrigger::Press,
        chord: Chord::key(KeyName::Down),
        kind: ReservedBindingKind::PlainArrowNavigation,
    },
    ReservedBinding {
        scope: KeyContext::Grid,
        trigger: KeyTrigger::Press,
        chord: Chord::shift(KeyName::Left),
        kind: ReservedBindingKind::GridRangeSelection,
    },
    ReservedBinding {
        scope: KeyContext::Grid,
        trigger: KeyTrigger::Press,
        chord: Chord::shift(KeyName::Right),
        kind: ReservedBindingKind::GridRangeSelection,
    },
    ReservedBinding {
        scope: KeyContext::Grid,
        trigger: KeyTrigger::Press,
        chord: Chord::shift(KeyName::Up),
        kind: ReservedBindingKind::GridRangeSelection,
    },
    ReservedBinding {
        scope: KeyContext::Grid,
        trigger: KeyTrigger::Press,
        chord: Chord::shift(KeyName::Down),
        kind: ReservedBindingKind::GridRangeSelection,
    },
];

fn reserved_binding_overlaps_scope(
    binding_scope: CommandScope,
    reserved_scope: CommandScope,
) -> bool {
    reserved_scope == KeyContext::Global || command_scopes_overlap(binding_scope, reserved_scope)
}

/// A shortcut token whose wrapper depends only on the key names.
pub fn format_shortcut_key_token(keys: &str) -> String {
    format_shortcut_key_token_with(keys, keys)
}

/// Wrap `inner` (keys plus explanatory text), inspecting only `keys`.
pub fn format_shortcut_key_token_with(keys: &str, inner: &str) -> String {
    if inner.trim().is_empty() {
        String::new()
    } else if keys.contains('[') || keys.contains(']') {
        format!("(キー: {inner})")
    } else {
        format!("[{inner}]")
    }
}

/// Shared suffix for user-configurable shortcut names on every UI surface.
pub fn format_shortcut_label(label: &str, keys: Option<&str>) -> String {
    match keys {
        Some(keys) if !keys.trim().is_empty() => {
            format!("{label} {}", format_shortcut_key_token(keys))
        }
        _ => label.to_owned(),
    }
}

// New defaults in this list yield to any explicit assignment, across all screens.
// Raw overrides remain untouched: yielding is neither customization nor persistence.
const YIELDING_DEFAULT_ACTIONS: &[KeyAction] = &[KeyAction::ToggleOtherMediaPlayback];

#[cfg(test)]
#[path = "keymap/yielding_defaults_tests.rs"]
mod yielding_defaults_tests;

fn resolve_yielding_defaults(
    overrides: &HashMap<KeyAction, Vec<Chord>>,
) -> HashMap<KeyAction, Vec<Chord>> {
    let mut resolved = overrides.clone();
    for &action in YIELDING_DEFAULT_ACTIONS {
        if overrides.contains_key(&action) {
            continue;
        }
        let defaults: Vec<_> = action.default_chords().iter().collect();
        let retained: Vec<_> = defaults
            .iter()
            .copied()
            .filter(|chord| !overrides.values().any(|custom| custom.contains(chord)))
            .collect();
        if retained != defaults {
            resolved.insert(action, retained);
        }
    }
    resolved
}

impl Keymap {
    fn with_arrow_candidates(
        overrides: HashMap<KeyAction, Vec<Chord>>,
        warnings: Vec<String>,
    ) -> Self {
        let mut result = Self {
            resolved_overrides: resolve_yielding_defaults(&overrides),
            overrides,
            warnings,
            plain_arrow_candidates: Default::default(),
        };
        for action in KeyAction::all().iter().copied() {
            for chord in result.effective_chords(action) {
                for (index, key) in [KeyName::Left, KeyName::Right, KeyName::Up, KeyName::Down]
                    .into_iter()
                    .enumerate()
                {
                    if chord == Chord::key(key)
                        && !result.plain_arrow_candidates[index].contains(&action)
                    {
                        result.plain_arrow_candidates[index].push(action);
                    }
                }
            }
        }
        result
    }
    pub(crate) fn plain_arrow_press_in_pass(&self, ctx: &egui::Context, key: KeyName) -> bool {
        let chord = Chord::key(key);
        #[cfg(windows)]
        if crate::key_input::pressed_key_down(ctx.viewport_id(), |edge| {
            chord.matches_key_edge(edge)
        }) {
            return true;
        }
        ctx.input(|input| {
            input.events.iter().any(|event| {
                matches!(event,
            egui::Event::Key {key,modifiers,pressed:true,..} if chord.matches_egui(*key,*modifiers))
            })
        })
    }
    pub(crate) fn plain_arrow_candidates(&self, key: KeyName) -> &[KeyAction] {
        let index = match key {
            KeyName::Left => 0,
            KeyName::Right => 1,
            KeyName::Up => 2,
            KeyName::Down => 3,
            _ => return &[],
        };
        &self.plain_arrow_candidates[index]
    }
    #[cfg(test)]
    pub(crate) fn arrow_help_rows(
        &self,
        screen: OperationScreenId,
        keys: &str,
        fallback: &str,
    ) -> Vec<(String, String)> {
        self.arrow_help_rows_with(keys, fallback, |_, action| {
            crate::assigned_route::action_screens(action).contains(&screen)
        })
    }
    pub(crate) fn arrow_help_rows_with(
        &self,
        keys: &str,
        fallback: &str,
        mut receives: impl FnMut(KeyName, KeyAction) -> bool,
    ) -> Vec<(String, String)> {
        let mut assigned = Vec::new();
        let mut fixed = Vec::new();
        for token in keys.split(" / ") {
            let key = match token {
                "\u{2190}" => Some(KeyName::Left),
                "\u{2192}" => Some(KeyName::Right),
                "\u{2191}" => Some(KeyName::Up),
                "\u{2193}" => Some(KeyName::Down),
                _ => None,
            };
            let labels: Vec<_> = key
                .into_iter()
                .flat_map(|key| {
                    self.plain_arrow_candidates(key)
                        .iter()
                        .copied()
                        .filter(|action| receives(key, *action))
                        .map(KeyAction::description)
                        .collect::<Vec<_>>()
                })
                .collect();
            if labels.is_empty() {
                fixed.push(token);
            } else {
                assigned.push((token.to_owned(), labels.join(" / ")));
            }
        }
        if assigned.is_empty() {
            return vec![(keys.to_owned(), fallback.to_owned())];
        }
        if !fixed.is_empty() {
            assigned.insert(0, (fixed.join(" / "), fallback.to_owned()));
        }
        assigned
    }
    pub fn empty() -> Self {
        Self::default()
    }

    /// Agent views resolve action names once for raw-value lookup and reuse
    /// those identities here. Keep the normal chord parser and last-valid-row
    /// semantics, without formatting discarded conflict warning strings.
    pub(crate) fn from_resolved_overrides<'a>(
        bindings: impl IntoIterator<Item = (KeyAction, &'a [String])>,
    ) -> Self {
        let mut warnings = Vec::new();
        let mut overrides = HashMap::new();
        for (action, names) in bindings {
            if let Some(chords) = parse_setting_chords(action, names, &mut warnings) {
                overrides.insert(action, chords);
            }
        }
        Self::with_arrow_candidates(overrides, warnings)
    }

    pub fn from_settings(settings: &KeymapSettings) -> Self {
        let mut keymap = Self::for_assignment_preview(settings);
        keymap.append_binding_conflict_warnings();
        keymap
    }

    /// Dialog projections compute and present conflicts once, without also building warning strings.
    pub(crate) fn for_assignment_preview(settings: &KeymapSettings) -> Self {
        let mut warnings = Vec::new();
        let mut overrides = HashMap::new();
        for binding in &settings.overrides {
            let action_name = binding.action.trim();
            let Some(action) = KeyAction::parse_ini_name(action_name) else {
                warnings.push(format!("settings: unknown key action '{}'", binding.action));
                continue;
            };
            let chords = match parse_setting_chords(action, &binding.chords, &mut warnings) {
                Some(chords) => chords,
                None => continue,
            };
            if overrides.insert(action, chords).is_some() {
                warnings.push(format!(
                    "settings: duplicate override for '{}', using the last value",
                    action.ini_name()
                ));
            }
        }
        Self::with_arrow_candidates(overrides, warnings)
    }

    pub fn load_from_file(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_ini_str(&text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self::empty(),
            Err(err) => {
                let mut keymap = Self::empty();
                keymap.warnings.push(format!(
                    "failed to read keymap.ini ({}): {}",
                    path.display(),
                    err
                ));
                keymap
            }
        }
    }

    pub fn write_user_ini_if_missing(path: &Path) -> std::io::Result<bool> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }

        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(Self::user_ini_template().as_bytes()) {
                    let _ = std::fs::remove_file(path);
                    return Err(err);
                }
                Ok(true)
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(err) => Err(err),
        }
    }

    pub fn write_default_reference_ini(path: &Path) -> std::io::Result<bool> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }

        let text = Self::default_reference_ini();
        if std::fs::read_to_string(path).is_ok_and(|existing| existing == text) {
            return Ok(false);
        }
        std::fs::write(path, text)?;
        Ok(true)
    }

    pub fn from_ini_str(text: &str) -> Self {
        let mut warnings = Vec::new();
        let mut current_section: Option<KeyContext> = None;
        let mut grouped: HashMap<KeyAction, ParsedAction> = HashMap::new();

        for (line_idx, raw_line) in text.lines().enumerate() {
            let line_no = line_idx + 1;
            let line = strip_inline_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                let section_name = section.trim();
                current_section = KeyContext::parse(section_name);
                if current_section.is_none() {
                    warnings.push(format!(
                        "line {line_no}: unknown keymap section [{section_name}]"
                    ));
                }
                continue;
            }

            let Some((lhs, rhs)) = line.split_once('=') else {
                warnings.push(format!("line {line_no}: expected Action = Key"));
                continue;
            };
            let lhs = lhs.trim();
            let rhs = rhs.trim();
            let (action_name, slot) = match parse_action_lhs(lhs) {
                Ok(v) => v,
                Err(msg) => {
                    warnings.push(format!("line {line_no}: {msg}"));
                    continue;
                }
            };
            let Some(action) = KeyAction::parse_ini_name(action_name) else {
                warnings.push(format!(
                    "line {line_no}: unknown key action '{action_name}'"
                ));
                continue;
            };
            if let Some(section) = current_section
                && section != action.context()
            {
                warnings.push(format!(
                    "line {line_no}: action '{}' belongs to [{}], not [{}]",
                    action.ini_name(),
                    action.context().ini_name(),
                    section.ini_name()
                ));
            }

            let parsed = grouped.entry(action).or_default();
            if rhs.is_empty() || rhs.eq_ignore_ascii_case("none") {
                parsed.disabled = true;
                continue;
            }
            match parse_chord(rhs) {
                Ok(chord) => {
                    if let Err(msg) = chord.validate_for_action(action) {
                        warnings.push(format!(
                            "line {line_no}: '{}' ignored: {msg}",
                            action.ini_name()
                        ));
                        continue;
                    }
                    if parsed.chords.insert(slot, chord).is_some() {
                        warnings.push(format!(
                            "line {line_no}: duplicate slot .{slot} for '{}', using the last value",
                            action.ini_name()
                        ));
                    }
                }
                Err(msg) => warnings.push(format!("line {line_no}: {msg}")),
            }
        }

        let mut overrides = HashMap::new();
        for (action, parsed) in grouped {
            if parsed.disabled {
                if !parsed.chords.is_empty() {
                    warnings.push(format!(
                        "'{}' mixes 'none' with chord slots; disabling the action",
                        action.ini_name()
                    ));
                }
                overrides.insert(action, Vec::new());
                continue;
            }
            if parsed.chords.is_empty() {
                continue;
            }
            let chords: Vec<Chord> = parsed.chords.into_values().take(3).collect();
            overrides.insert(action, chords);
        }

        let mut keymap = Self::with_arrow_candidates(overrides, warnings);
        keymap.append_binding_conflict_warnings();
        keymap
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn override_chords(&self, action: KeyAction) -> Option<&[Chord]> {
        self.overrides.get(&action).map(Vec::as_slice)
    }

    /// Edit one assignment the way a rebuilt keymap would see it.
    #[cfg(test)]
    pub(crate) fn set_override_for_test(&mut self, action: KeyAction, chords: Vec<Chord>) {
        self.overrides.insert(action, chords);
        self.resolved_overrides = resolve_yielding_defaults(&self.overrides);
    }

    pub fn effective_chords(&self, action: KeyAction) -> Vec<Chord> {
        self.resolved_overrides
            .get(&action)
            .cloned()
            .unwrap_or_else(|| action.default_chords().iter().collect())
    }

    /// Return whether every physical part of `chord` is held right now.
    ///
    /// This is a level signal: key repeat does not make it alternate between
    /// true and false across frames.
    /// The caller supplies the owning viewport so physical Enter/NumpadEnter
    /// latches stay routed to the same viewer context as normal dispatch.
    #[cfg(windows)]
    pub(crate) fn key_held_chord_via_os(
        &self,
        permit: crate::keyboard_input::FocusedKeyStatePermit,
        chord: Chord,
    ) -> bool {
        let Some(name) = chord.key_name() else {
            return false;
        };
        let Some((ctrl, shift, alt)) = chord.key_modifiers() else {
            return false;
        };
        if modifier_held_via_os(permit, ModKind::Ctrl) != ctrl
            || modifier_held_via_os(permit, ModKind::Shift) != shift
            || modifier_held_via_os(permit, ModKind::Alt) != alt
        {
            return false;
        }
        key_held_via_os(permit.viewport(), name)
    }

    pub fn ui_chord_label(&self, action: KeyAction) -> Option<String> {
        self.effective_chords(action)
            .first()
            .map(|chord| chord.ui_parts(false).join("+"))
    }

    pub fn ui_key_parts(&self, action: KeyAction) -> Option<String> {
        self.effective_chords(action).first().map(|chord| {
            chord
                .ui_parts(true)
                .iter()
                .map(|part| format!("[{part}]"))
                .collect::<Vec<_>>()
                .join("+")
        })
    }

    pub fn ui_cycle_label(&self, label: &str, actions: &[(KeyAction, &str)]) -> String {
        let hints = actions
            .iter()
            .filter_map(|(action, desc)| self.ui_chord_label(*action).map(|key| (key, desc)))
            .collect::<Vec<_>>();
        if hints.is_empty() {
            label.to_owned()
        } else {
            let keys = hints
                .iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            let inner = hints
                .iter()
                .map(|(key, desc)| format!("{key}: {desc}"))
                .collect::<Vec<_>>()
                .join(" / ");
            format!("{label} {}", format_shortcut_key_token_with(&keys, &inner))
        }
    }

    /// Compress a group with identical modifiers without parsing display strings.
    pub fn ui_action_group_label(
        &self,
        actions: &[KeyAction],
        separator: &str,
        word_arrows: bool,
    ) -> Option<String> {
        let chords = actions
            .iter()
            .filter_map(|action| self.effective_chords(*action).first().copied())
            .collect::<Vec<_>>();
        let first = *chords.first()?;
        let mut prefix = first.ui_parts(false);
        prefix.pop();
        if chords.iter().all(|chord| {
            let mut parts = chord.ui_parts(false);
            parts.pop();
            chord.key_name().is_some() && parts == prefix
        }) {
            let mut parts = first.ui_parts(false);
            parts.pop();
            let keys = chords
                .iter()
                .map(|chord| {
                    if word_arrows {
                        match chord.key_name() {
                            Some(KeyName::Left) => return "左".to_owned(),
                            Some(KeyName::Right) => return "右".to_owned(),
                            _ => {}
                        }
                    }
                    chord.ui_parts(false).pop().unwrap()
                })
                .collect::<Vec<_>>()
                .join(separator);
            parts.push(keys);
            Some(parts.join("+"))
        } else {
            Some(
                chords
                    .iter()
                    .map(|chord| chord.ui_parts(false).join("+"))
                    .collect::<Vec<_>>()
                    .join(" / "),
            )
        }
    }

    pub fn multi_window_viewer_description(&self) -> String {
        format!(
            "画像を開くたびに、新しいウィンドウで開きます。閲覧中心の方のためのモードです。動画/音声は 1 つのメディアウィンドウで再生します。フルスクリーンへの切り替え{}も可能です。",
            self.ui_hint_prefix(KeyAction::FsToggleWindowMode, "（", "）")
        )
    }

    pub fn saved_mask_slots_hint(&self, kind: &str, actions: [KeyAction; 2]) -> String {
        let assigned = actions
            .into_iter()
            .enumerate()
            .filter(|(_, action)| !self.effective_chords(*action).is_empty())
            .collect::<Vec<_>>();
        let actions = assigned
            .iter()
            .map(|(_, action)| *action)
            .collect::<Vec<_>>();
        let Some(keys) = self.ui_action_group_label(&actions, "/", false) else {
            return String::new();
        };
        let slots = assigned
            .iter()
            .map(|(index, _)| (index + 1).to_string())
            .collect::<Vec<_>>()
            .join("/");
        format!("フルスクリーン中 {keys} で{kind}保存 {slots} を即適用")
    }

    pub fn metadata_index_label(&self) -> String {
        self.ui_action_parenthesis_label("アイテム索引", KeyAction::GlobalMetadataSearch)
    }

    pub fn metadata_search_description(&self) -> String {
        let key = self
            .ui_chord_label(KeyAction::GlobalMetadataSearch)
            .unwrap_or_else(|| "アイテム検索".to_owned());
        let index_label = self.metadata_index_label();
        format!(
            "{key} はお気に入りの「アイテム索引」を使い、画像 / PDF / 動画を\nファイル名・EXIF・AI プロンプト等で横断検索します。\nアイテム索引が作成されていないお気に入りは対象になりません。\n「お気に入り」→「編集」で、対象の行の「{index_label}」に\nチェックを入れてください。"
        )
    }

    pub fn ui_hint_prefix(&self, action: KeyAction, before: &str, after: &str) -> String {
        self.ui_chord_label(action)
            .map(|key| format!("{before}{key}{after}"))
            .unwrap_or_default()
    }

    pub fn ui_colon_label(&self, label: &str, action: KeyAction) -> String {
        self.ui_chord_label(action)
            .map(|key| format_shortcut_key_token_with(&key, &format!("{key}:{label}")))
            .unwrap_or_else(|| label.to_owned())
    }

    pub fn container_rating_phrase(&self) -> String {
        self.rating_chord_summary_label(true)
            .map(|keys| format!("の {keys} による"))
            .unwrap_or_else(|| "への".to_owned())
    }

    pub fn folder_advance_hint(&self) -> String {
        format!(
            "{}次のフォルダや本を開きます。先頭で前へ送ったときは止まります。",
            self.ui_hint_prefix(KeyAction::FsCtrlNavNext, "", " と同じ順で、")
        )
    }

    pub fn folder_advance_both_ways_hint(&self) -> String {
        format!(
            "先頭でさらに前へ送ると、{}前のフォルダや本を開き、最後のページから表示します。連結読みではスクロールで端に着いても移らず、縦連結の左右キーや横連結の上下キーなどでさらに前後の画像へ送ると移ります。",
            self.ui_hint_prefix(KeyAction::FsCtrlNavPrev, "", " と同じ順で")
        )
    }

    pub fn snapshot_scope_hint(&self) -> String {
        let keys = self
            .ui_action_group_label(
                &[
                    KeyAction::GlobalLocalSearch,
                    KeyAction::GlobalFavSearch,
                    KeyAction::GlobalMetadataSearch,
                ],
                "/",
                false,
            )
            .map(|keys| format!("/{keys}"))
            .unwrap_or_default();
        format!("現在の絞り込み結果をスナップショットに固定\n(★{keys} の結果範囲内のみで巡回)")
    }

    pub fn tree_navigation_hint(&self) -> String {
        let prefix = self
            .ui_action_group_label(
                &[KeyAction::GridTreeFolderPrev, KeyAction::GridTreeFolderNext],
                "/",
                false,
            )
            .map(|keys| format!("{keys} と同じく、"))
            .unwrap_or_default();
        format!("{prefix}深さ優先のツリー順で前後のフォルダへ移動します。")
    }

    pub fn empty_folder_hint_lines(&self, action: KeyAction) -> Vec<String> {
        self.ui_key_parts(action)
            .map(|key| {
                vec![
                    "[Esc] でサムネイル一覧に戻り".to_owned(),
                    format!("{key} で空フォルダを越えて移動できます"),
                ]
            })
            .unwrap_or_default()
    }

    pub fn erase_delete_hint(&self) -> String {
        self.ui_chord_label(KeyAction::EraseDeleteShape)
            .map(|key| format!("{}:選択削除", if key == "Delete" { "Del" } else { &key }))
            .unwrap_or_default()
    }

    pub fn erase_exit_hint(&self) -> String {
        let prefix = self.ui_hint_prefix(KeyAction::EraseConfirm, "", "/");
        format!("{prefix}Esc:補完して終了 (選択中Esc:解除)")
    }

    pub fn ui_action_label(&self, label: &str, action: KeyAction) -> String {
        format_shortcut_label(label, self.ui_chord_label(action).as_deref())
    }

    pub fn ui_action_parenthesis_label(&self, label: &str, action: KeyAction) -> String {
        self.ui_chord_label(action)
            .map(|key| format!("{label} ({key})"))
            .unwrap_or_else(|| label.to_owned())
    }

    pub fn clear_adjust_label(&self, action: KeyAction) -> String {
        let chords = self.effective_chords(action);
        let chord = chords
            .iter()
            .find(|chord| {
                matches!(
                    chord,
                    Chord::Key {
                        ctrl: false,
                        shift: false,
                        alt: false,
                        ..
                    }
                )
            })
            .or_else(|| chords.first());
        chord
            .map(|chord| {
                format_shortcut_label("個別設定を解除", Some(&chord.ui_parts(false).join("+")))
            })
            .unwrap_or_else(|| "個別設定を解除".to_owned())
    }

    pub fn first_chord_label(&self, action: KeyAction) -> Option<String> {
        self.effective_chords(action)
            .into_iter()
            .next()
            .map(|chord| chord.display_name())
    }

    pub fn first_chord_action_label(&self, label: &str, action: KeyAction) -> String {
        match self.first_chord_label(action) {
            Some(key_label) => format!("{label} ({key_label})"),
            None => label.to_owned(),
        }
    }

    pub fn chord_labels(&self, action: KeyAction) -> Vec<String> {
        self.effective_chords(action)
            .into_iter()
            .map(|chord| chord.display_name())
            .collect()
    }

    pub fn consume_context_shortcuts_help_action(&self, ctx: &egui::Context) -> bool {
        #[cfg(test)]
        arrow_query_probe::record(KeyAction::HelpShowContextShortcuts);
        let chords = self.effective_chords(KeyAction::HelpShowContextShortcuts);
        let mut consumed = false;
        for chord in chords.iter().copied() {
            if self.consume_chord_no_repeat(ctx, chord) {
                #[cfg(test)]
                crate::ime_focus::typing_probe::action(
                    KeyAction::HelpShowContextShortcuts,
                    "context_help",
                );
                consumed = true;
            }
        }
        #[cfg(test)]
        if consumed
            && crate::ui_fullscreen::root_key_effect_probe::admission(
                KeyAction::HelpShowContextShortcuts,
            )
        {
            return false;
        }
        consumed
    }

    pub fn context_shortcuts_help_label(&self) -> String {
        let labels = self.chord_labels(KeyAction::HelpShowContextShortcuts);
        if labels.is_empty() {
            "未設定".to_string()
        } else {
            labels.join(" / ")
        }
    }

    pub fn menu_command_label(&self, id: MenuCommandId) -> String {
        let Some(spec) = menu_command_spec(id) else {
            return id.stable_name().to_string();
        };
        if let Some(action) = spec.action {
            self.first_chord_action_label(spec.label, action)
        } else {
            spec.label.to_string()
        }
    }

    pub fn command_display_rows_for_active_scopes(
        &self,
        active_scopes: &[CommandScope],
        include_unassigned: bool,
    ) -> Vec<CommandDisplayRow> {
        command_catalog()
            .filter(|spec| active_scopes.contains(&spec.scope))
            .filter(|spec| {
                !active_scopes.contains(&KeyContext::FsVideo)
                    || spec.action != KeyAction::FsPageOverviewToggle
            })
            .filter(|spec| {
                !active_scopes.contains(&KeyContext::FsPageOverview)
                    || page_overview_action_allowed(spec.action)
            })
            .filter(|spec| spec.action != KeyAction::HelpShowContextShortcuts)
            .filter(|spec| spec.action.is_user_facing())
            .filter_map(|spec| {
                let shortcut_labels = self.chord_labels(spec.action);
                if shortcut_labels.is_empty() && !include_unassigned {
                    return None;
                }
                Some(CommandDisplayRow {
                    spec,
                    shortcut_labels,
                })
            })
            .collect()
    }

    /// Build help from the exact runtime executable action set, after availability gates.
    pub fn command_display_rows_for_actions(
        &self,
        executable_actions: &[KeyAction],
        include_unassigned: bool,
    ) -> Vec<CommandDisplayRow> {
        command_catalog()
            .filter(|spec| executable_actions.contains(&spec.action))
            .filter(|spec| spec.action != KeyAction::HelpShowContextShortcuts)
            .filter(|spec| spec.action.is_user_facing())
            .filter_map(|spec| {
                let shortcut_labels = self.chord_labels(spec.action);
                if shortcut_labels.is_empty() && !include_unassigned {
                    return None;
                }
                Some(CommandDisplayRow {
                    spec,
                    shortcut_labels,
                })
            })
            .collect()
    }

    pub fn first_chord_bracket_label(&self, label: &str, action: KeyAction) -> String {
        format_shortcut_label(label, self.first_chord_label(action).as_deref())
    }

    pub fn chord_list_bracket_label(&self, label: &str, action: KeyAction) -> String {
        let key_labels = self.chord_labels(action);
        format_shortcut_label(label, Some(&key_labels.join(" / ")))
    }

    pub fn compact_single_key_label(&self, action: KeyAction) -> Option<&'static str> {
        self.effective_chords(action)
            .into_iter()
            .next()
            .and_then(|chord| {
                if chord.has_key_modifiers() {
                    None
                } else {
                    chord.key_name().map(KeyName::display_name)
                }
            })
    }

    pub fn compact_action_label(&self, label: &str, action: KeyAction) -> String {
        format_shortcut_label(label, self.compact_single_key_label(action))
    }

    pub fn resolve_first_action_for_chord(
        &self,
        chord: Chord,
        active_scopes: &[CommandScope],
        priority: &[KeyAction],
    ) -> Option<KeyAction> {
        priority.iter().copied().find(|action| {
            action.trigger() == KeyTrigger::Press
                && active_scopes.contains(&action.context())
                && (!active_scopes.contains(&KeyContext::FsPageOverview)
                    || page_overview_action_allowed(*action))
                && self.action_has_chord(*action, chord)
        })
    }

    pub fn consume_first_action(
        &self,
        ctx: &egui::Context,
        active_scopes: &[CommandScope],
        priority: &[KeyAction],
    ) -> Option<KeyAction> {
        priority.iter().copied().find(|action| {
            action.trigger() == KeyTrigger::Press
                && active_scopes.contains(&action.context())
                && (!active_scopes.contains(&KeyContext::FsPageOverview)
                    || page_overview_action_allowed(*action))
                && self.consume_action(ctx, *action)
        })
    }

    /// Dispatch a runtime-filtered priority list without retriggering held Press actions.
    /// Keyboard ownership and physical-edge consumption remain in the existing helpers.
    pub fn consume_first_action_no_repeat(
        &self,
        ctx: &egui::Context,
        active_scopes: &[CommandScope],
        priority: &[KeyAction],
    ) -> Option<KeyAction> {
        priority.iter().copied().find(|action| {
            action.trigger() == KeyTrigger::Press
                && active_scopes.contains(&action.context())
                && (!active_scopes.contains(&KeyContext::FsPageOverview)
                    || page_overview_action_allowed(*action))
                && self.consume_action_no_repeat(ctx, *action)
        })
    }

    fn action_has_chord(&self, action: KeyAction, chord: Chord) -> bool {
        self.effective_chords(action)
            .into_iter()
            .any(|c| c == chord)
    }

    pub fn binding_conflicts(&self) -> Vec<BindingConflict> {
        // Conflicts are warnings about customized bindings; defaults alone never warn.
        // Check parsed overrides, so invalid/unknown raw settings also take this path.
        if self.overrides.is_empty() {
            return Vec::new();
        }
        self.binding_conflicts_for_effective_bindings()
    }

    /// Presentation only. Dispatch and exit-phase arbitration use binding_conflicts.
    pub fn presented_binding_conflicts(&self) -> Vec<BindingConflict> {
        self.binding_conflicts()
            .into_iter()
            .filter(|conflict| {
                conflict.reserved_kind != Some(ReservedBindingKind::PlainArrowNavigation)
                    || Self::plain_arrow_notice(conflict.action, conflict.chord)
                        == PlainArrowNotice::Conflict
            })
            .collect()
    }

    pub fn plain_arrow_notice(action: KeyAction, chord: Chord) -> PlainArrowNotice {
        use OperationScreenId::*;
        if ![KeyName::Left, KeyName::Right, KeyName::Up, KeyName::Down]
            .into_iter()
            .any(|key| chord == Chord::key(key))
        {
            return PlainArrowNotice::None;
        }
        let horizontal = [KeyName::Left, KeyName::Right]
            .into_iter()
            .any(|key| chord == Chord::key(key));
        let screens = crate::assigned_route::action_screens(action);
        if screens
            .iter()
            .any(|screen| matches!(screen, Grid | Erase | Conceal | LocalAdjust))
        {
            PlainArrowNotice::Conflict
        } else if screens.iter().any(|screen| {
            matches!(screen, Image | PageOverview) || (*screen == Video && horizontal)
        }) {
            PlainArrowNotice::ReplacesNavigation
        } else {
            PlainArrowNotice::None
        }
    }

    fn binding_conflicts_for_effective_bindings(&self) -> Vec<BindingConflict> {
        let bindings = self.effective_bindings();
        let mut conflicts = Vec::new();

        for (i, first) in bindings.iter().copied().enumerate() {
            for second in bindings.iter().copied().skip(i + 1) {
                if first.chord != second.chord
                    || first.action == second.action
                    || !first.action.is_user_facing()
                    || !second.action.is_user_facing()
                    || !actions_can_overlap(first.action, second.action)
                    || !(first.customized || second.customized)
                {
                    continue;
                }
                let kind = if first.trigger != second.trigger {
                    BindingConflictKind::TriggerMismatch
                } else if first.scope == second.scope {
                    BindingConflictKind::Hard
                } else {
                    BindingConflictKind::ActiveOverlap
                };
                conflicts.push(BindingConflict {
                    kind,
                    chord: first.chord,
                    action: first.action,
                    other_action: Some(second.action),
                    scope: first.scope,
                    other_scope: second.scope,
                    trigger: first.trigger,
                    other_trigger: second.trigger,
                    reserved_kind: None,
                });
            }
        }

        for binding in bindings
            .iter()
            .copied()
            .filter(|binding| binding.customized && binding.action.is_user_facing())
        {
            for reserved in RESERVED_BINDINGS {
                if reserved.matches_chord(binding.chord)
                    && reserved_binding_overlaps_scope(binding.scope, reserved.scope)
                {
                    conflicts.push(BindingConflict {
                        kind: BindingConflictKind::Reserved,
                        chord: binding.chord,
                        action: binding.action,
                        other_action: None,
                        scope: binding.scope,
                        other_scope: reserved.scope,
                        trigger: binding.trigger,
                        other_trigger: reserved.trigger,
                        reserved_kind: Some(reserved.kind),
                    });
                }
            }
        }

        conflicts
    }

    fn append_binding_conflict_warnings(&mut self) {
        for conflict in self.presented_binding_conflicts() {
            self.warnings.push(conflict.warning());
        }
    }

    fn effective_bindings(&self) -> Vec<EffectiveBinding> {
        let mut bindings = Vec::new();
        for spec in command_catalog() {
            let customized = self.overrides.contains_key(&spec.action);
            for chord in self.effective_chords(spec.action) {
                bindings.push(EffectiveBinding {
                    action: spec.action,
                    scope: spec.scope,
                    trigger: spec.trigger,
                    chord,
                    customized,
                });
            }
        }
        bindings
    }

    pub fn rating_key_action(container: bool, stars: u8) -> Option<KeyAction> {
        rating_actions(display_rating_family(container))
            .iter()
            .copied()
            .find_map(|(action, action_stars)| (action_stars == stars).then_some(action))
    }

    pub fn first_rating_chord_label(&self, container: bool, stars: u8) -> Option<String> {
        Self::rating_key_action(container, stars).and_then(|action| self.first_chord_label(action))
    }

    pub fn rating_chord_summary_label(&self, container: bool) -> Option<String> {
        let labels = rating_actions(display_rating_family(container))
            .iter()
            .copied()
            .filter_map(|(action, stars)| {
                self.first_chord_label(action).map(|label| (stars, label))
            })
            .collect::<Vec<_>>();
        if labels.is_empty() {
            return None;
        }

        let expected = if container {
            [
                (1, "Shift+F1"),
                (2, "Shift+F2"),
                (3, "Shift+F3"),
                (4, "Shift+F4"),
                (5, "Shift+F5"),
                (0, "Shift+F6"),
            ]
        } else {
            [
                (1, "F1"),
                (2, "F2"),
                (3, "F3"),
                (4, "F4"),
                (5, "F5"),
                (0, "F6"),
            ]
        };
        if labels.len() == expected.len()
            && labels.iter().zip(expected).all(
                |((stars, label), (expected_stars, expected_label))| {
                    *stars == expected_stars && label == expected_label
                },
            )
        {
            let prefix = if container { "Shift+" } else { "" };
            return Some(format!("{prefix}F1〜F6"));
        }

        Some(
            labels
                .into_iter()
                .map(|(stars, label)| {
                    if stars == 0 {
                        format!("解除:{label}")
                    } else {
                        format!("{stars}:{label}")
                    }
                })
                .collect::<Vec<_>>()
                .join(" / "),
        )
    }

    /// True when another assignment of the scopes answers the same chord as `action`.
    #[cfg(windows)]
    pub(crate) fn chord_is_shared_in_scopes(
        &self,
        action: KeyAction,
        chord: Chord,
        scopes: &[CommandScope],
    ) -> bool {
        KeyAction::all().iter().any(|other| {
            *other != action
                && scopes.contains(&other.context())
                && self.action_has_chord(*other, chord)
        })
    }

    pub fn consume_rating_action(
        &self,
        ctx: &egui::Context,
        family: RatingTargetFamily,
    ) -> Option<RatingEdit> {
        rating_actions(family)
            .iter()
            .copied()
            .find_map(|(action, stars)| {
                self.consume_action(ctx, action)
                    .then_some(RatingEdit::Assign(stars))
            })
            .or_else(|| {
                rating_step_actions(family)
                    .into_iter()
                    .find_map(|(action, direction)| {
                        self.consume_action(ctx, action)
                            .then_some(RatingEdit::Step(direction))
                    })
            })
    }

    #[cfg(windows)]
    pub fn native_video_rating_action(
        &self,
        key: &crate::video::native_window::NativeVideoKeyEvent,
    ) -> Option<RatingKey> {
        if key.repeat {
            return None;
        }
        for family in [
            RatingTargetFamily::Container,
            RatingTargetFamily::Item,
            RatingTargetFamily::BookPreferred,
        ] {
            for (action, stars) in rating_actions(family).iter().copied() {
                if self.matches_vk_action(action, key) {
                    return Some(RatingKey {
                        family,
                        edit: RatingEdit::Assign(stars),
                    });
                }
            }
            for (action, direction) in rating_step_actions(family) {
                if self.matches_vk_action(action, key) {
                    return Some(RatingKey {
                        family,
                        edit: RatingEdit::Step(direction),
                    });
                }
            }
        }
        None
    }

    /// Consume a press action while preserving the cardinality declared by
    /// `KeyAction::press_multiplicity`.
    ///
    /// The default policy is deliberately single-dispatch, so callers cannot
    /// accidentally multiply toggles or destructive actions by using this API.
    pub fn consume_action_press_count(&self, ctx: &egui::Context, action: KeyAction) -> usize {
        #[cfg(test)]
        arrow_query_probe::record(action);
        debug_assert_eq!(action.trigger(), KeyTrigger::Press);
        #[cfg(all(windows, feature = "test-script"))]
        if crate::test_script::consume_pending_action(ctx, action) {
            #[cfg(test)]
            crate::ime_focus::typing_probe::action(action, "test-script");
            return 1;
        }
        if action.press_multiplicity() == PressMultiplicity::SinglePerFrame {
            return usize::from(self.consume_action(ctx, action));
        }

        let mut count = 0usize;
        for chord in self.effective_chords(action) {
            let chord_count = self.consume_chord_press_count(ctx, chord, true);
            if chord_count == 0 {
                continue;
            }
            count = count.saturating_add(chord_count);
            #[cfg(windows)]
            crate::key_debug::record_consumed_action(
                action,
                action.context(),
                chord,
                "consume_press_count",
            );
        }
        #[cfg(test)]
        if count > 0 && crate::ui_fullscreen::root_key_effect_probe::admission(action) {
            return 0;
        }
        count
    }

    /// Consume a page-turn press without discarding its physical edge provenance.
    ///
    /// Initial presses always trigger, including a down/up tap in one frame.
    /// Auto-repeat triggers only while the matched chord is still physically
    /// held; a repeat followed by key-up is owned and consumed here but is not
    /// promoted to navigation.
    pub(crate) fn consume_page_turn_action(
        &self,
        ctx: &egui::Context,
        level_permit: Option<crate::keyboard_input::FocusedKeyStatePermit>,
        action: KeyAction,
    ) -> PageTurnConsumeResult {
        #[cfg(test)]
        arrow_query_probe::record(action);
        debug_assert_eq!(action.trigger(), KeyTrigger::Press);
        #[cfg(all(windows, feature = "test-script"))]
        if crate::test_script::consume_pending_action(ctx, action) {
            #[cfg(test)]
            crate::ime_focus::typing_probe::action(action, "test-script");
            return PageTurnConsumeResult::ScriptAction {
                action,
                viewport: ctx.viewport_id(),
            };
        }
        if crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return PageTurnConsumeResult::NoMatch;
        }

        let mut dropped = None;
        for chord in self.effective_chords(action) {
            let result = self.consume_page_turn_chord_inner(ctx, level_permit, chord);
            match result {
                PageTurnConsumeResult::Trigger(_) => {
                    #[cfg(windows)]
                    crate::key_debug::record_consumed_action(
                        action,
                        action.context(),
                        chord,
                        "consume_page_turn",
                    );
                    Self::trace_page_turn_consume(action, result);
                    #[cfg(test)]
                    if crate::ui_fullscreen::root_key_effect_probe::admission(action) {
                        return PageTurnConsumeResult::NoMatch;
                    }
                    return result;
                }
                PageTurnConsumeResult::DroppedReleasedRepeat(_) => {
                    #[cfg(windows)]
                    crate::key_debug::record_consumed_action(
                        action,
                        action.context(),
                        chord,
                        "drop_released_page_turn_repeat",
                    );
                    dropped.get_or_insert(result);
                }
                PageTurnConsumeResult::NoMatch => {}
                #[cfg(all(windows, feature = "test-script"))]
                PageTurnConsumeResult::ScriptAction { .. } => unreachable!(),
            }
        }
        let result = dropped.unwrap_or(PageTurnConsumeResult::NoMatch);
        Self::trace_page_turn_consume(action, result);
        result
    }

    /// Say what the page-turn edge was taken to be, on a channel that is on by default.
    ///
    /// The key-debug recorder beside the decision only writes when key debugging is switched on,
    /// so an absence of lines from it says nothing about whether the branch ran. That ambiguity
    /// cost a round: the scenario still failed after this path was added, and the log could not
    /// distinguish "the drop did not happen" from "the drop happened and something else moved
    /// the page".
    fn trace_page_turn_consume(action: KeyAction, result: PageTurnConsumeResult) {
        if !crate::perf::is_enabled() {
            return;
        }
        let (outcome, kind, still_held) = match result {
            PageTurnConsumeResult::NoMatch => ("no_match", None, None),
            PageTurnConsumeResult::Trigger(input) => {
                ("trigger", Some(input.kind), Some(input.still_held))
            }
            PageTurnConsumeResult::DroppedReleasedRepeat(input) => (
                "dropped_released_repeat",
                Some(input.kind),
                Some(input.still_held),
            ),
            #[cfg(all(windows, feature = "test-script"))]
            PageTurnConsumeResult::ScriptAction { .. } => ("script_action", None, None),
        };
        if outcome == "no_match" {
            return;
        }
        let operation_id = match result {
            PageTurnConsumeResult::Trigger(input)
            | PageTurnConsumeResult::DroppedReleasedRepeat(input) => {
                format!("Key({:?})", input.operation_id).into()
            }
            _ => serde_json::Value::Null,
        };
        crate::perf::event(
            "input",
            "page_turn_consume",
            None,
            0,
            &[
                ("action", serde_json::Value::from(action.ini_name())),
                ("outcome", serde_json::Value::from(outcome)),
                ("operation_id", operation_id),
                (
                    "kind",
                    match kind {
                        Some(PageTurnPressKind::InitialPress) => {
                            serde_json::Value::from("initial_press")
                        }
                        Some(PageTurnPressKind::AutoRepeat) => {
                            serde_json::Value::from("auto_repeat")
                        }
                        None => serde_json::Value::Null,
                    },
                ),
                (
                    "still_held",
                    match still_held {
                        Some(held) => serde_json::Value::from(held),
                        None => serde_json::Value::Null,
                    },
                ),
            ],
        );
    }

    /// Consume a press or repeat and preserve its kind from the consumed input itself.
    /// A frame containing both kinds dispatches once as an initial press.
    pub(crate) fn consume_action_press(
        &self,
        ctx: &egui::Context,
        action: KeyAction,
    ) -> Option<ActionPressInput> {
        #[cfg(test)]
        arrow_query_probe::record(action);
        debug_assert_eq!(action.trigger(), KeyTrigger::Press);
        debug_assert_eq!(
            action.press_multiplicity(),
            PressMultiplicity::SinglePerFrame
        );
        #[cfg(all(windows, feature = "test-script"))]
        if crate::test_script::consume_pending_action(ctx, action) {
            #[cfg(test)]
            crate::ime_focus::typing_probe::action(action, "test-script");
            return Some(ActionPressInput {
                operation_id: None,
                kind: PageTurnPressKind::InitialPress,
            });
        }
        if crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return None;
        }
        for chord in self.effective_chords(action) {
            if let Some(input) = self.consume_chord_press_input(ctx, chord) {
                #[cfg(windows)]
                crate::key_debug::record_consumed_action(
                    action,
                    action.context(),
                    chord,
                    "consume_action_press",
                );
                #[cfg(test)]
                if crate::ui_fullscreen::root_key_effect_probe::admission(action) {
                    return None;
                }
                return Some(input);
            }
        }
        None
    }

    pub fn consume_action(&self, ctx: &egui::Context, action: KeyAction) -> bool {
        #[cfg(test)]
        arrow_query_probe::record(action);
        let accepted = self.consume_action_observed(ctx, action);
        #[cfg(test)]
        if accepted && crate::ui_fullscreen::root_key_effect_probe::admission(action) {
            return false;
        }
        accepted
    }
    #[inline]
    fn consume_action_observed(&self, ctx: &egui::Context, action: KeyAction) -> bool {
        debug_assert_eq!(action.trigger(), KeyTrigger::Press);
        #[cfg(all(windows, feature = "test-script"))]
        if crate::test_script::consume_pending_action(ctx, action) {
            #[cfg(test)]
            crate::ime_focus::typing_probe::action(action, "test-script");
            return true;
        }
        if let Some(chords) = self.resolved_overrides.get(&action) {
            for chord in chords.iter().copied() {
                if self.consume_chord(ctx, chord) {
                    #[cfg(windows)]
                    crate::key_debug::record_consumed_action(
                        action,
                        action.context(),
                        chord,
                        "consume_action",
                    );
                    return true;
                }
            }
            return false;
        }
        for chord in action.default_chords().iter() {
            if self.consume_chord(ctx, chord) {
                #[cfg(windows)]
                crate::key_debug::record_consumed_action(
                    action,
                    action.context(),
                    chord,
                    "consume_action",
                );
                return true;
            }
        }
        false
    }

    /// Only edit history may bypass the general focused-widget shortcut gate.
    /// Action bindings (including `none`) and native/egui twin consumption stay
    /// identical to the ordinary keymap route. Meta Redo remains fixed input.
    pub(crate) fn consume_edit_history_key(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::EditHistoryKeyPermit,
        key: EditHistoryKey,
    ) -> bool {
        if !permit.allows(ctx) {
            return false;
        }
        match key {
            EditHistoryKey::Action(action) => {
                #[cfg(test)]
                arrow_query_probe::record(action);
                if !matches!(
                    action,
                    KeyAction::UndoLastAction
                        | KeyAction::EraseUndo
                        | KeyAction::EraseRedo
                        | KeyAction::ConcealUndo
                        | KeyAction::ConcealRedo
                        | KeyAction::TextUndo
                        | KeyAction::TextRedo
                ) {
                    return false;
                }
                #[cfg(all(windows, feature = "test-script"))]
                if crate::test_script::consume_pending_action(ctx, action) {
                    #[cfg(test)]
                    crate::ime_focus::typing_probe::action(action, "test-script");
                    return true;
                }
                self.effective_chords(action).into_iter().any(|chord| {
                    if !self.consume_owned_chord(ctx, chord, true) {
                        return false;
                    }
                    #[cfg(windows)]
                    crate::key_debug::record_consumed_action(
                        action,
                        action.context(),
                        chord,
                        "consume_edit_history_key",
                    );
                    true
                })
            }
            EditHistoryKey::MetaRedo => {
                self.consume_owned_chord(ctx, Chord::ctrl_shift(KeyName::Z), true)
                    || self.consume_owned_chord(ctx, Chord::ctrl(KeyName::Y), true)
            }
            EditHistoryKey::PolygonVertexUndo => {
                self.consume_owned_chord(ctx, Chord::ctrl(KeyName::Z), true)
            }
        }
    }

    /// Local-search input may navigate history with Alt chords while retaining text editing.
    /// Unmodified/Ctrl chords (including AltGr) keep belonging to the editor.
    pub(crate) fn consume_text_input_history_action(
        &self,
        ctx: &egui::Context,
        action: KeyAction,
        permit: crate::keyboard_input::TextInputHistoryPermit,
    ) -> bool {
        if !matches!(
            action,
            KeyAction::GridHistoryBack | KeyAction::GridHistoryForward
        ) || !permit.allows(ctx)
        {
            return false;
        }
        self.effective_chords(action).into_iter().any(|chord| {
            let consumed = matches!(
                chord,
                Chord::Key {
                    alt: true,
                    ctrl: false,
                    ..
                }
            ) && self.consume_owned_chord(ctx, chord, true);
            #[cfg(test)]
            if consumed {
                crate::ime_focus::typing_probe::action(action, "text_input_history");
            }
            consumed
        })
    }

    pub fn consume_action_no_repeat(&self, ctx: &egui::Context, action: KeyAction) -> bool {
        #[cfg(test)]
        arrow_query_probe::record(action);
        let accepted = self.consume_action_no_repeat_observed(ctx, action);
        #[cfg(test)]
        if accepted && crate::ui_fullscreen::root_key_effect_probe::admission(action) {
            return false;
        }
        accepted
    }
    #[inline]
    fn consume_action_no_repeat_observed(&self, ctx: &egui::Context, action: KeyAction) -> bool {
        debug_assert_eq!(action.trigger(), KeyTrigger::Press);
        #[cfg(all(windows, feature = "test-script"))]
        if crate::test_script::consume_pending_action(ctx, action) {
            #[cfg(test)]
            crate::ime_focus::typing_probe::action(action, "test-script");
            return true;
        }
        self.consume_action_no_repeat_chords(ctx, action, |_| true)
    }

    /// Consume only a binding that is admitted by the current owner.
    #[cfg(windows)]
    pub(crate) fn consume_action_no_repeat_filtered(
        &self,
        ctx: &egui::Context,
        action: KeyAction,
        allowed: impl Fn(Chord) -> bool,
    ) -> bool {
        #[cfg(test)]
        arrow_query_probe::record(action);
        let accepted = self.consume_action_no_repeat_chords(ctx, action, allowed);
        #[cfg(test)]
        if accepted && crate::ui_fullscreen::root_key_effect_probe::admission(action) {
            return false;
        }
        accepted
    }

    fn consume_action_no_repeat_chords(
        &self,
        ctx: &egui::Context,
        action: KeyAction,
        allowed: impl Fn(Chord) -> bool,
    ) -> bool {
        if let Some(chords) = self.resolved_overrides.get(&action) {
            for chord in chords.iter().copied() {
                if allowed(chord) && self.consume_chord_no_repeat(ctx, chord) {
                    #[cfg(windows)]
                    crate::key_debug::record_consumed_action(
                        action,
                        action.context(),
                        chord,
                        "consume_no_repeat",
                    );
                    return true;
                }
            }
            return false;
        }
        for chord in action.default_chords().iter() {
            if allowed(chord) && self.consume_chord_no_repeat(ctx, chord) {
                #[cfg(windows)]
                crate::key_debug::record_consumed_action(
                    action,
                    action.context(),
                    chord,
                    "consume_no_repeat",
                );
                return true;
            }
        }
        false
    }

    pub fn pressed_action(&self, ctx: &egui::Context, action: KeyAction) -> bool {
        #[cfg(test)]
        arrow_query_probe::record(action);
        let accepted = self.pressed_action_observed(ctx, action);
        #[cfg(test)]
        if accepted && crate::ui_fullscreen::root_key_effect_probe::admission(action) {
            return false;
        }
        accepted
    }
    #[inline]
    fn pressed_action_observed(&self, ctx: &egui::Context, action: KeyAction) -> bool {
        debug_assert_eq!(action.trigger(), KeyTrigger::Press);
        #[cfg(all(windows, feature = "test-script"))]
        if crate::test_script::peek_pending_action(ctx, action) {
            #[cfg(test)]
            crate::ime_focus::typing_probe::action(action, "test-script");
            return true;
        }
        if let Some(chords) = self.resolved_overrides.get(&action) {
            for chord in chords.iter().copied() {
                if self.pressed_chord(ctx, chord) {
                    #[cfg(windows)]
                    crate::key_debug::record_pressed_action(
                        action,
                        action.context(),
                        chord,
                        "pressed_action",
                    );
                    return true;
                }
            }
            return false;
        }
        for chord in action.default_chords().iter() {
            if self.pressed_chord(ctx, chord) {
                #[cfg(windows)]
                crate::key_debug::record_pressed_action(
                    action,
                    action.context(),
                    chord,
                    "pressed_action",
                );
                return true;
            }
        }
        false
    }

    /// Non-consuming probe for diagnostics that must observe a physical press even when the
    /// current keyboard owner blocks shortcuts.
    ///
    /// This deliberately bypasses `keymap_owner_blocks_shortcuts`: callers must never use the
    /// result to drive behavior. Win32 and egui input queues are read without claiming events.
    #[cfg(windows)]
    pub(crate) fn diagnostic_peek_action_press(
        &self,
        ctx: &egui::Context,
        action: KeyAction,
    ) -> bool {
        debug_assert_eq!(action.trigger(), KeyTrigger::Press);
        if let Some(chords) = self.resolved_overrides.get(&action) {
            return chords
                .iter()
                .copied()
                .any(|chord| self.diagnostic_peek_chord_press(ctx, chord));
        }
        action
            .default_chords()
            .iter()
            .any(|chord| self.diagnostic_peek_chord_press(ctx, chord))
    }

    pub(crate) fn key_held_action(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::FocusedKeyStatePermit,
        action: KeyAction,
    ) -> bool {
        #[cfg(test)]
        arrow_query_probe::record(action);
        debug_assert_eq!(action.trigger(), KeyTrigger::KeyHold);
        if !permit.allows(ctx) || crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return false;
        }
        if let Some(chords) = self.resolved_overrides.get(&action) {
            return chords
                .iter()
                .copied()
                .any(|chord| self.key_held_chord(ctx, permit, chord));
        }
        action
            .default_chords()
            .iter()
            .any(|chord| self.key_held_chord(ctx, permit, chord))
    }

    /// Physical release evidence for rejecting a KeyHold during drawing. Modifier changes and loss of
    /// keyboard ownership must not masquerade as releasing the binding's key.
    /// This can reject or retire a blocked hold; activation still uses key_held_action.
    /// None means that this pass has no authority to observe the key's level.
    pub(crate) fn key_hold_binding_released(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::FocusedKeyStatePermit,
        action: KeyAction,
    ) -> Option<bool> {
        debug_assert_eq!(action.trigger(), KeyTrigger::KeyHold);
        if !permit.allows(ctx) || crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return None;
        }
        Some(self.effective_chords(action).into_iter().all(|chord| {
            let Some(key) = chord.key_name() else {
                return false;
            };
            #[cfg(windows)]
            {
                // An absent viewport latch (notably Enter after focus loss) is
                // not release evidence. For the shared Return VK, require both
                // slots up; the real OS level cannot distinguish them.
                let up = !crate::key_input::physical_key_down(
                    crate::key_input::PhysicalKeySlot::new(key.to_vk(), false),
                );
                up && (key.routed_hold_extended().is_none()
                    || !crate::key_input::physical_key_down(
                        crate::key_input::PhysicalKeySlot::new(key.to_vk(), true),
                    ))
            }
            #[cfg(not(windows))]
            {
                key.to_egui()
                    .is_some_and(|key| ctx.input(|i| !i.key_down(key)))
            }
        }))
    }

    /// Resolve the crop mode's temporary pan without weakening the generic
    /// `KeyHold` exact-modifier contract.
    ///
    /// A normal unmodified `CropSpacePan` remains valid even when force-create
    /// is disabled. The only added combination is that same effective plain-key
    /// binding plus the sole active modifier group selected by the effective
    /// `CropForceCreateHold` binding. This lets Space-pan win at pointer-down
    /// while keeping unrelated modifier groups and other contexts excluded.
    pub(crate) fn crop_space_pan_held(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::FocusedKeyStatePermit,
    ) -> bool {
        if !permit.allows(ctx) || crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return false;
        }

        let pan_chords = self.effective_chords(KeyAction::CropSpacePan);
        if pan_chords
            .iter()
            .copied()
            .any(|chord| self.key_held_chord(ctx, permit, chord))
        {
            return true;
        }
        let force_chords = self.effective_chords(KeyAction::CropForceCreateHold);
        if pan_chords.is_empty() || force_chords.is_empty() {
            return false;
        }

        #[cfg(windows)]
        {
            let modifiers = ModifierLevelSnapshot {
                ctrl: modifier_held_via_os(permit, ModKind::Ctrl),
                shift: modifier_held_via_os(permit, ModKind::Shift),
                alt: modifier_held_via_os(permit, ModKind::Alt),
                right_ctrl: modifier_held_via_os(permit, ModKind::RightCtrl),
                right_shift: modifier_held_via_os(permit, ModKind::RightShift),
                right_alt: modifier_held_via_os(permit, ModKind::RightAlt),
            };
            crop_pan_with_force_binding_held(&pan_chords, &force_chords, modifiers, |key| {
                key_held_via_os(permit.viewport(), key)
            })
        }
        #[cfg(not(windows))]
        {
            let modifiers = ctx.input(|input| ModifierLevelSnapshot {
                ctrl: input.modifiers.ctrl,
                shift: input.modifiers.shift,
                alt: input.modifiers.alt,
                // The non-Windows keymap already projects right-only modifier
                // bindings onto their broad egui group.
                right_ctrl: input.modifiers.ctrl,
                right_shift: input.modifiers.shift,
                right_alt: input.modifiers.alt,
            });
            crop_pan_with_force_binding_held(&pan_chords, &force_chords, modifiers, |key| {
                key.to_egui()
                    .is_some_and(|key| ctx.input(|i| i.key_down(key)))
            })
        }
    }

    /// KeyHold アクションに割り当てられたキーについて、このフレームの egui Key イベント
    /// (押下 / 離し) を取り出して消費する。戻り値 = (押下イベントあり, 離しイベントあり)。
    /// OS 直読みのエッジ (`key_held_action` のフレーム間差分) では取りこぼす高速タップ
    /// (idle からの同フレーム 押下+離し) を救うために併用する。修飾キー付きは対象外。
    pub fn take_key_hold_edges(&self, ctx: &egui::Context, action: KeyAction) -> (bool, bool) {
        debug_assert_eq!(action.trigger(), KeyTrigger::KeyHold);
        if crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return (false, false);
        }
        #[cfg(windows)]
        if crate::key_input::is_frame_active(ctx.viewport_id()) {
            let chords: Vec<Chord> = if let Some(chords) = self.resolved_overrides.get(&action) {
                chords.iter().copied().collect()
            } else {
                action.default_chords().iter().collect()
            };
            let edges = crate::key_input::consume_key_edges(ctx.viewport_id(), |edge| {
                chords.iter().copied().any(|chord| {
                    let physical_match = chord.key_name().is_some_and(|name| {
                        name.matches_win32(edge.virtual_key, edge.scan_code, edge.extended)
                    });
                    // A release still belongs to the physical slot even when a
                    // modifier changed after key-down. Presses keep the
                    // SinglePlainKey modifier contract.
                    physical_match && (!edge.pressed || chord.matches_key_edge(edge))
                })
            });
            if edges.0 || edges.1 {
                // 2 つのキューは同じ物理押下を表すので、片方だけ消費すると egui 側の双子が
                // 残り、次の読み手がそれを拾う。`consume_chord_inner` は Win32 経路で
                // 同じ claim をしている ("Claim both at this ownership boundary")。
                // ここが抜けていたため、NumpadEnter を KeyHold に割り当てると、残った
                // `Key::Enter` を `FsClose` が egui 経路で拾って表示が閉じていた。
                Self::claim_egui_twin_key_events(ctx, &chords);
            }
            return edges;
        }
        if !Self::egui_key_event_fallback_allowed(ctx) {
            return (false, false);
        }
        // Numpad0-9 は to_egui が上段 Num0-9 へ畳むため、ここで使うと「テンキー割当なのに
        // 上段数字キーのイベントを消費 / fast-tap 誤発火」になる。fast-tap 救済から除外し、
        // hold 判定は key_held_chord の OS 直読み (固有 VK) に任せる (review-v2.3.0 hunt P2)。
        let keys: Vec<egui::Key> = if let Some(chords) = self.resolved_overrides.get(&action) {
            chords
                .iter()
                .filter_map(|c| c.key_name().and_then(KeyName::egui_key_for_hold_edges))
                .collect()
        } else {
            action
                .default_chords()
                .iter()
                .filter_map(|c| c.key_name().and_then(KeyName::egui_key_for_hold_edges))
                .collect()
        };
        if keys.is_empty() {
            return (false, false);
        }
        ctx.input_mut(|i| {
            let mut pressed = false;
            let mut released = false;
            i.events.retain(|e| {
                if let egui::Event::Key {
                    key,
                    pressed: p,
                    modifiers,
                    repeat,
                    ..
                } = e
                    && !modifiers.ctrl
                    && !modifiers.shift
                    && !modifiers.alt
                    && keys.contains(key)
                {
                    if *p {
                        if !*repeat {
                            pressed = true;
                        }
                    } else {
                        released = true;
                    }
                    return false; // consume
                }
                true
            });
            (pressed, released)
        })
    }

    pub(crate) fn modifier_held_action(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::FocusedKeyStatePermit,
        action: KeyAction,
    ) -> bool {
        #[cfg(test)]
        arrow_query_probe::record(action);
        debug_assert_eq!(action.trigger(), KeyTrigger::ModifierHold);
        if !permit.allows(ctx) || crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return false;
        }
        self.modifier_held_action_without_owner_gate(ctx, permit, action)
    }

    /// Resolve a ModifierHold whose physical state belongs to another focused viewport.
    ///
    /// The caller must provide its own focus and modal gates. This exists for fullscreen state
    /// prepared from the main viewport context: the main context's cached keyboard owner can
    /// still describe a stale focused widget even though Windows state belongs to the focused
    /// fullscreen viewport.
    pub(crate) fn modifier_held_action_for_external_viewport(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::FocusedKeyStatePermit,
        action: KeyAction,
    ) -> bool {
        #[cfg(test)]
        arrow_query_probe::record(action);
        debug_assert_eq!(action.trigger(), KeyTrigger::ModifierHold);
        self.modifier_held_action_without_owner_gate(ctx, permit, action)
    }

    fn modifier_held_action_without_owner_gate(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::FocusedKeyStatePermit,
        action: KeyAction,
    ) -> bool {
        if let Some(chords) = self.resolved_overrides.get(&action) {
            return chords
                .iter()
                .copied()
                .any(|chord| self.modifier_held_chord(ctx, permit, chord));
        }
        action
            .default_chords()
            .iter()
            .any(|chord| self.modifier_held_chord(ctx, permit, chord))
    }

    pub fn matches_vk_action_parts(
        &self,
        action: KeyAction,
        virtual_key: u32,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        #[cfg(test)]
        arrow_query_probe::record(action);
        #[cfg(test)]
        if self
            .effective_chords(action)
            .into_iter()
            .any(|chord| chord.matches_vk_parts(virtual_key, ctrl, shift, alt))
        {
            crate::ime_focus::typing_probe::action(action, "native_parts_match");
        }
        debug_assert_eq!(action.trigger(), KeyTrigger::Press);
        if let Some(chords) = self.resolved_overrides.get(&action) {
            return chords
                .iter()
                .copied()
                .any(|chord| chord.matches_vk_parts(virtual_key, ctrl, shift, alt));
        }
        action
            .default_chords()
            .iter()
            .any(|chord| chord.matches_vk_parts(virtual_key, ctrl, shift, alt))
    }

    #[cfg(windows)]
    pub fn matches_vk_action(
        &self,
        action: KeyAction,
        key: &crate::video::native_window::NativeVideoKeyEvent,
    ) -> bool {
        #[cfg(test)]
        arrow_query_probe::record(action);
        debug_assert_eq!(action.trigger(), KeyTrigger::Press);
        let matches = |chord: Chord| {
            chord.matches_win32_parts(
                key.virtual_key,
                key.scan_code,
                key.extended,
                key.ctrl,
                key.shift,
                key.alt,
            )
        };
        if let Some(chords) = self.resolved_overrides.get(&action) {
            if let Some(chord) = chords.iter().copied().find(|chord| matches(*chord)) {
                crate::key_debug::record_consumed_action(
                    action,
                    action.context(),
                    chord,
                    "native_match",
                );
                return true;
            }
            return false;
        }
        if let Some(chord) = action.default_chords().iter().find(|chord| matches(*chord)) {
            crate::key_debug::record_consumed_action(
                action,
                action.context(),
                chord,
                "native_match",
            );
            return true;
        }
        false
    }

    #[cfg(windows)]
    pub fn matching_vk_action(
        &self,
        actions: &[KeyAction],
        key: &crate::video::native_window::NativeVideoKeyEvent,
    ) -> Option<KeyAction> {
        actions
            .iter()
            .copied()
            .find(|action| self.matches_vk_action(*action, key))
    }

    pub fn install_global_native_video_shortcuts(&self) {
        let mut chords = Vec::new();
        for action in KeyAction::all()
            .iter()
            .copied()
            .filter(|action| native_video_shortcut_action(*action))
        {
            if let Some(override_chords) = self.resolved_overrides.get(&action) {
                chords.extend(override_chords.iter().copied());
            } else {
                chords.extend(action.default_chords().iter());
            }
        }
        let cell = GLOBAL_NATIVE_VIDEO_CHORDS.get_or_init(|| RwLock::new(Vec::new()));
        if let Ok(mut guard) = cell.write() {
            *guard = chords;
        }

        let help_chords = self.effective_chords(KeyAction::HelpShowContextShortcuts);
        let cell = GLOBAL_CONTEXT_HELP_CHORDS.get_or_init(|| RwLock::new(Vec::new()));
        if let Ok(mut guard) = cell.write() {
            *guard = help_chords;
        }
    }

    pub fn user_ini_template() -> String {
        Self::ini_template(IniTemplateKind::UserConfig)
    }

    pub fn default_reference_ini() -> String {
        Self::ini_template(IniTemplateKind::DefaultReference)
    }

    fn ini_template(kind: IniTemplateKind) -> String {
        let mut out = String::new();
        match kind {
            IniTemplateKind::UserConfig => out.push_str("# mimageviewer keymap.ini\n"),
            IniTemplateKind::DefaultReference => {
                out.push_str("# mimageviewer keymap.ini.default\n")
            }
        }
        out.push_str("#\n");
        out.push_str("# キーボード割り当ての Action 名と既定キーの参照です。\n");
        match kind {
            IniTemplateKind::UserConfig => {
                out.push_str("# 旧 keymap.ini 互換のテンプレートです。\n");
                out.push_str(
                    "# GUI 設定が未作成の環境では、起動時に 1 回だけ読み込まれて settings.db へ移行されます。\n",
                );
                out.push_str(
                    "# 移行後の keymap.ini は keymap.ini.imported.bak へ退避され、以後は読み込まれません。\n",
                );
                out.push_str(
                    "# 変更したい行だけ先頭の # を外し、= の右側のキーを編集してください。\n",
                );
            }
            IniTemplateKind::DefaultReference => {
                out.push_str("# 参照用です。このファイルは編集しないでください。\n");
                out.push_str(
                    "# アプリ内蔵の既定キーが変わると mimageviewer がこのファイルを上書きします。\n",
                );
                out.push_str(
                    "# 旧 keymap.ini を使った手動設定は、初回起動時に settings.db へ移行されます。\n",
                );
                out.push_str(
                    "# 移行後の keymap.ini は keymap.ini.imported.bak へ退避され、以後は読み込まれません。\n",
                );
            }
        }
        out.push_str("# 通常は設定メニュー「操作カスタマイズ…」から編集します。\n");
        out.push_str("#\n");
        out.push_str("# 書式:\n");
        out.push_str("# - 下のキー定義行はすべてコメントアウトされています。\n");
        out.push_str("# - コメントアウトされた行は、内蔵の既定キーに追従します。\n");
        out.push_str(
            "# - 1 つの Action でもコメント解除すると、その Action の既定キーは全置換されます。\n",
        );
        out.push_str(
            "# - 既定キーを残したい場合は、残したいキーも Action.1..3 として明示してください。\n",
        );
        out.push_str("# - 1 つの Action には Action.1 / Action.2 / Action.3 で最大 3 個まで割り当てできます。\n");
        out.push_str("# - = none を指定すると、その Action を明示的に無効化できます。\n");
        out.push_str("# - 既定キーが無い Action は # Action = none と表示されます。\n");
        out.push_str("# - 「AI でタグを付ける」(ToolsCreateAutoTags) はメニューだけの操作で、キー割り当てはありません。\n");
        out.push_str("# - その直後の「AI のタグ付けの作成状況」(ToolsShowAutoTagProgress) もメニューだけの操作で、キー割り当てはありません。\n");
        out.push_str("# - 同時に有効になり得る Action へ同じキーを割り当てると起動時に警告ログを出します。\n");
        out.push_str(
            "# - Esc、一覧・図形編集の矢印、サムネイル一覧の Shift+矢印範囲選択は予約扱いです。\n",
        );
        out.push_str("#   これらへの割り当ては警告します。閲覧中の矢印は、受け取れる割り当てを優先します。\n");
        out.push_str("# - 行末の ; 以降は説明コメントです。コメント解除後も残してかまいません。\n");
        out.push_str("# - 競合は拒否しません。競合時は先に判定された操作が有効になります。\n");
        out.push_str("# - 通常の押下操作は Ctrl/Shift/Alt + 通常キーを指定できます。\n");
        out.push_str(
            "# - ModifierHold は Ctrl / Shift / Alt / RightCtrl / RightShift / RightAlt の\n",
        );
        out.push_str(
            "#   いずれか 1 つだけ指定できます。Right* は右側限定、それ以外は左右不問です。\n",
        );
        out.push_str(
            "# - KeyHold は通常キー 1 つです。左右ドラッグズームだけ修飾キーも指定できます。\n",
        );
        out.push_str(
            "# - キー名の例: A..Z, 0..9, Numpad0..Numpad9, F1..F24, Left, Right, Up, Down,\n",
        );
        out.push_str(
            "#   Home, End, PageUp, PageDown, Space, Enter, Esc, Tab, Backspace, Delete,\n",
        );
        out.push_str(
            "#   [, ], Semicolon, :, ,, ., \\, /, ?, -, ^, @, Yen, Ro, NumpadAdd, NumpadSubtract, NumpadEnter\n",
        );
        out.push_str("# - テンキー数字は通常の数字キーとは別キーとして扱われます。\n");
        out.push_str("#   従来の数字キー既定操作は互換のため 1 と Numpad1 の両方を既定割り当てにしています。\n");
        out.push_str(
            "# - Alt+F4 / Alt+Tab / Alt+Esc / Alt+Space / Ctrl+Alt+Del / Win キー系など、\n",
        );
        out.push_str("#   OS が予約しているショートカットは keymap.ini では上書きできません。\n");
        out.push_str(
            "# - マウス3ボタン・ジェスチャ・リング（パッドX+方向と共用）の割り当ては操作カスタマイズで変更します。\n",
        );
        out.push_str("# - ゲームパッドの固定ボタン、ドラッグ&ドロップ、OS/egui の貼り付け、\n");
        out.push_str(
            "#   IME 確定、右クリックメニュー、Escape ナビゲーション、一覧・図形編集の矢印、\n",
        );
        out.push_str("#   サムネイル一覧の Shift+矢印範囲選択は固定です。\n");
        out.push_str("#\n");
        out.push_str("# 例:\n");
        out.push_str("# [FsImage]\n");
        out.push_str("# FsSlideshow.1 = P      ; スライドショーを P に変更\n");
        out.push_str("# FsSlideshow.2 = S      ; S も残したい場合は明示的に併記\n");
        out.push_str("# FsCapture = none       ; キャプチャ保存キーを無効化\n");
        out.push_str("# FsLoupeLockToggle = L  ; ルーペ固定表示のトグルを L に変更\n");
        out.push_str(
            "# FsNavigatorHold = Ctrl ; 押している間だけナビゲータ表示する修飾キーを Ctrl に変更\n",
        );
        out.push_str(
            "# FsLoupeHold = Ctrl     ; 押している間だけルーペ表示する修飾キーを Ctrl に変更\n",
        );
        out.push_str(
            "# FsOriginalPreviewHold = none ; 押している間だけ元画像表示する操作を無効化\n",
        );
        out.push_str("#\n");
        out.push_str("# [Rating]\n");
        out.push_str("# RatingItem1 = Ctrl+F1  ; 星1を付ける（アイテム）\n");
        out.push_str("#\n");
        out.push_str("# [Text]\n");
        out.push_str("# TextRedo.1 = Ctrl+Y        ; やり直し\n");
        out.push_str("# TextRedo.2 = Ctrl+Shift+Z  ; やり直しの別割り当て\n\n");
        let sections = [
            KeyContext::Global,
            KeyContext::Grid,
            KeyContext::FsCommon,
            KeyContext::FsPageOverview,
            KeyContext::Rating,
            KeyContext::FsImage,
            KeyContext::FsVideo,
            KeyContext::Erase,
            KeyContext::Conceal,
            KeyContext::Crop,
            KeyContext::SnsSplit,
            KeyContext::Text,
            KeyContext::LocalAdjust,
        ];
        for (section_idx, section) in sections.iter().copied().enumerate() {
            out.push_str(&format!(
                "[{}] ; {}\n",
                section.ini_name(),
                section.description()
            ));
            for action in KeyAction::all()
                .iter()
                .copied()
                .filter(|action| action.context() == section && action.is_user_facing())
            {
                if matches!(kind, IniTemplateKind::DefaultReference)
                    && action == KeyAction::ScriptSlot1
                {
                    out.push_str("# スクリプト操作1〜20の表示名は固定。labelは環境設定と右クリックだけに表示。\n");
                    out.push_str(
                        "# 有効化: 環境設定 > 拡張と診断 > 操作のスクリプト（既定OFF）。\n",
                    );
                }
                let description = action.description();
                let defaults: Vec<String> = action
                    .default_chords()
                    .iter()
                    .map(Chord::ini_name)
                    .collect();
                if defaults.len() <= 1 {
                    let default = defaults
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "none".to_string());
                    out.push_str(&format!(
                        "# {} = {default} ; {description}\n",
                        action.ini_name()
                    ));
                } else {
                    for (idx, default) in defaults.iter().enumerate() {
                        out.push_str(&format!(
                            "# {}.{} = {default} ; {description}\n",
                            action.ini_name(),
                            idx + 1
                        ));
                    }
                }
            }
            if section_idx + 1 < sections.len() {
                out.push('\n');
            }
        }
        out
    }

    fn consume_chord(&self, ctx: &egui::Context, chord: Chord) -> bool {
        self.consume_chord_inner(ctx, chord, true)
    }

    fn consume_chord_no_repeat(&self, ctx: &egui::Context, chord: Chord) -> bool {
        self.consume_chord_inner(ctx, chord, false)
    }

    /// Fixed, documented inputs that are intentionally outside `KeyAction` can
    /// still consume through the same Win32 KeySlot queue. This prevents a
    /// remapped KeyAction and a fixed egui `consume_key` path from both seeing
    /// the same physical key in one frame.
    pub fn consume_fixed_chord(&self, ctx: &egui::Context, chord: Chord) -> bool {
        self.consume_chord(ctx, chord)
    }

    /// Consume a fixed fullscreen page-turn chord after the pass owner has
    /// granted raw-key ownership. This shares the same physical-edge result as
    /// configurable page-turn actions while preserving the focused-widget
    /// exception for fixed arrows.
    pub(crate) fn consume_fixed_page_turn_chord(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::FullscreenRawKeyPermit,
        level_permit: Option<crate::keyboard_input::FocusedKeyStatePermit>,
        chord: Chord,
    ) -> PageTurnConsumeResult {
        if !permit.allows(ctx) {
            return PageTurnConsumeResult::NoMatch;
        }
        self.consume_page_turn_chord_inner(ctx, level_permit, chord)
    }

    fn consume_page_turn_chord_inner(
        &self,
        ctx: &egui::Context,
        level_permit: Option<crate::keyboard_input::FocusedKeyStatePermit>,
        chord: Chord,
    ) -> PageTurnConsumeResult {
        let Some(key_name) = chord.key_name() else {
            return PageTurnConsumeResult::NoMatch;
        };
        let viewport = ctx.viewport_id();

        #[cfg(windows)]
        if crate::key_input::is_frame_active(viewport) {
            if crate::key_input::frame_had_key_down(viewport) {
                let edges = crate::key_input::consume_key_press_edges_with_result(
                    viewport,
                    |edge| chord.matches_key_edge(edge),
                    |edge| key_name.matches_win32(edge.virtual_key, edge.scan_code, edge.extended),
                );
                if edges.matched_count == 0 {
                    return PageTurnConsumeResult::NoMatch;
                }
                // Win32 and egui describe the same physical stream. Claim the
                // twin down/up events at the same ownership boundary.
                Self::claim_egui_twin_key_events(ctx, &[chord]);
                Self::cancel_claimed_tab_focus_traversal(ctx, chord);
                let kind = if edges.had_initial_press {
                    PageTurnPressKind::InitialPress
                } else {
                    PageTurnPressKind::AutoRepeat
                };
                let os_held = self.page_turn_chord_held(ctx, level_permit, chord);
                let still_held = !edges.released_after_match && os_held;
                let result = Self::classify_page_turn_input(PageTurnKeyInput {
                    operation_id: edges
                        .operation_id
                        .expect("matching press has ingress identity"),
                    kind,
                    chord,
                    still_held,
                    viewport,
                });
                record_page_turn_edge_hold(ctx, viewport, still_held);
                Self::trace_page_turn_edge(
                    chord,
                    "win32",
                    kind,
                    edges.released_after_match,
                    os_held,
                    result,
                );
                return result;
            }
            if Self::frame_active_blocks_egui_fallback(chord) {
                return PageTurnConsumeResult::NoMatch;
            }
        }

        // An unfocused pass may only trust the HWND-routed edge queue above.
        // A generic egui event has no equivalent source proof on its own.
        if !Self::egui_key_event_fallback_allowed(ctx) {
            return PageTurnConsumeResult::NoMatch;
        }

        let Some(egui_key) = key_name.egui_twin_key_for_claim() else {
            return PageTurnConsumeResult::NoMatch;
        };
        let facts = ctx.input_mut(|input| {
            let Some(mut index) = input.events.iter().position(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if chord.matches_egui(*key, *modifiers)
                )
            }) else {
                return None;
            };

            let mut had_initial_press = false;
            let mut had_repeat = false;
            let mut released_after_match = false;
            while index < input.events.len() {
                let event = &input.events[index];
                let matching_down = matches!(
                    event,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if chord.matches_egui(*key, *modifiers)
                );
                let matching_release = matches!(
                    event,
                    egui::Event::Key {
                        key,
                        pressed: false,
                        ..
                    } if *key == egui_key
                );
                if !matching_down && !matching_release {
                    index += 1;
                    continue;
                }

                let event = input.events.remove(index);
                if matching_down {
                    let repeat = matches!(event, egui::Event::Key { repeat: true, .. });
                    had_initial_press |= !repeat;
                    had_repeat |= repeat;
                    released_after_match = false;
                } else {
                    released_after_match = true;
                }
            }
            Some((had_initial_press, had_repeat, released_after_match))
        });
        let Some((had_initial_press, had_repeat, released_after_match)) = facts else {
            return PageTurnConsumeResult::NoMatch;
        };
        debug_assert!(had_initial_press || had_repeat);
        Self::cancel_claimed_tab_focus_traversal(ctx, chord);
        let kind = if had_initial_press {
            PageTurnPressKind::InitialPress
        } else {
            PageTurnPressKind::AutoRepeat
        };
        let os_held = self.page_turn_chord_held(ctx, level_permit, chord);
        let still_held = !released_after_match && os_held;
        let operation_id = crate::key_input::egui_operation_key_id(ctx, viewport, |edge| {
            let crate::key_input::KeyOperationEdge::Egui { key, modifiers, .. } = edge else {
                return false;
            };
            chord.matches_egui(key, modifiers)
        })
        .expect("matching egui press has ingress identity");
        let result = Self::classify_page_turn_input(PageTurnKeyInput {
            operation_id,
            kind,
            chord,
            still_held,
            viewport,
        });
        record_page_turn_edge_hold(ctx, viewport, still_held);
        Self::trace_page_turn_edge(chord, "egui", kind, released_after_match, os_held, result);
        result
    }

    /// Say what a physical page-turn edge was taken to be, on a channel that is on by default.
    ///
    /// Placed on the funnel both entry points share. The earlier probe sat on
    /// `consume_page_turn_action`, which the fixed fullscreen arrows never call - they come in
    /// through `consume_fixed_page_turn_chord`. It recorded nothing, and the nothing was read as
    /// "the branch never runs" when it meant "the branch was measured in the wrong place".
    fn trace_page_turn_edge(
        chord: Chord,
        source: &'static str,
        kind: PageTurnPressKind,
        released_after_match: bool,
        os_held: bool,
        result: PageTurnConsumeResult,
    ) {
        if !crate::perf::is_enabled() {
            return;
        }
        let outcome = match result {
            PageTurnConsumeResult::NoMatch => "no_match",
            PageTurnConsumeResult::Trigger(_) => "trigger",
            PageTurnConsumeResult::DroppedReleasedRepeat(_) => "dropped_released_repeat",
            #[cfg(all(windows, feature = "test-script"))]
            PageTurnConsumeResult::ScriptAction { .. } => "script_action",
        };
        crate::perf::event(
            "input",
            "page_turn_edge",
            None,
            0,
            &[
                ("chord", serde_json::Value::from(chord.display_name())),
                ("source", serde_json::Value::from(source)),
                (
                    "kind",
                    serde_json::Value::from(match kind {
                        PageTurnPressKind::InitialPress => "initial",
                        PageTurnPressKind::AutoRepeat => "repeat",
                    }),
                ),
                (
                    "released_after_match",
                    serde_json::Value::from(released_after_match),
                ),
                ("os_held", serde_json::Value::from(os_held)),
                ("outcome", serde_json::Value::from(outcome)),
            ],
        );
    }

    const fn classify_page_turn_input(input: PageTurnKeyInput) -> PageTurnConsumeResult {
        if matches!(input.kind, PageTurnPressKind::InitialPress) || input.still_held {
            PageTurnConsumeResult::Trigger(input)
        } else {
            PageTurnConsumeResult::DroppedReleasedRepeat(input)
        }
    }

    fn page_turn_chord_held(
        &self,
        ctx: &egui::Context,
        permit: Option<crate::keyboard_input::FocusedKeyStatePermit>,
        chord: Chord,
    ) -> bool {
        let Some(permit) = permit.filter(|permit| permit.allows(ctx)) else {
            return false;
        };
        #[cfg(windows)]
        {
            self.key_held_chord_via_os(permit, chord)
        }
        #[cfg(not(windows))]
        {
            let Some(name) = chord.key_name() else {
                return false;
            };
            let Some(key) = name.to_egui() else {
                return false;
            };
            let Some((ctrl, shift, alt)) = chord.key_modifiers() else {
                return false;
            };
            ctx.input(|input| {
                input.modifiers.ctrl == ctrl
                    && input.modifiers.shift == shift
                    && input.modifiers.alt == alt
                    && input.key_down(key)
            })
        }
    }

    fn consume_chord_press_input(
        &self,
        ctx: &egui::Context,
        chord: Chord,
    ) -> Option<ActionPressInput> {
        let key_name = chord.key_name()?;
        let viewport = ctx.viewport_id();
        #[cfg(windows)]
        if crate::key_input::is_frame_active(viewport) {
            if crate::key_input::frame_had_key_down(viewport) {
                let edges = crate::key_input::consume_key_press_edges_with_result(
                    viewport,
                    |edge| chord.matches_key_edge(edge),
                    |edge| key_name.matches_win32(edge.virtual_key, edge.scan_code, edge.extended),
                );
                if edges.matched_count == 0 {
                    return None;
                }
                Self::claim_egui_twin_key_events(ctx, &[chord]);
                Self::cancel_claimed_tab_focus_traversal(ctx, chord);
                return Some(ActionPressInput {
                    operation_id: edges.operation_id,
                    kind: if edges.had_initial_press {
                        PageTurnPressKind::InitialPress
                    } else {
                        PageTurnPressKind::AutoRepeat
                    },
                });
            }
            if Self::frame_active_blocks_egui_fallback(chord) {
                return None;
            }
        }
        if !Self::egui_key_event_fallback_allowed(ctx) {
            return None;
        }
        let egui_key = key_name.egui_twin_key_for_claim()?;
        let kind = ctx.input_mut(|input| {
            let mut matched = false;
            let mut had_initial_press = false;
            input.events.retain(|event| {
                if matches!(event, egui::Event::Key { key, pressed: true, modifiers, .. }
                    if chord.matches_egui(*key, *modifiers))
                {
                    matched = true;
                    had_initial_press |= !matches!(event, egui::Event::Key { repeat: true, .. });
                    return false;
                }
                // A later release belongs to the same consumed physical stream.
                !(matched
                    && matches!(event, egui::Event::Key { key, pressed: false, .. }
                    if *key == egui_key))
            });
            matched.then_some(if had_initial_press {
                PageTurnPressKind::InitialPress
            } else {
                PageTurnPressKind::AutoRepeat
            })
        })?;
        Self::cancel_claimed_tab_focus_traversal(ctx, chord);
        let operation_id = crate::key_input::egui_operation_key_id(ctx, viewport, |edge| {
            let crate::key_input::KeyOperationEdge::Egui { key, modifiers, .. } = edge else {
                return false;
            };
            chord.matches_egui(key, modifiers)
        });
        Some(ActionPressInput { operation_id, kind })
    }

    fn consume_chord_inner(&self, ctx: &egui::Context, chord: Chord, allow_repeat: bool) -> bool {
        if chord.key_name().is_none() {
            return false;
        }
        if crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return false;
        }
        self.consume_owned_chord(ctx, chord, allow_repeat)
    }

    /// The caller must already have proved the keyboard owner may consume this chord.
    fn consume_owned_chord(&self, ctx: &egui::Context, chord: Chord, allow_repeat: bool) -> bool {
        #[cfg(windows)]
        if crate::key_input::is_frame_active(ctx.viewport_id()) {
            if crate::key_input::frame_had_key_down(ctx.viewport_id()) {
                let result = crate::key_input::consume_key_down_with_result(
                    ctx.viewport_id(),
                    allow_repeat,
                    |edge| chord.matches_key_edge(edge),
                );
                if result.matched_count > 0 {
                    // The Win32 KeySlot queue and egui event queue describe the same physical
                    // press. Claim both at this ownership boundary so direct widget readers do
                    // not see the shortcut too. For no-repeat actions, matching repeat events
                    // are claimed without retriggering the action. egui has already derived Tab
                    // traversal in begin_pass, so removing events alone is not enough.
                    Self::remove_matching_egui_key_presses(ctx, chord, allow_repeat);
                    Self::cancel_claimed_tab_focus_traversal(ctx, chord);
                }
                return result.triggered_count > 0;
            }
            if Self::frame_active_blocks_egui_fallback(chord) {
                return false;
            }
        }
        if !Self::egui_key_event_fallback_allowed(ctx) {
            return false;
        }
        let (triggered, matched) = ctx.input_mut(|i| {
            let mut found = false;
            let mut matched = false;
            i.events.retain(|event| {
                let matches = matches!(
                    event,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if chord.matches_egui(*key, *modifiers)
                );
                if !matches {
                    return true;
                }
                matched = true;
                let repeat = matches!(event, egui::Event::Key { repeat: true, .. });
                if allow_repeat {
                    if found {
                        return true;
                    }
                    found = true;
                    return false;
                }
                if !repeat {
                    found = true;
                }
                // A no-repeat shortcut owns its repeat events even though they do not fire the
                // action. This prevents direct widget readers from seeing the repeat.
                false
            });
            (found, matched)
        });
        if matched {
            Self::cancel_claimed_tab_focus_traversal(ctx, chord);
        }
        triggered
    }

    fn consume_chord_press_count(
        &self,
        ctx: &egui::Context,
        chord: Chord,
        allow_repeat: bool,
    ) -> usize {
        if chord.key_name().is_none() || crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return 0;
        }
        #[cfg(windows)]
        if crate::key_input::is_frame_active(ctx.viewport_id())
            && crate::key_input::frame_had_key_down(ctx.viewport_id())
        {
            let result = crate::key_input::consume_all_key_down_with_result(
                ctx.viewport_id(),
                allow_repeat,
                |edge| chord.matches_key_edge(edge),
            );
            if result.matched_count > 0 {
                Self::remove_all_matching_egui_key_presses(ctx, chord);
                Self::cancel_claimed_tab_focus_traversal(ctx, chord);
            }
            return result.triggered_count;
        }
        #[cfg(windows)]
        if crate::key_input::is_frame_active(ctx.viewport_id())
            && Self::frame_active_blocks_egui_fallback(chord)
        {
            return 0;
        }
        if !Self::egui_key_event_fallback_allowed(ctx) {
            return 0;
        }

        let (physical_press_count, matched_repeat, matched) = ctx.input_mut(|i| {
            let mut physical_press_count = 0usize;
            let mut matched_repeat = false;
            let mut matched = false;
            i.events.retain(|event| {
                let matches = matches!(
                    event,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if chord.matches_egui(*key, *modifiers)
                );
                if !matches {
                    return true;
                }
                matched = true;
                if matches!(event, egui::Event::Key { repeat: true, .. }) {
                    matched_repeat = true;
                } else {
                    physical_press_count += 1;
                }
                false
            });
            (physical_press_count, matched_repeat, matched)
        });
        if matched {
            Self::cancel_claimed_tab_focus_traversal(ctx, chord);
        }
        if physical_press_count > 0 {
            physical_press_count
        } else {
            usize::from(allow_repeat && matched_repeat)
        }
    }

    fn cancel_claimed_tab_focus_traversal(ctx: &egui::Context, chord: Chord) {
        if chord.key_name() == Some(KeyName::Tab) {
            crate::egui_focus_policy::cancel_tab_focus_traversal(ctx);
        }
    }

    /// Win32 edge を消費した KeyHold の chord について、同じ物理押下から egui が生成した
    /// イベントを押下 / 離しとも取り除く。物理スロットの所有はこのフレームで確定しており、
    /// 修飾の一致は Win32 側の照合で済んでいる。
    /// frame-active な viewport で、この chord が egui フォールバックへ落ちてよいか。
    ///
    /// Win32 キューを持つ viewport では、そこに edge が無いことが「押されていない」の答え。
    /// egui が畳んだイベントで代用すると、別 viewport / 別物理キーの押下を拾う。
    #[cfg(windows)]
    fn frame_active_blocks_egui_fallback(chord: Chord) -> bool {
        chord
            .key_name()
            .is_some_and(KeyName::egui_event_cannot_identify_slot)
    }

    fn egui_key_event_fallback_allowed(ctx: &egui::Context) -> bool {
        ctx.input(|input| input.viewport().focused).unwrap_or(true)
    }

    fn claim_egui_twin_key_events(ctx: &egui::Context, chords: &[Chord]) {
        let twins: Vec<egui::Key> = chords
            .iter()
            .filter_map(|chord| chord.key_name())
            .filter_map(KeyName::egui_twin_key_for_claim)
            .collect();
        if twins.is_empty() {
            return;
        }
        ctx.input_mut(|i| {
            i.events.retain(
                |event| !matches!(event, egui::Event::Key { key, .. } if twins.contains(key)),
            );
        });
    }

    fn remove_matching_egui_key_presses(ctx: &egui::Context, chord: Chord, allow_repeat: bool) {
        ctx.input_mut(|i| {
            let mut removed = false;
            i.events.retain(|event| {
                let matches = matches!(
                    event,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if chord.matches_egui(*key, *modifiers)
                );
                if !matches {
                    return true;
                }
                if allow_repeat {
                    if removed {
                        return true;
                    }
                    removed = true;
                }
                false
            });
        });
    }

    fn remove_all_matching_egui_key_presses(ctx: &egui::Context, chord: Chord) {
        ctx.input_mut(|i| {
            i.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if chord.matches_egui(*key, *modifiers)
                )
            });
        });
    }

    fn pressed_chord(&self, ctx: &egui::Context, chord: Chord) -> bool {
        if chord.key_name().is_none() {
            return false;
        }
        if crate::keyboard_input::keymap_owner_blocks_shortcuts(ctx) {
            return false;
        }
        #[cfg(windows)]
        if crate::key_input::is_frame_active(ctx.viewport_id()) {
            if crate::key_input::frame_had_key_down(ctx.viewport_id()) {
                return crate::key_input::pressed_key_down(ctx.viewport_id(), |edge| {
                    chord.matches_key_edge(edge)
                });
            }
            if Self::frame_active_blocks_egui_fallback(chord) {
                return false;
            }
        }
        if !Self::egui_key_event_fallback_allowed(ctx) {
            return false;
        }
        ctx.input(|i| {
            i.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if chord.matches_egui(*key, *modifiers)
                )
            })
        })
    }

    #[cfg(windows)]
    fn diagnostic_peek_chord_press(&self, ctx: &egui::Context, chord: Chord) -> bool {
        self.diagnostic_chord_press_snapshot(ctx, chord).result
    }

    #[cfg(windows)]
    pub(crate) fn diagnostic_chord_press_snapshot(
        &self,
        ctx: &egui::Context,
        chord: Chord,
    ) -> DiagnosticChordPressSnapshot {
        let viewport = ctx.viewport_id();
        let key_name = chord.key_name();
        let frame_active = crate::key_input::is_frame_active(viewport);
        let frame_had_key_down = crate::key_input::frame_had_key_down(viewport);
        let win32_viewport_key_down = crate::key_input::pressed_key_down(viewport, |edge| {
            key_name.is_some_and(|key| {
                key.matches_win32(edge.virtual_key, edge.scan_code, edge.extended)
            })
        });
        let win32_viewport_chord_down =
            crate::key_input::pressed_key_down(viewport, |edge| chord.matches_key_edge(edge));
        let win32_any_key_down_source =
            crate::key_input::diagnostic_pressed_key_down_any_viewport(|edge| {
                key_name.is_some_and(|key| {
                    key.matches_win32(edge.virtual_key, edge.scan_code, edge.extended)
                })
            })
            .map(|edge| edge.source_viewport);
        let (egui_key_down, egui_chord_down) = ctx.input(|input| {
            let key_down = input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        ..
                    } if key_name.is_some_and(|name| name.to_egui() == Some(*key))
                )
            });
            let chord_down = input.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } if chord.matches_egui(*key, *modifiers)
                )
            });
            (key_down, chord_down)
        });
        let egui_fallback_allowed = Self::egui_key_event_fallback_allowed(ctx);
        let frame_active_blocks_egui_fallback = Self::frame_active_blocks_egui_fallback(chord);
        let result = key_name.is_some()
            && if frame_active && frame_had_key_down {
                win32_viewport_chord_down
            } else if frame_active && frame_active_blocks_egui_fallback {
                false
            } else {
                egui_fallback_allowed && egui_chord_down
            };

        DiagnosticChordPressSnapshot {
            viewport,
            frame_active,
            frame_had_key_down,
            win32_viewport_key_down,
            win32_viewport_chord_down,
            win32_any_key_down_source,
            egui_key_down,
            egui_chord_down,
            egui_fallback_allowed,
            frame_active_blocks_egui_fallback,
            result,
        }
    }

    fn key_held_chord(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::FocusedKeyStatePermit,
        chord: Chord,
    ) -> bool {
        let _ = ctx;
        // Exact modifiers keep Ctrl+Z / Shift+Z from activating a plain Z hold.
        // Only scrub actions accept modified bindings at validation. On Windows,
        // read OS levels to avoid stale egui modifiers in fullscreen viewports.
        #[cfg(windows)]
        {
            // Windows では OS 直読み (KeyName の固有 VK) を唯一の判定にする
            // (review-v2.3.0 hunt P2):
            // - `to_egui` が None のキー (NumpadEnter / Yen 等) でも hold が成立する
            //   (旧実装は to_egui gate で常に false = 割り当てたのに効かない)。
            // - Numpad0-9 は VK_NUMPAD* で判定されるため、egui fallback (Num0-9 へ畳む)
            //   経由の「上段数字キーで誤発火」も起きない。
            // - Enter / NumpadEnter は共有 VK_RETURN を直接読まず、Win32 edge の extended bit
            //   から作る物理ラッチを使うため、KeyHold でも双方向に分離される。
            self.key_held_chord_via_os(permit, chord)
        }
        #[cfg(not(windows))]
        {
            let Some((ctrl, shift, alt)) = chord.key_modifiers() else {
                return false;
            };
            let Some(name) = chord.key_name() else {
                return false;
            };
            let Some(key) = KeyName::to_egui(name) else {
                return false;
            };
            ctx.input(|i| {
                let m = i.modifiers;
                m.ctrl == ctrl && m.shift == shift && m.alt == alt && i.key_down(key)
            })
        }
    }

    /// Observe a scripted hold through the same production path used by
    /// KeyHold actions. This is evidence-only: it does not consume input or
    /// alter routing.
    #[cfg(all(windows, feature = "test-script"))]
    pub(crate) fn test_script_key_held_chord(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::FocusedKeyStatePermit,
        chord: Chord,
    ) -> bool {
        self.key_held_chord(ctx, permit, chord)
    }

    fn modifier_held_chord(
        &self,
        ctx: &egui::Context,
        permit: crate::keyboard_input::FocusedKeyStatePermit,
        chord: Chord,
    ) -> bool {
        #[cfg(windows)]
        if let Some(kind) = chord.modifier_kind() {
            return modifier_held_via_os(permit, kind);
        }
        ctx.input(|i| chord.matches_modifiers(i.modifiers))
    }
}

impl KeymapSettings {
    pub fn from_keymap(keymap: &Keymap) -> Self {
        let overrides = KeyAction::all()
            .iter()
            .copied()
            .filter_map(|action| {
                keymap
                    .override_chords(action)
                    .map(|chords| KeyBindingOverride {
                        action: action.ini_name().to_string(),
                        chords: chords.iter().copied().map(Chord::settings_name).collect(),
                    })
            })
            .collect();
        Self {
            overrides,
            legacy_ini_migration_done: true,
            legacy_ini_backup: None,
        }
    }

    pub fn import_legacy_ini_if_needed(&mut self, path: &Path) -> LegacyKeymapIniImport {
        let mut result = LegacyKeymapIniImport::default();
        if self.legacy_ini_migration_done {
            return result;
        }

        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                self.legacy_ini_migration_done = true;
                result.changed = true;
                return result;
            }
            Err(err) => {
                result.warnings.push(format!(
                    "failed to read legacy keymap.ini ({}): {}",
                    path.display(),
                    err
                ));
                return result;
            }
        };

        let imported_keymap = Keymap::from_ini_str(&text);
        result
            .warnings
            .extend(imported_keymap.warnings().iter().cloned());
        if self.overrides.is_empty() {
            self.overrides = Self::from_keymap(&imported_keymap).overrides;
        } else {
            result.warnings.push(
                "legacy keymap.ini was found but GUI keymap settings already exist; keeping GUI settings"
                    .to_string(),
            );
        }

        self.legacy_ini_migration_done = true;
        result.changed = true;
        result.imported = true;
        result
    }

    pub fn rename_imported_legacy_ini(&mut self, path: &Path) -> LegacyKeymapIniImport {
        let mut result = LegacyKeymapIniImport::default();
        let backup_path = next_legacy_keymap_backup_path(path);
        match std::fs::rename(path, &backup_path) {
            Ok(()) => {
                self.legacy_ini_backup = Some(backup_path.to_string_lossy().into_owned());
                result.backup_path = Some(backup_path);
                result.changed = true;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                result.warnings.push(format!(
                    "failed to rename legacy keymap.ini ({}): {}",
                    path.display(),
                    err
                ));
            }
        }
        result
    }

    pub fn override_chord_labels(&self, action: KeyAction) -> Option<Vec<String>> {
        self.overrides
            .iter()
            .find(|binding| KeyAction::parse_ini_name(&binding.action) == Some(action))
            .map(|binding| {
                binding
                    .chords
                    .iter()
                    .map(|label| {
                        parse_chord(label)
                            .map(|chord| chord.display_name())
                            .unwrap_or_else(|_| label.clone())
                    })
                    .collect()
            })
    }

    pub fn set_override_chords(&mut self, action: KeyAction, chords: Vec<Chord>) {
        self.remove_override(action);
        self.overrides.push(KeyBindingOverride {
            action: action.ini_name().to_string(),
            chords: chords.into_iter().map(Chord::settings_name).collect(),
        });
    }

    pub fn disable_action(&mut self, action: KeyAction) {
        self.remove_override(action);
        self.overrides.push(KeyBindingOverride {
            action: action.ini_name().to_string(),
            chords: Vec::new(),
        });
    }

    pub fn remove_override(&mut self, action: KeyAction) {
        self.overrides
            .retain(|binding| KeyAction::parse_ini_name(&binding.action) != Some(action));
    }
}

#[cfg(windows)]
fn key_held_via_os(viewport: egui::ViewportId, key: KeyName) -> bool {
    let routed_physical_state = key
        .routed_hold_extended()
        .and_then(|extended| crate::key_input::routed_return_key_held(viewport, extended));
    key_held_from_os_sources(key, routed_physical_state, |virtual_key| {
        crate::key_input::physical_key_down(crate::key_input::PhysicalKeySlot::new(
            virtual_key,
            key.routed_hold_extended().unwrap_or(false),
        ))
    })
}

#[cfg(windows)]
fn key_held_from_os_sources(
    key: KeyName,
    routed_physical_state: Option<bool>,
    async_key_state: impl FnOnce(u32) -> bool,
) -> bool {
    if key.routed_hold_extended().is_some() {
        // These slots share a VK with another physical key. Without a
        // source-routed viewport latch, process-global async state cannot tell
        // which HWND or physical slot owns the hold, so the only safe result
        // is not-held. Other slots keep their existing async fallback.
        return routed_physical_state.unwrap_or(false);
    }
    async_key_state(key.to_vk())
}

#[cfg(windows)]
const fn modifier_virtual_key(kind: ModKind) -> u16 {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_CONTROL, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_SHIFT,
    };

    match kind {
        ModKind::Ctrl => VK_CONTROL.0,
        ModKind::Shift => VK_SHIFT.0,
        ModKind::Alt => VK_MENU.0,
        ModKind::RightCtrl => VK_RCONTROL.0,
        ModKind::RightShift => VK_RSHIFT.0,
        ModKind::RightAlt => VK_RMENU.0,
    }
}

#[cfg(windows)]
pub(crate) fn modifier_held_via_os(
    _permit: crate::keyboard_input::FocusedKeyStatePermit,
    kind: ModKind,
) -> bool {
    let vk = modifier_virtual_key(kind);
    crate::key_input::physical_key_down(crate::key_input::PhysicalKeySlot::new(vk.into(), false))
}

#[cfg(not(windows))]
pub(crate) fn modifier_held_via_os(
    _permit: crate::keyboard_input::FocusedKeyStatePermit,
    _kind: ModKind,
) -> bool {
    false
}

#[cfg(windows)]
pub fn native_video_fullscreen_shortcut_key(
    key: &crate::video::native_window::NativeVideoKeyEvent,
) -> bool {
    if native_video_fixed_shortcut_key(key) {
        return true;
    }
    if let Some(cell) = GLOBAL_NATIVE_VIDEO_CHORDS.get()
        && let Ok(guard) = cell.read()
    {
        return guard.iter().copied().any(|chord| {
            chord.matches_win32_parts(
                key.virtual_key,
                key.scan_code,
                key.extended,
                key.ctrl,
                key.shift,
                key.alt,
            )
        });
    }
    let fallback = Keymap::empty();
    KeyAction::all()
        .iter()
        .copied()
        .filter(|action| native_video_shortcut_action(*action))
        .any(|action| fallback.matches_vk_action(action, key))
}

fn is_context_shortcuts_help_question_chord(chord: Chord) -> bool {
    matches!(
        chord,
        Chord::Key {
            ctrl: false,
            shift: true,
            alt: false,
            key: KeyName::Slash,
        }
    )
}

#[cfg(windows)]
pub(crate) fn native_video_context_shortcuts_help_key_down(
    key: &crate::video::native_window::NativeVideoKeyEvent,
) -> bool {
    #[cfg(test)]
    arrow_query_probe::record(KeyAction::HelpShowContextShortcuts);
    const VK_OEM_2: u32 = 0xBF; // US/JIS: slash key, Shift produces '?'.

    if key.repeat {
        return false;
    }
    let matches = |chord: Chord| {
        if is_context_shortcuts_help_question_chord(chord) {
            key.virtual_key == VK_OEM_2 && key.shift && !key.ctrl && !key.alt
        } else {
            chord.matches_win32_parts(
                key.virtual_key,
                key.scan_code,
                key.extended,
                key.ctrl,
                key.shift,
                key.alt,
            )
        }
    };
    if let Some(cell) = GLOBAL_CONTEXT_HELP_CHORDS.get()
        && let Ok(guard) = cell.read()
    {
        return guard.iter().copied().any(matches);
    }
    KeyAction::HelpShowContextShortcuts
        .default_chords()
        .iter()
        .any(matches)
}

// 引数型 NativeVideoKeyEvent (video::native_window) が cfg(windows) 宣言なので、
// この helper も揃えてゲートする (唯一の呼び出し元
// native_video_fullscreen_shortcut_key も cfg(windows) 済み)。
#[cfg(windows)]
fn native_video_fixed_shortcut_key(key: &crate::video::native_window::NativeVideoKeyEvent) -> bool {
    match key.virtual_key {
        0x1B => !key.ctrl && !key.shift && !key.alt, // Escape
        0x25 | 0x26 | 0x27 | 0x28 => !key.ctrl && !key.shift && !key.alt, // Plain arrows
        0xA6 | 0xA7 => true,                         // Browser back / forward
        _ => false,
    }
}

static GLOBAL_NATIVE_VIDEO_CHORDS: OnceLock<RwLock<Vec<Chord>>> = OnceLock::new();
static GLOBAL_CONTEXT_HELP_CHORDS: OnceLock<RwLock<Vec<Chord>>> = OnceLock::new();

#[derive(Default)]
struct ParsedAction {
    disabled: bool,
    chords: BTreeMap<usize, Chord>,
}

fn strip_inline_comment(line: &str) -> &str {
    let mut cut = line.len();
    for marker in [';', '#'] {
        if let Some(pos) = line.find(marker) {
            cut = cut.min(pos);
        }
    }
    &line[..cut]
}

fn parse_action_lhs(lhs: &str) -> Result<(&str, usize), String> {
    let trimmed = lhs.trim();
    if trimmed.is_empty() {
        return Err("empty action name".to_string());
    }
    if let Some((name, suffix)) = trimmed.rsplit_once('.') {
        if suffix.chars().all(|ch| ch.is_ascii_digit()) {
            let slot: usize = suffix
                .parse()
                .map_err(|_| format!("invalid chord slot '.{suffix}'"))?;
            if !(1..=3).contains(&slot) {
                return Err(format!("chord slot for '{name}' must be 1..3"));
            }
            return Ok((name.trim(), slot));
        }
    }
    Ok((trimmed, 1))
}

fn parse_setting_chords(
    action: KeyAction,
    chord_names: &[String],
    warnings: &mut Vec<String>,
) -> Option<Vec<Chord>> {
    if chord_names.is_empty() {
        return Some(Vec::new());
    }
    let mut chords = Vec::new();
    for (idx, name) in chord_names.iter().take(3).enumerate() {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
            return Some(Vec::new());
        }
        match parse_chord(trimmed) {
            Ok(chord) => {
                if let Err(msg) = chord.validate_for_action(action) {
                    warnings.push(format!(
                        "settings: '{}'.{} ignored: {}",
                        action.ini_name(),
                        idx + 1,
                        msg
                    ));
                    continue;
                }
                if !chords.contains(&chord) {
                    chords.push(chord);
                }
            }
            Err(msg) => warnings.push(format!(
                "settings: '{}'.{} ignored: {}",
                action.ini_name(),
                idx + 1,
                msg
            )),
        }
    }
    if chords.is_empty() {
        None
    } else {
        Some(chords)
    }
}

pub fn parse_chord_for_action(action: KeyAction, text: &str) -> Result<Option<Chord>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let chord = parse_chord(trimmed)?;
    chord.validate_for_action(action).map_err(str::to_string)?;
    Ok(Some(chord))
}

fn parse_chord(rhs: &str) -> Result<Chord, String> {
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut key = None;
    let mut right_modifier = None;
    // A displayed '+' is a key, while the preceding '+' remains a separator:
    // '+' -> Shift+Semicolon, 'Ctrl++' -> Ctrl+Shift+Semicolon.
    let trimmed = rhs.trim();
    let (modifier_part, plus_key) = if trimmed == "+" {
        ("", true)
    } else if let Some(prefix) = trimmed.strip_suffix("++") {
        (prefix, !prefix.is_empty())
    } else {
        (trimmed, false)
    };
    for token in modifier_part
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(kind) = ModKind::parse(token) {
            match kind {
                ModKind::Ctrl | ModKind::Shift | ModKind::Alt => {
                    if right_modifier.is_some() {
                        return Err(format!(
                            "'{rhs}' uses a right-side modifier with another key"
                        ));
                    }
                    match kind {
                        ModKind::Ctrl => ctrl = true,
                        ModKind::Shift => shift = true,
                        ModKind::Alt => alt = true,
                        ModKind::RightCtrl | ModKind::RightShift | ModKind::RightAlt => {
                            unreachable!()
                        }
                    }
                }
                ModKind::RightCtrl | ModKind::RightShift | ModKind::RightAlt => {
                    if key.is_some() || ctrl || shift || alt {
                        return Err(format!(
                            "'{rhs}' uses a right-side modifier with another key"
                        ));
                    }
                    if right_modifier.is_some_and(|current| current != kind) {
                        return Err(format!("'{rhs}' has more than one modifier key"));
                    }
                    right_modifier = Some(kind);
                }
            }
        } else {
            if key.is_some() {
                return Err(format!("'{rhs}' has more than one normal key"));
            }
            if right_modifier.is_some() {
                return Err(format!(
                    "'{rhs}' uses a right-side modifier with another key"
                ));
            }
            if token == "?" || token.eq_ignore_ascii_case("questionmark") {
                shift = true;
                key = Some(KeyName::Slash);
            } else {
                let parsed =
                    KeyName::parse(token).ok_or_else(|| format!("unknown key name '{token}'"))?;
                key = Some(parsed);
            }
        }
    }
    if plus_key {
        if key.is_some() || right_modifier.is_some() {
            return Err(format!("'{rhs}' combines '+' with another key"));
        }
        shift = true;
        key = Some(KeyName::Semicolon);
    }
    if let Some(kind) = right_modifier {
        return Ok(Chord::modifier(kind));
    }
    if let Some(key) = key {
        return Ok(Chord::new(ctrl, shift, alt, key));
    }
    match (ctrl, shift, alt) {
        (true, false, false) => Ok(Chord::modifier(ModKind::Ctrl)),
        (false, true, false) => Ok(Chord::modifier(ModKind::Shift)),
        (false, false, true) => Ok(Chord::modifier(ModKind::Alt)),
        (false, false, false) => Err("empty key chord".to_string()),
        _ => Err(format!("'{rhs}' has more than one modifier key")),
    }
}

fn next_legacy_keymap_backup_path(path: &Path) -> PathBuf {
    let base = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_else(|| "keymap.ini".into());
    for index in 0..1000 {
        let name = if index == 0 {
            format!("{base}.imported.bak")
        } else {
            format!("{base}.imported-{index}.bak")
        };
        let candidate = path.with_file_name(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    path.with_file_name(format!("{base}.imported-extra.bak"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_rotation_1039_actions_register_defaults_ini_and_settings() {
        let defaults = [
            (KeyAction::VideoRotateCw, "R", Chord::key(KeyName::R)),
            (
                KeyAction::VideoRotateCcw,
                "Shift+R",
                Chord::shift(KeyName::R),
            ),
        ];
        for (action, label, chord) in defaults {
            assert!(ALL_ACTIONS.contains(&action));
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.context(), KeyContext::FsVideo);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(
                action.default_chords().iter().collect::<Vec<_>>(),
                vec![chord]
            );
            assert!(native_video_shortcut_action(action));
            let reference = format!(
                "# {} = {label} ; {}",
                action.ini_name(),
                action.description()
            );
            assert!(Keymap::default_reference_ini().contains(&reference));
            assert!(include_str!("../docs/keymap.ini.default").contains(&reference));
            assert!(
                Keymap::empty()
                    .command_display_rows_for_active_scopes(FS_VIDEO_ACTIVE_SCOPES, false)
                    .iter()
                    .any(|row| row.spec.action == action)
            );
            for scopes in [FS_IMAGE_ACTIVE_SCOPES, FS_PAGE_OVERVIEW_ACTIVE_SCOPES] {
                assert!(
                    Keymap::empty()
                        .command_display_rows_for_active_scopes(scopes, true)
                        .iter()
                        .all(|row| row.spec.action != action)
                );
            }
        }
        let keymap = Keymap::from_ini_str("[FsVideo]\nVideoRotateCw = F16\nVideoRotateCcw = F17\n");
        assert!(keymap.warnings().is_empty(), "{:?}", keymap.warnings());
        let settings = KeymapSettings::from_keymap(&keymap);
        let restored = Keymap::from_settings(
            &serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap(),
        );
        assert_eq!(
            restored.effective_chords(KeyAction::VideoRotateCw),
            vec![Chord::key(KeyName::F16)]
        );
        assert_eq!(
            restored.effective_chords(KeyAction::VideoRotateCcw),
            vec![Chord::key(KeyName::F17)]
        );
    }

    #[test]
    fn normalize_toggle_1377_default_binding_and_publication() {
        let action = KeyAction::VideoNormalizeToggle;
        assert!(ALL_ACTIONS.contains(&action));
        assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        assert_eq!(action.context(), KeyContext::FsVideo);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(action.default_chords().iter().count(), 0);
        assert!(Keymap::default().ui_chord_label(action).is_none());
        assert!(native_video_shortcut_action(action));
        let reference = format!("# {} = none ; {}", action.ini_name(), action.description());
        assert!(include_str!("../docs/keymap.ini.default").contains(&reference));
        assert!(Keymap::default_reference_ini().contains(&reference));
        let keymap = Keymap::from_ini_str("[FsVideo]\nVideoNormalizeToggle = F16\n");
        assert_eq!(keymap.ui_chord_label(action).as_deref(), Some("F16"));
    }

    #[test]
    fn stem_1406_part_default_binding_and_publication() {
        let action = KeyAction::VideoPartVolumeToggle;
        assert!(ALL_ACTIONS.contains(&action));
        assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        assert_eq!(action.context(), KeyContext::FsVideo);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(action.default_chords().iter().count(), 0);
        assert!(Keymap::default().ui_chord_label(action).is_none());
        assert!(native_video_shortcut_action(action));
        let reference = format!("# {} = none ; {}", action.ini_name(), action.description());
        assert!(include_str!("../docs/keymap.ini.default").contains(&reference));
        assert!(Keymap::default_reference_ini().contains(&reference));
        let keymap = Keymap::from_ini_str("[FsVideo]\nVideoPartVolumeToggle = F16\n");
        assert_eq!(keymap.ui_chord_label(action).as_deref(), Some("F16"));
    }

    #[test]
    fn audio_effects_1142_default_binding_and_publication() {
        let action = KeyAction::VideoAudioEffectsToggle;
        assert!(ALL_ACTIONS.contains(&action));
        assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        assert_eq!(action.context(), KeyContext::FsVideo);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(
            action.default_chords().iter().collect::<Vec<_>>(),
            vec![Chord::shift(KeyName::M)]
        );
        assert!(native_video_shortcut_action(action));
        let reference = format!(
            "# {} = Shift+M ; {}",
            action.ini_name(),
            action.description()
        );
        assert!(include_str!("../docs/keymap.ini.default").contains(&reference));
        assert!(Keymap::default_reference_ini().contains(&reference));
        let keymap = Keymap::from_ini_str("[FsVideo]\nVideoAudioEffectsToggle = Shift+M\n");
        let conflicts: Vec<_> = keymap
            .binding_conflicts()
            .into_iter()
            .filter(|conflict| conflict.action == action || conflict.other_action == Some(action))
            .collect();
        assert!(conflicts.is_empty(), "{conflicts:?}");
        assert!(
            keymap
                .command_display_rows_for_active_scopes(FS_VIDEO_ACTIVE_SCOPES, false)
                .iter()
                .any(|row| row.spec.action == action)
        );
    }

    #[test]
    fn video_rotation_1039_defaults_pass_existing_fullscreen_conflict_detector() {
        // Explicitly restate the defaults: the detector intentionally skips pairs
        // where neither binding is customized, even through its internal scan.
        let keymap = Keymap::from_ini_str(
            "[FsVideo]\nVideoRotateCw = R\nVideoRotateCcw = Shift+R\n\
             [FsImage]\nFsRotateCw = R\nFsRotateCcw = L\n",
        );
        let rotations = [KeyAction::VideoRotateCw, KeyAction::VideoRotateCcw];
        assert!(
            rotations
                .iter()
                .all(|action| keymap.overrides.contains_key(action))
        );
        let conflicts: Vec<_> = keymap
            .binding_conflicts()
            .into_iter()
            .filter(|conflict| {
                rotations.contains(&conflict.action)
                    || conflict
                        .other_action
                        .is_some_and(|other| rotations.contains(&other))
            })
            .collect();
        assert!(conflicts.is_empty(), "{conflicts:?}");
        assert!(!actions_can_overlap(
            KeyAction::FsRotateCw,
            KeyAction::VideoRotateCw
        ));
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::R),
                FS_VIDEO_ACTIVE_SCOPES,
                ALL_ACTIONS
            ),
            Some(KeyAction::VideoRotateCw)
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::R),
                FS_IMAGE_ACTIVE_SCOPES,
                ALL_ACTIONS
            ),
            Some(KeyAction::FsRotateCw)
        );

        // Positive controls ensure Global, FsCommon, Rating and FsVideo overlaps
        // are actually inspected by the same production detector.
        for other in [
            KeyAction::GlobalOpenFolder,
            KeyAction::FsDisplayMirrorToggle,
            KeyAction::RatingItemStepUp,
            KeyAction::VideoMute,
        ] {
            for (action, chord) in [
                (KeyAction::VideoRotateCw, "R"),
                (KeyAction::VideoRotateCcw, "Shift+R"),
            ] {
                let competing = Keymap::from_ini_str(&format!(
                    "[{}]\n{} = {chord}\n",
                    other.context().ini_name(),
                    other.ini_name()
                ));
                assert!(
                    competing
                        .binding_conflicts()
                        .iter()
                        .any(|conflict| conflict.action == action
                            && conflict.other_action == Some(other)
                            || conflict.action == other && conflict.other_action == Some(action)),
                    "missing conflict between {action:?} and {other:?}"
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn video_rotation_1039_native_forwarding_tracks_defaults_rebinding_and_clear() {
        let _serial = crate::key_input::lock_test_input();
        let event = |virtual_key, shift| crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        let defaults = Keymap::empty();
        defaults.install_global_native_video_shortcuts();
        for (action, shift) in [
            (KeyAction::VideoRotateCw, false),
            (KeyAction::VideoRotateCcw, true),
        ] {
            assert!(defaults.matches_vk_action(action, &event(0x52, shift)));
            assert!(native_video_fullscreen_shortcut_key(&event(0x52, shift)));
        }
        let rebound =
            Keymap::from_ini_str("[FsVideo]\nVideoRotateCw = F16\nVideoRotateCcw = F17\n");
        rebound.install_global_native_video_shortcuts();
        assert!(!native_video_fullscreen_shortcut_key(&event(0x52, false)));
        assert!(!native_video_fullscreen_shortcut_key(&event(0x52, true)));
        for (action, vk) in [
            (KeyAction::VideoRotateCw, 0x7F),
            (KeyAction::VideoRotateCcw, 0x80),
        ] {
            assert!(rebound.matches_vk_action(action, &event(vk, false)));
            assert!(native_video_fullscreen_shortcut_key(&event(vk, false)));
        }
        let cleared =
            Keymap::from_ini_str("[FsVideo]\nVideoRotateCw = none\nVideoRotateCcw = none\n");
        cleared.install_global_native_video_shortcuts();
        for (vk, shift) in [(0x52, false), (0x52, true), (0x7F, false), (0x80, false)] {
            assert!(!native_video_fullscreen_shortcut_key(&event(vk, shift)));
        }
        Keymap::empty().install_global_native_video_shortcuts();
    }

    #[test]
    fn display_mirror_1039_action_is_unbound_shared_fullscreen_press() {
        let action = KeyAction::FsDisplayMirrorToggle;
        assert_eq!(action.ini_name(), "FsDisplayMirrorToggle");
        assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        assert_eq!(action.context(), KeyContext::FsCommon);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert!(ALL_ACTIONS.contains(&action));
        assert!(action.default_chords().is_empty());
        assert!(Keymap::empty().effective_chords(action).is_empty());
        assert!(native_video_shortcut_action(action));
        assert!(!page_overview_action_allowed(action));
        let reference = "# FsDisplayMirrorToggle = none ; 画像・動画を左右反転して表示する";
        assert!(Keymap::default_reference_ini().contains(reference));
        assert!(include_str!("../docs/keymap.ini.default").contains(reference));

        let keymap = Keymap::from_ini_str("[FsCommon]\nFsDisplayMirrorToggle = F16\n");
        assert!(keymap.warnings().is_empty(), "{:?}", keymap.warnings());
        let restored = Keymap::from_settings(&KeymapSettings::from_keymap(&keymap));
        assert_eq!(
            restored.effective_chords(action),
            vec![Chord::key(KeyName::F16)]
        );
        for scopes in [FS_IMAGE_ACTIVE_SCOPES, FS_VIDEO_ACTIVE_SCOPES] {
            assert!(
                restored
                    .command_display_rows_for_active_scopes(scopes, false)
                    .iter()
                    .any(|row| row.spec.action == action)
            );
        }
        assert!(
            restored
                .command_display_rows_for_active_scopes(FS_PAGE_OVERVIEW_ACTIVE_SCOPES, true)
                .iter()
                .all(|row| row.spec.action != action)
        );
    }

    #[test]
    fn display_mirror_1039_custom_press_is_consumed_once() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;
        let action = KeyAction::FsDisplayMirrorToggle;
        let keymap = Keymap::from_ini_str("[FsCommon]\nFsDisplayMirrorToggle = F16\n");
        let ctx = egui::Context::default();
        begin_key_pass(&ctx, egui::Key::F16, egui::Modifiers::NONE);
        assert!(!Keymap::default().consume_action_no_repeat(&ctx, action));
        assert!(keymap.consume_action_no_repeat(&ctx, action));
        assert!(!keymap.consume_action_no_repeat(&ctx, action));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn display_mirror_1039_native_forwarding_tracks_custom_binding_and_clear() {
        let _serial = crate::key_input::lock_test_input();
        let event = |virtual_key| crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        let keymap = Keymap::from_ini_str("[FsCommon]\nFsDisplayMirrorToggle = F16\n");
        keymap.install_global_native_video_shortcuts();
        assert!(native_video_fullscreen_shortcut_key(&event(0x7F)));
        assert!(keymap.matches_vk_action(KeyAction::FsDisplayMirrorToggle, &event(0x7F)));
        let cleared = Keymap::from_ini_str("[FsCommon]\nFsDisplayMirrorToggle = none\n");
        cleared.install_global_native_video_shortcuts();
        assert!(!native_video_fullscreen_shortcut_key(&event(0x7F)));
        Keymap::empty().install_global_native_video_shortcuts();
    }

    #[test]
    fn page_overview_actions_register_defaults_and_keep_existing_bindings() {
        let defaults = [
            (KeyAction::FsPageOverviewToggle, Some(KeyName::O)),
            (KeyAction::FsPageOverviewConfirm, Some(KeyName::Enter)),
            (KeyAction::FsPageOverviewPagePrev, Some(KeyName::PageUp)),
            (KeyAction::FsPageOverviewPageNext, Some(KeyName::PageDown)),
            (KeyAction::FsPageOverviewFirst, Some(KeyName::Home)),
            (KeyAction::FsPageOverviewLast, Some(KeyName::End)),
            (KeyAction::FsPageOverviewColumnsLess, None),
            (KeyAction::FsPageOverviewColumnsMore, None),
        ];
        for (action, key) in defaults {
            assert!(ALL_ACTIONS.contains(&action));
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(
                action.context(),
                if action == KeyAction::FsPageOverviewToggle {
                    KeyContext::FsCommon
                } else {
                    KeyContext::FsPageOverview
                }
            );
            assert_eq!(action.default_chords().iter().next(), key.map(Chord::key));
            assert_eq!(
                action.default_chords().iter().count(),
                usize::from(key.is_some())
            );
            assert!(action.is_user_facing());
        }
        assert_eq!(
            KeyContext::parse("FsPageOverview"),
            Some(KeyContext::FsPageOverview)
        );
        for (action, chord) in [
            (KeyAction::FsSlideshow, Chord::key(KeyName::S)),
            (KeyAction::FsSeekStripToggle, Chord::shift(KeyName::S)),
            (KeyAction::FsCapture, Chord::ctrl(KeyName::S)),
            (KeyAction::GlobalOpenFolder, Chord::ctrl(KeyName::O)),
            (KeyAction::EraseToolEllipse, Chord::key(KeyName::O)),
            (KeyAction::ConcealToolEllipse, Chord::key(KeyName::O)),
            (KeyAction::LaToolEllipse, Chord::key(KeyName::O)),
        ] {
            assert_eq!(
                action.default_chords().iter().next(),
                Some(chord),
                "{action:?}"
            );
        }
        for other in KeyAction::all().iter().copied().filter(|other| {
            *other != KeyAction::FsPageOverviewToggle
                && actions_can_overlap(KeyAction::FsPageOverviewToggle, *other)
        }) {
            assert!(
                !other
                    .default_chords()
                    .iter()
                    .any(|chord| chord == Chord::key(KeyName::O)),
                "the overview O default conflicts with {other:?}"
            );
        }
    }

    #[test]
    fn page_overview_help_and_resolver_use_the_finite_action_set() {
        let keymap = Keymap::empty();
        let rows =
            keymap.command_display_rows_for_active_scopes(FS_PAGE_OVERVIEW_ACTIVE_SCOPES, true);
        assert!(
            rows.iter()
                .all(|row| page_overview_action_allowed(row.spec.action))
        );
        assert_eq!(rows.len(), FS_PAGE_OVERVIEW_ACTION_PRIORITY.len() - 1);
        for action in [
            KeyAction::FsClose,
            KeyAction::FsBackToList,
            KeyAction::FsToggleMetadata,
            KeyAction::FsPageNext,
            KeyAction::FsSlideshow,
            KeyAction::RatingItem1,
            KeyAction::GlobalOpenFolder,
        ] {
            assert!(!page_overview_action_allowed(action), "{action:?}");
            assert!(!rows.iter().any(|row| row.spec.action == action));
        }
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::Backspace),
                FS_PAGE_OVERVIEW_ACTIVE_SCOPES,
                &[KeyAction::FsBackToList]
            ),
            None
        );
        let executable = FS_PAGE_OVERVIEW_ACTION_PRIORITY
            .iter()
            .copied()
            .filter(|action| {
                *action != KeyAction::ToggleDetachedViewerMode
                    && *action != KeyAction::FsCtrlNavPrev
            })
            .collect::<Vec<_>>();
        let rows = keymap.command_display_rows_for_actions(&executable, true);
        assert!(
            !rows
                .iter()
                .any(|row| row.spec.action == KeyAction::ToggleDetachedViewerMode
                    || row.spec.action == KeyAction::FsCtrlNavPrev)
        );
    }

    #[test]
    fn generic_book_view_actions_are_assignable_without_default_bindings() {
        let mut settings = KeymapSettings::default();
        for (action, key) in [
            (KeyAction::FsViewSpread, KeyName::F13),
            (KeyAction::FsViewLandscapeSplit, KeyName::F14),
        ] {
            assert_eq!(action.context(), KeyContext::FsImage);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
            assert!(Keymap::default().effective_chords(action).is_empty());
            assert!(
                Keymap::default_reference_ini()
                    .contains(&format!("# {} = none", action.ini_name()))
            );
            settings.set_override_chords(action, vec![Chord::key(key)]);
            assert_eq!(
                Keymap::from_settings(&settings).effective_chords(action),
                &[Chord::key(key)]
            );
        }
        assert_eq!(
            Keymap::default().effective_chords(KeyAction::FsSpreadLtr),
            &[Chord::key(KeyName::Num2), Chord::key(KeyName::Numpad2)]
        );
    }

    #[test]
    fn page_overview_coexistence_checks_all_potential_actions_without_edit_or_video() {
        for first in FS_PAGE_OVERVIEW_ACTION_PRIORITY.iter().copied() {
            for second in FS_PAGE_OVERVIEW_ACTION_PRIORITY.iter().copied() {
                assert!(actions_can_overlap(first, second), "{first:?} / {second:?}");
            }
        }
        for local in KeyAction::all()
            .iter()
            .copied()
            .filter(|action| action.context() == KeyContext::FsPageOverview)
        {
            for excluded in [
                KeyAction::FsClose,
                KeyAction::FsBackToList,
                KeyAction::GlobalOpenFolder,
                KeyAction::FsSlideshow,
                KeyAction::RatingItem1,
                KeyAction::VideoTileMode,
                KeyAction::EraseToolEllipse,
                KeyAction::ConcealToolEllipse,
                KeyAction::LaToolEllipse,
            ] {
                assert!(
                    !actions_can_overlap(local, excluded),
                    "{local:?} / {excluded:?}"
                );
                assert!(!actions_can_overlap(excluded, local));
            }
        }
        for excluded in [
            KeyAction::VideoTileMode,
            KeyAction::EraseToolEllipse,
            KeyAction::ConcealToolEllipse,
            KeyAction::LaToolEllipse,
        ] {
            assert!(!actions_can_overlap(
                KeyAction::FsPageOverviewToggle,
                excluded
            ));
        }
        assert!(actions_can_overlap(
            KeyAction::FsPageOverviewToggle,
            KeyAction::FsClose
        ));
        assert!(!native_video_shortcut_action(
            KeyAction::FsPageOverviewToggle
        ));
        assert!(native_video_shortcut_action(KeyAction::FsToggleWindowMode));
        assert!(native_video_shortcut_action(KeyAction::VideoTileMode));
        for action in [
            KeyAction::ClearVideoMediaMemory,
            KeyAction::ClearBookResumePositions,
            KeyAction::FsListOrderPrev,
            KeyAction::FsListOrderNext,
        ] {
            assert!(native_video_shortcut_action(action), "{action:?}");
            assert!(!page_overview_action_allowed(action), "{action:?}");
        }
        let keymap = Keymap::empty();
        assert!(
            !keymap
                .command_display_rows_for_active_scopes(FS_VIDEO_ACTIVE_SCOPES, true)
                .iter()
                .any(|row| row.spec.action == KeyAction::FsPageOverviewToggle)
        );
        assert!(
            keymap
                .command_display_rows_for_active_scopes(FS_IMAGE_ACTIVE_SCOPES, true)
                .iter()
                .any(|row| row.spec.action == KeyAction::FsPageOverviewToggle)
        );
    }

    #[test]
    fn page_overview_toggle_enter_reports_confirm_conflict_and_resolves_toggle_first() {
        let keymap = Keymap::from_ini_str("[FsCommon]\nFsPageOverviewToggle = Enter\n");
        assert!(
            keymap
                .binding_conflicts()
                .iter()
                .any(
                    |conflict| conflict.action == KeyAction::FsPageOverviewToggle
                        && conflict.other_action == Some(KeyAction::FsPageOverviewConfirm)
                )
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::Enter),
                FS_PAGE_OVERVIEW_ACTIVE_SCOPES,
                FS_PAGE_OVERVIEW_ACTION_PRIORITY
            ),
            Some(KeyAction::FsPageOverviewToggle)
        );
    }

    #[test]
    fn page_overview_no_repeat_dispatch_consumes_enter_once_without_confirm_fallthrough() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;
        #[cfg(windows)]
        crate::key_input::clear_test_frame();
        let ctx = egui::Context::default();
        let keymap = Keymap::from_ini_str("[FsCommon]\nFsPageOverviewToggle = Enter\n");
        begin_key_pass(&ctx, egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(
            keymap.consume_first_action_no_repeat(
                &ctx,
                FS_PAGE_OVERVIEW_ACTIVE_SCOPES,
                FS_PAGE_OVERVIEW_ACTION_PRIORITY
            ),
            Some(KeyAction::FsPageOverviewToggle)
        );
        assert_eq!(
            keymap.consume_first_action_no_repeat(
                &ctx,
                FS_PAGE_OVERVIEW_ACTIVE_SCOPES,
                FS_PAGE_OVERVIEW_ACTION_PRIORITY
            ),
            None
        );
        ctx.end_pass().drop_without_applying_deltas();
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: true,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        });
        cache_test_keyboard_owner(&ctx);
        assert_eq!(
            keymap.consume_first_action_no_repeat(
                &ctx,
                FS_PAGE_OVERVIEW_ACTIVE_SCOPES,
                FS_PAGE_OVERVIEW_ACTION_PRIORITY
            ),
            None
        );
        assert!(ctx.input(|input| input.events.is_empty()));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn hold_edge_keys_do_not_collapse_numpad_to_top_row() {
        // review-v2.3.0 hunt P2: KeyHold の fast-tap 救済で Numpad0-9 を上段 Num0-9 に
        // 畳まない (畳むとテンキー割当なのに上段数字キーで発火 / イベント消費する)。
        for name in [
            KeyName::Numpad0,
            KeyName::Numpad1,
            KeyName::Numpad5,
            KeyName::Numpad9,
        ] {
            assert_eq!(name.egui_key_for_hold_edges(), None, "{name:?}");
        }
        // 忠実に対応するキーは従来どおり (Z = FsZoomMode 既定、上段数字は上段のまま)。
        assert_eq!(KeyName::Z.egui_key_for_hold_edges(), Some(egui::Key::Z));
        assert_eq!(
            KeyName::Num1.egui_key_for_hold_edges(),
            Some(egui::Key::Num1)
        );
        // to_egui が None のキー (NumpadEnter / Yen) は edge 救済なし = hold は OS 直読み。
        assert_eq!(KeyName::NumpadEnter.egui_key_for_hold_edges(), None);
        assert_eq!(KeyName::IntlYen.egui_key_for_hold_edges(), None);
    }

    fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn begin_key_pass(ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) {
        ctx.begin_pass(egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(modifiers),
                key_event(key, modifiers),
            ],
            ..Default::default()
        });
        assert_eq!(ctx.input(|input| input.modifiers), modifiers);
        assert!(ctx.input(|input| matches!(input.events.first(), Some(egui::Event::ModifiersChanged(value)) if *value == modifiers)));
        cache_test_keyboard_owner(ctx);
    }

    #[test]
    fn last_action_undo_keeps_redo_and_editor_input_priority() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        begin_key_pass(
            &ctx,
            egui::Key::Z,
            egui::Modifiers {
                ctrl: true,
                shift: true,
                ..Default::default()
            },
        );
        assert!(keymap.consume_fixed_chord(&ctx, Chord::ctrl_shift(KeyName::Z)));
        assert!(!keymap.consume_action(&ctx, KeyAction::UndoLastAction));
        ctx.end_pass().drop_without_applying_deltas();

        for editor in [
            KeyAction::EraseUndo,
            KeyAction::ConcealUndo,
            KeyAction::TextUndo,
        ] {
            let ctx = egui::Context::default();
            begin_key_pass(&ctx, egui::Key::Z, egui::Modifiers::CTRL);
            assert!(keymap.consume_action(&ctx, editor));
            assert!(!keymap.consume_action(&ctx, KeyAction::UndoLastAction));
            ctx.end_pass().drop_without_applying_deltas();
        }
        let rebound = Keymap::from_ini_str("[Global]\nUndoLastAction = F16\n");
        let ctx = egui::Context::default();
        begin_key_pass(&ctx, egui::Key::F16, egui::Modifiers::NONE);
        assert!(rebound.consume_action(&ctx, KeyAction::UndoLastAction));
        assert!(!rebound.consume_action(&ctx, KeyAction::UndoLastAction));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn edit_history_permit_respects_rebinding_none_and_other_shortcut_gate() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;
        for (ini, key, modifiers, expected) in [
            ("", egui::Key::Z, egui::Modifiers::CTRL, true),
            (
                "[Global]\nUndoLastAction = F16\n",
                egui::Key::Z,
                egui::Modifiers::CTRL,
                false,
            ),
            (
                "[Global]\nUndoLastAction = F16\n",
                egui::Key::F16,
                egui::Modifiers::NONE,
                true,
            ),
            (
                "[Global]\nUndoLastAction = none\n",
                egui::Key::Z,
                egui::Modifiers::CTRL,
                false,
            ),
        ] {
            let ctx = egui::Context::default();
            let keymap = Keymap::from_ini_str(ini);
            begin_key_pass(&ctx, key, modifiers);
            let owner = crate::keyboard_input::KeyboardOwner::FocusedUi {
                viewport: ctx.viewport_id(),
                widget_id: egui::Id::unique("history-button"),
            };
            crate::keyboard_input::cache_keyboard_owner(&ctx, owner);
            let permit = owner
                .edit_history_key_permit(ctx.viewport_id(), false, false)
                .unwrap();
            assert!(!keymap.consume_action(&ctx, KeyAction::UndoLastAction));
            assert_eq!(
                keymap.consume_edit_history_key(
                    &ctx,
                    permit,
                    EditHistoryKey::Action(KeyAction::UndoLastAction)
                ),
                expected,
                "{ini} {key:?}"
            );
            assert_eq!(ctx.input(|i| i.key_pressed(key)), !expected);
            ctx.end_pass().drop_without_applying_deltas();
        }
        let ctx = egui::Context::default();
        begin_key_pass(&ctx, egui::Key::R, egui::Modifiers::NONE);
        let owner = crate::keyboard_input::KeyboardOwner::FocusedUi {
            viewport: ctx.viewport_id(),
            widget_id: egui::Id::unique("history-slider"),
        };
        crate::keyboard_input::cache_keyboard_owner(&ctx, owner);
        let permit = owner
            .edit_history_key_permit(ctx.viewport_id(), false, false)
            .unwrap();
        assert!(!Keymap::default().consume_edit_history_key(
            &ctx,
            permit,
            EditHistoryKey::Action(KeyAction::FsRotateCw)
        ));
        assert!(!Keymap::default().consume_action(&ctx, KeyAction::FsRotateCw));
        assert!(ctx.input(|i| i.key_pressed(egui::Key::R)));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn edit_history_keymap_owner_table_preserves_non_text_legacy_consumers() {
        use crate::keyboard_input::{
            KeyboardOwner, ShortcutScope, ShortcutSurface, TextInputPhase,
        };
        let _input = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;
        let viewport = egui::ViewportId::ROOT;
        let widget_id = egui::Id::unique("legacy-history-owner");
        let mut owners = vec![
            KeyboardOwner::Modal,
            KeyboardOwner::Unclaimed,
            KeyboardOwner::FocusedUi {
                viewport,
                widget_id,
            },
            KeyboardOwner::ApplicationShortcut {
                scope: ShortcutScope::new(viewport, ShortcutSurface::Main),
            },
            KeyboardOwner::ApplicationShortcut {
                scope: ShortcutScope::new(viewport, ShortcutSurface::Fullscreen),
            },
        ];
        for phase in [
            TextInputPhase::PendingFocus,
            TextInputPhase::Focused,
            TextInputPhase::FocusRecovery,
            TextInputPhase::ImeComposing,
        ] {
            owners.push(KeyboardOwner::TextInput {
                viewport,
                widget_id,
                phase,
            });
        }
        let mut routes = vec![
            (EditHistoryKey::MetaRedo, Chord::ctrl(KeyName::Y)),
            (EditHistoryKey::MetaRedo, Chord::ctrl_shift(KeyName::Z)),
            (EditHistoryKey::PolygonVertexUndo, Chord::ctrl(KeyName::Z)),
        ];
        for action in [
            KeyAction::UndoLastAction,
            KeyAction::EraseUndo,
            KeyAction::EraseRedo,
            KeyAction::ConcealUndo,
            KeyAction::ConcealRedo,
            KeyAction::TextUndo,
            KeyAction::TextRedo,
        ] {
            for chord in action.default_chords().iter() {
                routes.push((EditHistoryKey::Action(action), chord));
            }
        }
        for owner in owners {
            for (route, chord) in routes.iter().copied() {
                for popup_open in [false, true] {
                    for text_edit_focused in [false, true] {
                        for native in [false, true] {
                            if native && !cfg!(windows) {
                                continue;
                            }
                            let key = chord.key_name().unwrap().to_egui().unwrap();
                            let (ctrl, shift, alt) = chord.key_modifiers().unwrap();
                            let modifiers = egui::Modifiers {
                                ctrl,
                                shift,
                                alt,
                                ..Default::default()
                            };
                            let consume = |with_permit| {
                                let ctx = egui::Context::default();
                                begin_key_pass(&ctx, key, modifiers);
                                crate::keyboard_input::cache_keyboard_owner(&ctx, owner);
                                #[cfg(windows)]
                                if native {
                                    crate::key_input::set_test_frame(vec![
                                        crate::key_input::KeyEdge {
                                            operation_id:
                                                crate::key_input::KeyOperationId::unassigned(),
                                            source_hwnd: 1,
                                            source_viewport: viewport,
                                            virtual_key: chord.key_name().unwrap().to_vk(),
                                            scan_code: 0,
                                            extended: false,
                                            pressed: true,
                                            repeat: false,
                                            ctrl,
                                            shift,
                                            alt,
                                        },
                                    ]);
                                }
                                let keymap = Keymap::default();
                                let result = if with_permit {
                                    owner
                                        .edit_history_key_permit(
                                            viewport,
                                            popup_open,
                                            text_edit_focused,
                                        )
                                        .is_some_and(|permit| {
                                            keymap.consume_edit_history_key(&ctx, permit, route)
                                        })
                                } else {
                                    match route {
                                        EditHistoryKey::Action(action) => {
                                            keymap.consume_action(&ctx, action)
                                        }
                                        _ => keymap.consume_fixed_chord(&ctx, chord),
                                    }
                                };
                                assert_eq!(ctx.input(|i| i.key_pressed(key)), !result);
                                ctx.end_pass().drop_without_applying_deltas();
                                #[cfg(windows)]
                                crate::key_input::clear_test_frame();
                                result
                            };
                            let legacy = consume(false);
                            let permitted = consume(true);
                            let extra = matches!(owner, KeyboardOwner::FocusedUi { .. })
                                && !popup_open
                                && !text_edit_focused;
                            assert_eq!(
                                permitted,
                                !text_edit_focused && (legacy || extra),
                                "{owner:?} {route:?} {chord:?} menu={popup_open} text={text_edit_focused} native={native}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn mask_redo_ctrl_shift_z_is_consumed_before_undo() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;

        let keymap = Keymap::empty();
        let modifiers = egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        for (redo, undo) in [
            (KeyAction::ConcealRedo, KeyAction::ConcealUndo),
            (KeyAction::EraseRedo, KeyAction::EraseUndo),
        ] {
            let ctx = egui::Context::default();
            begin_key_pass(&ctx, egui::Key::Z, modifiers);
            assert!(keymap.consume_action(&ctx, redo), "{redo:?}");
            assert!(
                !keymap.consume_action(&ctx, undo),
                "Ctrl+Shift+Z must not fall through to {undo:?}"
            );
            assert_eq!(
                ctx.input(|input| input
                    .events
                    .iter()
                    .filter(|event| matches!(event, egui::Event::Key { .. }))
                    .count()),
                0
            );
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    pub(super) fn cache_test_keyboard_owner(ctx: &egui::Context) {
        let focused_widget = ctx.memory(|memory| memory.focused());
        let owner = crate::keyboard_input::decide_keyboard_owner(
            crate::keyboard_input::KeyboardOwnershipSnapshot {
                viewport: ctx.viewport_id(),
                viewport_focused: true,
                modal: false,
                breadcrumb_popup_open: false,
                text_input: None,
                focused_ui: ctx
                    .egui_wants_keyboard_input()
                    .then_some(focused_widget.unwrap_or(egui::Id::NULL)),
                shortcut_scope: Some(crate::keyboard_input::ShortcutScope::new(
                    ctx.viewport_id(),
                    crate::keyboard_input::ShortcutSurface::Main,
                )),
            },
        );
        crate::keyboard_input::cache_keyboard_owner(ctx, owner);
    }

    fn draw_test_focusable(ctx: &egui::Context, id: &'static str) {
        ctx.root_ui(|root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                let rect = egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(32.0, 32.0));
                let _ = ui.interact(rect, egui::Id::unique(id), egui::Sense::click_and_drag());
            })
        });
    }

    #[cfg(windows)]
    fn tab_edge(repeat: bool) -> crate::key_input::KeyEdge {
        crate::key_input::KeyEdge {
            operation_id: crate::key_input::KeyOperationId::unassigned(),
            source_hwnd: 1,
            source_viewport: egui::ViewportId::ROOT,
            virtual_key: 0x09,
            scan_code: 0x0f,
            extended: false,
            pressed: true,
            repeat,
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    #[cfg(windows)]
    fn plain_key_edge(virtual_key: u32, scan_code: u16) -> crate::key_input::KeyEdge {
        key_edge(virtual_key, scan_code, false, false, false)
    }

    #[cfg(windows)]
    fn key_edge(
        virtual_key: u32,
        scan_code: u16,
        extended: bool,
        ctrl: bool,
        repeat: bool,
    ) -> crate::key_input::KeyEdge {
        crate::key_input::KeyEdge {
            operation_id: crate::key_input::KeyOperationId::unassigned(),
            source_hwnd: 1,
            source_viewport: egui::ViewportId::ROOT,
            virtual_key,
            scan_code,
            extended,
            pressed: true,
            repeat,
            ctrl,
            shift: false,
            alt: false,
        }
    }

    #[cfg(windows)]
    fn ctrl_down_edge(repeat: bool) -> crate::key_input::KeyEdge {
        key_edge(0x28, 0x50, true, true, repeat)
    }

    #[cfg(windows)]
    fn right_edge(repeat: bool, pressed: bool) -> crate::key_input::KeyEdge {
        let mut edge = key_edge(0x27, 0x4d, true, false, repeat);
        edge.pressed = pressed;
        edge
    }

    #[cfg(windows)]
    struct ClearTestKeyFrame;

    #[cfg(windows)]
    impl Drop for ClearTestKeyFrame {
        fn drop(&mut self) {
            crate::key_input::clear_test_frame();
        }
    }

    #[cfg(windows)]
    struct ClearTestSyntheticInput;

    #[cfg(windows)]
    impl Drop for ClearTestSyntheticInput {
        fn drop(&mut self) {
            crate::key_input::clear_test_synthetic_input();
        }
    }

    /// VK を共有するスロットは `GetAsyncKeyState` だけでは物理的にどちらか判別できない。
    /// `key_held_from_os_sources` はそのうち **送信元付きラッチを持つ Enter ペアだけ**を
    /// routed 必須にしているので、共有ペアが増えたら境界の見直しが要る。増えたことに
    /// 気付けるよう、既知の共有をここで固定する。
    ///
    /// `Backslash` / `IntlYen` (0xDC) も共有だが、extended bit で分かれる Enter と違って
    /// scan code でしか分かれず、対応するラッチが無い。KeyHold へ割り当てたときの
    /// 取り違えは残る (§1.43 の後続、実害は Enter と違って「開いた瞬間に押されている」
    /// 状況が無いので小さい)。
    #[test]
    fn shared_virtual_keys_stay_limited_to_the_known_pairs() {
        let source = include_str!("keymap.rs");
        let body = source
            .split_once("pub fn to_vk(self) -> u32 {")
            .expect("to_vk exists")
            .1
            .split_once(
                "
    }",
            )
            .expect("to_vk ends")
            .0;

        let mut by_vk: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();
        for line in body.lines() {
            let Some((slot, vk)) = line.trim().trim_end_matches(',').split_once("=> ") else {
                continue;
            };
            let Some(slot) = slot.trim().strip_prefix("KeyName::") else {
                continue;
            };
            if !vk.starts_with("0x") {
                continue;
            }
            by_vk
                .entry(vk.to_string())
                .or_default()
                .push(slot.to_string());
        }
        assert!(by_vk.len() > 50, "to_vk arms were not parsed: {by_vk:?}");

        let shared: Vec<(String, Vec<String>)> = by_vk
            .into_iter()
            .filter(|(_, slots)| slots.len() > 1)
            .collect();
        let expected = vec![
            (
                "0x0D".to_string(),
                vec!["Enter".to_string(), "NumpadEnter".to_string()],
            ),
            (
                "0xDC".to_string(),
                vec!["Backslash".to_string(), "IntlYen".to_string()],
            ),
        ];
        assert_eq!(
            shared, expected,
            "a new shared VK needs a source-routed hold decision like the Enter pair"
        );
    }

    /// 利用者報告の続き (2026-08-05): 双子 claim だけでは閉じるのが止まらなかった。
    /// ログが理由を示していた -- 同じ押下が **2 つの viewport** に届く。
    ///
    /// ```text
    /// [fs-key] source=root       focused=false keys=Enter:up
    /// [fs-key] source=fullscreen focused=true  keys=Enter:up
    /// ```
    ///
    /// Win32 edge は fullscreen viewport にしか無いので、main 側は claim の対象外。
    /// そこに残った egui `Key::Enter` を `FsClose` が拾っていた。frame-active な viewport は
    /// Win32 キューが正本なので、egui へ落ちてはいけない。
    #[cfg(windows)]
    #[test]
    fn frame_active_viewport_without_the_edge_does_not_match_enter_from_egui() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;

        let keymap = Keymap::from_settings(&KeymapSettings::default());
        let ctx = egui::Context::default();
        let main_viewport = ctx.viewport_id();
        let fullscreen_viewport = egui::ViewportId::from_hash_of(9_u64);

        ctx.begin_pass(egui::RawInput {
            events: vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            ..Default::default()
        });
        cache_test_keyboard_owner(&ctx);
        // edge は fullscreen viewport のもの。main も frame-active (subclass 登録済み)。
        crate::key_input::set_test_frame_for_viewport(
            fullscreen_viewport,
            vec![crate::key_input::KeyEdge {
                operation_id: crate::key_input::KeyOperationId::unassigned(),
                source_hwnd: 2,
                source_viewport: fullscreen_viewport,
                virtual_key: 0x0D,
                scan_code: 0x1C,
                extended: true,
                pressed: true,
                repeat: false,
                ctrl: false,
                shift: false,
                alt: false,
            }],
        );
        crate::key_input::add_test_frame_active_viewport(main_viewport);

        let close = keymap.consume_action(&ctx, KeyAction::FsClose);
        ctx.end_pass().drop_without_applying_deltas();

        assert!(
            !close,
            "edge の無い viewport で egui の Enter を Enter 割り当てに使わない"
        );
    }

    /// 利用者報告 (2026-08-05): `FsZoomMode = Z, NumpadEnter` でテンキー Enter を押すと
    /// ズームに入らず、閲覧中のファイルが閉じた。KeyHold が Win32 edge だけを消費して
    /// egui 側の双子 `Key::Enter` を残していたため、後続の `FsClose` (既定 Enter) が
    /// egui 経路でそれを拾っていた。
    #[cfg(windows)]
    #[test]
    fn numpad_enter_hold_claims_its_egui_twin_so_enter_close_does_not_fire() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;

        let mut settings = KeymapSettings::default();
        settings.set_override_chords(
            KeyAction::FsZoomMode,
            vec![Chord::key(KeyName::Z), Chord::key(KeyName::NumpadEnter)],
        );
        let keymap = Keymap::from_settings(&settings);

        let ctx = egui::Context::default();
        let viewport = ctx.viewport_id();
        let numpad_press = crate::key_input::KeyEdge {
            operation_id: crate::key_input::KeyOperationId::unassigned(),
            source_hwnd: 1,
            source_viewport: viewport,
            virtual_key: 0x0D,
            scan_code: 0x1C,
            extended: true,
            pressed: true,
            repeat: false,
            ctrl: false,
            shift: false,
            alt: false,
        };

        // Windows は本体 / テンキーどちらの Enter でも同じ egui イベントを出す。
        ctx.begin_pass(egui::RawInput {
            events: vec![key_event(egui::Key::Enter, egui::Modifiers::NONE)],
            ..Default::default()
        });
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame_for_viewport(viewport, vec![numpad_press]);

        let hold = keymap.take_key_hold_edges(&ctx, KeyAction::FsZoomMode);
        let close = keymap.consume_action(&ctx, KeyAction::FsClose);
        ctx.end_pass().drop_without_applying_deltas();

        assert_eq!(hold, (true, false), "テンキー Enter で hold の押下が立つ");
        assert!(!close, "同じ押下で Enter 割り当ての FsClose を発火させない");
    }

    #[cfg(windows)]
    #[test]
    fn fs_zoom_numpad_enter_does_not_use_unrouted_vk_return_hold() {
        let mut settings = KeymapSettings::default();
        settings.set_override_chords(
            KeyAction::FsZoomMode,
            vec![Chord::key(KeyName::NumpadEnter)],
        );
        let keymap = Keymap::from_settings(&settings);
        let chords = keymap.override_chords(KeyAction::FsZoomMode).unwrap();
        let key = chords[0].key_name().unwrap();

        assert_eq!(key, KeyName::NumpadEnter);
        assert!(!key_held_from_os_sources(key, None, |_| unreachable!()));
        assert!(key_held_from_os_sources(KeyName::Z, None, |virtual_key| {
            assert_eq!(virtual_key, 0x5A);
            true
        }));
    }

    #[cfg(windows)]
    #[test]
    fn enter_hold_stays_false_before_and_after_viewport_routing_without_owned_input() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let viewport = egui::ViewportId::from_hash_of(1_u64);

        let before_registration = key_held_from_os_sources(
            KeyName::Enter,
            crate::key_input::routed_return_key_held(viewport, false),
            |_| true,
        );

        crate::key_input::set_test_frame_for_viewport(viewport, Vec::new());
        crate::key_input::set_test_return_key_state(viewport, false, false);
        let after_registration = key_held_from_os_sources(
            KeyName::Enter,
            crate::key_input::routed_return_key_held(viewport, false),
            |_| true,
        );

        assert_eq!((before_registration, after_registration), (false, false));
    }

    #[cfg(windows)]
    #[test]
    fn key_hold_state_distinguishes_both_enter_directions() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let viewport = egui::ViewportId::from_hash_of(2_u64);
        crate::key_input::set_test_frame_for_viewport(viewport, Vec::new());

        crate::key_input::set_test_return_key_state(viewport, true, false);
        assert!(key_held_via_os(viewport, KeyName::Enter));
        assert!(!key_held_via_os(viewport, KeyName::NumpadEnter));

        crate::key_input::set_test_return_key_state(viewport, false, true);
        assert!(!key_held_via_os(viewport, KeyName::Enter));
        assert!(key_held_via_os(viewport, KeyName::NumpadEnter));
    }

    fn key_action_enum_names_from_source() -> std::collections::BTreeSet<String> {
        let source = include_str!("keymap.rs");
        let start = source
            .find("pub enum KeyAction {")
            .expect("KeyAction enum not found");
        let body = &source[start + "pub enum KeyAction {".len()..];
        let end = body.find("\n}").expect("KeyAction enum end not found");
        body[..end]
            .lines()
            .filter_map(|line| {
                let name = line.trim().trim_end_matches(',');
                (!name.is_empty() && !name.starts_with("//")).then(|| name.to_string())
            })
            .collect()
    }

    fn all_actions_names_from_source() -> std::collections::BTreeSet<String> {
        let source = include_str!("keymap.rs");
        let start = source
            .find("const ALL_ACTIONS: &[KeyAction]")
            .expect("ALL_ACTIONS not found");
        let body = &source[start..];
        let start = body.find("&[").expect("ALL_ACTIONS body not found") + 2;
        let body = &body[start..];
        let end = body.find("\n];").expect("ALL_ACTIONS end not found");
        body[..end]
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                line.strip_prefix("KeyAction::")
                    .map(|name| name.trim_end_matches(',').to_string())
            })
            .collect()
    }

    fn enum_variant_names_from_source(enum_name: &str) -> std::collections::BTreeSet<String> {
        let source = include_str!("keymap.rs");
        let marker = format!("pub enum {enum_name} {{");
        let start = source.find(&marker).expect("enum not found");
        let body = &source[start + marker.len()..];
        let end = body.find("\n}").expect("enum end not found");
        body[..end]
            .lines()
            .filter_map(|line| {
                let name = line.trim().trim_end_matches(',');
                (!name.is_empty() && !name.starts_with("//")).then(|| name.to_string())
            })
            .collect()
    }

    fn ring_action_enum_names_from_source() -> std::collections::BTreeSet<String> {
        let source = include_str!("ring_shortcut.rs");
        let start = source
            .find("pub enum RingActionId {")
            .expect("RingActionId enum not found");
        let body = &source[start + "pub enum RingActionId {".len()..];
        let end = body.find("\n}").expect("RingActionId enum end not found");
        body[..end]
            .lines()
            .filter_map(|line| {
                let name = line
                    .trim()
                    .trim_end_matches(',')
                    .split_once('(')
                    .map_or_else(
                        || line.trim().trim_end_matches(','),
                        |(name, _)| name.trim(),
                    );
                (!name.is_empty() && !name.starts_with("//")).then(|| name.to_string())
            })
            .collect()
    }

    fn add_numbered_names(
        out: &mut std::collections::BTreeSet<String>,
        prefix: &str,
        range: std::ops::RangeInclusive<usize>,
    ) {
        out.extend(range.map(|number| format!("{prefix}{number}")));
    }

    fn add_drive_names(out: &mut std::collections::BTreeSet<String>, prefix: &str) {
        out.extend(('C'..='Z').map(|letter| format!("{prefix}{letter}")));
    }

    #[test]
    fn all_actions_inventory_matches_key_action_enum() {
        assert_eq!(
            key_action_enum_names_from_source(),
            all_actions_names_from_source()
        );
    }

    fn directly_routed_video_actions(
        source: &str,
        marker: impl Fn(&str) -> Vec<String>,
    ) -> std::collections::HashSet<KeyAction> {
        let compact: String = source.chars().filter(|ch| !ch.is_whitespace()).collect();
        KeyAction::all()
            .iter()
            .copied()
            .filter(|action| action.context() == KeyContext::FsVideo)
            .filter(|action| {
                marker(action.ini_name())
                    .iter()
                    .any(|needle| compact.contains(needle))
            })
            .collect()
    }

    #[test]
    fn native_video_actions_have_an_egui_consume_route() {
        let native_source = include_str!("app/native_video.rs");
        let egui_source = include_str!("ui_fullscreen.rs");
        let native_compact: String = native_source
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        let egui_compact: String = egui_source
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();

        let mut native_actions = directly_routed_video_actions(native_source, |name| {
            vec![
                format!("matches_vk_action(KeyAction::{name},&key)"),
                format!("resolved_action==Some(KeyAction::{name})"),
            ]
        });
        let mut egui_actions = directly_routed_video_actions(egui_source, |name| {
            vec![
                format!("consume_action(ctx,KeyAction::{name})"),
                format!("consume_action_no_repeat(ctx,KeyAction::{name})"),
            ]
        });

        let native_slot_route =
            "VIDEO_ADJUST_SLOT_ACTIONS.iter().position(|action|*action==resolved)";
        assert!(
            native_compact.contains(native_slot_route)
                && native_compact
                    .contains("foractioninVIDEO_ADJUST_SLOT_ACTIONS{ifmatches(action)"),
            "native video adjustment-slot route changed; update this inventory test with it"
        );
        native_actions.extend(VIDEO_ADJUST_SLOT_ACTIONS);

        let egui_slot_route = "VIDEO_ADJUST_SLOT_ACTIONS.iter().position(|action|self.keymap.consume_action_no_repeat(ctx,*action))";
        assert!(
            egui_compact.contains(egui_slot_route),
            "egui video adjustment-slot route changed; update this inventory test with it"
        );
        egui_actions.extend(VIDEO_ADJUST_SLOT_ACTIONS);

        let egui_seek_strip_route =
            "consume_first_action(ctx,FS_VIDEO_ACTIVE_SCOPES,&VIDEO_SEEK_STRIP_ACTIONS,)";
        assert!(
            egui_compact.contains(egui_seek_strip_route),
            "egui video seek-strip route changed; update this inventory test with it"
        );
        egui_actions.extend(VIDEO_SEEK_STRIP_ACTIONS);

        let egui_file_navigation_route = "consume_first_action(ctx,FS_VIDEO_ACTIVE_SCOPES,&[KeyAction::VideoPrevFile,KeyAction::VideoNextFile],)";
        assert!(
            egui_compact.contains(egui_file_navigation_route),
            "egui video file-navigation route changed; update this inventory test with it"
        );
        egui_actions.extend([KeyAction::VideoPrevFile, KeyAction::VideoNextFile]);

        // These routes consume a selected array element rather than a literal action.
        let speed_actions = "KeyAction::VideoSpeedUp,KeyAction::VideoSpeedDown,KeyAction::VideoSpeedFineUp,KeyAction::VideoSpeedFineDown,KeyAction::VideoSpeedReset,KeyAction::VideoSpeedCycle,";
        assert!(
            egui_compact.contains(&format!(
                "foractionin[{speed_actions}]{{ifself.keymap.consume_action_no_repeat(ctx,action)"
            )),
            "music speed consume route changed"
        );
        assert!(egui_compact.contains(&format!(
            "[KeyAction::VideoRotateCw,KeyAction::VideoRotateCcw,{speed_actions}].into_iter().find(|action|self.keymap.consume_action_no_repeat(ctx,*action))"
        )), "egui video speed consume route changed");
        egui_actions.extend([
            KeyAction::VideoSpeedUp,
            KeyAction::VideoSpeedDown,
            KeyAction::VideoSpeedFineUp,
            KeyAction::VideoSpeedFineDown,
            KeyAction::VideoSpeedReset,
            KeyAction::VideoSpeedCycle,
        ]);

        // Music and the egui video fallback share one route after all existing key consumers (§1.1297).
        let timeline_range_route = "forrange_actionin[KeyAction::VideoTimelineRangeNarrower,KeyAction::VideoTimelineRangeWider,]{ifself.assigned_egui_video_owner_allowed(ctx,fs_idx,range_action,false)&&self.keymap.consume_action_no_repeat(ctx,range_action)";
        assert_eq!(
            egui_compact.matches(timeline_range_route).count(),
            1,
            "egui timeline range route changed; update this inventory test with it"
        );
        assert!(egui_compact.contains("ifis_video_fs||fs_music_view_active{"));
        egui_actions.extend([
            KeyAction::VideoTimelineRangeNarrower,
            KeyAction::VideoTimelineRangeWider,
        ]);

        // Intentionally native-only actions belong here only with a reason explaining why the
        // main-window egui path must not support them. There are currently none.
        const INTENTIONAL_NATIVE_ONLY: &[(KeyAction, &str)] = &[];
        let allowlisted: std::collections::HashSet<_> = INTENTIONAL_NATIVE_ONLY
            .iter()
            .map(|(action, reason)| {
                assert!(
                    !reason.trim().is_empty(),
                    "{action:?} needs an allowlist reason"
                );
                *action
            })
            .collect();

        let mut unexpected: Vec<_> = native_actions
            .difference(&egui_actions)
            .filter(|action| !allowlisted.contains(action))
            .map(|action| action.ini_name())
            .collect();
        unexpected.sort_unstable();
        assert!(
            unexpected.is_empty(),
            "FsVideo actions routed only by the native presenter: {unexpected:?}"
        );

        let mut stale_allowlist: Vec<_> = allowlisted
            .difference(&native_actions)
            .chain(allowlisted.intersection(&egui_actions))
            .map(|action| action.ini_name())
            .collect();
        stale_allowlist.sort_unstable();
        stale_allowlist.dedup();
        assert!(
            stale_allowlist.is_empty(),
            "native-only allowlist entries now have no native route or gained an egui route: {stale_allowlist:?}"
        );
    }

    #[test]
    fn bucket_tool_actions_register_k_in_distinct_edit_contexts() {
        let cases = [
            (
                KeyAction::EraseToolBucket,
                KeyContext::Erase,
                "EraseToolBucket",
            ),
            (
                KeyAction::LaToolBucket,
                KeyContext::LocalAdjust,
                "LaToolBucket",
            ),
            (
                KeyAction::ConcealToolBucket,
                KeyContext::Conceal,
                "ConcealToolBucket",
            ),
        ];

        for (action, context, ini_name) in cases {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(action.ini_name(), ini_name);
            assert_eq!(action.context(), context);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(
                action.default_chords().iter().next(),
                Some(Chord::key(KeyName::K))
            );
            assert!(
                KeyAction::all()
                    .iter()
                    .copied()
                    .filter(|other| *other != action && other.context() == context)
                    .all(|other| !other
                        .default_chords()
                        .iter()
                        .any(|chord| chord == Chord::key(KeyName::K))),
                "{ini_name} must be the only K binding in {context:?}"
            );
        }
    }

    #[test]
    fn favorite_picker_labels_match_and_persisted_names_are_stable() {
        use crate::ring_shortcut::{RingActionId, RingShortcutContext};

        for (action, ini_name) in [
            (KeyAction::GridOpenFavoritePicker, "GridOpenFavoritePicker"),
            (KeyAction::FsOpenFavoritePicker, "FsOpenFavoritePicker"),
        ] {
            assert_eq!(action.description(), "お気に入りを選ぶ");
            assert_eq!(compact_key_action_label(action), "お気に入りを選ぶ");
            assert_eq!(action.ini_name(), ini_name);
        }
        let ring = RingActionId::CycleFavorite;
        assert_eq!(ring.as_str(), "cycle_favorite");
        for &context in RingShortcutContext::all() {
            assert!(ring.is_valid_for_context(context));
            assert_eq!(ring.label_for_context(context), "お気に入りを選ぶ");
        }
    }

    #[test]
    fn ring_actions_are_classified_for_key_action_parity() {
        let mut key_handled = std::collections::BTreeSet::from([
            "AddToBook".to_string(),
            "AddToCollection".to_string(),
            "PinRepresentativeThumb".to_string(),
            "ToggleDetachedViewer".to_string(),
            "ToggleWindowMode".to_string(),
            "ToggleMaximize".to_string(),
            "MinimizeWindow".to_string(),
            "CloseFullscreen".to_string(),
            "OpenPreferences".to_string(),
            "OpenOperationCustomize".to_string(),
            "ClearRecentFolders".to_string(),
            "ClearSearchInputHistory".to_string(),
            "ClearReadingHistory".to_string(),
            "ClearQuickFolderSlots".to_string(),
            "GridToggleDetails".to_string(),
            "GridToggleCheck".to_string(),
            "GridSelectAll".to_string(),
            "GridOrganizeFiles".to_string(),
            "GridOpenSelectedAsPage".to_string(),
            "GridOpenSelectedAsList".to_string(),
            "GridMoveFirst".to_string(),
            "GridMoveLast".to_string(),
            "GridParentFolder".to_string(),
            "GridPhysicalParentFolder".to_string(),
            "TreeFolderPrev".to_string(),
            "TreeFolderNext".to_string(),
            "SiblingFolderPrev".to_string(),
            "SiblingFolderNext".to_string(),
            "ImageRotateLeft".to_string(),
            "ImageRotateRight".to_string(),
            "ImageCapture".to_string(),
            "ImageToggleMetadata".to_string(),
            "ImageSlideshow".to_string(),
            "ImagePageOverview".to_string(),
            "ImageZoomMode".to_string(),
            "ImagePixelGrid".to_string(),
            "ImageBackgroundCycle".to_string(),
            "ImageFitModeCycle".to_string(),
            "ImageComparePin".to_string(),
            "CopyFiles".to_string(),
            "CopyEditedImage".to_string(),
            "ImageCopyToClipboard".to_string(),
            "ImageCopyPath".to_string(),
            "ImageCopyFileName".to_string(),
            "ImageHome".to_string(),
            "ImageEnd".to_string(),
            "ImageSpreadShiftLeft".to_string(),
            "ImageSpreadShiftRight".to_string(),
            "ImageSpreadShiftPrev".to_string(),
            "ImageSpreadShiftNext".to_string(),
            "ImageSpreadStepPrev".to_string(),
            "ImageSpreadStepNext".to_string(),
            "VideoCapture".to_string(),
            "VideoMute".to_string(),
            "VideoLoop".to_string(),
            "VideoBookmark".to_string(),
            "VideoMarkerPrev".to_string(),
            "VideoMarkerNext".to_string(),
            "VideoTileMode".to_string(),
            "VideoExternalPlayer".to_string(),
            "VideoSeekBackSmall".to_string(),
            "VideoSeekForwardSmall".to_string(),
            "VideoSeekBackMedium".to_string(),
            "VideoSeekForwardMedium".to_string(),
            "VideoSeekBackLarge".to_string(),
            "VideoSeekForwardLarge".to_string(),
            "OpenLocationDriveList".to_string(),
            "OpenLocationReadingHistory".to_string(),
            "OpenLocationRating1".to_string(),
            "OpenLocationRating2".to_string(),
            "OpenLocationRating3".to_string(),
            "OpenLocationRating4".to_string(),
            "OpenLocationRating5".to_string(),
            "OpenLocationBooksRoot".to_string(),
            "OpenLocationDesktop".to_string(),
            "OpenLocationPictures".to_string(),
            "OpenLocationDownloads".to_string(),
        ]);
        key_handled.extend([
            "CycleFavorite".to_string(),
            "CloseMainWindow".to_string(),
            "QuitApplication".to_string(),
            "GridScrollTop".to_string(),
            "GridScrollBottom".to_string(),
            "GridToggleSnapshotLock".to_string(),
            "ImageOpenFolder".to_string(),
            "CollectionPrev".to_string(),
            "CollectionNext".to_string(),
            "BookPrev".to_string(),
            "BookNext".to_string(),
        ]);
        add_numbered_names(&mut key_handled, "ScriptSlot", 1..=20);
        add_numbered_names(&mut key_handled, "OpenCollection", 1..=20);
        add_numbered_names(&mut key_handled, "OpenBook", 1..=20);
        add_numbered_names(&mut key_handled, "OpenFavorite", 1..=20);
        add_drive_names(&mut key_handled, "OpenDrive");
        add_numbered_names(&mut key_handled, "GridColumnCount", 1..=20);

        let fixed_or_ring_only = std::collections::BTreeSet::from([
            // These are intentionally fixed because they depend on OS/browser routes
            // or reserved navigation semantics rather than ordinary keymap dispatch.
            "GridHistoryBack".to_string(),
            "GridHistoryForward".to_string(),
            // PageUp/PageDown-style fixed direction for ring/mouse/gesture assignments.
            "ImageSpreadShiftPrev".to_string(),
            "ImageSpreadShiftNext".to_string(),
        ]);

        let mut classified = key_handled;
        classified.extend(fixed_or_ring_only);

        let mut ring_actions = ring_action_enum_names_from_source();
        ring_actions.remove("None");
        ring_actions.remove("Unknown");
        ring_actions.remove("Key");
        assert_eq!(
            ring_actions, classified,
            "Every RingActionId must be classified as KeyAction-backed or intentionally fixed/ring-only"
        );
    }

    #[test]
    fn input_assignment_1212_destinations_match_key_admission() {
        use OperationScreenId::*;
        let exceptions = [
            (
                KeyAction::GlobalLocalSearch,
                Image,
                false,
                "検索パネルは一覧が所有",
            ),
            (
                KeyAction::GlobalFavSearch,
                Image,
                false,
                "検索パネルは一覧が所有",
            ),
            (
                KeyAction::GlobalMetadataSearch,
                Image,
                false,
                "検索パネルは一覧が所有",
            ),
            (
                KeyAction::GlobalOpenFolder,
                Image,
                false,
                "フォルダを開く本体は一覧が所有",
            ),
            (
                KeyAction::UndoLastAction,
                LocalAdjust,
                true,
                "補正レイヤーの履歴ハンドラ",
            ),
            (KeyAction::UndoLastAction, Video, true, "音楽の履歴のみ"),
            (
                KeyAction::VideoPlayPause,
                Image,
                true,
                "アニメーションの再生停止",
            ),
            (KeyAction::FsExport, SnsSplit, true, "SNS 分割の通常出力"),
            (
                KeyAction::HelpShowContextShortcuts,
                Video,
                true,
                "native のヘルプ専用入口",
            ),
            (
                KeyAction::HelpShowContextShortcuts,
                Erase,
                true,
                "編集の専用ヘルプ入口",
            ),
            (
                KeyAction::HelpShowContextShortcuts,
                Conceal,
                true,
                "編集の専用ヘルプ入口",
            ),
            (
                KeyAction::HelpShowContextShortcuts,
                Crop,
                true,
                "編集の専用ヘルプ入口",
            ),
            (
                KeyAction::HelpShowContextShortcuts,
                SnsSplit,
                true,
                "編集の専用ヘルプ入口",
            ),
            (
                KeyAction::HelpShowContextShortcuts,
                Text,
                true,
                "編集の専用ヘルプ入口",
            ),
            (
                KeyAction::HelpShowContextShortcuts,
                LocalAdjust,
                true,
                "編集の専用ヘルプ入口",
            ),
        ];
        let mut used = std::collections::HashSet::new();
        for &action in KeyAction::all() {
            if !action.is_user_facing() || action.trigger() != KeyTrigger::Press {
                continue;
            }
            for screen in OPERATION_SCREENS {
                let baseline = match screen.id {
                    Video => native_video_shortcut_action(action),
                    PageOverview => page_overview_action_allowed(action),
                    _ => screen.scopes.contains(&action.context()),
                };
                let actual = crate::assigned_route::action_screens(action).contains(&screen.id);
                if let Some((_, _, expected, reason)) = exceptions
                    .iter()
                    .find(|(a, s, _, _)| *a == action && *s == screen.id)
                {
                    assert_ne!(
                        baseline, *expected,
                        "obsolete exception: {action:?} {:?}: {reason}",
                        screen.id
                    );
                    assert_eq!(actual, *expected, "{action:?} {:?}: {reason}", screen.id);
                    assert!(used.insert((action, screen.id)));
                } else {
                    assert_eq!(
                        actual, baseline,
                        "missing exception: {action:?} {:?}",
                        screen.id
                    );
                }
            }
        }
        assert_eq!(used.len(), exceptions.len());
    }
    #[test]
    fn all_actions_have_unique_names_and_parse_back() {
        let mut names = std::collections::BTreeSet::new();
        for action in KeyAction::all().iter().copied() {
            assert!(
                names.insert(action.ini_name()),
                "duplicate key action ini name: {}",
                action.ini_name()
            );
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
            for chord in action.default_chords().iter() {
                assert!(
                    chord.validate_for_action(action).is_ok(),
                    "{} has an invalid default chord: {}",
                    action.ini_name(),
                    chord.display_name()
                );
            }
        }
    }

    #[test]
    fn video_ab_repeat_individual_actions_ini_context_trigger_and_no_defaults() {
        for (action, name) in [
            (KeyAction::VideoAbRepeatSetStart, "VideoAbRepeatSetStart"),
            (KeyAction::VideoAbRepeatSetEnd, "VideoAbRepeatSetEnd"),
            (KeyAction::VideoAbRepeatClear, "VideoAbRepeatClear"),
        ] {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(action.ini_name(), name);
            assert_eq!(KeyAction::parse_ini_name(name), Some(action));
            assert_eq!(action.context(), KeyContext::FsVideo);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(action.default_chords().iter().count(), 0);
            let keymap = Keymap::from_ini_str(&format!("[FsVideo]\n{name} = F16\n"));
            assert!(keymap.warnings().is_empty());
            let chords = vec![Chord::key(KeyName::F16)];
            assert_eq!(keymap.effective_chords(action), chords);
            let restored = Keymap::from_settings(&KeymapSettings::from_keymap(&keymap));
            assert_eq!(restored.effective_chords(action), chords);
            assert!(!ring_action_enum_names_from_source().contains(name));
        }
    }

    #[test]
    fn video_ab_repeat_default_and_ini_roundtrip_without_conflicts() {
        let action = KeyAction::VideoAbRepeat;
        let chord = Chord::shift(KeyName::L);
        assert!(KeyAction::all().contains(&action));
        assert_eq!(action.ini_name(), "VideoAbRepeat");
        assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
        assert_eq!(action.context(), KeyContext::FsVideo);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(
            action.default_chords().iter().collect::<Vec<_>>(),
            vec![chord]
        );
        assert!(
            KeyAction::all()
                .iter()
                .copied()
                .filter(|&other| other != action)
                .all(|other| !other.default_chords().iter().any(|other| other == chord))
        );
        let keymap = Keymap::from_ini_str("[FsVideo]\nVideoAbRepeat = Shift+L\n");
        assert!(keymap.warnings().is_empty());
        assert_eq!(keymap.effective_chords(action), vec![chord]);
        let restored = Keymap::from_settings(&KeymapSettings::from_keymap(&keymap));
        assert_eq!(restored.effective_chords(action), vec![chord]);
        // A-B is deliberately keyboard / HUD only; no ring action is introduced.
        assert!(!ring_action_enum_names_from_source().contains("VideoAbRepeat"));
    }

    /// 一覧の一括書き出しは、フルスクリーンの書き出しと**別の action** として持つ。
    ///
    /// 既定キーが同じなので 1 つへまとめたくなるが、まとめると利用者が保存済みの
    /// keymap 上書き (action 名がキー) の意味が黙って変わる。`FsExport` を割り当て直して
    /// いた人の一覧側まで一緒に動いてしまう。
    #[test]
    fn grid_and_fullscreen_export_are_separate_actions_that_rebind_independently() {
        assert_ne!(KeyAction::GridExportSelection, KeyAction::FsExport);
        assert_eq!(KeyAction::GridExportSelection.context(), KeyContext::Grid);
        assert_eq!(KeyAction::FsExport.context(), KeyContext::FsImage);
        // 既定は両方 Ctrl+E。利用者から見た操作は変わらない。
        let grid_default: Vec<Chord> = KeyAction::GridExportSelection
            .default_chords()
            .iter()
            .collect();
        let fs_default: Vec<Chord> = KeyAction::FsExport.default_chords().iter().collect();
        assert_eq!(grid_default, fs_default);

        // 保存済みの上書きで片方を割り当て直しても、もう片方は既定のまま動かない。
        // これが action を分けている理由そのものなので、保存形式から組み直して確かめる。
        let rebound = Chord::ctrl_shift(KeyName::E);
        let mut settings = KeymapSettings::default();
        settings.set_override_chords(KeyAction::FsExport, vec![rebound]);
        let keymap = Keymap::from_settings(&settings);
        assert_eq!(
            keymap.effective_chords(KeyAction::GridExportSelection),
            grid_default
        );
        assert_eq!(keymap.effective_chords(KeyAction::FsExport), vec![rebound]);
    }

    #[test]
    fn image_combine_and_flipbook_are_unbound_grid_press_actions_in_both_catalogs() {
        for (action, ini_name, command_id) in [
            (
                KeyAction::GridCombineSelection,
                "grid_combine_selection",
                MenuCommandId::ToolsCombineImages,
            ),
            (
                KeyAction::GridFlipbook,
                "grid_flipbook",
                MenuCommandId::ToolsFlipbook,
            ),
            (
                KeyAction::GridCombineReopen,
                "grid_combine_reopen",
                MenuCommandId::ToolsCombineReopen,
            ),
        ] {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(action.ini_name(), ini_name);
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.context(), KeyContext::Grid);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().iter().next().is_none());
            let mut settings = KeymapSettings::default();
            settings.set_override_chords(action, vec![Chord::ctrl_shift(KeyName::J)]);
            let keymap = Keymap::from_settings(&settings);
            assert_eq!(
                keymap.effective_chords(action),
                vec![Chord::ctrl_shift(KeyName::J)]
            );
            let command = menu_command_spec(command_id).unwrap();
            assert_eq!(command.action, Some(action));
            assert_eq!(command.parent, TopMenuId::Tools);
        }
    }

    #[test]
    fn edited_image_copy_is_an_unbound_rebindable_fullscreen_press_action() {
        let action = KeyAction::FsCopyEditedImage;
        assert!(KeyAction::all().contains(&action));
        assert_eq!(action.context(), KeyContext::FsImage);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(KeyAction::parse_ini_name("FsCopyEditedImage"), Some(action));
        assert!(action.default_chords().iter().next().is_none());
        let rebound = Chord::ctrl_shift(KeyName::C);
        let mut settings = KeymapSettings::default();
        settings.set_override_chords(action, vec![rebound]);
        assert_eq!(
            Keymap::from_settings(&settings).effective_chords(action),
            vec![rebound]
        );
    }

    #[test]
    fn ref_board_place_actions_are_unbound_surface_specific_press_actions() {
        for (action, name, context) in [
            (
                KeyAction::GridRefBoardPlaceImage,
                "GridRefBoardPlaceImage",
                KeyContext::Grid,
            ),
            (
                KeyAction::FsRefBoardPlaceImage,
                "FsRefBoardPlaceImage",
                KeyContext::FsImage,
            ),
        ] {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(action.ini_name(), name);
            assert_eq!(KeyAction::parse_ini_name(name), Some(action));
            assert_eq!(action.context(), context);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().iter().next().is_none());
            assert!(action.is_user_facing());
            assert!(include_str!("../docs/keymap.ini.default").contains(&format!("{name} = none")));
            let mut settings = KeymapSettings::default();
            settings.set_override_chords(action, vec![Chord::ctrl_shift(KeyName::J)]);
            assert_eq!(
                Keymap::from_settings(&settings).effective_chords(action),
                vec![Chord::ctrl_shift(KeyName::J)]
            );
        }
    }

    #[test]
    fn exif_copy_is_an_unbound_rebindable_fullscreen_press_action() {
        let action = KeyAction::FsCopyExif;
        assert!(KeyAction::all().contains(&action));
        assert_eq!(action.context(), KeyContext::FsImage);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(action.ini_name(), "FsCopyExif");
        assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
        assert!(action.default_chords().iter().next().is_none());
        let rebound = Chord::ctrl(KeyName::C);
        let mut settings = KeymapSettings::default();
        settings.set_override_chords(action, vec![rebound]);
        assert_eq!(
            Keymap::from_settings(&settings).effective_chords(action),
            vec![rebound]
        );
        settings.disable_action(action);
        assert!(
            Keymap::from_settings(&settings)
                .effective_chords(action)
                .is_empty()
        );
    }

    #[test]
    fn copy_actions_keep_contexts_defaults_and_independent_overrides() {
        use crate::context_menu_model::ContextMenuItemId;

        let pairs = [
            (KeyAction::GridCopyFiles, KeyAction::FsCopyFiles, None),
            (
                KeyAction::GridCopyPath,
                KeyAction::FsCopyPath,
                Some(ContextMenuItemId::CopyPath),
            ),
            (
                KeyAction::GridCopyFileName,
                KeyAction::FsCopyFileName,
                Some(ContextMenuItemId::CopyFileName),
            ),
            (
                KeyAction::GridCopyImage,
                KeyAction::FsCopyImage,
                Some(ContextMenuItemId::CopyImageToClipboard),
            ),
            (
                KeyAction::GridCopyEditedImage,
                KeyAction::FsCopyEditedImage,
                Some(ContextMenuItemId::CopyEditedImageToClipboard),
            ),
        ];
        let rebound = Chord::ctrl_shift(KeyName::C);
        for (grid, fullscreen, menu_item) in pairs {
            for (action, context) in [(grid, KeyContext::Grid), (fullscreen, KeyContext::FsImage)] {
                assert!(KeyAction::all().contains(&action));
                assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
                assert_eq!(action.context(), context);
                assert_eq!(action.trigger(), KeyTrigger::Press);
                assert!(action.is_user_facing());
                if let Some(item) = menu_item {
                    let expected = match action {
                        KeyAction::GridCopyPath => {
                            "パスをコピー。チェックがないスタックでは代表画像のパスをコピー"
                        }
                        KeyAction::GridCopyFileName => {
                            "ファイル名をコピー。チェックがないPDFのページではページ名をコピー"
                        }
                        KeyAction::FsCopyFileName => {
                            "ファイル名をコピー。PDFのページではページ名をコピー"
                        }
                        _ => item.label(),
                    };
                    assert_eq!(action.description(), expected);
                    assert_eq!(compact_key_action_label(action), item.label());
                }
                let expected = if action == KeyAction::GridCopyFiles {
                    vec![Chord::ctrl(KeyName::C)]
                } else {
                    vec![]
                };
                assert_eq!(action.default_chords().iter().collect::<Vec<_>>(), expected);
                let mut settings = KeymapSettings::default();
                settings.set_override_chords(action, vec![rebound]);
                let settings: KeymapSettings =
                    serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
                let keymap = Keymap::from_settings(&settings);
                assert_eq!(keymap.effective_chords(action), vec![rebound]);
                let sibling = if action == grid { fullscreen } else { grid };
                assert_eq!(
                    keymap.effective_chords(sibling),
                    sibling.default_chords().iter().collect::<Vec<_>>()
                );
            }
        }
    }

    #[test]
    fn unassigned_grid_actions_roundtrip_ini_and_settings() {
        let actions = [
            KeyAction::GridSearchNameEverything,
            KeyAction::GridSearchNameMetadata,
            KeyAction::GridSearchNameLocal,
            KeyAction::GridUseNamePart,
            KeyAction::GridEnterFolderManualOrder,
        ];
        let keymap = Keymap::from_ini_str(
            "[Grid]\nGridSearchNameEverything = F16\nGridSearchNameMetadata = F17\nGridSearchNameLocal = F18\nGridUseNamePart = F20\nGridEnterFolderManualOrder = F19\n",
        );
        assert!(keymap.warnings().is_empty(), "{:?}", keymap.warnings());
        let settings = KeymapSettings::from_keymap(&keymap);
        let settings: KeymapSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        let restored = Keymap::from_settings(&settings);
        for (action, key) in actions.into_iter().zip([
            KeyName::F16,
            KeyName::F17,
            KeyName::F18,
            KeyName::F20,
            KeyName::F19,
        ]) {
            assert_eq!(
                KeyAction::all()
                    .iter()
                    .filter(|&&candidate| candidate == action)
                    .count(),
                1
            );
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.context(), KeyContext::Grid);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.is_user_facing());
            assert!(action.default_chords().is_empty());
            assert!(Keymap::empty().effective_chords(action).is_empty());
            assert_eq!(keymap.effective_chords(action), vec![Chord::key(key)]);
            assert_eq!(restored.effective_chords(action), vec![Chord::key(key)]);
            assert_eq!(
                restored.resolve_first_action_for_chord(
                    Chord::key(key),
                    GRID_ACTIVE_SCOPES,
                    &actions
                ),
                Some(action),
            );
            for scopes in [FS_IMAGE_ACTIVE_SCOPES, FS_VIDEO_ACTIVE_SCOPES] {
                assert_eq!(
                    restored.resolve_first_action_for_chord(Chord::key(key), scopes, &actions),
                    None
                );
            }
            assert!(Keymap::default_reference_ini().contains(&format!(
                "# {} = none ; {}\n",
                action.ini_name(),
                action.description(),
            )));
        }
        let disabled = Keymap::from_ini_str(
            "[Grid]\nGridSearchNameEverything = none\nGridSearchNameMetadata = none\nGridSearchNameLocal = none\nGridUseNamePart = none\nGridEnterFolderManualOrder = none\n",
        );
        assert!(disabled.warnings().is_empty());
        for action in actions {
            assert!(disabled.effective_chords(action).is_empty());
        }
    }

    #[test]
    fn video_seek_strip_actions_have_the_expected_keymap_contract() {
        assert_eq!(
            VIDEO_SEEK_STRIP_ACTIONS,
            [
                KeyAction::VideoSeekStripCycle,
                KeyAction::VideoSeekStripToggle,
                KeyAction::VideoSeekStripNone,
                KeyAction::VideoSeekStripThumbnails,
                KeyAction::VideoSeekStripWaveform,
            ]
        );
        for action in VIDEO_SEEK_STRIP_ACTIONS {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(action.context(), KeyContext::FsVideo);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
        }
        assert_eq!(
            KeyAction::VideoSeekStripCycle
                .default_chords()
                .iter()
                .collect::<Vec<_>>(),
            vec![Chord::shift(KeyName::S)]
        );
        for action in VIDEO_SEEK_STRIP_ACTIONS.into_iter().skip(1) {
            assert!(
                action.default_chords().is_empty(),
                "{} must not claim a scarce FsVideo default chord",
                action.ini_name()
            );
        }
    }

    #[test]
    fn configurable_video_seek_steps_keep_existing_defaults_and_leave_medium_unbound() {
        for action in [
            KeyAction::VideoSeekBackMedium,
            KeyAction::VideoSeekForwardMedium,
        ] {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(action.context(), KeyContext::FsVideo);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().is_empty());
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
        }
        assert_eq!(
            KeyAction::VideoSeekBackSmall
                .default_chords()
                .iter()
                .collect::<Vec<_>>(),
            vec![Chord::shift(KeyName::Left)]
        );
        assert_eq!(
            KeyAction::VideoSeekForwardLarge
                .default_chords()
                .iter()
                .collect::<Vec<_>>(),
            vec![Chord::ctrl(KeyName::Right)]
        );
    }

    #[test]
    fn plane_fisheye_actions_have_no_defaults_roundtrip_and_conflict_with_each_other() {
        for action in [KeyAction::FsFisheyeIn, KeyAction::FsFisheyeOut] {
            assert!(ALL_ACTIONS.contains(&action));
            assert_eq!(action.context(), KeyContext::FsImage);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().iter().next().is_none());
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        }
        let bound = Keymap::from_ini_str("[FsImage]\nFsFisheyeIn = F13\nFsFisheyeOut = F13\n");
        assert!(
            bound
                .binding_conflicts()
                .iter()
                .any(|conflict| conflict.action == KeyAction::FsFisheyeIn
                    && conflict.other_action == Some(KeyAction::FsFisheyeOut)
                    || conflict.action == KeyAction::FsFisheyeOut
                        && conflict.other_action == Some(KeyAction::FsFisheyeIn))
        );
        let wire = serde_json::to_string(&KeymapSettings::from_keymap(&bound)).unwrap();
        let restored = Keymap::from_settings(&serde_json::from_str(&wire).unwrap());
        for action in [KeyAction::FsFisheyeIn, KeyAction::FsFisheyeOut] {
            assert_eq!(
                bound.effective_chords(action),
                restored.effective_chords(action)
            );
        }
        let reference = include_str!("../docs/keymap.ini.default");
        assert!(reference.contains("# FsFisheyeIn = none"));
        assert!(reference.contains("# FsFisheyeOut = none"));
    }

    #[test]
    fn reset_view_1391_is_an_unassigned_image_and_video_press() {
        use crate::keymap::OperationScreenId as Screen;
        let action = KeyAction::FsResetView;
        assert!(ALL_ACTIONS.contains(&action));
        assert!(action.is_user_facing());
        assert_eq!(action.context(), KeyContext::FsCommon);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(action.binding_policy(), BindingPolicy::FullChord);
        assert_eq!(action.ini_name(), "FsResetView");
        assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        assert!(action.default_chords().iter().next().is_none());
        assert!(command_catalog().any(|spec| spec.action == action));
        assert_eq!(
            crate::assigned_route::action_screens(action),
            &[Screen::Image, Screen::Video]
        );
        assert_eq!(
            action.menu_search_alias(),
            "表示 位置 拡大 縮小 回転 視点 リセット 中央 ダブルクリック 360"
        );
        assert_ne!(
            action.menu_search_alias(),
            KeyAction::UndoLastAction.menu_search_alias()
        );
        let bound = Keymap::from_ini_str("[FsCommon]\nFsResetView = F13\n");
        assert!(bound.warnings().is_empty());
        let chord = Chord::key(KeyName::F13);
        for scopes in [FS_IMAGE_ACTIVE_SCOPES, FS_VIDEO_ACTIVE_SCOPES] {
            assert_eq!(
                bound.resolve_first_action_for_chord(chord, scopes, &[action]),
                Some(action)
            );
        }
        let wire = serde_json::to_string(&KeymapSettings::from_keymap(&bound)).unwrap();
        let restored = Keymap::from_settings(&serde_json::from_str(&wire).unwrap());
        assert_eq!(restored.effective_chords(action), vec![chord]);
        let reference = "# FsResetView = none ; 移動・ズーム・自由回転を元に戻す";
        assert!(
            Keymap::default_reference_ini()
                .lines()
                .any(|line| line == reference)
        );
        assert!(
            include_str!("../docs/keymap.ini.default")
                .lines()
                .any(|line| line == reference)
        );
    }

    #[test]
    fn plane_tilt_reset_is_an_unassigned_image_press_with_scoped_rebinding() {
        let action = KeyAction::FsPlaneTiltReset;
        assert!(ALL_ACTIONS.contains(&action));
        assert!(action.is_user_facing());
        assert_eq!(action.context(), KeyContext::FsImage);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(action.binding_policy(), BindingPolicy::FullChord);
        assert_eq!(KeyAction::from_ini_name("FsPlaneTiltReset"), Some(action));
        assert!(action.default_chords().iter().next().is_none());
        assert!(command_catalog().any(|spec| spec.action == action));

        let chord = Chord::key(KeyName::F13);
        let bound = Keymap::from_ini_str("[FsImage]\nFsPlaneTiltReset = F13\n");
        assert!(bound.warnings().is_empty());
        assert_eq!(bound.effective_chords(action), vec![chord]);
        assert_eq!(
            bound.resolve_first_action_for_chord(chord, FS_IMAGE_ACTIVE_SCOPES, &[action]),
            Some(action)
        );
        assert_eq!(
            bound.resolve_first_action_for_chord(chord, FS_VIDEO_ACTIVE_SCOPES, &[action]),
            None
        );
        let wire = serde_json::to_string(&KeymapSettings::from_keymap(&bound)).unwrap();
        let restored = Keymap::from_settings(&serde_json::from_str(&wire).unwrap());
        assert_eq!(restored.effective_chords(action), vec![chord]);
        let disabled = Keymap::from_ini_str("[FsImage]\nFsPlaneTiltReset = none\n");
        assert!(disabled.warnings().is_empty());
        assert!(disabled.effective_chords(action).is_empty());

        let conflict =
            Keymap::from_ini_str("[FsImage]\nFsPlaneTiltReset = F13\nFsFisheyeIn = F13\n");
        assert!(conflict.binding_conflicts().iter().any(|entry| {
            (entry.action == action && entry.other_action == Some(KeyAction::FsFisheyeIn))
                || (entry.action == KeyAction::FsFisheyeIn && entry.other_action == Some(action))
        }));
        let reference_line = "# FsPlaneTiltReset = none ; 写真の板の傾きを戻す";
        assert!(
            Keymap::default_reference_ini()
                .lines()
                .any(|line| line == reference_line)
        );
        assert!(
            include_str!("../docs/keymap.ini.default")
                .lines()
                .any(|line| line == reference_line)
        );
    }

    #[test]
    fn plane_tilt_reset_is_exposed_and_rebindable_through_operations_api() {
        use crate::operation_customize_agent::{get_operations, prepare_edits};
        use crate::operation_customize_share::OperationCustomizeBundle;
        use mimageviewer_agent_ipc::{OperationEdits, OperationRow, OperationsQuery, PageRow};

        let request: OperationsQuery = serde_json::from_value(serde_json::json!({
            "view": "keys", "actions": ["FsPlaneTiltReset"], "context": "FsImage",
        }))
        .unwrap();
        let read_row = |bundle: &OperationCustomizeBundle| {
            get_operations(bundle, &request)
                .unwrap()
                .items
                .into_iter()
                .find_map(|item| match item {
                    PageRow::Value(OperationRow::Key(row)) if row.action == "FsPlaneTiltReset" => {
                        Some(row)
                    }
                    _ => None,
                })
                .expect("registered reset must be available to the operations API")
        };
        let defaults = OperationCustomizeBundle::defaults();
        let row = read_row(&defaults);
        assert_eq!(row.context, "FsImage");
        assert_eq!(row.trigger, "press");
        assert!(row.keys.is_empty());
        assert!(row.default.is_empty());
        let edits: OperationEdits = serde_json::from_value(serde_json::json!({
            "keys": { "FsPlaneTiltReset": ["F14"] },
        }))
        .unwrap();
        let (changed, result) = prepare_edits(&defaults, &edits).unwrap();
        assert!(
            result
                .changed
                .iter()
                .any(|row| row.name == "FsPlaneTiltReset")
        );
        assert_eq!(read_row(&changed).keys, vec!["F14".to_owned()]);
        let clear: OperationEdits = serde_json::from_value(serde_json::json!({
            "keys": { "FsPlaneTiltReset": [] },
        }))
        .unwrap();
        let (cleared, _) = prepare_edits(&changed, &clear).unwrap();
        assert!(read_row(&cleared).keys.is_empty());
    }

    #[test]
    fn depth_parallax_has_image_only_d_contract_and_supports_rebinding() {
        let action = KeyAction::FsDepthParallax;
        let chord = Chord::key(KeyName::D);
        assert!(ALL_ACTIONS.contains(&action));
        assert_eq!(action.context(), KeyContext::FsImage);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        assert_eq!(
            action.default_chords().iter().collect::<Vec<_>>(),
            vec![chord]
        );
        // D was free in every scope active during ordinary image viewing.
        for &other in ALL_ACTIONS {
            if other != action && FS_IMAGE_ACTIVE_SCOPES.contains(&other.context()) {
                assert!(
                    !other.default_chords().iter().any(|bound| bound == chord),
                    "{other:?}"
                );
            }
        }
        let keymap = Keymap::empty();
        assert_eq!(
            keymap.resolve_first_action_for_chord(chord, FS_IMAGE_ACTIVE_SCOPES, ALL_ACTIONS),
            Some(action)
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(chord, FS_VIDEO_ACTIVE_SCOPES, ALL_ACTIONS),
            None
        );
        let rebound = Keymap::from_ini_str("[FsImage]\nFsDepthParallax = F13\n");
        assert!(rebound.warnings().is_empty());
        assert_eq!(
            rebound.effective_chords(action),
            vec![Chord::key(KeyName::F13)]
        );
        let disabled = Keymap::from_ini_str("[FsImage]\nFsDepthParallax = none\n");
        assert!(disabled.effective_chords(action).is_empty());
        assert!(Keymap::default_reference_ini().contains("# FsDepthParallax = D"));
    }

    #[test]
    fn still_seek_strip_toggle_has_fs_image_shift_s_contract_without_video_conflict() {
        let action = KeyAction::FsSeekStripToggle;
        assert!(KeyAction::all().contains(&action));
        assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
        assert_eq!(action.context(), KeyContext::FsImage);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(
            action.default_chords().iter().collect::<Vec<_>>(),
            vec![Chord::shift(KeyName::S)]
        );
        assert_eq!(
            action.default_chords().iter().collect::<Vec<_>>(),
            KeyAction::VideoSeekStripCycle
                .default_chords()
                .iter()
                .collect::<Vec<_>>()
        );
        assert!(!command_scopes_overlap(
            action.context(),
            KeyAction::VideoSeekStripCycle.context()
        ));

        let rebound = Keymap::from_ini_str("[FsImage]\nFsSeekStripToggle = F13\n");
        assert_eq!(
            rebound.effective_chords(action),
            vec![Chord::key(KeyName::F13)]
        );
        let disabled = Keymap::from_ini_str("[FsImage]\nFsSeekStripToggle = none\n");
        assert!(disabled.effective_chords(action).is_empty());

        let same_chord_in_disjoint_contexts = Keymap::from_ini_str(
            "[FsImage]\nFsSeekStripToggle = Shift+S\n\
             [FsVideo]\nVideoSeekStripCycle = Shift+S\n",
        );
        assert!(
            !same_chord_in_disjoint_contexts
                .binding_conflicts()
                .iter()
                .any(|conflict| {
                    (conflict.action == action
                        && conflict.other_action == Some(KeyAction::VideoSeekStripCycle))
                        || (conflict.action == KeyAction::VideoSeekStripCycle
                            && conflict.other_action == Some(action))
                })
        );
    }

    #[test]
    fn everything_search_has_grid_only_ctrl_r_contract() {
        let action = KeyAction::GlobalEverythingSearch;
        let chord = Chord::ctrl(KeyName::R);
        let keymap = Keymap::empty();
        assert!(KeyAction::all().contains(&action));
        assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
        assert_eq!(action.context(), KeyContext::Grid);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(keymap.effective_chords(action), vec![chord]);
        assert_eq!(
            keymap.resolve_first_action_for_chord(chord, GRID_ACTIVE_SCOPES, &[action]),
            Some(action)
        );
        for scopes in [
            FS_IMAGE_ACTIVE_SCOPES,
            FS_VIDEO_ACTIVE_SCOPES,
            &[KeyContext::Text],
        ] {
            assert_eq!(
                keymap.resolve_first_action_for_chord(chord, scopes, &[action]),
                None
            );
        }
        assert!(!keymap.binding_conflicts().iter().any(|conflict| {
            conflict.action == action || conflict.other_action == Some(action)
        }));
        assert!(Keymap::default_reference_ini().contains(
            "[Grid] ; 一覧\n# GlobalEverythingSearch = Ctrl+R ; Everything でファイル名を検索する"
        ));
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::GlobalEverythingSearch),
            "Everything ファイル名検索… (Ctrl+R)"
        );

        let rebound = Keymap::from_ini_str("[Grid]\nGlobalEverythingSearch = F24\n");
        assert_eq!(
            rebound.effective_chords(action),
            vec![Chord::key(KeyName::F24)]
        );
        assert_eq!(
            rebound.menu_command_label(MenuCommandId::GlobalEverythingSearch),
            "Everything ファイル名検索… (F24)"
        );
        let disabled = Keymap::from_ini_str("[Grid]\nGlobalEverythingSearch = none\n");
        assert!(disabled.effective_chords(action).is_empty());
        let conflicting = Keymap::from_ini_str("[Grid]\nGlobalEverythingSearch = Ctrl+G\n");
        assert!(conflicting.binding_conflicts().iter().any(|conflict| {
            (conflict.action == action
                && conflict.other_action == Some(KeyAction::GlobalMetadataSearch))
                || (conflict.action == KeyAction::GlobalMetadataSearch
                    && conflict.other_action == Some(action))
        }));
    }

    #[cfg(windows)]
    #[test]
    fn native_video_does_not_forward_everything_search() {
        let _guard = crate::key_input::lock_test_input();
        let mut event = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key: 0x52,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: true,
            alt: false,
            repeat: false,
        };
        Keymap::empty().install_global_native_video_shortcuts();
        assert!(!native_video_fullscreen_shortcut_key(&event));
        let rebound = Keymap::from_ini_str("[Grid]\nGlobalEverythingSearch = F24\n");
        rebound.install_global_native_video_shortcuts();
        event.virtual_key = 0x87;
        event.ctrl = false;
        assert!(!native_video_fullscreen_shortcut_key(&event));
        Keymap::empty().install_global_native_video_shortcuts();
    }

    #[test]
    fn adjustment_slot_actions_are_registered_and_have_unique_context_defaults() {
        let image_actions = [
            KeyAction::FsAdjustSlotDefault1,
            KeyAction::FsAdjustSlotDefault2,
            KeyAction::FsAdjustSlotDefault3,
            KeyAction::FsAdjustSlotDefault4,
            KeyAction::FsAdjustSlotDefault5,
            KeyAction::FsAdjustSlotDefault6,
            KeyAction::FsAdjustSlotDefault7,
            KeyAction::FsAdjustSlotDefault8,
            KeyAction::FsAdjustSlotDefault9,
            KeyAction::FsAdjustSlotDefault10,
            KeyAction::FsAdjustCopyGlobalDefaultToFavorite,
        ];

        for action in image_actions.into_iter().chain(VIDEO_ADJUST_SLOT_ACTIONS) {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.trigger(), KeyTrigger::Press);
            for chord in action.default_chords().iter() {
                for other in KeyAction::all()
                    .iter()
                    .copied()
                    .filter(|other| *other != action && other.context() == action.context())
                {
                    assert!(
                        !other
                            .default_chords()
                            .iter()
                            .any(|candidate| candidate == chord),
                        "{} default {} conflicts with {} in {:?}",
                        action.ini_name(),
                        chord.display_name(),
                        other.ini_name(),
                        action.context()
                    );
                }
            }
        }

        let registered_video_slot_count = KeyAction::all()
            .iter()
            .filter(|action| {
                action
                    .ini_name()
                    .strip_prefix("VideoAdjustSlot")
                    .is_some_and(|suffix| suffix.parse::<usize>().is_ok())
            })
            .count();
        assert_eq!(
            VIDEO_ADJUST_SLOT_ACTIONS.len(),
            registered_video_slot_count,
            "the indexed slot-action list must cover every VideoAdjustSlot action"
        );

        assert_eq!(
            KeyAction::FsAdjustSlotDefault1
                .default_chords()
                .iter()
                .next(),
            Some(Chord::ctrl_alt(KeyName::Num1))
        );
        assert_eq!(
            KeyAction::VideoAdjustSlot10.default_chords().iter().next(),
            Some(Chord::ctrl(KeyName::Num0))
        );
        assert_eq!(
            KeyAction::FsAdjustCopyGlobalDefaultToFavorite
                .default_chords()
                .iter()
                .collect::<Vec<_>>(),
            vec![
                Chord::ctrl_alt(KeyName::Minus),
                Chord::ctrl_alt(KeyName::NumpadSubtract),
            ]
        );
    }

    #[test]
    fn last_action_undo_is_registered_and_customizable() {
        let action = KeyAction::UndoLastAction;
        assert!(KeyAction::all().contains(&action));
        assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
        assert_eq!(action.context(), KeyContext::Global);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(
            action.default_chords().iter().collect::<Vec<_>>(),
            vec![Chord::ctrl(KeyName::Z)],
        );
        let rebound = Keymap::from_ini_str("[Global]\nUndoLastAction = F16\n");
        assert_eq!(
            rebound.effective_chords(action),
            vec![Chord::key(KeyName::F16)]
        );
        let disabled = Keymap::from_ini_str("[Global]\nUndoLastAction = none\n");
        assert!(disabled.effective_chords(action).is_empty());
    }

    #[test]
    fn command_catalog_has_one_spec_per_key_action() {
        let specs: Vec<CommandSpec> = command_catalog().collect();
        assert_eq!(specs.len(), KeyAction::all().len());

        let mut actions = std::collections::BTreeSet::new();
        for spec in specs {
            assert!(
                actions.insert(spec.action.ini_name()),
                "duplicate command spec for {}",
                spec.action.ini_name()
            );
            assert_eq!(spec.scope, spec.action.context());
            assert_eq!(spec.trigger, spec.action.trigger());
            assert_eq!(spec.binding_policy, spec.action.binding_policy());
        }
    }

    #[test]
    fn top_menu_inventory_matches_top_menu_enum() {
        let all_names: std::collections::BTreeSet<String> =
            TopMenuId::ALL.iter().map(|id| format!("{id:?}")).collect();
        assert_eq!(enum_variant_names_from_source("TopMenuId"), all_names);
    }

    #[test]
    fn menu_command_inventory_matches_menu_command_enum() {
        let all_names: std::collections::BTreeSet<String> = MenuCommandId::ALL
            .iter()
            .map(|id| id.stable_name().to_string())
            .collect();
        assert_eq!(enum_variant_names_from_source("MenuCommandId"), all_names);
    }

    #[test]
    fn menu_command_catalog_has_unique_ids_and_valid_actions() {
        assert_eq!(menu_command_catalog().len(), MenuCommandId::ALL.len());
        let mut ids = std::collections::BTreeSet::new();
        for id in MenuCommandId::ALL {
            assert!(
                menu_command_spec(*id).is_some(),
                "missing menu command spec for {}",
                id.stable_name()
            );
        }
        for spec in menu_command_catalog() {
            assert!(
                ids.insert(spec.id),
                "duplicate menu command id: {}",
                spec.id.stable_name()
            );
            assert_eq!(menu_command_spec(spec.id), Some(*spec));
            assert!(!spec.label.is_empty());
            assert!(!spec.parent.label().is_empty());
            if let Some(action) = spec.action {
                assert!(
                    KeyAction::all().contains(&action),
                    "menu command action is not registered: {}",
                    action.ini_name()
                );
                assert_eq!(spec.description(), action.description());
            }
        }
    }

    #[test]
    fn menu_commands_for_parent_follow_top_menu_order() {
        let mut flattened_ids = Vec::new();
        for parent in TopMenuId::ALL {
            let specs: Vec<_> = menu_commands_for_parent(*parent).collect();
            assert!(
                !specs.is_empty(),
                "top menu has no catalog entries: {}",
                parent.label()
            );
            for spec in specs {
                assert_eq!(spec.parent, *parent);
                flattened_ids.push(spec.id);
            }
        }

        let catalog_ids: Vec<_> = menu_command_catalog()
            .iter()
            .map(|spec| spec.id)
            .filter(|id| menu_command_is_available_in_build(*id))
            .collect();
        assert_eq!(flattened_ids, catalog_ids);
    }

    #[test]
    fn menu_ids_parse_stable_names() {
        for &id in TopMenuId::ALL {
            assert_eq!(TopMenuId::parse_stable_name(id.stable_name()), Some(id));
        }
        assert_eq!(TopMenuId::parse_stable_name("FutureMenu"), None);

        for &id in MenuCommandId::ALL {
            assert_eq!(MenuCommandId::parse_stable_name(id.stable_name()), Some(id));
        }
        assert_eq!(MenuCommandId::parse_stable_name("FutureCommand"), None);
    }

    #[test]
    fn legacy_collection_relink_id_remains_readable_but_is_not_rendered() {
        assert_eq!(
            MenuCommandId::parse_stable_name("CollectionsRelinkCurrent"),
            Some(MenuCommandId::CollectionsRelinkCurrent)
        );
        let visible = menu_commands_for_parent(TopMenuId::Collections)
            .map(|spec| spec.id)
            .collect::<Vec<_>>();
        assert!(!visible.contains(&MenuCommandId::CollectionsRelinkCurrent));
        assert!(visible.contains(&MenuCommandId::CollectionsReorderCurrent));
        assert_eq!(
            menu_command_spec(MenuCommandId::CollectionsReorderCurrent)
                .unwrap()
                .label,
            "現在のコレクションを並べ替え…"
        );

        let saved = MenuLayoutSettings {
            top_menu_order: vec!["Collections".into()],
            command_order: vec![MenuCommandOrderSettings {
                parent: "Collections".into(),
                commands: vec![
                    "CollectionsRelinkCurrent".into(),
                    "CollectionsReorderCurrent".into(),
                ],
            }],
            hidden_commands: Vec::new(),
        };
        let resolved = resolve_menu_layout(&saved);
        let commands = resolved
            .menus
            .iter()
            .find(|menu| menu.id == TopMenuId::Collections)
            .unwrap()
            .commands
            .clone();
        assert!(!commands.contains(&MenuCommandId::CollectionsRelinkCurrent));
        assert!(commands.contains(&MenuCommandId::CollectionsReorderCurrent));
    }

    #[test]
    fn collection_missing_removal_is_menu_only_and_appends_to_saved_layouts() {
        let id = MenuCommandId::CollectionsRemoveMissingCurrent;
        assert_eq!(
            MenuCommandId::parse_stable_name("CollectionsRemoveMissingCurrent"),
            Some(id)
        );
        let spec = menu_command_spec(id).unwrap();
        assert_eq!(spec.parent, TopMenuId::Collections);
        assert_eq!(spec.label, "見つからない項目をすべて外す…");
        assert_eq!(spec.action, None);
        let commands: Vec<_> = menu_commands_for_parent(TopMenuId::Collections)
            .map(|spec| spec.id)
            .collect();
        let reorder = commands
            .iter()
            .position(|command| *command == MenuCommandId::CollectionsReorderCurrent)
            .unwrap();
        assert_eq!(commands[reorder + 1], id);
        let old_commands: Vec<_> = commands
            .iter()
            .copied()
            .filter(|command| *command != id)
            .collect();
        let saved = MenuLayoutSettings {
            command_order: vec![MenuCommandOrderSettings {
                parent: "Collections".into(),
                commands: old_commands
                    .iter()
                    .map(|command| command.stable_name().to_owned())
                    .collect(),
            }],
            ..Default::default()
        };
        let resolved = resolve_menu_layout(&saved);
        let actual = &resolved
            .menus
            .iter()
            .find(|menu| menu.id == TopMenuId::Collections)
            .unwrap()
            .commands;
        assert_eq!(&actual[..actual.len() - 1], old_commands.as_slice());
        assert_eq!(actual.last(), Some(&id));
    }

    #[test]
    fn default_menu_layout_settings_resolves_to_catalog_order() {
        let resolved = resolve_menu_layout(&MenuLayoutSettings::default());
        let default_settings = default_menu_layout_settings();
        let resolved_from_explicit = resolve_menu_layout(&default_settings);
        assert_eq!(resolved, resolved_from_explicit);

        let resolved_parents: Vec<_> = resolved.menus.iter().map(|menu| menu.id).collect();
        assert_eq!(resolved_parents, TopMenuId::ALL.to_vec());

        for menu in &resolved.menus {
            let expected: Vec<_> = menu_commands_for_parent(menu.id)
                .map(|spec| spec.id)
                .collect();
            assert_eq!(menu.commands, expected);
        }
    }

    #[test]
    fn tools_menu_catalog_has_requested_default_order_and_menu_only_ai_commands() {
        let tags = TopMenuId::ALL
            .iter()
            .position(|id| *id == TopMenuId::Tags)
            .unwrap();
        assert_eq!(TopMenuId::ALL[tags + 1], TopMenuId::Tools);
        assert_eq!(TopMenuId::ALL[tags + 2], TopMenuId::Settings);
        assert_eq!(TopMenuId::parse_stable_name("Convert"), None);
        assert_eq!(TopMenuId::parse_stable_name("Video"), None);
        let commands = menu_commands_for_parent(TopMenuId::Tools)
            .map(|spec| spec.id)
            .collect::<Vec<_>>();
        assert_eq!(
            commands,
            vec![
                MenuCommandId::ConvertToZip,
                MenuCommandId::ToolsCombineImages,
                MenuCommandId::ToolsFlipbook,
                MenuCommandId::ToolsCombineReopen,
                MenuCommandId::ToolsRefBoard,
                MenuCommandId::ToolsCreateAiCaptions,
                MenuCommandId::ToolsShowCaptionProgress,
                MenuCommandId::ToolsCreateAutoTags,
                MenuCommandId::ToolsShowAutoTagProgress,
                MenuCommandId::ToolsCreateTranscripts,
                MenuCommandId::ToolsShowTranscriptProgress,
                MenuCommandId::VideoRegisterUpscale,
                MenuCommandId::VideoDeleteUpscale,
                MenuCommandId::VideoShowUpscaleTasks,
            ]
        );
        for id in [
            MenuCommandId::ToolsCreateAiCaptions,
            MenuCommandId::ToolsShowCaptionProgress,
            MenuCommandId::ToolsCreateAutoTags,
            MenuCommandId::ToolsShowAutoTagProgress,
            MenuCommandId::ToolsCreateTranscripts,
            MenuCommandId::ToolsShowTranscriptProgress,
        ] {
            assert_eq!(menu_command_spec(id).unwrap().action, None);
            assert_eq!(MenuCommandId::parse_stable_name(id.stable_name()), Some(id));
        }
    }

    #[test]
    fn tools_menu_migrates_v411_hidden_reordered_menus_without_changing_other_preferences() {
        let migrated: MenuLayoutSettings = serde_json::from_str(V411_MENU_LAYOUT_FIXTURE).unwrap();
        assert_eq!(
            migrated.top_menu_order,
            [
                "Help",
                "Tags",
                "Tools",
                "Settings",
                "File",
                "Favorites",
                "SmartFolders",
                "Books",
                "Collections"
            ]
        );
        assert_eq!(
            migrated
                .command_order
                .iter()
                .map(|order| order.parent.as_str())
                .collect::<Vec<_>>(),
            ["Help", "File", "Settings"]
        );
        assert_eq!(
            migrated.hidden_commands,
            [
                "SettingsAlwaysOnTop",
                "SettingsThumbnailCache",
                "SettingsArchiveCache",
                "SettingsEpubCache",
                "SettingsThumbnailQuality",
                "SettingsStats",
                "SettingsResetRotation",
                "SettingsRestoreSettings",
                "SettingsOperationCustomize",
                "SettingsPreferences",
                "SettingsRemoteConnection",
                "HelpOpenLogs",
                "FileReload"
            ]
        );
        let resolved = resolve_menu_layout(&migrated);
        let tools = resolved
            .menus
            .iter()
            .find(|menu| menu.id == TopMenuId::Tools)
            .unwrap();
        assert_eq!(
            tools.commands,
            menu_commands_for_parent(TopMenuId::Tools)
                .map(|spec| spec.id)
                .collect::<Vec<_>>()
        );
        let settings = resolved
            .menus
            .iter()
            .find(|menu| menu.id == TopMenuId::Settings)
            .unwrap();
        assert!(
            settings
                .commands
                .contains(&MenuCommandId::SettingsPreferences)
        );
        assert!(
            !settings
                .commands
                .contains(&MenuCommandId::SettingsOperationCustomize)
        );
        assert_eq!(resolved.menus[0].commands[0], MenuCommandId::HelpAbout);
        assert_eq!(
            serde_json::from_str::<MenuLayoutSettings>(&serde_json::to_string(&migrated).unwrap())
                .unwrap(),
            migrated
        );
    }

    #[test]
    fn tools_menu_migration_places_tools_last_without_saved_settings_and_defaults_empty_top() {
        let mut fixture: serde_json::Value =
            serde_json::from_str(V411_MENU_LAYOUT_FIXTURE).unwrap();
        fixture["top_menu_order"] =
            serde_json::json!(["Help", "Video", "Convert", "Books", "File"]);
        let migrated: MenuLayoutSettings = serde_json::from_value(fixture.clone()).unwrap();
        let resolved = resolve_menu_layout(&migrated);
        assert_eq!(resolved.menus.last().unwrap().id, TopMenuId::Tools);
        assert_eq!(
            &migrated.top_menu_order[..4],
            ["Help", "Books", "Collections", "File"]
        );
        fixture["top_menu_order"] = serde_json::json!([]);
        let empty_top: MenuLayoutSettings = serde_json::from_value(fixture).unwrap();
        assert!(empty_top.top_menu_order.is_empty());
        assert_eq!(
            resolve_menu_layout(&empty_top)
                .menus
                .iter()
                .map(|menu| menu.id)
                .collect::<Vec<_>>(),
            TopMenuId::ALL
        );
        assert_eq!(
            serde_json::from_str::<MenuLayoutSettings>("{}").unwrap(),
            MenuLayoutSettings::default()
        );
    }

    #[test]
    fn tools_menu_new_format_roundtrip_preserves_hidden_order_and_partial_top_layouts() {
        for top_menu_order in [
            vec!["Tools".to_string(), "Help".to_string()],
            vec!["Help".to_string()],
            vec![],
        ] {
            let settings = MenuLayoutSettings {
                top_menu_order,
                command_order: vec![MenuCommandOrderSettings {
                    parent: "Tools".to_string(),
                    commands: vec![
                        "VideoShowUpscaleTasks".to_string(),
                        "ConvertToZip".to_string(),
                    ],
                }],
                hidden_commands: vec![
                    "ConvertToZip".to_string(),
                    "ToolsCreateAiCaptions".to_string(),
                ],
            };
            let wire = serde_json::to_value(&settings).unwrap();
            assert_eq!(wire["format_version"], 1);
            let reloaded: MenuLayoutSettings = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(reloaded, settings);
            // Tools was already usable before the wire version was introduced.
            let mut unversioned = wire;
            unversioned
                .as_object_mut()
                .unwrap()
                .remove("format_version");
            assert_eq!(
                serde_json::from_value::<MenuLayoutSettings>(unversioned).unwrap(),
                settings
            );
        }
        // A new hidden-only layout without a Tools entry must also survive restart unchanged.
        let partial = MenuLayoutSettings {
            hidden_commands: vec!["VideoRegisterUpscale".into()],
            ..Default::default()
        };
        assert_eq!(
            serde_json::from_str::<MenuLayoutSettings>(&serde_json::to_string(&partial).unwrap())
                .unwrap(),
            partial
        );
        let hidden_tools = MenuLayoutSettings {
            hidden_commands: menu_commands_for_parent(TopMenuId::Tools)
                .map(|spec| spec.id.stable_name().to_string())
                .collect(),
            ..Default::default()
        };
        let reloaded: MenuLayoutSettings =
            serde_json::from_str(&serde_json::to_string(&hidden_tools).unwrap()).unwrap();
        assert_eq!(reloaded, hidden_tools);
        assert!(
            !resolve_menu_layout(&reloaded)
                .menus
                .iter()
                .any(|menu| menu.id == TopMenuId::Tools)
        );
    }

    #[test]
    fn legacy_saved_menu_order_inserts_collections_directly_after_books() {
        let settings = MenuLayoutSettings {
            top_menu_order: vec![
                "Help".to_owned(),
                "Books".to_owned(),
                "File".to_owned(),
                "Settings".to_owned(),
            ],
            command_order: Vec::new(),
            hidden_commands: Vec::new(),
        };
        let resolved = resolve_menu_layout(&settings);
        let parents = resolved
            .menus
            .iter()
            .map(|menu| menu.id)
            .collect::<Vec<_>>();
        let books = parents
            .iter()
            .position(|id| *id == TopMenuId::Books)
            .unwrap();
        assert_eq!(parents[books + 1], TopMenuId::Collections);
    }

    #[test]
    fn menu_layout_resolution_reorders_hides_and_appends_missing() {
        let settings = MenuLayoutSettings {
            top_menu_order: vec![
                "Help".to_string(),
                "File".to_string(),
                "FutureMenu".to_string(),
                "Help".to_string(),
            ],
            command_order: vec![
                MenuCommandOrderSettings {
                    parent: "Help".to_string(),
                    commands: vec![
                        "HelpAbout".to_string(),
                        "FileOpenFolder".to_string(),
                        "FutureCommand".to_string(),
                        "HelpOpenManual".to_string(),
                        "HelpAbout".to_string(),
                    ],
                },
                MenuCommandOrderSettings {
                    parent: "File".to_string(),
                    commands: vec![
                        "FileQuit".to_string(),
                        "FileOpenFolder".to_string(),
                        "FileQuit".to_string(),
                    ],
                },
            ],
            hidden_commands: vec![
                "HelpOpenLogs".to_string(),
                "FileReadingHistory".to_string(),
                "SettingsPreferences".to_string(),
                "FutureCommand".to_string(),
            ],
        };

        let resolved = resolve_menu_layout(&settings);
        assert_eq!(resolved.menus[0].id, TopMenuId::Help);
        assert_eq!(
            resolved.menus[0].commands,
            vec![
                MenuCommandId::HelpAbout,
                MenuCommandId::HelpOpenManual,
                MenuCommandId::HelpAskManual,
                MenuCommandId::HelpAskAi,
                MenuCommandId::HelpShowWhatsNew,
            ]
        );
        assert_eq!(resolved.menus[1].id, TopMenuId::File);
        assert_eq!(
            resolved.menus[1].commands,
            vec![
                MenuCommandId::FileQuit,
                MenuCommandId::FileOpenFolder,
                MenuCommandId::FileLocalSearch,
                MenuCommandId::GlobalEverythingSearch,
                MenuCommandId::FileReload,
                MenuCommandId::FileMetadataExport,
                MenuCommandId::FileMetadataImport,
                MenuCommandId::FileOpenCaptureFolder,
                MenuCommandId::FileOpenRecycleBin,
            ]
        );
        assert_eq!(resolved.menus[2].id, TopMenuId::Favorites);
        let settings_menu = resolved
            .menus
            .iter()
            .find(|menu| menu.id == TopMenuId::Settings)
            .expect("settings menu should remain reachable");
        assert!(
            settings_menu
                .commands
                .contains(&MenuCommandId::SettingsPreferences)
        );
        let preferences = settings_menu
            .commands
            .iter()
            .position(|id| *id == MenuCommandId::SettingsPreferences)
            .unwrap();
        let remote = settings_menu
            .commands
            .iter()
            .position(|id| *id == MenuCommandId::SettingsRemoteConnection)
            .unwrap();
        assert!(remote > preferences);
    }

    #[test]
    fn always_on_top_is_pinned_for_saved_settings_orders_and_can_be_hidden() {
        let mut settings = MenuLayoutSettings {
            command_order: vec![MenuCommandOrderSettings {
                parent: "Settings".into(),
                commands: vec![
                    "SettingsPreferences".into(),
                    "SettingsStats".into(),
                    "SettingsAlwaysOnTop".into(),
                ],
            }],
            ..MenuLayoutSettings::default()
        };
        let settings_commands = |settings: &MenuLayoutSettings| {
            resolve_menu_layout(settings)
                .menus
                .into_iter()
                .find(|menu| menu.id == TopMenuId::Settings)
                .unwrap()
                .commands
        };
        let commands = settings_commands(&settings);
        assert_eq!(commands[0], MenuCommandId::SettingsAlwaysOnTop);
        assert_eq!(
            commands
                .iter()
                .filter(|id| **id == MenuCommandId::SettingsAlwaysOnTop)
                .count(),
            1
        );
        settings.hidden_commands.push("SettingsAlwaysOnTop".into());
        let hidden = settings_commands(&settings);
        assert!(!hidden.contains(&MenuCommandId::SettingsAlwaysOnTop));
        assert!(hidden.contains(&MenuCommandId::SettingsPreferences));
        assert!(KeyAction::ToggleAlwaysOnTop.default_chords().is_empty());
        assert_eq!(KeyAction::ToggleAlwaysOnTop.context(), KeyContext::Global);
    }

    #[cfg(windows)]
    #[test]
    fn always_on_top_has_no_default_key_and_rebound_key_reaches_egui_and_native() {
        let _guard = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let ctx = egui::Context::default();
        let default = Keymap::empty();
        begin_key_pass(&ctx, egui::Key::F16, egui::Modifiers::NONE);
        assert!(!default.consume_action_no_repeat(&ctx, KeyAction::ToggleAlwaysOnTop));
        ctx.end_pass().drop_without_applying_deltas();

        let rebound = Keymap::from_ini_str("[Global]\nToggleAlwaysOnTop = F16\n");
        assert!(rebound.warnings().is_empty());
        assert_eq!(
            rebound.effective_chords(KeyAction::ToggleAlwaysOnTop),
            vec![Chord::key(KeyName::F16)]
        );
        let ctx = egui::Context::default();
        begin_key_pass(&ctx, egui::Key::F16, egui::Modifiers::NONE);
        assert!(rebound.consume_action_no_repeat(&ctx, KeyAction::ToggleAlwaysOnTop));
        assert!(!rebound.consume_action_no_repeat(&ctx, KeyAction::ToggleAlwaysOnTop));
        ctx.end_pass().drop_without_applying_deltas();

        let key = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key: 0x7f,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        assert!(rebound.matches_vk_action(KeyAction::ToggleAlwaysOnTop, &key));
        Keymap::empty().install_global_native_video_shortcuts();
        assert!(!native_video_fullscreen_shortcut_key(&key));
        rebound.install_global_native_video_shortcuts();
        assert!(native_video_fullscreen_shortcut_key(&key));
    }

    #[test]
    fn moved_remote_command_keeps_its_saved_hidden_identity() {
        let settings = MenuLayoutSettings {
            hidden_commands: vec!["SettingsRemoteConnection".to_owned()],
            ..Default::default()
        };
        let resolved = resolve_menu_layout(&settings);
        assert!(resolved.menus.iter().all(|menu| {
            !menu
                .commands
                .contains(&MenuCommandId::SettingsRemoteConnection)
        }));
    }

    #[test]
    fn agent_integration_menu_matches_remote_order_and_customization() {
        let command = MenuCommandId::SettingsAgentIntegration;
        assert_eq!(command.stable_name(), "SettingsAgentIntegration");
        assert_eq!(
            MenuCommandId::parse_stable_name(command.stable_name()),
            Some(command)
        );
        let spec = menu_command_spec(command).unwrap();
        assert_eq!(spec.parent, TopMenuId::Settings);
        assert_eq!(spec.label, "AI 連携…");
        assert_eq!(spec.action, None);
        let commands = |settings: &MenuLayoutSettings| {
            resolve_menu_layout(settings)
                .menus
                .into_iter()
                .find(|menu| menu.id == TopMenuId::Settings)
                .unwrap()
                .commands
        };
        let default = commands(&MenuLayoutSettings::default());
        let remote = default
            .iter()
            .position(|id| *id == MenuCommandId::SettingsRemoteConnection)
            .unwrap();
        assert_eq!(default[remote + 1], command);
        let mut customized = MenuLayoutSettings {
            command_order: vec![MenuCommandOrderSettings {
                parent: "Settings".into(),
                commands: vec![
                    command.stable_name().into(),
                    "SettingsRemoteConnection".into(),
                ],
            }],
            ..Default::default()
        };
        let ordered = commands(&customized);
        assert!(
            ordered.iter().position(|id| *id == command).unwrap()
                < ordered
                    .iter()
                    .position(|id| *id == MenuCommandId::SettingsRemoteConnection)
                    .unwrap()
        );
        customized
            .hidden_commands
            .push(command.stable_name().into());
        let hidden = commands(&customized);
        assert!(!hidden.contains(&command));
        assert!(hidden.contains(&MenuCommandId::SettingsRemoteConnection));
    }

    #[test]
    fn ask_ai_menu_layout_stable_name_saved_order_hiding_and_label() {
        let command = MenuCommandId::HelpAskAi;
        assert_eq!(command.stable_name(), "HelpAskAi");
        assert_eq!(MenuCommandId::parse_stable_name("HelpAskAi"), Some(command));
        let spec = menu_command_spec(command).unwrap();
        assert_eq!(spec.parent, TopMenuId::Help);
        assert_eq!(spec.action, None);
        assert_eq!(Keymap::empty().menu_command_label(command), "AI で調べる");
        let commands = |settings: &MenuLayoutSettings| {
            resolve_menu_layout(settings)
                .menus
                .into_iter()
                .find(|menu| menu.id == TopMenuId::Help)
                .unwrap()
                .commands
        };
        let default = commands(&Default::default());
        let manual = default
            .iter()
            .position(|id| *id == MenuCommandId::HelpOpenManual)
            .unwrap();
        assert_eq!(default[manual + 1], MenuCommandId::HelpAskManual);
        assert_eq!(default[manual + 2], command);
        let mut saved = MenuLayoutSettings {
            command_order: vec![MenuCommandOrderSettings {
                parent: "Help".into(),
                commands: vec!["HelpAbout".into(), "HelpOpenManual".into()],
            }],
            ..Default::default()
        };
        assert!(
            commands(&saved).contains(&command),
            "old saved layouts append the new command"
        );
        saved.command_order[0]
            .commands
            .insert(0, "HelpAskAi".into());
        assert_eq!(commands(&saved)[0], command);
        saved.hidden_commands.push("HelpAskAi".into());
        assert!(!commands(&saved).contains(&command));
        let json = serde_json::to_string(&saved).unwrap();
        assert_eq!(
            serde_json::from_str::<MenuLayoutSettings>(&json).unwrap(),
            saved
        );
    }

    #[test]
    fn metadata_transfer_commands_are_available_in_v2_8_development_menus() {
        assert!(crate::metadata_transfer::UI_ENABLED);
        let file_commands = menu_commands_for_parent(TopMenuId::File)
            .map(|spec| spec.id)
            .collect::<Vec<_>>();
        assert!(file_commands.contains(&MenuCommandId::FileMetadataExport));
        assert!(file_commands.contains(&MenuCommandId::FileMetadataImport));

        // v2.7.0の非公開中も保持した明示順序を、再公開後にそのまま復元する。
        let settings = MenuLayoutSettings {
            top_menu_order: vec!["File".to_string()],
            command_order: vec![MenuCommandOrderSettings {
                parent: "File".to_string(),
                commands: vec![
                    "FileMetadataExport".to_string(),
                    "FileMetadataImport".to_string(),
                    "FileOpenFolder".to_string(),
                ],
            }],
            hidden_commands: Vec::new(),
        };
        let file = resolve_menu_layout(&settings)
            .menus
            .into_iter()
            .find(|menu| menu.id == TopMenuId::File)
            .expect("File menu must remain available");
        assert_eq!(
            &file.commands[..3],
            &[
                MenuCommandId::FileMetadataExport,
                MenuCommandId::FileMetadataImport,
                MenuCommandId::FileOpenFolder,
            ]
        );
        assert!(file.commands.contains(&MenuCommandId::FileOpenFolder));
    }

    #[test]
    fn settings_preferences_menu_command_cannot_be_hidden() {
        assert!(!menu_command_can_be_hidden(
            MenuCommandId::SettingsPreferences
        ));
        let settings = MenuLayoutSettings {
            top_menu_order: vec!["Settings".to_string()],
            command_order: Vec::new(),
            hidden_commands: menu_commands_for_parent(TopMenuId::Settings)
                .map(|spec| spec.id.stable_name().to_string())
                .collect(),
        };

        let resolved = resolve_menu_layout(&settings);
        assert_eq!(resolved.menus[0].id, TopMenuId::Settings);
        assert_eq!(
            resolved.menus[0].commands,
            vec![MenuCommandId::SettingsPreferences]
        );
    }

    #[test]
    fn menu_layout_resolution_drops_empty_top_menus() {
        let settings = MenuLayoutSettings {
            top_menu_order: vec!["Help".to_string(), "File".to_string()],
            command_order: Vec::new(),
            hidden_commands: menu_commands_for_parent(TopMenuId::Help)
                .map(|spec| spec.id.stable_name().to_string())
                .collect(),
        };

        let resolved = resolve_menu_layout(&settings);
        let resolved_parents: Vec<_> = resolved.menus.iter().map(|menu| menu.id).collect();
        assert!(!resolved_parents.contains(&TopMenuId::Help));
        assert_eq!(resolved_parents.first(), Some(&TopMenuId::File));
    }

    #[test]
    fn menu_layout_settings_roundtrip_uses_stable_names() {
        let settings = MenuLayoutSettings {
            top_menu_order: vec!["Help".to_string(), "File".to_string()],
            command_order: vec![MenuCommandOrderSettings {
                parent: "Help".to_string(),
                commands: vec!["HelpAbout".to_string(), "HelpOpenManual".to_string()],
            }],
            hidden_commands: vec!["HelpOpenLogs".to_string()],
        };

        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains("HelpAbout"));
        assert!(!json.contains("ヘルプ"));
        let back: MenuLayoutSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, settings);
    }

    #[test]
    fn menu_command_labels_follow_keymap_overrides() {
        let keymap = Keymap::empty();
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FileOpenFolder),
            "フォルダを開く… (Ctrl+O)"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FileReadingHistory),
            "閲覧履歴を開く"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FavoritesAddCurrentFolder),
            "このフォルダを追加…"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FavoritesEdit),
            "編集"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::TagsManagePinned),
            "ピン留めタグの管理…"
        );
        for (id, label) in [
            (
                MenuCommandId::BooksAddSelectionToActiveBook,
                "追加先の本に追加",
            ),
            (
                MenuCommandId::BooksAddClipboardImage,
                "クリップボードの画像を本に追加",
            ),
            (MenuCommandId::BooksOpenRoot, "本棚フォルダを開く"),
            (MenuCommandId::BooksOpenActiveBook, "追加先の本を開く"),
            (MenuCommandId::BooksReorderCurrentBook, "この本を並べ替え…"),
            (MenuCommandId::BooksManage, "製本の管理…"),
            (
                MenuCommandId::VideoRegisterUpscale,
                "この動画をアップスケール登録…",
            ),
            (
                MenuCommandId::VideoDeleteUpscale,
                "この動画のアップスケールを削除",
            ),
            (
                MenuCommandId::VideoShowUpscaleTasks,
                "アップスケールタスク表示",
            ),
            (
                MenuCommandId::SettingsThumbnailCache,
                "サムネイルキャッシュ管理",
            ),
            (
                MenuCommandId::SettingsArchiveCache,
                "変換済みアーカイブ管理",
            ),
            (MenuCommandId::SettingsStemCache, "分けた音のキャッシュ管理"),
            (MenuCommandId::SettingsEpubCache, "EPUB 変換キャッシュ管理"),
            (MenuCommandId::SettingsThumbnailQuality, "サムネイル画質…"),
            (MenuCommandId::SettingsStats, "統計…"),
            (MenuCommandId::SettingsResetRotation, "回転情報をリセット…"),
            (MenuCommandId::SettingsRestoreSettings, "設定の復元…"),
            (
                MenuCommandId::SettingsOperationCustomize,
                "操作カスタマイズ…",
            ),
            (MenuCommandId::SettingsPreferences, "環境設定…"),
            (MenuCommandId::HelpOpenManual, "ヘルプサイトを開く"),
            (MenuCommandId::HelpAskAi, "AI で調べる"),
            (MenuCommandId::SettingsRemoteConnection, "リモート接続…"),
            (MenuCommandId::SettingsAgentIntegration, "AI 連携…"),
            (MenuCommandId::HelpOpenLogs, "ログフォルダを開く"),
            (MenuCommandId::HelpShowWhatsNew, "重要な変更点を表示"),
            (MenuCommandId::HelpAbout, "バージョン情報"),
        ] {
            assert_eq!(keymap.menu_command_label(id), label);
        }
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FileLocalSearch),
            "現在地フィルタ (Ctrl+F)"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FileReload),
            "最新の情報に更新"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FavoritesFavSearch),
            "コンテナ検索 (Ctrl+S)"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FavoritesMetadataSearch),
            "アイテム検索 (Ctrl+G)"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::TagsTagView),
            "タグビュー (Ctrl+T)"
        );

        let keymap = Keymap::from_ini_str(
            r#"
            [Global]
            GlobalOpenFolder = F3
            GlobalLocalSearch = F2
            GlobalFavSearch = none
            [Grid]
            GridOpenLocationReadingHistory = Ctrl+L
            GridReload = F5
            "#,
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FileOpenFolder),
            "フォルダを開く… (F3)"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FileReadingHistory),
            "閲覧履歴を開く (Ctrl+L)"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FileLocalSearch),
            "現在地フィルタ (F2)"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FileReload),
            "最新の情報に更新 (F5)"
        );
        assert_eq!(
            keymap.menu_command_label(MenuCommandId::FavoritesFavSearch),
            "コンテナ検索"
        );
    }

    #[test]
    fn command_display_rows_filter_active_scopes_and_hide_unassigned() {
        let keymap = Keymap::empty();
        let rows = keymap.command_display_rows_for_active_scopes(GRID_ACTIVE_SCOPES, false);
        assert!(
            !rows
                .iter()
                .any(|row| row.spec.action == KeyAction::HelpShowContextShortcuts),
            "context help action is rendered as the dialog trigger row, not as a duplicate command row"
        );

        let local_search = rows
            .iter()
            .find(|row| row.spec.action == KeyAction::GlobalLocalSearch)
            .expect("global actions should be visible in grid context");
        assert_eq!(local_search.spec.scope, KeyContext::Global);
        assert_eq!(local_search.shortcut_labels, vec!["Ctrl+F".to_owned()]);

        let grid_pin = rows
            .iter()
            .find(|row| row.spec.action == KeyAction::GridPin)
            .expect("grid actions should be visible in grid context");
        assert_eq!(grid_pin.spec.scope, KeyContext::Grid);
        assert_eq!(grid_pin.shortcut_labels, vec!["P".to_owned()]);

        let rating = rows
            .iter()
            .find(|row| row.spec.action == KeyAction::RatingItem1)
            .expect("rating actions should be visible in grid context");
        assert_eq!(rating.spec.scope, KeyContext::Rating);
        assert_eq!(rating.shortcut_labels, vec!["F1".to_owned()]);

        assert!(
            !rows
                .iter()
                .any(|row| row.spec.action == KeyAction::FsSlideshow)
        );
        assert!(
            !rows
                .iter()
                .any(|row| row.spec.action == KeyAction::GridToggleStackMode)
        );

        let rows = keymap.command_display_rows_for_active_scopes(GRID_ACTIVE_SCOPES, true);
        let stack_toggle = rows
            .iter()
            .find(|row| row.spec.action == KeyAction::GridToggleStackMode)
            .expect("include_unassigned should include default-unassigned actions");
        assert_eq!(stack_toggle.spec.scope, KeyContext::Grid);
        assert!(stack_toggle.shortcut_labels.is_empty());
    }

    #[test]
    fn fullscreen_side_panel_action_is_shared_by_image_and_video() {
        assert_eq!(KeyAction::FsToggleMetadata.context(), KeyContext::FsCommon);
        for action in [
            KeyAction::FsToggleWindowMode,
            KeyAction::FsCtrlNavPrev,
            KeyAction::FsCtrlNavNext,
            KeyAction::FsListOrderPrev,
            KeyAction::FsListOrderNext,
            KeyAction::FsSiblingPrev,
            KeyAction::FsSiblingNext,
        ] {
            assert_eq!(action.context(), KeyContext::FsCommon);
        }

        let keymap = Keymap::empty();
        let image_rows =
            keymap.command_display_rows_for_active_scopes(FS_IMAGE_ACTIVE_SCOPES, false);
        assert!(
            image_rows
                .iter()
                .any(|row| row.spec.action == KeyAction::FsToggleMetadata),
            "image fullscreen help should include metadata toggle"
        );

        let video_rows =
            keymap.command_display_rows_for_active_scopes(FS_VIDEO_ACTIVE_SCOPES, false);
        assert!(
            video_rows
                .iter()
                .any(|row| row.spec.action == KeyAction::FsToggleMetadata)
        );
        for action in [
            KeyAction::FsToggleWindowMode,
            KeyAction::FsCtrlNavPrev,
            KeyAction::FsCtrlNavNext,
            KeyAction::FsListOrderPrev,
            KeyAction::FsListOrderNext,
            KeyAction::FsSiblingPrev,
            KeyAction::FsSiblingNext,
        ] {
            assert!(
                video_rows.iter().any(|row| row.spec.action == action),
                "{action:?} should remain visible in video fullscreen"
            );
        }
    }

    #[test]
    fn video_close_fullscreen_is_video_scoped_and_unassigned_by_default() {
        assert_eq!(
            KeyAction::VideoCloseFullscreen.context(),
            KeyContext::FsVideo
        );
        assert!(KeyAction::VideoCloseFullscreen.default_chords().is_empty());

        let keymap = Keymap::empty();
        let visible_rows =
            keymap.command_display_rows_for_active_scopes(FS_VIDEO_ACTIVE_SCOPES, false);
        assert!(
            !visible_rows
                .iter()
                .any(|row| row.spec.action == KeyAction::VideoCloseFullscreen),
            "unassigned video close command should not clutter shortcut help by default"
        );

        let all_rows = keymap.command_display_rows_for_active_scopes(FS_VIDEO_ACTIVE_SCOPES, true);
        let close_row = all_rows
            .iter()
            .find(|row| row.spec.action == KeyAction::VideoCloseFullscreen)
            .expect("operation customization should list default-unassigned video close command");
        assert_eq!(close_row.spec.scope, KeyContext::FsVideo);
        assert!(close_row.shortcut_labels.is_empty());
    }

    #[test]
    fn command_display_rows_follow_overrides_and_none() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Grid]
            GridToggleStackMode = Ctrl+Shift+S
            GridPin = none
            "#,
        );
        assert!(
            keymap.warnings().is_empty(),
            "unexpected warnings: {:?}",
            keymap.warnings()
        );

        let rows = keymap.command_display_rows_for_active_scopes(GRID_ACTIVE_SCOPES, false);
        let stack_toggle = rows
            .iter()
            .find(|row| row.spec.action == KeyAction::GridToggleStackMode)
            .expect("customized default-unassigned action should be visible");
        assert_eq!(
            stack_toggle.shortcut_labels,
            vec!["Ctrl+Shift+S".to_owned()]
        );
        assert!(!rows.iter().any(|row| row.spec.action == KeyAction::GridPin));

        let rows = keymap.command_display_rows_for_active_scopes(GRID_ACTIVE_SCOPES, true);
        let grid_pin = rows
            .iter()
            .find(|row| row.spec.action == KeyAction::GridPin)
            .expect("include_unassigned should include explicitly disabled actions");
        assert!(grid_pin.shortcut_labels.is_empty());
    }

    #[test]
    fn command_scope_overlap_table_matches_current_dispatch_model() {
        assert!(command_scopes_overlap(KeyContext::Global, KeyContext::Grid));
        assert!(command_scopes_overlap(KeyContext::Rating, KeyContext::Grid));
        assert!(command_scopes_overlap(
            KeyContext::Rating,
            KeyContext::FsImage
        ));
        assert!(command_scopes_overlap(
            KeyContext::FsCommon,
            KeyContext::FsImage
        ));
        assert!(!command_scopes_overlap(
            KeyContext::FsCommon,
            KeyContext::Erase
        ));
        assert!(!command_scopes_overlap(KeyContext::Grid, KeyContext::Erase));
        assert!(!command_scopes_overlap(
            KeyContext::FsImage,
            KeyContext::FsVideo
        ));
        assert!(!command_scopes_overlap(
            KeyContext::Erase,
            KeyContext::Conceal
        ));
    }

    #[test]
    fn fs_common_bindings_do_not_conflict_with_edit_mode_bindings() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Fullscreen]
            FsCtrlNavPrev = Ctrl+M
            "#,
        );
        let conflicts = keymap.binding_conflicts();
        assert!(
            !conflicts.iter().any(|conflict| {
                conflict.chord == Chord::ctrl(KeyName::M)
                    && ((conflict.action == KeyAction::FsCtrlNavPrev
                        && conflict.other_action == Some(KeyAction::ConcealExit))
                        || (conflict.action == KeyAction::ConcealExit
                            && conflict.other_action == Some(KeyAction::FsCtrlNavPrev)))
            }),
            "FsCommon and edit-mode commands are not active together: {:?}",
            conflicts
        );
    }

    #[test]
    fn grid_toggle_stack_mode_is_default_unassigned() {
        assert!(KeyAction::GridToggleStackMode.default_chords().is_empty());
        assert!(KeyAction::GridConvertEpubToPdf.default_chords().is_empty());
        assert_eq!(KeyAction::GridConvertEpubToPdf.context(), KeyContext::Grid);
        assert_eq!(KeyAction::GridConvertEpubToPdf.trigger(), KeyTrigger::Press);
        assert_eq!(KeyAction::GridToggleStackMode.context(), KeyContext::Grid);
        assert_eq!(KeyAction::GridToggleStackMode.trigger(), KeyTrigger::Press);
    }

    #[test]
    fn grid_rename_and_reload_are_default_unassigned() {
        for action in [
            KeyAction::GridRename,
            KeyAction::GridReload,
            KeyAction::GridOrganizeFiles,
        ] {
            assert!(KeyAction::all().contains(&action));
            assert!(action.default_chords().is_empty());
            assert_eq!(action.context(), KeyContext::Grid);
            assert_eq!(action.trigger(), KeyTrigger::Press);
        }
    }

    #[test]
    fn grid_settings_dialog_actions_are_default_unassigned_and_catalog_backed() {
        for action in [
            KeyAction::GridOpenPreferences,
            KeyAction::GridOpenOperationCustomize,
        ] {
            assert!(KeyAction::all().contains(&action));
            assert!(action.default_chords().is_empty());
            assert_eq!(action.context(), KeyContext::Grid);
            assert_eq!(action.trigger(), KeyTrigger::Press);
        }
        assert_eq!(
            menu_command_spec(MenuCommandId::SettingsPreferences).and_then(|spec| spec.action),
            Some(KeyAction::GridOpenPreferences)
        );
        assert_eq!(
            menu_command_spec(MenuCommandId::SettingsOperationCustomize)
                .and_then(|spec| spec.action),
            Some(KeyAction::GridOpenOperationCustomize)
        );
    }

    #[test]
    fn grid_history_clear_actions_are_default_unassigned() {
        for action in [
            KeyAction::GridClearRecentFolders,
            KeyAction::GridClearSearchInputHistory,
            KeyAction::GridClearReadingHistory,
            KeyAction::GridClearQuickFolderSlots,
        ] {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.context(), KeyContext::Grid);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().is_empty());
            assert!(action.is_user_facing());
            let keymap = Keymap::from_ini_str(&format!("[Grid]\n{} = F13\n", action.ini_name()));
            assert!(keymap.warnings().is_empty(), "{:?}", keymap.warnings());
            let restored = Keymap::from_settings(&KeymapSettings::from_keymap(&keymap));
            assert_eq!(
                restored.effective_chords(action),
                vec![Chord::key(KeyName::F13)]
            );
        }

        let action = KeyAction::GridClearQuickFolderSlots;
        assert_eq!(action.ini_name(), "GridClearQuickFolderSlots");
        assert_eq!(
            action.description(),
            "A/B の記憶した場所と一覧位置をクリアする"
        );

        // 表示名を変えても、保存済みの旧 ini action 名から割り当てを復元できる。
        let keymap = Keymap::from_ini_str("[Grid]\nGridClearQuickFolderSlots = F13\n");
        assert!(keymap.warnings().is_empty(), "{:?}", keymap.warnings());
        let settings = KeymapSettings::from_keymap(&keymap);
        let restored = Keymap::from_settings(&settings);
        assert_eq!(
            restored.effective_chords(action),
            vec![Chord::key(KeyName::F13)]
        );
    }

    #[test]
    fn context_help_binding_conflicts_with_edit_mode_commands() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Global]
            HelpShowContextShortcuts = S
            "#,
        );
        let conflicts = keymap.binding_conflicts();
        assert!(
            conflicts.iter().any(|conflict| {
                conflict.kind == BindingConflictKind::ActiveOverlap
                    && conflict.chord == Chord::key(KeyName::S)
                    && ((conflict.action == KeyAction::HelpShowContextShortcuts
                        && conflict.other_action == Some(KeyAction::EraseToolSelect))
                        || (conflict.action == KeyAction::EraseToolSelect
                            && conflict.other_action == Some(KeyAction::HelpShowContextShortcuts)))
            }),
            "{conflicts:?}"
        );

        let keymap = Keymap::from_ini_str(
            r#"
            [Global]
            GlobalOpenFolder = S
            "#,
        );
        assert!(!keymap.binding_conflicts().iter().any(|conflict| {
            conflict.chord == Chord::key(KeyName::S)
                && (conflict.action == KeyAction::EraseToolSelect
                    || conflict.other_action == Some(KeyAction::EraseToolSelect))
        }));
    }

    #[test]
    fn grid_mask_actions_match_existing_default_shortcuts() {
        assert_eq!(
            KeyAction::GridApplyErase1.default_chords().iter().next(),
            Some(Chord::key(KeyName::F7))
        );
        assert_eq!(
            KeyAction::GridApplyErase2.default_chords().iter().next(),
            Some(Chord::key(KeyName::F8))
        );
        assert_eq!(
            KeyAction::GridApplyConceal1.default_chords().iter().next(),
            Some(Chord::key(KeyName::F9))
        );
        assert_eq!(
            KeyAction::GridApplyConceal2.default_chords().iter().next(),
            Some(Chord::key(KeyName::F10))
        );
        assert_eq!(
            KeyAction::GridDeleteEraseMask
                .default_chords()
                .iter()
                .collect::<Vec<_>>(),
            vec![Chord::shift(KeyName::F7), Chord::shift(KeyName::F8)]
        );
        assert_eq!(
            KeyAction::GridDeleteConcealMask
                .default_chords()
                .iter()
                .collect::<Vec<_>>(),
            vec![Chord::shift(KeyName::F9), Chord::shift(KeyName::F10)]
        );
        for action in [
            KeyAction::GridApplyErase1,
            KeyAction::GridApplyErase2,
            KeyAction::GridApplyConceal1,
            KeyAction::GridApplyConceal2,
            KeyAction::GridDeleteEraseMask,
            KeyAction::GridDeleteConcealMask,
        ] {
            assert_eq!(action.context(), KeyContext::Grid);
            assert_eq!(action.trigger(), KeyTrigger::Press);
        }
    }

    #[test]
    fn fullscreen_stack_jump_actions_match_existing_default_shortcuts() {
        assert_eq!(
            KeyAction::FsStackJumpPrev.default_chords().iter().next(),
            Some(Chord::shift(KeyName::Up))
        );
        assert_eq!(
            KeyAction::FsStackJumpNext.default_chords().iter().next(),
            Some(Chord::shift(KeyName::Down))
        );
        for action in [KeyAction::FsStackJumpPrev, KeyAction::FsStackJumpNext] {
            assert_eq!(action.context(), KeyContext::FsImage);
            assert_eq!(action.trigger(), KeyTrigger::Press);
        }
    }

    #[test]
    fn window_and_parent_actions_match_existing_default_shortcuts() {
        assert_eq!(
            KeyAction::GridPhysicalParentFolder.context(),
            KeyContext::Grid
        );
        assert_eq!(
            KeyAction::GridPhysicalParentFolder.trigger(),
            KeyTrigger::Press
        );
        assert_eq!(
            KeyAction::GridPhysicalParentFolder
                .default_chords()
                .iter()
                .count(),
            0
        );
        assert_eq!(
            KeyAction::GridParentFolder
                .default_chords()
                .iter()
                .collect::<Vec<_>>(),
            vec![Chord::key(KeyName::Backspace), Chord::alt(KeyName::Up)]
        );
        assert_eq!(
            KeyAction::GridHistoryBack.default_chords().iter().next(),
            Some(Chord::alt(KeyName::Left))
        );
        assert_eq!(
            KeyAction::GridHistoryForward.default_chords().iter().next(),
            Some(Chord::alt(KeyName::Right))
        );
        assert_eq!(
            KeyAction::GridToggleMaximize.default_chords().iter().next(),
            Some(Chord::key(KeyName::F11))
        );
        assert_eq!(
            KeyAction::FsToggleWindowMode.default_chords().iter().next(),
            Some(Chord::key(KeyName::F11))
        );
        assert_eq!(
            KeyAction::GridTreeFolderPrev.default_chords().iter().next(),
            Some(Chord::ctrl(KeyName::Up))
        );
        assert_eq!(
            KeyAction::GridTreeFolderNext.default_chords().iter().next(),
            Some(Chord::ctrl(KeyName::Down))
        );
        assert_eq!(
            KeyAction::GridSiblingFolderPrev
                .default_chords()
                .iter()
                .next(),
            Some(Chord::ctrl(KeyName::PageUp))
        );
        assert_eq!(
            KeyAction::GridSiblingFolderNext
                .default_chords()
                .iter()
                .next(),
            Some(Chord::ctrl(KeyName::PageDown))
        );
        assert_eq!(KeyAction::GridParentFolder.context(), KeyContext::Grid);
        assert_eq!(KeyAction::GridHistoryBack.context(), KeyContext::Grid);
        assert_eq!(KeyAction::GridHistoryForward.context(), KeyContext::Grid);
        assert_eq!(KeyAction::GridTreeFolderPrev.context(), KeyContext::Grid);
        assert_eq!(KeyAction::GridTreeFolderNext.context(), KeyContext::Grid);
        assert_eq!(KeyAction::GridSiblingFolderPrev.context(), KeyContext::Grid);
        assert_eq!(KeyAction::GridSiblingFolderNext.context(), KeyContext::Grid);
        assert_eq!(KeyAction::GridToggleMaximize.context(), KeyContext::Grid);
        assert_eq!(
            KeyAction::FsToggleWindowMode.context(),
            KeyContext::FsCommon
        );
        assert_eq!(KeyAction::GridParentFolder.trigger(), KeyTrigger::Press);
        assert_eq!(KeyAction::GridHistoryBack.trigger(), KeyTrigger::Press);
        assert_eq!(KeyAction::GridHistoryForward.trigger(), KeyTrigger::Press);
        assert_eq!(KeyAction::GridTreeFolderPrev.trigger(), KeyTrigger::Press);
        assert_eq!(KeyAction::GridTreeFolderNext.trigger(), KeyTrigger::Press);
        assert_eq!(
            KeyAction::GridSiblingFolderPrev.trigger(),
            KeyTrigger::Press
        );
        assert_eq!(
            KeyAction::GridSiblingFolderNext.trigger(),
            KeyTrigger::Press
        );
        assert_eq!(KeyAction::GridToggleMaximize.trigger(), KeyTrigger::Press);
        assert_eq!(KeyAction::FsToggleWindowMode.trigger(), KeyTrigger::Press);
    }

    #[test]
    fn location_navigation_actions_are_grid_scoped_and_default_unassigned() {
        assert_eq!(KeyAction::GridOpenFavorite1.favorite_slot_number(), Some(1));
        assert_eq!(
            KeyAction::GridOpenFavorite20.favorite_slot_number(),
            Some(20)
        );
        assert_eq!(
            KeyAction::favorite_slot_action(1),
            Some(KeyAction::GridOpenFavorite1)
        );
        assert_eq!(
            KeyAction::favorite_slot_action(20),
            Some(KeyAction::GridOpenFavorite20)
        );
        assert_eq!(KeyAction::GridOpenDriveC.drive_letter(), Some('C'));
        assert_eq!(KeyAction::GridOpenDriveZ.drive_letter(), Some('Z'));
        assert_eq!(
            KeyAction::drive_action('c'),
            Some(KeyAction::GridOpenDriveC)
        );
        assert_eq!(
            KeyAction::drive_action('Z'),
            Some(KeyAction::GridOpenDriveZ)
        );
        assert_eq!(KeyAction::GridSwitchDriveC.switch_drive_letter(), Some('C'));
        assert_eq!(KeyAction::GridSwitchDriveZ.switch_drive_letter(), Some('Z'));
        assert_eq!(
            KeyAction::switch_drive_action('c'),
            Some(KeyAction::GridSwitchDriveC)
        );
        assert_eq!(
            KeyAction::switch_drive_action('Z'),
            Some(KeyAction::GridSwitchDriveZ)
        );
        assert_eq!(
            KeyAction::GridTogglePinnedTag1.pinned_tag_slot_number(),
            Some(1)
        );
        assert_eq!(
            KeyAction::GridTogglePinnedTag20.pinned_tag_slot_number(),
            Some(20)
        );
        assert_eq!(
            KeyAction::pinned_tag_slot_action(1),
            Some(KeyAction::GridTogglePinnedTag1)
        );
        assert_eq!(
            KeyAction::pinned_tag_slot_action(20),
            Some(KeyAction::GridTogglePinnedTag20)
        );

        for action in LOCATION_NAVIGATION_ACTIONS {
            assert_eq!(action.context(), KeyContext::Grid);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().is_empty());
            assert!(action.is_location_navigation_action());
        }
        for action in PINNED_TAG_ACTIONS {
            assert_eq!(action.context(), KeyContext::Grid);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().is_empty());
            assert!(!action.is_location_navigation_action());
        }

        let keymap = Keymap::from_ini_str(
            r#"
            [Grid]
            GridOpenDriveC = Y
            GridOpenCurrentDriveRoot = H
            GridSwitchDriveD = I
            GridTogglePinnedTag1 = U
            "#,
        );
        assert!(keymap.warnings().is_empty());
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::Y),
                GRID_ACTIVE_SCOPES,
                LOCATION_NAVIGATION_ACTIONS,
            ),
            Some(KeyAction::GridOpenDriveC)
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::H),
                GRID_ACTIVE_SCOPES,
                LOCATION_NAVIGATION_ACTIONS,
            ),
            Some(KeyAction::GridOpenCurrentDriveRoot)
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::I),
                GRID_ACTIVE_SCOPES,
                LOCATION_NAVIGATION_ACTIONS,
            ),
            Some(KeyAction::GridSwitchDriveD)
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::Y),
                FS_VIDEO_ACTIVE_SCOPES,
                LOCATION_NAVIGATION_ACTIONS,
            ),
            None
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::U),
                GRID_ACTIVE_SCOPES,
                PINNED_TAG_ACTIONS,
            ),
            Some(KeyAction::GridTogglePinnedTag1)
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::U),
                FS_IMAGE_ACTIVE_SCOPES,
                PINNED_TAG_ACTIONS,
            ),
            None
        );
    }

    #[test]
    fn external_tool_actions_are_grid_fixed_slots_and_default_unassigned() {
        assert_eq!(
            EXTERNAL_TOOL_ACTIONS,
            &[
                KeyAction::ExternalTool1,
                KeyAction::ExternalTool2,
                KeyAction::ExternalTool3,
                KeyAction::ExternalTool4,
                KeyAction::ExternalTool5,
                KeyAction::ExternalTool6,
                KeyAction::ExternalTool7,
                KeyAction::ExternalTool8,
                KeyAction::ExternalTool9,
                KeyAction::ExternalTool10,
            ]
        );
        assert_eq!(
            KeyAction::ExternalTool1.external_tool_slot_number(),
            Some(1)
        );
        assert_eq!(
            KeyAction::ExternalTool10.external_tool_slot_number(),
            Some(10)
        );
        assert_eq!(
            KeyAction::external_tool_slot_action(1),
            Some(KeyAction::ExternalTool1)
        );
        assert_eq!(
            KeyAction::external_tool_slot_action(10),
            Some(KeyAction::ExternalTool10)
        );
        assert_eq!(KeyAction::external_tool_slot_action(0), None);
        assert_eq!(KeyAction::external_tool_slot_action(11), None);
        assert_eq!(
            KeyAction::ExternalToolPicker.external_tool_slot_number(),
            None
        );
        assert_eq!(
            KeyAction::ExternalToolForContainer.external_tool_slot_number(),
            None
        );

        for action in EXTERNAL_TOOL_ACTIONS.iter().copied().chain([
            KeyAction::ExternalToolPicker,
            KeyAction::ExternalToolForContainer,
        ]) {
            assert!(ALL_ACTIONS.contains(&action));
            assert_eq!(action.context(), KeyContext::Grid);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().is_empty());
            assert!(action.is_user_facing());
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        }

        let keymap = Keymap::from_ini_str(
            r#"
            [Grid]
            ExternalToolPicker = F16
            ExternalTool5 = F17
            ExternalToolForContainer = F18
            "#,
        );
        assert!(keymap.warnings().is_empty(), "{:?}", keymap.warnings());
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::F17),
                GRID_ACTIVE_SCOPES,
                EXTERNAL_TOOL_ACTIONS,
            ),
            Some(KeyAction::ExternalTool5)
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::key(KeyName::F17),
                FS_IMAGE_ACTIVE_SCOPES,
                EXTERNAL_TOOL_ACTIONS,
            ),
            None
        );
    }

    #[test]
    fn script_slot_actions_are_global_press_commands_with_empty_defaults_and_independent_overrides()
    {
        let defaults = Keymap::default();
        let actions: Vec<_> = KeyAction::all()
            .iter()
            .copied()
            .filter(|action| action.ini_name().starts_with("ScriptSlot"))
            .collect();
        assert_eq!(actions.len(), 20);
        for (index, action) in actions.iter().copied().enumerate() {
            let number = index + 1;
            let name = format!("ScriptSlot{number}");
            assert_eq!(action.ini_name(), name);
            assert_eq!(action.description(), format!("スクリプト操作 {number}"));
            assert_eq!(KeyAction::from_ini_name(&name), Some(action));
            assert_eq!(KeyAction::parse_ini_name(&name), Some(action));
            assert_eq!(action.context(), KeyContext::Global);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.is_user_facing());
            assert!(action.default_chords().is_empty());
            assert!(defaults.effective_chords(action).is_empty());

            let configured = Keymap::from_ini_str(&format!("[Global]\n{name} = F13\n"));
            assert!(configured.warnings().is_empty(), "{action:?}");
            let mut saved = KeymapSettings::default();
            saved.set_override_chords(action, vec![Chord::key(KeyName::F13)]);
            let loaded: KeymapSettings =
                serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
            let restored = Keymap::from_settings(&loaded);
            assert!(restored.warnings().is_empty(), "{action:?}");
            for &other in &actions {
                let expected = if other == action {
                    vec![Chord::key(KeyName::F13)]
                } else {
                    Vec::new()
                };
                assert_eq!(configured.effective_chords(other), expected, "{other:?}");
                assert_eq!(restored.effective_chords(other), expected, "{other:?}");
            }
            let disabled = Keymap::from_ini_str(&format!("[Global]\n{name} = none\n"));
            assert!(disabled.warnings().is_empty());
            assert!(disabled.effective_chords(action).is_empty());
        }
        for name in ["ScriptSlot0", "ScriptSlot21"] {
            assert_eq!(KeyAction::from_ini_name(name), None);
        }
    }

    #[test]
    fn script_939_screen_slots_roundtrip_with_fixed_labels_empty_defaults_and_legacy_settings() {
        let defaults = Keymap::default();
        let legacy: KeymapSettings = serde_json::from_value(serde_json::json!({
            "overrides": [{"action":"ScriptSlot20", "chords":["F15"]}],
        }))
        .unwrap();
        let legacy = Keymap::from_settings(&legacy);
        assert_eq!(
            legacy.effective_chords(KeyAction::ScriptSlot20),
            vec![Chord::key(KeyName::F15)]
        );
        let mut count = 0;
        for (prefix, context, screen) in [
            ("GridScriptSlot", KeyContext::Grid, "grid"),
            ("FsImageScriptSlot", KeyContext::FsImage, "image_fullscreen"),
            ("FsVideoScriptSlot", KeyContext::FsVideo, "video_fullscreen"),
        ] {
            let actions: Vec<_> = ALL_ACTIONS
                .iter()
                .copied()
                .filter(|action| action.ini_name().starts_with(prefix))
                .collect();
            assert_eq!(actions.len(), 20);
            for (index, action) in actions.into_iter().enumerate() {
                count += 1;
                assert_eq!(action.ini_name(), format!("{prefix}{}", index + 1));
                assert_eq!(
                    action.description(),
                    format!("スクリプト操作 {}", index + 1)
                );
                assert_eq!(action.context(), context);
                assert_eq!(action.trigger(), KeyTrigger::Press);
                assert!(action.is_user_facing());
                assert!(action.default_chords().is_empty());
                assert!(defaults.effective_chords(action).is_empty());
                assert!(legacy.effective_chords(action).is_empty());
                assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
                for entry in OPERATION_SCREENS {
                    assert_eq!(
                        action_active_on_screen(action, entry.name),
                        entry.name == screen
                    );
                }
                let configured = Keymap::from_ini_str(&format!(
                    "[{}]\n{} = F16\n",
                    context.ini_name(),
                    action.ini_name()
                ));
                assert!(configured.warnings().is_empty(), "{action:?}");
                let settings = KeymapSettings::from_keymap(&configured);
                let restored: KeymapSettings =
                    serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
                assert_eq!(
                    Keymap::from_settings(&restored).effective_chords(action),
                    vec![Chord::key(KeyName::F16)]
                );
                let disabled = Keymap::from_ini_str(&format!(
                    "[{}]\n{} = none\n",
                    context.ini_name(),
                    action.ini_name()
                ));
                assert!(disabled.warnings().is_empty());
                assert!(disabled.effective_chords(action).is_empty());
                let expected = format!(
                    "# {} = none ; スクリプト操作 {}",
                    action.ini_name(),
                    index + 1
                );
                assert!(
                    Keymap::default_reference_ini()
                        .lines()
                        .any(|line| line == expected)
                );
                assert!(
                    include_str!("../docs/keymap.ini.default")
                        .lines()
                        .any(|line| line == expected)
                );
            }
            for number in [0, 21] {
                assert_eq!(
                    KeyAction::parse_ini_name(&format!("{prefix}{number}")),
                    None
                );
            }
        }
        assert_eq!(count, 60);
    }

    #[test]
    fn script_939_screen_slots_report_hard_and_global_overlap_conflicts() {
        let hard = Keymap::from_ini_str("[FsImage]\nFsImageScriptSlot1 = S\n");
        let overlap = Keymap::from_ini_str(
            "[Global]\nScriptSlot1 = F16\n[FsImage]\nFsImageScriptSlot2 = F16\n",
        );
        for (keymap, kind, first, second) in [
            (
                hard,
                BindingConflictKind::Hard,
                KeyAction::FsImageScriptSlot1,
                KeyAction::FsSlideshow,
            ),
            (
                overlap,
                BindingConflictKind::ActiveOverlap,
                KeyAction::ScriptSlot1,
                KeyAction::FsImageScriptSlot2,
            ),
        ] {
            assert!(
                keymap
                    .binding_conflicts()
                    .iter()
                    .any(|entry| entry.kind == kind
                        && ((entry.action == first && entry.other_action == Some(second))
                            || (entry.action == second && entry.other_action == Some(first))))
            );
        }
        let separate = Keymap::from_ini_str(
            "[Grid]\nGridScriptSlot1 = F16\n[FsImage]\nFsImageScriptSlot2 = F16\n[FsVideo]\nFsVideoScriptSlot3 = F16\n",
        );
        assert!(separate.binding_conflicts().is_empty());
    }

    #[test]
    fn saved_group_actions_are_grid_press_commands_with_round_trippable_empty_defaults() {
        let defaults = Keymap::default();
        for action in SAVED_GROUP_ACTIONS.iter().copied() {
            assert!(ALL_ACTIONS.contains(&action), "{action:?}");
            assert_eq!(action.context(), KeyContext::Grid, "{action:?}");
            assert_eq!(action.trigger(), KeyTrigger::Press, "{action:?}");
            assert!(action.default_chords().is_empty(), "{action:?}");
            assert!(defaults.effective_chords(action).is_empty(), "{action:?}");
            assert!(action.is_user_facing(), "{action:?}");
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));

            let configured =
                Keymap::from_ini_str(&format!("[Grid]\n{} = F13\n", action.ini_name()));
            assert!(configured.warnings().is_empty(), "{action:?}");
            assert_eq!(
                configured.effective_chords(action),
                vec![Chord::key(KeyName::F13)],
                "{action:?}"
            );
        }
    }

    #[test]
    fn every_book_and_collection_location_slot_maps_exactly_one_through_twenty() {
        for (index, action) in BOOK_LOCATION_ACTIONS.iter().copied().enumerate() {
            assert_eq!(action.book_slot_number(), Some(index + 1), "{action:?}");
            assert_eq!(action.collection_slot_number(), None, "{action:?}");
        }
        for (index, action) in COLLECTION_LOCATION_ACTIONS.iter().copied().enumerate() {
            assert_eq!(
                action.collection_slot_number(),
                Some(index + 1),
                "{action:?}"
            );
            assert_eq!(action.book_slot_number(), None, "{action:?}");
        }
        assert_eq!(BOOK_LOCATION_ACTIONS.len(), 20);
        assert_eq!(COLLECTION_LOCATION_ACTIONS.len(), 20);
    }

    #[test]
    fn grid_location_shortcuts_do_not_overlap_fullscreen_compare_defaults() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Grid]
            GridOpenFavorite1 = X
            "#,
        );
        let conflicts = keymap.binding_conflicts();
        assert!(conflicts.iter().any(|conflict| {
            conflict.kind == BindingConflictKind::Hard
                && conflict.chord == Chord::key(KeyName::X)
                && (conflict.action == KeyAction::GridOpenFavorite1
                    && conflict.other_action == Some(KeyAction::GridComparePin)
                    || conflict.action == KeyAction::GridComparePin
                        && conflict.other_action == Some(KeyAction::GridOpenFavorite1))
        }));
        assert!(!conflicts.iter().any(|conflict| {
            conflict.action == KeyAction::FsCompareToggle
                || conflict.other_action == Some(KeyAction::FsCompareToggle)
                || conflict.action == KeyAction::VideoCompareToggle
                || conflict.other_action == Some(KeyAction::VideoCompareToggle)
        }));
    }

    #[test]
    fn sns_split_actions_have_their_declared_contexts_and_defaults() {
        assert_eq!(KeyAction::FsSnsSplitMode.context(), KeyContext::FsImage);
        assert_eq!(KeyAction::FsSnsSplitMode.trigger(), KeyTrigger::Press);
        assert!(KeyAction::FsSnsSplitMode.default_chords().is_empty());

        assert_eq!(KeyAction::SnsSplitExecute.context(), KeyContext::SnsSplit);
        assert_eq!(KeyAction::SnsSplitExecute.trigger(), KeyTrigger::Press);
        assert!(KeyAction::SnsSplitExecute.default_chords().is_empty());
        assert_eq!(KeyContext::parse("SnsSplit"), Some(KeyContext::SnsSplit));
    }

    #[test]
    fn fullscreen_page_and_fixed_jump_actions_match_default_shortcuts() {
        assert!(KeyAction::FsPagePrev.default_chords().is_empty());
        assert!(KeyAction::FsPageNext.default_chords().is_empty());
        assert_eq!(
            KeyAction::FsFixedJumpPrev.default_chords().iter().next(),
            Some(Chord::shift(KeyName::Left))
        );
        assert_eq!(
            KeyAction::FsFixedJumpNext.default_chords().iter().next(),
            Some(Chord::shift(KeyName::Right))
        );
        assert_eq!(
            KeyAction::FsFixedJumpPrevNoRtl
                .default_chords()
                .iter()
                .next(),
            Some(Chord::key(KeyName::PageUp))
        );
        assert_eq!(
            KeyAction::FsFixedJumpNextNoRtl
                .default_chords()
                .iter()
                .next(),
            Some(Chord::key(KeyName::PageDown))
        );
        for action in [
            KeyAction::FsPagePrev,
            KeyAction::FsPageNext,
            KeyAction::FsFixedJumpPrev,
            KeyAction::FsFixedJumpNext,
            KeyAction::FsFixedJumpPrevNoRtl,
            KeyAction::FsFixedJumpNextNoRtl,
            KeyAction::FsPageJumpBackSmall,
            KeyAction::FsPageJumpForwardSmall,
            KeyAction::FsPageJumpBackMedium,
            KeyAction::FsPageJumpForwardMedium,
            KeyAction::FsPageJumpBackLarge,
            KeyAction::FsPageJumpForwardLarge,
        ] {
            assert_eq!(action.context(), KeyContext::FsImage);
            assert_eq!(action.trigger(), KeyTrigger::Press);
        }
    }

    #[test]
    fn fullscreen_ai_and_post_filter_direct_actions_are_unassigned_image_commands() {
        let actions = [
            KeyAction::FsAiModelAuto,
            KeyAction::FsAiModelRealEsrganX4Plus,
            KeyAction::FsAiModelRealEsrganAnime6B,
            KeyAction::FsAiModelRealCugan4x,
            KeyAction::FsAiModelNmkdSiax4x,
            KeyAction::FsAiModelRealEsrGeneralV3,
            KeyAction::FsPostFilterNearest,
            KeyAction::FsPostFilterUpscaleSharp,
            KeyAction::FsPostFilterUpscaleAnime,
            KeyAction::FsPostFilterUpscalePixelArt,
            KeyAction::FsPostFilterCrtSimple,
            KeyAction::FsPostFilterCrtFull,
            KeyAction::FsPostFilterCrtArcade,
            KeyAction::FsPostFilterDither1bit,
            KeyAction::FsPostFilterGameBoy,
            KeyAction::FsPostFilterPc98,
            KeyAction::FsPostFilterGameGear,
            KeyAction::FsPostFilterFamicom,
            KeyAction::FsPostFilterMegaDrive,
            KeyAction::FsPostFilterMsx2Plus,
            KeyAction::FsPostFilterSfc,
            KeyAction::FsPostFilterComboFamicomCrt,
            KeyAction::FsPostFilterComboPc98Crt,
            KeyAction::FsPostFilterComboMsx2PlusCrt,
            KeyAction::FsPostFilterComboMegaDriveCrt,
            KeyAction::FsPostFilterComboSfcCrt,
            KeyAction::FsPostFilterSepia,
            KeyAction::FsPostFilterMonoNeutral,
            KeyAction::FsPostFilterMonoCool,
            KeyAction::FsPostFilterMonoWarm,
            KeyAction::FsPostFilterWarmTone,
            KeyAction::FsPostFilterCoolTone,
            KeyAction::FsPostFilterTealOrange,
            KeyAction::FsPostFilterKodakPortra,
            KeyAction::FsPostFilterFujiVelvia,
            KeyAction::FsPostFilterBleachBypass,
            KeyAction::FsPostFilterCrossProcess,
            KeyAction::FsPostFilterVintage,
            KeyAction::FsPostFilterFilmGrain,
            KeyAction::FsPostFilterVignette,
            KeyAction::FsPostFilterLightLeak,
            KeyAction::FsPostFilterSoftFocus,
            KeyAction::FsPostFilterHalftone,
            KeyAction::FsPostFilterOilPaint,
            KeyAction::FsPostFilterSketch,
            KeyAction::FsPostFilterPseudoColor4,
            KeyAction::FsPostFilterPseudoColorSkin,
            KeyAction::FsPostFilterSharpen,
        ];

        for action in actions {
            assert!(ALL_ACTIONS.contains(&action), "{action:?}");
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.context(), KeyContext::FsImage);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().is_empty(), "{action:?}");
            assert!(action.is_user_facing(), "{action:?}");
        }
    }

    #[test]
    fn fullscreen_vertical_resolver_uses_active_scope() {
        let keymap = Keymap::empty();
        let priority = [
            KeyAction::VideoVolumeUp,
            KeyAction::VideoVolumeDown,
            KeyAction::FsStackJumpPrev,
            KeyAction::FsStackJumpNext,
        ];
        let video_scopes = [
            KeyContext::Global,
            KeyContext::FsCommon,
            KeyContext::Rating,
            KeyContext::FsVideo,
        ];
        let image_scopes = [
            KeyContext::Global,
            KeyContext::FsCommon,
            KeyContext::Rating,
            KeyContext::FsImage,
        ];

        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::shift(KeyName::Up),
                &video_scopes,
                &priority,
            ),
            Some(KeyAction::VideoVolumeUp)
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::shift(KeyName::Up),
                &image_scopes,
                &priority,
            ),
            Some(KeyAction::FsStackJumpPrev)
        );
    }

    #[test]
    fn fullscreen_vertical_resolver_honors_overrides_per_scope() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsStackJumpNext = Ctrl+Alt+J
            [FsVideo]
            VideoVolumeDown = Ctrl+Alt+J
            "#,
        );
        assert!(keymap.warnings().is_empty());
        let priority = [
            KeyAction::VideoVolumeDown,
            KeyAction::FsStackJumpNext,
            KeyAction::VideoNextFile,
        ];
        let video_scopes = [
            KeyContext::Global,
            KeyContext::FsCommon,
            KeyContext::Rating,
            KeyContext::FsVideo,
        ];
        let image_scopes = [
            KeyContext::Global,
            KeyContext::FsCommon,
            KeyContext::Rating,
            KeyContext::FsImage,
        ];

        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::new(true, false, true, KeyName::J),
                &video_scopes,
                &priority,
            ),
            Some(KeyAction::VideoVolumeDown)
        );
        assert_eq!(
            keymap.resolve_first_action_for_chord(
                Chord::new(true, false, true, KeyName::J),
                &image_scopes,
                &priority,
            ),
            Some(KeyAction::FsStackJumpNext)
        );
    }

    #[test]
    fn parses_multiple_slots_and_replaces_defaults() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsSlideshow.1 = Ctrl+Alt+P
            FsSlideshow.2 = Ctrl+Alt+S
            "#,
        );
        assert!(keymap.warnings().is_empty());
        let chords = keymap.overrides.get(&KeyAction::FsSlideshow).unwrap();
        assert_eq!(chords.len(), 2);
        assert_eq!(chords[0], Chord::new(true, false, true, KeyName::P));
        assert_eq!(chords[1], Chord::new(true, false, true, KeyName::S));
    }

    #[test]
    fn action_names_ending_in_digits_do_not_conflict_with_slots() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsAdjustSlot1 = Ctrl+F1
            "#,
        );
        assert!(keymap.warnings().is_empty());
        assert_eq!(
            keymap.overrides.get(&KeyAction::FsAdjustSlot1).unwrap()[0],
            Chord::ctrl(KeyName::F1)
        );
    }

    #[test]
    fn legacy_fs_analysis_binding_is_dropped_after_rename() {
        // v2.0.0 改名: 旧 `FsAnalysis = Z` のカスタム割当は未知アクションとして無視され、
        // 新既定 (FsImageAnalysis=Shift+Z / FsZoomMode=Z) へ移行する (Z=ズーム衝突回避)。
        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsAnalysis = Z
            "#,
        );
        assert!(
            keymap
                .warnings()
                .iter()
                .any(|w| w.contains("unknown key action") && w.contains("FsAnalysis")),
            "旧 FsAnalysis は未知アクション警告になる"
        );
        // どのアクションにも override は付かない (= 全員新既定へ)。
        assert!(!keymap.overrides.contains_key(&KeyAction::FsImageAnalysis));
        assert!(!keymap.overrides.contains_key(&KeyAction::FsZoomMode));
    }

    #[test]
    fn scrub_zoom_defaults_policy_contexts_and_conflicts() {
        let actions = [
            (KeyAction::FsScrubZoomHold, KeyContext::FsImage),
            (KeyAction::EraseScrubZoomHold, KeyContext::Erase),
            (KeyAction::ConcealScrubZoomHold, KeyContext::Conceal),
            (KeyAction::CropScrubZoomHold, KeyContext::Crop),
            (KeyAction::TextScrubZoomHold, KeyContext::Text),
            (KeyAction::LaScrubZoomHold, KeyContext::LocalAdjust),
        ];
        for (action, scope) in actions {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(action.trigger(), KeyTrigger::KeyHold);
            assert_eq!(action.context(), scope);
            assert_eq!(action.binding_policy(), BindingPolicy::FullChord);
            let chord = Chord::ctrl(KeyName::Space);
            assert_eq!(
                action.default_chords().iter().collect::<Vec<_>>(),
                vec![chord]
            );
            assert_eq!(
                parse_chord_for_action(action, "Ctrl+Space"),
                Ok(Some(chord))
            );
            assert!(parse_chord_for_action(action, "Ctrl").is_err());
            let rebound = Keymap::from_ini_str(&format!(
                "[{}]\n{} = Ctrl+Space\n",
                scope.ini_name(),
                action.ini_name()
            ));
            assert!(rebound.warnings().is_empty(), "{:?}", rebound.warnings());
            assert!(rebound.binding_conflicts().is_empty());
            for other in KeyAction::all()
                .iter()
                .copied()
                .filter(|other| *other != action && actions_can_overlap(action, *other))
            {
                assert!(
                    !other.default_chords().iter().any(|c| c == chord),
                    "{other:?}"
                );
            }
        }
        for action in [
            KeyAction::FsZoomMode,
            KeyAction::EraseSpacePan,
            KeyAction::ErasePreviewHold,
            KeyAction::ConcealSpacePan,
            KeyAction::CropSpacePan,
            KeyAction::TextSpacePan,
            KeyAction::LaSpacePan,
        ] {
            assert_eq!(action.binding_policy(), BindingPolicy::SinglePlainKey);
            assert!(parse_chord_for_action(action, "Ctrl+Space").is_err());
        }
        let chord = KeyAction::FsSpaceCheck
            .default_chords()
            .iter()
            .next()
            .unwrap();
        assert!(!chord.matches_egui(egui::Key::Space, egui::Modifiers::CTRL));
    }

    #[cfg(windows)]
    #[test]
    fn scrub_zoom_modified_hold_uses_focused_physical_chord_and_stops_on_release() {
        use crate::key_input::{SyntheticKeyCommand, SyntheticModifiers, SyntheticNavigationKey};
        let _serial = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        crate::key_input::arm_test_synthetic_input(0xE006, egui::ViewportId::ROOT);
        let keymap = Keymap::from_ini_str(
            "[FsImage]\nFsScrubZoomHold = Ctrl+Tab\n[Erase]\nEraseSpacePan = Tab\n",
        );
        let now = std::time::Instant::now();
        crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            now,
            SyntheticNavigationKey::Tab,
            SyntheticModifiers {
                ctrl: true,
                ..Default::default()
            },
        ));
        crate::key_input::advance_test_synthetic_input(now);
        begin_key_pass(&ctx, egui::Key::Tab, egui::Modifiers::CTRL);
        let permit = crate::keyboard_input::focused_key_state_permit(&ctx).unwrap();
        assert!(keymap.key_held_action(&ctx, permit, KeyAction::FsScrubZoomHold));
        assert!(!keymap.key_held_action(&ctx, permit, KeyAction::EraseSpacePan));
        let later = now + std::time::Duration::from_millis(1);
        crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::up(
            later,
            SyntheticNavigationKey::Tab,
        ));
        crate::key_input::advance_test_synthetic_input(later);
        assert!(!keymap.key_held_action(&ctx, permit, KeyAction::FsScrubZoomHold));
        ctx.end_pass().drop_without_applying_deltas();
        crate::key_input::clear_test_synthetic_input();
    }

    #[test]
    fn zoom_and_analysis_default_chords_and_triggers() {
        assert_eq!(KeyAction::FsZoomMode.trigger(), KeyTrigger::KeyHold);
        assert_eq!(KeyAction::FsImageAnalysis.trigger(), KeyTrigger::Press);
        assert_eq!(
            KeyAction::FsZoomMode.default_chords().iter().next(),
            Some(Chord::key(KeyName::Z))
        );
        assert_eq!(
            KeyAction::FsImageAnalysis.default_chords().iter().next(),
            Some(Chord::shift(KeyName::Z))
        );
    }

    #[test]
    fn erase_preview_hold_defaults_display_and_policy_are_complete_and_nonconflicting() {
        for action in [KeyAction::ErasePreviewHold, KeyAction::ConcealPreviewHold] {
            let context = action.context();
            let keymap = Keymap::empty();
            let chord = Chord::key(KeyName::Tab);
            assert!(KeyAction::all().contains(&action));
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
            assert!(matches!(context, KeyContext::Erase | KeyContext::Conceal));
            assert_eq!(action.trigger(), KeyTrigger::KeyHold);
            assert_eq!(
                CommandSpec::from_action(action).binding_policy,
                BindingPolicy::SinglePlainKey
            );
            assert_eq!(
                action.default_chords().iter().collect::<Vec<_>>(),
                vec![chord]
            );
            assert!(action.is_user_facing());
            assert!(
                keymap
                    .command_display_rows_for_active_scopes(&[context], false)
                    .iter()
                    .any(|row| row.spec.action == action)
            );
            assert_eq!(
                keymap.chord_list_bracket_label("preview", action),
                "preview [Tab]"
            );
            for other in KeyAction::all()
                .iter()
                .copied()
                .filter(|other| *other != action && actions_can_overlap(action, *other))
            {
                assert!(
                    !other
                        .default_chords()
                        .iter()
                        .any(|candidate| candidate == chord),
                    "{other:?}"
                );
            }
            assert!(!actions_can_overlap(action, KeyAction::FsToggleMetadata));
            let rebound = Keymap::from_ini_str(&format!(
                "[{}]\n{} = U\n",
                context.ini_name(),
                action.ini_name()
            ));
            assert!(rebound.warnings().is_empty());
            assert_eq!(
                rebound.chord_list_bracket_label("preview", action),
                "preview [U]"
            );
            let disabled = Keymap::from_ini_str(&format!(
                "[{}]\n{} = none\n",
                context.ini_name(),
                action.ini_name()
            ));
            assert_eq!(
                disabled.chord_list_bracket_label("preview", action),
                "preview"
            );
            assert!(parse_chord_for_action(action, "Ctrl").is_err());
            assert!(parse_chord_for_action(action, "Ctrl+Tab").is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn erase_preview_release_evidence_does_not_treat_missing_return_latch_as_key_up() {
        use crate::key_input::{SyntheticKeyCommand, SyntheticNavigationKey};
        let _input = crate::key_input::lock_test_input();
        let ctx = egui::Context::default();
        crate::key_input::arm_test_synthetic_input(0xE005, egui::ViewportId::ROOT);
        let now = std::time::Instant::now();
        crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            now,
            SyntheticNavigationKey::Enter,
            Default::default(),
        ));
        crate::key_input::advance_test_synthetic_input(now);
        crate::key_input::set_test_return_key_state(egui::ViewportId::ROOT, false, false);
        begin_key_pass(&ctx, egui::Key::Enter, egui::Modifiers::NONE);
        let permit = crate::keyboard_input::focused_key_state_permit(&ctx).unwrap();
        for binding in ["Enter", "NumpadEnter"] {
            let keymap = Keymap::from_ini_str(&format!("[Erase]\nErasePreviewHold = {binding}\n"));
            assert!(!keymap.key_held_action(&ctx, permit, KeyAction::ErasePreviewHold));
            assert_eq!(
                keymap.key_hold_binding_released(&ctx, permit, KeyAction::ErasePreviewHold),
                Some(false)
            );
            let released_at = now + std::time::Duration::from_millis(1);
            crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::up(
                released_at,
                SyntheticNavigationKey::Enter,
            ));
            crate::key_input::advance_test_synthetic_input(released_at);
            assert_eq!(
                keymap.key_hold_binding_released(&ctx, permit, KeyAction::ErasePreviewHold),
                Some(true)
            );
            crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::down(
                released_at,
                SyntheticNavigationKey::Enter,
                Default::default(),
            ));
            crate::key_input::advance_test_synthetic_input(released_at);
            crate::key_input::set_test_return_key_state(egui::ViewportId::ROOT, false, false);
        }
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn crop_force_create_is_a_customizable_ctrl_modifier_hold() {
        let action = KeyAction::CropForceCreateHold;
        assert!(KeyAction::all().contains(&action));
        assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
        assert_eq!(action.context(), KeyContext::Crop);
        assert_eq!(action.trigger(), KeyTrigger::ModifierHold);
        assert_eq!(
            action.default_chords().iter().next(),
            Some(Chord::modifier(ModKind::Ctrl))
        );
        assert_eq!(
            BindingPolicy::for_trigger(action.trigger()),
            BindingPolicy::SingleModifier
        );

        let keymap = Keymap::default();
        let rows = keymap.command_display_rows_for_active_scopes(&[CommandScope::Crop], false);
        let row = rows
            .iter()
            .find(|row| row.spec.action == action)
            .expect("the crop shortcut help must include force-create");
        assert_eq!(row.shortcut_labels, vec!["Ctrl".to_owned()]);
        assert_eq!(row.spec.scope, CommandScope::Crop);

        let customized = Keymap::from_ini_str("[Crop]\nCropForceCreateHold = RightCtrl\n");
        assert!(customized.warnings().is_empty());
        let customized_row = customized
            .command_display_rows_for_active_scopes(&[CommandScope::Crop], false)
            .into_iter()
            .find(|row| row.spec.action == action)
            .expect("a customized force-create remains visible in crop help");
        assert_eq!(customized_row.shortcut_labels, vec!["右Ctrl".to_owned()]);

        let disabled = Keymap::from_ini_str("[Crop]\nCropForceCreateHold = none\n");
        assert!(
            disabled
                .command_display_rows_for_active_scopes(&[CommandScope::Crop], false)
                .iter()
                .all(|row| row.spec.action != action)
        );
        let disabled_row = disabled
            .command_display_rows_for_active_scopes(&[CommandScope::Crop], true)
            .into_iter()
            .find(|row| row.spec.action == action)
            .expect("settings inventory must retain a disabled force-create action");
        assert!(disabled_row.shortcut_labels.is_empty());
    }

    #[test]
    fn crop_pan_force_combination_uses_effective_bindings_and_rejects_extra_groups() {
        let keymap =
            Keymap::from_ini_str("[Crop]\nCropSpacePan = P\nCropForceCreateHold = Shift\n");
        assert!(keymap.warnings().is_empty());
        let pan = keymap.effective_chords(KeyAction::CropSpacePan);
        let force = keymap.effective_chords(KeyAction::CropForceCreateHold);
        let p_is_held = |key| key == KeyName::P;

        assert!(crop_pan_with_force_binding_held(
            pan.as_slice(),
            force.as_slice(),
            ModifierLevelSnapshot {
                shift: true,
                ..Default::default()
            },
            p_is_held,
        ));
        assert!(!crop_pan_with_force_binding_held(
            pan.as_slice(),
            force.as_slice(),
            ModifierLevelSnapshot {
                shift: true,
                alt: true,
                ..Default::default()
            },
            p_is_held,
        ));
        assert!(!crop_pan_with_force_binding_held(
            pan.as_slice(),
            &[],
            ModifierLevelSnapshot {
                shift: true,
                ..Default::default()
            },
            p_is_held,
        ));
        assert!(!crop_pan_with_force_binding_held(
            &[],
            force.as_slice(),
            ModifierLevelSnapshot {
                shift: true,
                ..Default::default()
            },
            p_is_held,
        ));

        let force_disabled = Keymap::from_ini_str("[Crop]\nCropForceCreateHold = none\n");
        assert!(force_disabled.warnings().is_empty());
        assert_eq!(
            force_disabled.effective_chords(KeyAction::CropSpacePan),
            vec![Chord::key(KeyName::Space)],
            "disabling force-create must not disable ordinary unmodified Space-pan"
        );
        assert!(
            force_disabled
                .effective_chords(KeyAction::CropForceCreateHold)
                .is_empty()
        );
    }

    #[test]
    fn crop_pan_force_combination_respects_right_only_modifier_scope() {
        let pan = [Chord::key(KeyName::Space)];
        let force = [Chord::modifier(ModKind::RightCtrl)];
        let space_is_held = |key| key == KeyName::Space;

        assert!(!crop_pan_with_force_binding_held(
            &pan,
            &force,
            ModifierLevelSnapshot {
                ctrl: true,
                right_ctrl: false,
                ..Default::default()
            },
            space_is_held,
        ));
        assert!(crop_pan_with_force_binding_held(
            &pan,
            &force,
            ModifierLevelSnapshot {
                ctrl: true,
                right_ctrl: true,
                ..Default::default()
            },
            space_is_held,
        ));
        assert!(!crop_pan_with_force_binding_held(
            &pan,
            &force,
            ModifierLevelSnapshot {
                ctrl: true,
                alt: true,
                right_ctrl: true,
                ..Default::default()
            },
            space_is_held,
        ));
    }

    #[test]
    fn navigator_uses_free_alt_n_image_fullscreen_chord() {
        let navigator = KeyAction::FsNavigatorToggle;
        let chord = Chord::alt(KeyName::N);
        assert_eq!(navigator.context(), KeyContext::FsImage);
        assert_eq!(navigator.trigger(), KeyTrigger::Press);
        assert_eq!(navigator.default_chords().iter().next(), Some(chord));
        assert!(
            KeyAction::all()
                .iter()
                .copied()
                .filter(|action| *action != navigator && action.context() == KeyContext::FsImage)
                .all(|action| !action
                    .default_chords()
                    .iter()
                    .any(|candidate| candidate == chord))
        );
    }

    #[test]
    fn page_turn_animation_toggle_is_unbound_image_fullscreen_press() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;
        let action = KeyAction::FsPageTurnAnimationToggle;
        assert_eq!(action.context(), KeyContext::FsImage);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(action.default_chords().iter().count(), 0);
        let keymap = Keymap::from_ini_str("[FsImage]\nFsPageTurnAnimationToggle = Ctrl+Shift+A\n");
        assert_eq!(keymap.effective_chords(action).iter().count(), 1);
        let ctx = egui::Context::default();
        let modifiers = egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        begin_key_pass(&ctx, egui::Key::A, modifiers);
        assert!(!Keymap::default().consume_action(&ctx, action));
        assert!(keymap.consume_action(&ctx, action));
        assert!(
            !keymap.consume_action(&ctx, action),
            "one press cannot toggle twice"
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn navigator_hold_uses_alt_modifier_hold_in_image_fullscreen() {
        let navigator_hold = KeyAction::FsNavigatorHold;
        assert_eq!(navigator_hold.context(), KeyContext::FsImage);
        assert_eq!(navigator_hold.trigger(), KeyTrigger::ModifierHold);
        assert_eq!(
            navigator_hold.default_chords().iter().next(),
            Some(Chord::modifier(ModKind::Alt))
        );
    }

    #[test]
    fn original_preview_hold_uses_right_ctrl_modifier_hold_in_image_fullscreen() {
        let original_preview = KeyAction::FsOriginalPreviewHold;
        assert_eq!(original_preview.context(), KeyContext::FsImage);
        assert_eq!(original_preview.trigger(), KeyTrigger::ModifierHold);
        assert_eq!(
            original_preview.default_chords().iter().next(),
            Some(Chord::modifier(ModKind::RightCtrl))
        );
    }

    #[test]
    fn modifier_kind_names_and_egui_fallback_cover_all_variants() {
        let cases = [
            (ModKind::Ctrl, "Ctrl", "Ctrl"),
            (ModKind::Shift, "Shift", "Shift"),
            (ModKind::Alt, "Alt", "Alt"),
            (ModKind::RightCtrl, "RightCtrl", "右Ctrl"),
            (ModKind::RightShift, "RightShift", "右Shift"),
            (ModKind::RightAlt, "RightAlt", "右Alt"),
        ];
        assert_eq!(ModKind::all().len(), cases.len());
        for (kind, settings, display) in cases {
            let chord = Chord::modifier(kind);
            assert_eq!(ModKind::parse(settings), Some(kind));
            assert_eq!(chord.modifier_kind(), Some(kind));
            assert_eq!(chord.settings_name(), settings);
            assert_eq!(chord.display_name(), display);
        }

        let ctrl = egui::Modifiers {
            ctrl: true,
            ..Default::default()
        };
        assert!(Chord::modifier(ModKind::Ctrl).matches_modifiers(ctrl));
        assert!(Chord::modifier(ModKind::RightCtrl).matches_modifiers(ctrl));
    }

    #[cfg(windows)]
    #[test]
    fn right_ctrl_modifier_maps_only_to_the_right_ctrl_vk() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LCONTROL, VK_RCONTROL};

        let chord = parse_chord("RightCtrl").unwrap();
        let kind = chord.modifier_kind().expect("modifier chord");
        assert_eq!(kind, ModKind::RightCtrl);
        assert_eq!(modifier_virtual_key(kind), VK_RCONTROL.0);
        assert_ne!(modifier_virtual_key(kind), VK_LCONTROL.0);
    }

    #[test]
    fn local_adjust_start_is_configurable_in_image_fullscreen_with_ctrl_g_default() {
        assert_eq!(KeyAction::FsLocalAdjustMode.context(), KeyContext::FsImage);
        assert_eq!(KeyAction::FsLocalAdjustMode.trigger(), KeyTrigger::Press);
        assert_eq!(
            KeyAction::FsLocalAdjustMode.default_chords().iter().next(),
            Some(Chord::ctrl(KeyName::G))
        );
        assert!(KeyAction::FsLocalAdjustMode.is_user_facing());
    }

    #[test]
    fn page_alone_actions_are_unbound_image_fullscreen_press_actions() {
        for action in [
            KeyAction::FsTogglePageAfterCoverAlone,
            KeyAction::FsToggleLastPageAlone,
        ] {
            assert_eq!(action.context(), KeyContext::FsImage);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(action.default_chords().iter().count(), 0);
            assert!(ALL_ACTIONS.contains(&action));
        }
    }

    #[test]
    fn script_1040_last_book_actions_are_unbound_image_only_single_press_actions() {
        let keymap =
            Keymap::from_ini_str("[FsImage]\nFsSiblingPrevLast = F16\nFsListOrderPrevLast = F17\n");
        for (action, key, description) in [
            (
                KeyAction::FsSiblingPrevLast,
                KeyName::F16,
                "前の兄弟フォルダを末尾から開く",
            ),
            (
                KeyAction::FsListOrderPrevLast,
                KeyName::F17,
                "一覧の表示順で前の本を末尾から開く",
            ),
        ] {
            assert!(ALL_ACTIONS.contains(&action));
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.description(), description);
            assert_eq!(action.context(), KeyContext::FsImage);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(
                action.press_multiplicity(),
                PressMultiplicity::SinglePerFrame
            );
            assert!(action.default_chords().is_empty());
            assert!(action.is_user_facing());
            assert_eq!(keymap.effective_chords(action), vec![Chord::key(key)]);
            assert!(!native_video_shortcut_action(action));
            assert!(!page_overview_action_allowed(action));
            assert!(
                keymap
                    .command_display_rows_for_active_scopes(FS_IMAGE_ACTIVE_SCOPES, false)
                    .iter()
                    .any(|row| row.spec.action == action && !row.shortcut_labels.is_empty())
            );
            for scopes in [FS_VIDEO_ACTIVE_SCOPES, FS_PAGE_OVERVIEW_ACTIVE_SCOPES] {
                assert!(
                    !keymap
                        .command_display_rows_for_active_scopes(scopes, false)
                        .iter()
                        .any(|row| row.spec.action == action)
                );
            }
            assert!(
                Keymap::default_reference_ini()
                    .contains(&format!("# {} = none ; {description}\n", action.ini_name()))
            );
            let disabled =
                Keymap::from_ini_str(&format!("[FsImage]\n{} = none\n", action.ini_name()));
            assert!(disabled.effective_chords(action).is_empty());
        }
    }

    #[test]
    fn press_multiplicity_selects_fullscreen_folder_navigation_physical_presses() {
        for action in [
            KeyAction::FsCtrlNavPrev,
            KeyAction::FsCtrlNavNext,
            KeyAction::FsListOrderPrev,
            KeyAction::FsListOrderNext,
            KeyAction::FsSiblingPrev,
            KeyAction::FsSiblingNext,
        ] {
            assert_eq!(
                action.press_multiplicity(),
                PressMultiplicity::EachPhysicalPress,
                "{action:?}"
            );
        }
        for action in [
            KeyAction::FsSlideshow,
            KeyAction::FsPageNext,
            KeyAction::FsFixedJumpNext,
            KeyAction::GridTreeFolderNext,
            KeyAction::GridDelete,
        ] {
            assert_eq!(
                action.press_multiplicity(),
                PressMultiplicity::SinglePerFrame,
                "{action:?}"
            );
        }
    }

    #[test]
    fn list_order_navigation_defaults_are_distinct_shared_press_actions() {
        let keymap = Keymap::empty();
        for (action, key) in [
            (KeyAction::FsListOrderPrev, KeyName::Up),
            (KeyAction::FsListOrderNext, KeyName::Down),
        ] {
            let chord = Chord::ctrl_shift(key);
            assert_eq!(action.context(), KeyContext::FsCommon);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(
                action.default_chords().iter().collect::<Vec<_>>(),
                vec![chord]
            );
            assert!(ALL_ACTIONS.contains(&action));
            for scopes in [FS_IMAGE_ACTIVE_SCOPES, FS_VIDEO_ACTIVE_SCOPES] {
                assert_eq!(
                    keymap.resolve_first_action_for_chord(chord, scopes, ALL_ACTIONS),
                    Some(action)
                );
            }
            assert_eq!(
                keymap.resolve_first_action_for_chord(chord, GRID_ACTIVE_SCOPES, ALL_ACTIONS),
                None
            );
            assert!(
                !KeyAction::FsCtrlNavPrev
                    .default_chords()
                    .iter()
                    .any(|c| c == chord)
            );
            assert!(
                !KeyAction::FsCtrlNavNext
                    .default_chords()
                    .iter()
                    .any(|c| c == chord)
            );
        }
        let keymap =
            Keymap::from_ini_str("[FsCommon]\nFsListOrderPrev = F16\nFsListOrderNext = F17\n");
        for (action, key) in [
            (KeyAction::FsListOrderPrev, KeyName::F16),
            (KeyAction::FsListOrderNext, KeyName::F17),
        ] {
            assert_eq!(
                keymap.resolve_first_action_for_chord(
                    Chord::key(key),
                    FS_VIDEO_ACTIVE_SCOPES,
                    ALL_ACTIONS
                ),
                Some(action)
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn list_order_navigation_counts_physical_presses_and_coalesces_repeat_like_ctrl_nav() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        for (repeats, expected) in [(vec![false, false, true], 2), (vec![true, true], 1)] {
            ctx.begin_pass(Default::default());
            cache_test_keyboard_owner(&ctx);
            crate::key_input::set_test_frame(
                repeats
                    .iter()
                    .map(|&repeat| {
                        let mut edge = ctrl_down_edge(repeat);
                        edge.shift = true;
                        edge
                    })
                    .collect(),
            );
            assert_eq!(
                keymap.consume_action_press_count(&ctx, KeyAction::FsListOrderNext),
                expected
            );
            assert_eq!(
                keymap.consume_action_press_count(&ctx, KeyAction::FsCtrlNavNext),
                0
            );
            crate::key_input::set_test_frame(repeats.into_iter().map(ctrl_down_edge).collect());
            assert_eq!(
                keymap.consume_action_press_count(&ctx, KeyAction::FsCtrlNavNext),
                expected,
                "ListOrder and Ctrl navigation share the same physical-press/repeat policy"
            );
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[cfg(windows)]
    #[test]
    fn counted_action_consumes_two_same_frame_physical_presses() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame(vec![ctrl_down_edge(false), ctrl_down_edge(false)]);

        assert_eq!(
            keymap.consume_action_press_count(&ctx, KeyAction::FsCtrlNavNext),
            2
        );
        assert!(!crate::key_input::pressed_key_down(
            ctx.viewport_id(),
            |edge| edge.virtual_key == 0x28
        ));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn counted_action_consumes_three_same_frame_physical_presses() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame(vec![
            ctrl_down_edge(false),
            ctrl_down_edge(false),
            ctrl_down_edge(false),
        ]);

        assert_eq!(
            keymap.consume_action_press_count(&ctx, KeyAction::FsCtrlNavNext),
            3
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn counted_action_coalesces_same_frame_auto_repeats() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame(vec![
            ctrl_down_edge(false),
            ctrl_down_edge(true),
            ctrl_down_edge(true),
        ]);

        assert_eq!(
            keymap.consume_action_press_count(&ctx, KeyAction::FsCtrlNavNext),
            1
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    fn page_turn_keymap_for_test() -> Keymap {
        let mut keymap = Keymap::empty();
        keymap.set_override_for_test(KeyAction::FsPageNext, vec![Chord::key(KeyName::Right)]);
        keymap
    }

    #[cfg(windows)]
    #[test]
    fn page_turn_egui_operation_id_survives_repeat_normalization_on_replay() {
        struct ReplayedPress;
        impl egui::Plugin for ReplayedPress {
            fn debug_name(&self) -> &'static str {
                "replayed_page_press"
            }
            fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
                input.events.push(egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    physical_key: Some(egui::Key::ArrowRight),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        let _serial = crate::key_input::lock_test_input();
        let keymap = page_turn_keymap_for_test();
        let ctx = egui::Context::default();
        ctx.add_plugin(ReplayedPress);
        crate::key_input::install_operation_input_plugin(&ctx);
        let mut identities = Vec::new();
        ctx.run_ui(Default::default(), |ui| {
            let ctx = &ui.ctx().clone();
            cache_test_keyboard_owner(ctx);
            let result = keymap.consume_page_turn_action(ctx, None, KeyAction::FsPageNext);
            let input = match result {
                PageTurnConsumeResult::Trigger(input) if ctx.current_pass_index() == 0 => input,
                PageTurnConsumeResult::DroppedReleasedRepeat(input)
                    if ctx.current_pass_index() > 0 =>
                {
                    input
                }
                unexpected => panic!("unexpected replay result: {unexpected:?}"),
            };
            // The OFF plugin performs no eager observation. The actual
            // matched fallback consumer creates generic provenance lazily.
            let snapshot = crate::key_input::egui_operation_key_edges(ctx, ctx.viewport_id());
            assert_eq!(input.operation_id, snapshot[0].operation_id());
            identities.push(input.operation_id);
            if ctx.current_pass_index() == 0 {
                ctx.request_discard("page turn id replay");
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(identities.len(), 2);
        assert_eq!(identities[0], identities[1]);
    }

    #[cfg(windows)]
    fn arm_held_right_for_test(viewport: egui::ViewportId) {
        let now = std::time::Instant::now();
        crate::key_input::arm_test_synthetic_input(1, viewport);
        crate::key_input::enqueue_test_synthetic_command(
            crate::key_input::SyntheticKeyCommand::down(
                now,
                crate::key_input::SyntheticNavigationKey::Right,
                crate::key_input::SyntheticModifiers::default(),
            ),
        );
        crate::key_input::advance_test_synthetic_input(now);
    }

    #[cfg(windows)]
    fn focused_level_permit(
        viewport: egui::ViewportId,
    ) -> crate::keyboard_input::FocusedKeyStatePermit {
        crate::keyboard_input::focused_key_state_permit_for_viewport(viewport, true).unwrap()
    }

    #[cfg(windows)]
    fn begin_unfocused_pass(ctx: &egui::Context, viewport: egui::ViewportId) {
        let mut input = egui::RawInput {
            viewport_id: viewport,
            ..Default::default()
        };
        input.viewports.insert(
            viewport,
            egui::ViewportInfo {
                focused: Some(false),
                ..Default::default()
            },
        );
        ctx.begin_pass(input);
    }

    #[cfg(windows)]
    #[test]
    fn page_turn_initial_press_survives_focus_loss_after_routing() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let _clear_synthetic = ClearTestSyntheticInput;
        let keymap = page_turn_keymap_for_test();
        let ctx = egui::Context::default();
        let viewport = egui::ViewportId::ROOT;
        begin_unfocused_pass(&ctx, viewport);
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame_for_viewport(
            viewport,
            vec![right_edge(false, true), right_edge(false, false)],
        );

        assert_eq!(
            keymap.consume_page_turn_action(&ctx, None, KeyAction::FsPageNext),
            PageTurnConsumeResult::Trigger(PageTurnKeyInput {
                operation_id: crate::key_input::native_operation_key_edges(viewport)[0]
                    .operation_id,
                kind: PageTurnPressKind::InitialPress,
                chord: Chord::key(KeyName::Right),
                still_held: false,
                viewport,
            })
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn page_turn_auto_repeat_without_focused_level_permit_is_dropped() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let _clear_synthetic = ClearTestSyntheticInput;
        let keymap = page_turn_keymap_for_test();
        let ctx = egui::Context::default();
        let viewport = egui::ViewportId::ROOT;
        begin_unfocused_pass(&ctx, viewport);
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame_for_viewport(viewport, vec![right_edge(true, true)]);

        assert_eq!(
            keymap.consume_page_turn_action(&ctx, None, KeyAction::FsPageNext),
            PageTurnConsumeResult::DroppedReleasedRepeat(PageTurnKeyInput {
                operation_id: crate::key_input::native_operation_key_edges(viewport)[0]
                    .operation_id,
                kind: PageTurnPressKind::AutoRepeat,
                chord: Chord::key(KeyName::Right),
                still_held: false,
                viewport,
            })
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn page_turn_edge_from_sibling_viewport_is_no_match() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let _clear_synthetic = ClearTestSyntheticInput;
        let keymap = page_turn_keymap_for_test();
        let ctx = egui::Context::default();
        let viewport = egui::ViewportId::ROOT;
        let sibling = egui::ViewportId::from_hash_of(10_u64);
        begin_unfocused_pass(&ctx, viewport);
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame_for_viewport(sibling, vec![right_edge(false, true)]);
        crate::key_input::add_test_frame_active_viewport(viewport);

        assert_eq!(
            keymap.consume_page_turn_action(&ctx, None, KeyAction::FsPageNext),
            PageTurnConsumeResult::NoMatch
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn page_turn_consume_reports_first_press_with_owning_viewport() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let _clear_synthetic = ClearTestSyntheticInput;
        let keymap = page_turn_keymap_for_test();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        cache_test_keyboard_owner(&ctx);
        let viewport = ctx.viewport_id();
        arm_held_right_for_test(viewport);
        crate::key_input::set_test_frame(vec![right_edge(false, true)]);

        assert_eq!(
            keymap.consume_page_turn_action(
                &ctx,
                Some(focused_level_permit(viewport)),
                KeyAction::FsPageNext,
            ),
            PageTurnConsumeResult::Trigger(PageTurnKeyInput {
                operation_id: crate::key_input::native_operation_key_edges(viewport)[0]
                    .operation_id,
                kind: PageTurnPressKind::InitialPress,
                chord: Chord::key(KeyName::Right),
                still_held: true,
                viewport,
            })
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn page_turn_consume_promotes_repeat_while_chord_is_held() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let _clear_synthetic = ClearTestSyntheticInput;
        let keymap = page_turn_keymap_for_test();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        cache_test_keyboard_owner(&ctx);
        let viewport = ctx.viewport_id();
        arm_held_right_for_test(viewport);
        crate::key_input::set_test_frame(vec![right_edge(true, true)]);

        assert_eq!(
            keymap.consume_page_turn_action(
                &ctx,
                Some(focused_level_permit(viewport)),
                KeyAction::FsPageNext,
            ),
            PageTurnConsumeResult::Trigger(PageTurnKeyInput {
                operation_id: crate::key_input::native_operation_key_edges(viewport)[0]
                    .operation_id,
                kind: PageTurnPressKind::AutoRepeat,
                chord: Chord::key(KeyName::Right),
                still_held: true,
                viewport,
            })
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn page_turn_consume_drops_repeat_released_in_the_same_frame() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let _clear_synthetic = ClearTestSyntheticInput;
        let keymap = page_turn_keymap_for_test();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        cache_test_keyboard_owner(&ctx);
        let viewport = ctx.viewport_id();
        crate::key_input::arm_test_synthetic_input(1, viewport);
        crate::key_input::set_test_frame(vec![right_edge(true, true), right_edge(false, false)]);

        assert_eq!(
            keymap.consume_page_turn_action(
                &ctx,
                Some(focused_level_permit(viewport)),
                KeyAction::FsPageNext,
            ),
            PageTurnConsumeResult::DroppedReleasedRepeat(PageTurnKeyInput {
                operation_id: crate::key_input::native_operation_key_edges(viewport)[0]
                    .operation_id,
                kind: PageTurnPressKind::AutoRepeat,
                chord: Chord::key(KeyName::Right),
                still_held: false,
                viewport,
            })
        );
        assert!(!crate::key_input::pressed_key_down(viewport, |_| true));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn page_turn_consume_keeps_same_frame_tap_as_one_navigation() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let _clear_synthetic = ClearTestSyntheticInput;
        let keymap = page_turn_keymap_for_test();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        cache_test_keyboard_owner(&ctx);
        let viewport = ctx.viewport_id();
        crate::key_input::arm_test_synthetic_input(1, viewport);
        crate::key_input::set_test_frame(vec![right_edge(false, true), right_edge(false, false)]);

        assert_eq!(
            keymap.consume_page_turn_action(
                &ctx,
                Some(focused_level_permit(viewport)),
                KeyAction::FsPageNext,
            ),
            PageTurnConsumeResult::Trigger(PageTurnKeyInput {
                operation_id: crate::key_input::native_operation_key_edges(viewport)[0]
                    .operation_id,
                kind: PageTurnPressKind::InitialPress,
                chord: Chord::key(KeyName::Right),
                still_held: false,
                viewport,
            })
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn no_repeat_action_does_not_retrigger_from_repeat_edges() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame(vec![tab_edge(false), tab_edge(true), tab_edge(true)]);

        assert!(keymap.consume_action_no_repeat(&ctx, KeyAction::FsToggleMetadata));
        assert!(!keymap.consume_action_no_repeat(&ctx, KeyAction::FsToggleMetadata));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn single_dispatch_action_stays_once_with_two_same_frame_presses() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        ctx.begin_pass(Default::default());
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame(vec![
            plain_key_edge(0x53, 0x1f),
            plain_key_edge(0x53, 0x1f),
        ]);

        assert_eq!(
            keymap.consume_action_press_count(&ctx, KeyAction::FsSlideshow),
            1
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn invalid_trigger_pattern_is_ignored() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsLoupeHold = M
            "#,
        );
        assert!(!keymap.warnings().is_empty());
        assert!(!keymap.overrides.contains_key(&KeyAction::FsLoupeHold));
    }

    #[test]
    fn exact_consume_does_not_match_shifted_plain_key() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsSlideshow = S
            "#,
        );
        let ctx = egui::Context::default();
        begin_key_pass(&ctx, egui::Key::S, egui::Modifiers::SHIFT);
        assert!(!keymap.consume_action(&ctx, KeyAction::FsSlideshow));
        let remaining = ctx.input(|i| {
            i.events
                .iter()
                .filter(|event| matches!(event, egui::Event::Key { .. }))
                .count()
        });
        assert_eq!(remaining, 1);
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn consume_action_keeps_egui_event_when_keyboard_is_owned_without_win32_frame() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;

        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        let text_id = egui::Id::unique("keymap_owned_fallback_text");
        let mut text = String::new();
        ctx.run_ui(Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id(text_id))
                    .request_focus();
            });
        })
        .drop_without_applying_deltas();

        begin_key_pass(&ctx, egui::Key::T, egui::Modifiers::NONE);
        assert!(ctx.egui_wants_keyboard_input());
        assert!(!keymap.consume_action(&ctx, KeyAction::FsPostFilterNext));
        assert_eq!(
            ctx.input(|input| input
                .events
                .iter()
                .filter(|event| matches!(event, egui::Event::Key { .. }))
                .count()),
            1
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn consume_action_keeps_win32_and_egui_input_when_keyboard_is_owned() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        let text_id = egui::Id::unique("keymap_owned_win32_text");
        let mut text = String::new();
        ctx.run_ui(Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id(text_id))
                    .request_focus();
            });
        })
        .drop_without_applying_deltas();

        begin_key_pass(&ctx, egui::Key::T, egui::Modifiers::NONE);
        crate::key_input::set_test_frame(vec![plain_key_edge(0x54, 0x14)]);
        assert!(ctx.egui_wants_keyboard_input());
        assert!(keymap.diagnostic_peek_action_press(&ctx, KeyAction::FsPostFilterNext));
        assert!(!keymap.consume_action(&ctx, KeyAction::FsPostFilterNext));
        assert_eq!(
            ctx.input(|input| input
                .events
                .iter()
                .filter(|event| matches!(event, egui::Event::Key { .. }))
                .count()),
            1
        );
        assert!(crate::key_input::pressed_key_down(
            ctx.viewport_id(),
            |edge| edge.virtual_key == 0x54
        ));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn diagnostic_snapshot_exposes_cross_viewport_z_without_consuming_it() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        let sibling = egui::ViewportId::from_hash_of(53_u64);
        begin_key_pass(&ctx, egui::Key::Z, egui::Modifiers::NONE);
        let root_other = plain_key_edge(0x59, 0x15);
        let mut sibling_z = plain_key_edge(0x5A, 0x2C);
        sibling_z.source_viewport = sibling;
        crate::key_input::set_test_routed_frame(vec![root_other, sibling_z]);

        let snapshot = keymap.diagnostic_chord_press_snapshot(&ctx, Chord::key(KeyName::Z));
        assert!(snapshot.frame_active);
        assert!(snapshot.frame_had_key_down);
        assert!(!snapshot.win32_viewport_key_down);
        assert_eq!(snapshot.win32_any_key_down_source, Some(sibling));
        assert!(snapshot.egui_key_down);
        assert!(snapshot.egui_chord_down);
        assert!(!snapshot.result);
        assert!(!keymap.diagnostic_peek_action_press(&ctx, KeyAction::VideoToggleAudioMode));
        assert!(crate::key_input::consume_key_down(sibling, true, |edge| {
            edge.virtual_key == 0x5A
        }));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn consume_action_still_consumes_egui_event_without_keyboard_owner() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;

        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        begin_key_pass(&ctx, egui::Key::T, egui::Modifiers::NONE);

        assert!(!ctx.egui_wants_keyboard_input());
        assert!(keymap.consume_action(&ctx, KeyAction::FsPostFilterNext));
        assert!(ctx.input(|input| {
            input
                .events
                .iter()
                .all(|event| !matches!(event, egui::Event::Key { .. }))
        }));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn pressed_action_ignores_egui_event_when_keyboard_is_owned_without_win32_frame() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;

        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        let text_id = egui::Id::unique("keymap_owned_pressed_text");
        let mut text = String::new();
        ctx.run_ui(Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id(text_id))
                    .request_focus();
            });
        })
        .drop_without_applying_deltas();

        begin_key_pass(&ctx, egui::Key::T, egui::Modifiers::NONE);
        assert!(ctx.egui_wants_keyboard_input());
        assert!(!keymap.pressed_action(&ctx, KeyAction::FsPostFilterNext));
        assert_eq!(
            ctx.input(|input| input
                .events
                .iter()
                .filter(|event| matches!(event, egui::Event::Key { .. }))
                .count()),
            1
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn key_hold_edges_keep_egui_event_when_keyboard_is_owned_without_win32_frame() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;

        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        let text_id = egui::Id::unique("keymap_owned_hold_text");
        let mut text = String::new();
        ctx.run_ui(Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id(text_id))
                    .request_focus();
            });
        })
        .drop_without_applying_deltas();

        begin_key_pass(&ctx, egui::Key::Z, egui::Modifiers::NONE);
        assert!(ctx.egui_wants_keyboard_input());
        assert_eq!(
            keymap.take_key_hold_edges(&ctx, KeyAction::FsZoomMode),
            (false, false)
        );
        assert_eq!(
            ctx.input(|input| input
                .events
                .iter()
                .filter(|event| matches!(event, egui::Event::Key { .. }))
                .count()),
            1
        );
        ctx.end_pass().drop_without_applying_deltas();
    }
    #[cfg(windows)]
    #[test]
    fn no_repeat_tab_claims_win32_and_egui_events_without_focus_traversal_leak() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput {
            events: vec![
                key_event(egui::Key::Tab, egui::Modifiers::NONE),
                egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        });
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame(vec![tab_edge(false), tab_edge(true)]);

        assert!(keymap.consume_action_no_repeat(&ctx, KeyAction::FsToggleMetadata));
        assert!(ctx.input(|i| {
            i.events
                .iter()
                .all(|event| !matches!(event, egui::Event::Key { .. }))
        }));
        assert!(!keymap.consume_action_no_repeat(&ctx, KeyAction::FsToggleMetadata));
        draw_test_focusable(&ctx, "tab_claim_surface");
        ctx.end_pass().drop_without_applying_deltas();
        assert!(!ctx.egui_wants_keyboard_input());

        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: true,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        });
        cache_test_keyboard_owner(&ctx);
        crate::key_input::set_test_frame(vec![tab_edge(true)]);
        assert!(!keymap.consume_action_no_repeat(&ctx, KeyAction::FsToggleMetadata));
        assert!(ctx.input(|i| {
            i.events
                .iter()
                .all(|event| !matches!(event, egui::Event::Key { .. }))
        }));
        draw_test_focusable(&ctx, "tab_repeat_claim_surface");
        ctx.end_pass().drop_without_applying_deltas();
        assert!(!ctx.egui_wants_keyboard_input());
    }

    #[cfg(windows)]
    #[test]
    fn tab_does_not_block_following_metadata_rating_or_navigation_shortcuts() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        crate::egui_focus_policy::install_tab_shortcut_focus_policy(&ctx);

        begin_key_pass(&ctx, egui::Key::Tab, egui::Modifiers::NONE);
        crate::key_input::set_test_frame(vec![tab_edge(false)]);
        assert!(keymap.consume_action_no_repeat(&ctx, KeyAction::FsToggleMetadata));
        draw_test_focusable(&ctx, "tab_then_shortcuts_surface");
        ctx.end_pass().drop_without_applying_deltas();
        assert!(!ctx.egui_wants_keyboard_input());

        begin_key_pass(&ctx, egui::Key::I, egui::Modifiers::NONE);
        crate::key_input::set_test_frame(vec![plain_key_edge(0x49, 0x17)]);
        assert!(keymap.consume_action_no_repeat(&ctx, KeyAction::FsToggleMetadata));
        ctx.end_pass().drop_without_applying_deltas();

        begin_key_pass(&ctx, egui::Key::F2, egui::Modifiers::NONE);
        crate::key_input::set_test_frame(vec![plain_key_edge(0x71, 0x3c)]);
        assert_eq!(
            keymap.consume_rating_action(&ctx, RatingTargetFamily::Item),
            Some(RatingEdit::Assign(2))
        );
        ctx.end_pass().drop_without_applying_deltas();

        begin_key_pass(&ctx, egui::Key::Home, egui::Modifiers::NONE);
        crate::key_input::set_test_frame(vec![plain_key_edge(0x24, 0x47)]);
        assert!(keymap.consume_action(&ctx, KeyAction::FsJumpFirst));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn tab_reassigned_to_another_action_survives_focus_traversal_policy() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsSlideshow = Tab
            "#,
        );
        let ctx = egui::Context::default();
        crate::egui_focus_policy::install_tab_shortcut_focus_policy(&ctx);
        begin_key_pass(&ctx, egui::Key::Tab, egui::Modifiers::NONE);
        crate::key_input::set_test_frame(vec![tab_edge(false)]);

        assert_eq!(
            ctx.input(|input| input
                .events
                .iter()
                .filter(|event| matches!(event, egui::Event::Key { .. }))
                .count()),
            1
        );
        assert!(keymap.consume_action(&ctx, KeyAction::FsSlideshow));
        draw_test_focusable(&ctx, "reassigned_tab_surface");
        ctx.end_pass().drop_without_applying_deltas();
        assert!(!ctx.egui_wants_keyboard_input());
    }

    #[cfg(windows)]
    #[test]
    fn focused_text_edit_keeps_tab_from_keymap_and_focus_on_current_field() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        crate::egui_focus_policy::install_tab_shortcut_focus_policy(&ctx);
        let first_id = egui::Id::unique("keymap_tab_first_text");
        let second_id = egui::Id::unique("keymap_tab_second_text");
        let mut first = String::new();
        let mut second = String::new();
        ctx.run_ui(Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let first_response = ui.add(egui::TextEdit::singleline(&mut first).id(first_id));
                let _ = ui.add(egui::TextEdit::singleline(&mut second).id(second_id));
                first_response.request_focus();
            });
        })
        .drop_without_applying_deltas();
        ctx.run_ui(
            egui::RawInput {
                events: vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
                ..Default::default()
            },
            |root_ui| {
                // The focus-policy plugin runs at the real Ui begin-pass boundary.
                cache_test_keyboard_owner(&ctx);
                crate::key_input::set_test_frame(vec![tab_edge(false)]);
                assert!(ctx.egui_wants_keyboard_input());
                assert!(!keymap.consume_action_no_repeat(&ctx, KeyAction::FsToggleMetadata));
                assert_eq!(
                    ctx.input(|i| i
                        .events
                        .iter()
                        .filter(|event| matches!(event, egui::Event::Key { .. }))
                        .count()),
                    1
                );
                assert!(crate::key_input::pressed_key_down(
                    ctx.viewport_id(),
                    |edge| edge.virtual_key == 0x09
                ));
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let _ = ui.add(egui::TextEdit::singleline(&mut first).id(first_id));
                    let _ = ui.add(egui::TextEdit::singleline(&mut second).id(second_id));
                });
            },
        )
        .drop_without_applying_deltas();
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(first_id));
    }

    #[cfg(windows)]
    #[test]
    fn focused_non_text_modal_widget_still_blocks_application_tab_shortcut() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        crate::egui_focus_policy::install_tab_shortcut_focus_policy(&ctx);
        let focused_id = egui::Id::unique("modal_focus_surface");
        ctx.run_ui(Default::default(), |root_ui| {
            egui::CentralPanel::default().show(root_ui, |ui| {
                let rect = egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(32.0, 32.0));
                ui.interact(rect, focused_id, egui::Sense::click_and_drag())
                    .request_focus();
            });
        })
        .drop_without_applying_deltas();
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(focused_id));
        ctx.run_ui(
            egui::RawInput {
                events: vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
                ..Default::default()
            },
            |root_ui| {
                cache_test_keyboard_owner(&ctx);
                crate::key_input::set_test_frame(vec![tab_edge(false)]);

                assert!(ctx.egui_wants_keyboard_input());
                assert!(!keymap.consume_action_no_repeat(&ctx, KeyAction::FsToggleMetadata));
                assert_eq!(
                    ctx.input(|input| input
                        .events
                        .iter()
                        .filter(|event| matches!(event, egui::Event::Key { .. }))
                        .count()),
                    1
                );
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let rect = egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(32.0, 32.0));
                    let _ = ui.interact(rect, focused_id, egui::Sense::click_and_drag());
                });
            },
        )
        .drop_without_applying_deltas();
        assert!(ctx.egui_wants_keyboard_input());
    }

    #[test]
    fn rating_step_table_and_action_catalog() {
        let expected_up = [Some(4), Some(2), Some(3), Some(4), Some(5), None];
        let expected_down = [Some(2), None, Some(1), Some(2), Some(3), Some(4)];
        for current in 0..=5 {
            assert_eq!(
                step_rating(current, RatingStepDirection::Up),
                expected_up[current as usize]
            );
            assert_eq!(
                step_rating(current, RatingStepDirection::Down),
                expected_down[current as usize]
            );
        }
        for action in [
            KeyAction::RatingItemStepUp,
            KeyAction::RatingItemStepDown,
            KeyAction::RatingContainerStepUp,
            KeyAction::RatingContainerStepDown,
        ] {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(action.context(), KeyContext::Rating);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().is_empty());
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
        }
    }

    fn book_preferred_rating_actions() -> [KeyAction; 8] {
        [
            KeyAction::RatingBookPreferred1,
            KeyAction::RatingBookPreferred2,
            KeyAction::RatingBookPreferred3,
            KeyAction::RatingBookPreferred4,
            KeyAction::RatingBookPreferred5,
            KeyAction::RatingBookPreferredClear,
            KeyAction::RatingBookPreferredStepUp,
            KeyAction::RatingBookPreferredStepDown,
        ]
    }

    #[test]
    fn book_preferred_rating_catalog_and_ini_settings_roundtrip() {
        let mut ini = String::from("[Rating]\n");
        for (offset, action) in book_preferred_rating_actions().into_iter().enumerate() {
            assert_eq!(
                KeyAction::all()
                    .iter()
                    .filter(|candidate| **candidate == action)
                    .count(),
                1
            );
            assert_eq!(action.context(), KeyContext::Rating);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().is_empty());
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
            assert!(action.description().ends_with("（本を優先）"));
            assert!(!action.description().contains(' '));
            assert!(Keymap::default_reference_ini().contains(&format!(
                "# {} = none ; {}\n",
                action.ini_name(),
                action.description()
            )));
            ini.push_str(&format!("{} = F{}\n", action.ini_name(), offset + 13));
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keymap.ini");
        std::fs::write(&path, ini).unwrap();
        let parsed = Keymap::load_from_file(&path);
        assert!(parsed.warnings().is_empty(), "{:?}", parsed.warnings());
        let settings = KeymapSettings::from_keymap(&parsed);
        assert_eq!(settings.overrides.len(), 8);
        let encoded = serde_json::to_string(&settings).unwrap();
        let restored = Keymap::from_settings(&serde_json::from_str(&encoded).unwrap());
        for (offset, action) in book_preferred_rating_actions().into_iter().enumerate() {
            let expected = vec![Chord::key(
                [
                    KeyName::F13,
                    KeyName::F14,
                    KeyName::F15,
                    KeyName::F16,
                    KeyName::F17,
                    KeyName::F18,
                    KeyName::F19,
                    KeyName::F20,
                ][offset],
            )];
            assert_eq!(parsed.effective_chords(action), expected);
            assert_eq!(restored.effective_chords(action), expected);
        }
    }

    #[test]
    fn rating_existing_defaults_are_unchanged_with_book_preferred_actions() {
        let keymap = Keymap::empty();
        for (family, shifted) in [
            (RatingTargetFamily::Item, false),
            (RatingTargetFamily::Container, true),
        ] {
            for ((action, _), key) in rating_actions(family).iter().zip([
                KeyName::F1,
                KeyName::F2,
                KeyName::F3,
                KeyName::F4,
                KeyName::F5,
                KeyName::F6,
            ]) {
                assert_eq!(
                    keymap.effective_chords(*action),
                    vec![if shifted {
                        Chord::shift(key)
                    } else {
                        Chord::key(key)
                    }]
                );
            }
            for (action, _) in rating_step_actions(family) {
                assert!(keymap.effective_chords(action).is_empty());
            }
        }
        for action in book_preferred_rating_actions() {
            assert!(keymap.effective_chords(action).is_empty());
        }
    }

    #[test]
    fn book_preferred_rating_consume_respects_family_and_exact_modifiers() {
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::from_ini_str(
            "[Rating]\nRatingBookPreferred1 = Ctrl+F13\nRatingBookPreferred2 = Ctrl+F14\n\
             RatingBookPreferred3 = Ctrl+F15\nRatingBookPreferred4 = Ctrl+F16\n\
             RatingBookPreferred5 = Ctrl+F17\nRatingBookPreferredClear = Ctrl+F18\n\
             RatingBookPreferredStepUp = Ctrl+F19\nRatingBookPreferredStepDown = Ctrl+F20\n",
        );
        let ctx = egui::Context::default();
        for (key, edit) in [
            (egui::Key::F13, RatingEdit::Assign(1)),
            (egui::Key::F14, RatingEdit::Assign(2)),
            (egui::Key::F15, RatingEdit::Assign(3)),
            (egui::Key::F16, RatingEdit::Assign(4)),
            (egui::Key::F17, RatingEdit::Assign(5)),
            (egui::Key::F18, RatingEdit::Assign(0)),
            (egui::Key::F19, RatingEdit::Step(RatingStepDirection::Up)),
            (egui::Key::F20, RatingEdit::Step(RatingStepDirection::Down)),
        ] {
            begin_key_pass(&ctx, key, egui::Modifiers::NONE);
            assert_eq!(
                keymap.consume_rating_action(&ctx, RatingTargetFamily::BookPreferred),
                None
            );
            ctx.end_pass().drop_without_applying_deltas();
            begin_key_pass(&ctx, key, egui::Modifiers::CTRL);
            assert_eq!(
                keymap.consume_rating_action(&ctx, RatingTargetFamily::Container),
                None
            );
            assert_eq!(
                keymap.consume_rating_action(&ctx, RatingTargetFamily::Item),
                None
            );
            assert_eq!(
                keymap.consume_rating_action(&ctx, RatingTargetFamily::BookPreferred),
                Some(edit)
            );
            assert_eq!(
                keymap.consume_rating_action(&ctx, RatingTargetFamily::BookPreferred),
                None
            );
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[cfg(windows)]
    #[test]
    fn book_preferred_rating_native_family_priority_and_forwarding() {
        let _guard = crate::key_input::lock_test_input();
        let mut event = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key: 0x7c, // F13
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        let keymap = Keymap::from_ini_str(
            "[Rating]\nRatingBookPreferred3 = F13\nRatingBookPreferredStepDown = F14\n",
        );
        keymap.install_global_native_video_shortcuts();
        assert!(native_video_fullscreen_shortcut_key(&event));
        assert_eq!(
            keymap.native_video_rating_action(&event),
            Some(RatingKey {
                family: RatingTargetFamily::BookPreferred,
                edit: RatingEdit::Assign(3),
            })
        );
        event.virtual_key = 0x7d; // F14
        assert!(native_video_fullscreen_shortcut_key(&event));
        assert_eq!(
            keymap.native_video_rating_action(&event),
            Some(RatingKey {
                family: RatingTargetFamily::BookPreferred,
                edit: RatingEdit::Step(RatingStepDirection::Down),
            })
        );
        event.repeat = true;
        assert_eq!(keymap.native_video_rating_action(&event), None);
        event.repeat = false;
        event.virtual_key = 0x7c;
        for (ini, family) in [
            (
                "[Rating]\nRatingContainer2 = F13\nRatingItem2 = F13\nRatingBookPreferred2 = F13\n",
                RatingTargetFamily::Container,
            ),
            (
                "[Rating]\nRatingItem2 = F13\nRatingBookPreferred2 = F13\n",
                RatingTargetFamily::Item,
            ),
        ] {
            let keymap = Keymap::from_ini_str(ini);
            assert!(!keymap.warnings().is_empty()); // Existing duplicate-binding rules remain in force.
            assert_eq!(
                keymap.native_video_rating_action(&event),
                Some(RatingKey {
                    family,
                    edit: RatingEdit::Assign(2),
                })
            );
        }
        Keymap::empty().install_global_native_video_shortcuts();
        assert!(!native_video_fullscreen_shortcut_key(&event));
    }

    #[test]
    fn rating_actions_are_exact_and_customizable() {
        // consume_action consults the process-global Win32 key frame on Windows;
        // serialize against the native-frame tests and clear the frame so a
        // concurrent test cannot divert our egui-only key events to the KeySlot
        // path. Same idiom as the other lock_test_input tests above.
        #[cfg(windows)]
        let _serial = crate::key_input::lock_test_input();
        #[cfg(windows)]
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();

        begin_key_pass(&ctx, egui::Key::F2, egui::Modifiers::SHIFT);
        assert_eq!(
            keymap.consume_rating_action(&ctx, RatingTargetFamily::Item),
            None
        );
        assert_eq!(
            keymap.consume_rating_action(&ctx, RatingTargetFamily::Container),
            Some(RatingEdit::Assign(2))
        );
        assert_eq!(
            ctx.input(|i| i
                .events
                .iter()
                .filter(|event| matches!(event, egui::Event::Key { .. }))
                .count()),
            0
        );
        ctx.end_pass().drop_without_applying_deltas();

        let keymap = Keymap::from_ini_str(
            r#"
            [Rating]
            RatingItem1 = Ctrl+F1
            "#,
        );
        assert!(keymap.warnings().is_empty());
        begin_key_pass(&ctx, egui::Key::F1, egui::Modifiers::NONE);
        assert_eq!(
            keymap.consume_rating_action(&ctx, RatingTargetFamily::Item),
            None
        );
        assert_eq!(
            ctx.input(|i| i
                .events
                .iter()
                .filter(|event| matches!(event, egui::Event::Key { .. }))
                .count()),
            1
        );
        ctx.end_pass().drop_without_applying_deltas();

        begin_key_pass(&ctx, egui::Key::F1, egui::Modifiers::CTRL);
        assert_eq!(
            keymap.consume_rating_action(&ctx, RatingTargetFamily::Item),
            Some(RatingEdit::Assign(1))
        );
        assert_eq!(
            ctx.input(|i| i
                .events
                .iter()
                .filter(|event| matches!(event, egui::Event::Key { .. }))
                .count()),
            0
        );
        ctx.end_pass().drop_without_applying_deltas();

        let keymap = Keymap::from_ini_str(
            "[Rating]\nRatingItemStepUp = Ctrl+F1\nRatingContainerStepDown = Alt+F2\n",
        );
        begin_key_pass(&ctx, egui::Key::F1, egui::Modifiers::CTRL);
        assert_eq!(
            keymap.consume_rating_action(&ctx, RatingTargetFamily::Item),
            Some(RatingEdit::Step(RatingStepDirection::Up))
        );
        ctx.end_pass().drop_without_applying_deltas();
        begin_key_pass(&ctx, egui::Key::F2, egui::Modifiers::ALT);
        assert_eq!(
            keymap.consume_rating_action(&ctx, RatingTargetFamily::Container),
            Some(RatingEdit::Step(RatingStepDirection::Down))
        );
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn rating_shortcut_labels_follow_effective_chords() {
        let keymap = Keymap::empty();
        assert_eq!(
            Keymap::rating_key_action(false, 0),
            Some(KeyAction::RatingItemClear)
        );
        assert_eq!(
            Keymap::rating_key_action(true, 5),
            Some(KeyAction::RatingContainer5)
        );
        assert_eq!(
            keymap.first_rating_chord_label(false, 3).as_deref(),
            Some("F3")
        );
        assert_eq!(
            keymap.first_rating_chord_label(true, 0).as_deref(),
            Some("Shift+F6")
        );
        assert_eq!(
            keymap.rating_chord_summary_label(false).as_deref(),
            Some("F1〜F6")
        );
        assert_eq!(
            keymap.rating_chord_summary_label(true).as_deref(),
            Some("Shift+F1〜F6")
        );

        let keymap = Keymap::from_ini_str(
            r#"
            [Rating]
            RatingItem3 = Ctrl+Alt+3
            RatingContainer1 = Alt+F1
            RatingContainerClear = none
            "#,
        );
        assert_eq!(
            keymap.first_rating_chord_label(false, 3).as_deref(),
            Some("Ctrl+Alt+3")
        );
        assert_eq!(keymap.first_rating_chord_label(true, 0), None);
        assert_eq!(
            keymap.rating_chord_summary_label(true).as_deref(),
            Some("1:Alt+F1 / 2:Shift+F2 / 3:Shift+F3 / 4:Shift+F4 / 5:Shift+F5")
        );
    }

    #[test]
    fn numpad_names_parse_as_distinct_key_slots() {
        assert_eq!(KeyName::parse("Numpad1"), Some(KeyName::Numpad1));
        assert_eq!(KeyName::parse("Numpad0"), Some(KeyName::Numpad0));
        assert_eq!(KeyName::parse("NumpadEnter"), Some(KeyName::NumpadEnter));
        assert_eq!(KeyName::parse("NumEnter"), Some(KeyName::NumpadEnter));
        assert_eq!(KeyName::parse("Num1"), Some(KeyName::Num1));
        assert_eq!(KeyName::parse("1"), Some(KeyName::Num1));
        assert_eq!(KeyName::Numpad1.display_name(), "Numpad1");
        assert_eq!(KeyName::Numpad1.to_vk(), 0x61);
        assert_eq!(KeyName::NumpadEnter.display_name(), "NumpadEnter");
        assert_eq!(KeyName::NumpadEnter.to_vk(), 0x0D);
        assert_eq!(KeyName::NumpadEnter.to_egui(), None);
    }

    #[test]
    fn extended_function_keys_parse_display_and_roundtrip() {
        let cases = [
            (KeyName::F13, egui::Key::F13, 0x7C, "F13"),
            (KeyName::F14, egui::Key::F14, 0x7D, "F14"),
            (KeyName::F15, egui::Key::F15, 0x7E, "F15"),
            (KeyName::F16, egui::Key::F16, 0x7F, "F16"),
            (KeyName::F17, egui::Key::F17, 0x80, "F17"),
            (KeyName::F18, egui::Key::F18, 0x81, "F18"),
            (KeyName::F19, egui::Key::F19, 0x82, "F19"),
            (KeyName::F20, egui::Key::F20, 0x83, "F20"),
            (KeyName::F21, egui::Key::F21, 0x84, "F21"),
            (KeyName::F22, egui::Key::F22, 0x85, "F22"),
            (KeyName::F23, egui::Key::F23, 0x86, "F23"),
            (KeyName::F24, egui::Key::F24, 0x87, "F24"),
        ];
        for (name, egui_key, vk, label) in cases {
            assert_eq!(KeyName::parse(label), Some(name));
            assert_eq!(name.display_name(), label);
            assert_eq!(name.to_egui(), Some(egui_key));
            assert_eq!(KeyName::from_egui(egui_key), Some(name));
            assert_eq!(name.to_vk(), vk);
        }
        assert_eq!(parse_chord("Ctrl+F24").unwrap().display_name(), "Ctrl+F24");
        assert_eq!(
            parse_chord("Shift+F13").unwrap(),
            Chord::shift(KeyName::F13)
        );
    }

    #[test]
    fn punctuation_keys_parse_display_and_roundtrip() {
        let cases = [
            (KeyName::OpenBracket, egui::Key::OpenBracket, 0xDB, "["),
            (KeyName::CloseBracket, egui::Key::CloseBracket, 0xDD, "]"),
            (KeyName::Semicolon, egui::Key::Semicolon, 0xBB, ";"),
            (KeyName::Colon, egui::Key::Colon, 0xBA, ":"),
            (KeyName::Comma, egui::Key::Comma, 0xBC, ","),
            (KeyName::Period, egui::Key::Period, 0xBE, "."),
            (KeyName::Backslash, egui::Key::Backslash, 0xDC, "\\"),
            (KeyName::Slash, egui::Key::Slash, 0xBF, "/"),
            (KeyName::Minus, egui::Key::Minus, 0xBD, "-"),
        ];
        for (name, egui_key, vk, label) in cases {
            assert_eq!(KeyName::parse(label), Some(name));
            assert_eq!(name.display_name(), label);
            assert_eq!(name.to_egui(), Some(egui_key));
            assert_eq!(KeyName::from_egui(egui_key), Some(name));
            assert_eq!(name.to_vk(), vk);
        }
        assert_eq!(KeyName::parse("Semicolon"), Some(KeyName::Semicolon));
        assert_eq!(KeyName::parse("Colon"), Some(KeyName::Colon));
        assert_eq!(KeyName::parse("Comma"), Some(KeyName::Comma));
        assert_eq!(KeyName::parse("Period"), Some(KeyName::Period));
        assert_eq!(KeyName::parse("Backslash"), Some(KeyName::Backslash));
        assert_eq!(KeyName::parse("Yen"), Some(KeyName::IntlYen));
        assert_eq!(KeyName::parse("￥"), Some(KeyName::IntlYen));
        assert_eq!(parse_chord("Ctrl+\\").unwrap().display_name(), "Ctrl+\\");
    }

    #[test]
    fn jis_keys_parse_and_do_not_use_egui_fallback() {
        let cases = [
            (KeyName::JisCaret, "^", 0xDE),
            (KeyName::JisAt, "@", 0xC0),
            (KeyName::IntlYen, "￥", 0xDC),
            (KeyName::IntlRo, "＼", 0xE2),
        ];
        for (name, label, vk) in cases {
            assert_eq!(name.display_name(), label);
            assert_eq!(name.to_egui(), None);
            assert_eq!(name.to_vk(), vk);
        }
        assert_eq!(KeyName::parse("JisCaret"), Some(KeyName::JisCaret));
        assert_eq!(KeyName::parse("JisAt"), Some(KeyName::JisAt));
        assert_eq!(KeyName::parse("IntlYen"), Some(KeyName::IntlYen));
        assert_eq!(KeyName::parse("IntlRo"), Some(KeyName::IntlRo));
        assert_eq!(KeyName::parse("＼"), Some(KeyName::IntlRo));
        assert_eq!(KeyName::parse("ろ"), Some(KeyName::IntlRo));
    }

    #[test]
    fn key_slot_settings_names_parse_back_without_collisions() {
        let cases = [
            KeyName::Backslash,
            KeyName::IntlRo,
            KeyName::IntlYen,
            KeyName::JisAt,
            KeyName::JisCaret,
            KeyName::NumpadEnter,
            KeyName::Numpad1,
            KeyName::Num1,
        ];
        for key in cases {
            assert_eq!(KeyName::parse(key.settings_name()), Some(key));
        }
        assert_eq!(KeyName::IntlYen.settings_name(), "Yen");
        assert_eq!(KeyName::IntlRo.settings_name(), "Ro");
        assert_eq!(Chord::key(KeyName::IntlYen).display_name(), "￥");
        assert_eq!(Chord::key(KeyName::IntlYen).settings_name(), "Yen");
        assert_eq!(Chord::key(KeyName::IntlRo).display_name(), "＼");
        assert_eq!(Chord::key(KeyName::IntlRo).settings_name(), "Ro");
    }

    #[test]
    fn win32_key_slots_distinguish_numpad_and_jis_physical_keys() {
        assert_eq!(KeyName::from_win32(0x31, 0x02, false), Some(KeyName::Num1));
        assert_eq!(
            KeyName::from_win32(0x61, 0x4f, false),
            Some(KeyName::Numpad1)
        );
        assert!(KeyName::Num1.matches_win32(0x31, 0x02, false));
        assert!(!KeyName::Num1.matches_win32(0x61, 0x4f, false));
        assert!(KeyName::Numpad1.matches_win32(0x61, 0x4f, false));
        assert!(!KeyName::Numpad1.matches_win32(0x31, 0x02, false));
        assert_eq!(KeyName::from_win32(0x0D, 0x1c, false), Some(KeyName::Enter));
        assert_eq!(
            KeyName::from_win32(0x0D, 0x1c, true),
            Some(KeyName::NumpadEnter)
        );
        assert!(KeyName::Enter.matches_win32(0x0D, 0x1c, false));
        assert!(!KeyName::Enter.matches_win32(0x0D, 0x1c, true));
        assert!(KeyName::NumpadEnter.matches_win32(0x0D, 0x1c, true));
        assert!(!KeyName::NumpadEnter.matches_win32(0x0D, 0x1c, false));

        assert_eq!(
            KeyName::from_win32(0xDC, KeyName::INTL_YEN_SCAN, false),
            Some(KeyName::IntlYen)
        );
        assert!(KeyName::IntlYen.matches_win32(0xDC, KeyName::INTL_YEN_SCAN, false));
        assert!(!KeyName::Backslash.matches_win32(0xDC, KeyName::INTL_YEN_SCAN, false));
        assert_eq!(
            KeyName::from_win32(0xE2, KeyName::INTL_RO_SCAN, false),
            Some(KeyName::IntlRo)
        );
        assert_eq!(
            KeyName::from_win32(0xDE, KeyName::JIS_CARET_SCAN, false),
            Some(KeyName::JisCaret)
        );
        assert_eq!(
            KeyName::from_win32(0xC0, KeyName::JIS_AT_SCAN, false),
            Some(KeyName::JisAt)
        );
    }

    #[cfg(windows)]
    #[test]
    fn key_hold_slot_matching_distinguishes_both_enter_directions() {
        let edge = |extended| crate::key_input::KeyEdge {
            operation_id: crate::key_input::KeyOperationId::unassigned(),
            source_hwnd: 1,
            source_viewport: egui::ViewportId::ROOT,
            virtual_key: 0x0D,
            scan_code: 0x1C,
            extended,
            pressed: true,
            repeat: false,
            ctrl: false,
            shift: false,
            alt: false,
        };
        let main_enter = Chord::key(KeyName::Enter);
        let numpad_enter = Chord::key(KeyName::NumpadEnter);

        assert!(main_enter.matches_key_edge(edge(false)));
        assert!(!main_enter.matches_key_edge(edge(true)));
        assert!(numpad_enter.matches_key_edge(edge(true)));
        assert!(!numpad_enter.matches_key_edge(edge(false)));
    }

    #[test]
    fn none_disables_action() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsCapture = none
            "#,
        );
        assert_eq!(
            keymap.overrides.get(&KeyAction::FsCapture).unwrap().len(),
            0
        );
    }

    #[test]
    fn effective_chord_labels_follow_defaults_overrides_and_none() {
        let keymap = Keymap::empty();
        assert_eq!(
            keymap
                .first_chord_label(KeyAction::GlobalLocalSearch)
                .as_deref(),
            Some("Ctrl+F")
        );
        assert_eq!(
            keymap.first_chord_label(KeyAction::GridToggleStackMode),
            None
        );

        let keymap = Keymap::from_ini_str(
            r#"
            [Grid]
            GridToggleStackMode = Ctrl+Shift+S
            GridPin = none
            "#,
        );
        assert_eq!(
            keymap
                .first_chord_label(KeyAction::GridToggleStackMode)
                .as_deref(),
            Some("Ctrl+Shift+S")
        );
        assert_eq!(
            keymap.first_chord_action_label("スタック", KeyAction::GridToggleStackMode),
            "スタック (Ctrl+Shift+S)"
        );
        assert_eq!(keymap.first_chord_label(KeyAction::GridPin), None);
        assert_eq!(
            keymap.first_chord_action_label("代表サムネイル", KeyAction::GridPin),
            "代表サムネイル"
        );
    }

    #[test]
    fn shortcut_token_brackets_in_description_do_not_change_key_wrapper() {
        let description = "標準アップスケール 選択 1「写真 [高精細]」";
        for (key, expected) in [
            ("U", "[U:標準アップスケール 選択 1「写真 [高精細]」]"),
            ("]", "(キー: ]:標準アップスケール 選択 1「写真 [高精細]」)"),
        ] {
            assert_eq!(
                format_shortcut_key_token_with(key, &format!("{key}:{description}")),
                expected
            );
            let map = Keymap::from_ini_str(&format!("[FsVideo]\nVideoSpeedUp = {key}\n"));
            assert_eq!(
                map.ui_colon_label(description, KeyAction::VideoSpeedUp),
                expected
            );
            let cycle = map.ui_cycle_label("循環", &[(KeyAction::VideoSpeedUp, description)]);
            let expected = if key == "U" {
                format!("循環 [U: {description}]")
            } else {
                format!("循環 (キー: ]: {description})")
            };
            assert_eq!(cycle, expected);
        }
        assert_eq!(
            format_shortcut_key_token_with("U", "Uで循環 [説明]"),
            "[Uで循環 [説明]]"
        );
    }

    #[test]
    fn shortcut_key_token_preserves_plain_keys_and_instructions() {
        for (keys, expected) in [
            ("", ""),
            ("  ", ""),
            ("Home", "[Home]"),
            ("End", "[End]"),
            ("G循環", "[G循環]"),
            ("]", "(キー: ])"),
            ("[", "(キー: [)"),
            ("] 循環", "(キー: ] 循環)"),
            ("]で循環", "(キー: ]で循環)"),
            ("] / [", "(キー: ] / [)"),
            ("]: 操作", "(キー: ]: 操作)"),
        ] {
            assert_eq!(format_shortcut_key_token(keys), expected);
        }
        for (key, text, expected) in [
            ("Home", "最初に戻る", "[Home] 最初に戻る"),
            ("End", "最後に移動", "[End] 最後に移動"),
            ("]", "最初に戻る", "(キー: ]) 最初に戻る"),
        ] {
            assert_eq!(
                format!("{} {text}", format_shortcut_key_token(key)),
                expected
            );
        }
    }

    #[test]
    fn shortcut_suffix_preserves_plain_keys_and_disambiguates_bracket_keys() {
        for key in [None, Some(""), Some("  ")] {
            assert_eq!(format_shortcut_label("label", key), "label");
        }
        for keys in ["M", "Shift+Z", "Ctrl+Left / M"] {
            assert_eq!(
                format_shortcut_label("label", Some(keys)),
                format!("label [{keys}]")
            );
        }
        for keys in ["[", "]", "] / [", "Ctrl+[ / M"] {
            assert_eq!(
                format_shortcut_label("label", Some(keys)),
                format!("label (キー: {keys})")
            );
        }
        for (binding, expected) in [
            ("M", "label [M]"),
            ("[", "label (キー: [)"),
            ("]", "label (キー: ])"),
            ("none", "label"),
        ] {
            let keymap = Keymap::from_ini_str(&format!("[FsVideo]\nVideoSpeedUp = {binding}\n"));
            let action = KeyAction::VideoSpeedUp;
            assert_eq!(keymap.ui_action_label("label", action), expected);
            assert_eq!(keymap.first_chord_bracket_label("label", action), expected);
            assert_eq!(keymap.chord_list_bracket_label("label", action), expected);
            assert_eq!(keymap.compact_action_label("label", action), expected);
        }
        for (binding, expected) in [
            ("M", "個別設定を解除 [M]"),
            ("]", "個別設定を解除 (キー: ])"),
            ("none", "個別設定を解除"),
        ] {
            let keymap = Keymap::from_ini_str(&format!("[FsImage]\nFsClearAdjust = {binding}\n"));
            assert_eq!(
                keymap.clear_adjust_label(KeyAction::FsClearAdjust),
                expected
            );
        }
        let keymap = Keymap::empty();
        let mut changed = ALL_ACTIONS
            .iter()
            .copied()
            .filter(|&action| {
                keymap
                    .chord_labels(action)
                    .iter()
                    .any(|keys| keys.contains('[') || keys.contains(']'))
            })
            .map(|a| a.ini_name())
            .collect::<Vec<_>>();
        changed.sort_unstable();
        assert_eq!(changed, vec!["VideoSpeedDown", "VideoSpeedUp"]);
    }

    #[test]
    fn bracket_action_labels_follow_first_or_all_effective_chords() {
        let keymap = Keymap::empty();
        assert_eq!(
            keymap.first_chord_bracket_label("分析ツール", KeyAction::FsImageAnalysis),
            "分析ツール [Shift+Z]"
        );
        assert_eq!(
            keymap.chord_list_bracket_label("メタデータ", KeyAction::FsToggleMetadata),
            "メタデータ [I / Tab]"
        );

        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsToggleMetadata = Ctrl+I
            FsToggleMetadata.2 = M

            [FsImage]
            FsImageAnalysis = none
            "#,
        );
        assert_eq!(
            keymap.chord_list_bracket_label("メタデータ", KeyAction::FsToggleMetadata),
            "メタデータ [Ctrl+I / M]"
        );
        assert_eq!(
            keymap.first_chord_bracket_label("分析ツール", KeyAction::FsImageAnalysis),
            "分析ツール"
        );
    }

    #[test]
    fn compact_single_key_label_omits_modified_chords() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Erase]
            EraseToolBrush = Ctrl+B
            EraseToolBrush.2 = J
            EraseToolLasso = L
            "#,
        );
        assert_eq!(
            keymap.compact_single_key_label(KeyAction::EraseToolLasso),
            Some("L")
        );
        assert_eq!(
            keymap.compact_single_key_label(KeyAction::EraseToolBrush),
            None
        );
        assert_eq!(
            keymap.compact_action_label("筆", KeyAction::EraseToolLasso),
            "筆 [L]"
        );
        assert_eq!(
            keymap.compact_action_label("筆", KeyAction::EraseToolBrush),
            "筆"
        );
    }

    #[test]
    fn binding_conflicts_default_scan_is_empty_without_fast_path() {
        let keymap = Keymap::empty();
        assert!(!keymap.effective_bindings().is_empty());
        assert!(keymap.binding_conflicts_for_effective_bindings().is_empty());
        assert!(keymap.binding_conflicts().is_empty());
        let invalid = Keymap::from_settings(&KeymapSettings {
            overrides: vec![KeyBindingOverride {
                action: KeyAction::GridCopyFiles.ini_name().into(),
                chords: vec!["not a chord".into()],
            }],
            ..Default::default()
        });
        assert!(invalid.overrides.is_empty());
        assert!(!invalid.warnings().is_empty());
        assert!(invalid.binding_conflicts().is_empty());
    }

    #[test]
    fn binding_conflicts_warn_for_same_scope_override() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Grid]
            GridToggleStackMode = Space
            "#,
        );
        let conflicts = keymap.binding_conflicts();
        assert!(conflicts.iter().any(|conflict| {
            conflict.kind == BindingConflictKind::Hard
                && conflict.action == KeyAction::GridToggleCheck
                && conflict.other_action == Some(KeyAction::GridToggleStackMode)
                || conflict.kind == BindingConflictKind::Hard
                    && conflict.action == KeyAction::GridToggleStackMode
                    && conflict.other_action == Some(KeyAction::GridToggleCheck)
        }));
        assert!(keymap.warnings().iter().any(|warning| {
            warning.contains("GridToggleStackMode") && warning.contains("GridToggleCheck")
        }));
    }

    #[test]
    fn binding_conflicts_warn_for_active_overlap() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Global]
            GlobalOpenFolder = T
            "#,
        );
        assert!(keymap.binding_conflicts().iter().any(|conflict| {
            conflict.kind == BindingConflictKind::ActiveOverlap
                && conflict.chord == Chord::key(KeyName::T)
                && (conflict.action == KeyAction::GlobalOpenFolder
                    || conflict.other_action == Some(KeyAction::GlobalOpenFolder))
        }));
    }

    #[test]
    fn binding_conflicts_ignore_duplicate_chords_within_same_action() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsSlideshow.1 = Ctrl+Alt+S
            FsSlideshow.2 = Ctrl+Alt+S
            "#,
        );
        assert!(
            keymap.warnings().is_empty(),
            "unexpected warnings: {:?}",
            keymap.warnings()
        );
        assert!(keymap.binding_conflicts().is_empty());
    }

    #[test]
    fn binding_conflicts_ignore_disjoint_scopes() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Erase]
            EraseToolBrush = Ctrl+J
            [Conceal]
            ConcealToolBrush = Ctrl+J
            "#,
        );
        assert!(
            keymap.warnings().is_empty(),
            "unexpected warnings: {:?}",
            keymap.warnings()
        );
        assert!(keymap.binding_conflicts().is_empty());
    }

    #[test]
    fn binding_conflicts_warn_for_reserved_navigation_keys() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Grid]
            GridToggleStackMode = Esc
            "#,
        );
        assert!(keymap.binding_conflicts().iter().any(|conflict| {
            conflict.kind == BindingConflictKind::Reserved
                && conflict.action == KeyAction::GridToggleStackMode
                && conflict.chord == Chord::key(KeyName::Esc)
        }));
        assert!(keymap.warnings().iter().any(|warning| {
            warning.contains("GridToggleStackMode") && warning.contains("reserved shortcut Esc")
        }));

        let keymap = Keymap::from_ini_str(
            r#"
            [Erase]
            EraseToolBrush = Left

            [Text]
            TextConfirm = Esc
            "#,
        );
        assert!(keymap.binding_conflicts().iter().any(|conflict| {
            conflict.kind == BindingConflictKind::Reserved
                && conflict.action == KeyAction::EraseToolBrush
                && conflict.chord == Chord::key(KeyName::Left)
                && conflict.reserved_kind == Some(ReservedBindingKind::PlainArrowNavigation)
        }));
        assert!(keymap.binding_conflicts().iter().any(|conflict| {
            conflict.kind == BindingConflictKind::Reserved
                && conflict.action == KeyAction::TextConfirm
                && conflict.chord == Chord::key(KeyName::Esc)
                && conflict.reserved_kind == Some(ReservedBindingKind::EscapeNavigation)
        }));
    }

    #[test]
    fn section1723_reserved_escape_warnings_and_screen_labels_use_logical_modifiers() {
        for text in [
            "Esc",
            "Shift+Esc",
            "Alt+Esc",
            "Shift+Alt+Esc",
            "Ctrl+Esc",
            "Ctrl+Shift+Esc",
            "Ctrl+Alt+Esc",
            "Ctrl+Shift+Alt+Esc",
        ] {
            let chord = parse_chord(text).unwrap();
            let expected = !text.contains("Ctrl");
            let keymap = Keymap::from_ini_str(&format!("[Global]\nUndoLastAction = {text}\n"));
            assert_eq!(
                keymap.binding_conflicts().iter().any(|conflict| {
                    conflict.kind == BindingConflictKind::Reserved
                        && conflict.action == KeyAction::UndoLastAction
                        && conflict.chord == chord
                        && conflict.reserved_kind == Some(ReservedBindingKind::EscapeNavigation)
                }),
                expected,
                "{text}"
            );
            assert_eq!(
                keymap.warnings().iter().any(|warning| {
                    warning.contains("UndoLastAction") && warning.contains("reserved shortcut")
                }),
                expected,
                "{text}"
            );
            for screen in std::iter::once(None)
                .chain(OPERATION_SCREENS.iter().map(|screen| Some(screen.name)))
            {
                assert_eq!(
                    reserved_labels_for_screen(chord, screen)
                        .iter()
                        .any(|label| label == ReservedBindingKind::EscapeNavigation.label()),
                    expected,
                    "{text}, {screen:?}"
                );
            }
        }
        // The broader Escape reservation must not broaden plain-arrow matching.
        assert!(reserved_labels_for_screen(parse_chord("Alt+Left").unwrap(), None).is_empty());
    }

    #[test]
    fn binding_conflicts_warn_for_grid_shift_arrow_range_selection_only_in_grid() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Grid]
            GridToggleStackMode = Shift+Left
            "#,
        );
        assert!(keymap.binding_conflicts().iter().any(|conflict| {
            conflict.kind == BindingConflictKind::Reserved
                && conflict.action == KeyAction::GridToggleStackMode
                && conflict.chord == Chord::shift(KeyName::Left)
                && conflict.reserved_kind == Some(ReservedBindingKind::GridRangeSelection)
        }));
        assert!(keymap.warnings().iter().any(|warning| {
            warning.contains("GridToggleStackMode")
                && warning.contains("reserved shortcut Shift+Left")
                && warning.contains(ReservedBindingKind::GridRangeSelection.label())
        }));

        let keymap = Keymap::from_ini_str(
            r#"
            [Text]
            TextConfirm = Shift+Left
            "#,
        );
        assert!(
            keymap
                .binding_conflicts()
                .iter()
                .all(|conflict| conflict.kind != BindingConflictKind::Reserved),
            "grid-only Shift+arrow reservation must not warn in text context: {:?}",
            keymap.binding_conflicts()
        );
    }

    /// 固定入力の表示名は、利用者が「どこで解除できるか」を探さずに済む形でなければならない。
    /// 新しい予約項目を追加したとき、説明のない名前のまま出荷されないようにする。
    #[test]
    fn every_reserved_binding_label_says_it_cannot_be_unbound() {
        for reserved in RESERVED_BINDINGS {
            let label = reserved.kind.label();
            assert!(
                label.contains("解除不可"),
                "reserved label must state that the fixed side cannot be unbound: {:?} -> {:?}",
                reserved.kind,
                label
            );
            assert!(
                !label.is_empty() && !label.is_ascii(),
                "reserved label must be Japanese user-facing text: {:?} -> {:?}",
                reserved.kind,
                label
            );
        }
    }

    #[test]
    fn enter_is_assignable_and_not_reserved() {
        let keymap = Keymap::from_ini_str(
            r#"
            [Grid]
            GridToggleStackMode = Enter
            "#,
        );
        assert!(keymap.binding_conflicts().iter().all(|conflict| {
            !(conflict.kind == BindingConflictKind::Reserved
                && conflict.chord == Chord::key(KeyName::Enter))
        }));
        assert!(
            keymap
                .warnings()
                .iter()
                .all(|warning| !warning.contains("reserved shortcut Enter")),
            "unexpected warnings: {:?}",
            keymap.warnings()
        );
    }

    #[test]
    fn binding_conflicts_warn_for_trigger_mismatch() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsImage]
            FsZoomMode = S
            "#,
        );
        assert!(keymap.binding_conflicts().iter().any(|conflict| {
            conflict.kind == BindingConflictKind::TriggerMismatch
                && conflict.chord == Chord::key(KeyName::S)
                && (conflict.action == KeyAction::FsZoomMode
                    || conflict.other_action == Some(KeyAction::FsZoomMode))
        }));
    }

    #[test]
    fn question_mark_chord_parses_and_displays_as_primary_help_key() {
        let question = Chord::shift(KeyName::Slash);
        assert_eq!(parse_chord("?").unwrap(), question);
        assert_eq!(parse_chord("Questionmark").unwrap(), question);
        assert_eq!(parse_chord("Shift+/").unwrap(), question);
        assert_eq!(question.display_name(), "?");
        assert_eq!(
            Chord::new(true, true, false, KeyName::Slash).display_name(),
            "Ctrl+?"
        );
        assert_eq!(
            KeyAction::HelpShowContextShortcuts
                .default_chords()
                .iter()
                .next(),
            Some(question)
        );
    }

    #[test]
    fn context_shortcuts_help_label_follows_overrides_and_none() {
        let keymap = Keymap::empty();
        assert_eq!(keymap.context_shortcuts_help_label(), "?");

        let keymap = Keymap::from_ini_str(
            r#"
            [Global]
            HelpShowContextShortcuts = F1
            "#,
        );
        assert_eq!(keymap.context_shortcuts_help_label(), "F1");

        let keymap = Keymap::from_ini_str(
            r#"
            [Global]
            HelpShowContextShortcuts = none
            "#,
        );
        assert_eq!(keymap.context_shortcuts_help_label(), "未設定");
    }

    #[cfg(windows)]
    #[test]
    fn native_video_context_help_keydown_follows_keymap() {
        let _guard = crate::key_input::lock_test_input();
        Keymap::empty().install_global_native_video_shortcuts();
        let mut event = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key: 0xBF,
            scan_code: 0,
            extended: false,
            shift: true,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        assert!(native_video_context_shortcuts_help_key_down(&event));

        event.shift = false;
        assert!(!native_video_context_shortcuts_help_key_down(&event));
        event.shift = true;
        event.repeat = true;
        assert!(!native_video_context_shortcuts_help_key_down(&event));
        event.repeat = false;
        event.ctrl = true;
        assert!(!native_video_context_shortcuts_help_key_down(&event));

        let keymap = Keymap::from_ini_str(
            r#"
            [Global]
            HelpShowContextShortcuts = F1
            "#,
        );
        keymap.install_global_native_video_shortcuts();

        let shift_slash = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(2),
            virtual_key: 0xBF,
            scan_code: 0,
            extended: false,
            shift: true,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        assert!(!native_video_context_shortcuts_help_key_down(&shift_slash));

        let f1 = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(3),
            virtual_key: 0x70,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        assert!(native_video_context_shortcuts_help_key_down(&f1));

        let keymap = Keymap::from_ini_str(
            r#"
            [Global]
            HelpShowContextShortcuts = none
            "#,
        );
        keymap.install_global_native_video_shortcuts();
        assert!(!native_video_context_shortcuts_help_key_down(&shift_slash));
        assert!(!native_video_context_shortcuts_help_key_down(&f1));
    }

    #[cfg(windows)]
    #[test]
    fn native_video_window_mode_shortcut_follows_keymap() {
        let _guard = crate::key_input::lock_test_input();
        let event = |virtual_key| crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };

        Keymap::empty().install_global_native_video_shortcuts();
        assert!(native_video_fullscreen_shortcut_key(&event(0x7A))); // F11

        let keymap = Keymap::from_ini_str(
            r#"
            [FsCommon]
            FsToggleWindowMode = F13
            "#,
        );
        keymap.install_global_native_video_shortcuts();
        assert!(!native_video_fullscreen_shortcut_key(&event(0x7A)));
        assert!(native_video_fullscreen_shortcut_key(&event(0x7C))); // F13

        let keymap = Keymap::from_ini_str(
            r#"
            [FsCommon]
            FsToggleWindowMode = none
            "#,
        );
        keymap.install_global_native_video_shortcuts();
        assert!(!native_video_fullscreen_shortcut_key(&event(0x7A)));
        assert!(!native_video_fullscreen_shortcut_key(&event(0x7C)));
    }

    #[cfg(windows)]
    #[test]
    fn native_video_side_panel_shortcut_follows_effective_chords() {
        let _guard = crate::key_input::lock_test_input();
        let event = |virtual_key| crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        Keymap::empty().install_global_native_video_shortcuts();
        assert!(native_video_fullscreen_shortcut_key(&event(0x49)));
        assert!(native_video_fullscreen_shortcut_key(&event(0x09)));

        let keymap = Keymap::from_ini_str("[FsImage]\nFsToggleMetadata = F13\n");
        keymap.install_global_native_video_shortcuts();
        assert!(!native_video_fullscreen_shortcut_key(&event(0x49)));
        assert!(native_video_fullscreen_shortcut_key(&event(0x7C)));
    }

    #[cfg(windows)]
    #[test]
    fn native_video_fs_common_shortcuts_follow_keymap() {
        let _guard = crate::key_input::lock_test_input();
        let event = |virtual_key| crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        let alt_event = |virtual_key| crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(2),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: true,
            repeat: false,
        };

        Keymap::empty().install_global_native_video_shortcuts();
        assert!(native_video_fullscreen_shortcut_key(&event(0x08))); // Backspace
        assert!(native_video_fullscreen_shortcut_key(&event(0x24))); // Home
        assert!(native_video_fullscreen_shortcut_key(&event(0x23))); // End
        assert!(native_video_fullscreen_shortcut_key(&alt_event(0x43))); // Alt+C
        assert!(!native_video_fullscreen_shortcut_key(&alt_event(0x25))); // Alt+Left is not a fixed seek

        let keymap = Keymap::from_ini_str(
            r#"
            [FsCommon]
            FsBackToList = F13
            FsJumpFirst = F14
            FsJumpLast = none
            "#,
        );
        keymap.install_global_native_video_shortcuts();

        assert!(!native_video_fullscreen_shortcut_key(&event(0x08)));
        assert!(!native_video_fullscreen_shortcut_key(&event(0x24)));
        assert!(!native_video_fullscreen_shortcut_key(&event(0x23)));
        assert!(native_video_fullscreen_shortcut_key(&event(0x7C))); // F13
        assert!(native_video_fullscreen_shortcut_key(&event(0x7D))); // F14

        let keymap = Keymap::from_ini_str(
            r#"
            [FsVideo]
            VideoMute = Alt+Left
            "#,
        );
        keymap.install_global_native_video_shortcuts();
        assert!(native_video_fullscreen_shortcut_key(&alt_event(0x25)));
    }

    #[cfg(windows)]
    #[test]
    fn native_video_close_fullscreen_shortcut_follows_keymap() {
        let _guard = crate::key_input::lock_test_input();
        let event = |virtual_key| crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };

        Keymap::empty().install_global_native_video_shortcuts();
        assert!(!native_video_fullscreen_shortcut_key(&event(0x7E))); // F15

        let keymap = Keymap::from_ini_str(
            r#"
            [FsVideo]
            VideoCloseFullscreen = F15
            "#,
        );
        keymap.install_global_native_video_shortcuts();
        assert!(native_video_fullscreen_shortcut_key(&event(0x7E)));
    }

    #[cfg(windows)]
    #[test]
    fn vk_match_uses_overridden_chord() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsVideo]
            VideoMute = Q
            "#,
        );
        let event = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key: 0x51,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        assert!(keymap.matches_vk_action(KeyAction::VideoMute, &event));
    }

    #[cfg(windows)]
    #[test]
    fn vk_match_supports_extended_function_keys() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsVideo]
            VideoMute = F16
            "#,
        );
        let event = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key: 0x7F,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        assert!(keymap.matches_vk_action(KeyAction::VideoMute, &event));
    }

    #[cfg(windows)]
    #[test]
    fn native_video_key_slot_match_distinguishes_numpad_and_jis_keys() {
        let keymap = Keymap::from_ini_str(
            r#"
            [FsVideo]
            VideoMute = Numpad1
            VideoLoop = @
            "#,
        );
        let numpad1 = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key: 0x61,
            scan_code: 0x4f,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        let digit1 = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(2),
            virtual_key: 0x31,
            scan_code: 0x02,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        let jis_at = crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(3),
            virtual_key: 0xC0,
            scan_code: KeyName::JIS_AT_SCAN,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        };
        assert!(keymap.matches_vk_action(KeyAction::VideoMute, &numpad1));
        assert!(!keymap.matches_vk_action(KeyAction::VideoMute, &digit1));
        assert!(keymap.matches_vk_action(KeyAction::VideoLoop, &jis_at));
    }

    #[test]
    fn user_ini_template_is_parseable_and_comment_only() {
        let user_ini = Keymap::user_ini_template();
        assert!(user_ini.contains("キーボード割り当ての Action 名と既定キーの参照です。"));
        assert!(user_ini.contains("settings.db へ移行されます。"));
        assert!(user_ini.contains("F1..F24"));
        assert!(user_ini.contains("[FsImage]"));
        assert!(user_ini.contains("[Rating] ; レーティング"));
        assert!(user_ini.contains("# HelpShowContextShortcuts = ?"));
        assert!(user_ini.contains("# RatingItem1 = F1 ; 星1を付ける（アイテム）"));
        assert!(user_ini.contains("# GridToggleStackMode = none ; スタック表示を切り替える"));
        assert!(user_ini.contains("# FsSlideshow = S"));
        assert!(user_ini.contains("# TextRedo.1 = Ctrl+Y"));
        assert!(!user_ini.contains("\nFsSlideshow = S"));

        let keymap = Keymap::from_ini_str(&user_ini);
        assert!(
            keymap.warnings().is_empty(),
            "unexpected warnings: {:?}",
            keymap.warnings()
        );
        assert!(keymap.overrides.is_empty());
    }

    #[test]
    fn page_scroll_actions_have_image_scope_single_press_and_expected_defaults() {
        for (action, key) in [
            (KeyAction::FsPageNScrollNext, Some(KeySlot::K)),
            (KeyAction::FsPageNScrollPrev, Some(KeySlot::J)),
            (KeyAction::FsPageScrollUp, None),
            (KeyAction::FsPageScrollDown, None),
            (KeyAction::FsPageScrollLeft, None),
            (KeyAction::FsPageScrollRight, None),
            (KeyAction::FsPageScrollOrTurnNext, None),
            (KeyAction::FsPageScrollOrTurnPrev, None),
        ] {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.context(), KeyContext::FsImage);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(
                action.press_multiplicity(),
                PressMultiplicity::SinglePerFrame
            );
            assert!(action.is_user_facing());
            assert!(!page_overview_action_allowed(action));
            assert_eq!(
                action.default_chords().iter().collect::<Vec<_>>(),
                key.map(Chord::key).into_iter().collect::<Vec<_>>()
            );
            for chord in action.default_chords().iter() {
                for other in KeyAction::all()
                    .iter()
                    .copied()
                    .filter(|other| *other != action && actions_can_overlap(action, *other))
                {
                    assert!(
                        !other
                            .default_chords()
                            .iter()
                            .any(|candidate| candidate == chord),
                        "{action:?}: {chord:?} conflicts with {other:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn page_n_scroll_defaults_keep_video_markers_and_edit_buckets_disjoint() {
        let keymap = Keymap::empty();
        for (action, other, chord) in [
            (
                KeyAction::FsPageNScrollNext,
                KeyAction::VideoMarkerNext,
                Chord::key(KeySlot::K),
            ),
            (
                KeyAction::FsPageNScrollPrev,
                KeyAction::VideoMarkerPrev,
                Chord::key(KeySlot::J),
            ),
            (
                KeyAction::FsPageNScrollNext,
                KeyAction::EraseToolBucket,
                Chord::key(KeySlot::K),
            ),
            (
                KeyAction::FsPageNScrollNext,
                KeyAction::ConcealToolBucket,
                Chord::key(KeySlot::K),
            ),
            (
                KeyAction::FsPageNScrollNext,
                KeyAction::LaToolBucket,
                Chord::key(KeySlot::K),
            ),
        ] {
            assert!(
                action
                    .default_chords()
                    .iter()
                    .any(|candidate| candidate == chord)
            );
            assert!(
                other
                    .default_chords()
                    .iter()
                    .any(|candidate| candidate == chord)
            );
            assert!(!actions_can_overlap(action, other));
            assert!(!keymap.binding_conflicts().iter().any(|conflict| {
                (conflict.action == action && conflict.other_action == Some(other))
                    || (conflict.action == other && conflict.other_action == Some(action))
            }));
        }
        let overridden = Keymap::from_ini_str("[FsImage]\nFsCapture = K\n");
        assert!(overridden.binding_conflicts().iter().any(|conflict| {
            (conflict.action == KeyAction::FsCapture
                && conflict.other_action == Some(KeyAction::FsPageNScrollNext))
                || (conflict.action == KeyAction::FsPageNScrollNext
                    && conflict.other_action == Some(KeyAction::FsCapture))
        }));
    }

    #[test]
    fn page_n_scroll_old_press_overrides_conflict_roundtrip_and_can_disable_new_defaults() {
        fn roundtrip(keymap: &Keymap) -> Keymap {
            let json = serde_json::to_string(&KeymapSettings::from_keymap(keymap)).unwrap();
            Keymap::from_settings(&serde_json::from_str(&json).unwrap())
        }
        let old_ini = "[FsImage]\nFsCapture = K\nFsRotateCw = J\n";
        for keymap in [
            Keymap::from_ini_str(old_ini),
            roundtrip(&Keymap::from_ini_str(old_ini)),
        ] {
            for (action, old_action, chord) in [
                (
                    KeyAction::FsPageNScrollNext,
                    KeyAction::FsCapture,
                    Chord::key(KeySlot::K),
                ),
                (
                    KeyAction::FsPageNScrollPrev,
                    KeyAction::FsRotateCw,
                    Chord::key(KeySlot::J),
                ),
            ] {
                assert_eq!(keymap.override_chords(action), None);
                assert_eq!(keymap.effective_chords(action), vec![chord]);
                assert_eq!(keymap.effective_chords(old_action), vec![chord]);
                assert!(keymap.binding_conflicts().iter().any(|conflict| {
                    conflict.kind == BindingConflictKind::Hard
                        && conflict.chord == chord
                        && ((conflict.action == action
                            && conflict.other_action == Some(old_action))
                            || (conflict.action == old_action
                                && conflict.other_action == Some(action)))
                }));
            }
        }
        let disabled_ini = format!("{old_ini}FsPageNScrollNext = none\nFsPageNScrollPrev = none\n");
        for keymap in [
            Keymap::from_ini_str(&disabled_ini),
            roundtrip(&Keymap::from_ini_str(&disabled_ini)),
        ] {
            for (action, old_action, chord) in [
                (
                    KeyAction::FsPageNScrollNext,
                    KeyAction::FsCapture,
                    Chord::key(KeySlot::K),
                ),
                (
                    KeyAction::FsPageNScrollPrev,
                    KeyAction::FsRotateCw,
                    Chord::key(KeySlot::J),
                ),
            ] {
                assert!(keymap.effective_chords(action).is_empty());
                assert_eq!(keymap.effective_chords(old_action), vec![chord]);
                assert_eq!(
                    keymap.resolve_first_action_for_chord(
                        chord,
                        FS_IMAGE_ACTIVE_SCOPES,
                        &[action, old_action]
                    ),
                    Some(old_action)
                );
                assert!(
                    !keymap
                        .binding_conflicts()
                        .iter()
                        .any(|conflict| conflict.action == action
                            || conflict.other_action == Some(action))
                );
            }
        }
    }

    #[test]
    fn page_n_scroll_old_scrub_hold_conflict_roundtrip_and_none_preserve_hold_binding() {
        fn roundtrip(keymap: &Keymap) -> Keymap {
            let json = serde_json::to_string(&KeymapSettings::from_keymap(keymap)).unwrap();
            Keymap::from_settings(&serde_json::from_str(&json).unwrap())
        }
        let old_ini = "[FsImage]\nFsScrubZoomHold = K\n";
        let chord = Chord::key(KeySlot::K);
        for keymap in [
            Keymap::from_ini_str(old_ini),
            roundtrip(&Keymap::from_ini_str(old_ini)),
        ] {
            assert_eq!(keymap.override_chords(KeyAction::FsPageNScrollNext), None);
            assert_eq!(
                keymap.effective_chords(KeyAction::FsScrubZoomHold),
                vec![chord]
            );
            assert_eq!(
                keymap.effective_chords(KeyAction::FsPageNScrollNext),
                vec![chord]
            );
            assert!(keymap.binding_conflicts().iter().any(|conflict| {
                conflict.kind == BindingConflictKind::TriggerMismatch
                    && conflict.chord == chord
                    && ((conflict.action == KeyAction::FsPageNScrollNext
                        && conflict.other_action == Some(KeyAction::FsScrubZoomHold))
                        || (conflict.action == KeyAction::FsScrubZoomHold
                            && conflict.other_action == Some(KeyAction::FsPageNScrollNext)))
            }));
            assert!(keymap.warnings().iter().any(|warning| {
                warning.contains("FsScrubZoomHold")
                    && warning.contains("FsPageNScrollNext")
                    && warning.contains("TriggerMismatch")
            }));
        }
        let disabled_ini = format!("{old_ini}FsPageNScrollNext = none\nFsPageNScrollPrev = none\n");
        for keymap in [
            Keymap::from_ini_str(&disabled_ini),
            roundtrip(&Keymap::from_ini_str(&disabled_ini)),
        ] {
            assert!(
                keymap
                    .effective_chords(KeyAction::FsPageNScrollNext)
                    .is_empty()
            );
            assert!(
                keymap
                    .effective_chords(KeyAction::FsPageNScrollPrev)
                    .is_empty()
            );
            assert_eq!(
                keymap.effective_chords(KeyAction::FsScrubZoomHold),
                vec![chord]
            );
            assert_eq!(KeyAction::FsScrubZoomHold.trigger(), KeyTrigger::KeyHold);
            assert!(
                !keymap
                    .binding_conflicts()
                    .iter()
                    .any(|conflict| conflict.action == KeyAction::FsPageNScrollNext
                        || conflict.other_action == Some(KeyAction::FsPageNScrollNext))
            );
        }
    }

    #[test]
    fn key_zoom_defaults_display_and_context_are_complete_and_nonconflicting() {
        for (action, expected) in [
            (
                KeyAction::FsZoomIn,
                vec![Chord::key(KeySlot::Period), Chord::key(KeySlot::NumpadAdd)],
            ),
            (
                KeyAction::FsZoomOut,
                vec![
                    Chord::key(KeySlot::Comma),
                    Chord::key(KeySlot::NumpadSubtract),
                ],
            ),
        ] {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.context(), KeyContext::FsImage);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert_eq!(
                action.press_multiplicity(),
                PressMultiplicity::SinglePerFrame
            );
            assert!(action.is_user_facing());
            assert_eq!(action.default_chords().iter().collect::<Vec<_>>(), expected);
            for removed in [
                Chord::key(KeySlot::Semicolon),
                Chord::key(KeySlot::Minus),
                Chord::shift(KeySlot::Semicolon),
            ] {
                assert!(!action.default_chords().iter().any(|chord| chord == removed));
            }
            assert!(!page_overview_action_allowed(action));
            assert!(
                Keymap::empty()
                    .command_display_rows_for_active_scopes(FS_IMAGE_ACTIVE_SCOPES, false)
                    .iter()
                    .any(|row| row.spec.action == action)
            );
            assert!(
                !Keymap::empty()
                    .command_display_rows_for_active_scopes(FS_VIDEO_ACTIVE_SCOPES, false)
                    .iter()
                    .any(|row| row.spec.action == action)
            );
            for chord in expected {
                assert_eq!(
                    parse_chord_for_action(action, &chord.settings_name()).unwrap(),
                    Some(chord)
                );
                for other in KeyAction::all()
                    .iter()
                    .copied()
                    .filter(|other| *other != action && actions_can_overlap(action, *other))
                {
                    assert!(
                        !other
                            .default_chords()
                            .iter()
                            .any(|candidate| candidate == chord),
                        "{action:?}: {chord:?} conflicts with {other:?}"
                    );
                }
            }
        }
        let plus = Chord::shift(KeySlot::Semicolon);
        assert_eq!(plus.display_name(), "+");
        assert_eq!(plus.settings_name(), "Shift+;");
        for spelling in ["Shift+;", "Shift+Semicolon"] {
            assert_eq!(
                parse_chord_for_action(KeyAction::FsZoomIn, spelling).unwrap(),
                Some(plus)
            );
        }
        assert!(plus.matches_vk_parts(0xBB, false, true, false));
        assert!(Chord::key(KeySlot::Minus).matches_vk_parts(0xBD, false, false, false));
        assert_eq!(
            Chord::ctrl_shift(KeySlot::Semicolon).display_name(),
            "Ctrl++"
        );
        assert_eq!(
            Chord::ctrl_shift(KeySlot::Semicolon).settings_name(),
            "Ctrl+Shift+;"
        );
        assert_eq!(Chord::key(KeySlot::Semicolon).display_name(), ";");
        assert_eq!(
            parse_chord_for_action(KeyAction::FsZoomIn, "+").unwrap(),
            Some(plus)
        );
    }

    #[test]
    fn key_zoom_missing_saved_overrides_inherit_defaults_like_page_overview() {
        let keymap = Keymap::from_ini_str(
            "[FsImage]\nFsCapture = Period\nFsRotateCw = Minus\nFsZoomOut = none\n[FsCommon]\nFsClose = O\n",
        );
        let restored = Keymap::from_settings(&KeymapSettings::from_keymap(&keymap));
        assert_eq!(
            restored.effective_chords(KeyAction::FsZoomIn),
            KeyAction::FsZoomIn
                .default_chords()
                .iter()
                .collect::<Vec<_>>()
        );
        assert!(restored.effective_chords(KeyAction::FsZoomOut).is_empty());
        assert_eq!(
            restored.effective_chords(KeyAction::FsPageOverviewToggle),
            KeyAction::FsPageOverviewToggle
                .default_chords()
                .iter()
                .collect::<Vec<_>>()
        );
        assert!(
            restored
                .binding_conflicts()
                .iter()
                .any(|conflict| conflict.action == KeyAction::FsZoomIn
                    && conflict.other_action == Some(KeyAction::FsCapture)
                    || conflict.action == KeyAction::FsCapture
                        && conflict.other_action == Some(KeyAction::FsZoomIn))
        );
        assert_eq!(
            restored.effective_chords(KeyAction::FsCapture),
            vec![Chord::key(KeySlot::Period)]
        );
    }

    #[test]
    fn page_overview_toggle_saved_key_assignment_keeps_its_id_after_label_change() {
        let settings: KeymapSettings = serde_json::from_str(
            r#"{"overrides":[{"action":"FsPageOverviewToggle","chords":["Ctrl+O"]}]}"#,
        )
        .unwrap();
        let keymap = Keymap::from_settings(&settings);
        let action = KeyAction::FsPageOverviewToggle;
        assert_eq!(action.ini_name(), "FsPageOverviewToggle");
        assert_eq!(
            action.default_chords().iter().collect::<Vec<_>>(),
            vec![Chord::key(KeyName::O)]
        );
        assert_eq!(
            keymap.effective_chords(action),
            vec![Chord::ctrl(KeyName::O)]
        );
        assert_eq!(
            KeymapSettings::from_keymap(&keymap).overrides,
            settings.overrides
        );
    }

    #[cfg(windows)]
    #[test]
    fn key_zoom_native_repeats_are_single_per_frame_and_keep_repeating() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::empty();
        let ctx = egui::Context::default();
        for repeat in [false, true] {
            ctx.begin_pass(Default::default());
            cache_test_keyboard_owner(&ctx);
            let mut edge = ctrl_down_edge(repeat);
            edge.virtual_key = 0xBE;
            edge.ctrl = false;
            edge.shift = false;
            crate::key_input::set_test_frame(vec![edge, edge, edge]);
            assert_eq!(
                keymap.consume_action_press_count(&ctx, KeyAction::FsZoomIn),
                1
            );
            crate::key_input::clear_test_frame();
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[test]
    fn display_chords_roundtrip_all_action_defaults_and_key_slots() {
        for action in KeyAction::all().iter().copied() {
            for chord in action.default_chords().iter() {
                assert_eq!(
                    parse_chord_for_action(action, &chord.display_name()).unwrap(),
                    Some(chord),
                    "{action:?}: {chord:?}"
                );
            }
        }
        for name in enum_variant_names_from_source("KeySlot") {
            let key = KeySlot::parse(&name).unwrap();
            for bits in 0..8 {
                let chord = Chord::new(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, key);
                assert_eq!(
                    parse_chord(&chord.display_name()).unwrap(),
                    chord,
                    "{chord:?}"
                );
            }
        }
        for kind in ModKind::ALL {
            let chord = Chord::modifier(kind);
            assert_eq!(parse_chord(&chord.display_name()).unwrap(), chord);
        }
    }

    #[test]
    fn plus_display_chords_parse_without_changing_storage_or_ini_spelling() {
        for text in ["Shift+;", "Shift+Semicolon", "+"] {
            assert_eq!(
                parse_chord_for_action(KeyAction::FsZoomIn, text).unwrap(),
                Some(Chord::shift(KeySlot::Semicolon))
            );
        }
        for (text, ctrl, alt) in [
            ("+", false, false),
            ("Ctrl++", true, false),
            ("Alt++", false, true),
            ("Ctrl+Alt++", true, true),
        ] {
            let expected = Chord::new(ctrl, true, alt, KeySlot::Semicolon);
            assert_eq!(parse_chord(text).unwrap(), expected);
            let ini = Keymap::from_ini_str(&format!("[FsImage]\nFsZoomIn = {text} ; zoom\n"));
            assert_eq!(
                ini.override_chords(KeyAction::FsZoomIn),
                Some(&[expected][..])
            );
            assert_eq!(parse_chord(&expected.ini_name()).unwrap(), expected);
            assert!(!expected.ini_name().contains(';'));
            assert!(expected.settings_name().ends_with(';'));
        }
        assert_eq!(
            parse_chord("Ctrl+Alt+A").unwrap(),
            Chord::ctrl_alt(KeySlot::A)
        );
        assert_eq!(
            parse_chord("Ctrl+NumpadAdd").unwrap(),
            Chord::ctrl(KeySlot::NumpadAdd)
        );
        for invalid in ["A++", "RightCtrl++", "Ctrl+A++", "++"] {
            assert!(parse_chord(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn ini_chord_names_roundtrip_every_key_slot_without_comment_markers() {
        let mut escaped_slots = Vec::new();
        for name in enum_variant_names_from_source("KeySlot") {
            let key = KeySlot::parse(&name).expect("KeySlot variant has a parsed alias");
            let settings = key.settings_name();
            if settings.contains(';') || settings.contains('#') {
                escaped_slots.push(name.clone());
            }
            for bits in 0..8 {
                let chord = Chord::Key {
                    ctrl: bits & 1 != 0,
                    shift: bits & 2 != 0,
                    alt: bits & 4 != 0,
                    key,
                };
                let ini_name = chord.ini_name();
                assert!(
                    !ini_name.contains(';') && !ini_name.contains('#'),
                    "{chord:?}"
                );
                let parsed = Keymap::from_ini_str(&format!(
                    "[FsImage]\nFsZoomIn = {ini_name} ; description # comment\n"
                ));
                assert_eq!(
                    parsed.override_chords(KeyAction::FsZoomIn),
                    Some(&[chord][..]),
                    "{chord:?}"
                );
                if !chord.settings_name().contains(';') && !chord.settings_name().contains('#') {
                    assert_eq!(ini_name, chord.settings_name());
                }
            }
        }
        // No current KeySlot emits '#'; ';' is the only spelling needing an alias.
        assert_eq!(escaped_slots, vec!["Semicolon"]);
        for kind in ModKind::ALL {
            let chord = Chord::modifier(kind);
            assert_eq!(chord.ini_name(), chord.settings_name());
        }
    }

    #[test]
    fn ini_zoom_template_lines_can_be_uncommented_and_loaded() {
        for template in [Keymap::user_ini_template(), Keymap::default_reference_ini()] {
            let lines = template
                .lines()
                .filter_map(|line| {
                    let line = line.strip_prefix("# ")?;
                    (line.starts_with("FsZoomIn.") || line.starts_with("FsZoomOut."))
                        .then_some(line)
                })
                .collect::<Vec<_>>();
            assert_eq!(lines.len(), 4);
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with("FsZoomIn.1 = . ;"))
            );
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with("FsZoomOut.1 = , ;"))
            );
            let parsed = Keymap::from_ini_str(&format!("[FsImage]\n{}\n", lines.join("\n")));
            assert!(parsed.warnings().is_empty(), "{:?}", parsed.warnings());
            for action in [KeyAction::FsZoomIn, KeyAction::FsZoomOut] {
                assert_eq!(
                    parsed.override_chords(action),
                    Some(
                        action
                            .default_chords()
                            .iter()
                            .collect::<Vec<_>>()
                            .as_slice()
                    )
                );
            }
        }
    }

    #[test]
    fn ini_zoom_legacy_import_preserves_json_semicolon_spelling() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keymap.ini");
        std::fs::write(
            &path,
            "[FsImage]\nFsZoomIn.1 = Shift+Semicolon ; zoom in\nFsZoomIn.2 = Semicolon # alias\n",
        )
        .unwrap();
        let mut settings = KeymapSettings::default();
        let imported = settings.import_legacy_ini_if_needed(&path);
        assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
        let binding = settings
            .overrides
            .iter()
            .find(|binding| binding.action == "FsZoomIn")
            .unwrap();
        assert_eq!(binding.chords, vec!["Shift+;", ";"]);
        let json = serde_json::to_string(&settings).unwrap();
        let restored = Keymap::from_settings(&serde_json::from_str(&json).unwrap());
        assert_eq!(
            restored.override_chords(KeyAction::FsZoomIn),
            Some(
                &[
                    Chord::shift(KeySlot::Semicolon),
                    Chord::key(KeySlot::Semicolon)
                ][..]
            )
        );
    }

    /// `docs/keymap.ini.default` は生成物と一致していなければならない。
    ///
    /// 手で維持していたので、`KeyAction` を足したときに書き忘れると黙ってずれる
    /// (利用者はこのファイルを既定キーの正本として読む)。`UPDATE_KEYMAP_DEFAULT=1` で
    /// 書き直せる。
    #[test]
    fn the_checked_in_default_keymap_matches_what_the_app_writes() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("docs")
            .join("keymap.ini.default");
        let generated = Keymap::default_reference_ini();
        if std::env::var("UPDATE_KEYMAP_DEFAULT").is_ok() {
            std::fs::write(&path, generated.as_bytes()).expect("write default keymap");
            return;
        }
        let checked_in = std::fs::read_to_string(&path).expect("read docs/keymap.ini.default");
        // 改行だけの差は無視する (git の autocrlf で往復するため)。
        let normalize = |text: &str| text.replace('\r', "");
        assert_eq!(
            normalize(&checked_in),
            normalize(&generated),
            "docs/keymap.ini.default が古い。UPDATE_KEYMAP_DEFAULT=1 cargo test で更新すること"
        );
    }

    #[test]
    fn default_reference_ini_is_parseable_and_comment_only() {
        let default_ini = Keymap::default_reference_ini();
        assert!(default_ini.contains("keymap.ini.default"));
        assert!(default_ini.contains("参照用です。このファイルは編集しないでください。"));
        assert!(default_ini.contains("[Rating] ; レーティング"));
        assert!(
            default_ini
                .contains("# RatingContainerClear = Shift+F6 ; レーティングを解除する（コンテナ）")
        );
        assert!(default_ini.contains("# GridOpenCurrentDriveRoot = none"));
        assert!(default_ini.contains("# GridSwitchDriveD = none"));
        assert!(default_ini.contains("# GridToggleStackMode = none ; スタック表示を切り替える"));
        assert!(default_ini.contains("# FsSlideshow = S"));
        assert!(default_ini.contains("# TextRedo.1 = Ctrl+Y"));
        assert!(!default_ini.contains("\nFsSlideshow = S"));

        let keymap = Keymap::from_ini_str(&default_ini);
        assert!(
            keymap.warnings().is_empty(),
            "unexpected warnings: {:?}",
            keymap.warnings()
        );
        assert!(keymap.overrides.is_empty());
    }

    #[test]
    fn collection_add_actions_have_empty_defaults_and_distinct_contexts() {
        let actions = [
            (KeyAction::GridAddToCollectionTarget, KeyContext::Grid),
            (KeyAction::FsAddToCollectionTarget, KeyContext::FsImage),
            (KeyAction::VideoAddToCollectionTarget, KeyContext::FsVideo),
        ];
        let default = Keymap::default();
        for (action, context) in actions {
            assert_eq!(action.context(), context);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(default.effective_chords(action).is_empty());
            let configured = Keymap::from_ini_str(&format!(
                "[{}]\n{} = F13\n",
                context.ini_name(),
                action.ini_name()
            ));
            assert!(configured.warnings().is_empty());
            assert_eq!(
                configured.effective_chords(action),
                vec![Chord::key(KeyName::F13)]
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn configured_collection_add_actions_consume_one_egui_press() {
        let _serial = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        for (section, action) in [
            ("Grid", KeyAction::GridAddToCollectionTarget),
            ("FsImage", KeyAction::FsAddToCollectionTarget),
            ("FsVideo", KeyAction::VideoAddToCollectionTarget),
        ] {
            let keymap =
                Keymap::from_ini_str(&format!("[{section}]\n{} = F13\n", action.ini_name()));
            let ctx = egui::Context::default();
            begin_key_pass(&ctx, egui::Key::F13, egui::Modifiers::NONE);
            assert!(keymap.consume_action_no_repeat(&ctx, action));
            assert!(!keymap.consume_action_no_repeat(&ctx, action));
            ctx.end_pass().drop_without_applying_deltas();
        }
    }

    #[test]
    fn write_user_ini_if_missing_does_not_overwrite_existing_file() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("miv-keymap-test-{}-{stamp}", std::process::id()));
        let path = dir.join("mimageviewer").join("keymap.ini");

        assert!(Keymap::write_user_ini_if_missing(&path).unwrap());
        let generated = std::fs::read_to_string(&path).unwrap();
        assert!(generated.contains("# GlobalLocalSearch = Ctrl+F"));

        std::fs::write(&path, "sentinel").unwrap();
        assert!(!Keymap::write_user_ini_if_missing(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "sentinel");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn write_default_reference_ini_overwrites_stale_file() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("miv-keymap-test-{}-{stamp}", std::process::id()));
        let path = dir.join("mimageviewer").join("keymap.ini.default");

        assert!(Keymap::write_default_reference_ini(&path).unwrap());
        let generated = std::fs::read_to_string(&path).unwrap();
        assert!(generated.contains("keymap.ini.default"));
        assert!(generated.contains("# GlobalLocalSearch = Ctrl+F"));

        std::fs::write(&path, "stale").unwrap();
        assert!(Keymap::write_default_reference_ini(&path).unwrap());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            Keymap::default_reference_ini()
        );
        assert!(!Keymap::write_default_reference_ini(&path).unwrap());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cvd_sim_actions_registration_defaults_and_admission_are_complete() {
        let actions = crate::app::App::CVD_SIM_ACTIONS;
        let keymap = Keymap::empty();
        for action in actions {
            assert!(ALL_ACTIONS.contains(&action));
            assert_eq!(action.context(), KeyContext::Global);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(native_video_shortcut_action(action));
            assert!(page_overview_action_allowed(action));
            assert_eq!(
                Keymap::from_ini_str(&format!("[Global]\n{} = F24\n", action.ini_name()))
                    .effective_chords(action),
                vec![Chord::key(KeyName::F24)]
            );
            assert!(
                !keymap
                    .binding_conflicts()
                    .iter()
                    .any(|conflict| conflict.action == action
                        || conflict.other_action == Some(action))
            );
        }
        assert_eq!(
            KeyAction::ViewCvdSimToggle
                .default_chords()
                .iter()
                .collect::<Vec<_>>(),
            vec![Chord::ctrl_alt(KeyName::V)]
        );
        for action in actions.into_iter().skip(1) {
            assert!(action.default_chords().is_empty());
        }
    }

    #[test]
    fn bundled_keymap_default_matches_generated_reference() {
        let bundled = include_str!("../docs/keymap.ini.default").replace("\r\n", "\n");
        assert_eq!(bundled, Keymap::default_reference_ini());
    }

    #[test]
    fn keymap_settings_roundtrip_overrides_and_none() {
        let keymap = Keymap::from_ini_str(
            "[Grid]\n\
             GridPin = F13\n\
             GridToggleStackMode = Ctrl+Shift+S\n\
             [FsImage]\n\
             FsSlideshow = none\n\
             FsPixelGrid = Ro\n",
        );
        let settings = KeymapSettings::from_keymap(&keymap);
        assert!(settings.legacy_ini_migration_done);
        assert_eq!(settings.overrides.len(), 4);
        assert!(settings.overrides.iter().any(|binding| {
            binding.action == "FsPixelGrid" && binding.chords == vec!["Ro".to_string()]
        }));

        let restored = Keymap::from_settings(&settings);
        assert_eq!(
            restored.effective_chords(KeyAction::GridPin),
            vec![Chord::key(KeyName::F13)]
        );
        assert_eq!(
            restored.effective_chords(KeyAction::GridToggleStackMode),
            vec![Chord::ctrl_shift(KeyName::S)]
        );
        assert!(restored.effective_chords(KeyAction::FsSlideshow).is_empty());
    }

    #[test]
    fn grid_column_actions_11_to_20_roundtrip_from_ini_through_settings() {
        let mut ini = String::from("[Grid]\n");
        for cols in 11..=20 {
            ini.push_str(&format!("GridColumnCount{cols} = F{}\n", cols + 2));
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keymap.ini");
        std::fs::write(&path, ini).unwrap();
        let parsed = Keymap::load_from_file(&path);
        assert!(parsed.warnings().is_empty(), "{:?}", parsed.warnings());
        let settings = KeymapSettings::from_keymap(&parsed);
        let restored = Keymap::from_settings(&settings);
        for cols in 11..=20 {
            let name = format!("GridColumnCount{cols}");
            let action = KeyAction::from_ini_name(&name).expect("registered action");
            assert_eq!(action.context(), KeyContext::Grid);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().is_empty());
            assert_eq!(
                parsed.effective_chords(action),
                restored.effective_chords(action)
            );
            assert_eq!(
                settings
                    .overrides
                    .iter()
                    .filter(|row| row.action == name)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn saved_position_clear_actions_are_unassigned_global_and_roundtrip_ini_and_settings() {
        let actions = [
            KeyAction::ClearVideoMediaMemory,
            KeyAction::ClearBookResumePositions,
        ];
        let ini = "[Global]\nClearVideoMediaMemory = F16\nClearBookResumePositions = F17\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keymap.ini");
        std::fs::write(&path, ini).unwrap();
        let parsed = Keymap::load_from_file(&path);
        assert!(parsed.warnings().is_empty());
        let settings = KeymapSettings::from_keymap(&parsed);
        let encoded = serde_json::to_string(&settings).unwrap();
        let restored = Keymap::from_settings(&serde_json::from_str(&encoded).unwrap());
        for (action, key) in actions.into_iter().zip([KeyName::F16, KeyName::F17]) {
            assert!(ALL_ACTIONS.contains(&action));
            assert_eq!(action.context(), KeyContext::Global);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().is_empty());
            assert!(Keymap::empty().effective_chords(action).is_empty());
            assert_eq!(restored.effective_chords(action), vec![Chord::key(key)]);
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
            assert!(
                Keymap::default_reference_ini()
                    .contains(&format!("# {} = none", action.ini_name()))
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn saved_position_clear_bindings_reach_native_forwarding_and_egui_once() {
        let _guard = crate::key_input::lock_test_input();
        let _clear = ClearTestKeyFrame;
        let keymap = Keymap::from_ini_str(
            "[Global]\nClearVideoMediaMemory = F16\nClearBookResumePositions = F17\nToggleOtherMediaPlayback = F18\n",
        );
        keymap.install_global_native_video_shortcuts();
        for (action, key, vk) in [
            (KeyAction::ClearVideoMediaMemory, egui::Key::F16, 0x7f),
            (KeyAction::ClearBookResumePositions, egui::Key::F17, 0x80),
            (KeyAction::ToggleOtherMediaPlayback, egui::Key::F18, 0x81),
        ] {
            let ctx = egui::Context::default();
            begin_key_pass(&ctx, key, egui::Modifiers::NONE);
            assert!(keymap.consume_action_no_repeat(&ctx, action));
            assert!(!keymap.consume_action_no_repeat(&ctx, action));
            ctx.end_pass().drop_without_applying_deltas();
            let native = crate::video::native_window::NativeVideoKeyEvent {
                receipt: crate::mouse_seek_debug::test_receipt(1),
                virtual_key: vk,
                scan_code: 0,
                extended: false,
                shift: false,
                ctrl: false,
                alt: false,
                repeat: false,
            };
            assert!(native_video_fullscreen_shortcut_key(&native));
        }
        Keymap::empty().install_global_native_video_shortcuts();
    }

    #[test]
    fn original_preview_right_ctrl_ini_roundtrips_through_settings() {
        let keymap = Keymap::from_ini_str("[FsImage]\nFsOriginalPreviewHold = RightCtrl\n");
        assert!(keymap.warnings().is_empty(), "{:?}", keymap.warnings());
        let settings = KeymapSettings::from_keymap(&keymap);
        assert!(settings.overrides.iter().any(|binding| {
            binding.action == "FsOriginalPreviewHold"
                && binding.chords == vec!["RightCtrl".to_string()]
        }));
        assert_eq!(
            Keymap::from_settings(&settings).effective_chords(KeyAction::FsOriginalPreviewHold),
            vec![Chord::modifier(ModKind::RightCtrl)]
        );
    }

    #[test]
    fn legacy_modifier_hold_ini_without_right_variants_still_loads() {
        let keymap = Keymap::from_ini_str("[FsImage]\nFsNavigatorHold = Ctrl\nFsLoupeHold = Alt\n");
        assert!(keymap.warnings().is_empty(), "{:?}", keymap.warnings());
        assert_eq!(
            keymap.effective_chords(KeyAction::FsNavigatorHold),
            vec![Chord::modifier(ModKind::Ctrl)]
        );
        assert_eq!(
            keymap.effective_chords(KeyAction::FsLoupeHold),
            vec![Chord::modifier(ModKind::Alt)]
        );
        // FsOriginalPreviewHold 自体が存在しない旧ファイルでも、新しい既定値を補う。
        assert_eq!(
            keymap.effective_chords(KeyAction::FsOriginalPreviewHold),
            vec![Chord::modifier(ModKind::RightCtrl)]
        );
    }

    #[test]
    fn original_preview_hold_can_be_disabled() {
        let mut settings = KeymapSettings::default();
        settings.disable_action(KeyAction::FsOriginalPreviewHold);
        assert!(
            Keymap::from_settings(&settings)
                .effective_chords(KeyAction::FsOriginalPreviewHold)
                .is_empty()
        );
    }

    #[test]
    fn keymap_settings_edit_helpers_set_disable_and_restore_default() {
        let mut settings = KeymapSettings::default();
        settings.set_override_chords(
            KeyAction::GridToggleStackMode,
            vec![
                Chord::ctrl_shift(KeyName::S),
                Chord::key(KeyName::F13),
                Chord::key(KeyName::IntlYen),
            ],
        );
        assert_eq!(
            settings.override_chord_labels(KeyAction::GridToggleStackMode),
            Some(vec![
                "Ctrl+Shift+S".to_string(),
                "F13".to_string(),
                "￥".to_string()
            ])
        );
        assert!(settings.overrides.iter().any(|binding| {
            binding.action == "GridToggleStackMode" && binding.chords.contains(&"Yen".to_string())
        }));
        settings.set_override_chords(
            KeyAction::GridToggleStackMode,
            vec![Chord::key(KeyName::IntlRo)],
        );
        assert_eq!(
            settings.override_chord_labels(KeyAction::GridToggleStackMode),
            Some(vec!["＼".to_string()])
        );
        let keymap = Keymap::from_settings(&settings);
        assert_eq!(
            keymap.effective_chords(KeyAction::GridToggleStackMode),
            vec![Chord::key(KeyName::IntlRo)]
        );

        settings.disable_action(KeyAction::GridToggleStackMode);
        assert_eq!(
            settings.override_chord_labels(KeyAction::GridToggleStackMode),
            Some(Vec::new())
        );
        let keymap = Keymap::from_settings(&settings);
        assert!(
            keymap
                .effective_chords(KeyAction::GridToggleStackMode)
                .is_empty()
        );

        settings.remove_override(KeyAction::GridToggleStackMode);
        assert_eq!(
            settings.override_chord_labels(KeyAction::GridToggleStackMode),
            None
        );
        let keymap = Keymap::from_settings(&settings);
        assert!(
            keymap
                .effective_chords(KeyAction::GridToggleStackMode)
                .is_empty()
        );

        settings.set_override_chords(KeyAction::GridPin, vec![Chord::key(KeyName::F13)]);
        assert_eq!(
            Keymap::from_settings(&settings).effective_chords(KeyAction::GridPin),
            vec![Chord::key(KeyName::F13)]
        );
        settings.remove_override(KeyAction::GridPin);
        assert_eq!(
            Keymap::from_settings(&settings).effective_chords(KeyAction::GridPin),
            vec![Chord::key(KeyName::P)]
        );
    }

    #[test]
    fn parse_chord_for_action_validates_trigger_shape() {
        assert_eq!(
            parse_chord_for_action(KeyAction::GridPin, "F13"),
            Ok(Some(Chord::key(KeyName::F13)))
        );
        assert_eq!(parse_chord_for_action(KeyAction::GridPin, "none"), Ok(None));
        assert!(parse_chord_for_action(KeyAction::FsLoupeHold, "Ctrl+F13").is_err());
        for name in ["RightCtrl", "RightShift", "RightAlt"] {
            assert!(
                parse_chord_for_action(KeyAction::FsOriginalPreviewHold, name)
                    .unwrap()
                    .is_some()
            );
        }
        assert!(
            parse_chord_for_action(KeyAction::FsOriginalPreviewHold, "RightCtrl+RightShift")
                .is_err()
        );
        assert!(parse_chord_for_action(KeyAction::EraseSpacePan, "Ctrl+Space").is_err());
    }

    #[test]
    fn keymap_settings_warn_and_ignore_invalid_entries() {
        let settings = KeymapSettings {
            overrides: vec![
                KeyBindingOverride {
                    action: "NoSuchAction".to_string(),
                    chords: vec!["F13".to_string()],
                },
                KeyBindingOverride {
                    action: "FsLoupeHold".to_string(),
                    chords: vec!["Ctrl+F13".to_string()],
                },
            ],
            legacy_ini_migration_done: true,
            legacy_ini_backup: None,
        };
        let keymap = Keymap::from_settings(&settings);
        assert!(keymap.override_chords(KeyAction::FsLoupeHold).is_none());
        assert!(
            keymap
                .warnings()
                .iter()
                .any(|warning| warning.contains("unknown key action"))
        );
        assert!(
            keymap
                .warnings()
                .iter()
                .any(|warning| warning.contains("ModifierHold actions"))
        );
    }

    #[test]
    fn legacy_keymap_ini_imports_once_and_renames_file_after_backup_request() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("keymap.ini");
        std::fs::write(
            &path,
            "[Grid]\nGridPin = F13\nGridToggleStackMode = Ctrl+Shift+S\n",
        )
        .unwrap();

        let mut settings = KeymapSettings::default();
        let result = settings.import_legacy_ini_if_needed(&path);
        assert!(result.changed);
        assert!(result.imported);
        assert!(result.backup_path.is_none());
        assert!(path.exists());
        assert!(settings.legacy_ini_migration_done);
        assert!(settings.legacy_ini_backup.is_none());

        let restored = Keymap::from_settings(&settings);
        assert_eq!(
            restored.effective_chords(KeyAction::GridPin),
            vec![Chord::key(KeyName::F13)]
        );
        assert_eq!(
            restored.effective_chords(KeyAction::GridToggleStackMode),
            vec![Chord::ctrl_shift(KeyName::S)]
        );

        let backup = settings.rename_imported_legacy_ini(&path);
        let backup_path = backup.backup_path.expect("backup path");
        assert!(backup.changed);
        assert!(!path.exists());
        assert!(backup_path.exists());
        assert!(backup_path.ends_with("keymap.ini.imported.bak"));
        assert_eq!(
            settings.legacy_ini_backup.as_deref(),
            Some(backup_path.to_string_lossy().as_ref())
        );

        let second = settings.import_legacy_ini_if_needed(&path);
        assert!(!second.changed);
        assert!(!second.imported);
    }

    #[test]
    fn legacy_keymap_ini_missing_marks_migration_done() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("keymap.ini");
        let mut settings = KeymapSettings::default();
        let result = settings.import_legacy_ini_if_needed(&path);
        assert!(result.changed);
        assert!(!result.imported);
        assert!(settings.legacy_ini_migration_done);
        assert!(settings.overrides.is_empty());
    }
}

#[cfg(test)]
mod local_search_history_tests {
    use super::*;
    use crate::keyboard_input::{self, KeyboardOwner, TextInputPhase};

    #[test]
    fn section1705_text_history_permit_preserves_editor_keys_ime_and_other_widgets() {
        let _input = crate::key_input::lock_test_input();
        let field = egui::Id::unique("local-field");
        for (phase, requested, modifiers, ini, expected) in [
            (
                TextInputPhase::Focused,
                field,
                egui::Modifiers::ALT,
                "",
                true,
            ),
            (
                TextInputPhase::PendingFocus,
                field,
                egui::Modifiers::ALT,
                "",
                true,
            ),
            (
                TextInputPhase::FocusRecovery,
                field,
                egui::Modifiers::ALT,
                "",
                true,
            ),
            (
                TextInputPhase::ImeComposing,
                field,
                egui::Modifiers::ALT,
                "",
                false,
            ),
            (
                TextInputPhase::Focused,
                field.with("other"),
                egui::Modifiers::ALT,
                "",
                false,
            ),
            (
                TextInputPhase::Focused,
                field,
                egui::Modifiers::NONE,
                "[Grid]\nGridHistoryBack = Left\n",
                false,
            ),
            (
                TextInputPhase::Focused,
                field,
                egui::Modifiers::CTRL,
                "[Grid]\nGridHistoryBack = Ctrl+Left\n",
                false,
            ),
            (
                TextInputPhase::Focused,
                field,
                egui::Modifiers {
                    ctrl: true,
                    alt: true,
                    ..egui::Modifiers::NONE
                },
                "[Grid]\nGridHistoryBack = Ctrl+Alt+Left\n",
                false,
            ),
        ] {
            let ctx = egui::Context::default();
            ctx.begin_pass(egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::ArrowLeft,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            });
            keyboard_input::cache_keyboard_owner(
                &ctx,
                KeyboardOwner::TextInput {
                    viewport: ctx.viewport_id(),
                    widget_id: field,
                    phase,
                },
            );
            let keymap = Keymap::from_ini_str(ini);
            let matched =
                keyboard_input::text_input_history_permit(&ctx, requested).is_some_and(|permit| {
                    keymap.consume_text_input_history_action(
                        &ctx,
                        KeyAction::GridHistoryBack,
                        permit,
                    )
                });
            assert_eq!(matched, expected, "{phase:?} {ini}");
            assert_eq!(
                ctx.input(|input| input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Key { pressed: true, .. }))),
                !expected
            );
            ctx.end_pass().drop_without_applying_deltas();
        }
    }
}

#[cfg(test)]
mod playback_speed_tests {
    use super::*;

    #[test]
    fn playback_speed_actions_inventory_ini_rebind_unbind_and_default_conflicts() {
        let actions = [
            KeyAction::VideoSpeedUp,
            KeyAction::VideoSpeedDown,
            KeyAction::VideoSpeedFineUp,
            KeyAction::VideoSpeedFineDown,
            KeyAction::VideoSpeedReset,
            KeyAction::VideoSpeedCycle,
        ];
        let defaults = Keymap::empty();
        assert!(
            defaults
                .binding_conflicts_for_effective_bindings()
                .is_empty()
        );
        // Explicit defaults exercise the conflict detector without its no-overrides fast path.
        let explicit = Keymap::from_ini_str(
            "[FsVideo]\nVideoSpeedUp = ]\nVideoSpeedDown = [\nVideoAbRepeat = Shift+L\n",
        );
        assert!(
            explicit.binding_conflicts().is_empty(),
            "{:?}",
            explicit.binding_conflicts()
        );
        for action in actions {
            assert!(ALL_ACTIONS.contains(&action));
            assert_eq!(KeyAction::from_ini_name(action.ini_name()), Some(action));
            assert_eq!(action.context(), KeyContext::FsVideo);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(native_video_shortcut_action(action));
            assert!(
                defaults
                    .command_display_rows_for_active_scopes(FS_VIDEO_ACTIVE_SCOPES, true)
                    .iter()
                    .any(|r| r.spec.action == action)
            );
            let ini = format!("[FsVideo]\n{} = F16\n", action.ini_name());
            let rebound = Keymap::from_ini_str(&ini);
            assert!(rebound.warnings().is_empty());
            let restored = Keymap::from_settings(
                &serde_json::from_str(
                    &serde_json::to_string(&KeymapSettings::from_keymap(&rebound)).unwrap(),
                )
                .unwrap(),
            );
            assert_eq!(
                restored.effective_chords(action),
                vec![Chord::key(KeyName::F16)]
            );
            assert!(
                Keymap::from_ini_str(&format!("[FsVideo]\n{} = none\n", action.ini_name()))
                    .effective_chords(action)
                    .is_empty()
            );
        }
        assert!(
            defaults
                .effective_chords(KeyAction::VideoSpeedReset)
                .is_empty()
        );
        assert!(
            defaults
                .effective_chords(KeyAction::VideoSpeedCycle)
                .is_empty()
        );
    }

    #[test]
    fn speed_fine_1438_key_actions_are_unassigned_and_match_coarse_metadata() {
        let defaults = Keymap::empty();
        for (coarse, fine) in [
            (KeyAction::VideoSpeedUp, KeyAction::VideoSpeedFineUp),
            (KeyAction::VideoSpeedDown, KeyAction::VideoSpeedFineDown),
        ] {
            assert_eq!(fine.context(), coarse.context());
            assert_eq!(fine.trigger(), coarse.trigger());
            assert_eq!(fine.assignment_category(), coarse.assignment_category());
            assert_eq!(fine.is_user_facing(), coarse.is_user_facing());
            assert!(defaults.effective_chords(fine).is_empty());
            assert!(native_video_shortcut_action(fine));
        }
    }

    #[test]
    fn playback_speed_brackets_us_jis_vk_and_scan_code() {
        for (action, vk, scans) in [
            (KeyAction::VideoSpeedDown, 0xDB, [0x1A, 0x1B]),
            (KeyAction::VideoSpeedUp, 0xDD, [0x1B, 0x2B]),
        ] {
            let chords = Keymap::empty().effective_chords(action);
            assert_eq!(chords.len(), 1);
            for scan in scans {
                assert!(chords[0].matches_win32_parts(vk, scan, false, false, false, false));
                assert!(!chords[0].matches_win32_parts(vk, scan, false, true, false, false));
                assert!(!chords[0].matches_win32_parts(vk, scan, false, false, true, false));
                assert!(!chords[0].matches_win32_parts(vk, scan, false, false, false, true));
            }
        }
    }
}

#[cfg(test)]
#[path = "keymap/shortcut_literal_tests.rs"]
mod shortcut_literal_tests;

#[cfg(test)]
mod help_manual_tests {
    use super::*;

    #[test]
    fn help_manual_action_and_menu_roundtrip_without_default_key() {
        let action = KeyAction::GridHelpAskManual;
        assert_eq!(action.ini_name(), "GridHelpAskManual");
        assert_eq!(action.context(), KeyContext::Grid);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert_eq!(action.default_chords().iter().count(), 0);
        assert!(ALL_ACTIONS.contains(&action));
        let keymap = Keymap::from_ini_str("[Grid]\nGridHelpAskManual = F20\n");
        assert!(keymap.warnings().is_empty());
        let restored = Keymap::from_settings(&KeymapSettings::from_keymap(&keymap));
        assert_eq!(
            keymap.effective_chords(action),
            restored.effective_chords(action)
        );
        assert_eq!(
            menu_command_spec(MenuCommandId::HelpAskManual)
                .unwrap()
                .action,
            Some(action)
        );
        assert_eq!(
            MenuCommandId::parse_stable_name("HelpAskManual"),
            Some(MenuCommandId::HelpAskManual)
        );
        let layout = resolve_menu_layout(&MenuLayoutSettings {
            command_order: vec![MenuCommandOrderSettings {
                parent: "Help".into(),
                commands: vec!["HelpAbout".into(), "HelpOpenManual".into()],
            }],
            ..Default::default()
        });
        let help = layout
            .menus
            .iter()
            .find(|m| m.id == TopMenuId::Help)
            .unwrap();
        assert_eq!(
            help.commands[..2],
            [MenuCommandId::HelpAbout, MenuCommandId::HelpOpenManual]
        );
        assert!(help.commands.contains(&MenuCommandId::HelpAskManual));
    }
}

#[cfg(test)]
mod arrow_owner_1212_tests {
    use super::*;
    #[test]
    fn arrow_owner_1212_candidates_rebuild_on_apply_and_cancel() {
        let base = Keymap::default();
        let mut settings = KeymapSettings::default();
        settings.set_override_chords(KeyAction::FsRotateCw, vec![Chord::key(KeyName::Right)]);
        let changed = Keymap::from_settings(&settings);
        assert!(
            changed
                .plain_arrow_candidates(KeyName::Right)
                .contains(&KeyAction::FsRotateCw)
        );
        assert_eq!(
            base.plain_arrow_candidates(KeyName::Right),
            Keymap::from_settings(&KeymapSettings::default())
                .plain_arrow_candidates(KeyName::Right)
        );
        assert!(
            !base
                .plain_arrow_candidates(KeyName::Right)
                .contains(&KeyAction::FsRotateCw)
        );
    }
    #[test]
    fn arrow_owner_1212_presentation_keeps_raw_exit_conflicts() {
        let map = Keymap::from_ini_str("[FsImage]\nFsClose = Right\n[FsVideo]\nVideoMute = Up\n");
        assert!(
            map.binding_conflicts()
                .iter()
                .any(|c| c.action == KeyAction::FsClose)
        );
        assert!(
            !map.presented_binding_conflicts()
                .iter()
                .any(|c| c.reserved_kind == Some(ReservedBindingKind::PlainArrowNavigation))
        );
        assert_eq!(
            Keymap::plain_arrow_notice(KeyAction::FsClose, Chord::key(KeyName::Right)),
            PlainArrowNotice::ReplacesNavigation
        );
        assert_eq!(
            Keymap::plain_arrow_notice(KeyAction::VideoMute, Chord::key(KeyName::Up)),
            PlainArrowNotice::None
        );
        assert_eq!(
            Keymap::plain_arrow_notice(KeyAction::GridSelectAll, Chord::key(KeyName::Right)),
            PlainArrowNotice::Conflict
        );
    }
    #[test]
    fn arrow_owner_1212_help_keeps_opposite_and_modified_directions() {
        let map = Keymap::from_ini_str("[FsImage]\nFsRotateCw = Right\nFsZoomIn = Up\n");
        let rows = map.arrow_help_rows(
            OperationScreenId::Image,
            "\u{2190} / \u{2192} / Shift+\u{2191} / Shift+\u{2193}",
            "fixed",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            (
                "\u{2190} / Shift+\u{2191} / Shift+\u{2193}".to_owned(),
                "fixed".to_owned()
            )
        );
        assert_eq!(
            rows[1],
            (
                "\u{2192}".to_owned(),
                KeyAction::FsRotateCw.description().to_owned()
            )
        );
    }
    #[cfg(windows)]
    #[test]
    fn arrow_owner_1212_gate_accepts_only_unconsumed_same_viewport_win32_arrows() {
        let _serial = crate::key_input::lock_test_input();
        struct Cleanup;
        impl Drop for Cleanup {
            fn drop(&mut self) {
                crate::key_input::clear_test_frame();
            }
        }
        let _cleanup = Cleanup;
        let ctx = egui::Context::default();
        let map = Keymap::default();
        let edge = crate::key_input::KeyEdge {
            operation_id: crate::key_input::KeyOperationId::unassigned(),
            source_hwnd: 1,
            source_viewport: egui::ViewportId::ROOT,
            virtual_key: 0x27,
            scan_code: 0x4d,
            extended: true,
            pressed: true,
            repeat: false,
            ctrl: false,
            shift: false,
            alt: false,
        };
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            crate::key_input::set_test_frame_for_viewport(ctx.viewport_id(), vec![edge]);
            assert!(map.plain_arrow_press_in_pass(ctx, KeyName::Right));
            assert!(!map.plain_arrow_press_in_pass(ctx, KeyName::Left));
            assert!(crate::key_input::consume_key_down(
                ctx.viewport_id(),
                true,
                |_| true
            ));
            assert!(!map.plain_arrow_press_in_pass(ctx, KeyName::Right));
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    }
}

#[cfg(test)]
pub(crate) mod arrow_query_probe {
    use super::KeyAction;
    std::thread_local! { static QUERIES: std::cell::RefCell<Option<Vec<KeyAction>>> = const { std::cell::RefCell::new(None) }; }
    pub(crate) fn record(action: KeyAction) {
        QUERIES.with_borrow_mut(|queries| {
            if let Some(queries) = queries {
                queries.push(action);
            }
        });
    }
    pub(crate) fn capture(run: impl FnOnce()) -> Vec<KeyAction> {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                QUERIES.with_borrow_mut(|queries| *queries = None);
            }
        }
        QUERIES.with_borrow_mut(|queries| {
            assert!(queries.is_none());
            *queries = Some(Vec::new());
        });
        let _reset = Reset;
        run();
        QUERIES.with_borrow_mut(|queries| queries.take().unwrap())
    }
}

#[cfg(test)]
mod d2_context_command_tests {
    use super::*;
    #[test]
    fn d2_context_commands_have_unbound_press_metadata_and_only_connected_screens() {
        use KeyAction::*;
        let rows = [
            (GridOpenFolderInExplorer, KeyContext::Grid),
            (GridJumpToFolder, KeyContext::Grid),
            (GridJumpToBookFolder, KeyContext::Grid),
            (GridCopyEditBundle, KeyContext::Grid),
            (GridPasteEditBundle, KeyContext::Grid),
            (FsOpenFolderInExplorer, KeyContext::FsCommon),
            (FsCopyEditBundle, KeyContext::FsImage),
            (FsPasteEditBundle, KeyContext::FsImage),
        ];
        let defaults = Keymap::default();
        let mut failures = Vec::new();
        for (action, context) in rows {
            if action.context() != context
                || action.trigger() != KeyTrigger::Press
                || !action.is_user_facing()
                || !action.default_chords().is_empty()
                || !defaults.effective_chords(action).is_empty()
                || KeyAction::parse_ini_name(action.ini_name()) != Some(action)
            {
                failures.push(format!("{action:?}: metadata"));
            }
            let ini = format!("[{}]\n{} = F16\n", context.ini_name(), action.ini_name());
            let rebound = Keymap::from_ini_str(&ini);
            if rebound
                .effective_chords(action)
                .iter()
                .map(|chord| chord.ini_name())
                .collect::<Vec<_>>()
                != vec!["F16".to_owned()]
            {
                failures.push(format!("{action:?}: rebind"));
            }
            for screen in OPERATION_SCREENS {
                let expected = if context == KeyContext::Grid {
                    screen.name == "grid"
                } else {
                    screen.name == "image_fullscreen"
                        || action == FsOpenFolderInExplorer && screen.name == "video_fullscreen"
                };
                if action_active_on_screen(action, screen.name) != expected {
                    failures.push(format!("{action:?}/{}: unexpected screen", screen.name));
                }
            }
            if !Keymap::default_reference_ini().contains(&format!(
                "# {} = none ; {}\n",
                action.ini_name(),
                action.description()
            )) {
                failures.push(format!("{action:?}: default reference"));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

/// Numbered operation families used only by the customization UI.
pub struct OperationFamily {
    pub title: &'static str,
    pub actions: &'static [KeyAction],
}
pub const OPERATION_FAMILIES: &[OperationFamily] = &[
    OperationFamily {
        title: "スクリプト操作 1〜20",
        actions: &[
            KeyAction::ScriptSlot1,
            KeyAction::ScriptSlot2,
            KeyAction::ScriptSlot3,
            KeyAction::ScriptSlot4,
            KeyAction::ScriptSlot5,
            KeyAction::ScriptSlot6,
            KeyAction::ScriptSlot7,
            KeyAction::ScriptSlot8,
            KeyAction::ScriptSlot9,
            KeyAction::ScriptSlot10,
            KeyAction::ScriptSlot11,
            KeyAction::ScriptSlot12,
            KeyAction::ScriptSlot13,
            KeyAction::ScriptSlot14,
            KeyAction::ScriptSlot15,
            KeyAction::ScriptSlot16,
            KeyAction::ScriptSlot17,
            KeyAction::ScriptSlot18,
            KeyAction::ScriptSlot19,
            KeyAction::ScriptSlot20,
        ],
    },
    OperationFamily {
        title: "スクリプト操作 1〜20",
        actions: &[
            KeyAction::GridScriptSlot1,
            KeyAction::GridScriptSlot2,
            KeyAction::GridScriptSlot3,
            KeyAction::GridScriptSlot4,
            KeyAction::GridScriptSlot5,
            KeyAction::GridScriptSlot6,
            KeyAction::GridScriptSlot7,
            KeyAction::GridScriptSlot8,
            KeyAction::GridScriptSlot9,
            KeyAction::GridScriptSlot10,
            KeyAction::GridScriptSlot11,
            KeyAction::GridScriptSlot12,
            KeyAction::GridScriptSlot13,
            KeyAction::GridScriptSlot14,
            KeyAction::GridScriptSlot15,
            KeyAction::GridScriptSlot16,
            KeyAction::GridScriptSlot17,
            KeyAction::GridScriptSlot18,
            KeyAction::GridScriptSlot19,
            KeyAction::GridScriptSlot20,
        ],
    },
    OperationFamily {
        title: "スクリプト操作 1〜20",
        actions: &[
            KeyAction::FsImageScriptSlot1,
            KeyAction::FsImageScriptSlot2,
            KeyAction::FsImageScriptSlot3,
            KeyAction::FsImageScriptSlot4,
            KeyAction::FsImageScriptSlot5,
            KeyAction::FsImageScriptSlot6,
            KeyAction::FsImageScriptSlot7,
            KeyAction::FsImageScriptSlot8,
            KeyAction::FsImageScriptSlot9,
            KeyAction::FsImageScriptSlot10,
            KeyAction::FsImageScriptSlot11,
            KeyAction::FsImageScriptSlot12,
            KeyAction::FsImageScriptSlot13,
            KeyAction::FsImageScriptSlot14,
            KeyAction::FsImageScriptSlot15,
            KeyAction::FsImageScriptSlot16,
            KeyAction::FsImageScriptSlot17,
            KeyAction::FsImageScriptSlot18,
            KeyAction::FsImageScriptSlot19,
            KeyAction::FsImageScriptSlot20,
        ],
    },
    OperationFamily {
        title: "スクリプト操作 1〜20",
        actions: &[
            KeyAction::FsVideoScriptSlot1,
            KeyAction::FsVideoScriptSlot2,
            KeyAction::FsVideoScriptSlot3,
            KeyAction::FsVideoScriptSlot4,
            KeyAction::FsVideoScriptSlot5,
            KeyAction::FsVideoScriptSlot6,
            KeyAction::FsVideoScriptSlot7,
            KeyAction::FsVideoScriptSlot8,
            KeyAction::FsVideoScriptSlot9,
            KeyAction::FsVideoScriptSlot10,
            KeyAction::FsVideoScriptSlot11,
            KeyAction::FsVideoScriptSlot12,
            KeyAction::FsVideoScriptSlot13,
            KeyAction::FsVideoScriptSlot14,
            KeyAction::FsVideoScriptSlot15,
            KeyAction::FsVideoScriptSlot16,
            KeyAction::FsVideoScriptSlot17,
            KeyAction::FsVideoScriptSlot18,
            KeyAction::FsVideoScriptSlot19,
            KeyAction::FsVideoScriptSlot20,
        ],
    },
    OperationFamily {
        title: "お気に入り 1〜20 を開く",
        actions: &[
            KeyAction::GridOpenFavorite1,
            KeyAction::GridOpenFavorite2,
            KeyAction::GridOpenFavorite3,
            KeyAction::GridOpenFavorite4,
            KeyAction::GridOpenFavorite5,
            KeyAction::GridOpenFavorite6,
            KeyAction::GridOpenFavorite7,
            KeyAction::GridOpenFavorite8,
            KeyAction::GridOpenFavorite9,
            KeyAction::GridOpenFavorite10,
            KeyAction::GridOpenFavorite11,
            KeyAction::GridOpenFavorite12,
            KeyAction::GridOpenFavorite13,
            KeyAction::GridOpenFavorite14,
            KeyAction::GridOpenFavorite15,
            KeyAction::GridOpenFavorite16,
            KeyAction::GridOpenFavorite17,
            KeyAction::GridOpenFavorite18,
            KeyAction::GridOpenFavorite19,
            KeyAction::GridOpenFavorite20,
        ],
    },
    OperationFamily {
        title: "本 1〜20 を開く",
        actions: &[
            KeyAction::GridOpenBook1,
            KeyAction::GridOpenBook2,
            KeyAction::GridOpenBook3,
            KeyAction::GridOpenBook4,
            KeyAction::GridOpenBook5,
            KeyAction::GridOpenBook6,
            KeyAction::GridOpenBook7,
            KeyAction::GridOpenBook8,
            KeyAction::GridOpenBook9,
            KeyAction::GridOpenBook10,
            KeyAction::GridOpenBook11,
            KeyAction::GridOpenBook12,
            KeyAction::GridOpenBook13,
            KeyAction::GridOpenBook14,
            KeyAction::GridOpenBook15,
            KeyAction::GridOpenBook16,
            KeyAction::GridOpenBook17,
            KeyAction::GridOpenBook18,
            KeyAction::GridOpenBook19,
            KeyAction::GridOpenBook20,
        ],
    },
    OperationFamily {
        title: "コレクション 1〜20 を開く",
        actions: &[
            KeyAction::GridOpenCollection1,
            KeyAction::GridOpenCollection2,
            KeyAction::GridOpenCollection3,
            KeyAction::GridOpenCollection4,
            KeyAction::GridOpenCollection5,
            KeyAction::GridOpenCollection6,
            KeyAction::GridOpenCollection7,
            KeyAction::GridOpenCollection8,
            KeyAction::GridOpenCollection9,
            KeyAction::GridOpenCollection10,
            KeyAction::GridOpenCollection11,
            KeyAction::GridOpenCollection12,
            KeyAction::GridOpenCollection13,
            KeyAction::GridOpenCollection14,
            KeyAction::GridOpenCollection15,
            KeyAction::GridOpenCollection16,
            KeyAction::GridOpenCollection17,
            KeyAction::GridOpenCollection18,
            KeyAction::GridOpenCollection19,
            KeyAction::GridOpenCollection20,
        ],
    },
    OperationFamily {
        title: "ピン留めタグ 1〜20 を切り替える",
        actions: &[
            KeyAction::GridTogglePinnedTag1,
            KeyAction::GridTogglePinnedTag2,
            KeyAction::GridTogglePinnedTag3,
            KeyAction::GridTogglePinnedTag4,
            KeyAction::GridTogglePinnedTag5,
            KeyAction::GridTogglePinnedTag6,
            KeyAction::GridTogglePinnedTag7,
            KeyAction::GridTogglePinnedTag8,
            KeyAction::GridTogglePinnedTag9,
            KeyAction::GridTogglePinnedTag10,
            KeyAction::GridTogglePinnedTag11,
            KeyAction::GridTogglePinnedTag12,
            KeyAction::GridTogglePinnedTag13,
            KeyAction::GridTogglePinnedTag14,
            KeyAction::GridTogglePinnedTag15,
            KeyAction::GridTogglePinnedTag16,
            KeyAction::GridTogglePinnedTag17,
            KeyAction::GridTogglePinnedTag18,
            KeyAction::GridTogglePinnedTag19,
            KeyAction::GridTogglePinnedTag20,
        ],
    },
    OperationFamily {
        title: "サムネイル列数を 1〜20 列にする",
        actions: &[
            KeyAction::GridColumnCount1,
            KeyAction::GridColumnCount2,
            KeyAction::GridColumnCount3,
            KeyAction::GridColumnCount4,
            KeyAction::GridColumnCount5,
            KeyAction::GridColumnCount6,
            KeyAction::GridColumnCount7,
            KeyAction::GridColumnCount8,
            KeyAction::GridColumnCount9,
            KeyAction::GridColumnCount10,
            KeyAction::GridColumnCount11,
            KeyAction::GridColumnCount12,
            KeyAction::GridColumnCount13,
            KeyAction::GridColumnCount14,
            KeyAction::GridColumnCount15,
            KeyAction::GridColumnCount16,
            KeyAction::GridColumnCount17,
            KeyAction::GridColumnCount18,
            KeyAction::GridColumnCount19,
            KeyAction::GridColumnCount20,
        ],
    },
    OperationFamily {
        title: "外部ツール 1〜10 を実行する",
        actions: &[
            KeyAction::ExternalTool1,
            KeyAction::ExternalTool2,
            KeyAction::ExternalTool3,
            KeyAction::ExternalTool4,
            KeyAction::ExternalTool5,
            KeyAction::ExternalTool6,
            KeyAction::ExternalTool7,
            KeyAction::ExternalTool8,
            KeyAction::ExternalTool9,
            KeyAction::ExternalTool10,
        ],
    },
    OperationFamily {
        title: "補正プリセットスロット 1〜10 を適用する",
        actions: &[
            KeyAction::GridAdjustSlot1,
            KeyAction::GridAdjustSlot2,
            KeyAction::GridAdjustSlot3,
            KeyAction::GridAdjustSlot4,
            KeyAction::GridAdjustSlot5,
            KeyAction::GridAdjustSlot6,
            KeyAction::GridAdjustSlot7,
            KeyAction::GridAdjustSlot8,
            KeyAction::GridAdjustSlot9,
            KeyAction::GridAdjustSlot10,
        ],
    },
    OperationFamily {
        title: "補正プリセットスロット 1〜10 を適用する",
        actions: &[
            KeyAction::FsAdjustSlot1,
            KeyAction::FsAdjustSlot2,
            KeyAction::FsAdjustSlot3,
            KeyAction::FsAdjustSlot4,
            KeyAction::FsAdjustSlot5,
            KeyAction::FsAdjustSlot6,
            KeyAction::FsAdjustSlot7,
            KeyAction::FsAdjustSlot8,
            KeyAction::FsAdjustSlot9,
            KeyAction::FsAdjustSlot10,
        ],
    },
    OperationFamily {
        title: "補正プリセットスロット 1〜10 を標準設定へ読み込む",
        actions: &[
            KeyAction::FsAdjustSlotDefault1,
            KeyAction::FsAdjustSlotDefault2,
            KeyAction::FsAdjustSlotDefault3,
            KeyAction::FsAdjustSlotDefault4,
            KeyAction::FsAdjustSlotDefault5,
            KeyAction::FsAdjustSlotDefault6,
            KeyAction::FsAdjustSlotDefault7,
            KeyAction::FsAdjustSlotDefault8,
            KeyAction::FsAdjustSlotDefault9,
            KeyAction::FsAdjustSlotDefault10,
        ],
    },
    OperationFamily {
        title: "動画補正スロット 1〜10 を読み込む",
        actions: &[
            KeyAction::VideoAdjustSlot1,
            KeyAction::VideoAdjustSlot2,
            KeyAction::VideoAdjustSlot3,
            KeyAction::VideoAdjustSlot4,
            KeyAction::VideoAdjustSlot5,
            KeyAction::VideoAdjustSlot6,
            KeyAction::VideoAdjustSlot7,
            KeyAction::VideoAdjustSlot8,
            KeyAction::VideoAdjustSlot9,
            KeyAction::VideoAdjustSlot10,
        ],
    },
];
pub fn operation_family(action: KeyAction) -> Option<usize> {
    static INDEX: std::sync::OnceLock<std::collections::HashMap<KeyAction, usize>> =
        std::sync::OnceLock::new();
    INDEX
        .get_or_init(|| {
            OPERATION_FAMILIES
                .iter()
                .enumerate()
                .flat_map(|(id, family)| family.actions.iter().map(move |&action| (action, id)))
                .collect()
        })
        .get(&action)
        .copied()
}

impl KeyAction {
    pub(crate) fn video_frame_jump(self) -> Option<(i32, crate::settings::VideoSeekStep)> {
        use crate::settings::VideoSeekStep;
        match self {
            Self::VideoFrameJumpBackSmall => Some((-1, VideoSeekStep::Small)),
            Self::VideoFrameJumpForwardSmall => Some((1, VideoSeekStep::Small)),
            Self::VideoFrameJumpBackMedium => Some((-1, VideoSeekStep::Medium)),
            Self::VideoFrameJumpForwardMedium => Some((1, VideoSeekStep::Medium)),
            Self::VideoFrameJumpBackLarge => Some((-1, VideoSeekStep::Large)),
            Self::VideoFrameJumpForwardLarge => Some((1, VideoSeekStep::Large)),
            _ => None,
        }
    }
}

#[cfg(test)]
#[test]
fn frame_jump_1354_ini_defaults_order_and_contract() {
    let actions = [
        KeyAction::VideoFrameJumpBackSmall,
        KeyAction::VideoFrameJumpForwardSmall,
        KeyAction::VideoFrameJumpBackMedium,
        KeyAction::VideoFrameJumpForwardMedium,
        KeyAction::VideoFrameJumpBackLarge,
        KeyAction::VideoFrameJumpForwardLarge,
    ];
    let start = KeyAction::all()
        .iter()
        .position(|a| *a == KeyAction::VideoFrameStepForward)
        .unwrap()
        + 1;
    assert_eq!(&KeyAction::all()[start..start + 6], &actions);
    for action in actions {
        assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
        assert_eq!(action.context(), KeyContext::FsVideo);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert!(Keymap::default().effective_chords(action).is_empty());
        let map = Keymap::from_ini_str(&format!("[FsVideo]\n{} = F16\n", action.ini_name()));
        assert_eq!(map.effective_chords(action), vec![Chord::key(KeyName::F16)]);
    }
}

#[cfg(test)]
mod timeline_range_1297_tests {
    use super::*;
    #[test]
    fn timeline_range_1297_keymap_contract() {
        for action in [
            KeyAction::VideoTimelineRangeNarrower,
            KeyAction::VideoTimelineRangeWider,
        ] {
            assert!(KeyAction::all().contains(&action));
            assert_eq!(action.context(), KeyContext::FsVideo);
            assert_eq!(action.trigger(), KeyTrigger::Press);
            assert!(action.default_chords().iter().next().is_none());
            assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
            assert_eq!(
                action.menu_search_alias(),
                "1 行 行の長さ 波形 タイムライン シークストリップ 範囲 間隔"
            );
        }
    }
}

impl KeyAction {
    pub(crate) fn page_jump(self) -> Option<(bool, crate::settings::VideoSeekStep)> {
        use crate::settings::VideoSeekStep;
        match self {
            Self::FsPageJumpBackSmall => Some((false, VideoSeekStep::Small)),
            Self::FsPageJumpForwardSmall => Some((true, VideoSeekStep::Small)),
            Self::FsPageJumpBackMedium => Some((false, VideoSeekStep::Medium)),
            Self::FsPageJumpForwardMedium => Some((true, VideoSeekStep::Medium)),
            Self::FsPageJumpBackLarge => Some((false, VideoSeekStep::Large)),
            Self::FsPageJumpForwardLarge => Some((true, VideoSeekStep::Large)),
            _ => None,
        }
    }
}

#[cfg(test)]
#[test]
fn page_jump_1312_contract_and_image_consume_route() {
    let source: String = include_str!("ui_fullscreen.rs")
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let actions = [
        KeyAction::FsPageJumpBackSmall,
        KeyAction::FsPageJumpForwardSmall,
        KeyAction::FsPageJumpBackMedium,
        KeyAction::FsPageJumpForwardMedium,
        KeyAction::FsPageJumpBackLarge,
        KeyAction::FsPageJumpForwardLarge,
    ];
    assert!(
        source.contains(&format!(
            "forkeyin[{}]",
            actions
                .iter()
                .map(|k| format!("KeyAction::{},", k.ini_name()))
                .collect::<String>()
        )) || source.contains(&format!(
            "forkeyin[{}]",
            actions
                .iter()
                .map(|k| format!("KeyAction::{}", k.ini_name()))
                .collect::<Vec<_>>()
                .join(",")
        ))
    );
    assert!(source.contains("self.keymap.consume_action(ctx,key)"));
    for action in actions {
        assert_eq!(action.context(), KeyContext::FsImage);
        assert_eq!(action.trigger(), KeyTrigger::Press);
        assert!(action.default_chords().iter().next().is_none());
        assert_eq!(KeyAction::parse_ini_name(action.ini_name()), Some(action));
        assert!(action.page_jump().is_some());
        assert!(Keymap::default_reference_ini().contains(&format!(
            "# {} = none ; {}\n",
            action.ini_name(),
            action.description()
        )));
    }
}
