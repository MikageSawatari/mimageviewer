//! EffeTune Mixwright sample integration. The controller owns its dedicated
//! bridge, state capture queue, persistence, and audio publication slot.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::Value;

use crate::video::dsp::{DspBridge, GuiFailure};

#[cfg_attr(
    feature = "portable",
    expect(
        dead_code,
        reason = "Core portable bundle resolution uses the fixed bundle directory instead of generation pointers; encode_pointer remains used by unit tests and the independent launcher source inclusion, while read_generation is unused in all core portable builds"
    )
)]
pub(crate) mod bundle_location;
pub mod composition;
pub(crate) mod gui_gate;
pub(crate) mod migration;
pub(crate) mod now_playing;
#[cfg(test)]
#[path = "sound_controller_tests.rs"]
mod sound_controller_tests;
pub(crate) mod sound_document;
pub(crate) mod sound_service;
pub(crate) mod startup;
mod window;
pub(crate) use now_playing::{NowPlayingArtworkSource, NowPlayingInput, NowPlayingOwner};

const BUNDLE_NAME: &str = crate::miv_sound_config::BUNDLE_NAME;
const INITIAL_CAPTURE_WAIT: Duration = Duration::from_secs(6);
const EXIT_FENCE: Duration = Duration::from_secs(2);

pub(crate) fn running_gui_tooltip(effective: Option<EffectiveState>) -> String {
    let status = match effective {
        Some(EffectiveState::Effective) => {
            "音響調整は有効です (設定の窓を閉じた時点の内容で判定しています)"
        }
        Some(EffectiveState::Inert) => {
            "音響調整にエフェクトが無いか、全体バイパス中です (設定の窓を閉じた時点の内容で判定しています)"
        }
        Some(EffectiveState::Unparseable(_)) => "音響調整の設定を判定できません",
        None => "音響調整の設定は未確認です (設定の窓を閉じると判定します)",
    };
    format!(
        "音響調整の窓を表示して前面に出します。窓を隠すにはタイトルバーの × を押します。\n点灯は音響調整が有効なことを示します。\n{status}"
    )
}

#[derive(Clone, Debug, PartialEq)]
pub enum UnavailableReason {
    BundleMissing(String),
    BundlePreparationFailed {
        reason: String,
        rejected_generation: Option<String>,
    },
    CpuUnsupported,
    PlatformUnsupported,
}

