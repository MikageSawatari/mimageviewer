use crate::ui_dialogs::steady_modal;
use mimageviewer_ipc::{
    RemoteAdjustmentReadOnlyState, RemoteAdjustmentScope, RemoteAdjustmentState,
    RemoteAiModelCatalog, RemoteAiModelOption, RemoteFinalCoverSpreadPreference, RemoteItemState,
    RemoteReadingDirection, RemoteSessionIdentity, RemoteSingletonSpreadEndpoint,
    RemoteSingletonSpreadPlacementPreference, RemoteSpreadMode, RemoteSubresource,
    RemoteWebFeatureStatus, RemoteWriteError, RemoteWriteErrorCode, RemoteWriteRequest,
    RemoteWriteResponse, RemoteWriteResult, SessionConnectionKind, SessionResponse, SessionStatus,
    TailnetProbe, VideoStreamControlAction, VideoStreamEndBehavior, VideoStreamError,
    VideoStreamErrorCode,
};
use qrcode::{Color, QrCode};

use crate::video::stream::session::{
    RemoteVideoStreamingSession, StreamGenerationStatus, StreamReconcile, StreamingGeneration,
};

use super::session::{
    ActiveSessionSnapshot, ClaimedRemoteUiRequest, ClaimedRemoteWrite, ClaimedVideoStreamUiRequest,
    PublishedVideoStream, RemoteStreamingControlError, SessionHandle, UiWriteOutcome,
    VideoStreamPlaybackState, VideoStreamUiOutcome, VideoStreamUiRequest,
};
use super::video_stream::{VideoStreamStartBudget, VideoStreamStartStage};

const REMOTE_ACQUIRE_BARRIER_LOG_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
const REMOTE_ACQUIRE_BARRIER_LOG_INTERVAL: std::time::Duration = std::time::Duration::from_secs(10);
const REMOTE_ACQUIRE_BARRIER_ABORT_AFTER: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Default)]
struct RemoteVideoProgressOrder {
    generation: u64,
    newest_by_path: std::collections::HashMap<String, u64>,
}

