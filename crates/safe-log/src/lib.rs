#![doc = "Privacy-preserving formatting and performance fields."]
#![deny(unsafe_op_in_unsafe_fn)]

//! The output types have no unchecked constructors.
//!
//! ```compile_fail
//! use mimageviewer_safe_log::SafeText;
//! let _ = SafeText(String::from("secret"));
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::SafeValue;
//! let _ = SafeValue(serde_json::json!("secret"));
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::SafeFields;
//! let _ = SafeFields(serde_json::json!({"secret": "secret"}));
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::__private::{FormatParts, literal};
//! struct Parts;
//! impl FormatParts for Parts { const PARTS: &'static [&'static str] = &["fixed"]; }
//! let text = std::hint::black_box("%E3");
//! let _ = literal::<Parts, 0>(text);
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::__private::{FormatParts, literal};
//! struct Parts;
//! impl FormatParts for Parts { const PARTS: &'static [&'static str] = &["a", "b"]; }
//! let index = std::hint::black_box(0usize);
//! let _ = literal::<Parts, {index}>();
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::__private::Spec;
//! let _ = Spec { fill: "%", ..Spec::default() };
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::__private::finish;
//! let _ = finish(format_args!("{}", String::from("secret")));
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::__private::fields;
//! let _ = fields(&[("name", serde_json::json!("secret"))]);
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::__private::{Known, Spec};
//! use mimageviewer_safe_log::{SafeText, SafeValue};
//! struct Untrusted;
//! impl Known for Untrusted {
//!     fn render(&self, _: Spec<'_>) -> SafeText { todo!() }
//!     fn value(&self) -> SafeValue { todo!() }
//! }
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::safe_format;
//! let _ = safe_format!("{:wat}", 1);
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::safe_format;
//! let _ = safe_format!("{}", 1, 2);
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::safe_format;
//! let _ = safe_format!("{0", 1);
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::safe_format;
//! let _ = safe_format!("{:>width$}", 1, width = "secret");
//! ```
//! ```compile_fail
//! use mimageviewer_safe_log::register_words;
//! enum State { Idle }
//! register_words!(State { State::Idle => String::from("secret") });
//! ```

mod arguments;
mod formatting;
mod redact;
mod sections;

pub use mimageviewer_safe_log_macros::{perf_fields, perf_value, register_words, safe_format};
pub use redact::KNOWN_EXTENSIONS;
use serde_json::{Map, Value};
use std::fmt;
use std::panic::Location;

extern crate self as mimageviewer_safe_log;

/// A line assembled from checked literal text and sanitized arguments.
///
/// ScriptMarker is available only in test-script builds.
///
#[cfg_attr(not(feature = "test-script"), doc = "```compile_fail")]
#[cfg_attr(feature = "test-script", doc = "```")]
/// use mimageviewer_safe_log::{safe_format, ScriptMarker};
/// let _ = safe_format!("{}", ScriptMarker::new("test marker"));
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafeText(String);

impl SafeText {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn push(&mut self, text: &SafeText) {
        self.0.push_str(text.as_str());
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

/// Fixed-capacity storage for text that has already passed the privacy boundary.
#[derive(Clone, Copy)]
pub struct SafeTextBuffer<const N: usize> {
    bytes: [u8; N],
    len: u16,
}

impl<const N: usize> SafeTextBuffer<N> {
    pub const fn empty() -> Self {
        Self {
            bytes: [0; N],
            len: 0,
        }
    }

    pub fn from_text(text: &SafeText) -> Self {
        let mut buffer = Self::empty();
        let mut len = text.len().min(N).min(u16::MAX as usize);
        while !text.as_str().is_char_boundary(len) {
            len -= 1;
        }
        buffer.bytes[..len].copy_from_slice(&text.as_str().as_bytes()[..len]);
        buffer.len = len as u16;
        buffer
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or("")
    }