impl UnavailableReason {
    pub(crate) fn user_reason(&self) -> &'static str {
        match self {
            Self::BundleMissing(_) => "必要なファイルが見つかりません",
            Self::BundlePreparationFailed { reason, .. }
                if reason.contains(bundle_location::PATH_TOO_LONG_MARKER) =>
            {
                "保存先のパスが長すぎます (APPDATA のパスを短くしてください)"
            }
            Self::BundlePreparationFailed { .. } => {
                "同梱ファイルを準備できません (詳しくはログを確認してください)"
            }
            Self::CpuUnsupported => "この CPU では動作しません (AVX2/FMA が必要です)",
            Self::PlatformUnsupported => "この OS では利用できません",
        }
    }

    fn preparation_failed(reason: impl Into<String>) -> Self {
        Self::BundlePreparationFailed {
            reason: reason.into(),
            rejected_generation: None,
        }
    }

    pub(crate) fn preparation_retryable(&self) -> bool {
        matches!(self, Self::BundlePreparationFailed { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadOrigin {
    Startup,
    UserButton,
    AutoVideo,
    SoundAgent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EffetuneFailure {
    LoadFailed(String),
    RestoreFailed(String),
    ProcessFailed(String),
    HostLost(String),
    GuiFailed(String),
}

impl EffetuneFailure {
    pub(crate) fn user_reason(&self) -> &'static str {
        match self {
            Self::LoadFailed(reason) if reason.contains("component initialize failed") => {
                "mIV Sound の初期化に失敗しました (詳しくはログを確認してください)"
            }
            Self::LoadFailed(_) => "読み込みに失敗しました",
            Self::RestoreFailed(_) => "保存した設定を復元できませんでした",
            Self::ProcessFailed(_) => "音声処理に失敗しました",
            Self::HostLost(_) => "音声処理との接続が切れました",
            Self::GuiFailed(_) => "設定画面の操作に失敗しました",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureError {
    CallerDeadline,
    HostExited { watchdog: bool },
    Interrupted(String),
    State(String),
    Persistence(String),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CallerDeadline => write!(f, "caller deadline expired"),
            Self::HostExited { watchdog: true } => write!(f, "host state watchdog expired"),
            Self::HostExited { watchdog: false } => write!(f, "host exited"),
            Self::Interrupted(reason) | Self::State(reason) | Self::Persistence(reason) => {
                f.write_str(reason)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EffetuneRuntime {
    Unavailable(UnavailableReason),
    Idle,
    Loading {
        origin: LoadOrigin,
        open_gui_when_ready: Option<ShowIntent>,
    },
    Running {
        generation: u64,
    },
    Failed(EffetuneFailure),
}

impl EffetuneRuntime {
    fn can_start_load(&self) -> bool {
        matches!(self, Self::Idle)
            || matches!(self, Self::Unavailable(reason) if reason.preparation_retryable())
    }

    pub(crate) fn toolbar_available(&self) -> bool {
        self.can_start_load() || matches!(self, Self::Running { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EffectiveState {
    Effective,
    Inert,
    Unparseable(String),
}

impl EffectiveState {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        match Self::parse(bytes) {
            Ok(effective) => effective,
            Err(reason) => Self::Unparseable(reason),
        }
    }

    fn parse(bytes: &[u8]) -> Result<Self, String> {
        let document: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if document.get("formatVersion").and_then(Value::as_u64) != Some(1) {
            return Err("unsupported formatVersion".into());
        }
        let master_bypass = document
            .get("masterBypass")
            .and_then(Value::as_bool)
            .ok_or("masterBypass missing")?;
        if master_bypass {
            return Ok(Self::Inert);
        }
        let pipeline_name = match document.get("currentPipeline").and_then(Value::as_str) {
            Some("A") => "pipelineA",
            Some("B") => "pipelineB",
            _ => return Err("invalid currentPipeline".into()),
        };
        let plugins = match document.get(pipeline_name) {
            Some(Value::Array(plugins)) => plugins.as_slice(),
            Some(Value::Null) if pipeline_name == "pipelineB" => &[],
            _ => return Err(format!("{pipeline_name} missing or invalid")),
        };
        let mut section_enabled = true;
        for plugin in plugins {
            let name = plugin
                .get("name")
                .and_then(Value::as_str)
                .ok_or("plugin name missing")?;
            let enabled = plugin
                .get("enabled")
                .and_then(Value::as_bool)
                .ok_or("plugin enabled missing")?;
            if name == "Section" || name == "SectionPlugin" {
                section_enabled = enabled;
            } else if enabled && section_enabled {
                return Ok(Self::Effective);
            }
        }
        Ok(Self::Inert)
    }
}

/// All local players and Remote workers observe this one slot per audio block.
pub struct EffetuneAudioSlot {
    current: Mutex<Option<(u64, Arc<DspBridge>)>>,
    failure_tx: Mutex<Option<mpsc::Sender<EffetuneFailure>>>,
    failed_generation: AtomicU64,
    pre_limiter_enabled: AtomicBool,
    stale: AtomicBool,
}

impl Default for EffetuneAudioSlot {
    fn default() -> Self {
        Self {
            current: Mutex::new(None),
            failure_tx: Mutex::new(None),
            failed_generation: AtomicU64::new(0),
            pre_limiter_enabled: AtomicBool::new(true),
            stale: AtomicBool::new(false),
        }
    }
}

impl EffetuneAudioSlot {
    /// The App publishes only accepted preferences, independently of bridge life.
    pub(crate) fn set_pre_limiter_enabled(&self, enabled: bool) {
        self.pre_limiter_enabled.store(enabled, Ordering::Release);
    }

    pub(crate) fn pre_limiter_enabled(&self) -> bool {
        self.pre_limiter_enabled.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> Option<(u64, Arc<DspBridge>)> {
        self.current
            .lock()
            .unwrap()
            .clone()
            .filter(|(generation, _)| *generation > self.failed_generation.load(Ordering::Acquire))
    }

    #[cfg(test)]
    pub(crate) fn publish_audio_for_test(&self, generation: u64, bridge: Arc<DspBridge>) {
        self.publish(generation, bridge);
    }

    fn publish(&self, generation: u64, bridge: Arc<DspBridge>) {
        let mut current = self.current.lock().unwrap();
        self.stale.store(false, Ordering::Release);
        *current = Some((generation, bridge));
    }

    fn clear(&self) {
        let mut current = self.current.lock().unwrap();
        self.stale.store(false, Ordering::Release);
        *current = None;
    }

    /// Processing permit holders and exclusive handoff workers write stale;
    /// UI publish/clear also clear it when replacing or removing the bridge.
    pub(crate) fn admit(&self, user_secs: f64, sound_secs: f64) -> Result<(), f64> {
        let result = composition::admit_effetune(user_secs, sound_secs);
        if result.is_err() {
            self.stale.store(true, Ordering::Release);
        }
        result
    }

    pub(crate) fn is_stale(&self) -> bool {
        self.stale.load(Ordering::Acquire)
    }

    /// All reset entries use this gate, including recovery before a real block.
    /// false means admission was declined, rather than a processor failure.
    pub(crate) fn reset_if_admitted(
        &self,
        user_secs: f64,
        sound_secs: f64,
        reset: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        if self.admit(user_secs, sound_secs).is_err() {
            return Ok(false);
        }
        reset()?;
        self.stale.store(false, Ordering::Release);
        Ok(true)
    }

    pub(crate) fn tail_allowed(&self, user_secs: f64, sound_secs: f64) -> bool {
        self.admit(user_secs, sound_secs).is_ok() && !self.is_stale()
    }

    pub fn report_failure_once(&self, generation: u64, failure: EffetuneFailure) {
        let mut previous = self.failed_generation.load(Ordering::Acquire);
        loop {
            if previous >= generation {
                return;
            }
            match self.failed_generation.compare_exchange_weak(
                previous,
                generation,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => previous = actual,
            }
        }
        if let Some(tx) = self.failure_tx.lock().unwrap().as_ref() {
            let _ = tx.send(failure);
        }
    }
}

#[derive(Clone)]
struct LatestCapture {
    generation: u64,
    bytes: Option<Vec<u8>>,
    effective: Option<EffectiveState>,
}

impl Default for LatestCapture {
    fn default() -> Self {
        Self {
            generation: 0,
            bytes: None,
            effective: None,
        }
    }
}

struct CaptureJob {
    confirmation: CaptureConfirmation,
    bridge: Arc<DspBridge>,
    reply: mpsc::Sender<Result<Vec<u8>, CaptureError>>,
}

#[derive(Clone, Copy, Debug)]
enum CaptureConfirmation {
    // With no restored state, WebView JS may not have created its default
    // chain yet. Keep the captured bytes, but do not publish a DSP verdict.
    InitialUnsaved,
    Confirmed,
}

impl CaptureConfirmation {
    fn effective_state(self, state: EffectiveState) -> Option<EffectiveState> {
        match self {
            Self::InitialUnsaved => None,
            Self::Confirmed => Some(state),
        }
    }
}

enum CaptureCommand {
    Capture(CaptureJob),
    Sound {
        job: sound_service::SoundJob,
        bridge: Arc<DspBridge>,
    },
    Stop,
}

pub struct CaptureQueue {
    tx: mpsc::Sender<CaptureCommand>,
    accepting: AtomicBool,
    latest: Arc<Mutex<LatestCapture>>,
    publication: Arc<PublicationGate>,
}

pub struct ExitCaptureFence {
    bridge: Arc<DspBridge>,
    rx: mpsc::Receiver<Result<Vec<u8>, CaptureError>>,
    deadline: Instant,
    publication: Arc<PublicationGate>,
}

enum HostCommand {
    RefreshNowPlaying,
    RegisterBridge(std::sync::Weak<DspBridge>),
    ReconcileVisibility,
    SetTaskbar(bool),
    Disable(Arc<DspBridge>),
    Show {
        bridge: Arc<DspBridge>,
        permit: ShowIntent,
    },
    Gui {
        bridge: Arc<crate::video::dsp::bridge::Bridge>,
        value: Value,
    },
}

#[derive(Default)]
struct PublicationGate {
    state: Mutex<PublicationState>,
}

#[derive(Default)]
struct PublicationState {
    exit_deadline: Option<Instant>,
    phase: PublicationPhase,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum PublicationPhase {
    #[default]
    Open,
    Committing,
    Committed,
    Expired,
}

impl PublicationGate {
    fn begin_exit(&self, deadline: Instant) {
        let mut state = self.state.lock().unwrap();
        state.exit_deadline = Some(deadline);
        if state.phase == PublicationPhase::Committed {
            state.phase = PublicationPhase::Open;
        }
    }

    fn commit_with(&self, replace: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<()> {
        {
            let mut state = self.state.lock().unwrap();
            if state.phase == PublicationPhase::Committing {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "state replacement already in progress",
                ));
            }
            if state.phase == PublicationPhase::Expired
                || state
                    .exit_deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
            {
                state.phase = PublicationPhase::Expired;
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "state publication fence expired",
                ));
            }
            state.phase = PublicationPhase::Committing;
        }
        // Admission and expiry are ordered by the mutex; file I/O never holds it.
        let result = replace();
        let mut state = self.state.lock().unwrap();
        state.phase = if result.is_ok() {
            PublicationPhase::Committed
        } else if state
            .exit_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            PublicationPhase::Expired
        } else {
            PublicationPhase::Open
        };
        result
    }

    /// Returns whether a replacement was already admitted before expiry.
    fn expire(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        match state.phase {
            PublicationPhase::Committing | PublicationPhase::Committed => true,
            PublicationPhase::Open | PublicationPhase::Expired => {
                state.phase = PublicationPhase::Expired;
                false
            }
        }
    }
}

impl CaptureQueue {
    pub fn new(state_path: PathBuf) -> Self {
        Self::new_with_capture(state_path, capture_once)
    }

    fn new_with_capture(
        state_path: PathBuf,
        capture: impl Fn(&DspBridge) -> Result<Vec<u8>, CaptureError> + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<CaptureCommand>();
        let latest = Arc::new(Mutex::new(LatestCapture::default()));
        let worker_latest = Arc::clone(&latest);
        let publication = Arc::new(PublicationGate::default());
        let worker_publication = Arc::clone(&publication);
        std::thread::Builder::new()
            .name("effetune-state-capture".into())
            .spawn(move || {
                // This worker owns publication order. Assigning a generation
                // before send on competing producers could invert FIFO order
                // and suppress a later sound edit's successful persistence.
                let mut generation = 0u64;
                while let Ok(command) = rx.recv() {
                    if matches!(&command, CaptureCommand::Stop) { break; }
                    generation += 1;
                    let job = match command {
                        CaptureCommand::Capture(job) => job,
                        CaptureCommand::Sound { job, bridge } => {
                            let plugin_dir = state_path.parent().expect("sound state directory").join("plugin");
                            sound_service::run(job, &bridge, &plugin_dir, |bytes| {
                                let effective = EffectiveState::from_bytes(bytes);
                                if let EffectiveState::Unparseable(reason) = effective {
                                    return Err(CaptureError::State(reason));
                                }
                                publish_capture_state(&worker_latest, &state_path, generation, bytes,
                                    Some(effective), &worker_publication)
                            });
                            continue;
                        }
                        CaptureCommand::Stop => break,
                    };
                    let started = Instant::now();
                    let result = capture(&job.bridge).and_then(|bytes| {
                        let effective = EffectiveState::from_bytes(&bytes);
                        if let EffectiveState::Unparseable(reason) = &effective {
                            return Err(CaptureError::State(format!(
                                "state classification failed: {reason}"
                            )));
                        }
                        publish_capture_state(
                            &worker_latest,
                            &state_path,
                            generation,
                            &bytes,
                            job.confirmation.effective_state(effective.clone()),
                            &worker_publication,
                        )?;
                        crate::logger::log(format!(
                            "[EffeTune] capture generation={} confirmation={:?} state={effective:?} bytes={} elapsed_ms={}",
                            generation,
                            job.confirmation,
                            bytes.len(),
                            started.elapsed().as_millis()
                        ));
                        Ok(bytes)
                    });
                    if let Err(error) = &result {
                        crate::logger::log(format!(
                            "[EffeTune] capture generation={} failed after {}ms: {error}",
                            generation,
                            started.elapsed().as_millis()
                        ));
                    }
                    let _ = job.reply.send(result);
                }
            })
            .expect("EffeTune state worker spawn");
        Self {
            tx,
            accepting: AtomicBool::new(true),
            latest,
            publication,
        }
    }

    pub fn request(
        &self,
        bridge: Arc<DspBridge>,
    ) -> Result<mpsc::Receiver<Result<Vec<u8>, CaptureError>>, CaptureError> {
        self.request_with_confirmation(bridge, CaptureConfirmation::Confirmed)
    }

    fn request_with_confirmation(
        &self,
        bridge: Arc<DspBridge>,
        confirmation: CaptureConfirmation,
    ) -> Result<mpsc::Receiver<Result<Vec<u8>, CaptureError>>, CaptureError> {
        if !self.accepting.load(Ordering::Acquire) {
            return Err(CaptureError::Interrupted(
                "state capture is stopping".into(),
            ));
        }
        self.enqueue(bridge, confirmation)
    }

    fn request_initial(
        &self,
        bridge: Arc<DspBridge>,
        has_saved_state: bool,
    ) -> Result<mpsc::Receiver<Result<Vec<u8>, CaptureError>>, CaptureError> {
        self.request_with_confirmation(
            bridge,
            if has_saved_state {
                CaptureConfirmation::Confirmed
            } else {
                CaptureConfirmation::InitialUnsaved
            },
        )
    }

    fn enqueue(
        &self,
        bridge: Arc<DspBridge>,
        confirmation: CaptureConfirmation,
    ) -> Result<mpsc::Receiver<Result<Vec<u8>, CaptureError>>, CaptureError> {
        let (reply, rx) = mpsc::channel();
        self.tx
            .send(CaptureCommand::Capture(CaptureJob {
                confirmation,
                bridge,
                reply,
            }))
            .map_err(|_| CaptureError::Interrupted("state capture worker disconnected".into()))?;
        Ok(rx)
    }

    pub fn latest_state(&self) -> Option<(u64, Vec<u8>, EffectiveState)> {
        let latest = self.latest.lock().unwrap();
        Some((
            latest.generation,
            latest.bytes.clone()?,
            latest.effective.clone()?,
        ))
    }

    fn enqueue_sound(&self, job: sound_service::SoundJob, bridge: Arc<DspBridge>) {
        if !self.accepting.load(Ordering::Acquire) {
            sound_service::reject(job, sound_service::SoundError::Aborted);
            return;
        }
        if let Err(error) = self.tx.send(CaptureCommand::Sound { job, bridge }) {
            if let CaptureCommand::Sound { job, .. } = error.0 {
                sound_service::reject(job, sound_service::SoundError::Aborted);
            }
        }
    }

    pub fn latest_effective_state(&self) -> Option<EffectiveState> {
        self.latest.lock().unwrap().effective.clone()
    }

    pub fn begin_final_capture(&self, bridge: Arc<DspBridge>) -> Option<ExitCaptureFence> {
        self.accepting.store(false, Ordering::Release);
        let deadline = Instant::now() + EXIT_FENCE;
        self.publication.begin_exit(deadline);
        let rx = self.enqueue(Arc::clone(&bridge), CaptureConfirmation::Confirmed);
        let _ = self.tx.send(CaptureCommand::Stop);
        match rx {
            Ok(rx) => Some(ExitCaptureFence {
                bridge,
                rx,
                deadline,
                publication: Arc::clone(&self.publication),
            }),
            Err(error) => {
                crate::logger::log(format!("[EffeTune] exit capture enqueue: {error}"));
                None
            }
        }
    }

    pub fn wait_final_capture(fence: ExitCaptureFence) {
        let remaining = fence.deadline.saturating_duration_since(Instant::now());
        match fence.rx.recv_timeout(remaining) {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => crate::logger::log(format!("[EffeTune] exit capture: {error}")),
            Err(_) => {
                let admitted = fence.publication.expire();
                crate::logger::log(if admitted {
                    "[EffeTune] exit capture fence expired; admitted state replacement may finish"
                } else {
                    "[EffeTune] exit capture fence expired; previous state retained"
                });
                fence.bridge.terminate_host_now();
            }
        }
    }
}

fn capture_once(bridge: &DspBridge) -> Result<Vec<u8>, CaptureError> {
    let rx = bridge
        .query_first_state_concurrent()
        .map_err(|error| classify_capture_bridge_error(bridge, error))?;
    let encoded = rx.recv().map_err(|error| {
        CaptureError::Interrupted(format!("capture result channel closed: {error}"))
    })?;
    let encoded = encoded.map_err(|error| classify_capture_bridge_error(bridge, error))?;
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|error| CaptureError::State(format!("state base64 invalid: {error}")))
}

fn classify_capture_bridge_error(
    bridge: &DspBridge,
    error: crate::video::dsp::bridge::ConcurrentStateError,
) -> CaptureError {
    match error {
        crate::video::dsp::bridge::ConcurrentStateError::HostExited => {
            let code = bridge.host_exit_code_after(Duration::from_secs(2));
            CaptureError::HostExited {
                watchdog: code == Some(crate::video::dsp::bridge::STATE_WATCHDOG_EXIT_CODE),
            }
        }
        crate::video::dsp::bridge::ConcurrentStateError::Interrupted(reason) => {
            CaptureError::Interrupted(reason)
        }
        crate::video::dsp::bridge::ConcurrentStateError::HostResponse(reason) => {
            CaptureError::State(reason)
        }
    }
}

fn publish_capture_state(
    latest: &Mutex<LatestCapture>,
    path: &Path,
    generation: u64,
    bytes: &[u8],
    effective: Option<EffectiveState>,
    publication: &PublicationGate,
) -> Result<(), CaptureError> {
    // Only this serial worker writes the file, so the generation check and I/O need no lock.
    if generation <= latest.lock().unwrap().generation {
        return Ok(());
    }
    write_state_atomic(path, bytes, |temp, path| {
        publication.commit_with(|| fs::rename(temp, path))
    })
    .map_err(|error| CaptureError::Persistence(format!("state write failed: {error}")))?;
    let mut current = latest.lock().unwrap();
    current.generation = generation;
    current.bytes = Some(bytes.to_vec());
    current.effective = effective;
    Ok(())
}

fn write_state_atomic(
    path: &Path,
    bytes: &[u8],
    commit: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("state path has no parent"))?;
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".mixwright-state-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.flush()?;
        drop(file);
        commit(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub fn resolve_bundle_from_exe(
    exe: Result<PathBuf, std::io::Error>,
) -> Result<PathBuf, UnavailableReason> {
    let exe =
        exe.map_err(|error| UnavailableReason::BundleMissing(format!("current_exe: {error}")))?;
    let parent = exe.parent().ok_or_else(|| {
        UnavailableReason::BundleMissing("executable has no parent directory".into())
    })?;
    resolve_bundle_at(parent, None, None)
}

fn resolve_bundle_at(
    parent: &Path,
    generation: Option<&str>,
    preparation_error: Option<&str>,
) -> Result<PathBuf, UnavailableReason> {
    #[cfg(not(feature = "portable"))]
    if let Some(error) = preparation_error {
        return Err(UnavailableReason::preparation_failed(error));
    }
    let container = parent.join("effetune");
    #[cfg(not(feature = "portable"))]
    let root = {
        let result = if let Some(generation) = generation {
            bundle_location::encode_pointer(generation)
                .and_then(|_| bundle_location::checked_directory(&container))
                .and_then(|_| {
                    let root = container.join(generation);
                    bundle_location::checked_directory(&root)?;
                    Ok(root)
                })
        } else {
            match std::fs::symlink_metadata(container.join(bundle_location::POINTER_FILE)) {
                Ok(_) => bundle_location::read_generation(&container),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(container.clone()),
                Err(error) => Err(error),
            }
        };
        result.map_err(|error| UnavailableReason::preparation_failed(error.to_string()))?
    };
    #[cfg(feature = "portable")]
    let root = {
        let _ = (generation, preparation_error);
        container
    };
    #[cfg(not(feature = "portable"))]
    match std::fs::symlink_metadata(&root) {
        Ok(_) => bundle_location::checked_directory(&root)
            .map_err(|error| UnavailableReason::preparation_failed(error.to_string()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => {
            return Err(UnavailableReason::preparation_failed(error.to_string()));
        }
    }
    let bundle = root.join(BUNDLE_NAME);
    if !bundle.is_dir() {
        return Err(UnavailableReason::BundleMissing(
            bundle.display().to_string(),
        ));
    }
    #[cfg(not(feature = "portable"))]
    bundle_location::checked_directory(&bundle)
        .map_err(|error| UnavailableReason::preparation_failed(error.to_string()))?;
    Ok(bundle)
}

fn resolve_bundle() -> Result<PathBuf, UnavailableReason> {
    if !cfg!(windows) {
        return Err(UnavailableReason::PlatformUnsupported);
    }
    let exe = std::env::current_exe()
        .map_err(|error| UnavailableReason::BundleMissing(format!("current_exe: {error}")))?;
    let parent = exe
        .parent()
        .ok_or_else(|| UnavailableReason::BundleMissing("executable has no parent".into()))?;
    let generation = std::env::var(bundle_location::GENERATION_ENV).ok();
    let error = std::env::var(bundle_location::PREPARATION_ERROR_ENV).ok();
    let bundle =
        resolve_bundle_at(parent, generation.as_deref(), error.as_deref()).map_err(|mut why| {
            if let UnavailableReason::BundlePreparationFailed {
                rejected_generation,
                ..
            } = &mut why
            {
                *rejected_generation = std::env::var(bundle_location::REJECTED_GENERATION_ENV).ok();
            }
            why
        })?;
    pin_process_bundle(check_bundle_cpu(bundle)?)
}

// One immutable successful resource owner survives App/host teardown until the
// process exits. Initial failure is separately cached before egui construction;
// the existing retry worker may install the first successful pin later.
#[cfg(all(windows, not(feature = "portable"), not(test)))]
static PROCESS_GENERATION: std::sync::OnceLock<crate::runtime_locks::PinnedGeneration> =
    std::sync::OnceLock::new();
#[cfg(all(windows, not(feature = "portable"), not(test)))]
static STARTUP_BUNDLE: std::sync::OnceLock<Result<PathBuf, UnavailableReason>> =
    std::sync::OnceLock::new();

#[cfg(all(windows, not(feature = "portable")))]
pub(crate) fn prepare_startup_bundle() {
    #[cfg(not(test))]
    STARTUP_BUNDLE.get_or_init(resolve_bundle);
}

fn pin_process_bundle(bundle: PathBuf) -> Result<PathBuf, UnavailableReason> {
    #[cfg(all(windows, not(feature = "portable"), not(test)))]
    return retain_process_generation(&PROCESS_GENERATION, bundle);
    #[cfg(not(all(windows, not(feature = "portable"), not(test))))]
    Ok(bundle)
}

#[cfg(any(not(feature = "portable"), test))]
fn retain_process_generation(
    owner: &std::sync::OnceLock<crate::runtime_locks::PinnedGeneration>,
    bundle: PathBuf,
) -> Result<PathBuf, UnavailableReason> {
    if let Some(root) = bundle.parent().filter(|root| {
        root.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(bundle_location::valid_generation)
    }) {
        let pin =
            crate::runtime_locks::PinnedGeneration::new(root.to_path_buf()).map_err(|error| {
                UnavailableReason::preparation_failed(format!("generation lease: {error}"))
            })?;
        if let Err(pin) = owner.set(pin) {
            if owner.get().unwrap().path != pin.path {
                return Err(UnavailableReason::preparation_failed(
                    "core already pinned a different generation",
                ));
            }
        }
    }
    Ok(bundle)
}

fn check_bundle_cpu(bundle: PathBuf) -> Result<PathBuf, UnavailableReason> {
    if !(std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma")) {
        return Err(UnavailableReason::CpuUnsupported);
    }
    Ok(bundle)
}

fn resolve_bundle_for_retry(rejected: Option<&str>) -> Result<PathBuf, UnavailableReason> {
    let exe = std::env::current_exe()
        .map_err(|error| UnavailableReason::preparation_failed(format!("current_exe: {error}")))?;
    let parent = exe
        .parent()
        .ok_or_else(|| UnavailableReason::preparation_failed("executable has no parent"))?;
    pin_process_bundle(check_bundle_cpu(resolve_retry_at(parent, rejected)?)?)
}

fn resolve_retry_at(parent: &Path, rejected: Option<&str>) -> Result<PathBuf, UnavailableReason> {
    // Retry must consume a new published generation, never the tree whose
    // integrity the launcher rejected, and never the development fallback.
    let generation = bundle_location::read_pointer(&parent.join("effetune"))
        .map_err(|error| UnavailableReason::preparation_failed(error.to_string()))?;
    if rejected == Some(generation.as_str()) {
        return Err(UnavailableReason::preparation_failed(
            "the rejected EffeTune generation has not been repaired yet",
        ));
    }
    resolve_bundle_at(parent, Some(&generation), None)
}
fn remote_playback_snapshot(
    source: &Mutex<Option<crate::remote_ipc::session::SessionHandle>>,
) -> (bool, Option<u64>) {
    let handle = source.lock().unwrap().clone();
    handle.map_or((false, None), |handle| {
        let snapshot = handle.snapshot();
        (
            snapshot.phase.blocks_local_control(),
            Some(snapshot.acquisition_sequence),
        )
    })
}

fn remote_playback_active(
    source: &Mutex<Option<crate::remote_ipc::session::SessionHandle>>,
) -> bool {
    remote_playback_snapshot(source).0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShowPermit {
    minimize_sequence: u64,
    remote_acquisition: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoPermit {
    manual: ShowPermit,
    projection: gui_gate::AutoPresentationSnapshot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowIntent {
    Manual(ShowPermit),
    AutoVideo(AutoPermit),
}

impl ShowIntent {
    fn manual(self) -> ShowPermit {
        match self {
            Self::Manual(permit) => permit,
            Self::AutoVideo(permit) => permit.manual,
        }
    }

    fn auto_revision(self) -> Option<u64> {
        match self {
            Self::Manual(_) => None,
            Self::AutoVideo(permit) => Some(permit.projection.revision),
        }
    }

    fn allows(
        self,
        current: ShowPermit,
        remote: bool,
        minimized: bool,
        gate: &gui_gate::GuiGate,
    ) -> bool {
        self.manual().allows(current, remote, minimized)
            && match self {
                Self::Manual(_) => true,
                Self::AutoVideo(permit) => {
                    permit.projection.allowed && permit.projection == gate.auto_snapshot()
                }
            }
    }
}

#[derive(Default)]
struct AutoOpenSession {
    // Armed = 0, Spent = 1. One session is shared by controller acceptance and
    // the worker's successful manual ACK; there is no per-viewer opportunity.
    spent: AtomicBool,
}

impl AutoOpenSession {
    fn take(&self) -> bool {
        self.spent
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
    fn note_show_result(
        &self,
        intent: ShowIntent,
        outcome: crate::video::dsp::bridge::GuiVisibilityOutcome,
        gate: &gui_gate::GuiGate,
    ) {
        if matches!(intent, ShowIntent::Manual(_))
            && outcome == crate::video::dsp::bridge::GuiVisibilityOutcome::Shown
        {
            self.spent.store(true, Ordering::Release);
            // A Manual request queued before AutoVideo can succeed after its
            // opportunity was accepted. Revoke that still-unshown Auto permit
            // without adding a new session state or changing displayed windows.
            gate.invalidate_auto();
        }
    }
}

impl ShowPermit {
    fn allows(self, current: Self, remote: bool, minimized: bool) -> bool {
        self == current && !remote && !minimized
    }
}

fn show_permit(
    window: &window::MainWindowObserver,
    remote: &Mutex<Option<crate::remote_ipc::session::SessionHandle>>,
) -> ShowPermit {
    ShowPermit {
        minimize_sequence: window.minimize_sequence(),
        remote_acquisition: remote_playback_snapshot(remote).1,
    }
}

struct LoadDone {
    bridge: Arc<DspBridge>,
}

enum LoadCompletion {
    Loaded {
        bundle: PathBuf,
        result: Result<Option<LoadDone>, EffetuneFailure>,
    },
    Unavailable(UnavailableReason),
    Failed(EffetuneFailure),
}

fn complete_load(
    bundle: Result<PathBuf, UnavailableReason>,
    load: impl FnOnce(&Path) -> Result<Option<LoadDone>, EffetuneFailure>,
) -> LoadCompletion {
    match bundle {
        Ok(bundle) => {
            let result = load(&bundle);
            LoadCompletion::Loaded { bundle, result }
        }
        Err(reason) => LoadCompletion::Unavailable(reason),
    }
}

pub struct EffetuneController {
    startup_gate: Arc<startup::HostStartupGate>,
    now_playing: now_playing::NowPlaying,
    auto_open: Arc<AutoOpenSession>,
    main_window: Arc<window::MainWindowObserver>,
    remote_session: Arc<Mutex<Option<crate::remote_ipc::session::SessionHandle>>>,
    // Edge notification only. Worker presentation reads the canonical handle.
    remote_session_notified: bool,
    pub runtime: EffetuneRuntime,
    pub slot: Arc<EffetuneAudioSlot>,
    bridge: Option<Arc<DspBridge>>,
    bundle_path: Option<PathBuf>,
    captures: Arc<CaptureQueue>,
    sound_pending_load: std::collections::VecDeque<sound_service::SoundJob>,
    sound_changes: Option<Arc<crate::agent_ipc::changes::ChangeController>>,
    pending_load: Option<mpsc::Receiver<LoadCompletion>>,
    next_audio_generation: u64,
    pending_capture: Option<mpsc::Receiver<Result<Vec<u8>, CaptureError>>>,
    failure_rx: mpsc::Receiver<EffetuneFailure>,
    gui_failure_tx: mpsc::Sender<GuiFailure>,
    gui_failure_rx: mpsc::Receiver<GuiFailure>,
    host_tx: mpsc::Sender<HostCommand>,
    #[cfg(test)]
    show_in_taskbar: bool,
    repaint_context: Arc<Mutex<Option<egui::Context>>>,
}

fn wake_ui(context: &Mutex<Option<egui::Context>>) {
    if let Some(ctx) = context.lock().unwrap().as_ref() {
        ctx.request_repaint();
    }
}

impl EffetuneController {
    pub fn new() -> Self {
        Self::new_with_startup_gate(startup::HostStartupGate::ready())
    }

    pub(crate) fn new_with_startup_gate(startup_gate: Arc<startup::HostStartupGate>) -> Self {
        let bundle = {
            let _memory = crate::perf::memory::span("effetune_bundle_resolve");
            #[cfg(all(windows, not(feature = "portable"), not(test)))]
            {
                STARTUP_BUNDLE.get().cloned().unwrap_or_else(|| {
                    Err(UnavailableReason::preparation_failed(
                        "startup bundle was not prepared",
                    ))
                })
            }
            #[cfg(not(all(windows, not(feature = "portable"), not(test))))]
            {
                resolve_bundle()
            }
        };
        if let Err(reason) = &bundle {
            crate::logger::log(format!("[EffeTune] unavailable: {reason:?}"));
        }
        let (failure_tx, failure_rx) = mpsc::channel();
        let (gui_failure_tx, gui_failure_rx) = mpsc::channel();
        let (host_tx, host_rx) = mpsc::channel::<HostCommand>();
        let repaint_context = Arc::new(Mutex::new(None));
        let remote_session = Arc::new(Mutex::new(None));
        let main_window = Arc::new(window::MainWindowObserver::new(host_tx.clone()));
        let host_main_window = Arc::downgrade(&main_window);
        let host_remote_session = Arc::downgrade(&remote_session);
        let host_repaint = Arc::clone(&repaint_context);
        let now_playing =
            now_playing::NowPlaying::new(true, host_tx.clone(), Arc::clone(&repaint_context));
        let host_now_playing = Arc::downgrade(&now_playing.core);
        let host_failure_tx = failure_tx.clone();
        let auto_open = Arc::new(AutoOpenSession::default());
        let host_auto_open = Arc::clone(&auto_open);
        std::thread::Builder::new()
            .name("effetune-host-control".into())
            .spawn(move || {
                let mut presentation_bridge = std::sync::Weak::<DspBridge>::new();
                let mut now_playing_revision = None;
                let mut show_in_taskbar = true;
                let mut position = now_playing::position::Sender::default();
                loop {
                    if let Some(core) = host_now_playing.upgrade() { position.update(&core, &presentation_bridge); }
                    let command = match position.wait() {
                        Some(timeout) => match host_rx.recv_timeout(timeout) {
                            Ok(command) => command,
                            Err(mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        },
                        None => match host_rx.recv() { Ok(command) => command, Err(_) => break },
                    };
                    match command {
                        HostCommand::RegisterBridge(bridge) => {
                            presentation_bridge = bridge;
                            if let Some(bridge) = presentation_bridge.upgrade() { bridge.set_gui_show_in_taskbar(show_in_taskbar); }
                            now_playing_revision = None;
                            position.reset();
                            if let Some(core) = host_now_playing.upgrade() { send_latest_now_playing(&core, &presentation_bridge, &mut now_playing_revision); }
                        }
                        HostCommand::RefreshNowPlaying => {
                            if let Some(core) = host_now_playing.upgrade() {core.refresh_consumed();}
                            if let Some(core) = host_now_playing.upgrade() { send_latest_now_playing(&core, &presentation_bridge, &mut now_playing_revision); }
                        }
                        HostCommand::SetTaskbar(value) => {
                            show_in_taskbar = value;
                            if let Some(bridge) = presentation_bridge.upgrade() { bridge.set_gui_show_in_taskbar(value); }
                        }
                        HostCommand::ReconcileVisibility => {
                            if let Some(bridge) = presentation_bridge.upgrade() { bridge.sync_main_window_visibility(); }
                        }
                        HostCommand::Disable(bridge) => { presentation_bridge = std::sync::Weak::new(); bridge.disable(); },
                        HostCommand::Show { bridge, permit } => {
                            let Some(host_main_window) = host_main_window.upgrade() else { continue; };
                            let Some(host_remote_session) = host_remote_session.upgrade() else { continue; };
                            let Ok(gate) = host_main_window.gate() else { continue; };
                            let result = (|| {
                                if !permit.allows(show_permit(&host_main_window, &host_remote_session), remote_playback_active(&host_remote_session), bridge.main_window_is_minimized(), &gate) { return Ok(()); }
                                bridge.attach_slot_gui_hidden(0)?;
                                let remote = remote_playback_active(&host_remote_session);
                                bridge.set_slot_gui_remote_session_checked(0, remote)?;
                                // An editor attached while Remote acquired control remains hidden.
                                // It was never visible, so release must not open it later.
                                if permit.allows(show_permit(&host_main_window, &host_remote_session), remote, bridge.main_window_is_minimized(), &gate) {
                                    let manual = permit.manual();
                                    let outcome = bridge.show_slot_gui_checked_with_origin(0, manual.minimize_sequence, gui_gate::GuiGate::remote_token(manual.remote_acquisition), permit.auto_revision())?;
                                    host_auto_open.note_show_result(permit, outcome, &gate);
                                }
                                Ok::<_, String>(())
                            })();
                            if let Err(error) = result {
                                let _ = host_failure_tx.send(EffetuneFailure::GuiFailed(error));
                            }
                            wake_ui(&host_repaint);
                        }
                        HostCommand::Gui { bridge, value } => {
                            let result = (|| {
                                if matches!(value["cmd"].as_str(), Some("sync_gui_main_visibility" | "activate_gui")) {
                                    bridge.send_value(&serde_json::json!({
                                        "cmd": "set_gui_remote_session",
                                        "slot_id": value["slot_id"],
                                        "active": u32::from(host_remote_session.upgrade().is_some_and(|source| remote_playback_active(&source))),
                                    }))?;
                                }
                                bridge.send_value(&value)
                            })();
                            if let Err(error) = result {
                                let _ = host_failure_tx.send(EffetuneFailure::GuiFailed(format!(
                                    "GUI command failed: {error}"
                                )));
                                wake_ui(&host_repaint);
                            }
                        }
                    }
                }
            })
            .expect("EffeTune host control worker spawn");
        let runtime = match &bundle {
            Ok(_) => EffetuneRuntime::Idle,
            Err(reason) => EffetuneRuntime::Unavailable(reason.clone()),
        };
        Self {
            now_playing,
            auto_open,
            main_window,
            remote_session,
            remote_session_notified: false,
            runtime,
            slot: Arc::new(EffetuneAudioSlot {
                current: Mutex::new(None),
                failure_tx: Mutex::new(Some(failure_tx)),
                failed_generation: AtomicU64::new(0),
                pre_limiter_enabled: AtomicBool::new(true),
                stale: AtomicBool::new(false),
            }),
            bridge: None,
            bundle_path: bundle.ok(),
            captures: Arc::new(CaptureQueue::new(
                crate::data_dir::get()
                    .join("effetune")
                    .join("mixwright-state.json"),
            )),
            startup_gate,
            sound_pending_load: std::collections::VecDeque::new(),
            sound_changes: None,
            pending_load: None,
            next_audio_generation: 0,
            pending_capture: None,
            failure_rx,
            gui_failure_tx,
            gui_failure_rx,
            host_tx,
            #[cfg(test)]
            show_in_taskbar: true,
            repaint_context,
        }
    }

    pub(crate) fn publish_now_playing(&mut self, owner: NowPlayingOwner, input: NowPlayingInput) {
        self.now_playing.publish(owner, input);
    }
    pub(crate) fn refresh_now_playing(&mut self, owner: NowPlayingOwner, input: NowPlayingInput) {
        self.now_playing.refresh_input(owner, input);
    }
    pub(crate) fn clear_now_playing(&mut self, owner: NowPlayingOwner) {
        self.now_playing.clear(owner);
    }
    pub(crate) fn now_playing_owner(&self) -> Option<NowPlayingOwner> {
        self.now_playing.owner()
    }
    pub(crate) fn now_playing_metadata_matches(
        &self,
        owner: NowPlayingOwner,
        path: &Path,
        title: Option<&str>,
        album: Option<&str>,
        artist: Option<&str>,
    ) -> bool {
        self.now_playing
            .metadata_matches(owner, path, title, album, artist)
    }
    pub(crate) fn now_playing_artwork_source_matches(
        &self,
        owner: NowPlayingOwner,
        sidecar: Option<&Path>,
        settings: &crate::settings::Settings,
    ) -> bool {
        self.now_playing.source_matches(owner, sidecar, settings)
    }
    #[cfg(test)]
    pub(crate) fn set_now_playing_warning_for_test(&self, message: &str) {
        self.now_playing.core.warn(message.to_owned());
    }
    #[cfg(test)]
    pub(crate) fn now_playing_snapshot_for_test(&self) -> Arc<now_playing::NowPlayingSnapshot> {
        self.now_playing.core.snapshot()
    }
    pub(crate) fn take_now_playing_warning(&mut self) -> Option<String> {
        self.now_playing.take_warning()
    }

    /// Preference publication only; the host-control worker owns the current target.
    pub(crate) fn set_show_in_taskbar(&mut self, value: bool) {
        #[cfg(test)]
        {
            self.show_in_taskbar = value;
        }
        let _ = self.host_tx.send(HostCommand::SetTaskbar(value));
    }

    #[cfg(test)]
    pub(crate) fn show_in_taskbar(&self) -> bool {
        self.show_in_taskbar
    }

    pub fn set_main_hwnd(&self, hwnd: u64) {
        self.main_window.install(hwnd);
    }

    pub(crate) fn gui_gate(&self) -> Option<Arc<gui_gate::GuiGate>> {
        self.main_window.gate().ok()
    }

    pub(crate) fn auto_reader(&self) -> Option<gui_gate::AutoPresentationReader> {
        self.gui_gate().map(|gate| gate.auto_reader())
    }

    /// Called only after draining a successful logical start for an eligible
    /// local video. A stale fact is discarded without spending the session.
    pub(crate) fn try_auto_open(
        &mut self,
        success: gui_gate::AutoPresentationSnapshot,
        pos: Option<(i32, i32)>,
        size: Option<(u32, u32)>,
    ) -> bool {
        {
            let Some(gate) = self.gui_gate() else {
                return false;
            };
            if !success.allowed
                || success != gate.auto_snapshot()
                || !matches!(
                    self.runtime,
                    EffetuneRuntime::Idle
                        | EffetuneRuntime::Loading { .. }
                        | EffetuneRuntime::Running { .. }
                )
                || !self.auto_open.take()
            {
                return false;
            }
            let intent = ShowIntent::AutoVideo(AutoPermit {
                manual: show_permit(&self.main_window, &self.remote_session),
                projection: success,
            });
            match &mut self.runtime {
                EffetuneRuntime::Idle => {
                    self.start_load(LoadOrigin::AutoVideo, Some(intent), pos, size);
                }
                EffetuneRuntime::Loading {
                    open_gui_when_ready,
                    ..
                } => {
                    // Initial Startup may finish without a bridge for inert
                    // saved state. App's missing-cache Video/Audio open paths
                    // defer on media_startup_load_pending before creating any
                    // player, so that first load cannot receive a Playing fact.
                    // UserButton/AutoVideo loads always construct the bridge.
                    if !matches!(open_gui_when_ready, Some(ShowIntent::Manual(_))) {
                        *open_gui_when_ready = Some(intent);
                    }
                }
                EffetuneRuntime::Running { .. } => self.request_show_gui_with_permit(intent),
                _ => unreachable!(),
            }
            true
        }
    }

    pub(crate) fn set_keep_visible_when_minimized(&self, keep_visible: bool) {
        if let Ok(gate) = self.main_window.gate() {
            gate.set_keep_visible_when_minimized(keep_visible);
        }
    }

    #[cfg(test)]
    pub(crate) fn keep_visible_when_minimized(&self) -> bool {
        self.main_window
            .gate()
            .unwrap()
            .keep_visible_when_minimized()
    }

    pub(crate) fn set_remote_session_source(
        &self,
        handle: Option<crate::remote_ipc::session::SessionHandle>,
    ) {
        let mut source = self.remote_session.lock().unwrap();
        if let Some(previous) = source.take() {
            previous.set_gui_gate(None);
        }
        if let Some(handle) = &handle {
            if let Ok(gate) = self.main_window.gate() {
                handle.set_gui_gate(Some(gate));
            }
        }
        *source = handle;
    }

    pub fn set_remote_session(&mut self, active: bool) {
        if std::mem::replace(&mut self.remote_session_notified, active) == active {
            return;
        }
        if active
            && let EffetuneRuntime::Loading {
                open_gui_when_ready,
                ..
            } = &mut self.runtime
        {
            *open_gui_when_ready = None;
        }
        let _ = self.host_tx.send(HostCommand::ReconcileVisibility);
    }

    pub fn request_show_gui(&self) {
        self.request_show_gui_with_permit(ShowIntent::Manual(show_permit(
            &self.main_window,
            &self.remote_session,
        )));
    }

    pub fn request_show_gui_with_permit(&self, permit: ShowIntent) {
        self.request_show_gui_with_presenter(permit, |bridge| {
            let snapshot = crate::video::dsp::read_editor_ui_snapshot(&bridge.editor_ui_snapshot());
            snapshot
                .hwnd_pids
                .iter()
                .next()
                .is_some_and(|(&hwnd, &pid)| {
                    crate::video::dsp::foreground::activate_visible_editor(hwnd, pid)
                })
        });
    }

    fn request_show_gui_with_presenter(
        &self,
        permit: ShowIntent,
        activate_visible: impl FnOnce(&DspBridge) -> bool,
    ) {
        if remote_playback_active(&self.remote_session) {
            return;
        }
        if let Some(bridge) = self.bridge.as_ref() {
            // This path runs on the input/UI thread. It changes neither host
            // visibility nor its requested state; hidden/iconic editors still
            // need the checked worker/host show and restore lifecycle.
            if matches!(permit, ShowIntent::Manual(_))
                && let Ok(gate) = self.main_window.gate()
                && permit.allows(
                    show_permit(&self.main_window, &self.remote_session),
                    false,
                    bridge.main_window_is_minimized(),
                    &gate,
                )
                && activate_visible(bridge)
            {
                self.auto_open.note_show_result(
                    permit,
                    crate::video::dsp::bridge::GuiVisibilityOutcome::Shown,
                    &gate,
                );
                return;
            }
            crate::logger::log(format!("[EffeTune GUI] show via host intent={permit:?}"));
            let _ = self.host_tx.send(HostCommand::Show {
                bridge: Arc::clone(bridge),
                permit,
            });
        }
    }

    pub fn set_repaint_context(&self, ctx: &egui::Context) {
        let mut context = self.repaint_context.lock().unwrap();
        if context.is_none() {
            *context = Some(ctx.clone());
        }
    }

    pub fn startup(&mut self, pos: Option<(i32, i32)>, size: Option<(u32, u32)>) {
        self.start_load(LoadOrigin::Startup, None, pos, size);
    }

    pub fn click_idle(&mut self, pos: Option<(i32, i32)>, size: Option<(u32, u32)>) {
        let intent = ShowIntent::Manual(show_permit(&self.main_window, &self.remote_session));
        if let EffetuneRuntime::Loading {
            open_gui_when_ready,
            ..
        } = &mut self.runtime
        {
            *open_gui_when_ready = Some(intent);
        } else {
            self.start_load(LoadOrigin::UserButton, Some(intent), pos, size);
        }
    }

    fn start_load(
        &mut self,
        origin: LoadOrigin,
        open_gui_when_ready: Option<ShowIntent>,
        pos: Option<(i32, i32)>,
        size: Option<(u32, u32)>,
    ) {
        if !self.startup_gate.sound_allowed()
            || !self.runtime.can_start_load()
            || self.pending_load.is_some()
        {
            return;
        }
        let retry = match &self.runtime {
            EffetuneRuntime::Idle => None,
            EffetuneRuntime::Unavailable(reason) if reason.preparation_retryable() => {
                Some(reason.clone())
            }
            _ => return,
        };
        if let Err(error) = self.main_window.gate() {
            self.fail(EffetuneFailure::GuiFailed(format!(
                "presentation gate: {error}"
            )));
            return;
        }
        let bundle = self.bundle_path.clone();
        self.runtime = EffetuneRuntime::Loading {
            origin,
            open_gui_when_ready,
        };
        let captures = Arc::clone(&self.captures);
        let gui_failure_tx = self.gui_failure_tx.clone();
        let host_tx = self.host_tx.clone();
        let repaint_context = Arc::clone(&self.repaint_context);
        let path = crate::data_dir::get()
            .join("effetune")
            .join("mixwright-state.json");
        let (tx, rx) = mpsc::channel();
        self.pending_load = Some(rx);
        let startup_gate = Arc::clone(&self.startup_gate);
        let spawn = std::thread::Builder::new()
            .name("effetune-load".into())
            .spawn(move || {
                let _memory = crate::perf::memory::span("effetune_load");
                let bundle = if let Some(original) = retry {
                    let _memory = crate::perf::memory::span("effetune_bundle_resolve");
                    let UnavailableReason::BundlePreparationFailed {
                        ref rejected_generation,
                        ..
                    } = original
                    else {
                        unreachable!()
                    };
                    match resolve_bundle_for_retry(rejected_generation.as_deref()) {
                        Ok(path) => Ok(path),
                        Err(error)
                            if matches!(
                                error,
                                UnavailableReason::CpuUnsupported
                                    | UnavailableReason::PlatformUnsupported
                            ) =>
                        {
                            Err(error)
                        }
                        Err(error) => {
                            crate::logger::log(format!(
                                "[EffeTune] preparation retry unavailable: {error:?}"
                            ));
                            Err(original)
                        }
                    }
                } else {
                    bundle.ok_or_else(|| {
                        UnavailableReason::BundleMissing("resolved bundle path missing".into())
                    })
                };
                let result = complete_load(bundle, |bundle| {
                    load_worker(
                        bundle,
                        &path,
                        &captures,
                        origin,
                        pos,
                        size,
                        gui_failure_tx,
                        host_tx,
                        repaint_context.clone(),
                        startup_gate,
                    )
                });
                let _ = tx.send(result);
                wake_ui(&repaint_context);
            });
        if let Err(error) = spawn {
            self.pending_load = None;
            self.fail(EffetuneFailure::LoadFailed(format!(
                "load worker spawn: {error}"
            )));
        }
    }

    pub fn startup_pending(&self) -> bool {
        matches!(
            self.runtime,
            EffetuneRuntime::Loading {
                origin: LoadOrigin::Startup,
                ..
            }
        )
    }

    pub fn has_pending_ui_work(&self) -> bool {
        self.pending_load.is_some()
            || self.pending_capture.is_some()
            || !self.sound_pending_load.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn set_test_startup_completion(&mut self, result: Result<(), EffetuneFailure>) {
        let (tx, rx) = mpsc::channel();
        self.pending_load = Some(rx);
        tx.send(match result {
            Ok(()) => LoadCompletion::Loaded {
                bundle: self.bundle_path.clone().unwrap_or_default(),
                result: Ok(None),
            },
            Err(error) => LoadCompletion::Failed(error),
        })
        .unwrap();
    }

    #[cfg(test)]
    pub(crate) fn set_test_load_bridge_completion(&mut self, bridge: Arc<DspBridge>) {
        let (tx, rx) = mpsc::channel();
        self.pending_load = Some(rx);
        tx.send(LoadCompletion::Loaded {
            bundle: PathBuf::new(),
            result: Ok(Some(LoadDone { bridge })),
        })
        .unwrap();
    }

    pub fn poll(&mut self) -> bool {
        self.poll_sound_service();
        if let Ok(GuiFailure::Attach(detail)) = self.gui_failure_rx.try_recv() {
            self.fail(EffetuneFailure::GuiFailed(detail));
        }
        if let Ok(failure) = self.failure_rx.try_recv() {
            self.fail(failure);
        }
        if let Some(rx) = self.pending_load.as_ref() {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => Some(LoadCompletion::Failed(
                    EffetuneFailure::LoadFailed("load worker disconnected".into()),
                )),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.pending_load = None;
                match result {
                    LoadCompletion::Loaded { bundle, result } => {
                        self.bundle_path = Some(bundle);
                        match result {
                            Ok(Some(done)) => self.publish_running(done.bridge),
                            Ok(None) => self.runtime = EffetuneRuntime::Idle,
                            Err(error) => self.fail(error),
                        }
                    }
                    LoadCompletion::Unavailable(reason) => {
                        crate::logger::log(format!("[EffeTune] unavailable: {reason:?}"));
                        // Retryability belongs to the next explicit request,
                        // never to jobs waiting for this completed load.
                        self.reject_waiting_sound(reason.user_reason());
                        self.runtime = EffetuneRuntime::Unavailable(reason);
                    }
                    LoadCompletion::Failed(error) => self.fail(error),
                }
                self.poll_sound_service();
                return true;
            }
        }
        if let Some(rx) = self.pending_capture.as_ref() {
            match rx.try_recv() {
                Ok(Ok(_)) => self.pending_capture = None,
                Ok(Err(error)) => {
                    self.pending_capture = None;
                    if matches!(error, CaptureError::HostExited { .. }) {
                        self.fail(EffetuneFailure::HostLost(error.to_string()));
                    } else {
                        crate::logger::log(format!("[EffeTune] hide capture: {error}"));
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending_capture = None;
                    crate::logger::log("[EffeTune] capture worker disconnected");
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        false
    }

    /// UI-side typed admission seam. This method only enqueues;
    /// callers perform the shared settings permission check before admission.
    pub(crate) fn submit_sound(
        &mut self,
        request: sound_service::SoundRequest,
        client: &str,
        changes: Arc<crate::agent_ipc::changes::ChangeController>,
        user_latency_secs: f64,
        permit: Option<Arc<crate::agent_ipc::Permit>>,
    ) -> sound_service::SoundTicket {
        let (mut job, ticket) =
            sound_service::job(request, client, Arc::clone(&changes), user_latency_secs);
        job.permit = permit;
        self.sound_changes = Some(changes);
        self.sound_pending_load.push_back(job);
        self.poll_sound_service();
        ticket
    }

    fn poll_sound_service(&mut self) {
        if let Some(bridge) = &self.bridge {
            while let Some(release) = bridge.poll_sound_release() {
                if release.by == "user" {
                    if let Some(changes) = &self.sound_changes {
                        sound_service::user_released(changes);
                    }
                }
            }
        }
        if self.sound_pending_load.is_empty() {
            return;
        }
        match &self.runtime {
            EffetuneRuntime::Running { .. } => {
                while let Some(job) = self.sound_pending_load.pop_front() {
                    if let Some(bridge) = &self.bridge {
                        self.captures.enqueue_sound(job, Arc::clone(bridge));
                    } else {
                        sound_service::reject(job, sound_service::SoundError::Aborted);
                    }
                }
            }
            EffetuneRuntime::Loading { .. } => {}
            _ if self.runtime.can_start_load() && self.startup_gate.sound_allowed() => {
                self.start_load(LoadOrigin::SoundAgent, None, None, None);
            }
            _ => {
                let reason = match &self.runtime {
                    EffetuneRuntime::Failed(failure) => failure.user_reason(),
                    EffetuneRuntime::Unavailable(reason) => reason.user_reason(),
                    _ => "mIV Sound の起動処理中です",
                };
                self.reject_waiting_sound(reason);
            }
        }
    }

    fn reject_waiting_sound(&mut self, reason: &str) {
        while let Some(job) = self.sound_pending_load.pop_front() {
            sound_service::reject(job, sound_service::SoundError::Unavailable(reason.into()));
        }
    }

    pub(crate) fn sound_locked(&self) -> bool {
        self.bridge
            .as_ref()
            .is_some_and(|bridge| bridge.sound_locked())
    }

    pub fn capture_on_hide(&mut self) {
        if let Some(bridge) = self.bridge.as_ref() {
            match self.captures.request(Arc::clone(bridge)) {
                Ok(rx) => self.pending_capture = Some(rx),
                Err(error) => crate::logger::log(format!("[EffeTune] hide capture: {error}")),
            }
        }
    }

    pub fn effective_state(&self) -> Option<EffectiveState> {
        self.captures.latest_effective_state()
    }

    pub fn bridge(&self) -> Option<&Arc<DspBridge>> {
        self.bridge.as_ref()
    }

    fn publish_running(&mut self, bridge: Arc<DspBridge>) {
        self.now_playing.set_active(true);
        if let Ok(gate) = self.main_window.gate() {
            bridge.set_gui_gate(gate);
        }
        let _ = self
            .host_tx
            .send(HostCommand::RegisterBridge(Arc::downgrade(&bridge)));
        #[cfg(windows)]
        {
            let weak = Arc::downgrade(&bridge);
            let failure_tx = self.slot.failure_tx.lock().unwrap().as_ref().cloned();
            let repaint_context = Arc::clone(&self.repaint_context);
            let spawn = std::thread::Builder::new()
                .name("effetune-host-monitor".into())
                .spawn(move || {
                    while let Some(bridge) = weak.upgrade() {
                        if !bridge.is_enabled() {
                            break;
                        }
                        if let Some(code) = bridge.host_exit_code_after(Duration::from_secs(1)) {
                            if let Some(tx) = failure_tx.as_ref() {
                                let reason = if code
                                    == crate::video::dsp::bridge::STATE_WATCHDOG_EXIT_CODE
                                {
                                    "state watchdog expired".to_string()
                                } else {
                                    format!("host exited with code {code:#x}")
                                };
                                let _ = tx.send(EffetuneFailure::HostLost(reason));
                                wake_ui(&repaint_context);
                            }
                            break;
                        }
                    }
                });
            if let Err(error) = spawn {
                self.bridge = Some(bridge);
                self.fail(EffetuneFailure::LoadFailed(format!(
                    "host monitor worker spawn: {error}"
                )));
                return;
            }
        }
        self.next_audio_generation += 1;
        self.slot
            .publish(self.next_audio_generation, Arc::clone(&bridge));
        self.bridge = Some(bridge);
        self.runtime = EffetuneRuntime::Running {
            generation: self.next_audio_generation,
        };
    }

    pub fn bundle_path(&self) -> Option<&Path> {
        self.bundle_path.as_deref()
    }

    pub fn fail(&mut self, failure: EffetuneFailure) {
        if matches!(self.runtime, EffetuneRuntime::Failed(_)) {
            return;
        }
        crate::logger::log(format!("[EffeTune] failed: {failure:?}"));
        self.slot.clear();
        self.now_playing.set_active(false);
        self.pending_load = None;
        self.pending_capture = None;
        if let Some(bridge) = self.bridge.take() {
            if let Err(error) = self.host_tx.send(HostCommand::Disable(bridge)) {
                if let HostCommand::Disable(bridge) = error.0 {
                    std::thread::spawn(move || bridge.disable());
                }
            }
        }
        self.runtime = EffetuneRuntime::Failed(failure);
    }

    pub fn begin_exit_capture(&self) -> Option<ExitCaptureFence> {
        self.bridge
            .as_ref()
            .and_then(|bridge| self.captures.begin_final_capture(Arc::clone(bridge)))
    }

    pub fn finish_for_exit(&self, fence: Option<ExitCaptureFence>) {
        if let Some(fence) = fence {
            CaptureQueue::wait_final_capture(fence);
        }
    }
}

fn send_latest_now_playing(
    core: &now_playing::Core,
    destination: &std::sync::Weak<DspBridge>,
    sent_revision: &mut Option<u64>,
) {
    if !core.active() {
        return;
    }
    let Some(bridge) = destination.upgrade() else {
        return;
    };
    let snapshot = core.snapshot();
    if *sent_revision == Some(snapshot.revision) || !core.is_current(snapshot.revision) {
        return;
    }
    // A failed ordinary write is not an audio failure and is not retried by a timer.
    *sent_revision = Some(snapshot.revision);
    if let Err(error) = bridge.send_now_playing(&snapshot) {
        core.warn(format!("曲情報を送信できませんでした: {error}"));
    }
    // Start decoding only after the text snapshot crossed the ordered transport boundary.
    core.start_artwork();
}

/// Migration and the child bridge must use the same absolute storage root,
/// including when --data-dir itself is relative. Resolve on their workers;
/// do not canonicalize, since the selected directory may not exist yet.
fn sound_data_root(data_dir: &Path) -> Result<PathBuf, String> {
    std::path::absolute(data_dir)
        .map(|directory| directory.join("effetune"))
        .map_err(|error| format!("sound data root: {error}"))
}

#[cfg(test)]
pub(crate) fn new_bridge() -> Arc<DspBridge> {
    DspBridge::new_for_miv_sound(
        sound_data_root(&crate::data_dir::get()).expect("absolute fixture sound data root"),
    )
}

fn load_worker(
    bundle: &Path,
    path: &Path,
    captures: &CaptureQueue,
    origin: LoadOrigin,
    pos: Option<(i32, i32)>,
    size: Option<(u32, u32)>,
    gui_failure_tx: mpsc::Sender<GuiFailure>,
    host_tx: mpsc::Sender<HostCommand>,
    repaint_context: Arc<Mutex<Option<egui::Context>>>,
    startup_gate: Arc<startup::HostStartupGate>,
) -> Result<Option<LoadDone>, EffetuneFailure> {
    let saved = match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(EffetuneFailure::LoadFailed(format!("state read: {error}"))),
    };
    if origin == LoadOrigin::Startup && !startup_state_requires_load(saved.as_deref()) {
        return Ok(None);
    }
    if saved.as_ref().is_some_and(Vec::is_empty) {
        return Err(EffetuneFailure::RestoreFailed(
            "saved state is empty".into(),
        ));
    }
    let bridge = DspBridge::new_for_miv_sound_with_startup_gate(
        sound_data_root(&crate::data_dir::get()).map_err(EffetuneFailure::LoadFailed)?,
        startup_gate,
    );
    bridge.set_gui_failure_sink(gui_failure_tx.clone());
    let gui_repaint = Arc::clone(&repaint_context);
    bridge.set_gui_result_wake(Arc::new(move || wake_ui(&gui_repaint)));
    bridge.set_gui_command_dispatch(Arc::new(move |bridge, value| {
        if host_tx.send(HostCommand::Gui { bridge, value }).is_err() {
            let _ = gui_failure_tx.send(GuiFailure::Attach(
                "host control worker disconnected".into(),
            ));
            wake_ui(&repaint_context);
        }
    }));
    bridge.enable().map_err(EffetuneFailure::LoadFailed)?;
    let state = saved
        .as_ref()
        .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes));
    let path_string = bundle.to_string_lossy();
    crate::video::audio_device::load_running_plugin(
        crate::video::audio_device::PluginLoadEntry::Effetune,
        &*bridge,
        crate::video::audio_device::PluginLoad {
            path: &path_string,
            block_size: 480,
            bypass: false,
            hidden: true,
            state: state.as_deref(),
            position: pos,
            size: size,
        },
    )
    .map_err(|error| {
        if state.is_some() && error.contains("restore_state") {
            EffetuneFailure::RestoreFailed(error)
        } else {
            EffetuneFailure::LoadFailed(error)
        }
    })?;
    // A freshly loaded bridge contains only warmup silence. When published during
    // playback, it is used directly without going through a handoff.
    let rx = captures
        .request_initial(Arc::clone(&bridge), saved.is_some())
        .map_err(|error| EffetuneFailure::LoadFailed(error.to_string()))?;
    match rx.recv_timeout(INITIAL_CAPTURE_WAIT) {
        Ok(Ok(_)) => {}
        Ok(Err(CaptureError::HostExited { watchdog })) => {
            return Err(EffetuneFailure::HostLost(format!(
                "initial capture: {}",
                CaptureError::HostExited { watchdog }
            )));
        }
        Ok(Err(error)) => {
            return Err(EffetuneFailure::LoadFailed(format!(
                "initial capture: {error}"
            )));
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            return Err(EffetuneFailure::LoadFailed(format!(
                "initial capture: {}",
                CaptureError::CallerDeadline
            )));
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            return Err(EffetuneFailure::LoadFailed(
                "initial capture worker disconnected".into(),
            ));
        }
    }
    Ok(Some(LoadDone { bridge }))
}

fn startup_state_requires_load(saved: Option<&[u8]>) -> bool {
    saved.is_some_and(|bytes| EffectiveState::from_bytes(bytes) != EffectiveState::Inert)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_data_root_resolves_relative_data_dir_without_creating_it() {
        // Like --data-dir, this path is intentionally relative. No global CWD
        // or environment changes are needed, so parallel tests remain isolated.
        let fixture = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
        let relative = PathBuf::from(fixture.path().file_name().unwrap()).join("new-profile");
        let expected = fixture.path().join("new-profile").join("effetune");
        assert!(!relative.is_absolute());
        assert!(!expected.exists());
        let actual = sound_data_root(&relative).unwrap();
        assert!(actual.is_absolute());
        assert_eq!(actual, expected);
        assert!(!actual.exists());
    }

    #[test]
    fn sound_data_root_preserves_an_absolute_data_dir() {
        let fixture = tempfile::tempdir().unwrap();
        let absolute = fixture.path().join("sound profile");
        assert_eq!(
            sound_data_root(&absolute).unwrap(),
            absolute.join("effetune")
        );
    }

    fn auto_test_controller() -> EffetuneController {
        let mut controller = EffetuneController::new();
        let gate = controller.gui_gate().unwrap();
        gate.set_auto_factor(gui_gate::AutoSuppression::SettingOff, false);
        gate.set_auto_factor(gui_gate::AutoSuppression::RootHidden, false);
        controller.runtime = EffetuneRuntime::Loading {
            origin: LoadOrigin::Startup,
            open_gui_when_ready: None,
        };
        controller
    }

    #[test]
    fn auto_success_preserves_revision_and_spends_one_shared_opportunity() {
        let mut controller = auto_test_controller();
        let success = controller.auto_reader().unwrap().snapshot();
        assert!(controller.try_auto_open(success, None, None));
        let EffetuneRuntime::Loading {
            open_gui_when_ready: Some(ShowIntent::AutoVideo(permit)),
            ..
        } = controller.runtime
        else {
            panic!("automatic intent missing");
        };
        assert_eq!(permit.projection, success);
        assert!(!controller.try_auto_open(success, None, None));
    }

    #[test]
    fn undrained_success_after_every_suppression_round_trip_does_not_spend() {
        for factor in [
            gui_gate::AutoSuppression::SettingOff,
            gui_gate::AutoSuppression::RootHidden,
            gui_gate::AutoSuppression::Fullscreen,
            gui_gate::AutoSuppression::Minimized,
            gui_gate::AutoSuppression::RemoteBlocked,
        ] {
            let mut controller = auto_test_controller();
            let gate = controller.gui_gate().unwrap();
            let success = gate.auto_snapshot();
            gate.set_auto_factor(factor, true);
            let blocked_success = gate.auto_snapshot();
            gate.set_auto_factor(factor, false);
            assert!(!controller.try_auto_open(success, None, None));
            assert!(!controller.try_auto_open(blocked_success, None, None));
            assert!(!controller.auto_open.spent.load(Ordering::Acquire));
            assert!(controller.try_auto_open(gate.auto_snapshot(), None, None));
        }
    }

    #[test]
    fn manual_loading_intent_wins_and_successful_manual_ack_spends_auto() {
        let mut controller = auto_test_controller();
        controller.click_idle(None, None);
        let EffetuneRuntime::Loading {
            open_gui_when_ready: Some(ShowIntent::Manual(manual)),
            ..
        } = controller.runtime
        else {
            panic!("manual intent missing");
        };
        let gate = controller.gui_gate().unwrap();
        assert!(controller.try_auto_open(gate.auto_snapshot(), None, None));
        assert!(matches!(
            controller.runtime,
            EffetuneRuntime::Loading {
                open_gui_when_ready: Some(ShowIntent::Manual(_)),
                ..
            }
        ));
        for factor in [
            gui_gate::AutoSuppression::SettingOff,
            gui_gate::AutoSuppression::RootHidden,
            gui_gate::AutoSuppression::Fullscreen,
        ] {
            gate.set_auto_factor(factor, true);
            assert!(ShowIntent::Manual(manual).allows(manual, false, false, &gate));
            gate.set_auto_factor(factor, false);
        }
        let mut controller = auto_test_controller();
        let manual = ShowIntent::Manual(show_permit(
            &controller.main_window,
            &controller.remote_session,
        ));
        for outcome in [
            crate::video::dsp::bridge::GuiVisibilityOutcome::Cancelled,
            crate::video::dsp::bridge::GuiVisibilityOutcome::Hidden,
            crate::video::dsp::bridge::GuiVisibilityOutcome::Error,
        ] {
            controller
                .auto_open
                .note_show_result(manual, outcome, &controller.gui_gate().unwrap());
            assert!(!controller.auto_open.spent.load(Ordering::Acquire));
        }
        controller.auto_open.note_show_result(
            manual,
            crate::video::dsp::bridge::GuiVisibilityOutcome::Shown,
            &controller.gui_gate().unwrap(),
        );
        assert!(!controller.try_auto_open(
            controller.gui_gate().unwrap().auto_snapshot(),
            None,
            None
        ));
    }

    #[test]
    fn queued_manual_success_revokes_previously_accepted_unshown_auto() {
        let mut controller = auto_test_controller();
        let gate = controller.gui_gate().unwrap();
        let success = gate.auto_snapshot();
        assert!(controller.try_auto_open(success, None, None));
        let EffetuneRuntime::Loading {
            open_gui_when_ready: Some(auto),
            ..
        } = controller.runtime
        else {
            panic!("automatic intent missing");
        };
        let manual = show_permit(&controller.main_window, &controller.remote_session);
        assert!(auto.allows(manual, false, false, &gate));
        controller.auto_open.note_show_result(
            ShowIntent::Manual(manual),
            crate::video::dsp::bridge::GuiVisibilityOutcome::Shown,
            &gate,
        );
        assert!(gate.auto_snapshot().allowed);
        assert_ne!(success.revision, gate.auto_snapshot().revision);
        assert!(!auto.allows(manual, false, false, &gate));
        assert!(ShowIntent::Manual(manual).allows(manual, false, false, &gate));
        assert!(!controller.try_auto_open(gate.auto_snapshot(), None, None));
    }

    #[test]
    #[cfg(feature = "portable")]
    fn portable_accepts_auto_video_with_eligible_projection() {
        let mut controller = EffetuneController::new();
        let gate = controller.gui_gate().unwrap();
        gate.set_auto_factor(gui_gate::AutoSuppression::SettingOff, false);
        gate.set_auto_factor(gui_gate::AutoSuppression::RootHidden, false);
        controller.runtime = EffetuneRuntime::Loading {
            origin: LoadOrigin::Startup,
            open_gui_when_ready: None,
        };
        assert!(controller.try_auto_open(gate.auto_snapshot(), None, None));
        assert!(controller.auto_open.spent.load(Ordering::Acquire));
    }

    #[test]
    fn process_generation_pin_survives_path_consumers_and_failed_load() {
        let temp = tempfile::tempdir().unwrap();
        let version = temp.path().join("runtime/4.3.0");
        let root = version.join("effetune").join("aaaaaaaaaaaa-Abc123");
        let bundle = root.join(BUNDLE_NAME);
        fs::create_dir_all(&bundle).unwrap();
        let owner = std::sync::OnceLock::new();
        let path = retain_process_generation(&owner, bundle.clone()).unwrap();
        assert!(crate::runtime_locks::exclusive(&root, crate::runtime_locks::IN_USE).is_err());
        let completion = complete_load(Ok(path), |_| {
            Err(EffetuneFailure::LoadFailed("fixture".into()))
        });
        drop(completion);
        // Controller completion/host lifetime cannot release the process pin.
        assert!(crate::runtime_locks::exclusive(&root, crate::runtime_locks::IN_USE).is_err());
        assert_eq!(
            retain_process_generation(&owner, bundle.clone()).unwrap(),
            bundle
        );
        #[cfg(windows)]
        assert!(
            retain_process_generation(
                &owner,
                version
                    .join("effetune")
                    .join("aaaaaaaaaaaa-aBC123")
                    .join(BUNDLE_NAME)
            )
            .is_ok()
        );
        drop(owner);
        assert!(crate::runtime_locks::exclusive(&root, crate::runtime_locks::IN_USE).is_ok());
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn process_generation_pin_is_installed_by_retry_only_once() {
        let temp = tempfile::tempdir().unwrap();
        let version = temp.path().join("runtime/4.3.0");
        let container = version.join("effetune");
        fs::create_dir_all(&container).unwrap();
        let owner = std::sync::OnceLock::new();
        // An unresolved startup leaves no successful owner; no retry load begins.
        assert!(
            retain_process_generation(
                &owner,
                container.join("aaaaaaaaaaaa-Abc123").join(BUNDLE_NAME)
            )
            .is_err()
        );
        assert!(owner.get().is_none());
        let first = "aaaaaaaaaaaa-Abc123";
        let second = "bbbbbbbbbbbb-Def456";
        for name in [first, second] {
            fs::create_dir_all(container.join(name).join(BUNDLE_NAME)).unwrap();
        }
        fs::write(
            container.join("current"),
            bundle_location::encode_pointer(first).unwrap(),
        )
        .unwrap();
        let retry = resolve_retry_at(&version, None).unwrap();
        assert!(retain_process_generation(&owner, retry).is_ok());
        fs::write(
            container.join("current"),
            bundle_location::encode_pointer(second).unwrap(),
        )
        .unwrap();
        assert!(
            retain_process_generation(&owner, resolve_retry_at(&version, None).unwrap()).is_err()
        );
        assert!(
            crate::runtime_locks::exclusive(&container.join(first), crate::runtime_locks::IN_USE)
                .is_err()
        );
        assert!(
            crate::runtime_locks::exclusive(&container.join(second), crate::runtime_locks::IN_USE)
                .is_ok()
        );
    }

    #[test]
    fn manual_visible_editor_activates_on_caller_without_host_show_or_visibility_mutation() {
        let mut controller = auto_test_controller();
        let (host_tx, host_rx) = mpsc::channel();
        controller.host_tx = host_tx;
        let bridge = new_bridge();
        let (host, _commands, _events) = crate::video::dsp::bridge::Bridge::fake_host_for_test();
        bridge.install_fake_host_for_test(host);
        bridge.mark_enabled_without_bridge_for_test();
        controller.publish_running(Arc::clone(&bridge));
        assert!(matches!(
            host_rx.try_recv(),
            Ok(HostCommand::RegisterBridge(_))
        ));
        let gate = controller.gui_gate().unwrap();
        let before = gate.auto_snapshot();
        let intent = ShowIntent::Manual(show_permit(
            &controller.main_window,
            &controller.remote_session,
        ));
        let caller = std::thread::current().id();
        let visibility = bridge.slot(0).unwrap().gui_visible;
        controller.request_show_gui_with_presenter(intent, |target| {
            assert!(std::ptr::eq(target, bridge.as_ref()));
            assert_eq!(std::thread::current().id(), caller);
            true // Native boundary reports an existing visible, restored HWND.
        });
        assert!(host_rx.try_recv().is_err());
        assert_eq!(bridge.slot(0).unwrap().gui_visible, visibility);
        assert!(controller.slot.snapshot().is_some());
        assert!(controller.auto_open.spent.load(Ordering::Acquire));
        assert_ne!(gate.auto_snapshot().revision, before.revision);
    }

    #[test]
    fn hidden_editor_and_auto_show_keep_checked_host_delivery() {
        let mut controller = auto_test_controller();
        let (host_tx, host_rx) = mpsc::channel();
        controller.host_tx = host_tx;
        let bridge = new_bridge();
        let (host, _commands, _events) = crate::video::dsp::bridge::Bridge::fake_host_for_test();
        bridge.install_fake_host_for_test(host);
        bridge.mark_enabled_without_bridge_for_test();
        controller.publish_running(Arc::clone(&bridge));
        assert!(matches!(
            host_rx.try_recv(),
            Ok(HostCommand::RegisterBridge(_))
        ));
        let manual = show_permit(&controller.main_window, &controller.remote_session);
        controller.request_show_gui_with_presenter(ShowIntent::Manual(manual), |_| false);
        assert!(
            matches!(host_rx.try_recv(), Ok(HostCommand::Show { permit: ShowIntent::Manual(value), .. }) if value == manual)
        );
        assert!(!controller.auto_open.spent.load(Ordering::Acquire));
        let auto = AutoPermit {
            manual,
            projection: controller.gui_gate().unwrap().auto_snapshot(),
        };
        controller.request_show_gui_with_presenter(ShowIntent::AutoVideo(auto), |_| {
            panic!("AutoVideo must never foreground on the UI thread")
        });
        assert!(
            matches!(host_rx.try_recv(), Ok(HostCommand::Show { permit: ShowIntent::AutoVideo(value), .. }) if value == auto)
        );
        assert!(host_rx.try_recv().is_err());
        assert!(!bridge.slot(0).unwrap().gui_visible);
    }

    #[test]
    fn revoked_manual_intent_never_activates_a_visible_editor() {
        let mut controller = auto_test_controller();
        let (host_tx, _host_rx) = mpsc::channel();
        controller.host_tx = host_tx;
        let bridge = new_bridge();
        bridge.mark_enabled_without_bridge_for_test();
        controller.publish_running(bridge);
        let manual = show_permit(&controller.main_window, &controller.remote_session);
        controller.gui_gate().unwrap().note_minimized();
        controller.request_show_gui_with_presenter(ShowIntent::Manual(manual), |_| {
            panic!("revoked request must remain checked by host")
        });
        assert!(!controller.auto_open.spent.load(Ordering::Acquire));
    }

    #[test]
    fn toolbar_only_shows_or_activates_and_close_preserves_position_and_dsp() {
        use crate::video::dsp::bridge::{GuiVisibilityOutcome, NormalScreenRect};
        let mut app = crate::app::setup_app_for_test();
        let (host_tx, host_rx) = mpsc::channel();
        app.effetune.host_tx = host_tx;
        let bridge = new_bridge();
        let (host, _commands, events) = crate::video::dsp::bridge::Bridge::fake_host_for_test();
        bridge.install_fake_host_for_test(host);
        bridge.mark_enabled_without_bridge_for_test();
        bridge.set_gui_hwnd(0, 41);
        app.effetune.publish_running(Arc::clone(&bridge));
        assert!(matches!(
            host_rx.try_recv(),
            Ok(HostCommand::RegisterBridge(_))
        ));
        app.effetune.captures.latest.lock().unwrap().effective = Some(EffectiveState::Effective);

        for (request_id, outcome, label) in [
            (1, GuiVisibilityOutcome::Hidden, "hidden -> show"),
            (2, GuiVisibilityOutcome::Shown, "visible behind -> activate"),
            (
                3,
                GuiVisibilityOutcome::Shown,
                "visible in front -> remain visible",
            ),
        ] {
            events.emit(crate::video::dsp::Event::GuiVisibilityResult {
                request_id,
                slot_id: 0,
                outcome,
            });
            bridge.pump_gui_signals();
            let visible = bridge.slot(0).unwrap().gui_visible;
            app.effetune_toolbar_click();
            let Ok(HostCommand::Show {
                bridge: requested,
                permit: ShowIntent::Manual(_),
            }) = host_rx.try_recv()
            else {
                panic!("{label}: expected one explicit Show/Activate request");
            };
            assert!(Arc::ptr_eq(&requested, &bridge));
            assert!(host_rx.try_recv().is_err());
            // UI dispatch never hides or publishes a pretend host result.
            assert_eq!(bridge.slot(0).unwrap().gui_visible, visible, "{label}");
            assert!(app.effetune_toolbar_active());
        }

        let normal_rect = NormalScreenRect {
            x: -1700,
            y: 160,
            outer_width: 730,
            outer_height: 550,
        };
        events.emit(crate::video::dsp::Event::GuiUserHidden {
            slot_id: 0,
            container_hwnd: 41,
            normal_rect: Some(normal_rect),
        });
        let changes = bridge.pump_gui_signals();
        assert_eq!(changes.user_hidden_paths, ["fake-host"]);
        assert!(!bridge.slot(0).unwrap().gui_visible);
        let position = bridge.snapshot_all_window_positions();
        assert_eq!(position, [("fake-host".into(), -1700, 160, 730, 550)]);
        assert!(app.effetune.slot.snapshot().is_some()); // Close only hides; DSP stays published.
        assert!(app.effetune_toolbar_active());
        assert!(
            app.effetune_toolbar_tooltip()
                .contains("表示して前面に出します")
        );
        assert!(app.effetune_toolbar_tooltip().contains("タイトルバーの ×"));
        assert!(
            app.effetune_toolbar_tooltip()
                .contains("点灯は音響調整が有効")
        );
        app.effetune_toolbar_click();
        assert!(matches!(host_rx.try_recv(), Ok(HostCommand::Show { .. })));
        assert_eq!(bridge.snapshot_all_window_positions(), position);
        events.emit(crate::video::dsp::Event::GuiVisibilityResult {
            request_id: 4,
            slot_id: 0,
            outcome: GuiVisibilityOutcome::Shown,
        });
        bridge.pump_gui_signals();
        assert!(bridge.slot(0).unwrap().gui_visible);
        assert_eq!(bridge.snapshot_all_window_positions(), position);
        assert!(app.effetune_toolbar_active());
    }

    #[test]
    fn pending_show_is_revoked_by_current_or_completed_suppression() {
        let permit = ShowPermit {
            minimize_sequence: 1,
            remote_acquisition: Some(2),
        };
        assert!(permit.allows(permit, false, false));
        assert!(!permit.allows(permit, true, false));
        assert!(!permit.allows(permit, false, true));
        // A complete hide/restore interval during attach still revokes this open.
        assert!(!permit.allows(
            ShowPermit {
                minimize_sequence: 2,
                ..permit
            },
            false,
            false
        ));
        assert!(!permit.allows(
            ShowPermit {
                remote_acquisition: Some(3),
                ..permit
            },
            false,
            false
        ));
        assert!(!permit.allows(
            ShowPermit {
                remote_acquisition: None,
                ..permit
            },
            false,
            false
        ));
    }

    #[test]
    fn remote_acquisition_cancels_pending_open_and_blocks_show() {
        let mut controller = EffetuneController::new();
        let handle = crate::remote_ipc::session::SessionHandle::new();
        controller.set_remote_session_source(Some(handle.clone()));
        handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "phone".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        let (tx, rx) = mpsc::channel();
        controller.host_tx = tx;
        controller.bridge = Some(DspBridge::new());
        controller.runtime = EffetuneRuntime::Loading {
            origin: LoadOrigin::UserButton,
            open_gui_when_ready: Some(ShowIntent::Manual(show_permit(
                &controller.main_window,
                &controller.remote_session,
            ))),
        };
        controller.set_remote_session(true);
        assert!(matches!(
            rx.try_recv(),
            Ok(HostCommand::ReconcileVisibility)
        ));
        assert!(matches!(
            controller.runtime,
            EffetuneRuntime::Loading {
                open_gui_when_ready: None,
                ..
            }
        ));
        controller.request_show_gui();
        assert!(rx.try_recv().is_err());
        let generation = handle.snapshot().generation;
        assert!(handle.abort_acquire_barrier(generation));
        controller.request_show_gui();
        assert!(rx.try_recv().is_err()); // Drain still holds playback.
        assert!(handle.complete_app_drain(generation));
        controller.set_remote_session(false);
        assert!(matches!(
            rx.try_recv(),
            Ok(HostCommand::ReconcileVisibility)
        ));
        // Release itself never requests a previously hidden editor to open.
        assert!(rx.try_recv().is_err());
        controller.request_show_gui();
        assert!(matches!(rx.try_recv(), Ok(HostCommand::Show { .. })));
    }

    #[test]
    fn worker_remote_reader_observes_acquisition_before_ui_notification() {
        let mut controller = EffetuneController::new();
        let handle = crate::remote_ipc::session::SessionHandle::new();
        controller.set_remote_session_source(Some(handle.clone()));
        assert!(!remote_playback_active(&controller.remote_session));
        handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "phone".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert!(!controller.remote_session_notified);
        assert!(remote_playback_active(&controller.remote_session));
        let gate = controller.main_window.gate().unwrap();
        assert_eq!(gate.remote() & 1, 1);
        let issued = gui_gate::GuiGate::remote_token(Some(0));
        let generation = handle.snapshot().generation;
        assert!(handle.abort_acquire_barrier(generation));
        assert!(handle.complete_app_drain(generation));
        // The GUI task sees the completed acquisition despite no UI notification.
        assert_ne!(gate.remote(), issued);
        assert_eq!(gate.remote() & 1, 0);
        controller.set_remote_session_source(None);
        assert_eq!(gate.remote(), 0);
        handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "old-detached-source".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert_eq!(gate.remote(), 0); // Old source cannot publish into a later binding.
        assert!(!remote_playback_active(&controller.remote_session));
        // A detached source cannot keep suppression latched on another session.
        controller.set_remote_session(false);
    }

    // Fixture shape: Frieve-A/effetune-mixwright v0.12.0,
    // src/bridge/state_codec.cpp, StateCodec::encode. The formatVersion=1
    // shape was observed with v0.11.1; appVersion is informational to mIV.
    // No v0.12.0 product/plugin launch is claimed by this fixture.
    fn fixture(a: &str, b: &str, current: &str, bypass: bool) -> Vec<u8> {
        format!(r#"{{"appVersion":"0.12.0","formatVersion":1,"pipelineA":{a},"pipelineB":{b},"currentPipeline":"{current}","masterBypass":{bypass},"oversampling":{{"factor":1,"phase":"linear","quality":"medium"}},"ui":{{"columns":1,"zoom":1}}}}"#).into_bytes()
    }

    #[test]
    fn effective_state_follows_selected_pipeline_and_section_gate() {
        let effect = r#"[{"name":"Gain","enabled":true}]"#;
        let disabled_section =
            r#"[{"name":"Section","enabled":false},{"name":"Gain","enabled":true}]"#;
        assert_eq!(
            EffectiveState::from_bytes(&fixture("[]", "[]", "A", false)),
            EffectiveState::Inert
        );
        assert_eq!(
            EffectiveState::from_bytes(&fixture("[]", "null", "A", false)),
            EffectiveState::Inert
        );
        assert_eq!(
            EffectiveState::from_bytes(&fixture(effect, "[]", "A", true)),
            EffectiveState::Inert
        );
        assert_eq!(
            EffectiveState::from_bytes(&fixture(effect, "[]", "A", false)),
            EffectiveState::Effective
        );
        assert_eq!(
            EffectiveState::from_bytes(&fixture(effect, "[]", "B", false)),
            EffectiveState::Inert
        );
        assert_eq!(
            EffectiveState::from_bytes(&fixture(disabled_section, "[]", "A", false)),
            EffectiveState::Inert
        );
        assert!(matches!(
            EffectiveState::from_bytes(b"{"),
            EffectiveState::Unparseable(_)
        ));
        assert!(matches!(
            EffectiveState::from_bytes(br#"{"formatVersion":2}"#),
            EffectiveState::Unparseable(_)
        ));
    }

    #[test]
    fn bundle_resolution_never_uses_working_directory_on_exe_error() {
        let error = resolve_bundle_from_exe(Err(std::io::Error::other("unavailable")));
        assert!(
            matches!(error, Err(UnavailableReason::BundleMissing(reason)) if reason.contains("current_exe"))
        );
    }

    #[test]
    fn bundle_resolution_requires_bundle_beside_the_executable() {
        let temp = tempfile::tempdir().unwrap();
        let exe = temp.path().join("mimageviewer-core.exe");
        assert!(matches!(
            resolve_bundle_from_exe(Ok(exe.clone())),
            Err(UnavailableReason::BundleMissing(_))
        ));
        let bundle = temp.path().join("effetune").join(BUNDLE_NAME);
        std::fs::create_dir_all(&bundle).unwrap();
        assert_eq!(resolve_bundle_from_exe(Ok(exe)).unwrap(), bundle);
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn bundle_resolution_pins_the_verified_generation_and_surfaces_preparation_failure() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path();
        let container = parent.join("effetune");
        let first = format!("{}-Abc123", "a".repeat(bundle_location::FINGERPRINT_LENGTH));
        let second = format!("{}-Def456", "b".repeat(bundle_location::FINGERPRINT_LENGTH));
        for name in [&first, &second] {
            std::fs::create_dir_all(container.join(name).join(BUNDLE_NAME)).unwrap();
        }
        std::fs::write(
            container.join(bundle_location::POINTER_FILE),
            bundle_location::encode_pointer(&first).unwrap(),
        )
        .unwrap();
        let resolved = resolve_bundle_at(parent, Some(&first), None).unwrap();
        std::fs::write(
            container.join(bundle_location::POINTER_FILE),
            bundle_location::encode_pointer(&second).unwrap(),
        )
        .unwrap();
        assert_eq!(
            resolve_bundle_at(parent, Some(&first), None).unwrap(),
            resolved
        );
        assert_eq!(
            resolve_bundle_at(parent, None, None).unwrap(),
            container.join(&second).join(BUNDLE_NAME)
        );
        let failure =
            resolve_bundle_at(parent, Some(&first), Some("publish: access denied")).unwrap_err();
        assert!(
            matches!(failure, UnavailableReason::BundlePreparationFailed { ref reason, .. } if reason.contains("access denied"))
        );
        assert!(failure.user_reason().contains("準備できません"));
        // Corrupt pointers must not silently select the old legacy tree.
        std::fs::create_dir_all(container.join(BUNDLE_NAME)).unwrap();
        std::fs::write(
            container.join(bundle_location::POINTER_FILE),
            "effetune-v2\n../outside\n",
        )
        .unwrap();
        assert!(matches!(
            resolve_bundle_at(parent, None, None),
            Err(UnavailableReason::BundlePreparationFailed { .. })
        ));
        assert!(resolve_bundle_at(parent, Some("../outside"), None).is_err());
    }

    #[test]
    #[cfg(not(feature = "portable"))]
    fn preparation_retry_rejects_old_generation_and_consumes_a_later_publication() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path();
        let container = parent.join("effetune");
        std::fs::create_dir_all(container.join(BUNDLE_NAME)).unwrap();
        assert!(resolve_retry_at(parent, None).is_err()); // No legacy fallback.
        let first = format!("{}-Abc123", "a".repeat(bundle_location::FINGERPRINT_LENGTH));
        let second = format!("{}-Def456", "b".repeat(bundle_location::FINGERPRINT_LENGTH));
        for generation in [&first, &second] {
            std::fs::create_dir_all(container.join(generation).join(BUNDLE_NAME)).unwrap();
        }
        std::fs::write(
            container.join(bundle_location::POINTER_FILE),
            bundle_location::encode_pointer(&first).unwrap(),
        )
        .unwrap();
        assert!(resolve_retry_at(parent, Some(&first)).is_err());
        let original = UnavailableReason::BundlePreparationFailed {
            reason: "publisher timeout".into(),
            rejected_generation: Some(first.clone()),
        };
        assert!(original.preparation_retryable());
        assert!(EffetuneRuntime::Unavailable(original.clone()).can_start_load());
        assert!(!EffetuneRuntime::Unavailable(UnavailableReason::CpuUnsupported).can_start_load());
        let mut controller = EffetuneController::new();
        let (tx, rx) = mpsc::channel();
        controller.pending_load = Some(rx);
        controller.runtime = EffetuneRuntime::Loading {
            origin: LoadOrigin::UserButton,
            open_gui_when_ready: None,
        };
        tx.send(complete_load(Err(original.clone()), |_| {
            panic!("unavailable preparation must never invoke the host loader")
        }))
        .unwrap();
        assert!(controller.poll());
        assert_eq!(controller.runtime, EffetuneRuntime::Unavailable(original));
        assert!(controller.bundle_path().is_none());
        std::fs::write(
            container.join(bundle_location::POINTER_FILE),
            bundle_location::encode_pointer(&second).unwrap(),
        )
        .unwrap();
        let published = container.join(&second).join(BUNDLE_NAME);
        let (tx, rx) = mpsc::channel();
        controller.pending_load = Some(rx);
        controller.runtime = EffetuneRuntime::Loading {
            origin: LoadOrigin::Startup,
            open_gui_when_ready: None,
        };
        tx.send(complete_load(
            resolve_retry_at(parent, Some(&first)),
            |path| {
                assert_eq!(path, published);
                Ok(None) // An inert startup state, without constructing a VST host.
            },
        ))
        .unwrap();
        assert!(controller.poll());
        assert_eq!(controller.runtime, EffetuneRuntime::Idle);
        assert_eq!(controller.bundle_path(), Some(published.as_path()));
        assert!(!controller.startup_pending());
        let long = UnavailableReason::preparation_failed(format!(
            "{}: fixture",
            bundle_location::PATH_TOO_LONG_MARKER
        ));
        assert!(long.user_reason().contains("パスが長すぎます"));
    }

    #[test]
    fn startup_state_load_rule_and_controller_failure_transitions() {
        assert!(!startup_state_requires_load(None));
        assert!(!startup_state_requires_load(Some(&fixture(
            "[]", "[]", "A", false
        ))));
        assert!(startup_state_requires_load(Some(&fixture(
            r#"[{"name":"Gain","enabled":true}]"#,
            "[]",
            "A",
            false,
        ))));
        assert!(startup_state_requires_load(Some(b"broken state")));

        for failure in [
            EffetuneFailure::LoadFailed("load".into()),
            EffetuneFailure::RestoreFailed("restore".into()),
            EffetuneFailure::ProcessFailed("process".into()),
            EffetuneFailure::HostLost("host".into()),
            EffetuneFailure::GuiFailed("attach".into()),
        ] {
            let mut controller = EffetuneController::new();
            controller.runtime = EffetuneRuntime::Loading {
                origin: LoadOrigin::Startup,
                open_gui_when_ready: None,
            };
            controller.publish_running(DspBridge::new());
            assert!(controller.slot.snapshot().is_some());
            controller.fail(failure.clone());
            assert_eq!(controller.runtime, EffetuneRuntime::Failed(failure));
            assert!(controller.slot.snapshot().is_none());
        }
    }

    #[test]
    fn state_writer_replaces_without_reusing_temp_name() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("mixwright-state.json");
        write_state_atomic(&state, b"first", |temp, path| fs::rename(temp, path)).unwrap();
        write_state_atomic(&state, b"second", |temp, path| fs::rename(temp, path)).unwrap();
        assert_eq!(fs::read(state).unwrap(), b"second");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn initial_capture_without_saved_state_stays_unknown_until_the_window_closes() {
        initial_capture_confirmation_transition(false);
    }

    #[test]
    fn initial_capture_with_saved_state_is_confirmed_immediately() {
        initial_capture_confirmation_transition(true);
    }

    fn initial_capture_confirmation_transition(has_saved_state: bool) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mixwright-state.json");
        let initial = if has_saved_state {
            fixture(r#"[{"name":"Volume","enabled":true}]"#, "[]", "A", false)
        } else {
            fixture("[]", "[]", "A", false)
        };
        let closed = fixture(
            r#"[{"name":"Volume","enabled":true},{"name":"Level Meter","enabled":true}]"#,
            "[]",
            "A",
            false,
        );
        let initial_reply = initial.clone();
        let closed_reply = closed.clone();
        let calls = AtomicU64::new(0);
        let queue = CaptureQueue::new_with_capture(path.clone(), move |_| {
            Ok(if calls.fetch_add(1, Ordering::AcqRel) == 0 {
                initial_reply.clone()
            } else {
                closed_reply.clone()
            })
        });
        let mut app = crate::app::setup_app_for_test();
        app.effetune.captures = Arc::new(queue);
        let bridge = new_bridge();
        app.effetune.publish_running(Arc::clone(&bridge));
        let result = app
            .effetune
            .captures
            .request_initial(bridge, has_saved_state)
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(result, initial);
        assert_eq!(
            fs::read(&path).unwrap(),
            initial,
            "provisional capture still preserves the bytes"
        );
        assert_eq!(
            app.effetune.effective_state(),
            has_saved_state.then_some(EffectiveState::Effective)
        );
        assert_eq!(app.effetune_toolbar_active(), has_saved_state);
        if !has_saved_state {
            assert!(app.effetune_toolbar_tooltip().contains("未確認"));
            assert!(!app.effetune_toolbar_tooltip().contains("エフェクトが無い"));
        }
        app.effetune.capture_on_hide();
        app.effetune
            .pending_capture
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(
            app.effetune.effective_state(),
            Some(EffectiveState::Effective)
        );
        assert!(app.effetune_toolbar_active());
        assert!(
            app.effetune_toolbar_tooltip()
                .contains("音響調整は有効です")
        );
        assert_eq!(fs::read(&path).unwrap(), closed);
    }

    #[test]
    fn audio_effects_hud_state_derives_unconfigured_configured_and_bypassed() {
        let mut app = crate::app::setup_app_for_test();
        let state = app.audio_effects_hud_state();
        assert!(!state.configured && !state.bypassed);
        app.effetune.runtime = EffetuneRuntime::Running { generation: 7 };
        app.effetune.captures.latest.lock().unwrap().effective = Some(EffectiveState::Effective);
        let state = app.audio_effects_hud_state();
        assert!(state.configured && !state.bypassed);
        app.toggle_audio_effects_bypass(
            &egui::Context::default(),
            crate::app::VideoKeyActionSurface::EguiMusic,
        );
        let state = app.audio_effects_hud_state();
        assert!(state.configured && state.bypassed);
        app.effetune.runtime = EffetuneRuntime::Idle;
        let state = app.audio_effects_hud_state();
        assert!(!state.configured && state.bypassed);
    }

    #[test]
    fn audio_effects_toolbar_restore_bracket_key_avoids_nested_parentheses() {
        let mut app = crate::app::setup_app_for_test();
        app.toggle_audio_effects_bypass(
            &egui::Context::default(),
            crate::app::VideoKeyActionSurface::EguiMusic,
        );
        for (binding, expected) in [
            ("]", "(キー ] または操作バーの FX で戻します)"),
            ("[", "(キー [ または操作バーの FX で戻します)"),
            ("Shift+M", "([Shift+M] または操作バーの FX で戻します)"),
        ] {
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "[FsVideo]\nVideoAudioEffectsToggle = {binding}\n"
            ));
            let tooltip = app.effetune_toolbar_tooltip();
            assert!(tooltip.contains(expected), "{tooltip}");
            assert!(!tooltip.contains("((キー:"), "{tooltip}");
        }
    }

    #[test]
    fn audio_effects_toolbar_bypass_replaces_running_status_and_covers_idle() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.effetune.runtime = EffetuneRuntime::Running { generation: 7 };
        app.effetune.captures.latest.lock().unwrap().effective = Some(EffectiveState::Effective);
        assert!(app.effetune_toolbar_active());
        app.toggle_audio_effects_bypass(&ctx, crate::app::VideoKeyActionSurface::EguiMusic);
        assert!(!app.effetune_toolbar_active());
        let tooltip = app.effetune_toolbar_tooltip();
        assert!(tooltip.contains("一時的にオフ"));
        assert!(!tooltip.contains("音響調整は有効です"));
        app.effetune.runtime = EffetuneRuntime::Idle;
        assert!(app.effetune_toolbar_tooltip().contains("一時的にオフ"));
        app.toggle_audio_effects_bypass(&ctx, crate::app::VideoKeyActionSurface::EguiMusic);
        assert!(!app.effetune_toolbar_tooltip().contains("一時的にオフ"));
        // Key hints follow the current binding with the UI arrow notation (§1.1145).
        app.toggle_audio_effects_bypass(&ctx, crate::app::VideoKeyActionSurface::EguiMusic);
        app.keymap = crate::keymap::Keymap::from_ini_str(
            "[FsVideo]\nVideoAudioEffectsToggle = Ctrl+Alt+Left\n",
        );
        let tooltip = app.effetune_toolbar_tooltip();
        assert!(
            tooltip.contains("[Ctrl+Alt+←] または操作バーの FX"),
            "{tooltip}"
        );
        app.keymap =
            crate::keymap::Keymap::from_ini_str("[FsVideo]\nVideoAudioEffectsToggle = none\n");
        let tooltip = app.effetune_toolbar_tooltip();
        assert!(tooltip.contains("(操作バーの FX で戻します)"), "{tooltip}");
    }

    #[test]
    fn older_capture_cannot_replace_newer_state_or_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mixwright-state.json");
        let latest = Mutex::new(LatestCapture::default());
        let publication = PublicationGate::default();
        publish_capture_state(
            &latest,
            &path,
            2,
            b"new",
            Some(EffectiveState::Effective),
            &publication,
        )
        .unwrap();
        publish_capture_state(
            &latest,
            &path,
            1,
            b"old",
            Some(EffectiveState::Inert),
            &publication,
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(latest.lock().unwrap().generation, 2);
        assert_eq!(
            latest.lock().unwrap().effective,
            Some(EffectiveState::Effective)
        );
        let directory_target = dir.path().join("directory-target");
        fs::create_dir(&directory_target).unwrap();
        let error = publish_capture_state(
            &latest,
            &directory_target,
            3,
            b"not written",
            Some(EffectiveState::Inert),
            &publication,
        );
        assert!(error.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(latest.lock().unwrap().generation, 2);
    }

    #[test]
    fn expired_exit_fence_does_not_wait_for_a_stalled_capture() {
        let (_tx, rx) = mpsc::channel();
        let fence = ExitCaptureFence {
            bridge: DspBridge::new(),
            rx,
            deadline: Instant::now(),
            publication: Arc::new(PublicationGate::default()),
        };
        let start = Instant::now();
        CaptureQueue::wait_final_capture(fence);
        assert!(start.elapsed() < Duration::from_millis(100));
    }

    struct LatencyUiProcessor(AtomicU64);
    impl crate::video::dsp::TestAudioProcessor for LatencyUiProcessor {
        fn reset(&self) -> Result<(), String> {
            Ok(())
        }
        fn latency(&self) -> u32 {
            self.0.load(Ordering::Acquire) as u32
        }
        fn process(&self, input: &[f32], output: &mut [f32]) -> Result<(), String> {
            output.copy_from_slice(input);
            Ok(())
        }
    }

    fn latency_ui_app() -> (crate::app::AppTestEnvForTest, Arc<LatencyUiProcessor>) {
        let mut app = crate::app::setup_app_for_test();
        let processor = Arc::new(LatencyUiProcessor(AtomicU64::new(107_520)));
        let bridge = new_bridge();
        bridge.install_audio_processor_for_test(processor.clone());
        app.effetune.publish_running(bridge);
        app.effetune.captures.latest.lock().unwrap().effective = Some(EffectiveState::Effective);
        app.feedback_toasts_for_test.clear();
        (app, processor)
    }

    #[test]
    fn latency_ui_startup_and_transitions_emit_once_with_correct_severity() {
        let (mut app, processor) = latency_ui_app();
        app.poll_effetune_latency();
        app.poll_effetune_latency();
        assert_eq!(app.feedback_toasts_for_test.len(), 1);
        assert_eq!(
            app.feedback_toasts_for_test[0].1,
            crate::feedback::FeedbackKind::Warning
        );
        assert_eq!(
            app.feedback_toasts_for_test[0].0,
            composition::latency_text(224, true)
        );
        processor.0.store(0, Ordering::Release);
        app.poll_effetune_latency();
        app.poll_effetune_latency();
        assert_eq!(app.feedback_toasts_for_test.len(), 2);
        assert_eq!(
            app.feedback_toasts_for_test[1].1,
            crate::feedback::FeedbackKind::Info
        );
        assert_eq!(
            app.feedback_toasts_for_test[1].0,
            "音の遅れが上限内に戻りました。"
        );
        processor.0.store(107_520, Ordering::Release);
        app.poll_effetune_latency();
        app.effetune.runtime = EffetuneRuntime::Idle;
        app.poll_effetune_latency();
        assert_eq!(app.feedback_toasts_for_test.len(), 3);
    }

    #[test]
    fn latency_ui_button_stays_available_unlit_and_tooltip_keeps_fx_line() {
        let (mut app, _) = latency_ui_app();
        assert!(app.effetune_toolbar_available());
        assert!(!app.effetune_toolbar_active());
        assert!(!app.audio_effects_hud_state().configured);
        assert_eq!(
            app.effetune_toolbar_tooltip(),
            composition::latency_text(224, false)
        );
        app.toggle_audio_effects_bypass(
            &egui::Context::default(),
            crate::app::VideoKeyActionSurface::EguiMusic,
        );
        let tooltip = app.effetune_toolbar_tooltip();
        assert!(tooltip.contains(&composition::latency_text(224, false)));
        assert!(tooltip.contains("一時的にオフ"));
        assert!(app.effetune_toolbar_available());
    }

    #[test]
    fn latency_ui_remote_tooltip_takes_priority_over_latency_explanation() {
        let (mut app, _) = latency_ui_app();
        assert!(app.effetune_latency_exceeded().is_some());
        let handle = crate::remote_ipc::session::SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "latency-tooltip".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert_eq!(
            app.effetune_toolbar_tooltip(),
            "リモート接続中は音響調整の窓を表示できません。接続が終了すると、表示していた窓が戻ります"
        );
    }

    #[test]
    fn latency_over_limit_hide_and_exit_still_capture_saved_configuration() {
        let (mut app, _) = latency_ui_app();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mixwright-state.json");
        let state = fixture(r#"[{"name":"Gain","enabled":true}]"#, "[]", "A", false);
        let reply = Arc::new(Mutex::new(state.clone()));
        let capture_reply = Arc::clone(&reply);
        app.effetune.captures = Arc::new(CaptureQueue::new_with_capture(path.clone(), move |_| {
            Ok(capture_reply.lock().unwrap().clone())
        }));
        assert!(app.effetune_latency_exceeded().is_some());
        app.effetune.capture_on_hide();
        app.effetune
            .pending_capture
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), state);
        let exit_state = fixture(r#"[{"name":"Gain","enabled":true}]"#, "[]", "B", false);
        assert_ne!(state, exit_state);
        *reply.lock().unwrap() = exit_state.clone();
        let fence = app.effetune.begin_exit_capture();
        assert!(fence.is_some());
        app.effetune.finish_for_exit(fence);
        assert_eq!(fs::read(&path).unwrap(), exit_state);
        assert!(matches!(
            app.effetune.runtime,
            EffetuneRuntime::Running { .. }
        ));
    }

    #[test]
    fn latency_stale_is_cleared_on_publish_clear_and_successful_reset() {
        let slot = EffetuneAudioSlot::default();
        slot.publish(1, DspBridge::new());
        assert!(slot.admit(0.0, 2.1).is_err());
        assert!(slot.is_stale());
        assert!(!slot.tail_allowed(0.0, 0.1));
        assert!(
            slot.reset_if_admitted(0.0, 0.1, || Err("reset failed".into()))
                .is_err()
        );
        assert!(slot.is_stale());
        assert!(
            !slot
                .reset_if_admitted(0.0, 2.1, || panic!("must skip reset"))
                .unwrap()
        );
        assert!(slot.reset_if_admitted(0.0, 0.1, || Ok(())).unwrap());
        assert!(!slot.is_stale());
        assert!(slot.admit(0.0, 2.1).is_err());
        slot.publish(2, DspBridge::new());
        assert!(!slot.is_stale());
        assert!(slot.admit(0.0, 2.1).is_err());
        slot.clear();
        assert!(!slot.is_stale());
    }

    #[test]
    fn pump_failure_is_reported_once_and_stops_that_generation_immediately() {
        let slot = EffetuneAudioSlot::default();
        let (tx, rx) = mpsc::channel();
        *slot.failure_tx.lock().unwrap() = Some(tx);
        slot.publish(7, DspBridge::new());
        assert!(slot.snapshot().is_some());
        slot.report_failure_once(7, EffetuneFailure::ProcessFailed("first".into()));
        slot.report_failure_once(7, EffetuneFailure::ProcessFailed("fixture".into()));
        assert!(slot.snapshot().is_none());
        assert_eq!(
            rx.try_recv().unwrap(),
            EffetuneFailure::ProcessFailed("first".into())
        );
        assert!(rx.try_recv().is_err());
        slot.publish(8, DspBridge::new());
        assert!(slot.snapshot().is_some());
        slot.report_failure_once(7, EffetuneFailure::ProcessFailed("stale".into()));
        assert!(slot.snapshot().is_some());
    }

    #[test]
    fn gui_failure_uses_controller_transition_and_queues_host_cleanup() {
        let mut controller = EffetuneController::new();
        let (host_tx, host_rx) = mpsc::channel();
        controller.host_tx = host_tx;
        controller.publish_running(DspBridge::new());
        controller
            .gui_failure_tx
            .send(GuiFailure::Attach("fixture attach error".into()))
            .unwrap();
        controller.poll();
        assert_eq!(
            controller.runtime,
            EffetuneRuntime::Failed(EffetuneFailure::GuiFailed("fixture attach error".into()))
        );
        assert!(controller.slot.snapshot().is_none());
        assert!(matches!(
            host_rx.try_recv(),
            Ok(HostCommand::RegisterBridge(_))
        ));
        assert!(matches!(host_rx.try_recv(), Ok(HostCommand::Disable(_))));
    }

    #[test]
    fn exit_fence_rejects_a_capture_waiting_before_file_commit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mixwright-state.json");
        fs::write(&path, b"previous").unwrap();
        let publication = Arc::new(PublicationGate::default());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let writer_gate = Arc::clone(&publication);
        let writer_path = path.clone();
        let writer = std::thread::spawn(move || {
            write_state_atomic(&writer_path, b"late", |temp, path| {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                writer_gate.commit_with(|| fs::rename(temp, path))
            })
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        publication.expire();
        release_tx.send(()).unwrap();
        assert_eq!(
            writer.join().unwrap().unwrap_err().kind(),
            std::io::ErrorKind::TimedOut
        );
        assert_eq!(fs::read(&path).unwrap(), b"previous");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn admitted_replacement_does_not_hold_exit_fence_past_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mixwright-state.json");
        fs::write(&path, b"previous").unwrap();
        let gate = Arc::new(PublicationGate::default());
        let writer_gate = Arc::clone(&gate);
        let writer_path = path.clone();
        let (decided_tx, decided_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let writer = std::thread::spawn(move || {
            write_state_atomic(&writer_path, b"committed", |temp, path| {
                writer_gate.commit_with(|| {
                    decided_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    fs::rename(temp, path)
                })
            })
        });
        decided_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let deadline = Instant::now() + Duration::from_millis(30);
        let exit_gate = Arc::clone(&gate);
        let (exit_done_tx, exit_done_rx) = mpsc::channel();
        let exit = std::thread::spawn(move || {
            let started = Instant::now();
            exit_gate.begin_exit(deadline);
            let (_reply_tx, reply_rx) = mpsc::channel();
            CaptureQueue::wait_final_capture(ExitCaptureFence {
                bridge: DspBridge::new(),
                rx: reply_rx,
                deadline,
                publication: exit_gate,
            });
            exit_done_tx.send(started.elapsed()).unwrap();
        });
        let exit_elapsed = exit_done_rx.recv_timeout(Duration::from_millis(200));
        assert_eq!(fs::read(&path).unwrap(), b"previous");
        release_tx.send(()).unwrap();
        writer.join().unwrap().unwrap();
        exit.join().unwrap();
        assert!(exit_elapsed.unwrap() < Duration::from_millis(200));
        assert_eq!(fs::read(&path).unwrap(), b"committed");
        assert_eq!(
            gate.commit_with(|| fs::write(&path, b"too late"))
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::TimedOut
        );
    }

    #[test]
    fn close_cancels_queued_fake_capture_and_blocks_running_capture_publication() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mixwright-state.json");
        fs::write(&path, b"previous").unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let calls = Arc::new(AtomicU64::new(0));
        let closing = Arc::new(AtomicBool::new(false));
        let worker_calls = Arc::clone(&calls);
        let worker_closing = Arc::clone(&closing);
        let queue = CaptureQueue::new_with_capture(path.clone(), move |_| {
            if worker_calls.fetch_add(1, Ordering::AcqRel) == 0 {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(fixture("[]", "[]", "A", false))
            } else if worker_closing.load(Ordering::Acquire) {
                Err(CaptureError::Interrupted("queued capture cancelled".into()))
            } else {
                unreachable!("queued job ran before the running capture completed")
            }
        });
        let bridge = DspBridge::new();
        let running = queue.request(Arc::clone(&bridge)).unwrap();
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let queued = queue.request(Arc::clone(&bridge)).unwrap();
        let mut fence = queue.begin_final_capture(bridge).unwrap();
        fence.deadline = Instant::now();
        closing.store(true, Ordering::Release);
        CaptureQueue::wait_final_capture(fence);
        release_tx.send(()).unwrap();
        assert!(matches!(
            running.recv_timeout(Duration::from_secs(2)).unwrap(),
            Err(CaptureError::Persistence(_))
        ));
        assert_eq!(
            queued.recv_timeout(Duration::from_secs(2)).unwrap(),
            Err(CaptureError::Interrupted("queued capture cancelled".into()))
        );
        assert_eq!(fs::read(path).unwrap(), b"previous");
    }
}

#[cfg(test)]
pub(crate) mod delivery_tests;
