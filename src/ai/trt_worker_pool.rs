//! TensorRT 推論ワーカーの親プロセス側プール。
//!
//! Step 1 (現状): スポーン + ハンドシェイク + LoadModel + Shutdown のみ。
//! Step 2 で Infer を追加。
//!
//! ## 構造
//!
//! - `TrtWorkerPool`: 1 個のワーカー子プロセスを管理 (現状は 1 ワーカー固定。
//!   将来複数並列化したくなったら拡張可能)。
//! - `WorkerHandle`: 子プロセスの stdin/stdout + Child handle を保持。
//! - すべての通信は親側の Mutex でシリアライズ (1 度に 1 コマンドのみ in-flight)。
//!
//! ## ライフサイクル
//!
//! ```text
//! TrtWorkerPool::start()
//!   └─ spawn child mimageviewer.exe --tensorrt-infer-worker
//!       └─ 子: AiRuntime::new_with_backend(TensorRt) → 起動成功 Resp
//!   └─ 親: 起動 Resp を待つ → start() 完了
//!
//! pool.send_cmd(LoadModel { kind })
//!   └─ stdin に書く → stdout から Resp を読む
//!
//! pool.shutdown() (Drop でも自動)
//!   └─ stdin に Shutdown 送信 → 子 exit → child.wait()
//! ```

use super::trt_model_source::{LoadedTrtSources, TrtModelSource};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

/// SHM 名の seq 部分。プロセス内で start_with_exe が呼ばれるたびに 1 加算する。
///
/// 同一 PID で `miv_trt_in_<pid>_<seq>` が衝突するのを避けるため。原則として
/// pool は 1 個しか attach されない (= 同時に 2 つ start することはない) が、
/// 以下のケースで前回の SHM ハンドルが残っているとカーネルオブジェクトが残存し
/// `CreateFileMappingW` が `ERROR_ALREADY_EXISTS` を返してしまうため:
///
/// - pool detach → drop が遅延して、次の start_with_exe との間で重なる
/// - 子プロセス側が SHM を open した状態で main 側が drop しても、子側のハンドル
///   保持中はカーネルオブジェクトが残る (= 子プロセスの shutdown 完了待ちが必要)
/// - 何らかのバグで Drop パスをスキップした場合 (panic 経由など)
///
/// seq を毎回更新すれば、上記のような残骸 SHM があっても新規 start は成功する。
/// SHM 名は `WorkerCmd::Infer` で子プロセスに毎回送るので、子側の互換性問題はない。
static SHM_SEQ: AtomicU32 = AtomicU32::new(0);
static TRT_INFER_BREAKDOWN_LOG_COUNTER: AtomicU64 = AtomicU64::new(0);
static LOG_ALL_TRT_INFER_BREAKDOWN: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("MIV_TRT_INFER_BREAKDOWN_LOG").is_some());

use super::trt_worker_proto::{
    RESPONSE_PREFIX, TRT_INFER_WORKER_ARG, WorkerCmd, WorkerFailureKind, WorkerInferBreakdown,
    WorkerRequest, WorkerResp,
};

/// Parent wall-clock intervals; worker intervals are nested inside `ipc_roundtrip_ms`.
/// Returned on failure as well so a fallback tile retains its failed IPC cost.
#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct TrtInferenceTimings {
    /// Parent route preparation, including an uncached LoadModel command and its IPC.
    pub model_load_ms: f64,
    pub shm_write_ms: f64,
    pub ipc_roundtrip_ms: f64,
    pub shm_read_ms: f64,
    pub worker: Option<WorkerInferBreakdown>,
}

pub type TrtInferenceResult<E> = Result<(Vec<i64>, TrtInferenceTimings), (E, TrtInferenceTimings)>;

/// An explicit override must be propagated; omitting it preserves default/portable startup.
fn worker_args(explicit_data_dir: Option<&std::path::Path>) -> Vec<std::ffi::OsString> {
    let mut args = vec![TRT_INFER_WORKER_ARG.into()];
    if let Some(path) = explicit_data_dir {
        args.push("--data-dir".into());
        args.push(path.as_os_str().to_owned());
    }
    args
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerStartFailureKind {
    ProcessSpawn,
    Transport,
    Timeout,
    Protocol,
    ParentSetup,
    RuntimeInit,
    CommandRejected,
}

impl WorkerStartFailureKind {
    pub fn is_automatic_retry_allowed(self) -> bool {
        matches!(self, Self::ProcessSpawn | Self::Transport | Self::Timeout)
    }
}

#[derive(Debug, Clone)]
pub struct WorkerStartError {
    pub kind: WorkerStartFailureKind,
    pub detail: String,
}

impl WorkerStartError {
    pub fn new(kind: WorkerStartFailureKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for WorkerStartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for WorkerStartError {}

#[derive(Debug)]
enum WorkerExchangeError {
    Transport(String),
    Timeout(String),
    Protocol(String),
}

impl std::fmt::Display for WorkerExchangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(detail) | Self::Timeout(detail) | Self::Protocol(detail) => {
                f.write_str(detail)
            }
        }
    }
}

/// Only framed responses enter the queue; non-UTF8 library output is noise.
fn read_worker_stdout(
    mut reader: impl BufRead,
    tx: std::sync::mpsc::Sender<Result<Vec<u8>, String>>,
) {
    let mut line = Vec::new();
    let mut noise_lines = 0u64;
    let mut noise_bytes = 0u64;
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => {
                let _ = tx.send(Ok(Vec::new()));
                break;
            }
            Ok(_) => {
                if let Some(body) = line.strip_prefix(RESPONSE_PREFIX.as_bytes()) {
                    let body = if body.is_empty() {
                        b" ".to_vec()
                    } else {
                        body.to_vec()
                    };
                    if tx.send(Ok(body)).is_err() {
                        break;
                    }
                } else {
                    let body = line.strip_suffix(b"\n").unwrap_or(&line);
                    let body = if line.ends_with(b"\n") {
                        body.strip_suffix(b"\r").unwrap_or(body)
                    } else {
                        body
                    };
                    let length = body.len();
                    noise_lines = noise_lines.saturating_add(1);
                    noise_bytes = noise_bytes.saturating_add(length as u64);
                    if noise_lines <= 64 {
                        crate::log!("[TRT-worker stdout] bytes={length}");
                    }
                }
            }
            Err(e) => {
                let _ = tx.send(Err(format!("stdout read: {e}")));
                break;
            }
        }
    }
    if noise_lines != 0 {
        crate::log!("[TRT-worker stdout] lines={noise_lines} bytes={noise_bytes}");
    }
}

fn validate_worker_output(
    kind: super::ModelKind,
    input: &[usize],
    dims: &[i64],
) -> Result<usize, String> {
    if input.len() != 4 || input[0] != 1 || input[1] != 3 || input[2] == 0 || input[2] != input[3] {
        return Err("invalid input tile shape".into());
    }
    let mut contract =
        super::upscale::TileTensorContract::for_builtin(kind, super::AiBackend::TensorRt)
            .map_err(|e| e.to_string())?;
    contract.tile_size = u32::try_from(input[2]).map_err(|_| "input tile size out of range")?;
    if dims.is_empty() {
        return Err("empty output shape".into());
    }
    let count = dims
        .iter()
        .try_fold(1usize, |count, &dim| {
            usize::try_from(dim)
                .ok()
                .filter(|&dim| dim > 0)
                .and_then(|dim| count.checked_mul(dim))
        })
        .ok_or_else(|| "invalid/overflowed output shape".to_owned())?;
    let bytes = count
        .checked_mul(std::mem::size_of::<f32>())
        .ok_or("output byte size overflow")?;
    if bytes > PERSIST_OUT_SHM_SIZE {
        return Err("output exceeds shared memory capacity".into());
    }
    super::upscale::validate_tile_output_shape(contract, dims, count).map_err(|e| e.to_string())?;
    Ok(count)
}