    pub fn to_safe_text(&self) -> SafeText {
        SafeText(self.as_str().to_owned())
    }
}

impl AsRef<str> for SafeText {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for SafeText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// GPU diagnostics accept only the adapter's typed description.
/// ```compile_fail
/// let _ = mimageviewer_safe_log::GpuAdapterInfo::new("arbitrary text");
/// ```
#[cfg(feature = "wgpu")]
pub struct GpuAdapterInfo<'a>(&'a wgpu::AdapterInfo);

#[cfg(feature = "wgpu")]
impl<'a> GpuAdapterInfo<'a> {
    pub fn new(info: &'a wgpu::AdapterInfo) -> Self {
        Self(info)
    }

    pub fn fields(&self) -> SafeFields {
        let info = self.0;
        let bounded = |value: &str| {
            SafeValue(Value::String(
                value
                    .chars()
                    .take(200)
                    .map(|ch| if ch.is_control() { ' ' } else { ch })
                    .collect(),
            ))
        };
        SafeFields::from_pairs([
            ("name", bounded(&info.name)),
            ("vendor", SafeValue(Value::from(info.vendor))),
            ("device", SafeValue(Value::from(info.device))),
            ("backend", bounded(&format!("{:?}", info.backend))),
            ("device_type", bounded(&format!("{:?}", info.device_type))),
            ("driver", bounded(&info.driver)),
            ("driver_info", bounded(&info.driver_info)),
        ])
    }
}

/// DXGI adapter description obtained from the native adapter query.
#[cfg(feature = "windows")]
pub struct DxgiAdapterInfo<'a>(&'a windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1);

#[cfg(feature = "windows")]
impl<'a> DxgiAdapterInfo<'a> {
    pub fn new(desc: &'a windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1) -> Self {
        Self(desc)
    }

    pub fn fields(&self) -> SafeFields {
        let desc = self.0;
        let len = desc
            .Description
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(desc.Description.len());
        let name = String::from_utf16_lossy(&desc.Description[..len])
            .chars()
            .take(200)
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        SafeFields::from_pairs([
            ("name", SafeValue(Value::String(name))),
            ("vendor", SafeValue(Value::from(desc.VendorId))),
            ("device", SafeValue(Value::from(desc.DeviceId))),
            ("subsystem", SafeValue(Value::from(desc.SubSysId))),
            ("revision", SafeValue(Value::from(desc.Revision))),
            (
                "luid",
                SafeValue::array(
                    [desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart as u32]
                        .map(|part| SafeValue(Value::from(part))),
                ),
            ),
        ])
    }
}

/// A decoder name taken from FFmpeg's codec registry.
#[cfg(feature = "ffmpeg")]
#[derive(Clone, Debug)]
pub struct FfmpegCodecName(String);

#[cfg(feature = "ffmpeg")]
impl FfmpegCodecName {
    pub fn from_codec(codec: ffmpeg_the_third::Codec) -> Self {
        Self::bounded(codec.name())
    }

    pub fn from_id(id: ffmpeg_the_third::codec::Id) -> Self {
        Self::bounded(id.name())
    }

    fn bounded(name: &str) -> Self {
        let valid = !name.is_empty()
            && name.len() <= 96
            && name
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-' | b'.'));
        Self(if valid {
            name.to_owned()
        } else {
            "unknown".to_owned()
        })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(feature = "ffmpeg")]
impl fmt::Display for FfmpegCodecName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SafeValue(Value);

impl SafeValue {
    /// Build an array only from already sanitized values.
    /// ```compile_fail
    /// use mimageviewer_safe_log::SafeValue;
    /// let _ = SafeValue::array([serde_json::json!("secret")]);
    /// ```
    /// ```compile_fail
    /// use mimageviewer_safe_log::SafeValue;
    /// let _ = SafeValue::array(["secret"]);
    /// ```
    pub fn array(values: impl IntoIterator<Item = SafeValue>) -> Self {
        Self(Value::Array(
            values.into_iter().map(|value| value.0).collect(),
        ))
    }

    pub fn string_text(&self) -> Option<SafeText> {
        self.0.as_str().map(|text| SafeText(text.to_owned()))
    }

    pub fn as_value(&self) -> &Value {
        &self.0
    }

