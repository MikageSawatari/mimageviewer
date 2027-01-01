//! Test-script-only observation and driver for real native mouse input.
//!
//! The driver intentionally uses the production `SendInput -> WndProc -> event routes`
//! path. It does not make mouse moves lossless, suspend cursor polling, or inject directly
//! into either consumer. A step succeeds only when the same `dwExtraInfo` token is observed
//! by the actual target WndProc and reaches both the pump cursor reducer and the render input
//! tail for one still-current host/source/geometry snapshot.

#![cfg(all(windows, feature = "test-script"))]

use std::collections::HashMap;
use std::ffi::c_void;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, TryLockError, Weak};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FILETIME, HANDLE, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, GetProcessTimes,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetClientRect, GetForegroundWindow, GetMessageExtraInfo,
    GetSystemMetrics, GetWindowThreadProcessId, IsWindow, IsWindowVisible, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WM_CANCELMODE, WM_CAPTURECHANGED,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
};

use super::NativeVideoPlacement;
use super::native_presenter::NativeVideoInputRegion;
use super::native_touch::NativeVideoWindowSource;
use super::window_host_contract::{HostWindows, WindowEpoch};

const DISPOSABLE_DATA_MARKER: &str = "mimageviewer-disposable-smoke-v1;test-script=true";
const TARGET_WAIT_POLL: Duration = Duration::from_millis(20);
const TARGET_DIAGNOSTIC_RECORD_LIMIT: usize = 4;
const TARGET_DIAGNOSTIC_PAIR_LIMIT: usize = 8;
const WNDPROC_TRACE_RECORD_LIMIT: usize = 32;
const WNDPROC_TRACE_MOVE_LIMIT: usize = 8;
const STEP_TOKEN_PREFIX: usize = 0x4d49_0000;
const STEP_TOKEN_SERIAL_MIN: u32 = 1;
const STEP_TOKEN_SERIAL_MAX: u32 = u16::MAX as u32;
const STEP_TOKEN_SERIAL_EXHAUSTED: u32 = STEP_TOKEN_SERIAL_MAX + 1;