/// 1 個のワーカー子プロセスのハンドル。
struct WorkerHandle {
    child: Option<Child>,
    stdin: Box<dyn Write + Send>,
    next_seq: u64,
    response_timeout: std::time::Duration,
    /// stdout 読み取りを行うスレッドからの response 行受信チャネル。
    /// EOF 時は `Ok(None)`、I/O エラーは `Err(string)` を 1 回だけ送って閉じる。
    stdout_rx: std::sync::mpsc::Receiver<Result<Vec<u8>, String>>,
    /// stderr ドレインスレッドの join handle。Drop 時に join される。
    /// stderr を読み捨てない場合、子側がパイプ満杯で block する病理的ケースが
    /// あるので必ず thread に逃がす (Codex P1 指摘)。
    stderr_join: Option<std::thread::JoinHandle<()>>,
    /// stdout 読み取りスレッドの join handle。
    stdout_join: Option<std::thread::JoinHandle<()>>,
    data_dir: Option<std::path::PathBuf>,
}

/// `read_resp_line` / `send_cmd` の最大待機時間。
/// CUDA / TensorRT の初回 engine deserialize は数百 ms かかるが、5 秒で済むのが
/// 普通。10 秒を超えるなら子が hang していると判断して kill する。
const WORKER_RESP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// 起動ハンドシェイクの最大待機時間。`AiRuntime::new_with_backend` 内で
/// `ort::init_from` + provider DLL preload + TRT pack scan が走るため、
/// 通常枠より長めに待つ。NVIDIA provider 初期化が 20 秒台後半まで
/// 伸びる環境があるので、30 秒より少し余裕を持たせる。
const WORKER_HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

impl WorkerHandle {
    /// 親プロセス側でワーカー子プロセスを起動し、ハンドシェイクを待つ。
    fn spawn(exe: &std::path::Path) -> Result<Self, WorkerStartError> {
        #[cfg(test)]
        crate::test_gpu_group::assert_gpu_test_group();
        let mut child = Command::new(exe)
            .args(worker_args(crate::data_dir::explicit_override()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                WorkerStartError::new(
                    WorkerStartFailureKind::ProcessSpawn,
                    format!("spawn worker: {e}"),
                )
            })?;

        let stdin = match child.stdin.take() {
            Some(stdin) => stdin,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(WorkerStartError::new(
                    WorkerStartFailureKind::Transport,
                    "child stdin missing",
                ));
            }
        };
        let stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(WorkerStartError::new(
                    WorkerStartFailureKind::Transport,
                    "child stdout missing",
                ));
            }
        };
        let stderr = match child.stderr.take() {
            Some(stderr) => stderr,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(WorkerStartError::new(
                    WorkerStartFailureKind::Transport,
                    "child stderr missing",
                ));
            }
        };

        // stderr ドレインスレッド: 子の stderr を黙々と読み捨てる
        // (= 子のパイプ満杯で write block するのを防ぐ)。CUDA / TensorRT /
        // ORT は init / load 中に多量の警告 / 進捗を stderr に出すため必須。
        let stderr_join = match std::thread::Builder::new()
            .name("trt-worker-stderr-drain".to_string())
            .spawn(move || {
                crate::child_stderr::ChildStderr::drain(stderr, "trt-worker");
            }) {
            Ok(join) => join,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(WorkerStartError::new(
                    WorkerStartFailureKind::ProcessSpawn,
                    format!("spawn stderr drain thread: {error}"),
                ));
            }
        };

        // stdout 読み取りスレッド: 行ごとに channel に push。
        // 親が read_resp_line で recv_timeout して拾う。これにより
        // read_line の無限 block を timeout 内に切り上げられる。
        let (tx, stdout_rx) = std::sync::mpsc::channel();
        let stdout_join = match std::thread::Builder::new()
            .name("trt-worker-stdout-reader".to_string())
            .spawn(move || {
                read_worker_stdout(BufReader::new(stdout), tx);
            }) {
            Ok(join) => join,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stderr_join.join();
                return Err(WorkerStartError::new(
                    WorkerStartFailureKind::ProcessSpawn,
                    format!("spawn stdout reader thread: {error}"),
                ));
            }
        };

        let mut handle = WorkerHandle {
            child: Some(child),
            stdin: Box::new(stdin),
            next_seq: 1,
            response_timeout: WORKER_RESP_TIMEOUT,
            stdout_rx,
            stderr_join: Some(stderr_join),
            stdout_join: Some(stdout_join),
            data_dir: None,
        };

        // ハンドシェイク: 子の起動成功 / 失敗のレスポンスを 1 行読む。
        // pack 不在 + DirectML フォールバック等の場合は失敗で来る。
        let resp = match handle.recv_resp_with_timeout(WORKER_HANDSHAKE_TIMEOUT, 0) {
            Ok(resp) => resp,
            Err(error) => {
                handle.kill_and_wait();
                let (kind, detail) = match error {
                    WorkerExchangeError::Transport(detail) => {
                        (WorkerStartFailureKind::Transport, detail)
                    }
                    WorkerExchangeError::Timeout(detail) => {
                        (WorkerStartFailureKind::Timeout, detail)
                    }
                    WorkerExchangeError::Protocol(detail) => {
                        (WorkerStartFailureKind::Protocol, detail)
                    }
                };
                return Err(WorkerStartError::new(kind, detail));
            }
        };
        if !resp.ok {
            handle.kill_and_wait();
            let Some(failure_kind) = resp.failure_kind else {
                return Err(WorkerStartError::new(
                    WorkerStartFailureKind::Protocol,
                    "worker rejection is missing failure_kind",
                ));
            };
            let kind = match failure_kind {
                WorkerFailureKind::RuntimeInit => WorkerStartFailureKind::RuntimeInit,
                WorkerFailureKind::CommandRejected => WorkerStartFailureKind::CommandRejected,
                WorkerFailureKind::DeviceLost => WorkerStartFailureKind::Protocol,
            };
            return Err(WorkerStartError::new(
                kind,
                format!(
                    "ワーカー初期化失敗: {}",
                    resp.error.unwrap_or_else(|| "(理由不明)".to_string())
                ),
            ));
        }

        let parent_data_dir = crate::data_dir::get();
        if crate::data_dir::explicit_override().is_some()
            || resp.data_dir.as_deref() != Some(parent_data_dir.as_path())
        {
            crate::logger::log(format!(
                "[TRT-worker-pool] data_dir parent={} worker={}",
                parent_data_dir.display(),
                resp.data_dir
                    .as_deref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "(not reported)".to_owned()),
            ));
        }
        handle.data_dir = resp.data_dir;
        Ok(handle)
    }

    fn send_cmd(&mut self, cmd: &WorkerCmd) -> Result<WorkerResp, WorkerExchangeError> {
        let seq = self.next_seq;
        self.next_seq = seq
            .checked_add(1)
            .ok_or_else(|| WorkerExchangeError::Protocol("request sequence exhausted".into()))?;
        let request = WorkerRequest {
            seq,
            command: cmd.clone(),
        };
        let s = serde_json::to_string(&request)
            .map_err(|e| WorkerExchangeError::Protocol(format!("cmd serialize: {e}")))?;
        writeln!(self.stdin, "{s}")
            .map_err(|e| WorkerExchangeError::Transport(format!("stdin write: {e}")))?;
        self.stdin
            .flush()
            .map_err(|e| WorkerExchangeError::Transport(format!("stdin flush: {e}")))?;
        self.recv_resp_with_timeout(self.response_timeout, seq)
    }

    /// stdout から 1 つの response 行を timeout 付きで受信して JSON parse する。
    /// timeout 切れ / EOF / 解析失敗は全て Err を返す。
    /// 呼び出し側 (send_cmd / spawn) は Err を「子が応答不能」と解釈して
    /// 必要なら子を kill する。
    fn recv_resp_with_timeout(
        &mut self,
        timeout: std::time::Duration,
        expected_seq: u64,
    ) -> Result<WorkerResp, WorkerExchangeError> {
        let line = match self.stdout_rx.recv_timeout(timeout) {
            Ok(Ok(line)) if line.is_empty() => {
                return Err(WorkerExchangeError::Transport(
                    "worker stdout が EOF (子プロセスが予期せず終了した可能性)".to_string(),
                ));
            }
            Ok(Ok(line)) => line,
            Ok(Err(e)) => return Err(WorkerExchangeError::Transport(e)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                return Err(WorkerExchangeError::Timeout(format!(
                    "worker 応答 timeout ({} 秒、子プロセスが hang した可能性)",
                    timeout.as_secs()
                )));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err(WorkerExchangeError::Transport(
                    "worker stdout reader thread が終了している".to_string(),
                ));
            }
        };
        let resp: WorkerResp = serde_json::from_slice(&line)
            .map_err(|e| WorkerExchangeError::Protocol(format!("resp parse: {e}")))?;
        if resp.seq != Some(expected_seq)
            || resp.ok == resp.failure_kind.is_some()
            || (expected_seq != 0 && resp.failure_kind == Some(WorkerFailureKind::RuntimeInit))
        {
            return Err(WorkerExchangeError::Protocol(format!(
                "invalid response for seq {expected_seq}: {resp:?}"
            )));
        }
        Ok(resp)
    }

    fn kill_and_wait(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn shutdown_and_wait(mut self) {
        // **アプリ終了時の高速 shutdown**: worker には保存すべき状態が無いので、
        // graceful shutdown は行わず即座に kill する。これにより ORT / CUDA
        // context の cleanup (~1 秒) を待たずに済む。kill は冪等なので worker が
        // 既に exit していても問題ない。
        //
        // 旧実装は `WorkerCmd::Shutdown` を送って response を待って `child.wait()`
        // していたが、ORT cleanup が遅いため UI 終了まで 1 秒近くもたついていた
        // (Apr 29 ユーザー報告)。
        self.kill_and_wait();
        // stderr / stdout drain thread は子の stdout/stderr が close した時点で
        // 自然に EOF を受け取って終了する。join で完全終了を確認。
        if let Some(h) = self.stderr_join.take() {
            let _ = h.join();
        }
        if let Some(h) = self.stdout_join.take() {
            let _ = h.join();
        }
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        // shutdown_and_wait を経由しない drop (= キャンセル / panic 経由) でも
        // 子と drain thread を回収する。
        self.kill_and_wait();
        if let Some(h) = self.stderr_join.take() {
            let _ = h.join();
        }
        if let Some(h) = self.stdout_join.take() {
            let _ = h.join();
        }
    }
}

