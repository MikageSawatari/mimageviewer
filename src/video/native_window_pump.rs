//! USER32 owner thread for native video presenter/HUD windows.
//!
//! Render receives only opaque composition targets and value snapshots. HWND creation,
//! mutation, dispatch, and destruction stay on this thread; neither direction blocks for ack.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::native_channel_fault::{
    NativeChannelFaultKind, NativeChannelFaultSnapshot, NativeChannelFaults, NativeChannelRoute,
};
use crossbeam_channel::{Receiver, Sender, TryRecvError, TrySendError};

use super::native_cursor::{
    CursorAutoHideReducer, CursorRoutingEvent, CursorRoutingEventKind, CursorRoutingState,
    reduce_cursor_routing_batch,
};
use super::native_diagnostics::{DiagnosticSample, NativeDiagnostics};
#[cfg(any(test, feature = "test-script"))]
use super::native_window::NativeVideoMouseButton;
use super::native_window::{
    NativeCursorOwnershipEdge, NativeRaiseSample, NativeVideoTouchPhase, NativeVideoWindowEvent,
    NativeVideoWindowEventEnvelope, NativeVideoWindowSource, NativeWindowEventReceiver,
    NativeWindowEventRoute, native_window_event_route, post_typed_pump_quit,
};
use super::native_window_host::{
    NativeHudWindowRequest, NativeRenderTargetTransfer, NativeWindowHost, NativeWindowHostConfig,
    NativeWindowIntent, NativeWindowObservation,
};
use super::window_host_contract::{
    ClosingReason, HostWindowTopology, HostedWindow, WindowBackendOperation, WindowEpoch,
    WindowHostCommand, WindowHostEffect, WindowHostEvent, WindowHostFailure, WindowHostInput,
    WindowHostSpec, WindowHostState, WindowHostTransitionStatus, WindowRequestId, WindowVisibility,
    reduce_window_host,
};
use super::{
    NativeOutputEventSender, NativePresenterVisibility, NativeVideoOutputConfig,
    NativeVideoOutputEvent, NativeVideoPlacement, native_hud_overlay_enabled_for_placement,
    native_window_mode_for_placement, native_window_owner_for_placement,
};

const CONTROL_CAPACITY: usize = 64;
const WINDOW_EVENT_CAPACITY: usize = 256;
const PUMP_TICK: Duration = Duration::from_millis(4);
/// A pump iteration this long starves whatever the render thread is waiting for.
const PUMP_SLOW_ITERATION_MS: f64 = 20.0;
const CHILD_REFLOW_TICK: Duration = Duration::from_millis(16);
const OBSERVATION_TICK: Duration = Duration::from_millis(8);
const HUD_RAISE_RETRY_OFFSETS: [Duration; 3] = [
    Duration::from_millis(0),
    Duration::from_millis(16),
    Duration::from_millis(50),
];

#[derive(Clone, Copy, Debug)]
pub(crate) enum HudRaiseOrigin {
    VstHook,
    Hover,
    WindowPos,
}

impl HudRaiseOrigin {
    fn index(self) -> usize {
        match self {
            Self::VstHook => 0,
            Self::Hover => 1,
            Self::WindowPos => 2,
        }
    }
    fn replaced_counter(self) -> &'static str {
        match self {
            Self::VstHook => "raise_vst_burst_slots_replaced",
            Self::Hover => "raise_hover_burst_slots_replaced",
            Self::WindowPos => "raise_windowpos_burst_slots_replaced",
        }
    }
    fn canceled_counter(self) -> &'static str {
        match self {
            Self::VstHook => "raise_vst_burst_slots_canceled",
            Self::Hover => "raise_hover_burst_slots_canceled",
            Self::WindowPos => "raise_windowpos_burst_slots_canceled",
        }
    }
    fn issued_counter(self) -> &'static str {
        match self {
            Self::VstHook => "raise_vst_issued",
            Self::Hover => "raise_hover_issued",
            Self::WindowPos => "raise_windowpos_issued",
        }
    }
    fn consumed_counter(self) -> &'static str {
        match self {
            Self::VstHook => "raise_vst_consumed",
            Self::Hover => "raise_hover_consumed",
            Self::WindowPos => "raise_windowpos_consumed",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::VstHook => "vst_hook_app_drain",
            Self::Hover => "render_hover",
            Self::WindowPos => "hud_windowpos",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct HudRaiseRequest {
    origin: HudRaiseOrigin,
    sequence: u64,
    issued_us: u64,
    flags: u32,
    insert_after: i64,
}

impl HudRaiseRequest {
    fn issued(origin: HudRaiseOrigin) -> Self {
        static NEXT_SEQUENCE: AtomicU64 = AtomicU64::new(1);
        let (sequence, issued_us) = if crate::perf::is_enabled() {
            (
                NEXT_SEQUENCE.fetch_add(1, Ordering::Relaxed),
                crate::perf::program_start().map_or(0, |start| {
                    start.elapsed().as_micros().min(u128::from(u64::MAX)) as u64
                }),
            )
        } else {
            (0, 0)
        };
        Self {
            origin,
            sequence,
            issued_us,
            flags: 0,
            insert_after: 0,
        }
    }
    fn sample(self) -> DiagnosticSample {
        DiagnosticSample::new()
            .text("origin", self.origin.name())
            .u64("request_sequence", self.sequence)
            .u64("issued_us", self.issued_us)
            .u64("windowpos_flags", u64::from(self.flags))
            .i64("windowpos_insert_after", self.insert_after)
    }
}

#[derive(Clone, Copy)]
struct ScheduledHudRaise {
    epoch: WindowEpoch,
    deadline: Instant,
    request: HudRaiseRequest,
    slot: u8,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PumpPlacementRequest {
    pub(crate) request: u64,
    pub(crate) epoch: u64,
    pub(crate) placement: NativeVideoPlacement,
    pub(crate) owner_hwnd: u64,
    pub(crate) rect: windows::Win32::Foundation::RECT,
    pub(crate) activate_on_show: bool,
    pub(crate) initially_visible: bool,
}

#[derive(Debug)]
enum PumpCommand {
    Open(PumpPlacementRequest),
    Switch(PumpPlacementRequest),
    TargetReady {
        request: u64,
        epoch: u64,
        topology: HostWindowTopology,
        startup_intents: Vec<NativeWindowIntent>,
        /// When the render thread handed this over. The pump reports the pickup
        /// delay so a busy pump is not mistaken for a slow publish (backlog 1.122).
        issued_at: Instant,
    },
    TargetCommit {
        request: u64,
        epoch: u64,
        transition_id: Option<u64>,
    },
    TargetRetire {
        request: u64,
        epoch: u64,
        transition_id: Option<u64>,
    },
    TargetAbort {
        request: u64,
        epoch: u64,
        transition_id: Option<u64>,
    },
    TargetFailed {
        request: u64,
        epoch: u64,
        transition_id: Option<u64>,
    },
    Visibility {
        epoch: u64,
        visible: bool,
    },
    Resize {
        epoch: u64,
        placement: NativeVideoPlacement,
        rect: windows::Win32::Foundation::RECT,
    },
    RaisePresenter {
        epoch: u64,
    },
    RaiseHud {
        epoch: u64,
        request: HudRaiseRequest,
    },
    SetZOrderRecoveryPermit {
        permitted: bool,
    },
    CursorActivity {
        epoch: u64,
    },
    ApplyOneShotIntents {
        epoch: u64,
        intents: Vec<NativeWindowIntent>,
    },
    RenderFault {
        request: u64,
        message: String,
    },
    Shutdown {
        request: u64,
    },
}

impl PumpCommand {
    fn request_id(&self) -> Option<u64> {
        match self {
            Self::Open(request) | Self::Switch(request) => Some(request.request),
            Self::TargetReady { request, .. }
            | Self::TargetCommit { request, .. }
            | Self::TargetRetire { request, .. }
            | Self::TargetAbort { request, .. }
            | Self::TargetFailed { request, .. }
            | Self::RenderFault { request, .. }
            | Self::Shutdown { request } => Some(*request),
            Self::Visibility { .. }
            | Self::Resize { .. }
            | Self::RaisePresenter { .. }
            | Self::RaiseHud { .. }
            | Self::SetZOrderRecoveryPermit { .. }
            | Self::CursorActivity { .. }
            | Self::ApplyOneShotIntents { .. } => None,
        }
    }
}

pub(crate) enum PumpLifecycleEvent {
    Attach {
        request: u64,
        epoch: u64,
        targets: NativeRenderTargetTransfer,
        width: u32,
        height: u32,
        pixels_per_point: f32,
        observation: NativeWindowObservation,
        presenter_hwnd: u64,
    },
    Published {
        request: u64,
        epoch: u64,
    },
    Detached {
        epoch: u64,
    },
    VisibilityApplied {
        epoch: u64,
        visible: bool,
    },
    Resized {
        epoch: u64,
        width: u32,
        height: u32,
    },
    Fault {
        request: u64,
        message: String,
    },
    Shutdown,
}

#[derive(Clone, Debug)]
pub(crate) struct NativeWindowVisualUpdate {
    pub(crate) epoch: u64,
    pub(crate) window_intents: Vec<NativeWindowIntent>,
    pub(crate) hud_regions: Option<Vec<windows::Win32::Foundation::RECT>>,
    pub(crate) toast_active: bool,
    pub(crate) toast_diagnostic: Option<super::native_presenter::NativeOverlayToastDiagnostic>,
    pub(crate) fullscreen_overlay_active: bool,
    pub(crate) debug_description: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PumpObservation {
    pub(crate) epoch: u64,
    pub(crate) value: NativeWindowObservation,
}

struct LatestPumpValues {
    visual: Mutex<Option<NativeWindowVisualUpdate>>,
    observation: Mutex<Option<PumpObservation>>,
    upstream_raise_diagnostics: Option<UpstreamRaiseDiagnostics>,
}

struct UpstreamRaiseDiagnostics {
    tx: Sender<(NativeRaiseSample, bool)>,
    rx: Receiver<(NativeRaiseSample, bool)>,
    lost: AtomicU64,
}

impl Default for LatestPumpValues {
    fn default() -> Self {
        Self {
            visual: Mutex::new(None),
            observation: Mutex::new(None),
            upstream_raise_diagnostics: crate::perf::is_enabled().then(|| {
                let (tx, rx) = crossbeam_channel::bounded(256);
                UpstreamRaiseDiagnostics {
                    tx,
                    rx,
                    lost: AtomicU64::new(0),
                }
            }),
        }
    }
}

/// Render-side pump observations. Runtime failures are recorded before its
/// channels disconnect; termination is therefore not another render failure.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PumpBoundaryError {
    PumpTerminated,
    ControlQueueFull,
}

pub(crate) struct NativeWindowPumpRenderClient {
    command_tx: Sender<PumpCommand>,
    lifecycle_rx: Receiver<PumpLifecycleEvent>,
    render_events: NativeWindowEventReceiver,
    latest: Arc<LatestPumpValues>,
    channel_fault: Arc<NativeChannelFaults>,
}

impl NativeWindowPumpRenderClient {
    pub(crate) fn record_upstream_hud_raise(&self, sample: NativeRaiseSample, replaced: bool) {
        if let Some(diagnostic) = &self.latest.upstream_raise_diagnostics
            && diagnostic.tx.try_send((sample, replaced)).is_err()
        {
            diagnostic.lost.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn record_upstream_hud_raise_dropped(&self, dropped: u64) {
        if let Some(diagnostic) = &self.latest.upstream_raise_diagnostics {
            diagnostic.lost.fetch_add(dropped, Ordering::Relaxed);
        }
    }

    fn send_control(&self, command: PumpCommand) -> Result<(), PumpBoundaryError> {
        match self.command_tx.try_send(command) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => {
                self.channel_fault.record(
                    NativeChannelRoute::PumpControl,
                    NativeChannelFaultKind::Overflow,
                );
                Err(PumpBoundaryError::ControlQueueFull)
            }
            // There is no pump left to consume channel_fault. Its wrapper has
            // already latched any runtime fault before dropping the receiver.
            Err(TrySendError::Disconnected(_)) => Err(PumpBoundaryError::PumpTerminated),
        }
    }

    pub(crate) fn open(&self, request: PumpPlacementRequest) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::Open(request))
    }

    pub(crate) fn switch(&self, request: PumpPlacementRequest) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::Switch(request))
    }

    pub(crate) fn target_ready(
        &self,
        request: u64,
        epoch: u64,
        topology: HostWindowTopology,
        startup_intents: Vec<NativeWindowIntent>,
    ) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::TargetReady {
            request,
            epoch,
            topology,
            startup_intents,
            issued_at: Instant::now(),
        })
    }

    pub(crate) fn target_commit(
        &self,
        request: u64,
        epoch: u64,
        transition_id: Option<u64>,
    ) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::TargetCommit {
            request,
            epoch,
            transition_id,
        })
    }

    pub(crate) fn target_retire(
        &self,
        request: u64,
        epoch: u64,
        transition_id: Option<u64>,
    ) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::TargetRetire {
            request,
            epoch,
            transition_id,
        })
    }

    pub(crate) fn target_abort(
        &self,
        request: u64,
        epoch: u64,
        transition_id: Option<u64>,
    ) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::TargetAbort {
            request,
            epoch,
            transition_id,
        })
    }

    pub(crate) fn target_failed(
        &self,
        request: u64,
        epoch: u64,
        transition_id: Option<u64>,
    ) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::TargetFailed {
            request,
            epoch,
            transition_id,
        })
    }

    pub(crate) fn set_visibility(
        &self,
        epoch: u64,
        visible: bool,
    ) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::Visibility { epoch, visible })
    }

    pub(crate) fn resize(
        &self,
        epoch: u64,
        placement: NativeVideoPlacement,
        rect: windows::Win32::Foundation::RECT,
    ) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::Resize {
            epoch,
            placement,
            rect,
        })
    }

    pub(crate) fn raise_presenter(&self, epoch: u64) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::RaisePresenter { epoch })
    }

    pub(crate) fn raise_hud(
        &self,
        epoch: u64,
        origin: HudRaiseOrigin,
    ) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::RaiseHud {
            epoch,
            request: HudRaiseRequest::issued(origin),
        })
    }

    pub(crate) fn raise_hud_from_upstream(
        &self,
        epoch: u64,
        diagnostic: Option<NativeRaiseSample>,
    ) -> Result<(), PumpBoundaryError> {
        let request = diagnostic.map_or_else(
            || HudRaiseRequest::issued(HudRaiseOrigin::VstHook),
            |sample| HudRaiseRequest {
                origin: HudRaiseOrigin::VstHook,
                sequence: sample.sequence,
                issued_us: sample.observed_us,
                flags: sample.flags,
                insert_after: sample.insert_after,
            },
        );
        self.send_control(PumpCommand::RaiseHud { epoch, request })
    }

    pub(crate) fn set_z_order_recovery_permit(
        &self,
        permitted: bool,
    ) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::SetZOrderRecoveryPermit { permitted })
    }

    pub(crate) fn mark_cursor_activity(&self, epoch: u64) -> Result<(), PumpBoundaryError> {
        self.send_control(PumpCommand::CursorActivity { epoch })
    }

    pub(crate) fn render_fault(&self, request: u64, message: String) {
        let _ = self.send_control(PumpCommand::RenderFault { request, message });
    }

    pub(crate) fn shutdown(&self, request: u64) {
        let _ = self.send_control(PumpCommand::Shutdown { request });
    }

    pub(crate) fn publish_visual(&self, mut update: NativeWindowVisualUpdate) {
        // One-shot commands cannot live in the replaceable visual snapshot.
        // A failed send uses the existing channel-fault terminal, without retry.
        let mut one_shots = Vec::new();
        update.window_intents.retain(|intent| {
            if matches!(
                intent,
                NativeWindowIntent::MoveSeekCursor { .. }
                    | NativeWindowIntent::InterruptImeComposition
            ) {
                one_shots.push(*intent);
                false
            } else {
                true
            }
        });
        // A logical batch may contain 256 wheel events, while the control channel
        // has 64 slots. Preserve their order in one command rather than using a
        // slot per event and treating a normal input burst as a channel fault.
        if !one_shots.is_empty() {
            let _ = self.send_control(PumpCommand::ApplyOneShotIntents {
                epoch: update.epoch,
                intents: one_shots,
            });
        }
        if let Ok(mut latest) = self.latest.visual.try_lock() {
            *latest = Some(update);
        }
    }

    pub(crate) fn take_observation(&self) -> Option<PumpObservation> {
        self.latest
            .observation
            .try_lock()
            .ok()
            .and_then(|mut latest| latest.take())
    }

    pub(crate) fn drain_window_events(&self) -> Vec<NativeVideoWindowEventEnvelope> {
        self.render_events.drain()
    }

    pub(crate) fn try_recv_lifecycle(&self) -> Result<PumpLifecycleEvent, TryRecvError> {
        self.lifecycle_rx.try_recv()
    }

    pub(crate) fn recv_lifecycle_timeout(
        &self,
        timeout: Duration,
    ) -> Result<PumpLifecycleEvent, crossbeam_channel::RecvTimeoutError> {
        self.lifecycle_rx.recv_timeout(timeout)
    }
}

pub(crate) struct NativeWindowPumpThread {
    pub(crate) render: NativeWindowPumpRenderClient,
    pub(crate) join: std::thread::JoinHandle<()>,
}

pub(crate) struct NativeWindowPumpSpawn {
    pub(crate) config: NativeVideoOutputConfig,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) hwnd_out: Arc<AtomicU64>,
    pub(crate) hud_hwnd_out: Arc<AtomicU64>,
    pub(crate) closed: Arc<AtomicBool>,
    pub(crate) faulted: Arc<AtomicBool>,
    pub(crate) presenter_visibility: NativePresenterVisibility,
    pub(crate) source_epoch: Arc<AtomicU64>,
    pub(crate) ui_event_tx: NativeOutputEventSender,
    pub(crate) init_error: Arc<Mutex<Option<String>>>,
    pub(crate) channel_fault: Arc<NativeChannelFaults>,
    pub(crate) health: Arc<super::native_window_health::NativeWindowHealth>,
    #[cfg(feature = "test-script")]
    pub(crate) ui_smoke_output_id: super::native_ui_smoke::NativeUiSmokeOutputId,
}

pub(crate) fn spawn_native_window_pump(
    spawn: NativeWindowPumpSpawn,
) -> Result<NativeWindowPumpThread, String> {
    let (command_tx, command_rx) = crossbeam_channel::bounded(CONTROL_CAPACITY);
    let (lifecycle_tx, lifecycle_rx) = crossbeam_channel::bounded(CONTROL_CAPACITY);
    let latest = Arc::new(LatestPumpValues::default());
    let (pump_route, pump_events) =
        native_window_event_route(WINDOW_EVENT_CAPACITY, Arc::clone(&spawn.channel_fault));
    let (render_route, render_events) =
        native_window_event_route(WINDOW_EVENT_CAPACITY, Arc::clone(&spawn.channel_fault));
    let client = NativeWindowPumpRenderClient {
        command_tx,
        lifecycle_rx,
        render_events,
        latest: Arc::clone(&latest),
        channel_fault: Arc::clone(&spawn.channel_fault),
    };
    let join = std::thread::Builder::new()
        .name("native-video-window-pump".into())
        .spawn(move || {
            let mut runtime = PumpRuntime::new(
                spawn,
                command_rx,
                lifecycle_tx,
                latest,
                pump_route,
                render_route,
                pump_events,
            );
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| runtime.run()));
            finish_native_window_pump_run(&mut runtime, result);
        })
        .map_err(|err| format!("failed to spawn native video window pump: {err}"))?;
    Ok(NativeWindowPumpThread {
        render: client,
        join,
    })
}