static NEXT_OUTPUT_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_PUBLISHER_NONCE: AtomicU64 = AtomicU64::new(1);
static NEXT_OVERLAY_OWNER_NONCE: AtomicU64 = AtomicU64::new(1);
static NEXT_NAMED_TARGET_TOKEN: AtomicU64 = AtomicU64::new(1);
static NEXT_INVENTORY_COMMIT_SERIAL: AtomicU64 = AtomicU64::new(1);
static NEXT_GESTURE_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_STEP_TOKEN_SERIAL: AtomicU32 = AtomicU32::new(STEP_TOKEN_SERIAL_MIN);
static ACTIVE_STEP_TOKEN: AtomicUsize = AtomicUsize::new(0);
// Process-lifetime count. It is intentionally not presented as belonging to any one step.
static WNDPROC_TRACE_UNAVAILABLE_TOTAL: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeUiSmokeMessageEntry {
    active_token: usize,
    extra_info: usize,
    message: u32,
    stage: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WndProcTraceRecord {
    message: u32,
    stage: &'static str,
    tick_ms: u64,
    entry_active_token: usize,
    match_active_token: usize,
    receiver_hwnd: u64,
    event_x: i32,
    event_y: i32,
    entry_extra_info: usize,
    match_extra_info: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WndProcTraceState {
    owner_token: usize,
    len: usize,
    overflow: usize,
    records: [Option<WndProcTraceRecord>; WNDPROC_TRACE_RECORD_LIMIT],
}

impl Default for WndProcTraceState {
    fn default() -> Self {
        Self {
            owner_token: 0,
            len: 0,
            overflow: 0,
            records: [None; WNDPROC_TRACE_RECORD_LIMIT],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WndProcTraceSnapshot {
    Available {
        len: usize,
        overflow: usize,
        records: [Option<WndProcTraceRecord>; WNDPROC_TRACE_RECORD_LIMIT],
    },
    Inactive,
    OwnerMismatch {
        owner_token: usize,
    },
    Busy,
    Poisoned,
}

fn wndproc_trace() -> &'static Mutex<WndProcTraceState> {
    static TRACE: OnceLock<Mutex<WndProcTraceState>> = OnceLock::new();
    TRACE.get_or_init(|| Mutex::new(WndProcTraceState::default()))
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) struct NativeUiSmokeOutputId(u64);

pub(crate) fn allocate_output_id() -> NativeUiSmokeOutputId {
    NativeUiSmokeOutputId(NEXT_OUTPUT_ID.fetch_add(1, Ordering::Relaxed))
}

#[derive(Debug)]
pub(crate) struct NativeUiSmokeOverlayOwner {
    nonce: u64,
}

pub(crate) fn allocate_overlay_owner() -> Arc<NativeUiSmokeOverlayOwner> {
    Arc::new(NativeUiSmokeOverlayOwner {
        nonce: NEXT_OVERLAY_OWNER_NONCE.fetch_add(1, Ordering::Relaxed),
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NativeUiSmokeTargetArea {
    rect_points: egui::Rect,
    pixels_per_point: f32,
    client_width: u32,
    client_height: u32,
}

impl NativeUiSmokeTargetArea {
    pub(crate) fn new(
        rect_points: egui::Rect,
        pixels_per_point: f32,
        client_width: u32,
        client_height: u32,
    ) -> Self {
        Self {
            rect_points,
            pixels_per_point,
            client_width,
            client_height,
        }
    }

    fn valid(self) -> bool {
        let rect = self.rect_points;
        rect.is_finite()
            && rect.is_positive()
            && self.pixels_per_point.is_finite()
            && self.pixels_per_point > 0.0
            && self.client_width > 1
            && self.client_height > 1
    }

    fn client_point(self, normalized: [f32; 2]) -> Result<POINT, String> {
        if !self.valid() {
            return Err("native mouse target area is not usable".to_string());
        }
        if !normalized
            .into_iter()
            .all(|value| value.is_finite() && value > 0.0 && value < 1.0)
        {
            return Err("native mouse normalized coordinates must be between zero and one".into());
        }
        let point = egui::pos2(
            self.rect_points.min.x + self.rect_points.width() * normalized[0],
            self.rect_points.min.y + self.rect_points.height() * normalized[1],
        );
        let x = (point.x * self.pixels_per_point).round() as i32;
        let y = (point.y * self.pixels_per_point).round() as i32;
        if x < 0 || y < 0 || x >= self.client_width as i32 || y >= self.client_height as i32 {
            return Err(format!(
                "native mouse target ({x},{y}) falls outside the prepared {}x{} client",
                self.client_width, self.client_height
            ));
        }
        Ok(POINT { x, y })
    }

    fn contains_client_point(self, point: [i32; 2]) -> bool {
        if !self.valid() {
            return false;
        }
        let x = point[0] as f32 / self.pixels_per_point;
        let y = point[1] as f32 / self.pixels_per_point;
        self.rect_points.contains(egui::pos2(x, y))
            && point[0] >= 0
            && point[1] >= 0
            && point[0] < self.client_width as i32
            && point[1] < self.client_height as i32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeUiSmokePanoramaClassification {
    Unknown,
    Panorama,
    NonPanorama,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NativeUiSmokeControlObservation {
    pub(crate) rect: egui::Rect,
    pub(crate) interact_rect: egui::Rect,
    pub(crate) clip_rect: egui::Rect,
    pub(crate) layer_id: egui::LayerId,
    pub(crate) sense: egui::Sense,
    pub(crate) enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeUiSmokeAudioControl {
    Button,
    Row(usize),
}

#[derive(Clone, Debug, PartialEq)]
struct NativeUiSmokeCommittedAudioControl {
    name: NativeUiSmokeAudioControl,
    observation: NativeUiSmokeControlObservation,
    area: NativeUiSmokeTargetArea,
    token: Option<u64>,
}

#[derive(Clone, Debug)]
pub(crate) struct NativeUiSmokeLogicalInventory {
    owner: Weak<NativeUiSmokeOverlayOwner>,
    owner_nonce: u64,
    top_hover_activation: Option<NativeUiSmokeTargetArea>,
    native_top_panorama: Option<NativeUiSmokeControlObservation>,
    audio_controls: Vec<(NativeUiSmokeAudioControl, NativeUiSmokeControlObservation)>,
    panorama_classification: NativeUiSmokePanoramaClassification,
    panorama_pose_present: bool,
    video_zoom_present: bool,
    named_control_allowed: bool,
    audio_control_allowed: bool,
    pixels_per_point: f32,
    client_width: u32,
    client_height: u32,
}

impl NativeUiSmokeLogicalInventory {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        owner: &Arc<NativeUiSmokeOverlayOwner>,
        top_hover_activation: Option<NativeUiSmokeTargetArea>,
        native_top_panorama: Option<NativeUiSmokeControlObservation>,
        panorama_classification: NativeUiSmokePanoramaClassification,
        panorama_pose_present: bool,
        video_zoom_present: bool,
        named_control_allowed: bool,
        pixels_per_point: f32,
        client_width: u32,
        client_height: u32,
    ) -> Self {
        Self {
            owner: Arc::downgrade(owner),
            owner_nonce: owner.nonce,
            top_hover_activation,
            native_top_panorama,
            audio_controls: Vec::new(),
            panorama_classification,
            panorama_pose_present,
            video_zoom_present,
            named_control_allowed,
            audio_control_allowed: false,
            pixels_per_point,
            client_width,
            client_height,
        }
    }

    pub(crate) fn with_audio_controls(
        mut self,
        controls: Vec<(NativeUiSmokeAudioControl, NativeUiSmokeControlObservation)>,
        allowed: bool,
    ) -> Self {
        self.audio_controls = controls;
        self.audio_control_allowed = allowed;
        self
    }

    #[cfg(test)]
    pub(crate) fn top_hover_min_y(&self) -> Option<f32> {
        self.top_hover_activation.map(|area| area.rect_points.min.y)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct NativeUiSmokeCommittedNamedControl {
    token: Option<u64>,
    observation: NativeUiSmokeControlObservation,
    classification: NativeUiSmokePanoramaClassification,
    panorama_pose_present: bool,
    video_zoom_present: bool,
    area: NativeUiSmokeTargetArea,
}

#[derive(Clone, Debug)]
pub(crate) struct NativeUiSmokeCommittedInventory {
    owner: Weak<NativeUiSmokeOverlayOwner>,
    owner_nonce: u64,
    commit_serial: u64,
    target_version: u64,
    top_hover_activation: Option<NativeUiSmokeTargetArea>,
    native_top_panorama: Option<NativeUiSmokeCommittedNamedControl>,
    audio_controls: Vec<NativeUiSmokeCommittedAudioControl>,
}

impl NativeUiSmokeCommittedInventory {
    pub(crate) fn commit(previous: Option<&Self>, logical: NativeUiSmokeLogicalInventory) -> Self {
        let audio_controls = logical
            .audio_controls
            .iter()
            .map(|(name, observation)| {
                let area = NativeUiSmokeTargetArea::new(
                    observation
                        .rect
                        .intersect(observation.interact_rect)
                        .intersect(observation.clip_rect),
                    logical.pixels_per_point,
                    logical.client_width,
                    logical.client_height,
                );
                let eligible = logical.audio_control_allowed
                    && observation.enabled
                    && observation.sense.senses_click()
                    && area.valid()
                    && area.client_point([0.5, 0.5]).is_ok();
                let previous_token = previous
                    .filter(|previous| previous.owner_nonce == logical.owner_nonce)
                    .and_then(|previous| {
                        previous.audio_controls.iter().find(|entry| {
                            entry.name == *name
                                && entry.observation == *observation
                                && entry.area == area
                        })
                    })
                    .and_then(|entry| entry.token);
                NativeUiSmokeCommittedAudioControl {
                    name: *name,
                    observation: *observation,
                    area,
                    token: eligible.then(|| {
                        previous_token.unwrap_or_else(|| {
                            NEXT_NAMED_TARGET_TOKEN.fetch_add(1, Ordering::Relaxed)
                        })
                    }),
                }
            })
            .collect::<Vec<_>>();
        let named = logical.native_top_panorama.map(|observation| {
            let area_rect = observation
                .rect
                .intersect(observation.interact_rect)
                .intersect(observation.clip_rect);
            let area = NativeUiSmokeTargetArea::new(
                area_rect,
                logical.pixels_per_point,
                logical.client_width,
                logical.client_height,
            );
            let eligible = logical.named_control_allowed
                && observation.enabled
                && observation.sense.senses_click()
                && area.valid()
                && area.client_point([0.5, 0.5]).is_ok();
            let previous_named = previous
                .filter(|previous| previous.owner_nonce == logical.owner_nonce)
                .and_then(|previous| previous.native_top_panorama.as_ref());
            let token = if eligible {
                previous_named
                    .filter(|previous| {
                        previous.token.is_some()
                            && previous.observation == observation
                            && previous.classification == logical.panorama_classification
                            && previous.panorama_pose_present == logical.panorama_pose_present
                            && previous.video_zoom_present == logical.video_zoom_present
                    })
                    .and_then(|previous| previous.token)
                    .or_else(|| Some(NEXT_NAMED_TARGET_TOKEN.fetch_add(1, Ordering::Relaxed)))
            } else {
                None
            };
            NativeUiSmokeCommittedNamedControl {
                token,
                observation,
                classification: logical.panorama_classification,
                panorama_pose_present: logical.panorama_pose_present,
                video_zoom_present: logical.video_zoom_present,
                area,
            }
        });
        let same_targets = previous.is_some_and(|previous| {
            previous.owner_nonce == logical.owner_nonce
                && previous.top_hover_activation == logical.top_hover_activation
                && previous.native_top_panorama.as_ref().map(|named| {
                    (
                        named.token,
                        named.observation,
                        named.classification,
                        named.panorama_pose_present,
                        named.video_zoom_present,
                        named.area,
                    )
                }) == named.as_ref().map(|named| {
                    (
                        named.token,
                        named.observation,
                        named.classification,
                        named.panorama_pose_present,
                        named.video_zoom_present,
                        named.area,
                    )
                })
                && previous.audio_controls == audio_controls
        });
        Self {
            owner: logical.owner,
            owner_nonce: logical.owner_nonce,
            commit_serial: NEXT_INVENTORY_COMMIT_SERIAL.fetch_add(1, Ordering::Relaxed),
            target_version: previous.map_or(1, |previous| {
                if same_targets {
                    previous.target_version
                } else {
                    previous.target_version.saturating_add(1)
                }
            }),
            top_hover_activation: logical.top_hover_activation,
            native_top_panorama: named,
            audio_controls,
        }
    }

    fn owner_is_live(&self) -> bool {
        self.owner.upgrade().is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NativeUiSmokeCanvasGeometry {
    pub(crate) region: NativeVideoInputRegion,
    pub(crate) pixels_per_point: f32,
    pub(crate) client_width: u32,
    pub(crate) client_height: u32,
}

impl NativeUiSmokeCanvasGeometry {
    fn valid(self) -> bool {
        let values = [
            self.region.origin_points[0],
            self.region.origin_points[1],
            self.region.size_points[0],
            self.region.size_points[1],
            self.pixels_per_point,
        ];
        values.into_iter().all(f32::is_finite)
            && self.pixels_per_point > 0.0
            && self.region.size_points[0] > 1.0
            && self.region.size_points[1] > 1.0
            && self.client_width > 1
            && self.client_height > 1
    }

    fn client_point(self, normalized: [f32; 2]) -> Result<POINT, String> {
        if !self.valid() {
            return Err("native mouse target geometry is not usable".to_string());
        }
        if !normalized
            .into_iter()
            .all(|value| value.is_finite() && value > 0.0 && value < 1.0)
        {
            return Err("native mouse normalized coordinates must be between zero and one".into());
        }
        let x_points = self.region.origin_points[0] + self.region.size_points[0] * normalized[0];
        let y_points = self.region.origin_points[1] + self.region.size_points[1] * normalized[1];
        let x = (x_points * self.pixels_per_point).round() as i32;
        let y = (y_points * self.pixels_per_point).round() as i32;
        if x < 0 || y < 0 || x >= self.client_width as i32 || y >= self.client_height as i32 {
            return Err(format!(
                "native mouse target ({x},{y}) falls outside the prepared {}x{} client",
                self.client_width, self.client_height
            ));
        }
        Ok(POINT { x, y })
    }

    #[cfg(test)]
    fn contains_client_point(self, point: [i32; 2]) -> bool {
        if !self.valid() {
            return false;
        }
        let ppp = self.pixels_per_point;
        let min_x = self.region.origin_points[0] * ppp;
        let min_y = self.region.origin_points[1] * ppp;
        let max_x = (self.region.origin_points[0] + self.region.size_points[0]) * ppp;
        let max_y = (self.region.origin_points[1] + self.region.size_points[1]) * ppp;
        let x = point[0] as f32;
        let y = point[1] as f32;
        x >= min_x
            && y >= min_y
            && x < max_x
            && y < max_y
            && point[0] >= 0
            && point[1] >= 0
            && point[0] < self.client_width as i32
            && point[1] < self.client_height as i32
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct PublisherKey {
    output: NativeUiSmokeOutputId,
    nonce: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WindowIdentity {
    hwnd: u64,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostWindowSet {
    PresenterOnly {
        presenter: WindowIdentity,
    },
    PresenterAndHud {
        presenter: WindowIdentity,
        hud: WindowIdentity,
    },
}

impl HostWindowSet {
    fn from_contract(windows: HostWindows) -> Self {
        match windows {
            HostWindows::PresenterOnly { presenter } => Self::PresenterOnly {
                presenter: WindowIdentity {
                    hwnd: presenter.id.0,
                    generation: presenter.generation.0,
                },
            },
            HostWindows::PresenterAndHud { presenter, hud } => Self::PresenterAndHud {
                presenter: WindowIdentity {
                    hwnd: presenter.id.0,
                    generation: presenter.generation.0,
                },
                hud: WindowIdentity {
                    hwnd: hud.id.0,
                    generation: hud.generation.0,
                },
            },
        }
    }

    fn presenter(self) -> WindowIdentity {
        match self {
            Self::PresenterOnly { presenter } | Self::PresenterAndHud { presenter, .. } => {
                presenter
            }
        }
    }

    fn presenter_only(self) -> bool {
        matches!(self, Self::PresenterOnly { .. })
    }
}

#[derive(Clone, Debug)]
struct HostSnapshot {
    publisher: PublisherKey,
    request: u64,
    epoch: u64,
    placement: NativeVideoPlacement,
    owner_hwnd: u64,
    windows: HostWindowSet,
}

#[derive(Clone)]
struct RenderSnapshot {
    publisher: PublisherKey,
    requested_source_epoch: Weak<AtomicU64>,
    actual_source_epoch: u64,
    generation: u64,
    placement: NativeVideoPlacement,
    owner_hwnd: u64,
    presenter_hwnd: u64,
    geometry: NativeUiSmokeCanvasGeometry,
    geometry_version: u64,
    inventory: NativeUiSmokeCommittedInventory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreparedTargetKind {
    Canvas,
    TopHoverActivation,
    NamedTopPanoramaMove,
    NamedTopPanorama,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreparedTargetValidationPhase {
    BeforeInput,
    ReceiptCompletion,
}

#[derive(Clone)]
struct PreparedTarget {
    host: HostSnapshot,
    render: RenderSnapshot,
    kind: PreparedTargetKind,
    area: NativeUiSmokeTargetArea,
    client_point: POINT,
    named_token: Option<u64>,
}

pub(crate) struct NativeUiSmokePreparedMove {
    target: PreparedTarget,
    normalized: [f32; 2],
    coordinate_tolerance: [i32; 2],
}

impl PreparedTarget {
    fn still_matches(&self, state: &BrokerState, phase: PreparedTargetValidationPhase) -> bool {
        let Some(host) = state.hosts.get(&self.host.publisher) else {
            return false;
        };
        let Some(render) = state.renders.get(&self.render.publisher) else {
            return false;
        };
        let identity_matches = host.request == self.host.request
            && host.epoch == self.host.epoch
            && host.placement == self.host.placement
            && host.owner_hwnd == self.host.owner_hwnd
            && host.windows == self.host.windows
            && render.actual_source_epoch == self.render.actual_source_epoch
            && render.generation == self.render.generation
            && render.placement == self.render.placement
            && render.owner_hwnd == self.render.owner_hwnd
            && render.presenter_hwnd == self.render.presenter_hwnd
            && render.inventory.owner_nonce == self.render.inventory.owner_nonce
            && render.inventory.owner_is_live()
            && render
                .requested_source_epoch
                .upgrade()
                .is_some_and(|requested| {
                    requested.load(Ordering::Acquire) == self.render.actual_source_epoch
                });
        if !identity_matches {
            return false;
        }
        match self.kind {
            PreparedTargetKind::Canvas => {
                render.geometry == self.render.geometry
                    && render.geometry_version == self.render.geometry_version
            }
            PreparedTargetKind::TopHoverActivation => {
                // The prepared state proves that this operation starts from a genuinely hidden
                // top bar. The move is expected to publish a newer inventory containing the
                // button before its render receipt is recorded, so that transition is valid only
                // after input while the owner/source/host and activation area stay unchanged.
                self.render.inventory.native_top_panorama.is_none()
                    && render.inventory.top_hover_activation == Some(self.area)
                    && match phase {
                        PreparedTargetValidationPhase::BeforeInput => {
                            render.inventory.target_version == self.render.inventory.target_version
                                && render.inventory.native_top_panorama.is_none()
                        }
                        PreparedTargetValidationPhase::ReceiptCompletion => {
                            render.inventory.target_version > self.render.inventory.target_version
                                && render.inventory.native_top_panorama.is_some()
                        }
                    }
            }
            PreparedTargetKind::NamedTopPanoramaMove | PreparedTargetKind::NamedTopPanorama => {
                let Some(expected_token) = self.named_token else {
                    return false;
                };
                let Some(named) = render.inventory.native_top_panorama.as_ref() else {
                    return false;
                };
                named.token == Some(expected_token)
                    && named.area == self.area
                    && named.observation.enabled
                    && named.observation.sense.senses_click()
                    && named.classification == NativeUiSmokePanoramaClassification::NonPanorama
                    && !named.panorama_pose_present
                    && !named.video_zoom_present
                    && match (self.kind, phase) {
                        (
                            PreparedTargetKind::NamedTopPanoramaMove,
                            PreparedTargetValidationPhase::ReceiptCompletion,
                        ) => {
                            // Hover may change other entries in the inventory. The actual
                            // button token, Response and area must survive the move unchanged,
                            // and a new presented inventory must precede its render receipt.
                            render.inventory.target_version >= self.render.inventory.target_version
                                && render.inventory.commit_serial
                                    > self.render.inventory.commit_serial
                        }
                        _ => {
                            render.inventory.target_version == self.render.inventory.target_version
                        }
                    }
            }
        }
    }

    fn ready_for_initial_prepare(&self) -> bool {
        match self.kind {
            PreparedTargetKind::Canvas => true,
            PreparedTargetKind::TopHoverActivation => {
                self.render.inventory.native_top_panorama.is_none()
            }
            PreparedTargetKind::NamedTopPanoramaMove | PreparedTargetKind::NamedTopPanorama => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeUiSmokeInputKind {
    MouseMove,
    LeftButtonDown,
    LeftButtonUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeUiSmokeMessageMetadata {
    pub(crate) token: usize,
    pub(crate) receiver_hwnd: u64,
    pub(crate) receiver_process_id: u32,
    pub(crate) receiver_thread_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeUiSmokePumpReceipt {
    pub(crate) output: NativeUiSmokeOutputId,
    pub(crate) epoch: u64,
    pub(crate) placement: NativeVideoPlacement,
    pub(crate) owner_hwnd: u64,
    pub(crate) windows: HostWindows,
    pub(crate) source: NativeVideoWindowSource,
    pub(crate) event_x: i32,
    pub(crate) event_y: i32,
    pub(crate) input_kind: NativeUiSmokeInputKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NativeUiSmokeRenderReceipt {
    pub(crate) output: NativeUiSmokeOutputId,
    pub(crate) actual_source_epoch: u64,
    pub(crate) generation: u64,
    pub(crate) placement: NativeVideoPlacement,
    pub(crate) owner_hwnd: u64,
    pub(crate) presenter_hwnd: u64,
    pub(crate) geometry: NativeUiSmokeCanvasGeometry,
    pub(crate) geometry_version: u64,
    pub(crate) raw_forwarded: bool,
    pub(crate) source: NativeVideoWindowSource,
    pub(crate) event_x: i32,
    pub(crate) event_y: i32,
    pub(crate) input_kind: NativeUiSmokeInputKind,
    pub(crate) event_count: usize,
    pub(crate) pointer_released: bool,
    pub(crate) drag_latches_released: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeUiSmokeMoveReceipt {
    pub(crate) token: u64,
    pub(crate) owner_hwnd: u64,
    pub(crate) presenter_hwnd: u64,
    pub(crate) source_epoch: u64,
    pub(crate) generation: u64,
    pub(crate) requested_client_x: i32,
    pub(crate) requested_client_y: i32,
    pub(crate) actual_client_x: i32,
    pub(crate) actual_client_y: i32,
    host_publisher: PublisherKey,
    render_publisher: PublisherKey,
    overlay_owner_nonce: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NativeUiSmokeNamedControlReceipt {
    pub(crate) token: u64,
    pub(crate) owner_hwnd: u64,
    pub(crate) presenter_hwnd: u64,
    pub(crate) source_epoch: u64,
    pub(crate) generation: u64,
    pub(crate) client_x: i32,
    pub(crate) client_y: i32,
    pub(crate) pixels_per_point: f32,
    pub(crate) rect: egui::Rect,
    pub(crate) interact_rect: egui::Rect,
    pub(crate) clip_rect: egui::Rect,
    pub(crate) layer_id: egui::LayerId,
    pub(crate) senses_click: bool,
    pub(crate) enabled: bool,
    pub(crate) classification: NativeUiSmokePanoramaClassification,
    pub(crate) panorama_pose_present: bool,
    pub(crate) video_zoom_present: bool,
    host_publisher: PublisherKey,
    render_publisher: PublisherKey,
    overlay_owner_nonce: u64,
    inventory_target_version: u64,
    area: NativeUiSmokeTargetArea,
}

#[derive(Clone)]
pub(crate) struct NativeUiSmokePreparedButtonClick {
    target: PreparedTarget,
    coordinate_tolerance: [i32; 2],
    host_incarnation: u64,
    backend_token: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeUiSmokeButtonDelivery {
    pub(crate) token: u64,
    pub(crate) receiver_hwnd: u64,
    pub(crate) receiver_process_id: u32,
    pub(crate) receiver_thread_id: u32,
    pub(crate) actual_client_x: i32,
    pub(crate) actual_client_y: i32,
    pub(crate) actual_screen_x: i32,
    pub(crate) actual_screen_y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NativeUiSmokeTopPanoramaClickReceipt {
    pub(crate) gesture_id: u64,
    pub(crate) down: NativeUiSmokeButtonDelivery,
    pub(crate) up: NativeUiSmokeButtonDelivery,
    pub(crate) app_video_zoom_scale: f32,
    pub(crate) app_panorama_active: bool,
    pub(crate) pointer_released: bool,
    pub(crate) drag_latches_released: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeUiSmokeButtonDispatchMetadata {
    gesture_id: u64,
    step_token: usize,
    host_publisher: PublisherKey,
    render_publisher: PublisherKey,
    output: NativeUiSmokeOutputId,
    source_epoch: u64,
    generation: u64,
    placement: NativeVideoPlacement,
    owner_hwnd: u64,
    presenter_hwnd: u64,
    overlay_owner_nonce: u64,
    named_token: u64,
}

#[cfg(test)]
pub(crate) fn button_dispatch_metadata_for_test(
    gesture_id: u64,
    step_token: usize,
) -> NativeUiSmokeButtonDispatchMetadata {
    NativeUiSmokeButtonDispatchMetadata {
        gesture_id,
        step_token,
        host_publisher: PublisherKey {
            output: NativeUiSmokeOutputId(901),
            nonce: 902,
        },
        render_publisher: PublisherKey {
            output: NativeUiSmokeOutputId(901),
            nonce: 903,
        },
        output: NativeUiSmokeOutputId(901),
        source_epoch: 904,
        generation: 905,
        placement: NativeVideoPlacement::DetachedViewerChild,
        owner_hwnd: 0x906,
        presenter_hwnd: 0x907,
        overlay_owner_nonce: 908,
        named_token: 909,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NativeUiSmokeAppEffect {
    pub(crate) panorama_active: bool,
    pub(crate) video_zoom_scale: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingStepKind {
    MouseMove,
    ButtonDown { gesture_id: u64 },
    ButtonUp { gesture_id: u64 },
}

struct PendingStep {
    token: usize,
    target: PreparedTarget,
    pump_actual_point: Option<[i32; 2]>,
    render_actual_point: Option<[i32; 2]>,
    coordinate_tolerance: [i32; 2],
    kind: PendingStepKind,
    wndproc_state_confirmed: bool,
    button_dispatch_claimed: bool,
    metadata: Option<NativeUiSmokeMessageMetadata>,
    app_tail: Option<NativeUiSmokeAppEffect>,
    pointer_released: bool,
    drag_latches_released: bool,
    failure: Option<String>,
}

#[derive(Default)]
struct BrokerState {
    hosts: HashMap<PublisherKey, HostSnapshot>,
    renders: HashMap<PublisherKey, RenderSnapshot>,
    pending: Option<PendingStep>,
}

struct Broker {
    state: Mutex<BrokerState>,
    changed: Condvar,
    faulted: AtomicBool,
}

fn broker() -> &'static Broker {
    static BROKER: OnceLock<Broker> = OnceLock::new();
    BROKER.get_or_init(Broker::new)
}

impl Broker {
    fn new() -> Self {
        Self {
            state: Mutex::new(BrokerState::default()),
            changed: Condvar::new(),
            faulted: AtomicBool::new(false),
        }
    }
}

fn lock_broker_state(broker: &Broker) -> Result<MutexGuard<'_, BrokerState>, String> {
    if broker.faulted.load(Ordering::Acquire) {
        return Err("native mouse diagnostic broker is faulted".into());
    }
    broker.state.lock().map_err(|_| {
        broker.faulted.store(true, Ordering::Release);
        "native mouse diagnostic broker state is poisoned".to_string()
    })
}

pub(crate) struct NativeUiSmokeHostPublisher {
    key: PublisherKey,
}

impl NativeUiSmokeHostPublisher {
    pub(crate) fn new(
        output: NativeUiSmokeOutputId,
        request: u64,
        epoch: WindowEpoch,
        placement: NativeVideoPlacement,
        owner_hwnd: u64,
        windows: HostWindows,
    ) -> Result<Self, String> {
        let key = PublisherKey {
            output,
            nonce: NEXT_PUBLISHER_NONCE.fetch_add(1, Ordering::Relaxed),
        };
        let snapshot = HostSnapshot {
            publisher: key,
            request,
            epoch: epoch.0,
            placement,
            owner_hwnd,
            windows: HostWindowSet::from_contract(windows),
        };
        let broker = broker();
        let mut state = lock_broker_state(broker)?;
        state.hosts.insert(key, snapshot);
        broker.changed.notify_all();
        Ok(Self { key })
    }
}

impl Drop for NativeUiSmokeHostPublisher {
    fn drop(&mut self) {
        let broker = broker();
        let _ = retire_host_publisher_in(broker, self.key);
        broker.changed.notify_all();
    }
}

fn retire_host_publisher_in(broker: &Broker, key: PublisherKey) -> Result<(), String> {
    let mut state = lock_broker_state(broker)?;
    state.hosts.remove(&key);
    fail_pending_if(
        &mut state,
        |step| step.target.host.publisher == key,
        "native mouse host publisher retired during the step",
    );
    Ok(())
}

pub(crate) struct NativeUiSmokeRenderPublisher {
    key: PublisherKey,
    requested_source_epoch: Weak<AtomicU64>,
    invalidated_commit_floor: AtomicU64,
}

impl NativeUiSmokeRenderPublisher {
    pub(crate) fn new(
        output: NativeUiSmokeOutputId,
        requested_source_epoch: &Arc<AtomicU64>,
    ) -> Self {
        Self {
            key: PublisherKey {
                output,
                nonce: NEXT_PUBLISHER_NONCE.fetch_add(1, Ordering::Relaxed),
            },
            requested_source_epoch: Arc::downgrade(requested_source_epoch),
            invalidated_commit_floor: AtomicU64::new(0),
        }
    }

    pub(crate) fn publish(
        &self,
        actual_source_epoch: u64,
        generation: u64,
        placement: NativeVideoPlacement,
        owner_hwnd: u64,
        presenter_hwnd: u64,
        geometry: NativeUiSmokeCanvasGeometry,
        inventory: NativeUiSmokeCommittedInventory,
    ) -> Result<u64, String> {
        if !inventory.owner_is_live() {
            return Err("native mouse overlay observation owner already retired".to_string());
        }
        let broker = broker();
        let mut state = lock_broker_state(broker)?;
        if inventory.commit_serial <= self.invalidated_commit_floor.load(Ordering::Acquire) {
            return Err(
                "native mouse overlay observation predates the last source invalidation"
                    .to_string(),
            );
        }
        let geometry_version = state
            .renders
            .get(&self.key)
            .map(|previous| {
                if previous.geometry == geometry {
                    previous.geometry_version
                } else {
                    previous.geometry_version.saturating_add(1)
                }
            })
            .unwrap_or(1);
        state.renders.insert(
            self.key,
            RenderSnapshot {
                publisher: self.key,
                requested_source_epoch: self.requested_source_epoch.clone(),
                actual_source_epoch,
                generation,
                placement,
                owner_hwnd,
                presenter_hwnd,
                geometry,
                geometry_version,
                inventory,
            },
        );
        broker.changed.notify_all();
        Ok(geometry_version)
    }

    pub(crate) fn invalidate(&self, reason: &str) -> Result<(), String> {
        let broker = broker();
        let mut state = lock_broker_state(broker)?;
        if let Some(retired) = state.renders.remove(&self.key) {
            self.invalidated_commit_floor
                .fetch_max(retired.inventory.commit_serial, Ordering::AcqRel);
        }
        fail_pending_if(
            &mut state,
            |step| step.target.render.publisher == self.key,
            reason,
        );
        broker.changed.notify_all();
        Ok(())
    }

    pub(crate) fn output_id(&self) -> NativeUiSmokeOutputId {
        self.key.output
    }
}

impl Drop for NativeUiSmokeRenderPublisher {
    fn drop(&mut self) {
        let broker = broker();
        let _ = retire_render_publisher_in(broker, self.key);
        broker.changed.notify_all();
    }
}

fn retire_render_publisher_in(broker: &Broker, key: PublisherKey) -> Result<(), String> {
    let mut state = lock_broker_state(broker)?;
    state.renders.remove(&key);
    fail_pending_if(
        &mut state,
        |step| step.target.render.publisher == key,
        "native mouse render publisher retired during the step",
    );
    Ok(())
}

fn fail_pending_if(
    state: &mut BrokerState,
    predicate: impl FnOnce(&PendingStep) -> bool,
    message: &str,
) {
    if let Some(step) = state.pending.as_mut()
        && predicate(step)
        && step.failure.is_none()
    {
        step.failure = Some(message.to_string());
    }
}

fn receipt_point_matches(
    step: &PendingStep,
    source: NativeVideoWindowSource,
    point: [i32; 2],
) -> bool {
    if source != NativeVideoWindowSource::Presenter
        || !step.target.area.contains_client_point(point)
    {
        return false;
    }
    let requested = [step.target.client_point.x, step.target.client_point.y];
    point[0].abs_diff(requested[0]) <= step.coordinate_tolerance[0] as u32
        && point[1].abs_diff(requested[1]) <= step.coordinate_tolerance[1] as u32
}

fn receipt_kind_matches(step: &PendingStep, actual: NativeUiSmokeInputKind) -> bool {
    matches!(
        (step.kind, actual),
        (
            PendingStepKind::MouseMove,
            NativeUiSmokeInputKind::MouseMove
        ) | (
            PendingStepKind::ButtonDown { .. },
            NativeUiSmokeInputKind::LeftButtonDown
        ) | (
            PendingStepKind::ButtonUp { .. },
            NativeUiSmokeInputKind::LeftButtonUp
        )
    )
}

pub(crate) fn capture_message_entry(
    hwnd: HWND,
    message: u32,
    lparam: isize,
) -> Option<NativeUiSmokeMessageEntry> {
    let active_token = ACTIVE_STEP_TOKEN.load(Ordering::Acquire);
    let entry = (active_token != 0).then(|| NativeUiSmokeMessageEntry {
        active_token,
        extra_info: unsafe { GetMessageExtraInfo().0 as usize },
        message,
        stage: "entry",
    })?;
    record_message_disposition(hwnd, Some(entry), lparam, "entry");
    Some(entry)
}

pub(crate) fn record_message_disposition(
    hwnd: HWND,
    entry: Option<NativeUiSmokeMessageEntry>,
    lparam: isize,
    stage: &'static str,
) {
    if let Some(mut entry) = entry {
        entry.stage = stage;
        record_wndproc_trace(
            entry,
            ACTIVE_STEP_TOKEN.load(Ordering::Acquire),
            unsafe { GetMessageExtraInfo().0 as usize },
            hwnd_value(hwnd),
            lparam as i16 as i32,
            (lparam >> 16) as i16 as i32,
        );
    }
}

pub(crate) fn message_metadata(
    receiver_hwnd: HWND,
    event: &super::native_window::NativeVideoWindowEvent,
    entry: Option<NativeUiSmokeMessageEntry>,
) -> Option<NativeUiSmokeMessageMetadata> {
    // Keep this second read at the existing match point. The entry read only diagnoses whether
    // earlier WndProc work changed what GetMessageExtraInfo exposes; it does not authorize input.
    let active = ACTIVE_STEP_TOKEN.load(Ordering::Acquire);
    if active == 0 {
        return None;
    }
    let observed = unsafe { GetMessageExtraInfo().0 as usize };
    if let Some(mut entry) = entry {
        entry.stage = "match";
        let point = match event {
            super::native_window::NativeVideoWindowEvent::MouseMove(mouse) => {
                Some([mouse.x, mouse.y])
            }
            super::native_window::NativeVideoWindowEvent::MouseButton(button) => {
                Some([button.x, button.y])
            }
            _ => None,
        };
        if let Some([x, y]) = point {
            record_wndproc_trace(entry, active, observed, hwnd_value(receiver_hwnd), x, y);
        }
    }
    message_metadata_from_values(active, observed, hwnd_value(receiver_hwnd))
}

fn message_metadata_from_values(
    active: usize,
    observed: usize,
    receiver_hwnd: u64,
) -> Option<NativeUiSmokeMessageMetadata> {
    (active != 0 && observed == active).then_some(NativeUiSmokeMessageMetadata {
        token: observed,
        receiver_hwnd,
        receiver_process_id: unsafe { GetCurrentProcessId() },
        receiver_thread_id: unsafe { GetCurrentThreadId() },
    })
}

pub(crate) fn record_wndproc_button_state(
    metadata: Option<NativeUiSmokeMessageMetadata>,
    input_kind: NativeUiSmokeInputKind,
    state_confirmed: bool,
) {
    record_wndproc_button_state_in(broker(), metadata, input_kind, state_confirmed);
}

pub(crate) fn record_wndproc_button_identity(
    metadata: Option<NativeUiSmokeMessageMetadata>,
    input_kind: NativeUiSmokeInputKind,
) {
    record_wndproc_button_identity_in(broker(), metadata, input_kind);
}

fn record_wndproc_button_identity_in(
    broker: &Broker,
    metadata: Option<NativeUiSmokeMessageMetadata>,
    input_kind: NativeUiSmokeInputKind,
) {
    let Some(metadata) = metadata else {
        return;
    };
    let Ok(mut state) = lock_broker_state(broker) else {
        broker.changed.notify_all();
        return;
    };
    let Some(step) = state.pending.as_mut() else {
        return;
    };
    if step.token != metadata.token || !receipt_kind_matches(step, input_kind) {
        return;
    }
    if metadata.receiver_hwnd != step.target.render.presenter_hwnd {
        if step.failure.is_none() {
            step.failure = Some("native mouse WndProc identity used the wrong presenter".into());
        }
    } else if step.metadata.is_some_and(|previous| previous != metadata) {
        if step.failure.is_none() {
            step.failure = Some("native mouse WndProc identity changed within one step".into());
        }
    } else {
        step.metadata = Some(metadata);
    }
    broker.changed.notify_all();
}

fn record_wndproc_button_state_in(
    broker: &Broker,
    metadata: Option<NativeUiSmokeMessageMetadata>,
    input_kind: NativeUiSmokeInputKind,
    state_confirmed: bool,
) {
    let Some(metadata) = metadata else {
        return;
    };
    let Ok(mut state) = lock_broker_state(broker) else {
        broker.changed.notify_all();
        return;
    };
    let Some(step) = state.pending.as_mut() else {
        return;
    };
    if step.token != metadata.token || !receipt_kind_matches(step, input_kind) {
        return;
    }
    if step.metadata != Some(metadata) || !state_confirmed {
        if step.failure.is_none() {
            step.failure = Some(match input_kind {
                NativeUiSmokeInputKind::LeftButtonDown => {
                    "native mouse WndProc did not confirm left-button capture after identity stamp"
                        .to_string()
                }
                NativeUiSmokeInputKind::LeftButtonUp => {
                    "native mouse WndProc did not confirm left-button capture release after identity stamp"
                        .to_string()
                }
                NativeUiSmokeInputKind::MouseMove => {
                    "native mouse WndProc state confirmation used the wrong event kind".to_string()
                }
            });
        }
    } else {
        step.wndproc_state_confirmed = true;
    }
    broker.changed.notify_all();
}

fn begin_wndproc_trace(token: usize) {
    begin_wndproc_trace_in(wndproc_trace(), &WNDPROC_TRACE_UNAVAILABLE_TOTAL, token);
}

fn begin_wndproc_trace_in(
    trace: &Mutex<WndProcTraceState>,
    unavailable_total: &AtomicUsize,
    token: usize,
) {
    match trace.try_lock() {
        Ok(mut state) => {
            *state = WndProcTraceState {
                owner_token: token,
                ..WndProcTraceState::default()
            };
        }
        Err(TryLockError::WouldBlock | TryLockError::Poisoned(_)) => {
            unavailable_total.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn record_wndproc_trace(
    entry: NativeUiSmokeMessageEntry,
    match_active_token: usize,
    match_extra_info: usize,
    receiver_hwnd: u64,
    event_x: i32,
    event_y: i32,
) {
    if entry.active_token == 0 || entry.active_token != match_active_token {
        return;
    }
    record_wndproc_trace_in(
        wndproc_trace(),
        &ACTIVE_STEP_TOKEN,
        &WNDPROC_TRACE_UNAVAILABLE_TOTAL,
        entry,
        match_active_token,
        match_extra_info,
        receiver_hwnd,
        event_x,
        event_y,
    );
}

#[allow(clippy::too_many_arguments)]
fn record_wndproc_trace_in(
    trace: &Mutex<WndProcTraceState>,
    active_token: &AtomicUsize,
    unavailable_total: &AtomicUsize,
    entry: NativeUiSmokeMessageEntry,
    match_active_token: usize,
    match_extra_info: usize,
    receiver_hwnd: u64,
    event_x: i32,
    event_y: i32,
) {
    if entry.active_token == 0 || entry.active_token != match_active_token {
        return;
    }
    let mut state = match trace.try_lock() {
        Ok(state) => state,
        Err(TryLockError::WouldBlock | TryLockError::Poisoned(_)) => {
            unavailable_total.fetch_add(1, Ordering::Relaxed);
            return;
        }
    };
    if active_token.load(Ordering::Acquire) != entry.active_token {
        return;
    }
    if state.owner_token != entry.active_token {
        return;
    }
    // Reserve space for button/activation/capture evidence even after a flood of
    // ordinary untagged moves. Overflow never silently turns into "no Down".
    if state.len == WNDPROC_TRACE_RECORD_LIMIT
        || (entry.message == WM_MOUSEMOVE
            && state.records[..state.len]
                .iter()
                .flatten()
                .filter(|record| record.message == WM_MOUSEMOVE)
                .count()
                >= WNDPROC_TRACE_MOVE_LIMIT)
    {
        state.overflow = state.overflow.saturating_add(1);
        return;
    }
    let index = state.len;
    state.records[index] = Some(WndProcTraceRecord {
        message: entry.message,
        stage: entry.stage,
        tick_ms: unsafe { GetTickCount64() },
        entry_active_token: entry.active_token,
        match_active_token,
        receiver_hwnd,
        event_x,
        event_y,
        entry_extra_info: entry.extra_info,
        match_extra_info,
    });
    state.len += 1;
}

pub(crate) fn record_pump_receipt(
    metadata: NativeUiSmokeMessageMetadata,
    receipt: NativeUiSmokePumpReceipt,
) {
    record_pump_receipt_in(broker(), metadata, receipt);
}

fn record_pump_receipt_in(
    broker: &Broker,
    metadata: NativeUiSmokeMessageMetadata,
    receipt: NativeUiSmokePumpReceipt,
) {
    let Ok(mut state) = lock_broker_state(broker) else {
        broker.changed.notify_all();
        return;
    };
    let Some(step) = state.pending.as_mut() else {
        return;
    };
    if step.token != metadata.token {
        return;
    }
    let target = &step.target;
    let actual_windows = HostWindowSet::from_contract(receipt.windows);
    let mismatch = metadata.receiver_hwnd != target.render.presenter_hwnd
        || !receipt_kind_matches(step, receipt.input_kind)
        || receipt.output != target.host.publisher.output
        || receipt.epoch != target.host.epoch
        || receipt.placement != target.host.placement
        || receipt.owner_hwnd != target.host.owner_hwnd
        || actual_windows != target.host.windows
        || !receipt_point_matches(step, receipt.source, [receipt.event_x, receipt.event_y])
        || step
            .render_actual_point
            .is_some_and(|point| point != [receipt.event_x, receipt.event_y]);
    if mismatch {
        if step.failure.is_none() {
            step.failure =
                Some("native mouse pump receipt did not match the prepared host or point".into());
        }
    } else {
        step.pump_actual_point = Some([receipt.event_x, receipt.event_y]);
    }
    broker.changed.notify_all();
}

pub(crate) fn record_render_receipt(
    metadata: NativeUiSmokeMessageMetadata,
    receipt: NativeUiSmokeRenderReceipt,
) {
    record_render_receipt_in(broker(), metadata, receipt);
}

fn record_render_receipt_in(
    broker: &Broker,
    metadata: NativeUiSmokeMessageMetadata,
    receipt: NativeUiSmokeRenderReceipt,
) {
    let Ok(mut state) = lock_broker_state(broker) else {
        broker.changed.notify_all();
        return;
    };
    let named_move_inventory_matches = state.pending.as_ref().is_none_or(|step| {
        step.target.kind != PreparedTargetKind::NamedTopPanoramaMove
            || step
                .target
                .still_matches(&state, PreparedTargetValidationPhase::ReceiptCompletion)
    });
    let Some(step) = state.pending.as_mut() else {
        return;
    };
    if step.token != metadata.token {
        return;
    }
    let target = &step.target;
    let requested_matches =
        target
            .render
            .requested_source_epoch
            .upgrade()
            .is_some_and(|requested| {
                requested.load(Ordering::Acquire) == target.render.actual_source_epoch
            });
    let target_geometry_matches = match target.kind {
        PreparedTargetKind::Canvas => {
            receipt.geometry == target.render.geometry
                && receipt.geometry_version == target.render.geometry_version
        }
        PreparedTargetKind::TopHoverActivation
        | PreparedTargetKind::NamedTopPanoramaMove
        | PreparedTargetKind::NamedTopPanorama => true,
    };
    let mismatch = metadata.receiver_hwnd != target.render.presenter_hwnd
        || !receipt_kind_matches(step, receipt.input_kind)
        || receipt.output != target.render.publisher.output
        || receipt.actual_source_epoch != target.render.actual_source_epoch
        || receipt.generation != target.render.generation
        || receipt.placement != target.render.placement
        || receipt.owner_hwnd != target.render.owner_hwnd
        || receipt.presenter_hwnd != target.render.presenter_hwnd
        || !target_geometry_matches
        || !requested_matches
        || !receipt_point_matches(step, receipt.source, [receipt.event_x, receipt.event_y])
        || step
            .pump_actual_point
            .is_some_and(|point| point != [receipt.event_x, receipt.event_y]);
    let semantic_mismatch = match step.kind {
        PendingStepKind::MouseMove => false,
        PendingStepKind::ButtonDown { .. } => {
            receipt.event_count != 1
                || receipt.raw_forwarded
                || receipt.pointer_released
                || !receipt.drag_latches_released
        }
        PendingStepKind::ButtonUp { .. } => {
            receipt.event_count != 1
                || !step.button_dispatch_claimed
                || receipt.raw_forwarded
                || !receipt.pointer_released
                || !receipt.drag_latches_released
        }
    };
    if mismatch || semantic_mismatch || !named_move_inventory_matches {
        if step.failure.is_none() {
            step.failure = Some(
                "native mouse render receipt did not match the prepared target or point".into(),
            );
        }
    } else {
        step.render_actual_point = Some([receipt.event_x, receipt.event_y]);
        step.pointer_released = receipt.pointer_released;
        step.drag_latches_released = receipt.drag_latches_released;
    }
    broker.changed.notify_all();
}

pub(crate) fn record_render_failure(
    metadata: NativeUiSmokeMessageMetadata,
    message: impl Into<String>,
) {
    record_render_failure_in(broker(), metadata, message.into());
}

fn record_render_failure_in(
    broker: &Broker,
    metadata: NativeUiSmokeMessageMetadata,
    message: String,
) {
    let Ok(mut state) = lock_broker_state(broker) else {
        broker.changed.notify_all();
        return;
    };
    if let Some(step) = state.pending.as_mut()
        && step.token == metadata.token
        && step.failure.is_none()
    {
        step.failure = Some(message);
    }
    broker.changed.notify_all();
}

pub(crate) fn prepare_real_mouse_in_canvas(
    owner_hwnd: u64,
    normalized: [f32; 2],
    deadline: Instant,
    mut validate_owner_and_interrupt: impl FnMut() -> Result<(), String>,
) -> Result<NativeUiSmokePreparedMove, String> {
    validate_disposable_runtime()?;
    require_unexpired_deadline(deadline, "preparing native mouse input")?;
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "prepare_before_target_wait",
    )?;
    let broker = broker();
    let target = wait_for_target(
        broker,
        owner_hwnd,
        normalized,
        PreparedTargetKind::Canvas,
        deadline,
        &mut validate_owner_and_interrupt,
    )?;
    validate_os_target(&target)?;
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "prepare_after_os_target_validation",
    )?;
    require_unexpired_deadline(deadline, "returning the prepared native mouse target")?;
    Ok(NativeUiSmokePreparedMove {
        target,
        normalized,
        coordinate_tolerance: virtual_desktop_coordinate_tolerance()?,
    })
}

pub(crate) fn prepare_real_mouse_in_top_hover_activation(
    owner_hwnd: u64,
    deadline: Instant,
    mut validate_owner_and_interrupt: impl FnMut() -> Result<(), String>,
) -> Result<NativeUiSmokePreparedMove, String> {
    validate_disposable_runtime()?;
    require_unexpired_deadline(deadline, "preparing native top-hover input")?;
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "prepare_top_hover_before_target_wait",
    )?;
    let normalized = [0.5, 0.5];
    let target = wait_for_target(
        broker(),
        owner_hwnd,
        normalized,
        PreparedTargetKind::TopHoverActivation,
        deadline,
        &mut validate_owner_and_interrupt,
    )?;
    validate_os_target(&target)?;
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "prepare_top_hover_after_os_target_validation",
    )?;
    require_unexpired_deadline(deadline, "returning the prepared native top-hover target")?;
    Ok(NativeUiSmokePreparedMove {
        target,
        normalized,
        coordinate_tolerance: virtual_desktop_coordinate_tolerance()?,
    })
}

pub(crate) fn send_prepared_real_mouse_move(
    prepared: NativeUiSmokePreparedMove,
    deadline: Instant,
    validate_owner_and_interrupt: impl FnMut() -> Result<(), String>,
) -> Result<NativeUiSmokeMoveReceipt, String> {
    send_prepared_real_mouse_move_with_completion(
        prepared,
        deadline,
        validate_owner_and_interrupt,
        |_, mouse| Ok(mouse),
    )
}

fn send_prepared_real_mouse_move_with_completion<T>(
    prepared: NativeUiSmokePreparedMove,
    deadline: Instant,
    mut validate_owner_and_interrupt: impl FnMut() -> Result<(), String>,
    complete: impl FnOnce(&BrokerState, NativeUiSmokeMoveReceipt) -> Result<T, String>,
) -> Result<T, String> {
    validate_disposable_runtime()?;
    require_unexpired_deadline(deadline, "sending native mouse input")?;
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "send_before_prepared_target_validation",
    )?;
    let broker = broker();
    validate_prepared_target(
        broker,
        &prepared,
        PreparedTargetValidationPhase::BeforeInput,
    )?;
    validate_os_target(&prepared.target)?;
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "send_after_os_target_validation",
    )?;

    let token = begin_active_step_token_in(&NEXT_STEP_TOKEN_SERIAL, &ACTIVE_STEP_TOKEN)?;
    let _active = ActiveStepToken(token);
    begin_wndproc_trace(token);
    {
        let mut state = lock_broker_state(broker)?;
        if state.pending.is_some() {
            return Err("another native mouse diagnostic receipt is pending".into());
        }
        if !prepared
            .target
            .still_matches(&state, PreparedTargetValidationPhase::BeforeInput)
            || !prepared_target_is_unique(&state, &prepared)?
        {
            return Err("native mouse target changed before SendInput".into());
        }
        state.pending = Some(PendingStep {
            token,
            target: prepared.target.clone(),
            pump_actual_point: None,
            render_actual_point: None,
            coordinate_tolerance: prepared.coordinate_tolerance,
            kind: PendingStepKind::MouseMove,
            wndproc_state_confirmed: true,
            button_dispatch_claimed: false,
            metadata: None,
            app_tail: None,
            pointer_released: true,
            drag_latches_released: true,
            failure: None,
        });
    }

    run_pending_step(broker, token, || {
        validate_owner_for_phase(
            &mut validate_owner_and_interrupt,
            "send_pending_before_target_validation",
        )?;
        validate_prepared_target(
            broker,
            &prepared,
            PreparedTargetValidationPhase::BeforeInput,
        )?;
        validate_os_target(&prepared.target)?;
        validate_owner_for_phase(
            &mut validate_owner_and_interrupt,
            "send_pending_immediately_before_send_input",
        )?;
        validate_prepared_target(
            broker,
            &prepared,
            PreparedTargetValidationPhase::BeforeInput,
        )?;
        validate_os_target(&prepared.target)?;
        require_unexpired_deadline(deadline, "calling SendInput")?;
        send_absolute_mouse_move(&prepared.target, token)?;
        let actual_point = wait_for_receipts(
            broker,
            token,
            &prepared,
            deadline,
            &mut validate_owner_and_interrupt,
        )?;
        let mouse = NativeUiSmokeMoveReceipt {
            token: token as u64,
            owner_hwnd: prepared.target.host.owner_hwnd,
            presenter_hwnd: prepared.target.render.presenter_hwnd,
            source_epoch: prepared.target.render.actual_source_epoch,
            generation: prepared.target.render.generation,
            requested_client_x: prepared.target.client_point.x,
            requested_client_y: prepared.target.client_point.y,
            actual_client_x: actual_point[0],
            actual_client_y: actual_point[1],
            host_publisher: prepared.target.host.publisher,
            render_publisher: prepared.target.render.publisher,
            overlay_owner_nonce: prepared.target.render.inventory.owner_nonce,
        };
        // Take any named observation under the same lock as the final receipt
        // validation, before retiring the move. Do not reuse the pre-hover version.
        let state = lock_broker_state(broker)?;
        completed_actual_point(&state, token, &prepared)?.ok_or_else(|| {
            "native mouse receipt completion was revoked before observation".to_string()
        })?;
        let result = complete(&state, mouse);
        drop(state);
        if result.is_ok() {
            {
                let __log_arg_0 = &(unsafe { GetTickCount64() });
                crate::log!(
                    "[native-smoke] move_complete tick_ms={} token=0x{:x} hwnd=0x{:x} requested=({},{}) actual=({},{})",
                    __log_arg_0,
                    mouse.token,
                    mouse.presenter_hwnd,
                    mouse.requested_client_x,
                    mouse.requested_client_y,
                    mouse.actual_client_x,
                    mouse.actual_client_y,
                )
            };
        }
        result
    })
}

pub(crate) fn move_to_native_top_panorama(
    observed: &NativeUiSmokeNamedControlReceipt,
    deadline: Instant,
    mut validate_owner_and_interrupt: impl FnMut() -> Result<(), String>,
) -> Result<(NativeUiSmokeMoveReceipt, NativeUiSmokeNamedControlReceipt), String> {
    validate_disposable_runtime()?;
    require_unexpired_deadline(deadline, "preparing native_top_panorama mouse move")?;
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "prepare_named_move_before_snapshot",
    )?;
    let target = {
        let state = lock_broker_state(broker())?;
        let mut target = named_top_panorama_target_from_observation(&state, observed)?;
        target.kind = PreparedTargetKind::NamedTopPanoramaMove;
        target
    };
    let prepared = NativeUiSmokePreparedMove {
        target,
        normalized: [0.5, 0.5],
        coordinate_tolerance: virtual_desktop_coordinate_tolerance()?,
    };
    send_prepared_real_mouse_move_with_completion(
        prepared,
        deadline,
        validate_owner_and_interrupt,
        |state, mouse| {
            let named = named_control_after_move(state, &mouse)?.ok_or_else(|| {
                "native_top_panorama disappeared after its control-center move".to_string()
            })?;
            Ok((mouse, named))
        },
    )
}

pub(crate) fn wait_for_native_top_panorama_after_move(
    move_receipt: &NativeUiSmokeMoveReceipt,
    deadline: Instant,
    mut validate_owner_and_interrupt: impl FnMut() -> Result<(), String>,
) -> Result<NativeUiSmokeNamedControlReceipt, String> {
    validate_disposable_runtime()?;
    require_unexpired_deadline(deadline, "waiting for native_top_panorama")?;
    loop {
        validate_owner_for_phase(
            &mut validate_owner_and_interrupt,
            "named_target_before_snapshot",
        )?;
        let broker = broker();
        let state = lock_broker_state(broker)?;
        if let Some(named) = named_control_after_move(&state, move_receipt)? {
            return Ok(named);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(
                "timed out waiting for enabled native_top_panorama on the prepared owner/source/host"
                    .to_string(),
            );
        }
        let wait = TARGET_WAIT_POLL.min(deadline.saturating_duration_since(now));
        let waited = broker.changed.wait_timeout(state, wait);
        match waited {
            Ok((state, _)) => drop(state),
            Err(_) => {
                broker.faulted.store(true, Ordering::Release);
                return Err("native mouse diagnostic broker state is poisoned".into());
            }
        }
        validate_owner_for_phase(
            &mut validate_owner_and_interrupt,
            "named_target_after_broker_wait",
        )?;
    }
}

/// Click a control from the committed native HUD inventory through the OS input
/// route. The caller verifies the resulting menu/selection in the next App
/// snapshot; a popup click intentionally retires the control inventory itself.
pub(crate) fn click_native_audio_control(
    owner_hwnd: u64,
    name: NativeUiSmokeAudioControl,
    deadline: Instant,
    mut validate_owner_and_interrupt: impl FnMut() -> Result<(), String>,
) -> Result<(u64, i32, i32), String> {
    validate_disposable_runtime()?;
    let (target, token) = loop {
        validate_owner_for_phase(
            &mut validate_owner_and_interrupt,
            "audio_control_before_snapshot",
        )?;
        let broker = broker();
        let state = lock_broker_state(broker)?;
        let candidates = coherent_audio_control_targets(&state, owner_hwnd, name)?;
        match candidates.as_slice() {
            [(target, token)] => break (target.clone(), *token),
            [] => {
                let now = Instant::now();
                if now >= deadline {
                    return Err(format!(
                        "timed out waiting for enabled native audio control {name:?}"
                    ));
                }
                let wait = TARGET_WAIT_POLL.min(deadline.saturating_duration_since(now));
                let waited = broker.changed.wait_timeout(state, wait);
                match waited {
                    Ok((state, _)) => drop(state),
                    Err(_) => return Err("native audio control broker is poisoned".into()),
                }
            }
            _ => return Err(format!("native audio control {name:?} is not unique")),
        }
    };
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "audio_control_before_os_input",
    )?;
    validate_os_target(&target)?;
    {
        let state = lock_broker_state(broker())?;
        validate_audio_control_before_input(&state, owner_hwnd, name, &target, token)?;
    }
    require_unexpired_deadline(deadline, "clicking native audio control")?;
    // Move, press and release are one ordered SendInput batch. The observed
    // point comes from a committed egui Response, never a guessed coordinate.
    let _dpi = ThreadDpiContext::enter()?;
    let mut screen = target.client_point;
    if !unsafe {
        ClientToScreen(hwnd_from_value(target.render.presenter_hwnd), &mut screen).as_bool()
    } {
        return Err("ClientToScreen failed for native audio control".into());
    }
    let (dx, dy) = virtual_desktop_absolute(screen)?;
    let mouse = |flags, x, y| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: x,
                dy: y,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [
        mouse(
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            dx,
            dy,
        ),
        mouse(MOUSEEVENTF_LEFTDOWN, 0, 0),
        mouse(MOUSEEVENTF_LEFTUP, 0, 0),
    ];
    let inserted = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if inserted != inputs.len() as u32 {
        return Err(format!(
            "SendInput inserted {inserted} of {} audio control events",
            inputs.len()
        ));
    }
    Ok((token, target.client_point.x, target.client_point.y))
}

fn validate_audio_control_before_input(
    state: &BrokerState,
    owner_hwnd: u64,
    name: NativeUiSmokeAudioControl,
    target: &PreparedTarget,
    token: u64,
) -> Result<(), String> {
    let current = coherent_audio_control_targets(state, owner_hwnd, name)?;
    // The control token already covers its complete Response and area, and is
    // stable across identical commits. Keep it: comparing only name/center would
    // accept a replaced or resized control. Canvas validation also binds the
    // control to the original source, host, overlay owner and geometry lifetime.
    if target.still_matches(state, PreparedTargetValidationPhase::BeforeInput)
        && matches!(current.as_slice(), [(fresh, fresh_token)]
            if *fresh_token == token
                && fresh.host.publisher == target.host.publisher
                && fresh.render.publisher == target.render.publisher
                && fresh.area == target.area
                && fresh.client_point.x == target.client_point.x
                && fresh.client_point.y == target.client_point.y)
    {
        Ok(())
    } else {
        Err(format!(
            "native audio control {name:?} changed before input: expected token={token}, area={:?}, current={:?}",
            target.area,
            current
                .iter()
                .map(|(fresh, token)| (*token, fresh.area))
                .collect::<Vec<_>>()
        ))
    }
}

fn coherent_audio_control_targets(
    state: &BrokerState,
    owner_hwnd: u64,
    name: NativeUiSmokeAudioControl,
) -> Result<Vec<(PreparedTarget, u64)>, String> {
    let mut candidates = Vec::new();
    for host in state.hosts.values().filter(|host| {
        host.owner_hwnd == owner_hwnd
            && host.placement == NativeVideoPlacement::DetachedViewerChild
            && host.windows.presenter_only()
    }) {
        for render in state.renders.values() {
            let evaluation = evaluate_target_pair(host, render, owner_hwnd, [0.5, 0.5]);
            if !evaluation.host_eligible()
                || !evaluation.render_matches_host()
                || !render.inventory.owner_is_live()
                || render
                    .requested_source_epoch
                    .upgrade()
                    .is_none_or(|source| {
                        source.load(Ordering::Acquire) != render.actual_source_epoch
                    })
            {
                continue;
            }
            for control in &render.inventory.audio_controls {
                if control.name != name {
                    continue;
                }
                let Some(token) = control.token else {
                    continue;
                };
                candidates.push((
                    PreparedTarget {
                        host: host.clone(),
                        render: render.clone(),
                        kind: PreparedTargetKind::Canvas,
                        area: control.area,
                        client_point: control.area.client_point([0.5, 0.5])?,
                        named_token: Some(token),
                    },
                    token,
                ));
            }
        }
    }
    Ok(candidates)
}

fn named_control_after_move(
    state: &BrokerState,
    move_receipt: &NativeUiSmokeMoveReceipt,
) -> Result<Option<NativeUiSmokeNamedControlReceipt>, String> {
    let host = state
        .hosts
        .get(&move_receipt.host_publisher)
        .ok_or_else(|| {
            "native mouse host retired while waiting for native_top_panorama".to_string()
        })?;
    let render = state
        .renders
        .get(&move_receipt.render_publisher)
        .ok_or_else(|| {
            "native mouse render target retired while waiting for native_top_panorama".to_string()
        })?;
    let requested_source = render
        .requested_source_epoch
        .upgrade()
        .map(|source| source.load(Ordering::Acquire));
    let identity_matches = host.owner_hwnd == move_receipt.owner_hwnd
        && host.placement == NativeVideoPlacement::DetachedViewerChild
        && host.windows.presenter_only()
        && host.windows.presenter().hwnd == move_receipt.presenter_hwnd
        && render.publisher.output == host.publisher.output
        && render.actual_source_epoch == move_receipt.source_epoch
        && render.generation == move_receipt.generation
        && render.placement == host.placement
        && render.owner_hwnd == move_receipt.owner_hwnd
        && render.presenter_hwnd == move_receipt.presenter_hwnd
        && requested_source == Some(move_receipt.source_epoch)
        && render.inventory.owner_nonce == move_receipt.overlay_owner_nonce
        && render.inventory.owner_is_live();
    if !identity_matches {
        return Err(
            "native mouse owner, source, host, or overlay changed while waiting for native_top_panorama"
                .to_string(),
        );
    }
    let Some(named) = render.inventory.native_top_panorama.as_ref() else {
        return Ok(None);
    };
    let Some(token) = named.token else {
        return Ok(None);
    };
    let point = named.area.client_point([0.5, 0.5])?;
    Ok(Some(NativeUiSmokeNamedControlReceipt {
        token,
        owner_hwnd: render.owner_hwnd,
        presenter_hwnd: render.presenter_hwnd,
        source_epoch: render.actual_source_epoch,
        generation: render.generation,
        client_x: point.x,
        client_y: point.y,
        pixels_per_point: named.area.pixels_per_point,
        rect: named.observation.rect,
        interact_rect: named.observation.interact_rect,
        clip_rect: named.observation.clip_rect,
        layer_id: named.observation.layer_id,
        senses_click: named.observation.sense.senses_click(),
        enabled: named.observation.enabled,
        classification: named.classification,
        panorama_pose_present: named.panorama_pose_present,
        video_zoom_present: named.video_zoom_present,
        host_publisher: host.publisher,
        render_publisher: render.publisher,
        overlay_owner_nonce: render.inventory.owner_nonce,
        inventory_target_version: render.inventory.target_version,
        area: named.area,
    }))
}

pub(crate) fn prepare_native_top_panorama_click(
    observed: &NativeUiSmokeNamedControlReceipt,
    host_incarnation: u64,
    backend_token: u64,
    deadline: Instant,
    mut validate_owner_and_interrupt: impl FnMut() -> Result<(), String>,
) -> Result<NativeUiSmokePreparedButtonClick, String> {
    validate_disposable_runtime()?;
    if host_incarnation == 0 || backend_token == 0 {
        return Err("native button selected host/backend identity is incomplete".into());
    }
    require_unexpired_deadline(deadline, "preparing native_top_panorama click")?;
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "prepare_button_before_snapshot",
    )?;
    let broker = broker();
    let state = lock_broker_state(broker)?;
    let target = named_top_panorama_target_from_observation(&state, observed)?;
    let prepared = NativeUiSmokePreparedButtonClick {
        target,
        coordinate_tolerance: virtual_desktop_coordinate_tolerance()?,
        host_incarnation,
        backend_token,
    };
    drop(state);
    validate_os_target(&prepared.target)?;
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "prepare_button_after_os_target_validation",
    )?;
    validate_prepared_button_target(broker, &prepared)?;
    Ok(prepared)
}

fn named_top_panorama_target_from_observation(
    state: &BrokerState,
    observed: &NativeUiSmokeNamedControlReceipt,
) -> Result<PreparedTarget, String> {
    let candidates =
        coherent_named_top_panorama_targets(state, observed.owner_hwnd, observed.token)?;
    let [target] = candidates.as_slice() else {
        return Err(format!(
            "native_top_panorama target was not unique while preparing click (candidates={})",
            candidates.len()
        ));
    };
    let current_named = target
        .render
        .inventory
        .native_top_panorama
        .as_ref()
        .ok_or_else(|| "native_top_panorama observation disappeared".to_string())?;
    let receipt_matches = target.host.publisher == observed.host_publisher
        && target.render.publisher == observed.render_publisher
        && target.render.inventory.owner_nonce == observed.overlay_owner_nonce
        && target.render.inventory.target_version == observed.inventory_target_version
        && target.area == observed.area
        && target.client_point.x == observed.client_x
        && target.client_point.y == observed.client_y
        && current_named.token == Some(observed.token)
        && current_named.observation.rect == observed.rect
        && current_named.observation.interact_rect == observed.interact_rect
        && current_named.observation.clip_rect == observed.clip_rect
        && current_named.observation.layer_id == observed.layer_id
        && current_named.observation.enabled == observed.enabled
        && current_named.observation.sense.senses_click() == observed.senses_click
        && current_named.classification == observed.classification
        && current_named.panorama_pose_present == observed.panorama_pose_present
        && current_named.video_zoom_present == observed.video_zoom_present;
    if !receipt_matches {
        return Err("native_top_panorama observation changed before click preparation".into());
    }
    Ok(target.clone())
}

const BUTTON_WIRE_REQUEST_MAGIC: u32 = 0x4256_494d;
const BUTTON_WIRE_REPLY_MAGIC: u32 = 0x5256_494d;
const BUTTON_WIRE_VERSION: u16 = 2;
const BUTTON_WIRE_REQUEST_LENGTH: usize = 176;
const BUTTON_WIRE_REPLY_LENGTH: usize = 48;

#[derive(Clone)]
struct ButtonWireGesture {
    session: [u8; 16],
    gesture_id: u64,
    deadline_tick: u64,
    app_process_id: u32,
    app_creation_identity: u64,
    parent_hwnd: u64,
    input_hwnd: u64,
    screen_x: i32,
    screen_y: i32,
    down_tag: u64,
    up_tag: u64,
    source_epoch: u64,
    placement_generation: u64,
    host_incarnation: u64,
    backend_token: u64,
}

struct ButtonPipeClient {
    file: std::fs::File,
    gesture: ButtonWireGesture,
}

impl ButtonPipeClient {
    fn connect(
        prepared: &NativeUiSmokePreparedButtonClick,
        down_tag: usize,
        up_tag: usize,
        deadline: Instant,
    ) -> Result<Self, String> {
        let pipe_name = std::env::var("MIV_UI_SMOKE_BUTTON_PIPE")
            .map_err(|_| "native button helper pipe environment is missing".to_string())?;
        if pipe_name.is_empty()
            || pipe_name.len() > 160
            || pipe_name.contains('\\')
            || pipe_name.contains('/')
        {
            return Err("native button helper pipe name is invalid".into());
        }
        let session = parse_guid_for_dotnet(
            &std::env::var("MIV_UI_SMOKE_BUTTON_SESSION")
                .map_err(|_| "native button helper session environment is missing".to_string())?,
        )?;
        let expected_server_pid = std::env::var("MIV_UI_SMOKE_BUTTON_SERVER_PID")
            .map_err(|_| "native button helper server PID environment is missing".to_string())?
            .parse::<u32>()
            .map_err(|_| "native button helper server PID is invalid".to_string())?;
        if expected_server_pid == 0 {
            return Err("native button helper server PID is zero".into());
        }
        let path = format!(r"\\.\pipe\{pipe_name}");
        let file = loop {
            match OpenOptions::new().read(true).write(true).open(&path) {
                Ok(file) => break file,
                Err(error) if Instant::now() < deadline => {
                    let _ = error;
                    std::thread::sleep(TARGET_WAIT_POLL);
                }
                Err(error) => {
                    return Err(format!(
                        "could not connect to native button helper: {error}"
                    ));
                }
            }
        };
        let mut actual_server_pid = 0_u32;
        unsafe {
            GetNamedPipeServerProcessId(HANDLE(file.as_raw_handle()), &mut actual_server_pid)
        }
        .map_err(|error| format!("could not authenticate native button helper PID: {error}"))?;
        if actual_server_pid != expected_server_pid {
            return Err(format!(
                "native button helper PID mismatch: expected {expected_server_pid}, got {actual_server_pid}"
            ));
        }
        let mut screen = prepared.target.client_point;
        let _dpi = ThreadDpiContext::enter()?;
        if !unsafe {
            ClientToScreen(
                hwnd_from_value(prepared.target.render.presenter_hwnd),
                &mut screen,
            )
            .as_bool()
        } {
            return Err("ClientToScreen failed for native button target".into());
        }
        let gesture_id = NEXT_GESTURE_ID.fetch_add(1, Ordering::Relaxed);
        if gesture_id == 0 {
            return Err("native button gesture id space is exhausted".into());
        }
        let now_tick = unsafe { GetTickCount64() };
        let remaining_ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(u64::MAX as u128) as u64;
        let deadline_tick = now_tick.saturating_add(remaining_ms.max(1));
        Ok(Self {
            file,
            gesture: ButtonWireGesture {
                session,
                gesture_id,
                deadline_tick,
                app_process_id: unsafe { GetCurrentProcessId() },
                app_creation_identity: current_process_creation_identity()?,
                parent_hwnd: prepared.target.host.owner_hwnd,
                input_hwnd: prepared.target.render.presenter_hwnd,
                screen_x: screen.x,
                screen_y: screen.y,
                down_tag: down_tag as u64,
                up_tag: up_tag as u64,
                source_epoch: prepared.target.render.actual_source_epoch,
                placement_generation: prepared.target.render.generation,
                host_incarnation: prepared.host_incarnation,
                backend_token: prepared.backend_token,
            },
        })
    }

    fn transact(
        &mut self,
        kind: u16,
        step: u32,
        flags: u32,
        delivery: Option<NativeUiSmokeButtonDelivery>,
        terminal: bool,
    ) -> Result<(), String> {
        let payload = encode_button_request(&self.gesture, kind, step, flags, delivery);
        {
            let __log_arg_0 = &(unsafe { GetTickCount64() });
            crate::log!(
                "[native-smoke] helper_request tick_ms={} kind={kind} step={step} gesture={} down=0x{:x} up=0x{:x} input=0x{:x} parent=0x{:x} screen=({},{}) deadline_tick={}",
                __log_arg_0,
                self.gesture.gesture_id,
                self.gesture.down_tag,
                self.gesture.up_tag,
                self.gesture.input_hwnd,
                self.gesture.parent_hwnd,
                self.gesture.screen_x,
                self.gesture.screen_y,
                self.gesture.deadline_tick,
            )
        };
        write_button_frame(&mut self.file, &payload)?;
        loop {
            let reply = read_button_reply(&mut self.file)?;
            {
                let __log_arg_0 = &(unsafe { GetTickCount64() });
                crate::log!(
                    "[native-smoke] helper_reply tick_ms={} kind={} step={} gesture={} phase={} detail={}",
                    __log_arg_0,
                    reply.kind,
                    reply.step,
                    reply.gesture_id,
                    reply.phase,
                    reply.detail,
                )
            };
            if reply.session != self.gesture.session
                || reply.gesture_id != self.gesture.gesture_id
                || reply.step != step
            {
                return Err("native button helper reply identity did not match the request".into());
            }
            match reply.kind {
                1 if !terminal => return Ok(()),
                1 if terminal => continue,
                2 if terminal => return Ok(()),
                2 => {
                    return Err("native button helper terminated before the final receipt".into());
                }
                3 | 4 => {
                    return Err(format!(
                        "native button helper rejected step {step} (kind={}, phase={}, detail={})",
                        reply.kind, reply.phase, reply.detail
                    ));
                }
                _ => return Err("native button helper reply kind was invalid".into()),
            }
        }
    }
}

struct ButtonWireReply {
    kind: u16,
    session: [u8; 16],
    gesture_id: u64,
    step: u32,
    phase: u32,
    detail: u32,
}

pub(crate) fn click_prepared_native_top_panorama(
    prepared: NativeUiSmokePreparedButtonClick,
    deadline: Instant,
    mut validate_owner_and_interrupt: impl FnMut() -> Result<(), String>,
) -> Result<NativeUiSmokeTopPanoramaClickReceipt, String> {
    validate_disposable_runtime()?;
    validate_prepared_button_target(broker(), &prepared)?;
    validate_os_target(&prepared.target)?;
    validate_owner_for_phase(
        &mut validate_owner_and_interrupt,
        "button_before_pipe_connect",
    )?;
    let down_token = allocate_step_token_in(&NEXT_STEP_TOKEN_SERIAL)?;
    let up_token = allocate_step_token_in(&NEXT_STEP_TOKEN_SERIAL)?;
    let mut pipe = ButtonPipeClient::connect(&prepared, down_token, up_token, deadline)?;
    let gesture_id = pipe.gesture.gesture_id;

    let down = run_external_button_step(
        &prepared,
        PendingStepKind::ButtonDown { gesture_id },
        down_token,
        false,
        deadline,
        &mut validate_owner_and_interrupt,
        || pipe.transact(1, 1, 0, None, false),
    )?;
    pipe.transact(2, 2, 3, Some(down.0), false)?;

    let up = run_external_button_step(
        &prepared,
        PendingStepKind::ButtonUp { gesture_id },
        up_token,
        true,
        deadline,
        &mut validate_owner_and_interrupt,
        || pipe.transact(3, 3, 0, None, false),
    )?;
    pipe.transact(4, 4, 3, Some(up.0), true)?;
    let effect = up
        .1
        .ok_or_else(|| "native button App tail was absent after receipt completion".to_string())?;
    Ok(NativeUiSmokeTopPanoramaClickReceipt {
        gesture_id,
        down: down.0,
        up: up.0,
        app_video_zoom_scale: effect
            .video_zoom_scale
            .ok_or_else(|| "native button App tail did not contain zoom state".to_string())?,
        app_panorama_active: effect.panorama_active,
        pointer_released: up.2,
        drag_latches_released: up.3,
    })
}

fn run_external_button_step(
    prepared: &NativeUiSmokePreparedButtonClick,
    kind: PendingStepKind,
    token: usize,
    require_app_tail: bool,
    deadline: Instant,
    validate_owner_and_interrupt: &mut impl FnMut() -> Result<(), String>,
    request_input: impl FnOnce() -> Result<(), String>,
) -> Result<
    (
        NativeUiSmokeButtonDelivery,
        Option<NativeUiSmokeAppEffect>,
        bool,
        bool,
    ),
    String,
> {
    require_unexpired_deadline(deadline, "starting native button step")?;
    validate_owner_for_phase(validate_owner_and_interrupt, "button_before_step")?;
    validate_prepared_button_target(broker(), prepared)?;
    validate_os_target(&prepared.target)?;
    ACTIVE_STEP_TOKEN
        .compare_exchange(0, token, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "another native mouse diagnostic step is already active".to_string())?;
    let _active = ActiveStepToken(token);
    begin_wndproc_trace(token);
    {
        let mut state = lock_broker_state(broker())?;
        if state.pending.is_some() {
            return Err("another native mouse diagnostic receipt is pending".into());
        }
        if !prepared
            .target
            .still_matches(&state, PreparedTargetValidationPhase::BeforeInput)
            || !prepared_button_target_is_unique(&state, prepared)?
        {
            return Err("native button target changed before helper input".into());
        }
        state.pending = Some(PendingStep {
            token,
            target: prepared.target.clone(),
            pump_actual_point: None,
            render_actual_point: None,
            coordinate_tolerance: prepared.coordinate_tolerance,
            kind,
            wndproc_state_confirmed: false,
            button_dispatch_claimed: false,
            metadata: None,
            app_tail: None,
            pointer_released: false,
            drag_latches_released: false,
            failure: None,
        });
    }
    run_pending_step(broker(), token, || {
        validate_owner_for_phase(
            validate_owner_and_interrupt,
            "button_immediately_before_helper_request",
        )?;
        validate_prepared_button_target(broker(), prepared)?;
        validate_os_target(&prepared.target)?;
        request_input()?;
        wait_for_button_receipts(
            broker(),
            token,
            prepared,
            require_app_tail,
            deadline,
            validate_owner_and_interrupt,
        )
        .map_err(|error| receipt_wait_failure(broker(), token, error))
    })
}

fn wait_for_button_receipts(
    broker: &Broker,
    token: usize,
    prepared: &NativeUiSmokePreparedButtonClick,
    require_app_tail: bool,
    deadline: Instant,
    validate_owner_and_interrupt: &mut impl FnMut() -> Result<(), String>,
) -> Result<
    (
        NativeUiSmokeButtonDelivery,
        Option<NativeUiSmokeAppEffect>,
        bool,
        bool,
    ),
    String,
> {
    loop {
        let complete = {
            let state = lock_broker_state(broker)?;
            completed_button_delivery(&state, token, prepared, require_app_tail)?
        };
        validate_owner_for_phase(validate_owner_and_interrupt, "button_receipt_wait")?;
        if let Some(receipt) = complete {
            require_unexpired_deadline(deadline, "returning native button receipts")?;
            validate_os_target(&prepared.target)?;
            validate_prepared_button_target(broker, prepared)?;
            return Ok(receipt);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err("native button WndProc/pump/render/App receipt deadline expired".into());
        }
        let wait = TARGET_WAIT_POLL.min(deadline.saturating_duration_since(now));
        let state = lock_broker_state(broker)?;
        match broker.changed.wait_timeout(state, wait) {
            Ok((state, _)) => drop(state),
            Err(_) => {
                broker.faulted.store(true, Ordering::Release);
                return Err("native mouse diagnostic broker state is poisoned".into());
            }
        }
    }
}

fn current_process_creation_identity() -> Result<u64, String> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    }
    .map_err(|error| format!("GetProcessTimes failed for native button client: {error}"))?;
    let value = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
    (value != 0)
        .then_some(value)
        .ok_or_else(|| "native button client process creation identity is zero".to_string())
}

fn parse_guid_for_dotnet(value: &str) -> Result<[u8; 16], String> {
    let bytes = value.as_bytes();
    if bytes.len() != 36
        || ![8, 13, 18, 23]
            .into_iter()
            .all(|index| bytes[index] == b'-')
    {
        return Err("native button helper session GUID is invalid".into());
    }
    let mut canonical = [0_u8; 16];
    let mut high = None;
    let mut output = 0;
    for (index, byte) in bytes.iter().copied().enumerate() {
        if [8, 13, 18, 23].contains(&index) {
            continue;
        }
        let nibble = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => return Err("native button helper session GUID is invalid".into()),
        };
        if let Some(first) = high.take() {
            canonical[output] = (first << 4) | nibble;
            output += 1;
        } else {
            high = Some(nibble);
        }
    }
    if output != 16 || high.is_some() {
        return Err("native button helper session GUID is invalid".into());
    }
    canonical[0..4].reverse();
    canonical[4..6].reverse();
    canonical[6..8].reverse();
    Ok(canonical)
}

fn encode_button_request(
    gesture: &ButtonWireGesture,
    kind: u16,
    step: u32,
    flags: u32,
    delivery: Option<NativeUiSmokeButtonDelivery>,
) -> [u8; BUTTON_WIRE_REQUEST_LENGTH] {
    let mut bytes = Vec::with_capacity(BUTTON_WIRE_REQUEST_LENGTH);
    push_u32(&mut bytes, BUTTON_WIRE_REQUEST_MAGIC);
    push_u16(&mut bytes, BUTTON_WIRE_VERSION);
    push_u16(&mut bytes, kind);
    bytes.extend_from_slice(&gesture.session);
    push_u64(&mut bytes, gesture.gesture_id);
    push_u32(&mut bytes, step);
    push_u32(&mut bytes, flags);
    push_u64(&mut bytes, gesture.deadline_tick);
    push_u32(&mut bytes, gesture.app_process_id);
    push_u32(&mut bytes, 0);
    push_u64(&mut bytes, gesture.app_creation_identity);
    push_u64(&mut bytes, gesture.parent_hwnd);
    push_u64(&mut bytes, gesture.input_hwnd);
    push_i32(&mut bytes, gesture.screen_x);
    push_i32(&mut bytes, gesture.screen_y);
    push_u64(&mut bytes, gesture.down_tag);
    push_u64(&mut bytes, gesture.up_tag);
    push_u64(&mut bytes, gesture.source_epoch);
    push_u64(&mut bytes, gesture.placement_generation);
    push_u64(&mut bytes, gesture.host_incarnation);
    push_u64(&mut bytes, gesture.backend_token);
    let delivery = delivery.unwrap_or(NativeUiSmokeButtonDelivery {
        token: 0,
        receiver_hwnd: 0,
        receiver_process_id: 0,
        receiver_thread_id: 0,
        actual_client_x: 0,
        actual_client_y: 0,
        actual_screen_x: 0,
        actual_screen_y: 0,
    });
    push_u64(&mut bytes, delivery.token);
    push_u64(&mut bytes, delivery.receiver_hwnd);
    push_u32(&mut bytes, delivery.receiver_process_id);
    push_u32(&mut bytes, delivery.receiver_thread_id);
    push_i32(&mut bytes, delivery.actual_client_x);
    push_i32(&mut bytes, delivery.actual_client_y);
    push_i32(&mut bytes, delivery.actual_screen_x);
    push_i32(&mut bytes, delivery.actual_screen_y);
    bytes.try_into().expect("button wire request length")
}

fn write_button_frame(file: &mut std::fs::File, payload: &[u8]) -> Result<(), String> {
    file.write_all(&(payload.len() as u32).to_le_bytes())
        .and_then(|_| file.write_all(payload))
        .and_then(|_| file.flush())
        .map_err(|error| format!("native button helper request write failed: {error}"))
}

fn read_button_reply(file: &mut std::fs::File) -> Result<ButtonWireReply, String> {
    let mut length = [0_u8; 4];
    file.read_exact(&mut length)
        .map_err(|error| format!("native button helper reply frame failed: {error}"))?;
    if u32::from_le_bytes(length) as usize != BUTTON_WIRE_REPLY_LENGTH {
        return Err("native button helper reply length was invalid".into());
    }
    let mut payload = [0_u8; BUTTON_WIRE_REPLY_LENGTH];
    file.read_exact(&mut payload)
        .map_err(|error| format!("native button helper reply failed: {error}"))?;
    let mut at = 0;
    let magic = take_u32(&payload, &mut at);
    let version = take_u16(&payload, &mut at);
    let kind = take_u16(&payload, &mut at);
    let mut session = [0_u8; 16];
    session.copy_from_slice(&payload[at..at + 16]);
    at += 16;
    let gesture_id = take_u64(&payload, &mut at);
    let step = take_u32(&payload, &mut at);
    let phase = take_u32(&payload, &mut at);
    let detail = take_u32(&payload, &mut at);
    let reserved = take_u32(&payload, &mut at);
    if magic != BUTTON_WIRE_REPLY_MAGIC
        || version != BUTTON_WIRE_VERSION
        || !matches!(kind, 1..=4)
        || reserved != 0
        || at != BUTTON_WIRE_REPLY_LENGTH
    {
        return Err("native button helper reply payload was invalid".into());
    }
    Ok(ButtonWireReply {
        kind,
        session,
        gesture_id,
        step,
        phase,
        detail,
    })
}

fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}
fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}
fn push_i32(bytes: &mut Vec<u8>, value: i32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}
fn push_u64(bytes: &mut Vec<u8>, value: u64) {
    bytes.extend_from_slice(&value.to_le_bytes());
}
fn take_u16(bytes: &[u8], at: &mut usize) -> u16 {
    let value = u16::from_le_bytes(bytes[*at..*at + 2].try_into().unwrap());
    *at += 2;
    value
}
fn take_u32(bytes: &[u8], at: &mut usize) -> u32 {
    let value = u32::from_le_bytes(bytes[*at..*at + 4].try_into().unwrap());
    *at += 4;
    value
}
fn take_u64(bytes: &[u8], at: &mut usize) -> u64 {
    let value = u64::from_le_bytes(bytes[*at..*at + 8].try_into().unwrap());
    *at += 8;
    value
}

fn require_unexpired_deadline(deadline: Instant, phase: &str) -> Result<(), String> {
    if Instant::now() >= deadline {
        Err(format!("native mouse deadline expired while {phase}"))
    } else {
        Ok(())
    }
}

fn validate_owner_for_phase(
    validate_owner_and_interrupt: &mut impl FnMut() -> Result<(), String>,
    phase: &str,
) -> Result<(), String> {
    validate_owner_and_interrupt()
        .map_err(|error| format!("{error}; owner_validation_phase={phase}"))
}

fn run_pending_step<T>(
    broker: &Broker,
    token: usize,
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let result = operation().map_err(|error| {
        format!(
            "{error}; wndproc_trace={}",
            format_wndproc_trace(
                snapshot_wndproc_trace(token),
                WNDPROC_TRACE_UNAVAILABLE_TOTAL.load(Ordering::Relaxed),
            )
        )
    });
    match lock_broker_state(broker) {
        Ok(mut state) => {
            if state
                .pending
                .as_ref()
                .is_some_and(|step| step.token == token)
            {
                state.pending = None;
            }
        }
        Err(error) => {
            if result.is_ok() {
                return Err(error);
            }
        }
    }
    broker.changed.notify_all();
    result
}

fn wait_for_target(
    broker: &Broker,
    owner_hwnd: u64,
    normalized: [f32; 2],
    kind: PreparedTargetKind,
    deadline: Instant,
    validate_owner_and_interrupt: &mut impl FnMut() -> Result<(), String>,
) -> Result<PreparedTarget, String> {
    let mut scan_count = 0_u64;
    let mut owner_validation_attempts = 0_u64;
    let mut owner_validation_completed = 0_u64;
    loop {
        let (candidate, candidate_count) = {
            let state = lock_broker_state(broker)?;
            let candidate_result = match kind {
                PreparedTargetKind::Canvas => coherent_targets(&state, owner_hwnd, normalized),
                PreparedTargetKind::TopHoverActivation => {
                    coherent_top_hover_targets(&state, owner_hwnd)
                }
                PreparedTargetKind::NamedTopPanoramaMove | PreparedTargetKind::NamedTopPanorama => {
                    return Err("named native controls are prepared from an observed token".into());
                }
            };
            let mut candidates = candidate_result.map_err(|error| {
                format!(
                    "{error}; phase=coherent_target_scan; scan_count={}; last_scan_candidate_count=unknown; owner_validation_attempts={owner_validation_attempts}; owner_validation_completed={owner_validation_completed}; failure_snapshot_current={}",
                    scan_count.saturating_add(1),
                    target_wait_diagnostic_from_state(&state, owner_hwnd, normalized)
                )
            })?;
            scan_count = scan_count.saturating_add(1);
            match candidates.len() {
                0 => (None, 0),
                1 => {
                    let candidate = candidates.remove(0);
                    (
                        candidate.ready_for_initial_prepare().then_some(candidate),
                        1,
                    )
                }
                count => {
                    return Err(format!(
                        "native mouse target is ambiguous: {count} live presenters use owner 0x{owner_hwnd:x}; phase=coherent_target_scan; scan_count={scan_count}; last_scan_candidate_count={count}; owner_validation_attempts={owner_validation_attempts}; owner_validation_completed={owner_validation_completed}; failure_snapshot_current={}",
                        target_wait_diagnostic_from_state(&state, owner_hwnd, normalized)
                    ));
                }
            }
        };
        owner_validation_attempts = owner_validation_attempts.saturating_add(1);
        if let Err(error) = validate_owner_and_interrupt() {
            return Err(target_wait_failure(
                broker,
                owner_hwnd,
                normalized,
                "after_candidate_scan",
                scan_count,
                candidate_count,
                owner_validation_attempts,
                owner_validation_completed,
                error,
            ));
        }
        owner_validation_completed = owner_validation_completed.saturating_add(1);
        if let Err(error) =
            require_unexpired_deadline(deadline, "waiting for the native mouse target")
        {
            return Err(target_wait_failure(
                broker,
                owner_hwnd,
                normalized,
                "after_owner_validation",
                scan_count,
                candidate_count,
                owner_validation_attempts,
                owner_validation_completed,
                error,
            ));
        }
        if let Some(candidate) = candidate {
            return Ok(candidate);
        }
        let now = Instant::now();
        let wait = TARGET_WAIT_POLL.min(deadline.saturating_duration_since(now));
        let state = lock_broker_state(broker)?;
        let waited = broker.changed.wait_timeout(state, wait);
        match waited {
            Ok((state, _)) => drop(state),
            Err(_) => {
                broker.faulted.store(true, Ordering::Release);
                return Err("native mouse diagnostic broker state is poisoned".into());
            }
        }
        owner_validation_attempts = owner_validation_attempts.saturating_add(1);
        if let Err(error) = validate_owner_and_interrupt() {
            return Err(target_wait_failure(
                broker,
                owner_hwnd,
                normalized,
                "after_broker_wait",
                scan_count,
                candidate_count,
                owner_validation_attempts,
                owner_validation_completed,
                error,
            ));
        }
        owner_validation_completed = owner_validation_completed.saturating_add(1);
    }
}

fn target_wait_failure(
    broker: &Broker,
    owner_hwnd: u64,
    normalized: [f32; 2],
    phase: &str,
    scan_count: u64,
    last_candidate_count: usize,
    owner_validation_attempts: u64,
    owner_validation_completed: u64,
    error: String,
) -> String {
    match lock_broker_state(broker) {
        Ok(state) => format!(
            "{error}; phase={phase}; scan_count={scan_count}; last_scan_candidate_count={last_candidate_count}; owner_validation_attempts={owner_validation_attempts}; owner_validation_completed={owner_validation_completed}; failure_snapshot_current={}",
            target_wait_diagnostic_from_state(&state, owner_hwnd, normalized)
        ),
        Err(diagnostic_error) => format!(
            "{error}; phase={phase}; scan_count={scan_count}; last_scan_candidate_count={last_candidate_count}; owner_validation_attempts={owner_validation_attempts}; owner_validation_completed={owner_validation_completed}; failure_snapshot_current=unavailable({diagnostic_error})"
        ),
    }
}

struct TargetPairEvaluation {
    host_owner: bool,
    host_placement: bool,
    presenter_only: bool,
    output: bool,
    generation: bool,
    placement: bool,
    owner: bool,
    presenter_hwnd: bool,
    presenter_generation: bool,
    requested: RequestedSourceState,
    source: Option<bool>,
    geometry: Option<bool>,
    point: Option<bool>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RequestedSourceState {
    NotEvaluated,
    Expired,
    Value(u64),
}

impl std::fmt::Display for RequestedSourceState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotEvaluated => formatter.write_str("not_evaluated"),
            Self::Expired => formatter.write_str("expired"),
            Self::Value(value) => write!(formatter, "value({value})"),
        }
    }
}

impl TargetPairEvaluation {
    fn host_eligible(&self) -> bool {
        self.host_owner && self.host_placement && self.presenter_only
    }

    fn render_matches_host(&self) -> bool {
        self.output
            && self.generation
            && self.placement
            && self.owner
            && self.presenter_hwnd
            && self.presenter_generation
    }

    fn matches_before_point(&self) -> bool {
        self.host_eligible()
            && self.render_matches_host()
            && self.source == Some(true)
            && self.geometry == Some(true)
    }

    fn coherent(&self) -> bool {
        self.matches_before_point() && self.point == Some(true)
    }
}

fn evaluate_target_pair(
    host: &HostSnapshot,
    render: &RenderSnapshot,
    owner_hwnd: u64,
    normalized: [f32; 2],
) -> TargetPairEvaluation {
    let presenter = host.windows.presenter();
    let mut evaluation = TargetPairEvaluation {
        host_owner: host.owner_hwnd == owner_hwnd,
        host_placement: host.placement == NativeVideoPlacement::DetachedViewerChild,
        presenter_only: host.windows.presenter_only(),
        output: render.publisher.output == host.publisher.output,
        generation: render.generation == host.epoch,
        placement: render.placement == host.placement,
        owner: render.owner_hwnd == host.owner_hwnd,
        presenter_hwnd: render.presenter_hwnd == presenter.hwnd,
        presenter_generation: presenter.generation == host.epoch,
        requested: RequestedSourceState::NotEvaluated,
        source: None,
        geometry: None,
        point: None,
    };
    if evaluation.host_eligible() && evaluation.render_matches_host() {
        let requested = render
            .requested_source_epoch
            .upgrade()
            .map(|value| value.load(Ordering::Acquire));
        let geometry = render.geometry.valid() && render.inventory.owner_is_live();
        evaluation.requested =
            requested.map_or(RequestedSourceState::Expired, RequestedSourceState::Value);
        evaluation.source = Some(requested == Some(render.actual_source_epoch));
        evaluation.geometry = Some(geometry);
        evaluation.point = Some(geometry && render.geometry.client_point(normalized).is_ok());
    }
    evaluation
}

fn target_wait_diagnostic_from_state(
    state: &BrokerState,
    owner_hwnd: u64,
    normalized: [f32; 2],
) -> String {
    let mut hosts: Vec<_> = state
        .hosts
        .values()
        .filter(|host| host.owner_hwnd == owner_hwnd)
        .take(TARGET_DIAGNOSTIC_RECORD_LIMIT)
        .collect();
    if hosts.len() < TARGET_DIAGNOSTIC_RECORD_LIMIT {
        for host in state.hosts.values() {
            if hosts.len() >= TARGET_DIAGNOSTIC_RECORD_LIMIT {
                break;
            }
            if !hosts
                .iter()
                .any(|sampled| sampled.publisher == host.publisher)
            {
                hosts.push(host);
            }
        }
    }
    let mut renders: Vec<_> = state
        .renders
        .values()
        .filter(|render| render.owner_hwnd == owner_hwnd)
        .take(TARGET_DIAGNOSTIC_RECORD_LIMIT)
        .collect();
    if renders.len() < TARGET_DIAGNOSTIC_RECORD_LIMIT {
        for render in state.renders.values() {
            if renders.len() >= TARGET_DIAGNOSTIC_RECORD_LIMIT {
                break;
            }
            if !renders
                .iter()
                .any(|sampled| sampled.publisher == render.publisher)
            {
                renders.push(render);
            }
        }
    }

    let pair_space = state.hosts.len().saturating_mul(state.renders.len());
    let mut pair_details = Vec::new();
    for host in &hosts {
        for render in &renders {
            if pair_details.len() >= TARGET_DIAGNOSTIC_PAIR_LIMIT {
                break;
            }
            let evaluation = evaluate_target_pair(host, render, owner_hwnd, normalized);
            pair_details.push(format!(
                "pair[h={}:{},r={}:{}]={{host_owner={},host_placement={},presenter_only={},output={},generation={},placement={},owner={},presenter_hwnd={},presenter_generation={},requested_state={},actual={},source={:?},geometry={:?},point={:?},coherent={}}}",
                host.publisher.output.0,
                host.publisher.nonce,
                render.publisher.output.0,
                render.publisher.nonce,
                evaluation.host_owner,
                evaluation.host_placement,
                evaluation.presenter_only,
                evaluation.output,
                evaluation.generation,
                evaluation.placement,
                evaluation.owner,
                evaluation.presenter_hwnd,
                evaluation.presenter_generation,
                evaluation.requested,
                render.actual_source_epoch,
                evaluation.source,
                evaluation.geometry,
                evaluation.point,
                evaluation.coherent(),
            ));
        }
    }

    let mut diagnostic = format!(
        "target_snapshot={{owner=0x{owner_hwnd:x},normalized=({:.3},{:.3}),hosts={},renders={},pair_space={pair_space},pairs_sampled={}",
        normalized[0],
        normalized[1],
        state.hosts.len(),
        state.renders.len(),
        pair_details.len(),
    );
    for (index, host) in hosts
        .iter()
        .take(TARGET_DIAGNOSTIC_RECORD_LIMIT)
        .enumerate()
    {
        let presenter = host.windows.presenter();
        let _ = write!(
            diagnostic,
            ",host[{index}]={{output={},nonce={},request={},epoch={},placement={},owner=0x{:x},presenter=0x{:x},presenter_generation={},presenter_only={}}}",
            host.publisher.output.0,
            host.publisher.nonce,
            host.request,
            host.epoch,
            host.placement.label(),
            host.owner_hwnd,
            presenter.hwnd,
            presenter.generation,
            host.windows.presenter_only(),
        );
    }
    for (index, render) in renders
        .iter()
        .take(TARGET_DIAGNOSTIC_RECORD_LIMIT)
        .enumerate()
    {
        let requested = render
            .requested_source_epoch
            .upgrade()
            .map(|value| value.load(Ordering::Acquire));
        let _ = write!(
            diagnostic,
            ",render[{index}]={{output={},nonce={},actual={},requested_state={},generation={},placement={},owner=0x{:x},presenter=0x{:x},geometry_version={},region=({:.1},{:.1},{:.1},{:.1}),ppp={:.3},client={}x{},geometry_valid={}}}",
            render.publisher.output.0,
            render.publisher.nonce,
            render.actual_source_epoch,
            requested.map_or_else(|| "expired".to_string(), |value| format!("value({value})")),
            render.generation,
            render.placement.label(),
            render.owner_hwnd,
            render.presenter_hwnd,
            render.geometry_version,
            render.geometry.region.origin_points[0],
            render.geometry.region.origin_points[1],
            render.geometry.region.size_points[0],
            render.geometry.region.size_points[1],
            render.geometry.pixels_per_point,
            render.geometry.client_width,
            render.geometry.client_height,
            render.geometry.valid(),
        );
    }
    if state.hosts.len() > hosts.len() {
        let _ = write!(
            diagnostic,
            ",hosts_omitted={}",
            state.hosts.len() - hosts.len()
        );
    }
    if state.renders.len() > renders.len() {
        let _ = write!(
            diagnostic,
            ",renders_omitted={}",
            state.renders.len() - renders.len()
        );
    }
    for detail in &pair_details {
        diagnostic.push(',');
        diagnostic.push_str(detail);
    }
    if pair_space > pair_details.len() {
        let _ = write!(
            diagnostic,
            ",pairs_omitted={}",
            pair_space - pair_details.len()
        );
    }
    diagnostic.push('}');
    diagnostic
}

fn coherent_targets(
    state: &BrokerState,
    owner_hwnd: u64,
    normalized: [f32; 2],
) -> Result<Vec<PreparedTarget>, String> {
    let mut candidates = Vec::new();
    for host in state.hosts.values().filter(|host| {
        host.owner_hwnd == owner_hwnd
            && host.placement == NativeVideoPlacement::DetachedViewerChild
            && host.windows.presenter_only()
    }) {
        for render in state.renders.values() {
            let evaluation = evaluate_target_pair(host, render, owner_hwnd, normalized);
            if !evaluation.matches_before_point() {
                continue;
            }
            candidates.push(PreparedTarget {
                host: host.clone(),
                render: render.clone(),
                kind: PreparedTargetKind::Canvas,
                area: NativeUiSmokeTargetArea::new(
                    egui::Rect::from_min_size(
                        egui::pos2(
                            render.geometry.region.origin_points[0],
                            render.geometry.region.origin_points[1],
                        ),
                        egui::vec2(
                            render.geometry.region.size_points[0],
                            render.geometry.region.size_points[1],
                        ),
                    ),
                    render.geometry.pixels_per_point,
                    render.geometry.client_width,
                    render.geometry.client_height,
                ),
                client_point: render.geometry.client_point(normalized)?,
                named_token: None,
            });
        }
    }
    Ok(candidates)
}

fn coherent_top_hover_targets(
    state: &BrokerState,
    owner_hwnd: u64,
) -> Result<Vec<PreparedTarget>, String> {
    let normalized = [0.5, 0.5];
    let mut candidates = Vec::new();
    for host in state.hosts.values().filter(|host| {
        host.owner_hwnd == owner_hwnd
            && host.placement == NativeVideoPlacement::DetachedViewerChild
            && host.windows.presenter_only()
    }) {
        for render in state.renders.values() {
            let evaluation = evaluate_target_pair(host, render, owner_hwnd, normalized);
            if !evaluation.host_eligible() || !evaluation.render_matches_host() {
                continue;
            }
            let requested = render
                .requested_source_epoch
                .upgrade()
                .map(|value| value.load(Ordering::Acquire));
            if requested != Some(render.actual_source_epoch) || !render.inventory.owner_is_live() {
                continue;
            }
            let Some(area) = render.inventory.top_hover_activation else {
                continue;
            };
            candidates.push(PreparedTarget {
                host: host.clone(),
                render: render.clone(),
                kind: PreparedTargetKind::TopHoverActivation,
                area,
                client_point: area.client_point(normalized)?,
                named_token: None,
            });
        }
    }
    Ok(candidates)
}

fn coherent_named_top_panorama_targets(
    state: &BrokerState,
    owner_hwnd: u64,
    named_token: u64,
) -> Result<Vec<PreparedTarget>, String> {
    let normalized = [0.5, 0.5];
    let mut candidates = Vec::new();
    for host in state.hosts.values().filter(|host| {
        host.owner_hwnd == owner_hwnd
            && host.placement == NativeVideoPlacement::DetachedViewerChild
            && host.windows.presenter_only()
    }) {
        for render in state.renders.values() {
            let evaluation = evaluate_target_pair(host, render, owner_hwnd, normalized);
            if !evaluation.host_eligible() || !evaluation.render_matches_host() {
                continue;
            }
            let requested = render
                .requested_source_epoch
                .upgrade()
                .map(|value| value.load(Ordering::Acquire));
            if requested != Some(render.actual_source_epoch) || !render.inventory.owner_is_live() {
                continue;
            }
            let Some(named) = render.inventory.native_top_panorama.as_ref() else {
                continue;
            };
            if named.token != Some(named_token)
                || !named.observation.enabled
                || !named.observation.sense.senses_click()
                || named.classification != NativeUiSmokePanoramaClassification::NonPanorama
                || named.panorama_pose_present
                || named.video_zoom_present
            {
                continue;
            }
            candidates.push(PreparedTarget {
                host: host.clone(),
                render: render.clone(),
                kind: PreparedTargetKind::NamedTopPanorama,
                area: named.area,
                client_point: named.area.client_point(normalized)?,
                named_token: Some(named_token),
            });
        }
    }
    Ok(candidates)
}

fn validate_prepared_target(
    broker: &Broker,
    prepared: &NativeUiSmokePreparedMove,
    phase: PreparedTargetValidationPhase,
) -> Result<(), String> {
    let state = lock_broker_state(broker)?;
    if !prepared.target.still_matches(&state, phase)
        || !prepared_target_is_unique(&state, prepared)?
    {
        return Err("native mouse prepared target is no longer the unique current target".into());
    }
    Ok(())
}

fn prepared_target_is_unique(
    state: &BrokerState,
    prepared: &NativeUiSmokePreparedMove,
) -> Result<bool, String> {
    let candidates = match prepared.target.kind {
        PreparedTargetKind::Canvas => {
            coherent_targets(state, prepared.target.host.owner_hwnd, prepared.normalized)?
        }
        PreparedTargetKind::TopHoverActivation => {
            coherent_top_hover_targets(state, prepared.target.host.owner_hwnd)?
        }
        PreparedTargetKind::NamedTopPanoramaMove | PreparedTargetKind::NamedTopPanorama => {
            coherent_named_top_panorama_targets(
                state,
                prepared.target.host.owner_hwnd,
                prepared
                    .target
                    .named_token
                    .ok_or_else(|| "named native target has no token".to_string())?,
            )?
        }
    };
    Ok(matches!(candidates.as_slice(), [candidate]
        if candidate.host.publisher == prepared.target.host.publisher
            && candidate.render.publisher == prepared.target.render.publisher))
}

fn prepared_button_target_is_unique(
    state: &BrokerState,
    prepared: &NativeUiSmokePreparedButtonClick,
) -> Result<bool, String> {
    named_target_is_unique(state, &prepared.target)
}

fn named_target_is_unique(state: &BrokerState, target: &PreparedTarget) -> Result<bool, String> {
    let token = target
        .named_token
        .ok_or_else(|| "named native target has no token".to_string())?;
    let candidates = coherent_named_top_panorama_targets(state, target.host.owner_hwnd, token)?;
    Ok(matches!(candidates.as_slice(), [candidate]
        if candidate.host.publisher == target.host.publisher
            && candidate.render.publisher == target.render.publisher))
}

fn validate_prepared_button_target(
    broker: &Broker,
    prepared: &NativeUiSmokePreparedButtonClick,
) -> Result<(), String> {
    let state = lock_broker_state(broker)?;
    if !prepared
        .target
        .still_matches(&state, PreparedTargetValidationPhase::BeforeInput)
        || !prepared_button_target_is_unique(&state, prepared)?
    {
        return Err("native button prepared target is no longer the unique current target".into());
    }
    Ok(())
}

fn wait_for_receipts(
    broker: &Broker,
    token: usize,
    prepared: &NativeUiSmokePreparedMove,
    deadline: Instant,
    validate_owner_and_interrupt: &mut impl FnMut() -> Result<(), String>,
) -> Result<[i32; 2], String> {
    loop {
        let complete = {
            let state = lock_broker_state(broker)?;
            completed_actual_point(&state, token, prepared)?.is_some()
        };
        if let Err(error) = validate_owner_for_phase(
            validate_owner_and_interrupt,
            "receipt_wait_after_state_scan",
        ) {
            return Err(receipt_wait_failure(broker, token, error));
        }
        if complete {
            require_unexpired_deadline(deadline, "validating native mouse receipts")?;
            validate_os_target(&prepared.target)?;
            validate_prepared_target(
                broker,
                prepared,
                PreparedTargetValidationPhase::ReceiptCompletion,
            )?;
            if let Err(error) = validate_owner_for_phase(
                validate_owner_and_interrupt,
                "receipt_completion_after_target_validation",
            ) {
                return Err(receipt_wait_failure(broker, token, error));
            }
            let state = lock_broker_state(broker)?;
            let point = completed_actual_point(&state, token, prepared)?.ok_or_else(|| {
                "native mouse receipt completion was revoked during final validation".to_string()
            })?;
            drop(state);
            require_unexpired_deadline(deadline, "returning native mouse receipts")?;
            return Ok(point);
        }
        let now = Instant::now();
        if now >= deadline {
            let state = lock_broker_state(broker)?;
            let Some(step) = state.pending.as_ref() else {
                return Err("native mouse receipt state disappeared".into());
            };
            return Err(format!(
                "native mouse receipt timed out (WndProc token observed only where available; pump={}, render={})",
                step.pump_actual_point.is_some(),
                step.render_actual_point.is_some()
            ));
        }
        let wait = TARGET_WAIT_POLL.min(deadline.saturating_duration_since(now));
        let state = lock_broker_state(broker)?;
        let waited = broker.changed.wait_timeout(state, wait);
        match waited {
            Ok((state, _)) => drop(state),
            Err(_) => {
                broker.faulted.store(true, Ordering::Release);
                return Err("native mouse diagnostic broker state is poisoned".into());
            }
        }
    }
}

fn receipt_wait_failure(broker: &Broker, expected_token: usize, error: String) -> String {
    match lock_broker_state(broker) {
        Ok(state) => match state.pending.as_ref() {
            Some(step) => format!(
                "{error}; receipt_snapshot={{expected_token=0x{expected_token:x},pending_token=0x{:x},kind={:?},presenter=0x{:x},requested=({},{}),tolerance=({},{}),pump_actual={},render_actual={},wndproc_identity={:?},capture_confirmed={},failure={}}}",
                step.token,
                step.kind,
                step.target.render.presenter_hwnd,
                step.target.client_point.x,
                step.target.client_point.y,
                step.coordinate_tolerance[0],
                step.coordinate_tolerance[1],
                format_receipt_point(step.pump_actual_point),
                format_receipt_point(step.render_actual_point),
                step.metadata,
                step.wndproc_state_confirmed,
                step.failure
                    .as_deref()
                    .map(bounded_diagnostic_text)
                    .unwrap_or_else(|| "none".to_string()),
            ),
            None => format!(
                "{error}; receipt_snapshot={{expected_token=0x{expected_token:x},pending=none}}"
            ),
        },
        Err(diagnostic_error) => format!(
            "{error}; receipt_snapshot={{expected_token=0x{expected_token:x},unavailable={}}}",
            bounded_diagnostic_text(&diagnostic_error)
        ),
    }
}

fn format_receipt_point(point: Option<[i32; 2]>) -> String {
    point.map_or_else(
        || "none".to_string(),
        |point| format!("({},{})", point[0], point[1]),
    )
}

fn bounded_diagnostic_text(text: &str) -> String {
    const LIMIT: usize = 240;
    let mut chars = text.chars();
    let bounded: String = chars.by_ref().take(LIMIT).collect();
    if chars.next().is_some() {
        format!("{bounded}...")
    } else {
        bounded
    }
}

fn snapshot_wndproc_trace(expected_token: usize) -> WndProcTraceSnapshot {
    snapshot_wndproc_trace_in(wndproc_trace(), expected_token, || {
        ACTIVE_STEP_TOKEN.load(Ordering::Acquire)
    })
}

fn snapshot_wndproc_trace_in(
    trace: &Mutex<WndProcTraceState>,
    expected_token: usize,
    active_token: impl Fn() -> usize,
) -> WndProcTraceSnapshot {
    if active_token() != expected_token {
        return WndProcTraceSnapshot::Inactive;
    }
    let state = match trace.try_lock() {
        Ok(state) => state,
        Err(TryLockError::WouldBlock) => return WndProcTraceSnapshot::Busy,
        Err(TryLockError::Poisoned(_)) => return WndProcTraceSnapshot::Poisoned,
    };
    if state.owner_token != expected_token {
        return WndProcTraceSnapshot::OwnerMismatch {
            owner_token: state.owner_token,
        };
    }
    let snapshot = WndProcTraceSnapshot::Available {
        len: state.len,
        overflow: state.overflow,
        records: state.records,
    };
    if active_token() != expected_token {
        WndProcTraceSnapshot::Inactive
    } else {
        snapshot
    }
}

fn format_wndproc_trace(
    snapshot: WndProcTraceSnapshot,
    process_unavailable_total: usize,
) -> String {
    match snapshot {
        WndProcTraceSnapshot::Available {
            len,
            overflow,
            records,
        } => {
            let mut text = format!(
                "available,count={len},overflow={overflow},process_unavailable_total={process_unavailable_total},records=["
            );
            for (index, record) in records.into_iter().take(len).flatten().enumerate() {
                if index > 0 {
                    text.push('|');
                }
                let matched = record.match_active_token != 0
                    && record.match_extra_info == record.match_active_token;
                let _ = write!(
                    text,
                    "kind={},stage={},tick_ms={},entry_active=0x{:x},match_active=0x{:x},hwnd=0x{:x},point_or_lparam=({},{}),entry_extra=0x{:x},match_extra=0x{:x},matched={matched}",
                    wndproc_message_name(record.message),
                    record.stage,
                    record.tick_ms,
                    record.entry_active_token,
                    record.match_active_token,
                    record.receiver_hwnd,
                    record.event_x,
                    record.event_y,
                    record.entry_extra_info,
                    record.match_extra_info,
                );
            }
            text.push(']');
            text
        }
        WndProcTraceSnapshot::Inactive => format!(
            "unavailable(reason=active-token-changed,process_unavailable_total={process_unavailable_total})"
        ),
        WndProcTraceSnapshot::OwnerMismatch { owner_token } => {
            format!(
                "unavailable(reason=owner-mismatch,owner=0x{owner_token:x},process_unavailable_total={process_unavailable_total})"
            )
        }
        WndProcTraceSnapshot::Busy => format!(
            "unavailable(reason=busy,process_unavailable_total={process_unavailable_total})"
        ),
        WndProcTraceSnapshot::Poisoned => format!(
            "unavailable(reason=poisoned,process_unavailable_total={process_unavailable_total})"
        ),
    }
}

fn wndproc_message_name(message: u32) -> &'static str {
    match message {
        WM_MOUSEMOVE => "mouse_move",
        WM_LBUTTONDOWN => "left_down",
        WM_LBUTTONUP => "left_up",
        WM_LBUTTONDBLCLK => "left_double_click",
        WM_MOUSEACTIVATE => "mouse_activate",
        WM_CAPTURECHANGED => "capture_changed",
        WM_CANCELMODE => "cancel_mode",
        _ => "other",
    }
}

fn completed_actual_point(
    state: &BrokerState,
    token: usize,
    prepared: &NativeUiSmokePreparedMove,
) -> Result<Option<[i32; 2]>, String> {
    let Some(step) = state.pending.as_ref() else {
        return Err("native mouse receipt state disappeared".into());
    };
    if step.token != token {
        return Err("native mouse receipt token was replaced".into());
    }
    if let Some(failure) = step.failure.as_ref() {
        return Err(failure.clone());
    }
    let (Some(pump), Some(render)) = (step.pump_actual_point, step.render_actual_point) else {
        return Ok(None);
    };
    if pump != render {
        return Err("native mouse pump and render receipts disagree on actual point".into());
    }
    if !prepared
        .target
        .still_matches(state, PreparedTargetValidationPhase::ReceiptCompletion)
        || !prepared_target_is_unique(state, prepared)?
    {
        return Err("native mouse target changed while completing receipts".into());
    }
    Ok(Some(pump))
}

fn completed_button_delivery(
    state: &BrokerState,
    token: usize,
    prepared: &NativeUiSmokePreparedButtonClick,
    require_app_tail: bool,
) -> Result<
    Option<(
        NativeUiSmokeButtonDelivery,
        Option<NativeUiSmokeAppEffect>,
        bool,
        bool,
    )>,
    String,
> {
    let Some(step) = state.pending.as_ref() else {
        return Err("native button receipt state disappeared".into());
    };
    if step.token != token {
        return Err("native button receipt token was replaced".into());
    }
    if let Some(failure) = step.failure.as_ref() {
        return Err(failure.clone());
    }
    if !button_delivery_receipts_ready(step, require_app_tail) {
        return Ok(None);
    }
    let (Some(pump), Some(render), Some(metadata)) = (
        step.pump_actual_point,
        step.render_actual_point,
        step.metadata,
    ) else {
        return Ok(None);
    };
    debug_assert!(step.wndproc_state_confirmed && pump == render);
    if !prepared
        .target
        .still_matches(state, PreparedTargetValidationPhase::ReceiptCompletion)
        || !prepared_button_target_is_unique(state, prepared)?
    {
        return Err("native button target changed while completing receipts".into());
    }
    let mut screen = POINT {
        x: pump[0],
        y: pump[1],
    };
    let _dpi = ThreadDpiContext::enter()?;
    if !unsafe {
        ClientToScreen(
            hwnd_from_value(prepared.target.render.presenter_hwnd),
            &mut screen,
        )
        .as_bool()
    } {
        return Err("ClientToScreen failed while completing native button receipt".into());
    }
    Ok(Some((
        NativeUiSmokeButtonDelivery {
            token: token as u64,
            receiver_hwnd: metadata.receiver_hwnd,
            receiver_process_id: metadata.receiver_process_id,
            receiver_thread_id: metadata.receiver_thread_id,
            actual_client_x: pump[0],
            actual_client_y: pump[1],
            actual_screen_x: screen.x,
            actual_screen_y: screen.y,
        },
        step.app_tail,
        step.pointer_released,
        step.drag_latches_released,
    )))
}

fn button_delivery_receipts_ready(step: &PendingStep, require_app_tail: bool) -> bool {
    matches!(
        (
            step.pump_actual_point,
            step.render_actual_point,
            step.metadata,
        ),
        (Some(pump), Some(render), Some(_)) if step.wndproc_state_confirmed
            && pump == render
            && (!require_app_tail || step.app_tail.is_some())
    )
}

pub(crate) fn claim_presented_button_dispatch(
    metadata: NativeUiSmokeMessageMetadata,
) -> Option<NativeUiSmokeButtonDispatchMetadata> {
    claim_presented_button_dispatch_in(broker(), metadata)
}

fn claim_presented_button_dispatch_in(
    broker: &Broker,
    metadata: NativeUiSmokeMessageMetadata,
) -> Option<NativeUiSmokeButtonDispatchMetadata> {
    let mut state = lock_broker_state(broker).ok()?;
    let step = state.pending.as_ref()?;
    let PendingStepKind::ButtonUp { gesture_id } = step.kind else {
        return None;
    };
    if step.token != metadata.token || step.metadata != Some(metadata) {
        return None;
    }
    let current_target_matches = step.failure.is_none()
        && step
            .target
            .still_matches(&state, PreparedTargetValidationPhase::ReceiptCompletion)
        && named_target_is_unique(&state, &step.target).unwrap_or(false);
    if !current_target_matches {
        if let Some(step) = state.pending.as_mut()
            && step.failure.is_none()
        {
            step.failure = Some(
                "native_top_panorama producer target changed before command attribution".into(),
            );
        }
        broker.changed.notify_all();
        return None;
    }
    let target = &step.target;
    let dispatch = NativeUiSmokeButtonDispatchMetadata {
        gesture_id,
        step_token: step.token,
        host_publisher: target.host.publisher,
        render_publisher: target.render.publisher,
        output: target.render.publisher.output,
        source_epoch: target.render.actual_source_epoch,
        generation: target.render.generation,
        placement: target.render.placement,
        owner_hwnd: target.render.owner_hwnd,
        presenter_hwnd: target.render.presenter_hwnd,
        overlay_owner_nonce: target.render.inventory.owner_nonce,
        named_token: target.named_token?,
    };
    let Some(step) = state.pending.as_mut() else {
        return None;
    };
    if step.button_dispatch_claimed {
        if step.failure.is_none() {
            step.failure =
                Some("native_top_panorama command producer was attributed more than once".into());
        }
        broker.changed.notify_all();
        return None;
    }
    step.button_dispatch_claimed = true;
    Some(dispatch)
}

pub(crate) struct NativeUiSmokeAppDispatchGuard {
    dispatch: Option<NativeUiSmokeButtonDispatchMetadata>,
    actual_output: Option<NativeUiSmokeOutputId>,
    actual_source_epoch: u64,
    event_is_toggle_panorama: bool,
    completed: bool,
}

impl NativeUiSmokeAppDispatchGuard {
    pub(crate) fn new(
        dispatch: Option<NativeUiSmokeButtonDispatchMetadata>,
        actual_output: Option<NativeUiSmokeOutputId>,
        actual_source_epoch: u64,
        event_is_toggle_panorama: bool,
    ) -> Self {
        Self {
            dispatch,
            actual_output,
            actual_source_epoch,
            event_is_toggle_panorama,
            completed: false,
        }
    }

    pub(crate) fn complete(
        &mut self,
        before: NativeUiSmokeAppEffect,
        after: NativeUiSmokeAppEffect,
    ) {
        let Some(dispatch) = self.dispatch else {
            return;
        };
        record_button_app_dispatch(
            dispatch,
            self.actual_output,
            self.actual_source_epoch,
            self.event_is_toggle_panorama,
            before,
            after,
        );
        self.completed = true;
    }
}

impl Drop for NativeUiSmokeAppDispatchGuard {
    fn drop(&mut self) {
        if self.dispatch.is_some() && !self.completed {
            record_button_app_dispatch_rejected(
                self.dispatch.expect("dispatch checked above"),
                "tagged TogglePanorama was rejected before its normal App handler completed",
            );
        }
    }
}

fn record_button_app_dispatch(
    dispatch: NativeUiSmokeButtonDispatchMetadata,
    actual_output: Option<NativeUiSmokeOutputId>,
    actual_source_epoch: u64,
    event_is_toggle_panorama: bool,
    before: NativeUiSmokeAppEffect,
    after: NativeUiSmokeAppEffect,
) {
    record_button_app_dispatch_in(
        broker(),
        dispatch,
        actual_output,
        actual_source_epoch,
        event_is_toggle_panorama,
        before,
        after,
    );
}

fn record_button_app_dispatch_in(
    broker: &Broker,
    dispatch: NativeUiSmokeButtonDispatchMetadata,
    actual_output: Option<NativeUiSmokeOutputId>,
    actual_source_epoch: u64,
    event_is_toggle_panorama: bool,
    before: NativeUiSmokeAppEffect,
    after: NativeUiSmokeAppEffect,
) {
    let Ok(mut state) = lock_broker_state(broker) else {
        broker.changed.notify_all();
        return;
    };
    let Some(step) = state.pending.as_ref() else {
        return;
    };
    let PendingStepKind::ButtonUp { gesture_id } = step.kind else {
        return;
    };
    let target = &step.target;
    let current_target_matches = target
        .still_matches(&state, PreparedTargetValidationPhase::ReceiptCompletion)
        && named_target_is_unique(&state, target).unwrap_or(false);
    let identity_matches = gesture_id == dispatch.gesture_id
        && step.token == dispatch.step_token
        && target.host.publisher == dispatch.host_publisher
        && target.render.publisher == dispatch.render_publisher
        && target.render.publisher.output == dispatch.output
        && actual_output == Some(dispatch.output)
        && actual_source_epoch == dispatch.source_epoch
        && target.render.actual_source_epoch == dispatch.source_epoch
        && target.render.generation == dispatch.generation
        && target.render.placement == dispatch.placement
        && target.render.owner_hwnd == dispatch.owner_hwnd
        && target.render.presenter_hwnd == dispatch.presenter_hwnd
        && target.render.inventory.owner_nonce == dispatch.overlay_owner_nonce
        && target.named_token == Some(dispatch.named_token)
        && event_is_toggle_panorama
        && current_target_matches;
    let effect_matches = !before.panorama_active
        && before.video_zoom_scale.is_none()
        && !after.panorama_active
        && after.video_zoom_scale == Some(1.0);
    let Some(step) = state.pending.as_mut() else {
        return;
    };
    if !identity_matches || !effect_matches {
        if step.failure.is_none() {
            step.failure = Some(
                "native_top_panorama App dispatch did not match the exact click or zoom transition"
                    .to_string(),
            );
        }
    } else if step.app_tail.is_some() {
        if step.failure.is_none() {
            step.failure =
                Some("native_top_panorama App dispatch was observed more than once".into());
        }
    } else {
        step.app_tail = Some(after);
    }
    broker.changed.notify_all();
}

pub(crate) fn record_button_app_dispatch_rejected(
    dispatch: NativeUiSmokeButtonDispatchMetadata,
    reason: &str,
) {
    record_button_app_dispatch_rejected_in(broker(), dispatch, reason);
}

fn record_button_app_dispatch_rejected_in(
    broker: &Broker,
    dispatch: NativeUiSmokeButtonDispatchMetadata,
    reason: &str,
) {
    let Ok(mut state) = lock_broker_state(broker) else {
        broker.changed.notify_all();
        return;
    };
    if let Some(step) = state.pending.as_mut()
        && matches!(step.kind, PendingStepKind::ButtonUp { gesture_id } if gesture_id == dispatch.gesture_id)
        && step.token == dispatch.step_token
        && step.failure.is_none()
    {
        step.failure = Some(reason.to_string());
    }
    broker.changed.notify_all();
}

fn validate_disposable_runtime() -> Result<(), String> {
    let manifest_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let expected_exe = manifest_root
        .join("target")
        .join("portable-smoke")
        .join("mimageviewer.exe");
    let expected_data = expected_exe
        .parent()
        .expect("portable smoke exe has a parent")
        .join("data");
    let actual_exe = std::env::current_exe()
        .map_err(|error| format!("could not inspect current executable: {error}"))?;
    let actual_data = crate::data_dir::get();
    require_same_canonical_path(&actual_exe, &expected_exe, "executable")?;
    require_same_canonical_path(&actual_data, &expected_data, "data directory")?;
    let marker_path = expected_data.join(".disposable-smoke-data");
    let marker = std::fs::read_to_string(&marker_path).map_err(|error| {
        format!(
            "could not read disposable smoke marker {}: {error}",
            marker_path.display()
        )
    })?;
    if marker.trim_end_matches(&['\r', '\n'][..]) != DISPOSABLE_DATA_MARKER {
        return Err("disposable smoke data marker does not authorize test-script input".into());
    }
    Ok(())
}

fn require_same_canonical_path(actual: &Path, expected: &Path, label: &str) -> Result<(), String> {
    let actual = std::fs::canonicalize(actual).map_err(|error| {
        format!(
            "could not canonicalize {label} {}: {error}",
            actual.display()
        )
    })?;
    let expected = std::fs::canonicalize(expected).map_err(|error| {
        format!(
            "could not canonicalize expected {label} {}: {error}",
            expected.display()
        )
    })?;
    if actual != expected {
        return Err(format!(
            "native input is restricted to {} (actual {})",
            expected.display(),
            actual.display()
        ));
    }
    Ok(())
}

fn validate_os_target(target: &PreparedTarget) -> Result<(), String> {
    let presenter = hwnd_from_value(target.render.presenter_hwnd);
    let owner = hwnd_from_value(target.host.owner_hwnd);
    if !unsafe { IsWindow(Some(presenter)).as_bool() }
        || !unsafe { IsWindowVisible(presenter).as_bool() }
    {
        return Err("native mouse presenter HWND is not a visible live window".into());
    }
    if !unsafe { IsWindow(Some(owner)).as_bool() } || !unsafe { IsWindowVisible(owner).as_bool() } {
        return Err("native mouse detached owner HWND is not a visible live window".into());
    }
    let process_id = unsafe { GetCurrentProcessId() };
    let mut presenter_process = 0;
    let mut owner_process = 0;
    unsafe {
        GetWindowThreadProcessId(presenter, Some(&mut presenter_process));
        GetWindowThreadProcessId(owner, Some(&mut owner_process));
    }
    if presenter_process != process_id || owner_process != process_id {
        return Err("native mouse target does not belong to the disposable process".into());
    }
    if unsafe { GetAncestor(presenter, GA_ROOT) } != owner {
        return Err(
            "native mouse presenter is no longer hosted by the selected detached window".into(),
        );
    }
    if unsafe { GetForegroundWindow() } != owner {
        return Err("selected detached window is not the foreground window".into());
    }
    let _dpi = ThreadDpiContext::enter()?;
    let mut rect = RECT::default();
    if unsafe { GetClientRect(presenter, &mut rect) }.is_err() {
        return Err("GetClientRect failed for native mouse presenter".into());
    }
    let width = (rect.right - rect.left).max(0) as u32;
    let height = (rect.bottom - rect.top).max(0) as u32;
    if (width, height)
        != (
            target.render.geometry.client_width,
            target.render.geometry.client_height,
        )
    {
        return Err(format!(
            "native mouse client changed from {}x{} to {width}x{height}",
            target.render.geometry.client_width, target.render.geometry.client_height
        ));
    }
    Ok(())
}

fn send_absolute_mouse_move(target: &PreparedTarget, token: usize) -> Result<(), String> {
    let _dpi = ThreadDpiContext::enter()?;
    let presenter = hwnd_from_value(target.render.presenter_hwnd);
    let mut screen = target.client_point;
    if !unsafe { ClientToScreen(presenter, &mut screen).as_bool() } {
        return Err("ClientToScreen failed for native mouse target".into());
    }
    let (dx, dy) = virtual_desktop_absolute(screen)?;
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: token,
            },
        },
    };
    let inserted = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    if inserted != 1 {
        return Err(format!(
            "SendInput inserted {inserted} of 1 native mouse events"
        ));
    }
    Ok(())
}

fn virtual_desktop_absolute(screen: POINT) -> Result<(i32, i32), String> {
    let (left, top, width, height) = virtual_desktop_metrics()?;
    if screen.x < left
        || screen.y < top
        || screen.x >= left.saturating_add(width)
        || screen.y >= top.saturating_add(height)
    {
        return Err(format!(
            "native mouse screen target ({},{}) is outside virtual desktop ({left},{top}) {width}x{height}",
            screen.x, screen.y
        ));
    }
    let scale = |value: i32, origin: i32, extent: i32| -> i32 {
        let numerator = i64::from(value - origin) * 65_535;
        ((numerator + i64::from(extent - 1) / 2) / i64::from(extent - 1)) as i32
    };
    Ok((scale(screen.x, left, width), scale(screen.y, top, height)))
}

fn virtual_desktop_metrics() -> Result<(i32, i32, i32, i32), String> {
    let left = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let top = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    if width <= 1 || height <= 1 {
        return Err("virtual desktop extent is not usable".into());
    }
    Ok((left, top, width, height))
}

fn virtual_desktop_coordinate_tolerance() -> Result<[i32; 2], String> {
    let (_, _, width, height) = virtual_desktop_metrics()?;
    let tolerance = |extent: i32| 1 + (extent - 1) / 131_070;
    Ok([tolerance(width), tolerance(height)])
}

fn allocate_step_token_in(next_serial: &AtomicU32) -> Result<usize, String> {
    let serial = next_serial
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |serial| {
            if (STEP_TOKEN_SERIAL_MIN..STEP_TOKEN_SERIAL_MAX).contains(&serial) {
                Some(serial + 1)
            } else if serial == STEP_TOKEN_SERIAL_MAX {
                Some(STEP_TOKEN_SERIAL_EXHAUSTED)
            } else {
                None
            }
        })
        .map_err(|_| {
            "native mouse diagnostic step token space is exhausted for this process".to_string()
        })?;
    Ok(STEP_TOKEN_PREFIX | serial as usize)
}

fn begin_active_step_token_in(
    next_serial: &AtomicU32,
    active_token: &AtomicUsize,
) -> Result<usize, String> {
    let token = allocate_step_token_in(next_serial)?;
    active_token
        .compare_exchange(0, token, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "another native mouse diagnostic step is already active".to_string())?;
    Ok(token)
}

struct ActiveStepToken(usize);

impl Drop for ActiveStepToken {
    fn drop(&mut self) {
        let _ = ACTIVE_STEP_TOKEN.compare_exchange(self.0, 0, Ordering::AcqRel, Ordering::Acquire);
    }
}

struct ThreadDpiContext(DPI_AWARENESS_CONTEXT);

impl ThreadDpiContext {
    fn enter() -> Result<Self, String> {
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if previous.0.is_null() {
            Err("SetThreadDpiAwarenessContext failed for native mouse driver".into())
        } else {
            Ok(Self(previous))
        }
    }
}

impl Drop for ThreadDpiContext {
    fn drop(&mut self) {
        unsafe {
            SetThreadDpiAwarenessContext(self.0);
        }
    }
}

fn hwnd_from_value(value: u64) -> HWND {
    HWND(value as usize as *mut c_void)
}

fn hwnd_value(hwnd: HWND) -> u64 {
    hwnd.0 as usize as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::video::window_host_contract::{
        OpaqueWindowHandle, OpaqueWindowId, WindowGeneration,
    };

    fn presenter_only(hwnd: u64, generation: u64) -> HostWindows {
        HostWindows::PresenterOnly {
            presenter: OpaqueWindowHandle {
                id: OpaqueWindowId(hwnd),
                generation: WindowGeneration(generation),
            },
        }
    }

    fn geometry() -> NativeUiSmokeCanvasGeometry {
        NativeUiSmokeCanvasGeometry {
            region: NativeVideoInputRegion {
                origin_points: [10.0, 20.0],
                size_points: [100.0, 60.0],
            },
            pixels_per_point: 2.0,
            client_width: 400,
            client_height: 240,
        }
    }

    fn isolated_state() -> BrokerState {
        BrokerState::default()
    }

    fn test_inventory(owner: &Arc<NativeUiSmokeOverlayOwner>) -> NativeUiSmokeCommittedInventory {
        NativeUiSmokeCommittedInventory::commit(
            None,
            NativeUiSmokeLogicalInventory::new(
                owner,
                Some(NativeUiSmokeTargetArea::new(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 36.0)),
                    2.0,
                    400,
                    240,
                )),
                None,
                NativeUiSmokePanoramaClassification::Unknown,
                false,
                false,
                false,
                2.0,
                400,
                240,
            ),
        )
    }

    fn test_panorama_observation(enabled: bool) -> NativeUiSmokeControlObservation {
        NativeUiSmokeControlObservation {
            rect: egui::Rect::from_min_size(egui::pos2(280.0, 13.0), egui::vec2(28.0, 28.0)),
            interact_rect: egui::Rect::from_min_size(
                egui::pos2(280.0, 13.0),
                egui::vec2(28.0, 28.0),
            ),
            clip_rect: egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(400.0, 64.0)),
            layer_id: egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("native_video_top_bar"),
            ),
            sense: if enabled {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            },
            enabled,
        }
    }

    #[test]
    fn audio_control_inventory_retains_named_targets_only_while_enabled() {
        let owner = allocate_overlay_owner();
        let observation = test_panorama_observation(true);
        let logical = |audio_allowed| {
            NativeUiSmokeLogicalInventory::new(
                &owner,
                None,
                None,
                NativeUiSmokePanoramaClassification::Unknown,
                false,
                false,
                false,
                1.0,
                400,
                240,
            )
            .with_audio_controls(
                vec![(NativeUiSmokeAudioControl::Button, observation)],
                audio_allowed,
            )
        };
        let first = NativeUiSmokeCommittedInventory::commit(None, logical(true));
        let token = first.audio_controls[0].token.expect("enabled button token");
        let stable = NativeUiSmokeCommittedInventory::commit(Some(&first), logical(true));
        assert_eq!(stable.audio_controls[0].token, Some(token));
        let disabled = NativeUiSmokeCommittedInventory::commit(Some(&stable), logical(false));
        assert_eq!(disabled.audio_controls[0].token, None);
    }

    fn test_fixture_panorama_observation(enabled: bool) -> NativeUiSmokeControlObservation {
        NativeUiSmokeControlObservation {
            rect: egui::Rect::from_min_size(egui::pos2(120.0, 4.0), egui::vec2(28.0, 28.0)),
            interact_rect: egui::Rect::from_min_size(
                egui::pos2(120.0, 4.0),
                egui::vec2(28.0, 28.0),
            ),
            clip_rect: egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(200.0, 36.0)),
            layer_id: egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("native_video_top_bar"),
            ),
            sense: if enabled {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            },
            enabled,
        }
    }

    fn test_fixture_panorama_logical(
        owner: &Arc<NativeUiSmokeOverlayOwner>,
        top_hover_activation: NativeUiSmokeTargetArea,
        observation: Option<NativeUiSmokeControlObservation>,
    ) -> NativeUiSmokeLogicalInventory {
        NativeUiSmokeLogicalInventory::new(
            owner,
            Some(top_hover_activation),
            observation,
            NativeUiSmokePanoramaClassification::NonPanorama,
            false,
            false,
            true,
            top_hover_activation.pixels_per_point,
            top_hover_activation.client_width,
            top_hover_activation.client_height,
        )
    }

    fn test_panorama_logical(
        owner: &Arc<NativeUiSmokeOverlayOwner>,
        observation: Option<NativeUiSmokeControlObservation>,
        classification: NativeUiSmokePanoramaClassification,
        allowed: bool,
    ) -> NativeUiSmokeLogicalInventory {
        NativeUiSmokeLogicalInventory::new(
            owner,
            Some(NativeUiSmokeTargetArea::new(
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 36.0)),
                1.5,
                600,
                360,
            )),
            observation,
            classification,
            false,
            false,
            allowed,
            1.5,
            600,
            360,
        )
    }

    #[test]
    fn top_hover_target_is_independent_of_letterboxed_canvas_at_non_unit_dpi() {
        let canvas = geometry();
        let canvas_point = canvas.client_point([0.5, 0.5]).unwrap();
        let top = NativeUiSmokeTargetArea::new(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 36.0)),
            2.0,
            400,
            240,
        );
        let top_point = top.client_point([0.5, 0.5]).unwrap();
        assert_eq!([top_point.x, top_point.y], [200, 36]);
        assert!(top.contains_client_point([top_point.x, top_point.y]));
        assert!(!canvas.contains_client_point([top_point.x, top_point.y]));
        assert!(canvas.contains_client_point([canvas_point.x, canvas_point.y]));
    }

    #[test]
    fn top_hover_receipts_complete_outside_the_letterboxed_canvas() {
        let mut fixture = ReceiptFixture::new();
        let area = fixture
            .prepared
            .target
            .render
            .inventory
            .top_hover_activation
            .expect("top hover area");
        let point = area.client_point([0.5, 0.5]).unwrap();
        assert!(
            !fixture
                .prepared
                .target
                .render
                .geometry
                .contains_client_point([point.x, point.y])
        );
        fixture.prepared.target.kind = PreparedTargetKind::TopHoverActivation;
        fixture.prepared.target.area = area;
        fixture.prepared.target.client_point = point;
        fixture.pump.event_x = point.x;
        fixture.pump.event_y = point.y;
        fixture.render.event_x = point.x;
        fixture.render.event_y = point.y;

        fixture.begin();
        {
            let mut state = lock_broker_state(&fixture.broker).unwrap();
            let render = state
                .renders
                .get_mut(&fixture.prepared.target.render.publisher)
                .unwrap();
            render.inventory = NativeUiSmokeCommittedInventory::commit(
                Some(&render.inventory),
                test_fixture_panorama_logical(
                    &fixture._ui_smoke_owner,
                    area,
                    Some(test_fixture_panorama_observation(true)),
                ),
            );
        }
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        assert_eq!(fixture.completion().unwrap(), Some([point.x, point.y]));
        validate_prepared_target(
            &fixture.broker,
            &fixture.prepared,
            PreparedTargetValidationPhase::ReceiptCompletion,
        )
        .unwrap();
    }

    #[test]
    fn top_hover_hidden_to_shown_completes_receipts_and_observes_the_named_target() {
        let mut fixture = ReceiptFixture::new();
        let target = {
            let state = lock_broker_state(&fixture.broker).unwrap();
            coherent_top_hover_targets(&state, 0x100)
                .unwrap()
                .pop()
                .expect("hidden top-hover target")
        };
        assert!(target.ready_for_initial_prepare());
        assert!(target.render.inventory.native_top_panorama.is_none());
        let baseline_version = target.render.inventory.target_version;
        let area = target.area;
        let point = target.client_point;
        fixture.prepared = NativeUiSmokePreparedMove {
            target,
            normalized: [0.5, 0.5],
            coordinate_tolerance: [1, 1],
        };
        fixture.pump.event_x = point.x;
        fixture.pump.event_y = point.y;
        fixture.render.event_x = point.x;
        fixture.render.event_y = point.y;
        fixture.begin();

        // Match the production event tail: a successful present publishes the newly visible
        // inventory before the tagged render receipt is recorded.
        {
            let mut state = lock_broker_state(&fixture.broker).unwrap();
            let render = state
                .renders
                .get_mut(&fixture.prepared.target.render.publisher)
                .unwrap();
            render.inventory = NativeUiSmokeCommittedInventory::commit(
                Some(&render.inventory),
                test_fixture_panorama_logical(
                    &fixture._ui_smoke_owner,
                    area,
                    Some(test_fixture_panorama_observation(true)),
                ),
            );
            assert!(render.inventory.target_version > baseline_version);
        }
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        assert_eq!(fixture.completion().unwrap(), Some([point.x, point.y]));
        validate_prepared_target(
            &fixture.broker,
            &fixture.prepared,
            PreparedTargetValidationPhase::ReceiptCompletion,
        )
        .unwrap();

        let move_receipt = NativeUiSmokeMoveReceipt {
            token: fixture.metadata.token as u64,
            owner_hwnd: fixture.prepared.target.host.owner_hwnd,
            presenter_hwnd: fixture.prepared.target.render.presenter_hwnd,
            source_epoch: fixture.prepared.target.render.actual_source_epoch,
            generation: fixture.prepared.target.render.generation,
            requested_client_x: point.x,
            requested_client_y: point.y,
            actual_client_x: point.x,
            actual_client_y: point.y,
            host_publisher: fixture.prepared.target.host.publisher,
            render_publisher: fixture.prepared.target.render.publisher,
            overlay_owner_nonce: fixture.prepared.target.render.inventory.owner_nonce,
        };
        let state = lock_broker_state(&fixture.broker).unwrap();
        let named = named_control_after_move(&state, &move_receipt)
            .unwrap()
            .expect("enabled native_top_panorama after hover");
        assert!(named.enabled);
        assert!(named.senses_click);
        assert_eq!(named.owner_hwnd, move_receipt.owner_hwnd);
        assert_eq!(named.presenter_hwnd, move_receipt.presenter_hwnd);
        assert_eq!(named.source_epoch, move_receipt.source_epoch);
        assert_eq!(named.generation, move_receipt.generation);
    }

    #[test]
    fn top_hover_initial_prepare_waits_for_the_response_to_be_absent() {
        let fixture = ReceiptFixture::new();
        let area = fixture
            .prepared
            .target
            .render
            .inventory
            .top_hover_activation
            .unwrap();
        {
            let mut state = lock_broker_state(&fixture.broker).unwrap();
            let render = state
                .renders
                .get_mut(&fixture.prepared.target.render.publisher)
                .unwrap();
            render.inventory = NativeUiSmokeCommittedInventory::commit(
                Some(&render.inventory),
                test_fixture_panorama_logical(
                    &fixture._ui_smoke_owner,
                    area,
                    Some(test_fixture_panorama_observation(false)),
                ),
            );
            let candidates = coherent_top_hover_targets(&state, 0x100).unwrap();
            assert_eq!(candidates.len(), 1);
            assert!(!candidates[0].ready_for_initial_prepare());
        }
        let error = match wait_for_target(
            &fixture.broker,
            0x100,
            [0.5, 0.5],
            PreparedTargetKind::TopHoverActivation,
            Instant::now() + Duration::from_millis(5),
            &mut || Ok(()),
        ) {
            Ok(_) => panic!("a visible disabled Response is not a hidden hover baseline"),
            Err(error) => error,
        };
        assert!(error.contains("deadline expired"));
        assert!(error.contains("last_scan_candidate_count=1"));

        let second_output = NativeUiSmokeOutputId(194);
        let second_host = PublisherKey {
            output: second_output,
            nonce: 195,
        };
        let second_render = PublisherKey {
            output: second_output,
            nonce: 196,
        };
        {
            let mut state = lock_broker_state(&fixture.broker).unwrap();
            state.hosts.insert(
                second_host,
                HostSnapshot {
                    publisher: second_host,
                    request: 5,
                    epoch: 6,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x100,
                    windows: HostWindowSet::from_contract(presenter_only(0x300, 6)),
                },
            );
            let hidden = test_inventory(&fixture._ui_smoke_owner);
            let second_area = hidden.top_hover_activation.unwrap();
            let visible = NativeUiSmokeCommittedInventory::commit(
                Some(&hidden),
                test_fixture_panorama_logical(
                    &fixture._ui_smoke_owner,
                    second_area,
                    Some(test_fixture_panorama_observation(false)),
                ),
            );
            state.renders.insert(
                second_render,
                RenderSnapshot {
                    publisher: second_render,
                    requested_source_epoch: Arc::downgrade(&fixture.requested),
                    actual_source_epoch: 7,
                    generation: 6,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x100,
                    presenter_hwnd: 0x300,
                    geometry: geometry(),
                    geometry_version: 1,
                    inventory: visible,
                },
            );
        }
        let error = match wait_for_target(
            &fixture.broker,
            0x100,
            [0.5, 0.5],
            PreparedTargetKind::TopHoverActivation,
            Instant::now() + Duration::from_secs(1),
            &mut || panic!("ambiguous candidates must fail before owner validation"),
        ) {
            Ok(_) => panic!("multiple visible candidates must remain ambiguous"),
            Err(error) => error,
        };
        assert!(error.contains("native mouse target is ambiguous: 2"));
    }

    #[test]
    fn top_hover_before_input_rejects_a_show_hide_round_trip_to_the_same_area() {
        let mut fixture = ReceiptFixture::new();
        let target = {
            let state = lock_broker_state(&fixture.broker).unwrap();
            coherent_top_hover_targets(&state, 0x100)
                .unwrap()
                .pop()
                .unwrap()
        };
        let baseline_version = target.render.inventory.target_version;
        let area = target.area;
        fixture.prepared = NativeUiSmokePreparedMove {
            target,
            normalized: [0.5, 0.5],
            coordinate_tolerance: [1, 1],
        };
        {
            let mut state = lock_broker_state(&fixture.broker).unwrap();
            let render = state
                .renders
                .get_mut(&fixture.prepared.target.render.publisher)
                .unwrap();
            let shown = NativeUiSmokeCommittedInventory::commit(
                Some(&render.inventory),
                test_fixture_panorama_logical(
                    &fixture._ui_smoke_owner,
                    area,
                    Some(test_fixture_panorama_observation(true)),
                ),
            );
            render.inventory = NativeUiSmokeCommittedInventory::commit(
                Some(&shown),
                test_fixture_panorama_logical(&fixture._ui_smoke_owner, area, None),
            );
            assert!(render.inventory.native_top_panorama.is_none());
            assert!(render.inventory.target_version > baseline_version);
        }
        let error = validate_prepared_target(
            &fixture.broker,
            &fixture.prepared,
            PreparedTargetValidationPhase::BeforeInput,
        )
        .expect_err("an inventory round trip before SendInput must invalidate the preparation");
        assert!(error.contains("no longer the unique current target"));
    }

    #[test]
    fn top_hover_receipt_completion_rejects_a_hidden_inventory_without_advance() {
        let mut fixture = ReceiptFixture::new();
        let target = {
            let state = lock_broker_state(&fixture.broker).unwrap();
            coherent_top_hover_targets(&state, 0x100)
                .unwrap()
                .pop()
                .unwrap()
        };
        let point = target.client_point;
        fixture.prepared = NativeUiSmokePreparedMove {
            target,
            normalized: [0.5, 0.5],
            coordinate_tolerance: [1, 1],
        };
        fixture.pump.event_x = point.x;
        fixture.pump.event_y = point.y;
        fixture.render.event_x = point.x;
        fixture.render.event_y = point.y;
        fixture.begin();
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        let error = fixture
            .completion()
            .expect_err("a later unrelated tick must not complete this tagged hover receipt");
        assert!(error.contains("target changed while completing receipts"));
        assert!(
            validate_prepared_target(
                &fixture.broker,
                &fixture.prepared,
                PreparedTargetValidationPhase::ReceiptCompletion,
            )
            .is_err()
        );
    }

    #[test]
    fn canvas_completion_ignores_named_chrome_version_changes() {
        let fixture = ReceiptFixture::new();
        let area = fixture
            .prepared
            .target
            .render
            .inventory
            .top_hover_activation
            .unwrap();
        fixture.begin();
        {
            let mut state = lock_broker_state(&fixture.broker).unwrap();
            let render = state
                .renders
                .get_mut(&fixture.prepared.target.render.publisher)
                .unwrap();
            let baseline_version = render.inventory.target_version;
            render.inventory = NativeUiSmokeCommittedInventory::commit(
                Some(&render.inventory),
                test_fixture_panorama_logical(
                    &fixture._ui_smoke_owner,
                    area,
                    Some(test_fixture_panorama_observation(true)),
                ),
            );
            assert!(render.inventory.target_version > baseline_version);
        }
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        assert_eq!(
            fixture.completion().unwrap(),
            Some([fixture.pump.event_x, fixture.pump.event_y])
        );
        validate_prepared_target(
            &fixture.broker,
            &fixture.prepared,
            PreparedTargetValidationPhase::ReceiptCompletion,
        )
        .unwrap();
    }

    #[test]
    fn panorama_center_move_uses_response_center_and_reobserves_before_click() {
        let mut fixture = ReceiptFixture::new();
        let before = fixture.prepare_panorama_move();
        let point = fixture.prepared.target.client_point;
        assert_eq!([point.x, point.y], [before.client_x, before.client_y]);
        let activation = fixture
            .prepared
            .target
            .render
            .inventory
            .top_hover_activation
            .unwrap();
        let activation_center = activation.client_point([0.5, 0.5]).unwrap();
        assert_ne!(
            [point.x, point.y],
            [activation_center.x, activation_center.y]
        );
        fixture.begin();
        fixture.commit_panorama_move_inventory(|logical| {
            // A hover-induced change outside the button advances the inventory
            // version without replacing the actual button Response/token.
            logical
                .top_hover_activation
                .as_mut()
                .unwrap()
                .rect_points
                .max
                .y += 1.0;
        });
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        assert_eq!(fixture.completion().unwrap(), Some([point.x, point.y]));

        let state = lock_broker_state(&fixture.broker).unwrap();
        let after = named_control_after_move(&state, &fixture.mouse_receipt())
            .unwrap()
            .unwrap();
        assert_eq!(after.token, before.token);
        assert_eq!(after.area, before.area);
        assert!(after.inventory_target_version > before.inventory_target_version);
        assert!(named_top_panorama_target_from_observation(&state, &before).is_err());
        let click = named_top_panorama_target_from_observation(&state, &after).unwrap();
        assert_eq!(click.kind, PreparedTargetKind::NamedTopPanorama);
        assert_eq!(
            click.render.inventory.target_version,
            after.inventory_target_version
        );
        assert!(click.still_matches(&state, PreparedTargetValidationPhase::BeforeInput));
        assert!(
            !fixture
                .prepared
                .target
                .still_matches(&state, PreparedTargetValidationPhase::BeforeInput,)
        );
    }

    #[test]
    fn panorama_center_move_requires_a_new_present_even_when_targets_are_unchanged() {
        let mut fixture = ReceiptFixture::new();
        let before = fixture.prepare_panorama_move();
        fixture.begin();
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        assert_eq!(fixture.completion().unwrap(), None);
        fixture.commit_panorama_move_inventory(|_| {});
        assert_eq!(fixture.completion().unwrap(), None);
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        assert!(fixture.completion().unwrap().is_some());
        let state = lock_broker_state(&fixture.broker).unwrap();
        assert_eq!(
            named_control_after_move(&state, &fixture.mouse_receipt())
                .unwrap()
                .unwrap()
                .inventory_target_version,
            before.inventory_target_version,
        );
    }

    #[test]
    fn panorama_center_move_rejects_a_render_without_a_new_inventory() {
        let mut fixture = ReceiptFixture::new();
        fixture.prepare_panorama_move();
        fixture.begin();
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        assert!(fixture.completion().is_err());
        // A later unrelated present cannot repair the failed tagged render.
        fixture.commit_panorama_move_inventory(|_| {});
        assert!(fixture.completion().is_err());
    }

    #[test]
    fn panorama_center_move_rejects_changed_or_missing_controls_without_retry() {
        for change in [
            "hidden",
            "disabled",
            "moved",
            "layer",
            "clip",
            "sense",
            "zoom",
            "pose",
            "classification",
            "scale",
        ] {
            let mut fixture = ReceiptFixture::new();
            fixture.prepare_panorama_move();
            fixture.begin();
            fixture.commit_panorama_move_inventory(|logical| {
                let control = logical.native_top_panorama.as_mut().unwrap();
                match change {
                    "hidden" => logical.native_top_panorama = None,
                    "disabled" => control.enabled = false,
                    "moved" => {
                        control.rect = control.rect.translate(egui::vec2(1.0, 0.0));
                        control.interact_rect = control.rect;
                    }
                    "layer" => {
                        control.layer_id = egui::LayerId::new(
                            egui::Order::Foreground,
                            egui::Id::unique("replacement"),
                        )
                    }
                    "clip" => control.clip_rect.max.x -= 1.0,
                    "sense" => control.sense = egui::Sense::hover(),
                    "zoom" => logical.video_zoom_present = true,
                    "pose" => logical.panorama_pose_present = true,
                    "classification" => {
                        logical.panorama_classification =
                            NativeUiSmokePanoramaClassification::Panorama
                    }
                    "scale" => logical.pixels_per_point += 0.25,
                    _ => unreachable!(),
                }
            });
            record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
            record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
            assert!(fixture.completion().is_err(), "{change}");
            fixture.commit_panorama_move_inventory(|_| {});
            assert!(fixture.completion().is_err(), "{change} must not recover");
        }
    }

    #[test]
    fn panorama_center_move_rejects_target_changes_after_delivery_before_click() {
        let mut fixture = ReceiptFixture::new();
        fixture.prepare_panorama_move();
        fixture.begin();
        fixture.commit_panorama_move_inventory(|_| {});
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        assert!(fixture.completion().unwrap().is_some());
        let after = {
            let state = lock_broker_state(&fixture.broker).unwrap();
            named_control_after_move(&state, &fixture.mouse_receipt())
                .unwrap()
                .unwrap()
        };
        fixture.commit_panorama_move_inventory(|logical| {
            logical.native_top_panorama.as_mut().unwrap().rect.min.x += 1.0;
        });
        assert!(fixture.completion().is_err());
        let state = lock_broker_state(&fixture.broker).unwrap();
        assert!(named_top_panorama_target_from_observation(&state, &after).is_err());
    }

    #[test]
    fn named_target_waits_for_enabled_click_response_and_rotates_after_hide() {
        let owner = allocate_overlay_owner();
        let disabled = NativeUiSmokeCommittedInventory::commit(
            None,
            test_panorama_logical(
                &owner,
                Some(test_panorama_observation(false)),
                NativeUiSmokePanoramaClassification::Unknown,
                true,
            ),
        );
        assert_eq!(
            disabled
                .native_top_panorama
                .as_ref()
                .and_then(|named| named.token),
            None
        );

        let enabled = NativeUiSmokeCommittedInventory::commit(
            Some(&disabled),
            test_panorama_logical(
                &owner,
                Some(test_panorama_observation(true)),
                NativeUiSmokePanoramaClassification::NonPanorama,
                true,
            ),
        );
        let first_token = enabled
            .native_top_panorama
            .as_ref()
            .and_then(|named| named.token)
            .unwrap();
        let named_area = enabled
            .native_top_panorama
            .as_ref()
            .expect("enabled named target")
            .area;
        let named_point = named_area.client_point([0.5, 0.5]).unwrap();
        assert_eq!([named_point.x, named_point.y], [441, 41]);
        assert!(named_area.contains_client_point([named_point.x, named_point.y]));
        let playback_tick = NativeUiSmokeCommittedInventory::commit(
            Some(&enabled),
            test_panorama_logical(
                &owner,
                Some(test_panorama_observation(true)),
                NativeUiSmokePanoramaClassification::NonPanorama,
                true,
            ),
        );
        assert_eq!(
            playback_tick
                .native_top_panorama
                .as_ref()
                .and_then(|named| named.token),
            Some(first_token)
        );
        assert_eq!(playback_tick.target_version, enabled.target_version);
        assert!(playback_tick.commit_serial > enabled.commit_serial);

        let hidden = NativeUiSmokeCommittedInventory::commit(
            Some(&playback_tick),
            test_panorama_logical(
                &owner,
                None,
                NativeUiSmokePanoramaClassification::NonPanorama,
                false,
            ),
        );
        let reappeared = NativeUiSmokeCommittedInventory::commit(
            Some(&hidden),
            test_panorama_logical(
                &owner,
                Some(test_panorama_observation(true)),
                NativeUiSmokePanoramaClassification::NonPanorama,
                true,
            ),
        );
        let second_token = reappeared
            .native_top_panorama
            .as_ref()
            .and_then(|named| named.token)
            .unwrap();
        assert_ne!(first_token, second_token);
        assert!(reappeared.target_version > playback_tick.target_version);
    }

    #[test]
    fn disabled_or_blocked_named_control_never_gets_a_target_token() {
        let owner = allocate_overlay_owner();
        for (enabled, allowed, classification) in [
            (false, true, NativeUiSmokePanoramaClassification::Unknown),
            (true, false, NativeUiSmokePanoramaClassification::Panorama),
            (
                true,
                false,
                NativeUiSmokePanoramaClassification::NonPanorama,
            ),
        ] {
            let committed = NativeUiSmokeCommittedInventory::commit(
                None,
                test_panorama_logical(
                    &owner,
                    Some(test_panorama_observation(enabled)),
                    classification,
                    allowed,
                ),
            );
            assert_eq!(
                committed
                    .native_top_panorama
                    .as_ref()
                    .and_then(|named| named.token),
                None
            );
        }
    }

    #[test]
    fn overlay_attempts_have_distinct_weak_owners_and_retired_ones_reject() {
        let failed_hud_owner = allocate_overlay_owner();
        let failed_inventory = test_inventory(&failed_hud_owner);
        let fallback_owner = allocate_overlay_owner();
        let fallback_inventory = test_inventory(&fallback_owner);
        assert_ne!(failed_inventory.owner_nonce, fallback_inventory.owner_nonce);
        drop(failed_hud_owner);
        assert!(!failed_inventory.owner_is_live());
        assert!(fallback_inventory.owner_is_live());
        let requested = Arc::new(AtomicU64::new(1));
        let publisher = NativeUiSmokeRenderPublisher::new(allocate_output_id(), &requested);
        assert!(
            publisher
                .publish(
                    1,
                    1,
                    NativeVideoPlacement::DetachedViewerChild,
                    0x100,
                    0x200,
                    geometry(),
                    failed_inventory,
                )
                .unwrap_err()
                .contains("owner already retired")
        );
    }

    #[test]
    fn source_switch_invalidation_removes_the_old_committed_join() {
        let requested = Arc::new(AtomicU64::new(3));
        let publisher = NativeUiSmokeRenderPublisher::new(allocate_output_id(), &requested);
        let owner = allocate_overlay_owner();
        let old_inventory = test_inventory(&owner);
        publisher
            .publish(
                3,
                9,
                NativeVideoPlacement::DetachedViewerChild,
                0x100,
                0x200,
                geometry(),
                old_inventory.clone(),
            )
            .unwrap();
        assert!(
            lock_broker_state(broker())
                .unwrap()
                .renders
                .contains_key(&publisher.key)
        );
        publisher.invalidate("source switched").unwrap();
        requested.store(4, Ordering::Release);
        assert!(
            !lock_broker_state(broker())
                .unwrap()
                .renders
                .contains_key(&publisher.key)
        );
        assert!(
            publisher
                .publish(
                    4,
                    9,
                    NativeVideoPlacement::DetachedViewerChild,
                    0x100,
                    0x200,
                    geometry(),
                    old_inventory,
                )
                .unwrap_err()
                .contains("predates the last source invalidation")
        );
        publisher
            .publish(
                4,
                9,
                NativeVideoPlacement::DetachedViewerChild,
                0x100,
                0x200,
                geometry(),
                test_inventory(&owner),
            )
            .unwrap();
    }

    struct ReceiptFixture {
        broker: Broker,
        requested: Arc<AtomicU64>,
        _ui_smoke_owner: Arc<NativeUiSmokeOverlayOwner>,
        prepared: NativeUiSmokePreparedMove,
        metadata: NativeUiSmokeMessageMetadata,
        pump: NativeUiSmokePumpReceipt,
        render: NativeUiSmokeRenderReceipt,
    }

    impl ReceiptFixture {
        fn new() -> Self {
            Self::with_source_epoch(7)
        }

        fn with_source_epoch(source_epoch: u64) -> Self {
            let broker = Broker::new();
            let requested = Arc::new(AtomicU64::new(source_epoch));
            let output = NativeUiSmokeOutputId(91);
            let host_key = PublisherKey { output, nonce: 92 };
            let render_key = PublisherKey { output, nonce: 93 };
            let windows = presenter_only(0x200, 4);
            let ui_smoke_owner = allocate_overlay_owner();
            {
                let mut state = lock_broker_state(&broker).unwrap();
                state.hosts.insert(
                    host_key,
                    HostSnapshot {
                        publisher: host_key,
                        request: 3,
                        epoch: 4,
                        placement: NativeVideoPlacement::DetachedViewerChild,
                        owner_hwnd: 0x100,
                        windows: HostWindowSet::from_contract(windows),
                    },
                );
                state.renders.insert(
                    render_key,
                    RenderSnapshot {
                        publisher: render_key,
                        requested_source_epoch: Arc::downgrade(&requested),
                        actual_source_epoch: source_epoch,
                        generation: 4,
                        placement: NativeVideoPlacement::DetachedViewerChild,
                        owner_hwnd: 0x100,
                        presenter_hwnd: 0x200,
                        geometry: geometry(),
                        geometry_version: 1,
                        inventory: test_inventory(&ui_smoke_owner),
                    },
                );
            }
            let target = {
                let state = lock_broker_state(&broker).unwrap();
                coherent_targets(&state, 0x100, [0.5, 0.5])
                    .unwrap()
                    .pop()
                    .unwrap()
            };
            let point = [target.client_point.x, target.client_point.y];
            Self {
                broker,
                requested,
                _ui_smoke_owner: ui_smoke_owner,
                prepared: NativeUiSmokePreparedMove {
                    target,
                    normalized: [0.5, 0.5],
                    coordinate_tolerance: [1, 1],
                },
                metadata: NativeUiSmokeMessageMetadata {
                    token: 0x1234,
                    receiver_hwnd: 0x200,
                    receiver_process_id: 1,
                    receiver_thread_id: 2,
                },
                pump: NativeUiSmokePumpReceipt {
                    output,
                    epoch: 4,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x100,
                    windows,
                    source: NativeVideoWindowSource::Presenter,
                    event_x: point[0],
                    event_y: point[1],
                    input_kind: NativeUiSmokeInputKind::MouseMove,
                },
                render: NativeUiSmokeRenderReceipt {
                    output,
                    actual_source_epoch: source_epoch,
                    generation: 4,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x100,
                    presenter_hwnd: 0x200,
                    geometry: geometry(),
                    geometry_version: 1,
                    raw_forwarded: true,
                    source: NativeVideoWindowSource::Presenter,
                    event_x: point[0],
                    event_y: point[1],
                    input_kind: NativeUiSmokeInputKind::MouseMove,
                    event_count: 1,
                    pointer_released: true,
                    drag_latches_released: true,
                },
            }
        }

        fn begin(&self) {
            let mut state = lock_broker_state(&self.broker).unwrap();
            state.pending = Some(PendingStep {
                token: self.metadata.token,
                target: self.prepared.target.clone(),
                pump_actual_point: None,
                render_actual_point: None,
                coordinate_tolerance: self.prepared.coordinate_tolerance,
                kind: PendingStepKind::MouseMove,
                wndproc_state_confirmed: true,
                button_dispatch_claimed: false,
                metadata: None,
                app_tail: None,
                pointer_released: true,
                drag_latches_released: true,
                failure: None,
            });
        }

        fn completion(&self) -> Result<Option<[i32; 2]>, String> {
            let state = lock_broker_state(&self.broker).unwrap();
            completed_actual_point(&state, self.metadata.token, &self.prepared)
        }

        fn mouse_receipt(&self) -> NativeUiSmokeMoveReceipt {
            let target = &self.prepared.target;
            NativeUiSmokeMoveReceipt {
                token: self.metadata.token as u64,
                owner_hwnd: target.host.owner_hwnd,
                presenter_hwnd: target.render.presenter_hwnd,
                source_epoch: target.render.actual_source_epoch,
                generation: target.render.generation,
                requested_client_x: target.client_point.x,
                requested_client_y: target.client_point.y,
                actual_client_x: self.pump.event_x,
                actual_client_y: self.pump.event_y,
                host_publisher: target.host.publisher,
                render_publisher: target.render.publisher,
                overlay_owner_nonce: target.render.inventory.owner_nonce,
            }
        }

        fn commit_panorama_move_inventory(
            &self,
            mutate: impl FnOnce(&mut NativeUiSmokeLogicalInventory),
        ) {
            let mut state = lock_broker_state(&self.broker).unwrap();
            let render = state
                .renders
                .get_mut(&self.prepared.target.render.publisher)
                .unwrap();
            let mut logical = test_fixture_panorama_logical(
                &self._ui_smoke_owner,
                self.prepared
                    .target
                    .render
                    .inventory
                    .top_hover_activation
                    .unwrap(),
                Some(test_fixture_panorama_observation(true)),
            );
            mutate(&mut logical);
            render.inventory =
                NativeUiSmokeCommittedInventory::commit(Some(&render.inventory), logical);
        }

        fn prepare_panorama_move(&mut self) -> NativeUiSmokeNamedControlReceipt {
            self.commit_panorama_move_inventory(|_| {});
            let state = lock_broker_state(&self.broker).unwrap();
            let observed = named_control_after_move(&state, &self.mouse_receipt())
                .unwrap()
                .unwrap();
            let mut target = named_top_panorama_target_from_observation(&state, &observed).unwrap();
            target.kind = PreparedTargetKind::NamedTopPanoramaMove;
            let point = target.client_point;
            self.prepared.target = target;
            self.pump.event_x = point.x;
            self.pump.event_y = point.y;
            self.render.event_x = point.x;
            self.render.event_y = point.y;
            observed
        }
    }

    fn audio_test_logical(owner: &Arc<NativeUiSmokeOverlayOwner>) -> NativeUiSmokeLogicalInventory {
        NativeUiSmokeLogicalInventory::new(
            owner,
            None,
            None,
            NativeUiSmokePanoramaClassification::Unknown,
            false,
            false,
            false,
            2.0,
            400,
            240,
        )
        .with_audio_controls(
            vec![(
                NativeUiSmokeAudioControl::Row(0),
                test_fixture_panorama_observation(true),
            )],
            true,
        )
    }

    #[test]
    fn audio_control_recheck_accepts_identical_commits_and_unrelated_controls() {
        let fixture = ReceiptFixture::new();
        let mut state = lock_broker_state(&fixture.broker).unwrap();
        let key = fixture.prepared.target.render.publisher;
        state.renders.get_mut(&key).unwrap().inventory = NativeUiSmokeCommittedInventory::commit(
            None,
            audio_test_logical(&fixture._ui_smoke_owner),
        );
        let name = NativeUiSmokeAudioControl::Row(0);
        let (target, token) = coherent_audio_control_targets(&state, 0x100, name)
            .unwrap()
            .pop()
            .unwrap();
        let mut logical = audio_test_logical(&fixture._ui_smoke_owner);
        logical.audio_controls.push((
            NativeUiSmokeAudioControl::Button,
            test_fixture_panorama_observation(true),
        ));
        let render = state.renders.get_mut(&key).unwrap();
        let previous_serial = render.inventory.commit_serial;
        render.inventory =
            NativeUiSmokeCommittedInventory::commit(Some(&render.inventory), logical);
        assert_ne!(render.inventory.commit_serial, previous_serial);
        assert!(render.inventory.target_version > target.render.inventory.target_version);
        assert!(validate_audio_control_before_input(&state, 0x100, name, &target, token).is_ok());
    }

    #[test]
    fn audio_control_recheck_rejects_moved_replaced_or_ambiguous_targets() {
        for change in [
            "move",
            "resize_same_center",
            "clip",
            "layer",
            "sense",
            "disabled",
            "hidden_reappeared",
            "disabled_reenabled",
            "renamed",
            "dpi",
            "client_size",
            "source",
            "requested_source",
            "generation",
            "host_request",
            "host_epoch",
            "host_retired",
            "render_retired",
            "overlay_owner",
            "geometry",
            "geometry_version",
            "ambiguous",
        ] {
            let fixture = ReceiptFixture::new();
            let mut state = lock_broker_state(&fixture.broker).unwrap();
            let key = fixture.prepared.target.render.publisher;
            let host_key = fixture.prepared.target.host.publisher;
            state.renders.get_mut(&key).unwrap().inventory =
                NativeUiSmokeCommittedInventory::commit(
                    None,
                    audio_test_logical(&fixture._ui_smoke_owner),
                );
            let name = NativeUiSmokeAudioControl::Row(0);
            let (target, token) = coherent_audio_control_targets(&state, 0x100, name)
                .unwrap()
                .pop()
                .unwrap();
            let replacement_owner = allocate_overlay_owner();
            let mut logical = audio_test_logical(&fixture._ui_smoke_owner);
            let observation = &mut logical.audio_controls[0].1;
            match change {
                "move" => {
                    observation.rect = observation.rect.translate(egui::vec2(1.0, 0.0));
                    observation.interact_rect = observation.rect;
                }
                "resize_same_center" => {
                    observation.rect = observation.rect.shrink(1.0);
                    observation.interact_rect = observation.rect;
                }
                "clip" => observation.clip_rect = observation.clip_rect.shrink(1.0),
                "layer" => observation.layer_id.id = egui::Id::unique("replacement_layer"),
                "sense" => observation.sense = egui::Sense::hover(),
                "disabled" | "disabled_reenabled" => observation.enabled = false,
                "hidden_reappeared" => logical.audio_controls.clear(),
                "renamed" => logical.audio_controls[0].0 = NativeUiSmokeAudioControl::Row(1),
                "dpi" => logical.pixels_per_point = 1.5,
                "client_size" => logical.client_width += 1,
                "overlay_owner" => logical = audio_test_logical(&replacement_owner),
                _ => {}
            }
            let render = state.renders.get_mut(&key).unwrap();
            render.inventory =
                NativeUiSmokeCommittedInventory::commit(Some(&render.inventory), logical);
            if matches!(change, "hidden_reappeared" | "disabled_reenabled") {
                render.inventory = NativeUiSmokeCommittedInventory::commit(
                    Some(&render.inventory),
                    audio_test_logical(&fixture._ui_smoke_owner),
                );
            }
            match change {
                "source" => {
                    render.actual_source_epoch += 1;
                    fixture
                        .requested
                        .store(render.actual_source_epoch, Ordering::Release);
                }
                "requested_source" => fixture.requested.store(8, Ordering::Release),
                "generation" => render.generation += 1,
                "geometry" => render.geometry.region.origin_points[0] += 1.0,
                "geometry_version" => render.geometry_version += 1,
                "host_request" => state.hosts.get_mut(&host_key).unwrap().request += 1,
                "host_epoch" => state.hosts.get_mut(&host_key).unwrap().epoch += 1,
                "host_retired" => {
                    state.hosts.remove(&host_key);
                }
                "render_retired" => {
                    state.renders.remove(&key);
                }
                "ambiguous" => {
                    let mut duplicate = state.renders[&key].clone();
                    duplicate.publisher.nonce += 100;
                    state.renders.insert(duplicate.publisher, duplicate);
                }
                _ => {}
            }
            let error = validate_audio_control_before_input(&state, 0x100, name, &target, token)
                .unwrap_err();
            assert!(error.contains("changed before input"), "{change}: {error}");
        }
    }

    struct ButtonReceiptFixture {
        broker: Broker,
        requested: Arc<AtomicU64>,
        _ui_smoke_owner: Arc<NativeUiSmokeOverlayOwner>,
        prepared: NativeUiSmokePreparedButtonClick,
        metadata: NativeUiSmokeMessageMetadata,
    }

    impl ButtonReceiptFixture {
        fn new() -> Self {
            let broker = Broker::new();
            let requested = Arc::new(AtomicU64::new(7));
            let output = NativeUiSmokeOutputId(191);
            let host_key = PublisherKey { output, nonce: 192 };
            let render_key = PublisherKey { output, nonce: 193 };
            let windows = presenter_only(0x2200, 14);
            let ui_smoke_owner = allocate_overlay_owner();
            let top = NativeUiSmokeTargetArea::new(
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 36.0)),
                2.0,
                400,
                240,
            );
            let inventory = NativeUiSmokeCommittedInventory::commit(
                None,
                test_fixture_panorama_logical(
                    &ui_smoke_owner,
                    top,
                    Some(test_fixture_panorama_observation(true)),
                ),
            );
            let named_token = inventory
                .native_top_panorama
                .as_ref()
                .and_then(|named| named.token)
                .expect("enabled named target token");
            {
                let mut state = lock_broker_state(&broker).unwrap();
                state.hosts.insert(
                    host_key,
                    HostSnapshot {
                        publisher: host_key,
                        request: 13,
                        epoch: 14,
                        placement: NativeVideoPlacement::DetachedViewerChild,
                        owner_hwnd: 0x1100,
                        windows: HostWindowSet::from_contract(windows),
                    },
                );
                state.renders.insert(
                    render_key,
                    RenderSnapshot {
                        publisher: render_key,
                        requested_source_epoch: Arc::downgrade(&requested),
                        actual_source_epoch: 7,
                        generation: 14,
                        placement: NativeVideoPlacement::DetachedViewerChild,
                        owner_hwnd: 0x1100,
                        presenter_hwnd: 0x2200,
                        geometry: geometry(),
                        geometry_version: 4,
                        inventory,
                    },
                );
            }
            let target = {
                let state = lock_broker_state(&broker).unwrap();
                coherent_named_top_panorama_targets(&state, 0x1100, named_token)
                    .unwrap()
                    .pop()
                    .unwrap()
            };
            Self {
                broker,
                requested,
                _ui_smoke_owner: ui_smoke_owner,
                prepared: NativeUiSmokePreparedButtonClick {
                    target,
                    coordinate_tolerance: [1, 1],
                    host_incarnation: 5,
                    backend_token: 6,
                },
                metadata: NativeUiSmokeMessageMetadata {
                    token: 0x4234,
                    receiver_hwnd: 0x2200,
                    receiver_process_id: 71,
                    receiver_thread_id: 72,
                },
            }
        }

        fn begin_up_before_wndproc(&self, gesture_id: u64) {
            let mut state = lock_broker_state(&self.broker).unwrap();
            state.pending = Some(PendingStep {
                token: self.metadata.token,
                target: self.prepared.target.clone(),
                pump_actual_point: Some([
                    self.prepared.target.client_point.x,
                    self.prepared.target.client_point.y,
                ]),
                render_actual_point: None,
                coordinate_tolerance: self.prepared.coordinate_tolerance,
                kind: PendingStepKind::ButtonUp { gesture_id },
                wndproc_state_confirmed: false,
                button_dispatch_claimed: false,
                metadata: None,
                app_tail: None,
                pointer_released: false,
                drag_latches_released: false,
                failure: None,
            });
        }

        fn begin_up(&self, gesture_id: u64) {
            self.begin_up_before_wndproc(gesture_id);
            record_wndproc_button_identity_in(
                &self.broker,
                Some(self.metadata),
                NativeUiSmokeInputKind::LeftButtonUp,
            );
            record_wndproc_button_state_in(
                &self.broker,
                Some(self.metadata),
                NativeUiSmokeInputKind::LeftButtonUp,
                true,
            );
        }

        fn pending(&self) -> MutexGuard<'_, BrokerState> {
            lock_broker_state(&self.broker).unwrap()
        }
    }

    #[test]
    fn button_identity_is_stamped_before_async_claim_but_semantic_state_gates_completion() {
        let fixture = ButtonReceiptFixture::new();
        fixture.begin_up_before_wndproc(30);
        assert!(claim_presented_button_dispatch_in(&fixture.broker, fixture.metadata).is_none());

        record_wndproc_button_identity_in(
            &fixture.broker,
            Some(fixture.metadata),
            NativeUiSmokeInputKind::LeftButtonUp,
        );
        {
            let state = fixture.pending();
            let step = state.pending.as_ref().unwrap();
            assert_eq!(step.metadata, Some(fixture.metadata));
            assert!(!step.wndproc_state_confirmed);
        }
        assert!(claim_presented_button_dispatch_in(&fixture.broker, fixture.metadata).is_some());

        let point = fixture.prepared.target.client_point;
        record_render_receipt_in(
            &fixture.broker,
            fixture.metadata,
            NativeUiSmokeRenderReceipt {
                output: fixture.prepared.target.render.publisher.output,
                actual_source_epoch: 7,
                generation: 14,
                placement: NativeVideoPlacement::DetachedViewerChild,
                owner_hwnd: 0x1100,
                presenter_hwnd: 0x2200,
                geometry: geometry(),
                geometry_version: 4,
                raw_forwarded: false,
                source: NativeVideoWindowSource::Presenter,
                event_x: point.x,
                event_y: point.y,
                input_kind: NativeUiSmokeInputKind::LeftButtonUp,
                event_count: 1,
                pointer_released: true,
                drag_latches_released: true,
            },
        );
        {
            let state = fixture.pending();
            assert!(
                !button_delivery_receipts_ready(state.pending.as_ref().unwrap(), false),
                "an async render/App path cannot complete before WndProc confirms capture release"
            );
        }

        record_wndproc_button_state_in(
            &fixture.broker,
            Some(fixture.metadata),
            NativeUiSmokeInputKind::LeftButtonUp,
            true,
        );
        let state = fixture.pending();
        assert!(button_delivery_receipts_ready(
            state.pending.as_ref().unwrap(),
            false
        ));
    }

    #[test]
    fn button_up_requires_exact_wndproc_metadata_before_claiming_the_producer() {
        let fixture = ButtonReceiptFixture::new();
        fixture.begin_up(31);

        let unrelated = NativeUiSmokeMessageMetadata {
            token: fixture.metadata.token,
            receiver_thread_id: fixture.metadata.receiver_thread_id + 1,
            ..fixture.metadata
        };
        assert!(claim_presented_button_dispatch_in(&fixture.broker, unrelated).is_none());
        assert!(
            !fixture
                .pending()
                .pending
                .as_ref()
                .unwrap()
                .button_dispatch_claimed
        );

        let dispatch = claim_presented_button_dispatch_in(&fixture.broker, fixture.metadata)
            .expect("exact Response producer attribution");
        assert_eq!(dispatch.gesture_id, 31);
        assert_eq!(dispatch.step_token, fixture.metadata.token);
        assert_eq!(dispatch.output, NativeUiSmokeOutputId(191));
        assert_eq!(dispatch.source_epoch, 7);
        assert!(
            fixture
                .pending()
                .pending
                .as_ref()
                .unwrap()
                .button_dispatch_claimed
        );
    }

    #[test]
    fn button_up_render_receipt_requires_the_exact_response_dispatch_claim() {
        let fixture = ButtonReceiptFixture::new();
        fixture.begin_up(32);
        let point = fixture.prepared.target.client_point;
        let receipt = NativeUiSmokeRenderReceipt {
            output: fixture.prepared.target.render.publisher.output,
            actual_source_epoch: 7,
            generation: 14,
            placement: NativeVideoPlacement::DetachedViewerChild,
            owner_hwnd: 0x1100,
            presenter_hwnd: 0x2200,
            geometry: geometry(),
            geometry_version: 4,
            raw_forwarded: false,
            source: NativeVideoWindowSource::Presenter,
            event_x: point.x,
            event_y: point.y,
            input_kind: NativeUiSmokeInputKind::LeftButtonUp,
            event_count: 1,
            pointer_released: true,
            drag_latches_released: true,
        };
        record_render_receipt_in(&fixture.broker, fixture.metadata, receipt);
        assert!(
            fixture
                .pending()
                .pending
                .as_ref()
                .unwrap()
                .failure
                .is_some(),
            "an Up render must not complete from an unclaimed frame command"
        );

        let accepted = ButtonReceiptFixture::new();
        accepted.begin_up(33);
        assert!(claim_presented_button_dispatch_in(&accepted.broker, accepted.metadata).is_some());
        record_render_receipt_in(&accepted.broker, accepted.metadata, receipt);
        let state = accepted.pending();
        let step = state.pending.as_ref().unwrap();
        assert_eq!(step.failure, None);
        assert_eq!(step.render_actual_point, Some([point.x, point.y]));
        assert!(step.pointer_released);
        assert!(step.drag_latches_released);
    }

    #[test]
    fn app_dispatch_accepts_only_the_exact_none_to_one_zoom_transition() {
        let fixture = ButtonReceiptFixture::new();
        fixture.begin_up(34);
        let dispatch =
            claim_presented_button_dispatch_in(&fixture.broker, fixture.metadata).unwrap();
        record_button_app_dispatch_in(
            &fixture.broker,
            dispatch,
            Some(dispatch.output),
            dispatch.source_epoch,
            true,
            NativeUiSmokeAppEffect {
                panorama_active: false,
                video_zoom_scale: None,
            },
            NativeUiSmokeAppEffect {
                panorama_active: false,
                video_zoom_scale: Some(1.0),
            },
        );
        let state = fixture.pending();
        assert_eq!(
            state.pending.as_ref().unwrap().app_tail,
            Some(NativeUiSmokeAppEffect {
                panorama_active: false,
                video_zoom_scale: Some(1.0),
            })
        );
        assert_eq!(state.pending.as_ref().unwrap().failure, None);

        let wrong_before = ButtonReceiptFixture::new();
        wrong_before.begin_up(35);
        let dispatch =
            claim_presented_button_dispatch_in(&wrong_before.broker, wrong_before.metadata)
                .unwrap();
        record_button_app_dispatch_in(
            &wrong_before.broker,
            dispatch,
            Some(dispatch.output),
            dispatch.source_epoch,
            true,
            NativeUiSmokeAppEffect {
                panorama_active: false,
                video_zoom_scale: Some(1.0),
            },
            NativeUiSmokeAppEffect {
                panorama_active: false,
                video_zoom_scale: None,
            },
        );
        let state = wrong_before.pending();
        assert!(state.pending.as_ref().unwrap().app_tail.is_none());
        assert!(state.pending.as_ref().unwrap().failure.is_some());
    }

    #[test]
    fn app_dispatch_rejects_wrong_output_source_or_normal_handler_gate() {
        let wrong_output = ButtonReceiptFixture::new();
        wrong_output.begin_up(36);
        let dispatch =
            claim_presented_button_dispatch_in(&wrong_output.broker, wrong_output.metadata)
                .unwrap();
        record_button_app_dispatch_in(
            &wrong_output.broker,
            dispatch,
            None,
            dispatch.source_epoch,
            true,
            NativeUiSmokeAppEffect {
                panorama_active: false,
                video_zoom_scale: None,
            },
            NativeUiSmokeAppEffect {
                panorama_active: false,
                video_zoom_scale: Some(1.0),
            },
        );
        assert!(
            wrong_output
                .pending()
                .pending
                .as_ref()
                .unwrap()
                .failure
                .is_some()
        );

        let stale_source = ButtonReceiptFixture::new();
        stale_source.begin_up(37);
        let dispatch =
            claim_presented_button_dispatch_in(&stale_source.broker, stale_source.metadata)
                .unwrap();
        stale_source.requested.store(8, Ordering::Release);
        record_button_app_dispatch_in(
            &stale_source.broker,
            dispatch,
            Some(dispatch.output),
            dispatch.source_epoch,
            true,
            NativeUiSmokeAppEffect {
                panorama_active: false,
                video_zoom_scale: None,
            },
            NativeUiSmokeAppEffect {
                panorama_active: false,
                video_zoom_scale: Some(1.0),
            },
        );
        assert!(
            stale_source
                .pending()
                .pending
                .as_ref()
                .unwrap()
                .failure
                .is_some()
        );

        let gate_rejected = ButtonReceiptFixture::new();
        gate_rejected.begin_up(38);
        let dispatch =
            claim_presented_button_dispatch_in(&gate_rejected.broker, gate_rejected.metadata)
                .unwrap();
        record_button_app_dispatch_rejected_in(
            &gate_rejected.broker,
            dispatch,
            "normal handler gate rejected exact dispatch",
        );
        assert_eq!(
            gate_rejected
                .pending()
                .pending
                .as_ref()
                .unwrap()
                .failure
                .as_deref(),
            Some("normal handler gate rejected exact dispatch")
        );
    }

    #[test]
    fn geometry_point_uses_the_published_pixels_per_point_once() {
        let point = geometry().client_point([0.25, 0.5]).unwrap();
        assert_eq!((point.x, point.y), (70, 100));
    }

    #[test]
    fn coherent_target_accepts_initial_zero_and_rejects_one_sided_advance() {
        let requested = Arc::new(AtomicU64::new(0));
        let ui_smoke_owner = allocate_overlay_owner();
        let output = NativeUiSmokeOutputId(1);
        let host_key = PublisherKey { output, nonce: 1 };
        let render_key = PublisherKey { output, nonce: 2 };
        let mut state = isolated_state();
        state.hosts.insert(
            host_key,
            HostSnapshot {
                publisher: host_key,
                request: 1,
                epoch: 4,
                placement: NativeVideoPlacement::DetachedViewerChild,
                owner_hwnd: 0x100,
                windows: HostWindowSet::from_contract(presenter_only(0x200, 4)),
            },
        );
        state.renders.insert(
            render_key,
            RenderSnapshot {
                publisher: render_key,
                requested_source_epoch: Arc::downgrade(&requested),
                actual_source_epoch: 0,
                generation: 4,
                placement: NativeVideoPlacement::DetachedViewerChild,
                owner_hwnd: 0x100,
                presenter_hwnd: 0x200,
                geometry: geometry(),
                geometry_version: 1,
                inventory: test_inventory(&ui_smoke_owner),
            },
        );
        assert_eq!(
            coherent_targets(&state, 0x100, [0.5, 0.5]).unwrap().len(),
            1
        );
        requested.store(1, Ordering::Release);
        assert!(
            coherent_targets(&state, 0x100, [0.5, 0.5])
                .unwrap()
                .is_empty()
        );
        requested.store(0, Ordering::Release);
        state
            .renders
            .get_mut(&render_key)
            .unwrap()
            .actual_source_epoch = 1;
        assert!(
            coherent_targets(&state, 0x100, [0.5, 0.5])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn target_wait_failure_keeps_phase_counts_and_pair_predicates() {
        let fixture = ReceiptFixture::with_source_epoch(0);
        fixture.requested.store(1, Ordering::Release);
        let error = match wait_for_target(
            &fixture.broker,
            0x100,
            [0.5, 0.5],
            PreparedTargetKind::Canvas,
            Instant::now() + Duration::from_secs(1),
            &mut || Err("fresh owner validation deadline".to_string()),
        ) {
            Ok(_) => panic!("a failed owner barrier must not return a target"),
            Err(error) => error,
        };
        assert!(error.contains("phase=after_candidate_scan"));
        assert!(error.contains("scan_count=1; last_scan_candidate_count=0"));
        assert!(error.contains("owner_validation_attempts=1; owner_validation_completed=0"));
        assert!(error.contains("requested_state=value(1),actual=0,source=Some(false)"));
        assert!(error.contains("geometry=Some(true),point=Some(true),coherent=false"));

        fixture.requested.store(0, Ordering::Release);
        let error = match wait_for_target(
            &fixture.broker,
            0x100,
            [0.5, 0.5],
            PreparedTargetKind::Canvas,
            Instant::now() + Duration::from_secs(1),
            &mut || Err("fresh owner validation deadline".to_string()),
        ) {
            Ok(_) => panic!("a failed owner barrier must not return a target"),
            Err(error) => error,
        };
        assert!(error.contains("scan_count=1; last_scan_candidate_count=1"));
        assert!(error.contains("requested_state=value(0),actual=0,source=Some(true)"));
        assert!(error.contains("geometry=Some(true),point=Some(true),coherent=true"));
    }

    #[test]
    fn target_wait_diagnostic_distinguishes_unchecked_and_expired_requested_source() {
        let fixture = ReceiptFixture::new();
        let mut state = lock_broker_state(&fixture.broker).unwrap();
        let host_output = state.hosts.values().next().unwrap().publisher.output;
        let render = state.renders.values_mut().next().unwrap();
        render.publisher.output = NativeUiSmokeOutputId(host_output.0 + 1);
        render.requested_source_epoch = Weak::new();

        let diagnostic = target_wait_diagnostic_from_state(&state, 0x100, [0.5, 0.5]);
        assert!(diagnostic.contains("requested_state=not_evaluated"));
        assert!(diagnostic.contains("source=None,geometry=None,point=None"));

        state.renders.values_mut().next().unwrap().publisher.output = host_output;
        let diagnostic = target_wait_diagnostic_from_state(&state, 0x100, [0.5, 0.5]);
        assert!(diagnostic.contains("requested_state=expired"));
        assert!(diagnostic.contains("source=Some(false),geometry=Some(true),point=Some(true)"));
    }

    #[test]
    fn owner_validation_error_keeps_the_static_callsite_phase() {
        let error = validate_owner_for_phase(
            &mut || Err("fresh owner validation failed".to_string()),
            "send_pending_immediately_before_send_input",
        )
        .expect_err("owner validation failure must remain terminal");
        assert!(error.contains("fresh owner validation failed"));
        assert!(
            error.contains("owner_validation_phase=send_pending_immediately_before_send_input")
        );
    }

    #[test]
    fn target_wait_diagnostic_bounds_host_render_and_pair_details() {
        let requested = Arc::new(AtomicU64::new(7));
        let ui_smoke_owner = allocate_overlay_owner();
        let mut state = isolated_state();
        for index in 0..6_u64 {
            let output = NativeUiSmokeOutputId(index + 1);
            let generation = index + 10;
            let presenter_hwnd = 0x200 + index;
            let host_key = PublisherKey {
                output,
                nonce: index + 20,
            };
            let render_key = PublisherKey {
                output,
                nonce: index + 30,
            };
            state.hosts.insert(
                host_key,
                HostSnapshot {
                    publisher: host_key,
                    request: index + 40,
                    epoch: generation,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x100,
                    windows: HostWindowSet::from_contract(presenter_only(
                        presenter_hwnd,
                        generation,
                    )),
                },
            );
            state.renders.insert(
                render_key,
                RenderSnapshot {
                    publisher: render_key,
                    requested_source_epoch: Arc::downgrade(&requested),
                    actual_source_epoch: 7,
                    generation,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x100,
                    presenter_hwnd,
                    geometry: geometry(),
                    geometry_version: 1,
                    inventory: test_inventory(&ui_smoke_owner),
                },
            );
        }

        let diagnostic = target_wait_diagnostic_from_state(&state, 0x100, [0.5, 0.5]);
        assert!(diagnostic.contains("hosts=6,renders=6,pair_space=36,pairs_sampled=8"));
        assert_eq!(diagnostic.matches("host[").count(), 4);
        assert_eq!(diagnostic.matches("render[").count(), 4);
        assert_eq!(diagnostic.matches("pair[h=").count(), 8);
        assert!(diagnostic.contains("hosts_omitted=2"));
        assert!(diagnostic.contains("renders_omitted=2"));
        assert!(diagnostic.contains("pairs_omitted=28"));
    }

    #[test]
    fn old_publisher_does_not_replace_a_new_live_candidate() {
        let requested = Arc::new(AtomicU64::new(7));
        let ui_smoke_owner = allocate_overlay_owner();
        let output_old = NativeUiSmokeOutputId(1);
        let output_new = NativeUiSmokeOutputId(2);
        let mut state = isolated_state();
        for (output, base) in [(output_old, 10), (output_new, 20)] {
            let host_key = PublisherKey {
                output,
                nonce: base,
            };
            let render_key = PublisherKey {
                output,
                nonce: base + 1,
            };
            state.hosts.insert(
                host_key,
                HostSnapshot {
                    publisher: host_key,
                    request: base,
                    epoch: 4,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x100,
                    windows: HostWindowSet::from_contract(presenter_only(0x200 + base, 4)),
                },
            );
            state.renders.insert(
                render_key,
                RenderSnapshot {
                    publisher: render_key,
                    requested_source_epoch: Arc::downgrade(&requested),
                    actual_source_epoch: 7,
                    generation: 4,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x100,
                    presenter_hwnd: 0x200 + base,
                    geometry: geometry(),
                    geometry_version: 1,
                    inventory: test_inventory(&ui_smoke_owner),
                },
            );
        }
        assert_eq!(
            coherent_targets(&state, 0x100, [0.5, 0.5]).unwrap().len(),
            2,
            "two live outputs for one parent must be rejected as ambiguous"
        );
        state.hosts.retain(|key, _| key.output != output_old);
        assert_eq!(
            coherent_targets(&state, 0x100, [0.5, 0.5]).unwrap().len(),
            1,
            "a late old render publication cannot replace the new output"
        );
    }

    #[test]
    fn same_geometry_keeps_version_while_a_resize_advances_it() {
        let requested = Arc::new(AtomicU64::new(3));
        let ui_smoke_owner = allocate_overlay_owner();
        let inventory = test_inventory(&ui_smoke_owner);
        let publisher = NativeUiSmokeRenderPublisher::new(
            NativeUiSmokeOutputId(NEXT_OUTPUT_ID.fetch_add(1, Ordering::Relaxed)),
            &requested,
        );
        let first = publisher
            .publish(
                3,
                9,
                NativeVideoPlacement::DetachedViewerChild,
                1,
                2,
                geometry(),
                inventory.clone(),
            )
            .unwrap();
        let same = publisher
            .publish(
                3,
                9,
                NativeVideoPlacement::DetachedViewerChild,
                1,
                2,
                geometry(),
                inventory.clone(),
            )
            .unwrap();
        let mut resized = geometry();
        resized.client_width += 1;
        let changed = publisher
            .publish(
                3,
                9,
                NativeVideoPlacement::DetachedViewerChild,
                1,
                2,
                resized,
                inventory,
            )
            .unwrap();
        assert_eq!(first, same);
        assert_eq!(changed, same + 1);
    }

    #[test]
    fn both_receipt_orders_require_the_second_route_before_completion() {
        for source_epoch in [0, 7] {
            for render_first in [false, true] {
                let fixture = ReceiptFixture::with_source_epoch(source_epoch);
                fixture.begin();
                if render_first {
                    record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
                } else {
                    record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
                }
                assert_eq!(fixture.completion().unwrap(), None);

                if render_first {
                    record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
                } else {
                    record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
                }
                assert_eq!(
                    fixture.completion().unwrap(),
                    Some([fixture.pump.event_x, fixture.pump.event_y])
                );
            }
        }
    }

    #[test]
    fn initial_zero_receipts_reject_a_requested_source_advance_mid_step() {
        for render_first in [false, true] {
            let fixture = ReceiptFixture::with_source_epoch(0);
            fixture.begin();
            if render_first {
                record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
            } else {
                record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
            }
            fixture.requested.store(1, Ordering::Release);
            if render_first {
                record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
            } else {
                record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
            }
            assert!(
                fixture.completion().is_err(),
                "a one-sided source advance must invalidate zero-epoch completion"
            );
        }
    }

    #[test]
    fn completion_rejects_source_geometry_or_overlay_owner_change_after_the_first_receipt() {
        for changed in ["requested", "actual", "geometry", "overlay_owner"] {
            let fixture = ReceiptFixture::new();
            let replacement_owner = allocate_overlay_owner();
            fixture.begin();
            record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
            match changed {
                "requested" => fixture.requested.store(8, Ordering::Release),
                "actual" => {
                    let mut state = lock_broker_state(&fixture.broker).unwrap();
                    state
                        .renders
                        .get_mut(&fixture.prepared.target.render.publisher)
                        .unwrap()
                        .actual_source_epoch = 8;
                }
                "geometry" => {
                    let mut state = lock_broker_state(&fixture.broker).unwrap();
                    let render = state
                        .renders
                        .get_mut(&fixture.prepared.target.render.publisher)
                        .unwrap();
                    render.geometry.client_width += 1;
                    render.geometry_version += 1;
                }
                "overlay_owner" => {
                    let mut state = lock_broker_state(&fixture.broker).unwrap();
                    state
                        .renders
                        .get_mut(&fixture.prepared.target.render.publisher)
                        .unwrap()
                        .inventory = test_inventory(&replacement_owner);
                }
                _ => unreachable!(),
            }
            record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
            assert!(
                fixture.completion().unwrap_err().contains("target changed"),
                "change kind {changed} must invalidate final completion"
            );
        }
    }

    #[test]
    fn publisher_retirement_is_scoped_and_new_same_owner_candidate_is_ambiguous() {
        let current = ReceiptFixture::new();
        current.begin();
        retire_host_publisher_in(&current.broker, current.prepared.target.host.publisher).unwrap();
        assert!(
            current
                .completion()
                .unwrap_err()
                .contains("publisher retired")
        );

        let unrelated = ReceiptFixture::new();
        unrelated.begin();
        let unrelated_key = PublisherKey {
            output: NativeUiSmokeOutputId(700),
            nonce: 701,
        };
        {
            let mut state = lock_broker_state(&unrelated.broker).unwrap();
            state.hosts.insert(
                unrelated_key,
                HostSnapshot {
                    publisher: unrelated_key,
                    request: 9,
                    epoch: 10,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x900,
                    windows: HostWindowSet::from_contract(presenter_only(0xa00, 10)),
                },
            );
        }
        retire_host_publisher_in(&unrelated.broker, unrelated_key).unwrap();
        record_pump_receipt_in(&unrelated.broker, unrelated.metadata, unrelated.pump);
        record_render_receipt_in(&unrelated.broker, unrelated.metadata, unrelated.render);
        assert!(unrelated.completion().unwrap().is_some());

        let ambiguous = ReceiptFixture::new();
        ambiguous.begin();
        let output = NativeUiSmokeOutputId(800);
        let host_key = PublisherKey { output, nonce: 801 };
        let render_key = PublisherKey { output, nonce: 802 };
        {
            let mut state = lock_broker_state(&ambiguous.broker).unwrap();
            state.hosts.insert(
                host_key,
                HostSnapshot {
                    publisher: host_key,
                    request: 11,
                    epoch: 12,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x100,
                    windows: HostWindowSet::from_contract(presenter_only(0xb00, 12)),
                },
            );
            state.renders.insert(
                render_key,
                RenderSnapshot {
                    publisher: render_key,
                    requested_source_epoch: Arc::downgrade(&ambiguous.requested),
                    actual_source_epoch: 7,
                    generation: 12,
                    placement: NativeVideoPlacement::DetachedViewerChild,
                    owner_hwnd: 0x100,
                    presenter_hwnd: 0xb00,
                    geometry: geometry(),
                    geometry_version: 1,
                    inventory: test_inventory(&ambiguous._ui_smoke_owner),
                },
            );
        }
        record_pump_receipt_in(&ambiguous.broker, ambiguous.metadata, ambiguous.pump);
        record_render_receipt_in(&ambiguous.broker, ambiguous.metadata, ambiguous.render);
        assert!(
            ambiguous
                .completion()
                .unwrap_err()
                .contains("target changed")
        );
    }

    #[test]
    fn receipt_identity_failure_is_sticky_when_a_matching_receipt_arrives_later() {
        let fixture = ReceiptFixture::new();
        fixture.begin();
        let mut wrong_metadata = fixture.metadata;
        wrong_metadata.receiver_hwnd += 1;
        record_pump_receipt_in(&fixture.broker, wrong_metadata, fixture.pump);
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        assert!(fixture.completion().unwrap_err().contains("pump receipt"));

        record_render_failure_in(
            &fixture.broker,
            fixture.metadata,
            "later render error must not replace the first failure".into(),
        );
        assert!(fixture.completion().unwrap_err().contains("pump receipt"));
    }

    #[test]
    fn render_failure_remains_terminal_after_both_matching_receipts() {
        let fixture = ReceiptFixture::new();
        fixture.begin();
        record_render_failure_in(
            &fixture.broker,
            fixture.metadata,
            "overlay handler rejected the tagged batch".into(),
        );
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        assert!(
            fixture
                .completion()
                .unwrap_err()
                .contains("overlay handler rejected")
        );
    }

    #[test]
    fn actual_point_and_presenter_source_are_required_on_both_routes() {
        let wrong_point = ReceiptFixture::new();
        wrong_point.begin();
        let mut pump = wrong_point.pump;
        pump.event_x += 20;
        record_pump_receipt_in(&wrong_point.broker, wrong_point.metadata, pump);
        assert!(
            wrong_point
                .completion()
                .unwrap_err()
                .contains("pump receipt")
        );

        let wrong_source = ReceiptFixture::new();
        wrong_source.begin();
        let mut render = wrong_source.render;
        render.source = NativeVideoWindowSource::Hud;
        record_render_receipt_in(&wrong_source.broker, wrong_source.metadata, render);
        assert!(
            wrong_source
                .completion()
                .unwrap_err()
                .contains("render receipt")
        );

        let disagreement = ReceiptFixture::new();
        disagreement.begin();
        record_pump_receipt_in(
            &disagreement.broker,
            disagreement.metadata,
            disagreement.pump,
        );
        let mut render = disagreement.render;
        render.event_x += 1;
        record_render_receipt_in(&disagreement.broker, disagreement.metadata, render);
        assert!(
            disagreement
                .completion()
                .unwrap_err()
                .contains("render receipt")
        );
    }

    #[test]
    fn pending_operation_runs_without_the_broker_lock_and_cleans_up_on_error() {
        let fixture = ReceiptFixture::new();
        let mut validation_calls = 0;
        let target = wait_for_target(
            &fixture.broker,
            0x100,
            [0.5, 0.5],
            PreparedTargetKind::Canvas,
            Instant::now() + Duration::from_millis(20),
            &mut || {
                let guard = fixture
                    .broker
                    .state
                    .try_lock()
                    .map_err(|_| "owner validation ran under the broker lock".to_string())?;
                drop(guard);
                validation_calls += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            target.host.publisher,
            fixture.prepared.target.host.publisher
        );
        assert!(validation_calls > 0);

        fixture.begin();
        let result: Result<(), String> =
            run_pending_step(&fixture.broker, fixture.metadata.token, || {
                let guard = fixture
                    .broker
                    .state
                    .try_lock()
                    .map_err(|_| "owner validation ran under the broker lock".to_string())?;
                drop(guard);
                Err("owner validation interrupted the step".into())
            });
        assert!(result.unwrap_err().contains("interrupted"));
        assert!(
            lock_broker_state(&fixture.broker)
                .unwrap()
                .pending
                .is_none()
        );
    }

    #[test]
    fn ready_target_cannot_be_returned_after_the_absolute_deadline() {
        let fixture = ReceiptFixture::new();
        let result = wait_for_target(
            &fixture.broker,
            0x100,
            [0.5, 0.5],
            PreparedTargetKind::Canvas,
            Instant::now() + Duration::from_millis(1),
            &mut || {
                std::thread::sleep(Duration::from_millis(5));
                Ok(())
            },
        );
        let error = match result {
            Ok(_) => panic!("a ready candidate must still respect the shared deadline"),
            Err(error) => error,
        };
        assert!(error.contains("deadline expired"));
    }

    #[test]
    fn complete_receipts_cannot_be_returned_after_the_absolute_deadline() {
        let fixture = ReceiptFixture::new();
        fixture.begin();
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        record_render_receipt_in(&fixture.broker, fixture.metadata, fixture.render);
        let error = wait_for_receipts(
            &fixture.broker,
            fixture.metadata.token,
            &fixture.prepared,
            Instant::now() + Duration::from_millis(1),
            &mut || {
                std::thread::sleep(Duration::from_millis(5));
                Ok(())
            },
        )
        .expect_err("complete receipts must still respect the shared deadline");
        assert!(error.contains("deadline expired"));
    }

    #[test]
    fn receipt_owner_failure_keeps_pending_route_evidence_before_cleanup() {
        let fixture = ReceiptFixture::new();
        fixture.begin();
        record_pump_receipt_in(&fixture.broker, fixture.metadata, fixture.pump);
        let error = wait_for_receipts(
            &fixture.broker,
            fixture.metadata.token,
            &fixture.prepared,
            Instant::now() + Duration::from_secs(1),
            &mut || {
                let mut state = lock_broker_state(&fixture.broker)?;
                state.pending.as_mut().unwrap().failure =
                    Some("render failed while owner callback ran".to_string());
                Err("fresh owner validation failed".to_string())
            },
        )
        .expect_err("owner failure must stop receipt completion");
        assert!(error.contains("owner_validation_phase=receipt_wait_after_state_scan"));
        assert!(error.contains("expected_token=0x1234,pending_token=0x1234"));
        assert!(error.contains("requested=(120,100),tolerance=(1,1)"));
        assert!(error.contains("pump_actual=(120,100),render_actual=none"));
        assert!(error.contains("failure=render failed while owner callback ran"));
        assert!(
            lock_broker_state(&fixture.broker)
                .unwrap()
                .pending
                .is_some()
        );
    }

    #[test]
    fn step_token_allocator_stays_in_the_32_bit_prefix_range_and_exhausts_permanently() {
        let first_serial = AtomicU32::new(STEP_TOKEN_SERIAL_MIN);
        let first = allocate_step_token_in(&first_serial).unwrap();
        assert_eq!(first, STEP_TOKEN_PREFIX | 1);
        assert_eq!(first_serial.load(Ordering::Relaxed), 2);
        assert_eq!(first & !(STEP_TOKEN_SERIAL_MAX as usize), STEP_TOKEN_PREFIX);
        assert!(u32::try_from(first).is_ok());

        let last_serial = AtomicU32::new(STEP_TOKEN_SERIAL_MAX);
        let last = allocate_step_token_in(&last_serial).unwrap();
        assert_eq!(last, STEP_TOKEN_PREFIX | STEP_TOKEN_SERIAL_MAX as usize);
        assert_eq!(
            last_serial.load(Ordering::Relaxed),
            STEP_TOKEN_SERIAL_EXHAUSTED
        );
        let first_error = allocate_step_token_in(&last_serial).unwrap_err();
        let second_error = allocate_step_token_in(&last_serial).unwrap_err();
        assert!(first_error.contains("exhausted"));
        assert_eq!(second_error, first_error);
        assert_eq!(
            last_serial.load(Ordering::Relaxed),
            STEP_TOKEN_SERIAL_EXHAUSTED
        );

        let invalid_zero = AtomicU32::new(0);
        assert!(allocate_step_token_in(&invalid_zero).is_err());
        assert_eq!(invalid_zero.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn concurrent_step_token_allocation_is_unique_and_in_range() {
        const THREADS: usize = 8;
        const TOKENS_PER_THREAD: usize = 128;
        let next_serial = Arc::new(AtomicU32::new(STEP_TOKEN_SERIAL_MIN));
        let handles = (0..THREADS)
            .map(|_| {
                let next_serial = Arc::clone(&next_serial);
                std::thread::spawn(move || {
                    (0..TOKENS_PER_THREAD)
                        .map(|_| allocate_step_token_in(&next_serial).unwrap())
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>();
        let mut tokens = handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(tokens.len(), THREADS * TOKENS_PER_THREAD);
        assert!(tokens.iter().all(|token| {
            *token & !(STEP_TOKEN_SERIAL_MAX as usize) == STEP_TOKEN_PREFIX
                && (*token & STEP_TOKEN_SERIAL_MAX as usize) != 0
                && u32::try_from(*token).is_ok()
        }));
        tokens.sort_unstable();
        tokens.dedup();
        assert_eq!(tokens.len(), THREADS * TOKENS_PER_THREAD);
    }

    #[test]
    fn failed_active_step_cas_burns_the_allocated_serial() {
        let next_serial = AtomicU32::new(STEP_TOKEN_SERIAL_MIN);
        let occupied = STEP_TOKEN_PREFIX | 99;
        let active = AtomicUsize::new(occupied);

        let error = begin_active_step_token_in(&next_serial, &active).unwrap_err();
        assert!(error.contains("already active"));
        assert_eq!(active.load(Ordering::Acquire), occupied);
        assert_eq!(next_serial.load(Ordering::Relaxed), 2);

        active.store(0, Ordering::Release);
        let next = begin_active_step_token_in(&next_serial, &active).unwrap();
        assert_eq!(next, STEP_TOKEN_PREFIX | 2);
        assert_ne!(next, STEP_TOKEN_PREFIX | 1);
        assert_eq!(active.load(Ordering::Acquire), next);
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn truncated_low_32_bits_do_not_match_an_old_large_token() {
        let old_large_token = 0x4d49_5653_0000_0001usize;
        let truncated_extra_info = old_large_token as u32 as usize;
        assert_eq!(truncated_extra_info, 1);
        assert!(
            message_metadata_from_values(old_large_token, truncated_extra_info, 0x200).is_none()
        );
    }

    #[test]
    fn an_old_packet_cannot_complete_the_next_step() {
        let mut fixture = ReceiptFixture::new();
        let old_token = STEP_TOKEN_PREFIX | 1;
        let current_token = STEP_TOKEN_PREFIX | 2;
        fixture.metadata.token = current_token;
        fixture.begin();

        let old_metadata = NativeUiSmokeMessageMetadata {
            token: old_token,
            receiver_hwnd: fixture.metadata.receiver_hwnd,
            receiver_process_id: fixture.metadata.receiver_process_id,
            receiver_thread_id: fixture.metadata.receiver_thread_id,
        };
        record_pump_receipt_in(&fixture.broker, old_metadata, fixture.pump);
        record_render_receipt_in(&fixture.broker, old_metadata, fixture.render);

        let state = lock_broker_state(&fixture.broker).unwrap();
        let pending = state.pending.as_ref().unwrap();
        assert_eq!(pending.token, current_token);
        assert_eq!(pending.pump_actual_point, None);
        assert_eq!(pending.render_actual_point, None);
        assert_eq!(pending.failure, None);
        drop(state);
        assert_eq!(fixture.completion().unwrap(), None);
        assert!(message_metadata_from_values(current_token, old_token, 0x200).is_none());
    }

    #[test]
    fn wndproc_trace_preserves_entry_and_match_extra_info_without_weakening_the_token_match() {
        let token = STEP_TOKEN_PREFIX | 1;
        let trace = Mutex::new(WndProcTraceState::default());
        let active = AtomicUsize::new(token);
        let unavailable = AtomicUsize::new(0);
        begin_wndproc_trace_in(&trace, &unavailable, token);
        record_wndproc_trace_in(
            &trace,
            &active,
            &unavailable,
            NativeUiSmokeMessageEntry {
                message: WM_MOUSEMOVE,
                stage: "match",
                active_token: token,
                extra_info: token,
            },
            token,
            1,
            0x200,
            504,
            432,
        );

        let snapshot = snapshot_wndproc_trace_in(&trace, token, || active.load(Ordering::Acquire));
        let WndProcTraceSnapshot::Available {
            len,
            overflow,
            records,
        } = snapshot
        else {
            panic!("trace was not available: {snapshot:?}");
        };
        assert_eq!(len, 1);
        assert_eq!(overflow, 0);
        assert_eq!(
            records[0],
            Some(WndProcTraceRecord {
                message: WM_MOUSEMOVE,
                stage: "match",
                tick_ms: records[0].unwrap().tick_ms,
                entry_active_token: token,
                match_active_token: token,
                receiver_hwnd: 0x200,
                event_x: 504,
                event_y: 432,
                entry_extra_info: token,
                match_extra_info: 1,
            })
        );
        assert_eq!(unavailable.load(Ordering::Relaxed), 0);
        assert!(message_metadata_from_values(token, token, 0x200).is_some());
        assert!(message_metadata_from_values(token, 1, 0x200).is_none());
        assert!(message_metadata_from_values(0, 0, 0x200).is_none());
    }

    #[test]
    fn wndproc_trace_is_bounded_and_old_steps_are_not_visible_after_active_owner_changes() {
        let token = 0x1234;
        let trace = Mutex::new(WndProcTraceState::default());
        let active = AtomicUsize::new(token);
        let unavailable = AtomicUsize::new(0);
        begin_wndproc_trace_in(&trace, &unavailable, token);
        for x in 0..(WNDPROC_TRACE_MOVE_LIMIT + 2) {
            record_wndproc_trace_in(
                &trace,
                &active,
                &unavailable,
                NativeUiSmokeMessageEntry {
                    message: WM_MOUSEMOVE,
                    stage: "match",
                    active_token: token,
                    extra_info: token,
                },
                token,
                token,
                0x200,
                x as i32,
                20,
            );
        }
        let snapshot = snapshot_wndproc_trace_in(&trace, token, || active.load(Ordering::Acquire));
        assert!(matches!(
            snapshot,
            WndProcTraceSnapshot::Available {
                len: WNDPROC_TRACE_MOVE_LIMIT,
                overflow: 2,
                ..
            }
        ));

        active.store(0, Ordering::Release);
        assert_eq!(
            snapshot_wndproc_trace_in(&trace, token, || active.load(Ordering::Acquire)),
            WndProcTraceSnapshot::Inactive
        );

        let next_token = 0x1235;
        active.store(next_token, Ordering::Release);
        begin_wndproc_trace_in(&trace, &unavailable, next_token);
        record_wndproc_trace_in(
            &trace,
            &active,
            &unavailable,
            NativeUiSmokeMessageEntry {
                message: WM_MOUSEMOVE,
                stage: "match",
                active_token: token,
                extra_info: token,
            },
            token,
            token,
            0x200,
            99,
            20,
        );
        assert!(matches!(
            snapshot_wndproc_trace_in(&trace, next_token, || active.load(Ordering::Acquire)),
            WndProcTraceSnapshot::Available {
                len: 0,
                overflow: 0,
                ..
            }
        ));
    }

    #[test]
    fn wndproc_trace_keeps_button_entry_and_match_after_untagged_move_overflow() {
        let token = STEP_TOKEN_PREFIX | 3;
        let trace = Mutex::new(WndProcTraceState::default());
        let active = AtomicUsize::new(token);
        let unavailable = AtomicUsize::new(0);
        begin_wndproc_trace_in(&trace, &unavailable, token);
        for _ in 0..20 {
            record_wndproc_trace_in(
                &trace,
                &active,
                &unavailable,
                NativeUiSmokeMessageEntry {
                    active_token: token,
                    extra_info: 0,
                    message: WM_MOUSEMOVE,
                    stage: "entry",
                },
                token,
                0,
                0x200,
                1239,
                41,
            );
        }
        for (message, stage, observed) in [
            (WM_LBUTTONDOWN, "entry", token),
            (WM_LBUTTONDOWN, "match", 0),
            (WM_LBUTTONUP, "entry", token + 1),
            (WM_MOUSEACTIVATE, "activate_and_eat", 0),
        ] {
            record_wndproc_trace_in(
                &trace,
                &active,
                &unavailable,
                NativeUiSmokeMessageEntry {
                    active_token: token,
                    extra_info: token,
                    message,
                    stage,
                },
                token,
                observed,
                0x200,
                1239,
                41,
            );
        }
        let text = format_wndproc_trace(snapshot_wndproc_trace_in(&trace, token, || token), 0);
        assert!(text.contains("overflow=12"), "{text}");
        assert!(
            text.contains("kind=left_down,stage=entry,tick_ms="),
            "{text}"
        );
        assert!(
            text.contains("kind=left_down,stage=match,tick_ms="),
            "{text}"
        );
        assert!(text.contains("kind=left_up,stage=entry"), "{text}");
        assert!(
            text.contains("kind=mouse_activate,stage=activate_and_eat"),
            "{text}"
        );
        assert!(message_metadata_from_values(token, 0, 0x200).is_none());
        assert!(message_metadata_from_values(token, token, 0x200).is_some());
    }

    #[test]
    fn button_receipt_failure_snapshot_preserves_the_missing_stage_and_primary_error() {
        let fixture = ButtonReceiptFixture::new();
        fixture.begin_up_before_wndproc(17);
        let text = receipt_wait_failure(
            &fixture.broker,
            fixture.metadata.token,
            "owner validation timed out".into(),
        );
        assert!(text.starts_with("owner validation timed out; receipt_snapshot="));
        assert!(text.contains("kind=ButtonUp { gesture_id: 17 }"), "{text}");
        assert!(
            text.contains("wndproc_identity=None,capture_confirmed=false"),
            "{text}"
        );
        assert!(text.contains("presenter=0x2200"), "{text}");
    }

    #[test]
    fn wndproc_trace_reports_nonblocking_contention_and_poison_as_unavailable() {
        let token = 0x1234;
        let trace = Mutex::new(WndProcTraceState {
            owner_token: token,
            ..WndProcTraceState::default()
        });
        let active = AtomicUsize::new(token);
        let unavailable = AtomicUsize::new(0);
        let guard = trace.lock().unwrap();
        assert_eq!(
            snapshot_wndproc_trace_in(&trace, token, || active.load(Ordering::Acquire)),
            WndProcTraceSnapshot::Busy
        );
        begin_wndproc_trace_in(&trace, &unavailable, token + 1);
        record_wndproc_trace_in(
            &trace,
            &active,
            &unavailable,
            NativeUiSmokeMessageEntry {
                message: WM_MOUSEMOVE,
                stage: "match",
                active_token: token,
                extra_info: token,
            },
            token,
            token,
            0x200,
            1,
            2,
        );
        assert_eq!(unavailable.load(Ordering::Relaxed), 2);
        drop(guard);

        let poisoned = Arc::new(Mutex::new(WndProcTraceState::default()));
        let poisoner = Arc::clone(&poisoned);
        assert!(
            std::thread::spawn(move || {
                let _guard = poisoner.lock().unwrap();
                panic!("poison local wndproc trace");
            })
            .join()
            .is_err()
        );
        assert_eq!(
            snapshot_wndproc_trace_in(&poisoned, token, || token),
            WndProcTraceSnapshot::Poisoned
        );
    }

    #[test]
    fn a_poisoned_local_broker_faults_only_that_broker() {
        let poisoned = Arc::new(Broker::new());
        let poisoner = Arc::clone(&poisoned);
        assert!(
            std::thread::spawn(move || {
                let _guard = poisoner.state.lock().unwrap();
                panic!("poison local native UI smoke broker");
            })
            .join()
            .is_err()
        );
        let poison_error = match lock_broker_state(&poisoned) {
            Ok(_) => panic!("poisoned broker lock unexpectedly succeeded"),
            Err(error) => error,
        };
        assert!(poison_error.contains("poisoned"));
        assert!(poisoned.faulted.load(Ordering::Acquire));

        let healthy = Broker::new();
        assert!(lock_broker_state(&healthy).is_ok());
    }
}