/// 永続共有メモリのサイズ (各 tile で create/open し直さず使い回す)。
/// アップスケール最大 (512x512 入力 × 4x スケール × 3 ch × f32) を考慮:
///   入力: 512² × 3 × 4 = 3 MB
///   出力: 2048² × 3 × 4 = 48 MB
/// 余裕を持って 4 MB / 64 MB を確保する。
const PERSIST_IN_SHM_SIZE: usize = 4 * 1024 * 1024;
const PERSIST_OUT_SHM_SIZE: usize = 64 * 1024 * 1024;

/// The parent's source optimization also remembers the last policy sent to the
/// worker. A limit change must send LoadModel even for an unchanged source.
#[derive(Default)]
struct LoadedWorkerModels {
    sources: LoadedTrtSources,
    resident_limit: Option<u32>,
}

impl LoadedWorkerModels {
    fn load_if_needed<E>(
        &mut self,
        source: &TrtModelSource,
        resident_limit: u32,
        load: impl FnOnce() -> Result<u64, E>,
    ) -> Result<Option<u64>, E> {
        let policy_matches = self.resident_limit == Some(resident_limit);
        let result = match self.sources.load_if_needed(source, || policy_matches, load) {
            Ok(result) => result,
            Err(error) => {
                // The worker applies the limit before attempting model load.
                // On failure its current policy is no longer acknowledged here.
                self.resident_limit = None;
                return Err(error);
            }
        };
        self.resident_limit = Some(resident_limit);
        Ok(result)
    }
}

/// アプリ全体で 1 つだけ持つワーカープール。`Arc<TrtWorkerPool>` で共有。
///
/// 現状は 1 ワーカー固定。複数並列化が必要になったら `Vec<WorkerHandle>` に
/// 拡張する (まだ複数同時に走らせる必要はない、推論は per-tile で sequential)。
///
/// 共有メモリは pool 起動時に 1 回 create して以降使い回す。各 infer で
/// create/open し直すよりも、syscall 数が大幅に減って per-tile IPC overhead が
/// 半減する (実測 ~37 ms → ~20 ms 目標)。
#[cfg(windows)]
pub struct TrtWorkerPool {
    worker: Mutex<Option<WorkerHandle>>,
    /// Parent-side view of models already loaded in the current worker.
    ///
    /// The worker also keeps sessions cached, but sending an idempotent
    /// LoadModel command before every tile still costs a JSON IPC round trip.
    /// Cache it here so steady-state inference only sends Infer commands.
    loaded_models: Mutex<LoadedWorkerModels>,
    upscale_resident_limit: Arc<AtomicU32>,
    /// 永続入力共有メモリ。pool 起動時に 1 回 create、Drop で破棄。
    in_shm: Mutex<Option<super::trt_worker_shm::SharedMem>>,
    /// 永続出力共有メモリ。同上。
    out_shm: Mutex<Option<super::trt_worker_shm::SharedMem>>,
    /// 共有メモリ名 (子に伝えるため)
    in_shm_name: String,
    out_shm_name: String,
    /// 子プロセスが死んだ (I/O が EOF になった、kill された) ことを示すフラグ。
    /// `true` になったら以降の `infer` / `load_model` は即 Err。`AiRuntime` 側で
    /// このフラグを見て worker_pool を detach し、UI に通知する。
    is_dead: AtomicBool,
}

#[cfg(not(windows))]
pub struct TrtWorkerPool {
    worker: Mutex<Option<WorkerHandle>>,
    loaded_models: Mutex<LoadedWorkerModels>,
    upscale_resident_limit: Arc<AtomicU32>,
    is_dead: AtomicBool,
}

impl TrtWorkerPool {
    pub(crate) fn with_upscale_resident_limit_source(mut self, limit: Arc<AtomicU32>) -> Self {
        self.upscale_resident_limit = limit;
        self
    }

    /// プールを起動 (現在の exe をワーカーとして spawn)。
    /// メインアプリ (mimageviewer.exe) から呼ぶ用途。
    pub fn start() -> Result<Self, WorkerStartError> {
        let exe = std::env::current_exe().map_err(|e| {
            WorkerStartError::new(
                WorkerStartFailureKind::ParentSetup,
                format!("current_exe: {e}"),
            )
        })?;
        Self::start_with_exe(&exe)
    }