fn finish_native_window_pump_run(
    runtime: &mut PumpRuntime,
    result: std::thread::Result<Result<(), String>>,
) {
    match result {
        Ok(Ok(())) => {}
        Ok(Err(err)) => runtime.quarantine(err),
        Err(_) => runtime.quarantine("native window pump panicked".to_string()),
    }
}

struct PumpRuntime {
    config: NativeVideoOutputConfig,
    cancel: Arc<AtomicBool>,
    hwnd_out: Arc<AtomicU64>,
    hud_hwnd_out: Arc<AtomicU64>,
    closed: Arc<AtomicBool>,
    faulted: Arc<AtomicBool>,
    presenter_visibility: NativePresenterVisibility,
    source_epoch: Arc<AtomicU64>,
    ui_event_tx: NativeOutputEventSender,
    init_error: Arc<Mutex<Option<String>>>,
    channel_fault: Arc<NativeChannelFaults>,
    health: Arc<super::native_window_health::NativeWindowHealth>,
    command_rx: Receiver<PumpCommand>,
    lifecycle_tx: Sender<PumpLifecycleEvent>,
    latest: Arc<LatestPumpValues>,
    pump_route: NativeWindowEventRoute,
    render_route: NativeWindowEventRoute,
    pump_events: NativeWindowEventReceiver,
    state: WindowHostState,
    hosts: HashMap<WindowEpoch, NativeWindowHost>,
    requests: HashMap<WindowEpoch, PumpPlacementRequest>,
    hud_raise_deadlines: VecDeque<ScheduledHudRaise>,
    raise_diagnostics: HashMap<WindowEpoch, NativeDiagnostics>,
    disabled_diagnostics: NativeDiagnostics,
    last_diagnostic_sample: Option<Instant>,
    z_order_recovery_permitted: bool,
    deferred_visibility: Option<WindowVisibility>,
    parent_sizes: HashMap<WindowEpoch, (u32, u32)>,
    last_child_reflow: Instant,
    last_observation: Instant,
    cursor_routing: CursorRoutingState,
    cursor: CursorAutoHideReducer,
    shutdown_request: u64,
    quitting: bool,
    #[cfg(feature = "test-script")]
    ui_smoke_output_id: super::native_ui_smoke::NativeUiSmokeOutputId,
    #[cfg(feature = "test-script")]
    ui_smoke_host_publishers:
        HashMap<WindowEpoch, super::native_ui_smoke::NativeUiSmokeHostPublisher>,
}

