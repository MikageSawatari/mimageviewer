//! Text-only help transport. All methods except `kill_handle`, `is_usable` and
//! `shutdown` belong on the help session thread, never the UI thread.
//! No UI, database, image decoder, retries or automatic worker restarts live here.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::job_process::JobChild;
pub use crate::job_process::KillHandle;

pub const PROTOCOL_VERSION: u32 = 1;
pub const PROMPT_VERSION: i64 = 1;

pub use super::worker_transport::WorkerError;
pub use super::worker_transport::worker_executable;
use super::worker_transport::{Frame, encode_frame, read_frame, spawn_pipes};

#[derive(Clone)]
struct Timeouts {
    hello: Duration,
    load: Duration,
    first_complete: Duration,
    complete: Duration,
}
impl Default for Timeouts {
    fn default() -> Self {
        Self {
            hello: Duration::from_secs(30),
            load: Duration::from_secs(120),
            first_complete: Duration::from_secs(120),
            complete: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct LoadRequest {
    pub model_path: PathBuf,
    pub device_luid: String,
    pub cpu_threads: u32,
}

#[derive(Debug, Deserialize)]
pub struct LoadResult {
    pub model_load_s: f64,
    pub device: Device,
}

use super::worker_gpu::Device;
enum State {
    New,
    Unloaded,
    Loaded { first_complete: bool },
    Dead,
}

/// One process per help window; all waits run on its session thread.
pub struct ChatWorkerClient {
    #[cfg(test)]
    test_fake_worker: bool,
    _child: JobChild,
    kill: KillHandle,
    writer: Option<mpsc::SyncSender<Vec<u8>>>,
    replies: mpsc::Receiver<Result<Frame, WorkerError>>,
    state: State,
    seq: u64,
    timeouts: Timeouts,
    pub source_identity: String,
}

impl ChatWorkerClient {
    /// Start the process and I/O threads without waiting for hello. Publish the
    /// kill handle to the App before calling any request method on the job thread.
    pub fn start_at(executable: &Path) -> Result<Self, WorkerError> {
        Self::start_with(
            executable,
            &[OsString::from("--chat-serve")],
            Timeouts::default(),
        )
    }

    fn start_with(
        executable: &Path,
        args: &[OsString],
        timeouts: Timeouts,
    ) -> Result<Self, WorkerError> {
        let (child, kill, mut stdin, mut stdout) = spawn_pipes(executable, args, "chat")?;
        let (writer_tx, writer_rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let (reply_tx, replies) = mpsc::channel();
        let errors = reply_tx.clone();
        let writer_kill = kill.clone();
        std::thread::Builder::new()
            .name("chat-stdin".into())
            .spawn(move || {
                while let Ok(frame) = writer_rx.recv() {
                    if let Err(error) = stdin.write_all(&frame).and_then(|_| stdin.flush()) {
                        let _ = writer_kill.kill();
                        let _ = errors.send(Err(error.into()));
                        break;
                    }
                }
            })?;
        let reader_kill = kill.clone();
        std::thread::Builder::new()
            .name("chat-stdout".into())
            .spawn(move || {
                loop {
                    let frame = read_frame(&mut stdout);
                    let failed = frame.is_err();
                    if failed {
                        let _ = reader_kill.kill();
                    }
                    if reply_tx.send(frame).is_err() || failed {
                        break;
                    }
                }
            })?;
        Ok(Self {
            #[cfg(test)]
            test_fake_worker: super::vlm_worker::tests::is_fake_worker(executable),
            _child: child,
            kill,
            writer: Some(writer_tx),
            replies,
            state: State::New,
            seq: 0,
            timeouts,
            source_identity: String::new(),
        })
    }

    /// Negotiate protocol version and retain source identity. No model is loaded.
    pub fn hello(&mut self) -> Result<(), WorkerError> {
        if !matches!(self.state, State::New) {
            return Err(WorkerError::Unavailable);
        }
        let hello = self.exchange(json!({"type":"hello"}), &[], "hello", self.timeouts.hello)?;
        if hello["role"] != "chat"
            || hello["protocol_version"].as_u64() != Some(PROTOCOL_VERSION as u64)
            || hello["prompt_version"].as_i64() != Some(PROMPT_VERSION)
            || hello["source_identity"].as_str().is_none_or(str::is_empty)
        {
            return self.fail(WorkerError::Protocol("incompatible hello".into()));
        }
        self.source_identity = hello["source_identity"].as_str().unwrap().to_owned();
        self.state = State::Unloaded;
        Ok(())
    }

    pub fn kill_handle(&self) -> KillHandle {
        self.kill.clone()
    }

    pub fn is_usable(&self) -> bool {
        !matches!(self.state, State::Dead) && !self.kill.is_killed()
    }

    fn fail<T>(&mut self, error: WorkerError) -> Result<T, WorkerError> {
        crate::log!("chat_worker failure kind={}", error.log_kind());
        self.state = State::Dead;
        let _ = self.kill.kill();
        self.writer.take();
        Err(error)
    }

    fn exchange(
        &mut self,
        header: Value,
        bytes: &[u8],
        expected: &str,
        timeout: Duration,
    ) -> Result<Value, WorkerError> {
        if !self.is_usable() {
            return self.fail(WorkerError::Unavailable);
        }
        let frame = match encode_frame(&header, bytes) {
            Ok(frame) => frame,
            Err(e) => return self.fail(e),
        };
        if self.writer.as_ref().unwrap().try_send(frame).is_err() {
            return self.fail(WorkerError::Unavailable);
        }
        let frame = match self.replies.recv_timeout(timeout) {
            Ok(Ok(frame)) => frame,
            Ok(Err(e)) => return self.fail(e),
            Err(mpsc::RecvTimeoutError::Timeout) => return self.fail(WorkerError::Timeout),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return self.fail(WorkerError::Unavailable);
            }
        };
        if frame.header["type"].as_str() != Some(expected) || !frame.bytes.is_empty() {
            return self.fail(WorkerError::Protocol(
                "unexpected response type or binary payload".into(),
            ));
        }
        Ok(frame.header)
    }

    pub fn load(&mut self, request: &LoadRequest) -> Result<LoadResult, WorkerError> {
        if !matches!(self.state, State::Unloaded) {
            return Err(WorkerError::Unavailable);
        }
        #[cfg(test)]
        if !self.test_fake_worker {
            crate::test_gpu_group::assert_gpu_test_group();
        }
        let mut header = match serde_json::to_value(request) {
            Ok(header) => header,
            Err(_) => return self.fail(WorkerError::Protocol("invalid chat response".into())),
        };
        header["type"] = json!("load");
        let response = self.exchange(header, &[], "load", self.timeouts.load)?;
        if response["status"] == "fatal" {
            return self.fail(WorkerError::Fatal("chat load failed".into()));
        }
        if response["status"] != "ok" {
            return self.fail(WorkerError::Protocol("invalid load status".into()));
        }
        let result: LoadResult = match serde_json::from_value(response) {
            Ok(r) => r,
            Err(_) => return self.fail(WorkerError::Protocol("invalid chat response".into())),
        };
        if !result.model_load_s.is_finite()
            || result.model_load_s < 0.0
            || result.device.luid != result.device.dxgi.luid
            || (!request.device_luid.is_empty()
                && !request
                    .device_luid
                    .eq_ignore_ascii_case(&result.device.luid))
        {
            return self.fail(WorkerError::Protocol(
                "invalid loaded device or duration".into(),
            ));
        }
        self.state = State::Loaded {
            first_complete: true,
        };
        Ok(result)
    }

    pub fn complete(
        &mut self,
        kind: &str,
        system: &str,
        user: &str,
    ) -> Result<Option<String>, WorkerError> {
        let first = match self.state {
            State::Loaded { first_complete } => first_complete,
            _ => return Err(WorkerError::Unavailable),
        };
        self.seq += 1;
        let seq = self.seq;
        let timeout = if first {
            self.timeouts.first_complete
        } else {
            self.timeouts.complete
        };
        let response = self.exchange(
            json!({"type":"complete", "seq":seq, "kind":kind,
            "system":system, "user":user}),
            &[],
            "complete",
            timeout,
        )?;
        if response["seq"].as_u64() != Some(seq) || response["kind"].as_str() != Some(kind) {
            return self.fail(WorkerError::Protocol("chat correlation mismatch".into()));
        }
        if matches!(response["status"].as_str(), Some("ok" | "truncated")) {
            self.state = State::Loaded {
                first_complete: false,
            };
        }
        match response["status"].as_str() {
            Some("truncated" | "input_too_long") => Ok(None),
            Some("ok") => {
                let limit = if kind == "terms" { 96 } else { 400 };
                if response["prompt_tokens"]
                    .as_u64()
                    .is_none_or(|n| n > 8192 - limit)
                    || response["generated_tokens"]
                        .as_u64()
                        .is_none_or(|n| n > limit)
                    || response["wall_s"]
                        .as_f64()
                        .is_none_or(|n| !n.is_finite() || n < 0.0)
                {
                    return self.fail(WorkerError::Protocol("invalid chat counters".into()));
                }
                match response["text"].as_str() {
                    Some(text) => Ok(Some(text.to_owned())),
                    None => self.fail(WorkerError::Protocol("missing chat text".into())),
                }
            }
            Some("fatal") => self.fail(WorkerError::Fatal("chat inference failed".into())),
            _ => self.fail(WorkerError::Protocol("invalid chat status".into())),
        }
    }
    pub fn shutdown(&mut self) {
        let _ = self.kill.kill();
        self.writer.take();
        self.state = State::Dead;
    }
}
impl Drop for ChatWorkerClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn client(mode: &str, timeouts: Timeouts) -> ChatWorkerClient {
        let args: Vec<OsString> = ["--chat-serve", "--fake-mode", mode]
            .into_iter()
            .map(OsString::from)
            .collect();
        ChatWorkerClient::start_with(
            super::super::vlm_worker::fake_worker_for_test(),
            &args,
            timeouts,
        )
        .unwrap()
    }
    pub(super) fn loaded(mode: &str) -> ChatWorkerClient {
        let mut c = client(mode, Timeouts::default());
        c.hello().unwrap();
        c.load(&LoadRequest {
            model_path: "synthetic.gguf".into(),
            device_luid: "00000000:00000001".into(),
            cpu_threads: 4,
        })
        .unwrap();
        c
    }
    #[test]
    fn chat_fake_correlation_and_failure_classes() {
        for mode in [
            "ok",
            "truncated",
            "input_too_long",
            "fatal",
            "wrong-seq",
            "wrong-kind",
            "wrong-type",
            "disconnect-complete",
            "exit-complete",
        ] {
            let mut c = loaded(mode);
            let result = c.complete("terms", "SYSTEM_PRIVATE_MARKER", "QUESTION_PRIVATE_MARKER");
            match mode {
                "ok" => assert!(result.unwrap().is_some()),
                "truncated" | "input_too_long" => {
                    assert!(result.unwrap().is_none());
                    assert!(c.is_usable());
                    assert!(c.complete("answer", "S", "U").unwrap().is_none());
                }
                _ => {
                    assert!(result.is_err());
                    assert!(!c.is_usable());
                }
            }
        }
    }
    #[test]
    fn chat_fake_hello_rejects_wrong_role_version_prompt() {
        for mode in [
            "hello-role",
            "hello-version",
            "hello-prompt",
            "hello-missing-prompt",
        ] {
            let mut c = client(mode, Timeouts::default());
            assert!(c.hello().is_err());
            assert!(!c.is_usable());
        }
    }
    #[test]
    fn chat_fake_timeout_retires_without_retry() {
        let mut c = loaded("stall-complete");
        c.timeouts.first_complete = Duration::from_millis(100);
        assert_eq!(c.complete("terms", "S", "U"), Err(WorkerError::Timeout));
        assert!(!c.is_usable());
        assert!(c.complete("terms", "S", "U").is_err());
    }
    #[test]
    fn chat_fake_failure_diagnostics_exclude_prompt() {
        let (_, lines) = crate::logger::capture_for_test(|| {
            let mut c = loaded("fatal");
            let e = c
                .complete(
                    "answer",
                    "EXCERPT_PRIVATE_MARKER",
                    "QUESTION_PRIVATE_MARKER",
                )
                .unwrap_err();
            assert!(!e.to_string().contains("PRIVATE_MARKER"));
            crate::log!("chat fake failure: {}", e.to_string());
        });
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "chat_worker failure kind=Fatal");
        assert!(lines[1].starts_with("chat fake failure: <s "));
        assert!(lines.iter().all(|line| !line.contains("PRIVATE_MARKER")));
    }
}

#[cfg(test)]
mod timeout_phase_tests {
    use super::*;
    #[test]
    fn chat_fake_hello_load_and_later_complete_timeouts_retire() {
        for mode in ["stall-hello", "stall-load", "stall-second-complete"] {
            let args: Vec<OsString> = ["--chat-serve", "--fake-mode", mode]
                .into_iter()
                .map(OsString::from)
                .collect();
            let timeouts = Timeouts {
                hello: Duration::from_secs(5),
                load: Duration::from_millis(100),
                first_complete: Duration::from_secs(5),
                complete: Duration::from_millis(100),
            };
            let mut c = ChatWorkerClient::start_with(
                super::super::vlm_worker::fake_worker_for_test(),
                &args,
                timeouts,
            )
            .unwrap();
            if mode == "stall-hello" {
                c.timeouts.hello = Duration::from_millis(100);
            }
            let result = if mode == "stall-hello" {
                c.hello()
            } else {
                c.hello().unwrap();
                let loaded = c.load(&LoadRequest {
                    model_path: "fake".into(),
                    device_luid: "00000000:00000001".into(),
                    cpu_threads: 4,
                });
                if mode == "stall-load" {
                    loaded.map(|_| ())
                } else {
                    loaded.unwrap();
                    c.complete("terms", "S", "U").unwrap();
                    c.complete("answer", "S", "U").map(|_| ())
                }
            };
            assert_eq!(result, Err(WorkerError::Timeout));
            assert!(!c.is_usable());
        }
    }
}

#[cfg(test)]
pub(crate) fn fake_loaded_for_test(mode: &str) -> ChatWorkerClient {
    tests::loaded(mode)
}

#[cfg(test)]
mod first_inference_tests {
    use super::*;
    #[test]
    fn chat_input_too_long_keeps_first_inference_budget() {
        let mut c = tests::loaded("input_too_long");
        for _ in 0..2 {
            assert!(c.complete("terms", "S", "U").unwrap().is_none());
            assert!(matches!(
                c.state,
                State::Loaded {
                    first_complete: true
                }
            ));
        }
        for mode in ["ok", "truncated"] {
            let mut c = tests::loaded(mode);
            c.complete("terms", "S", "U").unwrap();
            assert!(matches!(
                c.state,
                State::Loaded {
                    first_complete: false
                }
            ));
        }
    }
}