impl RemoteVideoProgressOrder {
    fn accept(&mut self, generation: u64, path: &std::path::Path, sequence: u64) -> bool {
        if self.generation != generation {
            self.generation = generation;
            self.newest_by_path.clear();
        }
        let key = crate::adjustment_db::normalize_path(path);
        if self
            .newest_by_path
            .get(&key)
            .is_some_and(|newest| sequence <= *newest)
        {
            return false;
        }
        self.newest_by_path.insert(key, sequence);
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemoteAcquireBarrierDecision {
    Finish,
    Wait,
    AbortCloseFailure,
    AbortTimeout,
}

fn remote_acquire_barrier_decision(
    close_state: crate::app::LocalViewerCloseState,
    ai_quiesced: bool,
    composition_editor_quiesced: bool,
    elapsed: std::time::Duration,
) -> RemoteAcquireBarrierDecision {
    use crate::app::LocalViewerCloseState;
    match close_state {
        LocalViewerCloseState::Failed(_) => RemoteAcquireBarrierDecision::AbortCloseFailure,
        LocalViewerCloseState::Closed if ai_quiesced && composition_editor_quiesced => {
            RemoteAcquireBarrierDecision::Finish
        }
        _ if elapsed >= REMOTE_ACQUIRE_BARRIER_ABORT_AFTER => {
            RemoteAcquireBarrierDecision::AbortTimeout
        }
        _ => RemoteAcquireBarrierDecision::Wait,
    }
}
const REMOTE_ENABLE_WARNING_PREFIX: &str = "リモート閲覧を有効にすると、";
const REMOTE_ENABLE_WARNING_EMPHASIS: &str = "すべてのドライブについて、mIV で表示できるファイル";
const REMOTE_ENABLE_WARNING_SUFFIX: &str =
    "が、この PC の Tailscale アドレスへ接続でき、PIN を知っている人から見えるようになります。";
const REMOTE_MANUAL_URL: &str = "https://mikage.to/mimageviewer/manual/tut-remote.html";
const REMOTE_TAILSCALE_DOWNLOAD_URL: &str = "https://tailscale.com/download/windows";
const REMOTE_TAILSCALE_DNS_URL: &str = "https://console.tailscale.com/admin/dns";
const REMOTE_TAILSCALE_MACHINES_URL: &str = "https://console.tailscale.com/admin/machines";
const REMOTE_KEY_EXPIRY_WARNING_DAYS: i64 = 30;

#[derive(Default)]
pub(crate) struct RemoteSessionUiState {
    handle: Option<SessionHandle>,
    final_exit_control: Option<super::RemoteIpcServerControl>,
    /// Process-global settings-family reader owner. It belongs to the Remote server lifetime,
    /// not to any mounted/detached viewer context.
    settings_reader_control: Option<super::RemoteSettingsReaderControl>,
    remote_service_status: Option<super::RemoteServiceStatus>,
    remote_service_control: Option<super::RemoteServiceControl>,
    last_acquisition_sequence: u64,
    last_control_return_sequence: u64,
    pending_local_display: Option<PendingLocalDisplay>,
    /// Last writer-accepted Remote position, consumed only at a real local return.
    recorded_book_positions: std::collections::HashMap<
        crate::book_resume_key::BookResumeKey,
        crate::book_resume_db::ReadingPosition,
    >,
    paused_animation_restore_key: Option<String>,
    pending_bookmark_writes: std::collections::HashMap<u64, PendingRemoteBookmarkWrite>,
    pending_reading_writes: Vec<PendingRemoteReadingWrite>,
    pending_resume_reads: Vec<PendingRemoteResumeRead>,
    connection_dialog: Option<RemoteConnectionDialogState>,
    // Unlike the dialog-owned PIN and tailscale receivers, logout completion must outlive the
    // window because a successful secret rotation still has to disconnect local control.
    session_logout: RemoteSessionLogoutState,
    video_stream: Option<AppRemoteVideoStreamState>,
    local_ai_lease: Option<RemoteLocalAiLease>,
    acquire_barrier_diagnostics: RemoteAcquireBarrierDiagnostics,
    video_progress_order: RemoteVideoProgressOrder,
}

impl RemoteSessionUiState {
    pub(crate) fn has_pending_bookmark_writes(&self) -> bool {
        self.pending_bookmark_writes.values().any(|pending| {
            !matches!(
                pending.kind,
                PendingRemoteBookmarkWriteKind::ReadState { .. }
            )
        }) || !self.pending_reading_writes.is_empty()
    }
}

impl Drop for RemoteSessionUiState {
    fn drop(&mut self) {
        if let Some(control) = self.final_exit_control.as_ref() {
            control.begin_app_exit();
        }
        let Some(handle) = self.handle.take() else {
            return;
        };
        let generation = handle.retire_app_admission();
        drop(RemoteAppDrainLease {
            pending_ui: handle.close_ui_request_admission_and_take_pending(),
            video_stream: self.video_stream.take(),
            pending_bookmark_writes: std::mem::take(&mut self.pending_bookmark_writes),
            pending_local_display: self.pending_local_display.take(),
            pending_reading_writes: std::mem::take(&mut self.pending_reading_writes),
            pending_resume_reads: std::mem::take(&mut self.pending_resume_reads),
            handle,
            generation,
        });
    }
}

struct RemoteConnectionDialogState {
    pin_editor: RemotePinEditorState,
    tailnet_probe: RemoteTailnetProbeState,
    tailscale_serve_setup: RemoteTailscaleServeSetupState,
}

enum RemotePinEditorState {
    Hidden,
    Editing {
        input: String,
        error: Option<String>,
        request_focus: bool,
    },
    Saving {
        receiver: super::service::RemotePinUpdateReceiver,
    },
}

enum RemoteTailscaleServeSetupState {
    Idle,
    Running {
        receiver: super::service::RemoteTailscaleServeReceiver,
    },
    Finished(Result<(), String>),
}

enum RemoteTailnetProbeState {
    Idle,
    Running {
        receiver: super::service::RemoteTailnetProbeReceiver,
        previous: Option<TailnetProbe>,
    },
    Finished(TailnetProbe),
    Failed {
        error: String,
        previous: Option<TailnetProbe>,
    },
}

impl RemoteTailnetProbeState {
    fn probe(&self) -> Option<&TailnetProbe> {
        match self {
            Self::Running { previous, .. } | Self::Failed { previous, .. } => previous.as_ref(),
            Self::Finished(probe) => Some(probe),
            Self::Idle => None,
        }
    }

    fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }

    fn start(&mut self, request: Result<super::service::RemoteTailnetProbeReceiver, String>) {
        let previous = self.probe().cloned();
        *self = match request {
            Ok(receiver) => Self::Running { receiver, previous },
            Err(error) => Self::Failed { error, previous },
        };
    }
}

enum RemoteSessionLogoutState {
    Idle,
    Confirming,
    Running {
        receiver: super::service::RemoteSessionSecretRotationReceiver,
    },
    Finished(Result<(), String>),
}

#[cfg(test)]
impl crate::app::App {
    pub(crate) fn dialog_stability_remote_logout(&mut self) {
        self.open_remote_connection_dialog();
        self.remote_session_ui.session_logout = RemoteSessionLogoutState::Confirming;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemoteSessionLogoutPhase {
    Idle,
    Confirming,
    Running,
    FinishedSuccess,
    FinishedError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemoteSessionLogoutEvent {
    RequestConfirmation,
    Confirm,
    Cancel,
    StartFailed,
    FinishSuccess,
    FinishError,
    DialogClosed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RemoteSessionLogoutTransition {
    phase: RemoteSessionLogoutPhase,
    disconnect_local: bool,
}

fn remote_session_logout_transition(
    phase: RemoteSessionLogoutPhase,
    event: RemoteSessionLogoutEvent,
) -> Option<RemoteSessionLogoutTransition> {
    let transition = |phase| RemoteSessionLogoutTransition {
        phase,
        disconnect_local: false,
    };
    match (phase, event) {
        (
            RemoteSessionLogoutPhase::Idle
            | RemoteSessionLogoutPhase::FinishedSuccess
            | RemoteSessionLogoutPhase::FinishedError,
            RemoteSessionLogoutEvent::RequestConfirmation,
        ) => Some(transition(RemoteSessionLogoutPhase::Confirming)),
        (RemoteSessionLogoutPhase::Confirming, RemoteSessionLogoutEvent::Confirm) => {
            Some(transition(RemoteSessionLogoutPhase::Running))
        }
        (RemoteSessionLogoutPhase::Confirming, RemoteSessionLogoutEvent::Cancel) => {
            Some(transition(RemoteSessionLogoutPhase::Idle))
        }
        (RemoteSessionLogoutPhase::Confirming, RemoteSessionLogoutEvent::StartFailed)
        | (RemoteSessionLogoutPhase::Running, RemoteSessionLogoutEvent::FinishError) => {
            Some(transition(RemoteSessionLogoutPhase::FinishedError))
        }
        (RemoteSessionLogoutPhase::Running, RemoteSessionLogoutEvent::FinishSuccess) => {
            Some(RemoteSessionLogoutTransition {
                phase: RemoteSessionLogoutPhase::FinishedSuccess,
                disconnect_local: true,
            })
        }
        (RemoteSessionLogoutPhase::Idle, RemoteSessionLogoutEvent::DialogClosed) => {
            Some(transition(RemoteSessionLogoutPhase::Idle))
        }
        (RemoteSessionLogoutPhase::Confirming, RemoteSessionLogoutEvent::DialogClosed) => {
            Some(transition(RemoteSessionLogoutPhase::Idle))
        }
        (RemoteSessionLogoutPhase::Running, RemoteSessionLogoutEvent::DialogClosed) => {
            Some(transition(RemoteSessionLogoutPhase::Running))
        }
        (RemoteSessionLogoutPhase::FinishedSuccess, RemoteSessionLogoutEvent::DialogClosed) => {
            Some(transition(RemoteSessionLogoutPhase::Idle))
        }
        // 失敗はここで消さない。「もう一度試す」と一緒に残し、利用者が retry するまで見える。
        (RemoteSessionLogoutPhase::FinishedError, RemoteSessionLogoutEvent::DialogClosed) => {
            Some(transition(RemoteSessionLogoutPhase::FinishedError))
        }
        _ => None,
    }
}

impl Default for RemoteSessionLogoutState {
    fn default() -> Self {
        Self::Idle
    }
}

impl RemoteSessionLogoutState {
    fn phase(&self) -> RemoteSessionLogoutPhase {
        match self {
            Self::Idle => RemoteSessionLogoutPhase::Idle,
            Self::Confirming => RemoteSessionLogoutPhase::Confirming,
            Self::Running { .. } => RemoteSessionLogoutPhase::Running,
            Self::Finished(Ok(())) => RemoteSessionLogoutPhase::FinishedSuccess,
            Self::Finished(Err(_)) => RemoteSessionLogoutPhase::FinishedError,
        }
    }

    fn request_confirmation(&mut self) {
        debug_assert_eq!(
            remote_session_logout_transition(
                self.phase(),
                RemoteSessionLogoutEvent::RequestConfirmation,
            ),
            Some(RemoteSessionLogoutTransition {
                phase: RemoteSessionLogoutPhase::Confirming,
                disconnect_local: false,
            })
        );
        *self = Self::Confirming;
    }

    fn cancel_confirmation(&mut self) {
        debug_assert_eq!(
            remote_session_logout_transition(self.phase(), RemoteSessionLogoutEvent::Cancel,),
            Some(RemoteSessionLogoutTransition {
                phase: RemoteSessionLogoutPhase::Idle,
                disconnect_local: false,
            })
        );
        *self = Self::Idle;
    }

    fn start(
        &mut self,
        result: Result<super::service::RemoteSessionSecretRotationReceiver, String>,
    ) {
        let event = if result.is_ok() {
            RemoteSessionLogoutEvent::Confirm
        } else {
            RemoteSessionLogoutEvent::StartFailed
        };
        debug_assert!(remote_session_logout_transition(self.phase(), event).is_some());
        *self = match result {
            Ok(receiver) => Self::Running { receiver },
            Err(error) => Self::Finished(Err(error)),
        };
    }

    fn finish(&mut self, result: Result<(), String>) -> bool {
        let event = if result.is_ok() {
            RemoteSessionLogoutEvent::FinishSuccess
        } else {
            RemoteSessionLogoutEvent::FinishError
        };
        let transition = remote_session_logout_transition(self.phase(), event)
            .expect("only a running logout can finish");
        *self = Self::Finished(result);
        transition.disconnect_local
    }

    fn dialog_closed(&mut self) {
        let transition =
            remote_session_logout_transition(self.phase(), RemoteSessionLogoutEvent::DialogClosed)
                .expect("every logout state defines dialog-close behavior");
        match transition.phase {
            RemoteSessionLogoutPhase::Idle => *self = Self::Idle,
            RemoteSessionLogoutPhase::Running
            | RemoteSessionLogoutPhase::FinishedError
            | RemoteSessionLogoutPhase::Confirming
            | RemoteSessionLogoutPhase::FinishedSuccess => {}
        }
    }
}

impl RemoteConnectionDialogState {
    fn new(pin_configured: bool) -> Self {
        Self {
            pin_editor: if pin_configured {
                RemotePinEditorState::Hidden
            } else {
                RemotePinEditorState::Editing {
                    input: String::new(),
                    error: None,
                    request_focus: true,
                }
            },
            tailnet_probe: RemoteTailnetProbeState::Idle,
            tailscale_serve_setup: RemoteTailscaleServeSetupState::Idle,
        }
    }
}

fn remote_enable_action_allowed(pin_configured: bool) -> bool {
    pin_configured
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RemoteTailscaleServeElements {
    show_setup_button: bool,
    setup_button_enabled: bool,
    show_conflict_warning: bool,
    show_unsupported_path_warning: bool,
    show_unknown_message: bool,
    show_removal_note: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RemoteTailnetElements {
    show_install_guidance: bool,
    show_state_unreadable: bool,
    show_details: bool,
    serve: RemoteTailscaleServeElements,
}

fn remote_tailnet_elements(probe: &TailnetProbe) -> RemoteTailnetElements {
    let cli_found = probe.cli_found;
    RemoteTailnetElements {
        show_install_guidance: !cli_found,
        show_state_unreadable: cli_found
            && (probe.serve == RemoteWebFeatureStatus::Unknown
                || probe.https_certificate == RemoteWebFeatureStatus::Unknown),
        show_details: cli_found,
        serve: remote_tailscale_serve_elements(
            probe.serve,
            probe.https_certificate,
            probe.serve_conflict.is_some(),
            probe.serve_unsupported_path.is_some(),
        ),
    }
}

fn remote_tailscale_serve_elements(
    serve_status: RemoteWebFeatureStatus,
    https_certificate: RemoteWebFeatureStatus,
    has_conflict: bool,
    has_unsupported_path: bool,
) -> RemoteTailscaleServeElements {
    match serve_status {
        RemoteWebFeatureStatus::Configured => RemoteTailscaleServeElements {
            show_setup_button: false,
            setup_button_enabled: false,
            show_conflict_warning: false,
            show_unsupported_path_warning: false,
            show_unknown_message: false,
            show_removal_note: true,
        },
        RemoteWebFeatureStatus::NotConfigured => RemoteTailscaleServeElements {
            show_setup_button: true,
            setup_button_enabled: https_certificate != RemoteWebFeatureStatus::NotConfigured,
            show_conflict_warning: has_conflict,
            show_unsupported_path_warning: has_unsupported_path,
            show_unknown_message: false,
            show_removal_note: false,
        },
        RemoteWebFeatureStatus::Unknown => RemoteTailscaleServeElements {
            show_setup_button: false,
            setup_button_enabled: false,
            show_conflict_warning: false,
            show_unsupported_path_warning: false,
            show_unknown_message: true,
            show_removal_note: false,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemoteKeyExpiryDisplay {
    Unavailable,
    Normal { remaining_days: i64 },
    Warning { remaining_days: i64 },
    Expired,
}

fn remote_key_expiry_display(
    expiry_unix_seconds: Option<i64>,
    now_unix_seconds: i64,
) -> RemoteKeyExpiryDisplay {
    let Some(expiry_unix_seconds) = expiry_unix_seconds else {
        return RemoteKeyExpiryDisplay::Unavailable;
    };
    if expiry_unix_seconds <= now_unix_seconds {
        return RemoteKeyExpiryDisplay::Expired;
    }
    let remaining_seconds = expiry_unix_seconds.saturating_sub(now_unix_seconds);
    let remaining_days = remaining_seconds.saturating_add(86_399) / 86_400;
    if remaining_days <= REMOTE_KEY_EXPIRY_WARNING_DAYS {
        RemoteKeyExpiryDisplay::Warning { remaining_days }
    } else {
        RemoteKeyExpiryDisplay::Normal { remaining_days }
    }
}

fn remote_connection_state_label(
    accepting: bool,
    diagnostic: &super::service::RemoteServiceDiagnostic,
) -> &'static str {
    if accepting {
        "受け付けています"
    } else {
        match diagnostic {
            super::service::RemoteServiceDiagnostic::Stopped => "停止しています",
            super::service::RemoteServiceDiagnostic::Starting => "準備しています",
            super::service::RemoteServiceDiagnostic::VersionMismatch
            | super::service::RemoteServiceDiagnostic::Error(_) => "開始できません",
        }
    }
}

fn remote_client_state_label(active: bool) -> &'static str {
    if active { "操作中" } else { "なし" }
}

struct RemoteLocalAiLease {
    acquisition_sequence: u64,
    resume_video_upscale: bool,
}

struct RemoteAcquireBarrierDiagnostics {
    generation: u64,
    next_log_after: std::time::Duration,
}

impl Default for RemoteAcquireBarrierDiagnostics {
    fn default() -> Self {
        Self {
            generation: 0,
            next_log_after: REMOTE_ACQUIRE_BARRIER_LOG_AFTER,
        }
    }
}

impl RemoteAcquireBarrierDiagnostics {
    fn begin(&mut self, generation: u64) {
        self.generation = generation;
        self.next_log_after = REMOTE_ACQUIRE_BARRIER_LOG_AFTER;
    }

    fn should_log(&mut self, generation: u64, elapsed: std::time::Duration) -> bool {
        if self.generation != generation {
            self.begin(generation);
        }
        if elapsed < self.next_log_after {
            return false;
        }
        while self.next_log_after <= elapsed {
            self.next_log_after = self
                .next_log_after
                .saturating_add(REMOTE_ACQUIRE_BARRIER_LOG_INTERVAL);
        }
        true
    }
}

fn coalesced_remote_reacquire(
    phase: super::session::RemoteControlPhase,
    acquisition_changed: bool,
    control_returned: bool,
) -> bool {
    phase.blocks_local_control() && acquisition_changed && control_returned
}

enum AppRemoteVideoStreamState {
    Opening(AppRemoteVideoOpening),
    Starting(AppRemoteVideoStarting),
    Streaming(AppRemoteVideoStreaming),
}

struct AppRemoteVideoOpening {
    claimed: ClaimedVideoStreamUiRequest,
    owner: RemoteSessionIdentity,
    requested_path: std::path::PathBuf,
    quality: crate::video::stream::quality::QualityPreset,
    audio_track: Option<usize>,
    player: Option<Box<crate::video::VideoPlayer>>,
    budget: VideoStreamStartBudget,
    dsp_admission_deadline: std::time::Instant,
}

struct AppRemoteVideoStreaming {
    requested_path: std::path::PathBuf,
    player: Box<crate::video::VideoPlayer>,
    session: RemoteVideoStreamingSession,
    playback: std::sync::Arc<VideoStreamPlaybackState>,
    end_behavior: VideoStreamEndBehavior,
    jump_catalog: std::sync::Arc<super::video_jump::VideoJumpCatalogSource>,
}

impl AppRemoteVideoStreaming {
    #[cfg(windows)]
    fn now_playing_owner(&self) -> crate::effetune::NowPlayingOwner {
        crate::effetune::NowPlayingOwner::Remote {
            session: self.session.id().0,
            registration: self.player.media_identity(),
        }
    }

    fn published(&self) -> PublishedVideoStream {
        PublishedVideoStream {
            session: self.session.id(),
            generation: self.session.access(),
            audio_tracks: std::sync::Arc::new(self.session.audio_tracks().to_vec()),
            playback: std::sync::Arc::clone(&self.playback),
            buffer_target_secs: self.session.buffer_target_secs(),
            end_behavior: self.end_behavior.clone(),
            jump_catalog: std::sync::Arc::clone(&self.jump_catalog),
        }
    }
}

fn validate_remote_audio_track_control(
    current_generation: StreamingGeneration,
    expected_generation: u64,
    audio_tracks: &[mimageviewer_ipc::RemoteAudioTrack],
    stream_index: usize,
    position_secs: f64,
) -> Result<(), VideoStreamError> {
    if current_generation.0 != expected_generation {
        return Err(VideoStreamError::new(
            VideoStreamErrorCode::GenerationMismatch,
            "stream generation mismatch",
        ));
    }
    if !audio_tracks
        .iter()
        .any(|track| track.stream_index == stream_index)
    {
        return Err(VideoStreamError::new(
            VideoStreamErrorCode::BadRequest,
            "audio stream index is not available",
        ));
    }
    if !position_secs.is_finite() || position_secs < 0.0 {
        return Err(VideoStreamError::new(
            VideoStreamErrorCode::BadRequest,
            "audio track position must be finite and non-negative",
        ));
    }
    Ok(())
}

fn apply_remote_audio_track_control(
    current_generation: StreamingGeneration,
    expected_generation: u64,
    audio_tracks: &[mimageviewer_ipc::RemoteAudioTrack],
    stream_index: usize,
    position_secs: f64,
    change: impl FnOnce() -> Result<StreamingGeneration, String>,
) -> Result<(), VideoStreamError> {
    validate_remote_audio_track_control(
        current_generation,
        expected_generation,
        audio_tracks,
        stream_index,
        position_secs,
    )?;
    change()
        .map(|_| ())
        .map_err(|error| VideoStreamError::new(VideoStreamErrorCode::Failed, error))
}

fn resolve_remote_video_end_behavior(
    continuous_mode: crate::video::VideoContinuousMode,
    loop_mode: crate::settings::VideoLoopMode,
    chapter_starts: Vec<f64>,
    bookmark_starts: Vec<f64>,
) -> VideoStreamEndBehavior {
    match continuous_mode {
        crate::video::VideoContinuousMode::Continuous => {
            return VideoStreamEndBehavior::Next { wrap: false };
        }
        crate::video::VideoContinuousMode::ContinuousLoop => {
            return VideoStreamEndBehavior::Next { wrap: true };
        }
        crate::video::VideoContinuousMode::Off => {}
    }

    let effective = crate::settings::effective_loop_mode(
        loop_mode,
        !chapter_starts.is_empty(),
        !bookmark_starts.is_empty(),
    );
    match effective {
        crate::settings::VideoLoopMode::Off => VideoStreamEndBehavior::Stop,
        crate::settings::VideoLoopMode::Full => VideoStreamEndBehavior::Loop {
            boundary_starts_secs: vec![0.0],
        },
        crate::settings::VideoLoopMode::Chapter => VideoStreamEndBehavior::Loop {
            boundary_starts_secs: chapter_starts,
        },
        crate::settings::VideoLoopMode::Bookmark => VideoStreamEndBehavior::Loop {
            boundary_starts_secs: bookmark_starts,
        },
    }
}

fn remote_dsp_readiness_budget(start_budget_remaining: std::time::Duration) -> std::time::Duration {
    start_budget_remaining
        .saturating_sub(std::time::Duration::from_secs(3))
        .min(std::time::Duration::from_secs(10))
}

#[cfg(windows)]
fn remote_dsp_admission_waits(
    startup_pending: bool,
    now: std::time::Instant,
    deadline: std::time::Instant,
) -> bool {
    startup_pending && now < deadline
}

struct AppRemoteVideoStarting {
    claimed: ClaimedVideoStreamUiRequest,
    streaming: AppRemoteVideoStreaming,
    budget: VideoStreamStartBudget,
    waiting_stage: VideoStreamStartStage,
}

struct PendingRemoteBookmarkWrite {
    claimed: ClaimedRemoteWrite,
    kind: PendingRemoteBookmarkWriteKind,
    container_path: std::path::PathBuf,
}

enum PendingRemoteBookmarkWriteKind {
    ReadState { rating: u8 },
    SetPresence,
    SetTitle,
    Remove,
}

enum RemoteBookmarkRequestAction {
    ReadState { bookmark_supported: bool },
    SetPresence { present: bool },
    SetTitle { id: i64, title: String },
    Remove { id: i64 },
}

/// The existing Remote presentation slot, owned by the return that requested it.
/// It never restores a closed viewer and is not part of the Remote drain barrier.
struct PendingLocalDisplay {
    acquisition_sequence: u64,
    control_return_sequence: u64,
    view: ReloadedView,
}

/// Values already captured by one old-position poll, not retained App state.
struct RemoteSessionPoll {
    handle: Option<SessionHandle>,
    snapshot: Option<super::session::SessionSnapshot>,
    remote_phase: super::session::RemoteControlPhase,
    acquisition_changed: bool,
    blocks_local_control: bool,
}

/// Final-exit bundle for every App-owned resource that can keep a Remote operation alive.
/// Dropping the bundle is terminal: pending replies are completed, media is stopped, then the
/// session drain ACK is published. This lets creator panic and ordinary on_exit share one finite
/// ownership rule without waiting for another UI frame.
struct RemoteAppDrainLease {
    handle: SessionHandle,
    generation: u64,
    pending_ui: Vec<ClaimedRemoteUiRequest>,
    video_stream: Option<AppRemoteVideoStreamState>,
    pending_bookmark_writes: std::collections::HashMap<u64, PendingRemoteBookmarkWrite>,
    pending_local_display: Option<PendingLocalDisplay>,
    pending_reading_writes: Vec<PendingRemoteReadingWrite>,
    pending_resume_reads: Vec<PendingRemoteResumeRead>,
}

enum PendingRemoteReadingWrite {
    ShiftClear {
        sequence: u64,
        pending: ClaimedRemoteWrite,
    },
    ViewSetting {
        pending: ClaimedRemoteWrite,
        receiver: std::sync::mpsc::Receiver<Result<(), String>>,
    },
    ViewTrim {
        pending: ClaimedRemoteWrite,
        key: crate::spread_db::SpreadContainerKey,
        receiver: std::sync::mpsc::Receiver<Result<crate::view_trim::ViewTrimBookState, String>>,
    },
}
impl PendingRemoteReadingWrite {
    fn into_pending(self) -> ClaimedRemoteWrite {
        match self {
            Self::ShiftClear { pending, .. }
            | Self::ViewSetting { pending, .. }
            | Self::ViewTrim { pending, .. } => pending,
        }
    }
}

struct PendingRemoteResumeRead {
    claimed: super::session::ClaimedBookResumeRead,
    cutoff: u64,
    receiver: std::sync::mpsc::Receiver<crate::book_resume_db::PositionReadReply>,
}

impl Drop for RemoteAppDrainLease {
    fn drop(&mut self) {
        super::session::complete_remote_ui_requests_for_app_exit(
            self.pending_ui.drain(..).collect(),
        );
        for (_, pending) in self.pending_bookmark_writes.drain() {
            pending.claimed.complete(UiWriteOutcome::Write(write_error(
                RemoteWriteErrorCode::UiTimeout,
                "アプリを終了しています",
            )));
        }
        for pending in self.pending_reading_writes.drain(..) {
            let pending = pending.into_pending();
            pending.complete(UiWriteOutcome::Write(write_error(
                RemoteWriteErrorCode::UiTimeout,
                "アプリを終了しています",
            )));
        }
        for pending in self.pending_resume_reads.drain(..) {
            pending.claimed.complete_position(None);
        }
        if let Some(video) = self.video_stream.take() {
            match video {
                AppRemoteVideoStreamState::Opening(opening) => {
                    if let Some(player) = opening.player.as_ref() {
                        player.set_playing(false);
                    }
                    opening
                        .claimed
                        .complete(VideoStreamUiOutcome::Error(VideoStreamError::new(
                            VideoStreamErrorCode::SessionMismatch,
                            "アプリを終了しています",
                        )));
                }
                AppRemoteVideoStreamState::Starting(starting) => {
                    starting.streaming.player.set_playing(false);
                    self.handle
                        .clear_video_stream(Some(starting.streaming.session.id().0));
                    starting
                        .claimed
                        .complete(VideoStreamUiOutcome::Error(VideoStreamError::new(
                            VideoStreamErrorCode::SessionMismatch,
                            "アプリを終了しています",
                        )));
                }
                AppRemoteVideoStreamState::Streaming(streaming) => {
                    streaming.player.set_playing(false);
                    self.handle
                        .clear_video_stream(Some(streaming.session.id().0));
                }
            }
        }
        self.pending_local_display = None;
        let _ = self.handle.complete_app_drain(self.generation);
    }
}

#[derive(Clone, Copy)]
enum ReloadedView {
    ReadingHistory,
    Rating,
    Bookmarks,
    SmartFolder(uuid::Uuid),
    Other,
}

fn video_stream_ui_failure(message: String) -> VideoStreamUiOutcome {
    VideoStreamUiOutcome::Error(VideoStreamError::new(VideoStreamErrorCode::Failed, message))
}

fn video_stream_session_mismatch() -> VideoStreamUiOutcome {
    VideoStreamUiOutcome::Error(VideoStreamError::new(
        VideoStreamErrorCode::SessionMismatch,
        "動画ストリーミングセッションが一致しません",
    ))
}

fn remote_streaming_control_error(error: RemoteStreamingControlError) -> VideoStreamError {
    if error.is_session_mismatch() {
        VideoStreamError::new(
            VideoStreamErrorCode::SessionMismatch,
            "remote session ownership was lost",
        )
    } else {
        VideoStreamError::new(
            VideoStreamErrorCode::Failed,
            format!("streaming control registration is not current: {error:?}"),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemoteVideoStartReadiness {
    Stable,
    WaitingForEncoder,
}

impl RemoteVideoStartReadiness {
    fn wait_stage(self) -> VideoStreamStartStage {
        match self {
            Self::Stable => VideoStreamStartStage::Seek,
            Self::WaitingForEncoder => VideoStreamStartStage::Encoder,
        }
    }
}

fn remote_video_start_outcome_for_player(
    session: &mut RemoteVideoStreamingSession,
    playback: &std::sync::Arc<VideoStreamPlaybackState>,
    player: &crate::video::VideoPlayer,
) -> Result<(StreamReconcile, RemoteVideoStartReadiness), String> {
    let snapshot = playback.snapshot();
    playback.update(player.duration(), player.volume(), snapshot.play_intent);
    let reconcile = session.reconcile();
    let readiness = if matches!(
        session.status(),
        StreamGenerationStatus::Ready(_) | StreamGenerationStatus::Ended(_)
    ) {
        RemoteVideoStartReadiness::Stable
    } else {
        RemoteVideoStartReadiness::WaitingForEncoder
    };
    Ok((reconcile, readiness))
}

impl crate::app::App {
    pub(crate) fn remote_help_return_pending(&self) -> bool {
        self.remote_session_ui.pending_local_display.is_some()
            || self.remote_session_handle().is_some_and(|handle| {
                handle.snapshot().control_return_sequence
                    != self.remote_session_ui.last_control_return_sequence
            })
    }

    pub(crate) fn remote_session_handle(&self) -> Option<&SessionHandle> {
        self.remote_session_ui.handle.as_ref()
    }

    pub(crate) fn set_remote_ipc_server_control(&mut self, control: super::RemoteIpcServerControl) {
        self.remote_session_ui.final_exit_control = Some(control);
    }

    pub(crate) fn set_remote_session_handle(&mut self, handle: SessionHandle) {
        let snapshot = handle.snapshot();
        self.remote_session_ui.last_acquisition_sequence = if snapshot.active.is_some() {
            snapshot.acquisition_sequence.wrapping_sub(1)
        } else {
            snapshot.acquisition_sequence
        };
        self.remote_session_ui.last_control_return_sequence = snapshot.control_return_sequence;
        handle.install_ai_bridge(super::session::RemoteAiExecutionBridge::new_with_selection(
            std::sync::Arc::clone(&self.ai_runtime_init),
            std::sync::Arc::clone(&self.ai_model_manager),
            self.fs_transparent_bg_mode,
            self.mangajanai_addon.snapshot_source(),
            self.upscale_selection.clone(),
        ));
        handle.install_archive_cache_db(self.archive_cache_db.clone());
        handle.install_spread_shift_service(self.spread_shift_service.clone());
        handle.install_book_composition_service(self.book_composition_service.clone());
        #[cfg(windows)]
        self.effetune
            .set_remote_session_source(Some(handle.clone()));
        self.remote_session_ui.handle = Some(handle);
    }

    pub(crate) fn retire_remote_resources_for_final_exit(&mut self) {
        if let Some(control) = self.remote_session_ui.final_exit_control.as_ref() {
            control.begin_app_exit();
        }
        let Some(handle) = self.remote_session_ui.handle.take() else {
            return;
        };
        #[cfg(windows)]
        self.effetune.set_remote_session_source(None);
        self.retire_current_remote_audio_stream();
        let generation = handle.retire_app_admission();
        if let Some(lease) = self.remote_session_ui.local_ai_lease.take() {
            self.release_local_ai_remote_barrier(lease.resume_video_upscale);
        }
        let lease = RemoteAppDrainLease {
            // Closing admission and taking the queue share one mutex boundary,
            // so no already-admitted producer can enqueue after this final take.
            pending_ui: handle.close_ui_request_admission_and_take_pending(),
            video_stream: self.remote_session_ui.video_stream.take(),
            pending_bookmark_writes: std::mem::take(
                &mut self.remote_session_ui.pending_bookmark_writes,
            ),
            pending_local_display: self.remote_session_ui.pending_local_display.take(),
            pending_reading_writes: std::mem::take(
                &mut self.remote_session_ui.pending_reading_writes,
            ),
            pending_resume_reads: std::mem::take(&mut self.remote_session_ui.pending_resume_reads),
            handle,
            generation,
        };
        drop(lease);
    }

    pub(crate) fn set_remote_settings_reader_control(
        &mut self,
        control: super::RemoteSettingsReaderControl,
    ) {
        self.remote_session_ui.settings_reader_control = Some(control);
    }

    pub(crate) fn remote_settings_reader_control(
        &self,
    ) -> Option<super::RemoteSettingsReaderControl> {
        self.remote_session_ui.settings_reader_control.clone()
    }

    pub(crate) fn set_remote_service_control(
        &mut self,
        status: super::RemoteServiceStatus,
        control: Option<super::RemoteServiceControl>,
    ) {
        self.remote_session_ui.remote_service_status = Some(status);
        self.remote_session_ui.remote_service_control = control;
    }

    pub(crate) fn open_remote_connection_dialog(&mut self) {
        if self.help_ask.is_some() {
            return;
        }
        let service_control = self.remote_session_ui.remote_service_control.as_ref();
        let pin_configured =
            service_control.is_some_and(super::RemoteServiceControl::pin_configured);
        let mut dialog = RemoteConnectionDialogState::new(pin_configured);
        dialog.tailnet_probe.start(
            service_control
                .ok_or_else(|| "Tailscale の状態確認を開始できませんでした".to_owned())
                .and_then(super::RemoteServiceControl::probe_tailnet),
        );
        self.remote_session_ui.connection_dialog = Some(dialog);
    }

    pub(crate) fn remote_connection_dialog_open(&self) -> bool {
        self.remote_session_ui.connection_dialog.is_some()
    }

    pub(crate) fn remote_ai_execution_bridge(
        &self,
    ) -> Option<super::session::RemoteAiExecutionBridge> {
        self.remote_session_ui
            .handle
            .as_ref()
            .and_then(SessionHandle::ai_bridge)
    }

    pub(crate) fn consume_remote_animation_pause_restore(&mut self, index: usize) -> bool {
        let Some(expected) = self
            .remote_session_ui
            .paused_animation_restore_key
            .as_deref()
        else {
            return false;
        };
        let matches = self
            .items
            .get(index)
            .is_some_and(|item| item.perf_key() == expected);
        if matches {
            self.remote_session_ui.paused_animation_restore_key = None;
        }
        matches
    }

    pub(crate) fn remote_session_blocks_local_control(&self) -> bool {
        self.remote_session_ui
            .handle
            .as_ref()
            .is_some_and(|handle| handle.snapshot().phase.blocks_local_control())
    }

    #[allow(dead_code)] // 3b-1 remote AI admission uses only the operational phase.
    pub(crate) fn remote_session_operational(&self) -> bool {
        self.remote_session_ui
            .handle
            .as_ref()
            .is_some_and(|handle| {
                handle.snapshot().phase == super::session::RemoteControlPhase::RemoteActive
            })
    }

    /// Old 0.33.3 coordinator. Keep both display checkpoints at the former
    /// direct reload positions; stage 3 connects service and display separately.
    #[cfg(test)]
    pub(crate) fn poll_remote_session(&mut self, ctx: &egui::Context) {
        let poll = self.service_remote_session_begin(ctx);
        self.continue_remote_local_display();
        self.service_remote_session_requests(ctx, &poll);
        self.continue_remote_local_display();
        self.service_remote_session_finish(ctx, &poll);
    }

    /// Remote progress without consuming the PC display continuation.
    /// App logic owns shared receipts, cancellation and approved retirement;
    /// the existing UI checkpoint alone consumes display continuation.
    pub(crate) fn service_remote_session(&mut self, ctx: &egui::Context) {
        let poll = self.service_remote_session_begin(ctx);
        self.service_remote_session_requests(ctx, &poll);
        self.service_remote_session_finish(ctx, &poll);
    }

    fn service_remote_session_begin(&mut self, ctx: &egui::Context) -> RemoteSessionPoll {
        let handle = self.remote_session_ui.handle.clone();
        if let Some(handle) = handle.as_ref() {
            handle.install_repaint_context(ctx);
        }
        let snapshot = self
            .remote_session_ui
            .handle
            .as_ref()
            .map(SessionHandle::snapshot);
        let remote_phase = snapshot
            .as_ref()
            .map_or(super::session::RemoteControlPhase::Local, |value| {
                value.phase
            });
        let blocks_local_control = remote_phase.blocks_local_control();
        #[cfg(windows)]
        self.effetune.set_remote_session(blocks_local_control);
        let acquisition_changed = snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.acquisition_sequence != self.remote_session_ui.last_acquisition_sequence
        });
        let control_returned = snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.control_return_sequence != self.remote_session_ui.last_control_return_sequence
        });
        // Drain queued opens while Remote owns control. Opens received before a return but
        // drained afterwards carry their receive-time owner in ActivationOpenPath.
        #[cfg(windows)]
        if blocks_local_control {
            self.reject_activation_open_paths_for_remote(ctx);
        }
        // The remote owner is the resource boundary. Tear down its taps and worker before the
        // existing acquire/release path pauses or reloads media; that path remains the one source
        // of truth for playback state transitions.
        if acquisition_changed || control_returned {
            self.remote_session_ui.pending_local_display = None;
            self.cancel_remote_video_stream_state(
                VideoStreamErrorCode::SessionMismatch,
                "リモートセッションの操作権が移動しました",
            );
        }
        let coalesced_reacquire =
            coalesced_remote_reacquire(remote_phase, acquisition_changed, control_returned);
        if let Some(snapshot) = snapshot.as_ref()
            && control_returned
        {
            self.remote_session_ui.last_control_return_sequence = snapshot.control_return_sequence;
            if coalesced_reacquire {
                // The old worker may finish its drain and a new client may acquire between UI
                // frames. In that case local control was never observable: keep the singleton AI
                // barrier held and do not enqueue a stale local-view reload under the new owner.
                crate::logger::log(format!(
                    "remote_ipc: coalesced control return into reacquire generation={} acquisition_sequence={}",
                    snapshot.generation, snapshot.acquisition_sequence
                ));
            } else {
                if let Some(lease) = self.remote_session_ui.local_ai_lease.take() {
                    self.release_local_ai_remote_barrier(lease.resume_video_upscale);
                }
                self.queue_local_display_after_remote_release(snapshot);
            }
        }
        RemoteSessionPoll {
            handle,
            snapshot,
            remote_phase,
            acquisition_changed,
            blocks_local_control,
        }
    }

    fn service_remote_session_requests(&mut self, ctx: &egui::Context, poll: &RemoteSessionPoll) {
        let handle = &poll.handle;
        let snapshot = &poll.snapshot;
        let remote_phase = poll.remote_phase;
        let acquisition_changed = poll.acquisition_changed;
        if let Some(snapshot) = snapshot.as_ref()
            && acquisition_changed
        {
            self.invalidate_book_append_undo();
            #[cfg(windows)]
            self.dsp_processing.revoke();
            self.remote_session_ui.last_acquisition_sequence = snapshot.acquisition_sequence;
            self.close_flipbook(crate::ui_flipbook::FlipbookCloseReason::RemoteAcquired);
            self.close_loop_anim(crate::ui_loop_anim::LoopAnimCloseReason::RemoteAcquired);
            self.resolve_book_video_append_confirmation(ctx, false);
            let (media, slideshow, animations, continuous) =
                self.pause_local_progress_for_remote_session();
            crate::logger::log(format!(
                "remote_ipc: local playback paused on session acquire media={media} slideshow={slideshow} animations={animations} continuous_pending={continuous}"
            ));
            let mut resume_video_upscale = self.begin_local_ai_remote_barrier(ctx);
            if let Some(previous) = self.remote_session_ui.local_ai_lease.take() {
                resume_video_upscale |= previous.resume_video_upscale;
                crate::logger::log(format!(
                    "remote_ipc: local AI barrier carried across reacquire old_acquisition_sequence={} new_acquisition_sequence={}",
                    previous.acquisition_sequence, snapshot.acquisition_sequence
                ));
            }
            self.remote_session_ui.local_ai_lease = Some(RemoteLocalAiLease {
                acquisition_sequence: snapshot.acquisition_sequence,
                resume_video_upscale,
            });
            self.remote_session_ui
                .acquire_barrier_diagnostics
                .begin(snapshot.generation);
        }
        if remote_phase == super::session::RemoteControlPhase::AcquiringRemote
            && let (Some(handle), Some(snapshot)) = (handle.as_ref(), snapshot.as_ref())
        {
            // The editor belongs to its global operation owner, independently of whichever
            // context is mounted and whether any fullscreen/detached viewer surface exists.
            self.close_local_composition_editor(
                crate::app::CompositionEditorCloseReason::RemoteAcquire,
            );
            self.remote_session_ui.pending_local_display = None;
            self.remote_session_ui.paused_animation_restore_key = None;
            self.invalidate_local_viewer_open_intents_for_remote();
            #[cfg(windows)]
            let close_failure = {
                self.close_all_viewer_sessions_with_cause(
                    ctx,
                    crate::app::ViewerCloseCause::RemoteAcquire,
                )
                .err()
            };
            #[cfg(not(windows))]
            let close_failure = {
                if self.projected_viewer_session_open() {
                    self.close_fullscreen();
                }
                None
            };
            let close_state = self.local_viewer_close_state(ctx, close_failure);
            let barrier = self.local_ai_remote_barrier_snapshot();
            let elapsed = snapshot
                .active
                .as_ref()
                .map_or(std::time::Duration::ZERO, |active| active.elapsed);
            // Close is read-only for shift. Its final resume Record and all
            // previously admitted shifts must publish before FinishAcquire.
            let book_io_ready = self
                .spread_shift_service
                .as_ref()
                .is_none_or(|service| service.is_ready() && !service.is_busy())
                && self.book_resume_writer.as_ref().is_none_or(|writer| {
                    let watermarks = writer.watermarks();
                    watermarks.admitted == watermarks.completed_through
                });
            // Sent saves outlive terminal editor close. The existing composition completion
            // poll must harvest success/failure before the global ticket owner reports ready.
            let composition_editor_ready = self.composition_editor_acquire_ready();
            match remote_acquire_barrier_decision(
                close_state,
                barrier.is_quiesced() && book_io_ready,
                composition_editor_ready,
                elapsed,
            ) {
                RemoteAcquireBarrierDecision::Finish => {
                    handle.finish_acquire(snapshot.generation);
                }
                RemoteAcquireBarrierDecision::AbortCloseFailure => {
                    crate::logger::log(format!(
                        "remote_ipc: acquire_barrier_close_failed generation={} state={close_state:?}",
                        snapshot.generation
                    ));
                    handle.abort_acquire_barrier(snapshot.generation);
                }
                RemoteAcquireBarrierDecision::AbortTimeout => {
                    crate::logger::log(format!(
                        "remote_ipc: acquire_barrier_timeout generation={} elapsed_ms={} blockers={} close_state={close_state:?} composition_editor_ready={composition_editor_ready}",
                        snapshot.generation,
                        elapsed.as_millis(),
                        barrier.blocker_summary()
                    ));
                    handle.abort_acquire_barrier(snapshot.generation);
                }
                RemoteAcquireBarrierDecision::Wait
                    if self
                        .remote_session_ui
                        .acquire_barrier_diagnostics
                        .should_log(snapshot.generation, elapsed) =>
                {
                    crate::logger::log(format!(
                        "remote_ipc: acquire_barrier_wait generation={} elapsed_ms={} blockers={} close_state={close_state:?} composition_editor_ready={composition_editor_ready}",
                        snapshot.generation,
                        elapsed.as_millis(),
                        barrier.blocker_summary()
                    ));
                }
                RemoteAcquireBarrierDecision::Wait => {}
            }
        }
        if remote_phase == super::session::RemoteControlPhase::DrainingRemote {
            self.cancel_remote_video_stream_state(
                VideoStreamErrorCode::SessionMismatch,
                "リモートセッションを終了しています",
            );
        }
        // Reconcile the previous frame's stream before draining new requests. The remote session
        // owns and ticks its headless player without changing the local viewer presentation.
        self.poll_remote_video_streaming(ctx);
        // Observe owner transitions before draining its requests. In particular, an acquire and
        // the first video start can both arrive before the next UI frame; cancelling after the
        // drain would incorrectly reject that new owner's freshly opened stream.
        if let Some(handle) = handle.as_ref() {
            self.apply_pending_remote_ui_requests(handle, ctx);
        }
        self.poll_remote_resume_reads(ctx);
        if remote_phase == super::session::RemoteControlPhase::DrainingRemote
            && let (Some(handle), Some(snapshot)) = (handle.as_ref(), snapshot.as_ref())
            && handle.complete_app_drain(snapshot.generation)
        {
            let released = handle.snapshot();
            self.remote_session_ui.last_control_return_sequence = released.control_return_sequence;
            if let Some(lease) = self.remote_session_ui.local_ai_lease.take() {
                self.release_local_ai_remote_barrier(lease.resume_video_upscale);
            }
            self.queue_local_display_after_remote_release(&released);
        }
    }

    fn service_remote_session_finish(&mut self, ctx: &egui::Context, poll: &RemoteSessionPoll) {
        // The App frame poll drains Clear replies. Keep the existing Remote
        // tick prompt until its claimed request consumes the completion.
        self.poll_remote_reading_writes();
        if !self.remote_session_ui.pending_reading_writes.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        } else if matches!(
            self.remote_session_ui.video_stream.as_ref(),
            Some(AppRemoteVideoStreamState::Opening(_) | AppRemoteVideoStreamState::Starting(_))
        ) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        } else if poll.blocks_local_control {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    fn create_remote_video_streaming(
        &mut self,
        session_owner: &RemoteSessionIdentity,
        requested_path: &std::path::Path,
        quality: crate::video::stream::quality::QualityPreset,
        requested_audio_track: Option<usize>,
        start_inputs: crate::video::RemoteStreamStartInputs,
        player: Box<crate::video::VideoPlayer>,
    ) -> Result<AppRemoteVideoStreaming, String> {
        if !self.settings.remote_video_streaming_enabled {
            return Err("remote video streaming is disabled".to_owned());
        }
        let owner = self
            .remote_session_ui
            .handle
            .as_ref()
            .ok_or_else(|| "remote session service is unavailable".to_owned())?
            .streaming_owner(session_owner)
            .map_err(|response| response.message)?;
        let encoder = self.settings.remote_video_encoder.into();
        let segment_capacity = self.settings.remote_video_segment_window;
        if !crate::folder_tree::path_eq(player.path(), requested_path) {
            return Err("the requested video is not the remote session player".to_owned());
        }
        let chapters = player
            .info()
            .map(|info| info.chapters.clone())
            .unwrap_or_default();
        let chapter_starts = crate::video::decoder::boundary_starts_from_chapters(&chapters);
        let bookmark_starts = if matches!(
            self.settings.video_loop_mode,
            crate::settings::VideoLoopMode::Bookmark
        ) && matches!(
            self.video_continuous_mode,
            crate::video::VideoContinuousMode::Off
        ) {
            self.video_bookmark_db
                .as_ref()
                .map(|db| db.list_marker_entries(player.path()))
                .map(|bookmarks| crate::video_bookmarks::boundary_starts_from_bookmarks(&bookmarks))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let end_behavior = resolve_remote_video_end_behavior(
            self.video_continuous_mode,
            self.settings.video_loop_mode,
            chapter_starts,
            bookmark_starts,
        );
        let previous_speed = player.playback_speed();
        let speed_changed = (previous_speed - 1.0).abs() > 1.0e-6;
        if speed_changed {
            player.set_playback_speed(1.0);
        }
        let audio_processing = self.remote_clockless_audio_processing(1.0);
        let normalize_snapshot = crate::video::stream::session::RemoteNormalizeSnapshot {
            enabled: self.settings.audio_normalize_enabled,
            boost_level: self.settings.audio_normalize_boost_level.min(100),
            target_lufs_milli: self.settings.clamped_audio_normalize_target_lufs_milli(),
            db_path: crate::audio_normalize_db::AudioNormalizeDb::db_path(),
        };
        let session = match RemoteVideoStreamingSession::start(
            owner,
            &player,
            start_inputs,
            requested_audio_track,
            encoder,
            quality,
            segment_capacity,
            self.settings.video_hw_decode,
            normalize_snapshot,
            audio_processing,
        ) {
            Ok(session) => session,
            Err(error) => {
                if speed_changed {
                    player.set_playback_speed(previous_speed);
                }
                return Err(error);
            }
        };
        let playback = std::sync::Arc::new(VideoStreamPlaybackState::new(
            start_inputs.duration_secs,
            player.volume(),
            true,
        ));
        let jump_catalog = std::sync::Arc::new(super::video_jump::VideoJumpCatalogSource::new(
            requested_path.to_path_buf(),
            chapters,
        ));
        Ok(AppRemoteVideoStreaming {
            requested_path: requested_path.to_path_buf(),
            player,
            session,
            playback,
            end_behavior,
            jump_catalog,
        })
    }

    pub(crate) fn remote_clockless_audio_processing(
        &self,
        normalize_gain: f64,
    ) -> crate::video::clockless_transcode::ClocklessAudioProcessing {
        #[cfg(not(windows))]
        {
            return crate::video::clockless_transcode::ClocklessAudioProcessing::without_vst3(
                normalize_gain,
            );
        }

        #[cfg(windows)]
        {
            use crate::video::clockless_transcode::ClocklessAudioProcessing;

            let user_requested = self.settings.vst3_enabled
                && self
                    .settings
                    .vst3_plugins
                    .iter()
                    .any(|plugin| !plugin.bypass);
            let user = (user_requested
                && self.vst3_startup_load.is_none()
                && self.dsp_bridge.is_enabled()
                && self.dsp_bridge.active_slot_count() > 0)
                .then(|| std::sync::Arc::clone(&self.dsp_bridge));
            let user_warning = (user_requested && user.is_none())
                .then(|| "VST3 を利用できないため、この配信では適用していません。".to_owned());
            let effetune_requested = self.effetune.startup_pending()
                || matches!(
                    self.effetune.runtime,
                    crate::effetune::EffetuneRuntime::Running { .. }
                        | crate::effetune::EffetuneRuntime::Failed(_)
                );
            let effetune = (!self.effetune.startup_pending())
                .then(|| self.effetune.slot.snapshot())
                .flatten()
                .map(|(generation, _)| (std::sync::Arc::clone(&self.effetune.slot), generation));
            let effetune_warning = (effetune_requested && effetune.is_none())
                .then(|| "音響調整を利用できないため、この配信では適用していません。".to_owned());
            ClocklessAudioProcessing::with_shared_bridges(
                normalize_gain,
                user,
                effetune,
                std::sync::Arc::clone(&self.dsp_processing),
                user_warning,
                effetune_warning,
            )
            .with_effetune_slot(std::sync::Arc::clone(&self.effetune.slot))
        }
    }

    pub(crate) fn cancel_remote_video_stream_state(
        &mut self,
        code: VideoStreamErrorCode,
        message: &'static str,
    ) {
        let Some(state) = self.remote_session_ui.video_stream.take() else {
            return;
        };
        match state {
            AppRemoteVideoStreamState::Opening(opening) => {
                self.fail_remote_video_opening(opening, code, message.to_owned());
            }
            AppRemoteVideoStreamState::Starting(starting) => {
                self.fail_remote_video_starting(starting, code, message.to_owned());
            }
            AppRemoteVideoStreamState::Streaming(mut streaming) => {
                self.retire_remote_audio_stream(&mut streaming);
                streaming.player.set_playing(false);
                if let Some(handle) = self.remote_session_ui.handle.as_ref() {
                    handle.clear_video_stream(Some(streaming.session.id().0));
                }
            }
        }
    }

    fn fail_remote_video_opening(
        &mut self,
        opening: AppRemoteVideoOpening,
        code: VideoStreamErrorCode,
        message: String,
    ) {
        crate::logger::log(format!(
            "[remote-video] open failed: code={code:?} detail={message:?}"
        ));
        if let Some(player) = opening.player.as_ref() {
            player.set_playing(false);
        }
        opening
            .claimed
            .complete(VideoStreamUiOutcome::Error(VideoStreamError::new(
                code, message,
            )));
    }

    fn fail_remote_video_starting(
        &mut self,
        mut starting: AppRemoteVideoStarting,
        code: VideoStreamErrorCode,
        message: String,
    ) {
        self.retire_remote_audio_stream(&mut starting.streaming);
        starting
            .streaming
            .player
            .log_remote_start_failure(&format!("{code:?}"), &message);
        starting.streaming.player.set_playing(false);
        if let Some(handle) = self.remote_session_ui.handle.as_ref() {
            handle.clear_video_stream(Some(starting.streaming.session.id().0));
        }
        starting
            .claimed
            .complete(VideoStreamUiOutcome::Error(VideoStreamError::new(
                code, message,
            )));
    }

    fn take_remote_video_streaming(&mut self) -> Option<AppRemoteVideoStreaming> {
        match self.remote_session_ui.video_stream.take()? {
            AppRemoteVideoStreamState::Opening(opening) => {
                self.remote_session_ui.video_stream =
                    Some(AppRemoteVideoStreamState::Opening(opening));
                None
            }
            AppRemoteVideoStreamState::Starting(starting) => {
                self.remote_session_ui.video_stream =
                    Some(AppRemoteVideoStreamState::Starting(starting));
                None
            }
            AppRemoteVideoStreamState::Streaming(streaming) => Some(streaming),
        }
    }

    fn retire_current_remote_audio_stream(&mut self) {
        let Some(mut state) = self.remote_session_ui.video_stream.take() else {
            return;
        };
        match &mut state {
            AppRemoteVideoStreamState::Starting(starting) => {
                self.retire_remote_audio_stream(&mut starting.streaming);
            }
            AppRemoteVideoStreamState::Streaming(streaming) => {
                self.retire_remote_audio_stream(streaming);
            }
            AppRemoteVideoStreamState::Opening(_) => {}
        }
        self.remote_session_ui.video_stream = Some(state);
    }

    fn poll_remote_video_streaming(&mut self, ctx: &egui::Context) {
        let Some(state) = self.remote_session_ui.video_stream.take() else {
            return;
        };
        let mut streaming = match state {
            AppRemoteVideoStreamState::Opening(opening) => {
                self.poll_remote_video_opening(opening, ctx);
                return;
            }
            AppRemoteVideoStreamState::Starting(starting) => {
                self.poll_remote_video_starting(starting, ctx);
                return;
            }
            AppRemoteVideoStreamState::Streaming(streaming) => streaming,
        };
        streaming.player.tick(ctx);
        #[cfg(windows)]
        if self.effetune.now_playing_owner() == Some(streaming.now_playing_owner())
            && let Some(info) = streaming.player.info()
            && (!self.effetune.now_playing_metadata_matches(
                streaming.now_playing_owner(),
                streaming.player.path(),
                info.title.as_deref(),
                info.album.as_deref(),
                info.artist.as_deref(),
            ) || !self.effetune.now_playing_artwork_source_matches(
                streaming.now_playing_owner(),
                None,
                &self.settings,
            ))
        {
            let input = self.now_playing_input_for_player(&streaming.player, None);
            self.effetune
                .publish_now_playing(streaming.now_playing_owner(), input);
        }
        self.remember_confirmed_remote_audio_track(&mut streaming);
        let snapshot = streaming.playback.snapshot();
        streaming.playback.update(
            streaming.player.duration(),
            streaming.player.volume(),
            snapshot.play_intent,
        );
        let outcome = streaming.session.reconcile();
        match outcome {
            StreamReconcile::Active => {
                self.remote_session_ui.video_stream =
                    Some(AppRemoteVideoStreamState::Streaming(streaming));
            }
            StreamReconcile::Stop(reason) => {
                self.retire_remote_audio_stream(&mut streaming);
                streaming.player.set_playing(false);
                if let Some(handle) = self.remote_session_ui.handle.as_ref() {
                    handle.clear_video_stream(Some(streaming.session.id().0));
                }
                crate::logger::log(format!("remote-stream session stopped: {reason}"));
            }
        }
    }

    fn remember_confirmed_remote_audio_track(&mut self, streaming: &mut AppRemoteVideoStreaming) {
        let stream_index = streaming.session.take_confirmed_audio_choice();
        self.remember_remote_audio_track_index(streaming, stream_index);
    }

    fn retire_remote_audio_stream(&mut self, streaming: &mut AppRemoteVideoStreaming) {
        #[cfg(windows)]
        self.effetune
            .clear_now_playing(streaming.now_playing_owner());
        let stream_index = streaming.session.retire();
        self.remember_remote_audio_track_index(streaming, stream_index);
    }

    fn remember_remote_audio_track_index(
        &mut self,
        streaming: &AppRemoteVideoStreaming,
        stream_index: Option<usize>,
    ) {
        let Some(stream_index) = stream_index else {
            return;
        };
        let Some(track) = streaming.player.info().and_then(|info| {
            info.audio_tracks
                .iter()
                .find(|track| track.stream_index == stream_index)
        }) else {
            return;
        };
        self.settings.video_audio_track_choices.insert(
            crate::adjustment_db::normalize_path(streaming.player.path()),
            crate::video::SavedAudioTrackChoice::from(track),
        );
    }

    fn poll_remote_video_starting(
        &mut self,
        mut starting: AppRemoteVideoStarting,
        ctx: &egui::Context,
    ) {
        if starting.claimed.ownership_response().status != SessionStatus::Active {
            self.fail_remote_video_starting(
                starting,
                VideoStreamErrorCode::SessionMismatch,
                "リモートセッションの操作権が移動しました".to_owned(),
            );
            return;
        }
        // Starting owns the same headless player as Opening/Streaming. Its tick is the sole
        // consumer of decoder/audio engine events, including SeekCompleted, FirstFrameReady,
        // and BufferReady. Omitting it leaves the actor in Seeking and eventually back-pressures
        // the otherwise-running audio pump.
        starting.streaming.player.tick(ctx);
        self.poll_owned_remote_video_starting(starting);
    }

    fn poll_owned_remote_video_starting(&mut self, mut starting: AppRemoteVideoStarting) {
        if let Some(error) = starting.budget.expired_error(starting.waiting_stage) {
            self.fail_remote_video_starting(starting, error.code, error.message);
            return;
        }
        let outcome = self.remote_video_start_outcome(&mut starting);
        self.finish_stable_remote_video_start(starting, outcome);
    }

    fn remote_video_start_outcome(
        &self,
        starting: &mut AppRemoteVideoStarting,
    ) -> Result<(StreamReconcile, RemoteVideoStartReadiness), String> {
        let streaming = &mut starting.streaming;
        let player = &streaming.player;
        if !crate::folder_tree::path_eq(player.path(), &streaming.requested_path) {
            return Err("streaming media player was replaced".to_owned());
        }
        remote_video_start_outcome_for_player(&mut streaming.session, &streaming.playback, player)
    }

    fn finish_stable_remote_video_start(
        &mut self,
        mut starting: AppRemoteVideoStarting,
        outcome: Result<(StreamReconcile, RemoteVideoStartReadiness), String>,
    ) {
        match outcome {
            Ok((StreamReconcile::Active, RemoteVideoStartReadiness::Stable)) => {
                if let Some(error) = starting.budget.expired_error(starting.waiting_stage) {
                    self.fail_remote_video_starting(starting, error.code, error.message);
                    return;
                }
                self.remember_confirmed_remote_audio_track(&mut starting.streaming);
                #[cfg(windows)]
                {
                    // The metadata player is intentionally paused/headless; Stable is adoption.
                    let owner = starting.streaming.now_playing_owner();
                    let input = self.now_playing_input_for_player(&starting.streaming.player, None);
                    self.effetune.publish_now_playing(owner, input);
                }
                let path = starting.streaming.requested_path.clone();
                let kind = if path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        crate::folder_tree::SUPPORTED_AUDIO_EXTENSIONS
                            .contains(&ext.to_ascii_lowercase().as_str())
                    }) {
                    crate::reading_history_db::ReadingHistoryKind::Audio
                } else {
                    crate::reading_history_db::ReadingHistoryKind::Video
                };
                self.record_reading_history_path(path, kind, None, None, None);
                let published = starting.streaming.published();
                if let Some(handle) = self.remote_session_ui.handle.as_ref() {
                    handle.publish_video_stream(published.clone());
                }
                starting
                    .claimed
                    .complete(VideoStreamUiOutcome::Started(published));
                self.remote_session_ui.video_stream =
                    Some(AppRemoteVideoStreamState::Streaming(starting.streaming));
            }
            Ok((StreamReconcile::Active, readiness)) => {
                self.continue_or_timeout_remote_video_starting(starting, readiness);
            }
            Ok((StreamReconcile::Stop(reason), _)) | Err(reason) => {
                self.fail_remote_video_starting(starting, VideoStreamErrorCode::Failed, reason)
            }
        }
    }

    fn continue_or_timeout_remote_video_starting(
        &mut self,
        mut starting: AppRemoteVideoStarting,
        readiness: RemoteVideoStartReadiness,
    ) {
        let waiting_stage = readiness.wait_stage();
        if let Some(error) = starting.budget.expired_error(waiting_stage) {
            self.fail_remote_video_starting(starting, error.code, error.message);
        } else {
            starting.waiting_stage = waiting_stage;
            self.remote_session_ui.video_stream =
                Some(AppRemoteVideoStreamState::Starting(starting));
        }
    }

    fn poll_remote_video_opening(
        &mut self,
        mut opening: AppRemoteVideoOpening,
        ctx: &egui::Context,
    ) {
        if opening.claimed.ownership_response().status != SessionStatus::Active {
            self.fail_remote_video_opening(
                opening,
                VideoStreamErrorCode::SessionMismatch,
                "リモートセッションの操作権が移動しました".to_owned(),
            );
            return;
        }
        if let Some(error) = opening.budget.expired_error(VideoStreamStartStage::Player) {
            self.fail_remote_video_opening(opening, error.code, error.message);
            return;
        }

        if opening.player.is_none() {
            opening.player = self.try_build_remote_video_player(&opening.requested_path);
        }
        if let Some(player) = opening.player.as_mut() {
            player.tick(ctx);
            if player.error().is_none()
                && player.prep_progress().phase() != crate::video::avio_progress::prep_phase::DONE
            {
                self.activity_gate.bump();
            }
        }
        let readiness = match opening.player.as_ref() {
            Some(player)
                if !crate::folder_tree::path_eq(player.path(), &opening.requested_path) =>
            {
                Err((
                    VideoStreamErrorCode::Failed,
                    "リモート配信用 player と要求されたメディアが一致しません".to_owned(),
                ))
            }
            Some(player) => {
                if let Some(error) = player.error() {
                    Err((
                        VideoStreamErrorCode::Failed,
                        format!("要求されたメディアを再生できません: {error}"),
                    ))
                } else if let Some(inputs) = player.remote_stream_start_inputs() {
                    if !inputs.has_audio {
                        Err((
                            VideoStreamErrorCode::Failed,
                            "remote streaming requires an audio stream".to_owned(),
                        ))
                    } else {
                        Ok(Some(inputs))
                    }
                } else {
                    Ok(None)
                }
            }
            None => Ok(None),
        };

        match readiness {
            Ok(Some(start_inputs)) => {
                #[cfg(windows)]
                if remote_dsp_admission_waits(
                    self.audio_plugin_startup_pending(
                        self.settings.vst3_enabled
                            && self
                                .settings
                                .vst3_plugins
                                .iter()
                                .any(|plugin| !plugin.bypass),
                    ),
                    std::time::Instant::now(),
                    opening.dsp_admission_deadline,
                ) {
                    self.remote_session_ui.video_stream =
                        Some(AppRemoteVideoStreamState::Opening(opening));
                    return;
                }
                if let Some(error) = opening.budget.expired_error(VideoStreamStartStage::Player) {
                    self.fail_remote_video_opening(opening, error.code, error.message);
                    return;
                }
                let player = opening
                    .player
                    .take()
                    .expect("ready remote video opening must own a player");
                let result = self.create_remote_video_streaming(
                    &opening.owner,
                    &opening.requested_path,
                    opening.quality,
                    opening.audio_track,
                    start_inputs,
                    player,
                );
                match result {
                    Ok(streaming) => {
                        self.remote_session_ui.video_stream = Some(
                            AppRemoteVideoStreamState::Starting(AppRemoteVideoStarting {
                                claimed: opening.claimed,
                                streaming,
                                budget: opening.budget,
                                waiting_stage: VideoStreamStartStage::Seek,
                            }),
                        );
                    }
                    Err(error) => opening.claimed.complete(video_stream_ui_failure(error)),
                }
            }
            Ok(None) => {
                if let Some(error) = opening.budget.expired_error(VideoStreamStartStage::Player) {
                    self.fail_remote_video_opening(opening, error.code, error.message);
                } else {
                    self.remote_session_ui.video_stream =
                        Some(AppRemoteVideoStreamState::Opening(opening));
                }
            }
            Err((code, message)) => {
                self.fail_remote_video_opening(opening, code, message);
            }
        }
    }

    #[allow(dead_code)] // Increment 6 IPC state response consumes this snapshot.
    pub(crate) fn remote_video_streaming_status(&self) -> Option<StreamGenerationStatus> {
        self.remote_session_ui
            .video_stream
            .as_ref()
            .and_then(|state| match state {
                AppRemoteVideoStreamState::Opening(_) => None,
                AppRemoteVideoStreamState::Starting(starting) => {
                    Some(starting.streaming.session.status())
                }
                AppRemoteVideoStreamState::Streaming(streaming) => Some(streaming.session.status()),
            })
    }

    #[cfg(test)]
    pub(crate) fn replace_remote_video_player_for_test(
        &mut self,
        player: crate::video::VideoPlayer,
    ) -> bool {
        let Some(AppRemoteVideoStreamState::Opening(opening)) =
            self.remote_session_ui.video_stream.as_mut()
        else {
            return false;
        };
        opening.player = Some(Box::new(player));
        true
    }

    #[cfg(test)]
    pub(crate) fn remote_video_opening_for_test(&self) -> bool {
        matches!(
            self.remote_session_ui.video_stream,
            Some(AppRemoteVideoStreamState::Opening(_))
        )
    }

    #[cfg(test)]
    pub(crate) fn remote_video_starting_for_test(&self) -> bool {
        matches!(
            self.remote_session_ui.video_stream,
            Some(AppRemoteVideoStreamState::Starting(_))
        )
    }

    #[cfg(test)]
    pub(crate) fn remote_video_player_intent_playing_for_test(&self) -> Option<bool> {
        self.remote_session_ui
            .video_stream
            .as_ref()
            .and_then(|state| match state {
                AppRemoteVideoStreamState::Opening(opening) => opening.player.as_deref(),
                AppRemoteVideoStreamState::Starting(starting) => {
                    Some(starting.streaming.player.as_ref())
                }
                AppRemoteVideoStreamState::Streaming(streaming) => Some(streaming.player.as_ref()),
            })
            .map(crate::video::VideoPlayer::intent_playing)
    }

    #[cfg(test)]
    pub(crate) fn remote_video_player_engine_state_for_test(&self) -> Option<&'static str> {
        self.remote_session_ui
            .video_stream
            .as_ref()
            .and_then(|state| match state {
                AppRemoteVideoStreamState::Opening(opening) => opening.player.as_deref(),
                AppRemoteVideoStreamState::Starting(starting) => {
                    Some(starting.streaming.player.as_ref())
                }
                AppRemoteVideoStreamState::Streaming(streaming) => Some(streaming.player.as_ref()),
            })
            .map(crate::video::VideoPlayer::engine_state_name)
    }

    #[cfg(test)]
    pub(crate) fn remote_video_player_clock_seeking_for_test(&self) -> Option<bool> {
        self.remote_session_ui
            .video_stream
            .as_ref()
            .and_then(|state| match state {
                AppRemoteVideoStreamState::Opening(opening) => opening.player.as_deref(),
                AppRemoteVideoStreamState::Starting(starting) => {
                    Some(starting.streaming.player.as_ref())
                }
                AppRemoteVideoStreamState::Streaming(streaming) => Some(streaming.player.as_ref()),
            })
            .map(crate::video::VideoPlayer::clock_is_seeking_for_test)
    }

    #[cfg(test)]
    pub(crate) fn apply_pending_remote_video_resume_for_test(&mut self) -> bool {
        let player = match self.remote_session_ui.video_stream.as_mut() {
            Some(AppRemoteVideoStreamState::Opening(opening)) => opening.player.as_deref_mut(),
            Some(AppRemoteVideoStreamState::Starting(starting)) => {
                Some(starting.streaming.player.as_mut())
            }
            Some(AppRemoteVideoStreamState::Streaming(streaming)) => {
                Some(streaming.player.as_mut())
            }
            None => None,
        };
        let Some(player) = player else {
            return false;
        };
        player.apply_pending_remote_resume_for_test();
        true
    }

    #[allow(dead_code)] // Increment 6 routes the existing media play/pause command here.
    pub(crate) fn set_remote_video_streaming_playing(&self, playing: bool) -> bool {
        self.remote_session_ui
            .video_stream
            .as_ref()
            .is_some_and(|state| match state {
                AppRemoteVideoStreamState::Opening(_) => false,
                AppRemoteVideoStreamState::Starting(_) => false,
                AppRemoteVideoStreamState::Streaming(streaming) => {
                    let accepted = streaming.session.set_playing(playing);
                    if accepted.is_ok() {
                        streaming.playback.set_play_intent(playing);
                    }
                    accepted.is_ok()
                }
            })
    }

    #[allow(dead_code)] // Increment 6 exposes quality selection and returns the new generation.
    pub(crate) fn change_remote_video_streaming_quality(
        &mut self,
        quality: crate::video::stream::quality::QualityPreset,
        position_secs: f64,
    ) -> Result<StreamingGeneration, String> {
        let mut streaming = self
            .take_remote_video_streaming()
            .ok_or_else(|| "remote video streaming is not active".to_owned())?;
        let result = streaming.session.change_quality(quality, position_secs);
        if let Ok(change) = &result {
            self.remember_remote_audio_track_index(&streaming, change.confirmed_audio_choice);
        }
        self.remote_session_ui.video_stream = Some(AppRemoteVideoStreamState::Streaming(streaming));
        result.map(|change| change.generation)
    }

    fn apply_pending_remote_ui_requests(&mut self, handle: &SessionHandle, ctx: &egui::Context) {
        for pending in handle.take_pending_ui_requests() {
            match pending {
                ClaimedRemoteUiRequest::Write(pending) => {
                    if self.sidecar_restore_active() {
                        pending.complete(UiWriteOutcome::Write(write_error(
                            RemoteWriteErrorCode::Busy,
                            "サイドカーから設定を復元しています",
                        )));
                    } else {
                        self.apply_pending_remote_write(pending, ctx)
                    }
                }
                ClaimedRemoteUiRequest::BookResumeRead(pending) => {
                    if let Some(writer) = self.book_resume_writer.as_ref() {
                        let cutoff = writer.watermarks().admitted;
                        let receiver =
                            writer.read_position_after(&pending.key().storage_key(), cutoff);
                        self.remote_session_ui
                            .pending_resume_reads
                            .push(PendingRemoteResumeRead {
                                claimed: pending,
                                cutoff,
                                receiver,
                            });
                        continue;
                    }
                    if matches!(
                        pending.key(),
                        crate::book_resume_key::BookResumeKey::ArchiveLevel { .. }
                    ) {
                        crate::logger::log(
                            "remote_ipc: inner book resume read unavailable without writer"
                                .to_owned(),
                        );
                        pending.complete_position(None);
                        continue;
                    }
                    let latest =
                        self.last_book_resume
                            .as_ref()
                            .and_then(|(key, page, _, identity)| {
                                (key == pending.key()).then(|| {
                                    crate::book_resume_db::ReadingPosition {
                                        page: *page,
                                        identity: identity.clone(),
                                    }
                                })
                            });
                    let page = latest.or_else(|| {
                        self.book_resume_db
                            .as_ref()
                            .and_then(|db| db.get_position_key(pending.key()))
                    });
                    pending.complete_position(page);
                }
                ClaimedRemoteUiRequest::VideoStream(pending) => {
                    if self.sidecar_restore_active() {
                        pending.complete(VideoStreamUiOutcome::Error(VideoStreamError::new(
                            VideoStreamErrorCode::Busy,
                            "サイドカーから設定を復元しています",
                        )));
                    } else {
                        self.apply_remote_video_stream_request(pending);
                    }
                }
            }
        }
    }

    fn poll_remote_resume_reads(&mut self, ctx: &egui::Context) {
        let mut waiting = Vec::new();
        for pending in std::mem::take(&mut self.remote_session_ui.pending_resume_reads) {
            match pending.receiver.try_recv() {
                Ok(reply)
                    if reply.cutoff == pending.cutoff
                        && reply.completed_through >= pending.cutoff
                        && reply.status.is_ok() =>
                {
                    pending.claimed.complete_position(reply.position)
                }
                Ok(reply) => {
                    crate::logger::log(format!(
                        "remote_ipc: fenced resume read failed: {:?}",
                        reply.status
                    ));
                    pending.claimed.complete_position(None);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    pending.claimed.complete_position(None)
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => waiting.push(pending),
            }
        }
        self.remote_session_ui.pending_resume_reads = waiting;
        if !self.remote_session_ui.pending_resume_reads.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    fn poll_remote_reading_writes(&mut self) {
        let mut waiting = Vec::new();
        for write in std::mem::take(&mut self.remote_session_ui.pending_reading_writes) {
            match write {
                PendingRemoteReadingWrite::ViewSetting { pending, receiver } => {
                    let result = match receiver.try_recv() {
                        Ok(result) => result,
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            waiting
                                .push(PendingRemoteReadingWrite::ViewSetting { pending, receiver });
                            continue;
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            Err("表示設定の保存 worker が停止しました".into())
                        }
                    };
                    let response = match result {
                        Ok(()) => RemoteWriteResponse::Success(RemoteWriteResult::applied()),
                        Err(error) => write_error(RemoteWriteErrorCode::PersistenceFailed, error),
                    };
                    pending.complete(UiWriteOutcome::Write(response));
                }
                PendingRemoteReadingWrite::ViewTrim {
                    pending,
                    key,
                    receiver,
                } => {
                    let ownership = pending.ownership_response();
                    if ownership.status != SessionStatus::Active {
                        pending.complete(UiWriteOutcome::Session(ownership));
                        continue;
                    }
                    let result = match receiver.try_recv() {
                        Ok(result) => result,
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            waiting.push(PendingRemoteReadingWrite::ViewTrim {
                                pending,
                                key,
                                receiver,
                            });
                            continue;
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            Err("view trim worker stopped".into())
                        }
                    };
                    let response = match result {
                        Ok(state) => self.complete_remote_view_trim_write(&key, state),
                        Err(error) => write_error(RemoteWriteErrorCode::PersistenceFailed, error),
                    };
                    pending.complete(UiWriteOutcome::Write(response));
                }
                other => waiting.push(other),
            }
        }
        self.remote_session_ui.pending_reading_writes = waiting;
    }

    pub(crate) fn complete_remote_shift_reset(
        &mut self,
        reply: &crate::spread_shift::ShiftWriteReply,
    ) -> bool {
        let Some(pos) = self.remote_session_ui.pending_reading_writes.iter().position(|write| matches!(write, PendingRemoteReadingWrite::ShiftClear { sequence, .. } if *sequence == reply.sequence)) else {
            return false;
        };
        let pending = self
            .remote_session_ui
            .pending_reading_writes
            .remove(pos)
            .into_pending();
        let response = match &reply.status {
            Ok(()) => {
                self.show_feedback_toast("見開き調整を解除しました".into());
                RemoteWriteResponse::Success(RemoteWriteResult::applied())
            }
            Err(error) => {
                crate::logger::log(format!("remote_ipc: shift reset failed: {error}"));
                self.show_feedback_warning(format!("見開き調整を保存できませんでした: {error}"));
                write_error(
                    RemoteWriteErrorCode::PersistenceFailed,
                    "見開き調整の解除を保存できませんでした",
                )
            }
        };
        pending.complete(UiWriteOutcome::Write(response));
        true
    }

    fn apply_remote_video_stream_request(&mut self, pending: ClaimedVideoStreamUiRequest) {
        let request = pending.request().clone();
        if let VideoStreamUiRequest::Stop { session } = &request {
            let outcome = self.apply_remote_video_stop(*session);
            pending.complete(outcome);
            return;
        }
        if pending.ownership_response().status != SessionStatus::Active {
            pending.complete(VideoStreamUiOutcome::Error(VideoStreamError::new(
                VideoStreamErrorCode::SessionMismatch,
                "リモートセッションの操作権が移動しました",
            )));
            return;
        }
        let outcome = match request {
            VideoStreamUiRequest::Start {
                owner,
                path,
                quality,
                audio_track,
                budget,
            } => {
                self.begin_remote_video_start(
                    pending,
                    owner,
                    path,
                    quality.into(),
                    audio_track,
                    budget,
                );
                return;
            }
            VideoStreamUiRequest::Control { session, action } => {
                self.apply_remote_video_control(session, action)
            }
            VideoStreamUiRequest::Seek {
                session,
                position_secs,
            } => self.apply_remote_video_seek(session, position_secs),
            VideoStreamUiRequest::Thumbnail {
                session,
                position_secs,
                bar_width_px,
            } => self.apply_remote_video_thumbnail(session, position_secs, bar_width_px),
            VideoStreamUiRequest::Stop { .. } => unreachable!("stop is handled before ownership"),
        };
        pending.complete(outcome);
    }

    fn begin_remote_video_start(
        &mut self,
        claimed: ClaimedVideoStreamUiRequest,
        owner: RemoteSessionIdentity,
        requested_path: std::path::PathBuf,
        quality: crate::video::stream::quality::QualityPreset,
        audio_track: Option<usize>,
        budget: VideoStreamStartBudget,
    ) {
        if let Some(error) = budget.expired_error(VideoStreamStartStage::Ui) {
            claimed.complete(VideoStreamUiOutcome::Error(error));
            return;
        }
        if !self.settings.remote_video_streaming_enabled {
            claimed.complete(video_stream_ui_failure(
                "remote video streaming is disabled".to_owned(),
            ));
            return;
        }
        let ownership = self
            .remote_session_ui
            .handle
            .as_ref()
            .ok_or_else(|| "remote session service is unavailable".to_owned())
            .and_then(|handle| {
                handle
                    .streaming_owner(&owner)
                    .map(|_| ())
                    .map_err(|response| response.message)
            });
        if let Err(error) = ownership {
            claimed.complete(video_stream_ui_failure(error));
            return;
        }

        // Recheck the UI's latest snapshot at the player ownership boundary.
        if !self
            .settings
            .file_type_visibility
            .allows_physical_file(&requested_path)
        {
            claimed.complete(VideoStreamUiOutcome::Error(VideoStreamError::new(
                VideoStreamErrorCode::Unsupported,
                "表示するファイル種類の設定で、このファイルは非表示になっています",
            )));
            return;
        }

        // A new remote start replaces the previous remote-owned player. It does not route through
        // the local folder/viewer open path, so the existing remote-session dialog remains the
        // visible surface while the headless player decodes for the stream.
        self.cancel_remote_video_stream_state(
            VideoStreamErrorCode::Failed,
            "新しい動画ストリーミング開始要求に置き換えられました",
        );
        let player = self.try_build_remote_video_player(&requested_path);
        if let Some(player) = player.as_ref() {
            player.set_playing(false);
        }
        self.remote_session_ui.video_stream =
            Some(AppRemoteVideoStreamState::Opening(AppRemoteVideoOpening {
                claimed,
                owner,
                requested_path,
                quality,
                audio_track,
                player,
                budget,
                dsp_admission_deadline: std::time::Instant::now()
                    + remote_dsp_readiness_budget(budget.remaining()),
            }));
    }

    fn apply_remote_video_control(
        &mut self,
        session: u64,
        action: VideoStreamControlAction,
    ) -> VideoStreamUiOutcome {
        let Some(mut streaming) = self.take_remote_video_streaming() else {
            return video_stream_session_mismatch();
        };
        if streaming.session.id().0 != session {
            self.remote_session_ui.video_stream =
                Some(AppRemoteVideoStreamState::Streaming(streaming));
            return video_stream_session_mismatch();
        }
        let mut confirmed_retired = None;
        let result = match action {
            VideoStreamControlAction::Play => streaming
                .session
                .set_playing(true)
                .map(|()| streaming.playback.set_play_intent(true))
                .map_err(remote_streaming_control_error),
            VideoStreamControlAction::Pause => streaming
                .session
                .set_playing(false)
                .map(|()| streaming.playback.set_play_intent(false))
                .map_err(remote_streaming_control_error),
            VideoStreamControlAction::Volume { volume }
                if volume.is_finite() && (0.0..=1.0).contains(&volume) =>
            {
                streaming.player.set_volume(volume);
                streaming.playback.set_volume(volume);
                Ok(())
            }
            VideoStreamControlAction::Volume { .. } => Err(VideoStreamError::new(
                VideoStreamErrorCode::Failed,
                "volume must be finite and between 0 and 1",
            )),
            VideoStreamControlAction::Quality {
                quality,
                position_secs,
            } if position_secs.is_finite() && position_secs >= 0.0 => streaming
                .session
                .change_quality(quality.into(), position_secs)
                .map(|change| confirmed_retired = change.confirmed_audio_choice)
                .map_err(|error| VideoStreamError::new(VideoStreamErrorCode::Failed, error)),
            VideoStreamControlAction::Quality { .. } => Err(VideoStreamError::new(
                VideoStreamErrorCode::Failed,
                "quality position must be finite and non-negative",
            )),
            VideoStreamControlAction::AudioTrack {
                stream_index,
                position_secs,
                expected_generation,
            } => {
                let tracks = streaming.session.audio_tracks().to_vec();
                apply_remote_audio_track_control(
                    streaming.session.generation(),
                    expected_generation,
                    &tracks,
                    stream_index,
                    position_secs,
                    || {
                        let change = streaming
                            .session
                            .change_audio_track(stream_index, position_secs)?;
                        confirmed_retired = change.confirmed_audio_choice;
                        Ok(change.generation)
                    },
                )
            }
        };
        self.remember_remote_audio_track_index(&streaming, confirmed_retired);
        let snapshot = streaming.playback.snapshot();
        streaming.playback.update(
            streaming.player.duration(),
            snapshot.volume,
            snapshot.play_intent,
        );
        if result.is_ok()
            && let Some(handle) = self.remote_session_ui.handle.as_ref()
        {
            handle.publish_video_stream(streaming.published());
        }
        self.remote_session_ui.video_stream = Some(AppRemoteVideoStreamState::Streaming(streaming));
        match result {
            Ok(()) => VideoStreamUiOutcome::Controlled(SessionResponse {
                status: SessionStatus::Active,
                message: "remote session active".to_owned(),
                session_id: None,
            }),
            Err(error) => VideoStreamUiOutcome::Error(error),
        }
    }

    fn apply_remote_video_seek(
        &mut self,
        session: u64,
        position_secs: f64,
    ) -> VideoStreamUiOutcome {
        let Some(mut streaming) = self.take_remote_video_streaming() else {
            return video_stream_session_mismatch();
        };
        if streaming.session.id().0 != session {
            self.remote_session_ui.video_stream =
                Some(AppRemoteVideoStreamState::Streaming(streaming));
            return video_stream_session_mismatch();
        }
        let result = streaming.session.seek(position_secs);
        if let Ok(change) = &result {
            self.remember_remote_audio_track_index(&streaming, change.confirmed_audio_choice);
        }
        if result.is_ok()
            && let Some(handle) = self.remote_session_ui.handle.as_ref()
        {
            handle.publish_video_stream(streaming.published());
        }
        self.remote_session_ui.video_stream = Some(AppRemoteVideoStreamState::Streaming(streaming));
        result
            .map(|change| VideoStreamUiOutcome::Seeked(change.generation))
            .unwrap_or_else(video_stream_ui_failure)
    }

    fn apply_remote_video_thumbnail(
        &mut self,
        session: u64,
        position_secs: Option<f64>,
        bar_width_px: Option<f64>,
    ) -> VideoStreamUiOutcome {
        let Some(streaming) = self.take_remote_video_streaming() else {
            return video_stream_session_mismatch();
        };
        if streaming.session.id().0 != session {
            self.remote_session_ui.video_stream =
                Some(AppRemoteVideoStreamState::Streaming(streaming));
            return video_stream_session_mismatch();
        }
        let outcome = if let Some(position_secs) = position_secs {
            let Some(bar_width_px) = bar_width_px else {
                self.remote_session_ui.video_stream =
                    Some(AppRemoteVideoStreamState::Streaming(streaming));
                return video_stream_ui_failure("invalid remote thumbnail bar width".to_owned());
            };
            let duration_secs = streaming
                .player
                .info()
                .map(|info| info.duration_secs)
                .unwrap_or(0.0);
            let tolerance_secs = crate::video::thumbnail::effective_tolerance_from_physical_pixels(
                self.settings.video_seek_thumbnail_tolerance_secs,
                duration_secs,
                bar_width_px,
                1.0,
            );
            match streaming
                .player
                .request_remote_seek_thumbnail(position_secs, tolerance_secs)
            {
                Some(target_secs) => streaming
                    .player
                    .nearest_seek_thumbnail(target_secs, tolerance_secs)
                    .map_or(
                        VideoStreamUiOutcome::ThumbnailPending,
                        VideoStreamUiOutcome::ThumbnailReady,
                    ),
                None => video_stream_ui_failure("invalid remote thumbnail position".to_owned()),
            }
        } else {
            streaming.player.clear_remote_seek_thumbnail();
            VideoStreamUiOutcome::ThumbnailCleared
        };
        self.remote_session_ui.video_stream = Some(AppRemoteVideoStreamState::Streaming(streaming));
        outcome
    }

    fn apply_remote_video_stop(&mut self, session: u64) -> VideoStreamUiOutcome {
        let Some(state) = self.remote_session_ui.video_stream.take() else {
            return VideoStreamUiOutcome::Stopped;
        };
        match state {
            AppRemoteVideoStreamState::Opening(opening) => {
                self.remote_session_ui.video_stream =
                    Some(AppRemoteVideoStreamState::Opening(opening));
            }
            AppRemoteVideoStreamState::Starting(starting)
                if starting.streaming.session.id().0 == session =>
            {
                self.fail_remote_video_starting(
                    starting,
                    VideoStreamErrorCode::Failed,
                    "動画ストリーミング開始中に停止されました".to_owned(),
                );
            }
            AppRemoteVideoStreamState::Starting(starting) => {
                self.remote_session_ui.video_stream =
                    Some(AppRemoteVideoStreamState::Starting(starting));
            }
            AppRemoteVideoStreamState::Streaming(mut streaming)
                if streaming.session.id().0 == session =>
            {
                self.retire_remote_audio_stream(&mut streaming);
                streaming.player.set_playing(false);
                if let Some(handle) = self.remote_session_ui.handle.as_ref() {
                    handle.clear_video_stream(Some(session));
                }
            }
            AppRemoteVideoStreamState::Streaming(streaming) => {
                self.remote_session_ui.video_stream =
                    Some(AppRemoteVideoStreamState::Streaming(streaming));
            }
        }
        VideoStreamUiOutcome::Stopped
    }

    fn apply_pending_remote_write(&mut self, pending: ClaimedRemoteWrite, ctx: &egui::Context) {
        let ownership = pending.ownership_response();
        if ownership.status != SessionStatus::Active {
            pending.complete(UiWriteOutcome::Session(ownership));
            return;
        }
        // This is request acceptance, before bookmark or any other mutation is
        // submitted. Existing asynchronous write completions bypass this entry.
        if self.book_structural_op.is_some()
            && !matches!(
                pending.request(),
                RemoteWriteRequest::GetItemState { .. }
                    | RemoteWriteRequest::GetAdjustmentState { .. }
                    | RemoteWriteRequest::GetViewTrimState { .. }
                    | RemoteWriteRequest::ListBookBookmarks { .. }
            )
        {
            pending.complete(UiWriteOutcome::Write(write_error(
                RemoteWriteErrorCode::Busy,
                "製本処理中です",
            )));
            ctx.request_repaint();
            return;
        }
        // Include the bookmark early route in the same UndoAppend-only gate.
        // Read-only requests do not create a follow-up mutation.
        if !matches!(
            pending.request(),
            RemoteWriteRequest::GetItemState { .. }
                | RemoteWriteRequest::GetAdjustmentState { .. }
                | RemoteWriteRequest::GetViewTrimState { .. }
                | RemoteWriteRequest::ListBookBookmarks { .. }
        ) && self.book_append_undo_in_progress()
        {
            pending.complete(UiWriteOutcome::Write(write_error(
                RemoteWriteErrorCode::Busy,
                "本への追加を取り消しています",
            )));
            ctx.request_repaint();
            return;
        }
        let legacy_view_mode = if let Some(service) = &self.book_composition_service {
            let snapshot = service.snapshot();
            let admission = pending.composition_admission();
            match admission
                .validate(&snapshot)
                .and_then(|()| admission.legacy_spread_view_mode(&snapshot))
            {
                Ok(mode) => mode,
                Err(error) => {
                    pending.complete(UiWriteOutcome::Write(write_error(
                        RemoteWriteErrorCode::Unsupported,
                        error,
                    )));
                    return;
                }
            }
        } else {
            None
        };
        if let RemoteWriteRequest::SetSpread { address, .. }
        | RemoteWriteRequest::SetViewMode { address, .. } = pending.request()
            && crate::browser_view_policy::is_browser_view_directory(
                std::path::Path::new(&address.path),
                pending.reading_target_is_directory(),
                self.settings.browser_view_output_dir.as_deref(),
            )
        {
            pending.complete(UiWriteOutcome::Write(write_error(
                RemoteWriteErrorCode::Unsupported,
                "ブラウザ閲覧の保存先のフォルダは、単ページで表示します",
            )));
            return;
        }
        let view_setting = match pending.request() {
            RemoteWriteRequest::SetViewMode { address, mode } => Some((
                address,
                match mode {
                    mimageviewer_ipc::RemoteViewMode::Single => crate::settings::SpreadMode::Single,
                    mimageviewer_ipc::RemoteViewMode::Spread => crate::settings::SpreadMode::Ltr,
                    mimageviewer_ipc::RemoteViewMode::LandscapeSplit => {
                        crate::settings::SpreadMode::SplitLtr
                    }
                },
            )),
            RemoteWriteRequest::SetSpread { address, .. } => {
                legacy_view_mode.map(|mode| (address, mode))
            }
            _ => None,
        };
        if let Some((address, mode)) = view_setting {
            let result = remote_shift_scope(address).and_then(|scope| {
                let service = self
                    .book_composition_service
                    .clone()
                    .ok_or("composition service unavailable")?;
                if !self.admit_book_append_followup_mutation() {
                    return Err("本への追加を取り消しています".to_owned());
                }
                service.set_view_mode(scope, mode)
            });
            match result {
                Ok(receiver) => self
                    .remote_session_ui
                    .pending_reading_writes
                    .push(PendingRemoteReadingWrite::ViewSetting { pending, receiver }),
                Err(error) => pending.complete(UiWriteOutcome::Write(write_error(
                    RemoteWriteErrorCode::PersistenceFailed,
                    error,
                ))),
            }
            ctx.request_repaint();
            return;
        }
        if let Some(service) = self.book_composition_service.clone()
            && let RemoteWriteRequest::SetViewTrim {
                context_address,
                state,
                ..
            } = pending.request()
        {
            let result = (|| {
                let state = super::normalize_remote_view_trim_state(state).map_err(|_| {
                    RemoteWriteError::new(
                        RemoteWriteErrorCode::BadRequest,
                        "表示トリム設定が正しくありません",
                    )
                })?;
                let key = remote_spread_key(context_address)?;
                if self.view_trim_db.is_none() {
                    return Err(RemoteWriteError::new(
                        RemoteWriteErrorCode::PersistenceFailed,
                        "view_trim.db を利用できません",
                    ));
                }
                if !self.admit_book_append_followup_mutation() {
                    return Err(RemoteWriteError::new(
                        RemoteWriteErrorCode::Busy,
                        "本への追加を取り消しています",
                    ));
                }
                let published = key.clone();
                Ok((
                    published,
                    service.set_view_trim_book(key, state, pending.composition_admission().clone()),
                ))
            })();
            match result {
                Ok((key, receiver)) => self.remote_session_ui.pending_reading_writes.push(
                    PendingRemoteReadingWrite::ViewTrim {
                        pending,
                        key,
                        receiver,
                    },
                ),
                Err(error) => {
                    pending.complete(UiWriteOutcome::Write(RemoteWriteResponse::Error(error)))
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            return;
        }
        let _settings_family_lease = if remote_write_uses_settings_family(pending.request()) {
            match crate::settings_db::acquire_settings_family_read_lease() {
                Ok(lease) => Some(lease),
                Err(crate::settings_db::SettingsDbError::SettingsFamilyQuiescing) => {
                    pending.complete(UiWriteOutcome::Write(write_error(
                        RemoteWriteErrorCode::Busy,
                        "設定の復旧中です。少し待ってから再試行してください",
                    )));
                    ctx.request_repaint();
                    return;
                }
                Err(error) => {
                    crate::logger::log(format!(
                        "remote_ipc: settings-family write admission failed: {error}"
                    ));
                    pending.complete(UiWriteOutcome::Write(write_error(
                        RemoteWriteErrorCode::PersistenceFailed,
                        "設定の保存準備に失敗しました",
                    )));
                    ctx.request_repaint();
                    return;
                }
            }
        } else {
            None
        };
        if matches!(
            pending.request(),
            RemoteWriteRequest::SetBookmark { .. }
                | RemoteWriteRequest::GetItemState { .. }
                | RemoteWriteRequest::SetBookBookmarkTitle { .. }
                | RemoteWriteRequest::RemoveBookBookmark { .. }
        ) {
            self.begin_remote_bookmark_write(pending);
            return;
        }
        if let RemoteWriteRequest::RecordVideoProgress {
            address, sequence, ..
        } = pending.request()
            && !self.remote_session_ui.video_progress_order.accept(
                pending.generation(),
                std::path::Path::new(&address.path),
                *sequence,
            )
        {
            pending.complete(UiWriteOutcome::Write(RemoteWriteResponse::Success(
                RemoteWriteResult::applied(),
            )));
            return;
        }
        let response = if let RemoteWriteRequest::SetSpread {
            address,
            spread_mode,
            reading_direction,
        } = pending.request()
        {
            self.persist_remote_spread(
                address,
                *spread_mode,
                *reading_direction,
                pending.spread_defaults().filter(|defaults| {
                    self.remote_spread_row_free_defaults(address) == Some(*defaults)
                }),
            )
        } else if let Some(progress) = pending.reading_progress() {
            let RemoteWriteRequest::RecordReadingProgress {
                address,
                context_address,
                page_number,
                page_count,
                record_history,
                ..
            } = pending.request()
            else {
                unreachable!("validated progress retains its wire request")
            };
            self.persist_validated_remote_reading_progress(
                address,
                context_address,
                *page_number,
                *page_count,
                *record_history,
                progress,
            )
        } else {
            self.apply_remote_write_with_composition_admission(
                pending.request(),
                pending.composition_admission(),
            )
        };
        if matches!(response, RemoteWriteResponse::Success(_))
            && self.settings.remember_spread_shift_per_book
            && let RemoteWriteRequest::SetSpread { address, .. } = pending.request()
        {
            // The validated effective address owns the logical shift key.
            // The existing base setter remains synchronous; only its Q3 Clear
            // completion extends this same claimed request.
            let scope = remote_shift_scope(address);
            let result = scope.and_then(|scope| {
                let service = self
                    .spread_shift_service
                    .as_ref()
                    .ok_or_else(|| "shift service unavailable".to_owned())?;
                service.clear_shift(
                    scope,
                    crate::spread_shift::ShiftOperation {
                        context_id: self.spread_shift_context_id(),
                        items_generation: self.items_generation,
                        operation_sequence: pending.generation(),
                    },
                )
            });
            match result {
                Ok(sequence) => {
                    self.remote_session_ui
                        .pending_reading_writes
                        .push(PendingRemoteReadingWrite::ShiftClear { sequence, pending });
                }
                Err(error) => {
                    crate::logger::log(format!(
                        "remote_ipc: shift reset admission failed: {error}"
                    ));
                    pending.complete(UiWriteOutcome::Write(write_error(
                        RemoteWriteErrorCode::PersistenceFailed,
                        "見開き調整の解除を保存できませんでした",
                    )));
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            return;
        }
        pending.complete(UiWriteOutcome::Write(response));
        ctx.request_repaint();
    }

    #[cfg(test)]
    fn qualify_remote_write_for_test(
        &self,
        request: &RemoteWriteRequest,
    ) -> Result<crate::book_composition::CompositionWriteAdmission, RemoteWriteError> {
        // Unqualified fixture calls use the same worker admission as IPC. The
        // product UI always receives a qualified request and performs no FS I/O.
        if let Some(service) = self.book_composition_service.clone() {
            let request = request.clone();
            std::thread::spawn(move || {
                let session = SessionHandle::new();
                session.install_book_composition_service(Some(service));
                let engine = super::container::ContainerEngine::new_with_session(
                    Default::default(),
                    session,
                );
                engine.composition_write_admission(&request)
            })
            .join()
            .expect("remote composition qualification worker")
        } else {
            Ok(crate::book_composition::CompositionWriteAdmission::default())
        }
    }

    #[cfg(test)]
    fn apply_remote_write(&mut self, request: &RemoteWriteRequest) -> RemoteWriteResponse {
        let admission = self.qualify_remote_write_for_test(request);
        match admission {
            Ok(admission) => {
                self.apply_remote_write_with_composition_admission(request, &admission)
            }
            Err(error) => RemoteWriteResponse::Error(error),
        }
    }

    fn apply_remote_write_with_composition_admission(
        &mut self,
        request: &RemoteWriteRequest,
        qualified: &crate::book_composition::CompositionWriteAdmission,
    ) -> RemoteWriteResponse {
        if matches!(
            request,
            RemoteWriteRequest::SetSpread { .. }
                | RemoteWriteRequest::SetFinalCoverSpreadPreference { .. }
                | RemoteWriteRequest::SetSingletonSpreadPlacementPreference { .. }
                | RemoteWriteRequest::SetSingletonSpreadEndpointPreference { .. }
                | RemoteWriteRequest::SetPageAlonePreference { .. }
        ) {
            if let Some(service) = self.book_composition_service.as_ref() {
                let snapshot = service.snapshot();
                if let Err(error) = qualified.validate(&snapshot) {
                    return write_error(RemoteWriteErrorCode::Unsupported, error);
                }
                if matches!(qualified.legacy_spread_view_mode(&snapshot), Ok(Some(_))) {
                    return write_error(
                        RemoteWriteErrorCode::Internal,
                        "表示モードの非同期経路が使われませんでした",
                    );
                }
            }
        }
        match request {
            RemoteWriteRequest::SetViewMode { .. } => write_error(
                RemoteWriteErrorCode::Internal,
                "表示モードの非同期経路が使われませんでした",
            ),
            RemoteWriteRequest::SetSpread {
                address,
                spread_mode,
                reading_direction,
            } => self.persist_remote_spread(
                address,
                *spread_mode,
                *reading_direction,
                self.remote_spread_row_free_defaults(address),
            ),
            RemoteWriteRequest::SetFinalCoverSpreadPreference {
                address,
                preference,
            } => self.persist_remote_final_cover_spread_preference(address, *preference),
            RemoteWriteRequest::SetSingletonSpreadPlacementPreference {
                address,
                preference,
            } => self.persist_remote_singleton_spread_placement_preference(
                address,
                None,
                *preference,
            ),
            RemoteWriteRequest::SetSingletonSpreadEndpointPreference {
                address,
                endpoint,
                preference,
            } => self.persist_remote_singleton_spread_placement_preference(
                address,
                Some(*endpoint),
                *preference,
            ),
            RemoteWriteRequest::SetPageAlonePreference {
                address,
                endpoint,
                preference,
            } => self.persist_remote_page_alone_preference(address, *endpoint, *preference),
            RemoteWriteRequest::RecordReadingProgress { .. } => write_error(
                RemoteWriteErrorCode::BadRequest,
                "読書位置の検証結果がありません",
            ),
            RemoteWriteRequest::RecordVideoProgress {
                address,
                position_secs,
                duration_secs,
                ended,
                has_video,
                ..
            } => {
                self.apply_remote_media_resume_update(
                    crate::path_key::normalize_input_path(std::path::Path::new(&address.path)),
                    *position_secs,
                    *duration_secs,
                    *ended,
                    *has_video,
                );
                RemoteWriteResponse::Success(RemoteWriteResult::applied())
            }
            RemoteWriteRequest::SetRating { address, stars } => {
                self.persist_remote_rating(address, *stars)
            }
            RemoteWriteRequest::SetAdjustment {
                address,
                scope,
                values,
            } => self.persist_remote_adjustment(address, *scope, values),
            RemoteWriteRequest::GetAdjustmentState { address } => {
                self.remote_adjustment_state(address)
            }
            RemoteWriteRequest::SetViewTrim {
                address: _,
                context_address,
                state,
            } => self.persist_remote_view_trim(context_address, state),
            RemoteWriteRequest::GetViewTrimState {
                address: _,
                context_address,
            } => self.remote_view_trim_state(context_address),
            RemoteWriteRequest::SetSortOrder {
                scope: _,
                sort_order,
            } => self.persist_remote_sort_order(sort_order),
            RemoteWriteRequest::SetBookmark { .. }
            | RemoteWriteRequest::GetItemState { .. }
            | RemoteWriteRequest::ListBookBookmarks { .. }
            | RemoteWriteRequest::SetBookBookmarkTitle { .. }
            | RemoteWriteRequest::RemoveBookBookmark { .. } => write_error(
                RemoteWriteErrorCode::Internal,
                "ブックマーク要求の非同期経路が使われませんでした",
            ),
        }
    }

    fn begin_remote_bookmark_write(&mut self, pending: ClaimedRemoteWrite) {
        let request = pending.request().clone();
        let (address, context_address, page_index, action) = match request {
            RemoteWriteRequest::SetBookmark {
                address,
                context_address,
                page_index,
                bookmarked,
            } => (
                address,
                context_address,
                page_index,
                RemoteBookmarkRequestAction::SetPresence {
                    present: bookmarked,
                },
            ),
            RemoteWriteRequest::GetItemState {
                address,
                context_address,
                page_index,
                bookmark_supported,
            } => (
                address,
                context_address,
                page_index,
                RemoteBookmarkRequestAction::ReadState { bookmark_supported },
            ),
            RemoteWriteRequest::SetBookBookmarkTitle {
                address,
                context_address,
                page_index,
                id,
                title,
            } => (
                address,
                context_address,
                page_index,
                RemoteBookmarkRequestAction::SetTitle { id, title },
            ),
            RemoteWriteRequest::RemoveBookBookmark {
                address,
                context_address,
                page_index,
                id,
            } => (
                address,
                context_address,
                page_index,
                RemoteBookmarkRequestAction::Remove { id },
            ),
            _ => unreachable!("only bookmark-backed requests are deferred"),
        };
        let rating = if let RemoteBookmarkRequestAction::ReadState { bookmark_supported } = &action
        {
            let rating = match remote_rating_target(&self.settings, &address) {
                Ok(target) => {
                    let Some(db) = self.rating_db.as_ref() else {
                        pending.complete(UiWriteOutcome::Write(write_error(
                            RemoteWriteErrorCode::PersistenceFailed,
                            "レーティング DB を利用できません",
                        )));
                        return;
                    };
                    db.get(&target.key)
                }
                Err(error) => {
                    pending.complete(UiWriteOutcome::Write(RemoteWriteResponse::Error(error)));
                    return;
                }
            };
            if !bookmark_supported {
                pending.complete(UiWriteOutcome::Write(RemoteWriteResponse::Success(
                    RemoteWriteResult::item_state(RemoteItemState {
                        rating,
                        bookmark_supported: false,
                        bookmarked: false,
                    }),
                )));
                return;
            }
            Some(rating)
        } else {
            None
        };
        let draft =
            match remote_bookmark_draft(&self.settings, &address, &context_address, page_index) {
                Ok(draft) => draft,
                Err(error) => {
                    pending.complete(UiWriteOutcome::Write(RemoteWriteResponse::Error(error)));
                    return;
                }
            };
        let request_id = self.next_book_bookmark_request_id();
        if self.book_bookmark_service.is_some()
            && !matches!(&action, RemoteBookmarkRequestAction::ReadState { .. })
            && !self.admit_book_append_followup_mutation()
        {
            pending.complete(UiWriteOutcome::Write(write_error(
                RemoteWriteErrorCode::Busy,
                "本への追加を取り消しています",
            )));
            return;
        }
        let Some(service) = self.book_bookmark_service.as_ref() else {
            pending.complete(UiWriteOutcome::Write(write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "ブックマーク DB を利用できません",
            )));
            return;
        };
        let container_path = draft.container_path.clone();
        let kind = match action {
            RemoteBookmarkRequestAction::ReadState { .. } => {
                service.get_page_presence(request_id, draft);
                PendingRemoteBookmarkWriteKind::ReadState {
                    rating: rating.expect("read state computes rating"),
                }
            }
            RemoteBookmarkRequestAction::SetPresence { present } => {
                service.set_page_presence(request_id, draft, present);
                PendingRemoteBookmarkWriteKind::SetPresence
            }
            RemoteBookmarkRequestAction::SetTitle { id, title } => {
                service.set_title_in_container(request_id, id, title, container_path.clone());
                PendingRemoteBookmarkWriteKind::SetTitle
            }
            RemoteBookmarkRequestAction::Remove { id } => {
                service.remove_in_container(request_id, id, container_path.clone());
                PendingRemoteBookmarkWriteKind::Remove
            }
        };
        self.book_bookmark_pending_requests.insert(request_id);
        self.remote_session_ui.pending_bookmark_writes.insert(
            request_id,
            PendingRemoteBookmarkWrite {
                claimed: pending,
                kind,
                container_path,
            },
        );
    }

    fn remote_spread_row_free_defaults(
        &self,
        address: &mimageviewer_ipc::RemoteAddress,
    ) -> Option<(
        crate::settings::SpreadMode,
        crate::settings::ReadingFlow,
        crate::settings::ReadingDirection,
    )> {
        let document = std::path::Path::new(&address.path)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf") || ext.eq_ignore_ascii_case("epub"));
        crate::app::SpreadRestoreDefaults::for_book(&self.settings).resolve_row_free(
            self.settings.follow_document_reading_direction,
            if document { None } else { Some(None) },
        )
    }

    fn persist_remote_spread(
        &mut self,
        address: &mimageviewer_ipc::RemoteAddress,
        spread_mode: RemoteSpreadMode,
        reading_direction: RemoteReadingDirection,
        defaults: Option<(
            crate::settings::SpreadMode,
            crate::settings::ReadingFlow,
            crate::settings::ReadingDirection,
        )>,
    ) -> RemoteWriteResponse {
        let key = match remote_spread_key(address) {
            Ok(key) => key,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        let mode = core_spread_mode(spread_mode);
        let direction = core_reading_direction(mode, reading_direction);
        // Keep the released flow inheritance when classification is not known.
        // Deletion is separately allowed only by a proved row-free default.
        let default_flow = self.settings.default_reading_flow;
        if self.spread_db.is_ok() && !self.admit_book_append_followup_mutation() {
            return write_error(RemoteWriteErrorCode::Busy, "本への追加を取り消しています");
        }
        let Ok(db) = self.spread_db.as_mut() else {
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "spread.db を開けなかったため保存できません",
            );
        };
        let started = std::time::Instant::now();
        match db.set_mode_and_direction_with_optional_defaults(
            &key.exact,
            key.fallback.as_deref(),
            mode,
            direction,
            default_flow,
            defaults,
        ) {
            Ok(()) => {
                crate::logger::log(format!(
                    "remote_ipc: UI write applied kind=set_spread duration_ms={:.1}",
                    started.elapsed().as_secs_f64() * 1000.0
                ));
                RemoteWriteResponse::Success(RemoteWriteResult::applied())
            }
            Err(error) => {
                crate::logger::log(format!(
                    "remote_ipc: UI write failed kind=set_spread duration_ms={:.1} error={error}",
                    started.elapsed().as_secs_f64() * 1000.0
                ));
                write_error(
                    RemoteWriteErrorCode::PersistenceFailed,
                    "spread.db への保存に失敗しました",
                )
            }
        }
    }

    fn persist_remote_final_cover_spread_preference(
        &mut self,
        address: &mimageviewer_ipc::RemoteAddress,
        preference: RemoteFinalCoverSpreadPreference,
    ) -> RemoteWriteResponse {
        let key = match remote_spread_key(address) {
            Ok(key) => key,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        if self.spread_db.is_ok() && !self.admit_book_append_followup_mutation() {
            return write_error(RemoteWriteErrorCode::Busy, "本への追加を取り消しています");
        }
        let Ok(db) = self.spread_db.as_mut() else {
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "spread.db を開けなかったため保存できません",
            );
        };
        let started = std::time::Instant::now();
        match db.set_final_cover_spread_preference(
            &key.exact,
            key.fallback.as_deref(),
            core_final_cover_spread_preference(preference),
        ) {
            Ok(()) => {
                crate::logger::log(format!(
                    "remote_ipc: UI write applied kind=set_final_cover_spread_preference duration_ms={:.1}",
                    started.elapsed().as_secs_f64() * 1000.0
                ));
                RemoteWriteResponse::Success(RemoteWriteResult::applied())
            }
            Err(error) => {
                crate::logger::log(format!(
                    "remote_ipc: UI write failed kind=set_final_cover_spread_preference duration_ms={:.1} error={error}",
                    started.elapsed().as_secs_f64() * 1000.0
                ));
                write_error(
                    RemoteWriteErrorCode::PersistenceFailed,
                    "spread.db への保存に失敗しました",
                )
            }
        }
    }

    fn persist_remote_singleton_spread_placement_preference(
        &mut self,
        address: &mimageviewer_ipc::RemoteAddress,
        endpoint: Option<RemoteSingletonSpreadEndpoint>,
        preference: RemoteSingletonSpreadPlacementPreference,
    ) -> RemoteWriteResponse {
        let key = match remote_spread_key(address) {
            Ok(key) => key,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        if self.spread_db.is_ok() && !self.admit_book_append_followup_mutation() {
            return write_error(RemoteWriteErrorCode::Busy, "本への追加を取り消しています");
        }
        let Ok(db) = self.spread_db.as_mut() else {
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "spread.db を開けなかったため保存できません",
            );
        };
        let started = std::time::Instant::now();
        let result = db
            .get_singleton_spread_endpoint_preferences_with_fallback(
                &key.exact,
                key.fallback.as_deref(),
            )
            .and_then(|mut current| {
                let preference = core_singleton_spread_placement_preference(preference);
                match endpoint {
                    Some(RemoteSingletonSpreadEndpoint::First) => current.first = preference,
                    Some(RemoteSingletonSpreadEndpoint::Last) => current.last = preference,
                    None => {
                        current.first = preference;
                        current.last = preference;
                    }
                }
                db.set_singleton_spread_endpoint_preferences(
                    &key.exact,
                    key.fallback.as_deref(),
                    current,
                )
            });
        match result {
            Ok(()) => {
                crate::logger::log(format!(
                    "remote_ipc: UI write applied kind=set_singleton_spread_placement_preference duration_ms={:.1}",
                    started.elapsed().as_secs_f64() * 1000.0
                ));
                RemoteWriteResponse::Success(RemoteWriteResult::applied())
            }
            Err(error) => {
                crate::logger::log(format!(
                    "remote_ipc: UI write failed kind=set_singleton_spread_placement_preference duration_ms={:.1} error={error}",
                    started.elapsed().as_secs_f64() * 1000.0
                ));
                write_error(
                    RemoteWriteErrorCode::PersistenceFailed,
                    "spread.db への保存に失敗しました",
                )
            }
        }
    }

    fn persist_remote_page_alone_preference(
        &mut self,
        address: &mimageviewer_ipc::RemoteAddress,
        endpoint: mimageviewer_ipc::RemotePageAloneEndpoint,
        preference: mimageviewer_ipc::RemotePageAlonePreference,
    ) -> RemoteWriteResponse {
        let key = match remote_spread_key(address) {
            Ok(key) => key,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        if self.spread_db.is_ok() && !self.admit_book_append_followup_mutation() {
            return write_error(RemoteWriteErrorCode::Busy, "本への追加を取り消しています");
        }
        let Ok(db) = self.spread_db.as_mut() else {
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "spread.db を開けなかったため保存できません",
            );
        };
        let result = db
            .get_page_alone_preferences_with_fallback(&key.exact, key.fallback.as_deref())
            .and_then(|mut current| {
                let value = match preference {
                    mimageviewer_ipc::RemotePageAlonePreference::FollowGlobal => {
                        crate::settings::PageAlonePreference::FollowGlobal
                    }
                    mimageviewer_ipc::RemotePageAlonePreference::On => {
                        crate::settings::PageAlonePreference::On
                    }
                    mimageviewer_ipc::RemotePageAlonePreference::Off => {
                        crate::settings::PageAlonePreference::Off
                    }
                };
                match endpoint {
                    mimageviewer_ipc::RemotePageAloneEndpoint::AfterCover => {
                        current.after_cover = value
                    }
                    mimageviewer_ipc::RemotePageAloneEndpoint::Last => current.last = value,
                }
                db.set_page_alone_preferences(&key.exact, key.fallback.as_deref(), current)
            });
        match result {
            Ok(()) => RemoteWriteResponse::Success(RemoteWriteResult::applied()),
            Err(error) => {
                crate::logger::log(format!("remote_ipc: page-alone write failed: {error}"));
                write_error(
                    RemoteWriteErrorCode::PersistenceFailed,
                    "spread.db への保存に失敗しました",
                )
            }
        }
    }

    fn persist_validated_remote_reading_progress(
        &mut self,
        address: &mimageviewer_ipc::RemoteAddress,
        context_address: &mimageviewer_ipc::RemoteAddress,
        page_number: u32,
        page_count: u32,
        record_history: bool,
        validated: &super::session::ValidatedRemoteReadingProgress,
    ) -> RemoteWriteResponse {
        let target = match remote_reading_target(address, context_address) {
            Ok(target) => target,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        if let Some(resume) = &validated.resume {
            if self.book_resume_db.is_none() || self.book_resume_writer.is_none() {
                return write_error(
                    RemoteWriteErrorCode::PersistenceFailed,
                    "読書位置 DB を利用できません",
                );
            }
            // Keep the exact worker-validated position only after writer admission.
            if !self.persist_book_resume_key_with_identity(
                resume.key.clone(),
                resume.raw_index,
                resume.meter,
                Some(resume.identity.clone()),
            ) {
                return write_error(
                    RemoteWriteErrorCode::PersistenceFailed,
                    "読書位置の記録を受け付けられませんでした",
                );
            }
            self.remote_session_ui.recorded_book_positions.insert(
                resume.key.clone(),
                crate::book_resume_db::ReadingPosition {
                    page: resume.raw_index,
                    identity: Some(resume.identity.clone()),
                },
            );
        }

        if self.settings.reading_history_enabled
            && record_history
            && self.reading_history_db.is_some()
            && self.reading_history_writer.is_some()
        {
            let key = crate::path_key::normalize_keep_drive(&target.container_path);
            let now = std::time::Instant::now();
            let throttled =
                self.last_reading_history_touch
                    .as_ref()
                    .is_some_and(|(last_key, at)| {
                        last_key == &key
                            && now.duration_since(*at)
                                < crate::reading_history_db::READING_HISTORY_TOUCH_THROTTLE
                    });
            if !throttled {
                let title = target
                    .container_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_owned)
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| target.container_path.to_string_lossy().into_owned());
                let entry = crate::reading_history_db::ReadingHistoryEntry::new(
                    target.container_path,
                    target.history_kind,
                    None,
                    title,
                    validated
                        .history_has_position
                        .then_some(i64::from(page_number)),
                    validated
                        .history_has_position
                        .then_some(i64::from(page_count)),
                );
                if let Some(writer) = self.reading_history_writer.as_ref() {
                    writer.record(entry, self.settings.reading_history_limit);
                }
                self.last_reading_history_touch = Some((key, now));
            } else if validated.history_has_position {
                if let Some(writer) = &self.reading_history_writer {
                    writer.update_book_progress(key, i64::from(page_number), i64::from(page_count));
                }
            }
        }
        RemoteWriteResponse::Success(RemoteWriteResult::applied())
    }

    fn persist_remote_rating(
        &mut self,
        address: &mimageviewer_ipc::RemoteAddress,
        stars: u8,
    ) -> RemoteWriteResponse {
        let target = match remote_rating_target(&self.settings, address) {
            Ok(target) => target,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        if let Err(error) = self.write_user_rating_shared_deferred_from(
            &target.key,
            stars,
            Some(&target.meta),
            "remote",
            None,
        ) {
            crate::logger::log(format!("remote_ipc: rating write failed: {error}"));
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "rating.db への保存に失敗しました",
            );
        }
        self.publish_current_context_rating_writes();
        self.invalidate_rating_counts_cache();
        self.schedule_current_smart_folder_metadata_refresh(
            crate::app::smart_folder::SmartFolderMetadataDependency::Rating,
        );
        if self.settings.write_rating_to_xmp
            && let Some(path) = target.xmp_target
        {
            self.ensure_rating_write_handle();
            if let Some(handle) = self.rating_write_handle.as_ref() {
                handle.submit(crate::rating_write_worker::RatingWriteJob {
                    path,
                    rating: (stars != 0).then_some(stars),
                });
            }
        }
        RemoteWriteResponse::Success(RemoteWriteResult::applied())
    }

    fn remote_adjustment_state(
        &self,
        address: &mimageviewer_ipc::RemoteAddress,
    ) -> RemoteWriteResponse {
        let target = match remote_adjustment_target(&self.settings, address) {
            Ok(target) => target,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        if self.adjustment_db.is_none() {
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "画像補正 DB を利用できません",
            );
        }
        RemoteWriteResponse::Success(RemoteWriteResult::adjustment_state(
            self.remote_adjustment_state_for_target(&target),
        ))
    }

    fn remote_adjustment_state_for_target(
        &self,
        target: &crate::app::PageAdjustmentTarget,
    ) -> RemoteAdjustmentState {
        let page = self.stored_page_params_for_target(target);
        let standard = self.adjustment_standard_params_for_target(target);
        let effective = page.clone().unwrap_or_else(|| standard.clone());
        let ai_mode = self.settings.ai_feature_mode;
        let denoise_label = effective
            .denoise_model
            .as_deref()
            .and_then(crate::ai::ModelKind::from_str)
            .map(|model| model.display_label())
            .unwrap_or(if effective.denoise_model.is_some() {
                "不明"
            } else {
                "なし"
            })
            .to_string();
        RemoteAdjustmentState {
            effective_values: super::remote_adjustment_values(&effective),
            standard_values: super::remote_adjustment_values(&standard),
            selected_scope: if self.adjustment_standard_for_target(target)
                == crate::app::AdjustmentStandard::BookPageFixed
                || page.is_some()
            {
                RemoteAdjustmentScope::Page
            } else {
                RemoteAdjustmentScope::Standard
            },
            has_page_override: page.is_some(),
            standard_label: self.adjustment_standard_label_for_target(target),
            standard_available: matches!(
                self.adjustment_standard_for_target(target),
                crate::app::AdjustmentStandard::Writable(_)
            ),
            colorize_preset_slots: std::array::from_fn(|index| {
                self.settings.colorize_preset_slots.slots[index]
                    .as_ref()
                    .map(super::remote_colorize_params)
            }),
            ai_model_catalog: remote_ai_model_catalog_with_selection(
                ai_mode,
                &self.upscale_selection.capture(),
            ),
            post_filter: super::remote_post_filter_state(effective.post_filter),
            effective_ai_enabled: crate::ai::upscale_selection::upscale_candidate(
                ai_mode, &effective,
            ) || crate::ai::final_pipeline::effective_denoise_request(
                ai_mode, &effective,
            )
            .is_some(),
            read_only: RemoteAdjustmentReadOnlyState {
                manga_overlay_label: effective.manga_overlay().map(|overlay| {
                    format!(
                        "白黒漫画モデル: {} / {} (適用予定)",
                        if overlay.scope == crate::ai::upscale_selection::MangaScope::Mono {
                            "モノクロのページだけ"
                        } else {
                            "すべてのページ"
                        },
                        match overlay.scale {
                            crate::ai::upscale_selection::MangaScale::Auto => "自動",
                            crate::ai::upscale_selection::MangaScale::X2 => "2 倍",
                            crate::ai::upscale_selection::MangaScale::X4 => "4 倍",
                        },
                    )
                }),
                upscale_label: self.upscale_saved_label(effective.upscale_model.as_deref()),
                denoise_label,
            },
        }
    }

    fn persist_remote_adjustment(
        &mut self,
        address: &mimageviewer_ipc::RemoteAddress,
        scope: RemoteAdjustmentScope,
        values: &mimageviewer_ipc::RemoteAdjustmentValues,
    ) -> RemoteWriteResponse {
        let target = match remote_adjustment_target(&self.settings, address) {
            Ok(target) => target,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        if self.adjustment_db.is_none() {
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "画像補正 DB を利用できません",
            );
        }
        if scope == RemoteAdjustmentScope::Standard
            && self.adjustment_standard_for_target(&target)
                == crate::app::AdjustmentStandard::BookPageFixed
        {
            return write_error(
                RemoteWriteErrorCode::Unsupported,
                "製本ページの標準は無補正固定です",
            );
        }
        let base = match scope {
            RemoteAdjustmentScope::Page => self.effective_params_for_target(&target),
            RemoteAdjustmentScope::Standard => self.adjustment_standard_params_for_target(&target),
        };
        let params = match super::apply_remote_adjustment_values_with_selection(
            base,
            values,
            Some(&self.upscale_selection.capture()),
            Some(self.settings.ai_feature_mode),
        ) {
            Ok(params) => params,
            Err(message) => return write_error(RemoteWriteErrorCode::BadRequest, message),
        };
        let undo_target = target.clone();
        self.capture_adjust_full_for_target(
            undo_target,
            "リモート画像補正".to_string(),
            |app| match scope {
                RemoteAdjustmentScope::Page => {
                    app.restore_page_params_for_target(&target, Some(params));
                }
                RemoteAdjustmentScope::Standard => {
                    match app.adjustment_standard_for_target(&target) {
                        crate::app::AdjustmentStandard::Writable(
                            crate::app::AdjustmentStandardScope::Favorite(id),
                        ) => app.set_favorite_default(id, params),
                        crate::app::AdjustmentStandard::Writable(
                            crate::app::AdjustmentStandardScope::Global,
                        ) => app.copy_params_to_global(params),
                        crate::app::AdjustmentStandard::BookPageFixed => {
                            unreachable!("fixed standard rejected before capture")
                        }
                    }
                    if app.stored_page_params_for_target(&target).is_some() {
                        app.restore_page_params_for_target(&target, None);
                    }
                }
            },
        );
        RemoteWriteResponse::Success(RemoteWriteResult::adjustment_state(
            self.remote_adjustment_state_for_target(&target),
        ))
    }

    fn remote_view_trim_state(
        &mut self,
        context_address: &mimageviewer_ipc::RemoteAddress,
    ) -> RemoteWriteResponse {
        let key = match remote_spread_key(context_address) {
            Ok(key) => key,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        let Some(db) = self.view_trim_db.as_ref() else {
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "view_trim.db を利用できません",
            );
        };
        let loaded = db.load_book_preference_with_fallback(&key.exact, key.fallback.as_deref());
        let legacy_auto = loaded.allows_legacy_margin_fit_migration()
            && (matches!(
                self.settings.fullscreen_fit_mode,
                crate::settings::FullscreenFitMode::MarginFit
            ) || self.settings.margin_fit_enabled);
        if matches!(
            loaded,
            crate::view_trim_db::ViewTrimBookLoad::Invalid(_)
                | crate::view_trim_db::ViewTrimBookLoad::Error(_)
        ) {
            crate::logger::log(format!("remote_ipc: view trim read failed: {loaded:?}"));
            self.show_feedback_toast(
                "表示トリムの設定を読み込めないため、トリムなしで表示しています".into(),
            );
        }
        RemoteWriteResponse::Success(RemoteWriteResult::view_trim_state(
            super::remote_view_trim_wire_state(
                loaded.state_or_default(),
                self.settings.auto_view_trim_default_enabled,
                legacy_auto,
            ),
        ))
    }

    fn persist_remote_view_trim(
        &mut self,
        context_address: &mimageviewer_ipc::RemoteAddress,
        value: &serde_json::Value,
    ) -> RemoteWriteResponse {
        let mut state = match super::normalize_remote_view_trim_state(value) {
            Ok(state) => state,
            Err(message) => return write_error(RemoteWriteErrorCode::BadRequest, message),
        };
        let key = match remote_spread_key(context_address) {
            Ok(key) => key,
            Err(error) => return RemoteWriteResponse::Error(error),
        };
        if self.view_trim_db.is_some() && !self.admit_book_append_followup_mutation() {
            return write_error(RemoteWriteErrorCode::Busy, "本への追加を取り消しています");
        }
        let Some(db) = self.view_trim_db.as_ref() else {
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "view_trim.db を利用できません",
            );
        };
        let previous_separate = db
            .load_book_preference_with_fallback(&key.exact, key.fallback.as_deref())
            .state_or_default()
            .book_settings
            .spread_separate;
        if previous_separate != state.book_settings.spread_separate {
            let separate = state.book_settings.spread_separate;
            state.book_settings.spread_separate = previous_separate;
            state.book_settings = state.book_settings.with_spread_separate(separate);
        }
        if let Err(error) = db.set_book_state(&key.exact, key.fallback.as_deref(), state) {
            crate::logger::log(format!("remote_ipc: view trim write failed: {error}"));
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "view_trim.db への保存に失敗しました",
            );
        }
        self.complete_remote_view_trim_write(&key, state)
    }

    fn complete_remote_view_trim_write(
        &mut self,
        key: &crate::spread_db::SpreadContainerKey,
        state: crate::view_trim::ViewTrimBookState,
    ) -> RemoteWriteResponse {
        self.publish_saved_view_trim(
            Some((&key.exact, key.fallback.as_deref(), state)),
            std::iter::empty(),
            true,
        );
        if matches!(
            self.settings.fullscreen_fit_mode,
            crate::settings::FullscreenFitMode::MarginFit
        ) || self.settings.margin_fit_enabled
        {
            self.settings.fullscreen_fit_mode = crate::settings::FullscreenFitMode::Page;
            self.settings.margin_fit_enabled = false;
            if !self.settings.save_checked() {
                return write_error(
                    RemoteWriteErrorCode::PersistenceFailed,
                    "旧余白カット設定の移行に失敗しました",
                );
            }
        }
        RemoteWriteResponse::Success(RemoteWriteResult::view_trim_state(
            super::remote_view_trim_wire_state(
                state,
                self.settings.auto_view_trim_default_enabled,
                false,
            ),
        ))
    }

    fn persist_remote_sort_order(&mut self, value: &str) -> RemoteWriteResponse {
        let sort_order = match super::parse_sort_order_wire(value) {
            Ok(sort_order) => sort_order,
            Err(message) => return write_error(RemoteWriteErrorCode::BadRequest, message),
        };
        let previous = self.settings.sort_order;
        let previous_seed = self.settings.listing_shuffle_seed;
        if (previous != sort_order || sort_order == crate::settings::SortOrder::Shuffle)
            && !self.admit_book_append_followup_mutation()
        {
            return write_error(RemoteWriteErrorCode::Busy, "本への追加を取り消しています");
        }
        self.settings.choose_sort_order(sort_order);
        if !self.settings.save_checked() {
            self.settings.sort_order = previous;
            self.settings.listing_shuffle_seed = previous_seed;
            return write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "並べ替え設定を保存できませんでした",
            );
        }
        RemoteWriteResponse::Success(RemoteWriteResult::sort_state(
            super::remote_grid_sort_state(sort_order, None),
        ))
    }

    pub(crate) fn finish_remote_bookmark_event(
        &mut self,
        event: &crate::book_bookmarks::BookBookmarkEvent,
    ) -> bool {
        let request_id = match event {
            crate::book_bookmarks::BookBookmarkEvent::PagePresenceRead { request_id, .. }
            | crate::book_bookmarks::BookBookmarkEvent::PagePresenceSet { request_id, .. }
            | crate::book_bookmarks::BookBookmarkEvent::Removed { request_id, .. }
            | crate::book_bookmarks::BookBookmarkEvent::TitleUpdated { request_id, .. } => {
                *request_id
            }
            _ => return false,
        };
        let Some(pending) = self
            .remote_session_ui
            .pending_bookmark_writes
            .remove(&request_id)
        else {
            return matches!(
                event,
                crate::book_bookmarks::BookBookmarkEvent::PagePresenceRead { .. }
                    | crate::book_bookmarks::BookBookmarkEvent::PagePresenceSet { .. }
            );
        };
        self.book_bookmark_pending_requests.remove(&request_id);
        let (response, changed) = match (&pending.kind, event) {
            (
                PendingRemoteBookmarkWriteKind::ReadState { rating },
                crate::book_bookmarks::BookBookmarkEvent::PagePresenceRead {
                    result: Ok(bookmarked),
                    ..
                },
            ) => (
                RemoteWriteResponse::Success(RemoteWriteResult::item_state(RemoteItemState {
                    rating: *rating,
                    bookmark_supported: true,
                    bookmarked: *bookmarked,
                })),
                false,
            ),
            (
                PendingRemoteBookmarkWriteKind::SetPresence,
                crate::book_bookmarks::BookBookmarkEvent::PagePresenceSet { result: Ok(_), .. },
            )
            | (
                PendingRemoteBookmarkWriteKind::SetTitle,
                crate::book_bookmarks::BookBookmarkEvent::TitleUpdated { result: Ok(_), .. },
            )
            | (
                PendingRemoteBookmarkWriteKind::Remove,
                crate::book_bookmarks::BookBookmarkEvent::Removed { result: Ok(_), .. },
            ) => (
                RemoteWriteResponse::Success(RemoteWriteResult::applied()),
                true,
            ),
            (
                _,
                crate::book_bookmarks::BookBookmarkEvent::PagePresenceRead {
                    result: Err(error),
                    ..
                },
            )
            | (
                _,
                crate::book_bookmarks::BookBookmarkEvent::PagePresenceSet {
                    result: Err(error),
                    ..
                },
            )
            | (
                _,
                crate::book_bookmarks::BookBookmarkEvent::Removed {
                    result: Err(error), ..
                },
            )
            | (
                _,
                crate::book_bookmarks::BookBookmarkEvent::TitleUpdated {
                    result: Err(error), ..
                },
            ) => {
                crate::logger::log(format!(
                    "remote_ipc: bookmark service request failed request_id={request_id} error={error}"
                ));
                (
                    write_error(
                        RemoteWriteErrorCode::PersistenceFailed,
                        "ブックマーク DB の操作に失敗しました",
                    ),
                    false,
                )
            }
            _ => (
                write_error(
                    RemoteWriteErrorCode::Internal,
                    "ブックマーク応答の種別が一致しません",
                ),
                false,
            ),
        };
        if changed {
            self.invalidate_current_book_bookmarks_for_container(&pending.container_path);
            self.notify_bookmarks_changed();
        }
        pending.claimed.complete(UiWriteOutcome::Write(response));
        true
    }

    pub(crate) fn fail_remote_bookmark_writes(&mut self) {
        for (_, pending) in self.remote_session_ui.pending_bookmark_writes.drain() {
            pending.claimed.complete(UiWriteOutcome::Write(write_error(
                RemoteWriteErrorCode::PersistenceFailed,
                "ブックマーク service が停止しました",
            )));
        }
    }

    pub(crate) fn show_remote_session_dialog(&mut self, ctx: &egui::Context) {
        let session_snapshot = self
            .remote_session_ui
            .handle
            .as_ref()
            .map(SessionHandle::snapshot);
        let Some(session_snapshot) = session_snapshot else {
            return;
        };
        let phase = session_snapshot.phase;
        let Some(snapshot) = session_snapshot.active else {
            return;
        };
        let streaming_source = self
            .remote_session_ui
            .video_stream
            .as_ref()
            .map(|state| match state {
                AppRemoteVideoStreamState::Opening(opening) => &opening.requested_path,
                AppRemoteVideoStreamState::Starting(starting) => &starting.streaming.requested_path,
                AppRemoteVideoStreamState::Streaming(streaming) => &streaming.requested_path,
            })
            .map(|path| {
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            });
        let streaming_audio_status =
            self.remote_session_ui
                .video_stream
                .as_ref()
                .and_then(|state| match state {
                    AppRemoteVideoStreamState::Opening(_) => None,
                    AppRemoteVideoStreamState::Starting(starting) => {
                        Some(starting.streaming.session.access().audio_status())
                    }
                    AppRemoteVideoStreamState::Streaming(streaming) => {
                        Some(streaming.session.access().audio_status())
                    }
                });
        let mut disconnect = false;
        steady_modal(ctx, egui::Id::unique("remote_session_modal")).show(ctx, |ui| {
            ui.heading(match phase {
                super::session::RemoteControlPhase::AcquiringRemote => "リモート接続の準備中",
                super::session::RemoteControlPhase::DrainingRemote => {
                    "リモート接続を終了しています"
                }
                super::session::RemoteControlPhase::RemoteActive => "リモート接続中",
                super::session::RemoteControlPhase::Local => return,
            });
            ui.add_space(6.0);
            show_connection_summary(ui, &snapshot);
            ui.separator();
            if let Some(source) = streaming_source.as_deref() {
                ui.label(egui::RichText::new(format!("リモートへ配信中: {source}")).strong());
            }
            if let Some(status) = streaming_audio_status.as_ref() {
                if let Some(warning) = status.warning.as_deref() {
                    ui.colored_label(egui::Color32::from_rgb(255, 190, 90), warning);
                } else if status.active {
                    ui.label(format!(
                        "VST3: {} 個を配信音声へ適用中",
                        status.active_slots
                    ));
                }
            }
            ui.label(format!(
                "現在の処理: {}",
                snapshot.current_operation.as_deref().unwrap_or("待機中")
            ));
            ui.label(format!(
                "要求 {} 件 / 完了 {} 件 / 失敗 {} 件",
                snapshot.request_count, snapshot.completed_count, snapshot.failed_count
            ));
            ui.label(format!(
                "処理中 {} 件 / 待機 {} 件",
                snapshot.running_count, snapshot.queued_count
            ));
            ui.add_space(8.0);
            ui.label("切断するとローカル操作へ戻ります。リモートは次の操作時に再接続できます。");
            ui.add_space(8.0);
            if ui
                .add_enabled(
                    phase != super::session::RemoteControlPhase::DrainingRemote,
                    egui::Button::new("切断する").min_size(egui::vec2(160.0, 34.0)),
                )
                .clicked()
            {
                disconnect = true;
            }
        });
        if disconnect {
            if let Some(handle) = self.remote_session_ui.handle.as_ref() {
                handle.local_disconnect();
            }
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    pub(crate) fn show_remote_connection_dialog(&mut self, ctx: &egui::Context) {
        let dialog_open = self.remote_session_ui.connection_dialog.is_some();
        let session_logout_result = match &self.remote_session_ui.session_logout {
            RemoteSessionLogoutState::Running { receiver } => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(
                    "すべての端末のログアウト結果を受け取れませんでした".to_owned(),
                )),
            },
            RemoteSessionLogoutState::Idle
            | RemoteSessionLogoutState::Confirming
            | RemoteSessionLogoutState::Finished(_) => None,
        };
        if let Some(result) = session_logout_result {
            // 失敗はダイアログが開いていたかに関わらず、完了した時点で 1 度だけ残す。
            // 署名鍵が回っていないという事実は、利用者がその瞬間を見ていなくても記録が要る。
            if let Err(error) = &result {
                crate::logger::log(format!("remote_ipc: logout-all failed: {error}"));
            }
            let disconnect_local = self.remote_session_ui.session_logout.finish(result);
            if disconnect_local && let Some(handle) = self.remote_session_ui.handle.as_ref() {
                handle.local_disconnect();
            }
            if !dialog_open {
                // 誰も見ていないうちに終わった場合は、閉じたときと同じ後始末をここで済ませる
                // (成功表示を溜め込まない)。失敗は「もう一度試す」と一緒に残す。
                self.remote_session_ui.session_logout.dialog_closed();
            }
        }
        if matches!(
            &self.remote_session_ui.session_logout,
            RemoteSessionLogoutState::Running { .. }
        ) {
            // The receiver is core-owned, so keep polling even while the dialog is closed.
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }

        let Some(mut dialog) = self.remote_session_ui.connection_dialog.take() else {
            return;
        };
        let service_control = self.remote_session_ui.remote_service_control.clone();
        let tailnet_probe_result = match &dialog.tailnet_probe {
            RemoteTailnetProbeState::Running { receiver, previous } => match receiver.try_recv() {
                Ok(probe) => Some(Ok(probe)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err((
                    "Tailscale の状態確認結果を受け取れませんでした".to_owned(),
                    previous.clone(),
                ))),
            },
            RemoteTailnetProbeState::Idle
            | RemoteTailnetProbeState::Finished(_)
            | RemoteTailnetProbeState::Failed { .. } => None,
        };
        if let Some(result) = tailnet_probe_result {
            dialog.tailnet_probe = match result {
                Ok(probe) => RemoteTailnetProbeState::Finished(probe),
                Err((error, previous)) => RemoteTailnetProbeState::Failed { error, previous },
            };
            if matches!(
                &dialog.tailscale_serve_setup,
                RemoteTailscaleServeSetupState::Finished(Ok(()))
            ) {
                dialog.tailscale_serve_setup = RemoteTailscaleServeSetupState::Idle;
            }
        }
        let pin_update_result = match &dialog.pin_editor {
            RemotePinEditorState::Saving { receiver } => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("PIN の設定結果を受け取れませんでした".to_owned()))
                }
            },
            RemotePinEditorState::Hidden | RemotePinEditorState::Editing { .. } => None,
        };
        if let Some(result) = pin_update_result {
            dialog.pin_editor = match result {
                Ok(()) => RemotePinEditorState::Hidden,
                Err(error) => RemotePinEditorState::Editing {
                    input: String::new(),
                    error: Some(error),
                    request_focus: true,
                },
            };
        }
        let tailscale_serve_result = match &dialog.tailscale_serve_setup {
            RemoteTailscaleServeSetupState::Running { receiver } => match receiver.try_recv() {
                Ok(result) => Some(result.map_err(|error| error.user_message())),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(
                    "tailscale serve の設定結果を受け取れませんでした".to_owned(),
                )),
            },
            RemoteTailscaleServeSetupState::Idle | RemoteTailscaleServeSetupState::Finished(_) => {
                None
            }
        };
        if let Some(result) = tailscale_serve_result {
            dialog.tailscale_serve_setup = RemoteTailscaleServeSetupState::Finished(result);
            dialog.tailnet_probe.start(
                service_control
                    .as_ref()
                    .ok_or_else(|| "Tailscale の状態確認を開始できませんでした".to_owned())
                    .and_then(super::RemoteServiceControl::probe_tailnet),
            );
        }
        let pin_configured = service_control
            .as_ref()
            .is_some_and(super::RemoteServiceControl::pin_configured);
        let service_enabled = self.settings.remote_service_enabled;
        // 案内するコマンドは、実際に子プロセスへ渡している待受ポートから組み立てる。
        // 既定値を UI 側で持つと、表示と実行で出所が 2 つになる。
        let serve_port = service_control
            .as_ref()
            .map_or(mimageviewer_ipc::DEFAULT_REMOTE_PORT, |control| {
                control.port()
            });
        if !pin_configured && matches!(&dialog.pin_editor, RemotePinEditorState::Hidden) {
            dialog.pin_editor = RemotePinEditorState::Editing {
                input: String::new(),
                error: None,
                request_focus: true,
            };
        }
        let snapshot = self
            .remote_session_ui
            .handle
            .as_ref()
            .map(SessionHandle::snapshot);
        let remote_web_connected = snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.remote_web_connected);
        let remote_client_active = snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.active.is_some());
        let info = snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.remote_web.clone());
        let tailnet_probe = dialog.tailnet_probe.probe().cloned();
        let tailnet_elements = tailnet_probe.as_ref().map(remote_tailnet_elements);
        let tailnet_probe_running = dialog.tailnet_probe.is_running();
        let tailnet_probe_error = match &dialog.tailnet_probe {
            RemoteTailnetProbeState::Failed { error, .. } => Some(error.clone()),
            RemoteTailnetProbeState::Idle
            | RemoteTailnetProbeState::Running { .. }
            | RemoteTailnetProbeState::Finished(_) => None,
        };
        let service_diagnostic = self
            .remote_session_ui
            .remote_service_status
            .as_ref()
            .map(super::RemoteServiceStatus::snapshot)
            .unwrap_or(super::service::RemoteServiceDiagnostic::Stopped);
        let accepting = remote_web_connected && info.is_some();
        let key_expiry_display = remote_key_expiry_display(
            tailnet_probe
                .as_ref()
                .and_then(|probe| probe.key_expiry_unix_seconds),
            current_unix_seconds(),
        );
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let mut open = true;
        let mut requested_enabled = None;
        let mut close_requested = false;
        let mut begin_tailnet_probe = false;
        let mut begin_tailscale_serve_setup = false;
        let mut begin_session_logout = false;
        egui::Window::new("リモート接続")
            .drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("remote_connection_dialog"))
            .collapsible(false)
            .resizable(false)
            .default_width(560.0)
            .open(&mut open)
            .show(ctx, |ui| {
                let mut begin_pin_save = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label("Tailscale:");
                    ui.strong(match tailnet_probe.as_ref() {
                        Some(probe) if probe.cli_found => "見つかりました",
                        Some(_) => "見つかりません",
                        None if tailnet_probe_running => "確認中",
                        None => "確認できません",
                    });
                    if tailnet_probe_running {
                        ui.spinner();
                    }
                    if ui
                        .add_enabled(!tailnet_probe_running, egui::Button::new("再確認"))
                        .clicked()
                    {
                        begin_tailnet_probe = true;
                    }
                });
                if let Some(error) = tailnet_probe_error.as_deref() {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                if tailnet_elements.is_some_and(|elements| elements.show_install_guidance) {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "リモート接続の準備には Tailscale が必要です。先にこの PC へインストールして、サインインしてください。",
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.hyperlink_to("Tailscale を入手する", REMOTE_TAILSCALE_DOWNLOAD_URL);
                        ui.separator();
                        ui.hyperlink_to("設定手順を開く", REMOTE_MANUAL_URL);
                    });
                }
                if let Some(probe) = tailnet_probe.as_ref()
                    && let Some(elements) = tailnet_elements
                    && elements.show_details
                {
                    ui.label(format!(
                        "HTTPS 証明書: {}",
                        remote_https_certificate_status_label(probe.https_certificate)
                    ));
                    if probe.https_certificate == RemoteWebFeatureStatus::NotConfigured {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "tailnet で HTTPS 証明書が有効になっていないため、tailscale serve を設定できません。",
                        );
                        ui.label(
                            "Tailscale 管理コンソールの DNS ページで HTTPS 証明書を有効にしてください。",
                        );
                        ui.hyperlink_to(
                            "Tailscale の DNS 設定を開く",
                            REMOTE_TAILSCALE_DNS_URL,
                        );
                    }
                    show_remote_key_expiry(
                        ui,
                        probe.key_expiry_unix_seconds,
                        key_expiry_display,
                    );
                    ui.label(format!(
                        "tailscale serve: {}",
                        remote_feature_status_label(probe.serve)
                    ));
                    if elements.serve.show_unknown_message || elements.show_state_unreadable {
                        ui.label("Tailscale は見つかりましたが、現在の状態を読み取れません。");
                    }
                    if elements.serve.show_setup_button {
                        ui.label(format!(
                            "この PC の {serve_port} 番を、tailnet 内から HTTPS で開けるようにします。"
                        ));
                        ui.label("TLS は Tailscale が処理します。インターネットには公開されません。");
                        ui.label("実行するコマンド:");
                        ui.monospace(format!("tailscale serve --bg {serve_port}"));
                        if elements.serve.show_unsupported_path_warning
                            && let Some(path) =
                                probe.serve_unsupported_path.as_deref()
                        {
                            ui.colored_label(
                                ui.visuals().warn_fg_color,
                                format!(
                                    "tailscale serve は {path} に設定されています。mImageViewer はパスを付けた公開に対応していないため、この URL では接続できません。"
                                ),
                            );
                        }
                        if elements.serve.show_conflict_warning
                            && let Some(conflict) = probe.serve_conflict.as_deref()
                        {
                            let error_color = ui.visuals().error_fg_color;
                            ui.colored_label(
                                error_color,
                                format!(
                                    "現在 tailscale serve の / は {conflict} に割り当てられています。設定すると置き換わります。"
                                ),
                            );
                        }
                        let running = matches!(
                            &dialog.tailscale_serve_setup,
                            RemoteTailscaleServeSetupState::Running { .. }
                        );
                        let awaiting_refresh = matches!(
                            &dialog.tailscale_serve_setup,
                            RemoteTailscaleServeSetupState::Finished(Ok(()))
                        );
                        if ui
                            .add_enabled(
                                elements.serve.setup_button_enabled && !running && !awaiting_refresh,
                                egui::Button::new("tailscale serve を設定する")
                                    .min_size(egui::vec2(220.0, 34.0)),
                            )
                            .clicked()
                        {
                            begin_tailscale_serve_setup = true;
                        }
                    }
                    if elements.serve.show_removal_note {
                        ui.small("解除は Tailscale 側で行ってください。");
                    }
                }
                if !matches!(
                    &dialog.tailscale_serve_setup,
                    RemoteTailscaleServeSetupState::Idle
                ) {
                    match &dialog.tailscale_serve_setup {
                        RemoteTailscaleServeSetupState::Running { .. } => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("tailscale serve を設定しています...");
                            });
                        }
                        RemoteTailscaleServeSetupState::Finished(Ok(())) => {
                            ui.label("設定しました。接続状態を再確認しています...");
                        }
                        RemoteTailscaleServeSetupState::Finished(Err(error)) => {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        }
                        RemoteTailscaleServeSetupState::Idle => {}
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("PIN:");
                    ui.strong(if pin_configured {
                        "設定済み"
                    } else {
                        "未設定"
                    });
                    if pin_configured
                        && matches!(&dialog.pin_editor, RemotePinEditorState::Hidden)
                        && ui.button("PIN を変更").clicked()
                    {
                        dialog.pin_editor = RemotePinEditorState::Editing {
                            input: String::new(),
                            error: None,
                            request_focus: true,
                        };
                    }
                });
                match &mut dialog.pin_editor {
                    RemotePinEditorState::Hidden => {}
                    RemotePinEditorState::Editing {
                        input,
                        error,
                        request_focus,
                    } => {
                        ui.horizontal(|ui| {
                            let response = crate::ime_focus::add_singleline_sensitive(
                                ui,
                                input,
                                None,
                                |edit| {
                                    edit.password(true)
                                        .desired_width(260.0)
                                        .hint_text("6文字以上（半角英数字・記号、空白なし）")
                                        .id(egui::Id::unique("remote_connection_pin"))
                                },
                            );
                            if *request_focus {
                                response.request_focus();
                                *request_focus = false;
                            }
                            if ui.button("設定").clicked() {
                                begin_pin_save = true;
                            }
                        });
                        if let Some(error) = error {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                        }
                    }
                    RemotePinEditorState::Saving { .. } => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("PIN を保存しています...");
                        });
                    }
                }
                if begin_pin_save {
                    let pin = match &mut dialog.pin_editor {
                        RemotePinEditorState::Editing { input, .. } => std::mem::take(input),
                        RemotePinEditorState::Hidden | RemotePinEditorState::Saving { .. } => {
                            String::new()
                        }
                    };
                    match mimageviewer_ipc::validate_pin(&pin) {
                        Err(error) => {
                            dialog.pin_editor = RemotePinEditorState::Editing {
                                input: pin,
                                error: Some(error),
                                request_focus: true,
                            };
                        }
                        Ok(()) => {
                            if let Some(control) = service_control.as_ref() {
                                match control.set_pin(pin) {
                                    Ok(receiver) => {
                                        dialog.pin_editor =
                                            RemotePinEditorState::Saving { receiver };
                                    }
                                    Err(error) => {
                                        dialog.pin_editor = RemotePinEditorState::Editing {
                                            input: String::new(),
                                            error: Some(error),
                                            request_focus: true,
                                        };
                                    }
                                }
                            } else {
                                dialog.pin_editor = RemotePinEditorState::Editing {
                                    input: pin,
                                    error: Some("PIN の設定を開始できませんでした".to_owned()),
                                    request_focus: true,
                                };
                            }
                        }
                    }
                }
                ui.small("PIN の設定・変更後、有効なリモート接続は自動的に再起動します。");
                ui.small("署名鍵も更新されるため、接続中の端末では PIN の再入力が必要になります。");
                if pin_configured {
                    ui.add_space(4.0);
                    match &self.remote_session_ui.session_logout {
                        RemoteSessionLogoutState::Idle => {
                            if ui.button("すべての端末をログアウト").clicked() {
                                self.remote_session_ui
                                    .session_logout
                                    .request_confirmation();
                            }
                        }
                        RemoteSessionLogoutState::Confirming => {}
                        RemoteSessionLogoutState::Running { .. } => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("すべての端末をログアウトしています...");
                            });
                        }
                        RemoteSessionLogoutState::Finished(Ok(())) => {
                            ui.label("すべての端末をログアウトしました。PIN は変わっていません。");
                        }
                        RemoteSessionLogoutState::Finished(Err(error)) => {
                            ui.colored_label(ui.visuals().error_fg_color, error);
                            if ui.button("もう一度試す").clicked() {
                                self.remote_session_ui
                                    .session_logout
                                    .request_confirmation();
                            }
                        }
                    }
                }
                ui.add_space(6.0);
                if remote_enable_warning_visible(service_enabled) {
                    let error_color = ui.visuals().error_fg_color;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.label(
                            egui::RichText::new(REMOTE_ENABLE_WARNING_PREFIX).color(error_color),
                        );
                        ui.label(
                            egui::RichText::new(REMOTE_ENABLE_WARNING_EMPHASIS)
                                .strong()
                                .color(error_color),
                        );
                        ui.label(
                            egui::RichText::new(REMOTE_ENABLE_WARNING_SUFFIX).color(error_color),
                        );
                    });
                    ui.hyperlink_to("詳しい説明を既定のブラウザで開く", REMOTE_MANUAL_URL);
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                remote_enable_action_allowed(pin_configured),
                                egui::Button::new("リモート接続を有効にする")
                                    .min_size(egui::vec2(220.0, 34.0)),
                            )
                            .clicked()
                        {
                            requested_enabled = Some(true);
                        }
                        if !pin_configured {
                            ui.small("PIN が未設定のため有効にできません。");
                        }
                    });
                } else if ui
                    .add(
                        egui::Button::new("リモート接続を無効にする")
                            .min_size(egui::vec2(220.0, 34.0)),
                    )
                    .clicked()
                {
                    requested_enabled = Some(false);
                }
                ui.separator();
                let state_label = remote_connection_state_label(accepting, &service_diagnostic);
                ui.horizontal(|ui| {
                    ui.label("状態:");
                    ui.strong(state_label);
                });
                ui.horizontal(|ui| {
                    ui.label("利用状況:");
                    ui.strong(remote_client_state_label(remote_client_active));
                });

                let (local_url, show_public) = remote_connection_address_rows(
                    accepting,
                    info.as_ref()
                        .map_or(RemoteWebFeatureStatus::Unknown, |info| info.tailscale_serve),
                    serve_port,
                );
                if let Some(local_url) = local_url {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("この PC のブラウザから:");
                        ui.monospace(&local_url);
                        if ui.button("コピー").clicked() {
                            ui.ctx().copy_text(local_url.clone());
                        }
                    });
                }

                if !accepting {
                    match &service_diagnostic {
                        super::service::RemoteServiceDiagnostic::VersionMismatch => {
                            ui.label("本体とリモート接続機能の版が一致しません。");
                            ui.label("両方を同じビルドで更新してください。");
                        }
                        super::service::RemoteServiceDiagnostic::Error(error) => {
                            ui.label(error);
                        }
                        super::service::RemoteServiceDiagnostic::Starting => {
                            ui.small("通常は数秒で接続先が表示されます。");
                        }
                        super::service::RemoteServiceDiagnostic::Stopped => {}
                    }
                }

                if let Some(info) = info.as_ref()
                    && show_public
                {
                    ui.separator();
                    paint_qr(ui, &info.public_url);
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.monospace(&info.public_url);
                        if ui.button("コピー").clicked() {
                            ui.ctx().copy_text(info.public_url.clone());
                        }
                    });
                    ui.small("QR コードには接続先だけが含まれ、PIN などの認証情報は含まれません。");
                }

                ui.separator();
                if ui.button("閉じる").clicked() {
                    close_requested = true;
                }
            });

        let logout_confirmation_open = matches!(
            &self.remote_session_ui.session_logout,
            RemoteSessionLogoutState::Confirming
        );
        if logout_confirmation_open {
            let mut confirm = false;
            let mut cancel = escape_pressed;
            let response = steady_modal(ctx, egui::Id::unique("remote_logout_all_confirm")).show(
                ctx,
                |ui| {
                    ui.set_min_width(420.0);
                    ui.heading("すべての端末をログアウト");
                    ui.add_space(8.0);
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "この PC に接続中の端末を含め、すべての端末で PIN の再入力が必要になります。",
                    );
                    ui.label("PIN 自体は変わりません。");
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("ログアウトする").clicked() {
                            confirm = true;
                        }
                        if ui.button("キャンセル").clicked() {
                            cancel = true;
                        }
                    });
                },
            );
            if confirm {
                begin_session_logout = true;
            } else if cancel || response.should_close() {
                self.remote_session_ui.session_logout.cancel_confirmation();
            }
        }

        if begin_tailnet_probe {
            dialog.tailnet_probe.start(
                service_control
                    .as_ref()
                    .ok_or_else(|| "Tailscale の状態確認を開始できませんでした".to_owned())
                    .and_then(super::RemoteServiceControl::probe_tailnet),
            );
            ctx.request_repaint();
        }

        if begin_tailscale_serve_setup {
            let request = service_control
                .as_ref()
                .ok_or_else(|| "tailscale serve の設定を開始できませんでした".to_owned())
                .and_then(super::RemoteServiceControl::configure_tailscale_serve);
            let start_failed = request.is_err();
            dialog.tailscale_serve_setup = match request {
                Ok(receiver) => RemoteTailscaleServeSetupState::Running { receiver },
                Err(error) => RemoteTailscaleServeSetupState::Finished(Err(error)),
            };
            if start_failed {
                dialog.tailnet_probe.start(
                    service_control
                        .as_ref()
                        .ok_or_else(|| "Tailscale の状態確認を開始できませんでした".to_owned())
                        .and_then(super::RemoteServiceControl::probe_tailnet),
                );
            }
            ctx.request_repaint();
        }

        if begin_session_logout {
            let result = service_control
                .as_ref()
                .ok_or_else(|| "すべての端末のログアウトを開始できませんでした".to_owned())
                .and_then(super::RemoteServiceControl::rotate_session_secret);
            self.remote_session_ui.session_logout.start(result);
            ctx.request_repaint();
        }

        if let Some(enabled) = requested_enabled.filter(|_| self.help_ask.is_none()) {
            self.settings.remote_service_enabled = enabled;
            self.settings.save();
            if let Some(control) = service_control.as_ref() {
                control.set_enabled(enabled);
            } else if enabled
                && let Some(status) = self.remote_session_ui.remote_service_status.as_ref()
            {
                status.set_error("リモート接続を開始できませんでした");
            }
            ctx.request_repaint();
        }

        if close_requested || (escape_pressed && !logout_confirmation_open) || !open {
            self.remote_session_ui.session_logout.dialog_closed();
            self.remote_session_ui.connection_dialog = None;
        } else {
            let pin_saving = matches!(&dialog.pin_editor, RemotePinEditorState::Saving { .. });
            let tailscale_running = matches!(
                &dialog.tailscale_serve_setup,
                RemoteTailscaleServeSetupState::Running { .. }
            );
            let tailnet_probe_running = dialog.tailnet_probe.is_running();
            self.remote_session_ui.connection_dialog = Some(dialog);
            ctx.request_repaint_after(
                if pin_saving || tailscale_running || tailnet_probe_running {
                    std::time::Duration::from_millis(50)
                } else {
                    std::time::Duration::from_secs(1)
                },
            );
        }
    }

    fn queue_local_display_after_remote_release(
        &mut self,
        snapshot: &super::session::SessionSnapshot,
    ) {
        self.remote_session_ui.paused_animation_restore_key = None;
        let view = if self.items_are_reading_history_view {
            ReloadedView::ReadingHistory
        } else if self.items_are_rating_view {
            ReloadedView::Rating
        } else if self.items_are_bookmark_view {
            ReloadedView::Bookmarks
        } else if self.items_are_smart_folder_view {
            self.current_smart_folder_id
                .map(ReloadedView::SmartFolder)
                .unwrap_or(ReloadedView::Other)
        } else {
            ReloadedView::Other
        };
        self.remote_session_ui.pending_local_display = Some(PendingLocalDisplay {
            acquisition_sequence: snapshot.acquisition_sequence,
            control_return_sequence: snapshot.control_return_sequence,
            view,
        });
    }

    /// UI consumes the one return-owned slot. A later acquire invalidates that
    /// return even when no UI ran between return and reacquire.
    pub(crate) fn continue_remote_local_display(&mut self) {
        let Some(pending) = self.remote_session_ui.pending_local_display.take() else {
            return;
        };
        let current = self
            .remote_session_ui
            .handle
            .as_ref()
            .map(SessionHandle::snapshot);
        if !current.as_ref().is_some_and(|current| {
            current.phase == super::session::RemoteControlPhase::Local
                && current.acquisition_sequence == pending.acquisition_sequence
                && current.control_return_sequence == pending.control_return_sequence
        }) {
            return;
        }

        // Consume only after validating the return. A coalesced reacquire keeps
        // these positions for the next real return, without reading the DB.
        let positions = std::mem::take(&mut self.remote_session_ui.recorded_book_positions);
        self.folder_history.retain(|path, _| {
            !positions.contains_key(&crate::book_resume_key::BookResumeKey::legacy(path))
        });
        let refresh_intent = self.current_book_resume_key().and_then(|key| {
            positions
                .get(&key)
                .and_then(|position| self.captured_book_resume_refresh_intent(&key, position))
        });

        // Reload Remote's changes without recreating local viewers.
        match pending.view {
            ReloadedView::ReadingHistory => {
                self.enter_reading_history();
            }
            ReloadedView::Rating => {
                self.reload_current_rating_view_preserving_sort();
            }
            ReloadedView::Bookmarks => {
                self.refresh_bookmark_browser();
            }
            ReloadedView::SmartFolder(id) => {
                self.refresh_smart_folder_staged(id);
            }
            ReloadedView::Other => {
                if self.current_folder.is_some() {
                    if let Some(intent) = refresh_intent {
                        self.reload_current_folder_preserving_override_with_intent(intent);
                    } else {
                        self.reload_current_folder_preserving_override();
                    }
                } else if self.initialized
                    && self.startup_open_path.is_none()
                    && self.startup_open_path_resolve_pending.is_none()
                    && matches!(
                        self.top_level_grid_view.surface(),
                        crate::app::top_level_grid_view::TopLevelGridSurface::Folder
                    )
                {
                    miv_startup::record_detail(
                        "initial-navigation.remote-return",
                        "default-target-redispatch-timeline-only",
                    );
                    self.open_default_startup_target();
                }
            }
        }
        crate::logger::log("remote_ipc: local control restored; current view reload requested");
    }
}