    /// プールを起動 (任意の exe パスをワーカーとして spawn)。
    /// `bench_ai` 等の別 bin から呼ぶときは、sibling の `mimageviewer.exe` を
    /// 指定する用途。指定 exe には `--tensorrt-infer-worker` 引数が付くので
    /// 当該サブコマンド処理を持つバイナリでなければならない。
    #[cfg(windows)]
    pub fn start_with_exe(exe: &std::path::Path) -> Result<Self, WorkerStartError> {
        use super::trt_worker_proto::shm_name;
        use super::trt_worker_shm::SharedMem;

        crate::logger::log(format!(
            "[TRT-worker-pool] 起動中... worker={}",
            exe.display()
        ));
        let worker = WorkerHandle::spawn(exe)?;

        // 永続共有メモリを pool 起動時に 1 回だけ確保。worker 側も最初の Infer で
        // open + cache する (毎回 open しない)。
        // seq はプロセス内グローバルカウンタ。残骸 SHM 衝突を回避する目的。
        let pid = std::process::id();
        let seq = SHM_SEQ.fetch_add(1, Ordering::Relaxed);
        let in_shm_name = shm_name("in", pid, seq);
        let out_shm_name = shm_name("out", pid, seq);
        let in_shm = SharedMem::create(&in_shm_name, PERSIST_IN_SHM_SIZE).map_err(|e| {
            WorkerStartError::new(
                WorkerStartFailureKind::ParentSetup,
                format!("create persistent in_shm: {e}"),
            )
        })?;
        let out_shm = SharedMem::create(&out_shm_name, PERSIST_OUT_SHM_SIZE).map_err(|e| {
            WorkerStartError::new(
                WorkerStartFailureKind::ParentSetup,
                format!("create persistent out_shm: {e}"),
            )
        })?;

        crate::logger::log(format!(
            "[TRT-worker-pool] 起動完了 (persistent shm: in={} ({} MiB), out={} ({} MiB))",
            in_shm_name,
            PERSIST_IN_SHM_SIZE / 1024 / 1024,
            out_shm_name,
            PERSIST_OUT_SHM_SIZE / 1024 / 1024,
        ));
        Ok(Self {
            worker: Mutex::new(Some(worker)),
            loaded_models: Mutex::new(LoadedWorkerModels::default()),
            upscale_resident_limit: Arc::new(AtomicU32::new(
                crate::settings::AI_UPSCALE_RESIDENT_LIMIT_DEFAULT,
            )),
            in_shm: Mutex::new(Some(in_shm)),
            out_shm: Mutex::new(Some(out_shm)),
            in_shm_name,
            out_shm_name,
            is_dead: AtomicBool::new(false),
        })
    }

    #[cfg(not(windows))]
    pub fn start_with_exe(_exe: &std::path::Path) -> Result<Self, WorkerStartError> {
        Err(WorkerStartError::new(
            WorkerStartFailureKind::ParentSetup,
            "TRT worker pool は Windows 専用",
        ))
    }

    /// 子プロセスが死亡判定済みか。
    pub fn is_dead(&self) -> bool {
        self.is_dead.load(Ordering::Acquire)
    }

    /// Actual path reported by the startup handshake, without loading any model.
    pub fn diagnostic_data_dir(&self) -> Result<std::path::PathBuf, String> {
        self.worker
            .lock()
            .map_err(|_| "worker mutex poisoned".to_owned())?
            .as_ref()
            .ok_or_else(|| "worker is shut down".to_owned())?
            .data_dir
            .clone()
            .ok_or_else(|| "worker handshake did not report data_dir".to_owned())
    }

    /// 子プロセスが死亡したと判定する (内部用)。
    /// 1 度立ったら戻らない (pool は使い捨て、再起動は新 pool を作って差し替える)。
    fn mark_dead(&self) {
        self.is_dead.store(true, Ordering::Release);
    }

    /// Every exchange failure permanently retires this pool.
    fn discard_worker(&self, kind: impl std::fmt::Debug, detail: String) -> String {
        self.mark_dead();
        crate::logger::log(format!(
            "[TRT-worker-pool] discard worker ({kind:?}): {detail}"
        ));
        detail
    }

    fn exchange_locked(
        &self,
        worker: &mut WorkerHandle,
        command: &WorkerCmd,
    ) -> Result<WorkerResp, String> {
        if self.is_dead() {
            return Err("worker is dead".into());
        }
        let response = worker
            .send_cmd(command)
            .map_err(|e| self.discard_worker(&e, e.to_string()))?;
        if response.failure_kind == Some(WorkerFailureKind::DeviceLost) {
            return Err(self.discard_worker(
                WorkerFailureKind::DeviceLost,
                response
                    .error
                    .unwrap_or_else(|| "worker device lost".into()),
            ));
        }
        Ok(response)
    }

    pub fn load_model(&self, source: &TrtModelSource) -> Result<u64, String> {
        if self.is_dead() {
            return Err("worker is dead".to_owned());
        }
        let mut guard = self
            .worker
            .lock()
            .map_err(|_| "worker mutex poisoned".to_owned())?;
        let worker = guard
            .as_mut()
            .ok_or_else(|| "worker is shut down".to_owned())?;
        self.load_model_locked(worker, source)
    }

    /// The worker lock owns both its session selection and inference. Checking only before
    /// acquiring it lets another admitted request replace the same kind's source in between.
    fn load_model_locked(
        &self,
        worker: &mut WorkerHandle,
        source: &TrtModelSource,
    ) -> Result<u64, String> {
        if self.is_dead() {
            return Err("worker is dead".into());
        }
        let kind = source.kind();
        let upscale_resident_limit = self
            .upscale_resident_limit
            .load(Ordering::Relaxed)
            .clamp(1, 5);
        let mut loaded = self
            .loaded_models
            .lock()
            .map_err(|_| "loaded_models mutex poisoned".to_owned())?;
        loaded
            .load_if_needed(source, upscale_resident_limit, || {
                let (onnx_path, engine_dir) = source.worker_paths();
                let resp = self.exchange_locked(
                    worker,
                    &WorkerCmd::LoadModel {
                        upscale_resident_limit,
                        kind: kind.as_str().to_owned(),
                        onnx_path,
                        engine_dir,
                    },
                )?;
                if !resp.ok {
                    return Err(resp
                        .error
                        .unwrap_or_else(|| "worker model load failed".to_owned()));
                }
                Ok(resp.elapsed_ms.unwrap_or(0))
            })
            .map(|elapsed_ms| elapsed_ms.unwrap_or(0))
    }

    /// 指定モデルで推論を実行する。入力 NCHW Array4<f32> を永続共有メモリに書き、
    /// ワーカーが推論し、結果を別の永続共有メモリから読み取って返す。
    ///
    /// 出力テンソルは呼出し側の `output` に書き、既存の容量を再利用する。
    /// 戻り値: `(出力 shape NCHW, timings)`。エラー時の `output` は使用しないこと。
    /// 出力サイズ計算: NCHW 形状なので
    ///   output.len() == output_shape.iter().product::<i64>() as usize
    ///
    /// 並行呼び出しは Mutex で直列化される (現状ワーカー 1 個のみなので)。
    /// 共有メモリは pool 起動時に 1 回 create して以降使い回す (per-tile IPC
    /// overhead 削減)。
    #[cfg(windows)]
    pub fn infer(
        &self,
        source: &TrtModelSource,
        input: &ndarray::Array4<f32>,
        output: &mut Vec<f32>,
        measure_timings: bool,
    ) -> TrtInferenceResult<String> {
        let mut timings = TrtInferenceTimings::default();
        match self.infer_impl(source, input, output, measure_timings, &mut timings) {
            Ok(shape) => Ok((shape, timings)),
            Err(error) => Err((error, timings)),
        }
    }

    /// 非 Windows stub (`start_with_exe` と同パターン)。TRT worker は共有メモリ
    /// IPC が Windows 専用なので、呼ばれたら常に Err を返す。
    #[cfg(not(windows))]
    pub fn infer(
        &self,
        _source: &TrtModelSource,
        _input: &ndarray::Array4<f32>,
        _output: &mut Vec<f32>,
        _measure_timings: bool,
    ) -> TrtInferenceResult<String> {
        Err((
            "TRT worker pool は Windows 専用".to_string(),
            TrtInferenceTimings::default(),
        ))
    }

