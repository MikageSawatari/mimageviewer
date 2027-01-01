use crate::formatting::{Align, Counter, Mode, Sign, Spec, native, native_flags, native_precision};
use crate::{RoundedBytes, SafeText, SafeValue, redact};
use serde_json::Value;
use std::borrow::Cow;
use std::fmt::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Tag<'a, T: ?Sized>(pub &'a T);

mod sealed {
    pub trait Sealed {}
}

// External implementations cannot enter the known-type tier.
pub trait Known: sealed::Sealed {
    fn render(&self, spec: Spec<'_>) -> SafeText;
    fn value(&self) -> SafeValue;
}

trait Plain: Known + fmt::Debug {}

macro_rules! formatter {
    ($function:ident, $trait:ident, $kind:literal) => {
        fn $function<T: fmt::$trait + ?Sized, W: Write>(
            out: &mut W,
            value: &T,
            spec: Spec<'_>,
        ) -> fmt::Result {
            // Compile the format dispatch once per formatting trait.
            fn write_value(
                out: &mut dyn Write,
                value: &dyn fmt::$trait,
                spec: Spec<'_>,
            ) -> fmt::Result {
                native!(out, value, spec, $kind)
            }
            write_value(out, &value, spec)
        }
    };
}

formatter!(display, Display, "");
formatter!(debug, Debug, "?");
formatter!(debug_lower_hex, Debug, "x?");
formatter!(debug_upper_hex, Debug, "X?");
formatter!(lower_hex, LowerHex, "x");
formatter!(upper_hex, UpperHex, "X");
formatter!(octal, Octal, "o");
formatter!(binary, Binary, "b");
formatter!(lower_exp, LowerExp, "e");
formatter!(upper_exp, UpperExp, "E");
formatter!(pointer, Pointer, "p");

fn known_debug<T: fmt::Debug + ?Sized>(out: &mut String, value: &T, spec: Spec<'_>) -> fmt::Result {
    match spec.mode {
        Mode::DebugLowerHex => debug_lower_hex(out, value, spec),
        Mode::DebugUpperHex => debug_upper_hex(out, value, spec),
        _ => debug(out, value, spec),
    }
}

fn rendered(mut text: String, spec: Spec<'_>, numeric: bool) -> SafeText {
    if spec.custom_fill() {
        text = spec.pad(text, numeric);
    }
    SafeText(text)
}

fn string_value(text: String) -> SafeValue {
    SafeValue(Value::String(text))
}

fn redacted(text: String, spec: Spec<'_>) -> SafeText {
    // A precision limit must never truncate a privacy token.
    SafeText(spec.pad(text, false))
}

macro_rules! integer {
    ($($ty:ty),+ $(,)?) => {$(
        impl sealed::Sealed for $ty {}
        impl Plain for $ty {}
        impl Known for $ty {
            fn render(&self, spec: Spec<'_>) -> SafeText {
                let mut out = String::new();
                let _ = match spec.mode {
                    Mode::Binary => binary(&mut out, self, spec),
                    Mode::Octal => octal(&mut out, self, spec),
                    Mode::LowerHex => lower_hex(&mut out, self, spec),
                    Mode::UpperHex => upper_hex(&mut out, self, spec),
                    Mode::LowerExp => lower_exp(&mut out, self, spec),
                    Mode::UpperExp => upper_exp(&mut out, self, spec),
                    Mode::Debug | Mode::DebugLowerHex | Mode::DebugUpperHex => known_debug(&mut out, self, spec),
                    _ => display(&mut out, self, spec),
                };
                rendered(out, spec, true)
            }
            fn value(&self) -> SafeValue {
                // JSON numbers cannot represent all 128-bit integers.
                SafeValue(serde_json::to_value(self).unwrap_or_else(|_| Value::String(self.to_string())))
            }
        }
    )+};
}

integer!(
    u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize
);

macro_rules! float {
    ($($ty:ty),+) => {$(
        impl sealed::Sealed for $ty {}
        impl Plain for $ty {}
        impl Known for $ty {
            fn render(&self, spec: Spec<'_>) -> SafeText {
                let mut out = String::new();
                let _ = match spec.mode {
                    Mode::LowerExp => lower_exp(&mut out, self, spec),
                    Mode::UpperExp => upper_exp(&mut out, self, spec),
                    Mode::Debug | Mode::DebugLowerHex | Mode::DebugUpperHex => known_debug(&mut out, self, spec),
                    _ => display(&mut out, self, spec),
                };
                rendered(out, spec, true)
            }
            fn value(&self) -> SafeValue {
                SafeValue(Value::from(*self))
            }
        }
    )+};
}
float!(f32, f64);

impl sealed::Sealed for bool {}
impl Plain for bool {}
impl Known for bool {
    fn render(&self, spec: Spec<'_>) -> SafeText {
        let mut out = String::new();
        let _ = display(&mut out, self, spec);
        rendered(out, spec, false)
    }

