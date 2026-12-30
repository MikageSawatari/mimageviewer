//! VLM / ASR 共通のプロセス、実行ファイルと length-framed IPC。
use crate::job_process::{self, JobChild, KillHandle, StdinMode};
use serde_json::Value;
use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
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

fn drain_stderr(reader: impl Read, role: &str) {
    let mut reader = BufReader::new(reader);
    let numbers = regex::Regex::new(
        r"[+-]?(?:0[xX][0-9a-fA-F]+|(?:[0-9]+(?:\.[0-9]+)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?)",
    )
    .unwrap();
    let mut shapes = HashSet::new();
    let mut omitted = 0u64;
    loop {
        let mut chunk = Vec::new();
        match reader.by_ref().take(8192).read_until(b'\n', &mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&chunk);
                let line = text.trim_end_matches(['\r', '\n']);
                if line.trim().is_empty() {
                    continue;
                }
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
                crate::logger::log(format!("{role}_worker: {line}"));
            }
        }
    }
    if omitted != 0 {
        crate::logger::log(format!(
            "{role}_worker: omitted {omitted} repeated log lines"
        ));
    }
}

#[cfg(test)]
mod stderr_tests {
    use super::*;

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
                lines,
                [
                    format!("{role}_worker:  \t tensor 12 offset 0xAa size 3.25\t "),
                    format!("{role}_worker: error: load failed at 5"),
                    format!("{role}_worker: summary: done"),
                    format!("{role}_worker: omitted 5 repeated log lines"),
                ]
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
            expected.push(format!("vlm_worker: {line}"));
        }
        input.push_str("late error 10\nlate error 20\nshape a\n");
        expected.extend([
            "vlm_worker: late error 10".to_owned(),
            "vlm_worker: late error 20".to_owned(),
            "vlm_worker: omitted 1 repeated log lines".to_owned(),
        ]);
        let (_, lines) = crate::logger::capture_for_test(|| {
            drain_stderr(input.as_bytes(), "vlm");
        });
        assert_eq!(lines, expected);
    }

    #[test]
    fn worker_stderr_resets_shapes_for_each_reader() {
        let (_, lines) = crate::logger::capture_for_test(|| {
            for _ in 0..2 {
                drain_stderr(&b"load 1\nload 2\n"[..], "vlm");
            }
        });
        assert_eq!(
            lines,
            [
                "vlm_worker: load 1",
                "vlm_worker: omitted 1 repeated log lines",
                "vlm_worker: load 1",
                "vlm_worker: omitted 1 repeated log lines",
            ]
        );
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
            [
                format!("vlm_worker: {first}"),
                "vlm_worker: tail".to_owned()
            ]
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
        assert!(
            lines
                .iter()
                .any(|s| s.contains("chat_worker: STDERR_OBSERVER_MARKER"))
        );
    }
}
