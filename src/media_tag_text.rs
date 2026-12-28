//! ファイル由来の辞書は必ずここを通す。wrapper の `get` / `iter` は
//! `from_utf8_unchecked` を使うため、不正な UTF-8 のタグには使えない。

use encoding_rs::{SHIFT_JIS, WINDOWS_1252};
use ffmpeg_the_third::{DictionaryRef, ffi};
use std::ffi::{CStr, CString};

pub(crate) struct TagDict<'a> {
    dict: &'a DictionaryRef<'a>,
}

impl<'a> TagDict<'a> {
    pub(crate) fn new(dict: &'a DictionaryRef<'a>) -> Self {
        Self { dict }
    }

    pub(crate) fn get(&self, key: &str) -> Option<String> {
        let key = CString::new(key).unwrap();
        // SAFETY: the borrowed dictionary stays alive and immutable throughout this
        // lookup. FFmpeg entries own NUL-terminated strings; no UTF-8 is assumed.
        unsafe {
            let entry = ffi::av_dict_get(self.dict.as_ptr(), key.as_ptr(), std::ptr::null_mut(), 0);
            if entry.is_null() {
                return None;
            }
            Some(decode_tag_text(if (*entry).value.is_null() {
                &[]
            } else {
                CStr::from_ptr((*entry).value).to_bytes()
            }))
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (String, String)> + '_ {
        let mut previous = std::ptr::null_mut();
        let mut done = false;
        std::iter::from_fn(move || {
            if done {
                return None;
            }
            // SAFETY: self holds an immutable borrow for the iterator's lifetime.
            // previous is either null or an entry from this same dictionary. Each
            // nonnull key/value is NUL-terminated and is copied before returning.
            unsafe {
                let entry = ffi::av_dict_get(
                    self.dict.as_ptr(),
                    c"".as_ptr(),
                    previous,
                    ffi::AV_DICT_IGNORE_SUFFIX,
                );
                if entry.is_null() {
                    done = true;
                    return None;
                }
                previous = entry;
                let key = if (*entry).key.is_null() {
                    &[]
                } else {
                    CStr::from_ptr((*entry).key).to_bytes()
                };
                let value = if (*entry).value.is_null() {
                    &[]
                } else {
                    CStr::from_ptr((*entry).value).to_bytes()
                };
                Some((
                    String::from_utf8_lossy(key).into_owned(),
                    decode_tag_text(value),
                ))
            }
        })
    }
}

fn firm(lead: u8) -> bool {
    matches!(
        lead,
        0x82 | 0x83 | 0x86 | 0x87 | 0x88 | 0x89 | 0x8d | 0x8f | 0x90 | 0x98 | 0x99 | 0x9d
    )
}

fn cp932_reading(bytes: &[u8]) -> Option<String> {
    let wrapped = matches!(
        (bytes.first(), bytes.last()),
        (Some(0x91), Some(0x92))
            | (Some(0x93), Some(0x94))
            | (Some(0x84), Some(0x93))
            | (Some(0x82), Some(0x91))
            | (Some(0x8b), Some(0x9b))
    );
    let mut text = String::with_capacity(bytes.len());
    let (mut i, mut run) = (0, 0);
    let (mut run_firm, mut run_high, mut single_allowed) = (false, false, false);
    let (mut evidence, mut single_evidence, mut letters) = (false, false, false);
    // Flush each C1 run once. Singleton evidence is applied after the entire text
    // has been scanned, because a later ASCII letter disqualifies it.
    let flush =
        |run, run_firm, run_high, single_allowed, evidence: &mut bool, single: &mut bool| {
            if run >= 2 && (run_firm || (run_high && !wrapped)) {
                *evidence = true;
            }
            if run == 1 && (run_firm || run_high) && single_allowed && !wrapped {
                *single = true;
            }
        };
    while i < bytes.len() {
        let lead = bytes[i];
        let size = if lead < 0x80 || (0xa1..=0xdf).contains(&lead) {
            1
        } else if (0x81..=0x9f).contains(&lead) || (0xe0..=0xfc).contains(&lead) {
            if i + 1 == bytes.len() {
                if matches!(bytes.len(), 28 | 30) {
                    break;
                }
                return None;
            }
            let trail = bytes[i + 1];
            if !(0x40..=0xfc).contains(&trail) || trail == 0x7f {
                return None;
            }
            2
        } else {
            return None;
        };
        let decoded =
            SHIFT_JIS.decode_without_bom_handling_and_without_replacement(&bytes[i..i + size])?;
        if decoded
            .chars()
            .any(|c| ('\u{e000}'..='\u{f8ff}').contains(&c))
        {
            return None;
        }
        letters |= decoded.chars().any(|c| c.is_ascii_alphabetic());
        text.push_str(&decoded);
        if size == 2 && (0x81..=0x9f).contains(&lead) {
            let trail = bytes[i + 1];
            run += 1;
            run_firm |= firm(lead);
            run_high |= trail >= 0x80;
            single_allowed =
                lead != 0x92 && trail != 0x85 && !((0x91..=0x94).contains(&lead) && trail <= 0x9f);
            evidence |=
                lead == 0x81 || (matches!(lead, 0x8d | 0x8f | 0x90 | 0x9d) && trail >= 0x80);
        } else {
            flush(
                run,
                run_firm,
                run_high,
                single_allowed,
                &mut evidence,
                &mut single_evidence,
            );
            run = 0;
            run_firm = false;
            run_high = false;
        }
        i += size;
    }
    flush(
        run,
        run_firm,
        run_high,
        single_allowed,
        &mut evidence,
        &mut single_evidence,
    );
    (evidence || (single_evidence && !letters)).then_some(text)
}

pub(crate) fn decode_tag_text(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        if text.is_ascii() || text.chars().any(|c| c > '\u{ff}') {
            return text.to_owned();
        }
        let original: Vec<u8> = text.chars().map(|c| c as u8).collect();
        if !original.is_ascii() && std::str::from_utf8(&original).is_ok() {
            return text.to_owned();
        }
        return cp932_reading(&original).unwrap_or_else(|| text.to_owned());
    }
    // Walk disjoint valid UTF-8 prefixes and invalid spans, never rescanning the
    // remaining suffix byte by byte. This is linear even for long descriptions.
    let (mut offset, mut long_bytes, mut any_multibyte, mut end) = (0, 0, false, bytes.len());
    let high_bytes = bytes.iter().filter(|&&b| b >= 0x80).count();
    while offset < bytes.len() {
        let (valid_len, error) = match std::str::from_utf8(&bytes[offset..]) {
            Ok(_) => (bytes.len() - offset, None),
            Err(e) => (e.valid_up_to(), Some(e)),
        };
        // This prefix was just validated; use the checked conversion anyway.
        for c in std::str::from_utf8(&bytes[offset..offset + valid_len])
            .unwrap()
            .chars()
        {
            any_multibyte |= c.len_utf8() >= 2;
            if c.len_utf8() >= 3 {
                long_bytes += c.len_utf8();
            }
        }
        offset += valid_len;
        match error {
            Some(e) => match e.error_len() {
                Some(n) => offset += n,
                None => {
                    end = offset;
                    break;
                }
            },
            None => break,
        }
    }
    if long_bytes > high_bytes / 2 {
        return String::from_utf8_lossy(&bytes[..end]).into_owned();
    }
    if let Some(text) = cp932_reading(bytes) {
        return text;
    }
    if any_multibyte {
        return String::from_utf8_lossy(&bytes[..end]).into_owned();
    }
    WINDOWS_1252
        .decode_without_bom_handling(bytes)
        .0
        .into_owned()
}

#[cfg(test)]
#[path = "media_tag_text_tests.rs"]
pub(crate) mod tests;
