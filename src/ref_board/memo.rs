//! Committed memo text, edit identity and native-free text/layout decisions.
use super::{geometry::Rect, model::ItemId};

pub(crate) const TEXT_LIMIT: usize = 1000; // Unicode EDIT: UTF-16 code units.
pub(crate) const MAX_LINES: usize = 6;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Session(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Edit {
    pub item: ItemId,
    pub session: Session,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Click {
    pub button: super::board_state::PointerButton,
    pub item: ItemId,
    pub token: super::board_state::CaptureToken,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RejectModal {
    CaptureSelect(super::capture_state::Session),
    MemoEdit(Edit),
    /// One owner from the outside down through its matching captured up.
    MemoCommitClick {
        edit: Edit,
        click: Click,
    },
    ConsumedClick(Click),
}

pub(crate) fn valid_text(text: &str) -> bool {
    !text.contains('\0') && text.encode_utf16().count() <= TEXT_LIMIT
}
/// The EDIT default procedure owns IME. Only committed EDIT text is read;
/// no preedit retrieval, forced commit or synthetic key is used.
pub(crate) fn edit_key(key: u32, ctrl: bool, composing: bool) -> Option<bool> {
    if composing {
        None
    } else {
        match key {
            13 if ctrl => Some(true),
            27 => Some(false),
            _ => None,
        }
    }
}
pub(crate) fn rect(image: Rect, height: i32) -> Rect {
    Rect {
        x: image.x,
        y: image.y + image.height,
        width: image.width,
        height: f64::from(height),
    }
}
/// Display memos may extend offscreen; interactive editors must remain usable.
/// Prefer below, then above, finally clamp. Oversized editors fit the work area.
pub(crate) fn editor_rect(image: Rect, height: i32, work: Rect) -> Rect {
    let width = image.width.max(1.0).min(work.width.max(1.0));
    let height = f64::from(height).max(1.0).min(work.height.max(1.0));
    let bottom = work.y + work.height;
    let below = image.y + image.height;
    let above = image.y - height;
    let y = if below >= work.y && below + height <= bottom {
        below
    } else if above >= work.y && above + height <= bottom {
        above
    } else {
        below.clamp(work.y, (bottom - height).max(work.y))
    };
    Rect {
        x: image
            .x
            .clamp(work.x, (work.x + work.width - width).max(work.x)),
        y,
        width,
        height,
    }
}
/// Cache key excludes x/y/opacity: moves reuse measured lines and DPI font.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MeasureKey {
    pub text: String,
    pub width: i32,
    pub dpi: u32,
}
#[derive(Default)]
pub(crate) struct LayoutCache {
    pub key: Option<MeasureKey>,
    pub lines: Vec<String>,
}
impl LayoutCache {
    pub fn needs_measure(&self, text: &str, width: i32, dpi: u32) -> bool {
        self.key
            .as_ref()
            .is_none_or(|key| key.text != text || key.width != width || key.dpi != dpi)
    }
    pub fn update(
        &mut self,
        text: &str,
        width: i32,
        dpi: u32,
        padding: i32,
        measure: impl FnMut(&str) -> i32,
    ) {
        if self.needs_measure(text, width, dpi) {
            self.lines = lines(text, width - 2 * padding, measure);
            self.key = Some(MeasureKey {
                text: text.into(),
                width,
                dpi,
            });
        }
    }
}

/// Wrap at whitespace where possible; use scalar boundaries (never split a
/// surrogate). If more than six lines exist the last visible line is just ….
pub(crate) fn lines(text: &str, width: i32, mut measure: impl FnMut(&str) -> i32) -> Vec<String> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut result = Vec::new();
    for paragraph in text.split('\n') {
        let mut rest = paragraph;
        loop {
            if rest.is_empty() {
                result.push(String::new());
                break;
            }
            let mut end = 0;
            let mut space = None;
            for (index, ch) in rest.char_indices() {
                let next = index + ch.len_utf8();
                if measure(&rest[..next]) > width.max(1) && end != 0 {
                    break;
                }
                end = next;
                if ch.is_whitespace() {
                    space = Some(next);
                }
            }
            if end < rest.len() {
                end = space.filter(|space| *space <= end).unwrap_or(end);
            }
            result.push(rest[..end].to_owned());
            rest = &rest[end..];
            if rest.is_empty() {
                break;
            }
            if result.len() > MAX_LINES {
                break;
            }
        }
        if result.len() > MAX_LINES {
            break;
        }
    }
    if result.len() > MAX_LINES {
        result.truncate(MAX_LINES);
        result[MAX_LINES - 1] = "…".into();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrapping_caps_six_lines_and_uses_ellipsis_without_splitting_unicode() {
        let measure = |s: &str| s.chars().count() as i32;
        assert_eq!(lines("😀あいうえ", 2, measure), ["😀あ", "いう", "え"]);
        assert_eq!(
            lines("1\n2\n3\n4\n5\n6\n7", 20, measure),
            ["1", "2", "3", "4", "5", "…"]
        );
        assert_eq!(lines("a\r\nb", 20, measure), ["a", "b"]);
        assert!(valid_text(&"😀".repeat(500)));
        assert!(!valid_text(&"😀".repeat(501)));
    }
    #[test]
    fn ime_keys_remain_with_edit_and_geometry_uses_applied_image_only() {
        for key in [13, 27] {
            assert_eq!(edit_key(key, true, true), None);
        }
        assert_eq!(edit_key(13, true, false), Some(true));
        assert_eq!(edit_key(27, false, false), Some(false));
        assert_eq!(edit_key(13, false, false), None);
        let image = Rect {
            x: -101.0,
            y: 3.0,
            width: 257.0,
            height: 129.0,
        };
        assert_eq!(
            rect(image, 24),
            Rect {
                x: -101.0,
                y: 132.0,
                width: 257.0,
                height: 24.0
            }
        );
    }
}
