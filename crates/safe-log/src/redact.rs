use crate::sections::{self, Section};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::fmt::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use unicode_normalization::char::is_combining_mark;
use windows_sys::Win32::Globalization::{WC_NO_BEST_FIT_CHARS, WideCharToMultiByte};

pub const KNOWN_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "bmp", "gif", "heic", "heif", "avif", "jxl", "tiff", "tif",
    "dng", "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "raf", "orf", "rw2", "pef", "ptx",
    "rwl", "iiq", "crw", "srw", "3fr", "erf", "kdc", "dcr", "mrw", "mos", "mpg", "mpeg", "mp4",
    "avi", "mov", "mkv", "wmv", "mp3", "flac", "wav", "m4a", "aac", "ogg", "opus", "wma", "zip",
    "cbz", "pdf", "epub", "rar", "cbr", "7z", "cb7", "lzh", "lha", "psd", "psb", "clip", "kra",
    "ora",
];

fn key() -> Option<&'static [u8; 32]> {
    #[cfg(feature = "test-script")]
    if crate::test_key::active() {
        return Some(&[0x37; 32]);
    }
    static KEY: OnceLock<Option<[u8; 32]>> = OnceLock::new();
    KEY.get_or_init(|| {
        let mut key = [0; 32];
        getrandom::fill(&mut key).ok().map(|()| key)
    })
    .as_ref()
}

pub(crate) fn number(key: Option<&[u8; 32]>, domain: &[u8], value: &[u8]) -> Option<String> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key?).ok()?;
    mac.update(domain);
    mac.update(b"\0");
    mac.update(value);
    let mut number = String::with_capacity(16);
    for byte in &mac.finalize().into_bytes()[..8] {
        let _ = write!(number, "{byte:02x}");
    }
    Some(number)
}

pub(crate) fn word_with_sections(value: &str, sections: &[Section]) -> String {
    if sections::is_word(value, sections) {
        value.to_owned()
    } else {
        text(value)
    }
}

pub(crate) fn word(value: &str) -> String {
    word_with_sections(value, sections::sections())
}

const SHORT_PERF_NAMES: &[&str] = &[
    "a", "ai", "b", "bg", "fs", "g", "h", "id", "in", "L", "ms", "n", "ok", "qa", "r", "t", "to",
    "ui", "w", "x", "y",
];

pub(crate) fn perf_name_with_sections(value: &str, sections: &[Section]) -> String {
    let allowed = if value.len() <= 2 {
        SHORT_PERF_NAMES.contains(&value)
    } else {
        value.as_bytes()[0].is_ascii_alphabetic()
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.:/".contains(&b))
            && !value.ends_with('/')
            && !value.contains("//")
    };
    if allowed && sections::contains(value, sections) {
        value.to_owned()
    } else {
        text(value)
    }
}

pub(crate) fn perf_name(value: &str) -> String {
    #[cfg(feature = "test-script")]
    if crate::test_names::active() {
        return value.to_owned();
    }
    perf_name_with_sections(value, sections::sections())
}

fn absolute_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    value.starts_with(r"\\")
        || value.starts_with("//")
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

pub(crate) fn text(value: &str) -> String {
    #[cfg(feature = "test-script")]
    if crate::test_names::active() {
        return value.to_owned();
    }
    if absolute_path(value) {
        path_with_key(value, key(), false)
    } else {
        text_with_key(value, key())
    }
}

pub(crate) fn stable_id(value: u64) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut buffer = [b'0'; 18];
    buffer[1] = b'x';
    for (index, byte) in value.to_be_bytes().into_iter().enumerate() {
        buffer[2 + index * 2] = HEX[(byte >> 4) as usize];
        buffer[3 + index * 2] = HEX[(byte & 15) as usize];
    }
    text(std::str::from_utf8(&buffer).expect("ASCII hexadecimal identifier"))
}

pub(crate) fn text_with_key(value: &str, key: Option<&[u8; 32]>) -> String {
    let len = value.chars().count();
    let Some(id) = number(key, b"text", value.as_bytes()) else {
        return format!("<s n{len}>");
    };
    let flags = features(value, false, false);
    format!("<s {id} n{len}{flags}>")
}