    #[cfg(windows)]
    fn infer_impl(
        &self,
        source: &TrtModelSource,
        input: &ndarray::Array4<f32>,
        output: &mut Vec<f32>,
        measure_timings: bool,
        timings: &mut TrtInferenceTimings,
    ) -> Result<Vec<i64>, String> {
        if self.is_dead() {
            return Err("worker is dead (前段で死亡判定済み)".to_string());
        }
        let mut guard = self
            .worker
            .lock()
            .map_err(|_| "worker mutex poisoned".to_string())?;
        let Some(w) = guard.as_mut() else {
            return Err("worker is shut down".to_string());
        };

        let model_load_start = measure_timings.then(std::time::Instant::now);
        let load_result = self.load_model_locked(w, source);
        timings.model_load_ms +=
            model_load_start.map_or(0.0, |start| start.elapsed().as_secs_f64() * 1000.0);
        load_result?;
        let kind = source.kind();

        let input_shape: Vec<i64> = input.shape().iter().map(|&d| d as i64).collect();
        let input_bytes = input.len() * std::mem::size_of::<f32>();

        // サイズ check
        if input_bytes > PERSIST_IN_SHM_SIZE {
            return Err(format!(
                "入力サイズ {input_bytes} が永続 shm 容量 {PERSIST_IN_SHM_SIZE} を超過"
            ));
        }

        // 永続入力 shm に書き込み (毎回 create しない、起動時の 1 回のみ)
        let mut in_shm_guard = self
            .in_shm
            .lock()
            .map_err(|_| "in_shm mutex poisoned".to_string())?;
        let in_shm = in_shm_guard
            .as_mut()
            .ok_or_else(|| "in_shm が shutdown 済み".to_string())?;

        let input_slice = input
            .as_slice()
            .ok_or_else(|| "input array が contiguous ではない".to_string())?;
        // SAFETY: f32 slice → u8 slice は同一データの読み取り視点変更のみ。
        let input_bytes_view: &[u8] = unsafe {
            std::slice::from_raw_parts(
                input_slice.as_ptr() as *const u8,
                input_slice.len() * std::mem::size_of::<f32>(),
            )
        };
        let start = measure_timings.then(std::time::Instant::now);
        in_shm.write(input_bytes_view);
        timings.shm_write_ms = start.map_or(0.0, |start| start.elapsed().as_secs_f64() * 1000.0);
        drop(in_shm_guard); // 早めに解放 (worker 側の open ロックと干渉しないように)

        // コマンド送信 + レスポンス取得
        let (onnx_path, engine_dir) = source.worker_paths();
        let cmd = WorkerCmd::Infer {
            kind: kind.as_str().to_string(),
            onnx_path,
            engine_dir,
            input_shm: self.in_shm_name.clone(),
            input_bytes,
            input_shape,
            output_shm: self.out_shm_name.clone(),
            output_capacity: PERSIST_OUT_SHM_SIZE,
        };
        let start = measure_timings.then(std::time::Instant::now);
        let response = self.exchange_locked(w, &cmd);
        timings.ipc_roundtrip_ms =
            start.map_or(0.0, |start| start.elapsed().as_secs_f64() * 1000.0);
        let resp = response?;
        if measure_timings {
            timings.worker = resp.breakdown;
        }
        if !resp.ok {
            return Err(resp.error.unwrap_or_else(|| "(error 不明)".to_string()));
        }
        let output_shape = resp.output_shape.ok_or_else(|| {
            self.discard_worker(
                WorkerExchangeError::Protocol("missing output shape".into()),
                "missing output shape".into(),
            )
        })?;
        let out_count = validate_worker_output(source.kind(), input.shape(), &output_shape)
            .map_err(|e| self.discard_worker(WorkerExchangeError::Protocol(e.clone()), e))?;
        let out_bytes_len = out_count * std::mem::size_of::<f32>();

        // 計装: ワーカー breakdown を logger に出す (bench でログから集計可能)
        if let Some(b) = resp.breakdown.as_ref() {
            let seq = TRT_INFER_BREAKDOWN_LOG_COUNTER.fetch_add(1, Ordering::Relaxed);
            if *LOG_ALL_TRT_INFER_BREAKDOWN || seq % 256 == 0 {
                crate::logger::log(format!(
                    "[TRT-pool] infer breakdown{}: read_input={:.3} tensor_build={:.3} session_run={:.3} extract_and_write={:.3} total={:.3} ms",
                    if *LOG_ALL_TRT_INFER_BREAKDOWN {
                        ""
                    } else {
                        " (sampled)"
                    },
                    b.read_input_ms,
                    b.tensor_build_ms,
                    b.session_run_ms,
                    b.extract_and_write_ms,
                    b.read_input_ms + b.tensor_build_ms + b.session_run_ms + b.extract_and_write_ms
                ));
            }
        }

        // 永続出力 shm から bytes 読み取り → Vec<f32>
        let out_shm_guard = self
            .out_shm
            .lock()
            .map_err(|_| "out_shm mutex poisoned".to_string())?;
        let out_shm = out_shm_guard
            .as_ref()
            .ok_or_else(|| "out_shm が shutdown 済み".to_string())?;
        // SAFETY: out_shm は永続 mapped view、ページ整列。中身は worker が書いた
        // f32 little-endian。借用した slice は guard の存続中に呼出し側のバッファへ
        // コピーし、SHM の参照を外へ返さない。容量があれば再確保しない。
        let start = measure_timings.then(std::time::Instant::now);
        unsafe {
            let bytes = out_shm.as_slice(out_bytes_len);
            let source = std::slice::from_raw_parts(bytes.as_ptr() as *const f32, out_count);
            // Reuse capacity without a zero-fill pass, including the first tile.
            output.clear();
            output.extend_from_slice(source);
        }
        timings.shm_read_ms = start.map_or(0.0, |start| start.elapsed().as_secs_f64() * 1000.0);
        drop(out_shm_guard);

        Ok(output_shape)
    }

    /// プールをシャットダウン。drop でも呼ばれる。
    pub fn shutdown(&self) {
        let mut guard = match self.worker.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(mut w) = guard.take() {
            // is_dead 済みの場合、子プロセスは既に exit している (broken pipe を
            // 親が観測している) のが普通。ただし「子が無限ループに陥って I/O だけ
            // 詰まった」病理的ケースに備え、shutdown_and_wait の前に kill しておく
            // (kill は冪等で、既に exit したプロセスへ呼んでも無害)。
            if self.is_dead() {
                w.kill_and_wait();
            }
            w.shutdown_and_wait();
        }
    }
}

impl Drop for TrtWorkerPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// 安全性: WorkerHandle はプロセス間 IPC のハンドルを保持しているが、
// Mutex で共有するので Send + Sync 扱いにする。
unsafe impl Send for TrtWorkerPool {}
unsafe impl Sync for TrtWorkerPool {}

#[cfg(test)]
mod tests {
    use super::*;

    fn manga_source(kind: super::super::ModelKind, onnx: &str, engines: &str) -> TrtModelSource {
        TrtModelSource::MangaJaNai {
            kind,
            onnx_path: onnx.into(),
            engine_dir: engines.into(),
        }
    }

    #[test]
    fn resident_limit_changes_resend_load_model_even_on_parent_source_cache_hit() {
        let a = TrtModelSource::Builtin(super::super::ModelKind::UpscaleRealEsrganX4Plus);
        let b = TrtModelSource::Builtin(super::super::ModelKind::UpscaleRealCugan4x);
        let limit = Arc::new(AtomicU32::new(3));
        let mut loaded = LoadedWorkerModels::default();
        let mut commands = Vec::new();
        for (source, value, expect_send) in [
            (&a, 3, true),
            (&a, 3, false),
            (&b, 3, true),
            (&a, 1, true),
            (&b, 1, false),
            (&b, 5, true),
        ] {
            limit.store(value, Ordering::Relaxed);
            let snapshot = limit.load(Ordering::Relaxed);
            let result = loaded
                .load_if_needed(source, snapshot, || {
                    let (onnx_path, engine_dir) = source.worker_paths();
                    commands.push(WorkerCmd::LoadModel {
                        kind: source.kind().as_str().into(),
                        onnx_path,
                        engine_dir,
                        upscale_resident_limit: snapshot,
                    });
                    Ok::<_, ()>(7)
                })
                .unwrap();
            assert_eq!(result.is_some(), expect_send);
        }
        assert_eq!(commands.len(), 4);
        let limits: Vec<_> = commands
            .into_iter()
            .map(|command| {
                let wire = serde_json::to_string(&command).unwrap();
                let WorkerCmd::LoadModel {
                    upscale_resident_limit,
                    ..
                } = serde_json::from_str(&wire).unwrap()
                else {
                    panic!("LoadModel");
                };
                upscale_resident_limit
            })
            .collect();
        assert_eq!(limits, [3, 3, 1, 5]);
        assert!(loaded.load_if_needed(&a, 2, || Err("send failed")).is_err());
        assert_eq!(
            loaded.load_if_needed(&a, 2, || Ok::<_, ()>(11)),
            Ok(Some(11))
        );
    }