/// Exhaustive admission classifier for Remote UI writes. `SetSortOrder` and
/// `RecordVideoProgress` mutate settings.db through the in-memory `Settings` mirror;
/// the remaining variants belong to other databases or read-only response paths and stay
/// available during settings recovery.
fn remote_write_uses_settings_family(request: &RemoteWriteRequest) -> bool {
    match request {
        RemoteWriteRequest::SetSortOrder { .. }
        | RemoteWriteRequest::RecordVideoProgress { .. } => true,
        RemoteWriteRequest::SetViewMode { .. }
        | RemoteWriteRequest::SetSpread { .. }
        | RemoteWriteRequest::SetFinalCoverSpreadPreference { .. }
        | RemoteWriteRequest::SetSingletonSpreadPlacementPreference { .. }
        | RemoteWriteRequest::SetSingletonSpreadEndpointPreference { .. }
        | RemoteWriteRequest::SetPageAlonePreference { .. }
        | RemoteWriteRequest::RecordReadingProgress { .. }
        | RemoteWriteRequest::SetRating { .. }
        | RemoteWriteRequest::SetBookmark { .. }
        | RemoteWriteRequest::GetItemState { .. }
        | RemoteWriteRequest::ListBookBookmarks { .. }
        | RemoteWriteRequest::SetBookBookmarkTitle { .. }
        | RemoteWriteRequest::RemoveBookBookmark { .. }
        | RemoteWriteRequest::SetAdjustment { .. }
        | RemoteWriteRequest::GetAdjustmentState { .. }
        | RemoteWriteRequest::SetViewTrim { .. }
        | RemoteWriteRequest::GetViewTrimState { .. } => false,
    }
}