pub(crate) fn path(path: &Path) -> String {
    #[cfg(feature = "test-script")]
    if crate::test_names::active() {
        return path.to_string_lossy().into_owned();
    }
    let broken = std::char::decode_utf16(path.as_os_str().encode_wide()).any(|c| c.is_err());
    path_with_key(&path.to_string_lossy(), key(), broken)
}

pub(crate) fn display_path(value: &str) -> String {
    #[cfg(feature = "test-script")]
    if crate::test_names::active() {
        return value.to_owned();
    }
    path_with_key(value, key(), false)
}

fn normalize_path(value: &str) -> String {
    let mut normalized = value.replace('/', "\\").to_lowercase();
    if let Some(rest) = normalized.strip_prefix(r"\\?\unc\") {
        normalized = format!(r"\\{rest}");
    } else if let Some(rest) = normalized.strip_prefix(r"\\?\") {
        normalized = rest.to_owned();
    }
    normalized
}

pub(crate) fn path_with_key(value: &str, key: Option<&[u8; 32]>, broken: bool) -> String {
    let normalized = normalize_path(value);
    let len = normalized.chars().count();
    let (parent, file) = normalized.rsplit_once('\\').unwrap_or(("", &normalized));
    let Some(folder_id) = number(key, b"folder", parent.as_bytes()) else {
        return format!("<p n{len}>");
    };
    let Some(file_id) = number(key, b"file", file.as_bytes()) else {
        return format!("<p n{len}>");
    };
    let ext = Path::new(file)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("");
    let ext = KNOWN_EXTENSIONS
        .iter()
        .copied()
        .find(|&known| known == ext)
        .unwrap_or("other");
    let depth = normalized
        .split('\\')
        .filter(|part| !part.is_empty())
        .count();
    let file_len = file.chars().count();
    let flags = features(&normalized, broken, true);
    format!("<p {folder_id}/{file_id}.{ext} d{depth} n{len} f{file_len}{flags}>")
}

fn features(value: &str, broken: bool, path: bool) -> String {
    let mut flags = String::new();
    let checks = [
        ("rtl", value.chars().any(|c| matches!(c, '\u{0590}'..='\u{08ff}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}' | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1eeff}'))),
        ("ctrl", value.chars().any(char::is_control)),
        ("invis", value.chars().any(|c| matches!(c, '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}'))),
        ("comb", value.chars().any(is_combining_mark)),
        ("pair", value.chars().any(|c| c as u32 > 0xffff)),
        ("broken", broken),
        ("cp932", !cp932(value)),
        ("tail", path && value.split('\\').any(|part| part.ends_with([' ', '.']))),
        ("reserved", path && value.split('\\').any(reserved)),
        ("long", path && value.encode_utf16().count() >= 260),
    ];
    for (flag, present) in checks {
        if present {
            flags.push(' ');
            flags.push_str(flag);
        }
    }
    flags
}

fn reserved(part: &str) -> bool {
    let name = part.split('.').next().unwrap_or("").trim_end_matches(' ');
    matches!(name, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || ["com", "lpt"].iter().any(|prefix| {
            name.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
}

fn cp932(value: &str) -> bool {
    if value.is_ascii() {
        return true;
    }
    let wide: Vec<u16> = value.encode_utf16().collect();
    let Ok(len) = i32::try_from(wide.len()) else {
        return false;
    };
    let Some(capacity) = len.checked_mul(2) else {
        return false;
    };
    let mut encoded = vec![0; capacity as usize];
    let mut substituted = 0;
    // SAFETY: both buffers are initialized and remain live during the call.
    // CP932 outputs at most two bytes per UTF-16 code unit.
    let size = unsafe {
        WideCharToMultiByte(
            932,
            WC_NO_BEST_FIT_CHARS,
            wide.as_ptr(),
            len,
            encoded.as_mut_ptr(),
            capacity,
            std::ptr::null(),
            &mut substituted,
        )
    };
    size > 0 && substituted == 0
}