    #[test]
    fn resident_limit_failure_then_revert_resends_for_another_cached_model() {
        let a = TrtModelSource::Builtin(super::super::ModelKind::UpscaleRealEsrganX4Plus);
        let b = TrtModelSource::Builtin(super::super::ModelKind::UpscaleRealCugan4x);
        let mut loaded = LoadedWorkerModels::default();
        let mut child_limit = 0;
        let mut commands = Vec::new();
        for source in [&a, &b] {
            assert_eq!(
                loaded.load_if_needed(source, 1, || {
                    child_limit = 1;
                    commands.push((source.kind(), 1));
                    Ok::<_, &str>(7)
                }),
                Ok(Some(7))
            );
        }
        assert_eq!(
            loaded.load_if_needed(&b, 5, || {
                child_limit = 5; // Applied even though this LoadModel fails.
                commands.push((b.kind(), 5));
                Err("model load failed")
            }),
            Err("model load failed")
        );
        assert_eq!(child_limit, 5);
        assert_eq!(loaded.resident_limit, None);
        // A is still in the parent's source cache. Reverting the setting must
        // resend the policy instead of trusting the previous successful limit.
        assert_eq!(
            loaded.load_if_needed(&a, 1, || {
                child_limit = 1;
                commands.push((a.kind(), 1));
                Ok::<_, &str>(11)
            }),
            Ok(Some(11))
        );
        assert_eq!(child_limit, 1);
        assert_eq!(loaded.resident_limit, Some(1));
        assert_eq!(
            commands,
            [(a.kind(), 1), (b.kind(), 1), (b.kind(), 5), (a.kind(), 1)]
        );
        assert_eq!(
            loaded.load_if_needed(&a, 1, || -> Result<u64, &str> {
                panic!("acknowledged policy and source must hit again")
            }),
            Ok(None)
        );
    }

    #[test]
    fn worker_948_pool_source_cache_reloads_same_kind_for_each_identity_component() {
        let kind = crate::mangajanai_addon::MODELS[0].kind;
        let source_a = manga_source(kind, "admission-a/model.onnx", "admission-a/engines");
        for source_b in [
            // Identity comparison also distinguishes variants for the same kind; the
            // worker protocol separately rejects pathless MangaJaNai commands.
            TrtModelSource::Builtin(kind),
            manga_source(kind, "admission-b/model.onnx", "admission-a/engines"),
            manga_source(kind, "admission-a/model.onnx", "admission-b/engines"),
        ] {
            let mut loaded = LoadedTrtSources::default();
            let mut loads = Vec::new();
            for source in [&source_a, &source_b, &source_a] {
                let result = loaded.load_if_needed(
                    source,
                    || true,
                    || {
                        loads.push(source.clone());
                        Ok::<_, ()>(17)
                    },
                );
                assert_eq!(result, Ok(Some(17)));
                assert_eq!(
                    loaded.load_if_needed(
                        source,
                        || true,
                        || -> Result<u64, ()> {
                            panic!("an unchanged source must not send LoadModel")
                        }
                    ),
                    Ok(None)
                );
            }
            assert_eq!(loads, vec![source_a.clone(), source_b, source_a.clone()]);
        }
        for kind in super::super::trt_worker_lifecycle::TRT_WORKER_MODEL_KINDS {
            let mut loaded = LoadedTrtSources::default();
            let source = TrtModelSource::Builtin(kind);
            assert_eq!(
                loaded.load_if_needed(&source, || true, || Ok::<_, ()>(())),
                Ok(Some(()))
            );
            assert_eq!(
                loaded.load_if_needed(
                    &source,
                    || true,
                    || -> Result<(), ()> { panic!("existing builtin session must remain cached") }
                ),
                Ok(None)
            );
        }
    }

    #[test]
    fn worker_948_pool_source_cache_failed_replacement_forgets_only_its_kind() {
        let kind = crate::mangajanai_addon::MODELS[0].kind;
        let other_kind = crate::mangajanai_addon::MODELS[1].kind;
        let source_a = manga_source(kind, "model.onnx", "engines-a");
        let source_b = manga_source(kind, "model.onnx", "engines-b");
        // Identical paths with a different kind must have an independent slot.
        let other = manga_source(other_kind, "model.onnx", "engines-a");
        let mut loaded = LoadedTrtSources::default();
        for source in [&source_a, &other] {
            assert_eq!(
                loaded.load_if_needed(source, || true, || Ok::<_, &str>(())),
                Ok(Some(()))
            );
        }
        assert_eq!(
            loaded.load_if_needed(&source_b, || true, || Err::<(), _>("load failed")),
            Err("load failed")
        );
        assert_eq!(
            loaded.load_if_needed(
                &other,
                || true,
                || -> Result<(), &str> { panic!("replacement must not evict another kind") }
            ),
            Ok(None)
        );
        assert_eq!(
            loaded.load_if_needed(&source_a, || true, || Ok::<_, &str>(())),
            Ok(Some(())),
            "failed replacement must not advertise the previous source as loaded"
        );
        assert_eq!(
            loaded.load_if_needed(&source_b, || true, || Err::<(), _>("load failed")),
            Err("load failed")
        );
        assert_eq!(
            loaded.load_if_needed(&source_b, || true, || Ok::<_, &str>(())),
            Ok(Some(())),
            "the failed source must not be cached either"
        );
        assert_eq!(
            loaded.load_if_needed(
                &other,
                || true,
                || -> Result<(), &str> {
                    panic!("successful replacement must not evict another kind")
                }
            ),
            Ok(None)
        );
    }

    #[test]
    fn upscale_926_worker_args_propagate_only_an_explicit_data_dir() {
        assert_eq!(
            worker_args(None),
            vec![std::ffi::OsString::from(TRT_INFER_WORKER_ARG)]
        );
        let directory = std::env::current_dir().unwrap().join("隔離 bench data");
        assert_eq!(
            worker_args(Some(&directory)),
            vec![
                std::ffi::OsString::from(TRT_INFER_WORKER_ARG),
                std::ffi::OsString::from("--data-dir"),
                directory.into_os_string(),
            ]
        );
    }
}

#[cfg(all(test, windows))]
mod ai_1125_tests {
    use super::*;
    use std::io::{self, Read};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::time::Duration;