fn remote_spread_key(
    address: &mimageviewer_ipc::RemoteAddress,
) -> Result<crate::spread_db::SpreadContainerKey, RemoteWriteError> {
    let root = remote_logical_path(address)?;
    let segments = match &address.subresource {
        RemoteSubresource::File => Vec::new(),
        RemoteSubresource::ZipDirectory { prefix } => prefix
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(str::to_owned)
            .collect(),
        RemoteSubresource::ZipEntry { .. } | RemoteSubresource::PdfPage { .. } => {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::Unsupported,
                "ページ単体には見開き設定を保存できません",
            ));
        }
    };
    Ok(crate::spread_db::container_key_with_fallback(
        &root, &segments,
    ))
}

fn remote_shift_scope(
    address: &mimageviewer_ipc::RemoteAddress,
) -> Result<crate::book_scope::BookScopeKey, String> {
    let root = std::path::Path::new(&address.path);
    match &address.subresource {
        RemoteSubresource::ZipDirectory { prefix } => crate::book_scope::BookScopeKey::archive(
            root,
            &super::container::zip_prefix_segments(prefix),
        ),
        RemoteSubresource::File => crate::book_scope::BookScopeKey::folder(root),
        _ => Err("a page is not a book shift scope".into()),
    }
}

struct RemoteRatingTarget {
    key: String,
    meta: crate::rating_db::RatingMeta,
    xmp_target: Option<std::path::PathBuf>,
}

