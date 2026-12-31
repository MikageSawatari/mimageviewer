//! ONNX Runtime 初期化・セッション管理。
//!
//! デフォルトは DirectML EP で GPU 推論する。NVIDIA ユーザーが設定で
//! TensorRT バックエンドを有効化した場合は TensorRT + CUDA EP を使う。
//! `ort::init_from()` がプロセス内 1 回限りなので、バックエンド切り替えは
//! アプリ再起動が必要。
//!
//! セッションは ModelKind ごとに遅延作成・キャッシュする。
//! バックエンドはプロセス内で 1 つに固定されるため、
//! セッションキャッシュは ModelKind 単位 (EP 単位ではない) で持つ。
//! SubjectMatte だけは共有キャッシュを使わず、専用ロックで一回分の作成・推論・破棄を囲む。
//!
//! `onnxruntime.dll`、`onnxruntime_providers_shared.dll`、`DirectML.dll` は exe に
//! `include_bytes!` で埋め込まれており、共通 runtime owner の worker が
//! `%APPDATA%/mimageviewer/` へ展開する (PDFium と同じパターン)。Microsoft 公式
//! app-local VC runtime は配布 exe の隣へ置くため、利用者の追加導入は不要。
//!
//! TensorRT バックエンド時は別途 ~1.5 GB の TRT pack を
//! `%APPDATA%/mimageviewer/tensorrt/` にダウンロードする必要がある
//! (`tensorrt_pack` モジュール参照)。pack 不在/破損時は DirectML に自動フォールバック。

use std::collections::VecDeque;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, Weak};
use std::time::{Instant, SystemTime};

use ort::session::Session;

use super::model_catalog::UpscaleModelRef;
use super::{AiBackend, AiError, ModelKind};

#[cfg(all(test, windows))]
#[path = "auto_tag_session_tests.rs"]
mod auto_tag_session_tests;
use crate::previous_run_diagnostics::checkpoint::{ActivityLease, CheckpointPublisher};

#[path = "directml.rs"]
pub mod directml;

/// Developer-only measurement seams; absent from distribution builds.
#[cfg(feature = "dev-tools")]
#[path = "footprint_bench.rs"]
pub mod footprint_bench;

#[cfg(test)]
#[path = "device_loss_tests.rs"]
mod device_loss_tests;

#[cfg(all(test, windows))]
#[path = "session_identity_tests.rs"]
mod session_identity_tests;

#[cfg(test)]
#[path = "transient_session_tests.rs"]
mod transient_session_tests;

#[cfg(all(test, not(feature = "portable")))]
#[path = "directml_distribution_tests.rs"]
mod directml_distribution_tests;

#[cfg(test)]
#[path = "ort_environment_policy_tests.rs"]
mod ort_environment_policy_tests;

#[path = "model_sessions.rs"]
mod model_sessions;
use model_sessions::ModelSessions;

#[path = "ort_logging.rs"]
pub(crate) mod ort_logging;

/// GUI process 全体の DirectML runtime 初期化を一度だけ所有する。
///
/// App、Remote、materializer は同じ `Arc<AiRuntimeInitOwner>` を共有し、ここ以外から
/// `AiRuntime` を構築しない。`Ready` / `Failed` は process lifetime 中の terminal state。
pub struct AiRuntimeInitOwner {
    state: Mutex<AiRuntimeInitState>,
    changed: Condvar,
    trt_worker_lifecycle: Arc<super::trt_worker_lifecycle::TrtWorkerLifecycleOwner>,
    diagnostic_checkpoint: OnceLock<CheckpointPublisher>,
    repaint: OnceLock<Arc<dyn Fn() + Send + Sync>>,
}

enum AiRuntimeInitState {
    Dormant,
    Initializing,
    Ready(Arc<AiRuntime>),
    Failed(Arc<AiError>),
}

#[derive(Clone)]
pub enum AiRuntimeInitSnapshot {
    Dormant,
    Initializing,
    Ready(Arc<AiRuntime>),
    Failed(Arc<AiError>),
}

pub enum AiRuntimeInitWait {
    Ready(Arc<AiRuntime>),
    Failed(Arc<AiError>),
    Cancelled,
}

impl AiRuntimeInitOwner {
    /// Lock-free publication, including before/during runtime initialization.
    pub(crate) fn set_upscale_resident_limit(&self, limit: u32) {
        self.trt_worker_lifecycle.set_upscale_resident_limit(limit);
    }

    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(AiRuntimeInitState::Dormant),
            changed: Condvar::new(),
            trt_worker_lifecycle: crate::ai::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new(),
            diagnostic_checkpoint: OnceLock::new(),
            repaint: OnceLock::new(),
        })
    }

    /// Installed by the admitted GUI before runtime initialization/Remote work.
    /// This adds no initialization, native query, or wait to the caller.
    pub(crate) fn install_diagnostic_checkpoint(&self, publisher: CheckpointPublisher) {
        let _ = self.diagnostic_checkpoint.set(publisher);
    }

    pub(crate) fn diagnostic_activity(&self) -> Option<ActivityLease> {
        self.diagnostic_checkpoint
            .get()
            .map(CheckpointPublisher::activity)
    }

    pub fn trt_worker_lifecycle(
        &self,
    ) -> Arc<super::trt_worker_lifecycle::TrtWorkerLifecycleOwner> {
        Arc::clone(&self.trt_worker_lifecycle)
    }

    #[cfg(test)]
    pub(crate) fn set_idle_repaint_for_test(&self, repaint: impl Fn() + Send + Sync + 'static) {
        assert!(self.repaint.set(Arc::new(repaint)).is_ok());
    }

    pub(super) fn release_idle_resources(&self) -> (Vec<UpscaleModelRef>, usize, bool) {
        let (models, external) = self.ready_runtime().map_or_else(
            || (Vec::new(), 0),
            |runtime| runtime.release_idle_resources(),
        );
        let trt = self.trt_worker_lifecycle.release_idle_worker();
        if trt && let Some(repaint) = self.repaint.get() {
            repaint();
        }
        (models, external, trt)
    }

    pub fn snapshot(&self) -> AiRuntimeInitSnapshot {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        match &*state {
            AiRuntimeInitState::Dormant => AiRuntimeInitSnapshot::Dormant,
            AiRuntimeInitState::Initializing => AiRuntimeInitSnapshot::Initializing,
            AiRuntimeInitState::Ready(runtime) => AiRuntimeInitSnapshot::Ready(Arc::clone(runtime)),
            AiRuntimeInitState::Failed(error) => AiRuntimeInitSnapshot::Failed(Arc::clone(error)),
        }
    }

    pub fn ready_runtime(&self) -> Option<Arc<AiRuntime>> {
        match self.snapshot() {
            AiRuntimeInitSnapshot::Ready(runtime) => Some(runtime),
            AiRuntimeInitSnapshot::Dormant
            | AiRuntimeInitSnapshot::Initializing
            | AiRuntimeInitSnapshot::Failed(_) => None,
        }
    }

    /// DirectML runtime worker を一度だけ開始する。呼び出し元は待たない。
    pub fn start(self: &Arc<Self>, repaint: impl Fn() + Send + Sync + 'static) -> bool {
        self.start_runtime(Some(Arc::new(repaint)))
    }

    /// Idle work may initialize the shared runtime without installing a UI callback.
    pub(crate) fn start_quiet(self: &Arc<Self>) -> bool {
        self.start_runtime(None)
    }

    fn start_runtime(self: &Arc<Self>, repaint: Option<Arc<dyn Fn() + Send + Sync>>) -> bool {
        let trt_worker_lifecycle = Arc::clone(&self.trt_worker_lifecycle);
        self.start_with_optional_repaint(
            "ai-runtime-init",
            move || {
                let created = AiRuntime::new_with_backend_and_trt_lifecycle(
                    AiBackend::DirectMl,
                    trt_worker_lifecycle,
                );
                match &created {
                    Ok(runtime) => {
                        let active = runtime.active_backend();
                        crate::logger::log(format!(
                            "[AI] Runtime initialized (DirectML always in main, requested={:?}, effective={:?})",
                            active.requested, active.effective
                        ));
                    }
                    Err(error) => {
                        crate::logger::log(format!("[AI] Runtime init failed: {error}"));
                    }
                }
                created
            },
            repaint,
            |builder, task| builder.spawn(task),
        )
    }

    #[cfg(test)]
    fn start_with<F, R>(self: &Arc<Self>, thread_name: &str, initialize: F, repaint: R) -> bool
    where
        F: FnOnce() -> Result<AiRuntime, AiError> + Send + 'static,
        R: Fn() + Send + Sync + 'static,
    {
        self.start_with_spawner(thread_name, initialize, repaint, |builder, task| {
            builder.spawn(task)
        })
    }

    #[cfg(test)]
    fn start_with_spawner<F, R, S>(
        self: &Arc<Self>,
        thread_name: &str,
        initialize: F,
        repaint: R,
        spawn: S,
    ) -> bool
    where
        F: FnOnce() -> Result<AiRuntime, AiError> + Send + 'static,
        R: Fn() + Send + Sync + 'static,
        S: FnOnce(
            std::thread::Builder,
            Box<dyn FnOnce() + Send>,
        ) -> std::io::Result<std::thread::JoinHandle<()>>,
    {
        self.start_with_optional_repaint(thread_name, initialize, Some(Arc::new(repaint)), spawn)
    }

    fn start_with_optional_repaint<F, S>(
        self: &Arc<Self>,
        thread_name: &str,
        initialize: F,
        repaint: Option<Arc<dyn Fn() + Send + Sync>>,
        spawn: S,
    ) -> bool
    where
        F: FnOnce() -> Result<AiRuntime, AiError> + Send + 'static,
        S: FnOnce(
            std::thread::Builder,
            Box<dyn FnOnce() + Send>,
        ) -> std::io::Result<std::thread::JoinHandle<()>>,
    {
        {
            let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            // A foreground caller can install the first real callback even
            // when quiet initialization has already started.
            if let Some(repaint) = repaint {
                let _ = self.repaint.set(repaint);
            }
            if !matches!(*state, AiRuntimeInitState::Dormant) {
                return false;
            }
            *state = AiRuntimeInitState::Initializing;
        }
        self.changed.notify_all();
        super::idle_release::start(
            Arc::downgrade(self),
            self.trt_worker_lifecycle.ai_use_tracker(),
        );

        let owner = Arc::clone(self);
        let activity = self.diagnostic_activity();
        let task: Box<dyn FnOnce() + Send> = Box::new(move || {
            // Retained through init, terminal publication, and repaint; a spawn
            // failure drops the unexecuted closure and releases this lease.
            let _activity = activity;
            let memory = crate::perf::memory::span("ai_runtime_init");
            let created = std::panic::catch_unwind(std::panic::AssertUnwindSafe(initialize))
                .unwrap_or_else(|_| {
                    let error =
                        AiError::Ort("AI runtime initialization worker panicked".to_owned());
                    crate::logger::log(format!("[AI] Runtime init failed: {error}"));
                    Err(error)
                });
            owner.publish_terminal(created);
            drop(memory);
            if let Some(repaint) = owner.repaint.get() {
                repaint();
            }
        });
        let spawned = spawn(
            std::thread::Builder::new().name(thread_name.to_owned()),
            task,
        );
        if let Err(error) = spawned {
            let error = AiError::Io(error);
            crate::logger::log(format!("[AI] Runtime init worker spawn failed: {error}"));
            self.publish_terminal(Err(error));
            if let Some(repaint) = self.repaint.get() {
                repaint();
            }
        }
        true
    }

    fn publish_terminal(&self, created: Result<AiRuntime, AiError>) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if !matches!(*state, AiRuntimeInitState::Initializing) {
            return;
        }
        *state = match created {
            Ok(runtime) => AiRuntimeInitState::Ready(Arc::new(runtime)),
            Err(error) => AiRuntimeInitState::Failed(Arc::new(error)),
        };
        drop(state);
        self.changed.notify_all();
    }

    /// background request だけが使う cancel-aware terminal wait。
    ///
    /// Condvar は短い timeout で待ち、request 固有の cancel / generation を再確認する。
    /// process-global 初期化自体は request cancel では止めない。
    pub fn wait_terminal_while(&self, mut keep_waiting: impl FnMut() -> bool) -> AiRuntimeInitWait {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        loop {
            // A request cancellation is the consumer's terminal state even when it
            // races with process-global initialization publication.  In particular,
            // do not hand a newly ready runtime to a request that was already dropped.
            if !keep_waiting() {
                return AiRuntimeInitWait::Cancelled;
            }
            match &*state {
                AiRuntimeInitState::Ready(runtime) => {
                    return AiRuntimeInitWait::Ready(Arc::clone(runtime));
                }
                AiRuntimeInitState::Failed(error) => {
                    return AiRuntimeInitWait::Failed(Arc::clone(error));
                }
                AiRuntimeInitState::Dormant | AiRuntimeInitState::Initializing => {}
            }
            let waited = self
                .changed
                .wait_timeout(state, std::time::Duration::from_millis(50))
                .unwrap_or_else(|error| error.into_inner());
            state = waited.0;
        }
    }

    #[cfg(test)]
    pub(crate) fn fail_dormant_for_test(&self, message: &str) {
        let mut state = self.state.lock().unwrap();
        assert!(
            matches!(*state, AiRuntimeInitState::Dormant),
            "App fixture policy must be applied before AI runtime initialization"
        );
        *state = AiRuntimeInitState::Failed(Arc::new(AiError::Ort(message.to_owned())));
        drop(state);
        self.changed.notify_all();
    }

    /// Exercise fixture teardown without loading native DLLs or models.
    #[cfg(test)]
    pub(crate) fn start_for_test(
        self: &Arc<Self>,
        initialize: impl FnOnce() -> Result<AiRuntime, AiError> + Send + 'static,
    ) -> bool {
        self.start_with("ai-runtime-fixture-test", initialize, || {})
    }

    #[cfg(test)]
    pub(crate) fn start_quiet_for_test(
        self: &Arc<Self>,
        initialize: impl FnOnce() -> Result<AiRuntime, AiError> + Send + 'static,
    ) -> bool {
        self.start_with_optional_repaint(
            "idle-ai-runtime-fixture",
            initialize,
            None,
            |builder, task| builder.spawn(task),
        )
    }

    #[cfg(test)]
    pub(crate) fn failed_for_test(message: &str) -> Arc<Self> {
        let owner = Self::new();
        *owner.state.lock().unwrap() =
            AiRuntimeInitState::Failed(Arc::new(AiError::Ort(message.to_owned())));
        owner
    }

    #[cfg(test)]
    pub(crate) fn ready_for_test(runtime: Arc<AiRuntime>) -> Arc<Self> {
        let owner = Arc::new(Self {
            state: Mutex::new(AiRuntimeInitState::Dormant),
            changed: Condvar::new(),
            trt_worker_lifecycle: runtime.trt_worker_lifecycle.clone(),
            diagnostic_checkpoint: OnceLock::new(),
            repaint: OnceLock::new(),
        });
        *owner.state.lock().unwrap() = AiRuntimeInitState::Ready(runtime);
        owner
    }
}