    pub fn into_value(self) -> Value {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SafeFields(Value);

impl SafeFields {
    pub fn empty() -> Self {
        Self(Value::Object(Map::new()))
    }

    pub fn from_pairs<'a>(items: impl IntoIterator<Item = (&'a str, SafeValue)>) -> Self {
        let mut fields = Self::empty();
        for (name, value) in items {
            fields.insert(name, value);
        }
        fields
    }

    pub fn insert(&mut self, name: &str, value: SafeValue) {
        self.0
            .as_object_mut()
            .expect("safe fields object")
            .insert(redact::perf_name(name), value.0);
    }

    pub fn get(&self, name: &str) -> Option<SafeValue> {
        self.0
            .get(name)
            .filter(|value| !value.is_null())
            .cloned()
            .map(SafeValue)
    }

    pub fn insert_time(&mut self, t: f64) {
        self.0
            .as_object_mut()
            .expect("safe fields object")
            .insert("t".into(), t.into());
    }

    pub fn event_header(
        &mut self,
        t: f64,
        tid: u64,
        cat: &str,
        kind: &str,
        key: Option<SafeText>,
        seq: u64,
    ) {
        let map = self.0.as_object_mut().expect("safe fields object");
        map.insert("t".into(), t.into());
        map.insert("tid".into(), tid.into());
        map.insert("cat".into(), redact::perf_name(cat).into());
        map.insert("kind".into(), redact::perf_name(kind).into());
        if let Some(key) = key {
            map.insert("key".into(), key.0.into());
        }
        if seq != 0 {
            map.insert("seq".into(), seq.into());
        }
    }

    pub fn json_text(&self) -> SafeText {
        SafeText(self.0.to_string())
    }

    pub fn json_line(&self) -> SafeText {
        SafeText(format!("{}\n", self.0))
    }

    pub fn as_value(&self) -> &Value {
        &self.0
    }

    pub fn into_safe_value(self) -> SafeValue {
        SafeValue(self.0)
    }

