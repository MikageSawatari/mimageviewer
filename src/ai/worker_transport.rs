//! VLM / ASR 共通のプロセス、実行ファイルと length-framed IPC。
use crate::job_process::{self, JobChild, KillHandle, StdinMode};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::Instant;
#[cfg(not(feature = "portable"))]
#[path = "vlm_worker_extract.rs"]
mod extract;
pub(crate) const MAX_FRAME: usize = 16 * 1024 * 1024;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerError {
    Timeout,
    Unavailable,
    Fatal(String),
    Protocol(String),
    Io(String),
}

impl std::fmt::Display for WorkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AI worker: {self:?}")
    }
}
impl std::error::Error for WorkerError {}
impl From<io::Error> for WorkerError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

pub(crate) struct Frame {
    pub header: Value,
    pub bytes: Vec<u8>,
}

pub(crate) fn encode_frame(header: &Value, bytes: &[u8]) -> Result<Vec<u8>, WorkerError> {
    let json = serde_json::to_vec(header).map_err(|e| WorkerError::Protocol(e.to_string()))?;
    let len = 4usize
        .checked_add(json.len())
        .and_then(|n| n.checked_add(bytes.len()))
        .filter(|n| *n <= MAX_FRAME)
        .ok_or_else(|| WorkerError::Protocol("frame too large".into()))?;
    let mut frame = Vec::with_capacity(len + 4);
    frame.extend_from_slice(&(len as u32).to_le_bytes());
    frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
    frame.extend_from_slice(&json);
    frame.extend_from_slice(bytes);
    Ok(frame)
}

pub(crate) fn read_frame(reader: &mut impl Read) -> Result<Frame, WorkerError> {
    let mut prefix = [0; 4];
    reader.read_exact(&mut prefix)?;
    let len = u32::from_le_bytes(prefix) as usize;
    if !(4..=MAX_FRAME).contains(&len) {
        return Err(WorkerError::Protocol("invalid frame length".into()));
    }
    let mut body = vec![0; len];
    reader.read_exact(&mut body)?;
    let json_len = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
    if json_len == 0 || json_len > len - 4 {
        return Err(WorkerError::Protocol("invalid JSON length".into()));
    }
    let header: Value = serde_json::from_slice(&body[4..4 + json_len])
        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
    if !header.is_object() {
        return Err(WorkerError::Protocol("JSON object required".into()));
    }
    Ok(Frame {
        header,
        bytes: body[4 + json_len..].to_vec(),
    })
}