// portable ビルドでは埋め込まず exe 隣の loose DLL を使う (native_assets 参照)。
#[cfg(not(feature = "portable"))]
static ORT_DLL_BYTES: &[u8] = include_bytes!("../../vendor/ort/onnxruntime.dll");
#[cfg(not(feature = "portable"))]
static ORT_PROVIDERS_SHARED_BYTES: &[u8] =
    include_bytes!("../../vendor/ort/onnxruntime_providers_shared.dll");
#[cfg(not(feature = "portable"))]
static DIRECTML_DLL_BYTES: &[u8] = include_bytes!("../../vendor/ort/DirectML.dll");

/// DirectML 版 ORT の読み込み前処理。CPU と TensorRT からの fallback も共有する。
/// DirectML は EP 登録時に遅延読み込みされるため、ORT と同じフォルダへ先に揃える。
fn prepare_directml_runtime_files(dir: &Path) -> Result<PathBuf, String> {
    #[cfg(feature = "portable")]
    {
        let _ = dir;
        let _ = crate::native_assets::bundled("onnxruntime_providers_shared.dll")?;
        let _ = crate::native_assets::bundled("DirectML.dll")?;
        crate::native_assets::bundled("onnxruntime.dll")
    }
    #[cfg(not(feature = "portable"))]
    {
        for (name, bytes) in [
            ("onnxruntime.dll", ORT_DLL_BYTES),
            (
                "onnxruntime_providers_shared.dll",
                ORT_PROVIDERS_SHARED_BYTES,
            ),
            ("DirectML.dll", DIRECTML_DLL_BYTES),
        ] {
            crate::data_dir::extract_embedded_file(&dir.join(name), bytes, name)
                .map_err(|e| format!("{name} extract: {e}"))?;
        }
        Ok(dir.join("onnxruntime.dll"))
    }
}

/// ort::init_from() の結果。プロセス内 1 回限りなので OnceLock で保持。
/// バックエンド切り替え時は再起動が必要。
static ORT_INIT: OnceLock<Result<InitializedOrt, String>> = OnceLock::new();

static ORT_DIAGNOSTIC_LOGGER: OnceLock<ort::logging::LoggerFunction> = OnceLock::new();

/// Development tools only: call before constructing the process's first runtime.
/// Bypass tracing filters so ORT provider placement/build diagnostics reach stderr.
#[cfg(feature = "dev-tools")]
pub fn enable_ort_verbose_logging() -> Result<(), AiError> {
    if ORT_INIT.get().is_some() {
        return Err(AiError::Ort(
            "Enable ORT logging before runtime initialization".into(),
        ));
    }
    ORT_DIAGNOSTIC_LOGGER.get_or_init(|| {
        Arc::new(|level, category, id, location, message| {
            use std::io::Write;
            // Never panic across ORT's C callback if the diagnostic sink closes.
            let _ = writeln!(
                std::io::stderr().lock(),
                "[ORT {level:?}] [{category}] [{id}] {location}: {message}"
            );
        })
    });
    Ok(())
}

/// ORT environment の共通生成口。製品・worker・開発ツール・テストとも
/// telemetry を明示的に無効化し、Microsoft ビルドの既定値に依存しない。
pub(super) fn build_ort_environment(
    mut builder: ort::environment::EnvironmentBuilder,
) -> Result<ort::environment::Environment, ort::Error> {
    if let Some(logger) = ORT_DIAGNOSTIC_LOGGER.get() {
        builder = builder.with_logger(Arc::clone(logger));
    }
    if ORT_DIAGNOSTIC_LOGGER.get().is_none() {
        builder = builder.with_logger(ort_logging::logger());
    }
    let environment = builder.with_telemetry(false).build()?;
    if ORT_DIAGNOSTIC_LOGGER.get().is_some() {
        environment.set_log_level(ort::logging::LogLevel::Verbose);
    } else {
        environment.set_log_level(ort::logging::LogLevel::Warning);
    }
    Ok(environment)
}

/// Shared with development build summaries; the EP consumes these exact values.
pub const TRT_BUILDER_OPT_LEVEL: u8 = 3;
pub const TRT_FP16: bool = true;
pub const TRT_HW_COMPAT: bool = true;

/// rc.15 は環境を暗黙に保持しないため、DLL 選択と同じ process lifetime で所有する。
struct InitializedOrt {
    backend: ActiveBackend,
    environment: ort::environment::Environment,
}

/// 指定ディレクトリを Windows の DLL 検索パスの **先頭** に固定する。
///
/// `onnxruntime.dll` は CUDA/cuDNN/TensorRT EP DLL を内部 LoadLibraryW で
/// 芋づる式にロードする。それらの依存先 (`cudart64_*.dll`, `nvinfer.dll` 等) は
/// exe のあるディレクトリにないため、Windows のデフォルト DLL 検索パスでは
/// 見つからない。
///
/// 対策の組み合わせ:
///   1. `SetDllDirectoryW(dir)` — 全 LoadLibrary 呼び出しの最初に検索する
///      ディレクトリを置く (AddDllDirectory より強力で、フラグなし LoadLibrary も
///      対象になる)
///   2. PATH 環境変数の先頭追加 — 子プロセスや一部 API 用の保険
///   3. `onnxruntime_providers_shared.dll` の事前 LoadLibrary — フルパスで明示
///      ロードしておけば ORT 内部の LoadLibrary は「既にロード済み」として名前解決成功する
///      (CUDA / TensorRT の provider DLL は対象外。理由は下のコメント参照)
///
/// OnceLock 内から呼ばれるので副作用 (env::set_var) は 1 プロセス 1 回のみ。
fn prepend_dll_search_path(dir: &std::path::Path) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::LibraryLoader::{LoadLibraryW, SetDllDirectoryW};

        // (1) SetDllDirectoryW: 全 LoadLibrary 検索の先頭にこのディレクトリを置く
        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        if let Err(e) = SetDllDirectoryW(windows::core::PCWSTR(wide.as_ptr())) {
            crate::logger::log(format!(
                "[AI] SetDllDirectoryW({}) failed: {e:?}",
                dir.display()
            ));
        }

        // (3) provider bridge の実体である providers_shared.dll だけ事前にフルパスで
        //     ロードしておく。ORT 内部の LoadLibrary は "もう同名 DLL がロード済み" を
        //     見てこれを参照できる。
        //
        //     `onnxruntime_providers_cuda.dll` / `onnxruntime_providers_tensorrt.dll` は
        //     **ここに足さないこと**。これらは onnxruntime.dll が provider bridge を
        //     初期化した後にその手順で読ませる前提の DLL で、単独 LoadLibrary すると
        //     DllMain 内でアクセス違反を起こす。ローダが握って 0x8007045A
        //     (ERROR_DLL_INIT_FAILED) に変換するのでプロセスは生き延びるが、その裏で
        //     WER が走るため 1 本あたり数秒を捨てたうえ、Windows のイベントログには
        //     mimageviewer-core.exe のクラッシュとして記録が残る。2026-04 の PoC で
        //     3 手段を束にして入れたときの名残で、実際は (1) SetDllDirectoryW と
        //     (2) PATH 追加だけで TensorRT EP は動く (2026-08 に実測して除去)。
        let preload_targets = ["onnxruntime_providers_shared.dll"];
        for name in &preload_targets {
            let full = dir.join(name);
            if !full.exists() {
                continue;
            }
            let wide_full: Vec<u16> = full
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            match LoadLibraryW(windows::core::PCWSTR(wide_full.as_ptr())) {
                Ok(_) => {
                    crate::logger::log(format!("[AI] preloaded {}", full.display()));
                }
                Err(e) => {
                    crate::logger::log(format!("[AI] preload {} failed: {e:?}", full.display()));
                }
            }
        }
    }

    // (2) PATH の先頭に追加
    let dir_str = dir.to_string_lossy();
    let new_path = match std::env::var_os("PATH") {
        Some(existing) => {
            let mut s = std::ffi::OsString::from(dir_str.as_ref());
            s.push(";");
            s.push(&existing);
            s
        }
        None => std::ffi::OsString::from(dir_str.as_ref()),
    };
    // Safety: 単一スレッドから OnceLock 内 1 回のみ呼ばれる。
    unsafe {
        std::env::set_var("PATH", new_path);
    }
    crate::logger::log(format!(
        "[AI] DLL 検索パスに追加 (SetDllDirectory + PATH + preload): {}",
        dir.display()
    ));
}