#[cfg(test)]
fn remote_ai_model_catalog(mode: crate::settings::AiFeatureMode) -> RemoteAiModelCatalog {
    remote_ai_model_catalog_with_selection(
        mode,
        &crate::ai::upscale_slots::UpscaleSelectionOwner::default().capture(),
    )
}

fn remote_ai_model_catalog_with_selection(
    mode: crate::settings::AiFeatureMode,
    selection: &crate::ai::upscale_slots::UpscaleSelectionAdmission,
) -> RemoteAiModelCatalog {
    let mut upscale: Vec<_> = crate::adjustment::upscale_menu_items()
        .into_iter()
        .map(|(label, key)| RemoteAiModelOption {
            key: key.map(str::to_owned),
            label: label.to_owned(),
            selectable: match key {
                None => true,
                Some("auto") => !matches!(mode, crate::settings::AiFeatureMode::Disabled),
                Some(key) => crate::ai::ModelKind::from_str(key)
                    .is_some_and(|model| mode.allows_upscale_model(model)),
            },
        })
        .collect();
    if let Some(snapshot) = selection.current_snapshot() {
        let slots = snapshot
            .slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| {
                let number = (index + 1) as u8;
                slot.as_ref().map(|slot| RemoteAiModelOption {
                    key: Some(crate::ai::upscale_slots::SELECT_SLOT_KEYS[index].to_owned()),
                    label: slot.label(number),
                    selectable: mode != crate::settings::AiFeatureMode::Disabled,
                })
            });
        upscale.splice(2..2, slots);
        upscale.extend(snapshot.user_options().map(|(key, label, available)| {
            RemoteAiModelOption {
                key: Some(key),
                label,
                selectable: available && mode == crate::settings::AiFeatureMode::HighQuality,
            }
        }));
    }
    let mut denoise = vec![RemoteAiModelOption {
        key: None,
        label: "なし".to_owned(),
        selectable: true,
    }];
    denoise.extend(crate::ai::ModelKind::denoise_models().iter().map(|model| {
        RemoteAiModelOption {
            key: Some(model.as_str().to_owned()),
            label: model.display_label().to_owned(),
            selectable: mode.allows_denoise(),
        }
    }));
    RemoteAiModelCatalog { upscale, denoise }
}

#[cfg(test)]
mod user_upscale_remote_tests {
    use super::*;
    use crate::ai::model_catalog::UpscaleModelRef;
    use crate::ai::upscale_slots::UpscaleSelectionOwner;
    use crate::settings::AiFeatureMode;
    use std::sync::Arc;

    #[test]
    fn user_upscale_remote_choices_and_writes_use_the_admitted_registry() {
        let owner = UpscaleSelectionOwner::default();
        let name = "<img src=x onerror=alert(1)> & 写真";
        let mut registry = crate::ai::user_upscale_registry::snapshot_for_test(name);
        let model = UpscaleModelRef::User(registry.items[0].id);
        let key = model.as_saved();
        owner.publish_user_registry(Arc::new(registry.clone()));
        let admitted = owner.capture();
        for mode in [
            AiFeatureMode::HighQuality,
            AiFeatureMode::Light,
            AiFeatureMode::Disabled,
        ] {
            let catalog = remote_ai_model_catalog_with_selection(mode, &admitted);
            let item = catalog
                .upscale
                .iter()
                .find(|item| item.key.as_deref() == Some(key.as_str()))
                .unwrap();
            assert_eq!(item.label, name);
            assert_eq!(item.selectable, mode == AiFeatureMode::HighQuality);
        }
        let mut values = super::super::remote_adjustment_values(&Default::default());
        values.ai.as_mut().unwrap().upscale_model = Some(key.clone());
        let apply = |selection, mode| {
            super::super::apply_remote_adjustment_values_with_selection(
                Default::default(),
                &values,
                selection,
                mode,
            )
        };
        assert!(apply(Some(&admitted), Some(AiFeatureMode::HighQuality)).is_ok());
        assert!(apply(Some(&admitted), Some(AiFeatureMode::Light)).is_err());
        assert!(apply(None, Some(AiFeatureMode::HighQuality)).is_err());
        registry.items.clear();
        registry.revision += 1;
        owner.publish_user_registry(Arc::new(registry));
        assert!(
            apply(Some(&admitted), Some(AiFeatureMode::HighQuality)).is_ok(),
            "accepted requests keep their snapshot"
        );
        let deleted_admission = owner.capture();
        assert!(apply(Some(&deleted_admission), Some(AiFeatureMode::HighQuality)).is_err());
        owner.begin_user_loading();
        let loading_admission = owner.capture();
        assert!(apply(Some(&loading_admission), Some(AiFeatureMode::HighQuality)).is_err());
        assert!(
            !remote_ai_model_catalog_with_selection(AiFeatureMode::HighQuality, &owner.capture())
                .upscale
                .iter()
                .any(|item| item.key.as_deref() == Some(key.as_str()))
        );
    }
}

fn remote_adjustment_target(
    settings: &crate::settings::Settings,
    address: &mimageviewer_ipc::RemoteAddress,
) -> Result<crate::app::PageAdjustmentTarget, RemoteWriteError> {
    let logical = remote_logical_path(address)?;
    let page_key = crate::edit_source::page_key_for_remote(&logical, &address.subresource)
        .ok_or_else(|| {
            RemoteWriteError::new(
                RemoteWriteErrorCode::Unsupported,
                "この項目は画像補正の対象ではありません",
            )
        })?;
    let compiled_book = matches!(address.subresource, RemoteSubresource::File)
        && logical.parent().is_some_and(|parent| {
            crate::books::is_direct_book_folder(&settings.books_root_path(), parent)
        });
    let location_path = if compiled_book {
        None
    } else {
        match &address.subresource {
            RemoteSubresource::File => logical.parent().map(std::path::Path::to_path_buf),
            RemoteSubresource::ZipEntry { .. } | RemoteSubresource::PdfPage { .. } => {
                Some(logical.clone())
            }
            RemoteSubresource::ZipDirectory { .. } => None,
        }
    };
    let sidecar_coords = if compiled_book {
        None
    } else {
        let folder = logical
            .parent()
            .ok_or_else(|| {
                RemoteWriteError::new(
                    RemoteWriteErrorCode::BadRequest,
                    "補正 sidecar の親フォルダを解決できません",
                )
            })?
            .to_path_buf();
        let container_name = logical
            .file_name()
            .ok_or_else(|| {
                RemoteWriteError::new(
                    RemoteWriteErrorCode::BadRequest,
                    "補正 sidecar の項目名を解決できません",
                )
            })?
            .to_string_lossy()
            .to_lowercase();
        let rel_key = match &address.subresource {
            RemoteSubresource::File => {
                crate::sidecar::real_file_rel_key(&logical).ok_or_else(|| {
                    RemoteWriteError::new(
                        RemoteWriteErrorCode::BadRequest,
                        "補正 sidecar の項目名を解決できません",
                    )
                })?
            }
            RemoteSubresource::ZipEntry { entry_name } => {
                format!("{container_name}::{}", entry_name.to_lowercase())
            }
            RemoteSubresource::PdfPage { page_number } => {
                format!("{container_name}::page_{page_number}")
            }
            RemoteSubresource::ZipDirectory { .. } => {
                return Err(RemoteWriteError::new(
                    RemoteWriteErrorCode::Unsupported,
                    "ZIP 内フォルダは画像補正の対象ではありません",
                ));
            }
        };
        Some((folder, rel_key))
    };
    Ok(crate::app::PageAdjustmentTarget {
        page_key,
        location_path,
        sidecar_coords,
        compiled_book,
        idx_hint: crate::app::PageIndexHint::Unresolved,
    })
}

fn remote_rating_target(
    settings: &crate::settings::Settings,
    address: &mimageviewer_ipc::RemoteAddress,
) -> Result<RemoteRatingTarget, RemoteWriteError> {
    use crate::rating_db::{RatingItemKind, RatingMeta};

    let root = remote_logical_path(address)?;
    let (key, meta, xmp_target) = match &address.subresource {
        RemoteSubresource::File => {
            let meta = RatingMeta::new(RatingItemKind::Image).with_source_path(&root);
            let compiled = root.parent().is_some_and(|parent| {
                crate::books::is_direct_book_folder(&settings.books_root_path(), parent)
            });
            let xmp_target =
                (!compiled && crate::xmp_writer::is_writable_format(&root)).then(|| root.clone());
            (
                crate::adjustment_db::normalize_path(&root),
                meta,
                xmp_target,
            )
        }
        RemoteSubresource::ZipEntry { entry_name } => {
            let mut meta = RatingMeta::new(RatingItemKind::ZipImage).with_source_path(&root);
            meta.entry_name = Some(entry_name.clone());
            (
                crate::adjustment_db::zip_entry_key(&root, entry_name),
                meta,
                None,
            )
        }
        RemoteSubresource::PdfPage { page_number } => {
            let mut meta = RatingMeta::new(RatingItemKind::PdfPage).with_source_path(&root);
            meta.page_num = Some(*page_number);
            (
                crate::adjustment_db::zip_entry_key(&root, &format!("page_{page_number}")),
                meta,
                None,
            )
        }
        RemoteSubresource::ZipDirectory { .. } => {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::Unsupported,
                "コンテナ自体にはページレーティングを付けられません",
            ));
        }
    };
    Ok(RemoteRatingTarget {
        key,
        meta,
        xmp_target,
    })
}

struct RemoteReadingTarget {
    container_path: std::path::PathBuf,
    history_kind: crate::reading_history_db::ReadingHistoryKind,
}

fn remote_reading_target(
    address: &mimageviewer_ipc::RemoteAddress,
    context_address: &mimageviewer_ipc::RemoteAddress,
) -> Result<RemoteReadingTarget, RemoteWriteError> {
    let container_path = remote_logical_path(context_address)?;
    let history_kind = match (&address.subresource, &context_address.subresource) {
        (RemoteSubresource::File, RemoteSubresource::File) => {
            crate::reading_history_db::ReadingHistoryKind::Folder
        }
        (
            RemoteSubresource::ZipEntry { .. },
            RemoteSubresource::File | RemoteSubresource::ZipDirectory { .. },
        ) => crate::reading_history_db::ReadingHistoryKind::Zip,
        (RemoteSubresource::PdfPage { .. }, RemoteSubresource::File) => {
            crate::reading_history_db::ReadingHistoryKind::Pdf
        }
        _ => {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::BadRequest,
                "ページと閲覧コンテキストが一致しません",
            ));
        }
    };
    Ok(RemoteReadingTarget {
        container_path,
        history_kind,
    })
}

fn remote_bookmark_draft(
    settings: &crate::settings::Settings,
    address: &mimageviewer_ipc::RemoteAddress,
    context_address: &mimageviewer_ipc::RemoteAddress,
    page_index: u32,
) -> Result<crate::book_bookmarks::NewBookBookmark, RemoteWriteError> {
    use crate::book_bookmarks::{BookContainerKind, NewBookBookmark, PageIdentity};

    let container_path = remote_logical_path(context_address)?;
    let (container_kind, page_identity) = match &address.subresource {
        RemoteSubresource::File => {
            let page_path = remote_logical_path(address)?;
            let relative = page_path
                .strip_prefix(&container_path)
                .ok()
                .filter(|value| !value.as_os_str().is_empty())
                .and_then(|value| value.to_str())
                .map(str::to_owned)
                .or_else(|| {
                    page_path
                        .file_name()
                        .and_then(|value| value.to_str())
                        .map(str::to_owned)
                })
                .ok_or_else(|| {
                    RemoteWriteError::new(
                        RemoteWriteErrorCode::BadRequest,
                        "画像のページ identity を作れません",
                    )
                })?;
            let kind = if crate::books::is_direct_book_folder(
                &settings.books_root_path(),
                &container_path,
            ) {
                BookContainerKind::CompiledBook
            } else {
                BookContainerKind::ImageFolder
            };
            (kind, PageIdentity::RelativePath(relative))
        }
        RemoteSubresource::ZipEntry { entry_name } => (
            BookContainerKind::Zip,
            PageIdentity::ArchiveEntry(entry_name.clone()),
        ),
        RemoteSubresource::PdfPage { page_number } => {
            (BookContainerKind::Pdf, PageIdentity::PdfPage(*page_number))
        }
        RemoteSubresource::ZipDirectory { .. } => {
            return Err(RemoteWriteError::new(
                RemoteWriteErrorCode::Unsupported,
                "コンテナ自体はブックマークできません",
            ));
        }
    };
    Ok(NewBookBookmark {
        container_path,
        container_kind,
        page_identity,
        page_index_hint: page_index as usize,
    })
}

fn remote_logical_path(
    address: &mimageviewer_ipc::RemoteAddress,
) -> Result<std::path::PathBuf, RemoteWriteError> {
    address.validate_syntax().map_err(|error| {
        RemoteWriteError::new(
            RemoteWriteErrorCode::BadRequest,
            if error == mimageviewer_ipc::AddressError::NetworkPath {
                mimageviewer_ipc::REMOTE_NETWORK_PATH_MESSAGE
            } else {
                "コンテンツアドレスが不正です"
            },
        )
    })?;
    super::path_guard::resolve_existing(&address.path)
        .map(|resolved| resolved.logical)
        .map_err(|error| match error {
            super::path_guard::ResolveError::InvalidPath => RemoteWriteError::new(
                RemoteWriteErrorCode::BadRequest,
                "コンテンツアドレスが不正です",
            ),
            super::path_guard::ResolveError::NetworkPath => RemoteWriteError::new(
                RemoteWriteErrorCode::BadRequest,
                mimageviewer_ipc::REMOTE_NETWORK_PATH_MESSAGE,
            ),
            super::path_guard::ResolveError::Unavailable => {
                RemoteWriteError::new(RemoteWriteErrorCode::NotFound, "対象が見つかりません")
            }
        })
}

fn remote_enable_warning_visible(enabled: bool) -> bool {
    !enabled
}

/// ローカル行は service の待受ポートを使い、受付中は serve に依存せず表示する。
/// serve が無い間の `public_url` は bind fallback (`http://127.0.0.1:<port>/`) になり得る。
/// QR は読まずに scan されるので、端末から届かない宛先は描かない。判定も URL も、案内側の
/// probe ではなく service の snapshot から取る (probe が設定済みでも snapshot が古ければ、
/// 公開 URL はまだ更新されていない)。
fn remote_connection_address_rows(
    accepting: bool,
    serve: RemoteWebFeatureStatus,
    port: u16,
) -> (Option<String>, bool) {
    (
        accepting.then(|| format!("http://127.0.0.1:{port}/")),
        accepting && serve == RemoteWebFeatureStatus::Configured,
    )
}

fn core_spread_mode(mode: RemoteSpreadMode) -> crate::settings::SpreadMode {
    match mode {
        RemoteSpreadMode::Single => crate::settings::SpreadMode::Single,
        RemoteSpreadMode::Ltr => crate::settings::SpreadMode::Ltr,
        RemoteSpreadMode::LtrCover => crate::settings::SpreadMode::LtrCover,
        RemoteSpreadMode::Rtl => crate::settings::SpreadMode::Rtl,
        RemoteSpreadMode::RtlCover => crate::settings::SpreadMode::RtlCover,
        RemoteSpreadMode::SplitLtr => crate::settings::SpreadMode::SplitLtr,
        RemoteSpreadMode::SplitRtl => crate::settings::SpreadMode::SplitRtl,
    }
}

fn core_final_cover_spread_preference(
    preference: RemoteFinalCoverSpreadPreference,
) -> crate::settings::FinalCoverSpreadPreference {
    match preference {
        RemoteFinalCoverSpreadPreference::FollowGlobal => {
            crate::settings::FinalCoverSpreadPreference::FollowGlobal
        }
        RemoteFinalCoverSpreadPreference::On => crate::settings::FinalCoverSpreadPreference::On,
        RemoteFinalCoverSpreadPreference::Off => crate::settings::FinalCoverSpreadPreference::Off,
    }
}

fn core_singleton_spread_placement_preference(
    preference: RemoteSingletonSpreadPlacementPreference,
) -> crate::settings::SingletonSpreadPlacementPreference {
    match preference {
        RemoteSingletonSpreadPlacementPreference::FollowGlobal => {
            crate::settings::SingletonSpreadPlacementPreference::FollowGlobal
        }
        RemoteSingletonSpreadPlacementPreference::Place => {
            crate::settings::SingletonSpreadPlacementPreference::Place
        }
        RemoteSingletonSpreadPlacementPreference::Center => {
            crate::settings::SingletonSpreadPlacementPreference::Center
        }
    }
}

pub(super) fn core_reading_direction(
    mode: crate::settings::SpreadMode,
    requested: RemoteReadingDirection,
) -> crate::settings::ReadingDirection {
    if let Some(canonical) = mode.canonical_reading_direction() {
        canonical
    } else if requested.is_rtl() {
        crate::settings::ReadingDirection::Rtl
    } else {
        crate::settings::ReadingDirection::Ltr
    }
}

fn write_error(code: RemoteWriteErrorCode, message: impl Into<String>) -> RemoteWriteResponse {
    RemoteWriteResponse::Error(RemoteWriteError::new(code, message))
}

fn remote_feature_status_label(status: RemoteWebFeatureStatus) -> &'static str {
    match status {
        RemoteWebFeatureStatus::Configured => "設定済み",
        RemoteWebFeatureStatus::NotConfigured => "未設定",
        RemoteWebFeatureStatus::Unknown => "確認できません",
    }
}

fn remote_https_certificate_status_label(status: RemoteWebFeatureStatus) -> &'static str {
    match status {
        RemoteWebFeatureStatus::Configured => "有効",
        RemoteWebFeatureStatus::NotConfigured => "無効",
        RemoteWebFeatureStatus::Unknown => "読み取れません",
    }
}

fn current_unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .unwrap_or(0)
}

fn show_remote_key_expiry(
    ui: &mut egui::Ui,
    expiry_unix_seconds: Option<i64>,
    display: RemoteKeyExpiryDisplay,
) {
    let Some(line) = remote_key_expiry_line(expiry_unix_seconds, display) else {
        return;
    };
    match display {
        RemoteKeyExpiryDisplay::Unavailable => {}
        RemoteKeyExpiryDisplay::Normal { .. } => {
            ui.label(line);
        }
        RemoteKeyExpiryDisplay::Warning { .. } => {
            ui.colored_label(ui.visuals().warn_fg_color, line);
            ui.label(
                "期限切れになる前に、Tailscale のデバイス設定でこの PC のキーを無期限にできます。",
            );
            ui.hyperlink_to(
                "Tailscale のデバイス一覧を開く",
                REMOTE_TAILSCALE_MACHINES_URL,
            );
        }
        RemoteKeyExpiryDisplay::Expired => {
            ui.colored_label(ui.visuals().warn_fg_color, line);
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "この PC は tailnet から外れているため、外出先から接続できません。",
            );
            ui.label(
                "Tailscale 管理コンソールのデバイス設定で、この PC のキーを無期限にできます。",
            );
            ui.hyperlink_to(
                "Tailscale のデバイス一覧を開く",
                REMOTE_TAILSCALE_MACHINES_URL,
            );
        }
    }
}

fn remote_key_expiry_line(
    expiry_unix_seconds: Option<i64>,
    display: RemoteKeyExpiryDisplay,
) -> Option<String> {
    let date = format_local_unix_seconds_date(expiry_unix_seconds?);
    match display {
        RemoteKeyExpiryDisplay::Unavailable => None,
        RemoteKeyExpiryDisplay::Normal { remaining_days }
        | RemoteKeyExpiryDisplay::Warning { remaining_days } => Some(format!(
            "接続キーの有効期限: {date} (あと {remaining_days} 日)"
        )),
        RemoteKeyExpiryDisplay::Expired => Some(format!("接続キーの有効期限: {date} (期限切れ)")),
    }
}

fn format_local_unix_seconds_date(unix_seconds: i64) -> String {
    format_local_unix_seconds_date_with(unix_seconds, format_local_unix_ms)
}

fn format_local_unix_seconds_date_with(
    unix_seconds: i64,
    format_local: impl FnOnce(u64) -> String,
) -> String {
    const DATE_FORMAT_FAILURE: &str = "取得できません";
    let Some(unix_ms) = u64::try_from(unix_seconds)
        .ok()
        .and_then(|seconds| seconds.checked_mul(1_000))
    else {
        return DATE_FORMAT_FAILURE.to_owned();
    };
    // 管理コンソールの地方時表示と突き合わせる値なので、UTC の civil date は再計算せず、
    // 既存の Win32 地方時変換が返す timestamp から日付部分だけを取り出す。
    let local = format_local(unix_ms);
    let Some(date) = local.get(..10) else {
        return DATE_FORMAT_FAILURE.to_owned();
    };
    let bytes = date.as_bytes();
    if bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || bytes
            .iter()
            .enumerate()
            .any(|(index, byte)| !matches!(index, 4 | 7) && !byte.is_ascii_digit())
    {
        return DATE_FORMAT_FAILURE.to_owned();
    }
    date.to_owned()
}

fn paint_qr(ui: &mut egui::Ui, url: &str) {
    let Ok(code) = QrCode::new(url.as_bytes()) else {
        ui.colored_label(egui::Color32::RED, "QR コードを生成できませんでした");
        return;
    };
    const QUIET_ZONE: usize = 4;
    const DISPLAY_PX: f32 = 240.0;
    let width = code.width();
    let modules = width + QUIET_ZONE * 2;
    let module_px = (DISPLAY_PX / modules as f32).floor().max(1.0);
    let side = module_px * modules as f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, egui::Color32::WHITE);
    for (index, color) in code.to_colors().into_iter().enumerate() {
        if color != Color::Dark {
            continue;
        }
        let x = index % width + QUIET_ZONE;
        let y = index / width + QUIET_ZONE;
        let min = rect.min + egui::vec2(x as f32 * module_px, y as f32 * module_px);
        painter.rect_filled(
            egui::Rect::from_min_size(min, egui::vec2(module_px, module_px)),
            0.0,
            egui::Color32::BLACK,
        );
    }
}

fn show_connection_summary(ui: &mut egui::Ui, snapshot: &ActiveSessionSnapshot) {
    let connection = match snapshot.peer.connection_kind {
        SessionConnectionKind::Direct => "direct",
        SessionConnectionKind::Relay => "relay",
        SessionConnectionKind::Unknown => "取得できません",
    };
    ui.label(format!("接続種別: {connection}"));
    ui.label(format!(
        "対向端末: {}",
        snapshot
            .peer
            .device_name
            .as_deref()
            .unwrap_or("取得できません")
    ));
    ui.label(format!(
        "接続時刻: {} / 経過 {}",
        format_local_unix_ms(snapshot.connected_unix_ms),
        format_elapsed(snapshot.elapsed)
    ));
}