/// Resolve/extract only on a worker thread. Release builds ignore overrides.
pub fn worker_executable() -> io::Result<PathBuf> {
    let override_path = if cfg!(debug_assertions) {
        std::env::var_os("MIV_VLM_WORKER")
    } else {
        None
    };
    match worker_executable_source(
        cfg!(debug_assertions),
        cfg!(feature = "portable"),
        override_path,
    ) {
        WorkerExecutableSource::Override(path) => Ok(path),
        #[cfg(feature = "portable")]
        WorkerExecutableSource::Bundled => {
            crate::native_assets::bundled("mimageviewer-vlm.exe").map_err(io::Error::other)
        }
        #[cfg(not(feature = "portable"))]
        WorkerExecutableSource::Embedded => extract::worker_executable(),
        _ => unreachable!("worker source must match the compile-time portable feature"),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WorkerExecutableSource {
    Override(PathBuf),
    Bundled,
    Embedded,
}

// Keep the precedence independent of environment mutation and filesystem I/O so
// both build flavors and release's ignored override are covered in one test.
pub(crate) fn worker_executable_source(
    debug: bool,
    portable: bool,
    override_path: Option<OsString>,
) -> WorkerExecutableSource {
    if debug && let Some(path) = override_path {
        return WorkerExecutableSource::Override(path.into());
    }
    if portable {
        WorkerExecutableSource::Bundled
    } else {
        WorkerExecutableSource::Embedded
    }
}

/// 起動と stderr の所有を共有する。各役割の stdin/stdout と状態は独立。
pub(crate) fn spawn_pipes(
    executable: &Path,
    args: &[OsString],
    role: &'static str,
) -> io::Result<(JobChild, KillHandle, std::fs::File, std::fs::File)> {
    let mut child = job_process::spawn(
        executable,
        args,
        &std::env::vars_os().collect::<Vec<_>>(),
        StdinMode::Pipe,
    )?;
    let stdin = child.take_stdin()?;
    let stdout = child.take_stdout()?;
    let stderr = child.take_stderr()?;
    let kill = child.kill_handle();
    std::thread::Builder::new()
        .name(format!("{role}-stderr"))
        .spawn(move || {
            drain_stderr(stderr, role);
        })?;
    Ok((child, kill, stdin, stdout))
}

const MAX_STDERR_SHAPES: usize = 4096;
const STDERR_TAIL_LINES: usize = 64;

fn drain_stderr(reader: impl Read, role: &str) {
    let mut reader = BufReader::new(reader);
    let numbers = regex::Regex::new(
        r"[+-]?(?:0[xX][0-9a-fA-F]+|(?:[0-9]+(?:\.[0-9]+)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?)",
    )
    .unwrap();
    let mut shapes = HashSet::new();
    let mut omitted = 0u64;
    let mut tail = VecDeque::with_capacity(STDERR_TAIL_LINES);
    let started_at = Instant::now();
    loop {
        let mut chunk = Vec::new();
        match reader.by_ref().take(8192).read_until(b'\n', &mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let received_at = started_at.elapsed();
                let text = String::from_utf8_lossy(&chunk);
                let line = text.trim_end_matches(['\r', '\n']);
                if line.trim().is_empty() {
                    continue;
                }
                // Keep even suppressed lines so the final diagnostics retain their original values.
                if tail.len() == STDERR_TAIL_LINES {
                    let _ = tail.pop_front();
                }
                tail.push_back((received_at, line.to_owned()));
                let shape = numbers
                    .replace_all(line, "#")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if shapes.contains(&shape) {
                    omitted += 1;
                    continue;
                }
                // At capacity, keep logging new shapes without remembering them.
                if shapes.len() < MAX_STDERR_SHAPES {
                    shapes.insert(shape);
                }
                crate::log!("{role}_worker: {line}");
            }
        }
    }
    if omitted != 0 {
        crate::log!("{role}_worker: omitted {omitted} repeated log lines");
        crate::log!(
            "{role}_worker: last {} lines received (repeated below with their times):",
            tail.len()
        );
        for (received_at, line) in tail {
            crate::log!("{role}_worker: [+{:.3}s] {line}", received_at.as_secs_f64());
        }
    }
}

#[cfg(test)]
mod stderr_tests {
    use super::*;

    fn expected_line(role: &str, text: &str) -> String {
        crate::safe_format!("{role}_worker: {}", text.to_owned()).into_string()
    }

    fn assert_stderr_tail(lines: &[String], role: &str, expected: &[impl AsRef<str>]) {
        assert_eq!(lines.len(), expected.len() + 1);
        assert_eq!(
            lines[0],
            format!(
                "{role}_worker: last {} lines received (repeated below with their times):",
                expected.len()
            )
        );
        let prefix = format!("{role}_worker: ");
        let timestamp = regex::Regex::new(r"^\[\+[0-9]+\.[0-9]{3}s\] ").unwrap();
        for (actual, expected) in lines[1..].iter().zip(expected) {
            let text = actual.strip_prefix(prefix.as_str()).unwrap();
            let time = timestamp.find(text).expect("elapsed time prefix");
            assert_eq!(
                &text[time.end()..],
                crate::safe_format!("{}", expected.as_ref().to_owned()).as_str()
            );
        }
    }

    #[test]
    fn worker_stderr_deduplicates_shapes_and_reports_omitted_lines() {
        let input = concat!(
            " \t tensor 12 offset 0xAa size 3.25\t \r\n",
            "tensor 99 offset 0XFF size 4.5\n",
            "tensor\t12  offset 0xAa size 3.25\n",
            "tensor -7 offset 0x3 size +4\n",
            "tensor 5 offset 0xFF size 1.5e+2\n",
            "\n \t\r\n",
            "error: load failed at 5\n",
            "error: load failed at 6\n",
            "summary: done\n",
        );
        for role in ["vlm", "asr", "chat"] {
            let (_, lines) = crate::logger::capture_for_test(|| {
                drain_stderr(input.as_bytes(), role);
            });
            assert_eq!(
                &lines[..4],
                &[
                    expected_line(role, " \t tensor 12 offset 0xAa size 3.25\t "),
                    expected_line(role, "error: load failed at 5"),
                    expected_line(role, "summary: done"),
                    format!("{role}_worker: omitted 5 repeated log lines"),
                ]
            );
            assert_stderr_tail(
                &lines[4..],
                role,
                &[
                    " \t tensor 12 offset 0xAa size 3.25\t ",
                    "tensor 99 offset 0XFF size 4.5",
                    "tensor\t12  offset 0xAa size 3.25",
                    "tensor -7 offset 0x3 size +4",
                    "tensor 5 offset 0xFF size 1.5e+2",
                    "error: load failed at 5",
                    "error: load failed at 6",
                    "summary: done",
                ],
            );
        }
    }

    #[test]
    fn worker_stderr_ignores_blank_lines_without_counting_them() {
        let (_, lines) = crate::logger::capture_for_test(|| {
            drain_stderr(&b"\n\r\n \t\r\n"[..], "vlm");
        });
        assert!(lines.is_empty());
    }

    #[test]
    fn worker_stderr_keeps_new_shapes_after_limit() {
        let mut input = String::new();
        let mut expected = Vec::new();
        for index in 0..MAX_STDERR_SHAPES {
            // Use letters so the numeric normalization cannot merge these shapes.
            let name = format!("{index:b}").replace('0', "a").replace('1', "b");
            let line = format!("shape {name}");
            input.push_str(&line);
            input.push('\n');
            expected.push(expected_line("vlm", &line));
        }
        input.push_str("late error 10\nlate error 20\nshape a\n");
        expected.extend([
            expected_line("vlm", "late error 10"),
            expected_line("vlm", "late error 20"),
            "vlm_worker: omitted 1 repeated log lines".to_owned(),
        ]);
        let (_, lines) = crate::logger::capture_for_test(|| {
            drain_stderr(input.as_bytes(), "vlm");
        });
        assert_eq!(&lines[..expected.len()], expected.as_slice());
        let expected_tail: Vec<_> = input
            .lines()
            .skip(MAX_STDERR_SHAPES + 3 - STDERR_TAIL_LINES)
            .collect();
        assert_stderr_tail(&lines[expected.len()..], "vlm", &expected_tail);
    }

    #[test]
    fn worker_stderr_replays_only_last_64_nonempty_lines_in_order() {
        let mut received: Vec<_> = (0..70)
            .map(|index| format!(" \taddress 0x{index:04x} step {index}\t "))
            .collect();
        received.push("summary: done".into());
        let input = format!("{}\r\n\r\n", received.join("\r\n \t\r\n"));
        let (_, lines) = crate::logger::capture_for_test(|| {
            drain_stderr(input.as_bytes(), "vlm");
        });
        assert_eq!(
            &lines[..3],
            &[
                expected_line("vlm", &received[0]),
                expected_line("vlm", "summary: done"),
                "vlm_worker: omitted 69 repeated log lines".to_owned(),
            ]
        );
        assert_stderr_tail(&lines[3..], "vlm", &received[7..]);
    }

    #[test]
    fn worker_stderr_replays_tail_on_read_error() {
        struct FailingReader;
        impl Read for FailingReader {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("test read error"))
            }
        }
        let reader = (&b"address 0xA\naddress 0xB\n"[..]).chain(FailingReader);
        let (_, lines) = crate::logger::capture_for_test(|| {
            drain_stderr(reader, "vlm");
        });
        assert_eq!(
            &lines[..2],
            &[
                expected_line("vlm", "address 0xA"),
                "vlm_worker: omitted 1 repeated log lines".to_owned(),
            ]
        );
        assert_stderr_tail(&lines[2..], "vlm", &["address 0xA", "address 0xB"]);
    }

    #[test]
    fn worker_stderr_resets_shapes_for_each_reader() {
        let (_, lines) = crate::logger::capture_for_test(|| {
            for _ in 0..2 {
                drain_stderr(&b"load 1\nload 2\n"[..], "vlm");
            }
        });
        // Each reader emits its first line, omission count, and two-line tail.
        assert_eq!(lines.len(), 10);
        for batch in lines.chunks_exact(5) {
            assert_eq!(
                &batch[..2],
                &[
                    expected_line("vlm", "load 1"),
                    "vlm_worker: omitted 1 repeated log lines".to_owned(),
                ]
            );
            assert_stderr_tail(&batch[2..], "vlm", &["load 1", "load 2"]);
        }
    }

    #[test]
    fn worker_stderr_preserves_the_existing_chunk_limit() {
        let first = "x".repeat(8192);
        let input = format!("{first}tail\n");
        let (_, lines) = crate::logger::capture_for_test(|| {
            drain_stderr(input.as_bytes(), "vlm");
        });
        assert_eq!(
            lines,
            [expected_line("vlm", &first), expected_line("vlm", "tail")]
        );
    }

    #[test]
    fn chat_stderr_capture_observes_reader_thread_output() {
        let lines = std::thread::spawn(|| {
            crate::logger::capture_for_test(|| {
                drain_stderr(std::io::Cursor::new(b"STDERR_OBSERVER_MARKER\n"), "chat");
            })
            .1
        })
        .join()
        .unwrap();
        assert_eq!(lines, [expected_line("chat", "STDERR_OBSERVER_MARKER")]);
    }
}