/// 解決済みバックエンド情報。
/// `requested` はユーザーが選んだもの、`effective` は実際に init できたもの。
/// pack 不在等で TRT が選択不可だった場合 `effective != requested` になる。
#[derive(Debug, Clone)]
pub struct ActiveBackend {
    pub requested: AiBackend,
    pub effective: AiBackend,
    pub dll_path: PathBuf,
    /// requested != effective のときフォールバック理由を記録 (UI 通知用)。
    pub fallback_reason: Option<String>,
}

/// onnxruntime.dll を初期化する。プロセス内 1 回のみ実行 (OnceLock)。
///
/// `requested` がユーザー選択バックエンド。TensorRt が選択されたが pack 不在/破損なら
/// DirectMl にフォールバック。CPU は DirectML 版 DLL のままセッション側で EP 登録なし
/// にする (CPU EP は両方の ORT DLL に内蔵)。
fn ensure_ort_initialized(requested: AiBackend) -> Result<&'static InitializedOrt, AiError> {
    let result = ORT_INIT.get_or_init(|| -> Result<InitializedOrt, String> {
        let dir = crate::data_dir::get();
        std::fs::create_dir_all(&dir).map_err(|e| format!("data_dir create failed: {e}"))?;
        let mut trt_fallback_reason = None;

        // TensorRt 要求時は pack 検証を試みる
        if requested == AiBackend::TensorRt {
            if super::tensorrt_pack::is_pack_installed() {
                let pack_dir = super::tensorrt_pack::pack_dir();
                let pack_dll = super::tensorrt_pack::pack_ort_dll_path();

                // CUDA / cuDNN / TensorRT の依存 DLL は onnxruntime.dll が
                // 内部から芋づる式にロードする。Windows のデフォルト DLL 検索パスは
                // exe のあるディレクトリなので、TRT pack ディレクトリを明示的に
                // 検索パスに追加する必要がある (PATH 先頭への prepend が一番確実)。
                prepend_dll_search_path(&pack_dir);

                match ort::init_from(&pack_dll) {
                    Ok(env_builder) => {
                        // init_from 成功後は DLL が固定済み。環境生成の失敗は再試行しない。
                        let environment = build_ort_environment(env_builder)
                            .map_err(|e| format!("TensorRT pack の ORT environment build: {e}"))?;
                        crate::logger::log(format!(
                            "[AI] ORT initialized with TensorRT pack: {}",
                            pack_dll.display()
                        ));
                        return Ok(InitializedOrt {
                            backend: ActiveBackend {
                                requested: AiBackend::TensorRt,
                                effective: AiBackend::TensorRt,
                                dll_path: pack_dll,
                                fallback_reason: None,
                            },
                            environment,
                        });
                    }
                    Err(e) => {
                        let reason = format!("TensorRT pack の ort::init_from に失敗: {e}");
                        crate::logger::log(format!("[AI] {reason} — DirectML にフォールバック"));
                        trt_fallback_reason = Some(reason);
                        // 下に落ちて DirectML 経路で初期化
                    }
                }
            } else {
                let reason = "TensorRT pack が未インストールです".to_owned();
                crate::logger::log(format!(
                    "[AI] TensorRT バックエンドが要求されたが {reason} — DirectML にフォールバック"
                ));
                trt_fallback_reason = Some(reason);
            }
        }

        // DirectML 経路 (デフォルト or TensorRt フォールバック or Cpu)
        let dll_path = prepare_directml_runtime_files(&dir)?;

        let environment = build_ort_environment(
            ort::init_from(&dll_path).map_err(|e| format!("ort::init_from: {e}"))?,
        )
        .map_err(|e| format!("ORT environment build: {e}"))?;

        let fallback_reason = if requested == AiBackend::TensorRt {
            Some(trt_fallback_reason.unwrap_or_else(|| {
                "TensorRT pack が利用できないため DirectML を使用しています".to_string()
            }))
        } else {
            None
        };
        let effective = match requested {
            AiBackend::TensorRt => AiBackend::DirectMl, // フォールバック
            other => other,
        };
        Ok(InitializedOrt {
            backend: ActiveBackend {
                requested,
                effective,
                dll_path,
                fallback_reason,
            },
            environment,
        })
    });
    match result {
        Ok(initialized) => Ok(initialized),
        Err(e) => Err(AiError::Ort(e.clone())),
    }
}

/// Worker-only environment access for Sana's independently owned sessions.
/// Uses the same process initialization; no ModelSessions/LRU entry is created.
pub(crate) fn sana_ort_environment() -> Result<&'static ort::environment::Environment, AiError> {
    Ok(&ensure_ort_initialized(AiBackend::DirectMl)?.environment)
}

/// Canonical file identity, read only on workers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExternalModelKey {
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
    pub(crate) modified: SystemTime,
}

impl ExternalModelKey {
    pub(crate) fn read(path: &Path) -> Result<Self, AiError> {
        let path = std::fs::canonicalize(path)?;
        let metadata = std::fs::metadata(&path)?;
        Ok(Self {
            path,
            size: metadata.len(),
            modified: metadata.modified()?,
        })
    }
}

/// Worker-only catalog inspection. This temporary CPU session never enters the
/// external inference cache and does not register GPU providers.
pub(crate) fn temporary_detector_catalog_session(path: &Path) -> Result<Session, AiError> {
    let initialized = ensure_ort_initialized(AiBackend::Cpu)?;
    Session::builder(&initialized.environment)
        .map_err(|e| AiError::ort_status(&e, format!("catalog session builder: {e}")))?
        .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Disable)
        .map_err(|e| AiError::ort_status(&e, format!("catalog optimization: {e}")))?
        .with_intra_threads(4)
        .map_err(|e| AiError::ort_status(&e, format!("catalog threads: {e}")))?
        .commit_from_file(path)
        .map_err(|e| AiError::ort_status(&e, format!("catalog load {}: {e}", path.display())))
}

/// Registration-only inspection. ONNX format is explicit so an ORT-format payload
/// cannot bypass the protobuf compatibility inspection performed by the registry.
pub(crate) fn temporary_user_upscale_session(path: &Path) -> Result<Session, AiError> {
    let initialized = ensure_ort_initialized(AiBackend::Cpu)?;
    Session::builder(&initialized.environment)
        .map_err(|e| AiError::ort_status(&e, format!("user upscale session builder: {e}")))?
        .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Disable)
        .map_err(|e| AiError::ort_status(&e, format!("user upscale optimization: {e}")))?
        .with_config_entry("session.load_model_format", "ONNX")
        .map_err(|e| AiError::ort_status(&e, format!("user upscale format: {e}")))?
        .with_intra_threads(4)
        .map_err(|e| AiError::ort_status(&e, format!("user upscale threads: {e}")))?
        .commit_from_file(path)
        .map_err(|e| AiError::ort_status(&e, format!("user upscale load {}: {e}", path.display())))
}

/// FIFO by load time, capped at two even during construction.
/// Cache hits do not change load order. Eviction drops the oldest session.
struct ExternalModelCache<T> {
    seen_epoch: u64,
    entries: VecDeque<(ExternalModelKey, T)>,
}

impl<T> ExternalModelCache<T> {
    fn new() -> Self {
        Self {
            seen_epoch: 0,
            entries: VecDeque::new(),
        }
    }

    fn release_idle(&mut self, tracker: &super::idle_release::AiUseTracker) -> usize {
        if !tracker.still_idle() {
            return 0;
        }
        let count = self.entries.len();
        self.entries.clear();
        count
    }

    fn sync(&mut self, current: u64) {
        if self.seen_epoch != current {
            self.entries.clear();
            self.seen_epoch = current;
        }
    }

    #[cfg(any(test, feature = "dev-tools"))]
    fn remove_path_for_bench(&mut self, canonical_path: &Path) {
        self.remove_path(canonical_path);
    }

    fn remove_path(&mut self, path: &Path) {
        // Identity changes can leave multiple versions of this path in FIFO.
        // Keep every other model, including its original load order.
        self.entries.retain(|(key, _)| key.path != path);
    }

    fn get_or_load<E>(
        &mut self,
        key: ExternalModelKey,
        load: impl FnOnce() -> Result<T, E>,
    ) -> Result<&mut T, E> {
        if let Some(index) = self.entries.iter().position(|(cached, _)| cached == &key) {
            return Ok(&mut self.entries[index].1);
        }
        if self.entries.len() == 2 {
            self.entries.pop_front();
        }
        let value = load()?;
        self.entries.push_back((key, value));
        Ok(&mut self.entries.back_mut().unwrap().1)
    }
}

/// Ends before the inference callback; early errors still describe preparation.
struct ExternalSessionPreparePerf {
    trace_label: &'static str,
    cache: &'static str,
    start: Option<Instant>,
}

impl ExternalSessionPreparePerf {
    fn new(trace_label: &'static str) -> Self {
        Self {
            trace_label,
            cache: "key_failed",
            start: crate::perf::is_enabled().then(Instant::now),
        }
    }
}

impl Drop for ExternalSessionPreparePerf {
    fn drop(&mut self) {
        if let Some(start) = self.start {
            crate::perf::event(
                "ai",
                "external_session_prepare",
                None,
                0,
                &[
                    ("trace_label", self.trace_label.into()),
                    ("cache", self.cache.into()),
                    ("ms", (start.elapsed().as_secs_f64() * 1000.0).into()),
                ],
            );
        }
    }
}

/// The provider fact needed by the DXGI monitor, captured when this particular
/// session is successfully created. Non-DML chains include CPU and TensorRT /
/// CUDA (including their CPU fallback); this is not per-node placement data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionExecutionProviders {
    DirectMl,
    WithoutDirectMl,
}

impl SessionExecutionProviders {
    pub(crate) fn from_registered_backend(backend: AiBackend) -> Self {
        match backend {
            AiBackend::DirectMl => Self::DirectMl,
            AiBackend::Cpu | AiBackend::TensorRt => Self::WithoutDirectMl,
        }
    }
}

static NEXT_SESSION_SERIAL: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug)]
pub(crate) struct SessionIdentity {
    pub serial: u64,
    pub runs: u64,
    pub registration_target: directml::RegistrationRoute,
}

impl SessionIdentity {
    fn new(registration_target: directml::RegistrationRoute) -> Self {
        Self {
            serial: NEXT_SESSION_SERIAL.fetch_add(1, Ordering::Relaxed),
            runs: 0,
            registration_target,
        }
    }

    fn begin_run(&mut self) -> Self {
        self.runs += 1;
        *self
    }
}

struct ModelSession {
    session: Session,
    identity: SessionIdentity,
    providers: SessionExecutionProviders,
    // Read once with session construction; never maintained in a separate cache.
    input_element_type: Option<ort::value::TensorElementType>,
}

impl ModelSession {
    fn new(session: Session, providers: SessionExecutionProviders) -> Self {
        Self::with_target(session, providers, directml::RegistrationRoute::None)
    }

    fn with_target(
        session: Session,
        providers: SessionExecutionProviders,
        target: directml::RegistrationRoute,
    ) -> Self {
        let input_element_type = session
            .inputs()
            .first()
            .and_then(|input| match input.dtype() {
                ort::value::ValueType::Tensor { ty, .. } => Some(*ty),
                _ => None,
            });
        Self {
            session,
            identity: SessionIdentity::new(target),
            providers,
            input_element_type,
        }
    }
}

/// A request pin; a weak cache reference avoids extending runtime/session lifetime.
/// Drop only after returning from any session callback (the same mutex is used).
#[must_use = "retain the model lease until the request finishes"]
pub struct ModelLease {
    epoch: u64,
    sessions: Weak<Mutex<ModelSessions<ModelSession>>>,
    kind: UpscaleModelRef,
    _ai_use: super::idle_release::AiUse,
}

