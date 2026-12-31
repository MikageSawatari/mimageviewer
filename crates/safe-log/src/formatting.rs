use crate::sections;
use std::fmt::{self, Write};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Default,
    Left,
    Right,
    Center,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Display,
    Debug,
    DebugLowerHex,
    DebugUpperHex,
    LowerHex,
    UpperHex,
    Octal,
    Binary,
    LowerExp,
    UpperExp,
    Pointer,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sign {
    #[default]
    Default,
    Plus,
    Minus,
}

pub trait FormatParts {
    const PARTS: &'static [&'static str];
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Spec<'a> {
    fill: &'a str,
    pub(crate) align: Align,
    pub(crate) sign: Sign,
    pub(crate) alternate: bool,
    pub(crate) zero: bool,
    pub(crate) width: Option<usize>,
    pub(crate) precision: Option<usize>,
    pub(crate) mode: Mode,
}

impl Spec<'static> {
    pub fn new<P: FormatParts, const FILL: usize>(
        align: Align,
        sign: Sign,
        alternate: bool,
        zero: bool,
        width: Option<usize>,
        precision: Option<usize>,
        mode: Mode,
    ) -> Self {
        Self {
            fill: P::PARTS[FILL],
            align,
            sign,
            alternate,
            zero,
            width,
            precision,
            mode,
        }
    }
}

impl Spec<'_> {
    fn fill_char(self) -> char {
        let mut chars = self.fill.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if sections::contains(self.fill, sections::sections()) => c,
            _ => ' ',
        }
    }

    pub(crate) fn custom_fill(self) -> bool {
        !self.zero && self.fill_char() != ' '
    }

    pub(crate) fn pad(self, mut text: String, numeric: bool) -> String {
        let width = self.width.unwrap_or_default();
        let padding = width.saturating_sub(text.chars().count());
        if padding == 0 {
            return text;
        }
        let fill = self.fill_char();
        let (left, right) = match self.align {
            Align::Left => (0, padding),
            Align::Right => (padding, 0),
            Align::Center => (padding / 2, padding - padding / 2),
            Align::Default if numeric => (padding, 0),
            Align::Default => (0, padding),
        };
        if left > 0 {
            let prefix: String = std::iter::repeat_n(fill, left).collect();
            text.insert_str(0, &prefix);
        }
        text.extend(std::iter::repeat_n(fill, right));
        text
    }
}

// Keep formatting of known primitives inside the crate. Rust's own formatter
// handles precision, sign, alternate forms, alignment and sign-aware zero fill.
macro_rules! native_precision {
    ($out:expr, $value:expr, $spec:expr, $kind:literal, $align:literal, $flags:literal) => {{
        let width = if $spec.custom_fill() {
            None
        } else {
            $spec.width
        };
        match (width, $spec.precision) {
            (Some(width), Some(precision)) => write!(
                $out,
                concat!("{:", $align, $flags, "width$.precision$", $kind, "}"),
                $value,
                width = width,
                precision = precision
            ),
            (Some(width), None) => write!(
                $out,
                concat!("{:", $align, $flags, "width$", $kind, "}"),
                $value,
                width = width
            ),
            (None, Some(precision)) => write!(
                $out,
                concat!("{:", $align, $flags, ".precision$", $kind, "}"),
                $value,
                precision = precision
            ),
            (None, None) => write!($out, concat!("{:", $align, $flags, $kind, "}"), $value),
        }
    }};
}

macro_rules! native_flags {
    ($out:expr, $value:expr, $spec:expr, $kind:literal, $align:literal) => {
        match ($spec.sign, $spec.alternate, $spec.zero) {
            (Sign::Default, false, false) => {
                native_precision!($out, $value, $spec, $kind, $align, "")
            }
            (Sign::Plus, false, false) => {
                native_precision!($out, $value, $spec, $kind, $align, "+")
            }
            (Sign::Minus, false, false) => {
                native_precision!($out, $value, $spec, $kind, $align, "-")
            }
            (Sign::Default, true, false) => {
                native_precision!($out, $value, $spec, $kind, $align, "#")
            }
            (Sign::Plus, true, false) => {
                native_precision!($out, $value, $spec, $kind, $align, "+#")
            }
            (Sign::Minus, true, false) => {
                native_precision!($out, $value, $spec, $kind, $align, "-#")
            }
            (Sign::Default, false, true) => {
                native_precision!($out, $value, $spec, $kind, $align, "0")
            }
            (Sign::Plus, false, true) => {
                native_precision!($out, $value, $spec, $kind, $align, "+0")
            }
            (Sign::Minus, false, true) => {
                native_precision!($out, $value, $spec, $kind, $align, "-0")
            }
            (Sign::Default, true, true) => {
                native_precision!($out, $value, $spec, $kind, $align, "#0")
            }
            (Sign::Plus, true, true) => {
                native_precision!($out, $value, $spec, $kind, $align, "+#0")
            }
            (Sign::Minus, true, true) => {
                native_precision!($out, $value, $spec, $kind, $align, "-#0")
            }
        }
    };
}

macro_rules! native {
    ($out:expr, $value:expr, $spec:expr, $kind:literal) => {
        match $spec.align {
            Align::Default => native_flags!($out, $value, $spec, $kind, ""),
            Align::Left => native_flags!($out, $value, $spec, $kind, "<"),
            Align::Right => native_flags!($out, $value, $spec, $kind, ">"),
            Align::Center => native_flags!($out, $value, $spec, $kind, "^"),
        }
    };
}

pub(crate) use {native, native_flags, native_precision};

#[derive(Default)]
pub(crate) struct Counter(pub usize);

impl Write for Counter {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        self.0 = self.0.saturating_add(value.chars().count());
        Ok(())
    }
}