    pub fn into_value(self) -> Value {
        self.0
    }
}

fn literal_with_sections(value: &str, allowed: &[sections::Section]) -> SafeText {
    if value.is_empty() || sections::contains(value, allowed) {
        SafeText(value.to_owned())
    } else {
        SafeText(redact::text(value))
    }
}

pub fn dependency_message(args: fmt::Arguments<'_>) -> SafeText {
    if let Some(text) = args.as_str() {
        return literal_with_sections(text, sections::sections());
    }
    let mut count = formatting::Counter::default();
    let _ = fmt::write(&mut count, args);
    dependency_length(count.0)
}

pub fn dependency_length(chars: usize) -> SafeText {
    SafeText(format!("<v n{chars}>"))
}

/// Only a canonical GUID-shaped request identifier may be written.
pub fn request_guid(value: &str) -> SafeText {
    if value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
    {
        SafeText(value.to_owned())
    } else {
        SafeText("invalid-guid".to_owned())
    }
}

/// Source locations come from the compiler, never a caller-supplied path.
pub fn source_file(site: &Location<'_>) -> SafeText {
    let filename = site.file().rsplit(['/', '\\']).next().unwrap_or("");
    literal_with_sections(filename, sections::sections())
}

pub fn source_location(site: &Location<'_>, column: bool) -> SafeText {
    let filename = site.file().rsplit(['/', '\\']).next().unwrap_or("");
    let filename = literal_with_sections(filename, sections::sections());
    if column {
        SafeText(format!("{filename}:{}:{}", site.line(), site.column()))
    } else {
        SafeText(format!("{filename}:{}", site.line()))
    }
}

/// Classify only typed Rust panic payloads; arbitrary messages are never formatted.
pub fn classify_panic_payload(payload: &(dyn std::any::Any + Send)) -> SafeText {
    let Some(text) = payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
    else {
        return safe_format!("panic-any");
    };
    if let Some(rest) = text.strip_prefix("index out of bounds: the len is ") {
        if let Some((len, index)) = rest.split_once(" but the index is ") {
            if let (Ok(len), Ok(index)) = (len.parse::<usize>(), index.parse::<usize>()) {
                return safe_format!("index-out-of-bounds len={len} index={index}");
            }
        }
        return safe_format!("index-out-of-bounds");
    }
    if text.starts_with("called `Option::unwrap()`")
        || text.starts_with("called `Result::unwrap()`")
    {
        safe_format!("unwrap")
    } else if text.starts_with("called `Option::expect()`")
        || text.starts_with("called `Result::expect()`")
    {
        safe_format!("expect")
    } else if text.contains("already borrowed") || text.contains("already mutably borrowed") {
        safe_format!("refcell-borrow")
    } else if text.starts_with("attempt to divide by zero")
        || text.starts_with("attempt to calculate the remainder with a divisor of zero")
    {
        safe_format!("division-by-zero")
    } else if text.starts_with("attempt to ") && text.ends_with(" with overflow") {
        safe_format!("arithmetic-overflow")
    } else {
        safe_format!("rust-panic")
    }
}

/// Build the common panic diagnostic without reading arbitrary payload displays.
pub fn panic_diagnostic(info: &std::panic::PanicHookInfo<'_>, mut kind: SafeText) -> SafeText {
    let location = info
        .location()
        .map(|site| source_location(site, true))
        .unwrap_or_else(|| safe_format!("unknown-location"));
    let bt = panic_backtrace(&std::backtrace::Backtrace::force_capture());
    if kind.as_str() == "rust-panic"
        && (bt.as_str().contains("::expect") || bt.as_str().contains("expect_failed"))
    {
        kind = safe_format!("expect");
    }
    safe_format!("PANIC at {location}: {kind}\n{bt}")
}

pub fn timestamped_panic_diagnostic(message: &SafeText) -> SafeText {
    let intervals = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        / 100
        + 116444736000000000;
    safe_format!("[SystemTime {{ intervals: {intervals} }}] {message}\n")
}

/// Limit a captured backtrace to symbol and source coordinates.
pub fn panic_backtrace(trace: &std::backtrace::Backtrace) -> SafeText {
    parse_backtrace_text(&trace.to_string())
}

fn parse_backtrace_text(text: &str) -> SafeText {
    let mut out = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(source) = line.strip_prefix("at ") {
            let Some((before, last)) = source.rsplit_once(':') else {
                continue;
            };
            let Ok(last) = last.parse::<u32>() else {
                continue;
            };
            let (path, row) = match before.rsplit_once(':') {
                Some((path, row)) if row.parse::<u32>().is_ok() => {
                    (path, row.parse::<u32>().unwrap_or(last))
                }
                _ => (before, last),
            };
            let file = path.rsplit(['/', '\\']).next().unwrap_or("");
            if !file.is_empty()
                && file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                use std::fmt::Write;
                let _ = writeln!(out, "             at {file}:{row}");
            }
        } else if let Some((index, symbol)) = line.split_once(": ") {
            if index.parse::<u32>().is_ok()
                && !symbol.is_empty()
                && symbol
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_:.<>$ ,&*[]();-{}'".contains(&b))
            {
                use std::fmt::Write;
                let _ = writeln!(out, "{index}: {symbol}");
            }
        }
    }
    SafeText(out)
}

#[cfg(feature = "test-script")]
#[doc(hidden)]
pub mod test_key {
    use std::cell::Cell;
    thread_local! { static ACTIVE: Cell<bool> = const { Cell::new(false) }; }

    pub(crate) fn active() -> bool {
        ACTIVE.get()
    }

    pub struct Scope(bool, std::marker::PhantomData<*mut ()>);
    impl Drop for Scope {
        fn drop(&mut self) {
            ACTIVE.set(self.0);
        }
    }

    pub fn scope() -> Scope {
        Scope(ACTIVE.replace(true), std::marker::PhantomData)
    }
}

#[cfg(feature = "test-script")]
#[doc(hidden)]
pub mod test_names {
    use super::SafeText;
    use std::cell::Cell;

