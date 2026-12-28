//! ファイル由来の辞書は必ずここを通す。wrapper の `get` / `iter` は
//! `from_utf8_unchecked` を使うため、不正な UTF-8 のタグには使えない。
//! 生バイト → 文字への復元 → trim・空判定の順を守る。復元前の U+00A0・U+0085 は
//! CP932 の 2 バイト目や切れた先頭バイトの場合があり、先に空白として除去すると壊れる。
//! 他ソフトが保存時に `\` を増減したタグは、元のバイトが残っていないため復元できない。

use encoding_rs::{SHIFT_JIS, WINDOWS_1252};
use ffmpeg_the_third::{DictionaryRef, ffi};
use std::ffi::{CStr, CString};

/// Ephemeral decision over all dictionaries of one open file, never cached.
#[derive(Clone, Copy)]
pub(crate) struct FileTagText {
    cp932: bool,
}

impl FileTagText {
    pub(crate) fn from_input(input: &ffmpeg_the_third::format::context::Input) -> Self {
        let cp932 = Self::dictionary_evidence(&input.metadata())
            || input
                .streams()
                .any(|s| Self::dictionary_evidence(&s.metadata()))
            || input
                .chapters()
                .any(|c| Self::dictionary_evidence(&c.metadata()));
        Self { cp932 }
    }

    #[cfg(test)]
    pub(crate) fn from_dictionary(dict: &DictionaryRef<'_>) -> Self {
        Self {
            cp932: Self::dictionary_evidence(dict),
        }
    }

    fn dictionary_evidence(dict: &DictionaryRef<'_>) -> bool {
        Self { cp932: false }
            .dict(dict)
            .raw_iter()
            .any(|(_, bytes)| mismatch_bytes(bytes).is_some_and(|b| cp932_reading(&b).is_some()))
    }

    pub(crate) fn dict<'a>(&self, dict: &'a DictionaryRef<'a>) -> TagDict<'a> {
        TagDict { dict, file: *self }
    }

    fn decode(&self, bytes: &[u8]) -> String {
        decode_with_file(bytes, self.cp932)
    }
}

pub(crate) struct TagDict<'a> {
    dict: &'a DictionaryRef<'a>,
    file: FileTagText,
}