    fn value(&self) -> SafeValue {
        SafeValue(Value::Bool(*self))
    }
}

macro_rules! debug_plain {
    ($($ty:ty),+ $(,)?) => {$(
        impl sealed::Sealed for $ty {}
        impl Plain for $ty {}
        impl Known for $ty {
            fn render(&self, spec: Spec<'_>) -> SafeText {
                let mut out = String::new();
                let _ = known_debug(&mut out, self, spec);
                rendered(out, spec, false)
            }

            fn value(&self) -> SafeValue {
                string_value(format!("{self:?}"))
            }
        }
    )+};
}

debug_plain!(Duration, std::thread::ThreadId);
#[cfg(feature = "wgpu")]
debug_plain!(wgpu::PresentMode, wgpu::TextureFormat);

macro_rules! numeric_array {
    ($($ty:ty),+ $(,)?) => {$(
        impl sealed::Sealed for $ty {}
        impl Known for $ty {
            fn render(&self, spec: Spec<'_>) -> SafeText {
                let mut out = String::new();
                let _ = known_debug(&mut out, self, spec);
                rendered(out, spec, false)
            }
            fn value(&self) -> SafeValue {
                SafeValue(Value::Array(self.iter().map(|v| v.value().0).collect()))
            }
        }
    )+};
}

numeric_array!(
    [f32; 2], [f32; 4], [f64; 2], [i32; 2], [i32; 4], [u32; 2], [usize; 2]
);

macro_rules! display_debug_plain {
    ($($ty:ty),+ $(,)?) => {$(
        impl sealed::Sealed for $ty {}
        impl Plain for $ty {}
        impl Known for $ty {
            fn render(&self, spec: Spec<'_>) -> SafeText {
                let mut out = String::new();
                let _ = if spec.mode == Mode::Display {
                    display(&mut out, self, spec)
                } else {
                    known_debug(&mut out, self, spec)
                };
                rendered(out, spec, false)
            }
            fn value(&self) -> SafeValue {
                string_value(format!("{self:?}"))
            }
        }
    )+};
}

display_debug_plain!(std::io::ErrorKind);
#[cfg(feature = "egui")]
display_debug_plain!(emath::Pos2, emath::Vec2, emath::Rect);
#[cfg(feature = "egui")]
debug_plain!(emath::Vec2b, emath::Rangef);
#[cfg(feature = "rusqlite")]
debug_plain!(rusqlite::ErrorCode);

impl<T: Known + ?Sized> sealed::Sealed for &T {}
impl<T: Known + ?Sized> Known for &T {
    fn render(&self, spec: Spec<'_>) -> SafeText {
        (**self).render(spec)
    }
    fn value(&self) -> SafeValue {
        (**self).value()
    }
}
impl<T: Plain + ?Sized> Plain for &T {}

impl<T: Known + ?Sized> sealed::Sealed for &mut T {}
impl<T: Known + ?Sized> Known for &mut T {
    fn render(&self, spec: Spec<'_>) -> SafeText {
        (**self).render(spec)
    }
    fn value(&self) -> SafeValue {
        (**self).value()
    }
}
impl<T: Plain + ?Sized> Plain for &mut T {}

impl<T: Known> sealed::Sealed for Option<T> {}
impl<T: Plain> Plain for Option<T> {}
impl<T: Known> Known for Option<T> {
    fn render(&self, spec: Spec<'_>) -> SafeText {
        let text = match self {
            Some(value) => {
                let inner = value.render(spec);
                if spec.alternate
                    && matches!(
                        spec.mode,
                        Mode::Debug | Mode::DebugLowerHex | Mode::DebugUpperHex
                    )
                {
                    let indented = inner.as_str().replace('\n', "\n    ");
                    format!("Some(\n    {indented},\n)")
                } else {
                    format!("Some({inner})")
                }
            }
            None => "None".to_owned(),
        };
        SafeText(text)
    }