    struct RequestWriter {
        tx: Sender<Vec<u8>>,
        bytes: Vec<u8>,
        write_fail: bool,
        flush_fail: bool,
    }
    impl Write for RequestWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.write_fail {
                return Err(io::Error::other("injected write failure"));
            }
            self.bytes.extend_from_slice(bytes);
            while let Some(end) = self.bytes.iter().position(|&b| b == b'\n') {
                let line: Vec<_> = self.bytes.drain(..=end).collect();
                self.tx
                    .send(line)
                    .map_err(|_| io::Error::other("fake worker closed"))?;
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            if self.flush_fail {
                Err(io::Error::other("injected flush failure"))
            } else {
                Ok(())
            }
        }
    }

    struct ResponseReader {
        rx: Receiver<Vec<u8>>,
        cursor: io::Cursor<Vec<u8>>,
    }
    impl Read for ResponseReader {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            loop {
                let size = self.cursor.read(bytes)?;
                if size != 0 {
                    return Ok(size);
                }
                match self.rx.recv() {
                    Ok(next) => self.cursor = io::Cursor::new(next),
                    Err(_) => return Ok(0),
                }
            }
        }
    }

    enum Action {
        Valid,
        Noise,
        Malformed,
        LoadMalformed,
        Stale,
        Timeout,
        Eof,
        Response(WorkerResp),
    }
    struct Fake {
        pool: TrtWorkerPool,
        seen: Arc<Mutex<Vec<WorkerRequest>>>,
        old_mapping: Arc<Mutex<Option<super::super::trt_worker_shm::SharedMem>>>,
    }
    fn fake(actions: Vec<Action>, write_fail: bool, flush_fail: bool) -> Fake {
        use super::super::trt_worker_proto::shm_name;
        use super::super::trt_worker_shm::SharedMem;
        let seq = SHM_SEQ.fetch_add(1, Ordering::Relaxed);
        let input_name = shm_name("in", std::process::id(), seq);
        let output_name = shm_name("out", std::process::id(), seq);
        let input = SharedMem::create(&input_name, PERSIST_IN_SHM_SIZE).unwrap();
        let output = SharedMem::create(&output_name, PERSIST_OUT_SHM_SIZE).unwrap();
        let (request_tx, request_rx) = mpsc::channel::<Vec<u8>>();
        let (response_tx, response_rx) = mpsc::channel();
        let (stdout_tx, stdout_rx) = mpsc::channel();
        std::thread::spawn(move || {
            read_worker_stdout(
                BufReader::new(ResponseReader {
                    rx: response_rx,
                    cursor: io::Cursor::new(Vec::new()),
                }),
                stdout_tx,
            )
        });
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_worker = seen.clone();
        let old_mapping = Arc::new(Mutex::new(None));
        let retained = old_mapping.clone();
        std::thread::spawn(move || {
            let mut actions = actions.into_iter().peekable();
            for line in request_rx {
                let request: WorkerRequest = serde_json::from_slice(&line).unwrap();
                seen_worker.lock().unwrap().push(request.clone());
                let mut response = WorkerResp::ok_simple(0);
                if matches!(&request.command, WorkerCmd::LoadModel { .. })
                    && matches!(actions.peek(), Some(Action::LoadMalformed))
                {
                    actions.next();
                    response_tx
                        .send(format!("{RESPONSE_PREFIX}broken\n").into_bytes())
                        .unwrap();
                }
                if let WorkerCmd::Infer {
                    output_shm,
                    output_capacity,
                    input_shape,
                    ..
                } = &request.command
                {
                    let side = input_shape[2] * 4;
                    response.output_shape = Some(vec![1, 3, side, side]);
                    let count = (3 * side * side) as usize;
                    let data = vec![request.seq as f32; count];
                    let raw = unsafe {
                        std::slice::from_raw_parts(data.as_ptr() as *const u8, count * 4)
                    };
                    let mut mapping = SharedMem::open(output_shm, *output_capacity).unwrap();
                    mapping.write(raw);
                    *retained.lock().unwrap() = Some(mapping);
                    match actions.next().unwrap_or(Action::Valid) {
                        Action::Valid => {}
                        Action::LoadMalformed => panic!("LoadMalformed belongs to LoadModel"),
                        Action::Noise => {
                            response_tx.send(b"library log\n\n\xff\n".to_vec()).unwrap();
                        }
                        Action::Malformed => {
                            response_tx
                                .send(format!("{RESPONSE_PREFIX}broken\n").into_bytes())
                                .unwrap();
                            // Queue the real response too: it must never be consumed.
                        }
                        Action::Stale => {
                            response.seq = Some(request.seq - 1);
                        }
                        Action::Timeout => {
                            continue;
                        }
                        Action::Eof => {
                            break;
                        }
                        Action::Response(mut custom) => {
                            custom.seq = Some(request.seq);
                            response = custom;
                        }
                    }
                }
                if response.seq.is_none() {
                    response.seq = Some(request.seq);
                }
                let json = serde_json::to_string(&response).unwrap();
                if response_tx
                    .send(format!("{RESPONSE_PREFIX}{json}\n").into_bytes())
                    .is_err()
                {
                    break;
                }
            }
        });
        Fake {
            pool: TrtWorkerPool {
                worker: Mutex::new(Some(WorkerHandle {
                    child: None,
                    stdin: Box::new(RequestWriter {
                        tx: request_tx,
                        bytes: Vec::new(),
                        write_fail,
                        flush_fail,
                    }),
                    next_seq: 1,
                    response_timeout: Duration::from_secs(5),
                    stdout_rx,
                    stderr_join: None,
                    stdout_join: None,
                    data_dir: None,
                })),
                loaded_models: Mutex::new(LoadedWorkerModels::default()),
                upscale_resident_limit: Arc::new(AtomicU32::new(3)),
                in_shm: Mutex::new(Some(input)),
                out_shm: Mutex::new(Some(output)),
                in_shm_name: input_name,
                out_shm_name: output_name,
                is_dead: AtomicBool::new(false),
            },
            seen,
            old_mapping,
        }
    }
    fn source() -> TrtModelSource {
        TrtModelSource::Builtin(super::super::ModelKind::UpscaleRealEsrganX4Plus)
    }
    fn infer(pool: &TrtWorkerPool) -> Result<Vec<f32>, String> {
        let mut output = Vec::new();
        pool.infer(
            &source(),
            &ndarray::Array4::zeros((1, 3, 8, 8)),
            &mut output,
            false,
        )
        .map_err(|e| e.0)?;
        Ok(output)
    }
    fn assert_dead(fake: &Fake) {
        assert!(fake.pool.is_dead());
        let sent = fake.pool.worker.lock().unwrap().as_ref().unwrap().next_seq;
        assert!(infer(&fake.pool).is_err());
        assert!(fake.pool.load_model(&source()).is_err());
        assert_eq!(
            fake.pool.worker.lock().unwrap().as_ref().unwrap().next_seq,
            sent
        );
    }

    #[test]
    fn ai_1125_noise_and_benchmark_tile_override_preserve_worker_and_sequence() {
        let fake = fake(vec![Action::Noise, Action::Valid], false, false);
        assert!(infer(&fake.pool).unwrap().iter().all(|&v| v == 2.0));
        assert!(infer(&fake.pool).unwrap().iter().all(|&v| v == 3.0));
        assert!(!fake.pool.is_dead());
    }
    #[test]
    fn ai_1125_malformed_stale_timeout_eof_discard_and_never_send_again() {
        for action in [
            Action::Malformed,
            Action::Stale,
            Action::Timeout,
            Action::Eof,
        ] {
            let short_timeout = matches!(action, Action::Timeout);
            let fake = fake(vec![action], false, false);
            if short_timeout {
                fake.pool
                    .worker
                    .lock()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .response_timeout = Duration::from_millis(20);
            }
            assert!(infer(&fake.pool).is_err());
            assert_dead(&fake);
            // Even a correctly framed real response behind the malformed line is not drained.
        }
    }
    #[test]
    fn ai_1125_malformed_load_model_discards_and_retains_real_response() {
        let fake = fake(vec![Action::LoadMalformed], false, false);
        assert!(fake.pool.load_model(&source()).is_err());
        assert_dead(&fake);
        let mut guard = fake.pool.worker.lock().unwrap();
        let queued = guard
            .as_mut()
            .unwrap()
            .stdout_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<WorkerResp>(&queued).unwrap().seq,
            Some(1)
        );
    }
    #[test]
    fn ai_1125_malformed_infer_leaves_real_response_unconsumed() {
        let fake = fake(vec![Action::Malformed], false, false);
        assert!(infer(&fake.pool).is_err());
        assert_dead(&fake);
        let mut guard = fake.pool.worker.lock().unwrap();
        let queued = guard
            .as_mut()
            .unwrap()
            .stdout_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<WorkerResp>(&queued).unwrap().seq,
            Some(2)
        );
        assert_eq!(fake.seen.lock().unwrap().len(), 2);
    }
    #[test]
    fn ai_1125_write_and_flush_failure_discard_worker() {
        for (write, flush) in [(true, false), (false, true)] {
            let fake = fake(vec![], write, flush);
            assert!(fake.pool.load_model(&source()).is_err());
            assert_dead(&fake);
        }
    }
    #[test]
    fn ai_1125_invalid_infer_responses_discard_before_shared_memory_read() {
        let mut cases = Vec::new();
        for dims in [
            None,
            Some(vec![]),
            Some(vec![1, 3, 0, 32]),
            Some(vec![1, 3, -1, 32]),
            Some(vec![i64::MAX, i64::MAX, 4, 4]),
            Some(vec![1, 1, 1, i64::MAX]),
            Some(vec![1, 3, 100000, 100000]),
            Some(vec![1, 3, 16, 16]),
        ] {
            let mut response = WorkerResp::ok_simple(0);
            response.output_shape = dims;
            cases.push(response);
        }
        let mut invalid_success = WorkerResp::ok_simple(0);
        invalid_success.failure_kind = Some(WorkerFailureKind::CommandRejected);
        cases.push(invalid_success);
        let mut missing_kind = WorkerResp::err("missing kind");
        missing_kind.failure_kind = None;
        cases.push(missing_kind);
        cases.push(WorkerResp::runtime_init_err("unexpected runtime init"));
        let mut device_lost = WorkerResp::err("device lost");
        device_lost.failure_kind = Some(WorkerFailureKind::DeviceLost);
        cases.push(device_lost);
        for response in cases {
            let fake = fake(vec![Action::Response(response)], false, false);
            assert!(infer(&fake.pool).is_err());
            assert_dead(&fake);
        }
    }
    #[test]
    fn ai_1125_command_rejected_keeps_correlated_worker_alive() {
        let fake = fake(
            vec![
                Action::Response(WorkerResp::err("input rejected")),
                Action::Valid,
            ],
            false,
            false,
        );
        assert!(infer(&fake.pool).is_err());
        assert!(!fake.pool.is_dead());
        assert!(infer(&fake.pool).unwrap().iter().all(|&v| v == 3.0));
    }
    #[test]
    fn ai_1125_old_shared_memory_writes_do_not_change_new_pool_output() {
        let old = fake(vec![Action::Malformed], false, false);
        assert!(infer(&old.pool).is_err());
        let new = fake(vec![Action::Valid], false, false);
        assert_ne!(new.pool.out_shm_name, old.pool.out_shm_name);
        let output = infer(&new.pool).unwrap();
        old.old_mapping
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .write(&[0xff; 128]);
        let mapping = new.pool.out_shm.lock().unwrap();
        let bytes = unsafe { mapping.as_ref().unwrap().as_slice(output.len() * 4) };
        assert_eq!(&bytes[..4], &2f32.to_ne_bytes());
    }
}