impl Drop for ModelLease {
    fn drop(&mut self) {
        if let Some(sessions) = self.sessions.upgrade() {
            let mut sessions = sessions.lock().unwrap_or_else(|error| error.into_inner());
            sessions.release_epoch(self.kind, self.epoch);
        }
    }
}

/// ONNX Runtime ラッパー。
/// アプリ全体で 1 つだけ作成し、`Arc<AiRuntime>` で共有する。
///
/// ## Phase 3 アーキテクチャ
///
/// メインプロセスは **常に DirectML** で初期化される (`backend.effective` は
/// 常に `DirectMl` または `Cpu`)。TensorRT 対象の推論は process 共通の typed
/// lifecycle owner から request 単位の worker route を取得する。これにより:
///
/// - バックエンド切り替えでアプリ再起動が不要
/// - TRT で動かないモデル (MI-GAN など) は DirectML で動かせる
/// - TRT クラッシュで GUI 全体が落ちない
pub struct AiRuntime {
    device_epoch: AtomicU64,
    /// ModelKind → Session のキャッシュ (DirectML ローカルセッション)。
    /// Session::run() は &mut self なので Mutex が必要。
    sessions: Arc<Mutex<ModelSessions<ModelSession>>>,
    external_sessions: Mutex<ExternalModelCache<Session>>,
    /// Covers one matte session creation, inference and destruction. Never used by the UI.
    subject_matte_lock: Mutex<()>,
    /// 現プロセスで実際にロードされたバックエンド情報。
    backend: ActiveBackend,
    /// GUI process で共有する TensorRT child-process lifecycle。pool、retry、notice、
    /// backend/pack revision はこの owner の排他 state だけが所有する。
    trt_worker_lifecycle: Arc<super::trt_worker_lifecycle::TrtWorkerLifecycleOwner>,
}

impl Drop for AiRuntimeInitOwner {
    fn drop(&mut self) {
        self.trt_worker_lifecycle.ai_use_tracker().wake();
    }
}

impl AiRuntime {
    #[cfg(test)]
    pub(crate) fn release_unpinned_for_test(&self) -> Vec<UpscaleModelRef> {
        self.lock_sessions().release_unpinned()
    }

    pub(super) fn release_idle_resources(&self) -> (Vec<UpscaleModelRef>, usize) {
        let tracker = self.trt_worker_lifecycle.ai_use_tracker();
        let models = {
            let mut sessions = self.lock_sessions();
            if !tracker.still_idle() {
                return (Vec::new(), 0);
            }
            sessions.release_unpinned()
        };
        let mut external = self.lock_external_sessions();
        let count = external.release_idle(&tracker);
        (models, count)
    }

