//! 利用者の print/debug 専用。分類 worker と起動時の初期化だけが触る。

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

const MAX_BYTES: usize = 1024 * 1024;
const LIMIT_MESSAGE: &str =
    "1 MB になったので、以後は書きません。mImageViewer を起動し直すと新しくなります。\n";

static OUTPUT: LazyLock<StackOutput> =
    LazyLock::new(|| StackOutput::new(crate::data_dir::stack_script_output_path()));

pub(crate) fn spawn_output_initialization() {
    let _ = std::thread::Builder::new()
        .name("stack-script-output".into())
        .spawn(|| OUTPUT.initialize());
}

pub(super) fn write(first: bool, prefix: &str, text: &str) {
    OUTPUT.write(first, prefix, text);
}

enum State {
    Uninitialized,
    Ready,
    Stopped,
}

struct StackOutput {
    path: PathBuf,
    state: Mutex<State>,
}

impl StackOutput {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            state: Mutex::new(State::Uninitialized),
        }
    }

    fn initialize(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.initialize_locked(&mut state);
    }

    fn initialize_locked(&self, state: &mut State) {
        if !matches!(state, State::Uninitialized) {
            return;
        }
        let result = self
            .check_directories()
            .and_then(|()| match fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            });
        if result.is_ok() {
            *state = State::Ready;
        } else {
            Self::stop_on_error(state);
        }
    }

    fn write(&self, first: bool, prefix: &str, text: &str) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.initialize_locked(&mut state);
        if !matches!(*state, State::Ready) {
            return;
        }
        match self.append(first, prefix, text) {
            Ok(true) => {}
            Ok(false) => *state = State::Stopped,
            Err(_) => Self::stop_on_error(&mut state),
        }
    }

    fn stop_on_error(state: &mut State) {
        *state = State::Stopped;
        crate::log!("stack script output file initialization or write failed");
    }

    fn check_directories(&self) -> io::Result<()> {
        // data_dir 自体は利用者が指定できる。配下の logs / script-output はリンクを拒否する。
        let directory = self.path.parent().unwrap();
        for path in [directory.parent().unwrap(), directory] {
            match fs::symlink_metadata(path) {
                Ok(metadata) => {
                    #[cfg(windows)]
                    let linked = {
                        use std::os::windows::fs::MetadataExt;
                        metadata.file_attributes() & 0x400 != 0
                    };
                    #[cfg(not(windows))]
                    let linked = metadata.file_type().is_symlink();
                    if linked || !metadata.is_dir() {
                        return Err(io::Error::other("invalid script output directory"));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    // true: 次の行も書ける。false: 上限通知を書き終えたので次の起動まで停止。
    fn append(&self, first: bool, prefix: &str, text: &str) -> io::Result<bool> {
        self.check_directories()?;
        fs::create_dir_all(self.path.parent().unwrap())?;
        self.check_directories()?;
        let mut options = OpenOptions::new();
        options.read(true).append(true).create(true);
        crate::logger::no_follow_log_open(&mut options);
        crate::logger::allow_live_log_reading(&mut options);
        let mut file = options.open(&self.path)?;
        if !crate::logger::ordinary_single_link(&file)? {
            return Err(io::Error::other("invalid script output file"));
        }
        let mut remaining = (MAX_BYTES as u64).saturating_sub(file.metadata()?.len()) as usize;
        if first {
            let separator = format!("--- {} ---", crate::diagnostics::local_timestamp());
            if !write_line(&mut file, &mut remaining, "", &separator)? {
                return Ok(false);
            }
        }
        write_line(&mut file, &mut remaining, prefix, text)
    }
}

fn write_line(
    file: &mut impl Write,
    remaining: &mut usize,
    prefix: &str,
    text: &str,
) -> io::Result<bool> {
    // 常に終了通知と改行の場所を確保する。巨大な文は連結せず、借用した範囲だけを書く。
    let available = remaining
        .checked_sub(LIMIT_MESSAGE.len())
        .ok_or_else(|| io::Error::other("script output size exceeded"))?;
    let line_bytes = prefix.len().saturating_add(text.len()).saturating_add(1);
    if line_bytes <= available {
        file.write_all(prefix.as_bytes())?;
        file.write_all(text.as_bytes())?;
        file.write_all(b"\n")?;
        *remaining -= line_bytes;
        return Ok(true);
    }
    if available > 0 {
        let capacity = available - 1;
        let prefix_end = prefix.floor_char_boundary(capacity);
        let text_end = text.floor_char_boundary(capacity.saturating_sub(prefix.len()));
        file.write_all(prefix[..prefix_end].as_bytes())?;
        file.write_all(text[..text_end].as_bytes())?;
        file.write_all(b"\n")?;
    }
    file.write_all(LIMIT_MESSAGE.as_bytes())?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filename_stack_script::CompiledStackScript;
    use std::path::Path;
    use std::sync::{Arc, atomic::AtomicBool};

    fn output_at(data: &Path) -> Arc<StackOutput> {
        Arc::new(StackOutput::new(
            data.join("logs/script-output/stack-script.txt"),
        ))
    }

    fn compile(source: &str, output: &Arc<StackOutput>) -> CompiledStackScript {
        let output = Arc::clone(output);
        CompiledStackScript::compile_with_output(
            source,
            Arc::new(AtomicBool::new(false)),
            move |first, prefix, text| output.write(first, prefix, text),
        )
        .unwrap()
    }

    #[test]
    fn classifying_writes_one_separator_per_compile_and_preserves_output() {
        let temp = tempfile::tempdir().unwrap();
        let output = output_at(temp.path());
        let source = r#"fn group(files) { print("名前.jpg\r\n次"); debug("確認"); [] }"#;
        for _ in 0..2 {
            let script = compile(source, &output);
            for _ in 0..2 {
                assert!(script.group_keys(&[]).unwrap().keys.is_empty());
            }
        }
        let contents = fs::read_to_string(&output.path).unwrap();
        assert!(!contents.contains('\r'));
        assert!(contents.ends_with('\n'));
        let lines: Vec<_> = contents.lines().collect();
        assert_eq!(lines.len(), 14);
        let debug = regex::Regex::new(r#"^debug \(行 1, 列 [1-9][0-9]*\): "確認"$"#).unwrap();
        for run in lines.chunks_exact(7) {
            assert!(run[0].starts_with("--- ") && run[0].ends_with(" ---"));
            for group in run[1..].chunks_exact(3) {
                assert_eq!(group[..2], ["print: 名前.jpg", "print: 次"]);
                assert!(debug.is_match(group[2]), "{}", group[2]);
            }
        }
    }

    #[test]
    fn startup_and_first_output_initialize_once_in_either_order() {
        for startup_first in [true, false] {
            let temp = tempfile::tempdir().unwrap();
            let output = output_at(temp.path());
            fs::create_dir_all(output.path.parent().unwrap()).unwrap();
            fs::write(&output.path, "old private output").unwrap();
            let sibling = output.path.with_file_name("keep.txt");
            fs::write(&sibling, "keep").unwrap();
            if startup_first {
                output.initialize();
                assert!(!output.path.exists());
            }
            output.write(true, "print: ", "first");
            output.initialize();
            output.write(false, "debug: ", "second");
            let contents = fs::read_to_string(&output.path).unwrap();
            assert!(contents.starts_with("--- "));
            assert!(contents.ends_with("print: first\ndebug: second\n"));
            assert!(!contents.contains("old private output"));
            assert_eq!(fs::read_to_string(sibling).unwrap(), "keep");
        }
    }

    #[test]
    fn size_limit_reserves_notice_and_stops_at_utf8_boundary() {
        let temp = tempfile::tempdir().unwrap();
        let output = output_at(temp.path());
        let text = "あ".repeat(MAX_BYTES);
        output.write(true, "print: ", "first");
        output.write(false, "print: ", &text);
        let contents = fs::read_to_string(&output.path).unwrap();
        assert!(contents.len() <= MAX_BYTES);
        assert!(MAX_BYTES - contents.len() < 3);
        assert!(contents.ends_with(LIMIT_MESSAGE));
        let lines: Vec<_> = contents.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[1], "print: first");
        let truncated = lines[2].strip_prefix("print: ").unwrap();
        assert!(!truncated.is_empty());
        assert!(truncated.chars().all(|ch| ch == 'あ'));
        output.write(true, "print: ", "discarded");
        output.initialize();
        assert_eq!(fs::read_to_string(&output.path).unwrap(), contents);
    }

    #[test]
    fn output_failure_does_not_fail_classification_or_retry() {
        for initialized in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let output = output_at(temp.path());
            if initialized {
                output.initialize();
            }
            let blocked = output.path.parent().unwrap();
            fs::create_dir_all(blocked.parent().unwrap()).unwrap();
            fs::write(blocked, "occupied").unwrap();
            let script = compile(
                r#"fn group(files) { print("private"); debug(123); [] }"#,
                &output,
            );
            assert!(script.group_keys(&[]).is_ok());
            assert_eq!(fs::read_to_string(blocked).unwrap(), "occupied");
            fs::remove_file(blocked).unwrap();
            assert!(script.group_keys(&[]).is_ok());
            assert!(!blocked.exists());
        }
    }

    #[test]
    fn linked_file_is_not_appended_to() {
        let temp = tempfile::tempdir().unwrap();
        let output = output_at(temp.path());
        fs::create_dir_all(output.path.parent().unwrap()).unwrap();
        let outside = temp.path().join("outside.txt");
        fs::write(&outside, "unchanged").unwrap();
        output.initialize();
        fs::hard_link(&outside, &output.path).unwrap();
        output.write(true, "print: ", "private");
        assert_eq!(fs::read_to_string(outside).unwrap(), "unchanged");
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn linked_directories_are_not_followed_for_initialization_or_write() {
        for link_logs in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let output = output_at(temp.path());
            let directory = output.path.parent().unwrap();
            let link = if link_logs {
                directory.parent().unwrap()
            } else {
                directory
            };
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            let outside = temp.path().join("outside");
            let outside_output = if link_logs {
                outside.join("script-output/stack-script.txt")
            } else {
                outside.join("stack-script.txt")
            };
            fs::create_dir_all(outside_output.parent().unwrap()).unwrap();
            fs::write(&outside_output, "unchanged").unwrap();
            #[cfg(windows)]
            match std::os::windows::fs::symlink_dir(&outside, link) {
                Ok(()) => {}
                Err(error)
                    if error.kind() == io::ErrorKind::PermissionDenied
                        || error.raw_os_error() == Some(1314) =>
                {
                    continue;
                }
                Err(error) => panic!("symlink fixture: {error}"),
            }
            #[cfg(unix)]
            std::os::unix::fs::symlink(&outside, link).unwrap();
            output.initialize();
            output.write(true, "print: ", "private");
            assert_eq!(fs::read_to_string(outside_output).unwrap(), "unchanged");
        }
    }
}