impl PumpRuntime {
    fn new(
        spawn: NativeWindowPumpSpawn,
        command_rx: Receiver<PumpCommand>,
        lifecycle_tx: Sender<PumpLifecycleEvent>,
        latest: Arc<LatestPumpValues>,
        pump_route: NativeWindowEventRoute,
        render_route: NativeWindowEventRoute,
        pump_events: NativeWindowEventReceiver,
    ) -> Self {
        spawn
            .health
            .record_pump_thread(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() });
        let cursor = CursorAutoHideReducer::new(spawn.config.cursor_hide_delay_secs);
        Self {
            config: spawn.config,
            cancel: spawn.cancel,
            hwnd_out: spawn.hwnd_out,
            hud_hwnd_out: spawn.hud_hwnd_out,
            closed: spawn.closed,
            faulted: spawn.faulted,
            presenter_visibility: spawn.presenter_visibility,
            source_epoch: spawn.source_epoch,
            ui_event_tx: spawn.ui_event_tx,
            init_error: spawn.init_error,
            channel_fault: spawn.channel_fault,
            health: spawn.health,
            command_rx,
            lifecycle_tx,
            latest,
            pump_route,
            render_route,
            pump_events,
            state: WindowHostState::Empty,
            hosts: HashMap::new(),
            requests: HashMap::new(),
            hud_raise_deadlines: VecDeque::new(),
            raise_diagnostics: HashMap::new(),
            disabled_diagnostics: NativeDiagnostics::new(
                Default::default(),
                0,
                "hud",
                "pump_raise",
            ),
            last_diagnostic_sample: None,
            z_order_recovery_permitted: true,
            deferred_visibility: None,
            parent_sizes: HashMap::new(),
            last_child_reflow: Instant::now(),
            last_observation: Instant::now(),
            cursor_routing: CursorRoutingState::Unknown,
            cursor,
            shutdown_request: 0,
            quitting: false,
            #[cfg(feature = "test-script")]
            ui_smoke_output_id: spawn.ui_smoke_output_id,
            #[cfg(feature = "test-script")]
            ui_smoke_host_publishers: HashMap::new(),
        }
    }

    fn run(&mut self) -> Result<(), String> {
        let result = self.run_iterations();
        // Shutdown can publish a final lifecycle/window fault after the last loop check.
        let faults = self.channel_fault.take();
        self.classify_channel_faults(faults);
        result
    }

    fn shutdown_started(&self) -> bool {
        self.cancel.load(Ordering::Acquire) || self.shutdown_request != 0 || self.quitting
    }

    fn classify_channel_faults(&mut self, faults: NativeChannelFaultSnapshot) {
        // Read cancel after taking the faults: Drop publishes cancel before dropping receivers.
        if let Some(message) = faults.quarantine_message(self.shutdown_started()) {
            self.quarantine(message);
        }
    }

    fn run_iterations(&mut self) -> Result<(), String> {
        while !self.quitting {
            if self.cancel.load(Ordering::Acquire) {
                self.begin_shutdown(self.shutdown_request.saturating_add(1));
            }
            let mut faults = self.channel_fault.take();
            // Full/poison retain their existing priority over command processing.
            // Defer disconnect until this iteration's Shutdown command is known.
            if let Some(message) = faults.quarantine_message(true) {
                self.quarantine(message);
                faults = NativeChannelFaultSnapshot::default();
            }
            let iter_t0 = Instant::now();
            self.drain_commands()?;
            let faults = faults.merge(self.channel_fault.take());
            if self.cancel.load(Ordering::Acquire) {
                self.begin_shutdown(self.shutdown_request.saturating_add(1));
            }
            self.classify_channel_faults(faults);
            let commands_ms = iter_t0.elapsed().as_secs_f64() * 1000.0;
            // A typed Shutdown reducer posts the one final WM_QUIT only after every
            // owned HWND has been destroyed. Do not consume that expected quit as an
            // external fault on the way out of this iteration.
            if self.quitting {
                break;
            }
            let messages_t0 = Instant::now();
            if crate::video::native_window::pump_thread_messages_with_health(&self.health) {
                return Err("native window pump received an unexpected WM_QUIT".to_string());
            }
            let messages_ms = messages_t0.elapsed().as_secs_f64() * 1000.0;
            let events_t0 = Instant::now();
            self.drain_window_events()?;
            let events_ms = events_t0.elapsed().as_secs_f64() * 1000.0;
            if self.quitting {
                break;
            }
            let visual_t0 = Instant::now();
            self.apply_latest_visual();
            let visual_ms = visual_t0.elapsed().as_secs_f64() * 1000.0;
            let periodic_t0 = Instant::now();
            self.run_periodic_work();
            let periodic_ms = periodic_t0.elapsed().as_secs_f64() * 1000.0;
            // A pump iteration is ~4ms of sleep plus a little work. Anything an order
            // of magnitude above that delays every command the render thread is
            // waiting on, so name the phase that ate it (backlog 1.122).
            let iter_ms = iter_t0.elapsed().as_secs_f64() * 1000.0;
            if iter_ms >= PUMP_SLOW_ITERATION_MS {
                crate::logger::log(format!(
                    "[native-video] pump slow iteration total={iter_ms:.1}ms \
                     commands={commands_ms:.1} messages={messages_ms:.1} \
                     window_events={events_ms:.1} visual={visual_ms:.1} periodic={periodic_ms:.1}"
                ));
            }
            if !self.quitting {
                std::thread::sleep(PUMP_TICK);
            }
        }
        Ok(())
    }

    fn drain_commands(&mut self) -> Result<(), String> {
        if let Some(diagnostic) = &self.latest.upstream_raise_diagnostics {
            let samples: Vec<_> = diagnostic.rx.try_iter().collect();
            let lost = diagnostic.lost.swap(0, Ordering::Relaxed);
            for (sample, replaced) in samples {
                self.record_upstream_hud_raise(sample, replaced);
            }
            if lost != 0 {
                self.raise_diagnostics_for(WindowEpoch(0))
                    .count("raise_upstream_diagnostic_lost", lost);
            }
        }
        loop {
            match self.command_rx.try_recv() {
                Ok(command) => {
                    let request = command.request_id();
                    if let Some(request) = request {
                        self.health.record_command_received(request);
                    }
                    let result = self.handle_command(command);
                    if let Some(request) = request {
                        self.health.record_command_completed(request);
                    }
                    result?;
                }
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => {
                    self.begin_shutdown(self.shutdown_request.saturating_add(1));
                    return Ok(());
                }
            }
        }
    }

    fn record_upstream_hud_raise(&mut self, sample: NativeRaiseSample, replaced: bool) {
        let diagnostic = self.raise_diagnostics_for(WindowEpoch(sample.epoch));
        diagnostic.count(
            if replaced {
                "raise_vst_app_replaced"
            } else {
                "raise_vst_app_issued"
            },
            1,
        );
        diagnostic.event("raise_upstream", || {
            DiagnosticSample::new()
                .u64("request_sequence", sample.sequence)
                .u64("issued_us", sample.observed_us)
                .bool("replaced", replaced)
        });
    }

    fn handle_command(&mut self, command: PumpCommand) -> Result<(), String> {
        match command {
            PumpCommand::Open(request) => {
                self.reset_cursor_for_transition(WindowEpoch(request.epoch));
                self.requests.insert(WindowEpoch(request.epoch), request);
                let spec = self.spec_for(request.placement);
                self.dispatch(WindowHostInput::Command(WindowHostCommand::Open {
                    request: WindowRequestId(request.request),
                    epoch: WindowEpoch(request.epoch),
                    spec,
                    visibility: visibility(request.initially_visible),
                }))?;
            }
            PumpCommand::Switch(request) => {
                let reset_epoch = active_epoch(self.state).unwrap_or(WindowEpoch(request.epoch));
                self.reset_cursor_for_transition(reset_epoch);
                self.requests.insert(WindowEpoch(request.epoch), request);
                let spec = self.spec_for(request.placement);
                self.dispatch(WindowHostInput::Command(
                    WindowHostCommand::SwitchPlacement {
                        request: WindowRequestId(request.request),
                        epoch: WindowEpoch(request.epoch),
                        spec,
                    },
                ))?;
            }
            PumpCommand::TargetReady {
                request,
                epoch,
                topology,
                startup_intents,
                issued_at,
            } => self.target_ready(request, epoch, topology, startup_intents, issued_at)?,
            PumpCommand::TargetCommit {
                request,
                epoch,
                transition_id,
            } => {
                self.dispatch_instrumented(
                    WindowHostInput::Event(WindowHostEvent::TargetCommit {
                        request: WindowRequestId(request),
                        epoch: WindowEpoch(epoch),
                    }),
                    transition_id.map(|id| (id, epoch, "Publish")),
                )?;
            }
            PumpCommand::TargetRetire {
                request,
                epoch,
                transition_id,
            } => {
                self.dispatch_instrumented(
                    WindowHostInput::Event(WindowHostEvent::TargetRetire {
                        request: WindowRequestId(request),
                        epoch: WindowEpoch(epoch),
                    }),
                    transition_id.map(|id| (id, epoch, "Destroy")),
                )?;
            }
            PumpCommand::TargetAbort {
                request,
                epoch,
                transition_id,
            } => {
                self.dispatch_instrumented(
                    WindowHostInput::Event(WindowHostEvent::TargetAbort {
                        request: WindowRequestId(request),
                        epoch: WindowEpoch(epoch),
                    }),
                    transition_id.map(|id| (id, epoch, "Destroy")),
                )?;
                self.restore_active_published_handles();
            }
            PumpCommand::TargetFailed {
                request,
                epoch,
                transition_id,
            } => {
                self.dispatch_instrumented(
                    WindowHostInput::Event(WindowHostEvent::TargetFailed {
                        request: WindowRequestId(request),
                        epoch: WindowEpoch(epoch),
                        failure: WindowHostFailure::Backend {
                            operation: WindowBackendOperation::AttachTarget,
                            code: -1,
                        },
                    }),
                    transition_id.map(|id| (id, epoch, "Destroy")),
                )?;
            }
            PumpCommand::Visibility { epoch, visible } => {
                if !visible {
                    self.reset_cursor_for_transition(WindowEpoch(epoch));
                }
                let requested_epoch = WindowEpoch(epoch);
                let requested_visibility = visibility(visible);
                if self.z_order_recovery_permitted {
                    self.dispatch(WindowHostInput::Command(WindowHostCommand::SetVisibility {
                        epoch: requested_epoch,
                        visibility: requested_visibility,
                    }))?;
                } else {
                    self.deferred_visibility = Some(requested_visibility);
                }
            }
            PumpCommand::Resize {
                epoch,
                placement,
                rect,
            } => {
                let key = WindowEpoch(epoch);
                if let Some(window) = self.hosts.get(&key) {
                    let (width, height) = window.resize_to_rect(placement, rect);
                    window.set_hud_geometry(
                        rect.left,
                        rect.top,
                        width,
                        height,
                        "geometry_resize_request",
                    );
                    self.parent_sizes.insert(key, (width, height));
                    self.send_lifecycle(PumpLifecycleEvent::Resized {
                        epoch,
                        width,
                        height,
                    })?;
                }
            }
            PumpCommand::RaisePresenter { epoch } => {
                if self.z_order_recovery_permitted {
                    self.dispatch(WindowHostInput::Command(WindowHostCommand::Raise {
                        epoch: WindowEpoch(epoch),
                    }))?;
                }
            }
            PumpCommand::RaiseHud { epoch, request } => {
                self.raise_diagnostics_for(WindowEpoch(epoch))
                    .count(request.origin.issued_counter(), 1);
                self.schedule_hud_raise(WindowEpoch(epoch), request);
            }
            PumpCommand::SetZOrderRecoveryPermit { permitted } => {
                self.z_order_recovery_permitted = permitted;
                if !permitted {
                    if crate::perf::is_enabled() {
                        let output = self.health.diagnostic_output_id();
                        for raise in &self.hud_raise_deadlines {
                            let diagnostic = self
                                .raise_diagnostics
                                .entry(raise.epoch)
                                .or_insert_with(|| {
                                    NativeDiagnostics::new(
                                        output,
                                        raise.epoch.0,
                                        "hud",
                                        "pump_raise",
                                    )
                                });
                            diagnostic.count(raise.request.origin.canceled_counter(), 1);
                            diagnostic.event("raise_cancel", || {
                                raise
                                    .request
                                    .sample()
                                    .u64("burst_slot", u64::from(raise.slot))
                                    .text("reason", "permit_disabled")
                            });
                        }
                    }
                    self.hud_raise_deadlines.clear();
                } else if let Some(requested_visibility) = self.deferred_visibility.take()
                    && let Some(epoch) = active_epoch(self.state)
                {
                    self.dispatch(WindowHostInput::Command(WindowHostCommand::SetVisibility {
                        epoch,
                        visibility: requested_visibility,
                    }))?;
                }
            }
            PumpCommand::ApplyOneShotIntents { epoch, mut intents } => {
                retain_owned_cursor_intents(
                    self.state,
                    self.cursor_routing,
                    WindowEpoch(epoch),
                    &mut intents,
                );
                apply_host_intent_to_epoch(&self.hosts, WindowEpoch(epoch), |host| {
                    host.apply_render_intents(&intents);
                });
            }
            PumpCommand::CursorActivity { epoch } => {
                let key = WindowEpoch(epoch);
                if cursor_input_epoch(self.state) == Some(key) {
                    let icon = self.cursor.record_external_activity(Instant::now());
                    self.apply_cursor_icon(key, icon);
                    self.record_cursor_health(key);
                }
            }
            PumpCommand::RenderFault { request, message } => {
                self.record_fault(&message);
                let _ = self.send_lifecycle(PumpLifecycleEvent::Fault {
                    request,
                    message: message.clone(),
                });
                self.dispatch(WindowHostInput::Command(WindowHostCommand::Close {
                    request: WindowRequestId(request),
                    reason: ClosingReason::BackendFault,
                }))?;
            }
            PumpCommand::Shutdown { request } => self.begin_shutdown(request),
        }
        Ok(())
    }

    fn spec_for(&self, placement: NativeVideoPlacement) -> WindowHostSpec {
        WindowHostSpec {
            placement,
            topology: if native_hud_overlay_enabled_for_placement(&self.config, placement) {
                HostWindowTopology::PresenterAndHud
            } else {
                HostWindowTopology::PresenterOnly
            },
        }
    }

    fn dispatch(&mut self, input: WindowHostInput) -> Result<(), String> {
        self.dispatch_instrumented(input, None)
    }

    fn dispatch_instrumented(
        &mut self,
        input: WindowHostInput,
        transition_action: Option<(u64, u64, &'static str)>,
    ) -> Result<(), String> {
        let transition = reduce_window_host(self.state, input);
        if let WindowHostTransitionStatus::Rejected(error) = transition.status {
            return Err(format!(
                "native window host contract rejected transition: {error:?}"
            ));
        }
        self.state = transition.state;
        // Native canvas touch is interpreted at wndproc ingress. Project this
        // same owner before effects can publish or retire either HWND; queued
        // raw input and direct activation use one generation boundary.
        self.pump_route
            .publish_native_input_epoch(cursor_input_epoch(self.state).map_or(0, |epoch| epoch.0));
        for effect in transition.effects {
            let action_host = transition_action.and_then(|(_, _, action)| match (action, effect) {
                ("Publish", WindowHostEffect::Publish { host, .. }) => Some(host),
                (
                    "Destroy",
                    WindowHostEffect::Destroy { host } | WindowHostEffect::DestroyOrphan { host },
                ) => Some(host),
                _ => None,
            });
            if let Some((transition_id, target_epoch, action)) = transition_action {
                if let Some(host) = action_host {
                    self.log_transition_native_action(
                        transition_id,
                        target_epoch,
                        action,
                        host.epoch.0,
                    );
                }
            }
            let target = transition_action
                .map(|(_, target_epoch, _)| self.presentation_probe_target(target_epoch));
            let action_hwnd = action_host
                .and_then(|host| self.hosts.get(&host.epoch))
                .map(|host| host.hwnd().0 as usize as u64)
                .unwrap_or(0);
            let _probe_scope =
                transition_action
                    .zip(target)
                    .map(|((transition_id, _, _), target)| {
                        crate::presentation_observer::TransitionScope::enter(transition_id, target)
                    });
            self.apply_effect(effect)?;
            if let (Some((transition_id, _, action)), Some(target), Some(_)) =
                (transition_action, target, action_host)
            {
                let probe_action = if action == "Publish" {
                    crate::presentation_observer::WindowAction::Publish
                } else {
                    crate::presentation_observer::WindowAction::Destroy
                };
                crate::presentation_observer::observe_for_transition(
                    transition_id,
                    target,
                    probe_action,
                    crate::presentation_observer::WindowRole::Presenter,
                    action_hwnd,
                    "native_window_pump",
                    format!("epoch={}", action_host.unwrap().epoch.0),
                );
            }
        }
        Ok(())
    }

    fn presentation_probe_target(
        &self,
        target_epoch: u64,
    ) -> crate::presentation_observer::TransitionTarget {
        self.requests
            .get(&WindowEpoch(target_epoch))
            .map(|request| match request.placement {
                NativeVideoPlacement::MainWindowChild => {
                    crate::presentation_observer::TransitionTarget::Main
                }
                NativeVideoPlacement::FullscreenBorderless => {
                    crate::presentation_observer::TransitionTarget::Fullscreen
                }
                NativeVideoPlacement::DetachedViewerChild
                | NativeVideoPlacement::DetachedWindow => {
                    crate::presentation_observer::TransitionTarget::Detached
                }
            })
            .unwrap_or(crate::presentation_observer::TransitionTarget::Unknown)
    }

    fn apply_effect(&mut self, effect: WindowHostEffect) -> Result<(), String> {
        match effect {
            WindowHostEffect::CreateHidden {
                request,
                epoch,
                spec,
            } => self.create_hidden(request, epoch, spec),
            WindowHostEffect::CancelCreate { epoch, .. } => {
                self.requests.remove(&epoch);
                Ok(())
            }
            WindowHostEffect::AttachTarget { host } => self.attach_target(host),
            WindowHostEffect::Publish { host, visibility } => self.publish_host(host, visibility),
            WindowHostEffect::ApplyVisibility { host, visibility } => {
                self.apply_visibility(host, visibility)
            }
            WindowHostEffect::ConfirmVisibility { host, visibility } => {
                self.confirm_visibility(host, visibility)
            }
            WindowHostEffect::Destroy { host } | WindowHostEffect::DestroyOrphan { host } => {
                self.destroy_host(host)
            }
            WindowHostEffect::DetachTarget { lease } => {
                self.send_lifecycle(PumpLifecycleEvent::Detached {
                    epoch: lease.epoch.0,
                })
            }
            WindowHostEffect::Raise { host } => {
                if let Some(window) = self.hosts.get(&host.epoch) {
                    let _ = window.raise_presenter_to_front();
                    window.observe_toast_after_presenter_raise();
                    crate::presentation_observer::observe(
                        crate::presentation_observer::WindowAction::Raise,
                        crate::presentation_observer::WindowRole::Presenter,
                        window.hwnd().0 as usize as u64,
                        "native_window_pump::Raise",
                        format!("epoch={}", host.epoch.0),
                    );
                }
                Ok(())
            }
            WindowHostEffect::ReportFailure { failure, .. } => {
                crate::logger::log(format!("native window host request failed: {failure:?}"));
                Ok(())
            }
            WindowHostEffect::HostLost { host } => {
                self.remove_lost_host(host);
                self.send_lifecycle(PumpLifecycleEvent::Detached {
                    epoch: host.epoch.0,
                })
            }
            WindowHostEffect::Closed { .. } => {
                self.finish_typed_shutdown();
                Ok(())
            }
        }
    }

    fn create_hidden(
        &mut self,
        request: WindowRequestId,
        epoch: WindowEpoch,
        spec: WindowHostSpec,
    ) -> Result<(), String> {
        let Some(placement) = self.requests.get(&epoch).copied() else {
            return Err(format!("missing placement request for epoch {}", epoch.0));
        };
        let width = (placement.rect.right - placement.rect.left).max(1) as u32;
        let height = (placement.rect.bottom - placement.rect.top).max(1) as u32;
        let presenter_sink = super::native_window::NativeVideoWindowEventSink::new(
            epoch.0,
            epoch.0,
            NativeVideoWindowSource::Presenter,
            self.pump_route.clone(),
            self.render_route.clone(),
        )
        .with_detached_activation_host(
            placement.owner_hwnd,
            Arc::clone(&self.source_epoch),
            Arc::clone(&self.cancel),
        );
        let hud_sink = super::native_window::NativeVideoWindowEventSink::new(
            epoch.0,
            epoch.0,
            NativeVideoWindowSource::Hud,
            self.pump_route.clone(),
            self.render_route.clone(),
        )
        .with_detached_activation_host(
            placement.owner_hwnd,
            Arc::clone(&self.source_epoch),
            Arc::clone(&self.cancel),
        );
        let create_t0 = Instant::now();
        let mut window = NativeWindowHost::create(NativeWindowHostConfig {
            window: super::native_window::NativeVideoWindowConfig {
                mode: native_window_mode_for_placement(placement.placement, placement.rect),
                owner_hwnd: native_window_owner_for_placement(
                    placement.owner_hwnd,
                    placement.placement,
                ),
                initially_visible: false,
                activate_on_show: placement.activate_on_show,
                close_on_escape: false,
                event_sink: Some(presenter_sink),
                generation: epoch.0,
            },
            hud: if spec.topology == HostWindowTopology::PresenterAndHud {
                NativeHudWindowRequest::Enabled { width, height }
            } else {
                NativeHudWindowRequest::Disabled
            },
            event_sink: hud_sink,
        })?;
        let create_ms = create_t0.elapsed().as_secs_f64() * 1000.0;
        window.bind_diagnostics(self.health.diagnostic_output_id(), epoch.0);
        window.diagnostics().snapshot("pump_context", || {
            DiagnosticSample::new()
                .u64("request_id", placement.request)
                .u64("source_epoch", self.source_epoch.load(Ordering::Acquire))
                .text("placement", placement.placement.label())
                .u64("owner_hwnd", placement.owner_hwnd)
        });
        window.set_editor_ui_snapshot(self.config.editor_ui_snapshot.clone());
        window.set_main_hwnd_for_raise_check(self.config.main_hwnd_for_raise);
        let actual_spec = WindowHostSpec {
            placement: spec.placement,
            topology: if window.has_hud() {
                HostWindowTopology::PresenterAndHud
            } else {
                HostWindowTopology::PresenterOnly
            },
        };
        let windows = window.contract_windows();
        self.health.record_window_handles(
            epoch.0,
            window.hwnd().0 as usize as u64,
            window.hud_hwnd(),
            false,
        );
        #[cfg(feature = "test-script")]
        let ui_smoke_host_publisher = super::native_ui_smoke::NativeUiSmokeHostPublisher::new(
            self.ui_smoke_output_id,
            request.0,
            epoch,
            placement.placement,
            placement.owner_hwnd,
            windows,
        )?;
        self.hosts.insert(epoch, window);
        #[cfg(feature = "test-script")]
        self.ui_smoke_host_publishers
            .insert(epoch, ui_smoke_host_publisher);
        self.parent_sizes.insert(epoch, (width, height));
        let dispatch_t0 = Instant::now();
        let result = self.dispatch(WindowHostInput::Event(WindowHostEvent::WindowCreated {
            request,
            epoch,
            spec: actual_spec,
            windows,
        }));
        crate::logger::log(format!(
            "[native-video] pump create_hidden epoch={} placement={} \
             create_window={create_ms:.1}ms dispatch_with_attach={:.1}",
            epoch.0,
            placement.placement.label(),
            dispatch_t0.elapsed().as_secs_f64() * 1000.0,
        ));
        result
    }

    fn attach_target(&mut self, host: HostedWindow) -> Result<(), String> {
        let Some(window) = self.hosts.get(&host.epoch) else {
            return Err(format!(
                "missing window host for attach epoch {}",
                host.epoch.0
            ));
        };
        let Some(placement) = self.requests.get(&host.epoch) else {
            return Err(format!(
                "missing placement for attach epoch {}",
                host.epoch.0
            ));
        };
        let width = (placement.rect.right - placement.rect.left).max(1) as u32;
        let height = (placement.rect.bottom - placement.rect.top).max(1) as u32;
        self.send_lifecycle(PumpLifecycleEvent::Attach {
            request: host.request.0,
            epoch: host.epoch.0,
            targets: window.render_target_transfer(),
            width,
            height,
            pixels_per_point: window.os_pixels_per_point(),
            observation: window.observe(),
            presenter_hwnd: window.hwnd().0 as usize as u64,
        })
    }

    fn target_ready(
        &mut self,
        request: u64,
        epoch: u64,
        topology: HostWindowTopology,
        startup_intents: Vec<NativeWindowIntent>,
        issued_at: Instant,
    ) -> Result<(), String> {
        let queue_ms = issued_at.elapsed().as_secs_f64() * 1000.0;
        let key = WindowEpoch(epoch);
        let Some(window) = self.hosts.remove(&key) else {
            return Ok(());
        };
        let topology_t0 = Instant::now();
        let window = window.retain_render_topology(topology);
        self.hosts.insert(key, window);
        let topology_ms = topology_t0.elapsed().as_secs_f64() * 1000.0;
        let intents_t0 = Instant::now();
        self.apply_window_intents(key, &startup_intents);
        let intents_ms = intents_t0.elapsed().as_secs_f64() * 1000.0;
        let dispatch_t0 = Instant::now();
        let result = self.dispatch(WindowHostInput::Event(WindowHostEvent::TargetReady {
            request: WindowRequestId(request),
            epoch: key,
        }));
        crate::logger::log(format!(
            "[native-video] pump target_ready request={request} epoch={epoch} \
             queue={queue_ms:.1}ms topology={topology_ms:.1} intents={intents_ms:.1} \
             dispatch_prepare={:.1} intents_len={}",
            dispatch_t0.elapsed().as_secs_f64() * 1000.0,
            startup_intents.len(),
        ));
        result
    }

    fn publish_host(
        &mut self,
        host: HostedWindow,
        visibility: WindowVisibility,
    ) -> Result<(), String> {
        self.reset_cursor_for_transition(host.epoch);
        let Some(window) = self.hosts.get(&host.epoch) else {
            return Err(format!(
                "missing window host for publish epoch {}",
                host.epoch.0
            ));
        };
        let placement = self
            .requests
            .get(&host.epoch)
            .copied()
            .ok_or_else(|| format!("missing placement for publish epoch {}", host.epoch.0))?;
        let show_t0 = Instant::now();
        match visibility {
            WindowVisibility::Visible => {
                let _ = window.show_for_placement(placement.activate_on_show, placement.placement);
                window.set_hud_window_visible(true);
                self.presenter_visibility.publish_hidden(false);
            }
            WindowVisibility::Hidden => {
                let _ = window.hide();
                self.presenter_visibility.publish_hidden(true);
            }
        }
        let show_ms = show_t0.elapsed().as_secs_f64() * 1000.0;
        let rest_t0 = Instant::now();
        self.hwnd_out
            .store(window.hwnd().0 as usize as u64, Ordering::Release);
        self.hud_hwnd_out
            .store(window.hud_hwnd(), Ordering::Release);
        self.health.record_window_published(
            host.epoch.0,
            window.hwnd().0 as usize as u64,
            window.hud_hwnd(),
            placement.placement,
            visibility == WindowVisibility::Visible,
        );
        self.validate_published_window_owner(window.hwnd().0 as usize as u64);
        if window.hud_hwnd() != 0 {
            self.validate_published_window_owner(window.hud_hwnd());
        }
        crate::logger::log(format!(
            "[native-video] pump publish_host epoch={} placement={} visible={} \
             show={show_ms:.1}ms rest={:.1}",
            host.epoch.0,
            placement.placement.label(),
            visibility == WindowVisibility::Visible,
            rest_t0.elapsed().as_secs_f64() * 1000.0,
        ));
        self.send_lifecycle(PumpLifecycleEvent::Published {
            request: host.request.0,
            epoch: host.epoch.0,
        })
    }

    fn apply_visibility(
        &mut self,
        host: HostedWindow,
        visibility: WindowVisibility,
    ) -> Result<(), String> {
        if let Some(window) = self.hosts.get(&host.epoch) {
            let placement = self.requests.get(&host.epoch).copied();
            match visibility {
                WindowVisibility::Visible => {
                    let placement = placement.ok_or_else(|| {
                        format!("missing placement for visibility epoch {}", host.epoch.0)
                    })?;
                    let _ =
                        window.show_for_placement(placement.activate_on_show, placement.placement);
                    window.set_hud_window_visible(true);
                }
                WindowVisibility::Hidden => {
                    let _ = window.hide();
                }
            }
        }
        self.publish_visibility_confirmation(host, visibility)
    }

    fn confirm_visibility(
        &mut self,
        host: HostedWindow,
        visibility: WindowVisibility,
    ) -> Result<(), String> {
        self.publish_visibility_confirmation(host, visibility)
    }

    fn publish_visibility_confirmation(
        &mut self,
        host: HostedWindow,
        visibility: WindowVisibility,
    ) -> Result<(), String> {
        // WindowHostState is authoritative. Re-publish its projection before the
        // acknowledgement so App and render observe the confirmed state even for
        // an idempotent request that performs no native show/hide operation.
        self.presenter_visibility
            .publish_hidden(visibility == WindowVisibility::Hidden);
        self.health
            .record_visibility(host.epoch.0, visibility == WindowVisibility::Visible);
        self.send_lifecycle(PumpLifecycleEvent::VisibilityApplied {
            epoch: host.epoch.0,
            visible: visibility == WindowVisibility::Visible,
        })
    }

    fn destroy_host(&mut self, host: HostedWindow) -> Result<(), String> {
        self.reset_cursor_for_transition(host.epoch);
        self.clear_published_if_matches(host.epoch);
        if let Some(mut window) = self.hosts.remove(&host.epoch) {
            window.diagnostics().finish("destroy");
            window.destroy();
        }
        if let Some(diagnostic) = self.raise_diagnostics.remove(&host.epoch) {
            diagnostic.finish("destroy");
        }
        #[cfg(feature = "test-script")]
        self.ui_smoke_host_publishers.remove(&host.epoch);
        self.requests.remove(&host.epoch);
        self.parent_sizes.remove(&host.epoch);
        self.health.clear_window_handles_if_epoch(host.epoch.0);
        let result = self.dispatch(WindowHostInput::Event(WindowHostEvent::WindowDestroyed {
            lease: host.lease(),
        }));
        self.refresh_window_health();
        result
    }

    fn remove_lost_host(&mut self, host: HostedWindow) {
        self.reset_cursor_for_transition(host.epoch);
        self.clear_published_if_matches(host.epoch);
        if let Some(window) = self.hosts.remove(&host.epoch) {
            window.diagnostics().finish("host_lost");
        }
        if let Some(diagnostic) = self.raise_diagnostics.remove(&host.epoch) {
            diagnostic.finish("host_lost");
        }
        #[cfg(feature = "test-script")]
        self.ui_smoke_host_publishers.remove(&host.epoch);
        self.requests.remove(&host.epoch);
        self.parent_sizes.remove(&host.epoch);
        self.health.clear_window_handles_if_epoch(host.epoch.0);
        self.refresh_window_health();
    }

    fn clear_published_if_matches(&self, epoch: WindowEpoch) {
        let Some(window) = self.hosts.get(&epoch) else {
            return;
        };
        let hwnd = window.hwnd().0 as usize as u64;
        let _ = self
            .hwnd_out
            .compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Acquire);
        let hud = window.hud_hwnd();
        if hud != 0 {
            let _ = self
                .hud_hwnd_out
                .compare_exchange(hud, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }

    fn refresh_window_health(&self) {
        let (host, visible) = match self.state {
            WindowHostState::Visible { host, .. } => (host, true),
            WindowHostState::Hidden { host, .. } => (host, false),
            _ => return,
        };
        let Some(window) = self.hosts.get(&host.epoch) else {
            return;
        };
        self.health.record_window_handles(
            host.epoch.0,
            window.hwnd().0 as usize as u64,
            window.hud_hwnd(),
            visible,
        );
    }

    fn log_transition_native_action(
        &self,
        request: u64,
        target_epoch: u64,
        effect: &str,
        action_epoch: u64,
    ) {
        let target = self
            .requests
            .get(&WindowEpoch(target_epoch))
            .map(|request| match request.placement {
                NativeVideoPlacement::MainWindowChild => "MainWindow",
                NativeVideoPlacement::FullscreenBorderless => "Fullscreen",
                NativeVideoPlacement::DetachedViewerChild
                | NativeVideoPlacement::DetachedWindow => "DetachedWindow",
            })
            .unwrap_or("Unknown");
        let hwnd = self
            .hosts
            .get(&WindowEpoch(action_epoch))
            .map(|host| host.hwnd().0 as usize as u64)
            .unwrap_or(0);
        crate::logger::log(format!(
            "[presentation-transition] id={request} target={target} effect={effect} hwnd=0x{hwnd:x}"
        ));
    }

    fn restore_active_published_handles(&self) {
        let host = match self.state {
            WindowHostState::Visible { host, .. } | WindowHostState::Hidden { host, .. } => host,
            _ => return,
        };
        let Some(window) = self.hosts.get(&host.epoch) else {
            return;
        };
        self.hwnd_out
            .store(window.hwnd().0 as usize as u64, Ordering::Release);
        self.hud_hwnd_out
            .store(window.hud_hwnd(), Ordering::Release);
        self.refresh_window_health();
    }

    fn validate_published_window_owner(&self, hwnd_raw: u64) {
        let expected = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        let actual = unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                windows::Win32::Foundation::HWND(hwnd_raw as usize as *mut _),
                None,
            )
        };
        #[cfg(any(debug_assertions, test))]
        assert_eq!(
            actual, expected,
            "published native video HWND must belong to its pump thread"
        );
        if actual != expected {
            self.health
                .record_owner_mismatch(expected, actual, hwnd_raw);
        }
    }

    fn begin_shutdown(&mut self, request: u64) {
        if self.quitting || matches!(self.state, WindowHostState::Closed) {
            return;
        }
        if let Some(epoch) = active_epoch(self.state) {
            self.reset_cursor_for_transition(epoch);
        }
        self.shutdown_request = self.shutdown_request.max(request);
        if let Err(err) = self.dispatch(WindowHostInput::Command(WindowHostCommand::Shutdown {
            request: WindowRequestId(self.shutdown_request),
        })) {
            let faults = self.channel_fault.take();
            let message = faults
                .quarantine_message(self.shutdown_started())
                .unwrap_or(err);
            self.record_fault(&message);
            let hosts: Vec<_> = self.hosts.keys().copied().collect();
            for epoch in hosts {
                if let Some(mut window) = self.hosts.remove(&epoch) {
                    self.clear_published_handles(&window);
                    window.diagnostics().finish("shutdown_fault");
                    window.destroy();
                }
            }
            #[cfg(feature = "test-script")]
            self.ui_smoke_host_publishers.clear();
            self.finish_typed_shutdown();
        }
    }

    fn finish_typed_shutdown(&mut self) {
        if self.quitting {
            return;
        }
        for diagnostic in self.raise_diagnostics.values() {
            diagnostic.finish("shutdown");
        }
        self.hwnd_out.store(0, Ordering::Release);
        self.hud_hwnd_out.store(0, Ordering::Release);
        self.health.clear_window_handles();
        self.presenter_visibility.publish_hidden(false);
        #[cfg(feature = "test-script")]
        self.ui_smoke_host_publishers.clear();
        self.closed.store(true, Ordering::Release);
        let _ = self.send_lifecycle(PumpLifecycleEvent::Shutdown);
        self.quitting = true;
        post_typed_pump_quit();
    }

    fn clear_published_handles(&self, window: &NativeWindowHost) {
        let hwnd = window.hwnd().0 as usize as u64;
        let _ = self
            .hwnd_out
            .compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Acquire);
        let hud = window.hud_hwnd();
        if hud != 0 {
            let _ = self
                .hud_hwnd_out
                .compare_exchange(hud, 0, Ordering::AcqRel, Ordering::Acquire);
        }
    }

    fn quarantine(&mut self, message: String) {
        self.record_fault(&message);
        if !self.quitting {
            self.begin_shutdown(self.shutdown_request.saturating_add(1));
        }
    }

    fn record_fault(&self, message: &str) {
        // The render thread has already logged its detail before sending RenderFault.
        // Publish synchronously even when init_error is locked, and log only the first fault.
        if !self.faulted.swap(true, Ordering::AcqRel) {
            crate::logger::log(format!("[native-video] session quarantined: {message}"));
        }
        let rendered = super::NATIVE_VIDEO_FAULT_MESSAGE.to_string();
        match self.init_error.try_lock() {
            Ok(mut slot) => {
                if slot.is_none() {
                    *slot = Some(rendered);
                }
                self.ui_event_tx.wake_ui();
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                let init_error = Arc::clone(&self.init_error);
                let ui_event_tx = self.ui_event_tx.clone();
                let _ = std::thread::Builder::new()
                    .name("native-video-quarantine-report".to_string())
                    .spawn(move || {
                        if let Ok(mut slot) = init_error.lock()
                            && slot.is_none()
                        {
                            *slot = Some(rendered);
                        }
                        ui_event_tx.wake_ui();
                    });
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {}
        }
    }

    fn send_lifecycle(&self, event: PumpLifecycleEvent) -> Result<(), String> {
        match self.lifecycle_tx.try_send(event) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => {
                self.channel_fault.record(
                    NativeChannelRoute::Lifecycle,
                    NativeChannelFaultKind::Overflow,
                );
                Err("native window lifecycle queue is full".to_string())
            }
            Err(TrySendError::Disconnected(_)) => {
                self.channel_fault.record(
                    NativeChannelRoute::Lifecycle,
                    NativeChannelFaultKind::Disconnected,
                );
                if self.shutdown_started() {
                    Ok(())
                } else {
                    Err("native window lifecycle queue disconnected".to_string())
                }
            }
        }
    }

    fn drain_window_events(&mut self) -> Result<(), String> {
        let (diagnostics, lost) = self.pump_events.drain_raise_diagnostics();
        for (sample, replaced) in diagnostics {
            let diagnostic = self.raise_diagnostics_for(WindowEpoch(sample.epoch));
            diagnostic.count(
                if replaced {
                    "raise_windowpos_replaced"
                } else {
                    "raise_windowpos_issued"
                },
                1,
            );
            diagnostic.event("raise_route", || {
                DiagnosticSample::new()
                    .u64("request_sequence", sample.sequence)
                    .u64("issued_us", sample.observed_us)
                    .u64("windowpos_flags", u64::from(sample.flags))
                    .i64("windowpos_insert_after", sample.insert_after)
                    .bool("replaced", replaced)
            });
        }
        if lost != 0 {
            self.raise_diagnostics_for(WindowEpoch(0))
                .count("raise_route_diagnostic_lost", lost);
        }
        let active_before_drain = cursor_input_epoch(self.state);
        let mut cursor_events = Vec::new();
        #[cfg(feature = "test-script")]
        let mut ui_smoke_input_receipts = Vec::new();
        for envelope in self.pump_events.drain() {
            let epoch = WindowEpoch(envelope.epoch);
            if !self.hosts.contains_key(&epoch) {
                if matches!(envelope.event, NativeVideoWindowEvent::RequestRaiseHud) {
                    self.raise_diagnostics_for(epoch)
                        .count("raise_retired_event", 1);
                }
                continue;
            }
            if let Some(event) = cursor_routing_event_for_epoch(active_before_drain, &envelope) {
                cursor_events.push(event);
                #[cfg(feature = "test-script")]
                if let Some(metadata) = envelope.smoke_metadata {
                    let receipt = match &envelope.event {
                        NativeVideoWindowEvent::MouseMove(mouse) => Some((
                            super::native_ui_smoke::NativeUiSmokeInputKind::MouseMove,
                            mouse.x,
                            mouse.y,
                        )),
                        NativeVideoWindowEvent::MouseButton(button)
                            if button.button == NativeVideoMouseButton::Left =>
                        {
                            Some((
                                if button.down {
                                    super::native_ui_smoke::NativeUiSmokeInputKind::LeftButtonDown
                                } else {
                                    super::native_ui_smoke::NativeUiSmokeInputKind::LeftButtonUp
                                },
                                button.x,
                                button.y,
                            ))
                        }
                        _ => None,
                    };
                    if let Some((kind, x, y)) = receipt {
                        ui_smoke_input_receipts.push((
                            epoch,
                            metadata,
                            envelope.source,
                            x,
                            y,
                            kind,
                        ));
                    }
                }
            }
            match envelope.event {
                NativeVideoWindowEvent::CloseRequested { .. } => {
                    self.ui_event_tx.send(
                        self.source_epoch.load(Ordering::Acquire),
                        NativeVideoOutputEvent::Window(envelope.event.clone()),
                    );
                    let request = self.next_internal_request();
                    self.dispatch(WindowHostInput::Command(WindowHostCommand::Close {
                        request: WindowRequestId(request),
                        reason: ClosingReason::UserClose,
                    }))?;
                }
                NativeVideoWindowEvent::Destroyed => {
                    if let Some(host) = self.hosted_for_epoch(epoch) {
                        self.dispatch(WindowHostInput::Event(WindowHostEvent::WindowDestroyed {
                            lease: host.lease(),
                        }))?;
                        if matches!(self.state, WindowHostState::Empty) {
                            let request = self.next_internal_request();
                            self.dispatch(WindowHostInput::Command(WindowHostCommand::Close {
                                request: WindowRequestId(request),
                                reason: ClosingReason::HostDestroyed,
                            }))?;
                        }
                    }
                }
                NativeVideoWindowEvent::GeometryChanged { x, y, w, h, .. } => {
                    if let Some(window) = self.hosts.get(&epoch) {
                        window.set_hud_geometry(x, y, w, h, "geometry_window_event");
                    }
                }
                NativeVideoWindowEvent::DpiChanged { suggested_rect, .. } => {
                    if let Some(window) = self.hosts.get(&epoch) {
                        let width = (suggested_rect.right - suggested_rect.left).max(1) as u32;
                        let height = (suggested_rect.bottom - suggested_rect.top).max(1) as u32;
                        window.set_hud_geometry(
                            suggested_rect.left,
                            suggested_rect.top,
                            width,
                            height,
                            "geometry_dpi_event",
                        );
                    }
                }
                NativeVideoWindowEvent::RequestRaiseHud => {
                    let request = envelope.raise_diagnostic.map_or_else(
                        || HudRaiseRequest::issued(HudRaiseOrigin::WindowPos),
                        |sample| HudRaiseRequest {
                            origin: HudRaiseOrigin::WindowPos,
                            sequence: sample.sequence,
                            issued_us: sample.observed_us,
                            flags: sample.flags,
                            insert_after: sample.insert_after,
                        },
                    );
                    self.schedule_hud_raise(epoch, request);
                }
                NativeVideoWindowEvent::RequestFocusClaim {
                    foreground_hwnd_at_down,
                } => {
                    if self.z_order_recovery_permitted
                        && let Some(window) = self.hosts.get(&epoch)
                        && focus_claim_allowed(window, envelope.source, foreground_hwnd_at_down)
                    {
                        window.apply_render_intents(&[NativeWindowIntent::ClaimTextInputFocus]);
                    }
                }
                _ => {}
            }
        }
        if let Some(epoch) = active_before_drain
            && cursor_input_epoch(self.state) == Some(epoch)
            && self.hosts.contains_key(&epoch)
            && !cursor_events.is_empty()
        {
            let local_capture = self
                .hosts
                .get(&epoch)
                .and_then(NativeWindowHost::cursor_capture_source);
            let batch =
                reduce_cursor_routing_batch(self.cursor_routing, &cursor_events, local_capture);
            self.cursor_routing = batch.state;
            let icon = self.cursor.apply_input_batch(
                batch.state.input_ownership(),
                batch.activity,
                Instant::now(),
            );
            self.apply_cursor_icon(epoch, icon);
            self.record_cursor_health(epoch);
            #[cfg(feature = "test-script")]
            for (receipt_epoch, metadata, source, event_x, event_y, input_kind) in
                ui_smoke_input_receipts
            {
                if receipt_epoch != epoch {
                    continue;
                }
                let Some(request) = self.requests.get(&epoch) else {
                    continue;
                };
                let Some(window) = self.hosts.get(&epoch) else {
                    continue;
                };
                super::native_ui_smoke::record_pump_receipt(
                    metadata,
                    super::native_ui_smoke::NativeUiSmokePumpReceipt {
                        output: self.ui_smoke_output_id,
                        epoch: epoch.0,
                        placement: request.placement,
                        owner_hwnd: request.owner_hwnd,
                        windows: window.contract_windows(),
                        source,
                        event_x,
                        event_y,
                        input_kind,
                    },
                );
            }
        }
        if crate::perf::is_enabled() {
            self.raise_diagnostics.retain(|epoch, diagnostic| {
                let live = epoch.0 == 0
                    || self.hosts.contains_key(epoch)
                    || self.requests.contains_key(epoch)
                    || self
                        .hud_raise_deadlines
                        .iter()
                        .any(|raise| raise.epoch == *epoch);
                if !live {
                    diagnostic.finish("retired");
                }
                live
            });
        }
        Ok(())
    }

    fn hosted_for_epoch(&self, epoch: WindowEpoch) -> Option<HostedWindow> {
        let request = self.requests.get(&epoch)?;
        let window = self.hosts.get(&epoch)?;
        Some(HostedWindow {
            request: WindowRequestId(request.request),
            epoch,
            spec: WindowHostSpec {
                placement: request.placement,
                topology: if window.has_hud() {
                    HostWindowTopology::PresenterAndHud
                } else {
                    HostWindowTopology::PresenterOnly
                },
            },
            windows: window.contract_windows(),
        })
    }

    fn next_internal_request(&mut self) -> u64 {
        let highest_external = self
            .requests
            .values()
            .map(|request| request.request)
            .max()
            .unwrap_or(0);
        self.shutdown_request = self
            .shutdown_request
            .max(highest_external)
            .saturating_add(1);
        self.shutdown_request
    }

    fn apply_latest_visual(&mut self) {
        let update = self
            .latest
            .visual
            .try_lock()
            .ok()
            .and_then(|mut latest| latest.take());
        let Some(update) = update else {
            return;
        };
        let epoch = WindowEpoch(update.epoch);
        if !self.hosts.contains_key(&epoch) {
            return;
        }
        self.apply_window_intents(epoch, &update.window_intents);
        let Some(window) = self.hosts.get_mut(&epoch) else {
            return;
        };
        let region_update = if let Some(mut regions) = update.hud_regions {
            window.diagnostics().snapshot("region_requested", || {
                let mut sample = DiagnosticSample::new()
                    .u64(
                        "hash",
                        super::native_window_host::hash_hud_regions(&regions),
                    )
                    .u64("count", regions.len() as u64)
                    .bool("empty", regions.is_empty());
                for (index, rect) in regions.iter().take(8).enumerate() {
                    sample = sample.rect(
                        [
                            "region_0", "region_1", "region_2", "region_3", "region_4", "region_5",
                            "region_6", "region_7",
                        ][index],
                        [rect.left, rect.top, rect.right, rect.bottom],
                    );
                }
                sample.u64("rects_omitted", regions.len().saturating_sub(8) as u64)
            });
            let reason = if update.fullscreen_overlay_active
                && window.has_hud()
                && !window.foreground_allows_hud_raise(false)
            {
                regions.clear();
                window
                    .diagnostics()
                    .count("region_foreground_suppressed", 1);
                super::native_window_host::ToastRegionRequestReason::ForegroundSuppressed
            } else {
                super::native_window_host::ToastRegionRequestReason::RenderSnapshot
            };
            Some(super::native_window_host::ToastRegionUpdate {
                publication: window.apply_hud_regions(
                    &regions,
                    update.toast_active,
                    update.debug_description,
                ),
                reason,
                empty: regions.is_empty(),
            })
        } else {
            None
        };
        window.observe_toast_visual_update(
            update.toast_active,
            update.toast_diagnostic,
            region_update,
        );
    }

    fn raise_diagnostics_for(&mut self, epoch: WindowEpoch) -> &NativeDiagnostics {
        if !crate::perf::is_enabled() {
            return &self.disabled_diagnostics;
        }
        let output = self.health.diagnostic_output_id();
        self.raise_diagnostics
            .entry(epoch)
            .or_insert_with(|| NativeDiagnostics::new(output, epoch.0, "hud", "pump_raise"))
    }

    fn schedule_hud_raise(&mut self, epoch: WindowEpoch, request: HudRaiseRequest) {
        self.raise_diagnostics_for(epoch)
            .count(request.origin.consumed_counter(), 1);
        if !self.z_order_recovery_permitted {
            self.raise_diagnostics_for(epoch)
                .count("raise_permit_denied", 1);
            return;
        }
        let now = Instant::now();
        let diagnostic_enabled = crate::perf::is_enabled();
        let mut replaced_by_origin = [0u64; 3];
        if diagnostic_enabled {
            for queued in &self.hud_raise_deadlines {
                if queued.epoch == epoch {
                    replaced_by_origin[queued.request.origin.index()] += 1;
                }
            }
        }
        let before = if diagnostic_enabled {
            self.hud_raise_deadlines.len()
        } else {
            0
        };
        self.hud_raise_deadlines
            .retain(|queued| queued.epoch != epoch);
        let replaced = if diagnostic_enabled {
            before - self.hud_raise_deadlines.len()
        } else {
            0
        };
        self.raise_diagnostics_for(epoch)
            .count("raise_burst_slots_replaced", replaced as u64);
        if diagnostic_enabled {
            let diagnostic = self.raise_diagnostics_for(epoch);
            for origin in [
                HudRaiseOrigin::VstHook,
                HudRaiseOrigin::Hover,
                HudRaiseOrigin::WindowPos,
            ] {
                diagnostic.count(
                    origin.replaced_counter(),
                    replaced_by_origin[origin.index()],
                );
            }
        }
        self.raise_diagnostics_for(epoch)
            .event("raise_schedule", || {
                request.sample().u64("replaced_slots", replaced as u64)
            });
        for (slot, offset) in HUD_RAISE_RETRY_OFFSETS.into_iter().enumerate() {
            self.hud_raise_deadlines.push_back(ScheduledHudRaise {
                epoch,
                deadline: now + offset,
                request,
                slot: slot as u8,
            });
        }
    }

    fn run_periodic_work(&mut self) {
        let now = Instant::now();
        if let Some(epoch) = cursor_input_epoch(self.state) {
            let icon = self.cursor.tick(now);
            self.apply_cursor_icon(epoch, icon);
            self.record_cursor_health(epoch);
        }
        while self
            .hud_raise_deadlines
            .front()
            .is_some_and(|raise| raise.deadline <= now)
        {
            if let Some(raise) = self.hud_raise_deadlines.pop_front() {
                let outcome = if !self.z_order_recovery_permitted {
                    "raise_permit_denied"
                } else if let Some(window) = self.hosts.get(&raise.epoch) {
                    window.try_raise_hud_to_top()
                } else {
                    "raise_no_host"
                };
                let diagnostic = self.raise_diagnostics_for(raise.epoch);
                diagnostic.count("raise_burst_slot_consumed", 1);
                diagnostic.count(outcome, 1);
                // Skips, including raise_menu_open, consume the slot without a Win32 attempt.
                diagnostic.count(
                    "raise_apply_attempt",
                    u64::from(matches!(outcome, "raise_applied" | "raise_apply_failed")),
                );
                diagnostic.event("raise_burst", || {
                    raise
                        .request
                        .sample()
                        .u64("burst_slot", u64::from(raise.slot))
                        .text("outcome", outcome)
                });
            }
        }

        if crate::perf::is_enabled() {
            // The source can change while the same HWND/target epoch survives.
            // Compare only owner-local scalar context on an existing wake; this
            // does not introduce a sampling timer or query another thread's HWND.
            for (epoch, window) in &self.hosts {
                if let Some(request) = self.requests.get(epoch) {
                    window.diagnostics().snapshot("pump_context", || {
                        DiagnosticSample::new()
                            .u64("request_id", request.request)
                            .u64("source_epoch", self.source_epoch.load(Ordering::Acquire))
                            .text("placement", request.placement.label())
                            .u64("owner_hwnd", request.owner_hwnd)
                    });
                }
            }
            if self
                .last_diagnostic_sample
                .is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_secs(1))
            {
                self.last_diagnostic_sample = Some(now);
                for window in self.hosts.values() {
                    window.sample_diagnostic_windows();
                }
            }
            for window in self.hosts.values() {
                window.diagnostics().boundary_at(now);
            }
            for diagnostic in self.raise_diagnostics.values() {
                diagnostic.boundary_at(now);
            }
        }

        if now.duration_since(self.last_child_reflow) >= CHILD_REFLOW_TICK {
            self.last_child_reflow = now;
            let epochs: Vec<_> = self.hosts.keys().copied().collect();
            for epoch in epochs {
                let Some(request) = self.requests.get(&epoch).copied() else {
                    continue;
                };
                if !request.placement.is_child_window() {
                    continue;
                }
                let current = self.parent_sizes.get(&epoch).copied().unwrap_or((1, 1));
                if let Some(window) = self.hosts.get(&epoch) {
                    let next = window.reflow_child_to_parent_client(request.owner_hwnd, current);
                    self.parent_sizes.insert(epoch, next);
                }
            }
        }

        if now.duration_since(self.last_observation) >= OBSERVATION_TICK {
            self.last_observation = now;
            // Reuse this existing pump wake; only changed active-toast observations log.
            for window in self.hosts.values() {
                window.observe_toast_windows_at_pump_boundary(Instant::now());
            }
            if let Some(epoch) = active_epoch(self.state)
                && let Some(value) = self.observe_window(epoch)
                && let Ok(mut latest) = self.latest.observation.try_lock()
            {
                *latest = Some(PumpObservation {
                    epoch: epoch.0,
                    value,
                });
            }
        }
    }

    fn apply_window_intents(&mut self, epoch: WindowEpoch, intents: &[NativeWindowIntent]) {
        for intent in intents {
            if let NativeWindowIntent::SetCursorPolicy {
                icon,
                auto_hide_allowed,
            } = *intent
            {
                let applied_before = self.cursor.applied_icon();
                let resolved =
                    self.cursor
                        .set_render_policy(icon, auto_hide_allowed, Instant::now());
                super::cursor_debug::log(format_args!(
                    "layer=pump event=set_render_policy epoch={} window={:?} icon={icon:?} auto_hide_allowed={auto_hide_allowed} applied_before={applied_before:?} returned={resolved:?} applied_after={:?}",
                    epoch.0,
                    self.cursor_routing.source(),
                    self.cursor.applied_icon(),
                ));
                self.apply_cursor_icon(epoch, resolved);
            }
        }
        if let Some(window) = self.hosts.get(&epoch) {
            window.apply_render_intents(intents);
        }
        self.record_cursor_health(epoch);
    }

    fn observe_window(&self, epoch: WindowEpoch) -> Option<NativeWindowObservation> {
        let mut observation = self.hosts.get(&epoch)?.observe();
        observation.cursor_input = self.cursor_routing.input_ownership();
        observation.cursor_hidden = self.cursor.hidden();
        observation.cursor_last_activity = self.cursor.last_activity();
        Some(observation)
    }

    fn reset_cursor_for_transition(&mut self, epoch: WindowEpoch) {
        self.cursor_routing = CursorRoutingState::Unknown;
        let icon = self.cursor.reset_for_transition(Instant::now());
        debug_assert!(icon.is_none());
        self.record_cursor_health(epoch);
    }

    fn apply_cursor_icon(
        &self,
        epoch: WindowEpoch,
        icon: Option<super::native_window_host::NativeCursorIcon>,
    ) {
        let active_epoch = cursor_input_epoch(self.state);
        let input_owned = self.cursor.input_owned();
        let routing_ownership = self.cursor_routing.input_ownership();
        let window_source = self.cursor_routing.source();
        let applied_icon = self.cursor.applied_icon();
        let requested_icon = icon.or(applied_icon);
        if active_epoch != Some(epoch)
            || !input_owned
            || routing_ownership != super::native_cursor::CursorInputOwnership::Owned
        {
            super::cursor_debug::log(format_args!(
                "layer=pump event=apply_cursor_icon epoch={} window={window_source:?} hwnd=0x0 asked={requested_icon:?} reducer_output={icon:?} applied_icon={applied_icon:?} outcome=skipped_gate active_epoch={:?} input_owned={input_owned} routing_ownership={routing_ownership:?}",
                epoch.0,
                active_epoch.map(|active| active.0),
            ));
            return;
        }
        let Some(icon) = icon else {
            let outcome = if applied_icon.is_some() {
                "skipped_applied_icon_match"
            } else {
                "skipped_no_resolved_icon"
            };
            super::cursor_debug::log(format_args!(
                "layer=pump event=apply_cursor_icon epoch={} window={window_source:?} hwnd=0x0 asked={requested_icon:?} reducer_output=None applied_icon={applied_icon:?} outcome={outcome}",
                epoch.0,
            ));
            return;
        };
        let Some(window) = self.hosts.get(&epoch) else {
            super::cursor_debug::log(format_args!(
                "layer=pump event=apply_cursor_icon epoch={} window={window_source:?} hwnd=0x0 asked={requested_icon:?} reducer_output=Some({icon:?}) applied_icon={applied_icon:?} outcome=skipped_no_host",
                epoch.0,
            ));
            return;
        };
        let hwnd = match window_source {
            Some(NativeVideoWindowSource::Presenter) => window.hwnd().0 as usize as u64,
            Some(NativeVideoWindowSource::Hud) => window.hud_hwnd(),
            None => 0,
        };
        let invoked = window.apply_cursor_icon(icon);
        let outcome = if invoked {
            "set_cursor_invoked"
        } else {
            "skipped_load_cursor_failed"
        };
        super::cursor_debug::log(format_args!(
            "layer=pump event=apply_cursor_icon epoch={} window={window_source:?} hwnd=0x{hwnd:016X} asked={requested_icon:?} reducer_output=Some({icon:?}) applied_icon={applied_icon:?} outcome={outcome}",
            epoch.0,
        ));
    }

    fn record_cursor_health(&self, epoch: WindowEpoch) {
        if !self.hosts.contains_key(&epoch) {
            return;
        }
        self.health.record_cursor_state(
            epoch.0,
            self.cursor.hidden(),
            self.cursor_routing.input_ownership(),
            self.cursor.last_activity(),
        );
    }
}