    thread_local! {
        static ACTIVE: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn active() -> bool {
        ACTIVE.get()
    }

    pub struct Scope(bool, std::marker::PhantomData<*mut ()>);

    impl Drop for Scope {
        fn drop(&mut self) {
            ACTIVE.set(self.0);
        }
    }

    pub fn scope() -> Scope {
        Scope(ACTIVE.replace(true), std::marker::PhantomData)
    }

    pub fn text(value: &str) -> SafeText {
        SafeText(super::redact::text(value))
    }
}

pub fn legacy_text(site: &Location<'_>, len: usize) -> SafeText {
    let filename = site.file().rsplit(['/', '\\']).next().unwrap_or("");
    let filename = literal_with_sections(filename, sections::sections());
    SafeText(format!("<legacy {filename}:{} n{len}>", site.line()))
}

pub fn legacy_value(value: &Value) -> SafeValue {
    #[cfg(feature = "test-script")]
    if test_names::active() {
        return SafeValue(value.clone());
    }
    fn convert(value: &Value) -> Value {
        match value {
            Value::Null | Value::Bool(_) => value.clone(),
            Value::Number(number) => {
                if let Some(value) = number.as_i64() {
                    Value::from(value)
                } else if let Some(value) = number.as_u64() {
                    Value::from(value)
                } else if let Some(value) = number.as_f64().filter(|value| value.is_finite()) {
                    Value::from(value)
                } else {
                    let mut count = formatting::Counter::default();
                    let _ = fmt::write(&mut count, format_args!("{number}"));
                    Value::String(dependency_length(count.0).into_string())
                }
            }
            Value::String(text) => Value::String(redact::text(text)),
            Value::Array(values) => Value::Array(values.iter().map(convert).collect()),
            Value::Object(fields) => {
                // Preserve the values and field count without reproducing any input keys.
                Value::Object(Map::from_iter([
                    ("count".into(), Value::from(fields.len())),
                    (
                        "values".into(),
                        Value::Array(fields.values().map(convert).collect()),
                    ),
                ]))
            }
        }
    }
    SafeValue(convert(value))
}

pub fn legacy_word(value: &str) -> SafeText {
    SafeText(redact::word(value))
}

pub fn path_value(path: &std::path::Path) -> SafeText {
    SafeText(redact::path(path))
}

pub fn path_key(path: &str) -> SafeText {
    SafeText(redact::display_path(path))
}

/// A file size rounded down to a KiB boundary, or an unknown size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoundedBytes(Option<u64>);

impl RoundedBytes {
    pub fn new(bytes: u64) -> Self {
        Self(Some(bytes / 1024 * 1024))
    }

    pub fn unknown() -> Self {
        Self(None)
    }

    pub fn get(self) -> Option<u64> {
        self.0
    }
}

/// A persistent numeric identifier that must be process-local in diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StableId(u64);

impl StableId {
    pub fn new(value: u64) -> Self {
        Self(value)
    }
}

#[cfg(feature = "test-script")]
pub struct ScriptMarker<'a>(&'a str);

#[cfg(feature = "test-script")]
impl<'a> ScriptMarker<'a> {
    pub fn new(text: &'a str) -> Self {
        Self(text)
    }
}

// The macro boundary accepts only checked literals and already sanitized values.
#[doc(hidden)]
pub mod __private {
    use super::*;
    pub use crate::arguments::*;
    pub use crate::formatting::{Align, FormatParts, Mode, Sign, Spec};

    pub fn literal<P: FormatParts, const INDEX: usize>() -> SafeText {
        literal_with_sections(P::PARTS[INDEX], sections::sections())
    }

    pub fn finish(parts: &[SafeText]) -> SafeText {
        SafeText(parts.iter().map(SafeText::as_str).collect())
    }

    pub fn fields(items: &[(&str, SafeValue)]) -> SafeFields {
        let map: Map<String, Value> = items
            .iter()
            .map(|(name, value)| (redact::perf_name(name), value.0.clone()))
            .collect();
        SafeFields(Value::Object(map))
    }

    pub fn nested(fields: SafeFields) -> SafeValue {
        SafeValue(fields.0)
    }
}

#[cfg(test)]
mod tests;