    fn lock_sessions(&self) -> MutexGuard<'_, ModelSessions<ModelSession>> {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.sync(self.device_epoch.load(Ordering::Acquire));
        sessions
    }

    fn lock_external_sessions(&self) -> MutexGuard<'_, ExternalModelCache<Session>> {
        let mut sessions = self.external_sessions.lock().unwrap();
        sessions.sync(self.device_epoch.load(Ordering::Acquire));
        sessions
    }

    /// Called while the observing session store is still locked. No other lock is taken.
    pub(crate) fn note_inference_failure(&self, error: &AiError) -> bool {
        if !super::inference_lost_device(error) {
            return false;
        }
        let epoch = self.device_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        crate::logger::log(format!(
            "[AI] device lost during inference (epoch {epoch}): {error}"
        ));
        true
    }

    /// Never nest store locks; preserve sessions already created in the current epoch.
    fn sync_all_stores(&self) {
        drop(self.lock_sessions());
        drop(self.lock_external_sessions());
    }

    fn finish_inference<R>(&self, result: &Result<R, AiError>) {
        if let Err(error) = result {
            self.note_inference_failure(error);
        }
    }

    /// SubjectMatte never enters the shared cache. Worker-only: the private
    /// matte lock covers creation, inference and destruction, independently of
    /// ordinary sessions. The callback must return owned data, not session borrows.
    pub fn run_transient_session<R>(
        &self,
        kind: ModelKind,
        model_path: &Path,
        cancel: &AtomicBool,
        infer: impl FnOnce(&mut Session) -> Result<R, AiError>,
    ) -> Result<R, AiError> {
        self.run_transient_session_with(
            kind,
            cancel,
            || self.create_model_session(kind, model_path, false),
            |model| infer(&mut model.session),
        )
    }

    fn run_transient_session_with<S, R>(
        &self,
        kind: ModelKind,
        cancel: &AtomicBool,
        create: impl FnOnce() -> Result<S, AiError>,
        infer: impl FnOnce(&mut S) -> Result<R, AiError>,
    ) -> Result<R, AiError> {
        let _ai_use = self.trt_worker_lifecycle.ai_use_tracker().begin();
        if kind != ModelKind::SubjectMatte {
            return Err(AiError::ImageProcessing(
                "Only SubjectMatte supports transient sessions".into(),
            ));
        }
        let _guard = self
            .subject_matte_lock
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        // Cancellation may have arrived while waiting behind another context.
        if cancel.load(Ordering::Acquire) {
            return Err(AiError::Cancelled);
        }
        let epoch = self.device_epoch.load(Ordering::Acquire);
        let mut session = create()?;
        if self.device_epoch.load(Ordering::Acquire) != epoch {
            drop(session);
            drop(_guard);
            self.sync_all_stores();
            return Err(AiError::SessionDiscardedAfterDeviceLoss);
        }
        let result = infer(&mut session);
        self.finish_inference(&result);
        drop(session); // Must finish destruction before releasing the matte lock.
        drop(_guard);
        if self.device_epoch.load(Ordering::Acquire) != epoch {
            self.sync_all_stores();
        }
        result
    }

    fn require_shared_model(kind: impl Into<UpscaleModelRef>) -> Result<(), AiError> {
        let kind: UpscaleModelRef = kind.into();
        if kind == UpscaleModelRef::Builtin(ModelKind::SubjectMatte) {
            Err(AiError::ImageProcessing(
                "SubjectMatte requires run_transient_session".into(),
            ))
        } else {
            Ok(())
        }
    }

    /// Changes policy only. Destruction remains on acquire/release worker paths.
    pub fn set_upscale_resident_limit(&self, limit: u32) {
        self.trt_worker_lifecycle.set_upscale_resident_limit(limit);
    }

    pub fn upscale_resident_limit(&self) -> u32 {
        self.trt_worker_lifecycle.upscale_resident_limit()
    }

    /// Empty test fixture: no ORT environment, DLL, device, or model is loaded.
    #[cfg(test)]
    pub(crate) fn empty_for_test() -> Self {
        Self::empty_with_lifecycle_for_test(
            super::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new(),
        )
    }

    #[cfg(test)]
    pub(crate) fn empty_with_lifecycle_for_test(
        trt_worker_lifecycle: Arc<super::trt_worker_lifecycle::TrtWorkerLifecycleOwner>,
    ) -> Self {
        Self {
            sessions: Arc::new(Mutex::new(ModelSessions::with_upscale_resident_limit(
                trt_worker_lifecycle.upscale_resident_limit_source(),
            ))),
            device_epoch: AtomicU64::new(0),
            external_sessions: Mutex::new(ExternalModelCache::new()),
            subject_matte_lock: Mutex::new(()),
            backend: ActiveBackend {
                requested: AiBackend::DirectMl,
                effective: AiBackend::DirectMl,
                dll_path: PathBuf::from("fake-onnxruntime.dll"),
                fallback_reason: None,
            },
            trt_worker_lifecycle,
        }
    }

    /// Attached lifecycle fixture with no ORT environment, GPU, worker process, or model.
    #[cfg(test)]
    pub(crate) fn attached_trt_for_test() -> Self {
        let mut runtime = Self::empty_with_lifecycle_for_test(
            super::trt_worker_lifecycle::TrtWorkerLifecycleOwner::attached_for_route_test(),
        );
        runtime.backend.requested = AiBackend::TensorRt;
        runtime.backend.effective = AiBackend::TensorRt;
        runtime
    }

    /// Observe real handler/queue routing while replacing only native tile work.
    #[cfg(test)]
    pub(crate) fn observed_trt_for_test() -> (
        Self,
        Arc<Mutex<Vec<super::trt_model_source::TrtModelSource>>>,
    ) {
        let (owner, sources) =
            super::trt_worker_lifecycle::TrtWorkerLifecycleOwner::observed_upscale_for_test();
        let mut runtime = Self::empty_with_lifecycle_for_test(owner);
        runtime.backend.requested = AiBackend::TensorRt;
        runtime.backend.effective = AiBackend::TensorRt;
        (runtime, sources)
    }

    #[cfg(test)]
    pub(crate) fn insert_session_for_test(
        &self,
        kind: impl Into<UpscaleModelRef>,
        providers: SessionExecutionProviders,
        session: Session,
    ) {
        let kind: UpscaleModelRef = kind.into();
        Self::require_shared_model(kind).expect("test fixtures must use the correct session owner");
        let mut sessions = self.lock_sessions();
        sessions
            .acquire_with(kind, || {
                Ok::<_, AiError>(ModelSession::new(session, providers))
            })
            .unwrap();
        sessions.release(kind);
    }

    /// CPU runtime supplied by an isolated test's directly loaded vendor ORT.
    /// Reuse the production cache entry construction without touching data_dir,
    /// DLL extraction or ORT_INIT. The caller must describe its session's EPs.
    #[cfg(test)]
    pub(crate) fn cpu_with_session_for_test(
        kind: impl Into<UpscaleModelRef>,
        providers: SessionExecutionProviders,
        session: Session,
    ) -> Self {
        let mut runtime = Self::empty_for_test();
        runtime.backend.requested = AiBackend::Cpu;
        runtime.backend.effective = AiBackend::Cpu;
        runtime.insert_session_for_test(kind, providers, session);
        runtime
    }

    /// 新しい AiRuntime を作成する (DirectML バックエンド、互換 API)。
    ///
    /// テスト・ベンチなど独立process用のショートハンド。GUI process は
    /// `AiRuntimeInitOwner` だけが `new_with_backend` を呼ぶ。
    pub fn new() -> Result<Self, AiError> {
        Self::new_with_backend(AiBackend::DirectMl)
    }

    /// 指定バックエンドで新しい AiRuntime を作成する。
    ///
    /// 内部で `ort::init_from` を呼んで onnxruntime.dll を
    /// `%APPDATA%/mimageviewer/` (DirectML) または
    /// `%APPDATA%/mimageviewer/tensorrt/` (TensorRT pack) からロードする。
    /// OnceLock により最初の成功初期化を固定し、以降は同じ environment を返す。
    /// 異なる backend で 2 回呼ばれても初回の選択が固定される (ort::init_from の制約)。
    ///
    /// FP16 推論は TensorRT 利用時に常時 ON (画質劣化は知覚不能、1.5-2x 高速化)。
    /// FP32 比較が必要なデバッグ用途のため設定として外出ししない方針。
    pub fn new_with_backend(backend: AiBackend) -> Result<Self, AiError> {
        Self::new_with_backend_and_trt_lifecycle(
            backend,
            super::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new(),
        )
    }

    pub fn new_with_backend_and_worker_exe(
        backend: AiBackend,
        worker_exe: PathBuf,
    ) -> Result<Self, AiError> {
        Self::new_with_backend_and_trt_lifecycle(
            backend,
            super::trt_worker_lifecycle::TrtWorkerLifecycleOwner::new_for_diagnostic_worker(
                worker_exe,
            ),
        )
    }

    fn new_with_backend_and_trt_lifecycle(
        backend: AiBackend,
        trt_worker_lifecycle: Arc<super::trt_worker_lifecycle::TrtWorkerLifecycleOwner>,
    ) -> Result<Self, AiError> {
        let active = ensure_ort_initialized(backend)?;
        Ok(AiRuntime {
            sessions: Arc::new(Mutex::new(ModelSessions::with_upscale_resident_limit(
                trt_worker_lifecycle.upscale_resident_limit_source(),
            ))),
            device_epoch: AtomicU64::new(0),
            external_sessions: Mutex::new(ExternalModelCache::new()),
            subject_matte_lock: Mutex::new(()),
            backend: active.backend.clone(),
            trt_worker_lifecycle,
        })
    }

    /// 実際にロードされたバックエンドを返す。UI の表示や log 用。
    /// pack 不在で TRT が DirectML にフォールバックした場合は `effective == DirectMl`。
    #[allow(dead_code)]
    pub fn active_backend(&self) -> &ActiveBackend {
        &self.backend
    }

    pub fn trt_worker_lifecycle(
        &self,
    ) -> Arc<super::trt_worker_lifecycle::TrtWorkerLifecycleOwner> {
        Arc::clone(&self.trt_worker_lifecycle)
    }

    pub fn trt_worker_snapshot(&self) -> super::trt_worker_lifecycle::TrtWorkerSnapshot {
        self.trt_worker_lifecycle.snapshot()
    }

    pub fn trt_route_generation(
        &self,
        kind: ModelKind,
        source: Option<&super::trt_model_source::TrtModelSource>,
    ) -> super::trt_worker_lifecycle::TrtRouteGeneration {
        self.trt_worker_lifecycle.route_generation(kind, source)
    }

    pub fn trt_route_or_begin(
        &self,
        kind: ModelKind,
        source: Option<&super::trt_model_source::TrtModelSource>,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<super::trt_worker_lifecycle::TrtInferenceRoute, AiError> {
        self.trt_worker_lifecycle
            .request_route(kind, source, cancel)
    }

    /// 指定モデルのセッションがロード済みか確認する。
    pub fn is_loaded(&self, kind: impl Into<UpscaleModelRef>) -> bool {
        let kind: UpscaleModelRef = kind.into();
        let wait = crate::perf::close_nav::Wait::new(
            crate::perf::close_nav::WaitSite::AiSessions,
            "is_loaded",
        );
        let sessions = self.lock_sessions();
        wait.acquired();
        sessions.contains_key(&kind)
    }

    /// Explicit in-process TensorRT diagnostic/build session. Normal acquisition
    /// retains MangaJaNai's DirectML route. Unload an existing kind before use:
    /// a kind-only cache hit must never silently reuse a different provider/path.
    pub fn acquire_model_with_trt_engine_dir(
        &self,
        kind: ModelKind,
        model_path: &Path,
        engine_dir: &Path,
    ) -> Result<ModelLease, AiError> {
        let ai_use = self.trt_worker_lifecycle.ai_use_tracker().begin();
        Self::require_shared_model(kind)?;
        if self.backend.effective != AiBackend::TensorRt {
            return Err(AiError::Ort(
                "Explicit TRT engine directory requires an effective TensorRT backend".into(),
            ));
        }
        let mut sessions = self.lock_sessions();
        if sessions.contains_key(&kind) {
            return Err(AiError::Ort(format!(
                "Unload {kind:?} before selecting an explicit TRT engine directory"
            )));
        }
        self.acquire_model_locked(&mut sessions, kind, ai_use, || {
            std::fs::create_dir_all(engine_dir).map_err(AiError::Io)?;
            self.create_session_with_providers(model_path, |builder| {
                self.register_tensorrt_eps_with_cache_dir(builder, kind, engine_dir)
            })
            .map(|session| {
                ModelSession::new(
                    session,
                    SessionExecutionProviders::from_registered_backend(AiBackend::TensorRt),
                )
            })
        })
    }

    /// Acquire before the first tile and retain through blend/finalization.
    /// Never drop a lease from inside with_session/with_typed_session.
    pub fn acquire_model(
        &self,
        kind: impl Into<UpscaleModelRef>,
        model_path: &Path,
    ) -> Result<ModelLease, AiError> {
        let kind: UpscaleModelRef = kind.into();
        self.acquire_model_with(kind, || self.create_model_session(kind, model_path, false))
    }

    fn acquire_model_with(
        &self,
        kind: impl Into<UpscaleModelRef>,
        create: impl FnOnce() -> Result<ModelSession, AiError>,
    ) -> Result<ModelLease, AiError> {
        let kind: UpscaleModelRef = kind.into();
        let ai_use = self.trt_worker_lifecycle.ai_use_tracker().begin();
        Self::require_shared_model(kind)?;
        let wait = crate::perf::close_nav::Wait::new(
            crate::perf::close_nav::WaitSite::AiSessions,
            "acquire_model",
        );
        let mut sessions = self.lock_sessions();
        wait.acquired();
        self.acquire_model_locked(&mut sessions, kind, ai_use, create)
    }

    fn acquire_model_locked(
        &self,
        sessions: &mut ModelSessions<ModelSession>,
        kind: impl Into<UpscaleModelRef>,
        ai_use: super::idle_release::AiUse,
        create: impl FnOnce() -> Result<ModelSession, AiError>,
    ) -> Result<ModelLease, AiError> {
        let kind: UpscaleModelRef = kind.into();
        Self::require_shared_model(kind)?;
        sessions.acquire_with(kind, create)?;
        let current = self.device_epoch.load(Ordering::Acquire);
        if sessions.seen_epoch != current {
            sessions.sync(current);
            return Err(AiError::SessionDiscardedAfterDeviceLoss);
        }
        Ok(ModelLease {
            epoch: sessions.seen_epoch,
            sessions: Arc::downgrade(&self.sessions),
            kind,
            _ai_use: ai_use,
        })
    }

    /// Worker commands are serialized; pin the loaded session for one infer command.
    pub(crate) fn acquire_loaded_model(&self, kind: ModelKind) -> Result<ModelLease, AiError> {
        let ai_use = self.trt_worker_lifecycle.ai_use_tracker().begin();
        Self::require_shared_model(kind)?;
        let mut sessions = self.lock_sessions();
        if !sessions.contains_key(&kind) {
            return Err(AiError::ModelNotFound(kind));
        }
        self.acquire_model_locked(&mut sessions, kind, ai_use, || {
            Err(AiError::ModelNotFound(kind))
        })
    }

    #[cfg(test)]
    pub(crate) fn acquire_model_with_for_test(
        &self,
        kind: impl Into<UpscaleModelRef>,
        providers: SessionExecutionProviders,
        create: impl FnOnce() -> Result<Session, AiError>,
    ) -> Result<ModelLease, AiError> {
        let kind: UpscaleModelRef = kind.into();
        // Fixtures register CPU or DirectML independently of the runtime's
        // default backend. Provider provenance is mandatory at every call site.
        self.acquire_model_with(kind, || {
            create().map(|session| ModelSession::new(session, providers))
        })
    }

    #[cfg(test)]
    pub(crate) fn model_lease_count_for_test(&self, kind: impl Into<UpscaleModelRef>) -> usize {
        let kind: UpscaleModelRef = kind.into();
        // Panic-unwind tests inspect the released pin after lease Drop recovers
        // the poisoned mutex. Production entries still fail on poison.
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        sessions.sync(self.device_epoch.load(Ordering::Acquire));
        sessions.lease_count(kind)
    }

    /// Observe cleanup itself; taking this snapshot must never synchronize stores.
    #[cfg(test)]
    pub(crate) fn store_epochs_and_counts_for_test(&self) -> ((u64, usize), (u64, usize)) {
        let shared = {
            let sessions = self.sessions.lock().unwrap();
            (sessions.seen_epoch, sessions.len_for_test())
        };
        let external = {
            let sessions = self.external_sessions.lock().unwrap();
            (sessions.seen_epoch, sessions.entries.len())
        };
        (shared, external)
    }

    fn create_model_session(
        &self,
        kind: impl Into<UpscaleModelRef>,
        model_path: &Path,
        force_cpu: bool,
    ) -> Result<ModelSession, AiError> {
        let kind: UpscaleModelRef = kind.into();
        let backend_label = if force_cpu {
            "CPU (forced)"
        } else {
            match self.backend.effective {
                AiBackend::DirectMl => "DirectML",
                AiBackend::TensorRt => "TensorRT",
                AiBackend::Cpu => "CPU",
            }
        };
        crate::logger::log(format!(
            "[AI] Loading model {:?} from {} ({})",
            kind,
            model_path.display(),
            backend_label
        ));

        let (session, providers, target) =
            self.create_session(model_path, force_cpu, kind.builtin())?;

        crate::logger::log(format!("[AI] Model {:?} loaded successfully", kind));
        Ok(ModelSession::with_target(session, providers, target))
    }

    /// Share optimization, provider registration and loading with fixed models.
    /// External models (kind = None) never register TensorRT.
    fn create_session(
        &self,
        model_path: &Path,
        force_cpu: bool,
        kind: Option<ModelKind>,
    ) -> Result<
        (
            Session,
            SessionExecutionProviders,
            directml::RegistrationRoute,
        ),
        AiError,
    > {
        let initialized = ensure_ort_initialized(self.backend.effective)?;
        let use_directml = !force_cpu
            && match self.backend.effective {
                AiBackend::DirectMl => true,
                AiBackend::TensorRt => kind.is_none_or(ModelKind::is_mangajanai),
                AiBackend::Cpu => false,
            };
        if use_directml || force_cpu || self.backend.effective == AiBackend::Cpu {
            return directml::create_session(&initialized.environment, model_path, use_directml);
        }
        self.create_session_with_providers(model_path, |builder| match kind {
            Some(kind) => self.register_tensorrt_eps(builder, kind),
            None => builder,
        })
        .map(|session| {
            (
                session,
                SessionExecutionProviders::from_registered_backend(AiBackend::TensorRt),
                directml::RegistrationRoute::None,
            )
        })
    }

    fn create_session_with_providers(
        &self,
        model_path: &Path,
        register: impl FnOnce(
            ort::session::builder::SessionBuilder,
        ) -> ort::session::builder::SessionBuilder,
    ) -> Result<Session, AiError> {
        let initialized = ensure_ort_initialized(self.backend.effective)?;
        let builder = directml::session_builder(&initialized.environment)?;
        let mut builder = register(builder);
        builder.commit_from_file(model_path).map_err(|e| {
            AiError::ort_status(&e, format!("Failed to load {}: {e}", model_path.display()))
        })
    }

    /// Load/cache an external model and run under its independent session lock.
    /// Canonicalization, file size/mtime queries and loading perform synchronous I/O.
    /// Worker-only API: never call this from the UI thread.
    pub fn with_external_session<F, R>(&self, path: &Path, f: F) -> Result<R, AiError>
    where
        F: FnOnce(&mut Session) -> Result<R, AiError>,
    {
        self.with_external_session_traced(path, "unspecified", f)
    }

    /// Release just this external model after a job has actually ended.
    /// Worker-only: canonicalization and session destruction may block. The
    /// independent cache mutex waits for any in-flight inference to return.
    pub(crate) fn release_external_session(&self, path: &Path) -> Result<(), AiError> {
        let path = std::fs::canonicalize(path)?;
        self.lock_external_sessions().remove_path(&path);
        Ok(())
    }

    /// Worker-only external session API with an opaque perf correlation label.
    /// Preparation includes file identity and lock wait, but excludes `f`.
    pub fn with_external_session_traced<F, R>(
        &self,
        path: &Path,
        trace_label: &'static str,
        f: F,
    ) -> Result<R, AiError>
    where
        F: FnOnce(&mut Session) -> Result<R, AiError>,
    {
        let _ai_use = self.trt_worker_lifecycle.ai_use_tracker().begin();
        let prepare = ExternalSessionPreparePerf::new(trace_label);
        let key = ExternalModelKey::read(path)?;
        let model_path = key.path.clone();
        self.with_external_session_prepared(
            key,
            prepare,
            |prepare| {
                prepare.cache = "load_failed";
                let backend = match self.backend.effective {
                    AiBackend::DirectMl | AiBackend::TensorRt => "DirectML",
                    AiBackend::Cpu => "CPU",
                };
                crate::logger::log(format!(
                    "[AI] Loading external model from {} ({})",
                    model_path.display(),
                    backend
                ));
                let (session, _, _) = self.create_session(&model_path, false, None)?;
                prepare.cache = "loaded";
                Ok::<_, AiError>(session)
            },
            f,
        )
    }

    fn with_external_session_prepared<F, R>(
        &self,
        key: ExternalModelKey,
        mut prepare: ExternalSessionPreparePerf,
        create: impl FnOnce(&mut ExternalSessionPreparePerf) -> Result<Session, AiError>,
        f: F,
    ) -> Result<R, AiError>
    where
        F: FnOnce(&mut Session) -> Result<R, AiError>,
    {
        prepare.cache = "lock_failed";
        let mut sessions = self.lock_external_sessions();
        prepare.cache = "hit";
        let session_epoch = sessions.seen_epoch;
        let session = sessions.get_or_load(key, || create(&mut prepare))?;
        drop(prepare);
        let epoch = self.device_epoch.load(Ordering::Acquire);
        if session_epoch != epoch {
            sessions.sync(epoch);
            drop(sessions);
            self.sync_all_stores();
            return Err(AiError::SessionDiscardedAfterDeviceLoss);
        }
        let result = f(session);
        self.finish_inference(&result);
        drop(sessions);
        if self.device_epoch.load(Ordering::Acquire) != epoch {
            self.sync_all_stores();
        }
        result
    }

    /// TensorRT + CUDA EP を登録する。
    /// - エンジンキャッシュは `%APPDATA%/mimageviewer/tensorrt-engines/<model_kind>/` に
    ///   モデルごとに分ける (キャッシュ削除時にモデル単位で消せる)
    /// - FP16 は常時 ON
    /// - max_workspace_size は VRAM の 30% (上限 4 GiB) を割り当て
    /// - TRT EP が失敗した場合 CUDA EP がフォールバック、両方失敗で CPU
    fn register_tensorrt_eps(
        &self,
        builder: ort::session::builder::SessionBuilder,
        kind: ModelKind,
    ) -> ort::session::builder::SessionBuilder {
        let cache_dir = super::tensorrt_pack::engine_cache_dir().join(kind.as_str());
        self.register_tensorrt_eps_with_cache_dir(builder, kind, &cache_dir)
    }

    fn register_tensorrt_eps_with_cache_dir(
        &self,
        builder: ort::session::builder::SessionBuilder,
        kind: ModelKind,
        cache_dir: &Path,
    ) -> ort::session::builder::SessionBuilder {
        if let Err(e) = std::fs::create_dir_all(&cache_dir) {
            crate::logger::log(format!(
                "[AI] TRT engine cache dir create failed ({}): {} — そのまま続行",
                cache_dir.display(),
                e
            ));
        }

        // Workspace は VRAM 容量の 30%、上限 4 GiB。
        // サムネイル・通常デコード・補正と GPU メモリを共有するため取り過ぎない。
        const WORKSPACE_CAP_BYTES: usize = 4 * 1024 * 1024 * 1024; // 4 GiB
        let workspace_bytes = (crate::gpu_info::vram_cap_from_percent(30) as usize)
            .min(WORKSPACE_CAP_BYTES)
            .max(512 * 1024 * 1024); // 最低 512 MiB

        // builder optimization level 3 (デフォルト) で engine をビルドする。
        //
        // 当初 5 (最高) を採用していたが、Apr 28 のユーザー実測で:
        // - level 5: x4plus 1 個のコンパイルだけで 5 分超、全 6 モデルだと 30 分超
        // - level 3: 同モデル 60〜90 秒、全 6 モデルで 6〜10 分 (見積もり通り)
        // - 推論時間の差は anime6b 994ms → 951ms = 5% で、5+ 分のビルド待ちに
        //   見合わない (level 5 の理論値は +10-20% だが実測はずっと小さい)。
        //
        // 一般のビューワー利用では「初回セットアップを早く終わらせる」ほうが
        // 「runtime 推論が 5% 速い」より価値が高いと判断して 3 に固定。

        // FP16 推論は常時 ON。画質劣化は ESRGAN クラスのモデルでは知覚不能
        // (1 ピクセル平均 0.05-0.2/255、PSNR -0.05 dB 程度)、1.5-2x 高速化が
        // 効くため利点が大きい。FP32 比較が必要な場面のため設定 UI には出さない。

        // ハードウェア互換 (kAMPERE_PLUS) モードを常時 ON。
        // ORT の `trt_engine_hw_compatible=1` を立てると、生成 engine が sm80+
        // (Ampere/Ada/Hopper/Blackwell) 全 GPU で動作するようになる。これにより
        // mikage 機で 1 度 build した engine を全 RTX 30/40/50 ユーザーへ配布できる
        // (`nvinfer_builder_resource_*` を再配布せず済むため法的にクリーン)。
        //
        // 性能影響 (RTX 4090 実測 Apr 28):
        //   - wall time 増分: 平均 +5.4%、最大 +8.8%
        //   - session_run/tile: 平均 +8.8%、最大 +15.8% (anime6b)
        //   - DirectML 比では依然 1.8-4x 高速で、ユーザー体感差はほぼなし

        crate::logger::log(format!(
            "[AI] TRT EP options: cache_path={}, fp16={}, hw_compat={}, workspace={} MiB, builder_opt_level={}",
            cache_dir.display(),
            TRT_FP16,
            TRT_HW_COMPAT,
            workspace_bytes / (1024 * 1024),
            TRT_BUILDER_OPT_LEVEL
        ));

        let trt = ort::ep::TensorRT::default()
            .with_engine_cache(true)
            .with_engine_cache_path(cache_dir.to_string_lossy().to_string())
            .with_fp16(TRT_FP16)
            .with_max_workspace_size(workspace_bytes)
            .with_builder_optimization_level(TRT_BUILDER_OPT_LEVEL)
            .with_engine_hw_compatible(TRT_HW_COMPAT)
            .build();
        let cuda = ort::ep::CUDA::default().build();
        #[cfg(test)]
        crate::test_gpu_group::assert_gpu_test_group();
        #[cfg(feature = "dev-tools")]
        if footprint_bench::is_observing() {
            return footprint_bench::register_providers(builder, trt, cuda);
        }
        match builder.with_execution_providers([trt, cuda]) {
            Ok(b) => b,
            Err(e) => {
                crate::logger::log(format!(
                    "[AI] TensorRT/CUDA EP registration failed for {:?}: {} — CPU フォールバック",
                    kind, e
                ));
                e.recover()
            }
        }
    }

    /// セッションをロック取得して推論を実行するクロージャを呼ぶ。
    ///
    /// `Session::run()` が `&mut self` を要求するため、
    /// この関数でロック範囲を限定する。
    pub fn with_session<F, R>(&self, kind: impl Into<UpscaleModelRef>, f: F) -> Result<R, AiError>
    where
        F: FnOnce(&mut Session) -> Result<R, AiError>,
    {
        let kind: UpscaleModelRef = kind.into();
        self.with_typed_session(kind, |session, _| f(session))
    }

    pub fn with_typed_session<F, R>(
        &self,
        kind: impl Into<UpscaleModelRef>,
        f: F,
    ) -> Result<R, AiError>
    where
        F: FnOnce(&mut Session, Option<ort::value::TensorElementType>) -> Result<R, AiError>,
    {
        let kind: UpscaleModelRef = kind.into();
        self.with_typed_session_and_providers(kind, |session, element_type, _| {
            f(session, element_type)
        })
    }

    /// Read provider provenance together with its session under the same lock.
    /// Never infer it from process-wide backend selection or LAST_ROUTE.
    pub(crate) fn with_typed_session_and_providers<F, R>(
        &self,
        kind: impl Into<UpscaleModelRef>,
        f: F,
    ) -> Result<R, AiError>
    where
        F: FnOnce(
            &mut Session,
            Option<ort::value::TensorElementType>,
            SessionExecutionProviders,
        ) -> Result<R, AiError>,
    {
        self.with_session_inner(kind.into(), None, |session, element_type, providers, _| {
            f(session, element_type, providers)
        })
    }

    /// A request must never switch to a replacement session after device loss.
    pub(crate) fn with_leased_session<F, R>(&self, lease: &ModelLease, f: F) -> Result<R, AiError>
    where
        F: FnOnce(
            &mut Session,
            Option<ort::value::TensorElementType>,
            SessionExecutionProviders,
        ) -> Result<R, AiError>,
    {
        self.with_session_inner(
            lease.kind,
            Some(lease),
            |session, element_type, providers, _| f(session, element_type, providers),
        )
    }

    /// Tiled inference reads identity in the very same lock hold as its run.
    pub(crate) fn with_session_identity<F, R>(
        &self,
        kind: UpscaleModelRef,
        lease: Option<&ModelLease>,
        f: F,
    ) -> Result<R, AiError>
    where
        F: FnOnce(
            &mut Session,
            Option<ort::value::TensorElementType>,
            SessionExecutionProviders,
            SessionIdentity,
        ) -> Result<R, AiError>,
    {
        self.with_session_inner(kind, lease, f)
    }

    fn with_session_inner<F, R>(
        &self,
        kind: UpscaleModelRef,
        lease: Option<&ModelLease>,
        f: F,
    ) -> Result<R, AiError>
    where
        F: FnOnce(
            &mut Session,
            Option<ort::value::TensorElementType>,
            SessionExecutionProviders,
            SessionIdentity,
        ) -> Result<R, AiError>,
    {
        let wait = crate::perf::close_nav::Wait::new(
            crate::perf::close_nav::WaitSite::AiSessions,
            "with_session",
        );
        let mut sessions = self.lock_sessions();
        wait.acquired();
        let epoch = self.device_epoch.load(Ordering::Acquire);
        if sessions.seen_epoch != epoch {
            sessions.sync(epoch);
            drop(sessions);
            self.sync_all_stores();
            return Err(AiError::SessionDiscardedAfterDeviceLoss);
        }
        if let Some(lease) = lease {
            if lease.epoch != sessions.seen_epoch {
                return Err(AiError::SessionDiscardedAfterDeviceLoss);
            }
        }
        let session = sessions.get_mut(&kind).ok_or_else(|| match kind {
            UpscaleModelRef::Builtin(kind) => AiError::ModelNotFound(kind),
            UpscaleModelRef::User(_) => {
                AiError::ImageProcessing("Registered upscale session is unavailable".into())
            }
        })?;
        let identity = session.identity.begin_run();
        let result = f(
            &mut session.session,
            session.input_element_type,
            session.providers,
            identity,
        );
        self.finish_inference(&result);
        drop(sessions);
        if self.device_epoch.load(Ordering::Acquire) != epoch {
            self.sync_all_stores();
        }
        result
    }

    /// 指定モデルのセッションをアンロードする。
    #[allow(dead_code)]
    pub fn unload_model(&self, kind: impl Into<UpscaleModelRef>) {
        let kind: UpscaleModelRef = kind.into();
        let wait = crate::perf::close_nav::Wait::new(
            crate::perf::close_nav::WaitSite::AiSessions,
            "unload_model",
        );
        let mut sessions = self.lock_sessions();
        wait.acquired();
        sessions.remove(&kind);
    }

    /// Serialized benchmark only: drop this external session, preserving siblings.
    #[cfg(feature = "dev-tools")]
    pub fn release_external_session_for_bench(&self, path: &Path) -> Result<(), AiError> {
        let canonical_path = std::fs::canonicalize(path).map_err(AiError::Io)?;
        self.lock_external_sessions()
            .remove_path_for_bench(&canonical_path);
        Ok(())
    }

    /// The real inference mutex, without constructing an ORT session/GPU device.
    #[cfg(test)]
    pub(crate) fn hold_sessions_for_test(&self, held: impl FnOnce()) {
        let _sessions = self.lock_sessions();
        held();
    }
}