impl<'a> TagDict<'a> {
    pub(crate) fn get(&self, key: &str) -> Option<String> {
        let key = CString::new(key).unwrap();
        // SAFETY: the borrowed dictionary stays alive and immutable throughout this
        // lookup. FFmpeg entries own NUL-terminated strings; no UTF-8 is assumed.
        unsafe {
            let entry = ffi::av_dict_get(self.dict.as_ptr(), key.as_ptr(), std::ptr::null_mut(), 0);
            if entry.is_null() {
                return None;
            }
            Some(self.file.decode(if (*entry).value.is_null() {
                &[]
            } else {
                CStr::from_ptr((*entry).value).to_bytes()
            }))
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.raw_iter().map(|(key, value)| {
            (
                String::from_utf8_lossy(key).into_owned(),
                self.file.decode(value),
            )
        })
    }

    fn raw_iter(&self) -> impl Iterator<Item = (&[u8], &[u8])> + '_ {
        let mut previous = std::ptr::null_mut();
        let mut done = false;
        std::iter::from_fn(move || {
            if done {
                return None;
            }
            // SAFETY: self holds an immutable borrow for the iterator's lifetime.
            // previous is either null or an entry from this same dictionary. Each
            // nonnull key/value is NUL-terminated and remains valid throughout
            // the immutable borrow. Callers never assume its bytes are UTF-8.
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
                Some((key, value))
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

/// Two western characters can form one UTF-8 character by chance: `É®` is U+026E and
/// `Â’` is U+0092. The results are C1 controls or sit in U+0180..U+036F, so a character
/// there is never evidence of UTF-8.
fn chance_utf8(c: char) -> bool {
    matches!(c, '\u{80}'..='\u{9f}' | '\u{180}'..='\u{36f}')
}

/// Bytes that were UTF-8 before a tool marked them Latin-1.
fn restored_utf8(bytes: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(bytes).ok()?;
    let (mut count, mut latin, mut wide, mut chance) = (0, false, false, false);
    for c in text.chars().filter(|&c| c >= '\u{80}') {
        count += 1;
        latin |= c <= '\u{17f}';
        wide |= c >= '\u{800}';
        chance |= chance_utf8(c);
    }
    (wide || (!chance && (latin || count >= 2))).then_some(text)
}

/// `“l’é`: an opening quote, one letter, an apostrophe and an accented letter are two
/// valid CP932 characters (`徒逓`), but western titles use them. Never evidence.
fn quoted_elision(run: &[(u8, u8)]) -> bool {
    matches!(
        run,
        [(0x84 | 0x91 | 0x93, letter), (0x92, 0x9c | 0xc0..=0xff)] if letter.is_ascii_alphabetic()
    )
}

/// Only mistagged values can supply evidence or receive sibling repair.
fn mismatch_bytes(bytes: &[u8]) -> Option<std::borrow::Cow<'_, [u8]>> {
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            if text.is_ascii() || text.chars().any(|c| c > '\u{ff}') {
                return None;
            }
            let original: Vec<u8> = text.chars().map(|c| c as u8).collect();
            if restored_utf8(&original).is_some() {
                return None;
            }
            Some(std::borrow::Cow::Owned(original))
        }
        Err(_) => (!utf8_stats(bytes).0).then_some(std::borrow::Cow::Borrowed(bytes)),
    }
}

/// Weaker reading for a value whose file is already known to hold CP932 tags. A
/// correct western value can sit in the same file, so runs that look western reject it.
fn cp932_sibling_reading(bytes: &[u8]) -> Option<String> {
    // Runs of non-ASCII characters as (lead, trail); a half-width kana has trail 0.
    let (mut run, mut any, mut rejected) = (Vec::new(), false, false);
    let (mut left_letter, mut previous_letter) = (false, false);
    let text = scan_cp932(bytes, |lead, trail, _, _| {
        if lead < 0x80 {
            let letter = lead.is_ascii_alphabetic();
            rejected |= western_run(&run, left_letter, letter);
            run.clear();
            previous_letter = letter;
        } else {
            if run.is_empty() {
                left_letter = previous_letter;
            }
            any = true;
            run.push((lead, trail));
        }
    })?;
    rejected |= western_run(&run, left_letter, false);
    // An ASCII value with only a cut lead at the end is a western title ending in `é`.
    (any && !rejected).then_some(text)
}

fn western_run(run: &[(u8, u8)], left_letter: bool, right_letter: bool) -> bool {
    if run.is_empty() {
        return false;
    }
    let c1 = |lead: u8| (0x81..=0x9f).contains(&lead);
    let c1_count = run.iter().filter(|&&(lead, _)| c1(lead)).count();
    let solid = run.iter().any(|&(lead, _)| lead == 0x81 || firm(lead));
    // `Bénabar`, `Don’t`
    (!solid && c1_count < 2 && (left_letter || right_letter))
        // `À la`, `©®`. Three or more (`ÀÉÈ`) still read as half-width kana such as `ｻｸﾗ`
        || (run.len() < 3 && run.iter().all(|&(_, trail)| trail == 0))
        // `ça va`, `är`: the letter after the accent was read as a trail byte
        || (c1_count == 0 && run.iter().any(|&(_, trail)| trail.is_ascii_alphabetic()))
        || quoted_elision(run)
}

fn scan_cp932(bytes: &[u8], mut visit: impl FnMut(u8, u8, usize, &str)) -> Option<String> {
    let mut text = String::with_capacity(bytes.len());
    let mut i = 0;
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
        visit(
            lead,
            if size == 2 { bytes[i + 1] } else { 0 },
            size,
            &decoded,
        );
        text.push_str(&decoded);
        i += size;
    }
    Some(text)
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
    let mut run = Vec::new();
    let mut single_allowed = false;
    let (mut evidence, mut single_evidence, mut letters) = (false, false, false);
    // Flush each C1 run once. Singleton evidence is applied after the entire text
    // has been scanned, because a later ASCII letter disqualifies it.
    let flush =
        |run: &mut Vec<(u8, u8)>, single_allowed, evidence: &mut bool, single: &mut bool| {
            let run_firm = run.iter().any(|&(lead, _)| firm(lead));
            let run_high = run.iter().any(|&(_, trail)| trail >= 0x80);
            if run.len() >= 2 && (run_firm || (run_high && !wrapped)) && !quoted_elision(run) {
                *evidence = true;
            }
            if run.len() == 1 && (run_firm || run_high) && single_allowed && !wrapped {
                *single = true;
            }
            run.clear();
        };
    let text = scan_cp932(bytes, |lead, trail, size, decoded| {
        letters |= decoded.chars().any(|c| c.is_ascii_alphabetic());
        if size == 2 && (0x81..=0x9f).contains(&lead) {
            run.push((lead, trail));
            single_allowed =
                lead != 0x92 && trail != 0x85 && !((0x91..=0x94).contains(&lead) && trail <= 0x9f);
            evidence |=
                lead == 0x81 || (matches!(lead, 0x8d | 0x8f | 0x90 | 0x9d) && trail >= 0x80);
        } else {
            flush(
                &mut run,
                single_allowed,
                &mut evidence,
                &mut single_evidence,
            );
        }
    })?;
    flush(
        &mut run,
        single_allowed,
        &mut evidence,
        &mut single_evidence,
    );
    (evidence || (single_evidence && !letters)).then_some(text)
}

#[cfg(test)]
fn decode_tag_text(bytes: &[u8]) -> String {
    decode_with_file(bytes, false)
}

fn decode_with_file(bytes: &[u8], cp932: bool) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        if text.is_ascii() || text.chars().any(|c| c > '\u{ff}') {
            return text.to_owned();
        }
        let original: Vec<u8> = text.chars().map(|c| c as u8).collect();
        if let Some(restored) = restored_utf8(&original) {
            return restored.to_owned();
        }
        return cp932_reading(&original)
            .or_else(|| cp932.then(|| cp932_sibling_reading(&original)).flatten())
            .unwrap_or_else(|| text.to_owned());
    }
    let (mostly, probably, end) = utf8_stats(bytes);
    if mostly {
        return String::from_utf8_lossy(&bytes[..end]).into_owned();
    }
    if let Some(text) = cp932_reading(bytes) {
        return text;
    }
    if cp932 {
        if let Some(text) = cp932_sibling_reading(bytes) {
            return text;
        }
    }
    if probably {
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

/// How far an invalid value is still UTF-8: clearly (checked before CP932), probably
/// (checked after it), and the end without a cut last character.
fn utf8_stats(bytes: &[u8]) -> (bool, bool, usize) {
    // Walk disjoint valid UTF-8 prefixes and invalid spans, never rescanning the
    // remaining suffix byte by byte. This is linear even for long descriptions.
    let (mut offset, mut long_bytes, mut valid_bytes, mut end) = (0, 0, 0, bytes.len());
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
            if c.len_utf8() >= 2 && !chance_utf8(c) {
                valid_bytes += c.len_utf8();
            }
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
    // One character can be chance (`上下` in CP932 holds one), so clearly needs two.
    (
        long_bytes >= 6 && long_bytes > high_bytes / 2,
        valid_bytes > high_bytes / 2,
        end,
    )
}
