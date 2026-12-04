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
use std::process::{Child, ChildStdin, Command, Stdio};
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
    TRT_INFER_WORKER_ARG, WorkerCmd, WorkerFailureKind, WorkerInferBreakdown, WorkerResp,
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

enum WorkerReceiveError {
    Transport(String),
    Timeout(String),
    Protocol(String),
}

impl std::fmt::Display for WorkerReceiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(detail) | Self::Timeout(detail) | Self::Protocol(detail) => {
                f.write_str(detail)
            }
        }
    }
}

/// 1 個のワーカー子プロセスのハンドル。
struct WorkerHandle {
    child: Child,
    stdin: ChildStdin,
    /// stdout 読み取りを行うスレッドからの response 行受信チャネル。
    /// EOF 時は `Ok(None)`、I/O エラーは `Err(string)` を 1 回だけ送って閉じる。
    stdout_rx: std::sync::mpsc::Receiver<Result<String, String>>,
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
                let mut reader = std::io::BufReader::new(stderr);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => break, // EOF
                        Ok(_) => {
                            // worker 由来 stderr は logger に流す (= デバッグ時に役立つ)。
                            // logger は別ファイル open + Mutex 保護で thread-safe。
                            crate::logger::log(format!("[TRT-worker stderr] {}", line.trim_end()));
                        }
                        Err(_) => break,
                    }
                }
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
                let mut reader = BufReader::new(stdout);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => {
                            // EOF: 子が exit。
                            let _ = tx.send(Ok(String::new()));
                            break;
                        }
                        Ok(_) => {
                            if tx.send(Ok(line.clone())).is_err() {
                                // 親が drop された
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(Err(format!("stdout read: {e}")));
                            break;
                        }
                    }
                }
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
            child,
            stdin,
            stdout_rx,
            stderr_join: Some(stderr_join),
            stdout_join: Some(stdout_join),
            data_dir: None,
        };

        // ハンドシェイク: 子の起動成功 / 失敗のレスポンスを 1 行読む。
        // pack 不在 + DirectML フォールバック等の場合は失敗で来る。
        let resp = match handle.recv_resp_with_timeout(WORKER_HANDSHAKE_TIMEOUT) {
            Ok(resp) => resp,
            Err(error) => {
                let _ = handle.child.kill();
                let _ = handle.child.wait();
                let (kind, detail) = match error {
                    WorkerReceiveError::Transport(detail) => {
                        (WorkerStartFailureKind::Transport, detail)
                    }
                    WorkerReceiveError::Timeout(detail) => {
                        (WorkerStartFailureKind::Timeout, detail)
                    }
                    WorkerReceiveError::Protocol(detail) => {
                        (WorkerStartFailureKind::Protocol, detail)
                    }
                };
                return Err(WorkerStartError::new(kind, detail));
            }
        };
        if !resp.ok {
            let _ = handle.child.kill();
            let _ = handle.child.wait();
            let Some(failure_kind) = resp.failure_kind else {
                return Err(WorkerStartError::new(
                    WorkerStartFailureKind::Protocol,
                    "worker rejection is missing failure_kind",
                ));
            };
            let kind = match failure_kind {
                WorkerFailureKind::RuntimeInit => WorkerStartFailureKind::RuntimeInit,
                WorkerFailureKind::CommandRejected => WorkerStartFailureKind::CommandRejected,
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

    fn send_cmd(&mut self, cmd: &WorkerCmd) -> Result<WorkerResp, String> {
        let s = serde_json::to_string(cmd).map_err(|e| format!("cmd serialize: {e}"))?;
        writeln!(self.stdin, "{s}").map_err(|e| format!("stdin write: {e}"))?;
        self.stdin
            .flush()
            .map_err(|e| format!("stdin flush: {e}"))?;
        self.recv_resp_with_timeout(WORKER_RESP_TIMEOUT)
            .map_err(|error| error.to_string())
    }

    /// stdout から 1 つの response 行を timeout 付きで受信して JSON parse する。
    /// timeout 切れ / EOF / 解析失敗は全て Err を返す。
    /// 呼び出し側 (send_cmd / spawn) は Err を「子が応答不能」と解釈して
    /// 必要なら子を kill する。
    fn recv_resp_with_timeout(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<WorkerResp, WorkerReceiveError> {
        let line = match self.stdout_rx.recv_timeout(timeout) {
            Ok(Ok(line)) if line.is_empty() => {
                return Err(WorkerReceiveError::Transport(
                    "worker stdout が EOF (子プロセスが予期せず終了した可能性)".to_string(),
                ));
            }
            Ok(Ok(line)) => line,
            Ok(Err(e)) => return Err(WorkerReceiveError::Transport(e)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                return Err(WorkerReceiveError::Timeout(format!(
                    "worker 応答 timeout ({} 秒、子プロセスが hang した可能性)",
                    timeout.as_secs()
                )));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                return Err(WorkerReceiveError::Transport(
                    "worker stdout reader thread が終了している".to_string(),
                ));
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Err(WorkerReceiveError::Protocol(
                "worker から空レスポンス".to_string(),
            ));
        }
        serde_json::from_str::<WorkerResp>(trimmed)
            .map_err(|e| WorkerReceiveError::Protocol(format!("resp parse: {e} (raw: {line:?})")))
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
        let _ = self.child.kill();
        match self.child.wait() {
            Ok(status) => crate::logger::log(format!(
                "[TRT-worker-pool] worker killed and reaped: {status:?}"
            )),
            Err(e) => crate::logger::log(format!("[TRT-worker-pool] wait failed: {e}")),
        }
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
        let _ = self.child.kill();
        let _ = self.child.wait();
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

    /// 内部 send_cmd 呼び出しのエラー文字列が「子プロセスが死んだ」ことを示すかを判定。
    /// 該当パターン (`stdin write` / `stdout read` / EOF / 応答 timeout) なら mark_dead する。
    /// 該当しない (子の `ok=false` レスポンス等) なら no-op。
    ///
    /// T48 (Codex R-AI-002 / 2026-05-16): 旧コードは `"stdin write"` / `"stdout read"` /
    /// `"worker stdout が EOF"` のみマッチで、`"worker 応答 timeout"` および
    /// `"worker stdout reader thread が終了している"` をマッチしなかった。
    /// 結果: 10s timeout 後も worker が生存扱いで、次の infer() が SHM cross-process
    /// data race + IPC レスポンスズレを起こした。これらも fatal として mark_dead する。
    fn classify_io_error(&self, err: &str) {
        // I/O が壊れているパターンは IPC 上の文字列 prefix で検出する
        // (read_resp_line / send_cmd で使われるエラーメッセージと一致させる)
        let killed = err.starts_with("stdin write")
            || err.starts_with("stdin flush")
            || err.starts_with("stdout read")
            || err.contains("worker stdout が EOF")
            // T48: timeout / reader disconnect は子の生死が不明な状態 (= prove unsafe)
            // 以降の infer() で SHM や IPC を共有すると次の応答が 1 個ズレるので fatal 扱いにする。
            || err.contains("worker 応答 timeout")
            || err.contains("worker stdout reader thread が終了している");
        if killed {
            self.mark_dead();
            crate::logger::log(format!(
                "[TRT-worker-pool] worker 子プロセス死亡を検出: {err}"
            ));
        }
    }

    /// 指定モデルをワーカー側でロードする (engine cache HIT で速い)。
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
                let resp = match worker.send_cmd(&WorkerCmd::LoadModel {
                    upscale_resident_limit,
                    kind: kind.as_str().to_owned(),
                    onnx_path,
                    engine_dir,
                }) {
                    Ok(response) => response,
                    Err(error) => {
                        self.classify_io_error(&error);
                        return Err(error);
                    }
                };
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
        let response = w.send_cmd(&cmd);
        timings.ipc_roundtrip_ms =
            start.map_or(0.0, |start| start.elapsed().as_secs_f64() * 1000.0);
        let resp = match response {
            Ok(r) => r,
            Err(e) => {
                self.classify_io_error(&e);
                return Err(e);
            }
        };
        if measure_timings {
            timings.worker = resp.breakdown;
        }
        if !resp.ok {
            return Err(resp.error.unwrap_or_else(|| "(error 不明)".to_string()));
        }
        let output_shape = resp
            .output_shape
            .ok_or_else(|| "Resp.output_shape が None".to_string())?;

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
        let out_count: usize = output_shape.iter().product::<i64>() as usize;
        let out_bytes_len = out_count * std::mem::size_of::<f32>();
        if out_bytes_len > PERSIST_OUT_SHM_SIZE {
            return Err(format!(
                "出力 shape {:?} → {out_bytes_len} bytes が永続 shm 容量 {PERSIST_OUT_SHM_SIZE} を超過",
                output_shape
            ));
        }

        // 出力 shm から直接 Vec<f32> にコピー (read_to_vec の Vec<u8> 中間生成を回避、
        // 1 回の memcpy のみ)。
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
                let _ = w.child.kill();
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