fn format_elapsed(elapsed: std::time::Duration) -> String {
    let total = elapsed.as_secs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shuffle_remote_save_failure_restores_order_and_seed() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.sort_order = crate::settings::SortOrder::FileName;
        app.settings.listing_shuffle_seed = 17;
        crate::settings_db::set_save_suppressed(true);
        let response = app.persist_remote_sort_order("Shuffle");
        crate::settings_db::set_save_suppressed(false);
        assert!(matches!(response, super::RemoteWriteResponse::Error(_)));
        assert_eq!(
            app.settings.sort_order,
            crate::settings::SortOrder::FileName
        );
        assert_eq!(app.settings.listing_shuffle_seed, 17);
    }

    #[test]
    fn mangajanai_remote_value_save_preview_reload_and_standard_scope() {
        use crate::adjustment::AdjustParams;
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("mangajanai-remote.png");
        std::fs::write(&path, b"fixture").unwrap();
        app.install_new_items(
            vec![crate::grid_item::GridItem::Image(path.clone())],
            vec![Some((2, 3))],
        );
        app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
        app.settings.global_preset = AdjustParams {
            manga_upscale: Some("mono:2x".into()),
            manga_mono_tolerance: 36,
            manga_levels_strength: 75,
            ..Default::default()
        };
        let page = AdjustParams {
            manga_upscale: Some("all:4x".into()),
            manga_mono_tolerance: 28,
            manga_levels_strength: 25,
            ..Default::default()
        };
        app.set_page_params(0, page.clone());
        let address = mimageviewer_ipc::RemoteAddress {
            path: path.to_string_lossy().into_owned(),
            subresource: mimageviewer_ipc::RemoteSubresource::File,
        };
        let mut values = super::super::remote_adjustment_values(&page);
        values.brightness = 17.0;
        let preview = mimageviewer_ipc::RemoteAdjustmentPreview {
            scope: RemoteAdjustmentScope::Page,
            values: values.clone(),
        };
        let previewed = super::super::container::remote_preview_params_for_test(
            &path,
            Some(&page),
            &app.settings.global_preset,
            &preview,
        );
        assert_eq!(previewed.manga_upscale.as_deref(), Some("all:4x"));
        assert_eq!(previewed.brightness, 17.0);
        assert_eq!(previewed.manga_mono_tolerance, 28);
        assert_eq!(previewed.manga_levels_strength, 25);
        assert!(matches!(
            app.persist_remote_adjustment(&address, RemoteAdjustmentScope::Page, &values),
            RemoteWriteResponse::Success(_)
        ));
        let key = crate::adjustment_db::normalize_path(&path);
        let db = crate::adjustment_db::AdjustmentDb::open().unwrap();
        let saved = db.get_page_params(&key).unwrap();
        assert_eq!(saved, previewed);
        assert_eq!(saved.manga_levels_strength, 25);
        let target = remote_adjustment_target(&app.settings, &address).unwrap();
        let state = app.remote_adjustment_state_for_target(&target);
        assert!(
            state
                .read_only
                .manga_overlay_label
                .unwrap()
                .contains("すべてのページ")
        );
        let standard_values = super::super::remote_adjustment_values(&app.settings.global_preset);
        let standard_preview = mimageviewer_ipc::RemoteAdjustmentPreview {
            scope: RemoteAdjustmentScope::Standard,
            values: standard_values.clone(),
        };
        let previewed = super::super::container::remote_preview_params_for_test(
            &path,
            Some(&saved),
            &app.settings.global_preset,
            &standard_preview,
        );
        assert_eq!(previewed.manga_upscale.as_deref(), Some("mono:2x"));
        assert_eq!(previewed.manga_mono_tolerance, 36);
        assert_eq!(previewed.manga_levels_strength, 75);
        assert!(matches!(
            app.persist_remote_adjustment(
                &address,
                RemoteAdjustmentScope::Standard,
                &standard_values
            ),
            RemoteWriteResponse::Success(_)
        ));
        assert!(db.get_page_params(&key).is_none());
        assert_eq!(
            app.effective_params_for_target(&target)
                .manga_levels_strength,
            75
        );
        assert_eq!(
            app.effective_params_for_target(&target)
                .manga_upscale
                .as_deref(),
            Some("mono:2x")
        );
    }

    include!("browser870_ui_tests.rs");
    use eframe::egui;

    #[test]
    fn egui037_remote_connection_body_mouse_drag_moves_window() {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.remote_session_ui.connection_dialog = Some(RemoteConnectionDialogState::new(true));
        let id = egui::Id::unique("remote_connection_dialog");
        let draw = |app: &mut crate::app::App, events| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100.0, 760.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| app.show_remote_connection_dialog(&ctx),
            )
            .drop_without_applying_deltas();
        };
        for _ in 0..4 {
            draw(&mut app, vec![]);
        }
        let before = ctx
            .memory(|memory| memory.area_rect(id))
            .expect("production Window");
        // Label/body padding, below the title bar and away from buttons and resize edges.
        let start = egui::pos2(before.right() - 28.0, before.top() + 60.0);
        let delta = egui::vec2(65.0, 45.0);
        draw(&mut app, vec![egui::Event::PointerMoved(start)]);
        draw(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        draw(&mut app, vec![egui::Event::PointerMoved(start + delta)]);
        draw(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: start + delta,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        draw(&mut app, vec![]);
        let after = ctx.memory(|memory| memory.area_rect(id)).unwrap();
        assert!(
            (after.min - before.min - delta).length() < 2.0,
            "body mouse drag must move the actual movable Window: before={before:?}, after={after:?}"
        );
    }

    use super::*;

    include!("spread_shift_ui_tests.rs");

    #[test]
    fn detached_folder_composition_allows_qualified_and_fallback_remote_binding_writes() {
        use crate::book_composition::*;
        let mut app = crate::app::setup_app_for_test();
        let data = tempfile::tempdir().unwrap();
        app.spread_db =
            Ok(crate::spread_db::SpreadDb::open_at(&data.path().join("spread.db")).unwrap());
        let (service, owner) =
            BookCompositionService::spawn_at(data.path().join("composition"), None).unwrap();
        app.install_book_composition_runtime(service.clone());
        for (name, domain) in [
            ("image-book", PageDomain::ImageFolder),
            ("directory.pdf", PageDomain::ImageFolder),
            ("directory.zip", PageDomain::ImageFolder),
            ("replaced.pdf", PageDomain::Document),
            ("replaced.epub", PageDomain::Document),
            (
                "replaced.zip",
                PageDomain::ArchiveLevel {
                    prefix: String::new(),
                },
            ),
        ] {
            let root = data.path().join(name);
            if domain == PageDomain::ImageFolder {
                std::fs::create_dir(&root).unwrap();
            } else {
                std::fs::write(&root, b"former document/archive").unwrap();
            }
            let scope = crate::book_scope::BookScopeKey::folder(&root).unwrap();
            let page = match domain {
                PageDomain::ImageFolder => CompositionPageRef::RelativePath {
                    path: "page.png".into(),
                },
                PageDomain::Document => CompositionPageRef::PdfPage { page_num: 0 },
                PageDomain::ArchiveLevel { .. } => CompositionPageRef::ArchiveEntry {
                    entry_name: "page.png".into(),
                },
            };
            let mut record = BookComposition::new(ReadingDirection::Ltr, vec![page.clone()]);
            record.hidden_pages.push(page);
            service
                .save(scope.clone(), domain.clone(), record)
                .recv()
                .unwrap()
                .status
                .unwrap();
            let before = service.snapshot();
            if domain != PageDomain::ImageFolder {
                std::fs::remove_file(&root).unwrap();
                std::fs::create_dir(&root).unwrap();
            }
            let address =
                mimageviewer_ipc::RemoteAddress::file(root.to_string_lossy().into_owned());
            for use_worker_admission in [false, true] {
                let request = RemoteWriteRequest::SetSpread {
                    address: address.clone(),
                    spread_mode: RemoteSpreadMode::RtlCover,
                    reading_direction: RemoteReadingDirection::Rtl,
                };
                let response = if use_worker_admission {
                    let admission = app.qualify_remote_write_for_test(&request).unwrap();
                    assert!(admission.binding_scope.is_none());
                    app.apply_remote_write_with_composition_admission(&request, &admission)
                } else {
                    app.apply_remote_write(&request)
                };
                assert!(
                    matches!(response, RemoteWriteResponse::Success(_)),
                    "{response:?}"
                );
                let key = remote_spread_key(&address).unwrap().exact;
                assert_eq!(
                    app.spread_db.as_ref().unwrap().get(&key),
                    Some(crate::settings::SpreadMode::RtlCover)
                );
                assert_eq!(
                    app.spread_db.as_ref().unwrap().get_direction(&key),
                    Some(crate::settings::ReadingDirection::Rtl)
                );
            }
            if domain == PageDomain::ImageFolder && name == "directory.pdf" {
                // Future folder values also remain inert if an external action
                // replaces the folder with an actual document file.
                std::fs::remove_dir(&root).unwrap();
                std::fs::write(&root, b"%PDF-1.4\n").unwrap();
                let request = RemoteWriteRequest::SetSpread {
                    address: address.clone(),
                    spread_mode: RemoteSpreadMode::LtrCover,
                    reading_direction: RemoteReadingDirection::Ltr,
                };
                let admission = app.qualify_remote_write_for_test(&request).unwrap();
                assert!(admission.binding_scope.is_none());
                assert!(matches!(
                    app.apply_remote_write_with_composition_admission(&request, &admission),
                    RemoteWriteResponse::Success(_)
                ));
                assert!(matches!(
                    app.apply_remote_write(&request),
                    RemoteWriteResponse::Success(_)
                ));
                assert_eq!(
                    app.spread_db
                        .as_ref()
                        .unwrap()
                        .get(&remote_spread_key(&address).unwrap().exact),
                    Some(crate::settings::SpreadMode::LtrCover)
                );
            }
            assert_eq!(service.snapshot().rows, before.rows);
            assert_eq!(
                service.snapshot().token_for(&scope),
                before.token_for(&scope)
            );
        }
        owner.shutdown_and_join();
    }

    #[test]
    fn detached_folder_remote_binding_ignores_unavailable_store_and_document_fails_closed() {
        use crate::book_composition::*;
        let mut app = crate::app::setup_app_for_test();
        let data = tempfile::tempdir().unwrap();
        let composition_data = data.path().join("composition");
        std::fs::create_dir(&composition_data).unwrap();
        let broken_path = composition_data.join("book_composition.db");
        let original = b"invalid composition database";
        std::fs::write(&broken_path, original).unwrap();
        let root = data.path().join("image-book");
        std::fs::create_dir(&root).unwrap();
        let document = data.path().join("book.pdf");
        std::fs::write(&document, b"no document decoding").unwrap();
        app.spread_db =
            Ok(crate::spread_db::SpreadDb::open_at(&data.path().join("spread.db")).unwrap());
        let (service, owner) = BookCompositionService::spawn_at(composition_data, None).unwrap();
        assert!(
            service
                .prepare(
                    crate::book_scope::BookScopeKey::document(&document).unwrap(),
                    PageDomain::Document
                )
                .recv()
                .unwrap()
                .status
                .is_err()
        );
        app.install_book_composition_runtime(service.clone());
        let request = |root: &std::path::Path| RemoteWriteRequest::SetSpread {
            address: mimageviewer_ipc::RemoteAddress::file(root.to_string_lossy().into_owned()),
            spread_mode: RemoteSpreadMode::Rtl,
            reading_direction: RemoteReadingDirection::Rtl,
        };
        for qualified in [None, Some(CompositionWriteAdmission::default())] {
            assert!(matches!(
                match qualified {
                    Some(admission) => app
                        .apply_remote_write_with_composition_admission(&request(&root), &admission),
                    None => app.apply_remote_write(&request(&root)),
                },
                RemoteWriteResponse::Success(_)
            ));
        }
        assert!(matches!(
            app.apply_remote_write(&request(&document)),
            RemoteWriteResponse::Error(RemoteWriteError {
                code: RemoteWriteErrorCode::Unsupported,
                ..
            })
        ));
        assert_eq!(std::fs::read(broken_path).unwrap(), original);
        owner.shutdown_and_join();
    }

    fn ready_unharvested_remote_audio_stream() -> (
        crate::app::AppTestEnvForTest,
        SessionHandle,
        std::path::PathBuf,
        u64,
        u64,
    ) {
        let mut app = crate::app::setup_app_for_test();
        app.settings.audio_normalize_enabled = false;
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/audio-tracks/multi-audio.m4a");
        let handle = SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        let acquired = handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "audio-boundary-test".to_owned(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert_eq!(acquired.status, SessionStatus::Active);
        assert!(handle.finish_acquire(handle.snapshot().generation));
        let identity = handle.owner_for_test("audio-boundary-test");
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.set_opened_audio_stream_for_test(0, 1);
        let inputs = player.remote_stream_start_inputs().unwrap();
        let streaming = app
            .create_remote_video_streaming(
                &identity,
                &path,
                crate::video::stream::quality::QualityPreset::Standard,
                Some(0),
                inputs,
                Box::new(player),
            )
            .unwrap();
        let session = streaming.session.id().0;
        let generation = streaming.session.generation().0;
        app.remote_session_ui.video_stream = Some(AppRemoteVideoStreamState::Streaming(streaming));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let status = app.remote_video_streaming_status().unwrap();
            match status {
                StreamGenerationStatus::Ready(info) | StreamGenerationStatus::Ended(info) => {
                    assert_eq!(info.audio_stream_index, Some(0));
                    break;
                }
                StreamGenerationStatus::Failed(error) => panic!("audio fixture failed: {error}"),
                StreamGenerationStatus::Stopped => panic!("audio fixture stopped"),
                StreamGenerationStatus::Opening => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "audio fixture did not become Ready"
                    );
                    std::thread::yield_now();
                }
            }
        }
        assert!(app.settings.video_audio_track_choices.is_empty());
        (app, handle, path, session, generation)
    }

    #[cfg(windows)]
    fn now_playing_starting_from_streaming(
        handle: &SessionHandle,
        streaming: AppRemoteVideoStreaming,
    ) -> AppRemoteVideoStarting {
        let owner = handle.owner_for_test("audio-boundary-test");
        let request = VideoStreamUiRequest::start_for_test(
            owner.clone(),
            streaming.requested_path.clone(),
            mimageviewer_ipc::VideoStreamQuality::Standard,
        );
        let operation = handle
            .begin_operation(&owner, "now playing start".to_owned())
            .unwrap();
        let (claimed, _response) = ClaimedVideoStreamUiRequest::for_test(operation, request);
        AppRemoteVideoStarting {
            claimed,
            streaming,
            budget: VideoStreamStartBudget::from_enqueued_at(std::time::Instant::now()),
            waiting_stage: VideoStreamStartStage::Encoder,
        }
    }

    #[cfg(windows)]
    fn now_playing_next_streaming(
        app: &mut crate::app::App,
        handle: &SessionHandle,
        path: &std::path::Path,
    ) -> AppRemoteVideoStreaming {
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.to_path_buf());
        player.set_opened_audio_stream_for_test(0, 1);
        let inputs = player.remote_stream_start_inputs().unwrap();
        app.create_remote_video_streaming(
            &handle.owner_for_test("audio-boundary-test"),
            path,
            crate::video::stream::quality::QualityPreset::Standard,
            Some(0),
            inputs,
            Box::new(player),
        )
        .unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn now_playing_remote_stable_adopts_paused_headless_and_keeps_pause_ended() {
        let (mut app, handle, _path, session, _generation) =
            ready_unharvested_remote_audio_stream();
        let streaming = app.take_remote_video_streaming().unwrap();
        assert!(!streaming.player.is_playing());
        let owner = streaming.now_playing_owner();
        let starting = now_playing_starting_from_streaming(&handle, streaming);
        app.finish_stable_remote_video_start(
            starting,
            Ok((StreamReconcile::Active, RemoteVideoStartReadiness::Stable)),
        );
        assert_eq!(app.effetune.now_playing_owner(), Some(owner));
        assert!(matches!(
            app.apply_remote_video_control(session, VideoStreamControlAction::Pause),
            VideoStreamUiOutcome::Controlled(_)
        ));
        assert_eq!(app.effetune.now_playing_owner(), Some(owner));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            match app.remote_video_streaming_status().unwrap() {
                StreamGenerationStatus::Ended(_) => break,
                StreamGenerationStatus::Ready(_) | StreamGenerationStatus::Opening => {
                    assert!(std::time::Instant::now() < deadline, "fixture did not end");
                    std::thread::yield_now();
                }
                status => panic!("remote fixture failed before Ended: {status:?}"),
            }
        }
        app.poll_remote_video_streaming(&egui::Context::default());
        assert_eq!(
            app.effetune.now_playing_owner(),
            Some(owner),
            "Pause / encoder Ended retain metadata"
        );
        app.apply_remote_video_stop(session);
        assert_eq!(app.effetune.now_playing_owner(), None);
    }

    #[cfg(windows)]
    #[test]
    fn now_playing_remote_next_waiting_failure_and_delayed_old_stop_leave_blank() {
        let (mut app, handle, path, old_session, _) = ready_unharvested_remote_audio_stream();
        let streaming = app.take_remote_video_streaming().unwrap();
        let starting = now_playing_starting_from_streaming(&handle, streaming);
        app.finish_stable_remote_video_start(
            starting,
            Ok((StreamReconcile::Active, RemoteVideoStartReadiness::Stable)),
        );
        app.cancel_remote_video_stream_state(VideoStreamErrorCode::Failed, "next media");
        assert_eq!(app.effetune.now_playing_owner(), None);
        let owner = handle.owner_for_test("audio-boundary-test");
        let request = VideoStreamUiRequest::start_for_test(
            owner.clone(),
            path.clone(),
            mimageviewer_ipc::VideoStreamQuality::Standard,
        );
        let operation = handle
            .begin_operation(&owner, "now playing opening".to_owned())
            .unwrap();
        let (claimed, _response) = ClaimedVideoStreamUiRequest::for_test(operation, request);
        app.remote_session_ui.video_stream =
            Some(AppRemoteVideoStreamState::Opening(AppRemoteVideoOpening {
                claimed,
                owner,
                requested_path: path.clone(),
                quality: crate::video::stream::quality::QualityPreset::Standard,
                audio_track: None,
                player: None,
                budget: VideoStreamStartBudget::from_enqueued_at(std::time::Instant::now()),
                dsp_admission_deadline: std::time::Instant::now(),
            }));
        app.apply_remote_video_stop(old_session);
        assert!(matches!(
            app.remote_session_ui.video_stream,
            Some(AppRemoteVideoStreamState::Opening(_))
        ));
        assert_eq!(app.effetune.now_playing_owner(), None);
        app.cancel_remote_video_stream_state(VideoStreamErrorCode::Failed, "opening failed");
        assert_eq!(app.effetune.now_playing_owner(), None);
        let next = now_playing_next_streaming(&mut app, &handle, &path);
        let starting = now_playing_starting_from_streaming(&handle, next);
        app.finish_stable_remote_video_start(
            starting,
            Ok((
                StreamReconcile::Active,
                RemoteVideoStartReadiness::WaitingForEncoder,
            )),
        );
        assert_eq!(app.effetune.now_playing_owner(), None);
        app.apply_remote_video_stop(old_session);
        assert!(
            app.remote_video_starting_for_test(),
            "old stop cannot cancel new Starting"
        );
        let Some(AppRemoteVideoStreamState::Starting(starting)) =
            app.remote_session_ui.video_stream.take()
        else {
            panic!()
        };
        app.finish_stable_remote_video_start(starting, Err("next start failed".to_owned()));
        assert_eq!(app.effetune.now_playing_owner(), None);
        assert!(app.remote_session_ui.video_stream.is_none());
    }

    #[cfg(windows)]
    #[test]
    fn now_playing_remote_delayed_old_retirement_cannot_clear_new_or_local_owner() {
        let (mut app, handle, path, old_session, _) = ready_unharvested_remote_audio_stream();
        let mut old = app.take_remote_video_streaming().unwrap();
        let old_input = app.now_playing_input_for_player(&old.player, None);
        app.effetune
            .publish_now_playing(old.now_playing_owner(), old_input);
        app.retire_remote_audio_stream(&mut old);
        assert_eq!(app.effetune.now_playing_owner(), None);
        let next = now_playing_next_streaming(&mut app, &handle, &path);
        let next_owner = next.now_playing_owner();
        let starting = now_playing_starting_from_streaming(&handle, next);
        app.finish_stable_remote_video_start(
            starting,
            Ok((StreamReconcile::Active, RemoteVideoStartReadiness::Stable)),
        );
        app.apply_remote_video_stop(old_session);
        app.retire_remote_audio_stream(&mut old);
        assert_eq!(app.effetune.now_playing_owner(), Some(next_owner));
        let local = crate::effetune::NowPlayingOwner::Local(999_359);
        let input = app.now_playing_input_for_player(&old.player, None);
        app.effetune.publish_now_playing(local, input);
        app.cancel_remote_video_stream_state(
            VideoStreamErrorCode::SessionMismatch,
            "control returned",
        );
        assert_eq!(app.effetune.now_playing_owner(), Some(local));
    }

    fn saved_remote_audio_index(app: &crate::app::App, path: &std::path::Path) -> Option<usize> {
        app.settings
            .video_audio_track_choices
            .get(&crate::adjustment_db::normalize_path(path))
            .map(|choice| choice.stream_index)
    }

    #[test]
    fn ready_audio_choice_is_saved_before_same_frame_generation_replacement() {
        let (mut app, _handle, path, session, generation) = ready_unharvested_remote_audio_stream();
        let outcome = app.apply_remote_video_control(
            session,
            VideoStreamControlAction::AudioTrack {
                stream_index: 1,
                position_secs: 0.0,
                expected_generation: generation,
            },
        );
        assert!(matches!(outcome, VideoStreamUiOutcome::Controlled(_)));
        assert_eq!(saved_remote_audio_index(&app, &path), Some(0));
        assert_eq!(
            app.remote_session_ui
                .video_stream
                .as_ref()
                .and_then(|state| match state {
                    AppRemoteVideoStreamState::Streaming(streaming) =>
                        Some(streaming.session.generation().0),
                    _ => None,
                }),
            Some(generation + 1)
        );
    }

    #[test]
    fn ready_audio_choice_is_saved_before_same_frame_stop() {
        let (mut app, _handle, path, session, _) = ready_unharvested_remote_audio_stream();
        assert!(matches!(
            app.apply_remote_video_stop(session),
            VideoStreamUiOutcome::Stopped
        ));
        assert_eq!(saved_remote_audio_index(&app, &path), Some(0));
    }

    #[test]
    fn ready_audio_choice_is_saved_before_owner_retirement() {
        let (mut app, _handle, path, _, _) = ready_unharvested_remote_audio_stream();
        app.cancel_remote_video_stream_state(
            VideoStreamErrorCode::SessionMismatch,
            "remote owner changed",
        );
        assert_eq!(saved_remote_audio_index(&app, &path), Some(0));
    }

    #[test]
    fn remote_audio_control_rejects_stale_generation_before_changing_track() {
        let tracks = vec![mimageviewer_ipc::RemoteAudioTrack {
            stream_index: 3,
            label: "3: English".to_owned(),
            is_default: false,
        }];
        let current = StreamingGeneration(8);
        let stale = validate_remote_audio_track_control(current, 7, &tracks, 3, 14.0);
        assert_eq!(
            stale.unwrap_err().code,
            VideoStreamErrorCode::GenerationMismatch
        );
        let invalid = validate_remote_audio_track_control(current, 8, &tracks, 99, 14.0);
        assert_eq!(invalid.unwrap_err().code, VideoStreamErrorCode::BadRequest);
        let bad_position = validate_remote_audio_track_control(current, 8, &tracks, 3, f64::NAN);
        assert_eq!(
            bad_position.unwrap_err().code,
            VideoStreamErrorCode::BadRequest
        );
        assert!(validate_remote_audio_track_control(current, 8, &tracks, 3, 14.0).is_ok());
        let mut selected = 3;
        let stale = apply_remote_audio_track_control(current, 7, &tracks, 3, 14.0, || {
            selected = 99;
            Ok(StreamingGeneration(9))
        });
        assert_eq!(
            stale.unwrap_err().code,
            VideoStreamErrorCode::GenerationMismatch
        );
        assert_eq!(selected, 3);
    }

    #[test]
    fn remote_rating_write_keeps_existing_folder_payload_until_explicit_reload() {
        let mut app = crate::app::setup_app_for_test();
        let folder = app.tmp.path().join("remote-rating-write-order");
        std::fs::create_dir_all(&folder).unwrap();
        let a = folder.join("a.png");
        let b = folder.join("b.png");
        std::fs::write(&a, b"image-a").unwrap();
        std::fs::write(&b, b"image-b").unwrap();
        app.settings.favorites = vec![crate::settings::FavoriteEntry::new(
            "Ratings".to_owned(),
            folder.clone(),
        )];
        app.settings.sort_order = crate::settings::SortOrder::RatingDesc;
        app.settings.write_rating_to_xmp = false;
        let a_address = mimageviewer_ipc::RemoteAddress::file(a.to_string_lossy().into_owned());
        let b_address = mimageviewer_ipc::RemoteAddress::file(b.to_string_lossy().into_owned());
        assert!(matches!(
            app.persist_remote_rating(&a_address, 1),
            RemoteWriteResponse::Success(_)
        ));
        assert!(matches!(
            app.persist_remote_rating(&b_address, 5),
            RemoteWriteResponse::Success(_)
        ));
        let engine = super::super::container::ContainerEngine::new((*app.settings).clone());
        let request = mimageviewer_ipc::FolderListRequest {
            address: mimageviewer_ipc::RemoteAddress::file(folder.to_string_lossy().into_owned()),
        };
        let mimageviewer_ipc::FolderListResponse::Success(first) =
            engine.folder_list(request.clone())
        else {
            panic!("first Remote folder payload failed");
        };
        let names = |payload: &mimageviewer_ipc::FolderListPayload| {
            payload
                .entries
                .iter()
                .map(|entry| entry.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&first), ["b.png", "a.png"]);

        assert!(matches!(
            app.persist_remote_rating(&a_address, 5),
            RemoteWriteResponse::Success(_)
        ));
        assert_eq!(names(&first), ["b.png", "a.png"]);
        let mimageviewer_ipc::FolderListResponse::Success(reloaded) = engine.folder_list(request)
        else {
            panic!("explicit Remote folder reload failed");
        };
        assert_eq!(names(&reloaded), ["a.png", "b.png"]);
    }

    fn active_session() -> (SessionHandle, RemoteSessionIdentity, u64) {
        let handle = SessionHandle::new();
        let response = handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "drain-test".to_owned(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: SessionConnectionKind::Direct,
                device_name: Some("test device".to_owned()),
            },
        });
        assert_eq!(response.status, SessionStatus::Active);
        let generation = handle.snapshot().generation;
        assert!(handle.finish_acquire(generation));
        let owner = handle.owner_for_test("drain-test");
        (handle, owner, generation)
    }

    fn section1373_remote_receipt(
        app: &crate::app::AppTestEnvForTest,
    ) -> crate::book_append_undo::BookAppendUndoReceipt {
        let root = app.tmp.path().join("remote-append-books");
        let folder = root.join("book");
        std::fs::create_dir_all(&folder).unwrap();
        let mut builder =
            crate::book_append_undo::AppendReceiptBuilder::begin(&root, &folder, "book".into())
                .unwrap();
        let page = folder.join("0001_page.jpg");
        std::fs::write(&page, b"generated page").unwrap();
        builder.record(&page).unwrap();
        crate::book_append_undo::BookAppendUndoReceipt {
            files: builder.finish().unwrap(),
            operation_id: 1,
            source_context: app.virtual_list_context_id(),
            accepted_revision: app.book_append_undo_revision,
        }
    }

    fn section1373_apply_claimed_write(
        app: &mut crate::app::App,
        handle: &SessionHandle,
        owner: &RemoteSessionIdentity,
        request: RemoteWriteRequest,
    ) -> UiWriteOutcome {
        let operation = handle
            .begin_operation(owner, request.kind_name().to_owned())
            .unwrap();
        let (pending, response) = ClaimedRemoteWrite::for_test(operation, request);
        app.apply_pending_remote_write(pending, &egui::Context::default());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match response.try_recv() {
                Ok(outcome) => return outcome,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    panic!("claimed write lost its terminal")
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "bookmark terminal did not arrive"
                    );
                    app.poll_book_bookmarks();
                    std::thread::yield_now();
                }
            }
        }
    }

    #[test]
    fn composition_matching_legacy_remote_spread_uses_mode_only_and_preserves_dormant_shift() {
        use crate::book_composition::*;
        use crate::settings::{ReadingDirection as BindingDirection, ReadingFlow, SpreadMode};
        use crate::spread_shift::{ShiftOperation, SpreadShiftPageRef, SpreadShiftService};
        for direction in [ReadingDirection::Ltr, ReadingDirection::Rtl] {
            for cover in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                let data = tempfile::tempdir().unwrap();
                let book = data.path().join("matching-book.pdf");
                std::fs::write(&book, b"binding qualification does not decode pages").unwrap();
                let scope = crate::book_scope::BookScopeKey::document(&book).unwrap();
                let mut db =
                    crate::spread_db::SpreadDb::open_at(&data.path().join("spread.db")).unwrap();
                db.set_mode_and_direction(
                    &book,
                    None,
                    SpreadMode::RtlCover,
                    BindingDirection::Rtl,
                    (
                        SpreadMode::Single,
                        ReadingFlow::Paged,
                        BindingDirection::Ltr,
                    ),
                )
                .unwrap();
                app.spread_db = Ok(db);
                let (service, process) =
                    BookCompositionService::spawn_at(data.path().into(), None).unwrap();
                let mut composition = fixtures::four_page_book(direction);
                composition.cover_enabled = cover;
                service
                    .save(scope.clone(), PageDomain::Document, composition.clone())
                    .recv()
                    .unwrap()
                    .status
                    .unwrap();
                app.install_book_composition_runtime(service.clone());
                let (shifts, shift_owner) =
                    SpreadShiftService::spawn_at(data.path().into(), None).unwrap();
                let cutoff = shifts
                    .set_shift(
                        scope.clone(),
                        SpreadShiftPageRef::DocumentPageIdentity(2),
                        ShiftOperation {
                            context_id: crate::app::ViewerContextId::for_test(903),
                            items_generation: 1,
                            operation_sequence: 1,
                        },
                    )
                    .unwrap();
                let shift_before = shifts.read_after(scope.clone(), cutoff).recv().unwrap();
                shift_before.status.clone().unwrap();
                let watermarks = shifts.watermarks();
                app.spread_shift_service = Some(shifts.clone());
                app.settings.remember_spread_shift_per_book = true;
                let (handle, session_owner, _) = active_session();
                app.set_remote_session_handle(handle.clone());
                let address =
                    mimageviewer_ipc::RemoteAddress::file(book.to_string_lossy().into_owned());
                let expected = composition_spread_mode(direction, cover);
                let remote_mode = match expected {
                    SpreadMode::Ltr => RemoteSpreadMode::Ltr,
                    SpreadMode::LtrCover => RemoteSpreadMode::LtrCover,
                    SpreadMode::Rtl => RemoteSpreadMode::Rtl,
                    SpreadMode::RtlCover => RemoteSpreadMode::RtlCover,
                    _ => unreachable!(),
                };
                let request = RemoteWriteRequest::SetSpread {
                    address,
                    spread_mode: remote_mode,
                    reading_direction: RemoteReadingDirection::Ltr,
                };
                let snapshot = service.snapshot();
                // The last iteration is an identical resend while already in Spread.
                for initial in [SpreadMode::Single, SpreadMode::SplitLtr, expected] {
                    service
                        .set_view_mode(scope.clone(), initial)
                        .unwrap()
                        .recv()
                        .unwrap()
                        .unwrap();
                    let before = app
                        .spread_db
                        .as_ref()
                        .unwrap()
                        .get_state_with_fallback(&book, None);
                    let admission = app.qualify_remote_write_for_test(&request).unwrap();
                    let outcome = composition_apply_qualified_remote_write_fixture(
                        &mut app,
                        &handle,
                        &session_owner,
                        request.clone(),
                        admission,
                        true,
                    );
                    assert!(matches!(
                        outcome,
                        UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
                    ));
                    let after = app
                        .spread_db
                        .as_ref()
                        .unwrap()
                        .get_state_with_fallback(&book, None);
                    assert_eq!(
                        after.view_mode,
                        Some(crate::spread_db::StoredViewMode::Spread)
                    );
                    assert_eq!(
                        (after.mode, after.flow, after.direction),
                        (before.mode, before.flow, before.direction)
                    );
                    assert_eq!(service.snapshot().rows, snapshot.rows);
                    assert_eq!(
                        service.snapshot().token_for(&scope),
                        snapshot.token_for(&scope)
                    );
                    assert_eq!(shifts.watermarks(), watermarks);
                }
                assert_eq!(
                    shifts.read_after(scope.clone(), cutoff).recv().unwrap(),
                    shift_before
                );

                // A matching worker qualification becomes stale before UI claim.
                let admission = app.qualify_remote_write_for_test(&request).unwrap();
                composition.cover_enabled = !cover;
                service
                    .save(scope.clone(), PageDomain::Document, composition)
                    .recv()
                    .unwrap()
                    .status
                    .unwrap();
                let before = app
                    .spread_db
                    .as_ref()
                    .unwrap()
                    .get_state_with_fallback(&book, None);
                app.book_append_undo_receipt = Some(section1373_remote_receipt(&app));
                let revision = app.book_append_undo_revision;
                let outcome = composition_apply_qualified_remote_write_fixture(
                    &mut app,
                    &handle,
                    &session_owner,
                    request,
                    admission,
                    false,
                );
                assert!(matches!(
                    outcome,
                    UiWriteOutcome::Write(RemoteWriteResponse::Error(RemoteWriteError {
                        code: RemoteWriteErrorCode::Unsupported,
                        ..
                    }))
                ));
                assert_eq!(
                    app.spread_db
                        .as_ref()
                        .unwrap()
                        .get_state_with_fallback(&book, None),
                    before
                );
                assert_eq!(app.book_append_undo_revision, revision);
                assert!(app.book_append_undo_receipt.is_some());
                assert_eq!(shifts.watermarks(), watermarks);
                process.shutdown_and_join();
                shift_owner.shutdown_and_join();
            }
        }
    }

    fn composition_apply_qualified_remote_write_fixture(
        app: &mut crate::app::App,
        handle: &SessionHandle,
        owner: &RemoteSessionIdentity,
        request: RemoteWriteRequest,
        admission: crate::book_composition::CompositionWriteAdmission,
        mode_only: bool,
    ) -> UiWriteOutcome {
        let operation = handle
            .begin_operation(owner, "qualified-legacy-spread".into())
            .unwrap();
        let producer = handle.clone();
        let worker = std::thread::spawn(move || {
            producer.submit_write_with_composition(request, operation, admission)
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let pending = loop {
            if let Some(ClaimedRemoteUiRequest::Write(pending)) =
                handle.take_pending_ui_requests().pop()
            {
                break pending;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "qualified write did not enqueue"
            );
            std::thread::yield_now();
        };
        app.apply_pending_remote_write(pending, &egui::Context::default());
        if mode_only {
            assert!(matches!(
                app.remote_session_ui.pending_reading_writes.as_slice(),
                [PendingRemoteReadingWrite::ViewSetting { .. }]
            ));
        } else {
            assert!(app.remote_session_ui.pending_reading_writes.is_empty());
        }
        while !worker.is_finished() {
            app.poll_remote_reading_writes();
            assert!(
                std::time::Instant::now() < deadline,
                "qualified write did not complete"
            );
            std::thread::yield_now();
        }
        worker.join().unwrap()
    }

    #[test]
    fn section1372_1373_remote_reading_early_writes_admit_before_enqueue() {
        for trim in [false, true] {
            for busy in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                let data = tempfile::tempdir().unwrap();
                let book = data.path().join("book.pdf");
                std::fs::write(&book, b"reading-setting fixture without decoding").unwrap();
                let (service, process) = crate::book_composition::BookCompositionService::spawn_at(
                    data.path().into(),
                    None,
                )
                .unwrap();
                app.install_book_composition_runtime(service);
                app.view_trim_db = Some(
                    crate::view_trim_db::ViewTrimDb::open_at(&data.path().join("view_trim.db"))
                        .unwrap(),
                );
                let (handle, owner, _) = active_session();
                app.set_remote_session_handle(handle.clone());
                let receipt = section1373_remote_receipt(&app);
                app.book_append_undo_receipt = Some(receipt.clone());
                if busy {
                    let (_tx, rx) = std::sync::mpsc::channel();
                    app.book_op_pending = Some(crate::books::BookOpPending {
                        shelf_scope: None,
                        rx,
                        intent: crate::books::BookOpIntent::UndoAppend { receipt },
                    });
                }
                let revision = app.book_append_undo_revision;
                let address =
                    mimageviewer_ipc::RemoteAddress::file(book.to_string_lossy().into_owned());
                let request = if trim {
                    RemoteWriteRequest::SetViewTrim {
                        address: address.clone(),
                        context_address: address,
                        state: crate::remote_ipc::remote_view_trim_wire_state(
                            crate::view_trim::ViewTrimBookState::default(),
                            false,
                            false,
                        ),
                    }
                } else {
                    RemoteWriteRequest::SetViewMode {
                        address,
                        mode: mimageviewer_ipc::RemoteViewMode::LandscapeSplit,
                    }
                };
                let operation = handle
                    .begin_operation(&owner, "reading-admission".into())
                    .unwrap();
                let (pending, response) = ClaimedRemoteWrite::for_test(operation, request);
                app.apply_pending_remote_write(pending, &egui::Context::default());
                if busy {
                    assert!(matches!(
                        response.try_recv().unwrap(),
                        UiWriteOutcome::Write(RemoteWriteResponse::Error(RemoteWriteError {
                            code: RemoteWriteErrorCode::Busy,
                            ..
                        }))
                    ));
                    assert!(app.remote_session_ui.pending_reading_writes.is_empty());
                    assert_eq!(app.book_append_undo_revision, revision);
                    assert!(app.book_append_undo_receipt.is_some());
                } else {
                    assert_eq!(app.remote_session_ui.pending_reading_writes.len(), 1);
                    assert!(app.remote_session_ui.has_pending_bookmark_writes());
                    assert!(app.book_append_undo_revision > revision);
                    assert!(app.book_append_undo_receipt.is_none());
                    assert!(matches!(
                        response.try_recv(),
                        Err(std::sync::mpsc::TryRecvError::Empty)
                    ));
                }
                process.shutdown_and_join();
                if !busy {
                    app.poll_remote_reading_writes();
                    assert!(matches!(
                        response.try_recv().unwrap(),
                        UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
                    ));
                    assert!(app.remote_session_ui.pending_reading_writes.is_empty());
                    assert!(!app.remote_session_ui.has_pending_bookmark_writes());
                }
            }
        }
    }

    #[test]
    fn remote_acquire_discards_unaccepted_book_video_confirmation() {
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().join("books");
        app.settings.book_root = Some(root.clone());
        crate::app::tests::wait_startup_book_io_settled_for_test(&app);
        let handle = SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        app.items = vec![crate::grid_item::GridItem::Video(
            app.tmp.path().join("movie.mp4"),
        )];
        app.image_metas = vec![Some((0, 1_000_000_001))];
        app.selected = Some(0);
        let ctx = egui::Context::default();
        app.add_grid_selection_to_named_book(&ctx, "target".into());
        assert!(app.book_video_append_confirmation.is_some());
        let acquired = handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "video-confirmation-acquire".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert_eq!(acquired.status, SessionStatus::Active);
        app.poll_remote_session(&ctx);
        assert!(app.book_video_append_confirmation.is_none());
        assert!(app.book_op_pending.is_none());
        handle.local_disconnect();
        app.poll_remote_session(&ctx);
        app.resolve_book_video_append_confirmation(&ctx, true);
        assert!(app.book_video_append_confirmation.is_none());
        assert!(app.book_op_pending.is_none());
        assert!(!root.exists());
    }

    #[test]
    fn section1373_remote_acquire_first_blocks_undo_then_expires_ready_receipt() {
        let mut app = crate::app::setup_app_for_test();
        app.book_append_undo_receipt = Some(section1373_remote_receipt(&app));
        let revision = app.book_append_undo_revision;
        let handle = SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        crate::app::tests::wait_startup_book_io_settled_for_test(&app);
        let acquired = handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "append-acquire-first".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert_eq!(acquired.status, SessionStatus::Active);
        let ctx = egui::Context::default();
        // Acquire is accepted before its UI observation: no local Undo worker
        // may start during this existing control-ownership barrier.
        assert!(app.try_undo_book_append(&ctx));
        assert!(app.book_op_pending.is_none());
        assert!(app.book_append_undo_receipt.is_some());
        app.poll_remote_session(&ctx);
        assert!(app.book_append_undo_receipt.is_none());
        assert!(app.book_append_undo_revision > revision);
        assert!(app.book_op_pending.is_none());
        assert_eq!(
            handle.snapshot().phase,
            super::super::session::RemoteControlPhase::RemoteActive
        );
    }

    #[test]
    fn section1373_undo_first_keeps_remote_acquire_waiting_for_existing_book_owner() {
        let mut app = crate::app::setup_app_for_test();
        let receipt = section1373_remote_receipt(&app);
        let (_worker, rx) = std::sync::mpsc::channel();
        app.book_op_pending = Some(crate::books::BookOpPending {
            shelf_scope: None,
            rx,
            intent: crate::books::BookOpIntent::UndoAppend { receipt },
        });
        let handle = SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        let acquired = handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "append-undo-first".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        assert_eq!(acquired.status, SessionStatus::Active);
        let ctx = egui::Context::default();
        for _ in 0..2 {
            app.poll_remote_session(&ctx);
            assert_eq!(
                handle.snapshot().phase,
                super::super::session::RemoteControlPhase::AcquiringRemote
            );
            assert!(app.book_append_undo_in_progress());
            assert!(!app.local_ai_remote_barrier_snapshot().is_quiesced());
        }
    }

    #[test]
    fn section1373_remote_bookmark_early_writes_reject_only_undo_and_read_queries_remain_allowed() {
        for undo_pending in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let receipt = section1373_remote_receipt(&app);
            app.settings.book_root = Some(receipt.files.root.clone());
            let address = mimageviewer_ipc::RemoteAddress::file(
                receipt.files.created[0].path.to_string_lossy().into_owned(),
            );
            let context_address = mimageviewer_ipc::RemoteAddress::file(
                receipt.files.folder.to_string_lossy().into_owned(),
            );
            app.book_append_undo_receipt = Some(receipt.clone());
            let (_worker, rx) = std::sync::mpsc::channel();
            app.book_op_pending = Some(crate::books::BookOpPending {
                shelf_scope: None,
                rx,
                intent: if undo_pending {
                    crate::books::BookOpIntent::UndoAppend { receipt }
                } else {
                    crate::books::BookOpIntent::SourceMutation
                },
            });
            let (handle, owner, _) = active_session();
            let revision = app.book_append_undo_revision;
            let outcome = section1373_apply_claimed_write(
                &mut app,
                &handle,
                &owner,
                RemoteWriteRequest::SetBookmark {
                    address: address.clone(),
                    context_address: context_address.clone(),
                    page_index: 0,
                    bookmarked: true,
                },
            );
            if undo_pending {
                assert!(matches!(
                    outcome,
                    UiWriteOutcome::Write(RemoteWriteResponse::Error(RemoteWriteError {
                        code: RemoteWriteErrorCode::Busy,
                        ..
                    }))
                ));
                assert!(app.book_bookmark_pending_requests.is_empty());
                assert!(app.remote_session_ui.pending_bookmark_writes.is_empty());
                assert_eq!(app.book_append_undo_revision, revision);
                assert!(app.book_append_undo_receipt.is_some());
                for request in [
                    RemoteWriteRequest::SetBookBookmarkTitle {
                        address: address.clone(),
                        context_address: context_address.clone(),
                        page_index: 0,
                        id: 1,
                        title: "must not be submitted".into(),
                    },
                    RemoteWriteRequest::RemoveBookBookmark {
                        address: address.clone(),
                        context_address: context_address.clone(),
                        page_index: 0,
                        id: 1,
                    },
                ] {
                    assert!(matches!(
                        section1373_apply_claimed_write(&mut app, &handle, &owner, request),
                        UiWriteOutcome::Write(RemoteWriteResponse::Error(RemoteWriteError {
                            code: RemoteWriteErrorCode::Busy,
                            ..
                        }))
                    ));
                    assert!(app.book_bookmark_pending_requests.is_empty());
                }
            } else {
                assert!(matches!(
                    outcome,
                    UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
                ));
                assert!(app.book_append_undo_revision > revision);
                assert!(app.book_append_undo_receipt.is_none());
            }
            // A normal write after the bookmark early route uses the same
            // UndoAppend-only Busy contract, not a generic book-op barrier.
            let rating_outcome = section1373_apply_claimed_write(
                &mut app,
                &handle,
                &owner,
                RemoteWriteRequest::SetRating {
                    address: address.clone(),
                    stars: 4,
                },
            );
            if undo_pending {
                assert!(matches!(
                    rating_outcome,
                    UiWriteOutcome::Write(RemoteWriteResponse::Error(RemoteWriteError {
                        code: RemoteWriteErrorCode::Busy,
                        ..
                    }))
                ));
                assert_eq!(app.book_append_undo_revision, revision);
            } else {
                assert!(matches!(
                    rating_outcome,
                    UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
                ));
            }
            let rating_target = remote_rating_target(&app.settings, &address).unwrap();
            assert_eq!(
                app.rating_db.as_ref().unwrap().get(&rating_target.key),
                if undo_pending { 0 } else { 4 }
            );
            let read_revision = app.book_append_undo_revision;
            for request in [
                RemoteWriteRequest::GetItemState {
                    address: address.clone(),
                    context_address: context_address.clone(),
                    page_index: 0,
                    bookmark_supported: true,
                },
                RemoteWriteRequest::GetAdjustmentState {
                    address: address.clone(),
                },
                RemoteWriteRequest::GetViewTrimState {
                    address: address.clone(),
                    context_address: context_address.clone(),
                },
            ] {
                assert!(matches!(
                    section1373_apply_claimed_write(&mut app, &handle, &owner, request),
                    UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
                ));
                assert_eq!(app.book_append_undo_revision, read_revision);
                assert!(!app.remote_session_ui.has_pending_bookmark_writes());
            }
            assert!(app.remote_session_ui.pending_bookmark_writes.is_empty());
        }
    }

    #[test]
    fn queued_video_and_audio_start_rechecks_latest_policy_before_replacing_player() {
        let mut app = crate::app::setup_app_for_test();
        app.settings.remote_video_streaming_enabled = true;
        let (handle, owner, _) = active_session();
        app.set_remote_session_handle(handle.clone());
        let original_path = std::path::PathBuf::from(r"C:\videos\original.mp4");
        let original_request = VideoStreamUiRequest::start_for_test(
            owner.clone(),
            original_path.clone(),
            mimageviewer_ipc::VideoStreamQuality::Standard,
        );
        let (original_claimed, original_rx) = ClaimedVideoStreamUiRequest::for_test(
            handle
                .begin_operation(&owner, "previous start".into())
                .unwrap(),
            original_request,
        );
        app.remote_session_ui.video_stream =
            Some(AppRemoteVideoStreamState::Opening(AppRemoteVideoOpening {
                claimed: original_claimed,
                owner: owner.clone(),
                requested_path: original_path.clone(),
                quality: crate::video::stream::quality::QualityPreset::Standard,
                audio_track: None,
                player: Some(Box::new(
                    crate::video::VideoPlayer::stream_ready_disconnected_for_test(
                        original_path.clone(),
                    ),
                )),
                budget: VideoStreamStartBudget::from_enqueued_at(std::time::Instant::now()),
                dsp_admission_deadline: std::time::Instant::now(),
            }));
        for (name, category, extension) in [
            (
                r"C:\videos\requested.mp4",
                crate::file_type_visibility::FileTypeCategory::Video,
                "mp4",
            ),
            (
                r"C:\audio\requested.mp3",
                crate::file_type_visibility::FileTypeCategory::Audio,
                "mp3",
            ),
        ] {
            for category_exclusion in [true, false] {
                // Capture an already-admitted request, then change the UI snapshot
                // before dispatch. No worker or decoder participates in this test.
                let request = VideoStreamUiRequest::start_for_test(
                    owner.clone(),
                    name.into(),
                    mimageviewer_ipc::VideoStreamQuality::Standard,
                );
                let (claimed, result_rx) = ClaimedVideoStreamUiRequest::for_test(
                    handle
                        .begin_operation(&owner, "queued start".into())
                        .unwrap(),
                    request,
                );
                app.settings
                    .file_type_visibility
                    .excluded_categories
                    .clear();
                app.settings
                    .file_type_visibility
                    .excluded_extensions
                    .clear();
                if category_exclusion {
                    app.settings
                        .file_type_visibility
                        .excluded_categories
                        .insert(category);
                } else {
                    app.settings
                        .file_type_visibility
                        .excluded_extensions
                        .insert(extension.into());
                }
                app.apply_remote_video_stream_request(claimed);
                assert!(matches!(
                    result_rx.try_recv(),
                    Ok(VideoStreamUiOutcome::Error(VideoStreamError {
                        code: VideoStreamErrorCode::Unsupported,
                        ..
                    }))
                ));
                let Some(AppRemoteVideoStreamState::Opening(original)) =
                    app.remote_session_ui.video_stream.as_ref()
                else {
                    panic!("previous player was replaced");
                };
                assert_eq!(original.requested_path, original_path);
                assert_eq!(original.player.as_ref().unwrap().path(), &original_path);
                assert!(matches!(
                    original_rx.try_recv(),
                    Err(std::sync::mpsc::TryRecvError::Empty)
                ));
            }
        }
    }

    #[test]
    fn egui037_continuation_app_drain_lease_drop_terminals_every_representative_resource_before_one_ack()
     {
        let (handle, owner, generation) = active_session();

        let (pending_read, read_rx) = super::super::session::ClaimedBookResumeRead::for_test(
            std::path::PathBuf::from(r"C:\books\resume.zip"),
        );
        let write_operation = handle
            .begin_operation(&owner, "bookmark write".to_owned())
            .unwrap();
        let (pending_write, write_rx) = ClaimedRemoteWrite::for_test(
            write_operation,
            RemoteWriteRequest::SetSortOrder {
                scope: mimageviewer_ipc::RemoteGridScope::Address {
                    address: mimageviewer_ipc::RemoteAddress::file(r"C:\books"),
                },
                sort_order: "FileName".to_owned(),
            },
        );
        let video_request = VideoStreamUiRequest::start_for_test(
            owner.clone(),
            std::path::PathBuf::from(r"C:\videos\clip.mp4"),
            mimageviewer_ipc::VideoStreamQuality::Standard,
        );
        let video_operation = handle
            .begin_operation(&owner, "video opening".to_owned())
            .unwrap();
        let (pending_video, video_rx) =
            ClaimedVideoStreamUiRequest::for_test(video_operation, video_request);

        let retired_generation = handle.retire_app_admission();
        assert_eq!(retired_generation, generation);
        let mut pending_bookmark_writes = std::collections::HashMap::new();
        pending_bookmark_writes.insert(
            1,
            PendingRemoteBookmarkWrite {
                claimed: pending_write,
                kind: PendingRemoteBookmarkWriteKind::SetPresence,
                container_path: std::path::PathBuf::from(r"C:\books\resume.zip"),
            },
        );
        drop(RemoteAppDrainLease {
            handle: handle.clone(),
            generation,
            pending_ui: vec![ClaimedRemoteUiRequest::BookResumeRead(pending_read)],
            video_stream: Some(AppRemoteVideoStreamState::Opening(AppRemoteVideoOpening {
                claimed: pending_video,
                owner,
                requested_path: std::path::PathBuf::from(r"C:\videos\clip.mp4"),
                quality: crate::video::stream::quality::QualityPreset::default(),
                audio_track: None,
                player: None,
                budget: VideoStreamStartBudget::from_enqueued_at(std::time::Instant::now()),
                dsp_admission_deadline: std::time::Instant::now(),
            })),
            pending_bookmark_writes,
            pending_reading_writes: Default::default(),
            pending_resume_reads: Default::default(),
            pending_local_display: Some(PendingLocalDisplay {
                acquisition_sequence: 1,
                control_return_sequence: 1,
                view: ReloadedView::Other,
            }),
        });

        assert_eq!(
            read_rx
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap(),
            None
        );
        assert!(matches!(
            write_rx
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap(),
            UiWriteOutcome::Write(RemoteWriteResponse::Error(RemoteWriteError {
                code: RemoteWriteErrorCode::UiTimeout,
                ..
            }))
        ));
        assert!(matches!(
            video_rx
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap(),
            VideoStreamUiOutcome::Error(VideoStreamError {
                code: VideoStreamErrorCode::SessionMismatch,
                ..
            })
        ));
        assert_eq!(
            handle.snapshot().phase,
            super::super::session::RemoteControlPhase::Local
        );
        assert!(!handle.complete_app_drain(generation));
    }

    #[test]
    fn settings_mutations_use_settings_family_lease() {
        assert!(remote_write_uses_settings_family(
            &RemoteWriteRequest::SetSortOrder {
                scope: mimageviewer_ipc::RemoteGridScope::Address {
                    address: mimageviewer_ipc::RemoteAddress::file("C:/Books"),
                },
                sort_order: "FileName".to_owned(),
            }
        ));
        assert!(!remote_write_uses_settings_family(
            &RemoteWriteRequest::SetSpread {
                address: mimageviewer_ipc::RemoteAddress::file("C:/Books/book.pdf"),
                spread_mode: RemoteSpreadMode::RtlCover,
                reading_direction: RemoteReadingDirection::Rtl,
            }
        ));
        assert!(remote_write_uses_settings_family(
            &RemoteWriteRequest::RecordVideoProgress {
                address: mimageviewer_ipc::RemoteAddress::file("C:/media/movie.mp4"),
                sequence: 1,
                position_secs: 19.5,
                duration_secs: 120.0,
                ended: false,
                has_video: true,
            }
        ));
    }

    #[test]
    fn video_progress_reverse_arrival_keeps_newest_position_for_session_path() {
        let (handle, owner, _) = active_session();
        let mut app = crate::app::setup_app_for_test();
        let movie = app.tmp.path().join("reverse-order.mp4");
        std::fs::write(&movie, b"fixture").unwrap();
        let key = crate::adjustment_db::normalize_path(&movie);
        let ctx = egui::Context::default();
        for (sequence, position) in [(2, 30.0), (1, 20.0), (2, 10.0), (3, 40.0)] {
            let operation = handle
                .begin_operation(&owner, "video progress".to_owned())
                .unwrap();
            let (pending, response) = ClaimedRemoteWrite::for_test(
                operation,
                RemoteWriteRequest::RecordVideoProgress {
                    address: mimageviewer_ipc::RemoteAddress::file(
                        movie.to_string_lossy().into_owned(),
                    ),
                    sequence,
                    position_secs: position,
                    duration_secs: 100.0,
                    ended: false,
                    has_video: true,
                },
            );
            app.apply_pending_remote_write(pending, &ctx);
            assert!(matches!(
                response
                    .recv_timeout(std::time::Duration::from_secs(1))
                    .unwrap(),
                UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
            ));
            assert_eq!(
                app.settings
                    .video_resume_positions
                    .get(&key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&if sequence == 3 { 40.0 } else { 30.0 })
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn remote_progress_after_stream_stop_uses_reported_source_video_capability() {
        let (handle, owner, _) = active_session();
        let ctx = egui::Context::default();
        for (name, has_video, expected_thumbnail) in [
            ("audio-only.mp4", false, false),
            ("movie.mp4", true, true),
            ("covered-audio.mp3", false, false),
        ] {
            let mut app = crate::app::setup_app_for_test();
            let path = app.tmp.path().join(name);
            let key = crate::adjustment_db::normalize_path(&path);
            assert!(app.remote_session_ui.video_stream.is_none());
            app.video_tile_cache
                .as_ref()
                .unwrap()
                .store_resume_webp(
                    &path,
                    crate::settings::VIDEO_RESUME_PREVIEW_EXTRACT_WIDTH,
                    15_000,
                    0,
                    1,
                    &[1],
                )
                .unwrap();
            let operation = handle
                .begin_operation(&owner, "final video progress".to_owned())
                .unwrap();
            let (pending, response) = ClaimedRemoteWrite::for_test(
                operation,
                RemoteWriteRequest::RecordVideoProgress {
                    address: mimageviewer_ipc::RemoteAddress::file(
                        path.to_string_lossy().into_owned(),
                    ),
                    sequence: 1,
                    position_secs: 15.0,
                    duration_secs: 60.0,
                    ended: false,
                    has_video,
                },
            );
            app.apply_pending_remote_write(pending, &ctx);
            assert!(matches!(
                response
                    .recv_timeout(std::time::Duration::from_secs(1))
                    .unwrap(),
                UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
            ));
            assert_eq!(
                app.settings
                    .video_resume_positions
                    .get(&key)
                    .map(crate::settings::VideoResumePosition::stored_secs),
                Some(&15.0),
                "{name}"
            );
            assert_eq!(
                app.video_resume_thumb_last_request.contains_key(&key),
                expected_thumbnail,
                "{name}"
            );
        }
    }

    #[test]
    fn video_watched_to_end_remote_progress_uses_shared_rules_and_rejects_stale_writes() {
        let (handle, owner, _) = active_session();
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        for (name, has_video) in [
            ("watched.mp4", true),
            ("watched.flac", false),
            ("audio-only.mp4", false),
        ] {
            let path = app.tmp.path().join(name);
            std::fs::write(&path, b"fixture").unwrap();
            let key = crate::adjustment_db::normalize_path(&path);
            for (sequence, position, ended, expected_position, watched) in [
                (1, 30.0, false, Some(30.0), false),
                (2, 95.0, false, None, true),
                (3, 0.0, false, None, true),
                (4, 40.0, false, Some(40.0), false),
                (5, 100.0, true, None, true),
                (4, 20.0, false, None, true),
                (6, 10.0, false, Some(10.0), false),
            ] {
                let operation = handle
                    .begin_operation(&owner, "video progress".to_owned())
                    .unwrap();
                let (pending, response) = ClaimedRemoteWrite::for_test(
                    operation,
                    RemoteWriteRequest::RecordVideoProgress {
                        address: mimageviewer_ipc::RemoteAddress::file(
                            path.to_string_lossy().into_owned(),
                        ),
                        sequence,
                        position_secs: position,
                        duration_secs: 100.0,
                        ended,
                        has_video,
                    },
                );
                app.apply_pending_remote_write(pending, &ctx);
                assert!(matches!(
                    response
                        .recv_timeout(std::time::Duration::from_secs(1))
                        .unwrap(),
                    UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
                ));
                assert_eq!(
                    app.settings
                        .video_resume_positions
                        .get(&key)
                        .map(crate::settings::VideoResumePosition::stored_secs)
                        .copied(),
                    expected_position
                );
                assert_eq!(app.settings.video_watched_to_end.contains(&key), watched);
            }
        }
    }

    #[test]
    fn video_progress_sequence_is_scoped_to_owner_generation_and_path() {
        let mut order = RemoteVideoProgressOrder::default();
        let a = std::path::Path::new("C:/media/a.mp4");
        let b = std::path::Path::new("C:/media/b.mp4");
        assert!(order.accept(7, a, 9));
        assert!(!order.accept(7, a, 8));
        assert!(order.accept(7, b, 1));
        assert!(order.accept(8, a, 1));
    }

    const REMOTE_ENABLE_WARNING_FIRST: &str = concat!(
        "リモート閲覧を有効にすると、",
        "すべてのドライブについて、mIV で表示できるファイル",
        "が、この PC の Tailscale アドレスへ接続でき、PIN を知っている人から見えるようになります。"
    );

    #[test]
    fn stream_control_errors_separate_session_loss_from_registration_invariants() {
        for error in [
            RemoteStreamingControlError::SessionMissing,
            RemoteStreamingControlError::SessionGenerationMismatch,
        ] {
            assert_eq!(
                remote_streaming_control_error(error).code,
                VideoStreamErrorCode::SessionMismatch
            );
        }
        for error in [
            RemoteStreamingControlError::RegistrationMissing,
            RemoteStreamingControlError::RegistrationMismatch,
        ] {
            assert_eq!(
                remote_streaming_control_error(error).code,
                VideoStreamErrorCode::Failed
            );
        }
    }

    #[test]
    fn acquire_decision_requires_closed_contexts_and_uses_timeout_only_to_abort() {
        use crate::app::{LocalViewerCloseFailure, LocalViewerCloseState};
        use RemoteAcquireBarrierDecision::{AbortCloseFailure, AbortTimeout, Finish, Wait};

        let before = REMOTE_ACQUIRE_BARRIER_ABORT_AFTER - std::time::Duration::from_millis(1);
        assert_eq!(
            remote_acquire_barrier_decision(LocalViewerCloseState::Closed, true, true, before),
            Finish
        );
        assert_eq!(
            remote_acquire_barrier_decision(LocalViewerCloseState::Closed, false, true, before),
            Wait
        );
        assert_eq!(
            remote_acquire_barrier_decision(LocalViewerCloseState::InProgress, true, true, before),
            Wait
        );
        assert_eq!(
            remote_acquire_barrier_decision(
                LocalViewerCloseState::Failed(LocalViewerCloseFailure::PassiveContextRetire),
                true,
                true,
                before,
            ),
            AbortCloseFailure
        );
        assert_eq!(
            remote_acquire_barrier_decision(
                LocalViewerCloseState::InProgress,
                true,
                true,
                REMOTE_ACQUIRE_BARRIER_ABORT_AFTER,
            ),
            AbortTimeout
        );
        assert_eq!(
            remote_acquire_barrier_decision(
                LocalViewerCloseState::Closed,
                false,
                true,
                REMOTE_ACQUIRE_BARRIER_ABORT_AFTER,
            ),
            AbortTimeout
        );
    }

    #[test]
    fn acquire_decision_waits_for_composition_editor_and_harvested_save_terminal() {
        use crate::app::LocalViewerCloseState;
        use RemoteAcquireBarrierDecision::{AbortTimeout, Finish, Wait};

        let before = REMOTE_ACQUIRE_BARRIER_ABORT_AFTER - std::time::Duration::from_millis(1);
        // Closed viewer surfaces and idle AI do not imply a terminal editor/save operation.
        assert_eq!(
            remote_acquire_barrier_decision(LocalViewerCloseState::Closed, true, false, before),
            Wait
        );
        assert_eq!(
            remote_acquire_barrier_decision(LocalViewerCloseState::Closed, true, true, before),
            Finish
        );
        assert_eq!(
            remote_acquire_barrier_decision(
                LocalViewerCloseState::Closed,
                true,
                false,
                REMOTE_ACQUIRE_BARRIER_ABORT_AFTER,
            ),
            AbortTimeout
        );
    }

    #[test]
    fn acquire_barrier_diagnostics_logs_after_grace_and_then_throttles() {
        let mut diagnostics = RemoteAcquireBarrierDiagnostics::default();
        diagnostics.begin(7);

        assert!(!diagnostics.should_log(7, std::time::Duration::from_secs(2)));
        assert!(diagnostics.should_log(7, std::time::Duration::from_secs(3)));
        assert!(!diagnostics.should_log(7, std::time::Duration::from_secs(12)));
        assert!(diagnostics.should_log(7, std::time::Duration::from_secs(13)));
        assert!(
            !diagnostics.should_log(8, std::time::Duration::from_secs(2)),
            "a new acquisition gets its own grace period"
        );
    }

    #[test]
    fn only_a_new_acquire_coalesced_with_control_return_keeps_the_barrier_held() {
        assert!(coalesced_remote_reacquire(
            super::super::session::RemoteControlPhase::AcquiringRemote,
            true,
            true
        ));
        assert!(!coalesced_remote_reacquire(
            super::super::session::RemoteControlPhase::Local,
            true,
            true
        ));
        assert!(coalesced_remote_reacquire(
            super::super::session::RemoteControlPhase::DrainingRemote,
            true,
            true
        ));
        assert!(!coalesced_remote_reacquire(
            super::super::session::RemoteControlPhase::AcquiringRemote,
            true,
            false
        ));
    }

    #[test]
    fn remote_connection_requires_a_core_owned_pin_before_enable() {
        assert!(!remote_enable_action_allowed(false));
        assert!(remote_enable_action_allowed(true));
    }

    #[test]
    fn remote_connection_dialog_has_no_pending_enabled_state() {
        let RemoteConnectionDialogState {
            pin_editor,
            tailnet_probe,
            tailscale_serve_setup,
        } = RemoteConnectionDialogState::new(false);
        assert!(matches!(pin_editor, RemotePinEditorState::Editing { .. }));
        assert!(matches!(tailnet_probe, RemoteTailnetProbeState::Idle));
        assert!(matches!(
            tailscale_serve_setup,
            RemoteTailscaleServeSetupState::Idle
        ));

        let RemoteConnectionDialogState {
            pin_editor,
            tailnet_probe,
            tailscale_serve_setup,
        } = RemoteConnectionDialogState::new(true);
        assert!(matches!(pin_editor, RemotePinEditorState::Hidden));
        assert!(matches!(tailnet_probe, RemoteTailnetProbeState::Idle));
        assert!(matches!(
            tailscale_serve_setup,
            RemoteTailscaleServeSetupState::Idle
        ));
    }

    #[test]
    fn remote_session_logout_confirmation_has_explicit_confirm_and_cancel_paths() {
        let confirming = remote_session_logout_transition(
            RemoteSessionLogoutPhase::Idle,
            RemoteSessionLogoutEvent::RequestConfirmation,
        );
        assert_eq!(
            confirming.map(|transition| transition.phase),
            Some(RemoteSessionLogoutPhase::Confirming)
        );
        assert_eq!(
            remote_session_logout_transition(
                confirming.unwrap().phase,
                RemoteSessionLogoutEvent::Cancel,
            )
            .map(|transition| transition.phase),
            Some(RemoteSessionLogoutPhase::Idle)
        );

        let running = remote_session_logout_transition(
            confirming.unwrap().phase,
            RemoteSessionLogoutEvent::Confirm,
        );
        assert_eq!(
            running.map(|transition| transition.phase),
            Some(RemoteSessionLogoutPhase::Running)
        );
        assert_eq!(
            remote_session_logout_transition(
                running.unwrap().phase,
                RemoteSessionLogoutEvent::FinishSuccess,
            )
            .map(|transition| transition.phase),
            Some(RemoteSessionLogoutPhase::FinishedSuccess)
        );
        assert_eq!(
            remote_session_logout_transition(
                RemoteSessionLogoutPhase::Idle,
                RemoteSessionLogoutEvent::Confirm,
            ),
            None
        );
    }

    #[test]
    fn remote_session_logout_completion_survives_dialog_close_and_disconnects_once() {
        let mut phase = RemoteSessionLogoutPhase::Running;
        let mut disconnect_count = 0;

        let closed =
            remote_session_logout_transition(phase, RemoteSessionLogoutEvent::DialogClosed)
                .unwrap();
        phase = closed.phase;
        disconnect_count += usize::from(closed.disconnect_local);
        assert_eq!(phase, RemoteSessionLogoutPhase::Running);

        let finished =
            remote_session_logout_transition(phase, RemoteSessionLogoutEvent::FinishSuccess)
                .unwrap();
        phase = finished.phase;
        disconnect_count += usize::from(finished.disconnect_local);

        let hidden_finished =
            remote_session_logout_transition(phase, RemoteSessionLogoutEvent::DialogClosed)
                .unwrap();
        phase = hidden_finished.phase;
        disconnect_count += usize::from(hidden_finished.disconnect_local);

        assert_eq!(phase, RemoteSessionLogoutPhase::Idle);
        assert_eq!(disconnect_count, 1);
        assert!(
            remote_session_logout_transition(phase, RemoteSessionLogoutEvent::FinishSuccess,)
                .is_none()
        );
    }

    #[test]
    fn remote_session_logout_open_success_does_not_drain_twice() {
        let finished = remote_session_logout_transition(
            RemoteSessionLogoutPhase::Running,
            RemoteSessionLogoutEvent::FinishSuccess,
        )
        .unwrap();
        assert!(finished.disconnect_local);
        let closed = remote_session_logout_transition(
            finished.phase,
            RemoteSessionLogoutEvent::DialogClosed,
        )
        .unwrap();
        assert_eq!(closed.phase, RemoteSessionLogoutPhase::Idle);
        assert!(!closed.disconnect_local);
        assert!(
            remote_session_logout_transition(
                finished.phase,
                RemoteSessionLogoutEvent::FinishSuccess,
            )
            .is_none()
        );
    }

    #[test]
    fn remote_session_logout_dialog_close_table_and_failure_are_explicit() {
        // 閉じたときの行き先。失敗だけが残り、成功は溜め込まない。
        let cases = [
            (
                RemoteSessionLogoutPhase::Confirming,
                RemoteSessionLogoutPhase::Idle,
            ),
            (
                RemoteSessionLogoutPhase::Running,
                RemoteSessionLogoutPhase::Running,
            ),
            (
                RemoteSessionLogoutPhase::FinishedSuccess,
                RemoteSessionLogoutPhase::Idle,
            ),
            (
                RemoteSessionLogoutPhase::FinishedError,
                RemoteSessionLogoutPhase::FinishedError,
            ),
        ];
        for (phase, expected_phase) in cases {
            let transition =
                remote_session_logout_transition(phase, RemoteSessionLogoutEvent::DialogClosed)
                    .unwrap();
            assert_eq!(transition.phase, expected_phase);
            assert!(!transition.disconnect_local);
        }

        let failed = remote_session_logout_transition(
            RemoteSessionLogoutPhase::Confirming,
            RemoteSessionLogoutEvent::StartFailed,
        )
        .unwrap();
        assert_eq!(failed.phase, RemoteSessionLogoutPhase::FinishedError);
        assert!(!failed.disconnect_local);
    }

    #[test]
    fn remote_session_logout_start_failure_stays_distinct_from_pin_state() {
        let dialog = RemoteConnectionDialogState::new(true);
        let mut logout = RemoteSessionLogoutState::default();
        logout.request_confirmation();
        logout.start(Err("session secret rotation failed".to_owned()));

        assert!(matches!(dialog.pin_editor, RemotePinEditorState::Hidden));
        assert!(matches!(
            logout,
            RemoteSessionLogoutState::Finished(Err(ref error))
                if error == "session secret rotation failed"
        ));
    }

    #[test]
    fn tailscale_serve_dialog_elements_follow_status_and_conflict() {
        assert_eq!(
            remote_tailscale_serve_elements(
                RemoteWebFeatureStatus::Configured,
                RemoteWebFeatureStatus::Configured,
                false,
                false,
            ),
            RemoteTailscaleServeElements {
                show_setup_button: false,
                setup_button_enabled: false,
                show_conflict_warning: false,
                show_unsupported_path_warning: false,
                show_unknown_message: false,
                show_removal_note: true,
            }
        );
        assert_eq!(
            remote_tailscale_serve_elements(
                RemoteWebFeatureStatus::NotConfigured,
                RemoteWebFeatureStatus::Configured,
                false,
                false,
            ),
            RemoteTailscaleServeElements {
                show_setup_button: true,
                setup_button_enabled: true,
                show_conflict_warning: false,
                show_unsupported_path_warning: false,
                show_unknown_message: false,
                show_removal_note: false,
            }
        );
        assert!(
            remote_tailscale_serve_elements(
                RemoteWebFeatureStatus::NotConfigured,
                RemoteWebFeatureStatus::Configured,
                true,
                false,
            )
            .show_conflict_warning
        );
        assert_eq!(
            remote_tailscale_serve_elements(
                RemoteWebFeatureStatus::Unknown,
                RemoteWebFeatureStatus::Unknown,
                true,
                true,
            ),
            RemoteTailscaleServeElements {
                show_setup_button: false,
                setup_button_enabled: false,
                show_conflict_warning: false,
                show_unsupported_path_warning: false,
                show_unknown_message: true,
                show_removal_note: false,
            }
        );
    }

    #[test]
    fn unsupported_tailscale_serve_path_warns_without_disabling_root_setup() {
        let elements = remote_tailscale_serve_elements(
            RemoteWebFeatureStatus::NotConfigured,
            RemoteWebFeatureStatus::Configured,
            false,
            true,
        );
        assert!(elements.show_setup_button);
        assert!(elements.setup_button_enabled);
        assert!(elements.show_unsupported_path_warning);
        assert!(!elements.show_conflict_warning);
    }

    #[test]
    fn https_certificate_state_controls_only_the_serve_setup_button() {
        let invalid = remote_tailscale_serve_elements(
            RemoteWebFeatureStatus::NotConfigured,
            RemoteWebFeatureStatus::NotConfigured,
            false,
            false,
        );
        assert!(invalid.show_setup_button);
        assert!(!invalid.setup_button_enabled);

        let unknown = remote_tailscale_serve_elements(
            RemoteWebFeatureStatus::NotConfigured,
            RemoteWebFeatureStatus::Unknown,
            false,
            false,
        );
        assert!(unknown.show_setup_button);
        assert!(unknown.setup_button_enabled);
        assert!(remote_enable_action_allowed(true));
    }

    #[test]
    fn tailnet_probe_elements_split_install_unreadable_certificate_and_serve_states() {
        let probe = |cli_found, serve, https_certificate| TailnetProbe {
            cli_found,
            serve,
            serve_url: None,
            serve_conflict: None,
            serve_unsupported_path: None,
            status_url: None,
            https_certificate,
            key_expiry_unix_seconds: None,
        };
        let missing = remote_tailnet_elements(&probe(
            false,
            RemoteWebFeatureStatus::Unknown,
            RemoteWebFeatureStatus::Unknown,
        ));
        assert!(missing.show_install_guidance);
        assert!(!missing.show_state_unreadable);
        assert!(!missing.show_details);

        let unreadable = remote_tailnet_elements(&probe(
            true,
            RemoteWebFeatureStatus::Unknown,
            RemoteWebFeatureStatus::Unknown,
        ));
        assert!(!unreadable.show_install_guidance);
        assert!(unreadable.show_state_unreadable);
        assert!(unreadable.show_details);

        let certificate_disabled = remote_tailnet_elements(&probe(
            true,
            RemoteWebFeatureStatus::NotConfigured,
            RemoteWebFeatureStatus::NotConfigured,
        ));
        assert!(certificate_disabled.serve.show_setup_button);
        assert!(!certificate_disabled.serve.setup_button_enabled);

        let serve_configured = remote_tailnet_elements(&probe(
            true,
            RemoteWebFeatureStatus::Configured,
            RemoteWebFeatureStatus::Configured,
        ));
        assert!(!serve_configured.serve.show_setup_button);
        assert!(serve_configured.serve.show_removal_note);
    }

    #[test]
    fn key_expiry_display_covers_warning_boundaries_without_inventing_unlimited_state() {
        const DAY: i64 = 86_400;
        let now = 1_700_000_000;
        assert_eq!(
            remote_key_expiry_display(None, now),
            RemoteKeyExpiryDisplay::Unavailable
        );
        assert_eq!(
            remote_key_expiry_line(None, RemoteKeyExpiryDisplay::Unavailable),
            None,
            "期限情報が無いダイアログには期限の行を出さない"
        );
        assert_eq!(
            remote_key_expiry_display(Some(now + 179 * DAY), now),
            RemoteKeyExpiryDisplay::Normal {
                remaining_days: 179
            }
        );
        assert_eq!(
            remote_key_expiry_display(Some(now + 30 * DAY), now),
            RemoteKeyExpiryDisplay::Warning { remaining_days: 30 }
        );
        assert_eq!(
            remote_key_expiry_display(Some(now + DAY), now),
            RemoteKeyExpiryDisplay::Warning { remaining_days: 1 }
        );
        assert_eq!(
            remote_key_expiry_display(Some(now), now),
            RemoteKeyExpiryDisplay::Expired
        );
        assert_eq!(
            remote_key_expiry_display(Some(now - 1), now),
            RemoteKeyExpiryDisplay::Expired
        );
    }

    #[test]
    fn tailnet_prerequisite_links_and_expiry_date_are_stable() {
        assert_eq!(
            REMOTE_TAILSCALE_DOWNLOAD_URL,
            "https://tailscale.com/download/windows"
        );
        assert_eq!(
            REMOTE_TAILSCALE_DNS_URL,
            "https://console.tailscale.com/admin/dns"
        );
        assert_eq!(
            REMOTE_TAILSCALE_MACHINES_URL,
            "https://console.tailscale.com/admin/machines"
        );
        assert_eq!(
            format_local_unix_seconds_date_with(1_770_508_800, |unix_ms| {
                assert_eq!(unix_ms, 1_770_508_800_000);
                "2026-02-09 00:00:00".to_owned()
            }),
            "2026-02-09",
            "管理コンソールと同じ地方時の日付部分を表示する"
        );
        assert_eq!(
            format_local_unix_seconds_date_with(-1, |_| unreachable!()),
            "取得できません"
        );
        assert_eq!(
            remote_key_expiry_line(Some(-1), RemoteKeyExpiryDisplay::Expired).as_deref(),
            Some("接続キーの有効期限: 取得できません (期限切れ)"),
            "地方時変換に失敗しても期限切れ分類は変えない"
        );
        assert_eq!(
            format_local_unix_seconds_date_with(i64::MAX, |_| unreachable!()),
            "取得できません"
        );
        assert_eq!(
            format_local_unix_seconds_date_with(1_770_508_800, |_| {
                "取得できません".to_owned()
            }),
            "取得できません"
        );
    }

    #[test]
    fn remote_access_warning_is_shown_while_disabled_before_the_one_click_enable() {
        assert!(remote_enable_warning_visible(false));
        assert!(!remote_enable_warning_visible(true));
        assert_eq!(
            REMOTE_ENABLE_WARNING_FIRST,
            "リモート閲覧を有効にすると、すべてのドライブについて、mIV で表示できるファイルが、この PC の Tailscale アドレスへ接続でき、PIN を知っている人から見えるようになります。"
        );
        assert_eq!(
            [
                REMOTE_ENABLE_WARNING_PREFIX,
                REMOTE_ENABLE_WARNING_EMPHASIS,
                REMOTE_ENABLE_WARNING_SUFFIX,
            ]
            .concat(),
            REMOTE_ENABLE_WARNING_FIRST
        );
        assert_eq!(
            REMOTE_MANUAL_URL,
            "https://mikage.to/mimageviewer/manual/tut-remote.html"
        );
    }

    #[test]
    fn accepting_without_serve_shows_local_address_without_qr() {
        let (local_url, public_row) = remote_connection_address_rows(
            true,
            RemoteWebFeatureStatus::NotConfigured,
            mimageviewer_ipc::DEFAULT_REMOTE_PORT,
        );
        assert_eq!(local_url.as_deref(), Some("http://127.0.0.1:8787/"));
        assert!(!public_row);
    }

    #[test]
    fn accepting_with_unknown_serve_shows_local_address_without_qr() {
        let (local_url, public_row) = remote_connection_address_rows(
            true,
            RemoteWebFeatureStatus::Unknown,
            mimageviewer_ipc::DEFAULT_REMOTE_PORT,
        );
        assert_eq!(local_url.as_deref(), Some("http://127.0.0.1:8787/"));
        assert!(!public_row);
    }

    #[test]
    fn accepting_with_configured_serve_shows_local_and_public_addresses() {
        let (local_url, public_row) = remote_connection_address_rows(
            true,
            RemoteWebFeatureStatus::Configured,
            mimageviewer_ipc::DEFAULT_REMOTE_PORT,
        );
        assert_eq!(local_url.as_deref(), Some("http://127.0.0.1:8787/"));
        assert!(public_row);
    }

    #[test]
    fn not_accepting_hides_all_connection_addresses() {
        for serve in [
            RemoteWebFeatureStatus::NotConfigured,
            RemoteWebFeatureStatus::Unknown,
            RemoteWebFeatureStatus::Configured,
        ] {
            let (local_url, public_row) = remote_connection_address_rows(false, serve, 9000);
            assert_eq!(local_url, None, "serve={serve:?}");
            assert!(!public_row, "serve={serve:?}");
        }
    }

    #[test]
    fn local_connection_address_uses_supplied_service_port() {
        // Pure-function coverage of the port argument; the dialog must pass its
        // existing control.port()-derived serve_port, not choose another default.
        for serve in [
            RemoteWebFeatureStatus::NotConfigured,
            RemoteWebFeatureStatus::Unknown,
            RemoteWebFeatureStatus::Configured,
        ] {
            let (local_url, public_row) = remote_connection_address_rows(true, serve, 9000);
            assert_eq!(local_url.as_deref(), Some("http://127.0.0.1:9000/"));
            assert_eq!(public_row, serve == RemoteWebFeatureStatus::Configured);
        }
    }

    #[test]
    fn remote_connection_labels_use_health_and_active_session_separately() {
        assert_eq!(
            remote_connection_state_label(
                true,
                &crate::remote_ipc::service::RemoteServiceDiagnostic::Starting
            ),
            "受け付けています"
        );
        assert_eq!(
            remote_connection_state_label(
                false,
                &crate::remote_ipc::service::RemoteServiceDiagnostic::Stopped
            ),
            "停止しています"
        );
        assert_eq!(remote_client_state_label(false), "なし");
        assert_eq!(remote_client_state_label(true), "操作中");
    }

    #[test]
    fn remote_ai_catalog_exposes_core_labels_and_server_side_mode_permissions() {
        let light = remote_ai_model_catalog(crate::settings::AiFeatureMode::Light);
        assert!(light.upscale.iter().any(|entry| {
            entry.key.as_deref() == Some("realcugan_4x")
                && entry.label == crate::ai::ModelKind::UpscaleRealCugan4x.display_label()
                && entry.selectable
        }));
        assert!(light.upscale.iter().any(|entry| {
            entry.key.as_deref() == Some("realesrgan_x4plus") && !entry.selectable
        }));
        assert!(light.denoise.iter().skip(1).all(|entry| !entry.selectable));

        let high = remote_ai_model_catalog(crate::settings::AiFeatureMode::HighQuality);
        assert!(high.upscale.iter().all(|entry| entry.selectable));
        assert!(high.denoise.iter().all(|entry| entry.selectable));
    }

    #[test]
    fn remote_slot_catalog_and_write_validation_share_the_definition_snapshot() {
        use crate::ai::upscale_slots::{
            SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot, UpscaleSelectionOwner,
        };
        let mut slots: crate::ai::upscale_slots::UpscaleSelectSlots = Default::default();
        slots[2] = Some(UpscaleSelectSlot {
            name: "size".to_owned(),
            rule: UpscaleSelectRule::Size {
                metric: SelectionSizeMetric::LongEdge,
                threshold: 1024,
                at_least: None,
                below: None,
            },
        });
        let owner = UpscaleSelectionOwner::new(slots);
        let admitted = owner.capture();
        let catalog = remote_ai_model_catalog_with_selection(
            crate::settings::AiFeatureMode::Light,
            &admitted,
        );
        assert_eq!(catalog.upscale[2].key.as_deref(), Some("select:3"));
        assert!(catalog.upscale[2].label.contains("size"));
        assert!(catalog.upscale[2].selectable);
        assert!(
            !catalog
                .upscale
                .iter()
                .any(|entry| entry.key.as_deref() == Some("select:1"))
        );
        let mut values = super::super::remote_adjustment_values(&Default::default());
        values.ai.as_mut().unwrap().upscale_model = Some("select:3".to_owned());
        assert!(
            super::super::apply_remote_adjustment_values_with_selection(
                Default::default(),
                &values,
                None,
                None
            )
            .is_err(),
            "a missing bridge must not invent a selection owner"
        );
        assert!(
            super::super::apply_remote_adjustment_values_with_selection(
                Default::default(),
                &values,
                Some(&admitted),
                None
            )
            .is_ok()
        );
        owner.publish(Default::default());
        assert!(
            super::super::apply_remote_adjustment_values_with_selection(
                Default::default(),
                &values,
                Some(&owner.capture()),
                None
            )
            .is_err()
        );
        assert!(
            super::super::apply_remote_adjustment_values_with_selection(
                Default::default(),
                &values,
                Some(&admitted),
                None
            )
            .is_ok()
        );
        let disabled = remote_ai_model_catalog_with_selection(
            crate::settings::AiFeatureMode::Disabled,
            &admitted,
        );
        assert!(!disabled.upscale[2].selectable);
    }

    #[test]
    fn remote_dsp_readiness_budget_preserves_the_encoder_playlist_reserve() {
        assert_eq!(
            remote_dsp_readiness_budget(std::time::Duration::from_secs(15)),
            std::time::Duration::from_secs(10)
        );
        assert_eq!(
            remote_dsp_readiness_budget(std::time::Duration::from_secs(8)),
            std::time::Duration::from_secs(5)
        );
        assert!(remote_dsp_readiness_budget(std::time::Duration::from_secs(2)).is_zero());
    }

    #[cfg(windows)]
    #[test]
    fn remote_dsp_admission_waits_for_shared_startup_state_until_deadline() {
        let now = std::time::Instant::now();
        let deadline = now + std::time::Duration::from_secs(1);
        assert!(!remote_dsp_admission_waits(false, now, deadline));
        assert!(remote_dsp_admission_waits(true, now, deadline));
        assert!(!remote_dsp_admission_waits(true, deadline, deadline));
    }

    #[cfg(windows)]
    fn remote_opening_with_pending_migration() -> (
        crate::app::AppTestEnvForTest,
        std::sync::mpsc::Sender<
            Result<
                crate::effetune::migration::MigrationOutcome,
                crate::effetune::migration::MigrationFailure,
            >,
        >,
    ) {
        let mut app = crate::app::setup_app_for_test();
        app.settings.remote_video_streaming_enabled = true;
        app.settings.audio_normalize_enabled = false;
        app.settings.vst3_enabled = false;
        let (migration, tx) = crate::effetune::startup::StartupMigration::pending_for_test();
        app.dsp_bridge = crate::video::dsp::DspBridge::new_waiting_for_migration(migration.gate());
        *app.effetune =
            crate::effetune::EffetuneController::new_with_startup_gate(migration.gate());
        // Isolate host creation; later tests deliver the loader boundary through
        // its existing fake completion, without starting a plugin process.
        app.effetune.runtime = crate::effetune::EffetuneRuntime::Unavailable(
            crate::effetune::UnavailableReason::CpuUnsupported,
        );
        app.audio_plugin_migration = migration;
        let (handle, owner, _) = active_session();
        app.set_remote_session_handle(handle.clone());
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/audio-tracks/multi-audio.m4a");
        let request = VideoStreamUiRequest::start_for_test(
            owner.clone(),
            path.clone(),
            mimageviewer_ipc::VideoStreamQuality::Standard,
        );
        let operation = handle
            .begin_operation(&owner, "migration startup regression".into())
            .unwrap();
        let (claimed, _response) = ClaimedVideoStreamUiRequest::for_test(operation, request);
        let mut player =
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.set_opened_audio_stream_for_test(0, 1);
        app.remote_session_ui.video_stream =
            Some(AppRemoteVideoStreamState::Opening(AppRemoteVideoOpening {
                claimed,
                owner,
                requested_path: path,
                quality: crate::video::stream::quality::QualityPreset::Standard,
                audio_track: Some(0),
                player: Some(Box::new(player)),
                budget: VideoStreamStartBudget::from_enqueued_at(std::time::Instant::now()),
                dsp_admission_deadline: std::time::Instant::now()
                    + std::time::Duration::from_secs(10),
            }));
        (app, tx)
    }

    #[cfg(windows)]
    #[test]
    fn remote_stream_start_waits_for_migration_and_load_before_admitting_dsp() {
        for migration_succeeds in [true, false] {
            let (mut app, tx) = remote_opening_with_pending_migration();
            let ctx = egui::Context::default();
            let sampled_at = std::time::Instant::now();
            let (original_budget, original_admission_deadline) =
                match app.remote_session_ui.video_stream.as_ref().unwrap() {
                    AppRemoteVideoStreamState::Opening(opening) => {
                        (opening.budget, opening.dsp_admission_deadline)
                    }
                    _ => panic!("fixture must be Opening"),
                };
            // Exercise the production Opening -> Starting/session creation path.
            // Before this fix it already committed a dry DSP snapshot here.
            app.poll_remote_video_streaming(&ctx);
            let Some(AppRemoteVideoStreamState::Opening(opening)) =
                app.remote_session_ui.video_stream.as_ref()
            else {
                panic!("Remote must await the same migration as local playback");
            };
            assert_eq!(
                opening.budget.remaining_at(sampled_at),
                original_budget.remaining_at(sampled_at)
            );
            assert_eq!(opening.dsp_admission_deadline, original_admission_deadline);
            assert!(app.media_startup_load_pending());
            tx.send(if migration_succeeds {
                Ok(crate::effetune::migration::MigrationOutcome::NotApplicable)
            } else {
                Err("synthetic migration failure".into())
            })
            .unwrap();
            app.poll_audio_plugin_migration(&ctx);
            if migration_succeeds {
                app.effetune.runtime = crate::effetune::EffetuneRuntime::Loading {
                    origin: crate::effetune::LoadOrigin::Startup,
                    open_gui_when_ready: None,
                };
                app.poll_remote_video_streaming(&ctx);
                assert!(matches!(
                    app.remote_session_ui.video_stream,
                    Some(AppRemoteVideoStreamState::Opening(_))
                ));
                app.effetune
                    .set_test_load_bridge_completion(crate::video::dsp::DspBridge::new());
                assert!(app.effetune.poll());
            }
            assert!(!app.media_startup_load_pending());
            app.poll_remote_video_streaming(&ctx);
            let Some(AppRemoteVideoStreamState::Starting(starting)) =
                app.remote_session_ui.video_stream.as_ref()
            else {
                panic!("terminal migration/load must create the real Remote streaming session");
            };
            assert_eq!(
                starting.budget.remaining_at(sampled_at),
                original_budget.remaining_at(sampled_at)
            );
            assert!(
                starting.streaming.session.access().audio_status().requested,
                "snapshot must include loaded sound or its failure warning, never pre-migration Idle"
            );
            app.cancel_remote_video_stream_state(
                VideoStreamErrorCode::Failed,
                "regression complete",
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn remote_stream_start_migration_wait_retains_existing_dsp_deadline() {
        let (mut app, _tx) = remote_opening_with_pending_migration();
        let Some(AppRemoteVideoStreamState::Opening(opening)) =
            app.remote_session_ui.video_stream.as_mut()
        else {
            panic!()
        };
        opening.dsp_admission_deadline = std::time::Instant::now();
        app.poll_remote_video_streaming(&egui::Context::default());
        assert!(app.audio_plugin_migration.waiting());
        assert!(app.media_startup_load_pending());
        assert!(
            matches!(
                app.remote_session_ui.video_stream,
                Some(AppRemoteVideoStreamState::Starting(_))
            ),
            "Remote retains its existing finite DSP admission budget"
        );
        app.cancel_remote_video_stream_state(VideoStreamErrorCode::Failed, "regression complete");
    }

    #[test]
    fn remote_video_end_behavior_matches_local_continuous_and_loop_precedence() {
        use crate::settings::VideoLoopMode;
        use crate::video::VideoContinuousMode;

        assert_eq!(
            resolve_remote_video_end_behavior(
                VideoContinuousMode::Off,
                VideoLoopMode::Off,
                Vec::new(),
                Vec::new(),
            ),
            VideoStreamEndBehavior::Stop,
            "continuous OFF and loop OFF stop at EOF"
        );
        assert_eq!(
            resolve_remote_video_end_behavior(
                VideoContinuousMode::Continuous,
                VideoLoopMode::Full,
                Vec::new(),
                Vec::new(),
            ),
            VideoStreamEndBehavior::Next { wrap: false },
            "continuous playback suppresses the local loop setting"
        );
        assert_eq!(
            resolve_remote_video_end_behavior(
                VideoContinuousMode::ContinuousLoop,
                VideoLoopMode::Off,
                Vec::new(),
                Vec::new(),
            ),
            VideoStreamEndBehavior::Next { wrap: true },
            "continuous-loop wraps the video list"
        );
        assert_eq!(
            resolve_remote_video_end_behavior(
                VideoContinuousMode::Off,
                VideoLoopMode::Full,
                Vec::new(),
                Vec::new(),
            ),
            VideoStreamEndBehavior::Loop {
                boundary_starts_secs: vec![0.0],
            },
            "whole-video loop returns to zero"
        );
    }

    #[test]
    fn remote_video_end_behavior_keeps_local_section_loop_boundaries_and_fallback() {
        use crate::settings::VideoLoopMode;
        use crate::video::VideoContinuousMode;

        assert_eq!(
            resolve_remote_video_end_behavior(
                VideoContinuousMode::Off,
                VideoLoopMode::Chapter,
                vec![12.0, 42.5],
                Vec::new(),
            ),
            VideoStreamEndBehavior::Loop {
                boundary_starts_secs: vec![12.0, 42.5],
            }
        );
        assert_eq!(
            resolve_remote_video_end_behavior(
                VideoContinuousMode::Off,
                VideoLoopMode::Bookmark,
                Vec::new(),
                Vec::new(),
            ),
            VideoStreamEndBehavior::Loop {
                boundary_starts_secs: vec![0.0],
            },
            "a missing bookmark set degrades to the same full loop as local playback"
        );
    }

    #[test]
    fn remote_spread_key_matches_worker_canonical_path() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        std::fs::create_dir_all(root.join("album")).unwrap();
        std::fs::write(root.join("album/book.zip"), b"zip").unwrap();
        for path in [root.clone(), root.join("album/book.zip")] {
            let address =
                mimageviewer_ipc::RemoteAddress::file(path.to_string_lossy().into_owned());
            let worker = crate::remote_ipc::path_guard::resolve_existing(&address.path).unwrap();
            let ui_key = remote_spread_key(&address).unwrap();
            assert_eq!(ui_key.exact, worker.logical, "path={path:?}");
        }
    }

    #[test]
    /// **見開き設定は、本体が実際に開いた場所へ書かなければならない。**
    ///
    /// ZIP の中身が 1 つのフォルダにまとまっていると本体はその中へ降りる
    /// (`collapse_redundant`)。要求したアドレス (書庫そのもの) と、本体が設定を引くときの
    /// キー (書庫の中のフォルダ) は**別の行**になり、要求側へ書くと書いた行が二度と読まれない。
    /// 2026-08-26 に実際に起きた: 書庫側の行が 1ページ表示、内側の行が横長分割のままで、
    /// 端末からモードを変えられなくなった。端末は container 応答の `effective_address` を送ること。
    fn a_collapsed_zip_directory_keys_differently_from_the_zip_itself() {
        let temp = tempfile::tempdir().unwrap();
        let zip_path = temp.path().join("book.zip");
        std::fs::write(&zip_path, b"zip").unwrap();
        let path = zip_path.to_string_lossy().into_owned();

        let requested = mimageviewer_ipc::RemoteAddress {
            path: path.clone(),
            subresource: RemoteSubresource::ZipDirectory {
                prefix: String::new(),
            },
        };
        let effective = mimageviewer_ipc::RemoteAddress {
            path,
            subresource: RemoteSubresource::ZipDirectory {
                prefix: "inner/".to_owned(),
            },
        };

        let requested_key = remote_spread_key(&requested).unwrap();
        let effective_key = remote_spread_key(&effective).unwrap();
        assert_ne!(
            requested_key.exact, effective_key.exact,
            "書庫そのものと中のフォルダは別の行"
        );
        // 内側は書庫側へ落ちられるが、逆は無い。だから内側へ書かないと読まれない。
        assert_eq!(
            effective_key.fallback.as_deref(),
            Some(requested_key.exact.as_path())
        );
        assert!(requested_key.fallback.is_none());
    }

    #[test]
    fn remote_write_keys_canonicalize_aliases_and_reject_missing_paths() {
        let temp = tempfile::tempdir().unwrap();
        let album = temp.path().join("album");
        std::fs::create_dir_all(&album).unwrap();
        let page = album.join("page.jpg");
        std::fs::write(&page, b"image").unwrap();
        let alias = album.join("..").join("album").join("page.jpg");
        let canonical_address =
            mimageviewer_ipc::RemoteAddress::file(page.to_string_lossy().into_owned());
        let alias_address =
            mimageviewer_ipc::RemoteAddress::file(alias.to_string_lossy().into_owned());
        let settings = crate::settings::Settings::default();

        assert_ne!(canonical_address.path, alias_address.path);
        assert_eq!(
            remote_logical_path(&canonical_address).unwrap(),
            remote_logical_path(&alias_address).unwrap()
        );
        assert_eq!(
            remote_rating_target(&settings, &canonical_address)
                .unwrap()
                .key,
            remote_rating_target(&settings, &alias_address).unwrap().key
        );

        let canonical_folder =
            mimageviewer_ipc::RemoteAddress::file(album.to_string_lossy().into_owned());
        let alias_folder = mimageviewer_ipc::RemoteAddress::file(
            album
                .join("..")
                .join("album")
                .to_string_lossy()
                .into_owned(),
        );
        assert_eq!(
            remote_spread_key(&canonical_folder).unwrap(),
            remote_spread_key(&alias_folder).unwrap()
        );

        let missing = mimageviewer_ipc::RemoteAddress::file(
            temp.path()
                .join("missing.jpg")
                .to_string_lossy()
                .into_owned(),
        );
        match remote_rating_target(&settings, &missing) {
            Err(error) => assert_eq!(error.code, RemoteWriteErrorCode::NotFound),
            Ok(_) => panic!("missing rating target must be rejected"),
        }
        assert_eq!(
            remote_spread_key(&missing).unwrap_err().code,
            RemoteWriteErrorCode::NotFound
        );
    }

    #[test]
    fn remote_page_keys_match_local_rating_history_and_bookmark_rules() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("favorite");
        let settings = crate::settings::Settings::default();

        std::fs::create_dir_all(root.join("album")).unwrap();
        std::fs::create_dir_all(root.join("books")).unwrap();
        std::fs::write(root.join("album/page.jpg"), b"image").unwrap();
        std::fs::write(root.join("books/book.cbz"), b"zip").unwrap();

        let folder = mimageviewer_ipc::RemoteAddress::file(
            root.join("album").to_string_lossy().into_owned(),
        );
        let image = mimageviewer_ipc::RemoteAddress::file(
            root.join("album/page.jpg").to_string_lossy().into_owned(),
        );
        let image_target = remote_rating_target(&settings, &image).unwrap();
        assert_eq!(
            image_target.key,
            crate::adjustment_db::normalize_path(&root.join("album/page.jpg"))
        );
        let reading = remote_reading_target(&image, &folder).unwrap();
        assert_eq!(reading.container_path, root.join("album"));
        assert_eq!(
            reading.history_kind,
            crate::reading_history_db::ReadingHistoryKind::Folder
        );
        let bookmark = remote_bookmark_draft(&settings, &image, &folder, 4).unwrap();
        assert_eq!(
            bookmark.page_identity,
            crate::book_bookmarks::PageIdentity::RelativePath("page.jpg".to_owned())
        );
        assert_eq!(bookmark.page_index_hint, 4);

        let zip_page = mimageviewer_ipc::RemoteAddress {
            path: root.join("books/book.cbz").to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "chapter/001.png".to_owned(),
            },
        };
        let zip_target = remote_rating_target(&settings, &zip_page).unwrap();
        assert_eq!(
            zip_target.key,
            crate::adjustment_db::zip_entry_key(&root.join("books/book.cbz"), "chapter/001.png",)
        );
    }

    fn settle_book_resume_meter(app: &mut crate::app::App) {
        let writer = app.book_resume_writer.as_ref().unwrap();
        let timeout = std::time::Duration::from_secs(10);
        writer.read_all().recv_timeout(timeout).unwrap().unwrap();
        let deadline = std::time::Instant::now() + timeout;
        while writer.is_busy() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        app.poll_book_resume_meters(&egui::Context::default());
    }

    fn persisted_book_resume_meter_row(
        data_dir: &std::path::Path,
        book: &std::path::Path,
    ) -> (i64, Option<i64>, Option<i64>) {
        rusqlite::Connection::open(data_dir.join("book_resume.db"))
            .unwrap()
            .query_row(
                "SELECT page,page_ordinal,page_total FROM book_resume WHERE path=?1",
                [crate::path_key::normalize(book)],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    }

    fn apply_validated_progress_for_test(
        app: &mut crate::app::App,
        handle: &SessionHandle,
        request: RemoteWriteRequest,
    ) -> RemoteWriteResponse {
        let engine = super::super::container::ContainerEngine::new((*app.settings).clone());
        let payload = engine.qualified_write_payload(request).unwrap();
        let operation = handle
            .begin_operation(&handle.owner_for_test("phone"), "reading progress".into())
            .unwrap();
        let producer = handle.clone();
        let worker = std::thread::spawn(move || {
            producer.submit_validated_write(payload, operation, Default::default())
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !worker.is_finished() {
            app.service_remote_session(&egui::Context::default());
            assert!(
                std::time::Instant::now() < deadline,
                "validated progress did not settle"
            );
            std::thread::yield_now();
        }
        let UiWriteOutcome::Write(response) = worker.join().unwrap() else {
            panic!("validated reading progress lost session ownership");
        };
        response
    }

    fn reading_progress_request(
        address: mimageviewer_ipc::RemoteAddress,
        context_address: mimageviewer_ipc::RemoteAddress,
    ) -> RemoteWriteRequest {
        RemoteWriteRequest::RecordReadingProgress {
            address,
            context_address,
            page_index: 999,
            page_number: 999,
            page_count: 999,
            record_resume: false,
            record_history: false,
        }
    }

    fn read_remote_position_for_test(
        app: &mut crate::app::App,
        handle: &SessionHandle,
        key: crate::book_resume_key::BookResumeKey,
    ) -> Option<crate::book_resume_db::ReadingPosition> {
        let reader = handle.clone();
        let worker = std::thread::spawn(move || reader.read_book_position_key(&key));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !worker.is_finished() {
            app.service_remote_session(&egui::Context::default());
            assert!(
                std::time::Instant::now() < deadline,
                "typed FIFO resume read did not settle"
            );
            std::thread::yield_now();
        }
        worker.join().unwrap().unwrap()
    }

    #[test]
    fn reading_history_remote_throttled_book_progress_keeps_initial_touch() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.settings.reading_history_enabled = true;
        let folder = app.tmp.path().join("remote-book");
        std::fs::create_dir(&folder).unwrap();
        let address = mimageviewer_ipc::RemoteAddress::file(
            folder.join("01.jpg").to_string_lossy().into_owned(),
        );
        let context = mimageviewer_ipc::RemoteAddress::file(folder.to_string_lossy().into_owned());
        let validated = super::super::session::ValidatedRemoteReadingProgress {
            resume: None,
            history_has_position: true,
        };
        assert!(matches!(
            app.persist_validated_remote_reading_progress(
                &address, &context, 60, 209, true, &validated
            ),
            RemoteWriteResponse::Success(_)
        ));
        let before = app
            .reading_history_writer
            .as_ref()
            .unwrap()
            .read_recent_for_test()
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        let touch = app.last_reading_history_touch.clone();
        assert!(matches!(
            app.persist_validated_remote_reading_progress(
                &address, &context, 64, 209, true, &validated
            ),
            RemoteWriteResponse::Success(_)
        ));
        let rows = app
            .reading_history_writer
            .as_ref()
            .unwrap()
            .read_recent_for_test()
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        let mut expected = before;
        assert_eq!(expected.len(), 1);
        expected[0].last_page = Some(64);
        assert_eq!(rows, expected);
        assert_eq!(app.last_reading_history_touch, touch);
    }

    #[test]
    fn remote_static_page_progress_is_the_next_pc_open_position() {
        let mut app = crate::app::tests::phase_c_support::setup_app();
        settle_book_resume_meter(&mut app);
        let ctx = egui::Context::default();
        let folder = app.tmp.path().join("remote-book");
        std::fs::create_dir(&folder).unwrap();
        let first = folder.join("01.jpg");
        let second = folder.join("02.jpg");
        std::fs::write(&first, b"page").unwrap();
        std::fs::write(&second, b"page").unwrap();
        let old_meter = crate::book_resume_db::ReadingMeterValue::new(1, 2);
        app.persist_book_resume(folder.clone(), 0, old_meter);
        settle_book_resume_meter(&mut app);
        assert_eq!(app.book_resume_meters.get(&folder), old_meter);

        let handle = super::super::session::SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "phone".to_owned(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        app.poll_remote_session(&ctx);
        assert_eq!(
            handle.snapshot().phase,
            super::super::session::RemoteControlPhase::RemoteActive
        );

        let response = apply_validated_progress_for_test(
            &mut app,
            &handle,
            reading_progress_request(
                mimageviewer_ipc::RemoteAddress::file(second.to_string_lossy().into_owned()),
                mimageviewer_ipc::RemoteAddress::file(folder.to_string_lossy().into_owned()),
            ),
        );
        assert!(matches!(response, RemoteWriteResponse::Success(_)));
        assert_eq!(
            app.last_book_resume,
            Some((
                crate::book_resume_key::BookResumeKey::legacy(&folder),
                1,
                crate::book_resume_db::ReadingMeterValue::new(2, 2),
                Some(crate::book_resume_db::PageIdentity::Image {
                    path: crate::path_key::normalize_keep_drive(&second)
                })
            ))
        );
        assert_eq!(
            app.book_resume_meters.get(&folder),
            crate::book_resume_db::ReadingMeterValue::new(2, 2)
        );
        settle_book_resume_meter(&mut app);
        assert_eq!(
            persisted_book_resume_meter_row(app.tmp.path(), &folder),
            (1, Some(2), Some(2)),
            "Remote records the validated reading-order meter"
        );
        drop(app.book_resume_writer.take());

        handle.local_disconnect();
        app.poll_remote_session(&ctx);
        assert_eq!(
            handle.snapshot().phase,
            super::super::session::RemoteControlPhase::Local
        );
        app.load_folder_and_finish_for_test(folder);
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.resume_page_for_container(), Some(1));
    }

    #[test]
    fn remote_inner_progress_saves_its_key_without_overwriting_root_resume_or_history_position() {
        use std::io::Write;
        let mut app = crate::app::tests::phase_c_support::setup_app();
        app.settings.reading_history_enabled = true;
        settle_book_resume_meter(&mut app);
        let archive = app.tmp.path().join("remote-book.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        for name in [
            "root.jpg",
            "chapter/01.jpg",
            "chapter/02.jpg",
            "sibling/01.jpg",
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"page").unwrap();
        }
        zip.finish().unwrap();
        let old_meter = crate::book_resume_db::ReadingMeterValue::new(3, 8);
        app.persist_book_resume(archive.clone(), 2, old_meter);
        settle_book_resume_meter(&mut app);

        let handle = SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "phone".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        app.poll_remote_session(&egui::Context::default());
        let response = apply_validated_progress_for_test(
            &mut app,
            &handle,
            reading_progress_request(
                mimageviewer_ipc::RemoteAddress {
                    path: archive.to_string_lossy().into_owned(),
                    subresource: RemoteSubresource::ZipEntry {
                        entry_name: "chapter/02.jpg".into(),
                    },
                },
                mimageviewer_ipc::RemoteAddress {
                    path: archive.to_string_lossy().into_owned(),
                    subresource: RemoteSubresource::ZipDirectory {
                        prefix: "chapter/".into(),
                    },
                },
            ),
        );
        assert!(matches!(response, RemoteWriteResponse::Success(_)));
        let inner_key =
            crate::book_resume_key::BookResumeKey::archive(&archive, &["chapter".into()]).unwrap();
        let identity = crate::book_resume_db::PageIdentity::Archive {
            container: crate::path_key::normalize_keep_drive(&archive),
            entry_name: "chapter/02.jpg".into(),
        };
        assert_eq!(
            app.last_book_resume,
            Some((
                inner_key.clone(),
                1,
                crate::book_resume_db::ReadingMeterValue::new(2, 2),
                Some(identity.clone())
            ))
        );
        assert_eq!(app.book_resume_meters.get(&archive), old_meter);
        settle_book_resume_meter(&mut app);
        assert_eq!(
            persisted_book_resume_meter_row(app.tmp.path(), &archive),
            (2, Some(3), Some(8)),
            "内部本の位置やmeterをroot行へ保存しない"
        );
        assert_eq!(
            app.book_resume_db
                .as_ref()
                .unwrap()
                .get_position_key(&inner_key),
            Some(crate::book_resume_db::ReadingPosition {
                page: 1,
                identity: Some(identity)
            })
        );
        let sibling_key =
            crate::book_resume_key::BookResumeKey::archive(&archive, &["sibling".into()]).unwrap();
        assert_eq!(
            app.book_resume_db
                .as_ref()
                .unwrap()
                .get_position_key(&sibling_key),
            None
        );

        for (key, expected_page) in [
            (inner_key.clone(), Some(1)),
            (sibling_key, None),
            (
                crate::book_resume_key::BookResumeKey::legacy(&archive),
                Some(2),
            ),
        ] {
            assert_eq!(
                read_remote_position_for_test(&mut app, &handle, key).map(|position| position.page),
                expected_page
            );
        }
        drop(app.book_resume_writer.take());
        assert_eq!(
            read_remote_position_for_test(&mut app, &handle, inner_key),
            None,
            "a new inner-key read never falls back to synchronous UI-thread DB I/O"
        );
        assert_eq!(
            read_remote_position_for_test(
                &mut app,
                &handle,
                crate::book_resume_key::BookResumeKey::legacy(&archive)
            )
            .map(|position| position.page),
            Some(2),
            "the released root fallback is unchanged"
        );

        // Joining this test-owned writer gives a deterministic persisted-history assertion.
        drop(app.reading_history_writer.take());
        let rows = app
            .reading_history_db
            .as_ref()
            .unwrap()
            .list_recent(100)
            .unwrap();
        let row = rows
            .iter()
            .find(|row| row.path == archive)
            .expect("outer archive history touch");
        assert_eq!((row.last_page, row.page_count), (None, None));
    }

    #[test]
    fn section1675_remote_collapsed_root_progress_keeps_root_row() {
        use crate::book_resume_db::{PageIdentity, ReadingPosition};
        use crate::book_resume_key::BookResumeKey;
        use mimageviewer_ipc::{ContainerRequest, ContainerResponse, RemoteAddress};
        use std::io::Write;
        let mut app = crate::app::tests::phase_c_support::setup_app();
        settle_book_resume_meter(&mut app);
        app.settings.auto_fullscreen_zip_pdf = true;
        app.settings
            .file_type_visibility
            .excluded_extensions
            .insert("png".into());
        let archive = app.tmp.path().join("collapsed-root.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        for name in ["cover.png", "A/01.jpg", "A/02.jpg"] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"page").unwrap();
        }
        zip.finish().unwrap();
        let requested = RemoteAddress::file(archive.to_string_lossy().into_owned());
        let engine = super::super::container::ContainerEngine::new((*app.settings).clone());
        let ContainerResponse::Success(container) = engine.container(ContainerRequest {
            address: requested.clone(),
            spread_mode: None,
            reading_direction: None,
            force_single_page: true,
        }) else {
            panic!("collapsed root must enumerate");
        };
        assert_eq!(
            container.effective_address.subresource,
            RemoteSubresource::ZipDirectory {
                prefix: "A/".into()
            }
        );

        app.persist_book_resume(
            archive.clone(),
            0,
            crate::book_resume_db::ReadingMeterValue::new(1, 2),
        );
        settle_book_resume_meter(&mut app);
        let handle = SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
            client_id: "phone".into(),
            peer: mimageviewer_ipc::SessionPeerInfo {
                connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
                device_name: None,
            },
        });
        app.poll_remote_session(&egui::Context::default());
        // This is the new Web's wire value: requested File, never effective A/.
        let response = apply_validated_progress_for_test(
            &mut app,
            &handle,
            reading_progress_request(
                RemoteAddress {
                    path: requested.path.clone(),
                    subresource: RemoteSubresource::ZipEntry {
                        entry_name: "A/02.jpg".into(),
                    },
                },
                requested,
            ),
        );
        assert!(matches!(response, RemoteWriteResponse::Success(_)));
        settle_book_resume_meter(&mut app);
        let db = app.book_resume_db.as_ref().unwrap();
        assert_eq!(
            db.get_position_key(&BookResumeKey::legacy(&archive)),
            Some(ReadingPosition {
                page: 1,
                identity: Some(PageIdentity::Archive {
                    container: crate::path_key::normalize_keep_drive(&archive),
                    entry_name: "A/02.jpg".into(),
                }),
            })
        );
        assert_eq!(
            db.get_position_key(&BookResumeKey::archive(&archive, &["A".into()]).unwrap()),
            None
        );
    }
}

#[cfg(windows)]
fn format_local_unix_ms(unix_ms: u64) -> String {
    const WINDOWS_TICKS_PER_MILLISECOND: u64 = 10_000;
    const UNIX_TO_WINDOWS_MILLISECONDS: u64 = 11_644_473_600_000;
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    use windows::Win32::System::Time::FileTimeToSystemTime;

    let Some(ticks) = unix_ms
        .checked_add(UNIX_TO_WINDOWS_MILLISECONDS)
        .and_then(|value| value.checked_mul(WINDOWS_TICKS_PER_MILLISECOND))
    else {
        return "取得できません".to_owned();
    };
    let filetime = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut local = FILETIME::default();
    let mut system = SYSTEMTIME::default();
    if unsafe { FileTimeToLocalFileTime(&filetime, &mut local) }.is_err()
        || unsafe { FileTimeToSystemTime(&local, &mut system) }.is_err()
    {
        return "取得できません".to_owned();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        system.wYear, system.wMonth, system.wDay, system.wHour, system.wMinute, system.wSecond
    )
}

#[cfg(not(windows))]
fn format_local_unix_ms(unix_ms: u64) -> String {
    format!("unix-ms {unix_ms}")
}

#[cfg(test)]
#[path = "ui/continuation_tests.rs"]
mod continuation_tests;

#[cfg(test)]
#[path = "ui/resume1084_tests.rs"]
mod resume1084_tests;

#[cfg(test)]
mod help_return_tests {
    use super::*;

    #[test]
    fn help_admission_waits_for_remote_return_consumption_and_releases_lease() {
        let mut app = crate::app::setup_app_for_test();
        let handle = SessionHandle::new();
        app.set_remote_session_handle(handle.clone());
        app.remote_session_ui.last_control_return_sequence =
            handle.snapshot().control_return_sequence.wrapping_add(1);
        assert!(app.remote_help_return_pending());
        app.open_help_ask(&egui::Context::default());
        assert!(app.help_ask.is_none());
        assert!(handle.try_local_modal_lease().is_some());
        app.remote_session_ui.last_control_return_sequence =
            handle.snapshot().control_return_sequence;
        assert!(!app.remote_help_return_pending());
        let sequence = handle.snapshot().control_return_sequence;
        app.remote_session_ui.pending_local_display = Some(PendingLocalDisplay {
            acquisition_sequence: handle.snapshot().acquisition_sequence,
            control_return_sequence: sequence,
            view: ReloadedView::Other,
        });
        assert!(app.remote_help_return_pending());
        app.open_help_ask(&egui::Context::default());
        assert!(app.help_ask.is_none());
        assert!(handle.try_local_modal_lease().is_some());
    }
}
