use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mimageviewer_ipc::{
    RemoteSessionIdentity, RemoteWebConnectionInfo, RemoteWriteError, RemoteWriteErrorCode,
    RemoteWriteRequest, RemoteWriteResponse, SessionAcquireRequest, SessionPeerInfo,
    SessionPingRequest, SessionResponse, SessionStatus, VideoStreamControlAction, VideoStreamError,
    VideoStreamErrorCode, VideoStreamQuality,
};
use uuid::Uuid;

use crate::ui_request_dispatch::UiRequestDispatch;
use crate::video::stream::session::{
    StreamingGeneration, StreamingGenerationAccess, StreamingSessionId,
};

use super::long_job::{RemoteLongJobDrainCause, RemoteLongJobRegistry};
use super::video_stream::{VideoStreamStartBudget, VideoStreamStartStage};
pub(crate) const LIVENESS_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const IDLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
pub(crate) const UI_REQUEST_ACCEPT_TIMEOUT: Duration = Duration::from_secs(2);
const UI_REQUEST_QUEUE_CAPACITY: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReleaseReason {
    Local,
    Logout,
    AcquireBarrierTimeout,
    LivenessTimeout,
    IdleTimeout,
    BackgroundExpired,
    Superseded,
}

impl ReleaseReason {
    fn long_job_drain_cause(self) -> Option<RemoteLongJobDrainCause> {
        match self {
            Self::Local | Self::AcquireBarrierTimeout => {
                Some(RemoteLongJobDrainCause::DiscardedByHost)
            }
            Self::Logout => Some(RemoteLongJobDrainCause::LoggedOut),
            Self::BackgroundExpired => Some(RemoteLongJobDrainCause::BackgroundExpired),
            Self::Superseded => Some(RemoteLongJobDrainCause::Superseded),
            Self::LivenessTimeout | Self::IdleTimeout => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemoteClientPresence {
    Foreground,
    Detached { since: Duration },
}

/// PC と remote の排他的な操作権 lifecycle。
///
/// `active: Option<_>` や複数の bool から状態を推測せず、この phase だけを正本にする。
/// App を生成しない unit test で遷移規則を固定できるよう、時刻・I/O・worker を持たない。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RemoteControlPhase {
    #[default]
    Local,
    AcquiringRemote,
    RemoteActive,
    DrainingRemote,
}

impl RemoteControlPhase {
    pub(crate) fn blocks_local_control(self) -> bool {
        !matches!(self, Self::Local)
    }

    pub(crate) fn accepts_remote_work(self) -> bool {
        matches!(self, Self::RemoteActive)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct RemoteControlLifecycle {
    owner: RemoteControlOwner,
}

/// Local modal work and a Remote owner are mutually exclusive at the same boundary.
/// The public phase remains Local during a local modal: it does not grant Remote
/// ownership, suppress sibling local viewers, or extend the Remote wire protocol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RemoteControlOwner {
    #[default]
    Local,
    LocalModal {
        lease_id: u64,
        notice: &'static str,
    },
    AcquiringRemote,
    RemoteActive,
    DrainingRemote,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RemoteControlTransition {
    BeginAcquire,
    FinishAcquire,
    BeginDrain,
    FinishDrain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RemoteControlTransitionError {
    phase: RemoteControlPhase,
    transition: RemoteControlTransition,
}

impl RemoteControlLifecycle {
    fn phase(self) -> RemoteControlPhase {
        match self.owner {
            RemoteControlOwner::Local | RemoteControlOwner::LocalModal { .. } => {
                RemoteControlPhase::Local
            }
            RemoteControlOwner::AcquiringRemote => RemoteControlPhase::AcquiringRemote,
            RemoteControlOwner::RemoteActive => RemoteControlPhase::RemoteActive,
            RemoteControlOwner::DrainingRemote => RemoteControlPhase::DrainingRemote,
        }
    }

    fn begin_local_modal(&mut self, lease_id: u64, notice: &'static str) -> bool {
        if self.owner != RemoteControlOwner::Local {
            return false;
        }
        self.owner = RemoteControlOwner::LocalModal { lease_id, notice };
        true
    }

    fn end_local_modal(&mut self, lease_id: u64) {
        if matches!(self.owner,RemoteControlOwner::LocalModal {lease_id: current,..} if current == lease_id)
        {
            self.owner = RemoteControlOwner::Local;
        }
    }

    fn transition(
        &mut self,
        transition: RemoteControlTransition,
    ) -> Result<(), RemoteControlTransitionError> {
        let next = match (self.owner, transition) {
            (RemoteControlOwner::Local, RemoteControlTransition::BeginAcquire) => {
                RemoteControlOwner::AcquiringRemote
            }
            (RemoteControlOwner::AcquiringRemote, RemoteControlTransition::FinishAcquire) => {
                RemoteControlOwner::RemoteActive
            }
            (
                RemoteControlOwner::AcquiringRemote | RemoteControlOwner::RemoteActive,
                RemoteControlTransition::BeginDrain,
            ) => RemoteControlOwner::DrainingRemote,
            (RemoteControlOwner::DrainingRemote, RemoteControlTransition::FinishDrain) => {
                RemoteControlOwner::Local
            }
            (_, transition) => {
                return Err(RemoteControlTransitionError {
                    phase: self.phase(),
                    transition,
                });
            }
        };
        self.owner = next;
        Ok(())
    }
}

impl ReleaseReason {
    fn status(self) -> SessionStatus {
        match self {
            Self::Local | Self::AcquireBarrierTimeout => SessionStatus::LocalInUse,
            Self::Logout | Self::LivenessTimeout | Self::IdleTimeout | Self::BackgroundExpired => {
                SessionStatus::Expired
            }
            Self::Superseded => SessionStatus::Superseded,
        }
    }
}

#[derive(Clone, Debug)]
struct OperationState {
    description: String,
    started: bool,
    cancel: RemoteOperationCancelSource,
}

#[derive(Clone, Debug)]
struct RemoteOperationCancelSource {
    flag: Arc<AtomicBool>,
    wake_tx: crossbeam_channel::Sender<()>,
}

impl RemoteOperationCancelSource {
    fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
        let _ = self.wake_tx.try_send(());
    }
}

/// Operation cancellation with both a cheap polling predicate and an immediate blocking wake.
#[derive(Clone, Debug)]
pub(crate) struct RemoteOperationCancellation {
    flag: Arc<AtomicBool>,
    wake_rx: crossbeam_channel::Receiver<()>,
}

impl RemoteOperationCancellation {
    #[cfg(test)]
    pub(crate) fn for_test() -> (Self, crossbeam_channel::Sender<()>) {
        let (wake_tx, wake_rx) = crossbeam_channel::bounded(1);
        (
            Self {
                flag: Arc::new(AtomicBool::new(false)),
                wake_rx,
            },
            wake_tx,
        )
    }

    pub(crate) fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    pub(crate) fn wake_receiver(&self) -> crossbeam_channel::Receiver<()> {
        self.wake_rx.clone()
    }
}

#[derive(Clone, Debug)]
struct ActiveSession {
    client_id: String,
    session_id: String,
    peer: SessionPeerInfo,
    connected_unix_ms: u64,
    pub(crate) connected_at: Duration,
    last_ping: Duration,
    last_activity: Duration,
    presence: RemoteClientPresence,
    media_playing: bool,
    streaming: Option<StreamingRegistration>,
    streaming_workers: BTreeMap<u64, Arc<AtomicBool>>,
    request_count: u64,
    completed_count: u64,
    failed_count: u64,
    operations: BTreeMap<u64, OperationState>,
}

#[derive(Clone, Debug)]
struct StreamingRegistration {
    id: u64,
    playing: bool,
}

impl ActiveSession {
    fn cancel_streaming(&mut self) {
        for cancel in self.streaming_workers.values() {
            cancel.store(true, Ordering::Release);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemoteStreamingControlError {
    SessionMissing,
    SessionGenerationMismatch,
    RegistrationMissing,
    RegistrationMismatch,
}

impl RemoteStreamingControlError {
    pub(crate) fn is_session_mismatch(self) -> bool {
        matches!(self, Self::SessionMissing | Self::SessionGenerationMismatch)
    }
}

#[derive(Debug)]
struct SessionStateMachine {
    raw_prefetch: Weak<super::raw_prefetch::RemoteRawPrefetchRegistry>,
    lifecycle: RemoteControlLifecycle,
    active: Option<ActiveSession>,
    last_owner: Option<String>,
    last_release_reason: Option<ReleaseReason>,
    generation: u64,
    next_operation: u64,
    next_streaming_registration: u64,
    next_local_modal_lease: u64,
    acquisition_sequence: u64,
    #[cfg(windows)]
    gui_gate: Option<Weak<crate::effetune::gui_gate::GuiGate>>,
    control_return_sequence: u64,
    drain_reason: Option<ReleaseReason>,
    drain_started_at: Option<Duration>,
    next_drain_log_at: Duration,
    app_drain_complete: bool,
    /// Process-final absorbing gate. Once set, no later acquire may create an
    /// owner after the App has relinquished its UI resources.
    app_retired: bool,
}

impl Default for SessionStateMachine {
    fn default() -> Self {
        Self {
            raw_prefetch: Weak::new(),
            lifecycle: RemoteControlLifecycle::default(),
            active: None,
            last_owner: None,
            last_release_reason: None,
            generation: 0,
            next_operation: 1,
            next_streaming_registration: 1,
            next_local_modal_lease: 1,
            acquisition_sequence: 0,
            #[cfg(windows)]
            gui_gate: None,
            control_return_sequence: 0,
            drain_reason: None,
            drain_started_at: None,
            next_drain_log_at: Duration::from_secs(3),
            app_drain_complete: false,
            app_retired: false,
        }
    }
}

impl SessionStateMachine {
    fn transition_lifecycle(
        &mut self,
        transition: RemoteControlTransition,
    ) -> Result<(), RemoteControlTransitionError> {
        self.lifecycle.transition(transition)?;
        if transition == RemoteControlTransition::BeginAcquire {
            self.acquisition_sequence = self.acquisition_sequence.wrapping_add(1);
        }
        #[cfg(windows)]
        if let Some(gate) = self.gui_gate.as_ref().and_then(Weak::upgrade) {
            gate.publish_remote_with_revision(
                Some(self.acquisition_sequence),
                self.lifecycle.phase().blocks_local_control(),
                transition == RemoteControlTransition::BeginAcquire,
            );
        }
        Ok(())
    }

    fn acquire(
        &mut self,
        now: Duration,
        connected_unix_ms: u64,
        request: SessionAcquireRequest,
    ) -> SessionResponse {
        if self.app_retired {
            return session_closing_response();
        }
        if let RemoteControlOwner::LocalModal { notice, .. } = self.lifecycle.owner {
            return status_response(SessionStatus::LocalInUse, notice);
        }
        match self.lifecycle.phase() {
            // The previous owner's resources still belong to that drain. A new acquire is a
            // waiter, not a second BeginDrain transition, and must not replace its reason.
            RemoteControlPhase::DrainingRemote => return session_closing_response(),
            RemoteControlPhase::AcquiringRemote | RemoteControlPhase::RemoteActive => {
                self.begin_drain(ReleaseReason::Superseded, now);
                return session_closing_response();
            }
            RemoteControlPhase::Local => {}
        }
        if self.active.is_some() {
            crate::logger::log(
                "remote_ipc: lifecycle invariant violation: local phase has active session payload"
                    .to_owned(),
            );
            return session_closing_response();
        }
        if self
            .transition_lifecycle(RemoteControlTransition::BeginAcquire)
            .is_err()
        {
            return session_closing_response();
        }
        self.generation = self.generation.wrapping_add(1);
        self.last_owner = Some(request.client_id.clone());
        self.last_release_reason = None;
        self.drain_reason = None;
        self.drain_started_at = None;
        self.next_drain_log_at = Duration::from_secs(3);
        self.app_drain_complete = false;
        self.active = Some(ActiveSession {
            client_id: request.client_id,
            session_id: new_session_id(),
            peer: request.peer,
            connected_unix_ms,
            connected_at: now,
            last_ping: now,
            last_activity: now,
            presence: RemoteClientPresence::Foreground,
            media_playing: false,
            streaming: None,
            streaming_workers: BTreeMap::new(),
            request_count: 0,
            completed_count: 0,
            failed_count: 0,
            operations: BTreeMap::new(),
        });
        if let Some(registry) = self.raw_prefetch.upgrade() {
            registry.acquire(
                &self
                    .active
                    .as_ref()
                    .expect("acquired session exists")
                    .session_id,
            );
        }
        SessionResponse::active(
            self.active
                .as_ref()
                .expect("active session was just installed")
                .session_id
                .clone(),
        )
    }

    fn finish_acquire(&mut self, generation: u64) -> bool {
        generation == self.generation
            && self.active.is_some()
            && self
                .transition_lifecycle(RemoteControlTransition::FinishAcquire)
                .is_ok()
    }

    fn abort_acquire_barrier(&mut self, generation: u64, now: Duration) -> bool {
        if generation != self.generation
            || self.lifecycle.phase() != RemoteControlPhase::AcquiringRemote
        {
            return false;
        }
        self.begin_drain(ReleaseReason::AcquireBarrierTimeout, now)
    }

    fn ping(&mut self, now: Duration, request: &SessionPingRequest) -> SessionResponse {
        self.expire(now);
        let Some(active) = self.active.as_ref() else {
            return self.inactive_response(&request.owner.client_id);
        };
        if active.client_id != request.owner.client_id
            || active.session_id != request.owner.session_id
        {
            return status_response(
                SessionStatus::Superseded,
                "この接続の操作権は無効です。再接続してください。",
            );
        }
        if self.lifecycle.phase() == RemoteControlPhase::DrainingRemote {
            return self.draining_owner_response();
        }
        let active = self
            .active
            .as_mut()
            .expect("active session was just checked");
        active.last_ping = now;
        active.presence = RemoteClientPresence::Foreground;
        active.media_playing = request.media_playing;
        if request.user_active {
            active.last_activity = now;
        }
        SessionResponse::active(active.session_id.clone())
    }

    fn logout(&mut self, now: Duration, owner: &RemoteSessionIdentity) -> SessionResponse {
        self.expire(now);
        let Some(active) = self.active.as_ref() else {
            return self.inactive_response(&owner.client_id);
        };
        if active.client_id != owner.client_id || active.session_id != owner.session_id {
            return status_response(
                SessionStatus::Superseded,
                "この接続の操作権は無効です。再接続してください。",
            );
        }
        if self.lifecycle.phase() != RemoteControlPhase::DrainingRemote {
            self.begin_drain(ReleaseReason::Logout, now);
        }
        self.draining_owner_response()
    }

    fn note_long_job_client_seen(&mut self, now: Duration, owner: &RemoteSessionIdentity) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        if active.client_id != owner.client_id
            || active.session_id != owner.session_id
            || self.lifecycle.phase() == RemoteControlPhase::DrainingRemote
        {
            return false;
        }
        active.last_ping = now;
        active.last_activity = now;
        active.presence = RemoteClientPresence::Foreground;
        true
    }

    fn begin_operation(
        &mut self,
        now: Duration,
        owner: &RemoteSessionIdentity,
        description: String,
    ) -> Result<(u64, u64, RemoteOperationCancellation), SessionResponse> {
        self.expire(now);
        let Some(active) = self.active.as_ref() else {
            return Err(self.inactive_response(&owner.client_id));
        };
        if active.client_id != owner.client_id || active.session_id != owner.session_id {
            return Err(status_response(
                SessionStatus::Superseded,
                "この接続の操作権は無効です。再接続してください。",
            ));
        }
        if self.lifecycle.phase() == RemoteControlPhase::DrainingRemote {
            return Err(self.draining_owner_response());
        }
        let active = self
            .active
            .as_mut()
            .expect("active session was just checked");
        active.last_ping = now;
        active.last_activity = now;
        active.presence = RemoteClientPresence::Foreground;
        active.request_count = active.request_count.saturating_add(1);
        let token = self.next_operation;
        self.next_operation = self.next_operation.wrapping_add(1).max(1);
        let flag = Arc::new(AtomicBool::new(false));
        let (wake_tx, wake_rx) = crossbeam_channel::bounded(1);
        let cancel = RemoteOperationCancelSource {
            flag: Arc::clone(&flag),
            wake_tx,
        };
        active.operations.insert(
            token,
            OperationState {
                description,
                started: false,
                cancel: cancel.clone(),
            },
        );
        Ok((
            self.generation,
            token,
            RemoteOperationCancellation { flag, wake_rx },
        ))
    }

    fn streaming_owner(
        &mut self,
        now: Duration,
        owner: &RemoteSessionIdentity,
    ) -> Result<u64, SessionResponse> {
        self.expire(now);
        let Some(active) = self.active.as_ref() else {
            return Err(self.inactive_response(&owner.client_id));
        };
        if active.client_id != owner.client_id || active.session_id != owner.session_id {
            return Err(status_response(
                SessionStatus::Superseded,
                "この接続の操作権は無効です。再接続してください。",
            ));
        }
        if !self.lifecycle.phase().accepts_remote_work() {
            return Err(self.draining_owner_response());
        }
        let active = self
            .active
            .as_mut()
            .expect("active session was just checked");
        active.last_ping = now;
        active.last_activity = now;
        Ok(self.generation)
    }

    fn register_streaming(
        &mut self,
        now: Duration,
        generation: u64,
        client_id: &str,
        cancel: Arc<AtomicBool>,
    ) -> Result<u64, SessionResponse> {
        self.expire(now);
        if !self.lifecycle.phase().accepts_remote_work() {
            return Err(self.draining_owner_response());
        }
        let Some(active) = self.active.as_mut() else {
            return Err(self.inactive_response(client_id));
        };
        if self.generation != generation || active.client_id != client_id {
            return Err(status_response(
                SessionStatus::Superseded,
                "別のリモート接続が操作権を取得しました。",
            ));
        }
        active.cancel_streaming();
        let id = self.next_streaming_registration;
        self.next_streaming_registration = self.next_streaming_registration.wrapping_add(1).max(1);
        active.streaming = Some(StreamingRegistration { id, playing: true });
        active.streaming_workers.insert(id, cancel);
        active.last_ping = now;
        active.last_activity = now;
        Ok(id)
    }

    fn set_streaming_playing(
        &mut self,
        generation: u64,
        registration_id: u64,
        playing: bool,
    ) -> Result<(), RemoteStreamingControlError> {
        let Some(active) = self.active.as_mut() else {
            return Err(RemoteStreamingControlError::SessionMissing);
        };
        if self.generation != generation {
            return Err(RemoteStreamingControlError::SessionGenerationMismatch);
        }
        let Some(streaming) = active.streaming.as_mut() else {
            return Err(RemoteStreamingControlError::RegistrationMissing);
        };
        if streaming.id != registration_id {
            return Err(RemoteStreamingControlError::RegistrationMismatch);
        }
        streaming.playing = playing;
        Ok(())
    }

    fn note_segment_fetch(&mut self, now: Duration, generation: u64, registration_id: u64) -> bool {
        let Some(active) = self
            .active
            .as_mut()
            .filter(|_| self.generation == generation)
        else {
            return false;
        };
        if !active
            .streaming
            .as_ref()
            .is_some_and(|streaming| streaming.id == registration_id)
        {
            return false;
        }
        active.last_ping = now;
        true
    }

    fn unregister_streaming(&mut self, generation: u64, registration_id: u64) -> bool {
        let Some(active) = self
            .active
            .as_mut()
            .filter(|_| self.generation == generation)
        else {
            return false;
        };
        if active
            .streaming
            .as_ref()
            .is_some_and(|streaming| streaming.id == registration_id)
        {
            active.streaming = None;
            return self.try_finish_drain();
        }
        false
    }

    fn finish_streaming_worker(&mut self, generation: u64, registration_id: u64) -> bool {
        let Some(active) = self
            .active
            .as_mut()
            .filter(|_| self.generation == generation)
        else {
            return false;
        };
        active.streaming_workers.remove(&registration_id);
        self.try_finish_drain()
    }

    fn start_operation(&mut self, generation: u64, token: u64) -> bool {
        if self.lifecycle.phase().accepts_remote_work()
            && generation == self.generation
            && let Some(operation) = self
                .active
                .as_mut()
                .and_then(|active| active.operations.get_mut(&token))
        {
            operation.started = true;
            return true;
        }
        false
    }

    fn finish_operation(&mut self, generation: u64, token: u64, success: bool) -> bool {
        if generation != self.generation {
            return false;
        }
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        if active.operations.remove(&token).is_none() {
            return false;
        }
        if success {
            active.completed_count = active.completed_count.saturating_add(1);
        } else {
            active.failed_count = active.failed_count.saturating_add(1);
        }
        self.try_finish_drain()
    }

    #[cfg(test)]
    fn local_disconnect(&mut self) {
        let now = self
            .active
            .as_ref()
            .map_or(Duration::ZERO, |active| active.last_ping);
        self.begin_drain(ReleaseReason::Local, now);
    }

    fn expire(&mut self, now: Duration) -> Option<ReleaseReason> {
        self.expire_with_long_jobs(now, false)
    }

    fn expire_with_long_jobs(
        &mut self,
        now: Duration,
        has_nonterminal_long_job: bool,
    ) -> Option<ReleaseReason> {
        let reason = self.active.as_ref().and_then(|active| {
            if now.saturating_sub(active.last_ping) >= LIVENESS_TIMEOUT {
                if has_nonterminal_long_job {
                    if now.saturating_sub(active.last_activity) >= IDLE_TIMEOUT {
                        Some(ReleaseReason::BackgroundExpired)
                    } else {
                        None
                    }
                } else {
                    Some(ReleaseReason::LivenessTimeout)
                }
            } else if !active.media_playing
                && !active
                    .streaming
                    .as_ref()
                    .is_some_and(|streaming| streaming.playing)
                && now.saturating_sub(active.last_activity) >= IDLE_TIMEOUT
            {
                Some(if has_nonterminal_long_job {
                    ReleaseReason::BackgroundExpired
                } else {
                    ReleaseReason::IdleTimeout
                })
            } else {
                None
            }
        });
        if reason.is_none()
            && has_nonterminal_long_job
            && let Some(active) = self.active.as_mut()
            && now.saturating_sub(active.last_ping) >= LIVENESS_TIMEOUT
            && matches!(active.presence, RemoteClientPresence::Foreground)
        {
            active.presence = RemoteClientPresence::Detached { since: now };
        }
        if let Some(reason) = reason {
            self.begin_drain(reason, now);
        }
        reason
    }

    fn begin_drain(&mut self, reason: ReleaseReason, now: Duration) -> bool {
        if self
            .transition_lifecycle(RemoteControlTransition::BeginDrain)
            .is_err()
        {
            return false;
        }
        if let Some(registry) = self.raw_prefetch.upgrade() {
            registry.terminate();
        }
        self.drain_reason = Some(reason);
        self.drain_started_at = Some(now);
        self.next_drain_log_at = Duration::from_secs(3);
        self.app_drain_complete = false;
        if let Some(active) = self.active.as_mut() {
            active.cancel_streaming();
            for operation in active.operations.values() {
                operation.cancel.cancel();
            }
        }
        true
    }

    fn retire_app(&mut self, now: Duration) -> bool {
        let newly_retired = !self.app_retired;
        self.app_retired = true;
        if matches!(
            self.lifecycle.phase(),
            RemoteControlPhase::AcquiringRemote | RemoteControlPhase::RemoteActive
        ) {
            self.begin_drain(ReleaseReason::Local, now);
        }
        newly_retired
    }

    fn drain_wait_diagnostic(
        &mut self,
        now: Duration,
    ) -> Option<(ReleaseReason, Duration, bool, usize, usize, usize)> {
        if self.lifecycle.phase() != RemoteControlPhase::DrainingRemote {
            return None;
        }
        let elapsed = now.saturating_sub(self.drain_started_at?);
        if elapsed < self.next_drain_log_at {
            return None;
        }
        self.next_drain_log_at = elapsed.saturating_add(Duration::from_secs(10));
        let active = self.active.as_ref();
        Some((
            self.drain_reason?,
            elapsed,
            self.app_drain_complete,
            active.map_or(0, |active| active.operations.len()),
            active.map_or(0, |active| {
                active.operations.values().filter(|op| op.started).count()
            }),
            active.map_or(0, |active| active.streaming_workers.len()),
        ))
    }

    fn complete_app_drain(&mut self, generation: u64) -> bool {
        if generation != self.generation
            || self.lifecycle.phase() != RemoteControlPhase::DrainingRemote
        {
            return false;
        }
        self.app_drain_complete = true;
        self.try_finish_drain()
    }

    fn try_finish_drain(&mut self) -> bool {
        if self.lifecycle.phase() != RemoteControlPhase::DrainingRemote
            || !self.app_drain_complete
            || self.active.as_ref().is_some_and(|active| {
                !active.operations.is_empty() || !active.streaming_workers.is_empty()
            })
        {
            return false;
        }
        let reason = self.drain_reason.unwrap_or(ReleaseReason::Local);
        match self.release(reason) {
            Ok(()) => true,
            Err(error) => {
                crate::logger::log(format!(
                    "remote_ipc: lifecycle invariant violation: transition={:?} phase={:?}",
                    error.transition, error.phase
                ));
                false
            }
        }
    }

    fn release(&mut self, reason: ReleaseReason) -> Result<(), RemoteControlTransitionError> {
        // Final release is owned by the typed phase transition. `active` is session payload,
        // not a sentinel for whether control may return to the PC.
        self.transition_lifecycle(RemoteControlTransition::FinishDrain)?;

        if let Some(mut active) = self.active.take() {
            active.cancel_streaming();
            self.last_owner = Some(active.client_id);
        } else {
            crate::logger::log(
                "remote_ipc: lifecycle invariant violation: final drain has no active session payload"
                    .to_owned(),
            );
        }
        self.last_release_reason = Some(reason);
        self.drain_reason = None;
        self.drain_started_at = None;
        self.next_drain_log_at = Duration::from_secs(3);
        self.app_drain_complete = false;
        self.generation = self.generation.wrapping_add(1);
        self.control_return_sequence = self.control_return_sequence.wrapping_add(1);
        Ok(())
    }

    fn inactive_response(&self, client_id: &str) -> SessionResponse {
        if self.last_owner.as_deref() == Some(client_id)
            && let Some(reason) = self.last_release_reason
        {
            return status_response(reason.status(), release_message(reason));
        }
        status_response(
            SessionStatus::NotAcquired,
            "リモートセッションを取得してください。",
        )
    }

    fn draining_owner_response(&self) -> SessionResponse {
        let reason = self.drain_reason.unwrap_or(ReleaseReason::Local);
        status_response(reason.status(), release_message(reason))
    }

    fn snapshot(&self) -> SessionSnapshot {
        let active = self.active.as_ref().map(|active| ActiveSessionSnapshot {
            peer: active.peer.clone(),
            connected_unix_ms: active.connected_unix_ms,
            elapsed: active.connected_at,
            request_count: active.request_count,
            completed_count: active.completed_count,
            failed_count: active.failed_count,
            queued_count: active
                .operations
                .values()
                .filter(|operation| !operation.started)
                .count(),
            running_count: active
                .operations
                .values()
                .filter(|operation| operation.started)
                .count(),
            current_operation: active
                .operations
                .iter()
                .rev()
                .find(|(_, operation)| operation.started)
                .or_else(|| active.operations.iter().rev().next())
                .map(|(_, operation)| operation.description.clone()),
            streaming: active.streaming.is_some(),
            streaming_playing: active
                .streaming
                .as_ref()
                .is_some_and(|streaming| streaming.playing),
        });
        SessionSnapshot {
            phase: self.lifecycle.phase(),
            generation: self.generation,
            active,
            acquisition_sequence: self.acquisition_sequence,
            control_return_sequence: self.control_return_sequence,
            remote_web_connected: false,
            remote_web: None,
        }
    }
}

fn status_response(status: SessionStatus, message: impl Into<String>) -> SessionResponse {
    SessionResponse {
        status,
        message: message.into(),
        session_id: None,
    }
}

fn new_session_id() -> String {
    Uuid::new_v4().simple().to_string()
}

fn session_closing_response() -> SessionResponse {
    status_response(
        SessionStatus::LocalInUse,
        "リモートセッションを安全に終了しています。完了後に再接続してください。",
    )
}

fn release_message(reason: ReleaseReason) -> &'static str {
    match reason {
        ReleaseReason::Local => "本体で切断されました。再接続してください。",
        ReleaseReason::Logout => "この端末からログアウトしました。",
        ReleaseReason::AcquireBarrierTimeout => {
            "本体の処理を安全に停止できなかったため接続を中止しました。処理の終了後に再接続してください。"
        }
        ReleaseReason::LivenessTimeout => "接続の生存確認が途絶えました。再接続してください。",
        ReleaseReason::IdleTimeout => "放置時間を超えたため切断されました。再接続してください。",
        ReleaseReason::BackgroundExpired => {
            "バックグラウンド保持時間を超えたため切断されました。再接続してください。"
        }
        ReleaseReason::Superseded => "別の端末で使用中です。再接続してください。",
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveSessionSnapshot {
    pub(crate) peer: SessionPeerInfo,
    pub(crate) connected_unix_ms: u64,
    pub(crate) elapsed: Duration,
    pub(crate) request_count: u64,
    pub(crate) completed_count: u64,
    pub(crate) failed_count: u64,
    pub(crate) queued_count: usize,
    pub(crate) running_count: usize,
    pub(crate) current_operation: Option<String>,
    #[allow(dead_code)] // Increment 6 VideoStreamState exposes these remote-owner facts.
    pub(crate) streaming: bool,
    #[allow(dead_code)] // Increment 6 VideoStreamState exposes these remote-owner facts.
    pub(crate) streaming_playing: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct SessionSnapshot {
    pub(crate) phase: RemoteControlPhase,
    pub(crate) generation: u64,
    pub(crate) active: Option<ActiveSessionSnapshot>,
    pub(crate) acquisition_sequence: u64,
    pub(crate) control_return_sequence: u64,
    pub(crate) remote_web_connected: bool,
    pub(crate) remote_web: Option<RemoteWebConnectionInfo>,
}

pub(crate) enum UiWriteOutcome {
    Write(RemoteWriteResponse),
    Session(SessionResponse),
}

pub(crate) struct VideoStreamPlaybackState {
    duration_secs: AtomicU64,
    volume: AtomicU64,
    play_intent: AtomicBool,
}

impl VideoStreamPlaybackState {
    pub(crate) fn new(duration_secs: f64, volume: f64, play_intent: bool) -> Self {
        Self {
            duration_secs: AtomicU64::new(duration_secs.to_bits()),
            volume: AtomicU64::new(volume.to_bits()),
            play_intent: AtomicBool::new(play_intent),
        }
    }

    pub(crate) fn update(&self, duration_secs: f64, volume: f64, play_intent: bool) {
        self.duration_secs
            .store(duration_secs.to_bits(), Ordering::Release);
        self.volume.store(volume.to_bits(), Ordering::Release);
        self.play_intent.store(play_intent, Ordering::Release);
    }

    pub(crate) fn set_play_intent(&self, play_intent: bool) {
        self.play_intent.store(play_intent, Ordering::Release);
    }

    pub(crate) fn set_volume(&self, volume: f64) {
        self.volume.store(volume.to_bits(), Ordering::Release);
    }

    pub(crate) fn snapshot(&self) -> VideoStreamPlaybackSnapshot {
        VideoStreamPlaybackSnapshot {
            duration_secs: f64::from_bits(self.duration_secs.load(Ordering::Acquire)),
            volume: f64::from_bits(self.volume.load(Ordering::Acquire)),
            play_intent: self.play_intent.load(Ordering::Acquire),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VideoStreamPlaybackSnapshot {
    pub(crate) duration_secs: f64,
    pub(crate) volume: f64,
    pub(crate) play_intent: bool,
}

#[derive(Clone)]
pub(crate) struct PublishedVideoStream {
    pub(crate) session: StreamingSessionId,
    pub(crate) generation: StreamingGenerationAccess,
    pub(crate) audio_tracks: Arc<Vec<mimageviewer_ipc::RemoteAudioTrack>>,
    pub(crate) playback: Arc<VideoStreamPlaybackState>,
    pub(crate) buffer_target_secs: f64,
    pub(crate) end_behavior: mimageviewer_ipc::VideoStreamEndBehavior,
    pub(crate) jump_catalog: Arc<super::video_jump::VideoJumpCatalogSource>,
}

impl PublishedVideoStream {
    pub(crate) fn generation_id(&self) -> StreamingGeneration {
        self.generation.generation()
    }
}

#[derive(Clone)]
pub(crate) enum VideoStreamUiRequest {
    Start {
        owner: RemoteSessionIdentity,
        path: PathBuf,
        quality: VideoStreamQuality,
        audio_track: Option<usize>,
        budget: VideoStreamStartBudget,
    },
    Control {
        session: u64,
        action: VideoStreamControlAction,
    },
    Seek {
        session: u64,
        position_secs: f64,
    },
    Thumbnail {
        session: u64,
        position_secs: Option<f64>,
        bar_width_px: Option<f64>,
    },
    Stop {
        session: u64,
    },
}

impl VideoStreamUiRequest {
    #[cfg(test)]
    pub(crate) fn start_for_test(
        owner: RemoteSessionIdentity,
        path: PathBuf,
        quality: VideoStreamQuality,
    ) -> Self {
        Self::Start {
            owner,
            path,
            quality,
            audio_track: None,
            budget: VideoStreamStartBudget::from_enqueued_at(Instant::now()),
        }
    }
}

pub(crate) enum VideoStreamUiOutcome {
    Started(PublishedVideoStream),
    Controlled(SessionResponse),
    Seeked(StreamingGeneration),
    ThumbnailPending,
    ThumbnailReady(crate::video::thumbnail::Thumbnail),
    ThumbnailCleared,
    Stopped,
    Error(VideoStreamError),
}

#[derive(Clone, Debug)]
pub(crate) struct ValidatedRemoteResume {
    pub(super) key: crate::book_resume_key::BookResumeKey,
    pub(super) identity: crate::book_resume_db::PageIdentity,
    pub(super) raw_index: usize,
    pub(super) meter: Option<crate::book_resume_db::ReadingMeterValue>,
}

#[derive(Clone, Debug)]
pub(crate) struct ValidatedRemoteReadingProgress {
    pub(super) resume: Option<ValidatedRemoteResume>,
    pub(super) history_has_position: bool,
}

pub(crate) enum RemoteWritePayload {
    Request(RemoteWriteRequest),
    ReadingSettings {
        request: RemoteWriteRequest,
        is_directory: bool,
        spread_defaults: Option<(
            crate::settings::SpreadMode,
            crate::settings::ReadingFlow,
            crate::settings::ReadingDirection,
        )>,
    },
    ReadingProgress {
        request: RemoteWriteRequest,
        validated: ValidatedRemoteReadingProgress,
    },
}

impl RemoteWritePayload {
    pub(crate) fn request(&self) -> &RemoteWriteRequest {
        match self {
            Self::Request(request)
            | Self::ReadingSettings { request, .. }
            | Self::ReadingProgress { request, .. } => request,
        }
    }
    pub(crate) fn reading_target_is_directory(&self) -> bool {
        matches!(
            self,
            Self::ReadingSettings {
                is_directory: true,
                ..
            }
        )
    }
    pub(crate) fn spread_defaults(
        &self,
    ) -> Option<(
        crate::settings::SpreadMode,
        crate::settings::ReadingFlow,
        crate::settings::ReadingDirection,
    )> {
        match self {
            Self::ReadingSettings {
                spread_defaults, ..
            } => *spread_defaults,
            _ => None,
        }
    }
    pub(crate) fn reading_progress(&self) -> Option<&ValidatedRemoteReadingProgress> {
        match self {
            Self::ReadingProgress { validated, .. } => Some(validated),
            _ => None,
        }
    }
}

struct QueuedRemoteWrite {
    request: RemoteWritePayload,
    composition_admission: crate::book_composition::CompositionWriteAdmission,
    operation: SessionOperation,
    reply: mpsc::SyncSender<UiWriteOutcome>,
    dispatch: Arc<UiRequestDispatch>,
}

struct QueuedBookResumeRead {
    key: crate::book_resume_key::BookResumeKey,
    reply: mpsc::SyncSender<Option<crate::book_resume_db::ReadingPosition>>,
    dispatch: Arc<UiRequestDispatch>,
}

struct QueuedVideoStreamUiRequest {
    request: VideoStreamUiRequest,
    operation: SessionOperation,
    reply: mpsc::SyncSender<VideoStreamUiOutcome>,
    dispatch: Arc<UiRequestDispatch>,
}

enum QueuedRemoteUiRequest {
    Write(QueuedRemoteWrite),
    BookResumeRead(QueuedBookResumeRead),
    VideoStream(QueuedVideoStreamUiRequest),
}

pub(crate) struct ClaimedRemoteWrite {
    request: RemoteWritePayload,
    composition_admission: crate::book_composition::CompositionWriteAdmission,
    operation: SessionOperation,
    reply: mpsc::SyncSender<UiWriteOutcome>,
}

pub(crate) struct ClaimedBookResumeRead {
    key: crate::book_resume_key::BookResumeKey,
    reply: mpsc::SyncSender<Option<crate::book_resume_db::ReadingPosition>>,
}

pub(crate) struct ClaimedVideoStreamUiRequest {
    request: VideoStreamUiRequest,
    operation: SessionOperation,
    reply: mpsc::SyncSender<VideoStreamUiOutcome>,
}

pub(crate) enum ClaimedRemoteUiRequest {
    Write(ClaimedRemoteWrite),
    BookResumeRead(ClaimedBookResumeRead),
    VideoStream(ClaimedVideoStreamUiRequest),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UiReadError {
    Busy,
    Timeout,
    Stopped,
}

/// App が所有し、remote worker へ許可した AI 資源だけを公開する bridge。
#[derive(Clone)]
pub(crate) struct RemoteAiExecutionBridge {
    pub(crate) manga_source: crate::mangajanai_addon::SnapshotSource,
    pub(crate) selection_owner: crate::ai::upscale_slots::UpscaleSelectionOwner,
    runtime: Arc<crate::ai::runtime::AiRuntimeInitOwner>,
    manager: Arc<crate::ai::model_manager::ModelManager>,
    background_mode: Arc<AtomicU8>,
}

pub(crate) struct RemoteAiResources {
    pub(crate) runtime: Arc<crate::ai::runtime::AiRuntime>,
    pub(crate) manager: Arc<crate::ai::model_manager::ModelManager>,
    pub(crate) background_mode: u8,
    // Keep the whole resource bundle alive through inference/materialization;
    // moving out only its manager/runtime would shorten diagnostic activity.
    _activity: Option<crate::previous_run_diagnostics::checkpoint::ActivityLease>,
}

impl RemoteAiExecutionBridge {
    #[cfg(test)]
    pub(crate) fn new(
        runtime: Arc<crate::ai::runtime::AiRuntimeInitOwner>,
        manager: Arc<crate::ai::model_manager::ModelManager>,
        background_mode: u8,
        manga_source: crate::mangajanai_addon::SnapshotSource,
    ) -> Self {
        Self::new_with_selection(
            runtime,
            manager,
            background_mode,
            manga_source,
            crate::ai::upscale_slots::UpscaleSelectionOwner::default(),
        )
    }

    pub(crate) fn new_with_selection(
        runtime: Arc<crate::ai::runtime::AiRuntimeInitOwner>,
        manager: Arc<crate::ai::model_manager::ModelManager>,
        background_mode: u8,
        manga_source: crate::mangajanai_addon::SnapshotSource,
        selection_owner: crate::ai::upscale_slots::UpscaleSelectionOwner,
    ) -> Self {
        Self {
            manga_source,
            selection_owner,
            runtime,
            manager,
            background_mode: Arc::new(AtomicU8::new(background_mode.min(2))),
        }
    }

    pub(crate) fn background_mode(&self) -> u8 {
        self.background_mode.load(Ordering::Acquire)
    }

    pub(crate) fn set_background_mode(&self, mode: u8) {
        self.background_mode.store(mode.min(2), Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn ready_runtime(&self) -> Option<Arc<crate::ai::runtime::AiRuntime>> {
        self.runtime.ready_runtime()
    }

    pub(crate) fn resources_for_remote(&self, cancel: &AtomicBool) -> Option<RemoteAiResources> {
        self.resources_for_remote_inner(cancel)
    }

    pub(crate) fn diagnostic_activity(
        &self,
    ) -> Option<crate::previous_run_diagnostics::checkpoint::ActivityLease> {
        self.runtime.diagnostic_activity()
    }
}

impl RemoteAiExecutionBridge {
    fn resources_for_remote_inner(&self, cancel: &AtomicBool) -> Option<RemoteAiResources> {
        let activity = self.runtime.diagnostic_activity();
        match self
            .runtime
            .wait_terminal_while(|| !cancel.load(Ordering::Acquire))
        {
            crate::ai::runtime::AiRuntimeInitWait::Ready(runtime) => Some(RemoteAiResources {
                runtime,
                manager: Arc::clone(&self.manager),
                background_mode: self.background_mode.load(Ordering::Acquire),
                _activity: activity,
            }),
            crate::ai::runtime::AiRuntimeInitWait::Failed(error) => {
                crate::logger::log(format!(
                    "remote_ipc: shared AI runtime init failed; using diffusion fallback: {error}"
                ));
                None
            }
            crate::ai::runtime::AiRuntimeInitWait::Cancelled => None,
        }
    }
}

/// Sole release authority for one admitted local modal. It is never cloned into a
/// worker or sibling viewer; dropping the App request immediately restores admission.
#[derive(Debug)]
pub(crate) struct LocalModalLease {
    state: Weak<Mutex<SessionStateMachine>>,
    lease_id: u64,
}

impl Drop for LocalModalLease {
    fn drop(&mut self) {
        if let Some(state) = self.state.upgrade() {
            state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .lifecycle
                .end_local_modal(self.lease_id);
        }
    }
}

#[derive(Clone)]
pub(crate) struct SessionHandle {
    inner: Arc<Mutex<SessionStateMachine>>,
    origin: Instant,
    repaint: Arc<Mutex<Option<egui::Context>>>,
    remote_web_connections: Arc<Mutex<BTreeMap<u64, Option<RemoteWebConnectionInfo>>>>,
    ui_request_tx: mpsc::SyncSender<QueuedRemoteUiRequest>,
    ui_request_rx: Arc<Mutex<mpsc::Receiver<QueuedRemoteUiRequest>>>,
    ui_request_admission: Arc<Mutex<UiRequestAdmission>>,
    published_video_stream: Arc<Mutex<Option<PublishedVideoStream>>>,
    phase_wake: Arc<(Mutex<u64>, Condvar)>,
    ai_bridge: Arc<Mutex<Option<RemoteAiExecutionBridge>>>,
    ai_jobs: Arc<Mutex<Weak<super::ai_job::RemoteAiJobRegistry>>>,
    archive_jobs: Arc<Mutex<Weak<super::archive_job::RemoteArchiveJobRegistry>>>,
    page_jobs: Arc<Mutex<Weak<super::page_jobs::PageJobRegistry>>>,
    archive_cache_db: Arc<Mutex<Option<Arc<crate::archive_cache::ArchiveCacheDb>>>>,
    spread_shift_service: Arc<Mutex<Option<crate::spread_shift::SpreadShiftService>>>,
    book_composition_service: Arc<Mutex<Option<crate::book_composition::BookCompositionService>>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct UiRequestAdmission {
    /// `Some` only while the matching Remote owner may enqueue App-owned work.
    /// The mutex stays held through the non-blocking send so closing admission
    /// and draining the receiver form one linearized boundary.
    open_generation: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UiRequestEnqueueError {
    Closed,
    Full,
    Disconnected,
}

impl ClaimedRemoteWrite {
    pub(crate) fn reading_target_is_directory(&self) -> bool {
        self.request.reading_target_is_directory()
    }
    pub(crate) fn spread_defaults(
        &self,
    ) -> Option<(
        crate::settings::SpreadMode,
        crate::settings::ReadingFlow,
        crate::settings::ReadingDirection,
    )> {
        self.request.spread_defaults()
    }
    pub(crate) fn composition_admission(
        &self,
    ) -> &crate::book_composition::CompositionWriteAdmission {
        &self.composition_admission
    }
    pub(crate) fn request(&self) -> &RemoteWriteRequest {
        self.request.request()
    }
    pub(crate) fn reading_progress(&self) -> Option<&ValidatedRemoteReadingProgress> {
        self.request.reading_progress()
    }

    pub(crate) fn generation(&self) -> u64 {
        self.operation.generation()
    }

    pub(crate) fn ownership_response(&self) -> SessionResponse {
        self.operation.ownership_response()
    }

    pub(crate) fn complete(self, outcome: UiWriteOutcome) {
        let success = matches!(
            outcome,
            UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
        );
        self.operation.finish(success);
        let _ = self.reply.send(outcome);
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        operation: SessionOperation,
        request: RemoteWriteRequest,
    ) -> (Self, mpsc::Receiver<UiWriteOutcome>) {
        operation.started();
        let (reply, receiver) = mpsc::sync_channel(1);
        (
            Self {
                request: RemoteWritePayload::Request(request),
                composition_admission: Default::default(),
                operation,
                reply,
            },
            receiver,
        )
    }
}

impl ClaimedBookResumeRead {
    pub(crate) fn key(&self) -> &crate::book_resume_key::BookResumeKey {
        &self.key
    }

    pub(crate) fn complete(self, page: Option<usize>) {
        self.complete_position(page.map(|page| crate::book_resume_db::ReadingPosition {
            page,
            identity: None,
        }));
    }

    pub(crate) fn complete_position(
        self,
        position: Option<crate::book_resume_db::ReadingPosition>,
    ) {
        let _ = self.reply.send(position);
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        path: std::path::PathBuf,
    ) -> (
        Self,
        mpsc::Receiver<Option<crate::book_resume_db::ReadingPosition>>,
    ) {
        let (reply, receiver) = mpsc::sync_channel(1);
        (
            Self {
                key: crate::book_resume_key::BookResumeKey::legacy(&path),
                reply,
            },
            receiver,
        )
    }
}

impl ClaimedVideoStreamUiRequest {
    pub(crate) fn request(&self) -> &VideoStreamUiRequest {
        &self.request
    }

    pub(crate) fn ownership_response(&self) -> SessionResponse {
        self.operation.ownership_response()
    }

    pub(crate) fn complete(self, outcome: VideoStreamUiOutcome) {
        let outcome = match outcome {
            VideoStreamUiOutcome::Controlled(_) => {
                VideoStreamUiOutcome::Controlled(self.operation.ownership_response())
            }
            outcome => outcome,
        };
        let success = !matches!(outcome, VideoStreamUiOutcome::Error(_));
        self.operation.finish(success);
        let _ = self.reply.send(outcome);
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        operation: SessionOperation,
        request: VideoStreamUiRequest,
    ) -> (Self, mpsc::Receiver<VideoStreamUiOutcome>) {
        operation.started();
        let (reply, receiver) = mpsc::sync_channel(1);
        (
            Self {
                request,
                operation,
                reply,
            },
            receiver,
        )
    }
}

impl SessionHandle {
    /// Linearizes local modal admission against BeginAcquire under the existing short
    /// session mutex. No waiting/retry, OS work, or notifications run inside this lock.
    pub(crate) fn try_local_modal_lease(&self) -> Option<LocalModalLease> {
        self.try_local_modal_lease_with_notice(
            "本体で処理中です。処理が終了してから再接続してください。",
        )
    }
    pub(crate) fn try_local_modal_lease_with_notice(
        &self,
        notice: &'static str,
    ) -> Option<LocalModalLease> {
        let mut state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if state.app_retired {
            return None;
        }
        let lease_id = state.next_local_modal_lease;
        let next = lease_id.checked_add(1)?;
        if !state.lifecycle.begin_local_modal(lease_id, notice) {
            return None;
        }
        state.next_local_modal_lease = next;
        Some(LocalModalLease {
            state: Arc::downgrade(&self.inner),
            lease_id,
        })
    }

    #[cfg(windows)]
    pub(crate) fn set_gui_gate(&self, gate: Option<Arc<crate::effetune::gui_gate::GuiGate>>) {
        let mut state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(previous) = state.gui_gate.take().and_then(|gate| gate.upgrade()) {
            previous.invalidate_auto();
            previous.publish_remote(None, false);
        }
        if let Some(gate) = &gate {
            gate.invalidate_auto();
            gate.publish_remote(
                Some(state.acquisition_sequence),
                state.lifecycle.phase().blocks_local_control(),
            );
        }
        state.gui_gate = gate.map(|gate| Arc::downgrade(&gate));
    }

    pub(crate) fn new() -> Self {
        let (ui_request_tx, ui_request_rx) = mpsc::sync_channel(UI_REQUEST_QUEUE_CAPACITY);
        Self {
            inner: Arc::new(Mutex::new(SessionStateMachine::default())),
            origin: Instant::now(),
            repaint: Arc::new(Mutex::new(None)),
            remote_web_connections: Arc::new(Mutex::new(BTreeMap::new())),
            ui_request_tx,
            ui_request_rx: Arc::new(Mutex::new(ui_request_rx)),
            ui_request_admission: Arc::new(Mutex::new(UiRequestAdmission::default())),
            published_video_stream: Arc::new(Mutex::new(None)),
            phase_wake: Arc::new((Mutex::new(0), Condvar::new())),
            ai_bridge: Arc::new(Mutex::new(None)),
            ai_jobs: Arc::new(Mutex::new(Weak::new())),
            archive_jobs: Arc::new(Mutex::new(Weak::new())),
            page_jobs: Arc::new(Mutex::new(Weak::new())),
            archive_cache_db: Arc::new(Mutex::new(None)),
            spread_shift_service: Arc::new(Mutex::new(None)),
            book_composition_service: Arc::new(Mutex::new(None)),
        }
    }

    pub(super) fn install_raw_prefetch(
        &self,
        registry: &Arc<super::raw_prefetch::RemoteRawPrefetchRegistry>,
    ) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .raw_prefetch = Arc::downgrade(registry);
    }

    pub(super) fn raw_prefetch_registry(
        &self,
    ) -> Option<Arc<super::raw_prefetch::RemoteRawPrefetchRegistry>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .raw_prefetch
            .upgrade()
    }

    pub(crate) fn install_ai_jobs(&self, jobs: &Arc<super::ai_job::RemoteAiJobRegistry>) {
        *self
            .ai_jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Arc::downgrade(jobs);
    }

    pub(crate) fn ai_job_registry(&self) -> Option<Arc<super::ai_job::RemoteAiJobRegistry>> {
        self.ai_jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .upgrade()
    }

    pub(crate) fn install_archive_jobs(
        &self,
        jobs: &Arc<super::archive_job::RemoteArchiveJobRegistry>,
    ) {
        *self
            .archive_jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Arc::downgrade(jobs);
    }

    pub(crate) fn archive_job_registry(
        &self,
    ) -> Option<Arc<super::archive_job::RemoteArchiveJobRegistry>> {
        self.archive_jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .upgrade()
    }

    pub(super) fn install_page_jobs(&self, jobs: &Arc<super::page_jobs::PageJobRegistry>) {
        *self
            .page_jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Arc::downgrade(jobs);
    }

    pub(super) fn page_job_registry(&self) -> Option<Arc<super::page_jobs::PageJobRegistry>> {
        self.page_jobs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .upgrade()
    }

    pub(crate) fn install_archive_cache_db(
        &self,
        db: Option<Arc<crate::archive_cache::ArchiveCacheDb>>,
    ) {
        *self
            .archive_cache_db
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = db;
    }

    pub(crate) fn archive_cache_db(&self) -> Option<Arc<crate::archive_cache::ArchiveCacheDb>> {
        self.archive_cache_db
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    /// App remains the only writer owner. Container workers borrow its fenced
    /// immutable read path; installing this handle never opens a DB connection.
    pub(crate) fn install_spread_shift_service(
        &self,
        service: Option<crate::spread_shift::SpreadShiftService>,
    ) {
        *self.spread_shift_service.lock().unwrap() = service;
    }

    pub(crate) fn spread_shift_service(&self) -> Option<crate::spread_shift::SpreadShiftService> {
        self.spread_shift_service.lock().unwrap().clone()
    }

    /// Read-only registration for ContainerEngine workers. Remote exposes no composition write request.
    pub(crate) fn install_book_composition_service(
        &self,
        service: Option<crate::book_composition::BookCompositionService>,
    ) {
        *self.book_composition_service.lock().unwrap() = service;
    }

    pub(crate) fn book_composition_service(
        &self,
    ) -> Option<crate::book_composition::BookCompositionService> {
        self.book_composition_service.lock().unwrap().clone()
    }

    fn has_nonterminal_long_jobs(&self) -> bool {
        self.ai_job_registry()
            .is_some_and(|jobs| RemoteLongJobRegistry::has_nonterminal_jobs(&*jobs))
            || self
                .archive_job_registry()
                .is_some_and(|jobs| RemoteLongJobRegistry::has_nonterminal_jobs(&*jobs))
    }

    fn now(&self) -> Duration {
        self.origin.elapsed()
    }

    /// Linearize Local editor start/save admission with BeginAcquire. The callback may only
    /// adopt App-owned operation state and enqueue nonblocking work; it must not reenter the
    /// session or acquire service/registry/UI locks. Worker execution stays outside this lock.
    pub(crate) fn with_local_composition_admission<F, R>(
        &self,
        admit: F,
    ) -> Result<R, RemoteControlPhase>
    where
        F: FnOnce() -> R,
    {
        let state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if state.lifecycle.phase() != RemoteControlPhase::Local {
            return Err(state.lifecycle.phase());
        }
        let admitted = admit();
        drop(state);
        Ok(admitted)
    }

    pub(crate) fn acquire(&self, request: SessionAcquireRequest) -> SessionResponse {
        let peer_kind = request.peer.connection_kind;
        let peer_name = request
            .peer
            .device_name
            .clone()
            .map(|name| {
                name.chars()
                    .filter(|character| !character.is_control())
                    .take(128)
                    .collect()
            })
            .unwrap_or_else(|| "unknown".to_owned());
        let connected_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX);
        let (response, phase_changed, generation_changed, drain_reason) = {
            let mut state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            let phase = state.lifecycle.phase();
            let generation = state.generation;
            let response = state.acquire(self.now(), connected_unix_ms, request);
            let next_phase = state.lifecycle.phase();
            (
                response,
                next_phase != phase,
                state.generation != generation,
                (next_phase != phase && next_phase == RemoteControlPhase::DrainingRemote)
                    .then_some(state.drain_reason)
                    .flatten(),
            )
        };
        if phase_changed || generation_changed {
            if generation_changed && response.status == SessionStatus::Active {
                self.open_ui_request_admission(self.snapshot().generation);
            } else {
                self.close_ui_request_admission();
            }
            self.clear_video_stream(None);
            self.notify_phase_changed();
        }
        if let Some(reason) = drain_reason {
            self.notify_long_job_drain(reason);
        }
        if response.status == SessionStatus::Active {
            crate::logger::log(format!(
                "remote_ipc: session_acquired connection_kind={peer_kind:?} peer={peer_name}"
            ));
        } else if phase_changed {
            crate::logger::log(format!(
                "remote_ipc: session_acquire_deferred status={:?} connection_kind={peer_kind:?} peer={peer_name}",
                response.status
            ));
        }
        self.notify_ui();
        response
    }

    pub(crate) fn ping(&self, request: &SessionPingRequest) -> SessionResponse {
        let has_nonterminal_long_job = self.has_nonterminal_long_jobs();
        let (response, phase_changed) = {
            let mut state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if has_nonterminal_long_job {
                state.note_long_job_client_seen(self.now(), &request.owner);
            }
            let phase = state.lifecycle.phase();
            let response = state.ping(self.now(), request);
            (response, state.lifecycle.phase() != phase)
        };
        if phase_changed {
            self.close_ui_request_admission();
            self.notify_page_job_drain();
            self.clear_video_stream(None);
            self.notify_phase_changed();
            self.notify_ui();
        }
        response
    }

    pub(crate) fn logout(&self, owner: &RemoteSessionIdentity) -> SessionResponse {
        let (response, phase_changed) = {
            let mut state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            let phase = state.lifecycle.phase();
            let response = state.logout(self.now(), owner);
            (response, state.lifecycle.phase() != phase)
        };
        if phase_changed {
            self.close_ui_request_admission();
            self.notify_long_job_drain(ReleaseReason::Logout);
            self.clear_video_stream(None);
            self.notify_phase_changed();
            crate::logger::log("remote_ipc: session_drain_started reason=logout".to_owned());
            self.notify_ui();
        }
        response
    }

    pub(crate) fn begin_operation(
        &self,
        owner: &RemoteSessionIdentity,
        description: String,
    ) -> Result<SessionOperation, SessionResponse> {
        let has_nonterminal_long_job = self.has_nonterminal_long_jobs();
        let (result, phase_changed) = {
            let mut state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            if has_nonterminal_long_job {
                state.note_long_job_client_seen(self.now(), owner);
            }
            let phase = state.lifecycle.phase();
            let result = state.begin_operation(self.now(), owner, description);
            (result, state.lifecycle.phase() != phase)
        };
        if phase_changed {
            self.close_ui_request_admission();
            self.notify_page_job_drain();
            self.clear_video_stream(None);
            self.notify_phase_changed();
            self.notify_ui();
        }
        let (generation, token, cancellation) = result?;
        Ok(SessionOperation {
            handle: self.clone(),
            generation,
            token,
            owner: owner.clone(),
            cancellation,
            finished: false,
        })
    }

    pub(crate) fn finish_acquire(&self, generation: u64) -> bool {
        let changed = self
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .finish_acquire(generation);
        if changed {
            self.open_ui_request_admission(generation);
            self.notify_phase_changed();
            self.notify_ui();
        }
        changed
    }

    pub(crate) fn abort_acquire_barrier(&self, generation: u64) -> bool {
        let changed = self
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .abort_acquire_barrier(generation, self.now());
        if changed {
            self.close_ui_request_admission();
            self.notify_long_job_drain(ReleaseReason::AcquireBarrierTimeout);
            self.clear_video_stream(None);
            self.notify_phase_changed();
            crate::logger::log(
                "remote_ipc: session_drain_started reason=acquire_barrier_timeout".to_owned(),
            );
            self.notify_ui();
        }
        changed
    }

    pub(crate) fn complete_app_drain(&self, generation: u64) -> bool {
        let released = self
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .complete_app_drain(generation);
        if released {
            self.clear_video_stream(None);
            self.notify_phase_changed();
            self.notify_ui();
        }
        released
    }

    /// 長寿命の streaming session を現在の remote owner に結び付ける token を返す。
    /// IPC の start 要求は通常の client_id 検証後、この token だけを UI へ渡す。
    pub(crate) fn streaming_owner(
        &self,
        owner: &RemoteSessionIdentity,
    ) -> Result<RemoteSessionOwner, SessionResponse> {
        let generation = self
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .streaming_owner(self.now(), owner)?;
        Ok(RemoteSessionOwner {
            handle: self.clone(),
            generation,
            client_id: owner.client_id.clone(),
        })
    }

    pub(crate) fn snapshot(&self) -> SessionSnapshot {
        let _span =
            crate::perf::close_nav::Span::new(crate::perf::close_nav::Stage::RemoteSnapshot);
        let mut snapshot = {
            let wait = crate::perf::close_nav::Wait::for_close(
                crate::perf::close_nav::WaitSite::RemoteSessionState,
                "snapshot",
            );
            let state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            wait.acquired();
            state.snapshot()
        };
        if let Some(active) = snapshot.active.as_mut() {
            active.elapsed = self.now().saturating_sub(active.elapsed);
        }
        let wait = crate::perf::close_nav::Wait::for_close(
            crate::perf::close_nav::WaitSite::RemoteWebConnections,
            "snapshot",
        );
        let remote_web_connections = self
            .remote_web_connections
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        wait.acquired();
        snapshot.remote_web_connected = !remote_web_connections.is_empty();
        snapshot.remote_web = remote_web_connections
            .iter()
            .rev()
            .find_map(|(_, info)| info.clone());
        snapshot
    }

    #[cfg(test)]
    pub(crate) fn hold_snapshot_state_for_test(&self, held: impl FnOnce()) {
        let _state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        held();
    }

    #[cfg(test)]
    pub(crate) fn owner_for_test(&self, client_id: &str) -> RemoteSessionIdentity {
        let state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let active = state
            .active
            .as_ref()
            .filter(|active| active.client_id == client_id)
            .expect("test client owns the active remote session");
        RemoteSessionIdentity {
            client_id: active.client_id.clone(),
            session_id: active.session_id.clone(),
        }
    }

    pub(crate) fn install_ai_bridge(&self, bridge: RemoteAiExecutionBridge) {
        *self
            .ai_bridge
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(bridge);
    }

    pub(crate) fn ai_bridge(&self) -> Option<RemoteAiExecutionBridge> {
        self.ai_bridge
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub(crate) fn remote_ai_resources(&self, cancel: &AtomicBool) -> Option<RemoteAiResources> {
        self.ai_bridge()?.resources_for_remote(cancel)
    }

    pub(crate) fn remote_web_connected(&self, connection_id: u64) {
        self.remote_web_connections
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(connection_id, None);
        self.notify_ui();
    }

    pub(crate) fn announce_remote_web(
        &self,
        connection_id: u64,
        info: RemoteWebConnectionInfo,
    ) -> bool {
        if !validate_remote_web_connection_info(&info) {
            return false;
        }
        let mut connections = self
            .remote_web_connections
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(connection) = connections.get_mut(&connection_id) else {
            return false;
        };
        *connection = Some(info);
        drop(connections);
        self.notify_ui();
        true
    }

    pub(crate) fn remote_web_disconnected(&self, connection_id: u64) {
        if let Some(jobs) = self.page_job_registry() {
            jobs.close_connection(
                connection_id,
                super::page_jobs::PageJobCancelCause::ConnectionClosed,
            );
        }
        let removed = self
            .remote_web_connections
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&connection_id)
            .is_some();
        if removed {
            self.notify_ui();
        }
    }

    pub(crate) fn local_disconnect(&self) {
        // A sender either completes its non-blocking enqueue before this lock,
        // or observes closed admission. Final drain can then take the queue once.
        self.close_ui_request_admission();
        let phase_changed = self
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .begin_drain(ReleaseReason::Local, self.now());
        if phase_changed {
            self.notify_long_job_drain(ReleaseReason::Local);
            self.clear_video_stream(None); // drain starts before release
            self.notify_phase_changed();
            crate::logger::log("remote_ipc: session_drain_started reason=local".to_owned());
            self.notify_ui();
        }
    }

    /// Irreversibly retires Remote ownership for process exit. Unlike an ordinary
    /// local disconnect, reaching Local again does not reopen SessionAcquire.
    pub(crate) fn retire_app_admission(&self) -> u64 {
        self.close_ui_request_admission();
        let (generation, began_drain, newly_retired) = {
            let mut state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            let before = state.lifecycle.phase();
            let newly_retired = state.retire_app(self.now());
            (
                state.generation,
                before != state.lifecycle.phase()
                    && state.lifecycle.phase() == RemoteControlPhase::DrainingRemote,
                newly_retired,
            )
        };
        if began_drain {
            self.notify_long_job_drain(ReleaseReason::Local);
            self.clear_video_stream(None);
        }
        if began_drain || newly_retired {
            self.notify_phase_changed();
            self.notify_ui();
        }
        generation
    }

    /// Outer-process fallback for creator failure before an App can own the UI
    /// bundle. It gives every queued request a typed terminal result before ACK.
    pub(crate) fn retire_app_without_ui_owner(&self) {
        let generation = self.retire_app_admission();
        complete_remote_ui_requests_for_app_exit(
            self.close_ui_request_admission_and_take_pending(),
        );
        self.clear_video_stream(None);
        let _ = self.complete_app_drain(generation);
    }

    pub(crate) fn note_long_job_client_seen(&self, owner: &RemoteSessionIdentity) {
        let changed = self
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .note_long_job_client_seen(self.now(), owner);
        if changed {
            self.notify_ui();
        }
    }

    fn notify_long_job_drain(&self, reason: ReleaseReason) {
        self.notify_page_job_drain();
        let Some(cause) = reason.long_job_drain_cause() else {
            return;
        };
        if let Some(jobs) = self.ai_job_registry() {
            RemoteLongJobRegistry::on_session_drain(&*jobs, cause);
        }
        if let Some(jobs) = self.archive_job_registry() {
            RemoteLongJobRegistry::on_session_drain(&*jobs, cause);
        }
    }

    fn notify_page_job_drain(&self) {
        if let Some(jobs) = self.page_job_registry() {
            jobs.cancel_all(super::page_jobs::PageJobCancelCause::SessionInvalidated);
        }
    }

    #[cfg(test)]
    pub(crate) fn submit_write(
        &self,
        request: RemoteWriteRequest,
        operation: SessionOperation,
    ) -> UiWriteOutcome {
        self.submit_write_with_timeout(request, operation, UI_REQUEST_ACCEPT_TIMEOUT)
    }

    #[cfg(test)]
    pub(crate) fn submit_write_with_composition(
        &self,
        request: RemoteWriteRequest,
        operation: SessionOperation,
        admission: crate::book_composition::CompositionWriteAdmission,
    ) -> UiWriteOutcome {
        self.submit_qualified_write_with_timeout(
            RemoteWritePayload::Request(request),
            operation,
            admission,
            UI_REQUEST_ACCEPT_TIMEOUT,
        )
    }

    #[cfg(test)]
    fn submit_write_with_timeout(
        &self,
        request: RemoteWriteRequest,
        operation: SessionOperation,
        timeout: Duration,
    ) -> UiWriteOutcome {
        self.submit_qualified_write_with_timeout(
            RemoteWritePayload::Request(request),
            operation,
            Default::default(),
            timeout,
        )
    }
    pub(crate) fn submit_validated_write(
        &self,
        request: RemoteWritePayload,
        operation: SessionOperation,
        admission: crate::book_composition::CompositionWriteAdmission,
    ) -> UiWriteOutcome {
        self.submit_qualified_write_with_timeout(
            request,
            operation,
            admission,
            UI_REQUEST_ACCEPT_TIMEOUT,
        )
    }
    fn submit_qualified_write_with_timeout(
        &self,
        request: RemoteWritePayload,
        operation: SessionOperation,
        composition_admission: crate::book_composition::CompositionWriteAdmission,
        timeout: Duration,
    ) -> UiWriteOutcome {
        let generation = operation.generation();
        let dispatch = Arc::new(UiRequestDispatch::pending());
        let (reply, receiver) = mpsc::sync_channel(1);
        let queued = QueuedRemoteUiRequest::Write(QueuedRemoteWrite {
            request,
            composition_admission,
            operation,
            reply,
            dispatch: Arc::clone(&dispatch),
        });
        match self.try_enqueue_ui_request(queued, Some(generation)) {
            Ok(()) => self.notify_ui(),
            Err(UiRequestEnqueueError::Full) => return write_busy_outcome(),
            Err(UiRequestEnqueueError::Closed | UiRequestEnqueueError::Disconnected) => {
                return write_stopped_outcome();
            }
        }
        match receiver.recv_timeout(timeout) {
            Ok(outcome) => outcome,
            Err(mpsc::RecvTimeoutError::Disconnected) => write_stopped_outcome(),
            Err(mpsc::RecvTimeoutError::Timeout) if dispatch.cancel_pending() => {
                write_timeout_outcome()
            }
            // UI が期限内に claim 済みなら、同じ App-owned DB 操作の確定結果を返す。
            Err(mpsc::RecvTimeoutError::Timeout) => {
                receiver.recv().unwrap_or_else(|_| write_stopped_outcome())
            }
        }
    }

    /// App 所有の `book_resume_db` へ 1 件だけ問い合わせる。container worker は
    /// DB 接続を開かず、この UI request と現在の外側 session operation を使う。
    #[cfg(test)]
    pub(crate) fn read_book_resume(
        &self,
        path: &std::path::Path,
    ) -> Result<Option<usize>, UiReadError> {
        self.read_book_resume_with_timeout(path, UI_REQUEST_ACCEPT_TIMEOUT)
    }

    #[cfg(test)]
    fn read_book_resume_with_timeout(
        &self,
        path: &std::path::Path,
        timeout: Duration,
    ) -> Result<Option<usize>, UiReadError> {
        self.read_book_position_with_timeout(path, timeout)
            .map(|position| position.map(|position| position.page))
    }

    pub(crate) fn read_book_position_key(
        &self,
        key: &crate::book_resume_key::BookResumeKey,
    ) -> Result<Option<crate::book_resume_db::ReadingPosition>, UiReadError> {
        self.read_book_position_key_with_timeout(key, UI_REQUEST_ACCEPT_TIMEOUT)
    }

    #[cfg(test)]
    fn read_book_position_with_timeout(
        &self,
        path: &std::path::Path,
        timeout: Duration,
    ) -> Result<Option<crate::book_resume_db::ReadingPosition>, UiReadError> {
        self.read_book_position_key_with_timeout(
            &crate::book_resume_key::BookResumeKey::legacy(path),
            timeout,
        )
    }

    fn read_book_position_key_with_timeout(
        &self,
        key: &crate::book_resume_key::BookResumeKey,
        timeout: Duration,
    ) -> Result<Option<crate::book_resume_db::ReadingPosition>, UiReadError> {
        let dispatch = Arc::new(UiRequestDispatch::pending());
        let (reply, receiver) = mpsc::sync_channel(1);
        let queued = QueuedRemoteUiRequest::BookResumeRead(QueuedBookResumeRead {
            key: key.clone(),
            reply,
            dispatch: Arc::clone(&dispatch),
        });
        match self.try_enqueue_ui_request(queued, None) {
            Ok(()) => self.notify_ui(),
            Err(UiRequestEnqueueError::Full) => return Err(UiReadError::Busy),
            Err(UiRequestEnqueueError::Closed | UiRequestEnqueueError::Disconnected) => {
                return Err(UiReadError::Stopped);
            }
        }
        match receiver.recv_timeout(timeout) {
            Ok(page) => Ok(page),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(UiReadError::Stopped),
            Err(mpsc::RecvTimeoutError::Timeout) if dispatch.cancel_pending() => {
                Err(UiReadError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                receiver.recv().map_err(|_| UiReadError::Stopped)
            }
        }
    }

    pub(crate) fn submit_video_stream(
        &self,
        request: VideoStreamUiRequest,
        operation: SessionOperation,
    ) -> VideoStreamUiOutcome {
        let generation = operation.generation();
        let start_budget = match &request {
            VideoStreamUiRequest::Start { budget, .. } => Some(*budget),
            _ => None,
        };
        let accept_timeout = start_budget
            .map(VideoStreamStartBudget::remaining)
            .unwrap_or(UI_REQUEST_ACCEPT_TIMEOUT);
        let dispatch = Arc::new(UiRequestDispatch::pending());
        let (reply, receiver) = mpsc::sync_channel(1);
        let queued = QueuedRemoteUiRequest::VideoStream(QueuedVideoStreamUiRequest {
            request,
            operation,
            reply,
            dispatch: Arc::clone(&dispatch),
        });
        match self.try_enqueue_ui_request(queued, Some(generation)) {
            Ok(()) => self.notify_ui(),
            Err(UiRequestEnqueueError::Full) => {
                return video_stream_ui_error(
                    VideoStreamErrorCode::Busy,
                    "本体 UI の動画操作 queue が混み合っています",
                );
            }
            Err(UiRequestEnqueueError::Closed | UiRequestEnqueueError::Disconnected) => {
                return video_stream_ui_error(
                    VideoStreamErrorCode::Internal,
                    "本体 UI の動画操作受付が停止しています",
                );
            }
        }
        match receiver.recv_timeout(accept_timeout) {
            Ok(outcome) => outcome,
            Err(mpsc::RecvTimeoutError::Disconnected) => video_stream_ui_error(
                VideoStreamErrorCode::Internal,
                "本体 UI の動画操作受付が停止しています",
            ),
            Err(mpsc::RecvTimeoutError::Timeout) if dispatch.cancel_pending() => match start_budget
            {
                Some(budget) => {
                    VideoStreamUiOutcome::Error(budget.timeout_error(VideoStreamStartStage::Ui))
                }
                None => video_stream_ui_error(
                    VideoStreamErrorCode::UiTimeout,
                    "本体 UI が 2 秒以内に動画操作要求を受理しませんでした",
                ),
            },
            Err(mpsc::RecvTimeoutError::Timeout) => receiver.recv().unwrap_or_else(|_| {
                video_stream_ui_error(
                    VideoStreamErrorCode::Internal,
                    "本体 UI の動画操作応答が停止しています",
                )
            }),
        }
    }

    pub(crate) fn publish_video_stream(&self, stream: PublishedVideoStream) {
        *self
            .published_video_stream
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(stream);
    }

    pub(crate) fn clear_video_stream(&self, session: Option<u64>) {
        let mut published = self
            .published_video_stream
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if session.is_none_or(|expected| {
            published
                .as_ref()
                .is_some_and(|stream| stream.session.0 == expected)
        }) {
            *published = None;
        }
    }

    pub(crate) fn video_stream(
        &self,
        session: u64,
    ) -> Result<PublishedVideoStream, VideoStreamError> {
        self.published_video_stream
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .filter(|stream| stream.session.0 == session)
            .cloned()
            .ok_or_else(|| {
                VideoStreamError::new(
                    VideoStreamErrorCode::SessionMismatch,
                    "動画ストリーミングセッションが一致しません",
                )
            })
    }

    pub(crate) fn take_pending_ui_requests(&self) -> Vec<ClaimedRemoteUiRequest> {
        self.take_pending_ui_requests_inner()
    }

    /// Stops future App-owned queue producers and atomically takes every request
    /// that won the admission race. Final App drain uses this before publishing ACK.
    pub(crate) fn close_ui_request_admission_and_take_pending(
        &self,
    ) -> Vec<ClaimedRemoteUiRequest> {
        let mut admission = self
            .ui_request_admission
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        admission.open_generation = None;
        self.take_pending_ui_requests_inner()
    }

    fn take_pending_ui_requests_inner(&self) -> Vec<ClaimedRemoteUiRequest> {
        let receiver = self
            .ui_request_rx
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut claimed = Vec::new();
        while let Ok(queued) = receiver.try_recv() {
            match queued {
                QueuedRemoteUiRequest::Write(queued) if queued.dispatch.try_claim() => {
                    queued.operation.started();
                    claimed.push(ClaimedRemoteUiRequest::Write(ClaimedRemoteWrite {
                        request: queued.request,
                        composition_admission: queued.composition_admission,
                        operation: queued.operation,
                        reply: queued.reply,
                    }));
                }
                QueuedRemoteUiRequest::BookResumeRead(queued) if queued.dispatch.try_claim() => {
                    claimed.push(ClaimedRemoteUiRequest::BookResumeRead(
                        ClaimedBookResumeRead {
                            key: queued.key,
                            reply: queued.reply,
                        },
                    ));
                }
                QueuedRemoteUiRequest::VideoStream(queued) if queued.dispatch.try_claim() => {
                    queued.operation.started();
                    claimed.push(ClaimedRemoteUiRequest::VideoStream(
                        ClaimedVideoStreamUiRequest {
                            request: queued.request,
                            operation: queued.operation,
                            reply: queued.reply,
                        },
                    ));
                }
                QueuedRemoteUiRequest::Write(_)
                | QueuedRemoteUiRequest::BookResumeRead(_)
                | QueuedRemoteUiRequest::VideoStream(_) => {}
            }
        }
        claimed
    }

    fn open_ui_request_admission(&self, generation: u64) {
        self.ui_request_admission
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .open_generation = Some(generation);
    }

    fn close_ui_request_admission(&self) {
        self.ui_request_admission
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .open_generation = None;
    }

    fn try_enqueue_ui_request(
        &self,
        request: QueuedRemoteUiRequest,
        expected_generation: Option<u64>,
    ) -> Result<(), UiRequestEnqueueError> {
        let admission = self
            .ui_request_admission
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let Some(open_generation) = admission.open_generation else {
            return Err(UiRequestEnqueueError::Closed);
        };
        if expected_generation.is_some_and(|generation| generation != open_generation) {
            return Err(UiRequestEnqueueError::Closed);
        }
        match self.ui_request_tx.try_send(request) {
            Ok(()) => Ok(()),
            Err(mpsc::TrySendError::Full(_)) => Err(UiRequestEnqueueError::Full),
            Err(mpsc::TrySendError::Disconnected(_)) => Err(UiRequestEnqueueError::Disconnected),
        }
    }

    #[cfg(test)]
    fn take_pending_writes(&self) -> Vec<ClaimedRemoteWrite> {
        self.take_pending_ui_requests()
            .into_iter()
            .map(|request| match request {
                ClaimedRemoteUiRequest::Write(write) => write,
                ClaimedRemoteUiRequest::BookResumeRead(_) => {
                    panic!("book resume read reached a write-only test")
                }
                ClaimedRemoteUiRequest::VideoStream(_) => {
                    panic!("video stream request reached a write-only test")
                }
            })
            .collect()
    }

    pub(crate) fn install_repaint_context(&self, ctx: &egui::Context) {
        *self
            .repaint
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(ctx.clone());
    }

    fn notify_ui(&self) {
        if let Some(ctx) = self
            .repaint
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
        {
            ctx.request_repaint();
        }
    }

    fn notify_phase_changed(&self) {
        let (epoch, wake) = &*self.phase_wake;
        let mut epoch = epoch.lock().unwrap_or_else(|error| error.into_inner());
        *epoch = epoch.wrapping_add(1);
        wake.notify_all();
    }

    fn log_observable_drain_wait(&self) {
        let diagnostic = self
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .drain_wait_diagnostic(self.now());
        let Some((reason, elapsed, app_done, operations, started, streaming)) = diagnostic else {
            return;
        };
        crate::logger::log(format!(
            "remote_ipc: session_drain_wait reason={reason:?} elapsed_ms={} app_drain_complete={app_done} operations={operations} started_operations={started} streaming_workers={streaming}",
            elapsed.as_millis(),
        ));
    }

    fn expire(&self) -> Option<ReleaseReason> {
        let has_nonterminal_long_job = self.has_nonterminal_long_jobs();
        let (reason, phase_changed) = {
            let mut state = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            let phase = state.lifecycle.phase();
            let reason = state.expire_with_long_jobs(self.now(), has_nonterminal_long_job);
            (reason, state.lifecycle.phase() != phase)
        };
        if reason.is_some() {
            self.clear_video_stream(None);
        }
        if let Some(reason) = reason {
            self.notify_long_job_drain(reason);
        }
        if phase_changed {
            self.close_ui_request_admission();
            self.notify_phase_changed();
            self.notify_ui();
        }
        reason
    }
}

pub(crate) fn complete_remote_ui_requests_for_app_exit(pending_ui: Vec<ClaimedRemoteUiRequest>) {
    for pending in pending_ui {
        match pending {
            ClaimedRemoteUiRequest::Write(pending) => pending.complete(write_stopped_outcome()),
            ClaimedRemoteUiRequest::BookResumeRead(pending) => pending.complete(None),
            ClaimedRemoteUiRequest::VideoStream(pending) => {
                pending.complete(VideoStreamUiOutcome::Error(VideoStreamError::new(
                    VideoStreamErrorCode::SessionMismatch,
                    "アプリを終了しています",
                )))
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct RemoteSessionOwner {
    handle: SessionHandle,
    generation: u64,
    client_id: String,
}

impl RemoteSessionOwner {
    pub(crate) fn is_current(&self) -> bool {
        let state = self
            .handle
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.generation == self.generation
            && state.lifecycle.phase().accepts_remote_work()
            && state
                .active
                .as_ref()
                .is_some_and(|active| active.client_id == self.client_id)
    }

    pub(crate) fn register_streaming(
        &self,
    ) -> Result<RemoteStreamingRegistration, SessionResponse> {
        let cancel = Arc::new(AtomicBool::new(false));
        let registration_id = self
            .handle
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .register_streaming(
                self.handle.now(),
                self.generation,
                &self.client_id,
                Arc::clone(&cancel),
            )?;
        Ok(RemoteStreamingRegistration {
            activity: RemoteStreamingActivity {
                handle: self.handle.clone(),
                generation: self.generation,
                registration_id,
            },
            cancel,
            worker_lease: Some(RemoteStreamingWorkerLease {
                activity: RemoteStreamingActivity {
                    handle: self.handle.clone(),
                    generation: self.generation,
                    registration_id,
                },
            }),
        })
    }
}

pub(crate) struct RemoteStreamingRegistration {
    activity: RemoteStreamingActivity,
    cancel: Arc<AtomicBool>,
    worker_lease: Option<RemoteStreamingWorkerLease>,
}

impl RemoteStreamingRegistration {
    pub(crate) fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    pub(crate) fn activity(&self) -> RemoteStreamingActivity {
        self.activity.clone()
    }

    pub(crate) fn take_worker_lease(&mut self) -> RemoteStreamingWorkerLease {
        self.worker_lease
            .take()
            .expect("streaming registration worker lease was already taken")
    }
}

impl Drop for RemoteStreamingRegistration {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let released = self
            .activity
            .handle
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .unregister_streaming(self.activity.generation, self.activity.registration_id);
        if released {
            self.activity.handle.clear_video_stream(None);
            self.activity.handle.notify_phase_changed();
            self.activity.handle.notify_ui();
        }
    }
}

pub(crate) struct RemoteStreamingWorkerLease {
    activity: RemoteStreamingActivity,
}

impl Drop for RemoteStreamingWorkerLease {
    fn drop(&mut self) {
        let released = self
            .activity
            .handle
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .finish_streaming_worker(self.activity.generation, self.activity.registration_id);
        if released {
            self.activity.handle.clear_video_stream(None);
            self.activity.handle.notify_phase_changed();
            self.activity.handle.notify_ui();
        }
    }
}

#[derive(Clone)]
pub(crate) struct RemoteStreamingActivity {
    handle: SessionHandle,
    generation: u64,
    registration_id: u64,
}

impl RemoteStreamingActivity {
    pub(crate) fn set_playing(&self, playing: bool) -> Result<(), RemoteStreamingControlError> {
        self.handle
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .set_streaming_playing(self.generation, self.registration_id, playing)
    }

    #[allow(dead_code)] // Increment 6's dedicated segment lane reports successful fetch attempts.
    pub(crate) fn note_segment_fetch(&self) -> bool {
        self.handle
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .note_segment_fetch(self.handle.now(), self.generation, self.registration_id)
    }
}

fn validate_remote_web_connection_info(info: &RemoteWebConnectionInfo) -> bool {
    let url = info.public_url.trim();
    let lower = url.to_ascii_lowercase();
    let remainder = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    let Some(remainder) = remainder else {
        return false;
    };
    let authority = remainder.split('/').next().unwrap_or_default();
    url.len() <= 2048
        && !authority.is_empty()
        && !authority.contains('@')
        && !url.contains(['?', '#'])
        && !url.chars().any(char::is_control)
}

fn write_error_outcome(code: RemoteWriteErrorCode, message: &'static str) -> UiWriteOutcome {
    UiWriteOutcome::Write(RemoteWriteResponse::Error(RemoteWriteError::new(
        code, message,
    )))
}

fn write_busy_outcome() -> UiWriteOutcome {
    write_error_outcome(
        RemoteWriteErrorCode::Busy,
        "本体 UI への書き込み queue が混み合っています",
    )
}

fn write_timeout_outcome() -> UiWriteOutcome {
    write_error_outcome(
        RemoteWriteErrorCode::UiTimeout,
        "本体 UI が 2 秒以内に書き込み要求を受理しませんでした",
    )
}

fn write_stopped_outcome() -> UiWriteOutcome {
    write_error_outcome(
        RemoteWriteErrorCode::Internal,
        "本体 UI の書き込み受付が停止しています",
    )
}

fn video_stream_ui_error(
    code: VideoStreamErrorCode,
    message: &'static str,
) -> VideoStreamUiOutcome {
    VideoStreamUiOutcome::Error(VideoStreamError::new(code, message))
}

pub(crate) struct SessionOperation {
    handle: SessionHandle,
    generation: u64,
    token: u64,
    owner: RemoteSessionIdentity,
    cancellation: RemoteOperationCancellation,
    finished: bool,
}

impl SessionOperation {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn wait_until_active(&self) -> Result<(), SessionResponse> {
        loop {
            let (epoch, wake) = &*self.handle.phase_wake;
            let epoch = epoch.lock().unwrap_or_else(|error| error.into_inner());
            let response = {
                let state = self
                    .handle
                    .inner
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if state.generation != self.generation
                    || !state.active.as_ref().is_some_and(|active| {
                        active.client_id == self.owner.client_id
                            && active.session_id == self.owner.session_id
                    })
                {
                    Some(Err(state.inactive_response(&self.owner.client_id)))
                } else {
                    match state.lifecycle.phase() {
                        RemoteControlPhase::RemoteActive => Some(Ok(())),
                        RemoteControlPhase::DrainingRemote | RemoteControlPhase::Local => {
                            Some(Err(state.draining_owner_response()))
                        }
                        RemoteControlPhase::AcquiringRemote => None,
                    }
                }
            };
            if let Some(response) = response {
                return response;
            }
            drop(wake.wait(epoch).unwrap_or_else(|error| error.into_inner()));
        }
    }

    /// Wait for the acquisition barrier without outliving an operation-level budget.
    /// `Ok(false)` means ownership is still valid but the barrier did not open in time.
    pub(crate) fn wait_until_active_for(&self, timeout: Duration) -> Result<bool, SessionResponse> {
        let deadline = Instant::now() + timeout;
        loop {
            let (epoch, wake) = &*self.handle.phase_wake;
            let epoch = epoch.lock().unwrap_or_else(|error| error.into_inner());
            let response = {
                let state = self
                    .handle
                    .inner
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                if state.generation != self.generation
                    || !state.active.as_ref().is_some_and(|active| {
                        active.client_id == self.owner.client_id
                            && active.session_id == self.owner.session_id
                    })
                {
                    Some(Err(state.inactive_response(&self.owner.client_id)))
                } else {
                    match state.lifecycle.phase() {
                        RemoteControlPhase::RemoteActive => Some(Ok(true)),
                        RemoteControlPhase::DrainingRemote | RemoteControlPhase::Local => {
                            Some(Err(state.draining_owner_response()))
                        }
                        RemoteControlPhase::AcquiringRemote => None,
                    }
                }
            };
            if let Some(response) = response {
                return response;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            let (epoch, _) = wake
                .wait_timeout(epoch, remaining)
                .unwrap_or_else(|error| error.into_inner());
            drop(epoch);
        }
    }

    pub(crate) fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancellation.flag()
    }

    pub(crate) fn cancellation(&self) -> RemoteOperationCancellation {
        self.cancellation.clone()
    }

    pub(crate) fn long_job_drain_cause(&self) -> Option<RemoteLongJobDrainCause> {
        let state = self
            .handle
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if state.generation != self.generation
            || state.lifecycle.phase() != RemoteControlPhase::DrainingRemote
        {
            return None;
        }
        state.drain_reason?.long_job_drain_cause()
    }

    pub(crate) fn started(&self) {
        self.handle
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .start_operation(self.generation, self.token);
    }

    pub(crate) fn finish(mut self, success: bool) {
        self.finish_inner(success);
        self.finished = true;
    }

    fn finish_inner(&self, success: bool) {
        let released = self
            .handle
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .finish_operation(self.generation, self.token, success);
        if released {
            self.handle.clear_video_stream(None);
            self.handle.notify_phase_changed();
            self.handle.notify_ui();
        }
    }

    pub(crate) fn ownership_response(&self) -> SessionResponse {
        let state = self
            .handle
            .inner
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        match state.active.as_ref() {
            Some(active)
                if state.generation == self.generation
                    && active.client_id == self.owner.client_id
                    && active.session_id == self.owner.session_id
                    && state.lifecycle.phase() != RemoteControlPhase::DrainingRemote =>
            {
                SessionResponse::active(active.session_id.clone())
            }
            Some(active)
                if state.generation == self.generation
                    && active.client_id == self.owner.client_id
                    && active.session_id == self.owner.session_id =>
            {
                state.draining_owner_response()
            }
            Some(_) => status_response(
                SessionStatus::Superseded,
                "別のリモート接続が操作権を取得しました。",
            ),
            None => state.inactive_response(&self.owner.client_id),
        }
    }
}

impl Drop for SessionOperation {
    fn drop(&mut self) {
        if !self.finished {
            self.finish_inner(false);
        }
    }
}

pub(super) struct SessionRuntime {
    handle: SessionHandle,
    stop: Arc<AtomicBool>,
    watcher: Option<std::thread::JoinHandle<()>>,
}

impl SessionRuntime {
    pub(super) fn start() -> Result<Self, String> {
        let handle = SessionHandle::new();
        let stop = Arc::new(AtomicBool::new(false));
        let watcher_handle = handle.clone();
        let watcher_stop = Arc::clone(&stop);
        let watcher = std::thread::Builder::new()
            .name("remote-session-watchdog".to_owned())
            .spawn(move || session_watchdog(watcher_handle, watcher_stop))
            .map_err(|error| format!("remote session watchdog を開始できません: {error}"))?;
        Ok(Self {
            handle,
            stop,
            watcher: Some(watcher),
        })
    }

    pub(super) fn handle(&self) -> SessionHandle {
        self.handle.clone()
    }
}

impl Drop for SessionRuntime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
    }
}

fn session_watchdog(handle: SessionHandle, stop: Arc<AtomicBool>) {
    let mut sleep_prevented = false;
    while !stop.load(Ordering::Acquire) {
        if let Some(reason) = handle.expire() {
            crate::logger::log(format!(
                "remote_ipc: session_drain_started reason={}",
                match reason {
                    ReleaseReason::LivenessTimeout => "liveness_timeout",
                    ReleaseReason::IdleTimeout => "idle_timeout",
                    ReleaseReason::BackgroundExpired => "background_expired",
                    ReleaseReason::Local => "local",
                    ReleaseReason::Logout => "logout",
                    ReleaseReason::AcquireBarrierTimeout => "acquire_barrier_timeout",
                    ReleaseReason::Superseded => "superseded",
                }
            ));
            handle.notify_ui();
        }
        handle.log_observable_drain_wait();
        let active = handle.snapshot().active.is_some();
        if active != sleep_prevented {
            set_sleep_prevention(active);
            sleep_prevented = active;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    if sleep_prevented {
        set_sleep_prevention(false);
    }
}

#[cfg(windows)]
fn set_sleep_prevention(active: bool) {
    use windows::Win32::System::Power::{
        ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };
    let flags = if active {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    let ok = unsafe { SetThreadExecutionState(flags) }.0 != 0;
    crate::logger::log(format!(
        "remote_ipc: sleep_prevention active={active} result={}",
        if ok { "ok" } else { "error" }
    ));
}

#[cfg(not(windows))]
fn set_sleep_prevention(_active: bool) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_request() -> RemoteWriteRequest {
        RemoteWriteRequest::SetSpread {
            address: mimageviewer_ipc::RemoteAddress::file("C:/Books/book.pdf"),
            spread_mode: mimageviewer_ipc::RemoteSpreadMode::RtlCover,
            reading_direction: mimageviewer_ipc::RemoteReadingDirection::Rtl,
        }
    }

    fn write_requests() -> Vec<RemoteWriteRequest> {
        let container = mimageviewer_ipc::RemoteAddress::file("C:/Books/book.pdf");
        let page = mimageviewer_ipc::RemoteAddress {
            path: "C:/Books/book.pdf".to_owned(),
            subresource: mimageviewer_ipc::RemoteSubresource::PdfPage { page_number: 3 },
        };
        vec![
            write_request(),
            RemoteWriteRequest::SetFinalCoverSpreadPreference {
                address: container.clone(),
                preference: mimageviewer_ipc::RemoteFinalCoverSpreadPreference::On,
            },
            RemoteWriteRequest::RecordReadingProgress {
                address: page.clone(),
                context_address: container.clone(),
                page_index: 3,
                page_number: 4,
                page_count: 10,
                record_resume: true,
                record_history: true,
            },
            RemoteWriteRequest::RecordVideoProgress {
                address: mimageviewer_ipc::RemoteAddress::file("C:/media/movie.mp4"),
                sequence: 1,
                position_secs: 19.5,
                duration_secs: 120.0,
                ended: false,
                has_video: true,
            },
            RemoteWriteRequest::SetRating {
                address: page.clone(),
                stars: 4,
            },
            RemoteWriteRequest::SetBookmark {
                address: page.clone(),
                context_address: container.clone(),
                page_index: 3,
                bookmarked: true,
            },
            RemoteWriteRequest::GetItemState {
                address: page.clone(),
                context_address: container.clone(),
                page_index: 3,
                bookmark_supported: true,
            },
            RemoteWriteRequest::ListBookBookmarks {
                address: page.clone(),
                context_address: container.clone(),
                page_index: 3,
                bookmark_supported: true,
            },
            RemoteWriteRequest::SetBookBookmarkTitle {
                address: page.clone(),
                context_address: container.clone(),
                page_index: 3,
                id: 17,
                title: "要確認".to_owned(),
            },
            RemoteWriteRequest::RemoveBookBookmark {
                address: page.clone(),
                context_address: container.clone(),
                page_index: 3,
                id: 17,
            },
            RemoteWriteRequest::SetAdjustment {
                address: page.clone(),
                scope: mimageviewer_ipc::RemoteAdjustmentScope::Page,
                values: mimageviewer_ipc::RemoteAdjustmentValues {
                    brightness: 12.0,
                    contrast: -4.0,
                    gamma: 1.1,
                    saturation: 5.0,
                    temperature: 2.0,
                    black_point: 3,
                    white_point: 250,
                    midtone: 0.9,
                    auto_mode: None,
                    colorize: mimageviewer_ipc::RemoteColorizeParams::default(),
                    post_filter: None,
                    ai: None,
                },
            },
            RemoteWriteRequest::GetAdjustmentState {
                address: page.clone(),
            },
            RemoteWriteRequest::SetViewTrim {
                address: page.clone(),
                context_address: container.clone(),
                state: serde_json::json!({}),
            },
            RemoteWriteRequest::GetViewTrimState {
                address: page,
                context_address: container.clone(),
            },
            RemoteWriteRequest::SetSortOrder {
                scope: mimageviewer_ipc::RemoteGridScope::Address { address: container },
                sort_order: "FileName".to_owned(),
            },
        ]
    }

    fn peer() -> SessionPeerInfo {
        SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: Some("phone".to_owned()),
        }
    }

    #[test]
    fn local_composition_admission_adopts_before_later_acquire_under_the_same_mutex() {
        let handle = SessionHandle::new();
        let mut owner = None;
        let admitted = handle.with_local_composition_admission(|| {
            assert!(matches!(
                handle.inner.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            ));
            owner = Some(7);
            "prepared"
        });
        assert_eq!(admitted, Ok("prepared"));
        assert_eq!(owner, Some(7));
        assert_eq!(
            handle
                .acquire(SessionAcquireRequest {
                    client_id: "client".to_owned(),
                    peer: peer(),
                })
                .status,
            SessionStatus::Active
        );
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::AcquiringRemote);
        // BeginAcquire remains allowed. The UI close coordinator owns terminal editor close.
        assert_eq!(owner, Some(7));
    }

    #[test]
    fn local_composition_admission_rejects_without_callback_after_acquire_or_abort() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let mut admissions = 0;
        assert_eq!(
            handle.with_local_composition_admission(|| admissions += 1),
            Err(RemoteControlPhase::AcquiringRemote)
        );
        assert!(handle.abort_acquire_barrier(handle.snapshot().generation));
        assert_eq!(
            handle.with_local_composition_admission(|| admissions += 1),
            Err(RemoteControlPhase::DrainingRemote)
        );
        assert_eq!(admissions, 0);
    }

    #[test]
    fn local_composition_admission_registers_save_before_nonblocking_send_and_acquire() {
        let handle = SessionHandle::new();
        let (tx, rx) = mpsc::sync_channel(1);
        let mut tickets = Vec::new();
        assert_eq!(
            handle.with_local_composition_admission(|| {
                tickets.push(11);
                tx.try_send(11).unwrap();
            }),
            Ok(())
        );
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        assert_eq!(tickets, vec![11]);
        assert_eq!(rx.try_recv(), Ok(11));
        assert_eq!(
            handle.with_local_composition_admission(|| tickets.push(12)),
            Err(RemoteControlPhase::AcquiringRemote)
        );
        assert_eq!(tickets, vec![11]);
    }

    #[test]
    fn local_modal_lease_blocks_acquire_without_publishing_remote_ownership() {
        let handle = SessionHandle::new();
        let before = handle.snapshot();
        let lease = handle
            .try_local_modal_lease()
            .expect("local owns admission");
        assert!(handle.try_local_modal_lease().is_none());
        let during = handle.snapshot();
        assert_eq!(during.phase, RemoteControlPhase::Local);
        assert!(during.active.is_none());
        assert_eq!(during.acquisition_sequence, before.acquisition_sequence);
        assert_eq!(
            during.control_return_sequence,
            before.control_return_sequence
        );
        let request = SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        };
        assert_eq!(
            handle.acquire(request.clone()).status,
            SessionStatus::LocalInUse
        );
        assert_eq!(handle.snapshot().generation, before.generation);
        drop(lease);
        assert_eq!(handle.acquire(request).status, SessionStatus::Active);
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::AcquiringRemote);
        assert_eq!(
            handle.snapshot().acquisition_sequence,
            before.acquisition_sequence + 1
        );
    }

    #[test]
    fn folder_zip_modal_notice_belongs_to_the_admission_lease() {
        let handle = SessionHandle::new();
        let notice = "PC で ZIP を作成中です。完了してから接続してください。";
        let lease = handle.try_local_modal_lease_with_notice(notice).unwrap();
        let request = SessionAcquireRequest {
            client_id: "client".into(),
            peer: peer(),
        };
        let response = handle.acquire(request.clone());
        assert_eq!(response.status, SessionStatus::LocalInUse);
        assert_eq!(response.message, notice);
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::Local);
        drop(lease);
        assert_eq!(handle.acquire(request).status, SessionStatus::Active);
    }

    #[test]
    fn remote_acquire_and_drain_deny_local_modal_until_return_to_local() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        assert!(handle.try_local_modal_lease().is_none());
        let generation = handle.snapshot().generation;
        assert!(handle.finish_acquire(generation));
        assert!(handle.try_local_modal_lease().is_none());
        handle.local_disconnect();
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::DrainingRemote);
        assert!(handle.try_local_modal_lease().is_none());
        assert!(handle.complete_app_drain(generation));
        assert!(handle.try_local_modal_lease().is_some());
    }

    #[test]
    fn stale_local_modal_drop_cannot_release_a_new_lease() {
        let handle = SessionHandle::new();
        let old = handle.try_local_modal_lease().unwrap();
        // Simulate a completed owner retaining its RAII value until a later drop.
        // Production callers have one non-Clone lease and cannot duplicate it.
        handle
            .inner
            .lock()
            .unwrap()
            .lifecycle
            .end_local_modal(old.lease_id);
        let new = handle.try_local_modal_lease().unwrap();
        assert_ne!(old.lease_id, new.lease_id);
        drop(old);
        assert!(handle.try_local_modal_lease().is_none());
        assert_eq!(
            handle
                .acquire(SessionAcquireRequest {
                    client_id: "client".to_owned(),
                    peer: peer(),
                })
                .status,
            SessionStatus::LocalInUse
        );
        drop(new);
        assert!(handle.try_local_modal_lease().is_some());
    }

    #[test]
    fn retired_admission_stays_absorbing_after_local_modal_drop() {
        let handle = SessionHandle::new();
        let lease = handle.try_local_modal_lease().unwrap();
        handle.retire_app_admission();
        drop(lease);
        assert!(handle.try_local_modal_lease().is_none());
        assert_eq!(
            handle
                .acquire(SessionAcquireRequest {
                    client_id: "client".to_owned(),
                    peer: peer(),
                })
                .status,
            SessionStatus::LocalInUse
        );
        let snapshot = handle.snapshot();
        assert_eq!(snapshot.phase, RemoteControlPhase::Local);
        assert!(snapshot.active.is_none());
        assert_eq!(snapshot.acquisition_sequence, 0);
    }

    #[test]
    fn local_modal_lease_ids_never_wrap_or_reuse() {
        let handle = SessionHandle::new();
        handle.inner.lock().unwrap().next_local_modal_lease = u64::MAX;
        assert!(handle.try_local_modal_lease().is_none());
        assert_eq!(
            handle.inner.lock().unwrap().lifecycle.owner,
            RemoteControlOwner::Local
        );
    }

    #[test]
    fn raw_window_terminal_at_shared_drain_logout_supersede_liveness_idle_and_retire() {
        use super::super::raw_flights::tests::FakeSubmitter;
        use mimageviewer_ipc::{RawPrefetchWindowRequest, RawPrefetchWindowStatus};
        for reason in [
            ReleaseReason::Logout,
            ReleaseReason::Superseded,
            ReleaseReason::LivenessTimeout,
            ReleaseReason::IdleTimeout,
            ReleaseReason::Local,
            ReleaseReason::AcquireBarrierTimeout,
        ] {
            let registry = super::super::raw_prefetch::RemoteRawPrefetchRegistry::new(
                Arc::new(FakeSubmitter::default()).s2c(),
            );
            let mut state = SessionStateMachine {
                raw_prefetch: Arc::downgrade(&registry),
                ..Default::default()
            };
            acquire(&mut state, Duration::ZERO);
            let owner = state_owner(&state, "client");
            let request = |generation| RawPrefetchWindowRequest {
                window_generation: generation,
                entries: vec![],
            };
            assert_eq!(
                registry.declare(&owner.session_id, request(1)).status,
                RawPrefetchWindowStatus::Accepted
            );
            match reason {
                ReleaseReason::Logout => {
                    state.logout(Duration::from_secs(1), &owner);
                }
                ReleaseReason::Superseded => {
                    state.acquire(
                        Duration::from_secs(1),
                        0,
                        SessionAcquireRequest {
                            client_id: "new-client".to_owned(),
                            peer: peer(),
                        },
                    );
                }
                ReleaseReason::LivenessTimeout => {
                    assert_eq!(state.expire(LIVENESS_TIMEOUT), Some(reason));
                }
                ReleaseReason::IdleTimeout => {
                    state.active.as_mut().unwrap().last_ping = IDLE_TIMEOUT;
                    assert_eq!(state.expire(IDLE_TIMEOUT), Some(reason));
                }
                ReleaseReason::Local => {
                    state.retire_app(Duration::from_secs(1));
                }
                ReleaseReason::AcquireBarrierTimeout => {
                    state.begin_drain(reason, Duration::from_secs(1));
                }
                _ => unreachable!(),
            }
            assert_eq!(
                registry.declare(&owner.session_id, request(2)).status,
                RawPrefetchWindowStatus::Terminal,
                "{reason:?}"
            );
        }
    }

    #[test]
    fn raw_window_connection_loss_preserves_session_generation_and_mailbox() {
        use super::super::raw_flights::tests::FakeSubmitter;
        use mimageviewer_ipc::{RawPrefetchWindowRequest, RawPrefetchWindowStatus};
        let registry = super::super::raw_prefetch::RemoteRawPrefetchRegistry::new(
            Arc::new(FakeSubmitter::default()).s2c(),
        );
        let handle = SessionHandle::new();
        handle.install_raw_prefetch(&registry);
        let response = handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let session = response.session_id.unwrap();
        handle.remote_web_connected(1);
        handle.remote_web_connected(2);
        registry.declare(
            &session,
            RawPrefetchWindowRequest {
                window_generation: 11,
                entries: vec![],
            },
        );
        handle.remote_web_disconnected(1);
        handle.remote_web_disconnected(2);
        assert_eq!(
            registry
                .declare(
                    &session,
                    RawPrefetchWindowRequest {
                        window_generation: 11,
                        entries: vec![]
                    }
                )
                .status,
            RawPrefetchWindowStatus::Duplicate
        );
        assert_eq!(
            registry
                .declare(
                    &session,
                    RawPrefetchWindowRequest {
                        window_generation: 12,
                        entries: vec![]
                    }
                )
                .status,
            RawPrefetchWindowStatus::Accepted
        );
    }

    fn state_owner(state: &SessionStateMachine, client_id: &str) -> RemoteSessionIdentity {
        let active = state
            .active
            .as_ref()
            .filter(|active| active.client_id == client_id)
            .expect("test client owns the active session");
        RemoteSessionIdentity {
            client_id: active.client_id.clone(),
            session_id: active.session_id.clone(),
        }
    }

    fn missing_owner(client_id: &str) -> RemoteSessionIdentity {
        RemoteSessionIdentity {
            client_id: client_id.to_owned(),
            session_id: "0123456789abcdef0123456789abcdef".to_owned(),
        }
    }

    fn acquire(state: &mut SessionStateMachine, now: Duration) {
        assert_eq!(
            state
                .acquire(
                    now,
                    1,
                    SessionAcquireRequest {
                        client_id: "client".to_owned(),
                        peer: peer(),
                    },
                )
                .status,
            SessionStatus::Active
        );
        assert!(state.finish_acquire(state.generation));
    }

    #[test]
    fn drain_wait_diagnostic_is_delayed_and_rate_limited() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        state.local_disconnect();

        assert!(
            state
                .drain_wait_diagnostic(Duration::from_secs(2))
                .is_none()
        );
        let diagnostic = state
            .drain_wait_diagnostic(Duration::from_secs(3))
            .expect("three-second drain diagnostic");
        assert_eq!(diagnostic.0, ReleaseReason::Local);
        assert_eq!(diagnostic.1, Duration::from_secs(3));
        assert_eq!(
            (diagnostic.2, diagnostic.3, diagnostic.4, diagnostic.5),
            (false, 0, 0, 0)
        );
        assert!(
            state
                .drain_wait_diagnostic(Duration::from_secs(12))
                .is_none()
        );
        assert!(
            state
                .drain_wait_diagnostic(Duration::from_secs(13))
                .is_some()
        );
    }

    #[test]
    #[cfg(windows)]
    fn effetune_auto_remote_round_trip_publishes_at_each_canonical_transition() {
        let controller = crate::effetune::EffetuneController::new();
        let gate = controller.gui_gate().unwrap();
        gate.set_auto_factor(
            crate::effetune::gui_gate::AutoSuppression::SettingOff,
            false,
        );
        gate.set_auto_factor(
            crate::effetune::gui_gate::AutoSuppression::RootHidden,
            false,
        );
        let mut state = SessionStateMachine::default();
        state.gui_gate = Some(Arc::downgrade(&gate));
        let success = gate.auto_snapshot();
        assert!(success.allowed);
        state
            .transition_lifecycle(RemoteControlTransition::BeginAcquire)
            .unwrap();
        assert!(!gate.auto_snapshot().allowed);
        let acquisition_revision = gate.auto_snapshot().revision;
        state
            .transition_lifecycle(RemoteControlTransition::FinishAcquire)
            .unwrap();
        state
            .transition_lifecycle(RemoteControlTransition::BeginDrain)
            .unwrap();
        assert!(!gate.auto_snapshot().allowed);
        state
            .transition_lifecycle(RemoteControlTransition::FinishDrain)
            .unwrap();
        assert!(gate.auto_snapshot().allowed);
        assert!(gate.auto_snapshot().revision > acquisition_revision);
        assert_ne!(gate.auto_snapshot(), success);
    }

    #[test]
    #[cfg(windows)]
    fn effetune_auto_remote_gate_registration_and_detach_revoke_old_facts() {
        let controller = crate::effetune::EffetuneController::new();
        let gate = controller.gui_gate().unwrap();
        gate.set_auto_factor(
            crate::effetune::gui_gate::AutoSuppression::SettingOff,
            false,
        );
        gate.set_auto_factor(
            crate::effetune::gui_gate::AutoSuppression::RootHidden,
            false,
        );
        let handle = SessionHandle::new();
        let before = gate.auto_snapshot();
        handle.set_gui_gate(Some(gate.clone()));
        assert_ne!(gate.auto_snapshot(), before);
        let attached = gate.auto_snapshot();
        handle.set_gui_gate(None);
        assert_ne!(gate.auto_snapshot(), attached);
        assert!(gate.auto_snapshot().allowed);
        handle.set_gui_gate(Some(gate.clone()));
        assert_ne!(gate.auto_snapshot(), attached);
    }

    #[test]
    fn remote_control_lifecycle_has_one_valid_linear_path() {
        let mut lifecycle = RemoteControlLifecycle::default();
        assert_eq!(lifecycle.phase(), RemoteControlPhase::Local);
        assert!(!lifecycle.phase().blocks_local_control());
        assert!(
            lifecycle
                .transition(RemoteControlTransition::BeginAcquire)
                .is_ok()
        );
        assert_eq!(lifecycle.phase(), RemoteControlPhase::AcquiringRemote);
        assert!(lifecycle.phase().blocks_local_control());
        assert!(!lifecycle.phase().accepts_remote_work());
        assert!(
            lifecycle
                .transition(RemoteControlTransition::FinishAcquire)
                .is_ok()
        );
        assert_eq!(lifecycle.phase(), RemoteControlPhase::RemoteActive);
        assert!(lifecycle.phase().accepts_remote_work());
        assert!(
            lifecycle
                .transition(RemoteControlTransition::BeginDrain)
                .is_ok()
        );
        assert_eq!(lifecycle.phase(), RemoteControlPhase::DrainingRemote);
        assert!(lifecycle.phase().blocks_local_control());
        assert!(!lifecycle.phase().accepts_remote_work());
        assert!(
            lifecycle
                .transition(RemoteControlTransition::FinishDrain)
                .is_ok()
        );
        assert_eq!(lifecycle.phase(), RemoteControlPhase::Local);
    }

    #[test]
    fn remote_control_lifecycle_rejects_skipped_and_duplicate_transitions() {
        let mut lifecycle = RemoteControlLifecycle::default();
        assert!(
            lifecycle
                .transition(RemoteControlTransition::FinishAcquire)
                .is_err()
        );
        assert!(
            lifecycle
                .transition(RemoteControlTransition::BeginDrain)
                .is_err()
        );
        assert!(
            lifecycle
                .transition(RemoteControlTransition::FinishDrain)
                .is_err()
        );
        assert!(
            lifecycle
                .transition(RemoteControlTransition::BeginAcquire)
                .is_ok()
        );
        assert!(
            lifecycle
                .transition(RemoteControlTransition::BeginAcquire)
                .is_err()
        );
        assert!(
            lifecycle
                .transition(RemoteControlTransition::FinishDrain)
                .is_err()
        );
        assert!(
            lifecycle
                .transition(RemoteControlTransition::BeginDrain)
                .is_ok()
        );
        assert!(
            lifecycle
                .transition(RemoteControlTransition::FinishAcquire)
                .is_err()
        );
        assert!(
            lifecycle
                .transition(RemoteControlTransition::BeginDrain)
                .is_err()
        );
        assert!(
            lifecycle
                .transition(RemoteControlTransition::FinishDrain)
                .is_ok()
        );
    }

    #[test]
    fn nonterminal_ai_detaches_on_liveness_and_same_client_recovers_it() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);

        assert_eq!(state.expire_with_long_jobs(LIVENESS_TIMEOUT, true), None);
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::RemoteActive);
        assert!(matches!(
            state.active.as_ref().map(|active| active.presence),
            Some(RemoteClientPresence::Detached { .. })
        ));

        let owner = state_owner(&state, "client");
        assert!(state.note_long_job_client_seen(LIVENESS_TIMEOUT + Duration::from_secs(1), &owner));
        assert!(matches!(
            state.active.as_ref().map(|active| active.presence),
            Some(RemoteClientPresence::Foreground)
        ));
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::RemoteActive);
    }

    #[test]
    fn nonterminal_ai_background_expiry_enters_typed_drain() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);

        assert_eq!(
            state.expire_with_long_jobs(IDLE_TIMEOUT, true),
            Some(ReleaseReason::BackgroundExpired)
        );
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::DrainingRemote);
        assert_eq!(state.drain_reason, Some(ReleaseReason::BackgroundExpired));
    }

    #[test]
    fn final_drain_without_active_payload_returns_local_exactly_once() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        state.local_disconnect();
        let draining_generation = state.generation;
        let control_before = state.control_return_sequence;

        // This reproduces the broken intermediate state seen in dev-runtime: the session
        // payload was already taken while the typed lifecycle still said DrainingRemote.
        let _detached_payload = state.active.take().expect("active session payload");

        assert!(state.complete_app_drain(draining_generation));
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::Local);
        assert!(!state.lifecycle.phase().blocks_local_control());
        assert_eq!(
            state.control_return_sequence,
            control_before.wrapping_add(1)
        );

        let released_generation = state.generation;
        assert!(!state.complete_app_drain(released_generation));
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::Local);
        assert_eq!(
            state.control_return_sequence,
            control_before.wrapping_add(1),
            "a completed drain must not publish control return twice"
        );
    }

    #[test]
    fn remote_bridge_uses_the_shared_runtime_owner() {
        let runtime = crate::ai::runtime::AiRuntimeInitOwner::new();
        let bridge = RemoteAiExecutionBridge::new(
            Arc::clone(&runtime),
            Arc::new(crate::ai::model_manager::ModelManager::new()),
            0,
            crate::mangajanai_addon::SnapshotSource::fixed(crate::mangajanai_addon::Snapshot {
                generation: 0,
                state: crate::mangajanai_addon::InstallationState::Missing,
            }),
        );
        assert!(Arc::ptr_eq(&bridge.runtime, &runtime));
        assert!(bridge.ready_runtime().is_none());
    }

    #[test]
    fn remote_runtime_wait_stops_on_request_cancel_without_mutating_owner() {
        let runtime = crate::ai::runtime::AiRuntimeInitOwner::new();
        let bridge = RemoteAiExecutionBridge::new(
            Arc::clone(&runtime),
            Arc::new(crate::ai::model_manager::ModelManager::new()),
            0,
            crate::mangajanai_addon::SnapshotSource::fixed(crate::mangajanai_addon::Snapshot {
                generation: 0,
                state: crate::mangajanai_addon::InstallationState::Missing,
            }),
        );
        let cancel = AtomicBool::new(true);
        assert!(bridge.resources_for_remote(&cancel).is_none());
        assert!(matches!(
            runtime.snapshot(),
            crate::ai::runtime::AiRuntimeInitSnapshot::Dormant
        ));
    }

    #[test]
    fn queued_operation_waits_for_acquire_barrier_and_wakes_on_activation() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let generation = handle.snapshot().generation;
        let owner = handle.owner_for_test("client");
        let operation = handle.begin_operation(&owner, "queued".to_owned()).unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = operation.wait_until_active();
            let _ = tx.send(result.as_ref().map(|_| ()).map_err(|value| value.status));
            operation.finish(result.is_ok());
        });

        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(20)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(handle.finish_acquire(generation));
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), Ok(()));
        worker.join().unwrap();
    }

    #[test]
    fn bounded_operation_wait_ends_while_acquire_barrier_remains_closed() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let owner = handle.owner_for_test("client");
        let operation = handle
            .begin_operation(&owner, "queued start".to_owned())
            .unwrap();

        assert!(
            !operation
                .wait_until_active_for(Duration::from_millis(10))
                .unwrap()
        );
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::AcquiringRemote);
        operation.finish(false);
    }

    #[test]
    fn acquire_barrier_timeout_drains_instead_of_forcing_remote_active() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let generation = handle.snapshot().generation;
        let owner = handle.owner_for_test("client");

        assert!(handle.abort_acquire_barrier(generation));
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::DrainingRemote);
        assert!(!handle.finish_acquire(generation));
        assert!(handle.complete_app_drain(generation));
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::Local);

        let response = handle.ping(&SessionPingRequest {
            owner,
            user_active: false,
            media_playing: false,
        });
        assert_eq!(response.status, SessionStatus::LocalInUse);
        assert!(response.message.contains("安全に停止できなかった"));
    }

    #[test]
    fn liveness_timeout_releases_session() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let owner = state_owner(&state, "client");
        assert_eq!(
            state
                .ping(
                    LIVENESS_TIMEOUT,
                    &SessionPingRequest {
                        owner,
                        user_active: false,
                        media_playing: false,
                    },
                )
                .status,
            SessionStatus::Expired
        );
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::DrainingRemote);
        assert_eq!(state.drain_reason, Some(ReleaseReason::LivenessTimeout));
        assert!(state.active.is_some());
        assert!(state.complete_app_drain(state.generation));
        assert!(state.active.is_none());
    }

    #[test]
    fn idle_timeout_releases_only_when_not_playing() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let almost_liveness = LIVENESS_TIMEOUT - Duration::from_secs(1);
        let mut now = Duration::ZERO;
        while now < IDLE_TIMEOUT {
            now += almost_liveness;
            let response = state.ping(
                now,
                &SessionPingRequest {
                    owner: state_owner(&state, "client"),
                    user_active: false,
                    media_playing: true,
                },
            );
            assert_eq!(response.status, SessionStatus::Active);
        }
        assert_eq!(state.expire(now), None);
        state.ping(
            now,
            &SessionPingRequest {
                owner: state_owner(&state, "client"),
                user_active: false,
                media_playing: false,
            },
        );
        assert_eq!(state.expire(now), Some(ReleaseReason::IdleTimeout));
    }

    fn register_test_stream(
        state: &mut SessionStateMachine,
        now: Duration,
    ) -> (u64, u64, Arc<AtomicBool>) {
        let owner = state_owner(state, "client");
        let generation = state.streaming_owner(now, &owner).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let registration = state
            .register_streaming(now, generation, "client", Arc::clone(&cancel))
            .unwrap();
        (generation, registration, cancel)
    }

    #[test]
    fn ownership_loss_cancels_video_or_audio_registered_streaming() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        // Registrations intentionally carry no media-kind branch. The same cancellation flag
        // therefore owns both AV and audio-only generations.
        let (_, _, cancel) = register_test_stream(&mut state, Duration::ZERO);

        state.acquire(
            Duration::from_secs(1),
            2,
            SessionAcquireRequest {
                client_id: "other-client".to_owned(),
                peer: peer(),
            },
        );

        assert!(cancel.load(Ordering::Acquire));
    }

    #[test]
    fn local_control_return_cancels_registered_streaming() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let (generation, registration, cancel) = register_test_stream(&mut state, Duration::ZERO);

        state.local_disconnect();

        assert!(cancel.load(Ordering::Acquire));
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::DrainingRemote);
        assert!(state.active.is_some());
        assert!(!state.complete_app_drain(state.generation));
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::DrainingRemote);
        assert!(!state.unregister_streaming(generation, registration));
        assert!(state.finish_streaming_worker(generation, registration));
        assert!(state.active.is_none());
        assert_eq!(state.last_release_reason, Some(ReleaseReason::Local));
    }

    #[test]
    fn next_owner_cannot_start_streaming_before_previous_worker_unregisters() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let old_owner = state_owner(&state, "client");
        let (old_generation, old_registration, old_cancel) =
            register_test_stream(&mut state, Duration::ZERO);

        state.local_disconnect();
        assert!(old_cancel.load(Ordering::Acquire));
        assert!(!state.complete_app_drain(old_generation));
        assert_eq!(
            state
                .acquire(
                    Duration::from_secs(1),
                    2,
                    SessionAcquireRequest {
                        client_id: "next-client".to_owned(),
                        peer: peer(),
                    },
                )
                .status,
            SessionStatus::LocalInUse
        );
        assert_eq!(state.drain_reason, Some(ReleaseReason::Local));
        let old_owner_status = state.ping(
            Duration::from_secs(1),
            &SessionPingRequest {
                owner: old_owner,
                user_active: false,
                media_playing: false,
            },
        );
        assert_eq!(old_owner_status.status, SessionStatus::LocalInUse);
        assert!(old_owner_status.message.contains("本体で切断"));

        assert!(!state.unregister_streaming(old_generation, old_registration));
        assert!(state.finish_streaming_worker(old_generation, old_registration));
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::Local);
        assert_eq!(
            state
                .acquire(
                    Duration::from_secs(2),
                    3,
                    SessionAcquireRequest {
                        client_id: "next-client".to_owned(),
                        peer: peer(),
                    },
                )
                .status,
            SessionStatus::Active
        );
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::AcquiringRemote);
        assert!(state.finish_acquire(state.generation));
        let owner = state_owner(&state, "next-client");
        let new_generation = state
            .streaming_owner(Duration::from_secs(2), &owner)
            .unwrap();
        let new_cancel = Arc::new(AtomicBool::new(false));
        state
            .register_streaming(
                Duration::from_secs(2),
                new_generation,
                "next-client",
                Arc::clone(&new_cancel),
            )
            .unwrap();
        assert!(!new_cancel.load(Ordering::Acquire));
    }

    #[test]
    fn liveness_timeout_cancels_registered_streaming() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let (_, _, cancel) = register_test_stream(&mut state, Duration::ZERO);

        assert_eq!(
            state.expire(LIVENESS_TIMEOUT),
            Some(ReleaseReason::LivenessTimeout)
        );
        assert!(cancel.load(Ordering::Acquire));
    }

    #[test]
    fn paused_streaming_idle_timeout_cancels_even_when_segment_fetches_keep_liveness() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let (generation, registration, cancel) = register_test_stream(&mut state, Duration::ZERO);
        assert_eq!(
            state.set_streaming_playing(generation, registration, false),
            Ok(())
        );

        let mut now = Duration::from_secs(30);
        while now < IDLE_TIMEOUT {
            assert!(state.note_segment_fetch(now, generation, registration));
            now += Duration::from_secs(30);
        }
        assert_eq!(state.expire(IDLE_TIMEOUT), Some(ReleaseReason::IdleTimeout));
        assert!(cancel.load(Ordering::Acquire));
    }

    #[test]
    fn playing_streaming_suppresses_idle_and_segment_fetch_counts_for_liveness() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let (generation, registration, cancel) = register_test_stream(&mut state, Duration::ZERO);

        let mut now = Duration::from_secs(30);
        while now <= IDLE_TIMEOUT + Duration::from_secs(30) {
            assert!(state.note_segment_fetch(now, generation, registration));
            assert_eq!(state.expire(now), None);
            now += Duration::from_secs(30);
        }
        assert!(!cancel.load(Ordering::Acquire));
    }

    #[test]
    fn completed_worker_keeps_the_stream_control_registration() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let (generation, registration, _) = register_test_stream(&mut state, Duration::ZERO);

        assert!(!state.finish_streaming_worker(generation, registration));
        assert_eq!(
            state.set_streaming_playing(generation, registration, false),
            Ok(())
        );
        assert!(state.note_segment_fetch(Duration::from_secs(1), generation, registration));
        assert!(state.snapshot().active.unwrap().streaming);
    }

    #[test]
    fn stream_control_failures_identify_the_broken_ownership_boundary() {
        let mut state = SessionStateMachine::default();
        assert_eq!(
            state.set_streaming_playing(0, 1, false),
            Err(RemoteStreamingControlError::SessionMissing)
        );

        acquire(&mut state, Duration::ZERO);
        let (generation, registration, _) = register_test_stream(&mut state, Duration::ZERO);
        assert_eq!(
            state.set_streaming_playing(generation.wrapping_add(1), registration, false),
            Err(RemoteStreamingControlError::SessionGenerationMismatch)
        );
        assert_eq!(
            state.set_streaming_playing(generation, registration.wrapping_add(1), false),
            Err(RemoteStreamingControlError::RegistrationMismatch)
        );
        assert!(!state.unregister_streaming(generation, registration));
        assert_eq!(
            state.set_streaming_playing(generation, registration, false),
            Err(RemoteStreamingControlError::RegistrationMissing)
        );
    }

    #[test]
    fn api_request_counts_as_activity() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let now = IDLE_TIMEOUT - Duration::from_secs(1);
        for seconds in (30..now.as_secs()).step_by(30) {
            assert_eq!(
                state
                    .ping(
                        Duration::from_secs(seconds),
                        &SessionPingRequest {
                            owner: state_owner(&state, "client"),
                            user_active: false,
                            media_playing: false,
                        },
                    )
                    .status,
                SessionStatus::Active
            );
        }
        let owner = state_owner(&state, "client");
        let (generation, token, _cancel) = state
            .begin_operation(now, &owner, "一覧を取得中".to_owned())
            .unwrap();
        state.finish_operation(generation, token, true);
        assert_eq!(state.expire(now + Duration::from_secs(2)), None);
    }

    #[test]
    fn remote_can_reacquire_after_local_disconnect() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        state.local_disconnect();
        let owner = state_owner(&state, "client");
        assert_eq!(
            state
                .begin_operation(Duration::from_secs(1), &owner, "test".to_owned())
                .unwrap_err()
                .status,
            SessionStatus::LocalInUse
        );
        assert!(state.complete_app_drain(state.generation));
        acquire(&mut state, Duration::from_secs(2));
        let owner = state_owner(&state, "client");
        assert!(
            state
                .begin_operation(Duration::from_secs(3), &owner, "test".to_owned())
                .is_ok()
        );
    }

    #[test]
    fn browser_logout_revokes_the_current_owner_and_releases_control() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let owner = state_owner(&state, "client");

        let response = state.logout(Duration::from_secs(1), &owner);

        assert_eq!(response.status, SessionStatus::Expired);
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::DrainingRemote);
        assert_eq!(state.drain_reason, Some(ReleaseReason::Logout));
        assert!(state.complete_app_drain(state.generation));
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::Local);
        assert!(state.active.is_none());
        assert_eq!(state.last_release_reason, Some(ReleaseReason::Logout));
    }

    #[test]
    fn browser_logout_cannot_release_another_owner() {
        let mut state = SessionStateMachine::default();
        acquire(&mut state, Duration::ZERO);
        let mut owner = state_owner(&state, "client");
        owner.session_id = "00000000000000000000000000000000".to_owned();

        let response = state.logout(Duration::from_secs(1), &owner);

        assert_eq!(response.status, SessionStatus::Superseded);
        assert_eq!(state.lifecycle.phase(), RemoteControlPhase::RemoteActive);
        assert!(state.active.is_some());
    }

    #[test]
    fn write_without_session_is_rejected_before_ui_queue() {
        for request in write_requests() {
            let handle = SessionHandle::new();
            let owner = missing_owner("client");
            let response = match handle
                .begin_operation(&owner, format!("{} を適用中", request.kind_name()))
            {
                Ok(_) => panic!(
                    "{} unexpectedly acquired a missing session",
                    request.kind_name()
                ),
                Err(response) => response,
            };
            assert_eq!(
                response.status,
                SessionStatus::NotAcquired,
                "{}",
                request.kind_name()
            );
            assert!(handle.take_pending_writes().is_empty());
        }
    }

    #[test]
    fn every_write_kind_reaches_ui_and_returns_its_application_result() {
        for request in write_requests() {
            let kind = request.kind_name();
            let handle = SessionHandle::new();
            handle.acquire(SessionAcquireRequest {
                client_id: "client".to_owned(),
                peer: peer(),
            });
            let worker_handle = handle.clone();
            let worker = std::thread::spawn(move || {
                let owner = worker_handle.owner_for_test("client");
                let operation = worker_handle
                    .begin_operation(&owner, format!("{kind} を適用中"))
                    .unwrap();
                worker_handle.submit_write(request, operation)
            });
            let deadline = Instant::now() + Duration::from_secs(1);
            let claimed = loop {
                if let Some(claimed) = handle.take_pending_writes().pop() {
                    break claimed;
                }
                assert!(Instant::now() < deadline, "{kind}");
                std::thread::yield_now();
            };
            assert_eq!(claimed.request().kind_name(), kind);
            assert_eq!(claimed.ownership_response().status, SessionStatus::Active);
            claimed.complete(UiWriteOutcome::Write(RemoteWriteResponse::Success(
                mimageviewer_ipc::RemoteWriteResult::applied(),
            )));
            assert!(matches!(
                worker.join().unwrap(),
                UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
            ));
        }
    }

    #[test]
    fn book_resume_read_reaches_the_same_bounded_ui_queue() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let worker_handle = handle.clone();
        let worker = std::thread::spawn(move || {
            worker_handle.read_book_resume(std::path::Path::new("C:/books/book.zip"))
        });

        let claimed = loop {
            if let Some(request) = handle.take_pending_ui_requests().pop() {
                break request;
            }
            std::thread::yield_now();
        };
        let ClaimedRemoteUiRequest::BookResumeRead(read) = claimed else {
            panic!("book resume read was routed as a write")
        };
        assert_eq!(
            read.key(),
            &crate::book_resume_key::BookResumeKey::legacy(std::path::Path::new(
                "C:/books/book.zip"
            ))
        );
        read.complete(Some(7));
        assert_eq!(worker.join().unwrap(), Ok(Some(7)));
    }

    #[test]
    fn section1675_inner_resume_read_keeps_typed_key_through_bounded_queue() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".into(),
            peer: peer(),
        });
        let key = crate::book_resume_key::BookResumeKey::archive(
            std::path::Path::new("C:/books/outer.zip"),
            &["A".into(), "inner.zip".into()],
        )
        .unwrap();
        let expected_key = key.clone();
        let producer = handle.clone();
        let worker = std::thread::spawn(move || producer.read_book_position_key(&key));
        let deadline = Instant::now() + Duration::from_secs(5);
        let claimed = loop {
            if let Some(request) = handle.take_pending_ui_requests().pop() {
                break request;
            }
            assert!(
                Instant::now() < deadline,
                "typed resume read was not queued"
            );
            std::thread::yield_now();
        };
        let ClaimedRemoteUiRequest::BookResumeRead(read) = claimed else {
            panic!("wrong read request");
        };
        assert_eq!(read.key(), &expected_key);
        let saved = crate::book_resume_db::ReadingPosition {
            page: 4,
            identity: Some(crate::book_resume_db::PageIdentity::Archive {
                container: "c:/books/outer.zip".into(),
                entry_name: "A/inner.zip/05.jpg".into(),
            }),
        };
        read.complete_position(Some(saved.clone()));
        assert_eq!(worker.join().unwrap(), Ok(Some(saved)));
    }

    #[test]
    fn every_write_kind_is_rejected_if_ownership_is_lost_before_ui_apply() {
        for request in write_requests() {
            let kind = request.kind_name();
            let handle = SessionHandle::new();
            handle.acquire(SessionAcquireRequest {
                client_id: "client".to_owned(),
                peer: peer(),
            });
            let worker_handle = handle.clone();
            let worker = std::thread::spawn(move || {
                let owner = worker_handle.owner_for_test("client");
                let operation = worker_handle
                    .begin_operation(&owner, format!("{kind} を適用中"))
                    .unwrap();
                worker_handle.submit_write(request, operation)
            });
            let deadline = Instant::now() + Duration::from_secs(1);
            let claimed = loop {
                if let Some(claimed) = handle.take_pending_writes().pop() {
                    break claimed;
                }
                assert!(Instant::now() < deadline, "{kind}");
                std::thread::yield_now();
            };
            handle.local_disconnect();
            let ownership = claimed.ownership_response();
            assert_eq!(ownership.status, SessionStatus::LocalInUse, "{kind}");
            claimed.complete(UiWriteOutcome::Session(ownership));
            assert!(matches!(
                worker.join().unwrap(),
                UiWriteOutcome::Session(SessionResponse {
                    status: SessionStatus::LocalInUse,
                    ..
                })
            ));
        }
    }

    #[test]
    fn ui_claimed_write_returns_its_application_result() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let worker_handle = handle.clone();
        let worker = std::thread::spawn(move || {
            let owner = worker_handle.owner_for_test("client");
            let operation = worker_handle
                .begin_operation(&owner, "見開き設定を書き込み中".to_owned())
                .unwrap();
            worker_handle.submit_write(write_request(), operation)
        });
        let deadline = Instant::now() + Duration::from_secs(1);
        let claimed = loop {
            if let Some(claimed) = handle.take_pending_writes().pop() {
                break claimed;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert_eq!(claimed.ownership_response().status, SessionStatus::Active);
        claimed.complete(UiWriteOutcome::Write(RemoteWriteResponse::Success(
            mimageviewer_ipc::RemoteWriteResult::applied(),
        )));
        assert!(matches!(
            worker.join().unwrap(),
            UiWriteOutcome::Write(RemoteWriteResponse::Success(_))
        ));
    }

    #[test]
    fn ui_write_timeout_cancels_before_late_drain() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let owner = handle.owner_for_test("client");
        let operation = handle
            .begin_operation(&owner, "見開き設定を書き込み中".to_owned())
            .unwrap();
        let outcome =
            handle.submit_write_with_timeout(write_request(), operation, Duration::from_millis(10));
        assert!(matches!(
            outcome,
            UiWriteOutcome::Write(RemoteWriteResponse::Error(RemoteWriteError {
                code: RemoteWriteErrorCode::UiTimeout,
                ..
            }))
        ));
        assert!(handle.take_pending_writes().is_empty());
    }

    #[test]
    fn in_flight_operation_observes_local_disconnect() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let generation = handle.snapshot().generation;
        let owner = handle.owner_for_test("client");
        let operation = handle.begin_operation(&owner, "test".to_owned()).unwrap();
        let cancel = operation.cancel_flag();
        handle.local_disconnect();
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::DrainingRemote);
        assert!(handle.snapshot().active.is_some());
        assert!(cancel.load(Ordering::Acquire));
        assert_eq!(
            operation.ownership_response().status,
            SessionStatus::LocalInUse
        );
        assert!(!handle.complete_app_drain(generation));
        operation.finish(false);
        let released = handle.snapshot();
        assert_eq!(released.phase, RemoteControlPhase::Local);
        assert!(released.active.is_none());
        assert_eq!(released.control_return_sequence, 1);
    }

    #[test]
    fn final_drain_closes_ui_enqueue_before_one_time_queue_take() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let generation = handle.snapshot().generation;
        let owner = handle.owner_for_test("client");
        let operation = handle
            .begin_operation(&owner, "late write".to_owned())
            .unwrap();
        let worker_handle = handle.clone();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (resume_tx, resume_rx) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            ready_tx.send(()).unwrap();
            resume_rx.recv().unwrap();
            worker_handle.submit_write(write_request(), operation)
        });
        ready_rx.recv_timeout(Duration::from_secs(1)).unwrap();

        handle.local_disconnect();
        assert!(
            handle
                .close_ui_request_admission_and_take_pending()
                .is_empty()
        );
        assert!(!handle.complete_app_drain(generation));
        resume_tx.send(()).unwrap();

        assert!(matches!(
            worker.join().unwrap(),
            UiWriteOutcome::Write(RemoteWriteResponse::Error(RemoteWriteError {
                code: RemoteWriteErrorCode::Internal,
                ..
            }))
        ));
        assert!(handle.take_pending_ui_requests().is_empty());
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::Local);
    }

    #[test]
    fn app_retire_is_absorbing_after_old_generation_drains() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "old".to_owned(),
            peer: peer(),
        });
        let generation = handle.snapshot().generation;
        let old_owner = handle.owner_for_test("old");
        let operation = handle
            .begin_operation(&old_owner, "old request".to_owned())
            .unwrap();

        assert_eq!(handle.retire_app_admission(), generation);
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::DrainingRemote);
        assert!(!handle.complete_app_drain(generation));
        operation.finish(false);
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::Local);

        let response = handle.acquire(SessionAcquireRequest {
            client_id: "late".to_owned(),
            peer: peer(),
        });
        assert_ne!(response.status, SessionStatus::Active);
        assert_eq!(handle.snapshot().generation, generation.wrapping_add(1));
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::Local);
    }

    #[test]
    fn app_drop_fallback_terminals_pending_write_read_and_video_before_ack() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        let generation = handle.snapshot().generation;
        let owner = handle.owner_for_test("client");

        let write_operation = handle.begin_operation(&owner, "write".to_owned()).unwrap();
        let write_dispatch = Arc::new(UiRequestDispatch::pending());
        let (write_tx, write_rx) = mpsc::sync_channel(1);
        handle
            .try_enqueue_ui_request(
                QueuedRemoteUiRequest::Write(QueuedRemoteWrite {
                    request: RemoteWritePayload::Request(write_request()),
                    composition_admission: Default::default(),
                    operation: write_operation,
                    reply: write_tx,
                    dispatch: write_dispatch,
                }),
                Some(generation),
            )
            .unwrap();

        let read_dispatch = Arc::new(UiRequestDispatch::pending());
        let (read_tx, read_rx) = mpsc::sync_channel(1);
        handle
            .try_enqueue_ui_request(
                QueuedRemoteUiRequest::BookResumeRead(QueuedBookResumeRead {
                    key: crate::book_resume_key::BookResumeKey::legacy(std::path::Path::new(
                        r"C:\books\book.zip",
                    )),
                    reply: read_tx,
                    dispatch: read_dispatch,
                }),
                None,
            )
            .unwrap();

        let video_operation = handle.begin_operation(&owner, "video".to_owned()).unwrap();
        let video_dispatch = Arc::new(UiRequestDispatch::pending());
        let (video_tx, video_rx) = mpsc::sync_channel(1);
        handle
            .try_enqueue_ui_request(
                QueuedRemoteUiRequest::VideoStream(QueuedVideoStreamUiRequest {
                    request: VideoStreamUiRequest::Control {
                        session: 7,
                        action: VideoStreamControlAction::Pause,
                    },
                    operation: video_operation,
                    reply: video_tx,
                    dispatch: video_dispatch,
                }),
                Some(generation),
            )
            .unwrap();

        handle.retire_app_without_ui_owner();

        assert!(matches!(
            write_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            UiWriteOutcome::Write(RemoteWriteResponse::Error(_))
        ));
        assert_eq!(read_rx.recv_timeout(Duration::from_secs(1)).unwrap(), None);
        assert!(matches!(
            video_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            VideoStreamUiOutcome::Error(VideoStreamError {
                code: VideoStreamErrorCode::SessionMismatch,
                ..
            })
        ));
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::Local);
        assert!(handle.snapshot().active.is_none());
        assert!(
            handle
                .acquire(SessionAcquireRequest {
                    client_id: "late".to_owned(),
                    peer: peer(),
                })
                .status
                != SessionStatus::Active
        );
    }

    #[test]
    fn streaming_worker_lease_drop_completes_an_app_drained_session() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        assert!(handle.finish_acquire(handle.snapshot().generation));
        let owner = handle.owner_for_test("client");
        let streaming_owner = handle.streaming_owner(&owner).unwrap();
        let mut registration = streaming_owner.register_streaming().unwrap();
        let worker_lease = registration.take_worker_lease();
        let generation = handle.snapshot().generation;

        handle.local_disconnect();
        assert!(!handle.complete_app_drain(generation));
        assert_eq!(handle.snapshot().phase, RemoteControlPhase::DrainingRemote);

        drop(registration);
        assert_eq!(
            handle.snapshot().phase,
            RemoteControlPhase::DrainingRemote,
            "dropping the control registration must not stand in for worker completion"
        );
        drop(worker_lease);
        let released = handle.snapshot();
        assert_eq!(released.phase, RemoteControlPhase::Local);
        assert!(released.active.is_none());
        assert_eq!(released.control_return_sequence, 1);
    }

    #[test]
    fn later_remote_client_waits_for_the_previous_owner_to_drain() {
        let handle = SessionHandle::new();
        handle.acquire(SessionAcquireRequest {
            client_id: "client-a".to_owned(),
            peer: peer(),
        });
        let generation = handle.snapshot().generation;
        let owner_a = handle.owner_for_test("client-a");
        let old_operation = handle.begin_operation(&owner_a, "old".to_owned()).unwrap();
        let takeover = handle.acquire(SessionAcquireRequest {
            client_id: "client-b".to_owned(),
            peer: peer(),
        });
        assert_eq!(takeover.status, SessionStatus::LocalInUse);
        assert_eq!(
            old_operation.ownership_response().status,
            SessionStatus::Superseded
        );
        assert!(
            handle
                .begin_operation(&missing_owner("client-b"), "new".to_owned())
                .is_err()
        );
        old_operation.finish(false);
        assert!(handle.complete_app_drain(generation));
        assert_eq!(
            handle
                .acquire(SessionAcquireRequest {
                    client_id: "client-b".to_owned(),
                    peer: peer(),
                })
                .status,
            SessionStatus::Active
        );
    }

    #[test]
    fn acquisition_sequence_changes_for_every_completed_acquisition() {
        let handle = SessionHandle::new();
        let request = |client_id: &str| SessionAcquireRequest {
            client_id: client_id.to_owned(),
            peer: peer(),
        };
        handle.acquire(request("client-a"));
        assert!(handle.finish_acquire(handle.snapshot().generation));
        let first = handle.snapshot().acquisition_sequence;
        let first_session_id = handle.owner_for_test("client-a").session_id;
        assert_eq!(
            handle.acquire(request("client-a")).status,
            SessionStatus::LocalInUse
        );
        let draining = handle.snapshot();
        assert_eq!(handle.snapshot().acquisition_sequence, first);
        assert!(handle.complete_app_drain(draining.generation));
        handle.acquire(request("client-a"));
        assert_eq!(handle.snapshot().acquisition_sequence, first + 1);
        assert_ne!(
            handle.owner_for_test("client-a").session_id,
            first_session_id,
            "every successful acquisition rotates the lease identity"
        );
    }

    #[test]
    fn reacquiring_the_same_device_invalidates_its_previous_session_id() {
        let handle = SessionHandle::new();
        let request = SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        };
        handle.acquire(request.clone());
        assert!(handle.finish_acquire(handle.snapshot().generation));
        let generation = handle.snapshot().generation;
        let previous = handle.owner_for_test("client");
        let operation = handle
            .begin_operation(&previous, "old request".to_owned())
            .unwrap();
        let cancel = operation.cancel_flag();

        assert_eq!(
            handle.acquire(request.clone()).status,
            SessionStatus::LocalInUse
        );
        assert!(cancel.load(Ordering::Acquire));
        operation.finish(false);
        assert!(handle.complete_app_drain(generation));

        let response = handle.acquire(request);
        let current = handle.owner_for_test("client");
        assert_eq!(
            response.session_id.as_deref(),
            Some(current.session_id.as_str())
        );
        assert_ne!(previous.session_id, current.session_id);
        let stale = match handle.begin_operation(&previous, "stale request".to_owned()) {
            Ok(_) => panic!("the previous session id remained valid"),
            Err(response) => response,
        };
        assert_eq!(stale.status, SessionStatus::Superseded);
        assert!(handle.finish_acquire(handle.snapshot().generation));
        assert!(
            handle
                .begin_operation(&current, "current request".to_owned())
                .is_ok()
        );
    }

    #[test]
    fn remote_web_connection_url_rejects_credentials_and_query_values() {
        let handle = SessionHandle::new();
        let info = |url: &str| RemoteWebConnectionInfo {
            public_url: url.to_owned(),
            tailscale_serve: mimageviewer_ipc::RemoteWebFeatureStatus::Configured,
            tailscale_serve_conflict: None,
            tailscale_serve_unsupported_path: None,
            tailscale_https_certificate: mimageviewer_ipc::RemoteWebFeatureStatus::Configured,
            tailscale_key_expiry_unix_seconds: None,
        };
        handle.remote_web_connected(1);
        assert!(handle.snapshot().remote_web_connected);
        assert!(handle.snapshot().remote_web.is_none());
        assert!(handle.announce_remote_web(1, info("https://viewer.example/")));
        handle.remote_web_connected(2);
        handle.remote_web_connected(3);
        assert!(!handle.announce_remote_web(2, info("https://viewer.example/?t=secret")));
        assert!(!handle.announce_remote_web(3, info("https://user:secret@viewer.example/")));
        assert_eq!(
            handle.snapshot().remote_web.unwrap().public_url,
            "https://viewer.example/"
        );
        handle.remote_web_disconnected(1);
        assert!(handle.snapshot().remote_web.is_none());
        assert!(handle.snapshot().remote_web_connected);
        handle.remote_web_disconnected(2);
        handle.remote_web_disconnected(3);
        assert!(!handle.snapshot().remote_web_connected);
    }

    #[test]
    fn remote_web_disconnect_cancels_only_that_connections_page_jobs() {
        let handle = SessionHandle::new();
        let jobs = Arc::new(super::super::page_jobs::PageJobRegistry::new());
        handle.install_page_jobs(&jobs);
        let first = jobs
            .register(
                1,
                "first".into(),
                None,
                super::super::page_jobs::PageJobPriority::Prefetch,
            )
            .unwrap();
        let second = jobs
            .register(
                2,
                "second".into(),
                None,
                super::super::page_jobs::PageJobPriority::Prefetch,
            )
            .unwrap();

        handle.remote_web_disconnected(1);

        assert!(first.load(Ordering::Acquire));
        assert!(!second.load(Ordering::Acquire));
    }

    #[test]
    fn session_drain_cancels_every_registered_page_job() {
        let handle = SessionHandle::new();
        let jobs = Arc::new(super::super::page_jobs::PageJobRegistry::new());
        handle.install_page_jobs(&jobs);
        handle.acquire(SessionAcquireRequest {
            client_id: "client".to_owned(),
            peer: peer(),
        });
        assert!(handle.finish_acquire(handle.snapshot().generation));
        let cancel = jobs
            .register(
                1,
                "page".into(),
                None,
                super::super::page_jobs::PageJobPriority::Foreground,
            )
            .unwrap();

        handle.local_disconnect();

        assert!(cancel.load(Ordering::Acquire));
    }

    #[test]
    fn archive_cache_injection_preserves_the_exact_optional_instance() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let handle = SessionHandle::new();
        assert!(handle.archive_cache_db().is_none());

        let db = Arc::new(crate::archive_cache::ArchiveCacheDb::open().unwrap());
        handle.install_archive_cache_db(Some(Arc::clone(&db)));
        let installed = handle.archive_cache_db().expect("archive cache installed");
        assert!(Arc::ptr_eq(&db, &installed));

        handle.install_archive_cache_db(None);
        assert!(handle.archive_cache_db().is_none());
    }
}