    fn value(&self) -> SafeValue {
        self.as_ref().map_or(SafeValue(Value::Null), Known::value)
    }
}

macro_rules! tuple {
    ($($ty:ident:$index:tt),+) => {
        impl<$($ty: Plain),+> sealed::Sealed for ($($ty,)+) {}
        impl<$($ty: Plain),+> Plain for ($($ty,)+) {}
        impl<$($ty: Plain),+> Known for ($($ty,)+) {
            fn render(&self, spec: Spec<'_>) -> SafeText {
                let mut out = String::new();
                let _ = known_debug(&mut out, self, spec);
                rendered(out, spec, false)
            }
            fn value(&self) -> SafeValue {
                SafeValue(Value::Array(vec![$(self.$index.value().0),+]))
            }
        }
    };
}

tuple!(A:0);
tuple!(A:0,B:1);
tuple!(A:0,B:1,C:2);
tuple!(A:0,B:1,C:2,D:3);
tuple!(A:0,B:1,C:2,D:3,E:4);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8,J:9);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8,J:9,K:10);
tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8,J:9,K:10,L:11);

macro_rules! sensitive {
    ($ty:ty, $value:ident => $output:expr) => {
        impl sealed::Sealed for $ty {}
        impl Known for $ty {
            fn render(&self, spec: Spec<'_>) -> SafeText {
                let $value = self;
                redacted($output, spec)
            }
            fn value(&self) -> SafeValue {
                let $value = self;
                string_value($output)
            }
        }
    };
}

#[cfg(feature = "wgpu")]
fn gpu_adapter(info: &wgpu::AdapterInfo) -> String {
    fn bounded(text: &str) -> String {
        text.chars()
            .take(200)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect()
    }
    format!(
        "name={} backend={:?} device_type={:?} vendor={} device={} driver={} driver_info={}",
        bounded(&info.name),
        info.backend,
        info.device_type,
        info.vendor,
        info.device,
        bounded(&info.driver),
        bounded(&info.driver_info)
    )
}