// AiRuntime の Mutex 内部の Session は Send+Sync。
// AiRuntime 自体を Arc で共有して複数スレッドからアクセスする。
unsafe impl Send for AiRuntime {}
unsafe impl Sync for AiRuntime {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resident_limit_updates_before_and_during_runtime_initialization() {
        let owner = AiRuntimeInitOwner::new();
        owner.set_upscale_resident_limit(1);
        let lifecycle = owner.trt_worker_lifecycle();
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (resume_tx, resume_rx) = std::sync::mpsc::channel();
        assert!(owner.start_for_test(move || {
            let runtime = AiRuntime::empty_with_lifecycle_for_test(lifecycle);
            assert_eq!(runtime.upscale_resident_limit(), 1);
            started_tx.send(()).unwrap();
            resume_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            Ok(runtime)
        }));
        started_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        owner.set_upscale_resident_limit(5);
        resume_tx.send(()).unwrap();
        let AiRuntimeInitWait::Ready(runtime) = owner.wait_terminal_while(|| true) else {
            panic!("expected ready");
        };
        assert_eq!(runtime.upscale_resident_limit(), 5);
        runtime.hold_sessions_for_test(|| {
            owner.set_upscale_resident_limit(0);
            assert_eq!(runtime.upscale_resident_limit(), 1);
            runtime.set_upscale_resident_limit(6);
            assert_eq!(runtime.upscale_resident_limit(), 5);
        });
    }

    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    fn fake_runtime() -> AiRuntime {
        AiRuntime::empty_for_test()
    }