fn focus_claim_allowed(
    window: &NativeWindowHost,
    source: NativeVideoWindowSource,
    foreground_hwnd_at_down: u64,
) -> bool {
    source != NativeVideoWindowSource::Hud
        || !window.should_skip_hud_focus_claim(foreground_hwnd_at_down)
}

fn cursor_routing_event_for_epoch(
    active_epoch: Option<WindowEpoch>,
    envelope: &NativeVideoWindowEventEnvelope,
) -> Option<CursorRoutingEvent> {
    if active_epoch != Some(WindowEpoch(envelope.epoch)) || envelope.generation != envelope.epoch {
        return None;
    }
    let kind = match &envelope.event {
        NativeVideoWindowEvent::MouseMove(mouse) => {
            CursorRoutingEventKind::Move([mouse.x, mouse.y])
        }
        NativeVideoWindowEvent::MouseButton(button) => CursorRoutingEventKind::Explicit {
            position: [button.x, button.y],
            establishes_target: button.down,
        },
        NativeVideoWindowEvent::MouseWheel(wheel) => CursorRoutingEventKind::Explicit {
            position: [wheel.x, wheel.y],
            // WM_MOUSEWHEEL is routed to the focus window, so it is genuine
            // activity but does not by itself prove cursor input ownership.
            establishes_target: false,
        },
        NativeVideoWindowEvent::Touch(touch) => match touch.phase {
            NativeVideoTouchPhase::Start => CursorRoutingEventKind::Explicit {
                position: [touch.x, touch.y],
                establishes_target: true,
            },
            NativeVideoTouchPhase::Move => CursorRoutingEventKind::Move([touch.x, touch.y]),
            NativeVideoTouchPhase::End => CursorRoutingEventKind::Explicit {
                position: [touch.x, touch.y],
                establishes_target: false,
            },
            NativeVideoTouchPhase::Cancel => CursorRoutingEventKind::Canceled,
        },
        NativeVideoWindowEvent::CursorOwnership(edge) => match edge {
            NativeCursorOwnershipEdge::Leave => CursorRoutingEventKind::Leave,
            NativeCursorOwnershipEdge::CaptureLost => CursorRoutingEventKind::CaptureLost,
            NativeCursorOwnershipEdge::Canceled => CursorRoutingEventKind::Canceled,
            NativeCursorOwnershipEdge::TrackingFailed => CursorRoutingEventKind::TrackingFailed,
        },
        _ => return None,
    };
    Some(CursorRoutingEvent {
        sequence: envelope.sequence,
        source: envelope.source,
        kind,
    })
}