#[cfg(feature = "wgpu")]
sensitive!(crate::GpuAdapterInfo<'_>, value => gpu_adapter(value.0));

#[cfg(feature = "ffmpeg")]
sensitive!(crate::FfmpegCodecName, value => value.0.clone());

sensitive!(str, value => redact::word(value));
sensitive!(String, value => redact::text(value));
sensitive!(Cow<'_, str>, value => redact::text(value));
sensitive!(Path, value => redact::path(value));
sensitive!(PathBuf, value => redact::path(value));
sensitive!(Cow<'_, Path>, value => redact::path(value));
sensitive!(std::path::Display<'_>, value => redact::display_path(&value.to_string()));

fn io_error(error: &std::io::Error) -> String {
    let mut text = format!("io::{:?}", error.kind());
    if let Some(code) = error.raw_os_error() {
        let _ = write!(text, " os={code}");
    }
    text
}
sensitive!(std::io::Error, value => io_error(value));

#[cfg(feature = "windows")]
sensitive!(windows::core::Error, value => format!("windows::HRESULT {:#010x}", value.code().0 as u32));
#[cfg(feature = "windows")]
sensitive!(windows::core::HRESULT, value => format!("windows::HRESULT {:#010x}", value.0 as u32));
#[cfg(feature = "windows")]
sensitive!(windows::Win32::Foundation::WIN32_ERROR, value => format!("windows::Win32 os={}", value.0));

#[cfg(feature = "rusqlite")]
fn sqlite_error(error: &rusqlite::Error) -> String {
    use rusqlite::Error;
    match error {
        Error::SqliteFailure(code, _) | Error::SqlInputError { error: code, .. } => {
            sqlite_code(code)
        }
        Error::SqliteSingleThreadedMode => "sqlite::SqliteSingleThreadedMode".into(),
        Error::FromSqlConversionFailure(..) => "sqlite::FromSqlConversionFailure".into(),
        Error::IntegralValueOutOfRange(..) => "sqlite::IntegralValueOutOfRange".into(),
        Error::Utf8Error(_) => "sqlite::Utf8Error".into(),
        Error::NulError(_) => "sqlite::NulError".into(),
        Error::InvalidParameterName(_) => "sqlite::InvalidParameterName".into(),
        Error::InvalidPath(_) => "sqlite::InvalidPath".into(),
        Error::ExecuteReturnedResults => "sqlite::ExecuteReturnedResults".into(),
        Error::QueryReturnedNoRows => "sqlite::QueryReturnedNoRows".into(),
        Error::InvalidColumnIndex(_) => "sqlite::InvalidColumnIndex".into(),
        Error::InvalidColumnName(_) => "sqlite::InvalidColumnName".into(),
        Error::InvalidColumnType(..) => "sqlite::InvalidColumnType".into(),
        Error::StatementChangedRows(_) => "sqlite::StatementChangedRows".into(),
        Error::ToSqlConversionFailure(_) => "sqlite::ToSqlConversionFailure".into(),
        Error::InvalidQuery => "sqlite::InvalidQuery".into(),
        Error::MultipleStatement => "sqlite::MultipleStatement".into(),
        Error::InvalidParameterCount(..) => "sqlite::InvalidParameterCount".into(),
        _ => "sqlite::Other".into(),
    }
}

#[cfg(feature = "rusqlite")]
fn sqlite_code(error: &rusqlite::ffi::Error) -> String {
    format!("sqlite::{:?} os={}", error.code, error.extended_code)
}
#[cfg(feature = "rusqlite")]
sensitive!(rusqlite::Error, value => sqlite_error(value));
#[cfg(feature = "rusqlite")]
sensitive!(rusqlite::ffi::Error, value => sqlite_code(value));

#[cfg(feature = "uuid")]
sensitive!(uuid::Uuid, value => redact::text(&value.to_string()));

sensitive!(crate::StableId, value => redact::stable_id(value.0));

impl sealed::Sealed for RoundedBytes {}
impl Known for RoundedBytes {
    fn render(&self, spec: Spec<'_>) -> SafeText {
        self.get()
            .map_or_else(|| SafeText("unknown".into()), |bytes| bytes.render(spec))
    }
    fn value(&self) -> SafeValue {
        self.get().value()
    }
}

#[cfg(feature = "test-script")]
sensitive!(crate::ScriptMarker<'_>, value => value.0.to_owned());

impl sealed::Sealed for SafeValue {}
impl Known for SafeValue {
    fn render(&self, spec: Spec<'_>) -> SafeText {
        redacted(self.0.to_string(), spec)
    }
    fn value(&self) -> SafeValue {
        self.clone()
    }
}

impl sealed::Sealed for SafeText {}
impl Known for SafeText {
    fn render(&self, spec: Spec<'_>) -> SafeText {
        redacted(self.0.clone(), spec)
    }
    fn value(&self) -> SafeValue {
        string_value(self.0.clone())
    }
}

/// Registration exposes only a word, which is checked against the image sections.
pub trait RegisteredWord {
    fn word(&self) -> &'static str;
}

impl<T: RegisteredWord + ?Sized> RegisteredWord for &T {
    fn word(&self) -> &'static str {
        (**self).word()
    }
}

impl<T: RegisteredWord + ?Sized> RegisteredWord for &mut T {
    fn word(&self) -> &'static str {
        (**self).word()
    }
}

impl<T: RegisteredWord> RegisteredWord for Option<T> {
    fn word(&self) -> &'static str {
        self.as_ref().map_or("None", RegisteredWord::word)
    }
}

fn hidden(counter: Counter) -> SafeText {
    SafeText(format!("<v n{}>", counter.0))
}

// Different receiver depths select known, registered, and opaque values.
macro_rules! dispatch {
    ($opaque_trait:ident, $method:ident, $bound:ident, $format:ident) => {
        pub trait $opaque_trait {
            fn $method(&self, spec: Spec<'_>) -> SafeText;
        }
        impl<T: fmt::$bound + ?Sized> $opaque_trait for &Tag<'_, T> {
            fn $method(&self, spec: Spec<'_>) -> SafeText {
                #[cfg(feature = "test-script")]
                if crate::test_names::active() {
                    let mut rendered = String::new();
                    let _ = $format(&mut rendered, self.0, spec);
                    return SafeText(rendered);
                }
                let mut count = Counter::default();
                let _ = $format(&mut count, self.0, spec);
                hidden(count)
            }
        }
    };
}

dispatch!(DisplayArg, show_display, Display, display);
dispatch!(DebugArg, show_debug, Debug, debug);
dispatch!(
    DebugLowerHexArg,
    show_debug_lower_hex,
    Debug,
    debug_lower_hex
);
dispatch!(
    DebugUpperHexArg,
    show_debug_upper_hex,
    Debug,
    debug_upper_hex
);
dispatch!(LowerHexArg, show_lower_hex, LowerHex, lower_hex);
dispatch!(UpperHexArg, show_upper_hex, UpperHex, upper_hex);
dispatch!(OctalArg, show_octal, Octal, octal);
dispatch!(BinaryArg, show_binary, Binary, binary);
dispatch!(LowerExpArg, show_lower_exp, LowerExp, lower_exp);
dispatch!(UpperExpArg, show_upper_exp, UpperExp, upper_exp);
dispatch!(PointerArg, show_pointer, Pointer, pointer);

macro_rules! methods {
    ($($name:ident),+ $(,)?) => {
        pub trait KnownArg {
            $(fn $name(&self, spec: Spec<'_>) -> SafeText;)+
            fn perf(&self) -> SafeValue;
        }
        impl<T: Known + ?Sized> KnownArg for &&&Tag<'_, T> {
            $(fn $name(&self, spec: Spec<'_>) -> SafeText { self.0.render(spec) })+
            fn perf(&self) -> SafeValue { self.0.value() }
        }
        pub trait WordArg {
            $(fn $name(&self, spec: Spec<'_>) -> SafeText;)+
            fn perf(&self) -> SafeValue;
        }
        impl<T: RegisteredWord + ?Sized> WordArg for &&Tag<'_, T> {
            $(fn $name(&self, spec: Spec<'_>) -> SafeText {
                redacted(redact::word(self.0.word()), spec)
            })+
            fn perf(&self) -> SafeValue { string_value(redact::word(self.0.word())) }
        }
    };
}
methods!(
    show_display,
    show_debug,
    show_debug_lower_hex,
    show_debug_upper_hex,
    show_lower_hex,
    show_upper_hex,
    show_octal,
    show_binary,
    show_lower_exp,
    show_upper_exp,
    show_pointer
);

pub trait DebugValueArg {
    fn perf(&self) -> SafeValue;
}
impl<T: fmt::Debug + ?Sized> DebugValueArg for &Tag<'_, T> {
    fn perf(&self) -> SafeValue {
        string_value(self.show_debug(Spec::default()).0)
    }
}

pub trait DisplayValueArg {
    fn perf(&self) -> SafeValue;
}
impl<T: fmt::Display + ?Sized> DisplayValueArg for Tag<'_, T> {
    fn perf(&self) -> SafeValue {
        #[cfg(feature = "test-script")]
        if crate::test_names::active() {
            let mut rendered = String::new();
            let _ = display(&mut rendered, self.0, Spec::default());
            return string_value(rendered);
        }
        let mut count = Counter::default();
        let _ = display(&mut count, self.0, Spec::default());
        string_value(hidden(count).0)
    }
}