    #[test]
    fn explicit_trt_engine_dir_rejects_other_backends_before_io() {
        let temp = tempfile::tempdir().unwrap();
        let engine_dir = temp.path().join("must-not-be-created");
        for backend in [AiBackend::DirectMl, AiBackend::Cpu] {
            let mut runtime = fake_runtime();
            runtime.backend.effective = backend;
            let error = runtime
                .acquire_model_with_trt_engine_dir(
                    ModelKind::UpscaleMangaJaNai2x1200p,
                    &temp.path().join("missing.onnx"),
                    &engine_dir,
                )
                .err()
                .unwrap();
            assert!(error.to_string().contains("effective TensorRT backend"));
            assert!(!engine_dir.exists());
            assert!(!runtime.is_loaded(ModelKind::UpscaleMangaJaNai2x1200p));
        }
    }

    fn external_model_key(path: &str, size: u64, seconds: u64) -> ExternalModelKey {
        ExternalModelKey {
            path: PathBuf::from(path),
            size,
            modified: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds),
        }
    }

    #[test]
    fn idle_1308_new_hold_after_decision_allows_external_and_worker_release() {
        let runtime = Arc::new(AiRuntime::attached_trt_for_test());
        let owner = AiRuntimeInitOwner::ready_for_test(runtime);
        let tracker = owner.trt_worker_lifecycle().ai_use_tracker();
        drop(tracker.begin());
        assert!(tracker.consume_release_for_test());
        let hold = tracker.hold();
        let mut cache = ExternalModelCache::new();
        cache
            .get_or_load(external_model_key("external.onnx", 1, 0), || Ok::<_, ()>(1))
            .unwrap();
        assert_eq!(cache.release_idle(&tracker), 1);
        assert!(owner.release_idle_resources().2);
        drop(hold);
    }

    #[test]
    fn idle_1308_external_release_rechecks_new_completed_use_after_decision() {
        let tracker = Arc::new(super::super::idle_release::AiUseTracker::default());
        let mut cache = ExternalModelCache::new();
        let key = external_model_key("external.onnx", 1, 0);
        cache.get_or_load(key.clone(), || Ok::<_, ()>(1)).unwrap();
        drop(tracker.begin());
        assert!(tracker.consume_release_for_test());
        // A new external request can load/use/return before the release worker resumes.
        let use_guard = tracker.begin();
        assert_eq!(
            *cache.get_or_load(key.clone(), || Ok::<_, ()>(2)).unwrap(),
            1
        );
        drop(use_guard);
        assert_eq!(cache.release_idle(&tracker), 0);
        assert_eq!(cache.entries.len(), 1);
        assert!(tracker.consume_release_for_test());
        assert_eq!(cache.release_idle(&tracker), 1);
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn external_model_key_includes_path_size_and_modification_time() {
        let original = external_model_key("a.onnx", 10, 1);
        assert_ne!(original, external_model_key("b.onnx", 10, 1));
        assert_ne!(original, external_model_key("a.onnx", 11, 1));
        assert_ne!(original, external_model_key("a.onnx", 10, 2));
        let mut cache = ExternalModelCache::new();
        for (index, key) in [
            original.clone(),
            external_model_key("b.onnx", 10, 1),
            external_model_key("a.onnx", 11, 1),
            external_model_key("a.onnx", 11, 2),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                *cache
                    .get_or_load(key.clone(), || Ok::<_, ()>(index))
                    .unwrap(),
                index
            );
            assert_eq!(
                *cache
                    .get_or_load(key, || -> Result<usize, ()> {
                        panic!("same identity must hit cache")
                    })
                    .unwrap(),
                index
            );
        }
    }

    #[test]
    fn external_model_key_reads_canonical_path_size_and_mtime() {
        let temp = tempfile::tempdir().unwrap();
        let model = temp.path().join("fixture.onnx");
        std::fs::write(&model, b"fixture").unwrap();
        let key = ExternalModelKey::read(&temp.path().join(".").join("fixture.onnx")).unwrap();
        assert_eq!(key.path, std::fs::canonicalize(&model).unwrap());
        assert_eq!(key.size, 7);
        assert_eq!(
            key.modified,
            std::fs::metadata(&model).unwrap().modified().unwrap()
        );
        std::fs::write(&model, b"different size").unwrap();
        assert_ne!(key, ExternalModelKey::read(&model).unwrap());
    }

    #[test]
    fn external_model_cache_drops_oldest_before_loading_third() {
        struct Probe(usize, Arc<Mutex<Vec<usize>>>);
        impl Drop for Probe {
            fn drop(&mut self) {
                self.1.lock().unwrap().push(self.0);
            }
        }
        let dropped = Arc::new(Mutex::new(Vec::new()));
        let mut cache = ExternalModelCache::new();
        for index in 0..2 {
            cache
                .get_or_load(external_model_key(&format!("{index}.onnx"), 1, 1), || {
                    Ok::<_, ()>(Probe(index, dropped.clone()))
                })
                .unwrap();
        }
        // A hit on the oldest must not convert FIFO to LRU.
        let hit = cache
            .get_or_load(
                external_model_key("0.onnx", 1, 1),
                || -> Result<Probe, ()> { panic!("cache hit") },
            )
            .unwrap();
        assert_eq!(hit.0, 0);
        cache
            .get_or_load(external_model_key("2.onnx", 1, 1), || {
                assert_eq!(*dropped.lock().unwrap(), vec![0]);
                Ok::<_, ()>(Probe(2, dropped.clone()))
            })
            .unwrap();
        assert_eq!(cache.entries.len(), 2);
        drop(cache);
        assert_eq!(*dropped.lock().unwrap(), vec![0, 1, 2]);
    }

    #[test]
    fn external_model_bench_release_drops_only_the_requested_path() {
        let tagger = external_model_key("tagger.onnx", 1, 1);
        let detector = external_model_key("detector.onnx", 2, 2);
        let tagger_alive = Arc::new(());
        let detector_alive = Arc::new(());
        let mut cache = ExternalModelCache::new();
        cache
            .get_or_load(tagger.clone(), || Ok::<_, ()>(tagger_alive.clone()))
            .unwrap();
        cache
            .get_or_load(detector.clone(), || Ok::<_, ()>(detector_alive.clone()))
            .unwrap();
        cache.remove_path_for_bench(&tagger.path);
        assert_eq!(Arc::strong_count(&tagger_alive), 1);
        assert_eq!(Arc::strong_count(&detector_alive), 2);
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries[0].0, detector);
    }

    #[test]
    fn external_model_table_lock_is_independent_of_upscale_sessions() {
        let runtime = fake_runtime();
        runtime.hold_sessions_for_test(|| {
            assert!(runtime.external_sessions.try_lock().is_ok());
        });
    }

    #[test]
    fn external_model_mask_detect_perf_label_survives_key_failure() {
        const CHILD_ENV: &str = "MIV_EXTERNAL_MODEL_PERF_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            // The real perf publisher is process-global, so isolate its fixture.
            run_isolated_ort_cases(
                "ai::runtime::tests::external_model_mask_detect_perf_label_survives_key_failure",
                CHILD_ENV,
                &["missing"],
            );
            return;
        }

        let temp = tempfile::tempdir().unwrap();
        let writer = crate::log_writer::test_support::writer(temp.path(), 64, 64 * 1024);
        crate::log_writer::test_support::install_global(&writer);
        let runtime = fake_runtime();
        let result = super::super::detect::detect_faces_with_trace(
            &runtime,
            &temp.path().join("missing.onnx"),
            &egui::ColorImage::filled([1, 1], egui::Color32::BLACK),
            &super::super::detect::FaceDetectParams::default(),
            &AtomicBool::new(false),
            "test_tool",
        );
        assert!(matches!(
            result,
            Err(super::super::detect::DetectError::ModelMissing(_))
        ));
        assert!(writer.shutdown());
        let events: Vec<serde_json::Value> =
            std::fs::read_to_string(temp.path().join("perf_events.jsonl"))
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .filter(|event: &serde_json::Value| event["cat"] == "ai")
                .collect();
        assert_eq!(events.len(), 3);
        assert!(
            events
                .iter()
                .all(|event| event["trace_label"] == "test_tool")
        );
        assert_eq!(events[0]["kind"], "detect_faces_preprocess");
        assert_eq!(events[1]["kind"], "external_session_prepare");
        assert_eq!(events[1]["cache"], "key_failed");
        assert_eq!(events[2]["kind"], "detect_faces_total");
    }

    fn wait_activity(publisher: &CheckpointPublisher, expected: u64) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while publisher.active_count_for_test() != expected {
            assert!(
                std::time::Instant::now() < deadline,
                "diagnostic activity did not reach {expected}"
            );
            std::thread::yield_now();
        }
    }

    #[test]
    fn diagnostic_activity_follows_real_initialization_task_not_app_owner_lifetime() {
        let publisher = crate::previous_run_diagnostics::test_support::publisher();
        let owner = AiRuntimeInitOwner::new();
        owner.install_diagnostic_checkpoint(publisher.clone());
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        assert!(owner.start_with(
            "ai-init-diagnostic-lifetime-test",
            move || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(fake_runtime())
            },
            || {},
        ));
        entered_rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .unwrap();
        assert_eq!(publisher.active_count_for_test(), 1);
        drop(owner);
        assert_eq!(publisher.active_count_for_test(), 1);
        release_tx.send(()).unwrap();
        wait_activity(&publisher, 0);
    }

    #[test]
    fn remote_diagnostic_activity_spans_runtime_wait_and_returned_resources() {
        let publisher = crate::previous_run_diagnostics::test_support::publisher();
        let owner = AiRuntimeInitOwner::new();
        owner.install_diagnostic_checkpoint(publisher.clone());
        let bridge = crate::remote_ipc::session::RemoteAiExecutionBridge::new(
            owner.clone(),
            Arc::new(crate::ai::model_manager::ModelManager::new()),
            0,
            crate::mangajanai_addon::SnapshotSource::fixed(crate::mangajanai_addon::Snapshot {
                generation: 0,
                state: crate::mangajanai_addon::InstallationState::Missing,
            }),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = cancel.clone();
        let waiting_bridge = bridge.clone();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let waiting = std::thread::spawn(move || {
            let resources = waiting_bridge.resources_for_remote(&cancel_worker);
            done_tx.send(resources.is_none()).unwrap();
        });
        wait_activity(&publisher, 1);
        cancel.store(true, Ordering::Release);
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_secs(20))
                .unwrap()
        );
        waiting.join().unwrap();
        assert_eq!(publisher.active_count_for_test(), 0);

        assert!(owner.start_with(
            "ai-init-remote-diagnostic-test",
            || Ok(fake_runtime()),
            || {}
        ));
        assert!(matches!(
            owner.wait_terminal_while(|| true),
            AiRuntimeInitWait::Ready(_)
        ));
        wait_activity(&publisher, 0);
        let operation = bridge.diagnostic_activity();
        assert_eq!(publisher.active_count_for_test(), 1);
        let resources = bridge
            .resources_for_remote(&AtomicBool::new(false))
            .unwrap();
        assert_eq!(publisher.active_count_for_test(), 2);
        let runtime = resources.runtime.clone();
        let manager = resources.manager.clone();
        assert_eq!(publisher.active_count_for_test(), 2);
        drop(resources);
        assert_eq!(publisher.active_count_for_test(), 1);
        drop((runtime, manager));
        assert_eq!(publisher.active_count_for_test(), 1);
        drop(operation);
        assert_eq!(publisher.active_count_for_test(), 0);
    }

    #[test]
    fn idle_1308_repaint_only_after_attached_worker_is_released() {
        let runtime = Arc::new(AiRuntime::attached_trt_for_test());
        let owner = AiRuntimeInitOwner::ready_for_test(runtime);
        let calls = Arc::new(AtomicUsize::new(0));
        let observer = calls.clone();
        owner.set_idle_repaint_for_test(move || {
            observer.fetch_add(1, Ordering::SeqCst);
        });
        let tracker = owner.trt_worker_lifecycle().ai_use_tracker();
        let active = tracker.begin();
        assert!(!owner.release_idle_resources().2);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        drop(active);
        assert!(tracker.consume_release_for_test());
        assert!(owner.release_idle_resources().2);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!owner.release_idle_resources().2);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn init_owner_starts_once_and_publishes_ready() {
        let owner = AiRuntimeInitOwner::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_worker = Arc::clone(&calls);
        assert!(owner.start_with(
            "ai-init-owner-ready-test",
            move || {
                calls_worker.fetch_add(1, Ordering::SeqCst);
                Ok(fake_runtime())
            },
            || {},
        ));
        assert!(!owner.start_with("ai-init-owner-second-test", || Ok(fake_runtime()), || {},));
        assert!(matches!(
            owner.wait_terminal_while(|| true),
            AiRuntimeInitWait::Ready(_)
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            owner
                .trt_worker_lifecycle
                .ai_use_tracker()
                .started_count_for_test(),
            1
        );
    }

    #[test]
    fn init_owner_worker_error_and_panic_are_failed_terminal() {
        for panic_worker in [false, true] {
            let owner = AiRuntimeInitOwner::new();
            owner.start_with(
                "ai-init-owner-failed-test",
                move || {
                    if panic_worker {
                        panic!("injected init panic");
                    }
                    Err(AiError::Ort("injected init error".to_owned()))
                },
                || {},
            );
            let first_error = match owner.wait_terminal_while(|| true) {
                AiRuntimeInitWait::Failed(error) => error,
                _ => panic!("failed initializer must publish Failed"),
            };
            let late_error = match owner.wait_terminal_while(|| true) {
                AiRuntimeInitWait::Failed(error) => error,
                _ => panic!("late consumer must observe the same Failed terminal"),
            };
            assert!(Arc::ptr_eq(&first_error, &late_error));
            assert!(!owner.start_with("ai-init-owner-retry-test", || Ok(fake_runtime()), || {},));
        }
    }

    #[test]
    fn init_owner_spawn_failure_is_failed_terminal_and_wakes_consumers() {
        let owner = AiRuntimeInitOwner::new();
        let waiter_owner = Arc::clone(&owner);
        let (waiting_tx, waiting_rx) = std::sync::mpsc::channel();
        let (wait_done_tx, wait_done_rx) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let mut announced = false;
            let result = waiter_owner.wait_terminal_while(|| {
                if !announced {
                    waiting_tx.send(()).unwrap();
                    announced = true;
                }
                true
            });
            wait_done_tx.send(result).unwrap();
        });
        waiting_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("consumer must enter the terminal wait before spawn failure");

        let repaints = Arc::new(AtomicUsize::new(0));
        let repaints_callback = Arc::clone(&repaints);
        assert!(owner.start_with_spawner(
            "ai-init-owner-spawn-failure-test",
            || panic!("initializer must be dropped when spawn fails"),
            move || {
                repaints_callback.fetch_add(1, Ordering::SeqCst);
            },
            |_builder, _task| { Err(std::io::Error::other("injected thread spawn failure")) },
        ));
        assert!(matches!(
            wait_done_rx
                .recv_timeout(std::time::Duration::from_secs(1))
                .expect("spawn failure must wake the blocked consumer"),
            AiRuntimeInitWait::Failed(_)
        ));
        waiter.join().unwrap();
        assert_eq!(repaints.load(Ordering::SeqCst), 1);
        assert!(!owner.start_with(
            "ai-init-owner-after-spawn-failure",
            || Ok(fake_runtime()),
            || {}
        ));
    }

    #[test]
    fn init_owner_wait_can_cancel_without_changing_owner() {
        let owner = AiRuntimeInitOwner::new();
        let keep_waiting = AtomicBool::new(false);
        assert!(matches!(
            owner.wait_terminal_while(|| keep_waiting.load(Ordering::Acquire)),
            AiRuntimeInitWait::Cancelled
        ));
        assert!(matches!(owner.snapshot(), AiRuntimeInitSnapshot::Dormant));
    }

    #[test]
    fn init_owner_wait_prefers_request_cancel_over_ready_or_failed_terminal() {
        for fail in [false, true] {
            let owner = AiRuntimeInitOwner::new();
            assert!(owner.start_with(
                "ai-init-owner-cancel-terminal-race-test",
                move || {
                    if fail {
                        Err(AiError::Ort("injected terminal failure".to_owned()))
                    } else {
                        Ok(fake_runtime())
                    }
                },
                || {},
            ));
            while matches!(owner.snapshot(), AiRuntimeInitSnapshot::Initializing) {
                std::thread::yield_now();
            }
            assert!(matches!(
                owner.wait_terminal_while(|| false),
                AiRuntimeInitWait::Cancelled
            ));
        }
    }

    #[test]
    fn init_owner_completion_is_safe_after_app_side_owner_is_dropped() {
        let owner = AiRuntimeInitOwner::new();
        let weak = Arc::downgrade(&owner);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        assert!(owner.start_with(
            "ai-init-owner-drop-test",
            move || {
                release_rx.recv().expect("release init worker");
                Err(AiError::Ort("injected late failure".to_owned()))
            },
            move || {
                let _ = done_tx.send(());
            },
        ));
        drop(owner);
        release_tx.send(()).unwrap();
        done_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .expect("dropped App-side owner must not prevent terminal publication");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while weak.upgrade().is_some() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn dynamic_load_failures_return_without_reentering_once_lock() {
        const CHILD_ENV: &str = "MIV_ORT_LOAD_FAILURE_CHILD";
        if let Some(case) = std::env::var_os(CHILD_ENV) {
            match case.to_string_lossy().as_ref() {
                "missing" => {
                    let temp = tempfile::tempdir().unwrap();
                    let missing = temp.path().join("missing-onnxruntime.dll");
                    let error = match ort::init_from(&missing) {
                        Ok(_) => panic!("missing DLL must fail"),
                        Err(error) => error,
                    };
                    assert!(matches!(error, ort::LoadDynamicError::Dlopen { .. }));
                }
                #[cfg(windows)]
                "missing-api" => {
                    let system = std::env::var_os("SystemRoot")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                        .join("System32")
                        .join("kernel32.dll");
                    let error = match ort::init_from(system) {
                        Ok(_) => panic!("non-ORT DLL must fail"),
                        Err(error) => error,
                    };
                    assert!(matches!(error, ort::LoadDynamicError::MissingApi { .. }));
                }
                other => panic!("unknown isolated ORT load failure case: {other}"),
            }
            return;
        }

        let cases: &[&str] = if cfg!(windows) {
            &["missing", "missing-api"]
        } else {
            &["missing"]
        };
        run_isolated_ort_cases(
            "ai::runtime::tests::dynamic_load_failures_return_without_reentering_once_lock",
            CHILD_ENV,
            cases,
        );
    }

    #[cfg(windows)]
    #[test]
    fn vendor_ort_loads_api24_environment_session_and_f32_tensor() {
        const CHILD_ENV: &str = "MIV_ORT_VENDOR_LOAD_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            // 製品の data_dir / ORT_INIT を使わず、取得済み vendor を直接検査する。
            assert_eq!(ort::MINOR_VERSION, 24);
            let dll = Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/ort/onnxruntime.dll");
            let environment = build_ort_environment(
                ort::init_from(dll).expect("vendor DLL must load with api-24"),
            )
            .expect("vendor environment must build");
            // Build info は版番号を含むとは限らない（公式DLLも git-branch=HEAD）。
            // DLL の版・同一性は更新時の nupkg / SHA-256 照合で確認する。
            let build_info = ort::info();
            assert!(!build_info.is_empty());
            println!("{build_info}");
            let builder = Session::builder(&environment).expect("API 24 session builder");
            drop(environment); // builder は環境の強参照を保持する。
            let tensor = ort::value::Tensor::from_array(
                ndarray::Array4::from_shape_vec((1, 1, 1, 2), vec![0.25_f32, 0.75]).unwrap(),
            )
            .expect("owned ndarray f32 tensor");
            let (shape, values) = tensor.try_extract_tensor::<f32>().unwrap();
            assert_eq!(shape.as_ref(), &[1, 1, 1, 2]);
            assert_eq!(values, &[0.25, 0.75]);
            assert!(tensor.try_extract_tensor::<i64>().is_err());
            drop(tensor);
            let fp16_tensor = ort::value::Tensor::from_array(
                ndarray::Array4::from_shape_vec(
                    (1, 3, 1, 1),
                    vec![
                        half::f16::from_f32(0.25),
                        half::f16::from_f32(0.5),
                        half::f16::from_f32(0.75),
                    ],
                )
                .unwrap(),
            )
            .expect("owned ndarray fp16 tensor");
            let (shape, values) = fp16_tensor.try_extract_tensor::<half::f16>().unwrap();
            assert_eq!(shape.as_ref(), &[1, 3, 1, 1]);
            assert_eq!(
                values
                    .iter()
                    .map(|value| value.to_f32())
                    .collect::<Vec<_>>(),
                [0.25, 0.5, 0.75]
            );
            assert!(fp16_tensor.try_extract_tensor::<f32>().is_err());
            drop(fp16_tensor);
            drop(builder);
            return;
        }
        run_isolated_ort_cases(
            "ai::runtime::tests::vendor_ort_loads_api24_environment_session_and_f32_tensor",
            CHILD_ENV,
            &["vendor"],
        );
    }

    fn run_isolated_ort_cases(test_name: &str, child_env: &str, cases: &[&str]) {
        let exe = std::env::current_exe().expect("test executable");
        for case in cases {
            let mut child = std::process::Command::new(&exe)
                .arg("--exact")
                .arg(test_name)
                .arg("--nocapture")
                .env(child_env, case)
                .spawn()
                .expect("spawn isolated load failure test");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if let Some(status) = child.try_wait().expect("poll isolated test") {
                    assert!(status.success(), "isolated {case} test failed: {status}");
                    break;
                }
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("ort dynamic-load {case} test did not return within five seconds");
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }
}