fn visibility(visible: bool) -> WindowVisibility {
    if visible {
        WindowVisibility::Visible
    } else {
        WindowVisibility::Hidden
    }
}

fn active_epoch(state: WindowHostState) -> Option<WindowEpoch> {
    match state {
        WindowHostState::Visible { host, .. } | WindowHostState::Hidden { host, .. } => {
            Some(host.epoch)
        }
        _ => None,
    }
}

// The lookup is shared with fake-host regressions; retired epochs are never retargeted.
fn apply_host_intent_to_epoch<T>(
    hosts: &HashMap<WindowEpoch, T>,
    epoch: WindowEpoch,
    apply: impl FnOnce(&T),
) {
    if let Some(host) = hosts.get(&epoch) {
        apply(host);
    }
}

// Cursor movement needs the same visible host and routing ownership as cursor
// icon writes. IME pulses keep their original epoch-scoped delivery even after leave.
fn retain_owned_cursor_intents(
    state: WindowHostState,
    routing: CursorRoutingState,
    epoch: WindowEpoch,
    intents: &mut Vec<NativeWindowIntent>,
) {
    if cursor_input_epoch(state) != Some(epoch)
        || routing.input_ownership() != super::native_cursor::CursorInputOwnership::Owned
    {
        intents.retain(|intent| !matches!(intent, NativeWindowIntent::MoveSeekCursor { .. }));
    }
}