#[cfg(test)]
mod ai_1125_reader_tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn handle(bytes: &[u8]) -> WorkerHandle {
        let (tx, stdout_rx) = mpsc::channel();
        read_worker_stdout(std::io::Cursor::new(bytes.to_vec()), tx);
        WorkerHandle {
            child: None,
            stdin: Box::new(std::io::sink()),
            next_seq: 1,
            response_timeout: Duration::from_millis(20),
            stdout_rx,
            stdout_join: None,
            stderr_join: None,
            data_dir: None,
        }
    }
    #[test]
    fn ai_1125_stdout_only_framed_lines_survive_noise_non_utf8_and_blank() {
        let mut bytes = b"noise\n\n\xff\n".to_vec();
        bytes.extend_from_slice(format!("{RESPONSE_PREFIX}{{\"seq\":7,\"ok\":true}}\n").as_bytes());
        let mut worker = handle(&bytes);
        assert_eq!(
            worker
                .recv_resp_with_timeout(Duration::from_secs(1), 7)
                .unwrap()
                .seq,
            Some(7)
        );
        assert!(matches!(
            worker.recv_resp_with_timeout(Duration::from_secs(1), 8),
            Err(WorkerExchangeError::Transport(_))
        ));
    }
    #[test]
    fn ai_1125_prefix_only_and_invalid_utf8_framed_are_protocol_errors() {
        for suffix in [b"".as_slice(), b"\n", b"\xff\n"] {
            let mut bytes = RESPONSE_PREFIX.as_bytes().to_vec();
            bytes.extend_from_slice(suffix);
            assert!(matches!(
                handle(&bytes).recv_resp_with_timeout(Duration::from_secs(1), 1),
                Err(WorkerExchangeError::Protocol(_))
            ));
        }
    }
    #[cfg(windows)]
    #[test]
    fn ai_1125_stdout_noise_has_bounded_length_only_logs() {
        let mut bytes = vec![b'x'; 250];
        bytes.extend_from_slice(b"\r\n\n\xff\n");
        for _ in 0..62 {
            bytes.extend_from_slice(b"private stdout marker\n");
        }
        bytes.extend_from_slice(format!("{RESPONSE_PREFIX}{{\"seq\":0,\"ok\":true}}\n").as_bytes());
        bytes.extend_from_slice(b"tail");
        let (mut worker, lines) = crate::logger::capture_for_test(|| handle(&bytes));
        let lines: Vec<_> = lines
            .iter()
            .filter_map(|line| line.strip_prefix("[TRT-worker stdout] "))
            .collect();
        assert_eq!(lines.len(), 65);
        assert_eq!(&lines[..3], &["bytes=250", "bytes=0", "bytes=1"]);
        assert!(lines[3..64].iter().all(|line| *line == "bytes=21"));
        assert_eq!(lines[64], "lines=66 bytes=1557");
        assert!(
            !lines.iter().any(|line| line.contains("private")
                || line.contains("tail")
                || line.contains("xxx"))
        );
        assert!(
            worker
                .recv_resp_with_timeout(Duration::from_secs(1), 0)
                .unwrap()
                .ok
        );
    }
    #[test]
    fn ai_1125_handshake_requires_zero_sequence_and_consistent_failure_kind() {
        for json in [
            r#"{"seq":1,"ok":true}"#,
            r#"{"ok":true}"#,
            r#"{"seq":0,"ok":true,"failure_kind":"runtime_init"}"#,
            r#"{"seq":0,"ok":false}"#,
        ] {
            let bytes = format!("{RESPONSE_PREFIX}{json}\n");
            assert!(matches!(
                handle(bytes.as_bytes()).recv_resp_with_timeout(Duration::from_secs(1), 0),
                Err(WorkerExchangeError::Protocol(_))
            ));
        }
        let bytes = format!(
            "{RESPONSE_PREFIX}{{\"seq\":0,\"ok\":false,\"failure_kind\":\"runtime_init\"}}\n"
        );
        assert!(
            !handle(bytes.as_bytes())
                .recv_resp_with_timeout(Duration::from_secs(1), 0)
                .unwrap()
                .ok
        );
    }
    #[test]
    fn ai_1125_stdout_read_io_failure_is_transport() {
        struct Failed;
        impl std::io::Read for Failed {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("injected stdout failure"))
            }
        }
        let (tx, rx) = mpsc::channel();
        read_worker_stdout(BufReader::new(Failed), tx);
        let mut worker = handle(&[]);
        worker.stdout_rx = rx;
        assert!(matches!(
            worker.recv_resp_with_timeout(Duration::from_secs(1), 1),
            Err(WorkerExchangeError::Transport(_))
        ));
    }
}
