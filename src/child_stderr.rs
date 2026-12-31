//! Bounded diagnostics for untrusted child stderr.
use mimageviewer_safe_log::SafeText;
use std::io::{BufRead, BufReader, Read};

pub(crate) struct ChildStderr {
    kind: &'static str,
    lines: u64,
    bytes: u64,
}

impl ChildStderr {
    pub(crate) fn drain(reader: impl Read, kind: &'static str) {
        Self::read(reader, kind, |_, _| None, crate::logger::write);
    }

    // The observer receives bounded byte chunks and a line-boundary notification.
    pub(crate) fn read(
        reader: impl Read,
        kind: &'static str,
        mut observe: impl FnMut(&[u8], bool) -> Option<&'static str>,
        mut emit: impl FnMut(SafeText),
    ) {
        let mut state = Self {
            kind,
            lines: 0,
            bytes: 0,
        };
        let mut reader = BufReader::new(reader);
        let mut length = 0u64;
        let mut last = None;
        loop {
            let buffer = match reader.fill_buf() {
                Ok(buffer) if !buffer.is_empty() => buffer,
                _ => break,
            };
            let newline = buffer.iter().position(|&byte| byte == b'\n');
            let count = newline.unwrap_or(buffer.len());
            let chunk = &buffer[..count];
            length = length.saturating_add(count as u64);
            if let Some(&byte) = chunk.last() {
                last = Some(byte);
            }
            let classification = observe(chunk, newline.is_some());
            if newline.is_some() {
                state.line(
                    length.saturating_sub(u64::from(last == Some(b'\r'))),
                    classification,
                    &mut emit,
                );
                length = 0;
                last = None;
            }
            reader.consume(count + usize::from(newline.is_some()));
        }
        if length != 0 {
            let classification = observe(&[], true);
            state.line(length, classification, &mut emit);
        }
        let Self { kind, lines, bytes } = state;
        emit(crate::safe_format!(
            "child stderr kind={kind} lines={lines} bytes={bytes}"
        ));
    }

    fn line(
        &mut self,
        length: u64,
        classification: Option<&'static str>,
        emit: &mut impl FnMut(SafeText),
    ) {
        self.lines = self.lines.saturating_add(1);
        self.bytes = self.bytes.saturating_add(length);
        if self.lines <= 64 {
            let kind = self.kind;
            if let Some(classification) = classification {
                emit(crate::safe_format!(
                    "child stderr kind={kind} bytes={length} classification={classification}"
                ));
            } else {
                emit(crate::safe_format!(
                    "child stderr kind={kind} bytes={length}"
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn stderr_file_contains_lengths_only_and_drains_all_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stderr.log");
        let mut input = b"mixed <s cafe>\ninvalid \xff\n".to_vec();
        input.extend_from_slice("日本語 空白🙂\u{202e}2024.jpg cafe\n".as_bytes());
        input.extend(std::iter::repeat_n(b'x', 1024 * 1024));
        input.push(b'\n');
        input.extend(std::iter::repeat_n(b"z\n", 62).flatten().copied());
        input.extend_from_slice(b"tail");
        let mut file = std::fs::File::create(&path).unwrap();
        ChildStderr::read(
            input.as_slice(),
            "vlm",
            |_, _| None,
            |line| {
                writeln!(file, "{line}").unwrap();
            },
        );
        drop(file);
        let output = std::fs::read_to_string(path).unwrap();
        let lines: Vec<_> = output.lines().collect();
        assert_eq!(lines.len(), 65);
        assert_eq!(lines[3], "child stderr kind=vlm bytes=1048576");
        assert!(lines[64].starts_with("child stderr kind=vlm lines=67 bytes="));
        for marker in [
            "日本語",
            "空白",
            "🙂",
            "\u{202e}",
            "2024.jpg",
            "cafe",
            "mixed",
            "invalid",
            "tail",
        ] {
            assert!(!output.contains(marker));
        }
    }
}