fn cursor_input_epoch(state: WindowHostState) -> Option<WindowEpoch> {
    match state {
        WindowHostState::Visible { host, .. } => Some(host.epoch),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::NativeVideoInitialVisibility;
    use super::*;
    use std::io::{BufRead, Write};
    use std::process::Command;
    use std::sync::mpsc;
    use std::thread;

    use windows::Win32::Foundation::{HINSTANCE, HWND};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GW_OWNER, GetWindow, IsWindow, IsWindowVisible,
        SW_SHOWNOACTIVATE, ShowWindow, WINDOW_EX_STYLE, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW,
        WS_POPUP,
    };
    use windows::core::w;

    #[test]
    fn seekbar_wheel_native_cursor_intents_require_visible_owned_epoch_but_preserve_ime() {
        use super::super::window_host_contract::{
            ClosingHosts, HostWindows, OpaqueWindowHandle, OpaqueWindowId, WindowGeneration,
        };
        let request = WindowRequestId(1);
        let host = HostedWindow {
            request,
            epoch: WindowEpoch(7),
            spec: WindowHostSpec {
                placement: NativeVideoPlacement::DetachedViewerChild,
                topology: HostWindowTopology::PresenterOnly,
            },
            windows: HostWindows::PresenterOnly {
                presenter: OpaqueWindowHandle {
                    id: OpaqueWindowId(1),
                    generation: WindowGeneration(7),
                },
            },
        };
        let visible = WindowHostState::Visible { request, host };
        let hidden = WindowHostState::Hidden { request, host };
        let closing = WindowHostState::Closing {
            request,
            hosts: ClosingHosts::NoHosts,
            reason: ClosingReason::UserClose,
        };
        for state in [
            visible,
            hidden,
            closing,
            WindowHostState::Empty,
            WindowHostState::Closed,
        ] {
            for routing in [
                CursorRoutingState::Presenter,
                CursorRoutingState::Hud,
                CursorRoutingState::ReleasedPresenter,
                CursorRoutingState::ReleasedHud,
                CursorRoutingState::Unknown,
            ] {
                for epoch in [WindowEpoch(7), WindowEpoch(8)] {
                    let bounds = crate::seekbar_wheel::CursorBounds {
                        left: 1,
                        right: 20,
                        top: 1,
                        bottom: 10,
                    };
                    let mut intents = vec![
                        NativeWindowIntent::MoveSeekCursor { delta: 5, bounds },
                        NativeWindowIntent::InterruptImeComposition,
                        NativeWindowIntent::MoveSeekCursor { delta: -1, bounds },
                    ];
                    retain_owned_cursor_intents(state, routing, epoch, &mut intents);
                    let allowed = matches!(state, WindowHostState::Visible { .. })
                        && epoch == WindowEpoch(7)
                        && matches!(
                            routing,
                            CursorRoutingState::Presenter | CursorRoutingState::Hud
                        );
                    if allowed {
                        assert!(matches!(
                            intents.as_slice(),
                            [
                                NativeWindowIntent::MoveSeekCursor { delta: 5, .. },
                                NativeWindowIntent::InterruptImeComposition,
                                NativeWindowIntent::MoveSeekCursor { delta: -1, .. }
                            ]
                        ));
                    } else {
                        assert!(
                            matches!(
                                intents.as_slice(),
                                [NativeWindowIntent::InterruptImeComposition]
                            ),
                            "state={state:?} routing={routing:?} epoch={epoch:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn seekbar_wheel_cursor_commands_survive_visual_overwrite_and_route_only_to_original_epoch() {
        let (command_tx, command_rx) = crossbeam_channel::bounded(8);
        let (_, lifecycle_rx) = crossbeam_channel::bounded(8);
        let channel_fault =
            Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (_, render_events) = native_window_event_route(8, Arc::clone(&channel_fault));
        let latest = Arc::new(LatestPumpValues::default());
        let client = NativeWindowPumpRenderClient {
            command_tx,
            lifecycle_rx,
            render_events,
            latest: Arc::clone(&latest),
            channel_fault,
        };
        let bounds = crate::seekbar_wheel::CursorBounds {
            left: -100,
            right: 100,
            top: 10,
            bottom: 30,
        };
        let update = |window_intents| NativeWindowVisualUpdate {
            epoch: 7,
            window_intents,
            hud_regions: None,
            toast_active: false,
            toast_diagnostic: None,
            fullscreen_overlay_active: false,
            debug_description: None,
        };
        let guard = latest.visual.lock().unwrap();
        for delta in [5, 10, -1] {
            client.publish_visual(update(vec![NativeWindowIntent::MoveSeekCursor {
                delta,
                bounds,
            }]));
        }
        drop(guard);
        client.publish_visual(update(Vec::new()));
        assert!(
            latest
                .visual
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .window_intents
                .is_empty()
        );
        let hosts = HashMap::from([
            (WindowEpoch(7), std::cell::RefCell::new(Vec::new())),
            (WindowEpoch(8), std::cell::RefCell::new(Vec::new())),
        ]);
        while let Ok(command) = command_rx.try_recv() {
            let PumpCommand::ApplyOneShotIntents { epoch, intents } = command else {
                panic!("cursor control");
            };
            for intent in intents {
                let NativeWindowIntent::MoveSeekCursor {
                    delta,
                    bounds: delivered,
                } = intent
                else {
                    panic!("cursor intent");
                };
                assert_eq!(delivered, bounds);
                apply_host_intent_to_epoch(&hosts, WindowEpoch(epoch), |host| {
                    host.borrow_mut().push(delta)
                });
            }
        }
        assert_eq!(*hosts[&WindowEpoch(7)].borrow(), vec![5, 10, -1]);
        assert!(hosts[&WindowEpoch(8)].borrow().is_empty());
        let successor_only = HashMap::from([(WindowEpoch(8), std::cell::Cell::new(false))]);
        apply_host_intent_to_epoch(&successor_only, WindowEpoch(7), |host| host.set(true));
        assert!(!successor_only[&WindowEpoch(8)].get());
    }

    #[test]
    fn seekbar_wheel_native_batch_65_through_256_uses_one_control_slot_in_order() {
        for count in 65..=256 {
            let (command_tx, command_rx) = crossbeam_channel::bounded(1);
            let (_, lifecycle_rx) = crossbeam_channel::bounded(CONTROL_CAPACITY);
            let channel_fault =
                Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
            let (_, render_events) =
                native_window_event_route(CONTROL_CAPACITY, Arc::clone(&channel_fault));
            let latest = Arc::new(LatestPumpValues::default());
            let client = NativeWindowPumpRenderClient {
                command_tx,
                lifecycle_rx,
                render_events,
                latest: Arc::clone(&latest),
                channel_fault: Arc::clone(&channel_fault),
            };
            let bounds = crate::seekbar_wheel::CursorBounds {
                left: -300,
                right: 300,
                top: 20,
                bottom: 50,
            };
            let mut input = Vec::new();
            for index in 0..count {
                input.push(NativeWindowIntent::MoveSeekCursor {
                    delta: if index % 2 == 0 { index } else { -index },
                    bounds,
                });
                if index % 19 == 0 {
                    input.push(NativeWindowIntent::InterruptImeComposition);
                }
            }
            let update = |window_intents| NativeWindowVisualUpdate {
                epoch: 7,
                window_intents,
                hud_regions: None,
                toast_active: false,
                toast_diagnostic: None,
                fullscreen_overlay_active: false,
                debug_description: None,
            };
            // Simulate the render thread not publishing/presenting another frame,
            // and the pump not draining any control until the entire intake is sent.
            let visual_guard = latest.visual.lock().unwrap();
            client.publish_visual(update(input.clone()));
            drop(visual_guard);
            client.publish_visual(update(Vec::new()));
            assert_eq!(
                command_rx.len(),
                1,
                "{count} wheel movements fit one control slot"
            );
            assert!(
                channel_fault.snapshot().is_empty(),
                "{count}: normal intake must not quarantine output"
            );
            let PumpCommand::ApplyOneShotIntents { epoch, intents } =
                command_rx.try_recv().unwrap()
            else {
                panic!("one-shot batch");
            };
            assert_eq!(epoch, 7);
            assert_eq!(intents.len(), input.len());
            for (actual, expected) in intents.into_iter().zip(input) {
                match (actual, expected) {
                    (
                        NativeWindowIntent::MoveSeekCursor {
                            delta,
                            bounds: actual,
                        },
                        NativeWindowIntent::MoveSeekCursor {
                            delta: expected,
                            bounds,
                        },
                    ) => {
                        assert_eq!(delta, expected);
                        assert_eq!(actual, bounds);
                    }
                    (
                        NativeWindowIntent::InterruptImeComposition,
                        NativeWindowIntent::InterruptImeComposition,
                    ) => {}
                    other => panic!("one-shot order changed: {other:?}"),
                }
            }
            assert!(command_rx.try_recv().is_err());
        }
    }

    #[test]
    fn native_ime_interrupt_real_focus_output_survives_visual_replacement_and_epoch_retirement() {
        use std::cell::Cell;
        let context = egui::Context::default();
        let id = egui::Id::unique("native-interrupt-source");
        let destination = egui::Id::unique("native-interrupt-destination");
        let mut text = "日本語 sample".to_owned();
        let raw = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 360.0),
            )),
            ..Default::default()
        };
        // Prime the actual TextEdit, then move focus after it emitted its IME metadata.
        for _ in 0..2 {
            let output = context.run_ui(raw(), |ui| {
                ui.add(egui::TextEdit::singleline(&mut text).id(id))
                    .request_focus();
            });
            crate::egui_output::discard_headless_output(output);
        }
        let output = context.run_ui(raw(), |ui| {
            ui.add(egui::TextEdit::singleline(&mut text).id(id));
            ui.add(egui::TextEdit::singleline(&mut String::new()).id(destination))
                .request_focus();
        });
        let ime = output
            .platform_output
            .ime
            .expect("actual focused TextEdit IME metadata");
        let mut intents = Vec::new();
        super::super::native_presenter::append_native_platform_window_intents(
            &output.platform_output,
            1.5,
            false,
            &mut intents,
        );
        crate::egui_output::discard_headless_output(output);
        assert!(ime.should_interrupt_composition);
        assert_eq!(
            intents
                .iter()
                .filter(|intent| matches!(intent, NativeWindowIntent::InterruptImeComposition))
                .count(),
            1
        );
        assert!(
            intents
                .iter()
                .any(|intent| matches!(intent, NativeWindowIntent::UpdateImeCursorArea { .. }))
        );

        let (command_tx, command_rx) = crossbeam_channel::bounded(8);
        let (_, lifecycle_rx) = crossbeam_channel::bounded(8);
        let channel_fault =
            Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (_, render_events) = native_window_event_route(8, Arc::clone(&channel_fault));
        let latest = Arc::new(LatestPumpValues::default());
        let client = NativeWindowPumpRenderClient {
            command_tx,
            lifecycle_rx,
            render_events,
            latest: Arc::clone(&latest),
            channel_fault: Arc::clone(&channel_fault),
        };
        let update = |epoch, window_intents| NativeWindowVisualUpdate {
            epoch,
            window_intents,
            hud_regions: None,
            toast_active: false,
            toast_diagnostic: None,
            fullscreen_overlay_active: false,
            debug_description: None,
        };
        // A later logical pass and visual overwrite cannot erase or duplicate the command.
        client.publish_visual(update(7, intents));
        client.publish_visual(update(7, Vec::new()));
        assert!(
            latest
                .visual
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .window_intents
                .is_empty()
        );
        let hosts = HashMap::from([
            (WindowEpoch(7), Cell::new(0)),
            (WindowEpoch(8), Cell::new(0)),
        ]);
        let mut deliveries = 0;
        while let Ok(command) = command_rx.try_recv() {
            let PumpCommand::ApplyOneShotIntents { epoch, intents } = command else {
                panic!("unexpected control command")
            };
            assert!(matches!(
                intents.as_slice(),
                [NativeWindowIntent::InterruptImeComposition]
            ));
            apply_host_intent_to_epoch(&hosts, WindowEpoch(epoch), |host| {
                host.set(host.get() + 1);
                deliveries += 1;
            });
        }
        assert_eq!(deliveries, 1);
        assert_eq!(hosts[&WindowEpoch(7)].get(), 1);
        assert_eq!(hosts[&WindowEpoch(8)].get(), 0);
        // try_lock misses also leave the pulse in the reliable existing control channel.
        let visual_guard = latest.visual.lock().unwrap();
        client.publish_visual(update(7, vec![NativeWindowIntent::InterruptImeComposition]));
        drop(visual_guard);
        let PumpCommand::ApplyOneShotIntents { epoch, intents } = command_rx.try_recv().unwrap()
        else {
            panic!("interrupt control")
        };
        assert!(matches!(
            intents.as_slice(),
            [NativeWindowIntent::InterruptImeComposition]
        ));
        let successor_only = HashMap::from([(WindowEpoch(8), Cell::new(0))]);
        apply_host_intent_to_epoch(&successor_only, WindowEpoch(epoch), |host| {
            host.set(host.get() + 1)
        });
        assert_eq!(successor_only[&WindowEpoch(8)].get(), 0);
        assert!(command_rx.try_recv().is_err());
        assert!(channel_fault.snapshot().is_empty());

        // Delivery does not make the next actual run emit the old pulse again.
        let output = context.run_ui(raw(), |ui| {
            ui.add(egui::TextEdit::singleline(&mut text).id(destination));
        });
        let ime = output.platform_output.ime;
        crate::egui_output::discard_headless_output(output);
        assert!(
            !ime.expect("new owner IME output")
                .should_interrupt_composition
        );
    }

    const STALL_TEST: &str = "video::native_window_pump::tests::production_parent_destroy_remains_bounded_during_render_stall";
    const STALL_CHILD_ENV: &str = "MIV_STAGE4_PRODUCTION_STALL_CHILD";
    const HUD_FOCUS_CHILD_ENV: &str = "MIV_HUD_FOCUS_TEST_CHILD";

    fn fault_test_runtime() -> (PumpRuntime, Receiver<PumpLifecycleEvent>) {
        let fault = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump_route, pump_events) = native_window_event_route(64, Arc::clone(&fault));
        let (render_route, _render_events) = native_window_event_route(64, Arc::clone(&fault));
        let (_command_tx, command_rx) = crossbeam_channel::bounded(64);
        let (lifecycle_tx, _lifecycle_rx) = crossbeam_channel::bounded(128);
        // Keep the receivers connected while exercising commands. No app is launched.
        let (ui_tx, _ui_rx) = super::super::native_output_event_bus(
            64,
            Arc::clone(&fault),
            Arc::new(super::super::VideoUiWake::default()),
        );
        let spawn = NativeWindowPumpSpawn {
            config: focus_test_config(),
            cancel: Arc::new(AtomicBool::new(false)),
            hwnd_out: Arc::new(AtomicU64::new(0)),
            hud_hwnd_out: Arc::new(AtomicU64::new(0)),
            closed: Arc::new(AtomicBool::new(false)),
            faulted: Arc::new(AtomicBool::new(false)),
            presenter_visibility: NativePresenterVisibility::new(
                NativeVideoInitialVisibility::Hidden,
            ),
            source_epoch: Arc::new(AtomicU64::new(0)),
            ui_event_tx: ui_tx,
            init_error: Arc::new(Mutex::new(None)),
            channel_fault: fault,
            health: super::super::native_window_health::NativeWindowHealth::new_registered(),
            #[cfg(feature = "test-script")]
            ui_smoke_output_id: super::super::native_ui_smoke::allocate_output_id(),
        };
        // Resized lifecycle sends are tested below, so retain this bounded receiver
        // in the fixture rather than changing production send semantics.
        let runtime = PumpRuntime::new(
            spawn,
            command_rx,
            lifecycle_tx,
            Arc::new(LatestPumpValues::default()),
            pump_route,
            render_route,
            pump_events,
        );
        (runtime, _lifecycle_rx)
    }

    fn control_test_client(
        capacity: usize,
    ) -> (NativeWindowPumpRenderClient, Receiver<PumpCommand>) {
        let (command_tx, command_rx) = crossbeam_channel::bounded(capacity);
        let (_lifecycle_tx, lifecycle_rx) = crossbeam_channel::bounded(8);
        let channel_fault =
            Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (_, render_events) = native_window_event_route(8, Arc::clone(&channel_fault));
        (
            NativeWindowPumpRenderClient {
                command_tx,
                lifecycle_rx,
                render_events,
                latest: Arc::new(LatestPumpValues::default()),
                channel_fault,
            },
            command_rx,
        )
    }

    #[test]
    fn native_output_cancel_control_send_distinguishes_full_and_terminated() {
        let (client, commands) = control_test_client(1);
        client.mark_cursor_activity(7).unwrap();
        let error = client.mark_cursor_activity(7).unwrap_err();
        assert_eq!(error, PumpBoundaryError::ControlQueueFull);
        assert!(client.channel_fault.snapshot().contains(
            NativeChannelRoute::PumpControl,
            NativeChannelFaultKind::Overflow
        ));
        assert_eq!(
            super::super::NativeOutputExit::from(error),
            super::super::NativeOutputExit::Failed(
                "native window pump control queue unavailable".into(),
            )
        );
        drop(commands);

        let (client, commands) = control_test_client(1);
        drop(commands);
        let error = client.mark_cursor_activity(7).unwrap_err();
        assert_eq!(error, PumpBoundaryError::PumpTerminated);
        assert!(client.channel_fault.snapshot().is_empty());
        assert_eq!(
            super::super::NativeOutputExit::from(error),
            super::super::NativeOutputExit::Stopped
        );
    }

    #[test]
    fn native_output_cancel_initial_commit_after_pump_exit_stops() {
        let (client, commands) = control_test_client(4);
        let order = Mutex::new(Vec::new());
        let mut readiness = false;
        let result = (|| -> Result<(), super::super::NativeOutputExit> {
            client.target_ready(1, 1, HostWindowTopology::PresenterOnly, Vec::new())?;
            order.lock().unwrap().push("ready_sent");
            drop(commands); // Pump ended between TargetReady and TargetCommit.
            client.target_commit(1, 1, None)?;
            readiness = true;
            Ok(())
        })();
        assert_eq!(result, Err(super::super::NativeOutputExit::Stopped));
        let result = super::super::finish_native_initial_startup(
            (),
            result,
            || {
                client.shutdown(2);
                order.lock().unwrap().push("shutdown");
            },
            |()| order.lock().unwrap().push("detach"),
        );
        assert_eq!(result, Ok(None));
        assert!(!readiness);
        assert!(client.channel_fault.snapshot().is_empty());
        assert_eq!(
            *order.lock().unwrap(),
            vec!["ready_sent", "shutdown", "detach"]
        );
    }

    #[test]
    fn native_output_cancel_candidate_ready_after_pump_exit_uses_stop_cleanup() {
        struct Candidate<'a>(&'a Mutex<Vec<&'static str>>);
        impl Drop for Candidate<'_> {
            fn drop(&mut self) {
                self.0.lock().unwrap().push("candidate_drop");
            }
        }
        let (client, commands) = control_test_client(4);
        let order = Mutex::new(Vec::new());
        let result = (|| -> Result<(), super::super::NativeOutputExit> {
            let _candidate = Candidate(&order);
            order.lock().unwrap().push("core_created");
            drop(commands); // Pump ended while the candidate core was being made.
            client.target_ready(2, 7, HostWindowTopology::PresenterOnly, Vec::new())?;
            panic!("a terminated pump must not publish candidate readiness")
        })();
        assert_eq!(
            super::super::finish_native_output_loop(result, || {
                order
                    .lock()
                    .unwrap()
                    .extend(["clear_current", "drain_queue"]);
                client.shutdown(3);
                order.lock().unwrap().extend(["shutdown", "current_detach"]);
            }),
            Ok(())
        );
        assert_eq!(
            *order.lock().unwrap(),
            vec![
                "core_created",
                "candidate_drop",
                "clear_current",
                "drain_queue",
                "shutdown",
                "current_detach",
            ]
        );
        assert!(client.channel_fault.snapshot().is_empty());
    }

    #[test]
    fn native_output_cancel_abnormal_pump_records_fault_before_channels_disconnect() {
        for result in [
            Ok(Err("runtime failure".to_string())),
            Err(Box::new("runtime panic") as Box<dyn std::any::Any + Send>),
        ] {
            let (mut runtime, events) = fault_test_runtime();
            let (command_tx, command_rx) = crossbeam_channel::bounded(1);
            runtime.command_rx = command_rx;
            let faulted = Arc::clone(&runtime.faulted);
            let init_error = Arc::clone(&runtime.init_error);
            // Model the point after run/catch_unwind, without USER32 shutdown work.
            // The production wrapper must record the fault even after loop exit.
            runtime.quitting = true;
            finish_native_window_pump_run(&mut runtime, result);
            assert!(faulted.load(Ordering::Acquire));
            assert_eq!(
                init_error.lock().unwrap().as_deref(),
                Some(super::super::NATIVE_VIDEO_FAULT_MESSAGE)
            );
            command_tx
                .try_send(PumpCommand::CursorActivity { epoch: 1 })
                .unwrap();
            assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
            drop(runtime);
            assert!(matches!(
                command_tx.try_send(PumpCommand::CursorActivity { epoch: 1 }),
                Err(TrySendError::Disconnected(_))
            ));
            assert!(matches!(events.try_recv(), Err(TryRecvError::Disconnected)));
            super::super::finish_native_render_thread(
                Ok(Err(PumpBoundaryError::PumpTerminated.into())),
                |_| panic!("render must not duplicate the pump fault report"),
            );
            assert!(faulted.load(Ordering::Acquire));
            assert_eq!(
                init_error.lock().unwrap().as_deref(),
                Some(super::super::NATIVE_VIDEO_FAULT_MESSAGE)
            );
        }
    }

    fn geometry_runtime() -> (PumpRuntime, Receiver<PumpLifecycleEvent>) {
        let (mut runtime, lifecycle_rx) = fault_test_runtime();
        for epoch in [7, 8] {
            insert_geometry_host(&mut runtime, epoch, true);
        }
        let _ = runtime.pump_events.drain();
        (runtime, lifecycle_rx)
    }

    #[test]
    fn record_fault_latches_before_contended_init_error_can_be_reported() {
        let (mut runtime, _events) = fault_test_runtime();
        let output = super::super::NativeVideoOutput::disconnected_for_test();
        runtime.faulted = Arc::clone(&output.faulted);
        runtime.init_error = Arc::clone(&output.init_error);
        let locked = output.init_error.lock().unwrap();
        assert!(output.reusable_for_swap());
        runtime.record_fault("contended pump failure");
        assert!(output.faulted.load(Ordering::Acquire));
        assert!(!output.is_closed(), "fault must precede closed publication");
        assert!(!output.reusable_for_swap());
        assert!(
            locked.is_none(),
            "reporting is still blocked by the held lock"
        );
        drop(locked);
    }

    #[test]
    fn record_fault_notification_take_never_makes_output_reusable() {
        let (mut runtime, _events) = fault_test_runtime();
        let output = super::super::NativeVideoOutput::disconnected_for_test();
        runtime.faulted = Arc::clone(&output.faulted);
        runtime.init_error = Arc::clone(&output.init_error);
        runtime.record_fault("internal pump failure detail");
        assert_eq!(
            output.take_init_error().as_deref(),
            Some(super::super::NATIVE_VIDEO_FAULT_MESSAGE)
        );
        assert!(output.take_init_error().is_none());
        assert!(output.faulted.load(Ordering::Acquire));
        assert!(!output.reusable_for_swap());
        runtime.record_fault("another report cannot clear the fault");
        assert!(output.faulted.load(Ordering::Acquire));
        assert!(!output.reusable_for_swap());
    }

    #[test]
    fn native_channel_fault_pump_disconnect_respects_each_existing_stop_signal() {
        for stop in 0..4 {
            let (mut runtime, _events) = fault_test_runtime();
            // Suppress USER32 effects while exercising the real fault publication path.
            runtime.state = WindowHostState::Closed;
            match stop {
                1 => runtime.cancel.store(true, Ordering::Release),
                2 => runtime.shutdown_request = 1,
                3 => runtime.quitting = true,
                _ => {}
            }
            runtime.channel_fault.record(
                NativeChannelRoute::OutputEvent,
                NativeChannelFaultKind::Disconnected,
            );
            let faults = runtime.channel_fault.take();
            runtime.classify_channel_faults(faults);
            assert_eq!(runtime.faulted.load(Ordering::Acquire), stop == 0);
            assert_eq!(runtime.init_error.lock().unwrap().is_some(), stop == 0);
        }
    }

    #[test]
    fn native_channel_fault_lifecycle_sender_distinguishes_active_and_stopping_disconnect() {
        for stop in 0..4 {
            let (mut runtime, events) = fault_test_runtime();
            drop(events);
            match stop {
                1 => runtime.cancel.store(true, Ordering::Release),
                2 => runtime.shutdown_request = 1,
                3 => runtime.quitting = true,
                _ => {}
            }
            let result = runtime.send_lifecycle(PumpLifecycleEvent::Shutdown);
            if stop == 0 {
                assert_eq!(
                    result.unwrap_err(),
                    "native window lifecycle queue disconnected"
                );
            } else {
                assert!(result.is_ok());
            }
            let fault = runtime.channel_fault.take();
            assert!(fault.contains(
                NativeChannelRoute::Lifecycle,
                NativeChannelFaultKind::Disconnected
            ));
            assert!(!fault.contains(
                NativeChannelRoute::Lifecycle,
                NativeChannelFaultKind::Overflow
            ));
        }
    }

    #[test]
    fn native_channel_fault_queued_shutdown_precedes_same_iteration_disconnect_classification() {
        std::thread::spawn(|| {
            let (mut runtime, events) = fault_test_runtime();
            drop(events); // Simulate the render client's lifecycle receiver retiring first.
            let (commands, receiver) = crossbeam_channel::bounded(1);
            runtime.command_rx = receiver;
            commands
                .try_send(PumpCommand::Shutdown { request: 1 })
                .unwrap();
            runtime.channel_fault.record(
                NativeChannelRoute::WindowEvent,
                NativeChannelFaultKind::Disconnected,
            );
            assert!(runtime.run().is_ok());
            assert!(runtime.quitting);
            assert!(!runtime.faulted.load(Ordering::Acquire));
            assert!(runtime.init_error.lock().unwrap().is_none());
        })
        .join()
        .unwrap();
    }

    #[test]
    fn native_channel_fault_run_exit_still_quarantines_shutdown_lifecycle_full() {
        let (mut runtime, _events) = fault_test_runtime();
        let (sender, _receiver) = crossbeam_channel::bounded(1);
        runtime.lifecycle_tx = sender;
        runtime
            .send_lifecycle(PumpLifecycleEvent::Shutdown)
            .unwrap();
        runtime.quitting = true;
        assert_eq!(
            runtime
                .send_lifecycle(PumpLifecycleEvent::Shutdown)
                .unwrap_err(),
            "native window lifecycle queue is full"
        );
        assert!(runtime.channel_fault.snapshot().contains(
            NativeChannelRoute::Lifecycle,
            NativeChannelFaultKind::Overflow
        ));
        assert!(runtime.run().is_ok());
        assert!(runtime.faulted.load(Ordering::Acquire));
        assert!(runtime.init_error.lock().unwrap().is_some());
    }

    #[test]
    fn normal_typed_shutdown_does_not_mark_fault_or_init_error() {
        let (mut runtime, _events) = fault_test_runtime();
        // No HWND or GPU work: exercise the production terminal publication directly.
        runtime.begin_shutdown(1);
        assert!(runtime.closed.load(Ordering::Acquire));
        assert!(!runtime.faulted.load(Ordering::Acquire));
        assert!(runtime.init_error.lock().unwrap().is_none());
    }

    fn insert_geometry_host(runtime: &mut PumpRuntime, epoch: u64, with_hud: bool) {
        let sink = |source| {
            super::super::native_window::NativeVideoWindowEventSink::new(
                epoch,
                epoch,
                source,
                runtime.pump_route.clone(),
                runtime.render_route.clone(),
            )
        };
        let window = NativeWindowHost::create_hidden_for_geometry_test(
            epoch,
            sink(NativeVideoWindowSource::Presenter),
            sink(NativeVideoWindowSource::Hud),
            with_hud,
        );
        assert!(!unsafe { IsWindowVisible(window.hwnd()) }.as_bool());
        if with_hud {
            assert!(!unsafe { IsWindowVisible(HWND(window.hud_hwnd() as *mut _)) }.as_bool());
        }
        runtime.hosts.insert(WindowEpoch(epoch), window);
    }

    fn hud_rect(runtime: &PumpRuntime, epoch: u64) -> windows::Win32::Foundation::RECT {
        let mut rect = windows::Win32::Foundation::RECT::default();
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowRect(
                HWND(runtime.hosts[&WindowEpoch(epoch)].hud_hwnd() as *mut _),
                &mut rect,
            )
        }
        .expect("HUD rect");
        rect
    }

    fn request_geometry(
        runtime: &mut PumpRuntime,
        route: u8,
        epoch: u64,
        rect: windows::Win32::Foundation::RECT,
    ) {
        if route == 0 {
            runtime
                .handle_command(PumpCommand::Resize {
                    epoch,
                    placement: NativeVideoPlacement::FullscreenBorderless,
                    rect,
                })
                .expect("resize handler");
        } else {
            let sink = super::super::native_window::NativeVideoWindowEventSink::new(
                epoch,
                epoch,
                NativeVideoWindowSource::Presenter,
                runtime.pump_route.clone(),
                runtime.render_route.clone(),
            );
            sink.send(if route == 1 {
                NativeVideoWindowEvent::GeometryChanged {
                    x: rect.left,
                    y: rect.top,
                    w: (rect.right - rect.left).max(0) as u32,
                    h: (rect.bottom - rect.top).max(0) as u32,
                    maximized: false,
                }
            } else {
                NativeVideoWindowEvent::DpiChanged {
                    dpi: 144,
                    suggested_rect: rect,
                }
            });
        }
        runtime
            .drain_window_events()
            .expect("production stamped event drain");
    }

    #[test]
    fn hud_geometry_pump_routes_compare_actual_rect_and_preserve_siblings() {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::{
            SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos,
        };
        for route in 0..3 {
            let (mut runtime, _lifecycle_rx) = geometry_runtime();
            let rect = RECT {
                left: -1900,
                top: -1800,
                right: -1500,
                bottom: -1560,
            };
            let sibling = hud_rect(&runtime, 8);
            let initial_notifications =
                runtime.hosts[&WindowEpoch(7)].hud_position_notifications_for_test();
            for _ in 0..4 {
                request_geometry(&mut runtime, route, 7, rect);
            }
            assert_eq!(
                runtime.hosts[&WindowEpoch(7)].hud_geometry_attempts_for_test(),
                1,
                "route={route}: exact repeats skip actual SetWindowPos"
            );
            assert_eq!(
                runtime.hosts[&WindowEpoch(7)].hud_position_notifications_for_test()
                    - initial_notifications,
                1,
                "actual production wndproc notification"
            );
            assert_eq!(hud_rect(&runtime, 7), rect);
            assert_eq!(hud_rect(&runtime, 8), sibling);
            assert_eq!(
                runtime.hosts[&WindowEpoch(8)].hud_geometry_attempts_for_test(),
                0
            );
            assert!(
                runtime.hud_raise_deadlines.is_empty(),
                "NOZORDER never seeds recovery"
            );

            // Same dimensions with a different position still move; negative
            // screen coordinates remain exact. External mutations are not cached.
            let moved = RECT {
                left: rect.left - 20,
                right: rect.right - 20,
                ..rect
            };
            request_geometry(&mut runtime, route, 7, moved);
            assert_eq!(
                runtime.hosts[&WindowEpoch(7)].hud_geometry_attempts_for_test(),
                2
            );
            unsafe {
                SetWindowPos(
                    HWND(runtime.hosts[&WindowEpoch(7)].hud_hwnd() as *mut _),
                    None,
                    -1400,
                    -1300,
                    45,
                    27,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
                )
            }
            .expect("external HUD mutation");
            request_geometry(&mut runtime, route, 7, moved);
            assert_eq!(
                runtime.hosts[&WindowEpoch(7)].hud_geometry_attempts_for_test(),
                3
            );
            assert_eq!(hud_rect(&runtime, 7), moved);

            let zero = RECT {
                left: -1700,
                top: -1600,
                right: -1700,
                bottom: -1600,
            };
            request_geometry(&mut runtime, route, 7, zero);
            request_geometry(&mut runtime, route, 7, zero);
            assert_eq!(
                hud_rect(&runtime, 7),
                RECT {
                    right: zero.left + 1,
                    bottom: zero.top + 1,
                    ..zero
                }
            );
            assert_eq!(
                runtime.hosts[&WindowEpoch(7)].hud_geometry_attempts_for_test(),
                4
            );
        }
    }

    #[test]
    fn hud_geometry_pump_dpi_order_recreation_retirement_and_failures() {
        use windows::Win32::Foundation::RECT;
        let (mut runtime, _lifecycle_rx) = geometry_runtime();
        let suggested = RECT {
            left: -1800,
            top: -1500,
            right: -1300,
            bottom: -1200,
        };
        let presenter = RECT {
            left: -1800,
            top: -1500,
            right: -1200,
            bottom: -1100,
        };
        request_geometry(&mut runtime, 2, 7, suggested);
        request_geometry(&mut runtime, 1, 7, presenter);
        assert_eq!(hud_rect(&runtime, 7), presenter);
        assert_eq!(
            runtime.hosts[&WindowEpoch(7)].hud_geometry_attempts_for_test(),
            2
        );
        runtime.hosts.remove(&WindowEpoch(7));
        insert_geometry_host(&mut runtime, 9, true);
        let _ = runtime.pump_events.drain();
        request_geometry(&mut runtime, 2, 7, suggested); // Retired stamped epoch.
        assert_eq!(
            runtime.hosts[&WindowEpoch(9)].hud_geometry_attempts_for_test(),
            0
        );
        request_geometry(&mut runtime, 0, 9, presenter);
        assert_eq!(
            runtime.hosts[&WindowEpoch(9)].hud_geometry_attempts_for_test(),
            1
        );
        insert_geometry_host(&mut runtime, 10, false);
        let _ = runtime.pump_events.drain();
        for route in 0..3 {
            request_geometry(&mut runtime, route, 10, presenter);
        }

        // Query failure must take the apply path even when actual rect matches.
        runtime.hosts[&WindowEpoch(9)].inject_hud_geometry_failure_for_test(true, false);
        request_geometry(&mut runtime, 2, 9, presenter);
        assert_eq!(
            runtime.hosts[&WindowEpoch(9)].hud_geometry_attempts_for_test(),
            2
        );
        runtime.hosts[&WindowEpoch(9)].inject_hud_geometry_failure_for_test(false, true);
        request_geometry(&mut runtime, 2, 9, suggested);
        assert_eq!(hud_rect(&runtime, 9), presenter);
        assert_eq!(
            runtime.hosts[&WindowEpoch(9)].hud_geometry_attempts_for_test(),
            3
        );
        runtime.hosts[&WindowEpoch(9)].inject_hud_geometry_failure_for_test(false, false);
        request_geometry(&mut runtime, 2, 9, suggested);
        assert_eq!(hud_rect(&runtime, 9), suggested);
        assert_eq!(
            runtime.hosts[&WindowEpoch(9)].hud_geometry_attempts_for_test(),
            4
        );
        assert!(runtime.channel_fault.snapshot().is_empty());
    }

    #[test]
    fn hud_raise_client_to_pump_preserves_vst_hover_origins_and_upstream_identity() {
        let (mut runtime, _lifecycle_rx) = geometry_runtime();
        let (command_tx, command_rx) = crossbeam_channel::bounded(8);
        runtime.command_rx = command_rx;
        let (_, render_events) = native_window_event_route(8, Arc::clone(&runtime.channel_fault));
        let (_, lifecycle_rx) = crossbeam_channel::bounded(8);
        let client = NativeWindowPumpRenderClient {
            command_tx,
            lifecycle_rx,
            render_events,
            latest: Arc::clone(&runtime.latest),
            channel_fault: Arc::clone(&runtime.channel_fault),
        };
        client.raise_hud(7, HudRaiseOrigin::Hover).unwrap();
        client
            .raise_hud_from_upstream(
                8,
                Some(NativeRaiseSample {
                    epoch: 8,
                    sequence: 81,
                    observed_us: 31,
                    flags: 0,
                    insert_after: 0,
                }),
            )
            .unwrap();
        runtime.drain_commands().unwrap();
        assert_eq!(runtime.hud_raise_deadlines.len(), 6);
        for raise in runtime.hud_raise_deadlines.iter().take(3) {
            assert_eq!(raise.epoch, WindowEpoch(7));
            assert!(matches!(raise.request.origin, HudRaiseOrigin::Hover));
        }
        for raise in runtime.hud_raise_deadlines.iter().skip(3) {
            assert_eq!(raise.epoch, WindowEpoch(8));
            assert!(matches!(raise.request.origin, HudRaiseOrigin::VstHook));
            assert_eq!((raise.request.sequence, raise.request.issued_us), (81, 31));
        }
    }

    #[test]
    fn hud_raise_menu_open_consumes_burst_and_resumes_after_close() {
        use windows::Win32::Graphics::Gdi::{
            CreateRectRgn, DeleteObject, GetWindowRgn, NULLREGION,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GW_HWNDNEXT, GetWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSENDCHANGING,
            SWP_NOSIZE, SetWindowPos,
        };

        fn precedes(front: HWND, back: HWND) -> bool {
            let mut current = front;
            while let Ok(next) = unsafe { GetWindow(current, GW_HWNDNEXT) } {
                if next == back {
                    return true;
                }
                current = next;
            }
            false
        }

        let (mut runtime, _lifecycle_rx) = geometry_runtime();
        let epoch = WindowEpoch(7);
        runtime
            .hosts
            .get_mut(&epoch)
            .unwrap()
            .inject_hud_raise_probe_for_test(true, true);
        let hud = HWND(runtime.hosts[&epoch].hud_hwnd() as *mut _);
        let sibling = HWND(runtime.hosts[&WindowEpoch(8)].hud_hwnd() as *mut _);
        unsafe {
            SetWindowPos(
                sibling,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOSENDCHANGING,
            )
        }
        .expect("place hidden sibling above HUD");
        assert!(precedes(sibling, hud));
        let before = hud_rect(&runtime, 7);

        runtime.schedule_hud_raise(epoch, HudRaiseRequest::issued(HudRaiseOrigin::Hover));
        assert_eq!(runtime.hud_raise_deadlines.len(), 3);
        for raise in &mut runtime.hud_raise_deadlines {
            raise.deadline = Instant::now();
        }
        runtime.run_periodic_work();
        assert!(
            precedes(sibling, hud),
            "menu must prevent the pump from raising HUD"
        );
        assert_eq!(
            runtime.hosts[&epoch].try_raise_hud_to_top(),
            "raise_menu_open"
        );
        assert!(
            runtime.hud_raise_deadlines.is_empty(),
            "menu skips consume the burst"
        );
        runtime.run_periodic_work();
        assert!(
            runtime.hud_raise_deadlines.is_empty(),
            "no deferred menu raise"
        );

        // The same foreground decision serves fullscreen regions. A menu must
        // suppress z-order only, leaving the pinned/fully covering HUD intact.
        assert!(runtime.hosts[&epoch].foreground_allows_hud_raise(false));
        let region = windows::Win32::Foundation::RECT {
            left: 0,
            top: 0,
            right: 320,
            bottom: 180,
        };
        *runtime.latest.visual.lock().unwrap() = Some(NativeWindowVisualUpdate {
            epoch: 7,
            window_intents: Vec::new(),
            hud_regions: Some(vec![region]),
            toast_active: false,
            toast_diagnostic: None,
            fullscreen_overlay_active: true,
            debug_description: None,
        });
        runtime.apply_latest_visual();
        let copy = unsafe { CreateRectRgn(0, 0, 0, 0) };
        assert!(!copy.is_invalid());
        let kind = unsafe { GetWindowRgn(hud, copy) };
        let _ = unsafe { DeleteObject(copy.into()) };
        assert_ne!(kind.0, 0, "HUD region query must succeed");
        assert_ne!(
            kind, NULLREGION,
            "menu must not empty fullscreen HUD region"
        );

        runtime
            .hosts
            .get_mut(&epoch)
            .unwrap()
            .inject_hud_raise_probe_for_test(true, false);
        runtime.run_periodic_work();
        assert!(
            precedes(sibling, hud),
            "closing menu alone does not replay skipped work"
        );
        runtime.schedule_hud_raise(epoch, HudRaiseRequest::issued(HudRaiseOrigin::Hover));
        for raise in &mut runtime.hud_raise_deadlines {
            raise.deadline = Instant::now();
        }
        runtime.run_periodic_work();
        assert!(
            precedes(hud, sibling),
            "new hover restores HUD after menu closes"
        );
        assert!(runtime.hud_raise_deadlines.is_empty());
        assert_eq!(hud_rect(&runtime, 7), before);
        for hwnd in [hud, sibling] {
            assert!(!unsafe { IsWindowVisible(hwnd) }.as_bool());
        }
    }

    #[test]
    fn hud_raise_burst_is_finite_and_preserves_offsets_and_permit() {
        let fault = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump_route, pump_events) = native_window_event_route(16, Arc::clone(&fault));
        let (render_route, _render_events) = native_window_event_route(16, Arc::clone(&fault));
        let (_command_tx, command_rx) = crossbeam_channel::bounded(4);
        let (lifecycle_tx, _lifecycle_rx) = crossbeam_channel::bounded(4);
        let (ui_tx, _ui_rx) = super::super::native_output_event_bus(
            4,
            Arc::clone(&fault),
            Arc::new(super::super::VideoUiWake::default()),
        );
        let spawn = NativeWindowPumpSpawn {
            config: focus_test_config(),
            cancel: Arc::new(AtomicBool::new(false)),
            hwnd_out: Arc::new(AtomicU64::new(0)),
            hud_hwnd_out: Arc::new(AtomicU64::new(0)),
            closed: Arc::new(AtomicBool::new(false)),
            faulted: Arc::new(AtomicBool::new(false)),
            presenter_visibility: NativePresenterVisibility::new(
                NativeVideoInitialVisibility::Hidden,
            ),
            source_epoch: Arc::new(AtomicU64::new(0)),
            ui_event_tx: ui_tx,
            init_error: Arc::new(Mutex::new(None)),
            channel_fault: Arc::clone(&fault),
            health: super::super::native_window_health::NativeWindowHealth::new_registered(),
            #[cfg(feature = "test-script")]
            ui_smoke_output_id: super::super::native_ui_smoke::allocate_output_id(),
        };
        let mut runtime = PumpRuntime::new(
            spawn,
            command_rx,
            lifecycle_tx,
            Arc::new(LatestPumpValues::default()),
            pump_route,
            render_route,
            pump_events,
        );
        runtime
            .handle_command(PumpCommand::RaiseHud {
                epoch: 7,
                request: HudRaiseRequest::issued(HudRaiseOrigin::VstHook),
            })
            .unwrap();
        runtime
            .handle_command(PumpCommand::RaiseHud {
                epoch: 7,
                request: HudRaiseRequest::issued(HudRaiseOrigin::VstHook),
            })
            .unwrap();
        assert_eq!(runtime.hud_raise_deadlines.len(), 3, "requests coalesce");
        let start = runtime.hud_raise_deadlines[0].deadline;
        let offsets: Vec<_> = runtime
            .hud_raise_deadlines
            .iter()
            .map(|raise| {
                assert_eq!(raise.epoch, WindowEpoch(7));
                raise.deadline.duration_since(start).as_millis()
            })
            .collect();
        assert_eq!(offsets, [0, 16, 50]);

        // Expire deadlines without sleeping. This exercises the real pump consumer
        // with a retired/missing host; actual HUD raises are covered by hud_window.
        for raise in &mut runtime.hud_raise_deadlines {
            raise.deadline = Instant::now();
        }
        runtime.run_periodic_work();
        assert!(runtime.hud_raise_deadlines.is_empty());
        runtime.run_periodic_work();
        assert!(
            runtime.hud_raise_deadlines.is_empty(),
            "burst stays terminated"
        );

        runtime
            .handle_command(PumpCommand::RaiseHud {
                epoch: 7,
                request: HudRaiseRequest::issued(HudRaiseOrigin::VstHook),
            })
            .unwrap();
        runtime
            .handle_command(PumpCommand::SetZOrderRecoveryPermit { permitted: false })
            .unwrap();
        assert!(runtime.hud_raise_deadlines.is_empty());
        runtime
            .handle_command(PumpCommand::RaiseHud {
                epoch: 7,
                request: HudRaiseRequest::issued(HudRaiseOrigin::VstHook),
            })
            .unwrap();
        assert!(
            runtime.hud_raise_deadlines.is_empty(),
            "blocked requests cannot queue"
        );
        runtime
            .handle_command(PumpCommand::SetZOrderRecoveryPermit { permitted: true })
            .unwrap();
        runtime
            .handle_command(PumpCommand::RaiseHud {
                epoch: 7,
                request: HudRaiseRequest::issued(HudRaiseOrigin::VstHook),
            })
            .unwrap();
        assert_eq!(
            runtime.hud_raise_deadlines.len(),
            3,
            "normal recovery resumes"
        );
        assert!(fault.snapshot().is_empty());
    }

    #[test]
    fn hud_focus_claim_uses_registered_editor_and_preserves_presenter_return() {
        if let Ok(owner) = std::env::var(HUD_FOCUS_CHILD_ENV) {
            run_hud_focus_child(owner.parse().expect("presenter HWND"));
            return;
        }
        run_hud_focus_case();
    }

    fn run_hud_focus_case() {
        let fault = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump_route, pump_events) = native_window_event_route(16, Arc::clone(&fault));
        let (render_route, render_events) = native_window_event_route(16, Arc::clone(&fault));
        let hud_sink = super::super::native_window::NativeVideoWindowEventSink::new(
            1,
            1,
            NativeVideoWindowSource::Hud,
            pump_route.clone(),
            render_route.clone(),
        );
        let presenter_sink = super::super::native_window::NativeVideoWindowEventSink::new(
            1,
            1,
            NativeVideoWindowSource::Presenter,
            pump_route.clone(),
            render_route.clone(),
        );
        let mut window = NativeWindowHost::create(NativeWindowHostConfig {
            window: super::super::native_window::NativeVideoWindowConfig {
                mode: super::super::native_window::NativeVideoWindowMode::Borderless {
                    rect: windows::Win32::Foundation::RECT {
                        left: -2000,
                        top: -2000,
                        right: -1680,
                        bottom: -1820,
                    },
                },
                owner_hwnd: 0,
                initially_visible: false,
                activate_on_show: false,
                close_on_escape: false,
                event_sink: Some(presenter_sink.clone()),
                generation: 1,
            },
            hud: NativeHudWindowRequest::Enabled {
                width: 320,
                height: 180,
            },
            event_sink: hud_sink.clone(),
        })
        .expect("hidden presenter/HUD host");
        assert!(window.has_hud());

        let mut child = Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "video::native_window_pump::tests::hud_focus_claim_uses_registered_editor_and_preserves_presenter_return",
                "--nocapture",
            ])
            .env(HUD_FOCUS_CHILD_ENV, (window.hwnd().0 as usize as u64).to_string())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("spawn disposable editor process");
        let child_out = child.stdout.take().expect("child stdout");
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let reader = thread::spawn(move || {
            let mut child_out = std::io::BufReader::new(child_out);
            let mut published = false;
            loop {
                let mut line = String::new();
                if child_out.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                if !published && let Some(values) = line.trim().strip_prefix("MIV_FOCUS_WINDOWS ") {
                    let mut values = values.split_whitespace();
                    let parsed = values
                        .next()
                        .zip(values.next())
                        .zip(values.next())
                        .and_then(|((editor, unregistered_owned), external)| {
                            Some((
                                editor.parse::<u64>().ok()?,
                                unregistered_owned.parse::<u64>().ok()?,
                                external.parse::<u64>().ok()?,
                            ))
                        });
                    let _ = ready_tx.send(parsed);
                    published = true;
                }
            }
            if !published {
                let _ = ready_tx.send(None);
            }
        });
        let (editor_hwnd, unregistered_owned_hwnd, external_hwnd) =
            match ready_rx.recv_timeout(Duration::from_secs(10)) {
                Ok(Some(windows)) => windows,
                other => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("disposable editor did not publish HWNDs: {other:?}");
                }
            };
        unsafe {
            let unregistered = HWND(unregistered_owned_hwnd as *mut _);
            assert!(IsWindow(Some(unregistered)).as_bool());
            assert!(IsWindowVisible(unregistered).as_bool());
            assert_eq!(
                GetWindow(unregistered, GW_OWNER).unwrap_or_default(),
                window.hwnd(),
            );
        }
        let mut editor_pid = 0;
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                HWND(editor_hwnd as *mut _),
                Some(&mut editor_pid),
            );
        }
        assert_ne!(editor_pid, 0);
        let editor_snapshot = Arc::new(std::sync::RwLock::new(Arc::new(
            super::super::dsp::EditorUiSnapshot {
                hwnds: std::collections::HashSet::from([editor_hwnd]),
                hwnd_pids: std::collections::HashMap::from([(editor_hwnd, editor_pid)]),
                bridge_pids: std::collections::HashSet::from([editor_pid]),
                ..Default::default()
            },
        )));
        window.set_editor_ui_snapshot(Some(Arc::clone(&editor_snapshot)));
        let focus_probe = window.install_focus_claim_probe_for_test();
        let hud_hwnd = window.hud_hwnd();
        let _ = pump_events.drain(); // Ignore creation-time geometry/raise notifications.
        let _ = render_events.drain();
        let (command_tx, command_rx) = crossbeam_channel::bounded(4);
        let (lifecycle_tx, _lifecycle_rx) = crossbeam_channel::bounded(4);
        let (ui_tx, _ui_rx) = super::super::native_output_event_bus(
            4,
            Arc::clone(&fault),
            Arc::new(super::super::VideoUiWake::default()),
        );
        let spawn = NativeWindowPumpSpawn {
            config: focus_test_config(),
            cancel: Arc::new(AtomicBool::new(false)),
            hwnd_out: Arc::new(AtomicU64::new(0)),
            hud_hwnd_out: Arc::new(AtomicU64::new(0)),
            closed: Arc::new(AtomicBool::new(false)),
            faulted: Arc::new(AtomicBool::new(false)),
            presenter_visibility: NativePresenterVisibility::new(
                NativeVideoInitialVisibility::Visible,
            ),
            source_epoch: Arc::new(AtomicU64::new(0)),
            ui_event_tx: ui_tx,
            init_error: Arc::new(Mutex::new(None)),
            channel_fault: Arc::clone(&fault),
            health: super::super::native_window_health::NativeWindowHealth::new_registered(),
            #[cfg(feature = "test-script")]
            ui_smoke_output_id: super::super::native_ui_smoke::allocate_output_id(),
        };
        let mut runtime = PumpRuntime::new(
            spawn,
            command_rx,
            lifecycle_tx,
            Arc::new(LatestPumpValues::default()),
            pump_route,
            render_route,
            pump_events,
        );
        runtime.hosts.insert(WindowEpoch(1), window);
        let _command_tx = command_tx;
        let mut claim_count = 0;
        for (source, foreground, expected_claim) in [
            (NativeVideoWindowSource::Hud, editor_hwnd, false),
            (NativeVideoWindowSource::Presenter, editor_hwnd, true),
            (NativeVideoWindowSource::Hud, unregistered_owned_hwnd, true),
            (NativeVideoWindowSource::Hud, external_hwnd, true),
        ] {
            let sink = if source == NativeVideoWindowSource::Hud {
                &hud_sink
            } else {
                &presenter_sink
            };
            sink.send(NativeVideoWindowEvent::MouseButton(
                super::super::native_window::NativeVideoMouseButtonEvent {
                    receipt: crate::mouse_seek_debug::test_receipt(1),
                    owner: super::super::native_window::NativeVideoMouseInputOwner {
                        window_source: source,
                        receiver_hwnd: hud_hwnd,
                        window_generation: 1,
                    },
                    button: NativeVideoMouseButton::Left,
                    down: true,
                    double_click: false,
                    x: 10,
                    y: 10,
                    shift: false,
                    ctrl: false,
                    #[cfg(feature = "test-script")]
                    smoke_metadata: None,
                },
            ));
            sink.send(NativeVideoWindowEvent::RequestFocusClaim {
                foreground_hwnd_at_down: foreground,
            });
            sink.send(NativeVideoWindowEvent::MouseButton(
                super::super::native_window::NativeVideoMouseButtonEvent {
                    receipt: crate::mouse_seek_debug::test_receipt(2),
                    owner: super::super::native_window::NativeVideoMouseInputOwner {
                        window_source: source,
                        receiver_hwnd: hud_hwnd,
                        window_generation: 1,
                    },
                    button: NativeVideoMouseButton::Left,
                    down: false,
                    double_click: false,
                    x: 10,
                    y: 10,
                    shift: false,
                    ctrl: false,
                    #[cfg(feature = "test-script")]
                    smoke_metadata: None,
                },
            ));
            let events = render_events.drain();
            assert_eq!(events.len(), 2);
            assert!(
                matches!(events[0].event, NativeVideoWindowEvent::MouseButton(button) if button.down)
            );
            assert!(
                matches!(events[1].event, NativeVideoWindowEvent::MouseButton(button) if !button.down)
            );
            assert!(events.iter().all(|event| event.source == source));
            runtime.drain_window_events().expect("pump HUD input");
            claim_count += usize::from(expected_claim);
            assert_eq!(
                focus_probe.load(Ordering::Relaxed),
                claim_count,
                "source={source:?}",
            );
        }
        // Hold the publisher after constructing a new registration that adds
        // the second owned popup, but before the swap. The old complete
        // identity remains readable until publication completes.
        let before = super::super::dsp::read_editor_ui_snapshot(&editor_snapshot);
        let (staged_tx, staged_rx) = mpsc::sync_channel(1);
        let (publish_tx, publish_rx) = mpsc::sync_channel(1);
        let (locked_tx, locked_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        let shared = Arc::clone(&editor_snapshot);
        let publisher = thread::spawn(move || {
            let next = super::super::dsp::EditorUiSnapshot {
                hwnds: std::collections::HashSet::from([editor_hwnd, unregistered_owned_hwnd]),
                hwnd_pids: std::collections::HashMap::from([
                    (editor_hwnd, editor_pid),
                    (unregistered_owned_hwnd, editor_pid),
                ]),
                bridge_pids: std::collections::HashSet::from([editor_pid]),
                ..Default::default()
            };
            staged_tx.send(()).expect("publisher staged");
            publish_rx.recv().expect("release publisher");
            let mut guard = shared.write().expect("publication write lock");
            locked_tx.send(()).expect("publication write lock held");
            release_rx
                .recv_timeout(Duration::from_secs(10))
                .expect("release publication write lock");
            *guard = Arc::new(next);
        });
        staged_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("publisher staged before swap");
        for (foreground, expected_claim) in [
            (editor_hwnd, false),
            (unregistered_owned_hwnd, true),
            (external_hwnd, true),
        ] {
            assert_eq!(
                focus_claim_allowed(
                    runtime.hosts.get(&WindowEpoch(1)).unwrap(),
                    NativeVideoWindowSource::Hud,
                    foreground,
                ),
                expected_claim,
            );
            hud_sink.send(NativeVideoWindowEvent::RequestFocusClaim {
                foreground_hwnd_at_down: foreground,
            });
            runtime
                .drain_window_events()
                .expect("staged publication focus claim");
            claim_count += usize::from(expected_claim);
            assert_eq!(focus_probe.load(Ordering::Relaxed), claim_count);
        }
        assert!(Arc::ptr_eq(
            &before,
            &super::super::dsp::read_editor_ui_snapshot(&editor_snapshot)
        ));
        publish_tx.send(()).expect("publish next editor identity");
        locked_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("publication write lock acquired");
        assert!(editor_snapshot.try_read().is_err());
        hud_sink.send(NativeVideoWindowEvent::RequestFocusClaim {
            foreground_hwnd_at_down: editor_hwnd,
        });
        let releaser = thread::spawn(move || {
            thread::sleep(Duration::from_secs(1));
            release_tx.send(()).expect("release publication");
        });
        let focus_started = Instant::now();
        runtime
            .drain_window_events()
            .expect("focus decision during publication lock");
        // The old try_read fallback would return immediately and claim focus.
        assert_eq!(focus_probe.load(Ordering::Relaxed), claim_count);
        assert!(focus_started.elapsed() >= Duration::from_millis(100));
        releaser.join().expect("publication releaser");
        publisher.join().expect("publisher completed");
        let after = super::super::dsp::read_editor_ui_snapshot(&editor_snapshot);
        assert!(!Arc::ptr_eq(&before, &after));
        assert_eq!(after.hwnds.len(), after.hwnd_pids.len());
        assert!(!focus_claim_allowed(
            runtime.hosts.get(&WindowEpoch(1)).unwrap(),
            NativeVideoWindowSource::Hud,
            editor_hwnd,
        ));
        assert!(!focus_claim_allowed(
            runtime.hosts.get(&WindowEpoch(1)).unwrap(),
            NativeVideoWindowSource::Hud,
            unregistered_owned_hwnd,
        ));
        assert!(focus_claim_allowed(
            runtime.hosts.get(&WindowEpoch(1)).unwrap(),
            NativeVideoWindowSource::Hud,
            external_hwnd,
        ));
        child.stdin.take().unwrap().write_all(b"done\n").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().expect("poll editor child") {
                assert!(status.success(), "editor child exit: {status}");
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("disposable editor child did not exit");
            }
            thread::sleep(Duration::from_millis(10));
        }
        reader.join().expect("child stdout reader");
        runtime.hosts.get_mut(&WindowEpoch(1)).unwrap().destroy();
    }

    fn run_hud_focus_child(owner_raw: u64) {
        use windows::Win32::Graphics::Gdi::{
            CreateRectRgn, DeleteObject, GetWindowRgn, NULLREGION, SetWindowRgn,
        };

        let module = unsafe { GetModuleHandleW(None) }.expect("GetModuleHandleW");
        let create = |owner| {
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    w!("STATIC"),
                    w!("mIV disposable focus fixture"),
                    WS_POPUP,
                    -2000,
                    -2000,
                    40,
                    40,
                    owner,
                    None,
                    Some(HINSTANCE(module.0)),
                    None,
                )
            }
            .expect("create popup");
            // Negative coordinates can still be on a monitor. An empty region
            // prevents pixels on every layout while retaining HWND visibility.
            let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
            assert!(!region.is_invalid(), "create empty popup region");
            let assigned = unsafe { SetWindowRgn(hwnd, Some(region), false) };
            if assigned == 0 {
                let _ = unsafe { DeleteObject(region.into()) };
            }
            assert_ne!(assigned, 0, "assign empty region before showing popup");
            // SetWindowRgn transfers region ownership to the window on success.
            hwnd
        };
        let editor = create(Some(HWND(owner_raw as *mut _)));
        let unregistered_owned = create(Some(HWND(owner_raw as *mut _)));
        let external = create(None);
        unsafe {
            for hwnd in [editor, unregistered_owned, external] {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                assert!(IsWindowVisible(hwnd).as_bool());
                let copy = CreateRectRgn(0, 0, 0, 0);
                assert!(!copy.is_invalid());
                let kind = GetWindowRgn(hwnd, copy);
                let _ = DeleteObject(copy.into());
                assert_eq!(
                    kind, NULLREGION,
                    "shown fixture must have no drawable pixels"
                );
            }
        }
        println!(
            "MIV_FOCUS_WINDOWS {} {} {}",
            editor.0 as usize as u64,
            unregistered_owned.0 as usize as u64,
            external.0 as usize as u64
        );
        std::io::stdout().flush().unwrap();
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        unsafe {
            DestroyWindow(editor).expect("destroy editor");
            DestroyWindow(unregistered_owned).expect("destroy unregistered owned popup");
            DestroyWindow(external).expect("destroy external");
        }
    }

    fn focus_test_config() -> NativeVideoOutputConfig {
        NativeVideoOutputConfig {
            rect: windows::Win32::Foundation::RECT {
                left: -2000,
                top: -2000,
                right: -1680,
                bottom: -1820,
            },
            owner_hwnd: 0,
            fallback_file_name: "focus-test".to_string(),
            sync_interval: 0,
            perf_overlay_visible: false,
            initial_tile_overlay: false,
            vst3_available: true,
            checked: false,
            cursor_hide_delay_secs: 2.0,
            ui_scale: 1.0,
            text_contrast: crate::settings::TextContrast::Standard,
            ui_font: crate::settings::UiFontSettings::default(),
            video_grade: crate::creative_lut::VideoGradeSnapshot::default(),
            scale_filter: crate::settings::VideoScaleFilter::OsDefault,
            downscale_smoothing_percent: 0,
            anime4k_variant: None,
            anime4k_budget: crate::video::anime4k_policy::VideoAnime4kBudgetPreset::default(),
            chrome: crate::video::NativeChromeSnapshot::default(),
            editor_ui_snapshot: None,
            main_hwnd_for_raise: 0,
            hud_overlay_enabled: true,
            placement: NativeVideoPlacement::FullscreenBorderless,
            activate_on_show: false,
            initial_visibility: NativeVideoInitialVisibility::Visible,
            in_main_window: true,
            audio_only: false,
            video_canvas_color: [0, 0, 0],
            display_mirror: false,
            user_rotation: crate::rotation_db::Rotation::None,
            display_color_transform: None,
        }
    }

    #[test]
    fn capture_release_1164_touch_cancel_maps_to_canceled() {
        let envelope = NativeVideoWindowEventEnvelope {
            raise_diagnostic: None,
            sequence: 1,
            epoch: 8,
            generation: 8,
            source: NativeVideoWindowSource::Hud,
            event: NativeVideoWindowEvent::Touch(
                super::super::native_window::NativeVideoTouchEvent {
                    source: NativeVideoWindowSource::Hud,
                    pointer_id: 42,
                    x: 150,
                    y: 202,
                    phase: NativeVideoTouchPhase::Cancel,
                    suppress_widget_primary: false,
                },
            ),
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        };
        let event = cursor_routing_event_for_epoch(Some(WindowEpoch(8)), &envelope).unwrap();
        assert_eq!(event.kind, CursorRoutingEventKind::Canceled);
    }

    #[test]
    fn cursor_route_rejects_stale_epoch_and_generation() {
        let mut envelope = NativeVideoWindowEventEnvelope {
            raise_diagnostic: None,
            sequence: 1,
            epoch: 8,
            generation: 8,
            source: NativeVideoWindowSource::Presenter,
            event: NativeVideoWindowEvent::MouseMove(
                super::super::native_window::NativeVideoMouseEvent {
                    x: 10,
                    y: 20,
                    shift: false,
                    ctrl: false,
                },
            ),
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        };
        // Hidden/preparing/closing states expose no cursor input epoch, so
        // queued pre-transition mouse messages cannot reseed ownership.
        assert!(cursor_routing_event_for_epoch(None, &envelope).is_none());
        assert!(cursor_routing_event_for_epoch(Some(WindowEpoch(7)), &envelope).is_none());
        assert!(cursor_routing_event_for_epoch(Some(WindowEpoch(8)), &envelope).is_some());
        envelope.generation = 7;
        assert!(cursor_routing_event_for_epoch(Some(WindowEpoch(8)), &envelope).is_none());
    }

    #[test]
    fn cursor_ownership_path_has_no_synchronous_hit_testing_or_send_message() {
        let sources = [
            include_str!("native_cursor.rs"),
            include_str!("native_window.rs"),
            include_str!("native_window_host.rs"),
            include_str!("native_window_host/hud_window.rs"),
            include_str!("native_presenter/render_core.rs"),
            include_str!("native_window_pump.rs"),
        ];
        let window_from_point = ["Window", "FromPoint", "("].concat();
        let send_message_w = ["Send", "MessageW", "("].concat();
        let send_message_a = ["Send", "MessageA", "("].concat();
        for source in sources {
            assert!(!source.contains(&window_from_point));
            assert!(!source.contains(&send_message_w));
            assert!(!source.contains(&send_message_a));
        }
    }

    #[test]
    #[ignore = "requires Windows DComp hardware; runs in a watchdog subprocess"]
    fn production_parent_destroy_remains_bounded_during_render_stall() {
        crate::test_gpu_group::assert_gpu_test_group();
        if std::env::var_os(STALL_CHILD_ENV).is_some() {
            run_production_parent_destroy_child();
            return;
        }

        let executable = std::env::current_exe().expect("test executable");
        let mut child = Command::new(executable)
            .args(["--exact", STALL_TEST, "--ignored", "--nocapture"])
            .env(STALL_CHILD_ENV, "1")
            .spawn()
            .expect("spawn Stage 4 production stall subprocess");
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(status) = child.try_wait().expect("poll stall subprocess") {
                assert!(status.success(), "stall subprocess failed: {status}");
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("production parent-destroy stall subprocess exceeded 30s watchdog");
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn run_production_parent_destroy_child() {
        let module = unsafe { GetModuleHandleW(None) }.expect("GetModuleHandleW");
        let parent = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("mIV Stage4 parent"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                640,
                480,
                None,
                None,
                Some(HINSTANCE(module.0)),
                None,
            )
        }
        .expect("create disposable parent");

        let cancel = Arc::new(AtomicBool::new(false));
        let hwnd_out = Arc::new(AtomicU64::new(0));
        let hud_out = Arc::new(AtomicU64::new(0));
        let closed = Arc::new(AtomicBool::new(false));
        let faulted = Arc::new(AtomicBool::new(false));
        let presenter_visibility =
            NativePresenterVisibility::new(NativeVideoInitialVisibility::Visible);
        let source_epoch = Arc::new(AtomicU64::new(0));
        let init_error = Arc::new(Mutex::new(None));
        let channel_fault =
            Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let health = super::super::native_window_health::NativeWindowHealth::new_registered();
        let (ui_tx, _ui_rx) = super::super::native_output_event_bus(
            32,
            Arc::clone(&channel_fault),
            Arc::new(super::super::VideoUiWake::default()),
        );
        let config = NativeVideoOutputConfig {
            rect: windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: 320,
                bottom: 180,
            },
            owner_hwnd: parent.0 as usize as u64,
            fallback_file_name: "stall-test".to_string(),
            sync_interval: 0,
            perf_overlay_visible: false,
            initial_tile_overlay: false,
            vst3_available: false,
            checked: false,
            cursor_hide_delay_secs: 2.0,
            ui_scale: 1.0,
            text_contrast: crate::settings::TextContrast::Standard,
            ui_font: crate::settings::UiFontSettings::default(),
            video_grade: crate::creative_lut::VideoGradeSnapshot::default(),
            scale_filter: crate::settings::VideoScaleFilter::OsDefault,
            downscale_smoothing_percent: 0,
            anime4k_variant: None,
            anime4k_budget: crate::video::anime4k_policy::VideoAnime4kBudgetPreset::default(),
            chrome: crate::video::NativeChromeSnapshot::default(),
            editor_ui_snapshot: None,
            main_hwnd_for_raise: 0,
            hud_overlay_enabled: false,
            placement: NativeVideoPlacement::MainWindowChild,
            activate_on_show: false,
            initial_visibility: NativeVideoInitialVisibility::Visible,
            in_main_window: true,
            audio_only: false,
            video_canvas_color: [0, 0, 0],
            display_mirror: false,
            user_rotation: crate::rotation_db::Rotation::None,
            display_color_transform: None,
        };
        let pump = spawn_native_window_pump(NativeWindowPumpSpawn {
            config,
            cancel: Arc::clone(&cancel),
            hwnd_out: Arc::clone(&hwnd_out),
            hud_hwnd_out: hud_out,
            closed: Arc::clone(&closed),
            faulted: Arc::clone(&faulted),
            presenter_visibility,
            source_epoch,
            ui_event_tx: ui_tx,
            init_error: Arc::clone(&init_error),
            channel_fault,
            health: Arc::clone(&health),
            #[cfg(feature = "test-script")]
            ui_smoke_output_id: super::super::native_ui_smoke::allocate_output_id(),
        })
        .expect("spawn production window pump");
        let NativeWindowPumpThread {
            render,
            join: pump_join,
        } = pump;
        render
            .open(PumpPlacementRequest {
                request: 1,
                epoch: 1,
                placement: NativeVideoPlacement::MainWindowChild,
                owner_hwnd: parent.0 as usize as u64,
                rect: windows::Win32::Foundation::RECT {
                    left: 0,
                    top: 0,
                    right: 320,
                    bottom: 180,
                },
                activate_on_show: false,
                initially_visible: true,
            })
            .expect("open production child");

        let (stalled_tx, stalled_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        let render_health = Arc::clone(&health);
        let render_join = thread::Builder::new()
            .name("native-video-render-stall-test".into())
            .spawn(move || {
                let _com = super::super::NativeComApartment::init().expect("render COM init");
                let attach = loop {
                    match render
                        .recv_lifecycle_timeout(Duration::from_secs(10))
                        .expect("production attach event")
                    {
                        PumpLifecycleEvent::Attach {
                            request,
                            epoch,
                            targets,
                            width,
                            height,
                            pixels_per_point,
                            observation,
                            ..
                        } if request == 1 && epoch == 1 => {
                            break (
                                targets.into_targets(),
                                width,
                                height,
                                pixels_per_point,
                                observation,
                            );
                        }
                        _ => continue,
                    }
                };
                let (core, topology, intents) =
                    crate::video::native_presenter::NativeRenderCore::new(
                        crate::video::native_presenter::NativeRenderConfig {
                            targets: attach.0,
                            width: attach.1,
                            height: attach.2,
                            os_pixels_per_point: attach.3,
                            initial_observation: attach.4,
                            editor_ui_snapshot: None,
                            test_overlay: false,
                            egui_overlay: false,
                            cursor_hide_delay_secs: 2.0,
                            ui_scale: 1.0,
                            text_contrast: crate::settings::TextContrast::Standard,
                            ui_font: crate::settings::UiFontSettings::default(),
                            chrome: crate::video::NativeChromeState {
                                policy: Default::default(),
                                placement: crate::video::NativeVideoPlacement::FullscreenBorderless,
                                generation: 1,
                                detached: None,
                            },
                            video_canvas_color: [0, 0, 0],
                            user_rotation: crate::rotation_db::Rotation::None,
                            display_color_transform: None,
                            scale_filter: crate::settings::VideoScaleFilter::OsDefault,
                            downscale_smoothing_percent: 0,
                            anime4k_variant: None,
                            anime4k_budget:
                                crate::video::anime4k_policy::VideoAnime4kBudgetPreset::default(),
                            anime4k_status:
                                crate::video::native_presenter::NativeVideoAnime4kStatus::Waiting,
                            health: render_health,
                            window_epoch: 1,
                        },
                    )
                    .expect("production render attach");
                render
                    .target_ready(1, 1, topology, intents)
                    .expect("target ready");
                loop {
                    if matches!(
                        render
                            .recv_lifecycle_timeout(Duration::from_secs(3))
                            .expect("publish event"),
                        PumpLifecycleEvent::Published {
                            request: 1,
                            epoch: 1
                        }
                    ) {
                        break;
                    }
                }
                stalled_tx.send(()).expect("announce render stall");
                release_rx.recv().expect("release render stall");
                drop(core);
            })
            .expect("spawn stalled production render");

        let stall_deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match stalled_rx.try_recv() {
                Ok(()) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    panic!("production render disconnected before stall")
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
            let _ = crate::video::native_window::pump_thread_messages();
            assert!(
                Instant::now() < stall_deadline,
                "render did not enter production stall"
            );
            thread::sleep(Duration::from_millis(2));
        }
        let child_hwnd = HWND(hwnd_out.load(Ordering::Acquire) as usize as *mut _);
        assert_ne!(child_hwnd, HWND::default());
        let destroy_started = Instant::now();
        unsafe { DestroyWindow(parent) }.expect("destroy parent during render stall");
        let destroy_elapsed = destroy_started.elapsed();
        assert!(
            destroy_elapsed < Duration::from_secs(2),
            "parent destroy took {destroy_elapsed:?} while render stalled"
        );
        cancel.store(true, Ordering::Release);
        let (pump_done_tx, pump_done_rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let _ = pump_done_tx.send(pump_join.join());
        });
        pump_done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("production pump remained responsive")
            .expect("production pump join");
        assert!(closed.load(Ordering::Acquire));
        assert!(!faulted.load(Ordering::Acquire));
        assert_eq!(
            init_error.lock().expect("pump init error lock").as_deref(),
            None,
            "typed shutdown must not quarantine the session's expected final WM_QUIT"
        );
        assert!(!unsafe { IsWindow(Some(parent)) }.as_bool());
        assert!(!unsafe { IsWindow(Some(child_hwnd)) }.as_bool());

        release_tx.send(()).expect("release stalled render");
        render_join.join().expect("render stall test join");
    }
}
