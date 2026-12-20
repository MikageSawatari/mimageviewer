//! Per-viewport Win32 key edge queue.
//!
//! egui flattens some physical keys (notably numpad digits and JIS-specific
//! keys).  The keymap still lets egui handle text/IME normally, but shortcut
//! matching reads key-down edges from this queue when the target viewport's
//! HWND subclass is installed. Each edge is stamped with its source HWND and
//! registered `ViewportId` before it enters the queue.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

/// Standalone development probe; it uses the production input owner and never
/// creates an App or enables the test-script input contract.
#[cfg(feature = "dev-tools")]
pub mod native_detached_probe;

#[cfg(all(windows, any(test, feature = "test-script")))]
use std::sync::mpsc;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_MENU, VK_PROCESSKEY, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLOSE, HTGROWBOX, HTHELP, HTLEFT,
    HTMAXBUTTON, HTMINBUTTON, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, SC_CLOSE, SC_CONTEXTHELP,
    SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, WM_ACTIVATE, WM_CANCELMODE, WM_CAPTURECHANGED,
    WM_EXITSIZEMOVE, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCLBUTTONDBLCLK,
    WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSEMOVE, WM_NCPOINTERDOWN, WM_NCPOINTERUP,
    WM_NCPOINTERUPDATE, WM_POINTERCAPTURECHANGED, WM_POINTERDOWN, WM_POINTERUP, WM_POINTERUPDATE,
    WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

const MAX_PENDING_EVENTS: usize = 256;
const MAX_LOGGED_UNREGISTERED_HWND: usize = 16;
const MAX_SYNTHETIC_INPUT_ISSUES: usize = 64;
const DEFAULT_REPEAT_DELAY: Duration = Duration::from_millis(250);
const DEFAULT_REPEAT_INTERVAL: Duration = Duration::from_nanos(33_333_333);

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OperationInputPolicy {
    Off,
    Observe,
    ObserveAndTrace,
}

static OPERATION_INPUT_POLICY: AtomicU8 = AtomicU8::new(OperationInputPolicy::Off as u8);

fn operation_input_policy() -> OperationInputPolicy {
    match OPERATION_INPUT_POLICY.load(Ordering::Relaxed) {
        1 => OperationInputPolicy::Observe,
        2 => OperationInputPolicy::ObserveAndTrace,
        _ => OperationInputPolicy::Off,
    }
}

fn operation_input_observation_enabled(_ctx: &egui::Context) -> bool {
    // App construction/adoption can run in parallel UI tests. An explicit
    // fixture flag controls only this test Context, never production policy.
    #[cfg(test)]
    if let Some(enabled) =
        _ctx.data(|data| data.get_temp::<bool>(egui::Id::unique("page_turn_input_enabled")))
    {
        return enabled;
    }
    operation_input_policy() != OperationInputPolicy::Off
}

/// Update only at startup/settings adoption, never on an OFF render pass.
pub(crate) fn set_page_turn_ingress_instrumentation_enabled(enabled: bool) {
    let policy = if !enabled {
        OperationInputPolicy::Off
    } else if crate::perf::is_enabled() {
        OperationInputPolicy::ObserveAndTrace
    } else {
        OperationInputPolicy::Observe
    };
    OPERATION_INPUT_POLICY.store(policy as u8, Ordering::Relaxed);
}

/// A physical Windows key slot used by level-sensitive input consumers.
///
/// `extended` is required because main Enter and numpad Enter share
/// `VK_RETURN`. The initial synthetic-input surface deliberately exposes only
/// [`SyntheticNavigationKey`]; diagnostic G/V key edges are feature-gated.
/// Text, JIS punctuation, numpad keys, clipboard contents and IME are outside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicalKeySlot {
    pub vk: u32,
    pub extended: bool,
}

impl PhysicalKeySlot {
    pub const fn new(vk: u32, extended: bool) -> Self {
        Self { vk, extended }
    }
}

/// Navigation keys, Backspace, and F12 supported by the synthetic-input timeline.
///
/// G supports the diagnostic Ctrl+G chord and V the fixed clipboard paste chord;
/// neither injects text or clipboard contents. Other printable keys, JIS symbols,
/// numpad-specific keys, text events, and IME events are not representable in
/// production. Tests additionally expose physical digit/Return twins to verify
/// that callers do not substitute egui's folded key for a native hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntheticNavigationKey {
    Right,
    Left,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Backspace,
    Escape,
    F12,
    #[cfg(any(test, feature = "test-script"))]
    G,
    #[cfg(any(test, feature = "test-script"))]
    V,
    #[cfg(test)]
    Tab,
    #[cfg(test)]
    Space,
    #[cfg(test)]
    K,
    // Test-only physical twins. They never expand the production script API.
    #[cfg(test)]
    Num2,
    #[cfg(test)]
    Numpad2,
    #[cfg(test)]
    NumpadEnter,
}

impl SyntheticNavigationKey {
    #[cfg(feature = "test-script")]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Right => "Right",
            Self::Left => "Left",
            Self::Up => "Up",
            Self::Down => "Down",
            Self::PageUp => "PageUp",
            Self::PageDown => "PageDown",
            Self::Home => "Home",
            Self::End => "End",
            Self::Enter => "Enter",
            Self::Backspace => "Backspace",
            Self::Escape => "Escape",
            Self::F12 => "F12",
            #[cfg(any(test, feature = "test-script"))]
            Self::G => "G",
            #[cfg(any(test, feature = "test-script"))]
            Self::V => "V",
            #[cfg(test)]
            Self::Tab => "Tab",
            #[cfg(test)]
            Self::Space => "Space",
            #[cfg(test)]
            Self::K => "K",
            #[cfg(test)]
            Self::Num2 => "2",
            #[cfg(test)]
            Self::Numpad2 => "Numpad2",
            #[cfg(test)]
            Self::NumpadEnter => "NumpadEnter",
        }
    }

    const fn physical_slot(self) -> PhysicalKeySlot {
        match self {
            Self::Right => PhysicalKeySlot::new(0x27, true),
            Self::Left => PhysicalKeySlot::new(0x25, true),
            Self::Up => PhysicalKeySlot::new(0x26, true),
            Self::Down => PhysicalKeySlot::new(0x28, true),
            Self::PageUp => PhysicalKeySlot::new(0x21, true),
            Self::PageDown => PhysicalKeySlot::new(0x22, true),
            Self::Home => PhysicalKeySlot::new(0x24, true),
            Self::End => PhysicalKeySlot::new(0x23, true),
            Self::Enter => PhysicalKeySlot::new(0x0D, false),
            Self::Backspace => PhysicalKeySlot::new(0x08, false),
            Self::Escape => PhysicalKeySlot::new(0x1B, false),
            Self::F12 => PhysicalKeySlot::new(0x7B, false),
            #[cfg(any(test, feature = "test-script"))]
            Self::G => PhysicalKeySlot::new(0x47, false),
            #[cfg(any(test, feature = "test-script"))]
            Self::V => PhysicalKeySlot::new(0x56, false),
            #[cfg(test)]
            Self::Tab => PhysicalKeySlot::new(0x09, false),
            #[cfg(test)]
            Self::Space => PhysicalKeySlot::new(0x20, false),
            #[cfg(test)]
            Self::K => PhysicalKeySlot::new(0x4B, false),
            #[cfg(test)]
            Self::Num2 => PhysicalKeySlot::new(0x32, false),
            #[cfg(test)]
            Self::Numpad2 => PhysicalKeySlot::new(0x62, false),
            #[cfg(test)]
            Self::NumpadEnter => PhysicalKeySlot::new(0x0D, true),
        }
    }

    const fn scan_code(self) -> u16 {
        match self {
            Self::Right => 0x4D,
            Self::Left => 0x4B,
            Self::Up => 0x48,
            Self::Down => 0x50,
            Self::PageUp => 0x49,
            Self::PageDown => 0x51,
            Self::Home => 0x47,
            Self::End => 0x4F,
            Self::Enter => 0x1C,
            Self::Backspace => 0x0E,
            Self::Escape => 0x01,
            Self::F12 => 0x58,
            #[cfg(any(test, feature = "test-script"))]
            Self::G => 0x22,
            #[cfg(any(test, feature = "test-script"))]
            Self::V => 0x2F,
            #[cfg(test)]
            Self::Tab => 0x0F,
            #[cfg(test)]
            Self::Space => 0x39,
            #[cfg(test)]
            Self::K => 0x25,
            #[cfg(test)]
            Self::Num2 => 0x03,
            #[cfg(test)]
            Self::Numpad2 => 0x50,
            #[cfg(test)]
            Self::NumpadEnter => 0x1C,
        }
    }

    const fn egui_key(self) -> egui::Key {
        match self {
            Self::Right => egui::Key::ArrowRight,
            Self::Left => egui::Key::ArrowLeft,
            Self::Up => egui::Key::ArrowUp,
            Self::Down => egui::Key::ArrowDown,
            Self::PageUp => egui::Key::PageUp,
            Self::PageDown => egui::Key::PageDown,
            Self::Home => egui::Key::Home,
            Self::End => egui::Key::End,
            Self::Enter => egui::Key::Enter,
            Self::Backspace => egui::Key::Backspace,
            Self::Escape => egui::Key::Escape,
            Self::F12 => egui::Key::F12,
            #[cfg(any(test, feature = "test-script"))]
            Self::G => egui::Key::G,
            #[cfg(any(test, feature = "test-script"))]
            Self::V => egui::Key::V,
            #[cfg(test)]
            Self::Tab => egui::Key::Tab,
            #[cfg(test)]
            Self::Space => egui::Key::Space,
            #[cfg(test)]
            Self::K => egui::Key::K,
            #[cfg(test)]
            Self::Num2 | Self::Numpad2 => egui::Key::Num2,
            #[cfg(test)]
            Self::NumpadEnter => egui::Key::Enter,
        }
    }
}

/// Generic modifier level attached to a synthetic navigation hold.
///
/// Left/right-specific modifier keys are not part of the initial navigation
/// API. On Windows `command` is derived from `ctrl`, while `mac_cmd` is always
/// false.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyntheticModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl SyntheticModifiers {
    const fn union(self, other: Self) -> Self {
        Self {
            ctrl: self.ctrl || other.ctrl,
            shift: self.shift || other.shift,
            alt: self.alt || other.alt,
        }
    }

    const fn to_egui(self) -> egui::Modifiers {
        egui::Modifiers {
            alt: self.alt,
            ctrl: self.ctrl,
            shift: self.shift,
            mac_cmd: false,
            command: self.ctrl,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntheticKeyCommandKind {
    Down {
        key: SyntheticNavigationKey,
        modifiers: SyntheticModifiers,
    },
    /// Reject routing changes instead of redirecting to another foreground target.
    DownForTarget {
        key: SyntheticNavigationKey,
        modifiers: SyntheticModifiers,
        target: SyntheticRoutingTarget,
    },
    Up {
        key: SyntheticNavigationKey,
    },
    CancelAll,
}

/// A monotonic-clock command consumed by the synthetic input timeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntheticKeyCommand {
    pub at: Instant,
    pub kind: SyntheticKeyCommandKind,
    pub(crate) hold_id: Option<u64>,
    #[cfg(any(test, feature = "test-script"))]
    test_script_op: u64,
}

impl SyntheticKeyCommand {
    pub const fn down_for_target(
        at: Instant,
        key: SyntheticNavigationKey,
        modifiers: SyntheticModifiers,
        target: SyntheticRoutingTarget,
    ) -> Self {
        Self {
            at,
            kind: SyntheticKeyCommandKind::DownForTarget {
                key,
                modifiers,
                target,
            },
            hold_id: None,
            #[cfg(any(test, feature = "test-script"))]
            test_script_op: 0,
        }
    }

    pub const fn down(
        at: Instant,
        key: SyntheticNavigationKey,
        modifiers: SyntheticModifiers,
    ) -> Self {
        Self {
            at,
            kind: SyntheticKeyCommandKind::Down { key, modifiers },
            hold_id: None,
            #[cfg(any(test, feature = "test-script"))]
            test_script_op: 0,
        }
    }

    pub const fn up(at: Instant, key: SyntheticNavigationKey) -> Self {
        Self {
            at,
            kind: SyntheticKeyCommandKind::Up { key },
            hold_id: None,
            #[cfg(any(test, feature = "test-script"))]
            test_script_op: 0,
        }
    }

    pub const fn cancel_all(at: Instant) -> Self {
        Self {
            at,
            kind: SyntheticKeyCommandKind::CancelAll,
            hold_id: None,
            #[cfg(any(test, feature = "test-script"))]
            test_script_op: 0,
        }
    }

    #[cfg(any(test, feature = "test-script"))]
    pub const fn with_test_script_op(mut self, op: u64) -> Self {
        self.test_script_op = op;
        self
    }

    #[cfg(any(test, feature = "test-script"))]
    pub const fn with_hold_id(mut self, hold_id: u64) -> Self {
        self.hold_id = Some(hold_id);
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntheticRoutingTarget {
    pub hwnd: u64,
    pub viewport: egui::ViewportId,
}

/// A typed routing result so a future script runner can wait or fail instead
/// of silently redirecting an unregistered foreground HWND to ROOT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntheticRoutingTargetError {
    NoForegroundWindow,
    UnregisteredForegroundWindow { hwnd: u64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum SyntheticInputIssue {
    WaitingForRouting(SyntheticRoutingTargetError),
    WaitingForFocus(SyntheticRoutingTarget),
    KeyTargetMismatch {
        expected: SyntheticRoutingTarget,
        actual: Result<SyntheticRoutingTarget, SyntheticRoutingTargetError>,
    },
    FocusLost {
        viewport: egui::ViewportId,
    },
    TargetViewportNotRendered {
        viewport: egui::ViewportId,
        raw_input_time: Option<f64>,
        event_count: usize,
    },
    #[cfg(all(windows, any(test, feature = "test-script")))]
    PointerOwnerMismatch {
        handle: SyntheticPointerCancelHandle,
        detail: String,
    },
    #[cfg(all(windows, any(test, feature = "test-script")))]
    PointerPhysicalInputMixed {
        handle: SyntheticPointerCancelHandle,
    },
    #[cfg(all(windows, any(test, feature = "test-script")))]
    PointerViewportNotRendered {
        handle: SyntheticPointerCancelHandle,
        viewport: egui::ViewportId,
    },
    #[cfg(all(windows, any(test, feature = "test-script")))]
    MissingPointerShowTail {
        handle: SyntheticPointerCancelHandle,
        viewport: egui::ViewportId,
    },
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyntheticPointerRegion {
    StillSeekStripRow,
    StillSeekTrack,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyntheticPointerOwner {
    pub(crate) identity: crate::test_script::TestScriptWindowIdentity,
    pub(crate) items_generation: u64,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyntheticPointerModeSignature {
    pub(crate) spread_mode: String,
    pub(crate) reading_flow: String,
    pub(crate) strip_rtl: bool,
    pub(crate) seek_bar_rtl: bool,
    pub(crate) strip_visible: bool,
    pub(crate) strip_locked: bool,
    pub(crate) bar_locked: bool,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SyntheticPointerLatch {
    pub(crate) transaction_id: u64,
    pub(crate) owner: SyntheticPointerOwner,
    pub(crate) region: SyntheticPointerRegion,
    pub(crate) mode: SyntheticPointerModeSignature,
    pub(crate) region_geometry_token: u64,
    pub(crate) press_page_index: usize,
    pub(crate) press_item_identity: String,
    pub(crate) widget_id: egui::Id,
    pub(crate) press_rect: egui::Rect,
    pub(crate) coordinate_frame: egui::Rect,
    pub(crate) press_pixels_per_point: f32,
    pub(crate) press_point: egui::Pos2,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SyntheticPointerDownRequest {
    pub(crate) owner: SyntheticPointerOwner,
    pub(crate) region: SyntheticPointerRegion,
    pub(crate) mode: SyntheticPointerModeSignature,
    pub(crate) region_geometry_token: u64,
    pub(crate) press_page_index: usize,
    pub(crate) press_item_identity: String,
    pub(crate) widget_id: egui::Id,
    pub(crate) press_rect: egui::Rect,
    pub(crate) coordinate_frame: egui::Rect,
    pub(crate) press_pixels_per_point: f32,
    pub(crate) press_point: egui::Pos2,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntheticPointerCancelHandle {
    pub(crate) transaction_id: u64,
    pub(crate) step_id: u64,
    pub(crate) owner: SyntheticPointerOwner,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SyntheticPointerHeldSnapshot {
    pub(crate) cancel_handle: SyntheticPointerCancelHandle,
    pub(crate) latch: SyntheticPointerLatch,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SyntheticPointerStepKind {
    Down {
        point: egui::Pos2,
    },
    Move {
        held_before: egui::Pos2,
        point: egui::Pos2,
    },
    Up {
        held_before: egui::Pos2,
        final_point: egui::Pos2,
    },
    CleanupUp {
        final_point: egui::Pos2,
    },
}

#[cfg(all(windows, any(test, feature = "test-script")))]
impl SyntheticPointerStepKind {
    fn point_after_delivery(self) -> egui::Pos2 {
        match self {
            Self::Down { point } | Self::Move { point, .. } => point,
            Self::Up { final_point, .. } | Self::CleanupUp { final_point } => final_point,
        }
    }

    fn held_before(self) -> Option<egui::Pos2> {
        match self {
            Self::Move { held_before, .. } | Self::Up { held_before, .. } => Some(held_before),
            Self::Down { .. } | Self::CleanupUp { .. } => None,
        }
    }
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SyntheticPointerHandlerEffect {
    Pressed,
    StripCenter(usize),
    TrackTarget(Option<usize>),
    ReleasedStripCenter(usize),
    ReleasedTrackTarget(Option<usize>),
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyntheticPointerCompletion {
    pub(crate) step_id: u64,
    pub(crate) effect: SyntheticPointerHandlerEffect,
    pub(crate) page_before: usize,
    pub(crate) page_after: usize,
    /// Catalog revision published for the handler's own show. A subsequent paint proof must have
    /// a strictly greater revision.
    pub(crate) after_revision: u64,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SyntheticPointerHandlerProof {
    Success(SyntheticPointerCompletion),
    Missing,
    Contradiction(String),
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug)]
pub(crate) struct SyntheticPointerShowTail {
    pub(crate) step: SyntheticPointerStep,
    pub(crate) primary_down: bool,
    pub(crate) handler: SyntheticPointerHandlerProof,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq, Eq)]
enum SyntheticPointerFailure {
    NotHeld,
    WrongStep,
    ContradictoryReceipt,
    MissingHandlerProof,
    PointerLevelMismatch,
    TargetLostDuringCleanup,
    CleanupDidNotRelease,
    MissingShowTail,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
impl SyntheticPointerFailure {
    fn describe(&self) -> &'static str {
        match self {
            Self::NotHeld => "synthetic pointer is not held",
            Self::WrongStep => "synthetic pointer step did not match the transaction phase",
            Self::ContradictoryReceipt => "synthetic pointer handler proof was contradictory",
            Self::MissingHandlerProof => "synthetic pointer reached no supported widget",
            Self::PointerLevelMismatch => "synthetic pointer primary level did not match the step",
            Self::TargetLostDuringCleanup => {
                "synthetic pointer target was lost before cleanup completed"
            }
            Self::CleanupDidNotRelease => "synthetic pointer cleanup did not release primary",
            Self::MissingShowTail => "synthetic pointer show ended without its callback tail",
        }
    }
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug)]
pub(crate) struct SyntheticPointerStep {
    pub(crate) step_id: u64,
    pub(crate) latch: SyntheticPointerLatch,
    pub(crate) kind: SyntheticPointerStepKind,
    completion: Option<mpsc::SyncSender<Result<SyntheticPointerCompletion, String>>>,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
impl SyntheticPointerStep {
    pub(crate) fn same_payload(&self, other: &Self) -> bool {
        self.step_id == other.step_id && self.latch == other.latch && self.kind == other.kind
    }

    fn complete(&mut self, result: Result<SyntheticPointerCompletion, String>) {
        if let Some(reply) = self.completion.take() {
            let _ = reply.send(result);
        }
    }

    fn cancel_handle(&self) -> SyntheticPointerCancelHandle {
        SyntheticPointerCancelHandle {
            transaction_id: self.latch.transaction_id,
            step_id: self.step_id,
            owner: self.latch.owner.clone(),
        }
    }

    fn egui_events(&self) -> Vec<egui::Event> {
        let (point, pressed) = match self.kind {
            SyntheticPointerStepKind::Down { point } => (point, Some(true)),
            SyntheticPointerStepKind::Move { point, .. } => (point, None),
            SyntheticPointerStepKind::Up { final_point, .. }
            | SyntheticPointerStepKind::CleanupUp { final_point } => (final_point, Some(false)),
        };
        let mut events = vec![egui::Event::PointerMoved(point)];
        if let Some(pressed) = pressed {
            events.push(egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        events
    }
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug)]
pub(crate) struct PreparedSyntheticPointerStep {
    pub(crate) raw_frame: u64,
    pub(crate) raw_time_bits: u64,
    pub(crate) step: SyntheticPointerStep,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
impl PreparedSyntheticPointerStep {
    pub(crate) fn same_payload(&self, other: &Self) -> bool {
        self.raw_frame == other.raw_frame
            && self.raw_time_bits == other.raw_time_bits
            && self.step.same_payload(&other.step)
    }
}

#[cfg(all(windows, any(test, feature = "test-script")))]
impl PartialEq for PreparedSyntheticPointerStep {
    fn eq(&self, other: &Self) -> bool {
        self.same_payload(other)
    }
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SyntheticPointerRequestedHeldStep {
    Move { point: egui::Pos2 },
    Up { final_point: egui::Pos2 },
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyntheticPointerHeldPhase {
    Move,
    Up,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug)]
enum SyntheticPointerCancelPhase {
    Queued(SyntheticPointerStep),
    Prepared(SyntheticPointerStep),
    AwaitingOriginalTail(SyntheticPointerStep),
    DeliveredCleanupAwaitingTail(SyntheticPointerStep),
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug)]
enum SyntheticPointerTransaction {
    Idle,
    Queued(SyntheticPointerStep),
    Prepared(SyntheticPointerStep),
    DeliveredAwaitingTail(SyntheticPointerStep),
    Held {
        latch: SyntheticPointerLatch,
        last_point: egui::Pos2,
        next_step_id: u64,
    },
    Cancelling(SyntheticPointerCancelPhase),
    TerminalFailure {
        handle: SyntheticPointerCancelHandle,
    },
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug, PartialEq, Eq)]
enum PreparedPointerDeliveryDisposition {
    Delivered,
    Rejected(SyntheticPointerCancelHandle),
    Stale,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
impl Default for SyntheticPointerTransaction {
    fn default() -> Self {
        Self::Idle
    }
}

#[cfg(all(windows, any(test, feature = "test-script")))]
impl SyntheticPointerTransaction {
    fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    fn is_terminal_failure(&self, expected: &SyntheticPointerCancelHandle) -> bool {
        matches!(self, Self::TerminalFailure { handle, .. } if handle == expected)
    }

    fn owner(&self) -> Option<&SyntheticPointerOwner> {
        match self {
            Self::Queued(step)
            | Self::Prepared(step)
            | Self::DeliveredAwaitingTail(step)
            | Self::Cancelling(SyntheticPointerCancelPhase::Queued(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::Prepared(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(step)) => {
                Some(&step.latch.owner)
            }
            Self::Held { latch, .. } => Some(&latch.owner),
            Self::TerminalFailure { handle, .. } => Some(&handle.owner),
            Self::Idle => None,
        }
    }

    fn retire_hwnd(&mut self, hwnd: u64) {
        if !self
            .owner()
            .is_some_and(|owner| owner.identity.hwnd() == hwnd)
        {
            return;
        }
        // The native allocation is leaving, so no cleanup may be delivered to
        // a successor's show. Complete only its outstanding waiter and retire
        // the native gesture; egui's logical viewport/IME state is independent.
        match std::mem::replace(self, Self::Idle) {
            Self::Queued(mut step)
            | Self::Prepared(mut step)
            | Self::DeliveredAwaitingTail(mut step)
            | Self::Cancelling(SyntheticPointerCancelPhase::Queued(mut step))
            | Self::Cancelling(SyntheticPointerCancelPhase::Prepared(mut step))
            | Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(mut step))
            | Self::Cancelling(SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(
                mut step,
            )) => {
                step.complete(Err(
                    "synthetic pointer native window allocation retired".into()
                ));
            }
            Self::Idle | Self::Held { .. } | Self::TerminalFailure { .. } => {}
        }
    }

    fn held_latch(&self) -> Option<&SyntheticPointerLatch> {
        match self {
            Self::Held { latch, .. } => Some(latch),
            _ => None,
        }
    }

    fn matches_cancel_handle(&self, handle: &SyntheticPointerCancelHandle) -> bool {
        let (latch, step_matches) = match self {
            Self::Queued(step) | Self::Prepared(step) | Self::DeliveredAwaitingTail(step) => {
                (&step.latch, step.step_id == handle.step_id)
            }
            Self::Held {
                latch,
                next_step_id,
                ..
            } => (latch, *next_step_id == handle.step_id.wrapping_add(1)),
            Self::Cancelling(SyntheticPointerCancelPhase::Queued(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::Prepared(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(step)) => {
                (&step.latch, true)
            }
            Self::Idle | Self::TerminalFailure { .. } => return false,
        };
        step_matches && latch.transaction_id == handle.transaction_id && latch.owner == handle.owner
    }

    fn cancel_handle(&mut self, handle: &SyntheticPointerCancelHandle) -> bool {
        if !self.matches_cancel_handle(handle) {
            return false;
        }
        self.cancel();
        true
    }

    fn held_snapshot(&self) -> Option<SyntheticPointerHeldSnapshot> {
        let Self::Held {
            latch,
            next_step_id,
            ..
        } = self
        else {
            return None;
        };
        Some(SyntheticPointerHeldSnapshot {
            cancel_handle: SyntheticPointerCancelHandle {
                transaction_id: latch.transaction_id,
                // A handle names the last completed step while Held. A subsequently queued held
                // step gets `next_step_id` and returns its own handle.
                step_id: next_step_id.wrapping_sub(1),
                owner: latch.owner.clone(),
            },
            latch: latch.clone(),
        })
    }

    fn fail_physical_input_mixed(
        &mut self,
        viewport: egui::ViewportId,
    ) -> Option<SyntheticPointerCancelHandle> {
        if self.owner()?.identity.viewport_id() != viewport {
            return None;
        }
        let (handle, pending) = match self {
            Self::Queued(step)
            | Self::Prepared(step)
            | Self::DeliveredAwaitingTail(step)
            | Self::Cancelling(SyntheticPointerCancelPhase::Queued(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::Prepared(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(step)) => {
                (step.cancel_handle(), Some(step))
            }
            Self::Held {
                latch,
                next_step_id,
                ..
            } => (
                SyntheticPointerCancelHandle {
                    transaction_id: latch.transaction_id,
                    step_id: *next_step_id,
                    owner: latch.owner.clone(),
                },
                None,
            ),
            Self::Idle | Self::TerminalFailure { .. } => return None,
        };
        if let Some(step) = pending {
            step.complete(Err(SyntheticPointerFailure::PointerLevelMismatch
                .describe()
                .to_string()));
        }
        *self = Self::TerminalFailure {
            handle: handle.clone(),
        };
        Some(handle)
    }

    fn fail_owner_lost(
        &mut self,
        owner: &SyntheticPointerOwner,
    ) -> Option<SyntheticPointerCancelHandle> {
        if self.owner() != Some(owner) {
            return None;
        }
        let (handle, pending) = match self {
            Self::Queued(step)
            | Self::Prepared(step)
            | Self::DeliveredAwaitingTail(step)
            | Self::Cancelling(SyntheticPointerCancelPhase::Queued(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::Prepared(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(step)) => {
                (step.cancel_handle(), Some(step))
            }
            Self::Held {
                latch,
                next_step_id,
                ..
            } => (
                SyntheticPointerCancelHandle {
                    transaction_id: latch.transaction_id,
                    step_id: *next_step_id,
                    owner: latch.owner.clone(),
                },
                None,
            ),
            Self::Idle | Self::TerminalFailure { .. } => return None,
        };
        if let Some(step) = pending {
            step.complete(Err(SyntheticPointerFailure::TargetLostDuringCleanup
                .describe()
                .to_string()));
        }
        *self = Self::TerminalFailure {
            handle: handle.clone(),
        };
        Some(handle)
    }

    fn observable_delivered_step(&self) -> Option<&SyntheticPointerStep> {
        match self {
            Self::DeliveredAwaitingTail(step)
            | Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(step)) => {
                Some(step)
            }
            _ => None,
        }
    }

    fn queue_down(&mut self, step: SyntheticPointerStep) -> Result<(), String> {
        if !matches!(step.kind, SyntheticPointerStepKind::Down { .. }) {
            return Err("first synthetic pointer step must be Down".to_string());
        }
        if !matches!(self, Self::Idle) {
            return Err("a synthetic pointer transaction is already active".to_string());
        }
        *self = Self::Queued(step);
        Ok(())
    }

    fn queue_held(
        &mut self,
        request: SyntheticPointerRequestedHeldStep,
        completion: mpsc::SyncSender<Result<SyntheticPointerCompletion, String>>,
    ) -> Result<u64, String> {
        let Self::Held {
            latch,
            last_point,
            next_step_id,
        } = self
        else {
            return Err("synthetic pointer is not held".to_string());
        };
        let step_id = *next_step_id;
        let kind = match request {
            SyntheticPointerRequestedHeldStep::Move { point } => SyntheticPointerStepKind::Move {
                held_before: *last_point,
                point,
            },
            SyntheticPointerRequestedHeldStep::Up { final_point } => SyntheticPointerStepKind::Up {
                held_before: *last_point,
                final_point,
            },
        };
        *self = Self::Queued(SyntheticPointerStep {
            step_id,
            latch: latch.clone(),
            kind,
            completion: Some(completion),
        });
        Ok(step_id)
    }

    fn prepare(&mut self) -> Option<SyntheticPointerStep> {
        match self {
            Self::Queued(step) => {
                let prepared = step.clone();
                *self = Self::Prepared(prepared.clone());
                Some(prepared)
            }
            Self::Cancelling(SyntheticPointerCancelPhase::Queued(step)) => {
                let prepared = step.clone();
                *self = Self::Cancelling(SyntheticPointerCancelPhase::Prepared(prepared.clone()));
                Some(prepared)
            }
            _ => None,
        }
    }

    fn mark_delivered(&mut self, delivered: &SyntheticPointerStep) -> bool {
        match self {
            Self::Prepared(step) if step.same_payload(delivered) => {
                *self = Self::DeliveredAwaitingTail(step.clone());
                true
            }
            Self::Cancelling(SyntheticPointerCancelPhase::Prepared(step))
                if step.same_payload(delivered) =>
            {
                *self = Self::Cancelling(
                    SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(step.clone()),
                );
                true
            }
            _ => false,
        }
    }

    fn fail_delivered(&mut self, expected: &SyntheticPointerCancelHandle, detail: String) -> bool {
        if self.is_terminal_failure(expected) {
            return true;
        }
        let step =
            match self {
                Self::DeliveredAwaitingTail(step)
                | Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(step))
                | Self::Cancelling(SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(
                    step,
                )) if step.cancel_handle() == *expected => step,
                _ => return false,
            };
        step.complete(Err(detail));
        *self = Self::TerminalFailure {
            handle: expected.clone(),
        };
        true
    }

    fn queue_cleanup(&mut self, step: &SyntheticPointerStep, final_point: egui::Pos2) {
        *self = Self::Cancelling(SyntheticPointerCancelPhase::Queued(SyntheticPointerStep {
            step_id: step.step_id.wrapping_add(1),
            latch: step.latch.clone(),
            kind: SyntheticPointerStepKind::CleanupUp { final_point },
            completion: None,
        }));
    }

    fn finish_show(&mut self, tail: SyntheticPointerShowTail) -> Result<(), String> {
        let Self::DeliveredAwaitingTail(step) = self else {
            return Err(SyntheticPointerFailure::WrongStep.describe().to_string());
        };
        if !step.same_payload(&tail.step) {
            return Err(SyntheticPointerFailure::ContradictoryReceipt
                .describe()
                .to_string());
        }
        let mut step = step.clone();
        let completion = match tail.handler {
            SyntheticPointerHandlerProof::Success(completion)
                if completion.step_id == step.step_id =>
            {
                completion
            }
            SyntheticPointerHandlerProof::Success(_)
            | SyntheticPointerHandlerProof::Contradiction(_) => {
                let failure = SyntheticPointerFailure::ContradictoryReceipt;
                let detail = failure.describe().to_string();
                step.complete(Err(detail.clone()));
                if tail.primary_down {
                    let final_point = step.kind.point_after_delivery();
                    self.queue_cleanup(&step, final_point);
                } else {
                    *self = Self::Idle;
                }
                return Err(detail);
            }
            SyntheticPointerHandlerProof::Missing => {
                let failure = SyntheticPointerFailure::MissingHandlerProof;
                let detail = failure.describe().to_string();
                step.complete(Err(detail.clone()));
                if tail.primary_down {
                    let final_point = step.kind.point_after_delivery();
                    self.queue_cleanup(&step, final_point);
                } else {
                    *self = Self::Idle;
                }
                return Err(detail);
            }
        };

        match step.kind {
            SyntheticPointerStepKind::Down { .. } | SyntheticPointerStepKind::Move { .. }
                if tail.primary_down =>
            {
                let last_point = step.kind.point_after_delivery();
                let next_step_id = step.step_id.wrapping_add(1);
                let latch = step.latch.clone();
                step.complete(Ok(completion));
                *self = Self::Held {
                    latch,
                    last_point,
                    next_step_id,
                };
                Ok(())
            }
            SyntheticPointerStepKind::Up { .. } if !tail.primary_down => {
                step.complete(Ok(completion));
                *self = Self::Idle;
                Ok(())
            }
            SyntheticPointerStepKind::Down { .. } | SyntheticPointerStepKind::Move { .. } => {
                let failure = SyntheticPointerFailure::PointerLevelMismatch;
                let detail = failure.describe().to_string();
                step.complete(Err(detail.clone()));
                *self = Self::Idle;
                Err(detail)
            }
            SyntheticPointerStepKind::Up { .. } => {
                let failure = SyntheticPointerFailure::CleanupDidNotRelease;
                let detail = failure.describe().to_string();
                step.complete(Err(detail.clone()));
                let final_point = step.kind.point_after_delivery();
                self.queue_cleanup(&step, final_point);
                Err(detail)
            }
            SyntheticPointerStepKind::CleanupUp { .. } => {
                Err(SyntheticPointerFailure::WrongStep.describe().to_string())
            }
        }
    }

    fn finish_cancellation_show(&mut self, tail: SyntheticPointerShowTail) -> Result<(), String> {
        match self {
            Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(step)) => {
                if !step.same_payload(&tail.step) {
                    return Err(SyntheticPointerFailure::ContradictoryReceipt
                        .describe()
                        .to_string());
                }
                let step = step.clone();
                if tail.primary_down {
                    let final_point = step.kind.point_after_delivery();
                    self.queue_cleanup(&step, final_point);
                } else {
                    *self = Self::Idle;
                }
                Ok(())
            }
            Self::Cancelling(SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(step)) => {
                if !step.same_payload(&tail.step)
                    || !matches!(step.kind, SyntheticPointerStepKind::CleanupUp { .. })
                {
                    return Err(SyntheticPointerFailure::ContradictoryReceipt
                        .describe()
                        .to_string());
                }
                if tail.primary_down {
                    let failure = SyntheticPointerFailure::CleanupDidNotRelease;
                    let detail = failure.describe().to_string();
                    *self = Self::TerminalFailure {
                        handle: step.cancel_handle(),
                    };
                    Err(detail)
                } else {
                    *self = Self::Idle;
                    Ok(())
                }
            }
            _ => Err(SyntheticPointerFailure::WrongStep.describe().to_string()),
        }
    }

    fn finish_delivered_show(&mut self, tail: SyntheticPointerShowTail) -> Result<(), String> {
        match self {
            Self::DeliveredAwaitingTail(_) => self.finish_show(tail),
            Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(_))
            | Self::Cancelling(SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(_)) => {
                self.finish_cancellation_show(tail)
            }
            _ => Err(SyntheticPointerFailure::WrongStep.describe().to_string()),
        }
    }

    fn cancel(&mut self) {
        match self {
            Self::Idle | Self::Cancelling(_) | Self::TerminalFailure { .. } => {}
            Self::Queued(step) | Self::Prepared(step)
                if matches!(step.kind, SyntheticPointerStepKind::Down { .. }) =>
            {
                step.complete(Err("synthetic pointer input was cancelled".to_string()));
                *self = Self::Idle;
            }
            Self::Queued(step) | Self::Prepared(step) => {
                step.complete(Err("synthetic pointer input was cancelled".to_string()));
                let Some(point) = step.kind.held_before() else {
                    *self = Self::Idle;
                    return;
                };
                let cleanup = SyntheticPointerStep {
                    step_id: step.step_id.wrapping_add(1),
                    latch: step.latch.clone(),
                    kind: SyntheticPointerStepKind::CleanupUp { final_point: point },
                    completion: None,
                };
                *self = Self::Cancelling(SyntheticPointerCancelPhase::Queued(cleanup));
            }
            Self::DeliveredAwaitingTail(step) => {
                step.complete(Err("synthetic pointer input was cancelled".to_string()));
                *self = Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(
                    step.clone(),
                ));
            }
            Self::Held {
                latch,
                last_point,
                next_step_id,
            } => {
                let cleanup = SyntheticPointerStep {
                    step_id: *next_step_id,
                    latch: latch.clone(),
                    kind: SyntheticPointerStepKind::CleanupUp {
                        final_point: *last_point,
                    },
                    completion: None,
                };
                *self = Self::Cancelling(SyntheticPointerCancelPhase::Queued(cleanup));
            }
        }
    }

    fn fail_missing_show_tail(&mut self, expected: &SyntheticPointerStep) -> bool {
        let matches = self
            .observable_delivered_step()
            .is_some_and(|step| step.same_payload(expected));
        if !matches {
            return false;
        }
        if let Some(step) = match self {
            Self::DeliveredAwaitingTail(step)
            | Self::Cancelling(SyntheticPointerCancelPhase::AwaitingOriginalTail(step))
            | Self::Cancelling(SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(step)) => {
                Some(step)
            }
            _ => None,
        } {
            step.complete(Err(SyntheticPointerFailure::MissingShowTail
                .describe()
                .to_string()));
        }
        *self = Self::TerminalFailure {
            handle: expected.cancel_handle(),
        };
        true
    }

    fn fail_undelivered(&mut self, expected: &SyntheticPointerStep) -> bool {
        match self {
            Self::Prepared(step) if step.same_payload(expected) => {
                let mut step = step.clone();
                step.complete(Err(
                    "synthetic pointer target viewport was not rendered".into()
                ));
                if matches!(step.kind, SyntheticPointerStepKind::Down { .. }) {
                    // An un-delivered Down cannot have changed egui's primary level.
                    *self = Self::Idle;
                } else {
                    *self = Self::TerminalFailure {
                        handle: step.cancel_handle(),
                    };
                }
                true
            }
            Self::Cancelling(SyntheticPointerCancelPhase::Prepared(step))
                if step.same_payload(expected) =>
            {
                *self = Self::TerminalFailure {
                    handle: step.cancel_handle(),
                };
                true
            }
            _ => false,
        }
    }

    fn acknowledge_terminal_failure(&mut self, expected: &SyntheticPointerCancelHandle) -> bool {
        if self.is_terminal_failure(expected) {
            *self = Self::Idle;
            true
        } else {
            false
        }
    }

    /// Classify and consume a prepared transport under the same timeline lock. A cache entry can
    /// survive waiter cancellation; only the exact still-prepared step may mutate the transaction
    /// or report an environment failure.
    fn resolve_prepared_delivery(
        &mut self,
        expected: &SyntheticPointerStep,
        reject: bool,
    ) -> PreparedPointerDeliveryDisposition {
        let is_current = matches!(
            self,
            Self::Prepared(step) if step.same_payload(expected)
        ) || matches!(
            self,
            Self::Cancelling(SyntheticPointerCancelPhase::Prepared(step))
                if step.same_payload(expected)
        );
        if !is_current {
            return PreparedPointerDeliveryDisposition::Stale;
        }
        if reject {
            let handle = expected.cancel_handle();
            let changed = self.fail_undelivered(expected);
            debug_assert!(changed);
            PreparedPointerDeliveryDisposition::Rejected(handle)
        } else {
            let changed = self.mark_delivered(expected);
            debug_assert!(changed);
            PreparedPointerDeliveryDisposition::Delivered
        }
    }
}

/// Original input surface. Forwarding changes the destination, never this source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyOperationSource {
    Native {
        hwnd: u64,
        viewport: egui::ViewportId,
    },
    Egui {
        viewport: egui::ViewportId,
    },
}

/// One delivery in an ingress transaction, independent of mutable event indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyOperationId {
    pub batch_id: u64,
    pub source: KeyOperationSource,
    pub ingress_ordinal: u64,
}

impl KeyOperationId {
    /// Unpublished fixture/diagnostic edge; queue ingress replaces this marker.
    pub const fn unassigned() -> Self {
        Self {
            batch_id: 0,
            source: KeyOperationSource::Egui {
                viewport: egui::ViewportId::ROOT,
            },
            ingress_ordinal: 0,
        }
    }
}

fn next_key_operation_batch() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEdge {
    pub operation_id: KeyOperationId,
    pub source_hwnd: u64,
    pub source_viewport: egui::ViewportId,
    pub virtual_key: u32,
    pub scan_code: u16,
    pub extended: bool,
    pub pressed: bool,
    pub repeat: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RawKeyEdge {
    virtual_key: u32,
    scan_code: u16,
    extended: bool,
    pressed: bool,
    repeat: bool,
    ctrl: bool,
    shift: bool,
    alt: bool,
}

impl RawKeyEdge {
    fn with_source(self, source_hwnd: u64, source_viewport: egui::ViewportId) -> KeyEdge {
        KeyEdge {
            operation_id: KeyOperationId::unassigned(),
            source_hwnd,
            source_viewport,
            virtual_key: self.virtual_key,
            scan_code: self.scan_code,
            extended: self.extended,
            pressed: self.pressed,
            repeat: self.repeat,
            ctrl: self.ctrl,
            shift: self.shift,
            alt: self.alt,
        }
    }
}

#[derive(Default)]
struct ReturnKeyState {
    main_down: bool,
    numpad_down: bool,
}

impl ReturnKeyState {
    fn apply_edge(&mut self, edge: &KeyEdge) {
        const VK_RETURN: u32 = 0x0D;
        if edge.virtual_key != VK_RETURN {
            return;
        }
        if edge.extended {
            self.numpad_down = edge.pressed;
        } else {
            self.main_down = edge.pressed;
        }
    }

    fn is_down(&self, extended: bool) -> bool {
        if extended {
            self.numpad_down
        } else {
            self.main_down
        }
    }

    #[cfg(test)]
    fn clear(&mut self) {
        self.main_down = false;
        self.numpad_down = false;
    }
}

/// Non-owning identity of the exact input allocation. A copied HWND or a live
/// lease clone is insufficient: retirement removes this epoch from the registry.
#[derive(Clone, Debug)]
pub(crate) struct NativeInputAllocationWitness {
    hwnd: u64,
    epoch: Weak<()>,
    #[cfg(test)]
    registration: egui::ViewportRegistration,
}

impl NativeInputAllocationWitness {
    pub(crate) fn is_current(&self) -> bool {
        state().lock().ok().is_some_and(|guard| {
            guard
                .installed_hwnds
                .registration(self.hwnd)
                .is_some_and(|entry| {
                    Weak::ptr_eq(&self.epoch, &Arc::downgrade(&entry.subclass_owner))
                })
        })
    }

    pub(crate) fn same_allocation(&self, other: &Self) -> bool {
        self.hwnd == other.hwnd && Weak::ptr_eq(&self.epoch, &other.epoch)
    }

    #[cfg(test)]
    pub(crate) fn normalized_input(
        &self,
        input: egui_winit::pointer_input_observer::NormalizedPointerInput,
    ) -> Option<egui::Id> {
        observe_normalized_pointer_input(self.registration, input)
    }

    #[cfg(test)]
    pub(crate) fn native_message_for_test(&self, message: u32, wparam: usize, lparam: isize) {
        self.native_message_with_origin_for_test(
            message,
            wparam,
            lparam,
            NativeMouseOrigin::Ordinary,
        );
    }

    #[cfg(test)]
    pub(crate) fn native_promoted_message_for_test(
        &self,
        message: u32,
        wparam: usize,
        lparam: isize,
    ) {
        self.native_message_with_origin_for_test(
            message,
            wparam,
            lparam,
            NativeMouseOrigin::PointerPromotion,
        );
    }

    #[cfg(test)]
    fn native_message_with_origin_for_test(
        &self,
        message: u32,
        wparam: usize,
        lparam: isize,
        origin: NativeMouseOrigin,
    ) {
        let subclass = state()
            .lock()
            .unwrap()
            .installed_hwnds
            .registration(self.hwnd)
            .filter(|entry| Weak::ptr_eq(&self.epoch, &Arc::downgrade(&entry.subclass_owner)))
            .map(InstalledHwnd::subclass_id);
        if let Some(subclass) = subclass {
            native_detached_message_with_origin(
                self.hwnd,
                Some(subclass),
                message,
                wparam,
                lparam,
                NativeDetachedDispatch::Subclass(test_native_call(
                    self.hwnd, subclass, message, wparam, origin,
                )),
                origin,
            );
            dispatch_native_detached_input();
        }
    }

    #[cfg(test)]
    pub(crate) fn finish_native_dispatch_for_test(&self, message: u32) {
        let subclass = state()
            .lock()
            .unwrap()
            .installed_hwnds
            .registration(self.hwnd)
            .filter(|entry| Weak::ptr_eq(&self.epoch, &Arc::downgrade(&entry.subclass_owner)))
            .map(InstalledHwnd::subclass_id);
        if let Some(subclass) = subclass {
            if let Some(call) = test_take_native_call(self.hwnd, subclass, message) {
                finish_native_detached_dispatch(self.hwnd, subclass, call);
                dispatch_native_detached_input();
            }
        }
    }
}

pub(crate) fn native_input_allocation_witness(
    registration: egui::ViewportRegistration,
) -> Option<NativeInputAllocationWitness> {
    let guard = state().lock().ok()?;
    let entry = guard
        .installed_hwnds
        .entries
        .iter()
        .find(|entry| entry.logical_registration == Some(registration))?;
    Some(NativeInputAllocationWitness {
        hwnd: entry.hwnd_raw,
        epoch: Arc::downgrade(&entry.subclass_owner),
        #[cfg(test)]
        registration,
    })
}

pub(crate) fn native_input_allocation_witness_for_hwnd(
    hwnd: u64,
) -> Option<NativeInputAllocationWitness> {
    let guard = state().lock().ok()?;
    let entry = guard.installed_hwnds.registration(hwnd)?;
    Some(NativeInputAllocationWitness {
        hwnd,
        epoch: Arc::downgrade(&entry.subclass_owner),
        #[cfg(test)]
        registration: entry.logical_registration?,
    })
}

/// Attach once during App creation. The canonical producer runs immediately
/// after egui-winit appends a physical input to the owning State's RawInput.
/// RootEnter may park that viewport before its callback receives the batch;
/// inputs appended without an eligible target must never acquire a later scope.
pub(crate) fn install_normalized_pointer_input_observer(ctx: &egui::Context) {
    egui_winit::pointer_input_observer::set_observer(
        ctx,
        Some(Arc::new(|context, viewport, input| {
            let Some(registration) = context.viewport_registration(viewport) else {
                log_normalized_pointer_discard(
                    viewport,
                    None,
                    input,
                    NormalizedPointerDiscardReason::MissingViewportRegistration,
                );
                return None;
            };
            observe_normalized_pointer_input(registration, input)
        })),
    );
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum NormalizedPointerDiscardReason {
    MissingViewportRegistration,
    RegistrationNotInstalled,
    Unbound,
    GestureOwned(NativeDetachedGesture),
    InputStateUnavailable,
}

fn log_normalized_pointer_discard(
    viewport: egui::ViewportId,
    registration: Option<egui::ViewportRegistration>,
    input: egui_winit::pointer_input_observer::NormalizedPointerInput,
    reason: NormalizedPointerDiscardReason,
) {
    if matches!(
        input,
        egui_winit::pointer_input_observer::NormalizedPointerInput::Pressed(_)
    ) {
        crate::logger::log(format!(
            "[detached-activation] boundary=normalized_discard input={input:?} reason={reason:?} viewport={viewport:?} registration={registration:?}"
        ));
    }
}

fn observe_normalized_pointer_input(
    registration: egui::ViewportRegistration,
    input: egui_winit::pointer_input_observer::NormalizedPointerInput,
) -> Option<egui::Id> {
    use egui_winit::pointer_input_observer::{NormalizedPointerInput, PointerInputSource};
    let mut marker = None;
    if let Ok(mut guard) = state().lock() {
        let mut retired = Vec::new();
        let targets = guard.native_detached_targets.clone();
        let Some(entry) = guard
            .installed_hwnds
            .entries
            .iter_mut()
            .find(|entry| entry.logical_registration == Some(registration))
        else {
            log_normalized_pointer_discard(
                registration.viewport_id(),
                Some(registration),
                input,
                NormalizedPointerDiscardReason::RegistrationNotInstalled,
            );
            return None;
        };
        let NativeDetachedInputBinding::Bound { target, gesture } = &mut entry.native_detached
        else {
            log_normalized_pointer_discard(
                registration.viewport_id(),
                Some(registration),
                input,
                NormalizedPointerDiscardReason::Unbound,
            );
            return None;
        };
        if matches!(input, NormalizedPointerInput::Pressed(_))
            && *gesture != NativeDetachedGesture::Idle
        {
            log_normalized_pointer_discard(
                registration.viewport_id(),
                Some(registration),
                input,
                NormalizedPointerDiscardReason::GestureOwned(gesture.clone()),
            );
        }
        let pointer_source = match input {
            NormalizedPointerInput::Pressed(source)
            | NormalizedPointerInput::Released(source)
            | NormalizedPointerInput::Cancelled(source) => match source {
                PointerInputSource::Mouse => NativePointerSource::Mouse,
                PointerInputSource::Touch(id) => NativePointerSource::Pointer(id),
            },
        };
        let mut kinds = Vec::new();
        match input {
            NormalizedPointerInput::Pressed(_) if *gesture == NativeDetachedGesture::Idle => {
                let operation =
                    egui::Id::unique(("detached-client-input-operation", native_input_sequence()));
                marker = Some(operation);
                kinds.push(native_client_input(
                    operation,
                    NativeClientBoundary::Pressed,
                ));
                if target.availability == NativeTargetAvailability::Blocked {
                    kinds.push(native_client_input(
                        operation,
                        NativeClientBoundary::Cancelled(NativeInputCancelReason::ModalOwned),
                    ));
                } else {
                    *gesture = NativeDetachedGesture::ClientPressed {
                        source: pointer_source,
                        operation,
                    };
                }
            }
            NormalizedPointerInput::Released(_) => {
                if let Some(operation) = gesture.client_operation(pointer_source) {
                    *gesture = NativeDetachedGesture::Idle;
                    kinds.push(native_client_input(
                        operation,
                        NativeClientBoundary::Released,
                    ));
                }
            }
            NormalizedPointerInput::Cancelled(_) => {
                if let Some(operation) = gesture.client_operation(pointer_source) {
                    *gesture = NativeDetachedGesture::Idle;
                    kinds.push(native_client_input(
                        operation,
                        NativeClientBoundary::Cancelled(NativeInputCancelReason::PointerCancelled),
                    ));
                }
            }
            _ => {}
        }
        let deliveries: Vec<_> = kinds
            .into_iter()
            .filter_map(|kind| {
                entry
                    .native_detached
                    .delivery(entry.hwnd_raw, &entry.subclass_owner, kind)
            })
            .collect();
        if let NativeDetachedInputBinding::Bound {
            target,
            gesture: NativeDetachedGesture::Idle,
        } = &mut entry.native_detached
            && let Some(latest) = targets
                .iter()
                .find(|latest| latest.registration == registration)
        {
            retired.push(NativeDetachedInputEffect::RetireTarget(std::mem::replace(
                target,
                latest.clone(),
            )));
        }
        guard.native_detached_effects.extend(
            deliveries
                .into_iter()
                .map(NativeDetachedInputEffect::Deliver),
        );
        guard.native_detached_effects.extend(retired);
    } else {
        log_normalized_pointer_discard(
            registration.viewport_id(),
            Some(registration),
            input,
            NormalizedPointerDiscardReason::InputStateUnavailable,
        );
    }
    dispatch_native_detached_input();
    marker
}

#[cfg(test)]
pub(crate) fn register_test_native_input_allocation(
    registration: egui::ViewportRegistration,
    hwnd: u64,
) -> NativeInputAllocationWitness {
    let mut guard = state().lock().unwrap();
    guard.register_hwnd(hwnd, registration.viewport_id());
    guard.bind_native_detached_registration(hwnd, Some(registration));
    let entry = guard.installed_hwnds.registration(hwnd).unwrap();
    let witness = NativeInputAllocationWitness {
        hwnd,
        epoch: Arc::downgrade(&entry.subclass_owner),
        registration,
    };
    drop(guard);
    dispatch_native_detached_input();
    witness
}

/// Exercise the backend allocation/retirement contract with synthetic HWNDs,
/// without installing a Win32 subclass on a real desktop window.
#[cfg(test)]
pub(crate) struct TestNativeWindowInputListener;

#[cfg(test)]
impl eframe::native_window_input::NativeWindowInputListener for TestNativeWindowInputListener {
    fn install(
        &self,
        allocation: eframe::native_window_input::NativeWindowAllocation,
    ) -> Result<Box<dyn eframe::native_window_input::NativeWindowInputLease>, String> {
        struct Lease(Option<NativeInputAllocationWitness>);
        impl eframe::native_window_input::NativeWindowInputLease for Lease {
            fn retire(&mut self) {
                if let Some(witness) = self.0.take() {
                    if let Ok(mut guard) = state().lock()
                        && let Some(entry) = guard.installed_hwnds.registration(witness.hwnd)
                        && Weak::ptr_eq(&witness.epoch, &Arc::downgrade(&entry.subclass_owner))
                    {
                        let subclass = entry.subclass_id();
                        guard.unregister_subclass(witness.hwnd, subclass);
                    }
                    dispatch_native_detached_input();
                }
            }
        }
        let hwnd = allocation
            .windows_hwnd
            .ok_or("test allocation has no HWND")?;
        Ok(Box::new(Lease(Some(
            register_test_native_input_allocation(allocation.registration, hwnd as u64),
        ))))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeTargetAvailability {
    Enabled,
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeInputCancelReason {
    ModalOwned,
    CaptureLost,
    PointerCancelled,
    CancelMode,
    FocusLost,
    Escape,
    /// The native button call returned without selecting a matching system command.
    CaptionButtonOutside,
    RetiredRegistration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeNonClientOutcome {
    Completed,
    MinimizeOwned,
    Cancelled(NativeInputCancelReason),
    CloseOwned,
}

/// Ordered control metadata, never an activation producer. The ordinary client
/// callback remains the sole producer of click/tap activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeClientBoundary {
    Pressed,
    Released,
    Cancelled(NativeInputCancelReason),
}

/// One canonical physical operation. Its marker travels beside its actual
/// RawInput press through take/append and layout replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeClientInputBoundary {
    pub(crate) operation: egui::Id,
    pub(crate) boundary: NativeClientBoundary,
}

#[derive(Clone, Debug)]
pub(crate) struct NativeDetachedInputSource {
    pub(crate) registration: egui::ViewportRegistration,
    pub(crate) hwnd: u64,
    pub(crate) epoch: NativeInputAllocationWitness,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeDetachedInputEventKind {
    NonClient(NativeNonClientOutcome),
    NativeMediaTouch(NativeNonClientOutcome),
    ClientBoundary(NativeClientInputBoundary),
}

#[derive(Clone, Debug)]
pub(crate) struct NativeDetachedInputEvent {
    pub(crate) source: NativeDetachedInputSource,
    pub(crate) sequence: u64,
    pub(crate) kind: NativeDetachedInputEventKind,
}

#[derive(Clone)]
pub(crate) struct NativeDetachedInputTarget {
    pub(crate) registration: egui::ViewportRegistration,
    pub(crate) kind: NativeDetachedInputTargetKind,
    pub(crate) availability: NativeTargetAvailability,
    // Only enqueue into the existing transport. This callback must not enter App.
    pub(crate) sink: Arc<dyn Fn(NativeDetachedInputEvent) + Send + Sync>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeDetachedInputTargetKind {
    Parked,
    ParkedLive,
}

/// Captured at native ingress. A later park, source switch or HWND reuse can
/// never assign the tail of this physical contact to a new activation owner.
#[derive(Clone, Debug)]
pub(crate) struct NativeMediaTouchToken {
    allocation: NativeInputAllocationWitness,
    operation: egui::Id,
    contact: egui::Id,
    scope: NativeMediaTouchScope,
}

#[derive(Clone, Debug)]
struct NativeMediaTouchScope {
    source_epoch: Arc<AtomicU64>,
    expected_source_epoch: u64,
    input_epoch: Arc<AtomicU64>,
    expected_input_epoch: u64,
    output_cancel: Arc<AtomicBool>,
}

impl NativeMediaTouchScope {
    fn is_current(&self) -> bool {
        self.source_epoch.load(Ordering::Acquire) == self.expected_source_epoch
            && self.input_epoch.load(Ordering::Acquire) == self.expected_input_epoch
            && !self.output_cancel.load(Ordering::Acquire)
    }
}

impl PartialEq for NativeMediaTouchScope {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source_epoch, &other.source_epoch)
            && self.expected_source_epoch == other.expected_source_epoch
            && Arc::ptr_eq(&self.input_epoch, &other.input_epoch)
            && self.expected_input_epoch == other.expected_input_epoch
            && Arc::ptr_eq(&self.output_cancel, &other.output_cancel)
    }
}

impl Eq for NativeMediaTouchScope {}

#[derive(Clone, Debug, Default)]
pub(crate) enum NativeMediaTouchRoute {
    #[default]
    Unstarted,
    Regular,
    CommandOwned(NativeMediaTouchToken),
    ActivateOnly(NativeMediaTouchToken),
    Suppressed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeMediaTouchPhase {
    ActivateOnly,
    CommandOwned,
    Cancelled(NativeInputCancelReason),
}

impl std::fmt::Debug for NativeDetachedInputTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeDetachedInputTarget")
            .field("registration", &self.registration)
            .field("availability", &self.availability)
            .finish_non_exhaustive()
    }
}

/// The OS selected one matching button command. This is a closed disposition,
/// not a second request: minimizing never authorizes viewer activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeButtonAction {
    ActivateViewer,
    MinimizeOwned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeNonClientPhase {
    Pressed,
    Released,
    ButtonActionCommitted(NativeButtonAction),
    Cancelled(NativeInputCancelReason),
    CloseOwned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeNonClientScope {
    InNativeCall(NativeDetachedCall),
    AwaitingRelease,
    InReleaseCall(NativeDetachedCall),
}

/// Identity belongs to the subclass invocation, not its message number or hit.
/// The same HWND and message can synchronously reenter with a different call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NativeDetachedCall {
    sequence: u64,
    message: u32,
    wparam: usize,
    origin: NativeMouseOrigin,
}

impl NativeDetachedCall {
    fn new(message: u32, wparam: usize, origin: NativeMouseOrigin) -> Self {
        Self {
            sequence: native_input_sequence(),
            message,
            wparam,
            origin,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum NativeDetachedDispatch {
    Hook,
    Subclass(NativeDetachedCall),
}

#[cfg(test)]
thread_local! {
    // Compatibility for older fake native drivers that dispatch and return in
    // separate steps. Reentrancy regressions use the explicit token directly.
    static TEST_NATIVE_CALLS: std::cell::RefCell<Vec<(u64, usize, NativeDetachedCall)>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

#[cfg(test)]
fn test_native_call(
    hwnd: u64,
    subclass: usize,
    message: u32,
    wparam: usize,
    origin: NativeMouseOrigin,
) -> NativeDetachedCall {
    let call = NativeDetachedCall::new(message, wparam, origin);
    TEST_NATIVE_CALLS.with(|calls| calls.borrow_mut().push((hwnd, subclass, call)));
    call
}

#[cfg(test)]
fn test_take_native_call(hwnd: u64, subclass: usize, message: u32) -> Option<NativeDetachedCall> {
    TEST_NATIVE_CALLS.with(|calls| {
        let mut calls = calls.borrow_mut();
        let index = calls
            .iter()
            .rposition(|(h, s, call)| *h == hwnd && *s == subclass && call.message == message)?;
        Some(calls.remove(index).2)
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativePointerSource {
    Mouse,
    Pointer(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeMouseOrigin {
    Ordinary,
    PointerPromotion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NativeNonClientPressTarget {
    hit: u32,
}

impl NativeNonClientPressTarget {
    fn is_button(self) -> bool {
        matches!(self.hit, HTMINBUTTON | HTMAXBUTTON | HTHELP)
    }

    fn matches_button_command(self, command: u32) -> bool {
        match self.hit {
            HTMINBUTTON => matches!(command, SC_MINIMIZE | SC_RESTORE),
            HTMAXBUTTON => matches!(command, SC_MAXIMIZE | SC_RESTORE),
            HTHELP => command == SC_CONTEXTHELP,
            _ => false,
        }
    }

    fn is_move_or_resize(self) -> bool {
        matches!(
            self.hit,
            HTCAPTION
                | HTGROWBOX
                | HTLEFT
                | HTRIGHT
                | HTTOP
                | HTTOPLEFT
                | HTTOPRIGHT
                | HTBOTTOM
                | HTBOTTOMLEFT
                | HTBOTTOMRIGHT
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum NativeDetachedGesture {
    #[default]
    Idle,
    ClientPressed {
        source: NativePointerSource,
        operation: egui::Id,
    },
    ClientPhysicalReleased {
        source: NativePointerSource,
        operation: egui::Id,
    },
    NonClient {
        source: NativePointerSource,
        press_target: NativeNonClientPressTarget,
        phase: NativeNonClientPhase,
        scope: NativeNonClientScope,
    },
    NativeMediaTouch {
        operation: egui::Id,
        contacts: Vec<egui::Id>,
        phase: NativeMediaTouchPhase,
        scope: NativeMediaTouchScope,
    },
}

impl NativeDetachedGesture {
    fn client_operation(&self, source: NativePointerSource) -> Option<egui::Id> {
        match *self {
            Self::ClientPressed {
                source: owner,
                operation,
            }
            | Self::ClientPhysicalReleased {
                source: owner,
                operation,
            } if owner == source => Some(operation),
            _ => None,
        }
    }
}

fn native_client_input(
    operation: egui::Id,
    boundary: NativeClientBoundary,
) -> NativeDetachedInputEventKind {
    NativeDetachedInputEventKind::ClientBoundary(NativeClientInputBoundary {
        operation,
        boundary,
    })
}

#[derive(Clone, Debug, Default)]
enum NativeDetachedInputBinding {
    #[default]
    Unbound,
    Bound {
        target: NativeDetachedInputTarget,
        gesture: NativeDetachedGesture,
    },
}

struct NativeDetachedInputDelivery {
    sink: Arc<dyn Fn(NativeDetachedInputEvent) + Send + Sync>,
    event: NativeDetachedInputEvent,
}

/// Delivery and resource destruction share the same synchronous flush boundary.
/// In particular the last sink can own an egui Context, whose destruction may
/// retire native input again, so it must never run under the input-state lock.
enum NativeDetachedInputEffect {
    Deliver(NativeDetachedInputDelivery),
    RetireBinding(NativeDetachedInputBinding),
    RetireTarget(NativeDetachedInputTarget),
}

fn native_input_sequence() -> u64 {
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    SEQUENCE.fetch_add(1, Ordering::Relaxed)
}

impl NativeDetachedInputBinding {
    fn delivery(
        &self,
        hwnd: u64,
        epoch: &Arc<()>,
        kind: NativeDetachedInputEventKind,
    ) -> Option<NativeDetachedInputDelivery> {
        let Self::Bound { target, .. } = self else {
            return None;
        };
        Some(NativeDetachedInputDelivery {
            sink: Arc::clone(&target.sink),
            event: NativeDetachedInputEvent {
                source: NativeDetachedInputSource {
                    registration: target.registration,
                    hwnd,
                    epoch: NativeInputAllocationWitness {
                        hwnd,
                        epoch: Arc::downgrade(epoch),
                        #[cfg(test)]
                        registration: target.registration,
                    },
                },
                sequence: native_input_sequence(),
                kind,
            },
        })
    }

    fn cancel(&mut self, reason: NativeInputCancelReason) -> Option<NativeDetachedInputEventKind> {
        let Self::Bound { gesture, .. } = self else {
            return None;
        };
        if let NativeDetachedGesture::NativeMediaTouch { phase, .. } = gesture {
            // Keep all contacts until their native tails drain. In particular,
            // closing a modal must not revive an older multi-contact stream.
            return if *phase == NativeMediaTouchPhase::ActivateOnly {
                *phase = NativeMediaTouchPhase::Cancelled(reason);
                Some(NativeDetachedInputEventKind::NativeMediaTouch(
                    NativeNonClientOutcome::Cancelled(reason),
                ))
            } else {
                None
            };
        }
        match std::mem::take(gesture) {
            NativeDetachedGesture::Idle => None,
            NativeDetachedGesture::ClientPressed { operation, .. }
            | NativeDetachedGesture::ClientPhysicalReleased { operation, .. } => Some(
                native_client_input(operation, NativeClientBoundary::Cancelled(reason)),
            ),
            NativeDetachedGesture::NonClient {
                phase: NativeNonClientPhase::CloseOwned,
                ..
            } => Some(NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::CloseOwned,
            )),
            NativeDetachedGesture::NonClient { .. } => Some(
                NativeDetachedInputEventKind::NonClient(NativeNonClientOutcome::Cancelled(reason)),
            ),
            NativeDetachedGesture::NativeMediaTouch { .. } => unreachable!(),
        }
    }
}

#[derive(Debug)]
struct InstalledHwnd {
    hwnd_raw: u64,
    viewport: egui::ViewportId,
    // This allocation stays alive in the backend-owned lease until explicit
    // retirement. Its address also distinguishes a reused numeric HWND from
    // callbacks/cleanup belonging to its previous native allocation.
    subclass_owner: Arc<()>,
    logical_registration: Option<egui::ViewportRegistration>,
    native_detached: NativeDetachedInputBinding,
}

#[derive(Clone, Debug)]
struct NativeInputIdentity {
    hwnd_raw: u64,
    viewport: egui::ViewportId,
    subclass_owner: Arc<()>,
}

impl NativeInputIdentity {
    fn subclass_id(&self) -> usize {
        Arc::as_ptr(&self.subclass_owner) as usize
    }
}

impl InstalledHwnd {
    fn subclass_id(&self) -> usize {
        Arc::as_ptr(&self.subclass_owner) as usize
    }

    fn identity(&self) -> NativeInputIdentity {
        NativeInputIdentity {
            hwnd_raw: self.hwnd_raw,
            viewport: self.viewport,
            subclass_owner: Arc::clone(&self.subclass_owner),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegisterHwndResult {
    Inserted,
    AlreadyRegistered,
    ConflictingViewport(egui::ViewportId),
}

#[derive(Default)]
struct HwndViewportRegistry {
    entries: Vec<InstalledHwnd>,
}

impl HwndViewportRegistry {
    fn register(&mut self, hwnd_raw: u64, viewport: egui::ViewportId) -> RegisterHwndResult {
        if let Some(existing) = self.entries.iter().find(|entry| entry.hwnd_raw == hwnd_raw) {
            return if existing.viewport == viewport {
                RegisterHwndResult::AlreadyRegistered
            } else {
                RegisterHwndResult::ConflictingViewport(existing.viewport)
            };
        }
        self.entries.push(InstalledHwnd {
            hwnd_raw,
            viewport,
            subclass_owner: Arc::new(()),
            logical_registration: None,
            native_detached: NativeDetachedInputBinding::Unbound,
        });
        RegisterHwndResult::Inserted
    }

    fn registration(&self, hwnd_raw: u64) -> Option<&InstalledHwnd> {
        self.entries.iter().find(|entry| entry.hwnd_raw == hwnd_raw)
    }

    fn owns_subclass(&self, hwnd_raw: u64, subclass_id: usize) -> bool {
        self.registration(hwnd_raw)
            .is_some_and(|entry| entry.subclass_id() == subclass_id)
    }

    fn viewport_for_hwnd(&self, hwnd_raw: u64) -> Option<egui::ViewportId> {
        self.entries
            .iter()
            .find(|entry| entry.hwnd_raw == hwnd_raw)
            .map(|entry| entry.viewport)
    }

    fn contains_viewport(&self, viewport: egui::ViewportId) -> bool {
        self.entries.iter().any(|entry| entry.viewport == viewport)
    }

    fn remove(&mut self, hwnd_raw: u64) -> Option<InstalledHwnd> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.hwnd_raw == hwnd_raw)?;
        Some(self.entries.remove(index))
    }

    fn unique_viewports(&self) -> Vec<egui::ViewportId> {
        let mut viewports = Vec::new();
        for entry in &self.entries {
            if !viewports.contains(&entry.viewport) {
                viewports.push(entry.viewport);
            }
        }
        viewports
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

struct ViewportReturnKeyState {
    viewport: egui::ViewportId,
    keys: ReturnKeyState,
}

#[derive(Default)]
struct ViewportReturnKeyStates {
    entries: Vec<ViewportReturnKeyState>,
}

impl ViewportReturnKeyStates {
    fn apply_edge(&mut self, viewport: egui::ViewportId, edge: &KeyEdge) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.viewport == viewport)
        {
            entry.keys.apply_edge(edge);
            return;
        }
        let mut keys = ReturnKeyState::default();
        keys.apply_edge(edge);
        self.entries.push(ViewportReturnKeyState { viewport, keys });
    }

    fn is_down(&self, viewport: egui::ViewportId, extended: bool) -> bool {
        self.entries
            .iter()
            .find(|entry| entry.viewport == viewport)
            .is_some_and(|entry| entry.keys.is_down(extended))
    }

    fn clear_viewport(&mut self, viewport: egui::ViewportId) {
        self.entries.retain(|entry| entry.viewport != viewport);
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Retain whole-owner Return-key state cleanup; production focus transitions currently clear individual viewports, while fixtures reset the entire owner"
        )
    )]
    fn clear(&mut self) {
        self.entries.clear();
    }
}

#[derive(Clone, Copy, Debug)]
struct QueuedSyntheticCommand {
    sequence: u64,
    command: SyntheticKeyCommand,
}

#[derive(Clone, Copy, Debug)]
struct HeldSyntheticKey {
    key: SyntheticNavigationKey,
    modifiers: SyntheticModifiers,
    target: SyntheticRoutingTarget,
    hold_id: Option<u64>,
    next_repeat_at: Instant,
    repeat_interval: Duration,
    order: u64,
    materialized_down_count: u64,
    materialized_repeat_count: u64,
}

#[derive(Clone, Copy, Debug)]
struct MaterializedSyntheticEvent {
    #[cfg(any(test, feature = "test-script"))]
    test_script_op: u64,
    at: Instant,
    key: SyntheticNavigationKey,
    target: SyntheticRoutingTarget,
    hold_id: Option<u64>,
    pressed: bool,
    repeat: bool,
    modifiers: SyntheticModifiers,
}

impl MaterializedSyntheticEvent {
    fn key_edge(self) -> KeyEdge {
        let slot = self.key.physical_slot();
        KeyEdge {
            operation_id: KeyOperationId::unassigned(),
            source_hwnd: self.target.hwnd,
            source_viewport: self.target.viewport,
            virtual_key: slot.vk,
            scan_code: self.key.scan_code(),
            extended: slot.extended,
            pressed: self.pressed,
            repeat: self.repeat,
            ctrl: self.modifiers.ctrl,
            shift: self.modifiers.shift,
            alt: self.modifiers.alt,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum SyntheticInputFact {
    HoldBegin {
        hold_id: u64,
        key: SyntheticNavigationKey,
        target: SyntheticRoutingTarget,
        repeat_delay: Duration,
        repeat_hz: f64,
    },
    HoldEnd {
        hold_id: u64,
        down_count: u64,
        repeat_count: u64,
        up_count: u64,
    },
    FrameInput {
        hold_id: u64,
        held: bool,
        edge_count: u64,
        // Number of repeat edges materialized in this outer input frame.
        // The analyzer uses values greater than one as accumulated-repeat
        // evidence; Down and Up are represented by edge_count instead.
        materialized_in_frame: u64,
    },
}

#[derive(Debug)]
struct SyntheticMaterialization {
    armed: bool,
    events: Vec<MaterializedSyntheticEvent>,
    facts: Vec<SyntheticInputFact>,
    final_modifiers: SyntheticModifiers,
    issue: Option<SyntheticInputIssue>,
}

impl SyntheticMaterialization {
    fn disarmed() -> Self {
        Self {
            armed: false,
            events: Vec::new(),
            facts: Vec::new(),
            final_modifiers: SyntheticModifiers::default(),
            issue: None,
        }
    }
}

struct SyntheticTimeline {
    armed: bool,
    commands: VecDeque<QueuedSyntheticCommand>,
    held: Vec<HeldSyntheticKey>,
    #[cfg_attr(not(test), allow(dead_code))]
    next_sequence: u64,
    repeat_delay: Duration,
    repeat_interval: Duration,
    #[cfg(all(windows, any(test, feature = "test-script")))]
    pointer: SyntheticPointerTransaction,
    #[cfg(all(windows, any(test, feature = "test-script")))]
    next_pointer_transaction_id: u64,
}

impl Default for SyntheticTimeline {
    fn default() -> Self {
        Self {
            armed: false,
            commands: VecDeque::new(),
            held: Vec::new(),
            next_sequence: 0,
            repeat_delay: DEFAULT_REPEAT_DELAY,
            repeat_interval: DEFAULT_REPEAT_INTERVAL,
            #[cfg(all(windows, any(test, feature = "test-script")))]
            pointer: SyntheticPointerTransaction::Idle,
            #[cfg(all(windows, any(test, feature = "test-script")))]
            next_pointer_transaction_id: 1,
        }
    }
}

impl SyntheticTimeline {
    fn retire_hwnd(&mut self, hwnd: u64) {
        self.held.retain(|held| held.target.hwnd != hwnd);
        #[cfg(all(windows, any(test, feature = "test-script")))]
        self.pointer.retire_hwnd(hwnd);
    }

    #[cfg(any(test, feature = "test-script"))]
    fn arm(&mut self) {
        *self = Self::default();
        self.armed = true;
    }

    #[cfg(any(test, feature = "test-script"))]
    fn disarm(&mut self) {
        *self = Self::default();
    }

    #[cfg(any(test, feature = "test-script"))]
    fn set_repeat(&mut self, delay: Duration, hz: f64) -> bool {
        if !hz.is_finite() || hz <= 0.0 {
            return false;
        }
        let interval = Duration::from_secs_f64(1.0 / hz);
        if interval.is_zero() {
            return false;
        }
        self.repeat_delay = delay;
        self.repeat_interval = interval;
        true
    }

    #[cfg(any(test, feature = "test-script"))]
    fn is_idle(&self) -> bool {
        let key_idle = self.commands.is_empty() && self.held.is_empty();
        #[cfg(all(windows, any(test, feature = "test-script")))]
        let pointer_idle = self.pointer.is_idle();
        #[cfg(not(all(windows, any(test, feature = "test-script"))))]
        let pointer_idle = true;
        key_idle && pointer_idle
    }

    #[cfg(all(windows, any(test, feature = "test-script")))]
    fn queue_pointer_down(
        &mut self,
        request: SyntheticPointerDownRequest,
        completion: mpsc::SyncSender<Result<SyntheticPointerCompletion, String>>,
    ) -> Result<SyntheticPointerCancelHandle, String> {
        if !self.armed {
            return Err("synthetic input is not armed".to_string());
        }
        let transaction_id = self.next_pointer_transaction_id;
        self.next_pointer_transaction_id = self.next_pointer_transaction_id.wrapping_add(1).max(1);
        let step_id = transaction_id.wrapping_shl(32);
        let owner = request.owner.clone();
        self.pointer.queue_down(SyntheticPointerStep {
            step_id,
            latch: SyntheticPointerLatch {
                transaction_id,
                owner: request.owner,
                region: request.region,
                mode: request.mode,
                region_geometry_token: request.region_geometry_token,
                press_page_index: request.press_page_index,
                press_item_identity: request.press_item_identity,
                widget_id: request.widget_id,
                press_rect: request.press_rect,
                coordinate_frame: request.coordinate_frame,
                press_pixels_per_point: request.press_pixels_per_point,
                press_point: request.press_point,
            },
            kind: SyntheticPointerStepKind::Down {
                point: request.press_point,
            },
            completion: Some(completion),
        })?;
        Ok(SyntheticPointerCancelHandle {
            transaction_id,
            step_id,
            owner,
        })
    }

    #[cfg(all(windows, any(test, feature = "test-script")))]
    fn queue_pointer_held(
        &mut self,
        request: SyntheticPointerRequestedHeldStep,
        completion: mpsc::SyncSender<Result<SyntheticPointerCompletion, String>>,
    ) -> Result<u64, String> {
        if !self.armed {
            return Err("synthetic input is not armed".to_string());
        }
        self.pointer.queue_held(request, completion)
    }

    #[cfg(all(windows, any(test, feature = "test-script")))]
    fn queue_pointer_held_normalized(
        &mut self,
        expected_owner: &SyntheticPointerOwner,
        phase: SyntheticPointerHeldPhase,
        normalized: [f32; 2],
        completion: mpsc::SyncSender<Result<SyntheticPointerCompletion, String>>,
    ) -> Result<SyntheticPointerCancelHandle, String> {
        let latch = self
            .pointer
            .held_latch()
            .cloned()
            .ok_or_else(|| SyntheticPointerFailure::NotHeld.describe().to_string())?;
        if latch.owner != *expected_owner {
            self.pointer.cancel();
            return Err(format!(
                "selected pointer owner/catalog changed during gesture: latched={} selected={}",
                latch.owner.identity.describe(),
                expected_owner.identity.describe()
            ));
        }
        let rect = latch.press_rect;
        let point = egui::pos2(
            egui::lerp(rect.x_range(), normalized[0]),
            egui::lerp(rect.y_range(), normalized[1]),
        );
        let request = match phase {
            SyntheticPointerHeldPhase::Move => SyntheticPointerRequestedHeldStep::Move { point },
            SyntheticPointerHeldPhase::Up => {
                SyntheticPointerRequestedHeldStep::Up { final_point: point }
            }
        };
        let step_id = self.queue_pointer_held(request, completion)?;
        Ok(SyntheticPointerCancelHandle {
            transaction_id: latch.transaction_id,
            step_id,
            owner: latch.owner,
        })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn enqueue(&mut self, command: SyntheticKeyCommand) {
        let queued = QueuedSyntheticCommand {
            sequence: self.next_sequence,
            command,
        };
        self.next_sequence = self.next_sequence.wrapping_add(1);
        let index = self
            .commands
            .iter()
            .position(|existing| {
                (existing.command.at, existing.sequence) > (queued.command.at, queued.sequence)
            })
            .unwrap_or(self.commands.len());
        self.commands.insert(index, queued);
    }

    fn modifiers(&self) -> SyntheticModifiers {
        self.held
            .iter()
            .fold(SyntheticModifiers::default(), |current, held| {
                current.union(held.modifiers)
            })
    }

    fn physical_key_down(&self, slot: PhysicalKeySlot) -> bool {
        if !self.armed {
            return false;
        }
        let modifiers = self.modifiers();
        match slot.vk {
            0x10 => modifiers.shift,
            0x11 => modifiers.ctrl,
            0x12 => modifiers.alt,
            // Sided modifier slots are intentionally outside the initial
            // synthetic navigation API.
            0xA0..=0xA5 => false,
            _ => self.held.iter().any(|held| {
                let held_slot = held.key.physical_slot();
                held_slot.vk == slot.vk && (slot.vk != 0x0D || held_slot.extended == slot.extended)
            }),
        }
    }

    fn next_repeat_index_through(&self, cutoff: Instant) -> Option<usize> {
        self.held
            .iter()
            .enumerate()
            .filter(|(_, held)| held.next_repeat_at <= cutoff)
            .min_by_key(|(_, held)| (held.next_repeat_at, held.order))
            .map(|(index, _)| index)
    }

    fn emit_repeats_through(
        &mut self,
        cutoff: Instant,
        events: &mut Vec<MaterializedSyntheticEvent>,
    ) {
        while let Some(index) = self.next_repeat_index_through(cutoff) {
            let modifiers = self.modifiers();
            let held = &mut self.held[index];
            let at = held.next_repeat_at;
            held.materialized_repeat_count = held.materialized_repeat_count.saturating_add(1);
            events.push(MaterializedSyntheticEvent {
                #[cfg(any(test, feature = "test-script"))]
                test_script_op: 0,
                at,
                key: held.key,
                target: held.target,
                hold_id: held.hold_id,
                pressed: true,
                repeat: true,
                modifiers,
            });
            held.next_repeat_at += held.repeat_interval;
        }
    }

    fn release_key(
        &mut self,
        key: SyntheticNavigationKey,
        hold_id: Option<u64>,
        at: Instant,
        events: &mut Vec<MaterializedSyntheticEvent>,
        facts: &mut Vec<SyntheticInputFact>,
        collect_facts: bool,
    ) {
        let Some(index) = self.held.iter().position(|held| {
            held.key == key && hold_id.map_or(true, |hold_id| held.hold_id == Some(hold_id))
        }) else {
            return;
        };
        let modifiers = self.modifiers();
        let held = self.held.remove(index);
        events.push(MaterializedSyntheticEvent {
            #[cfg(any(test, feature = "test-script"))]
            test_script_op: 0,
            at,
            key: held.key,
            target: held.target,
            hold_id: held.hold_id,
            pressed: false,
            repeat: false,
            modifiers,
        });
        if collect_facts && let Some(hold_id) = held.hold_id {
            facts.push(SyntheticInputFact::HoldEnd {
                hold_id,
                down_count: held.materialized_down_count,
                repeat_count: held.materialized_repeat_count,
                up_count: 1,
            });
        }
    }

    fn cancel_all_at(
        &mut self,
        at: Instant,
        events: &mut Vec<MaterializedSyntheticEvent>,
        facts: &mut Vec<SyntheticInputFact>,
        collect_facts: bool,
    ) {
        while !self.held.is_empty() {
            let index = self
                .held
                .iter()
                .enumerate()
                .min_by_key(|(_, held)| held.order)
                .map(|(index, _)| index)
                .unwrap_or(0);
            let modifiers = self.modifiers();
            let held = self.held.remove(index);
            events.push(MaterializedSyntheticEvent {
                #[cfg(any(test, feature = "test-script"))]
                test_script_op: 0,
                at,
                key: held.key,
                target: held.target,
                hold_id: held.hold_id,
                pressed: false,
                repeat: false,
                modifiers,
            });
            if collect_facts && let Some(hold_id) = held.hold_id {
                facts.push(SyntheticInputFact::HoldEnd {
                    hold_id,
                    down_count: held.materialized_down_count,
                    repeat_count: held.materialized_repeat_count,
                    up_count: 1,
                });
            }
        }
    }

    fn append_frame_input_facts(
        &self,
        events: &[MaterializedSyntheticEvent],
        facts: &mut Vec<SyntheticInputFact>,
    ) {
        let mut hold_ids = Vec::new();
        for hold_id in events
            .iter()
            .filter_map(|event| event.hold_id)
            .chain(self.held.iter().filter_map(|held| held.hold_id))
        {
            if !hold_ids.contains(&hold_id) {
                hold_ids.push(hold_id);
            }
        }
        for hold_id in hold_ids {
            facts.push(SyntheticInputFact::FrameInput {
                hold_id,
                held: self.held.iter().any(|held| held.hold_id == Some(hold_id)),
                edge_count: events
                    .iter()
                    .filter(|event| event.hold_id == Some(hold_id))
                    .count() as u64,
                materialized_in_frame: events
                    .iter()
                    .filter(|event| event.hold_id == Some(hold_id) && event.repeat)
                    .count() as u64,
            });
        }
    }

    fn materialize<F, R>(
        &mut self,
        now: Instant,
        mut resolve: R,
        mut focused: F,
        collect_facts: bool,
    ) -> SyntheticMaterialization
    where
        F: FnMut(egui::ViewportId) -> Option<bool>,
        R: FnMut() -> Result<SyntheticRoutingTarget, SyntheticRoutingTargetError>,
    {
        if !self.armed {
            return SyntheticMaterialization::disarmed();
        }

        let mut events = Vec::new();
        let mut facts = Vec::new();
        if let Some(lost) = self
            .held
            .iter()
            .find(|held| focused(held.target.viewport) == Some(false))
            .map(|held| held.target.viewport)
        {
            self.cancel_all_at(now, &mut events, &mut facts, collect_facts);
            self.commands.clear();
            if collect_facts {
                self.append_frame_input_facts(&events, &mut facts);
            }
            return SyntheticMaterialization {
                armed: true,
                events,
                facts,
                final_modifiers: SyntheticModifiers::default(),
                issue: Some(SyntheticInputIssue::FocusLost { viewport: lost }),
            };
        }

        let mut issue = None;
        loop {
            let Some(queued) = self.commands.front().copied() else {
                break;
            };
            if queued.command.at > now {
                break;
            }

            // Repeats due at the same timestamp as an Up/Cancel are emitted
            // first, preserving Down -> due repeats -> Up after a sleeping UI.
            self.emit_repeats_through(queued.command.at, &mut events);
            match queued.command.kind {
                SyntheticKeyCommandKind::Down { key, modifiers }
                | SyntheticKeyCommandKind::DownForTarget { key, modifiers, .. } => {
                    let routing = resolve();
                    if let SyntheticKeyCommandKind::DownForTarget { target, .. } =
                        queued.command.kind
                        && routing != Ok(target)
                    {
                        // A selected diagnostic owner is a constraint, not a
                        // request to wait for or activate that window later.
                        self.commands.clear();
                        issue = Some(SyntheticInputIssue::KeyTargetMismatch {
                            expected: target,
                            actual: routing,
                        });
                        break;
                    }
                    if self.held.iter().any(|held| held.key == key) {
                        self.commands.pop_front();
                        continue;
                    }
                    let target = match routing {
                        Ok(target) => target,
                        Err(error) => {
                            issue = Some(SyntheticInputIssue::WaitingForRouting(error));
                            break;
                        }
                    };
                    if focused(target.viewport) != Some(true) {
                        issue = Some(SyntheticInputIssue::WaitingForFocus(target));
                        break;
                    }
                    self.commands.pop_front();
                    self.held.push(HeldSyntheticKey {
                        key,
                        modifiers,
                        target,
                        hold_id: queued.command.hold_id,
                        next_repeat_at: queued.command.at + self.repeat_delay,
                        repeat_interval: self.repeat_interval,
                        order: queued.sequence,
                        materialized_down_count: 1,
                        materialized_repeat_count: 0,
                    });
                    events.push(MaterializedSyntheticEvent {
                        #[cfg(any(test, feature = "test-script"))]
                        test_script_op: 0,
                        at: queued.command.at,
                        key,
                        target,
                        hold_id: queued.command.hold_id,
                        pressed: true,
                        repeat: false,
                        modifiers: self.modifiers(),
                    });
                    if collect_facts && let Some(hold_id) = queued.command.hold_id {
                        facts.push(SyntheticInputFact::HoldBegin {
                            hold_id,
                            key,
                            target,
                            repeat_delay: self.repeat_delay,
                            repeat_hz: 1.0 / self.repeat_interval.as_secs_f64(),
                        });
                    }
                }
                SyntheticKeyCommandKind::Up { key } => {
                    #[cfg(any(test, feature = "test-script"))]
                    let before_release = events.len();
                    self.commands.pop_front();
                    self.release_key(
                        key,
                        queued.command.hold_id,
                        queued.command.at,
                        &mut events,
                        &mut facts,
                        collect_facts,
                    );
                    #[cfg(any(test, feature = "test-script"))]
                    if events.len() > before_release {
                        // release_key appended this command's Up with its exact held HWND
                        // and viewport. Cancellation/repeats never inherit the operation.
                        events.last_mut().unwrap().test_script_op = queued.command.test_script_op;
                    }
                }
                SyntheticKeyCommandKind::CancelAll => {
                    self.commands.pop_front();
                    self.cancel_all_at(queued.command.at, &mut events, &mut facts, collect_facts);
                }
            }
        }
        if issue.is_none() {
            self.emit_repeats_through(now, &mut events);
        }

        if collect_facts {
            self.append_frame_input_facts(&events, &mut facts);
        }

        SyntheticMaterialization {
            armed: true,
            events,
            facts,
            final_modifiers: self.modifiers(),
            issue,
        }
    }
}

#[derive(Default)]
struct KeyInputState {
    installed_hwnds: HwndViewportRegistry,
    native_detached_targets: Vec<NativeDetachedInputTarget>,
    native_detached_effects: Vec<NativeDetachedInputEffect>,
    pending: VecDeque<KeyEdge>,
    frame: Vec<KeyEdge>,
    /// Immutable delivery facts, including edges already claimed by handlers.
    operation_frame: Vec<KeyEdge>,
    /// Per-dispatch-owner operation claims. Edges remain visible to other handlers.
    key_down_dispatches: Vec<(egui::Id, KeyOperationId)>,
    ingress_batch: Option<u64>,
    ingress_ordinal: u64,
    frame_active_viewports: Vec<egui::ViewportId>,
    return_keys: ViewportReturnKeyStates,
    logged_unregistered_hwnds: Vec<u64>,
    synthetic: SyntheticTimeline,
    // Plugin transports outlive timeline arm/disarm. Keep their native input
    // retirement ownership here, alongside the HWND registry and edge queues.
    prepared_frames: Vec<Weak<Mutex<PreparedSyntheticFrame>>>,
    synthetic_logical_gestures: Vec<SyntheticLogicalGesture>,
    #[cfg(test)]
    test_foreground_hwnd: Option<u64>,
}

impl KeyInputState {
    fn bind_native_detached_registration(
        &mut self,
        hwnd: u64,
        registration: Option<egui::ViewportRegistration>,
    ) {
        let target = registration.and_then(|registration| {
            self.native_detached_targets
                .iter()
                .find(|target| target.registration == registration)
                .cloned()
        });
        if let Some(entry) = self
            .installed_hwnds
            .entries
            .iter_mut()
            .find(|entry| entry.hwnd_raw == hwnd)
        {
            entry.logical_registration = registration;
            if let Some(target) = target {
                let retired = std::mem::replace(
                    &mut entry.native_detached,
                    NativeDetachedInputBinding::Bound {
                        target,
                        gesture: NativeDetachedGesture::Idle,
                    },
                );
                self.native_detached_effects
                    .push(NativeDetachedInputEffect::RetireBinding(retired));
            }
        }
    }

    fn register_hwnd(&mut self, hwnd_raw: u64, viewport: egui::ViewportId) -> RegisterHwndResult {
        let result = self.installed_hwnds.register(hwnd_raw, viewport);
        if matches!(result, RegisterHwndResult::Inserted) {
            self.logged_unregistered_hwnds
                .retain(|logged| *logged != hwnd_raw);
        }
        result
    }

    fn unregister_hwnd(&mut self, hwnd_raw: u64) -> Option<egui::ViewportId> {
        if let Some(entry) = self
            .installed_hwnds
            .entries
            .iter_mut()
            .find(|entry| entry.hwnd_raw == hwnd_raw)
            && let Some(kind) = entry
                .native_detached
                .cancel(NativeInputCancelReason::RetiredRegistration)
            && let Some(delivery) =
                entry
                    .native_detached
                    .delivery(hwnd_raw, &entry.subclass_owner, kind)
        {
            self.native_detached_effects
                .push(NativeDetachedInputEffect::Deliver(delivery));
        }
        let removed = self.installed_hwnds.remove(hwnd_raw)?;
        let viewport = removed.viewport;
        self.native_detached_effects
            .push(NativeDetachedInputEffect::RetireBinding(
                removed.native_detached,
            ));
        // Edges are stamped with their source HWND. Once that HWND dies, do
        // not let an edge queued before WM_NCDESTROY reach a recreated
        // viewport that happens to reuse the same ViewportId.
        self.pending.retain(|edge| edge.source_hwnd != hwnd_raw);
        self.frame.retain(|edge| edge.source_hwnd != hwnd_raw);
        self.operation_frame
            .retain(|edge| edge.source_hwnd != hwnd_raw);
        self.synthetic.retire_hwnd(hwnd_raw);
        self.retire_prepared_hwnd(hwnd_raw, viewport);
        for gesture in &mut self.synthetic_logical_gestures {
            if let SyntheticLogicalGesture::Held {
                source,
                registration,
                input,
            } = *gesture
                && source.hwnd == hwnd_raw
            {
                *gesture = SyntheticLogicalGesture::Releasing {
                    source,
                    registration,
                    input,
                };
            }
        }
        if !self.installed_hwnds.contains_viewport(viewport) {
            self.return_keys.clear_viewport(viewport);
            self.frame_active_viewports
                .retain(|active| *active != viewport);
        }
        Some(viewport)
    }

    fn retire_prepared_hwnd(&mut self, hwnd: u64, viewport: egui::ViewportId) {
        let final_modifiers = self.synthetic.modifiers().to_egui();
        self.prepared_frames.retain(|weak| {
            let Some(prepared) = weak.upgrade() else {
                return false;
            };
            if let Ok(mut frame) = prepared.lock() {
                frame.batches.retain(|batch| batch.target.hwnd != hwnd);
                frame
                    .hold_attributions
                    .retain(|(target, _)| *target != viewport);
                frame.final_modifiers = final_modifiers;
                #[cfg(all(windows, any(test, feature = "test-script")))]
                if matches!(
                    &frame.pointer_delivery,
                    PreparedSyntheticPointerDelivery::Pending(pointer)
                        | PreparedSyntheticPointerDelivery::Delivered(pointer)
                        if pointer.step.latch.owner.identity.hwnd() == hwnd
                ) {
                    frame.pointer_delivery = PreparedSyntheticPointerDelivery::Absent;
                }
            }
            true
        });
    }

    fn record_synthetic_logical_input(
        &mut self,
        source: SyntheticRoutingTarget,
        registration: egui::ViewportRegistration,
        input: SyntheticLogicalInput,
        pressed: bool,
    ) {
        self.synthetic_logical_gestures.retain(|gesture| {
            !matches!(gesture, SyntheticLogicalGesture::Held { source: held_source, registration: held_registration, input: held_input }
                if *held_source == source && *held_registration == registration && held_input.same_slot(input))
        });
        if pressed {
            self.synthetic_logical_gestures
                .push(SyntheticLogicalGesture::Held {
                    source,
                    registration,
                    input,
                });
        }
    }

    fn take_synthetic_logical_terminations(
        &mut self,
        viewport: egui::ViewportId,
        mut registration_is_live: impl FnMut(egui::ViewportRegistration) -> bool,
    ) -> Vec<(egui::ViewportRegistration, SyntheticLogicalInput)> {
        let mut terminations = Vec::new();
        self.synthetic_logical_gestures.retain(|gesture| {
            match *gesture {
                SyntheticLogicalGesture::Releasing {
                    source,
                    registration,
                    input,
                } => {
                    if !registration_is_live(registration) {
                        return false;
                    }
                    if source.viewport != viewport {
                        return true;
                    }
                    terminations.push((registration, input));
                    return false;
                }
                _ => {}
            }
            true
        });
        terminations
    }

    #[cfg(all(windows, any(test, feature = "test-script")))]
    fn relinquish_synthetic_pointer(&mut self, viewport: egui::ViewportId) {
        for gesture in &mut self.synthetic_logical_gestures {
            if let SyntheticLogicalGesture::Held {
                source,
                registration,
                input: input @ SyntheticLogicalInput::Primary { .. },
            } = *gesture
                && source.viewport == viewport
            {
                *gesture = SyntheticLogicalGesture::Releasing {
                    source,
                    registration,
                    input,
                };
            }
        }
    }

    fn relinquish_synthetic_keys(
        &mut self,
        registration: egui::ViewportRegistration,
        keys: &[egui::Key],
    ) {
        for gesture in &mut self.synthetic_logical_gestures {
            if let SyntheticLogicalGesture::Held {
                source,
                registration: held_registration,
                input: input @ SyntheticLogicalInput::Key { key, .. },
            } = *gesture
                && held_registration == registration
                && keys.contains(&key)
            {
                // Finish the old level before the incoming physical Down. Its
                // owner is consumed in this hook, never on a later retirement.
                *gesture = SyntheticLogicalGesture::Releasing {
                    source,
                    registration,
                    input,
                };
            }
        }
    }

    fn admit_synthetic_key(
        &mut self,
        source: SyntheticRoutingTarget,
        registration: egui::ViewportRegistration,
        event: &PreparedSyntheticKey,
        key_down_before: bool,
    ) -> bool {
        let input = SyntheticLogicalInput::Key {
            key: event.key,
            physical_key: event.physical_key,
        };
        let owned = self.synthetic_logical_gestures.iter().any(|gesture| {
            matches!(gesture, SyntheticLogicalGesture::Held {
                source: held_source, registration: held_registration, input: held_input,
            } if *held_source == source && *held_registration == registration && held_input.same_slot(input))
        });
        match event.phase {
            SyntheticKeyPhase::Repeat => owned,
            SyntheticKeyPhase::Down if owned || !key_down_before => {
                self.record_synthetic_logical_input(source, registration, input, true);
                true
            }
            SyntheticKeyPhase::Up if owned => {
                self.record_synthetic_logical_input(source, registration, input, false);
                true
            }
            _ => false,
        }
    }

    fn unregister_subclass(
        &mut self,
        hwnd_raw: u64,
        subclass_id: usize,
    ) -> Option<egui::ViewportId> {
        if !self.installed_hwnds.owns_subclass(hwnd_raw, subclass_id) {
            return None;
        }
        self.unregister_hwnd(hwnd_raw)
    }

    fn stamp_key_edge(&mut self, mut edge: KeyEdge) -> KeyEdge {
        if edge.operation_id.batch_id == 0 {
            let batch_id = *self
                .ingress_batch
                .get_or_insert_with(next_key_operation_batch);
            edge.operation_id = KeyOperationId {
                batch_id,
                source: KeyOperationSource::Native {
                    hwnd: edge.source_hwnd,
                    viewport: edge.source_viewport,
                },
                ingress_ordinal: self.ingress_ordinal,
            };
            self.ingress_ordinal += 1;
        }
        edge
    }

    fn enqueue_key_edge(&mut self, edge: KeyEdge) {
        let edge = self.stamp_key_edge(edge);
        trace_key_operation_ingress(KeyOperationEdge::Native(edge));
        self.return_keys.apply_edge(edge.source_viewport, &edge);
        while self.pending.len() >= MAX_PENDING_EVENTS {
            self.pending.pop_front();
        }
        self.pending.push_back(edge);
    }

    fn enqueue_raw_edge(&mut self, hwnd_raw: u64, raw: RawKeyEdge) -> (KeyEdge, bool) {
        // The root HWND is installed before its subclass can publish input.
        // Missing registration is therefore an invariant violation. Route it
        // explicitly to ROOT for compatibility, but make the violation
        // observable instead of exposing the edge to every viewport.
        let source_viewport = self
            .installed_hwnds
            .viewport_for_hwnd(hwnd_raw)
            .unwrap_or(egui::ViewportId::ROOT);
        let edge = self.stamp_key_edge(raw.with_source(hwnd_raw, source_viewport));
        self.enqueue_key_edge(edge);

        let unregistered = self.installed_hwnds.viewport_for_hwnd(hwnd_raw).is_none();
        let should_log = unregistered && !self.logged_unregistered_hwnds.contains(&hwnd_raw);
        if should_log {
            while self.logged_unregistered_hwnds.len() >= MAX_LOGGED_UNREGISTERED_HWND {
                self.logged_unregistered_hwnds.remove(0);
            }
            self.logged_unregistered_hwnds.push(hwnd_raw);
        }
        (edge, should_log)
    }

    fn routed_return_key_held(&self, viewport: egui::ViewportId, extended: bool) -> Option<bool> {
        self.frame_active_viewports
            .contains(&viewport)
            .then(|| self.return_keys.is_down(viewport, extended))
    }

    fn materialize_synthetic<F>(&mut self, now: Instant, focused: F) -> SyntheticMaterialization
    where
        F: FnMut(egui::ViewportId) -> Option<bool>,
    {
        #[cfg(test)]
        let foreground_override = self.test_foreground_hwnd;
        let registry = &self.installed_hwnds;
        let materialized = self.synthetic.materialize(
            now,
            || {
                #[cfg(test)]
                let hwnd = foreground_override.unwrap_or_else(current_foreground_hwnd_raw);
                #[cfg(not(test))]
                let hwnd = current_foreground_hwnd_raw();
                resolve_registered_target(registry, hwnd)
            },
            focused,
            synthetic_perf_facts_enabled(),
        );
        for event in &materialized.events {
            self.enqueue_key_edge(event.key_edge());
        }
        materialized
    }
}

fn state() -> &'static Mutex<KeyInputState> {
    static STATE: OnceLock<Mutex<KeyInputState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(KeyInputState::default()))
}

#[inline]
fn synthetic_perf_facts_enabled() -> bool {
    #[cfg(test)]
    {
        true
    }
    #[cfg(all(not(test), feature = "test-script"))]
    {
        crate::perf::is_enabled()
    }
    #[cfg(all(not(test), not(feature = "test-script")))]
    {
        false
    }
}

#[cfg(all(windows, not(test)))]
fn current_foreground_hwnd_raw() -> u64 {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    unsafe { GetForegroundWindow().0 as usize as u64 }
}

#[cfg(all(not(windows), not(test)))]
fn current_foreground_hwnd_raw() -> u64 {
    0
}

#[cfg(test)]
fn current_foreground_hwnd_raw() -> u64 {
    crate::test_native_focus::foreground_hwnd()
}

fn resolve_registered_target(
    registry: &HwndViewportRegistry,
    hwnd: u64,
) -> Result<SyntheticRoutingTarget, SyntheticRoutingTargetError> {
    if hwnd == 0 {
        return Err(SyntheticRoutingTargetError::NoForegroundWindow);
    }
    let Some(viewport) = registry.viewport_for_hwnd(hwnd) else {
        return Err(SyntheticRoutingTargetError::UnregisteredForegroundWindow { hwnd });
    };
    Ok(SyntheticRoutingTarget { hwnd, viewport })
}

pub fn resolve_synthetic_routing_target()
-> Result<SyntheticRoutingTarget, SyntheticRoutingTargetError> {
    let Ok(guard) = state().lock() else {
        return Err(SyntheticRoutingTargetError::NoForegroundWindow);
    };
    #[cfg(test)]
    let hwnd = guard
        .test_foreground_hwnd
        .unwrap_or_else(current_foreground_hwnd_raw);
    #[cfg(not(test))]
    let hwnd = current_foreground_hwnd_raw();
    resolve_registered_target(&guard.installed_hwnds, hwnd)
}

/// Return the current physical level from the synthetic timeline while it is
/// armed, or from the caller's operating-system source otherwise.
///
/// The OS source is a parameter because the two readers need different Win32
/// calls. Callers asking "is this key held right now" want `GetAsyncKeyState`,
/// while the subclass proc must stamp an edge with `GetKeyState`, whose value is
/// synchronized with the message being processed. Substituting the async state
/// there would describe the wrong moment whenever messages are drained late,
/// which is exactly the slow-frame case this timeline exists to reproduce.
fn physical_key_down_from(slot: PhysicalKeySlot, os_level: impl FnOnce() -> bool) -> bool {
    #[cfg(test)]
    assert_test_input_locked();

    if let Ok(guard) = state().lock()
        && guard.synthetic.armed
    {
        return guard.synthetic.physical_key_down(slot);
    }
    #[cfg(test)]
    if TEST_KEYBOARD_SOURCE.get() != TestKeyboardSource::InjectedReader {
        // Do not arm the timeline just to replace the OS level: materialization,
        // routing, focus and repeat must still require explicit synthetic input.
        // This scope survives clear/reset, which replace the whole KeyInputState.
        return false;
    }
    os_level()
}

/// Return the current physical level from the synthetic timeline while it is
/// armed, or from the operating system otherwise.
///
/// This chokepoint is deliberately not feature-gated. Before the script runner
/// exists, production has no arming path and therefore follows the OS branch.
pub fn physical_key_down(slot: PhysicalKeySlot) -> bool {
    physical_key_down_from(slot, || {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

        unsafe { GetAsyncKeyState(slot.vk as i32) < 0 }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RawInputTimeKey(Option<u64>);

impl From<Option<f64>> for RawInputTimeKey {
    fn from(time: Option<f64>) -> Self {
        Self(time.map(f64::to_bits))
    }
}

#[derive(Clone, Debug)]
struct SyntheticViewportBatch {
    target: SyntheticRoutingTarget,
    events: Vec<PreparedSyntheticKey>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SyntheticKeyPhase {
    Down,
    Repeat,
    Up,
}

/// Keep the producer's phase until delivery. egui derives its own repeat flag,
/// which cannot establish or restore synthetic release authority.
#[derive(Clone, Debug, PartialEq)]
struct PreparedSyntheticKey {
    // Travels with the Up inside its exact HWND + viewport batch, including retirement.
    #[cfg(any(test, feature = "test-script"))]
    test_script_op: u64,
    key: egui::Key,
    physical_key: Option<egui::Key>,
    modifiers: egui::Modifiers,
    phase: SyntheticKeyPhase,
}

impl From<MaterializedSyntheticEvent> for PreparedSyntheticKey {
    fn from(event: MaterializedSyntheticEvent) -> Self {
        Self {
            #[cfg(any(test, feature = "test-script"))]
            test_script_op: event.test_script_op,
            key: event.key.egui_key(),
            physical_key: Some(event.key.egui_key()),
            modifiers: event.modifiers.to_egui(),
            phase: if !event.pressed {
                SyntheticKeyPhase::Up
            } else if event.repeat {
                SyntheticKeyPhase::Repeat
            } else {
                SyntheticKeyPhase::Down
            },
        }
    }
}

impl PreparedSyntheticKey {
    fn egui_event(&self) -> egui::Event {
        egui::Event::Key {
            key: self.key,
            physical_key: self.physical_key,
            pressed: self.phase != SyntheticKeyPhase::Up,
            repeat: false,
            modifiers: self.modifiers,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SyntheticLogicalInput {
    Key {
        key: egui::Key,
        physical_key: Option<egui::Key>,
    },
    #[cfg(all(windows, any(test, feature = "test-script")))]
    Primary { owner: egui::Id },
}

impl SyntheticLogicalInput {
    fn same_slot(self, other: Self) -> bool {
        match (self, other) {
            (Self::Key { key: left, .. }, Self::Key { key: right, .. }) => left == right,
            #[cfg(all(windows, any(test, feature = "test-script")))]
            (Self::Primary { .. }, Self::Primary { .. }) => true,
            #[cfg(all(windows, any(test, feature = "test-script")))]
            _ => false,
        }
    }
}

/// Only a synthetic Down actually delivered to egui owns a logical release.
/// Native retirement changes that ownership into a terminal transport, rather
/// than clearing unrelated physical keys, pointer state, text or IME state.
#[derive(Clone, Copy, Debug)]
enum SyntheticLogicalGesture {
    Held {
        source: SyntheticRoutingTarget,
        registration: egui::ViewportRegistration,
        input: SyntheticLogicalInput,
    },
    Releasing {
        source: SyntheticRoutingTarget,
        registration: egui::ViewportRegistration,
        input: SyntheticLogicalInput,
    },
}

#[derive(Clone, Debug)]
struct PreparedSyntheticFrame {
    #[cfg_attr(not(feature = "test-script"), allow(dead_code))]
    frame_nr: u64,
    time_key: RawInputTimeKey,
    raw_input_time: Option<f64>,
    batches: Vec<SyntheticViewportBatch>,
    /// Synthetic holds whose events were materialized for each target viewport
    /// in this RawInput frame. This keeps the release frame attributable after
    /// the timeline has removed the held level.
    #[cfg_attr(not(feature = "test-script"), allow(dead_code))]
    hold_attributions: Vec<(egui::ViewportId, u64)>,
    delivered_viewports: Vec<egui::ViewportId>,
    final_modifiers: egui::Modifiers,
    armed: bool,
    #[cfg(all(windows, any(test, feature = "test-script")))]
    pointer_delivery: PreparedSyntheticPointerDelivery,
}

#[cfg(all(windows, any(test, feature = "test-script")))]
#[derive(Clone, Debug)]
enum PreparedSyntheticPointerDelivery {
    Absent,
    Pending(PreparedSyntheticPointerStep),
    Delivered(PreparedSyntheticPointerStep),
}

#[derive(Default)]
struct SyntheticInputPlugin {
    prepared: Option<Arc<Mutex<PreparedSyntheticFrame>>>,
    issues: VecDeque<SyntheticInputIssue>,
    next_frame_nr: u64,
}

impl SyntheticInputPlugin {
    fn record_issue(&mut self, issue: SyntheticInputIssue) {
        while self.issues.len() >= MAX_SYNTHETIC_INPUT_ISSUES {
            self.issues.pop_front();
        }
        self.issues.push_back(issue);
    }

    fn record_undelivered_previous_frame(&mut self) {
        // Clone the immutable one-frame transport before recording issues, because issue
        // recording mutates the plugin queue.
        let Some(prepared) = self
            .prepared
            .as_ref()
            .and_then(|prepared| prepared.lock().ok().map(|frame| frame.clone()))
        else {
            return;
        };
        let misses: Vec<_> = prepared
            .batches
            .iter()
            .filter(|batch| {
                batch.target.viewport != egui::ViewportId::ROOT
                    && !batch.events.is_empty()
                    && !prepared
                        .delivered_viewports
                        .contains(&batch.target.viewport)
            })
            .map(|batch| SyntheticInputIssue::TargetViewportNotRendered {
                viewport: batch.target.viewport,
                raw_input_time: prepared.raw_input_time,
                event_count: batch.events.len(),
            })
            .collect();
        for miss in misses {
            self.record_issue(miss);
        }

        #[cfg(all(windows, any(test, feature = "test-script")))]
        match prepared.pointer_delivery.clone() {
            PreparedSyntheticPointerDelivery::Absent => {}
            PreparedSyntheticPointerDelivery::Pending(pointer) => {
                let viewport = pointer.step.latch.owner.identity.viewport_id();
                let failed = state().lock().ok().and_then(|mut guard| {
                    guard
                        .synthetic
                        .pointer
                        .fail_undelivered(&pointer.step)
                        .then(|| pointer.step.cancel_handle())
                });
                if let Some(handle) = failed {
                    self.record_issue(SyntheticInputIssue::PointerViewportNotRendered {
                        handle,
                        viewport,
                    });
                }
            }
            PreparedSyntheticPointerDelivery::Delivered(pointer) => {
                let viewport = pointer.step.latch.owner.identity.viewport_id();
                let failed = state().lock().ok().and_then(|mut guard| {
                    guard
                        .synthetic
                        .pointer
                        .fail_missing_show_tail(&pointer.step)
                        .then(|| pointer.step.cancel_handle())
                });
                if let Some(handle) = failed {
                    self.record_issue(SyntheticInputIssue::MissingPointerShowTail {
                        handle,
                        viewport,
                    });
                }
            }
        }
    }

    fn prepare_root(&mut self, input: &egui::RawInput) {
        let time_key = RawInputTimeKey::from(input.time);
        if self.prepared.as_ref().is_some_and(|prepared| {
            prepared
                .lock()
                .is_ok_and(|frame| frame.time_key == time_key)
        }) {
            return;
        }

        self.record_undelivered_previous_frame();
        let frame_nr = self.next_frame_nr;
        self.next_frame_nr = self.next_frame_nr.saturating_add(1);
        let (materialized, pointer_step) = state()
            .lock()
            .map(|mut guard| {
                let materialized = guard.materialize_synthetic(Instant::now(), |viewport| {
                    if viewport == input.viewport_id {
                        Some(input.focused)
                    } else {
                        input.viewports.get(&viewport).and_then(|info| info.focused)
                    }
                });
                #[cfg(all(windows, any(test, feature = "test-script")))]
                let pointer_step = input.time.and_then(|_| guard.synthetic.pointer.prepare());
                #[cfg(not(all(windows, any(test, feature = "test-script"))))]
                let pointer_step = None::<()>;
                (materialized, pointer_step)
            })
            .unwrap_or_else(|_| (SyntheticMaterialization::disarmed(), None));
        #[cfg(not(all(windows, any(test, feature = "test-script"))))]
        let _ = pointer_step;
        debug_assert!(
            materialized
                .events
                .windows(2)
                .all(|pair| pair[0].at <= pair[1].at),
            "synthetic input materialization must stay chronological"
        );
        emit_synthetic_input_facts(&materialized.facts, frame_nr);

        let mut hold_attributions = Vec::new();
        for event in &materialized.events {
            let Some(hold_id) = event.hold_id else {
                continue;
            };
            let attribution = (event.target.viewport, hold_id);
            if !hold_attributions.contains(&attribution) {
                hold_attributions.push(attribution);
            }
        }

        let mut batches: Vec<SyntheticViewportBatch> = Vec::new();
        for event in materialized.events {
            let prepared_event = PreparedSyntheticKey::from(event);
            if let Some(batch) = batches
                .iter_mut()
                .find(|batch| batch.target == event.target)
            {
                batch.events.push(prepared_event);
            } else {
                batches.push(SyntheticViewportBatch {
                    target: event.target,
                    events: vec![prepared_event],
                });
            }
        }
        if let Some(issue) = materialized.issue {
            self.record_issue(issue);
        }
        let prepared = Arc::new(Mutex::new(PreparedSyntheticFrame {
            frame_nr,
            time_key,
            raw_input_time: input.time,
            batches,
            hold_attributions,
            delivered_viewports: Vec::new(),
            final_modifiers: materialized.final_modifiers.to_egui(),
            armed: materialized.armed,
            #[cfg(all(windows, any(test, feature = "test-script")))]
            pointer_delivery: pointer_step
                .map(|step| {
                    PreparedSyntheticPointerDelivery::Pending(PreparedSyntheticPointerStep {
                        raw_frame: frame_nr,
                        raw_time_bits: input
                            .time
                            .expect("pointer preparation requires RawInput.time")
                            .to_bits(),
                        step,
                    })
                })
                .unwrap_or(PreparedSyntheticPointerDelivery::Absent),
        }));
        if let Ok(mut guard) = state().lock() {
            guard
                .prepared_frames
                .retain(|frame| frame.strong_count() != 0);
            guard.prepared_frames.push(Arc::downgrade(&prepared));
        }
        self.prepared = Some(prepared);
    }

    fn inject_prepared(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let Some(prepared) = self
            .prepared
            .as_ref()
            .and_then(|frame| frame.lock().ok().map(|prepared| prepared.clone()))
        else {
            return;
        };
        if !prepared.armed {
            return;
        }
        let mut current_modifiers = input.events.iter().fold(
            ctx.input_for(input.viewport_id, |state| state.modifiers),
            |current, event| match event {
                egui::Event::ModifiersChanged(modifiers) => *modifiers,
                _ => current,
            },
        );
        let mut append_modifiers = |events: &mut Vec<egui::Event>, modifiers| {
            if current_modifiers != modifiers {
                events.push(egui::Event::ModifiersChanged(modifiers));
                current_modifiers = modifiers;
            }
        };
        let Some(batch) = prepared
            .batches
            .iter()
            .find(|batch| batch.target.viewport == input.viewport_id)
        else {
            append_modifiers(&mut input.events, prepared.final_modifiers);
            return;
        };
        let Some(registration) = ctx.viewport_registration(input.viewport_id) else {
            return;
        };
        let mut admitted = Vec::new();
        for event in &batch.events {
            let key_down_before = input.events.iter().fold(
                ctx.input_for(input.viewport_id, |state| state.key_down(event.key)),
                |down, existing| match existing {
                    egui::Event::Key { key, pressed, .. } if *key == event.key => *pressed,
                    _ => down,
                },
            );
            let deliver = state().lock().is_ok_and(|mut guard| {
                guard.admit_synthetic_key(batch.target, registration, event, key_down_before)
            });
            if deliver {
                append_modifiers(&mut input.events, event.modifiers);
                input.events.push(event.egui_event());
                #[cfg(all(windows, any(test, feature = "test-script")))]
                if event.phase == SyntheticKeyPhase::Up
                    && !prepared.delivered_viewports.contains(&input.viewport_id)
                {
                    crate::test_script::observation::input_released(event.test_script_op);
                }
                admitted.push(event);
            }
        }
        // Admission belongs to this one-frame transport. A discard replay must
        // not reacquire a key whose physical input was present only in pass one.
        if admitted.len() != batch.events.len()
            && let Some(mut frame) = self.prepared.as_ref().and_then(|frame| frame.lock().ok())
            && let Some(batch) = frame
                .batches
                .iter_mut()
                .find(|cached| cached.target == batch.target)
        {
            batch.events = admitted.iter().map(|event| (*event).clone()).collect();
        }
        append_modifiers(&mut input.events, prepared.final_modifiers);
        if !prepared.delivered_viewports.contains(&input.viewport_id) {
            #[cfg(all(windows, feature = "test-script"))]
            if crate::test_script::release_checks::is_active() {
                let hwnd = eframe::miv_test_script_window_witness::latest(input.viewport_id)
                    .map(|w| w.hwnd());
                for event in admitted {
                    if let egui::Event::Key {
                        key,
                        pressed,
                        repeat,
                        modifiers,
                        ..
                    } = event.egui_event()
                    {
                        let name = match key {
                            egui::Key::ArrowDown => "Down",
                            egui::Key::G => "G",
                            _ => continue,
                        };
                        crate::test_script::release_checks::trace(
                            "key_materialized",
                            serde_json::json!({
                                "key":name,"pressed":pressed,"repeat":repeat,"ctrl":modifiers.ctrl,"shift":modifiers.shift,"alt":modifiers.alt,
                                "target_viewport":if input.viewport_id==egui::ViewportId::ROOT {"ROOT"} else {"other"},"target_hwnd":hwnd
                            }),
                        );
                    }
                }
            }
            if let Some(mut frame) = self.prepared.as_ref().and_then(|frame| frame.lock().ok()) {
                frame.delivered_viewports.push(input.viewport_id);
            }
        }
    }

    fn hand_off_keys_to_physical_input(&mut self, ctx: &egui::Context, input: &egui::RawInput) {
        let keys: Vec<_> = input
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Key {
                    key, pressed: true, ..
                } => Some(*key),
                _ => None,
            })
            .collect();
        if keys.is_empty() {
            return;
        }
        let Some(registration) = ctx.viewport_registration(input.viewport_id) else {
            return;
        };
        if let Ok(mut guard) = state().lock() {
            guard.relinquish_synthetic_keys(registration, &keys);
        }
        if let Some(mut frame) = self.prepared.as_ref().and_then(|frame| frame.lock().ok()) {
            for batch in &mut frame.batches {
                if batch.target.viewport == input.viewport_id {
                    batch.events.retain(|event| !keys.contains(&event.key));
                }
            }
        }
    }

    fn inject_logical_releases(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let modifiers = input.events.iter().fold(
            ctx.input_for(input.viewport_id, |state| state.modifiers),
            |current, event| match event {
                egui::Event::ModifiersChanged(modifiers) => *modifiers,
                _ => current,
            },
        );
        let terminations = state()
            .lock()
            .map(|mut guard| {
                guard.take_synthetic_logical_terminations(input.viewport_id, |registration| {
                    ctx.viewport_registration(registration.viewport_id()) == Some(registration)
                })
            })
            .unwrap_or_default();
        let mut releases = Vec::new();
        for (_registration, termination) in terminations {
            match termination {
                SyntheticLogicalInput::Key { key, physical_key } => {
                    releases.push(egui::Event::Key {
                        key,
                        physical_key,
                        pressed: false,
                        repeat: false,
                        modifiers,
                    })
                }
                #[cfg(all(windows, any(test, feature = "test-script")))]
                SyntheticLogicalInput::Primary { owner } => {
                    ctx.cancel_pointer_button_for(
                        _registration,
                        egui::PointerButton::Primary,
                        owner,
                    );
                }
            }
        }
        // End the previous synthetic ownership before this allocation's native
        // input. A new press of the same key/button remains a new press.
        input.events.splice(0..0, releases);
    }

    #[cfg(all(windows, any(test, feature = "test-script")))]
    fn reject_physical_pointer_mix(&mut self, input: &egui::RawInput) {
        let has_physical_pointer = input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::PointerMoved(_)
                    | egui::Event::PointerButton { .. }
                    | egui::Event::PointerButtonReleased { .. }
                    | egui::Event::PointerGone
            )
        });
        if !has_physical_pointer {
            return;
        }
        let handle = state().lock().ok().and_then(|mut guard| {
            guard.relinquish_synthetic_pointer(input.viewport_id);
            guard
                .synthetic
                .pointer
                .fail_physical_input_mixed(input.viewport_id)
        });
        if let Some(handle) = handle {
            self.record_issue(SyntheticInputIssue::PointerPhysicalInputMixed { handle });
        }
    }

    #[cfg(all(windows, any(test, feature = "test-script")))]
    fn inject_prepared_pointer(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let Some(pointer) = self
            .prepared
            .as_ref()
            .and_then(|frame| frame.lock().ok())
            .and_then(|frame| match &frame.pointer_delivery {
                PreparedSyntheticPointerDelivery::Pending(pointer) => Some(pointer.clone()),
                PreparedSyntheticPointerDelivery::Absent
                | PreparedSyntheticPointerDelivery::Delivered(_) => None,
            })
        else {
            return;
        };
        if pointer.step.latch.owner.identity.viewport_id() != input.viewport_id {
            return;
        }

        let owner_matches =
            crate::test_script::pointer_input::active_show_matches(&pointer.step.latch.owner);
        let witness_matches =
            eframe::miv_test_script_window_witness::active().is_some_and(|witness| {
                pointer
                    .step
                    .latch
                    .owner
                    .identity
                    .matches_backend_witness(witness)
            });
        // A synthetic gesture acquires an otherwise idle pointer. Without
        // this ownership boundary a pre-existing physical button would share
        // egui's single widget capture with the synthetic primary button.
        if owner_matches
            && witness_matches
            && input.time.is_some()
            && matches!(pointer.step.kind, SyntheticPointerStepKind::Down { .. })
            && ctx.input_for(input.viewport_id, |input| input.pointer.any_down())
        {
            let handle = state().lock().ok().and_then(|mut guard| {
                guard
                    .synthetic
                    .pointer
                    .fail_physical_input_mixed(input.viewport_id)
            });
            if let Some(handle) = handle {
                self.record_issue(SyntheticInputIssue::PointerPhysicalInputMixed { handle });
            }
            return;
        }
        let rejection = if !owner_matches || !witness_matches {
            Some("prepared pointer did not join the active lexical child show".to_string())
        } else if input.time.is_none() {
            Some("pointer child RawInput had no delivery-time witness".to_string())
        } else {
            None
        };
        let disposition = state()
            .lock()
            .map(|mut guard| {
                guard
                    .synthetic
                    .pointer
                    .resolve_prepared_delivery(&pointer.step, rejection.is_some())
            })
            .unwrap_or(PreparedPointerDeliveryDisposition::Stale);
        match disposition {
            PreparedPointerDeliveryDisposition::Stale => {
                // Timeout/cancellation can outlive the immutable transport cache. A cache whose
                // exact step is no longer Prepared has no obligation and must not poison a later
                // host or inject the old Down.
                return;
            }
            PreparedPointerDeliveryDisposition::Rejected(handle) => {
                self.record_issue(SyntheticInputIssue::PointerOwnerMismatch {
                    handle,
                    detail: rejection.expect("rejected delivery has a reason"),
                });
                return;
            }
            PreparedPointerDeliveryDisposition::Delivered => {}
        }
        input.events.extend(pointer.step.egui_events());
        if let Some(registration) = ctx.viewport_registration(input.viewport_id)
            && let Ok(mut guard) = state().lock()
        {
            guard.record_synthetic_logical_input(
                SyntheticRoutingTarget {
                    hwnd: pointer.step.latch.owner.identity.hwnd(),
                    viewport: input.viewport_id,
                },
                registration,
                SyntheticLogicalInput::Primary {
                    owner: pointer.step.latch.widget_id,
                },
                matches!(
                    pointer.step.kind,
                    SyntheticPointerStepKind::Down { .. } | SyntheticPointerStepKind::Move { .. }
                ),
            );
        }
        crate::test_script::pointer_input::record_delivery_proof(&pointer, input);
        if let Some(mut prepared_frame) = self.prepared.as_ref().and_then(|frame| frame.lock().ok())
            && matches!(
                &prepared_frame.pointer_delivery,
                PreparedSyntheticPointerDelivery::Pending(cached) if cached.same_payload(&pointer)
            )
        {
            prepared_frame.pointer_delivery = PreparedSyntheticPointerDelivery::Delivered(pointer);
        }
    }
}

#[cfg(feature = "test-script")]
fn emit_synthetic_input_facts(facts: &[SyntheticInputFact], frame_nr: u64) {
    if !crate::perf::is_enabled() {
        return;
    }
    for fact in facts {
        match fact {
            SyntheticInputFact::HoldBegin {
                hold_id,
                key,
                target,
                repeat_delay,
                repeat_hz,
            } => {
                let target_viewport = if target.viewport == egui::ViewportId::ROOT {
                    "ROOT".to_string()
                } else {
                    format!("{:?}", target.viewport)
                };
                crate::perf::event(
                    "test_script",
                    "hold_begin",
                    Some(key.as_str()),
                    0,
                    &[
                        ("hold_id", serde_json::Value::from(*hold_id)),
                        ("target_viewport", serde_json::Value::from(target_viewport)),
                        (
                            "repeat_delay_ms",
                            serde_json::Value::from(repeat_delay.as_secs_f64() * 1000.0),
                        ),
                        ("repeat_hz", serde_json::Value::from(*repeat_hz)),
                    ],
                );
            }
            SyntheticInputFact::HoldEnd {
                hold_id,
                down_count,
                repeat_count,
                up_count,
            } => crate::perf::event(
                "test_script",
                "hold_end",
                None,
                0,
                &[
                    ("hold_id", serde_json::Value::from(*hold_id)),
                    ("down_count", serde_json::Value::from(*down_count)),
                    ("repeat_count", serde_json::Value::from(*repeat_count)),
                    ("up_count", serde_json::Value::from(*up_count)),
                ],
            ),
            SyntheticInputFact::FrameInput {
                hold_id,
                held,
                edge_count,
                materialized_in_frame,
            } => crate::perf::event(
                "test_script",
                "frame_input",
                None,
                0,
                &[
                    ("hold_id", serde_json::Value::from(*hold_id)),
                    ("held", serde_json::Value::from(*held)),
                    ("edge_count", serde_json::Value::from(*edge_count)),
                    (
                        "materialized_in_frame",
                        serde_json::Value::from(*materialized_in_frame),
                    ),
                    ("frame_nr", serde_json::Value::from(frame_nr)),
                ],
            ),
        }
    }
}

#[cfg(not(feature = "test-script"))]
fn emit_synthetic_input_facts(_facts: &[SyntheticInputFact], _frame_nr: u64) {}

impl egui::Plugin for SyntheticInputPlugin {
    fn debug_name(&self) -> &'static str {
        "miv_synthetic_input"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if input.viewport_id == egui::ViewportId::ROOT {
            self.prepare_root(input);
        }
        #[cfg(all(windows, any(test, feature = "test-script")))]
        self.reject_physical_pointer_mix(input);
        self.hand_off_keys_to_physical_input(ctx, input);
        self.inject_logical_releases(ctx, input);
        self.inject_prepared(ctx, input);
        #[cfg(all(windows, any(test, feature = "test-script")))]
        self.inject_prepared_pointer(ctx, input);
        #[cfg(all(windows, feature = "test-script"))]
        crate::test_script::append_widget_click_events(input);
    }
}

/// Install before the IME input plugin so synthetic Escape and Enter traverse
/// the same normalization order as backend-generated key events.
pub(crate) fn install_synthetic_input_plugin(ctx: &egui::Context) {
    ctx.add_plugin(SyntheticInputPlugin::default());
    install_operation_input_plugin(ctx);
}

/// Install in every egui Context, including non-Windows backends.
pub(crate) fn install_operation_input_plugin(ctx: &egui::Context) {
    ctx.add_plugin(KeyOperationInputPlugin);
}

/// Read-only operation evidence. Releases stay in the snapshot for ordered
/// down/up attribution, but callers must not promote them to new operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOperationEdge {
    Native(KeyEdge),
    Egui {
        operation_id: KeyOperationId,
        key: egui::Key,
        physical_key: Option<egui::Key>,
        pressed: bool,
        repeat: bool,
        modifiers: egui::Modifiers,
    },
}

impl KeyOperationEdge {
    pub fn operation_id(self) -> KeyOperationId {
        match self {
            Self::Native(edge) => edge.operation_id,
            Self::Egui { operation_id, .. } => operation_id,
        }
    }

    pub fn pressed(self) -> bool {
        match self {
            Self::Native(edge) => edge.pressed,
            Self::Egui { pressed, .. } => pressed,
        }
    }

    pub fn repeat(self) -> bool {
        match self {
            Self::Native(edge) => edge.repeat,
            Self::Egui { repeat, .. } => repeat,
        }
    }
}

#[derive(Clone)]
struct EguiKeyOperationBatch {
    /// egui's frame transaction boundary, not an identity component. All
    /// discarded/replayed passes of Context::run retain the allocated batch.
    frame_nr: u64,
    first_pass_nr: u64,
    edges: Arc<[KeyOperationEdge]>,
}

fn egui_key_operation_batch(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
) -> Option<Arc<[KeyOperationEdge]>> {
    let id = egui::Id::unique(("key_operation_ingress", viewport));
    let frame_nr = ctx.cumulative_frame_nr_for(viewport);
    let first_pass_nr = ctx
        .cumulative_pass_nr_for(viewport)
        .saturating_sub(ctx.current_pass_index() as u64);
    if let Some(batch) = ctx.data(|data| data.get_temp::<EguiKeyOperationBatch>(id))
        && batch.frame_nr == frame_nr
        && (viewport != ctx.viewport_id() || batch.first_pass_nr == first_pass_nr)
    {
        return Some(batch.edges);
    }
    let mut batch_id = None;
    let edges = ctx.input_for(viewport, |input| {
        input
            .raw
            .events
            .iter()
            .enumerate()
            .filter_map(|(ordinal, event)| {
                let egui::Event::Key {
                    key,
                    physical_key,
                    pressed,
                    repeat,
                    modifiers,
                } = event
                else {
                    return None;
                };
                Some(KeyOperationEdge::Egui {
                    operation_id: KeyOperationId {
                        batch_id: *batch_id.get_or_insert_with(next_key_operation_batch),
                        source: KeyOperationSource::Egui { viewport },
                        ingress_ordinal: ordinal as u64,
                    },
                    key: *key,
                    physical_key: *physical_key,
                    pressed: *pressed,
                    repeat: *repeat,
                    modifiers: *modifiers,
                })
            })
            .collect::<Vec<_>>()
    });
    // Keyless transactions need neither an Arc allocation nor a temp-data
    // update. The existing transaction boundary makes any older cache stale.
    if edges.is_empty() {
        return None;
    }
    for edge in &edges {
        trace_key_operation_ingress(*edge);
    }
    let edges: Arc<[KeyOperationEdge]> = edges.into();
    ctx.data_mut(|data| {
        data.insert_temp(
            id,
            EguiKeyOperationBatch {
                frame_nr,
                first_pass_nr,
                edges: edges.clone(),
            },
        )
    });
    Some(edges)
}

struct KeyOperationInputPlugin;

/// Diagnostic application-ingress time, not hardware input or OS queue time.
/// The original immutable batch is logged once; replay never restamps it.
fn trace_key_operation_ingress(edge: KeyOperationEdge) {
    let (source, viewport, hwnd) = match edge {
        KeyOperationEdge::Native(edge) => (
            "win32_enqueue",
            edge.source_viewport,
            Some(edge.source_hwnd),
        ),
        KeyOperationEdge::Egui { operation_id, .. } => match operation_id.source {
            KeyOperationSource::Egui { viewport } => ("egui_raw_delivery", viewport, None),
            KeyOperationSource::Native { hwnd, viewport } => {
                ("win32_enqueue", viewport, Some(hwnd))
            }
        },
    };
    trace_page_turn_operation_ingress(
        || format!("Key({:?})", edge.operation_id()),
        viewport,
        hwnd,
        if !edge.pressed() {
            "release"
        } else if edge.repeat() {
            "Repeat"
        } else {
            "Press"
        },
        source,
    );
}

/// Records the application delivery boundary in the existing perf monotonic
/// domain. The formatter is lazy, so OFF creates no diagnostic allocation.
pub(crate) fn trace_page_turn_operation_ingress(
    operation_id: impl FnOnce() -> String,
    viewport: egui::ViewportId,
    hwnd: Option<u64>,
    phase: &'static str,
    ingress_stage: &'static str,
) {
    if operation_input_policy() != OperationInputPolicy::ObserveAndTrace {
        return;
    }
    crate::perf::event(
        "input",
        "key_edge_ingress",
        None,
        0,
        &[
            ("operation_id", operation_id().into()),
            ("source_viewport", format!("{viewport:?}").into()),
            (
                "source_hwnd",
                hwnd.map_or(serde_json::Value::Null, serde_json::Value::from),
            ),
            ("ingress_stage", ingress_stage.into()),
            ("phase", phase.into()),
        ],
    );
}

impl egui::Plugin for KeyOperationInputPlugin {
    fn debug_name(&self) -> &'static str {
        "miv_key_operation_ingress"
    }

    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        // OFF leaves only generic ingress IDs on the native queue. An actual
        // egui fallback consumer may still lazily request provenance below.
        if !operation_input_observation_enabled(ctx) {
            return;
        }
        // Before application consumers mutate InputState.events. egui has
        // already normalized repeat, and the IME hook has kept its ownership.
        if !ctx.input(|input| {
            input
                .raw
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Key { .. }))
        }) {
            return;
        }
        let _ = egui_key_operation_batch(ctx, ctx.viewport_id());
    }
}

/// Original native delivery batch, even after another handler consumes edges.
pub fn native_operation_key_edges(viewport: egui::ViewportId) -> Vec<KeyEdge> {
    state()
        .lock()
        .map(|guard| {
            guard
                .operation_frame
                .iter()
                .copied()
                .filter(|edge| edge.source_viewport == viewport)
                .collect()
        })
        .unwrap_or_default()
}

/// Original egui delivery batch. This never consumes or injects an event.
pub fn egui_operation_key_edges(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
) -> Vec<KeyOperationEdge> {
    egui_key_operation_batch(ctx, viewport)
        .map(|edges| edges.to_vec())
        .unwrap_or_default()
}

/// Select a matched delivery without cloning the immutable event batch. The
/// original initial press wins over repeats, including normalized replay.
pub fn egui_operation_key_id<F>(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
    mut matches: F,
) -> Option<KeyOperationId>
where
    F: FnMut(KeyOperationEdge) -> bool,
{
    let edges = egui_key_operation_batch(ctx, viewport)?;
    let mut first_repeat = None;
    for edge in edges.iter().copied() {
        if edge.pressed() && matches(edge) {
            if !edge.repeat() {
                return Some(edge.operation_id());
            }
            first_repeat.get_or_insert(edge.operation_id());
        }
    }
    first_repeat
}

/// Prefer the HWND-stamped transaction whenever it contains a key-down.
/// ROOT forwarding uses the same snapshot with ROOT as the source viewport.
pub fn operation_key_edges(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
) -> Vec<KeyOperationEdge> {
    let native = native_operation_key_edges(viewport);
    if native.iter().any(|edge| edge.pressed) {
        native.into_iter().map(KeyOperationEdge::Native).collect()
    } else {
        // Preserve the existing egui fallback's focus/source proof. An egui
        // twin alone must never expose a sibling HWND's physical slot here.
        if !ctx
            .input_for(viewport, |input| input.viewport().focused)
            .unwrap_or(true)
        {
            return Vec::new();
        }
        let mut egui = egui_operation_key_edges(ctx, viewport);
        #[cfg(windows)]
        if is_frame_active(viewport) {
            egui.retain(|edge| match edge {
                KeyOperationEdge::Egui { key, .. } => !crate::keymap::KeyName::from_egui(*key)
                    .is_some_and(crate::keymap::KeyName::egui_event_cannot_identify_slot),
                KeyOperationEdge::Native(_) => true,
            });
        }
        egui
    }
}

pub fn take_synthetic_input_issues(ctx: &egui::Context) -> Vec<SyntheticInputIssue> {
    ctx.with_plugin(|plugin: &mut SyntheticInputPlugin| plugin.issues.drain(..).collect())
        .unwrap_or_default()
}

#[cfg(feature = "test-script")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SyntheticHoldObservation {
    pub(crate) frame_nr: u64,
    pub(crate) key: SyntheticNavigationKey,
    pub(crate) hold_ids: Vec<u64>,
}

/// Return the synthetic holds that are active in the RawInput frame currently
/// being processed. The result only identifies which production level reads
/// need attribution; the held value itself must still be read through
/// `Keymap::key_held_chord`.
#[cfg(feature = "test-script")]
pub(crate) fn synthetic_hold_observations(ctx: &egui::Context) -> Vec<SyntheticHoldObservation> {
    let Some((frame_nr, armed)) = ctx
        .with_plugin(|plugin: &mut SyntheticInputPlugin| {
            plugin
                .prepared
                .as_ref()
                .and_then(|prepared| prepared.lock().ok())
                .map(|prepared| (prepared.frame_nr, prepared.armed))
        })
        .flatten()
    else {
        return Vec::new();
    };
    if !armed {
        return Vec::new();
    }

    let Ok(guard) = state().lock() else {
        return Vec::new();
    };
    let mut observations: Vec<SyntheticHoldObservation> = Vec::new();
    for held in &guard.synthetic.held {
        let Some(hold_id) = held.hold_id else {
            continue;
        };
        if let Some(existing) = observations
            .iter_mut()
            .find(|observation| observation.key == held.key)
        {
            existing.hold_ids.push(hold_id);
        } else {
            observations.push(SyntheticHoldObservation {
                frame_nr,
                key: held.key,
                hold_ids: vec![hold_id],
            });
        }
    }
    observations
}

/// Identify the single scripted hold attributable to the current RawInput
/// frame for a viewport. Active level ownership and a materialized release edge
/// are both facts from the synthetic input owner; no cross-frame history is used.
#[cfg(feature = "test-script")]
pub(crate) fn synthetic_frame_hold_id(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
) -> Option<u64> {
    let mut hold_ids = ctx
        .with_plugin(|plugin: &mut SyntheticInputPlugin| {
            plugin
                .prepared
                .as_ref()
                .and_then(|prepared| prepared.lock().ok())
                .into_iter()
                .flat_map(|prepared| prepared.hold_attributions.clone())
                .filter_map(|(target, hold_id)| (target == viewport).then_some(hold_id))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if let Ok(guard) = state().lock() {
        hold_ids.extend(
            guard
                .synthetic
                .held
                .iter()
                .filter_map(|held| (held.target.viewport == viewport).then_some(held.hold_id))
                .flatten(),
        );
    }
    hold_ids.sort_unstable();
    hold_ids.dedup();
    if hold_ids.len() == 1 {
        hold_ids.first().copied()
    } else {
        None
    }
}

#[cfg(not(feature = "test-script"))]
pub(crate) fn synthetic_frame_hold_id(
    _ctx: &egui::Context,
    _viewport: egui::ViewportId,
) -> Option<u64> {
    None
}

/// Arm the production synthetic timeline without disturbing the HWND registry
/// or real key queues. The timeline remains the single owner of synthetic
/// level state used by [`physical_key_down`].
#[cfg(any(test, feature = "test-script"))]
pub fn arm_synthetic_input() -> bool {
    state()
        .lock()
        .map(|mut guard| guard.synthetic.arm())
        .is_ok()
}

/// Queue a timestamped synthetic key command. Materialization still happens
/// only in the ROOT input plugin on the UI thread.
#[cfg(any(test, feature = "test-script"))]
pub fn enqueue_synthetic_command(command: SyntheticKeyCommand) -> bool {
    state()
        .lock()
        .map(|mut guard| guard.synthetic.enqueue(command))
        .is_ok()
}

#[cfg(all(windows, any(test, feature = "test-script")))]
pub(crate) fn enqueue_synthetic_pointer_down(
    request: SyntheticPointerDownRequest,
) -> Result<
    (
        SyntheticPointerCancelHandle,
        mpsc::Receiver<Result<SyntheticPointerCompletion, String>>,
    ),
    String,
> {
    let (reply, completion) = mpsc::sync_channel(1);
    let cancel_handle = state()
        .lock()
        .map_err(|_| "synthetic input state is poisoned".to_string())?
        .synthetic
        .queue_pointer_down(request, reply)?;
    Ok((cancel_handle, completion))
}

#[cfg(all(windows, any(test, feature = "test-script")))]
pub(crate) fn enqueue_synthetic_pointer_held(
    expected_owner: &SyntheticPointerOwner,
    phase: SyntheticPointerHeldPhase,
    normalized: [f32; 2],
) -> Result<
    (
        SyntheticPointerCancelHandle,
        mpsc::Receiver<Result<SyntheticPointerCompletion, String>>,
    ),
    String,
> {
    let (reply, completion) = mpsc::sync_channel(1);
    let cancel_handle = state()
        .lock()
        .map_err(|_| "synthetic input state is poisoned".to_string())?
        .synthetic
        .queue_pointer_held_normalized(expected_owner, phase, normalized, reply)?;
    Ok((cancel_handle, completion))
}

#[cfg(all(windows, any(test, feature = "test-script")))]
pub(crate) fn cancel_synthetic_pointer_step(handle: &SyntheticPointerCancelHandle) -> bool {
    state()
        .lock()
        .map(|mut guard| guard.synthetic.pointer.cancel_handle(handle))
        .unwrap_or(false)
}

#[cfg(all(windows, any(test, feature = "test-script")))]
pub(crate) fn synthetic_pointer_held_snapshot() -> Option<SyntheticPointerHeldSnapshot> {
    state()
        .lock()
        .ok()
        .and_then(|guard| guard.synthetic.pointer.held_snapshot())
}

#[cfg(all(windows, any(test, feature = "test-script")))]
pub(crate) fn synthetic_pointer_obligates_owner(owner: &SyntheticPointerOwner) -> bool {
    state()
        .lock()
        .map(|guard| guard.synthetic.pointer.owner() == Some(owner))
        .unwrap_or(false)
}

#[cfg(all(windows, any(test, feature = "test-script")))]
pub(crate) fn finish_synthetic_pointer_show(tail: SyntheticPointerShowTail) -> Result<(), String> {
    state()
        .lock()
        .map_err(|_| "synthetic input state is poisoned".to_string())?
        .synthetic
        .pointer
        .finish_delivered_show(tail)
}

#[cfg(all(windows, any(test, feature = "test-script")))]
pub(crate) fn fail_synthetic_pointer_delivered(
    expected: &SyntheticPointerCancelHandle,
    detail: String,
) -> bool {
    state()
        .lock()
        .map(|mut guard| guard.synthetic.pointer.fail_delivered(expected, detail))
        .unwrap_or(false)
}

#[cfg(all(windows, any(test, feature = "test-script")))]
pub(crate) fn fail_synthetic_pointer_owner_lost(
    owner: &SyntheticPointerOwner,
) -> Option<SyntheticPointerCancelHandle> {
    state()
        .lock()
        .ok()
        .and_then(|mut guard| guard.synthetic.pointer.fail_owner_lost(owner))
}

#[cfg(all(windows, any(test, feature = "test-script")))]
pub(crate) fn acknowledge_synthetic_pointer_terminal_issue(
    expected: &SyntheticPointerCancelHandle,
) -> bool {
    state()
        .lock()
        .map(|mut guard| {
            guard
                .synthetic
                .pointer
                .acknowledge_terminal_failure(expected)
        })
        .unwrap_or(false)
}

#[cfg(all(windows, test))]
pub(crate) fn prepared_synthetic_pointer_step_for_test(
    step_id: u64,
    latch: SyntheticPointerLatch,
    kind: SyntheticPointerStepKind,
    raw_frame: u64,
    raw_time_bits: u64,
) -> PreparedSyntheticPointerStep {
    PreparedSyntheticPointerStep {
        raw_frame,
        raw_time_bits,
        step: SyntheticPointerStep {
            step_id,
            latch,
            kind,
            completion: None,
        },
    }
}

#[cfg(all(windows, test))]
pub(crate) fn install_synthetic_pointer_terminal_for_test(handle: SyntheticPointerCancelHandle) {
    let mut guard = state().lock().expect("key input state poisoned");
    guard.synthetic.armed = true;
    guard.synthetic.pointer = SyntheticPointerTransaction::TerminalFailure { handle };
}

#[cfg(all(windows, test))]
pub(crate) fn install_synthetic_pointer_delivered_for_test(
    mut prepared: PreparedSyntheticPointerStep,
) -> mpsc::Receiver<Result<SyntheticPointerCompletion, String>> {
    let (reply, completion) = mpsc::sync_channel(1);
    prepared.step.completion = Some(reply);
    state()
        .lock()
        .expect("synthetic input state is poisoned")
        .synthetic
        .pointer = SyntheticPointerTransaction::DeliveredAwaitingTail(prepared.step);
    completion
}

#[cfg(any(test, feature = "test-script"))]
pub fn set_synthetic_repeat(delay: Duration, hz: f64) -> bool {
    state()
        .lock()
        .map(|mut guard| guard.synthetic.set_repeat(delay, hz))
        .unwrap_or(false)
}

#[cfg(any(test, feature = "test-script"))]
pub fn synthetic_input_is_idle() -> bool {
    state()
        .lock()
        .map(|guard| guard.synthetic.is_idle())
        .unwrap_or(true)
}

/// Drop commands that have not acquired a routing target, then enqueue one
/// ordered CancelAll so any already-held keys still produce their Up events in
/// the ROOT plugin. This is used by every script terminal path.
#[cfg(any(test, feature = "test-script"))]
pub fn cancel_synthetic_input(at: Instant) -> bool {
    state()
        .lock()
        .map(|mut guard| {
            guard.synthetic.commands.clear();
            guard.synthetic.enqueue(SyntheticKeyCommand::cancel_all(at));
            #[cfg(all(windows, any(test, feature = "test-script")))]
            guard.synthetic.pointer.cancel();
        })
        .is_ok()
}

#[cfg(any(test, feature = "test-script"))]
pub fn disarm_synthetic_input() {
    if let Ok(mut guard) = state().lock() {
        guard.synthetic.disarm();
    }
}

#[cfg(test)]
pub fn install_main_window_subclass(hwnd_raw: u64) -> bool {
    install_window_subclass(hwnd_raw, egui::ViewportId::ROOT, "main")
}

#[cfg(test)]
pub fn install_viewport_window_subclass(hwnd_raw: u64, viewport: egui::ViewportId) -> bool {
    install_window_subclass(hwnd_raw, viewport, "viewport")
}

#[cfg(test)]
fn install_window_subclass(hwnd_raw: u64, viewport: egui::ViewportId, label: &'static str) -> bool {
    match install_window_input(hwnd_raw, viewport, None) {
        Ok(_) => true,
        Err(error) => {
            crate::logger::log(format!("key-input: {label}: {error}"));
            false
        }
    }
}

fn install_window_input(
    hwnd_raw: u64,
    viewport: egui::ViewportId,
    logical_registration: Option<egui::ViewportRegistration>,
) -> Result<Option<NativeInputIdentity>, String> {
    if hwnd_raw == 0 {
        return Err("cannot install key input on a null HWND".into());
    }
    let mut guard = state()
        .lock()
        .map_err(|_| "key input state poisoned".to_string())?;
    match guard.register_hwnd(hwnd_raw, viewport) {
        RegisterHwndResult::AlreadyRegistered => return Ok(None),
        RegisterHwndResult::ConflictingViewport(existing) => {
            return Err(format!(
                "HWND registration conflict hwnd=0x{hwnd_raw:x} \
                 existing_viewport={existing:?} requested_viewport={viewport:?}"
            ));
        }
        RegisterHwndResult::Inserted => {}
    }
    guard.bind_native_detached_registration(hwnd_raw, logical_registration);
    let registration = guard
        .installed_hwnds
        .registration(hwnd_raw)
        .expect("inserted input registration")
        .identity();
    drop(guard);
    dispatch_native_detached_input();
    let hwnd = HWND(hwnd_raw as *mut _);
    let ok = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(main_key_input_subclass_proc),
            registration.subclass_id(),
            0,
        )
        .as_bool()
    };
    if !ok {
        if let Ok(mut guard) = state().lock() {
            guard.unregister_subclass(hwnd_raw, registration.subclass_id());
        }
        dispatch_native_detached_input();
        return Err(format!(
            "SetWindowSubclass failed hwnd=0x{hwnd_raw:x} \
             viewport={viewport:?}"
        ));
    }
    Ok(Some(registration))
}

/// The backend owns one of these leases for each native allocation. A lease is
/// explicitly retired while the old HWND still exists, before publishing its
/// successor; WM_NCDESTROY is only an additional terminal path.
enum NativeKeyInputLease {
    Installed(NativeInputIdentity),
    Retired,
}

impl NativeKeyInputLease {
    fn retire_with(&mut self, remove: impl FnOnce(&NativeInputIdentity) -> bool) {
        let Self::Installed(registration) = std::mem::replace(self, Self::Retired) else {
            return;
        };
        let owns_subclass = state().lock().map(|guard| {
            guard
                .installed_hwnds
                .owns_subclass(registration.hwnd_raw, registration.subclass_id())
        });
        match owns_subclass {
            Ok(false) => return, // NCDESTROY already retired this exact allocation.
            Err(_) => {
                report_native_window_input_failure(
                    "key input state poisoned during retirement".into(),
                );
                return;
            }
            Ok(true) => {}
        }
        if !remove(&registration) {
            report_native_window_input_failure(format!(
                "RemoveWindowSubclass failed hwnd=0x{:x} viewport={:?}",
                registration.hwnd_raw, registration.viewport,
            ));
        }
        // Even a rare native removal failure must withdraw the old input
        // owner. Its exact subclass ID can never publish into a successor.
        match state().lock() {
            Ok(mut guard) => {
                guard.unregister_subclass(registration.hwnd_raw, registration.subclass_id());
            }
            Err(_) => report_native_window_input_failure(
                "key input state poisoned during retirement".into(),
            ),
        }
        dispatch_native_detached_input();
    }
}

impl eframe::native_window_input::NativeWindowInputLease for NativeKeyInputLease {
    fn retire(&mut self) {
        self.retire_with(|registration| unsafe {
            RemoveWindowSubclass(
                HWND(registration.hwnd_raw as *mut _),
                Some(main_key_input_subclass_proc),
                registration.subclass_id(),
            )
            .as_bool()
        });
    }
}

#[derive(Default)]
pub(crate) struct NativeKeyInputListener;

impl eframe::native_window_input::NativeWindowInputListener for NativeKeyInputListener {
    fn install(
        &self,
        allocation: eframe::native_window_input::NativeWindowAllocation,
    ) -> Result<Box<dyn eframe::native_window_input::NativeWindowInputLease>, String> {
        let result = allocation
            .windows_hwnd
            .ok_or_else(|| "native window allocation has no Windows HWND".to_string())
            .and_then(|hwnd| {
                install_window_input(
                    hwnd as u64,
                    allocation.viewport_id,
                    Some(allocation.registration),
                )
            })
            .and_then(|registration| {
                registration.ok_or_else(|| {
                    "native window allocation already has a key input owner".to_string()
                })
            });
        match result {
            Ok(registration) => Ok(Box::new(NativeKeyInputLease::Installed(registration))),
            Err(error) => {
                report_native_window_input_failure(error.clone());
                Err(error)
            }
        }
    }
}

fn native_window_input_failures() -> &'static Mutex<Vec<String>> {
    static FAILURES: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    FAILURES.get_or_init(|| Mutex::new(Vec::new()))
}

pub(crate) fn report_native_window_input_failure(error: String) {
    crate::logger::log(format!("key-input: {error}"));
    if let Ok(mut failures) = native_window_input_failures().lock() {
        failures.push(error);
    }
}

/// Drain on the App's normal update path into its existing error feedback.
/// Native backend hooks never enter App or acquire its UI/plugin state.
pub(crate) fn take_native_window_input_failures() -> Vec<String> {
    native_window_input_failures()
        .lock()
        .map(|mut failures| std::mem::take(&mut *failures))
        .unwrap_or_default()
}

pub fn begin_frame() {
    begin_frame_with_tracking(true);
}

fn begin_frame_with_tracking(track_operations: bool) {
    if let Ok(mut guard) = state().lock() {
        guard.frame.clear();
        guard.key_down_dispatches.clear();
        while let Some(edge) = guard.pending.pop_front() {
            guard.frame.push(edge);
        }
        let KeyInputState {
            frame,
            operation_frame,
            ..
        } = &mut *guard;
        if track_operations {
            operation_frame.clone_from(frame);
        } else {
            operation_frame.clear();
        }
        guard.ingress_batch = None;
        guard.ingress_ordinal = 0;
        guard.frame_active_viewports = guard.installed_hwnds.unique_viewports();
        let edge_viewports: Vec<_> = guard
            .frame
            .iter()
            .map(|edge| edge.source_viewport)
            .collect();
        for viewport in edge_viewports {
            if !guard.frame_active_viewports.contains(&viewport) {
                guard.frame_active_viewports.push(viewport);
            }
        }
    }
}

/// Open the native delivery transaction once per backend RawInput frame.
/// egui layout replay observes the same original facts and consumed state.
pub fn begin_frame_for_context(ctx: &egui::Context) {
    begin_frame_for_context_with_tracking(ctx, true);
}

/// Production passes the owning App's adopted setting directly. Snapshot
/// observation is optional; generic native consumption and replay are not.
pub fn begin_frame_for_context_with_tracking(ctx: &egui::Context, enabled: bool) {
    if ctx.current_pass_index() == 0 {
        begin_frame_with_tracking(enabled);
    }
}

pub fn is_frame_active(viewport: egui::ViewportId) -> bool {
    state()
        .lock()
        .map(|guard| guard.frame_active_viewports.contains(&viewport))
        .unwrap_or(false)
}

pub fn frame_had_key_down(viewport: egui::ViewportId) -> bool {
    state()
        .lock()
        .map(|guard| {
            guard
                .frame
                .iter()
                .any(|edge| edge.source_viewport == viewport && edge.pressed)
        })
        .unwrap_or(false)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConsumeKeyDownResult {
    pub matched_count: usize,
    pub triggered_count: usize,
    pub operation_id: Option<KeyOperationId>,
}

/// Ordered physical-edge facts for one consumed key press stream.
///
/// Unlike [`ConsumeKeyDownResult`], this preserves whether the frame contained
/// an initial press or only auto-repeat, and whether a later key-up ended the
/// same physical stream before its owner processed the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConsumeKeyPressEdgesResult {
    pub matched_count: usize,
    pub had_initial_press: bool,
    pub had_repeat: bool,
    pub released_after_match: bool,
    /// First initial press, or the first repeat if there was no initial press.
    pub operation_id: Option<KeyOperationId>,
}

/// Consume the ordered key-down stream for one chord plus any later release of
/// its physical slot.
///
/// `matches_key_down` owns modifier matching for presses. Releases deliberately
/// use `matches_physical_key`, because modifiers may be released before the main
/// key. A key-up that precedes the first matching key-down belongs to an older
/// press and is left untouched.
pub fn consume_key_press_edges_with_result<FDown, FPhysical>(
    viewport: egui::ViewportId,
    mut matches_key_down: FDown,
    mut matches_physical_key: FPhysical,
) -> ConsumeKeyPressEdgesResult
where
    FDown: FnMut(KeyEdge) -> bool,
    FPhysical: FnMut(KeyEdge) -> bool,
{
    state()
        .lock()
        .map(|mut guard| {
            let Some(mut index) = guard.frame.iter().position(|edge| {
                edge.source_viewport == viewport && edge.pressed && matches_key_down(*edge)
            }) else {
                return ConsumeKeyPressEdgesResult::default();
            };

            let mut result = ConsumeKeyPressEdgesResult::default();
            while index < guard.frame.len() {
                let edge = guard.frame[index];
                if edge.source_viewport != viewport {
                    index += 1;
                    continue;
                }

                let matching_down = edge.pressed && matches_key_down(edge);
                let matching_release = !edge.pressed && matches_physical_key(edge);
                if !matching_down && !matching_release {
                    index += 1;
                    continue;
                }

                guard.frame.remove(index);
                if matching_down {
                    if result.operation_id.is_none() || (!result.had_initial_press && !edge.repeat)
                    {
                        result.operation_id = Some(edge.operation_id);
                    }
                    result.matched_count += 1;
                    result.had_initial_press |= !edge.repeat;
                    result.had_repeat |= edge.repeat;
                    result.released_after_match = false;
                } else {
                    result.released_after_match = true;
                }
            }
            result
        })
        .unwrap_or_default()
}

pub fn consume_key_down_with_result<F>(
    viewport: egui::ViewportId,
    allow_repeat: bool,
    mut predicate: F,
) -> ConsumeKeyDownResult
where
    F: FnMut(KeyEdge) -> bool,
{
    consume_key_down_inner(viewport, allow_repeat, false, &mut predicate)
}

/// Consume every matching key-down edge from the current frame and return how
/// many action triggers they represent.
///
/// Non-repeat edges retain their physical cardinality. Auto-repeat edges keep
/// the historical per-frame behavior: when repeats are allowed they contribute
/// at most one trigger, and only when this frame has no matching physical press.
/// This prevents a long frame from turning accumulated OS repeats into delayed
/// navigation after the key is released.
pub fn consume_all_key_down_with_result<F>(
    viewport: egui::ViewportId,
    allow_repeat: bool,
    mut predicate: F,
) -> ConsumeKeyDownResult
where
    F: FnMut(KeyEdge) -> bool,
{
    consume_key_down_inner(viewport, allow_repeat, true, &mut predicate)
}

fn consume_key_down_inner<F>(
    viewport: egui::ViewportId,
    allow_repeat: bool,
    consume_all: bool,
    predicate: &mut F,
) -> ConsumeKeyDownResult
where
    F: FnMut(KeyEdge) -> bool,
{
    state()
        .lock()
        .map(|mut guard| {
            let mut result = ConsumeKeyDownResult::default();
            let mut physical_press_count = 0;
            let mut matched_repeat = false;
            let mut index = 0;
            while index < guard.frame.len() {
                let edge = guard.frame[index];
                if edge.source_viewport == viewport && edge.pressed && predicate(edge) {
                    if result.operation_id.is_none() || (physical_press_count == 0 && !edge.repeat)
                    {
                        result.operation_id = Some(edge.operation_id);
                    }
                    result.matched_count += 1;
                    if edge.repeat {
                        matched_repeat = true;
                    } else {
                        physical_press_count += 1;
                    }
                    guard.frame.remove(index);
                    if !consume_all && allow_repeat {
                        break;
                    }
                } else {
                    index += 1;
                }
            }
            result.triggered_count = if consume_all {
                if physical_press_count > 0 {
                    physical_press_count
                } else {
                    usize::from(allow_repeat && matched_repeat)
                }
            } else {
                usize::from(physical_press_count > 0 || (allow_repeat && matched_repeat))
            };
            result
        })
        .unwrap_or_default()
}

pub fn consume_key_down<F>(viewport: egui::ViewportId, allow_repeat: bool, predicate: F) -> bool
where
    F: FnMut(KeyEdge) -> bool,
{
    consume_key_down_with_result(viewport, allow_repeat, predicate).triggered_count > 0
}

#[cfg(test)]
pub fn set_test_frame(edges: Vec<KeyEdge>) {
    set_test_frame_for_viewport(egui::ViewportId::ROOT, edges);
}

/// Queue through the same stamping/pending boundary as native ingress.
#[cfg(test)]
pub(crate) fn enqueue_test_pending_edge(edge: KeyEdge) {
    if let Ok(mut guard) = state().lock() {
        guard.enqueue_key_edge(edge);
    }
}

#[cfg(test)]
pub fn set_test_frame_for_viewport(viewport: egui::ViewportId, mut edges: Vec<KeyEdge>) {
    for edge in &mut edges {
        edge.source_viewport = viewport;
    }
    if let Ok(mut guard) = state().lock() {
        guard.key_down_dispatches.clear();
        guard.ingress_batch = None;
        guard.ingress_ordinal = 0;
        guard.frame = edges
            .into_iter()
            .map(|edge| guard.stamp_key_edge(edge))
            .collect();
        guard.operation_frame = guard.frame.clone();
        guard.ingress_batch = None;
        guard.ingress_ordinal = 0;
        guard.frame_active_viewports = vec![viewport];
    }
}

#[cfg(test)]
pub(crate) fn set_test_routed_frame(edges: Vec<KeyEdge>) {
    if let Ok(mut guard) = state().lock() {
        guard.key_down_dispatches.clear();
        guard.frame_active_viewports.clear();
        for edge in &edges {
            if !guard.frame_active_viewports.contains(&edge.source_viewport) {
                guard.frame_active_viewports.push(edge.source_viewport);
            }
        }
        guard.ingress_batch = None;
        guard.ingress_ordinal = 0;
        guard.frame = edges
            .into_iter()
            .map(|edge| guard.stamp_key_edge(edge))
            .collect();
        guard.operation_frame = guard.frame.clone();
        guard.ingress_batch = None;
        guard.ingress_ordinal = 0;
    }
}

#[cfg(test)]
pub fn clear_test_frame() {
    if let Ok(mut guard) = state().lock() {
        guard.frame.clear();
        guard.key_down_dispatches.clear();
        guard.operation_frame.clear();
        guard.frame_active_viewports.clear();
        guard.return_keys.clear();
    }
}

/// 追加の viewport を frame-active に見せる (subclass 登録済みの兄弟 viewport 相当)。
#[cfg(test)]
pub fn add_test_frame_active_viewport(viewport: egui::ViewportId) {
    if let Ok(mut guard) = state().lock()
        && !guard.frame_active_viewports.contains(&viewport)
    {
        guard.frame_active_viewports.push(viewport);
    }
}

#[cfg(test)]
pub fn set_test_return_key_state(viewport: egui::ViewportId, main_down: bool, numpad_down: bool) {
    if let Ok(mut guard) = state().lock() {
        guard.return_keys.clear_viewport(viewport);
        for (extended, pressed) in [(false, main_down), (true, numpad_down)] {
            if !pressed {
                continue;
            }
            let edge = KeyEdge {
                operation_id: KeyOperationId::unassigned(),
                source_hwnd: 1,
                source_viewport: viewport,
                virtual_key: 0x0D,
                scan_code: 0x1C,
                extended,
                pressed: true,
                repeat: false,
                ctrl: false,
                shift: false,
                alt: false,
            };
            guard.return_keys.apply_edge(viewport, &edge);
        }
    }
}

/// Arm a deterministic synthetic timeline and register its foreground target.
#[cfg(test)]
pub fn arm_test_synthetic_input(foreground_hwnd: u64, viewport: egui::ViewportId) {
    if let Ok(mut guard) = state().lock() {
        *guard = KeyInputState::default();
        guard.synthetic.arm();
        guard.test_foreground_hwnd = Some(foreground_hwnd);
        guard.register_hwnd(foreground_hwnd, viewport);
    }
}

#[cfg(test)]
pub fn arm_test_synthetic_input_without_registration(foreground_hwnd: u64) {
    if let Ok(mut guard) = state().lock() {
        *guard = KeyInputState::default();
        guard.synthetic.arm();
        guard.test_foreground_hwnd = Some(foreground_hwnd);
    }
}

#[cfg(test)]
pub fn register_test_synthetic_target(hwnd: u64, viewport: egui::ViewportId) {
    if let Ok(mut guard) = state().lock() {
        guard.register_hwnd(hwnd, viewport);
    }
}

#[cfg(test)]
pub fn set_test_synthetic_repeat(delay: Duration, hz: f64) -> bool {
    if let Ok(mut guard) = state().lock() {
        guard.synthetic.set_repeat(delay, hz)
    } else {
        false
    }
}

#[cfg(test)]
pub fn enqueue_test_synthetic_command(command: SyntheticKeyCommand) {
    if let Ok(mut guard) = state().lock() {
        guard.synthetic.enqueue(command);
    }
}

#[cfg(test)]
pub fn advance_test_synthetic_input(now: Instant) {
    if let Ok(mut guard) = state().lock() {
        let _ = guard.materialize_synthetic(now, |_| Some(true));
    }
}

#[cfg(test)]
pub fn clear_test_synthetic_input() {
    let retired = state()
        .lock()
        .ok()
        .map(|mut guard| std::mem::take(&mut *guard));
    drop(retired);
}

#[cfg(test)]
fn materialize_test_synthetic_input(
    now: Instant,
    focused: impl FnMut(egui::ViewportId) -> Option<bool>,
) -> SyntheticMaterialization {
    state()
        .lock()
        .map(|mut guard| guard.materialize_synthetic(now, focused))
        .unwrap_or_else(|_| SyntheticMaterialization::disarmed())
}

/// Serializes every test that shares the process-global key-input state.
///
/// Private on purpose: [`lock_test_input`] is the only way to take it, so no test can bypass
/// the poison recovery and the state reset that come with it.
#[cfg(test)]
static TEST_INPUT_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum TestKeyboardSource {
    Unlocked,
    Released,
    InjectedReader,
}

#[cfg(test)]
thread_local! {
    // A different test's process-global lock must not authorize this thread.
    // App-driving helper threads take lock_test_input() themselves.
    static TEST_KEYBOARD_SOURCE: std::cell::Cell<TestKeyboardSource> =
        const { std::cell::Cell::new(TestKeyboardSource::Unlocked) };
    // Weak ownership lets fixtures and explicit guards share one scope without
    // keeping it alive after the last guard is gone. Rc also keeps guards !Send.
    static TEST_INPUT_SCOPE: std::cell::RefCell<std::rc::Weak<TestInputScope>> =
        std::cell::RefCell::new(std::rc::Weak::new());
}

#[cfg(test)]
fn assert_test_input_locked() {
    assert!(
        TEST_KEYBOARD_SOURCE.get() != TestKeyboardSource::Unlocked,
        "test keyboard read requires lock_test_input() on the thread driving the App; \
         tests must not read the real keyboard"
    );
}

/// Exercise caller-specific OS reader plumbing with an injected reader only.
/// Keep this private so application tests cannot opt back into the real keyboard.
#[cfg(test)]
fn physical_key_down_from_test_reader(
    slot: PhysicalKeySlot,
    reader: impl FnOnce() -> bool,
) -> bool {
    assert_test_input_locked();
    struct RestoreSource(TestKeyboardSource);
    impl Drop for RestoreSource {
        fn drop(&mut self) {
            TEST_KEYBOARD_SOURCE.set(self.0);
        }
    }
    let _restore = RestoreSource(TEST_KEYBOARD_SOURCE.replace(TestKeyboardSource::InjectedReader));
    physical_key_down_from(slot, reader)
}

/// Drop every piece of process-global key-input state that tests write.
///
/// This is the whole `KeyInputState`, not just the current frame: tests also arm the synthetic
/// timeline, register HWNDs and latch Return-key levels, and all of that has to be gone before
/// the next test starts.
#[cfg(test)]
fn reset_test_input_state() {
    // Every accessor in this module treats a poisoned state lock as "do nothing", so a test that
    // panicked while holding it would silently leave the state dirty for everyone after it.
    // Recover and clear the flag; the state is overwritten with a default on the next line anyway.
    let mut guard = state().lock().unwrap_or_else(|poisoned| {
        state().clear_poison();
        poisoned.into_inner()
    });
    let retired = std::mem::take(&mut *guard);
    drop(guard);
    drop(retired);
}

/// One same-thread lease on an input test's shared scope. See [`lock_test_input`].
#[cfg(test)]
pub(crate) struct TestInputGuard {
    _scope: std::rc::Rc<TestInputScope>,
}

/// The last lease cleans the state while still holding the real process mutex.
#[cfg(test)]
struct TestInputScope {
    _serial: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for TestInputScope {
    fn drop(&mut self) {
        // Still holding the lock here, so the reset cannot race the next holder. This keeps the
        // state from leaking into tests that read it without taking the lock at all.
        reset_test_input_state();
        TEST_KEYBOARD_SOURCE.set(TestKeyboardSource::Unlocked);
    }
}

/// Serialize this test against every other test that shares the process-global key-input state,
/// and hand it a clean state.
///
/// Physical levels default to released on this thread, including after synthetic clear/reset.
/// Explicit synthetic arming still owns its levels, edges, routing and repeats. A helper thread
/// that drives the App must acquire its own guard; another thread's guard does not authorize it.
///
/// Nested acquisitions on this thread share the current scope without resetting input or taking
/// the non-recursive process mutex again. This lets an App fixture own a guard whether a test
/// takes its explicit guard before or after constructing the fixture. The last guard resets and
/// releases the scope, even when guards are dropped out of acquisition order.
///
/// Recovering from a poisoned lock is correct here because the mutex guards no data (`Mutex<()>`);
/// it only orders tests, so a panic while it is held cannot leave a broken invariant behind it.
/// Without the recovery, one genuinely failing test turns into N failures — every later test that
/// takes the lock dies with `PoisonError` instead of running — and the real failure has to be dug
/// out of the first entry of the log.
///
/// The shared state is reset on first acquisition and on the last guard's `Drop` because recovering
/// the lock alone would not be enough: a test that panicked mid-way can leave edges, HWND registrations
/// or an armed synthetic timeline behind, and the next test would then fail for a reason that has
/// nothing to do with it — exactly the confusion the recovery is meant to remove.
#[cfg(test)]
pub(crate) fn lock_test_input() -> TestInputGuard {
    if let Some(scope) = TEST_INPUT_SCOPE.with(|owner| owner.borrow().upgrade()) {
        return TestInputGuard { _scope: scope };
    }
    let serial = TEST_INPUT_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    reset_test_input_state();
    let scope = std::rc::Rc::new(TestInputScope { _serial: serial });
    TEST_INPUT_SCOPE.with(|owner| *owner.borrow_mut() = std::rc::Rc::downgrade(&scope));
    TEST_KEYBOARD_SOURCE.set(TestKeyboardSource::Released);
    TestInputGuard { _scope: scope }
}

/// Claim execution for matching key-down operations without consuming their edges.
/// Coalesces matching presses on this call, like a boolean pressed query. Claims
/// survive layout replay and expire only at the next backend frame boundary.
/// A different dispatch owner can still observe and handle the same operations.
pub(crate) fn claim_key_down_dispatch<F>(
    viewport: egui::ViewportId,
    owner: egui::Id,
    predicate: F,
) -> bool
where
    F: Fn(KeyEdge) -> bool,
{
    let Ok(mut guard) = state().lock() else {
        return false;
    };
    let KeyInputState {
        frame,
        key_down_dispatches,
        ..
    } = &mut *guard;
    let mut claimed = false;
    for edge in frame
        .iter()
        .filter(|edge| edge.source_viewport == viewport && edge.pressed && predicate(**edge))
    {
        let claim = (owner, edge.operation_id);
        if !key_down_dispatches.contains(&claim) {
            key_down_dispatches.push(claim);
            claimed = true;
        }
    }
    claimed
}

pub fn pressed_key_down<F>(viewport: egui::ViewportId, predicate: F) -> bool
where
    F: Fn(KeyEdge) -> bool,
{
    state()
        .lock()
        .map(|guard| {
            guard
                .frame
                .iter()
                .any(|edge| edge.source_viewport == viewport && edge.pressed && predicate(*edge))
        })
        .unwrap_or(false)
}

/// Return the first matching key-down edge regardless of source viewport without consuming it.
///
/// This is a diagnostics-only projection over the current frame. Application input routing must
/// continue to use the viewport-scoped APIs above; this cross-viewport read must never decide or
/// dispatch an action.
pub fn diagnostic_pressed_key_down_any_viewport<F>(predicate: F) -> Option<KeyEdge>
where
    F: Fn(KeyEdge) -> bool,
{
    state().lock().ok().and_then(|guard| {
        guard
            .frame
            .iter()
            .copied()
            .find(|edge| edge.pressed && predicate(*edge))
    })
}

/// Consume all matching physical key edges from the current frame.
///
/// Unlike egui's `Event::Key`, the Win32 edge retains scan-code and extended-bit
/// information, so callers can distinguish main Enter from numpad Enter on both
/// key-down and key-up.
pub fn consume_key_edges<F>(viewport: egui::ViewportId, mut predicate: F) -> (bool, bool)
where
    F: FnMut(KeyEdge) -> bool,
{
    state()
        .lock()
        .map(|mut guard| {
            let mut pressed = false;
            let mut released = false;
            let mut index = 0;
            while index < guard.frame.len() {
                let edge = guard.frame[index];
                if edge.source_viewport == viewport && predicate(edge) {
                    guard.frame.remove(index);
                    if edge.pressed {
                        if !edge.repeat {
                            pressed = true;
                        }
                    } else {
                        released = true;
                    }
                } else {
                    index += 1;
                }
            }
            (pressed, released)
        })
        .unwrap_or((false, false))
}

/// Return the source-routed physical held state for VK_RETURN, split by the
/// WM_KEY* extended bit (`false` = main Enter, `true` = numpad Enter).
///
/// `None` means this viewport has no subclass-routed input source in the
/// current frame, so callers must not infer a held key from process-global OS
/// state.
pub fn routed_return_key_held(viewport: egui::ViewportId, extended: bool) -> Option<bool> {
    state()
        .lock()
        .ok()
        .and_then(|guard| guard.routed_return_key_held(viewport, extended))
}

/// Logical targets can be published before their native allocation is created.
/// Updating a sink for the same registration keeps its gesture; removing or
/// blocking that owner terminates it synchronously.
pub(crate) fn set_native_detached_input_targets(targets: Vec<NativeDetachedInputTarget>) {
    if let Ok(mut guard) = state().lock() {
        let mut deliveries = Vec::new();
        let mut retired = Vec::new();
        for entry in &mut guard.installed_hwnds.entries {
            let target = entry.logical_registration.and_then(|registration| {
                targets
                    .iter()
                    .find(|target| target.registration == registration)
                    .cloned()
            });
            let same_owner = matches!((&entry.native_detached, &target),
                (NativeDetachedInputBinding::Bound { target: old, .. }, Some(new))
                    if old.registration == new.registration && old.kind == new.kind);
            if !same_owner
                || target
                    .as_ref()
                    .is_some_and(|target| target.availability == NativeTargetAvailability::Blocked)
            {
                let reason = if same_owner {
                    NativeInputCancelReason::ModalOwned
                } else {
                    NativeInputCancelReason::RetiredRegistration
                };
                if let Some(kind) = entry.native_detached.cancel(reason)
                    && let Some(delivery) =
                        entry
                            .native_detached
                            .delivery(entry.hwnd_raw, &entry.subclass_owner, kind)
                {
                    deliveries.push(delivery);
                }
            }
            match (&mut entry.native_detached, target) {
                (
                    NativeDetachedInputBinding::Bound {
                        target: old,
                        gesture,
                    },
                    Some(mut new),
                ) if same_owner => {
                    if *gesture != NativeDetachedGesture::Idle {
                        // The sink captures window/context ownership at press.
                        // A newer view is only the sink for the next operation.
                        // Move the unused reference into RetireTarget as well;
                        // every sink reference is released at the outside-lock
                        // flush, even while a held operation keeps its old sink.
                        std::mem::swap(&mut new.sink, &mut old.sink);
                    }
                    retired.push(NativeDetachedInputEffect::RetireTarget(std::mem::replace(
                        old, new,
                    )));
                }
                (binding, Some(target)) => {
                    retired.push(NativeDetachedInputEffect::RetireBinding(std::mem::replace(
                        binding,
                        NativeDetachedInputBinding::Bound {
                            target,
                            gesture: NativeDetachedGesture::Idle,
                        },
                    )));
                }
                (binding, None) => retired.push(NativeDetachedInputEffect::RetireBinding(
                    std::mem::take(binding),
                )),
            }
        }
        retired.extend(
            std::mem::replace(&mut guard.native_detached_targets, targets)
                .into_iter()
                .map(NativeDetachedInputEffect::RetireTarget),
        );
        guard.native_detached_effects.extend(
            deliveries
                .into_iter()
                .map(NativeDetachedInputEffect::Deliver),
        );
        guard.native_detached_effects.extend(retired);
    }
    dispatch_native_detached_input();
}

/// Terminal retirement of one logical owner, independently of native allocation
/// replacement. Sibling registrations and their in-flight gestures stay intact.
pub(crate) fn retire_native_detached_input_target(registration: egui::ViewportRegistration) {
    let mut discarded = Vec::new();
    if let Ok(mut guard) = state().lock() {
        for effect in std::mem::take(&mut guard.native_detached_effects) {
            if matches!(&effect, NativeDetachedInputEffect::Deliver(delivery) if delivery.event.source.registration == registration)
            {
                // An already queued completion cannot outlive its logical owner.
                discarded.push(effect);
            } else {
                guard.native_detached_effects.push(effect);
            }
        }
        let mut retired = Vec::new();
        for target in std::mem::take(&mut guard.native_detached_targets) {
            if target.registration == registration {
                retired.push(NativeDetachedInputEffect::RetireTarget(target));
            } else {
                guard.native_detached_targets.push(target);
            }
        }
        let mut deliveries = Vec::new();
        for entry in &mut guard.installed_hwnds.entries {
            if !matches!(&entry.native_detached, NativeDetachedInputBinding::Bound { target, .. } if target.registration == registration)
            {
                continue;
            }
            if let Some(kind) = entry
                .native_detached
                .cancel(NativeInputCancelReason::RetiredRegistration)
                && let Some(delivery) =
                    entry
                        .native_detached
                        .delivery(entry.hwnd_raw, &entry.subclass_owner, kind)
            {
                deliveries.push(delivery);
            }
            retired.push(NativeDetachedInputEffect::RetireBinding(std::mem::take(
                &mut entry.native_detached,
            )));
        }
        guard.native_detached_effects.extend(
            deliveries
                .into_iter()
                .map(NativeDetachedInputEffect::Deliver),
        );
        guard.native_detached_effects.extend(retired);
    }
    // Both discarded deliveries and last sink/Context references are destroyed
    // only after releasing the global input owner.
    drop(discarded);
    dispatch_native_detached_input();
}

fn dispatch_native_detached_input() {
    let effects = state()
        .lock()
        .ok()
        .map(|mut guard| std::mem::take(&mut guard.native_detached_effects))
        .unwrap_or_default();
    // Native hooks never acquire App or egui locks. A sink only appends to the
    // existing event transport; invoke it outside the input-owner lock as well.
    for effect in effects {
        match effect {
            NativeDetachedInputEffect::Deliver(delivery) => (delivery.sink)(delivery.event),
            NativeDetachedInputEffect::RetireBinding(binding) => drop(binding),
            NativeDetachedInputEffect::RetireTarget(target) => drop(target),
        }
    }
}

/// Claims only a native presenter canvas contact. HUD contacts join the same
/// physical group as command owners, so another finger cannot resume a parked
/// window after the original activation contact has ended.
pub(crate) fn begin_native_media_touch(
    allocation: &NativeInputAllocationWitness,
    contact: egui::Id,
    source_epoch: Arc<AtomicU64>,
    input_epoch: Arc<AtomicU64>,
    expected_input_epoch: u64,
    output_cancel: Arc<AtomicBool>,
    canvas: bool,
    only_contact_in_receiver: bool,
) -> NativeMediaTouchRoute {
    let mut route = NativeMediaTouchRoute::Regular;
    let host = allocation.hwnd;
    let scope = NativeMediaTouchScope {
        expected_source_epoch: source_epoch.load(Ordering::Acquire),
        source_epoch,
        input_epoch,
        expected_input_epoch,
        output_cancel,
    };
    if !scope.is_current() {
        return NativeMediaTouchRoute::Suppressed;
    }
    if let Ok(mut guard) = state().lock() {
        let latest = guard.native_detached_targets.clone();
        let Some(entry) = guard.installed_hwnds.entries.iter_mut().find(|entry| {
            entry.hwnd_raw == host
                && Weak::ptr_eq(&allocation.epoch, &Arc::downgrade(&entry.subclass_owner))
        }) else {
            return if canvas {
                NativeMediaTouchRoute::Suppressed
            } else {
                route
            };
        };
        let mut deliveries = Vec::new();
        let mut retired = Vec::new();
        if matches!(&entry.native_detached, NativeDetachedInputBinding::Bound {
            gesture: NativeDetachedGesture::NativeMediaTouch { scope: old, .. }, ..
        } if !old.is_current())
        {
            let kind = entry
                .native_detached
                .cancel(NativeInputCancelReason::RetiredRegistration);
            if let Some(delivery) = kind.and_then(|kind| {
                entry
                    .native_detached
                    .delivery(host, &entry.subclass_owner, kind)
            }) {
                deliveries.push(NativeDetachedInputEffect::Deliver(delivery));
            }
            if let NativeDetachedInputBinding::Bound { target, gesture } =
                &mut entry.native_detached
            {
                *gesture = NativeDetachedGesture::Idle;
                if let Some(current) = latest
                    .iter()
                    .find(|current| current.registration == target.registration)
                {
                    retired.push(NativeDetachedInputEffect::RetireTarget(std::mem::replace(
                        target,
                        current.clone(),
                    )));
                }
            }
        }
        let NativeDetachedInputBinding::Bound { target, gesture } = &mut entry.native_detached
        else {
            return route;
        };
        if target.kind != NativeDetachedInputTargetKind::ParkedLive {
            return route;
        }
        let mut kind = None;
        if *gesture == NativeDetachedGesture::Idle {
            *gesture = NativeDetachedGesture::NativeMediaTouch {
                operation: egui::Id::unique(("native-media-touch", native_input_sequence())),
                contacts: Vec::new(),
                phase: if target.availability == NativeTargetAvailability::Blocked {
                    NativeMediaTouchPhase::Cancelled(NativeInputCancelReason::ModalOwned)
                } else if canvas && only_contact_in_receiver {
                    NativeMediaTouchPhase::ActivateOnly
                } else {
                    NativeMediaTouchPhase::CommandOwned
                },
                scope: scope.clone(),
            };
        }
        if let NativeDetachedGesture::NativeMediaTouch {
            operation,
            contacts,
            phase,
            ..
        } = gesture
        {
            if !contacts.contains(&contact) {
                if !contacts.is_empty() && *phase == NativeMediaTouchPhase::ActivateOnly {
                    *phase =
                        NativeMediaTouchPhase::Cancelled(NativeInputCancelReason::PointerCancelled);
                    kind = Some(NativeDetachedInputEventKind::NativeMediaTouch(
                        NativeNonClientOutcome::Cancelled(
                            NativeInputCancelReason::PointerCancelled,
                        ),
                    ));
                }
                contacts.push(contact);
            }
            let token = NativeMediaTouchToken {
                allocation: allocation.clone(),
                operation: *operation,
                contact,
                scope,
            };
            route = if canvas {
                NativeMediaTouchRoute::ActivateOnly(token)
            } else {
                NativeMediaTouchRoute::CommandOwned(token)
            };
        } else if canvas {
            route = NativeMediaTouchRoute::Suppressed;
        }
        let delivery = kind.and_then(|kind| {
            entry
                .native_detached
                .delivery(host, &entry.subclass_owner, kind)
        });
        if let Some(delivery) = delivery {
            deliveries.push(NativeDetachedInputEffect::Deliver(delivery));
        }
        guard.native_detached_effects.extend(deliveries);
        guard.native_detached_effects.extend(retired);
    } else {
        report_native_window_input_failure(
            "native canvas touch owner state unavailable".to_string(),
        );
        route = NativeMediaTouchRoute::Suppressed;
    }
    dispatch_native_detached_input();
    route
}

#[derive(Clone, Copy)]
enum NativeMediaTouchBoundary {
    Cancel(NativeInputCancelReason),
    End,
    Drop,
}

pub(crate) fn cancel_native_media_touch(
    token: &NativeMediaTouchToken,
    reason: NativeInputCancelReason,
) {
    transition_native_media_touch(token, NativeMediaTouchBoundary::Cancel(reason));
}

pub(crate) fn end_native_media_touch(token: &NativeMediaTouchToken, cancelled: bool) {
    transition_native_media_touch(
        token,
        if cancelled {
            NativeMediaTouchBoundary::Drop
        } else {
            NativeMediaTouchBoundary::End
        },
    );
}

fn transition_native_media_touch(
    token: &NativeMediaTouchToken,
    boundary: NativeMediaTouchBoundary,
) {
    if let Ok(mut guard) = state().lock() {
        let targets = guard.native_detached_targets.clone();
        let Some(entry) = guard.installed_hwnds.entries.iter_mut().find(|entry| {
            entry.hwnd_raw == token.allocation.hwnd
                && Weak::ptr_eq(
                    &token.allocation.epoch,
                    &Arc::downgrade(&entry.subclass_owner),
                )
        }) else {
            return;
        };
        let NativeDetachedInputBinding::Bound { gesture, .. } = &mut entry.native_detached else {
            return;
        };
        let NativeDetachedGesture::NativeMediaTouch {
            operation,
            contacts,
            phase,
            ..
        } = gesture
        else {
            return;
        };
        if *operation != token.operation || !contacts.contains(&token.contact) {
            return;
        }
        let reason = match boundary {
            NativeMediaTouchBoundary::Cancel(reason) => Some(reason),
            NativeMediaTouchBoundary::Drop => Some(NativeInputCancelReason::PointerCancelled),
            NativeMediaTouchBoundary::End if !token.scope.is_current() => {
                Some(NativeInputCancelReason::RetiredRegistration)
            }
            NativeMediaTouchBoundary::End => None,
        };
        let mut kind = None;
        if let Some(reason) = reason
            && *phase == NativeMediaTouchPhase::ActivateOnly
        {
            *phase = NativeMediaTouchPhase::Cancelled(reason);
            kind = Some(NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Cancelled(reason),
            ));
        }
        if !matches!(boundary, NativeMediaTouchBoundary::Cancel(_)) {
            contacts.retain(|contact| *contact != token.contact);
            if contacts.is_empty() {
                if *phase == NativeMediaTouchPhase::ActivateOnly {
                    kind = Some(NativeDetachedInputEventKind::NativeMediaTouch(
                        NativeNonClientOutcome::Completed,
                    ));
                }
                *gesture = NativeDetachedGesture::Idle;
            }
        }
        let delivery = kind.and_then(|kind| {
            entry
                .native_detached
                .delivery(entry.hwnd_raw, &entry.subclass_owner, kind)
        });
        let retired = if let NativeDetachedInputBinding::Bound {
            target,
            gesture: NativeDetachedGesture::Idle,
        } = &mut entry.native_detached
            && let Some(latest) = targets
                .iter()
                .find(|latest| latest.registration == target.registration)
        {
            Some(NativeDetachedInputEffect::RetireTarget(std::mem::replace(
                target,
                latest.clone(),
            )))
        } else {
            None
        };
        if let Some(delivery) = delivery {
            guard
                .native_detached_effects
                .push(NativeDetachedInputEffect::Deliver(delivery));
        }
        guard.native_detached_effects.extend(retired);
    } else {
        report_native_window_input_failure(
            "native canvas touch terminal owner state unavailable".to_string(),
        );
    }
    dispatch_native_detached_input();
}

fn native_pointer_cancelled(message: u32, wparam: usize) -> bool {
    if !matches!(
        message,
        WM_POINTERUPDATE | WM_POINTERUP | WM_NCPOINTERUPDATE | WM_NCPOINTERUP
    ) {
        return false;
    }
    use windows::Win32::UI::Input::Pointer::{GetPointerInfo, POINTER_FLAG_CANCELED, POINTER_INFO};
    let mut info = POINTER_INFO::default();
    unsafe { GetPointerInfo((wparam & 0xffff) as u32, &mut info) }.is_ok()
        && info.pointerFlags & POINTER_FLAG_CANCELED == POINTER_FLAG_CANCELED
}

/// Observe only messages removed by the existing UI-thread WH_GETMESSAGE hook.
/// Internal native move/button loops consume Up/Escape without dispatching them
/// to the subclass. These are termination facts, never another click producer.
pub(crate) fn observe_native_detached_message(
    hwnd: u64,
    message: u32,
    wparam: usize,
    lparam: isize,
) {
    if !native_detached_message_interesting(message) {
        return;
    }
    native_detached_message(
        hwnd,
        None,
        message,
        wparam,
        lparam,
        NativeDetachedDispatch::Hook,
    );
    dispatch_native_detached_input();
}

fn native_detached_message_interesting(message: u32) -> bool {
    matches!(
        message,
        WM_LBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_LBUTTONUP
            | WM_NCLBUTTONDOWN
            | WM_NCLBUTTONDBLCLK
            | WM_NCLBUTTONUP
            | WM_MOUSEMOVE
            | WM_NCMOUSEMOVE
            | WM_NCPOINTERDOWN
            | WM_NCPOINTERUP
            | WM_NCPOINTERUPDATE
            | WM_SYSCOMMAND
            | WM_CANCELMODE
            | WM_KILLFOCUS
            | WM_POINTERCAPTURECHANGED
            | WM_POINTERDOWN
            | WM_POINTERUPDATE
            | WM_POINTERUP
            | WM_KEYDOWN
            | WM_SYSKEYDOWN
            | WM_CAPTURECHANGED
            | WM_EXITSIZEMOVE
    )
}

fn native_mouse_origin(message: u32) -> NativeMouseOrigin {
    if !matches!(
        message,
        WM_NCLBUTTONDOWN
            | WM_NCLBUTTONDBLCLK
            | WM_NCLBUTTONUP
            | WM_NCMOUSEMOVE
            | WM_MOUSEMOVE
            | WM_LBUTTONUP
    ) {
        return NativeMouseOrigin::Ordinary;
    }
    use windows::Win32::UI::Input::{
        GetCurrentInputMessageSource, IMDT_PEN, IMDT_TOUCH, INPUT_MESSAGE_SOURCE,
    };
    let mut source = INPUT_MESSAGE_SOURCE::default();
    if unsafe { GetCurrentInputMessageSource(&mut source) }.is_ok()
        && (source.deviceType == IMDT_TOUCH || source.deviceType == IMDT_PEN)
    {
        NativeMouseOrigin::PointerPromotion
    } else {
        NativeMouseOrigin::Ordinary
    }
}

/// Raw pointers own caption/resize/close. For buttons the OS instead selects
/// the action in its promoted mouse Down/DoubleClick call (Down observed in
/// touch.log). Button calls share the ordinary mouse owner; raw button calls
/// create no owner. App admission owns duplicate requests if start hits differ;
/// no raw-to-promoted correlation is needed (investigation §5.11).
fn native_detached_message_is_owned(
    message: u32,
    wparam: usize,
    origin: NativeMouseOrigin,
) -> bool {
    match (message, origin) {
        (WM_NCPOINTERDOWN, _) => !NativeNonClientPressTarget {
            hit: ((wparam >> 16) & 0xffff) as u32,
        }
        .is_button(),
        (WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK, NativeMouseOrigin::PointerPromotion) => {
            NativeNonClientPressTarget { hit: wparam as u32 }.is_button()
        }
        (_, NativeMouseOrigin::PointerPromotion) => false,
        (_, NativeMouseOrigin::Ordinary) => true,
    }
}

fn native_non_client_start(message: u32, wparam: usize) -> Option<(NativePointerSource, u32)> {
    match message {
        WM_NCPOINTERDOWN => Some((
            NativePointerSource::Pointer((wparam & 0xffff) as u64),
            ((wparam >> 16) & 0xffff) as u32,
        )),
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => Some((NativePointerSource::Mouse, wparam as u32)),
        _ => None,
    }
}

fn native_pointer_release(message: u32, wparam: usize) -> Option<NativePointerSource> {
    match message {
        WM_LBUTTONUP | WM_NCLBUTTONUP => Some(NativePointerSource::Mouse),
        WM_POINTERUP | WM_NCPOINTERUP => {
            Some(NativePointerSource::Pointer((wparam & 0xffff) as u64))
        }
        _ => None,
    }
}

fn native_detached_message(
    hwnd: u64,
    subclass_id: Option<usize>,
    message: u32,
    wparam: usize,
    lparam: isize,
    dispatch: NativeDetachedDispatch,
) {
    native_detached_message_with_origin(
        hwnd,
        subclass_id,
        message,
        wparam,
        lparam,
        dispatch,
        native_mouse_origin(message),
    );
}

fn native_detached_message_with_origin(
    hwnd: u64,
    subclass_id: Option<usize>,
    message: u32,
    wparam: usize,
    lparam: isize,
    dispatch: NativeDetachedDispatch,
    origin: NativeMouseOrigin,
) {
    // A subclass invocation keeps its captured origin through DefSubclassProc.
    // Only the hook has no call token and supplies the message-source hint.
    let origin = match dispatch {
        NativeDetachedDispatch::Subclass(call) => call.origin,
        NativeDetachedDispatch::Hook => origin,
    };
    #[cfg(feature = "dev-tools")]
    let _probe_trace = native_detached_probe::MessageTrace::begin(
        hwnd,
        message,
        Some((wparam, lparam)),
        if matches!(dispatch, NativeDetachedDispatch::Subclass(_)) {
            "dispatch"
        } else {
            "hook"
        },
        &format!("dispatch={dispatch:?} origin={origin:?}"),
    );
    if !native_detached_message_is_owned(message, wparam, origin) {
        return;
    }
    let pointer_cancelled = native_pointer_cancelled(message, wparam);
    let call = match dispatch {
        NativeDetachedDispatch::Subclass(call) => Some(call),
        NativeDetachedDispatch::Hook => None,
    };
    let non_client_start = call.and_then(|_| native_non_client_start(message, wparam));
    let Ok(mut guard) = state().lock() else {
        return;
    };
    let latest_target = if non_client_start.is_some() {
        guard
            .installed_hwnds
            .registration(hwnd)
            .and_then(|entry| entry.logical_registration)
            .and_then(|registration| {
                guard
                    .native_detached_targets
                    .iter()
                    .find(|target| target.registration == registration)
                    .cloned()
            })
    } else {
        None
    };
    let Some(entry) = guard.installed_hwnds.entries.iter_mut().find(|entry| {
        entry.hwnd_raw == hwnd && subclass_id.is_none_or(|id| entry.subclass_id() == id)
    }) else {
        return;
    };
    let mut kinds = Vec::new();
    let mut deliveries = Vec::new();
    let mut retired = Vec::new();
    let binding = &mut entry.native_detached;
    if non_client_start.is_some()
        && !matches!(
            binding,
            NativeDetachedInputBinding::Bound {
                gesture: NativeDetachedGesture::NonClient { .. },
                ..
            }
        )
    {
        if let Some(kind) = binding.cancel(NativeInputCancelReason::CancelMode)
            && let Some(delivery) = binding.delivery(hwnd, &entry.subclass_owner, kind)
        {
            deliveries.push(delivery);
        }
        if let (NativeDetachedInputBinding::Bound { target, .. }, Some(latest)) =
            (&mut *binding, latest_target)
        {
            retired.push(NativeDetachedInputEffect::RetireTarget(std::mem::replace(
                target, latest,
            )));
        }
    }
    let NativeDetachedInputBinding::Bound { target, gesture } = binding else {
        return;
    };

    // The admission above chooses raw pointers for non-buttons and the OS's
    // promoted mouse Down/DoubleClick for buttons. Each start uses its own hit;
    // raw/promoted requests are not correlated across differing start hits.
    if let Some((source, hit)) = non_client_start {
        if matches!(gesture, NativeDetachedGesture::NonClient { .. }) {
            return;
        }
        let phase = if hit == HTCLOSE {
            NativeNonClientPhase::CloseOwned
        } else if target.availability == NativeTargetAvailability::Blocked {
            NativeNonClientPhase::Cancelled(NativeInputCancelReason::ModalOwned)
        } else {
            NativeNonClientPhase::Pressed
        };
        *gesture = NativeDetachedGesture::NonClient {
            source,
            press_target: NativeNonClientPressTarget { hit },
            phase,
            scope: NativeNonClientScope::InNativeCall(
                call.expect("a start belongs to a subclass invocation"),
            ),
        };
    } else if let Some(released) = native_pointer_release(message, wparam) {
        match gesture {
            NativeDetachedGesture::ClientPressed { source, operation } if *source == released => {
                let operation = *operation;
                if pointer_cancelled {
                    *gesture = NativeDetachedGesture::Idle;
                    kinds.push(native_client_input(
                        operation,
                        NativeClientBoundary::Cancelled(NativeInputCancelReason::PointerCancelled),
                    ));
                } else {
                    // Physical Up only identifies the normal ReleaseCapture.
                    // The canonical RawInput append owns Released provenance.
                    *gesture = NativeDetachedGesture::ClientPhysicalReleased {
                        source: released,
                        operation,
                    };
                }
            }
            NativeDetachedGesture::NonClient {
                source,
                press_target,
                phase: phase @ (NativeNonClientPhase::Pressed | NativeNonClientPhase::Released),
                scope,
            } if *source == released && !press_target.is_button() => {
                if *scope == NativeNonClientScope::AwaitingRelease
                    && let Some(call) = call
                {
                    // The hook may already have seen this Up. Its actual dispatch
                    // claims the release call once; nested returns cannot replace it.
                    *scope = NativeNonClientScope::InReleaseCall(call);
                }
                if *phase == NativeNonClientPhase::Pressed {
                    *phase = if pointer_cancelled {
                        NativeNonClientPhase::Cancelled(NativeInputCancelReason::PointerCancelled)
                    } else {
                        NativeNonClientPhase::Released
                    };
                }
            }
            _ => {}
        }
    } else if message == WM_SYSCOMMAND {
        if let NativeDetachedGesture::NonClient {
            press_target,
            phase,
            scope,
            ..
        } = gesture
        {
            let command = wparam as u32 & 0xfff0;
            if command == SC_CLOSE && !press_target.is_button() {
                *phase = NativeNonClientPhase::CloseOwned;
            } else if call.is_some()
                && press_target.matches_button_command(command)
                && *phase == NativeNonClientPhase::Pressed
                && matches!(scope, NativeNonClientScope::InNativeCall(_))
            {
                // A matching system action is the native button loop's own
                // selection fact, including when it consumed Up internally.
                // Its focus/capture side effects cannot undo that selection.
                // Target blocking/retirement still cancels the binding itself.
                *phase = NativeNonClientPhase::ButtonActionCommitted(
                    if press_target.hit == HTMINBUTTON && command == SC_MINIMIZE {
                        NativeButtonAction::MinimizeOwned
                    } else {
                        NativeButtonAction::ActivateViewer
                    },
                );
            }
        }
    } else if message == WM_EXITSIZEMOVE {
        if let NativeDetachedGesture::NonClient {
            press_target,
            phase: phase @ (NativeNonClientPhase::Pressed | NativeNonClientPhase::Released),
            scope,
            ..
        } = gesture
            && press_target.is_move_or_resize()
        {
            // The OS modal loop can consume Up without forwarding it through
            // the subclass or PM_REMOVE hook. Its explicit end is conclusive.
            *phase = NativeNonClientPhase::Released;
            if *scope == NativeNonClientScope::AwaitingRelease
                && let Some(call) = call
            {
                *scope = NativeNonClientScope::InReleaseCall(call);
            }
        }
    } else {
        let pointer_owner_matches = match *gesture {
            NativeDetachedGesture::ClientPressed {
                source: NativePointerSource::Pointer(id),
                ..
            }
            | NativeDetachedGesture::NonClient {
                source: NativePointerSource::Pointer(id),
                ..
            } => id == (wparam & 0xffff) as u64,
            _ => false,
        };
        let cancellation = if message == WM_CANCELMODE {
            Some(NativeInputCancelReason::CancelMode)
        } else if message == WM_KILLFOCUS {
            Some(NativeInputCancelReason::FocusLost)
        } else if (message == WM_POINTERCAPTURECHANGED || pointer_cancelled)
            && pointer_owner_matches
            && !matches!(
                gesture,
                NativeDetachedGesture::NonClient {
                    phase: NativeNonClientPhase::Released,
                    ..
                }
            )
        {
            Some(NativeInputCancelReason::PointerCancelled)
        } else if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN) && wparam == 0x1b {
            Some(NativeInputCancelReason::Escape)
        } else if message == WM_CAPTURECHANGED
            && lparam as u64 != hwnd
            && !(lparam == 0
                && matches!(
                    gesture,
                    NativeDetachedGesture::NonClient {
                        source: NativePointerSource::Mouse,
                        press_target,
                        scope: NativeNonClientScope::InNativeCall(_),
                        ..
                    } if press_target.is_move_or_resize()
                ))
            && matches!(
                gesture,
                NativeDetachedGesture::ClientPressed {
                    source: NativePointerSource::Mouse,
                    ..
                } | NativeDetachedGesture::NonClient {
                    source: NativePointerSource::Mouse,
                    phase: NativeNonClientPhase::Pressed,
                    ..
                }
            )
        {
            Some(NativeInputCancelReason::CaptureLost)
        } else {
            None
        };
        if let Some(reason) = cancellation {
            match gesture {
                NativeDetachedGesture::NonClient {
                    press_target,
                    phase,
                    ..
                } if !press_target.is_button()
                    && matches!(
                        phase,
                        NativeNonClientPhase::Pressed | NativeNonClientPhase::Released
                    ) =>
                {
                    *phase = NativeNonClientPhase::Cancelled(reason)
                }
                NativeDetachedGesture::ClientPressed { operation, .. }
                | NativeDetachedGesture::ClientPhysicalReleased { operation, .. } => {
                    let operation = *operation;
                    *gesture = NativeDetachedGesture::Idle;
                    kinds.push(native_client_input(
                        operation,
                        NativeClientBoundary::Cancelled(reason),
                    ));
                }
                NativeDetachedGesture::NativeMediaTouch { phase, .. }
                    if *phase == NativeMediaTouchPhase::ActivateOnly =>
                {
                    *phase = NativeMediaTouchPhase::Cancelled(reason);
                    kinds.push(NativeDetachedInputEventKind::NativeMediaTouch(
                        NativeNonClientOutcome::Cancelled(reason),
                    ));
                }
                _ => {}
            }
        }
    }
    deliveries.extend(
        kinds
            .into_iter()
            .filter_map(|kind| binding.delivery(hwnd, &entry.subclass_owner, kind)),
    );
    guard.native_detached_effects.extend(
        deliveries
            .into_iter()
            .map(NativeDetachedInputEffect::Deliver),
    );
    guard.native_detached_effects.extend(retired);
}

fn finish_native_detached_dispatch(hwnd: u64, subclass_id: usize, call: NativeDetachedCall) {
    let message = call.message;
    #[cfg(feature = "dev-tools")]
    let _probe_trace = native_detached_probe::MessageTrace::begin(
        hwnd,
        message,
        None,
        "finish",
        &format!("returned_call={call:?}"),
    );
    if !native_detached_message_is_owned(message, call.wparam, call.origin) {
        return;
    }
    let Ok(mut guard) = state().lock() else {
        return;
    };
    let targets = guard.native_detached_targets.clone();
    let Some(entry) = guard
        .installed_hwnds
        .entries
        .iter_mut()
        .find(|entry| entry.hwnd_raw == hwnd && entry.subclass_id() == subclass_id)
    else {
        return;
    };
    let NativeDetachedInputBinding::Bound { gesture, .. } = &mut entry.native_detached else {
        return;
    };
    if let NativeDetachedGesture::NonClient {
        source,
        press_target,
        scope,
        phase,
        ..
    } = gesture
    {
        let native_call_returned = *scope == NativeNonClientScope::InNativeCall(call)
            && match source {
                NativePointerSource::Mouse => {
                    matches!(message, WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK)
                }
                NativePointerSource::Pointer(id) => {
                    message == WM_NCPOINTERDOWN && *id == (call.wparam & 0xffff) as u64
                }
            };
        if press_target.is_button() {
            // The OS button tracking call owns selection and cancellation.
            // Up/hit re-queries and focus/capture side effects are not evidence
            // of its choice. Only matching SC dispatched within this Down call
            // commits; the return of this same call is its only terminal seam.
            if !native_call_returned {
                return;
            }
            if *phase == NativeNonClientPhase::Pressed {
                *phase =
                    NativeNonClientPhase::Cancelled(NativeInputCancelReason::CaptionButtonOutside);
            }
        } else {
            if native_call_returned
                && *source == NativePointerSource::Mouse
                && press_target.is_move_or_resize()
                && *phase == NativeNonClientPhase::Pressed
            {
                // Mouse caption/resize Down/DoubleClick owns the synchronous native
                // operation until DefSubclassProc returns. No later Up is owed.
                *phase = NativeNonClientPhase::Released;
            }
            let awaited_release_returned = match *scope {
                NativeNonClientScope::InReleaseCall(owner) => owner == call,
                NativeNonClientScope::AwaitingRelease => matches!(
                    phase,
                    NativeNonClientPhase::Cancelled(_) | NativeNonClientPhase::CloseOwned
                ),
                NativeNonClientScope::InNativeCall(_) => false,
            };
            if !native_call_returned && !awaited_release_returned {
                return;
            }
            *scope = NativeNonClientScope::AwaitingRelease;
        }
    }
    let outcome = match *gesture {
        NativeDetachedGesture::NonClient {
            phase:
                NativeNonClientPhase::Released
                | NativeNonClientPhase::ButtonActionCommitted(NativeButtonAction::ActivateViewer),
            ..
        } => Some(NativeNonClientOutcome::Completed),
        NativeDetachedGesture::NonClient {
            phase: NativeNonClientPhase::ButtonActionCommitted(NativeButtonAction::MinimizeOwned),
            ..
        } => Some(NativeNonClientOutcome::MinimizeOwned),
        NativeDetachedGesture::NonClient {
            phase: NativeNonClientPhase::Cancelled(reason),
            ..
        } => Some(NativeNonClientOutcome::Cancelled(reason)),
        NativeDetachedGesture::NonClient {
            phase: NativeNonClientPhase::CloseOwned,
            ..
        } if matches!(
            message,
            WM_NCLBUTTONDOWN
                | WM_NCLBUTTONDBLCLK
                | WM_NCLBUTTONUP
                | WM_LBUTTONUP
                | WM_NCPOINTERDOWN
                | WM_NCPOINTERUP
                | WM_POINTERUP
        ) =>
        {
            Some(NativeNonClientOutcome::CloseOwned)
        }
        _ => None,
    };
    if let Some(outcome) = outcome {
        *gesture = NativeDetachedGesture::Idle;
        let delivery = entry.native_detached.delivery(
            hwnd,
            &entry.subclass_owner,
            NativeDetachedInputEventKind::NonClient(outcome),
        );
        let retired = if let NativeDetachedInputBinding::Bound { target, .. } =
            &mut entry.native_detached
            && let Some(latest) = targets
                .iter()
                .find(|latest| latest.registration == target.registration)
        {
            Some(NativeDetachedInputEffect::RetireTarget(std::mem::replace(
                target,
                latest.clone(),
            )))
        } else {
            None
        };
        if let Some(delivery) = delivery {
            guard
                .native_detached_effects
                .push(NativeDetachedInputEffect::Deliver(delivery));
        }
        guard.native_detached_effects.extend(retired);
    }
}

fn push_edge(hwnd_raw: u64, subclass_id: usize, raw: RawKeyEdge) {
    let Ok(mut guard) = state().lock() else {
        return;
    };
    if !guard.installed_hwnds.owns_subclass(hwnd_raw, subclass_id) {
        return;
    }
    let (edge, should_log_unregistered) = guard.enqueue_raw_edge(hwnd_raw, raw);
    drop(guard);
    if should_log_unregistered {
        crate::logger::log(format!(
            "key-input: edge from unregistered HWND routed to ROOT hwnd=0x{hwnd_raw:x}"
        ));
    }
    crate::key_debug::record_raw_edge(crate::key_debug::KeyDebugSource::MainWin32, edge);
}

fn key_state(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    // `GetKeyState`, not `GetAsyncKeyState`: this stamps the modifier flags on an
    // edge built from a message, so it must report the state that belonged to
    // that message rather than the state at drain time.
    physical_key_down_from(PhysicalKeySlot::new(vk.0.into(), false), || unsafe {
        GetKeyState(vk.0 as i32) < 0
    })
}

fn key_edge_from_message(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<RawKeyEdge> {
    let pressed = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
    if !pressed && !matches!(msg, WM_KEYUP | WM_SYSKEYUP) {
        return None;
    }
    // IME-owned presses must never reach scan-code shortcut matching. Keep
    // releases so a physical key held before composition can still be cleared.
    if pressed && wparam.0 as u32 == u32::from(VK_PROCESSKEY.0) {
        return None;
    }
    let raw = lparam.0 as u64;
    Some(RawKeyEdge {
        virtual_key: wparam.0 as u32,
        scan_code: ((raw >> 16) & 0xff) as u16,
        extended: (raw & (1 << 24)) != 0,
        pressed,
        repeat: (raw & (1 << 30)) != 0,
        ctrl: key_state(VK_CONTROL),
        shift: key_state(VK_SHIFT),
        alt: key_state(VK_MENU),
    })
}

unsafe extern "system" fn main_key_input_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _ref_data: usize,
) -> LRESULT {
    let hwnd_raw = hwnd.0 as u64;
    let trace_activation = matches!(msg, WM_ACTIVATE | WM_MOUSEACTIVATE)
        && crate::focus_debug::is_enabled()
        && state().lock().ok().is_some_and(|guard| {
            guard.installed_hwnds.owns_subclass(hwnd_raw, id)
                && guard.installed_hwnds.viewport_for_hwnd(hwnd_raw) == Some(egui::ViewportId::ROOT)
        });
    let native_interesting = native_detached_message_interesting(msg);
    let native_origin = native_mouse_origin(msg);
    let call = NativeDetachedCall::new(msg, wparam.0, native_origin);
    if native_interesting {
        native_detached_message_with_origin(
            hwnd_raw,
            Some(id),
            msg,
            wparam.0,
            lparam.0,
            NativeDetachedDispatch::Subclass(call),
            native_origin,
        );
        dispatch_native_detached_input();
    }
    if let Some(edge) = key_edge_from_message(msg, wparam, lparam) {
        push_edge(hwnd_raw, id, edge);
    } else if msg == WM_KILLFOCUS {
        if let Ok(mut guard) = state().lock()
            && guard.installed_hwnds.owns_subclass(hwnd_raw, id)
        {
            // A key-up can be delivered to another HWND after focus moves. Do
            // not let an Enter flavor remain latched in a later frame.
            let viewport = guard
                .installed_hwnds
                .viewport_for_hwnd(hwnd_raw)
                .unwrap_or(egui::ViewportId::ROOT);
            guard.return_keys.clear_viewport(viewport);
        }
    } else if msg == WM_NCDESTROY
        && let Ok(mut guard) = state().lock()
    {
        guard.unregister_subclass(hwnd_raw, id);
    }
    let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if trace_activation {
        crate::focus_debug::log_main_activation(hwnd_raw, msg, wparam.0, lparam.0, result.0);
    }
    if native_interesting || msg == WM_NCDESTROY {
        finish_native_detached_dispatch(hwnd_raw, id, call);
        dispatch_native_detached_input();
    }
    result
}

#[cfg(test)]
mod native_detached_tests {
    use super::*;
    use egui_winit::pointer_input_observer::{NormalizedPointerInput, PointerInputSource};
    use windows::Win32::UI::WindowsAndMessaging::{
        HTCAPTION, HTMAXBUTTON, HTMINBUTTON, SC_MAXIMIZE, WM_MOVING, WM_NCMOUSEMOVE,
        WM_NCPOINTERDOWN, WM_NCPOINTERUP, WM_SIZING,
    };

    struct Fixture {
        _ctx: egui::Context,
        target: NativeDetachedInputTarget,
        events: Arc<Mutex<Vec<NativeDetachedInputEvent>>>,
        hwnd: u64,
        subclass: usize,
    }

    impl Fixture {
        fn new(name: &str, hwnd: u64) -> Self {
            let ctx = egui::Context::default();
            ctx.set_embed_viewports(false);
            let viewport = egui::ViewportId::from_hash_of(name);
            ctx.show_viewport_deferred(viewport, Default::default(), |_, _| {});
            let registration = ctx.viewport_registration(viewport).unwrap();
            let events = Arc::new(Mutex::new(Vec::new()));
            let captured = Arc::clone(&events);
            let target = NativeDetachedInputTarget {
                registration,
                kind: NativeDetachedInputTargetKind::Parked,
                availability: NativeTargetAvailability::Enabled,
                sink: Arc::new(move |event| {
                    // Delivery must be outside the input state lock.
                    let _ = event.source.epoch.is_current();
                    captured.lock().unwrap().push(event);
                }),
            };
            let targets = {
                let guard = state().lock().unwrap();
                let mut targets = guard.native_detached_targets.clone();
                targets.push(target.clone());
                targets
            };
            // Exercise the real pre-native registration seam.
            set_native_detached_input_targets(targets);
            let subclass = {
                let mut guard = state().lock().unwrap();
                guard.register_hwnd(hwnd, viewport);
                guard.bind_native_detached_registration(hwnd, Some(registration));
                guard
                    .installed_hwnds
                    .registration(hwnd)
                    .unwrap()
                    .subclass_id()
            };
            Self {
                _ctx: ctx,
                target,
                events,
                hwnd,
                subclass,
            }
        }

        fn message(&self, message: u32, wparam: usize, lparam: isize) -> NativeDetachedCall {
            self.message_with_origin(message, wparam, lparam, NativeMouseOrigin::Ordinary)
        }

        fn message_with_origin(
            &self,
            message: u32,
            wparam: usize,
            lparam: isize,
            origin: NativeMouseOrigin,
        ) -> NativeDetachedCall {
            let call = test_native_call(self.hwnd, self.subclass, message, wparam, origin);
            native_detached_message_with_origin(
                self.hwnd,
                Some(self.subclass),
                message,
                wparam,
                lparam,
                NativeDetachedDispatch::Subclass(call),
                origin,
            );
            dispatch_native_detached_input();
            call
        }

        fn promoted_mouse(&self, message: u32) {
            self.message_with_origin(
                message,
                HTCAPTION as usize,
                0,
                NativeMouseOrigin::PointerPromotion,
            );
        }

        fn finish_promoted_call(&self, call: NativeDetachedCall) {
            assert_eq!(call.origin, NativeMouseOrigin::PointerPromotion);
            self.finish_call(call);
        }

        fn canonical(&self, input: NormalizedPointerInput) -> Option<egui::Id> {
            observe_normalized_pointer_input(self.target.registration, input)
        }

        fn take_client_inputs(&self) -> Vec<NativeClientInputBoundary> {
            self.take()
                .into_iter()
                .map(|kind| match kind {
                    NativeDetachedInputEventKind::ClientBoundary(input) => input,
                    other => panic!("client input unexpectedly produced {other:?}"),
                })
                .collect()
        }

        fn take_client(&self) -> Vec<NativeClientBoundary> {
            self.take_client_inputs()
                .into_iter()
                .map(|input| input.boundary)
                .collect()
        }

        fn finish(&self, message: u32) {
            if let Some(call) = test_take_native_call(self.hwnd, self.subclass, message) {
                self.finish_call(call);
            }
        }

        fn finish_call(&self, call: NativeDetachedCall) {
            TEST_NATIVE_CALLS.with(|calls| calls.borrow_mut().retain(|(_, _, held)| *held != call));
            finish_native_detached_dispatch(self.hwnd, self.subclass, call);
            dispatch_native_detached_input();
        }

        fn take(&self) -> Vec<NativeDetachedInputEventKind> {
            std::mem::take(&mut *self.events.lock().unwrap())
                .into_iter()
                .map(|event| event.kind)
                .collect()
        }

        fn media(&mut self) {
            self.target.kind = NativeDetachedInputTargetKind::ParkedLive;
            let targets = {
                let guard = state().lock().unwrap();
                guard
                    .native_detached_targets
                    .iter()
                    .map(|target| {
                        if target.registration == self.target.registration {
                            self.target.clone()
                        } else {
                            target.clone()
                        }
                    })
                    .collect()
            };
            set_native_detached_input_targets(targets);
        }
    }

    struct MediaTouchReceivers {
        _pump: crate::video::native_window::NativeWindowEventReceiver,
        render: crate::video::native_window::NativeWindowEventReceiver,
    }

    impl MediaTouchReceivers {
        fn drain(&self) -> Vec<crate::video::native_window::NativeVideoWindowEventEnvelope> {
            self.render.drain()
        }
    }

    fn media_touch_sink(
        f: &Fixture,
        source: crate::video::native_window::NativeVideoWindowSource,
        epoch: Arc<AtomicU64>,
    ) -> (
        crate::video::native_window::NativeVideoWindowEventSink,
        MediaTouchReceivers,
    ) {
        media_touch_sink_for_output(f, source, epoch, Arc::new(AtomicBool::new(false)))
    }

    fn media_touch_sink_for_output(
        f: &Fixture,
        source: crate::video::native_window::NativeVideoWindowSource,
        epoch: Arc<AtomicU64>,
        cancel: Arc<AtomicBool>,
    ) -> (
        crate::video::native_window::NativeVideoWindowEventSink,
        MediaTouchReceivers,
    ) {
        use crate::video::native_window::*;
        let fault = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump, pump_rx) = native_window_event_route(32, Arc::clone(&fault));
        pump.publish_native_input_epoch(41);
        let (render, render_rx) = native_window_event_route(32, fault);
        (
            NativeVideoWindowEventSink::new(41, 41, source, pump, render)
                .with_detached_activation_host(f.hwnd, epoch, cancel),
            MediaTouchReceivers {
                _pump: pump_rx,
                render: render_rx,
            },
        )
    }

    fn media_touch(
        sink: &crate::video::native_window::NativeVideoWindowEventSink,
        ownership: &mut crate::video::native_touch::NativeTouchOwnership,
        source: crate::video::native_window::NativeVideoWindowSource,
        id: u32,
        phase: crate::video::native_window::NativeVideoTouchPhase,
    ) {
        sink.owned_touch_for_test(
            ownership,
            crate::video::native_window::NativeVideoTouchEvent {
                source,
                pointer_id: id,
                x: if phase == crate::video::native_window::NativeVideoTouchPhase::Start {
                    100
                } else {
                    900
                },
                y: 400,
                phase,
                suppress_widget_primary: false,
            },
        );
    }

    #[test]
    fn realmachine55_native_canvas_touch_captures_parked_owner_at_start_and_preserves_next_input() {
        use crate::video::native_touch::NativeTouchOwnership;
        use crate::video::native_window::{
            NativeVideoTouchPhase as Phase, NativeVideoWindowSource as Source,
        };
        let _serial = lock_test_input();
        let mut f = Fixture::new("rm55-media-touch-start-owner", 0x7560);
        let (sink, raw) = media_touch_sink(&f, Source::Presenter, Arc::new(AtomicU64::new(1)));
        let mut ownership = NativeTouchOwnership::default();
        media_touch(&sink, &mut ownership, Source::Presenter, 7, Phase::Start);
        f.media();
        media_touch(&sink, &mut ownership, Source::Presenter, 7, Phase::Move);
        media_touch(&sink, &mut ownership, Source::Presenter, 7, Phase::End);
        assert!(
            f.take().is_empty(),
            "a later park cannot relabel an active contact"
        );
        assert_eq!(
            raw.drain().len(),
            3,
            "the original regular stream keeps its normal commands"
        );
        for phase in [Phase::Start, Phase::Move, Phase::End, Phase::End] {
            media_touch(&sink, &mut ownership, Source::Presenter, 8, phase);
        }
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Completed
            )]
        );
        assert!(
            raw.drain().is_empty(),
            "only the parked canvas stream is consumed"
        );
    }

    #[test]
    fn realmachine55_native_canvas_touch_multi_contact_stays_cancelled_until_all_native_ends() {
        use crate::video::native_touch::NativeTouchOwnership;
        use crate::video::native_window::{
            NativeVideoTouchPhase as Phase, NativeVideoWindowSource as Source,
        };
        let _serial = lock_test_input();
        let mut f = Fixture::new("rm55-media-touch-multi", 0x7561);
        f.media();
        let epoch = Arc::new(AtomicU64::new(1));
        let (canvas, raw_canvas) = media_touch_sink(&f, Source::Presenter, Arc::clone(&epoch));
        let (hud, raw_hud) = media_touch_sink(&f, Source::Hud, epoch);
        let mut canvas_owner = NativeTouchOwnership::default();
        let mut hud_owner = NativeTouchOwnership::default();
        media_touch(
            &canvas,
            &mut canvas_owner,
            Source::Presenter,
            7,
            Phase::Start,
        );
        media_touch(&hud, &mut hud_owner, Source::Hud, 8, Phase::Start);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Cancelled(NativeInputCancelReason::PointerCancelled)
            )]
        );
        media_touch(&canvas, &mut canvas_owner, Source::Presenter, 7, Phase::End);
        for phase in [Phase::Start, Phase::End] {
            media_touch(&canvas, &mut canvas_owner, Source::Presenter, 9, phase);
        }
        media_touch(&hud, &mut hud_owner, Source::Hud, 8, Phase::End);
        assert!(
            f.take().is_empty(),
            "remaining HUD contact prevents a third finger from reviving activation"
        );
        assert_eq!(
            raw_hud.drain().len(),
            2,
            "existing HUD owner still receives its stream"
        );
        assert!(raw_canvas.drain().is_empty());
        for phase in [Phase::Start, Phase::End] {
            media_touch(&canvas, &mut canvas_owner, Source::Presenter, 10, phase);
        }
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn realmachine55_native_canvas_touch_modal_and_os_cancel_do_not_revive_on_late_end() {
        use crate::video::native_touch::NativeTouchOwnership;
        use crate::video::native_window::{
            NativeVideoTouchPhase as Phase, NativeVideoWindowSource as Source,
        };
        let _serial = lock_test_input();
        let mut f = Fixture::new("rm55-media-touch-cancel", 0x7562);
        f.media();
        let (sink, _) = media_touch_sink(&f, Source::Presenter, Arc::new(AtomicU64::new(1)));
        let mut ownership = NativeTouchOwnership::default();
        for reason in [
            NativeInputCancelReason::ModalOwned,
            NativeInputCancelReason::CancelMode,
            NativeInputCancelReason::CaptureLost,
            NativeInputCancelReason::FocusLost,
            NativeInputCancelReason::Escape,
        ] {
            media_touch(&sink, &mut ownership, Source::Presenter, 7, Phase::Start);
            if reason == NativeInputCancelReason::ModalOwned {
                let mut blocked = f.target.clone();
                blocked.availability = NativeTargetAvailability::Blocked;
                set_native_detached_input_targets(vec![blocked]);
                set_native_detached_input_targets(vec![f.target.clone()]);
            } else {
                ownership.cancel_detached_activation(reason);
            }
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NativeMediaTouch(
                    NativeNonClientOutcome::Cancelled(reason)
                )]
            );
            media_touch(&sink, &mut ownership, Source::Presenter, 7, Phase::End);
            assert!(f.take().is_empty());
        }
        for phase in [Phase::Start, Phase::End] {
            media_touch(&sink, &mut ownership, Source::Presenter, 8, phase);
        }
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn realmachine55_native_canvas_touch_source_swap_and_native_drop_preserve_fresh_contact() {
        use crate::video::native_touch::NativeTouchOwnership;
        use crate::video::native_window::{
            NativeVideoTouchPhase as Phase, NativeVideoWindowSource as Source,
        };
        let _serial = lock_test_input();
        let mut f = Fixture::new("rm55-media-touch-source", 0x7563);
        f.media();
        let epoch = Arc::new(AtomicU64::new(1));
        let (sink, _) = media_touch_sink(&f, Source::Presenter, Arc::clone(&epoch));
        let mut ownership = NativeTouchOwnership::default();
        media_touch(&sink, &mut ownership, Source::Presenter, 7, Phase::Start);
        epoch.store(2, Ordering::Release);
        media_touch(&sink, &mut ownership, Source::Presenter, 7, Phase::End);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Cancelled(NativeInputCancelReason::RetiredRegistration)
            )]
        );
        media_touch(&sink, &mut ownership, Source::Presenter, 8, Phase::Start);
        ownership.clear();
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Cancelled(NativeInputCancelReason::PointerCancelled)
            )]
        );
        for phase in [Phase::Start, Phase::End] {
            media_touch(&sink, &mut ownership, Source::Presenter, 9, phase);
        }
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn realmachine55_native_canvas_touch_retired_allocation_cannot_finish_reused_host_or_sibling() {
        use crate::video::native_touch::NativeTouchOwnership;
        use crate::video::native_window::{
            NativeVideoTouchPhase as Phase, NativeVideoWindowSource as Source,
        };
        let _serial = lock_test_input();
        let mut f = Fixture::new("rm55-media-touch-retired", 0x7564);
        let mut sibling = Fixture::new("rm55-media-touch-retired-sibling", 0x7565);
        f.media();
        sibling.media();
        let (sink, _) = media_touch_sink(&f, Source::Presenter, Arc::new(AtomicU64::new(1)));
        let (other, _) = media_touch_sink(&sibling, Source::Presenter, Arc::new(AtomicU64::new(1)));
        let mut old = NativeTouchOwnership::default();
        let mut fresh = NativeTouchOwnership::default();
        let mut other_owner = NativeTouchOwnership::default();
        media_touch(&sink, &mut old, Source::Presenter, 7, Phase::Start);
        media_touch(&other, &mut other_owner, Source::Presenter, 7, Phase::Start);
        retire_native_detached_input_target(f.target.registration);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Cancelled(NativeInputCancelReason::RetiredRegistration)
            )]
        );
        state()
            .lock()
            .unwrap()
            .unregister_subclass(f.hwnd, f.subclass);
        dispatch_native_detached_input();
        let _replacement = register_test_native_input_allocation(f.target.registration, f.hwnd);
        set_native_detached_input_targets(vec![f.target.clone(), sibling.target.clone()]);
        let (replacement_sink, _) =
            media_touch_sink(&f, Source::Presenter, Arc::new(AtomicU64::new(1)));
        media_touch(
            &replacement_sink,
            &mut fresh,
            Source::Presenter,
            8,
            Phase::Start,
        );
        media_touch(&sink, &mut old, Source::Presenter, 7, Phase::End);
        for phase in [Phase::Start, Phase::End] {
            media_touch(&sink, &mut old, Source::Presenter, 9, phase);
        }
        assert!(f.take().is_empty());
        assert!(sibling.take().is_empty());
        media_touch(
            &replacement_sink,
            &mut fresh,
            Source::Presenter,
            8,
            Phase::End,
        );
        media_touch(&other, &mut other_owner, Source::Presenter, 7, Phase::End);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Completed
            )]
        );
        assert_eq!(
            sibling.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn realmachine55_native_canvas_touch_uses_published_child_epoch_and_preserves_fresh_child() {
        use crate::video::native_touch::NativeTouchOwnership;
        use crate::video::native_window::{
            NativeVideoTouchPhase as Phase, NativeVideoWindowSource as Source,
        };
        let _serial = lock_test_input();
        let mut f = Fixture::new("rm55-media-touch-child-epoch", 0x7566);
        let mut sibling = Fixture::new("rm55-media-touch-child-epoch-sibling", 0x7567);
        f.media();
        sibling.media();
        let source = Arc::new(AtomicU64::new(1));
        let (old_sink, _) = media_touch_sink(&f, Source::Presenter, Arc::clone(&source));
        let (other, _) = media_touch_sink(&sibling, Source::Presenter, Arc::new(AtomicU64::new(1)));
        let new_sink = old_sink.replacement_input_epoch_for_test(42);
        let mut old = NativeTouchOwnership::default();
        let mut new = NativeTouchOwnership::default();
        let mut other_owner = NativeTouchOwnership::default();
        for phase in [Phase::Start, Phase::End] {
            media_touch(&new_sink, &mut new, Source::Presenter, 1, phase);
        }
        assert!(
            f.take().is_empty(),
            "a candidate child cannot activate before its pump publish"
        );
        media_touch(&old_sink, &mut old, Source::Presenter, 2, Phase::Start);
        media_touch(&other, &mut other_owner, Source::Presenter, 2, Phase::Start);
        old_sink.publish_input_epoch_for_test(42);
        for phase in [Phase::Start, Phase::End] {
            media_touch(&old_sink, &mut old, Source::Presenter, 3, phase);
        }
        assert!(
            f.take().is_empty(),
            "retired child cannot claim a new native contact"
        );
        media_touch(&new_sink, &mut new, Source::Presenter, 4, Phase::Start);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Cancelled(NativeInputCancelReason::RetiredRegistration)
            )]
        );
        media_touch(&old_sink, &mut old, Source::Presenter, 2, Phase::End);
        assert!(
            f.take().is_empty(),
            "old child tail cannot finish the new child's operation"
        );
        media_touch(&new_sink, &mut new, Source::Presenter, 4, Phase::End);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Completed
            )]
        );
        assert!(sibling.take().is_empty());
        media_touch(&other, &mut other_owner, Source::Presenter, 2, Phase::End);
        assert_eq!(
            sibling.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Completed
            )]
        );
        media_touch(&new_sink, &mut new, Source::Presenter, 5, Phase::Start);
        new_sink.publish_input_epoch_for_test(0);
        media_touch(&new_sink, &mut new, Source::Presenter, 5, Phase::End);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Cancelled(NativeInputCancelReason::RetiredRegistration)
            )]
        );
    }

    #[test]
    fn realmachine55_native_canvas_touch_output_retirement_rejects_old_ingress_and_preserves_fresh_output()
     {
        use crate::video::native_touch::NativeTouchOwnership;
        use crate::video::native_window::{
            NativeVideoTouchPhase as Phase, NativeVideoWindowSource as Source,
        };
        let _serial = lock_test_input();
        let mut f = Fixture::new("rm55-media-touch-output-retired", 0x7568);
        let mut sibling = Fixture::new("rm55-media-touch-output-retired-sibling", 0x7569);
        f.media();
        sibling.media();
        let cancelled = Arc::new(AtomicBool::new(false));
        let (old_sink, _) = media_touch_sink_for_output(
            &f,
            Source::Presenter,
            Arc::new(AtomicU64::new(1)),
            Arc::clone(&cancelled),
        );
        let (fresh_sink, _) = media_touch_sink(&f, Source::Presenter, Arc::new(AtomicU64::new(2)));
        let (other, _) = media_touch_sink(&sibling, Source::Presenter, Arc::new(AtomicU64::new(1)));
        let mut old = NativeTouchOwnership::default();
        let mut fresh = NativeTouchOwnership::default();
        let mut other_owner = NativeTouchOwnership::default();
        media_touch(&old_sink, &mut old, Source::Presenter, 1, Phase::Start);
        media_touch(&other, &mut other_owner, Source::Presenter, 1, Phase::Start);
        cancelled.store(true, Ordering::Release);
        for phase in [Phase::Start, Phase::End] {
            media_touch(&old_sink, &mut old, Source::Presenter, 2, phase);
        }
        assert!(
            f.take().is_empty(),
            "output cancellation is authoritative before the next pump tick"
        );
        media_touch(&old_sink, &mut old, Source::Presenter, 1, Phase::End);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Cancelled(NativeInputCancelReason::RetiredRegistration)
            )]
        );
        media_touch(&fresh_sink, &mut fresh, Source::Presenter, 3, Phase::Start);
        media_touch(&old_sink, &mut old, Source::Presenter, 1, Phase::End);
        assert!(
            f.take().is_empty(),
            "the retired output's held End cannot finish its successor"
        );
        media_touch(&fresh_sink, &mut fresh, Source::Presenter, 3, Phase::End);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Completed
            )]
        );
        assert!(sibling.take().is_empty());
        media_touch(&other, &mut other_owner, Source::Presenter, 1, Phase::End);
        assert_eq!(
            sibling.take(),
            vec![NativeDetachedInputEventKind::NativeMediaTouch(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn realmachine55_caption_native_return_finishes_without_forwarded_up() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-caption-return", 0x7550);
        for start in [WM_NCLBUTTONDOWN, WM_NCLBUTTONDBLCLK] {
            f.message(start, HTCAPTION as usize, 0);
            // DefSubclassProc's move loop can consume Up itself, then release
            // capture before returning. Neither is an external cancellation.
            observe_native_detached_message(f.hwnd, WM_CAPTURECHANGED, 0, 0);
            f.finish(WM_CAPTURECHANGED);
            assert!(f.take().is_empty(), "the outer native call owns completion");
            f.finish(start);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Completed
                )]
            );
            let operation = f.canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse));
            assert!(
                operation.is_some(),
                "caption completion must release the client owner"
            );
            f.canonical(NormalizedPointerInput::Released(PointerInputSource::Mouse));
            f.take();
        }
    }

    #[test]
    fn realmachine55_caption_exit_size_move_is_terminal_without_up() {
        use windows::Win32::UI::WindowsAndMessaging::WM_EXITSIZEMOVE;
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-caption-exit", 0x7551);
        f.message(WM_NCPOINTERDOWN, (HTCAPTION as usize) << 16 | 7, 0);
        f.finish(WM_NCPOINTERDOWN);
        assert!(
            f.take().is_empty(),
            "raw pointer Down may return before its operation"
        );
        f.message(WM_EXITSIZEMOVE, 0, 0);
        f.finish(WM_EXITSIZEMOVE);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
        f.message(WM_NCPOINTERUP, 7, 0);
        f.finish(WM_NCPOINTERUP);
        assert!(
            f.take().is_empty(),
            "late Up cannot create a second activation"
        );
    }

    #[test]
    fn realmachine55_caption_modal_drag_completes_at_native_return() {
        use windows::Win32::UI::WindowsAndMessaging::WM_EXITSIZEMOVE;
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-caption-drag", 0x7552);
        f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        let mut rect = windows::Win32::Foundation::RECT {
            left: 19,
            top: 10,
            right: 419,
            bottom: 310,
        };
        f.message(WM_MOVING, 0, (&mut rect as *mut _) as isize);
        observe_native_detached_message(f.hwnd, WM_CAPTURECHANGED, 0, 0);
        f.message(WM_EXITSIZEMOVE, 0, 0);
        f.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn realmachine55_raw_caption_drag_completes_on_exit_without_up_and_is_not_replayed() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-raw-caption-drag", 0x7555);
        let sibling = Fixture::new("rm55-raw-caption-drag-sibling", 0x7556);
        let down = (HTCAPTION as usize) << 16 | 7;
        for moving in [WM_MOVING, WM_SIZING] {
            f.message(WM_NCPOINTERDOWN, down, 0);
            sibling.message(WM_NCPOINTERDOWN, down, 0);
            f.finish(WM_NCPOINTERDOWN);
            assert!(f.take().is_empty());
            let mut rect = windows::Win32::Foundation::RECT {
                left: -800,
                top: -700,
                right: 1000,
                bottom: 900,
            };
            f.message(moving, 0, (&mut rect as *mut _) as isize);
            f.message(WM_EXITSIZEMOVE, 0, 0);
            f.finish(WM_EXITSIZEMOVE);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Completed
                )],
                "native drag completion retains its original allocation owner"
            );
            assert!(sibling.take().is_empty());
            f.message(WM_NCPOINTERUP, 7, 0);
            f.finish(WM_NCPOINTERUP);
            f.finish(WM_EXITSIZEMOVE);
            assert!(
                f.take().is_empty(),
                "late native boundaries cannot replay completion"
            );
            sibling.message(WM_NCPOINTERUP, 7, 0);
            sibling.finish(WM_NCPOINTERDOWN);
            assert_eq!(
                sibling.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Completed
                )]
            );
        }
    }

    #[test]
    fn realmachine55_caption_drag_retains_actual_native_cancellation() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-caption-drag-cancel", 0x7557);
        for (message, wparam, lparam, reason) in [
            (
                WM_CAPTURECHANGED,
                0,
                0x777,
                NativeInputCancelReason::CaptureLost,
            ),
            (WM_CANCELMODE, 0, 0, NativeInputCancelReason::CancelMode),
            (WM_KILLFOCUS, 0, 0, NativeInputCancelReason::FocusLost),
            (WM_KEYDOWN, 0x1b, 0, NativeInputCancelReason::Escape),
        ] {
            f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
            let mut rect = windows::Win32::Foundation::RECT {
                left: -400,
                top: -300,
                right: 1200,
                bottom: 1000,
            };
            f.message(WM_MOVING, 0, (&mut rect as *mut _) as isize);
            f.message(message, wparam, lparam);
            f.finish(message);
            f.finish(WM_NCLBUTTONDOWN);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Cancelled(reason)
                )]
            );
            f.message(WM_NCLBUTTONUP, HTCAPTION as usize, 0);
            f.finish(WM_NCLBUTTONUP);
            assert!(f.take().is_empty());
        }
    }

    #[test]
    fn realmachine55_resize_native_return_and_raw_exit_complete_once() {
        use windows::Win32::UI::WindowsAndMessaging::HTLEFT;
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-native-resize", 0x7558);
        for start in [WM_NCLBUTTONDOWN, WM_NCPOINTERDOWN] {
            let hit = if start == WM_NCPOINTERDOWN {
                (HTLEFT as usize) << 16 | 7
            } else {
                HTLEFT as usize
            };
            f.message(start, hit, 0);
            let mut rect = windows::Win32::Foundation::RECT {
                left: -400,
                top: 10,
                right: 410,
                bottom: 310,
            };
            f.message(WM_SIZING, 0, (&mut rect as *mut _) as isize);
            if start == WM_NCPOINTERDOWN {
                f.finish(start);
                assert!(f.take().is_empty());
                f.message(WM_EXITSIZEMOVE, 0, 0);
                f.finish(WM_EXITSIZEMOVE);
            } else {
                observe_native_detached_message(f.hwnd, WM_CAPTURECHANGED, 0, 0);
                f.finish(start);
            }
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Completed
                )]
            );
            f.message(WM_NCPOINTERUP, 7, 0);
            f.finish(WM_NCPOINTERUP);
            f.finish(WM_EXITSIZEMOVE);
            assert!(f.take().is_empty());
        }
    }

    #[test]
    fn native_detached_modal_loop_up_finishes_once_without_client_producer() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-nc-click", 0x701);
        f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        observe_native_detached_message(f.hwnd, WM_LBUTTONUP, 0, 0);
        f.message(WM_CAPTURECHANGED, 0, 0);
        f.finish(WM_CAPTURECHANGED);
        assert!(
            f.take().is_empty(),
            "nested ReleaseCapture is not the end of DefWindowProc"
        );
        f.finish(WM_NCLBUTTONDOWN);
        f.message(WM_NCLBUTTONUP, 0, 0);
        f.finish(WM_NCLBUTTONUP);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn native_detached_cancel_ends_at_native_return_and_does_not_resume_on_late_up() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-nc-cancel", 0x702);
        for (message, wparam, lparam, reason) in [
            (
                WM_CAPTURECHANGED,
                0,
                0,
                NativeInputCancelReason::CaptureLost,
            ),
            (
                WM_CAPTURECHANGED,
                0,
                0x777,
                NativeInputCancelReason::CaptureLost,
            ),
            (WM_CANCELMODE, 0, 0, NativeInputCancelReason::CancelMode),
            (WM_KEYDOWN, 0x1b, 0, NativeInputCancelReason::Escape),
        ] {
            // A button with no OS command cancels at its Down return; the
            // remaining caption cancellation cases keep their original reason.
            let hit = if message == WM_CAPTURECHANGED && lparam == 0 {
                HTMAXBUTTON
            } else {
                HTCAPTION
            };
            let reason = if hit == HTMAXBUTTON {
                NativeInputCancelReason::CaptionButtonOutside
            } else {
                reason
            };
            f.message(WM_NCLBUTTONDOWN, hit as usize, 0);
            observe_native_detached_message(f.hwnd, message, wparam, lparam);
            f.finish(message);
            assert!(f.take().is_empty());
            f.finish(WM_NCLBUTTONDOWN);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Cancelled(reason)
                )]
            );
            f.message(WM_NCLBUTTONUP, 0, 0);
            f.finish(WM_NCLBUTTONUP);
            assert!(f.take().is_empty());
        }
    }

    #[test]
    fn native_detached_drag_maximize_and_close_have_one_owner() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-nc-operations", 0x703);
        f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        let mut rect = windows::Win32::Foundation::RECT {
            left: 10,
            top: 10,
            right: 410,
            bottom: 310,
        };
        f.message(WM_MOVING, 0, (&mut rect as *mut _) as isize);
        rect.left += 9;
        rect.right += 9;
        f.message(WM_MOVING, 0, (&mut rect as *mut _) as isize);
        observe_native_detached_message(f.hwnd, WM_LBUTTONUP, 0, 0);
        f.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );

        f.message(WM_NCLBUTTONDBLCLK, HTCAPTION as usize, 0);
        f.message(WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
        f.finish(WM_SYSCOMMAND);
        f.finish(WM_NCLBUTTONDBLCLK);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )],
            "caption double-click completes at its native return"
        );
        f.message(WM_NCLBUTTONUP, 0, 0);
        f.finish(WM_NCLBUTTONUP);
        assert!(f.take().is_empty(), "late Up cannot activate twice");

        f.message(WM_NCLBUTTONDOWN, HTCLOSE as usize, 0);
        f.message(WM_SYSCOMMAND, SC_CLOSE as usize, 0);
        f.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::CloseOwned
            )]
        );
    }

    fn screen_point(x: i16, y: i16) -> isize {
        (u32::from(x as u16) | (u32::from(y as u16) << 16)) as isize
    }

    #[test]
    fn realmachine58_review_promoted_button_doubleclick_maximize_completes_once() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm58-review-dbl-max", 0x8158);
        let raw_down = f.message(WM_NCPOINTERDOWN, (HTMAXBUTTON as usize) << 16 | 2, 0);
        f.finish_call(raw_down);
        assert!(f.take().is_empty());
        let raw_up = f.message(WM_NCPOINTERUP, (HTMAXBUTTON as usize) << 16 | 2, 0);
        f.finish_call(raw_up);
        assert!(f.take().is_empty());
        let double = f.message_with_origin(
            WM_NCLBUTTONDBLCLK,
            HTMAXBUTTON as usize,
            0,
            NativeMouseOrigin::PointerPromotion,
        );
        let sc = f.message(WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
        f.finish_call(sc);
        assert!(
            f.take().is_empty(),
            "SC return cannot end the owning double-click call"
        );
        f.finish_promoted_call(double);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
        f.finish_promoted_call(double);
        assert!(f.take().is_empty(), "one call can complete only once");
    }

    #[test]
    fn realmachine58_review_promoted_button_doubleclick_minimize_keeps_os_owner() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm58-review-dbl-min", 0x8159);
        let raw_down = f.message(WM_NCPOINTERDOWN, (HTMINBUTTON as usize) << 16 | 3, 0);
        f.finish_call(raw_down);
        let raw_up = f.message(WM_NCPOINTERUP, (HTMINBUTTON as usize) << 16 | 3, 0);
        f.finish_call(raw_up);
        assert!(f.take().is_empty());
        let double = f.message_with_origin(
            WM_NCLBUTTONDBLCLK,
            HTMINBUTTON as usize,
            0,
            NativeMouseOrigin::PointerPromotion,
        );
        let sc = f.message(WM_SYSCOMMAND, SC_MINIMIZE as usize | 2, 0);
        f.message(WM_KILLFOCUS, 0, 0);
        f.message(WM_CAPTURECHANGED, 0, 0);
        f.finish_call(sc);
        assert!(f.take().is_empty());
        f.finish_promoted_call(double);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::MinimizeOwned
            )]
        );
    }

    #[test]
    fn realmachine58_minimize_button_keeps_os_action_without_activation() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm58-minimize", 0x8058);
        for origin in [
            NativeMouseOrigin::Ordinary,
            NativeMouseOrigin::PointerPromotion,
        ] {
            let down = f.message_with_origin(WM_NCLBUTTONDOWN, HTMINBUTTON as usize, 0, origin);
            let sc = f.message(WM_SYSCOMMAND, SC_MINIMIZE as usize | 2, 0);
            f.message(WM_KILLFOCUS, 0, 0);
            f.message(WM_CAPTURECHANGED, 0, 0);
            f.finish_call(sc);
            assert!(
                f.take().is_empty(),
                "the selected command is not the owning return"
            );
            f.finish_call(down);
            let events = f.take();
            assert_eq!(events.len(), 1);
            let NativeDetachedInputEventKind::NonClient(outcome) = events[0] else {
                panic!("non-client outcome required");
            };
            assert_eq!(outcome, NativeNonClientOutcome::MinimizeOwned);
        }
    }

    #[test]
    fn realmachine57_touch_button_observed_maximize_restore_sequence() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-touch-observed", 0x7957);
        for command in [SC_MAXIMIZE, SC_RESTORE] {
            let pointer = (HTMAXBUTTON as usize) << 16 | 2;
            let down = f.message(WM_NCPOINTERDOWN, pointer, 0);
            f.finish_call(down);
            assert!(
                f.take().is_empty(),
                "raw Down does not own OS button selection"
            );
            let up = f.message(WM_NCPOINTERUP, pointer, 0);
            f.finish_call(up);
            assert!(
                f.take().is_empty(),
                "raw Up does not produce a button outcome"
            );
            let promoted = f.message_with_origin(
                WM_NCLBUTTONDOWN,
                HTMAXBUTTON as usize,
                0,
                NativeMouseOrigin::PointerPromotion,
            );
            f.message(WM_CAPTURECHANGED, 0, 0);
            let sc = f.message(WM_SYSCOMMAND, command as usize, 0);
            f.finish_call(sc);
            assert!(
                f.take().is_empty(),
                "SC return is not the owning Down return"
            );
            f.finish_promoted_call(promoted);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Completed
                )]
            );
            let tail = f.message_with_origin(
                WM_NCLBUTTONUP,
                HTMAXBUTTON as usize,
                0,
                NativeMouseOrigin::PointerPromotion,
            );
            f.finish_promoted_call(tail);
            assert!(f.take().is_empty(), "promotion yields one outcome only");
        }
    }

    #[test]
    fn realmachine57_touch_button_promoted_call_is_the_only_button_owner() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-touch-owner", 0x7958);
        for (hit, command) in [
            (HTMAXBUTTON, SC_MAXIMIZE),
            (HTMINBUTTON, SC_MINIMIZE),
            (HTHELP, SC_CONTEXTHELP),
        ] {
            // There is deliberately no raw-to-mouse correlation or pending.
            let down = f.message_with_origin(
                WM_NCLBUTTONDOWN,
                hit as usize,
                0,
                NativeMouseOrigin::PointerPromotion,
            );
            let nested = f.message_with_origin(
                WM_NCLBUTTONDOWN,
                hit as usize,
                0,
                NativeMouseOrigin::PointerPromotion,
            );
            f.finish_promoted_call(nested);
            assert!(
                f.take().is_empty(),
                "a nested Down cannot end the owning call"
            );
            let sc = f.message(WM_SYSCOMMAND, command as usize, 0);
            f.finish_call(sc);
            assert!(f.take().is_empty());
            f.finish_promoted_call(down);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    if command == SC_MINIMIZE {
                        NativeNonClientOutcome::MinimizeOwned
                    } else {
                        NativeNonClientOutcome::Completed
                    }
                )]
            );
        }
    }

    #[test]
    fn realmachine57_touch_button_without_promotion_or_without_command() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-touch-no-selection", 0x7959);
        let down = f.message(WM_NCPOINTERDOWN, (HTMAXBUTTON as usize) << 16 | 2, 0);
        f.finish_call(down);
        let up = f.message(WM_NCPOINTERUP, (HTCAPTION as usize) << 16 | 2, 0);
        f.finish_call(up);
        assert!(
            f.take().is_empty(),
            "no promotion means no button gesture or outcome"
        );
        let down = f.message_with_origin(
            WM_NCLBUTTONDOWN,
            HTMAXBUTTON as usize,
            0,
            NativeMouseOrigin::PointerPromotion,
        );
        f.message(WM_CAPTURECHANGED, 0, 0);
        f.finish_promoted_call(down);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Cancelled(NativeInputCancelReason::CaptionButtonOutside)
            )]
        );
    }

    #[test]
    fn realmachine57_touch_raw_button_leaves_client_operation_unchanged() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-touch-client-owner", 0x7961);
        let operation = f
            .canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse))
            .unwrap();
        assert_eq!(
            f.take_client_inputs(),
            vec![NativeClientInputBoundary {
                operation,
                boundary: NativeClientBoundary::Pressed
            }]
        );
        for hit in [HTMINBUTTON, HTMAXBUTTON, HTHELP] {
            let raw = f.message(WM_NCPOINTERDOWN, (hit as usize) << 16 | 9, 0);
            f.finish_call(raw);
            let up = f.message(WM_NCPOINTERUP, (hit as usize) << 16 | 9, 0);
            f.finish_call(up);
            assert!(
                f.take().is_empty(),
                "a raw button must not cancel or replace the client owner"
            );
        }
        // Released appends the operation boundary; only Pressed returns the
        // RawInput correlation marker. Inspect the actual delivered owner.
        let _ = f.canonical(NormalizedPointerInput::Released(PointerInputSource::Mouse));
        assert_eq!(
            f.take_client_inputs(),
            vec![NativeClientInputBoundary {
                operation,
                boundary: NativeClientBoundary::Released
            }]
        );
    }

    #[test]
    fn realmachine57_touch_caption_and_close_keep_raw_owner_without_second_outcome() {
        use windows::Win32::UI::WindowsAndMessaging::SC_MOVE;
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-touch-non-button", 0x7960);
        for (hit, command, expected) in [
            (HTCAPTION, SC_MOVE | 2, NativeNonClientOutcome::Completed),
            (HTCLOSE, SC_CLOSE, NativeNonClientOutcome::CloseOwned),
        ] {
            let raw_down = f.message(WM_NCPOINTERDOWN, (hit as usize) << 16 | 5, 0);
            f.finish_call(raw_down);
            if hit == HTCAPTION {
                assert!(f.take().is_empty());
            } else {
                assert_eq!(
                    f.take(),
                    vec![NativeDetachedInputEventKind::NonClient(expected)]
                );
            }
            let raw_up = f.message(WM_NCPOINTERUP, (hit as usize) << 16 | 5, 0);
            f.finish_call(raw_up);
            if hit == HTCAPTION {
                assert_eq!(
                    f.take(),
                    vec![NativeDetachedInputEventKind::NonClient(expected)]
                );
            } else {
                assert!(f.take().is_empty());
            }
            let mouse_down = f.message_with_origin(
                WM_NCLBUTTONDOWN,
                hit as usize,
                0,
                NativeMouseOrigin::PointerPromotion,
            );
            let sc = f.message(WM_SYSCOMMAND, command as usize, 0);
            f.finish_call(sc);
            f.finish_promoted_call(mouse_down);
            assert!(
                f.take().is_empty(),
                "caption/close promotion cannot produce another outcome"
            );
        }
    }

    #[test]
    fn realmachine57_reentrant_pointer_down_returns_only_its_own_call() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-nested-pointer", 0x7857);
        let outer = f.message(WM_NCPOINTERDOWN, (HTCAPTION as usize) << 16 | 7, 0);
        let nested = f.message(WM_NCPOINTERDOWN, (HTLEFT as usize) << 16 | 8, 0);
        f.finish_call(nested);
        assert!(
            f.take().is_empty(),
            "contact 8 did not start contact 7's operation"
        );
        let up = f.message(WM_NCPOINTERUP, 7, 0);
        f.finish_call(up);
        assert!(f.take().is_empty());
        f.finish_call(outer);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn realmachine57_reentrant_mouse_down_returns_only_its_own_call() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-nested-mouse", 0x7858);
        let outer = f.message(WM_NCLBUTTONDOWN, HTMAXBUTTON as usize, 0);
        let nested = f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        f.finish_call(nested);
        assert!(
            f.take().is_empty(),
            "a nested Down cannot return the outer Down"
        );
        f.message(WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
        f.finish(WM_SYSCOMMAND);
        f.finish_call(outer);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn realmachine57_reentrant_caption_and_resize_return_only_their_own_call() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-nested-caption", 0x7859);
        for hit in [HTCAPTION, HTLEFT] {
            let outer = f.message(WM_NCLBUTTONDOWN, hit as usize, 0);
            let nested = f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
            f.finish_call(nested);
            assert!(
                f.take().is_empty(),
                "caption/resize belongs to the outer call too"
            );
            f.finish_call(outer);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Completed
                )]
            );
        }
    }

    #[test]
    fn realmachine57_reentrant_pointer_release_returns_only_its_own_call() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-nested-up", 0x7860);
        for hook_first in [false, true] {
            for nested_id in [7, 8] {
                let down = f.message(WM_NCPOINTERDOWN, (HTCAPTION as usize) << 16 | 7, 0);
                f.finish_call(down);
                assert!(f.take().is_empty());
                if hook_first {
                    observe_native_detached_message(f.hwnd, WM_NCPOINTERUP, 7, 0);
                }
                let own_up = f.message(WM_NCPOINTERUP, 7, 0);
                let nested_up = f.message(WM_NCPOINTERUP, nested_id, 0);
                f.finish_call(nested_up);
                assert!(
                    f.take().is_empty(),
                    "even the same contact cannot return another call"
                );
                f.finish_call(own_up);
                assert_eq!(
                    f.take(),
                    vec![NativeDetachedInputEventKind::NonClient(
                        NativeNonClientOutcome::Completed
                    )]
                );
            }
        }
    }

    #[test]
    fn realmachine57_reentrant_exit_size_move_returns_only_its_own_call() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-nested-exit", 0x7861);
        let down = f.message(WM_NCPOINTERDOWN, (HTCAPTION as usize) << 16 | 7, 0);
        f.finish_call(down);
        assert!(f.take().is_empty());
        observe_native_detached_message(f.hwnd, WM_EXITSIZEMOVE, 0, 0);
        let own_exit = f.message(WM_EXITSIZEMOVE, 0, 0);
        let nested_exit = f.message(WM_EXITSIZEMOVE, 0, 0);
        f.finish_call(nested_exit);
        assert!(f.take().is_empty());
        f.finish_call(own_exit);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn realmachine57_caption_button_os_command_survives_misleading_release_hit() {
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::*;
        use windows::core::w;
        static QUERIES: AtomicU64 = AtomicU64::new(0);
        static HIT: AtomicU64 = AtomicU64::new(0);
        unsafe extern "system" fn fake_hit_test(
            hwnd: HWND,
            msg: u32,
            wp: WPARAM,
            lp: LPARAM,
        ) -> LRESULT {
            if msg == WM_NCHITTEST {
                QUERIES.fetch_add(1, Ordering::Relaxed);
                LRESULT(HIT.load(Ordering::Relaxed) as isize)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
            }
        }
        struct QueryWindow(HWND);
        impl Drop for QueryWindow {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0).unwrap();
                }
            }
        }
        let _serial = lock_test_input();
        let module = unsafe { GetModuleHandleW(None) }.unwrap();
        static CLASS: OnceLock<()> = OnceLock::new();
        CLASS.get_or_init(|| {
            let class = WNDCLASSW {
                lpfnWndProc: Some(fake_hit_test),
                hInstance: module.into(),
                lpszClassName: w!("mIV.Test.CaptionButton.Query"),
                ..Default::default()
            };
            assert_ne!(unsafe { RegisterClassW(&class) }, 0);
        });
        // A message-only HWND implements the misleading OS query, with no
        // display, focus, native interaction loop or synthetic desktop input.
        let window = QueryWindow(
            unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("mIV.Test.CaptionButton.Query"),
                    w!(""),
                    WINDOW_STYLE::default(),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    Some(module.into()),
                    None,
                )
            }
            .unwrap(),
        );
        let f = Fixture::new("rm57-real-button-order", window.0.0 as u64);
        for (release_hit, command) in [(HTCAPTION, SC_MAXIMIZE), (HTMINBUTTON, SC_RESTORE)] {
            HIT.store(u64::from(release_hit), Ordering::Relaxed);
            assert_eq!(
                unsafe { SendMessageW(window.0, WM_NCHITTEST, None, Some(LPARAM(0))) }.0,
                release_hit as isize,
                "the fake is installed at the real OS query boundary"
            );
            QUERIES.store(0, Ordering::Relaxed);
            f.message(
                WM_NCLBUTTONDOWN,
                HTMAXBUTTON as usize,
                screen_point(852, 145),
            );
            observe_native_detached_message(f.hwnd, WM_LBUTTONUP, 0, screen_point(714, -16));
            f.message(WM_CAPTURECHANGED, 0, 0);
            f.message(WM_SYSCOMMAND, command as usize, 0);
            f.finish(WM_SYSCOMMAND);
            assert!(f.take().is_empty());
            f.finish(WM_NCLBUTTONDOWN);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Completed
                )]
            );
            assert_eq!(
                QUERIES.load(Ordering::Relaxed),
                0,
                "button tracking must never query release hit"
            );
        }
    }

    #[test]
    fn realmachine57_caption_button_no_command_ends_at_down_return() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-no-command", 0x7758);
        for hit in [HTMAXBUTTON, HTMINBUTTON, HTHELP] {
            f.message(WM_NCLBUTTONDOWN, hit as usize, 0);
            observe_native_detached_message(f.hwnd, WM_LBUTTONUP, 0, screen_point(714, -16));
            f.message(WM_CAPTURECHANGED, 0, 0);
            f.finish(WM_LBUTTONUP);
            assert!(f.take().is_empty());
            f.finish(WM_NCLBUTTONDOWN);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Cancelled(
                        NativeInputCancelReason::CaptionButtonOutside
                    )
                )]
            );
            f.message(WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
            f.finish(WM_SYSCOMMAND);
            f.finish(WM_NCLBUTTONDOWN);
            assert!(
                f.take().is_empty(),
                "a late command cannot revive the returned call"
            );
        }
    }

    #[test]
    fn realmachine55_caption_button_native_command_finishes_at_outer_return_without_up() {
        use windows::Win32::UI::WindowsAndMessaging::{SC_MINIMIZE, SC_RESTORE};
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-button-native-command", 0x7570);
        for (hit, command) in [
            (HTMAXBUTTON, SC_MAXIMIZE),
            (HTMAXBUTTON, SC_RESTORE),
            (HTMINBUTTON, SC_MINIMIZE),
            (HTMINBUTTON, SC_RESTORE),
            (HTHELP, SC_CONTEXTHELP),
        ] {
            f.message(WM_NCLBUTTONDOWN, hit as usize, 0);
            f.message(WM_SYSCOMMAND, command as usize | 2, 0);
            f.finish(WM_SYSCOMMAND);
            assert!(
                f.take().is_empty(),
                "the outer native call still owns the action"
            );
            f.finish(WM_NCLBUTTONDOWN);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    if command == SC_MINIMIZE {
                        NativeNonClientOutcome::MinimizeOwned
                    } else {
                        NativeNonClientOutcome::Completed
                    }
                )]
            );
            f.message(WM_NCLBUTTONUP, hit as usize, 0);
            f.finish(WM_NCLBUTTONUP);
            assert!(
                f.take().is_empty(),
                "late Up cannot produce another activation"
            );
        }
    }

    #[test]
    fn realmachine55_caption_button_committed_minimize_keeps_its_native_focus_side_effect() {
        use windows::Win32::UI::WindowsAndMessaging::SC_MINIMIZE;
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-button-minimize-focus", 0x7571);
        f.message(WM_NCLBUTTONDOWN, HTMINBUTTON as usize, 0);
        observe_native_detached_message(f.hwnd, WM_NCLBUTTONUP, HTMINBUTTON as usize, 0);
        f.message(WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
        f.message(WM_KILLFOCUS, 0, 0);
        f.finish(WM_KILLFOCUS);
        f.finish(WM_SYSCOMMAND);
        assert!(
            f.take().is_empty(),
            "minimize has not returned to its Down caller"
        );
        f.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::MinimizeOwned
            )]
        );
    }

    #[test]
    fn realmachine57_caption_button_native_side_effects_do_not_override_os_choice() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-button-native-cancel", 0x7572);
        for (message, wparam, lparam) in [
            (WM_CANCELMODE, 0, 0),
            (WM_KEYDOWN, 0x1b, 0),
            (WM_KILLFOCUS, 0, 0),
            (WM_CAPTURECHANGED, 0, 0x777),
        ] {
            f.message(WM_NCLBUTTONDOWN, HTMAXBUTTON as usize, 0);
            f.message(message, wparam, lparam);
            observe_native_detached_message(f.hwnd, WM_NCLBUTTONUP, HTMAXBUTTON as usize, 0);
            f.message(WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
            f.finish(WM_SYSCOMMAND);
            f.finish(WM_NCLBUTTONDOWN);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Completed
                )]
            );
        }
    }

    #[test]
    fn realmachine57_caption_button_raw_calls_cannot_commit_without_promotion() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm57-raw-button-no-owner", 0x7574);
        let pointer = (HTMINBUTTON as usize) << 16 | 7;
        let down = f.message(WM_NCPOINTERDOWN, pointer, 0);
        let up = f.message(WM_NCPOINTERUP, pointer, 0);
        f.message(WM_POINTERCAPTURECHANGED, 7, 0);
        let sc = f.message(WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
        f.message(WM_KILLFOCUS, 0, 0);
        f.message(WM_CAPTURECHANGED, 0, 0);
        f.finish_call(sc);
        f.finish_call(up);
        f.finish_call(down);
        assert!(
            f.take().is_empty(),
            "raw button messages never own or commit a button gesture"
        );
    }

    #[test]
    fn realmachine55_caption_button_unmatched_or_queued_command_is_not_execution_proof() {
        use windows::Win32::UI::WindowsAndMessaging::SC_MINIMIZE;
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-button-nonexecution", 0x7575);
        for command in [Some(SC_MINIMIZE), Some(SC_CLOSE), None] {
            f.message(WM_NCLBUTTONDOWN, HTMAXBUTTON as usize, 0);
            observe_native_detached_message(f.hwnd, WM_NCLBUTTONUP, HTMAXBUTTON as usize, 0);
            if let Some(command) = command {
                f.message(WM_SYSCOMMAND, command as usize, 0);
            } else {
                observe_native_detached_message(f.hwnd, WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
            }
            f.message(WM_KILLFOCUS, 0, 0);
            f.finish(WM_NCLBUTTONDOWN);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Cancelled(
                        NativeInputCancelReason::CaptionButtonOutside
                    )
                )]
            );
        }
    }

    #[test]
    fn realmachine55_caption_button_commit_does_not_override_modal_or_retirement() {
        let _serial = lock_test_input();
        let f = Fixture::new("rm55-button-modal-retirement", 0x7576);
        let sibling = Fixture::new("rm55-button-modal-retirement-sibling", 0x7577);
        for reason in [
            NativeInputCancelReason::ModalOwned,
            NativeInputCancelReason::RetiredRegistration,
        ] {
            set_native_detached_input_targets(vec![f.target.clone(), sibling.target.clone()]);
            f.message(WM_NCLBUTTONDOWN, HTMAXBUTTON as usize, 0);
            sibling.message(WM_NCLBUTTONDOWN, HTMAXBUTTON as usize, 0);
            f.message(WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
            if reason == NativeInputCancelReason::ModalOwned {
                let mut blocked = f.target.clone();
                blocked.availability = NativeTargetAvailability::Blocked;
                set_native_detached_input_targets(vec![blocked, sibling.target.clone()]);
            } else {
                retire_native_detached_input_target(f.target.registration);
            }
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Cancelled(reason)
                )]
            );
            f.finish(WM_NCLBUTTONDOWN);
            f.message(WM_NCLBUTTONUP, HTMAXBUTTON as usize, 0);
            f.finish(WM_NCLBUTTONUP);
            assert!(f.take().is_empty());
            assert!(sibling.take().is_empty());
            sibling.message(WM_NCLBUTTONUP, HTMAXBUTTON as usize, 0);
            sibling.message(WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
            sibling.finish(WM_NCLBUTTONDOWN);
            assert_eq!(
                sibling.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Completed
                )]
            );
        }
    }

    #[test]
    fn native_detached_caption_button_outside_release_cancels_without_rect_change() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-button-outside", 0x720);
        let sibling = Fixture::new("native-button-outside-sibling", 0x721);
        for hit in [HTMAXBUTTON, HTMINBUTTON] {
            let point = screen_point(-120, 30);
            sibling.message(WM_NCLBUTTONDOWN, hit as usize, point);
            f.message(WM_NCLBUTTONDOWN, hit as usize, point);
            // PM_REMOVE sees the Up inside DefSubclassProc's native button
            // loop. No WM_MOVING/SIZING or rectangle change occurs.
            observe_native_detached_message(f.hwnd, WM_NCLBUTTONUP, HTCAPTION as usize, point);
            f.finish(WM_NCLBUTTONDOWN);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Cancelled(
                        NativeInputCancelReason::CaptionButtonOutside
                    )
                )],
                "without an OS selection command the button must not resume"
            );
            assert!(sibling.take().is_empty());
            sibling.message(WM_NCLBUTTONUP, hit as usize, point);
            sibling.message(
                WM_SYSCOMMAND,
                if hit == HTMINBUTTON {
                    SC_MINIMIZE
                } else {
                    SC_MAXIMIZE
                } as usize,
                0,
            );
            sibling.finish(WM_NCLBUTTONDOWN);
            assert_eq!(
                sibling.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    if hit == HTMINBUTTON {
                        NativeNonClientOutcome::MinimizeOwned
                    } else {
                        NativeNonClientOutcome::Completed
                    }
                )]
            );
        }
    }

    #[test]
    fn native_detached_caption_button_out_and_back_completes_with_os_command() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-button-out-back", 0x722);
        let point = screen_point(300, 25);
        f.message(WM_NCLBUTTONDOWN, HTMAXBUTTON as usize, point);
        observe_native_detached_message(f.hwnd, WM_NCMOUSEMOVE, HTCAPTION as usize, point);
        observe_native_detached_message(f.hwnd, WM_NCMOUSEMOVE, HTMAXBUTTON as usize, point);
        observe_native_detached_message(f.hwnd, WM_NCLBUTTONUP, HTMAXBUTTON as usize, point);
        f.message(WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
        f.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
        f.message(WM_NCLBUTTONUP, HTMAXBUTTON as usize, point);
        f.finish(WM_NCLBUTTONUP);
        assert!(
            f.take().is_empty(),
            "late Up cannot complete the same operation twice"
        );
        f.message(WM_NCLBUTTONDOWN, HTMAXBUTTON as usize, point);
        f.promoted_mouse(WM_NCMOUSEMOVE);
        observe_native_detached_message(
            f.hwnd,
            WM_NCMOUSEMOVE,
            HTMAXBUTTON as usize,
            screen_point(308, 25),
        );
        observe_native_detached_message(f.hwnd, WM_NCLBUTTONUP, HTMAXBUTTON as usize, point);
        f.message(WM_SYSCOMMAND, SC_MAXIMIZE as usize, 0);
        f.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )],
            "the next ordinary button click remains available"
        );
    }

    #[test]
    fn native_detached_caption_button_far_motion_completes_with_os_command() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-button-far-motion", 0x723);
        f.message(
            WM_NCLBUTTONDOWN,
            HTMINBUTTON as usize,
            screen_point(300, 25),
        );
        observe_native_detached_message(
            f.hwnd,
            WM_NCMOUSEMOVE,
            HTMINBUTTON as usize,
            screen_point(309, 25),
        );
        observe_native_detached_message(
            f.hwnd,
            WM_NCLBUTTONUP,
            HTMINBUTTON as usize,
            screen_point(300, 25),
        );
        f.message(WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
        f.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::MinimizeOwned
            )]
        );
    }

    #[test]
    fn native_detached_raw_caption_button_leaves_other_pointer_owner_unchanged() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-pointer-button-pass-through", 0x724);
        for hit in [HTMAXBUTTON, HTMINBUTTON, HTHELP] {
            let owner = f.message(WM_NCPOINTERDOWN, (HTCAPTION as usize) << 16 | 7, 0);
            let raw_button = f.message(WM_NCPOINTERDOWN, (hit as usize) << 16 | 8, 0);
            f.finish_call(raw_button);
            let other_up = f.message(WM_NCPOINTERUP, (hit as usize) << 16 | 8, 0);
            f.finish_call(other_up);
            assert!(
                f.take().is_empty(),
                "raw button calls cannot end another pointer's owner"
            );
            // Caption may end over a button. Up's hit must not select ownership.
            let own_up = f.message(WM_NCPOINTERUP, (hit as usize) << 16 | 7, 0);
            f.finish_call(own_up);
            assert!(
                f.take().is_empty(),
                "the original Down call still owns the return"
            );
            f.finish_call(owner);
            assert_eq!(
                f.take(),
                vec![NativeDetachedInputEventKind::NonClient(
                    NativeNonClientOutcome::Completed
                )]
            );
        }
    }

    #[test]
    fn native_detached_raw_nc_pointer_finishes_without_mouse_promotion_and_ignores_other_ids() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-raw-pointer", 0x708);
        let sibling = Fixture::new("native-raw-pointer-sibling", 0x709);
        let down = (HTCAPTION as usize) << 16 | 7;
        f.message(WM_NCPOINTERDOWN, down, 0);
        sibling.message(WM_NCPOINTERDOWN, down, 0);
        // A nested promoted mouse operation cannot finish the raw pointer call.
        f.promoted_mouse(WM_NCLBUTTONDOWN);
        f.finish(WM_NCLBUTTONDOWN);
        f.finish(WM_NCPOINTERDOWN);
        f.message(WM_POINTERCAPTURECHANGED, 8, 0);
        f.message(WM_NCPOINTERUP, 8, 0);
        f.finish(WM_NCPOINTERUP);
        assert!(f.take().is_empty());
        f.message(WM_NCPOINTERUP, 7, 0);
        f.finish(WM_NCPOINTERUP);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
        assert!(
            sibling.take().is_empty(),
            "the same pointer number in another HWND is not this owner"
        );
        sibling.message(WM_POINTERUP, 7, 0);
        sibling.finish(WM_NCPOINTERDOWN);
        assert_eq!(
            sibling.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
        // Late promotion is not a second action, even after the raw owner ended.
        f.promoted_mouse(WM_NCLBUTTONDOWN);
        f.finish(WM_NCLBUTTONDOWN);
        f.promoted_mouse(WM_NCLBUTTONUP);
        f.finish(WM_NCLBUTTONUP);
        assert!(f.take().is_empty());
    }

    #[test]
    fn native_detached_cancelled_raw_pointer_cannot_restart_from_promoted_mouse() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-raw-pointer-cancel", 0x70a);
        f.message(WM_NCPOINTERDOWN, (HTCAPTION as usize) << 16 | 4, 0);
        f.message(WM_POINTERCAPTURECHANGED, 4, 0);
        f.finish(WM_POINTERCAPTURECHANGED);
        assert!(f.take().is_empty());
        f.finish(WM_NCPOINTERDOWN);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Cancelled(NativeInputCancelReason::PointerCancelled)
            )]
        );
        f.promoted_mouse(WM_NCLBUTTONDOWN);
        f.finish(WM_NCLBUTTONDOWN);
        f.message(WM_NCPOINTERUP, 4, 0);
        f.finish(WM_NCPOINTERUP);
        f.promoted_mouse(WM_NCLBUTTONUP);
        f.finish(WM_NCLBUTTONUP);
        assert!(f.take().is_empty());
        f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        observe_native_detached_message(f.hwnd, WM_LBUTTONUP, 0, 0);
        f.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn native_detached_raw_client_pointer_boundaries_own_normal_capture_release() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-raw-client-boundaries", 0x70b);
        let _ = f.canonical(NormalizedPointerInput::Pressed(PointerInputSource::Touch(
            3,
        )));
        f.message(WM_POINTERDOWN, 3, 0);
        f.message(WM_LBUTTONDOWN, 0, 0);
        f.message(WM_POINTERCAPTURECHANGED, 9, 0); // sibling contact
        f.message(WM_POINTERUP, 3, 0);
        f.message(WM_POINTERCAPTURECHANGED, 3, 0); // normal raw Up release
        f.finish(WM_POINTERUP);
        f.message(WM_LBUTTONUP, 0, 0);
        f.finish(WM_LBUTTONUP);
        let _ = f.canonical(NormalizedPointerInput::Released(PointerInputSource::Touch(
            3,
        )));
        assert_eq!(
            f.take_client(),
            vec![
                NativeClientBoundary::Pressed,
                NativeClientBoundary::Released,
            ]
        );
        let _ = f.canonical(NormalizedPointerInput::Pressed(PointerInputSource::Touch(
            3,
        )));
        f.message(WM_POINTERDOWN, 3, 0);
        f.message(WM_POINTERCAPTURECHANGED, 3, 0);
        f.message(WM_POINTERUP, 3, 0);
        let _ = f.canonical(NormalizedPointerInput::Cancelled(
            PointerInputSource::Touch(3),
        ));
        assert_eq!(
            f.take_client(),
            vec![
                NativeClientBoundary::Pressed,
                NativeClientBoundary::Cancelled(NativeInputCancelReason::PointerCancelled),
            ]
        );
    }

    #[test]
    fn native_detached_client_boundaries_distinguish_normal_release_from_capture_loss() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-client-boundaries", 0x704);
        observe_native_detached_message(f.hwnd, WM_LBUTTONDOWN, 0, 0);
        f.message(WM_LBUTTONDOWN, 0, 0);
        assert!(
            f.take_client().is_empty(),
            "raw native Down is never client proof"
        );
        let _ = f.canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse));
        observe_native_detached_message(f.hwnd, WM_LBUTTONUP, 0, 0);
        // winit releases capture before queuing its normalized MouseInput Up.
        f.message(WM_CAPTURECHANGED, 0, 0);
        f.message(WM_LBUTTONUP, 0, 0);
        f.finish(WM_LBUTTONUP);
        assert_eq!(
            f.take_client(),
            vec![NativeClientBoundary::Pressed],
            "raw Up has not emitted a canonical Released proof"
        );
        let _ = f.canonical(NormalizedPointerInput::Released(PointerInputSource::Mouse));
        let _ = f.canonical(NormalizedPointerInput::Released(PointerInputSource::Mouse));
        assert_eq!(f.take_client(), vec![NativeClientBoundary::Released,]);
        let _ = f.canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse));
        f.message(WM_LBUTTONDOWN, 0, 0);
        f.message(WM_CAPTURECHANGED, 0, 0);
        f.message(WM_LBUTTONUP, 0, 0);
        f.finish(WM_LBUTTONUP);
        let _ = f.canonical(NormalizedPointerInput::Released(PointerInputSource::Mouse));
        assert_eq!(
            f.take_client(),
            vec![
                NativeClientBoundary::Pressed,
                NativeClientBoundary::Cancelled(NativeInputCancelReason::CaptureLost),
            ]
        );
    }

    #[test]
    fn native_detached_old_active_input_cannot_gain_proof_after_target_is_parked() {
        let _serial = lock_test_input();
        let f = Fixture::new("canonical-parked-owner", 0x70c);
        let sibling = Fixture::new("canonical-parked-sibling", 0x70d);
        set_native_detached_input_targets(vec![sibling.target.clone()]);
        let _ = sibling.canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse));
        // The backend appends this batch while the owner is Active/unregistered.
        f.message(WM_LBUTTONDOWN, 0, 0);
        assert!(
            f.canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse))
                .is_none()
        );
        f.message(WM_LBUTTONUP, 0, 0);
        let _ = f.canonical(NormalizedPointerInput::Released(PointerInputSource::Mouse));
        assert!(f.take_client().is_empty());
        // RootEnter parks it before its callback consumes that existing batch.
        set_native_detached_input_targets(vec![f.target.clone(), sibling.target.clone()]);
        let _ = f.canonical(NormalizedPointerInput::Released(PointerInputSource::Mouse));
        assert!(
            f.take_client().is_empty(),
            "a new target never replays or adopts old input"
        );
        assert!(
            f.canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse))
                .is_some()
        );
        let _ = f.canonical(NormalizedPointerInput::Released(PointerInputSource::Mouse));
        assert_eq!(
            f.take_client(),
            vec![
                NativeClientBoundary::Pressed,
                NativeClientBoundary::Released,
            ]
        );
        let _ = sibling.canonical(NormalizedPointerInput::Released(PointerInputSource::Mouse));
        assert_eq!(
            sibling.take_client(),
            vec![
                NativeClientBoundary::Pressed,
                NativeClientBoundary::Released,
            ]
        );
    }

    #[test]
    fn native_detached_canonical_touch_supports_u64_ids_and_cancels_before_late_release() {
        let _serial = lock_test_input();
        let f = Fixture::new("canonical-touch-owner", 0x70e);
        let source = PointerInputSource::Touch(1u64 << 40);
        let _ = f.canonical(NormalizedPointerInput::Pressed(source));
        let _ = f.canonical(NormalizedPointerInput::Cancelled(source));
        let _ = f.canonical(NormalizedPointerInput::Released(source));
        assert_eq!(
            f.take_client(),
            vec![
                NativeClientBoundary::Pressed,
                NativeClientBoundary::Cancelled(NativeInputCancelReason::PointerCancelled),
            ]
        );
    }

    #[test]
    fn native_detached_canonical_marker_owns_release_cancel_and_blocked_start() {
        let _serial = lock_test_input();
        let f = Fixture::new("canonical-marker-owner", 0x70f);
        let source = PointerInputSource::Mouse;
        let first = f
            .canonical(NormalizedPointerInput::Pressed(source))
            .unwrap();
        f.message(WM_LBUTTONUP, 0, 0);
        f.message(WM_CAPTURECHANGED, 0, 0);
        assert!(
            f.canonical(NormalizedPointerInput::Released(source))
                .is_none()
        );
        assert_eq!(
            f.take_client_inputs(),
            vec![
                NativeClientInputBoundary {
                    operation: first,
                    boundary: NativeClientBoundary::Pressed
                },
                NativeClientInputBoundary {
                    operation: first,
                    boundary: NativeClientBoundary::Released
                },
            ]
        );

        let second = f
            .canonical(NormalizedPointerInput::Pressed(source))
            .unwrap();
        assert_ne!(first, second);
        f.message(WM_CAPTURECHANGED, 0, 0);
        assert!(
            f.canonical(NormalizedPointerInput::Released(source))
                .is_none()
        );
        assert_eq!(
            f.take_client_inputs(),
            vec![
                NativeClientInputBoundary {
                    operation: second,
                    boundary: NativeClientBoundary::Pressed
                },
                NativeClientInputBoundary {
                    operation: second,
                    boundary: NativeClientBoundary::Cancelled(NativeInputCancelReason::CaptureLost)
                },
            ]
        );

        let mut blocked = f.target.clone();
        blocked.availability = NativeTargetAvailability::Blocked;
        set_native_detached_input_targets(vec![blocked]);
        let third = f
            .canonical(NormalizedPointerInput::Pressed(source))
            .unwrap();
        assert_ne!(second, third);
        set_native_detached_input_targets(vec![f.target.clone()]);
        assert!(
            f.canonical(NormalizedPointerInput::Released(source))
                .is_none()
        );
        assert_eq!(
            f.take_client_inputs(),
            vec![
                NativeClientInputBoundary {
                    operation: third,
                    boundary: NativeClientBoundary::Pressed
                },
                NativeClientInputBoundary {
                    operation: third,
                    boundary: NativeClientBoundary::Cancelled(NativeInputCancelReason::ModalOwned)
                },
            ],
            "unblocking cannot revive a press which began while modal"
        );
    }

    #[test]
    fn native_detached_non_client_takeover_cancels_old_client_operation_in_its_scope() {
        let _serial = lock_test_input();
        let f = Fixture::new("canonical-native-takeover", 0x710);
        let operation = f
            .canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse))
            .unwrap();
        let next_events = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&next_events);
        let mut updated = f.target.clone();
        updated.sink = Arc::new(move |event| captured.lock().unwrap().push(event));
        set_native_detached_input_targets(vec![updated]);
        f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        observe_native_detached_message(f.hwnd, WM_LBUTTONUP, 0, 0);
        f.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            f.take_client_inputs(),
            vec![
                NativeClientInputBoundary {
                    operation,
                    boundary: NativeClientBoundary::Pressed
                },
                NativeClientInputBoundary {
                    operation,
                    boundary: NativeClientBoundary::Cancelled(NativeInputCancelReason::CancelMode)
                },
            ]
        );
        let events = next_events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            NativeDetachedInputEventKind::NonClient(NativeNonClientOutcome::Completed)
        );
    }

    #[test]
    fn native_detached_sink_update_keeps_press_context_and_removal_is_terminal() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-sink-owner", 0x707);
        f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        let new_events = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&new_events);
        let mut updated = f.target.clone();
        updated.sink = Arc::new(move |event| captured.lock().unwrap().push(event));
        set_native_detached_input_targets(vec![updated]);
        observe_native_detached_message(f.hwnd, WM_LBUTTONUP, 0, 0);
        f.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
        assert!(new_events.lock().unwrap().is_empty());
        f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        set_native_detached_input_targets(Vec::new());
        f.message(WM_NCLBUTTONUP, 0, 0);
        f.finish(WM_NCLBUTTONDOWN);
        let events = new_events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            NativeDetachedInputEventKind::NonClient(NativeNonClientOutcome::Cancelled(
                NativeInputCancelReason::RetiredRegistration
            ))
        );
    }

    #[test]
    fn native_detached_held_sink_update_keeps_owner_and_drops_unused_capture_outside_lock() {
        struct DropProbe(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for DropProbe {
            fn drop(&mut self) {
                self.0.store(state().try_lock().is_ok(), Ordering::Relaxed);
            }
        }
        let _serial = lock_test_input();
        let f = Fixture::new("held-sink-update", 0x716);
        let source = PointerInputSource::Mouse;
        let first = f
            .canonical(NormalizedPointerInput::Pressed(source))
            .unwrap();
        let dropped_outside = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let retained = Arc::new(DropProbe(Arc::clone(&dropped_outside)));
        let weak = Arc::downgrade(&retained);
        let captured = Arc::clone(&retained);
        let mut unused = f.target.clone();
        unused.sink = Arc::new(move |_| {
            let _ = &captured;
        });
        drop(retained);
        set_native_detached_input_targets(vec![unused]);
        assert!(
            weak.upgrade().is_some(),
            "the latest sink remains available to the next operation"
        );

        let next_events = Arc::new(Mutex::new(Vec::new()));
        let captured_events = Arc::clone(&next_events);
        let mut latest = f.target.clone();
        latest.sink = Arc::new(move |event| captured_events.lock().unwrap().push(event));
        set_native_detached_input_targets(vec![latest]);
        assert!(
            weak.upgrade().is_none(),
            "superseding an unused latest sink releases its last capture"
        );
        assert!(dropped_outside.load(Ordering::Relaxed));
        let _ = f.canonical(NormalizedPointerInput::Released(source));
        assert_eq!(
            f.take_client_inputs(),
            vec![
                NativeClientInputBoundary {
                    operation: first,
                    boundary: NativeClientBoundary::Pressed
                },
                NativeClientInputBoundary {
                    operation: first,
                    boundary: NativeClientBoundary::Released
                },
            ]
        );
        assert!(
            next_events.lock().unwrap().is_empty(),
            "a held operation keeps its original sink"
        );
        let second = f
            .canonical(NormalizedPointerInput::Pressed(source))
            .unwrap();
        let _ = f.canonical(NormalizedPointerInput::Released(source));
        let events = next_events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0].kind,
            native_client_input(second, NativeClientBoundary::Pressed)
        );
        assert_eq!(
            events[1].kind,
            native_client_input(second, NativeClientBoundary::Released)
        );
    }

    #[test]
    fn native_detached_target_block_retirement_and_same_hwnd_reuse_are_scoped() {
        let _serial = lock_test_input();
        let f = Fixture::new("native-owner", 0x705);
        let sibling = Fixture::new("native-sibling", 0x706);
        let old = native_input_allocation_witness(f.target.registration).unwrap();
        f.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        sibling.message(WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
        let mut blocked = f.target.clone();
        blocked.availability = NativeTargetAvailability::Blocked;
        set_native_detached_input_targets(vec![blocked, sibling.target.clone()]);
        assert_eq!(
            f.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Cancelled(NativeInputCancelReason::ModalOwned)
            )]
        );
        assert!(sibling.take().is_empty());
        state()
            .lock()
            .unwrap()
            .unregister_subclass(f.hwnd, f.subclass);
        assert!(!old.is_current());
        {
            let mut guard = state().lock().unwrap();
            guard.register_hwnd(f.hwnd, f.target.registration.viewport_id());
            guard.bind_native_detached_registration(f.hwnd, Some(f.target.registration));
        }
        let successor = native_input_allocation_witness(f.target.registration).unwrap();
        assert!(!old.same_allocation(&successor));
        f.message(WM_NCLBUTTONUP, 0, 0); // stale subclass cannot publish into successor
        f.finish(WM_NCLBUTTONDOWN);
        assert!(f.take().is_empty());
        observe_native_detached_message(sibling.hwnd, WM_LBUTTONUP, 0, 0);
        sibling.finish(WM_NCLBUTTONDOWN);
        assert_eq!(
            sibling.take(),
            vec![NativeDetachedInputEventKind::NonClient(
                NativeNonClientOutcome::Completed
            )]
        );
    }

    #[test]
    fn native_detached_terminal_registration_retirement_cancels_only_its_owner() {
        let _serial = lock_test_input();
        let f = Fixture::new("terminal-input-owner", 0x711);
        let sibling = Fixture::new("terminal-input-sibling", 0x712);
        let operation = f
            .canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse))
            .unwrap();
        let sibling_operation = sibling
            .canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse))
            .unwrap();
        let epoch = native_input_allocation_witness(f.target.registration).unwrap();
        retire_native_detached_input_target(f.target.registration);
        retire_native_detached_input_target(f.target.registration);
        assert_eq!(
            f.take_client_inputs(),
            vec![
                NativeClientInputBoundary {
                    operation,
                    boundary: NativeClientBoundary::Pressed
                },
                NativeClientInputBoundary {
                    operation,
                    boundary: NativeClientBoundary::Cancelled(
                        NativeInputCancelReason::RetiredRegistration
                    )
                },
            ]
        );
        assert!(
            epoch.is_current(),
            "logical target retirement does not retire the native allocation"
        );
        assert!(
            f.canonical(NormalizedPointerInput::Pressed(PointerInputSource::Mouse))
                .is_none()
        );
        let _ = sibling.canonical(NormalizedPointerInput::Released(PointerInputSource::Mouse));
        assert_eq!(
            sibling.take_client_inputs(),
            vec![
                NativeClientInputBoundary {
                    operation: sibling_operation,
                    boundary: NativeClientBoundary::Pressed
                },
                NativeClientInputBoundary {
                    operation: sibling_operation,
                    boundary: NativeClientBoundary::Released
                },
            ]
        );
    }

    #[test]
    fn native_detached_terminal_retirement_releases_sink_outside_lock_even_with_native_lease() {
        struct DropProbe(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for DropProbe {
            fn drop(&mut self) {
                self.0.store(state().try_lock().is_ok(), Ordering::Relaxed);
            }
        }
        let _serial = lock_test_input();
        let f = Fixture::new("terminal-drop-owner", 0x713);
        let dropped_outside_lock = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let retained = Arc::new(DropProbe(Arc::clone(&dropped_outside_lock)));
        let weak = Arc::downgrade(&retained);
        let captured = Arc::clone(&retained);
        let mut target = f.target.clone();
        target.sink = Arc::new(move |_| {
            let _ = &captured;
        });
        set_native_detached_input_targets(vec![target]);
        let identity = state()
            .lock()
            .unwrap()
            .installed_hwnds
            .registration(f.hwnd)
            .unwrap()
            .identity();
        let mut native_lease = NativeKeyInputLease::Installed(identity);
        drop(retained);
        assert!(weak.upgrade().is_some());
        retire_native_detached_input_target(f.target.registration);
        assert!(
            weak.upgrade().is_none(),
            "the native lease must not retain an application sink"
        );
        assert!(dropped_outside_lock.load(Ordering::Relaxed));
        native_lease.retire_with(|_| true);
    }

    #[test]
    fn native_detached_allocation_recreation_keeps_its_logical_target() {
        let _serial = lock_test_input();
        let f = Fixture::new("recreated-logical-target", 0x714);
        let old = native_input_allocation_witness(f.target.registration).unwrap();
        let identity = state()
            .lock()
            .unwrap()
            .installed_hwnds
            .registration(f.hwnd)
            .unwrap()
            .identity();
        let mut native_lease = NativeKeyInputLease::Installed(identity);
        native_lease.retire_with(|_| true);
        assert!(!old.is_current());
        let successor = register_test_native_input_allocation(f.target.registration, f.hwnd);
        assert!(!old.same_allocation(&successor));
        assert!(
            successor
                .normalized_input(NormalizedPointerInput::Pressed(PointerInputSource::Mouse))
                .is_some()
        );
        let _ =
            successor.normalized_input(NormalizedPointerInput::Released(PointerInputSource::Mouse));
        assert_eq!(
            f.take_client(),
            vec![
                NativeClientBoundary::Pressed,
                NativeClientBoundary::Released
            ]
        );
    }
    #[test]
    fn native_detached_terminal_retirement_drops_queued_completion_outside_lock() {
        struct DeliveryDropProbe(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for DeliveryDropProbe {
            fn drop(&mut self) {
                self.0.store(state().try_lock().is_ok(), Ordering::Relaxed);
            }
        }
        let _serial = lock_test_input();
        let f = Fixture::new("terminal-queued-owner", 0x715);
        let dropped_outside = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let delivered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let retained = Arc::new(DeliveryDropProbe(Arc::clone(&dropped_outside)));
        let weak = Arc::downgrade(&retained);
        let captured = Arc::clone(&retained);
        let reported = Arc::clone(&delivered);
        let delivery = NativeDetachedInputDelivery {
            sink: Arc::new(move |_| {
                let _ = &captured;
                reported.store(true, Ordering::Relaxed);
            }),
            event: NativeDetachedInputEvent {
                source: NativeDetachedInputSource {
                    registration: f.target.registration,
                    hwnd: f.hwnd,
                    epoch: native_input_allocation_witness(f.target.registration).unwrap(),
                },
                sequence: native_input_sequence(),
                kind: NativeDetachedInputEventKind::NonClient(NativeNonClientOutcome::Completed),
            },
        };
        state()
            .lock()
            .unwrap()
            .native_detached_effects
            .push(NativeDetachedInputEffect::Deliver(delivery));
        drop(retained);
        retire_native_detached_input_target(f.target.registration);
        assert!(
            !delivered.load(Ordering::Relaxed),
            "a queued completion cannot publish after terminal retirement"
        );
        assert!(weak.upgrade().is_none());
        assert!(dropped_outside.load(Ordering::Relaxed));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn processkey_presses_do_not_route_to_jis_shortcuts_but_releases_remain() {
        use super::{WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, key_edge_from_message};
        use crate::keymap::KeyName;
        use windows::Win32::Foundation::{LPARAM, WPARAM};

        let _serial = lock_test_input();
        let viewport = egui::ViewportId::ROOT;
        for (key, scan_code) in [
            (KeyName::JisCaret, 0x0d),
            (KeyName::JisAt, 0x1a),
            (KeyName::IntlYen, 0x7d),
            (KeyName::IntlRo, 0x73),
        ] {
            for msg in [WM_KEYDOWN, WM_SYSKEYDOWN] {
                for repeat in [false, true] {
                    let lparam = LPARAM((scan_code << 16) | (isize::from(repeat) << 30));
                    let ordinary = key_edge_from_message(msg, WPARAM(key.to_vk() as usize), lparam)
                        .expect("ordinary JIS press remains routable");
                    assert_eq!(ordinary.repeat, repeat);
                    set_test_routed_frame(vec![ordinary.with_source(1, viewport)]);
                    assert!(pressed_key_down(viewport, |edge| key.matches_win32(
                        edge.virtual_key,
                        edge.scan_code,
                        edge.extended
                    )));

                    let processed = key_edge_from_message(msg, WPARAM(0xE5), lparam);
                    assert!(processed.is_none(), "IME-owned {key:?} repeat={repeat}");
                    set_test_routed_frame(
                        processed
                            .into_iter()
                            .map(|edge| edge.with_source(1, viewport))
                            .collect(),
                    );
                    assert!(!pressed_key_down(viewport, |edge| key.matches_win32(
                        edge.virtual_key,
                        edge.scan_code,
                        edge.extended
                    )));
                }
            }
            for msg in [WM_KEYUP, WM_SYSKEYUP] {
                let release = key_edge_from_message(
                    msg,
                    WPARAM(0xE5),
                    LPARAM((scan_code << 16) | (1 << 30) | (1 << 31)),
                )
                .expect("IME-owned release remains available for held-key cleanup");
                assert!(!release.pressed);
                assert_eq!(release.virtual_key, 0xE5);
                assert!(key.matches_win32(
                    release.virtual_key,
                    release.scan_code,
                    release.extended
                ));
            }
        }
    }

    #[test]
    fn diagnostic_g_maps_to_the_physical_ctrl_g_key_without_text() {
        let key = super::SyntheticNavigationKey::G;
        assert_eq!(
            key.physical_slot(),
            super::PhysicalKeySlot::new(0x47, false)
        );
        assert_eq!(key.scan_code(), 0x22);
        assert_eq!(key.egui_key(), egui::Key::G);
    }

    use super::{
        KeyEdge, KeyInputState, KeyOperationId, PhysicalKeySlot, RawKeyEdge, RegisterHwndResult,
        ReturnKeyState, SyntheticInputFact, SyntheticInputIssue, SyntheticInputPlugin,
        SyntheticKeyCommand, SyntheticModifiers, SyntheticNavigationKey,
        SyntheticRoutingTargetError, TEST_INPUT_LOCK, arm_test_synthetic_input,
        arm_test_synthetic_input_without_registration, begin_frame, clear_test_synthetic_input,
        consume_all_key_down_with_result, consume_key_down, consume_key_edges,
        diagnostic_pressed_key_down_any_viewport, enqueue_test_synthetic_command, lock_test_input,
        materialize_test_synthetic_input, physical_key_down, physical_key_down_from,
        physical_key_down_from_test_reader, pressed_key_down, register_test_synthetic_target,
        resolve_synthetic_routing_target, set_test_frame, set_test_frame_for_viewport,
        set_test_routed_frame, set_test_synthetic_repeat, state,
    };
    #[cfg(windows)]
    use super::{
        PreparedPointerDeliveryDisposition, PreparedSyntheticFrame,
        PreparedSyntheticPointerDelivery, PreparedSyntheticPointerStep,
        SyntheticPointerCancelPhase, SyntheticPointerHandlerProof, SyntheticPointerLatch,
        SyntheticPointerModeSignature, SyntheticPointerOwner, SyntheticPointerRegion,
        SyntheticPointerShowTail, SyntheticPointerStep, SyntheticPointerStepKind,
        SyntheticPointerTransaction,
    };
    use std::time::{Duration, Instant};

    struct ClearSyntheticInput;

    impl Drop for ClearSyntheticInput {
        fn drop(&mut self) {
            clear_test_synthetic_input();
        }
    }

    fn raw_input(viewport: egui::ViewportId, time: f64, focused: bool) -> egui::RawInput {
        let mut input = egui::RawInput {
            viewport_id: viewport,
            time: Some(time),
            focused,
            ..Default::default()
        };
        input.viewports.entry(viewport).or_default().focused = Some(focused);
        input
    }

    fn synthetic_test_context(viewports: &[egui::ViewportId]) -> egui::Context {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        ctx.run_ui(egui::RawInput::default(), |ui| {
            for &viewport in viewports {
                if viewport != egui::ViewportId::ROOT {
                    ui.ctx()
                        .show_viewport_deferred(viewport, Default::default(), |_, _| {});
                }
            }
        })
        .drop_without_applying_deltas();
        ctx
    }

    fn prepared_key(event: egui::Event) -> super::PreparedSyntheticKey {
        let egui::Event::Key {
            key,
            physical_key,
            pressed,
            repeat,
            modifiers,
        } = event
        else {
            panic!("synthetic key fixture requires a key event");
        };
        super::PreparedSyntheticKey {
            test_script_op: 0,
            key,
            physical_key,
            modifiers,
            phase: if !pressed {
                super::SyntheticKeyPhase::Up
            } else if repeat {
                super::SyntheticKeyPhase::Repeat
            } else {
                super::SyntheticKeyPhase::Down
            },
        }
    }

    fn run_input_hook(
        ctx: &egui::Context,
        plugin: &mut SyntheticInputPlugin,
        input: &mut egui::RawInput,
    ) {
        <SyntheticInputPlugin as egui::Plugin>::input_hook(plugin, ctx, input);
    }

    fn raw_edge(virtual_key: u32, pressed: bool) -> RawKeyEdge {
        RawKeyEdge {
            virtual_key,
            scan_code: 0x1C,
            extended: false,
            pressed,
            repeat: false,
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    fn return_edge(extended: bool, pressed: bool) -> KeyEdge {
        KeyEdge {
            operation_id: KeyOperationId::unassigned(),
            source_hwnd: 1,
            source_viewport: egui::ViewportId::ROOT,
            virtual_key: 0x0D,
            scan_code: 0x1C,
            extended,
            pressed,
            repeat: false,
            ctrl: false,
            shift: false,
            alt: false,
        }
    }

    #[test]
    fn operation_ids_are_stamped_at_ingress_before_consumption() {
        let _serial = lock_test_input();
        let viewport = egui::ViewportId::ROOT;
        let (first, second, released) = {
            let mut guard = state().lock().unwrap();
            *guard = KeyInputState::default();
            guard.register_hwnd(0x123, viewport);
            (
                guard.enqueue_raw_edge(0x123, raw_edge(0x27, true)).0,
                guard.enqueue_raw_edge(0x123, raw_edge(0x27, true)).0,
                guard.enqueue_raw_edge(0x123, raw_edge(0x27, false)).0,
            )
        };
        assert_eq!(first.operation_id.batch_id, second.operation_id.batch_id);
        assert_ne!(first.operation_id, second.operation_id);
        assert_ne!(second.operation_id, released.operation_id);
        assert_eq!(first.operation_id.ingress_ordinal, 0);
        assert_eq!(second.operation_id.ingress_ordinal, 1);
        assert_eq!(released.operation_id.ingress_ordinal, 2);
        begin_frame();
        let snapshot = super::native_operation_key_edges(viewport);
        assert_eq!(snapshot, vec![first, second, released]);
        let consumed = super::consume_key_press_edges_with_result(viewport, |_| true, |_| true);
        assert_eq!(consumed.operation_id, Some(first.operation_id));
        assert_eq!(consumed.matched_count, 2);
        assert!(consumed.released_after_match);
        assert_eq!(super::native_operation_key_edges(viewport), snapshot);
        assert!(!pressed_key_down(viewport, |_| true));
        begin_frame();
        assert!(super::native_operation_key_edges(viewport).is_empty());
    }

    #[test]
    fn operation_source_and_id_survive_forwarding_and_retire_with_hwnd() {
        let _serial = lock_test_input();
        let source = egui::ViewportId::ROOT;
        let destination = egui::ViewportId::from_hash_of("forwarded-reader");
        let edge = {
            let mut guard = state().lock().unwrap();
            *guard = KeyInputState::default();
            guard.register_hwnd(0x124, source);
            guard.enqueue_raw_edge(0x124, raw_edge(0x27, true)).0
        };
        begin_frame();
        let consumed = super::consume_key_press_edges_with_result(source, |_| true, |_| true);
        let forwarded_id = consumed.operation_id.unwrap();
        assert_eq!(forwarded_id, edge.operation_id);
        assert_eq!(
            forwarded_id.source,
            super::KeyOperationSource::Native {
                hwnd: 0x124,
                viewport: source
            }
        );
        assert_ne!(source, destination);
        assert!(super::native_operation_key_edges(destination).is_empty());
        state().lock().unwrap().unregister_hwnd(0x124);
        assert!(super::native_operation_key_edges(source).is_empty());
    }

    #[test]
    fn operation_ids_preserve_repeat_and_single_frame_cardinality() {
        let _serial = lock_test_input();
        let viewport = egui::ViewportId::ROOT;
        let mut repeat = return_edge(false, true);
        repeat.repeat = true;
        set_test_frame(vec![repeat, repeat, return_edge(false, false)]);
        let snapshot = super::native_operation_key_edges(viewport);
        assert_ne!(snapshot[0].operation_id, snapshot[1].operation_id);
        let result = consume_all_key_down_with_result(viewport, true, |_| true);
        assert_eq!(result.matched_count, 2);
        assert_eq!(result.triggered_count, 1);
        assert_eq!(result.operation_id, Some(snapshot[0].operation_id));
        assert_eq!(super::native_operation_key_edges(viewport), snapshot);
        set_test_frame(vec![return_edge(false, true), return_edge(false, true)]);
        let snapshot = super::native_operation_key_edges(viewport);
        let result = super::consume_key_press_edges_with_result(viewport, |_| true, |_| true);
        assert_eq!(result.matched_count, 2);
        assert_eq!(result.operation_id, Some(snapshot[0].operation_id));
        assert!(!pressed_key_down(viewport, |_| true));
    }

    #[test]
    fn egui_operation_snapshot_survives_consumption_replay_and_same_time_next_batch() {
        let ctx = egui::Context::default();
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("page_turn_input_enabled"), true));
        ctx.add_plugin(super::KeyOperationInputPlugin);
        let event = |pressed| egui::Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: Some(egui::Key::ArrowRight),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let raw = egui::RawInput {
            time: Some(7.0),
            events: vec![event(true), event(false), event(true), event(false)],
            ..Default::default()
        };
        let mut snapshots = Vec::new();
        ctx.run_ui(raw.clone(), |ui| {
            let ctx = &ui.ctx().clone();
            assert!(
                ctx.data(
                    |data| data.get_temp::<super::EguiKeyOperationBatch>(egui::Id::unique((
                        "key_operation_ingress",
                        egui::ViewportId::ROOT
                    )))
                )
                .is_some()
            );
            let edges = super::egui_operation_key_edges(ctx, egui::ViewportId::ROOT);
            assert_eq!(edges.len(), 4);
            assert_ne!(edges[0].operation_id(), edges[2].operation_id());
            assert!(edges[0].pressed());
            assert!(!edges[1].pressed());
            assert!(!edges[0].repeat());
            ctx.input_mut(|input| input.events.clear());
            assert_eq!(
                super::egui_operation_key_edges(ctx, egui::ViewportId::ROOT),
                edges
            );
            snapshots.push(edges);
            if ctx.current_pass_index() == 0 {
                ctx.request_discard("operation replay regression");
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(snapshots.len(), 2);
        assert_eq!(snapshots[0], snapshots[1]);
        ctx.run_ui(raw, |ui| {
            let ctx = &ui.ctx().clone();
            let next = super::egui_operation_key_edges(ctx, egui::ViewportId::ROOT);
            assert_ne!(next[0].operation_id(), snapshots[0][0].operation_id());
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn key_down_dispatch_claim_preserves_edges_and_other_owners() {
        let _serial = lock_test_input();
        let root = egui::ViewportId::ROOT;
        let child = egui::ViewportId::from_hash_of("dispatch_claim_child");
        let owner = egui::Id::unique("dispatch_claim_owner");
        let other_owner = egui::Id::unique("other_dispatch_claim_owner");
        let edge = return_edge(false, true);
        super::set_test_routed_frame(vec![
            edge,
            KeyEdge {
                source_viewport: child,
                ..edge
            },
        ]);
        let matches = |edge: KeyEdge| edge.virtual_key == 0x0D;
        assert!(super::claim_key_down_dispatch(root, owner, matches));
        assert!(!super::claim_key_down_dispatch(root, owner, matches));
        assert!(pressed_key_down(root, matches));
        assert!(super::claim_key_down_dispatch(root, other_owner, matches));
        assert!(super::claim_key_down_dispatch(child, owner, matches));
        assert!(pressed_key_down(child, matches));

        super::enqueue_test_pending_edge(edge);
        super::begin_frame();
        assert!(super::claim_key_down_dispatch(root, owner, matches));
    }

    #[test]
    fn native_operation_replay_keeps_identity_without_retriggering() {
        let _serial = lock_test_input();
        let viewport = egui::ViewportId::ROOT;
        let edge = {
            let mut guard = state().lock().unwrap();
            *guard = KeyInputState::default();
            guard.register_hwnd(0x125, viewport);
            guard.enqueue_raw_edge(0x125, raw_edge(0x27, true)).0
        };
        let ctx = egui::Context::default();
        let mut triggers = 0;
        let mut passes = 0;
        ctx.run_ui(Default::default(), |ui| {
            let ctx = &ui.ctx().clone();
            super::begin_frame_for_context(ctx);
            assert_eq!(super::native_operation_key_edges(viewport), vec![edge]);
            if consume_key_down(viewport, true, |_| true) {
                triggers += 1;
            }
            passes += 1;
            if ctx.current_pass_index() == 0 {
                ctx.request_discard("native replay regression");
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(passes, 2);
        assert_eq!(triggers, 1);
    }

    #[test]
    fn off_native_keeps_ingress_identity_cardinality_without_eager_observer_allocation() {
        let _serial = lock_test_input();
        let viewport = egui::ViewportId::ROOT;
        let first = {
            let mut guard = state().lock().unwrap();
            guard.register_hwnd(0x126, viewport);
            let first = guard.enqueue_raw_edge(0x126, raw_edge(0x27, true)).0;
            guard.enqueue_raw_edge(0x126, raw_edge(0x27, true));
            guard.enqueue_raw_edge(0x126, raw_edge(0x27, false));
            first
        };
        let ctx = egui::Context::default();
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("page_turn_input_enabled"), false));
        super::install_operation_input_plugin(&ctx);
        let mut matches = 0;
        ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                let ctx = &ui.ctx().clone();
                super::begin_frame_for_context_with_tracking(ctx, false);
                let guard = state().lock().unwrap();
                assert!(guard.operation_frame.is_empty());
                assert_eq!(guard.operation_frame.capacity(), 0);
                drop(guard);
                assert!(
                    ctx.data(|data| data.get_temp::<super::EguiKeyOperationBatch>(
                        egui::Id::unique(("key_operation_ingress", viewport))
                    ))
                    .is_none()
                );
                let consumed =
                    super::consume_key_press_edges_with_result(viewport, |_| true, |_| true);
                matches += consumed.matched_count;
                if ctx.current_pass_index() == 0 {
                    assert_eq!(consumed.operation_id, Some(first.operation_id));
                    assert!(consumed.released_after_match);
                    ctx.request_discard("OFF native replay");
                } else {
                    assert_eq!(consumed.matched_count, 0);
                }
            },
        )
        .drop_without_applying_deltas();
        assert_eq!(matches, 2);
        let mut repeat = raw_edge(0x27, true);
        repeat.repeat = true;
        {
            let mut guard = state().lock().unwrap();
            guard.enqueue_raw_edge(0x126, repeat);
            guard.enqueue_raw_edge(0x126, repeat);
            guard.enqueue_raw_edge(0x126, raw_edge(0x27, false));
        }
        super::begin_frame_with_tracking(false);
        let repeated = super::consume_key_press_edges_with_result(viewport, |_| true, |_| true);
        assert_eq!(repeated.matched_count, 2);
        assert!(!repeated.had_initial_press);
        assert!(repeated.had_repeat && repeated.released_after_match);
    }

    #[test]
    fn off_egui_observer_is_lazy_but_matched_generic_identity_survives_replay() {
        let ctx = egui::Context::default();
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("page_turn_input_enabled"), false));
        super::install_operation_input_plugin(&ctx);
        let mut original = None;
        ctx.run_ui(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                let ctx = &ui.ctx().clone();
                let id = egui::Id::unique(("key_operation_ingress", ctx.viewport_id()));
                if ctx.current_pass_index() == 0 {
                    assert!(
                        ctx.data(|data| data.get_temp::<super::EguiKeyOperationBatch>(id))
                            .is_none()
                    );
                }
                ctx.input_mut(|input| input.events.clear());
                let operation =
                    super::egui_operation_key_id(ctx, ctx.viewport_id(), |_| true).unwrap();
                assert_ne!(operation.batch_id, 0);
                if let Some(original) = original {
                    assert_eq!(original, operation);
                } else {
                    original = Some(operation);
                    ctx.request_discard("OFF generic egui identity replay");
                }
            },
        )
        .drop_without_applying_deltas();
    }

    #[test]
    fn operation_observer_setting_change_retires_previous_native_facts() {
        let _serial = lock_test_input();
        let viewport = egui::ViewportId::ROOT;
        let first = state()
            .lock()
            .unwrap()
            .enqueue_raw_edge(0x127, raw_edge(0x27, true))
            .0;
        super::begin_frame_with_tracking(true);
        assert_eq!(super::native_operation_key_edges(viewport), vec![first]);
        super::begin_frame_with_tracking(false);
        assert!(super::native_operation_key_edges(viewport).is_empty());
        let second = state()
            .lock()
            .unwrap()
            .enqueue_raw_edge(0x127, raw_edge(0x27, true))
            .0;
        super::begin_frame_with_tracking(true);
        assert_eq!(super::native_operation_key_edges(viewport), vec![second]);
        assert_ne!(first.operation_id, second.operation_id);
    }

    #[test]
    fn keyless_operation_ingress_allocates_no_batch_and_expires_previous_facts() {
        let ctx = egui::Context::default();
        super::install_operation_input_plugin(&ctx);
        let viewport = egui::ViewportId::ROOT;
        let id = egui::Id::unique(("key_operation_ingress", viewport));
        ctx.run_ui(Default::default(), |ui| {
            let ctx = &ui.ctx().clone();
            assert!(
                ctx.data(|data| data.get_temp::<super::EguiKeyOperationBatch>(id))
                    .is_none()
            );
            assert!(super::egui_operation_key_edges(ctx, viewport).is_empty());
            assert!(
                ctx.data(|data| data.get_temp::<super::EguiKeyOperationBatch>(id))
                    .is_none()
            );
        })
        .drop_without_applying_deltas();
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        });
        assert_eq!(super::egui_operation_key_edges(&ctx, viewport).len(), 1);
        ctx.end_pass().drop_without_applying_deltas();
        ctx.begin_pass(Default::default());
        assert!(super::egui_operation_key_edges(&ctx, viewport).is_empty());
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[cfg(windows)]
    #[test]
    fn operation_snapshot_does_not_promote_a_sibling_folded_egui_twin() {
        let _serial = lock_test_input();
        let sibling = egui::ViewportId::from_hash_of("folded-twin-source");
        set_test_frame_for_viewport(sibling, vec![return_edge(true, true)]);
        super::add_test_frame_active_viewport(egui::ViewportId::ROOT);
        let ctx = egui::Context::default();
        super::install_operation_input_plugin(&ctx);
        ctx.begin_pass(egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: Some(egui::Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        });
        assert_eq!(
            super::egui_operation_key_edges(&ctx, egui::ViewportId::ROOT).len(),
            1
        );
        assert!(super::operation_key_edges(&ctx, egui::ViewportId::ROOT).is_empty());
        assert_eq!(super::native_operation_key_edges(sibling).len(), 1);
        assert!(pressed_key_down(sibling, |_| true));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn a_panicking_input_test_neither_poisons_the_lock_nor_dirties_the_next_one() {
        const POISON_TEST_HWND: u64 = 0x7357;

        let outcome = std::thread::spawn(|| {
            let _serial = lock_test_input();
            panic!(
                "intentional panic (this one is expected): proving that a test dying while it \
                 holds the input lock does not take the tests after it down with it"
            );
        })
        .join();
        assert!(
            outcome.is_err(),
            "the helper thread was supposed to panic while holding the input lock"
        );
        assert!(
            TEST_INPUT_LOCK
                .get()
                .expect("the helper thread initialized the lock")
                .is_poisoned(),
            "the panic was supposed to poison the lock; without that this test proves nothing"
        );

        // Play the part of a holder whose cleanup never ran. Taking the raw mutex instead of
        // `lock_test_input` is deliberate and this is the one place allowed to do it: the whole
        // point is to leave the shared state dirty with no reset behind it. Every write still
        // happens with the lock held, so no concurrent test can observe this mess.
        {
            let viewport = egui::ViewportId::from_hash_of("intentionally-poisoned-input-test");
            let _raw = TEST_INPUT_LOCK
                .get()
                .expect("the helper thread initialized the lock")
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            register_test_synthetic_target(POISON_TEST_HWND, viewport);
            set_test_frame_for_viewport(
                viewport,
                vec![raw_edge(0x5A, true).with_source(POISON_TEST_HWND, viewport)],
            );
        }

        // The point: taking the lock still works although it is poisoned, and the state it hands
        // over is clean although the previous holder left a frame, an active viewport and an HWND
        // registration behind.
        //
        // Honest limitation: if another test acquires the lock between the block above and this
        // line, its own acquire-reset cleans the state first, and the assertions below then hold
        // because of that reset rather than this one. The property is the same either way —
        // whoever takes the lock gets a clean state — and the dirt cannot reach that test, since
        // it reset on acquisition before running.
        let _serial = lock_test_input();
        let guard = state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert!(
            guard.installed_hwnds.is_empty(),
            "the HWND registration left by the previous holder survived into this test"
        );
        assert!(
            guard.frame_active_viewports.is_empty(),
            "the frame-active viewport left by the previous holder survived into this test"
        );
        assert!(
            guard.frame.is_empty(),
            "the key frame left by the previous holder survived into this test"
        );
    }

    #[test]
    fn return_key_latch_distinguishes_main_and_numpad_enter() {
        let mut state = ReturnKeyState::default();

        state.apply_edge(&return_edge(true, true));
        assert!(!state.is_down(false));
        assert!(state.is_down(true));

        state.apply_edge(&return_edge(false, true));
        assert!(state.is_down(false));
        assert!(state.is_down(true));

        state.apply_edge(&return_edge(true, false));
        assert!(state.is_down(false));
        assert!(!state.is_down(true));

        state.apply_edge(&return_edge(false, false));
        assert!(!state.is_down(false));
        assert!(!state.is_down(true));
    }

    #[test]
    fn return_key_latch_clear_drops_stale_focus_state() {
        let mut state = ReturnKeyState::default();
        state.apply_edge(&return_edge(false, true));
        state.apply_edge(&return_edge(true, true));

        state.clear();

        assert!(!state.is_down(false));
        assert!(!state.is_down(true));
    }

    #[test]
    fn routed_return_key_hold_requires_the_source_viewport_to_be_active() {
        let mut input = KeyInputState::default();
        let source = egui::ViewportId::from_hash_of(3_u64);
        let sibling = egui::ViewportId::from_hash_of(4_u64);
        let mut edge = return_edge(false, true);
        edge.source_viewport = source;
        input.return_keys.apply_edge(source, &edge);

        assert_eq!(input.routed_return_key_held(source, false), None);

        input.frame_active_viewports.push(source);
        assert_eq!(input.routed_return_key_held(source, false), Some(true));
        assert_eq!(input.routed_return_key_held(source, true), Some(false));
        assert_eq!(input.routed_return_key_held(sibling, false), None);
    }

    #[test]
    fn unconsumed_frame_edges_expire_at_next_begin_frame() {
        let _serial = lock_test_input();
        set_test_frame(vec![
            KeyEdge {
                operation_id: KeyOperationId::unassigned(),
                source_hwnd: 1,
                source_viewport: egui::ViewportId::ROOT,
                virtual_key: 0x28,
                scan_code: 0x50,
                extended: true,
                pressed: true,
                repeat: false,
                ctrl: true,
                shift: false,
                alt: false,
            },
            KeyEdge {
                operation_id: KeyOperationId::unassigned(),
                source_hwnd: 1,
                source_viewport: egui::ViewportId::ROOT,
                virtual_key: 0x28,
                scan_code: 0x50,
                extended: true,
                pressed: true,
                repeat: false,
                ctrl: true,
                shift: false,
                alt: false,
            },
        ]);

        assert!(consume_key_down(egui::ViewportId::ROOT, true, |edge| {
            edge.virtual_key == 0x28
        }));
        assert!(pressed_key_down(egui::ViewportId::ROOT, |edge| {
            edge.virtual_key == 0x28
        }));

        begin_frame();

        assert!(!pressed_key_down(egui::ViewportId::ROOT, |edge| {
            edge.virtual_key == 0x28
        }));
    }

    #[test]
    fn different_viewport_cannot_consume_source_edge() {
        let _serial = lock_test_input();
        let source = egui::ViewportId::from_hash_of("key-source");
        let sibling = egui::ViewportId::from_hash_of("key-sibling");
        let edge = raw_edge(0x25, true).with_source(0x101, source);
        set_test_routed_frame(vec![edge]);

        assert!(!consume_key_down(sibling, true, |_| true));
        assert!(pressed_key_down(source, |_| true));
        assert!(consume_key_down(source, true, |_| true));
    }

    #[test]
    fn cross_viewport_diagnostic_scan_does_not_consume() {
        let _serial = lock_test_input();
        let source = egui::ViewportId::from_hash_of(51_u64);
        let sibling = egui::ViewportId::from_hash_of(52_u64);
        set_test_routed_frame(vec![raw_edge(0x5A, true).with_source(0x102, source)]);

        let observed = diagnostic_pressed_key_down_any_viewport(|e| e.virtual_key == 0x5A);
        assert_eq!(observed.map(|e| e.source_viewport), Some(source));
        assert!(!pressed_key_down(sibling, |e| e.virtual_key == 0x5A));
        assert!(consume_key_down(source, true, |e| e.virtual_key == 0x5A));
    }

    #[test]
    fn hwnd_registration_and_removal_leave_no_stale_mapping_or_edge() {
        let mut input = KeyInputState::default();
        let viewport = egui::ViewportId::from_hash_of("registered-viewport");

        assert_eq!(
            input.register_hwnd(0x201, viewport),
            RegisterHwndResult::Inserted
        );
        assert_eq!(
            input.installed_hwnds.viewport_for_hwnd(0x201),
            Some(viewport)
        );
        input.enqueue_raw_edge(0x201, raw_edge(0x26, true));

        assert_eq!(input.unregister_hwnd(0x201), Some(viewport));
        assert_eq!(input.installed_hwnds.viewport_for_hwnd(0x201), None);
        assert!(input.pending.is_empty());

        let replacement = egui::ViewportId::from_hash_of("replacement-viewport");
        assert_eq!(
            input.register_hwnd(0x201, replacement),
            RegisterHwndResult::Inserted
        );
        assert_eq!(
            input.installed_hwnds.viewport_for_hwnd(0x201),
            Some(replacement)
        );
    }

    #[test]
    fn native_allocation_retirement_precedes_hwnd_reuse_and_preserves_siblings() {
        let _serial = lock_test_input();
        for viewport in [
            egui::ViewportId::ROOT,
            egui::ViewportId::from_hash_of("native-child"),
        ] {
            clear_test_synthetic_input();
            let sibling = egui::ViewportId::from_hash_of(("native-sibling", viewport));
            let old = {
                let mut input = state().lock().unwrap();
                input.register_hwnd(0x810, viewport);
                input.register_hwnd(0x820, sibling);
                input.enqueue_raw_edge(0x810, raw_edge(0x0D, true));
                input.enqueue_raw_edge(0x820, raw_edge(0x0D, true));
                input
                    .installed_hwnds
                    .registration(0x810)
                    .unwrap()
                    .identity()
            };
            begin_frame();
            {
                let mut input = state().lock().unwrap();
                input.enqueue_raw_edge(0x810, raw_edge(0x44, true));
                input.enqueue_raw_edge(0x820, raw_edge(0x26, true));
            }
            let mut lease = super::NativeKeyInputLease::Installed(old.clone());
            let mut removed = 0;
            lease.retire_with(|registration| {
                removed += 1;
                let input = state().lock().unwrap();
                assert!(
                    input
                        .installed_hwnds
                        .owns_subclass(0x810, registration.subclass_id())
                );
                true
            });
            assert_eq!(removed, 1);
            let replacement = {
                let mut input = state().lock().unwrap();
                assert_eq!(input.installed_hwnds.viewport_for_hwnd(0x810), None);
                assert!(input.pending.iter().all(|edge| edge.source_hwnd == 0x820));
                assert!(input.frame.iter().all(|edge| edge.source_hwnd == 0x820));
                assert!(
                    input
                        .operation_frame
                        .iter()
                        .all(|edge| edge.source_hwnd == 0x820)
                );
                assert!(!input.return_keys.is_down(viewport, false));
                assert!(input.return_keys.is_down(sibling, false));
                assert!(!input.frame_active_viewports.contains(&viewport));
                assert!(input.frame_active_viewports.contains(&sibling));
                assert_eq!(
                    input.register_hwnd(0x810, viewport),
                    RegisterHwndResult::Inserted
                );
                input.enqueue_raw_edge(0x810, raw_edge(0x44, true));
                input
                    .installed_hwnds
                    .registration(0x810)
                    .unwrap()
                    .identity()
            };
            assert_ne!(replacement.subclass_id(), old.subclass_id());
            lease.retire_with(|_| panic!("retired lease must not remove its successor"));
            // A delayed native callback and an old cleanup cannot affect a
            // successor even when both HWND and logical viewport are reused.
            super::push_edge(0x810, old.subclass_id(), raw_edge(0x5A, true));
            {
                let mut input = state().lock().unwrap();
                assert_eq!(input.unregister_subclass(0x810, old.subclass_id()), None);
                assert!(
                    input
                        .installed_hwnds
                        .owns_subclass(0x810, replacement.subclass_id())
                );
                assert_eq!(
                    input
                        .pending
                        .iter()
                        .filter(|edge| edge.source_hwnd == 0x810)
                        .count(),
                    1
                );
                assert!(input.pending.iter().all(|edge| edge.virtual_key != 0x5A));
            }
            super::push_edge(0x810, replacement.subclass_id(), raw_edge(0x27, true));
            assert!(state().lock().unwrap().pending.iter().any(|edge| {
                edge.source_hwnd == 0x810
                    && edge.source_viewport == viewport
                    && edge.virtual_key == 0x27
            }));
        }
    }

    #[test]
    fn native_allocation_retirement_withdraws_only_its_synthetic_transports_and_holds() {
        let _serial = lock_test_input();
        let viewport = egui::ViewportId::from_hash_of("retired-synthetic-native");
        let sibling = egui::ViewportId::ROOT;
        let start = Instant::now();
        arm_test_synthetic_input(0x830, viewport);
        enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            start,
            SyntheticNavigationKey::Right,
            SyntheticModifiers {
                ctrl: true,
                ..Default::default()
            },
        ));
        materialize_test_synthetic_input(start, |_| Some(true));
        {
            let mut input = state().lock().unwrap();
            input.register_hwnd(0x840, sibling);
            input.test_foreground_hwnd = Some(0x840);
            input.synthetic.enqueue(SyntheticKeyCommand::down(
                start,
                SyntheticNavigationKey::Left,
                SyntheticModifiers::default(),
            ));
        }
        materialize_test_synthetic_input(start, |_| Some(true));
        let key = egui::Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let prepared = super::Arc::new(super::Mutex::new(super::PreparedSyntheticFrame {
            frame_nr: 1,
            time_key: super::RawInputTimeKey::from(Some(1.0)),
            raw_input_time: Some(1.0),
            batches: vec![
                super::SyntheticViewportBatch {
                    target: super::SyntheticRoutingTarget {
                        hwnd: 0x830,
                        viewport,
                    },
                    events: vec![prepared_key(key.clone())],
                },
                super::SyntheticViewportBatch {
                    target: super::SyntheticRoutingTarget {
                        hwnd: 0x840,
                        viewport: sibling,
                    },
                    events: vec![prepared_key(key.clone())],
                },
            ],
            hold_attributions: vec![(viewport, 1), (sibling, 2)],
            delivered_viewports: Vec::new(),
            final_modifiers: egui::Modifiers::CTRL,
            armed: true,
            #[cfg(windows)]
            pointer_delivery: super::PreparedSyntheticPointerDelivery::Absent,
        }));
        {
            let mut input = state().lock().unwrap();
            input.prepared_frames.push(super::Arc::downgrade(&prepared));
            input.unregister_hwnd(0x830);
            assert_eq!(input.synthetic.held.len(), 1);
            assert_eq!(input.synthetic.held[0].target.hwnd, 0x840);
            assert!(
                !input
                    .synthetic
                    .physical_key_down(PhysicalKeySlot::new(0x27, true))
            );
            assert!(
                input
                    .synthetic
                    .physical_key_down(PhysicalKeySlot::new(0x25, true))
            );
        }
        {
            let frame = prepared.lock().unwrap();
            assert_eq!(frame.batches.len(), 1);
            assert_eq!(frame.batches[0].target.hwnd, 0x840);
            assert_eq!(frame.hold_attributions, vec![(sibling, 2)]);
            assert_eq!(frame.final_modifiers, egui::Modifiers::NONE);
        }
        let mut plugin = SyntheticInputPlugin {
            prepared: Some(prepared),
            ..Default::default()
        };
        let received = egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "入力".into(),
            active_range_chars: None,
        });
        let mut replacement = raw_input(viewport, 1.0, true);
        replacement.events.push(received.clone());
        plugin.inject_prepared(&egui::Context::default(), &mut replacement);
        assert_eq!(replacement.events, vec![received]);
        let ctx = synthetic_test_context(&[sibling]);
        let mut sibling_input = raw_input(sibling, 1.0, true);
        plugin.inject_prepared(&ctx, &mut sibling_input);
        assert_eq!(sibling_input.events, vec![key]);
    }

    #[cfg(windows)]
    #[test]
    fn native_allocation_retirement_completes_only_its_pointer_waiter() {
        let _serial = lock_test_input();
        let viewport = egui::ViewportId::from_hash_of("retired-pointer-native");
        let owner = pointer_owner(viewport, 41, 43);
        let hwnd = owner.identity.hwnd();
        let (reply, completion) = super::mpsc::sync_channel(1);
        let mut step = pointer_step(
            owner,
            13,
            13 << 32,
            SyntheticPointerStepKind::Down {
                point: egui::pos2(50.0, 30.0),
            },
        );
        step.completion = Some(reply);
        let mut input = KeyInputState::default();
        input.register_hwnd(hwnd, viewport);
        input.register_hwnd(0x850, egui::ViewportId::ROOT);
        input.synthetic.pointer = SyntheticPointerTransaction::Prepared(step);
        input.unregister_hwnd(0x850);
        assert!(matches!(
            input.synthetic.pointer,
            SyntheticPointerTransaction::Prepared(_)
        ));
        assert!(matches!(
            completion.try_recv(),
            Err(super::mpsc::TryRecvError::Empty)
        ));
        input.unregister_hwnd(hwnd);
        assert!(input.synthetic.pointer.is_idle());
        assert!(
            completion
                .try_recv()
                .unwrap()
                .unwrap_err()
                .contains("allocation retired")
        );
    }

    #[cfg(windows)]
    #[test]
    #[expect(
        deprecated,
        reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
    )]
    fn native_recreation_releases_delivered_synthetic_keys_and_primary_only() {
        let _serial = lock_test_input();
        let ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&ctx);
        ctx.set_embed_viewports(false);
        let viewport = egui::ViewportId::from_hash_of("retained-synthetic-child");
        let hwnd = 0x503d;
        let sibling_hwnd = 0x860;
        let backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _backend_scope = backend.enter(&ctx, viewport, hwnd);
        let witness = eframe::miv_test_script_window_witness::active().unwrap();
        let owner = pointer_owner(viewport, 61, witness.token());
        assert_eq!(owner.identity.hwnd(), hwnd);
        let step = pointer_step(
            owner.clone(),
            17,
            17 << 32,
            SyntheticPointerStepKind::Down {
                point: egui::pos2(50.0, 30.0),
            },
        );
        let key = |key, pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let prepared = super::Arc::new(super::Mutex::new(PreparedSyntheticFrame {
            frame_nr: 1,
            time_key: super::RawInputTimeKey::from(Some(1.0)),
            raw_input_time: Some(1.0),
            batches: vec![
                super::SyntheticViewportBatch {
                    target: super::SyntheticRoutingTarget { hwnd, viewport },
                    events: vec![prepared_key(key(egui::Key::ArrowRight, true))],
                },
                super::SyntheticViewportBatch {
                    target: super::SyntheticRoutingTarget {
                        hwnd: sibling_hwnd,
                        viewport: egui::ViewportId::ROOT,
                    },
                    events: vec![prepared_key(key(egui::Key::ArrowLeft, true))],
                },
            ],
            hold_attributions: Vec::new(),
            delivered_viewports: Vec::new(),
            final_modifiers: egui::Modifiers::NONE,
            armed: true,
            pointer_delivery: PreparedSyntheticPointerDelivery::Pending(
                PreparedSyntheticPointerStep {
                    raw_frame: 1,
                    raw_time_bits: 1.0_f64.to_bits(),
                    step: step.clone(),
                },
            ),
        }));
        {
            let mut input = state().lock().unwrap();
            input.register_hwnd(hwnd, viewport);
            input.register_hwnd(sibling_hwnd, egui::ViewportId::ROOT);
            input.prepared_frames.push(super::Arc::downgrade(&prepared));
            input.synthetic.pointer = SyntheticPointerTransaction::Prepared(step);
        }
        let mut plugin = SyntheticInputPlugin {
            prepared: Some(prepared),
            ..Default::default()
        };
        let mut sibling_input = raw_input(egui::ViewportId::ROOT, 1.0, true);
        sibling_input.viewports.entry(viewport).or_default();
        plugin.inject_prepared(&ctx, &mut sibling_input);
        ctx.run_ui(sibling_input, |ui| {
            ui.ctx()
                .show_viewport_deferred(viewport, Default::default(), |_, _| {});
        })
        .drop_without_applying_deltas();

        let _show = crate::test_script::pointer_input::enter_show(Some(
            crate::test_script::pointer_input::ShowOwner {
                identity: owner.identity,
                items_generation: owner.items_generation,
            },
        ));
        let mut first = raw_input(viewport, 1.0, true);
        first.events = vec![
            key(egui::Key::A, true),
            egui::Event::Ime(egui::ImeEvent::Enabled),
        ];
        plugin.inject_prepared(&ctx, &mut first);
        plugin.inject_prepared_pointer(&ctx, &mut first);
        ctx.begin_pass(first);
        assert!(ctx.input(|input| input.key_down(egui::Key::ArrowRight)));
        assert!(ctx.input(|input| input.key_down(egui::Key::A)));
        assert!(ctx.input(|input| input.pointer.primary_down()));
        assert!(crate::ime_focus::ime_input_active_in_viewport(
            &ctx, viewport
        ));
        ctx.end_pass().drop_without_applying_deltas();
        {
            let mut input = state().lock().unwrap();
            // Transport ownership survives script disarm, independently of the
            // native allocation and logical egui viewport lifetimes.
            input.synthetic.disarm();
            input.unregister_hwnd(hwnd);
            input.register_hwnd(hwnd, viewport);
        }
        let make_replacement = || {
            let mut input = raw_input(viewport, 1.01, true);
            input.events = vec![
                key(egui::Key::B, true),
                egui::Event::Ime(egui::ImeEvent::Preedit {
                    text: "継続".into(),
                    active_range_chars: None,
                }),
            ];
            input
        };
        let mut replacement = make_replacement();
        plugin.inject_logical_releases(&ctx, &mut replacement);
        assert!(matches!(
            replacement.events.as_slice(),
            [
                egui::Event::Key {
                    key: egui::Key::ArrowRight,
                    pressed: false,
                    ..
                },
                egui::Event::Key {
                    key: egui::Key::B,
                    pressed: true,
                    ..
                },
                egui::Event::Ime(_),
            ]
        ));
        ctx.begin_pass(replacement);
        assert!(!ctx.input(|input| input.key_down(egui::Key::ArrowRight)));
        assert!(!ctx.input(|input| input.pointer.primary_down()));
        assert!(ctx.input(|input| input.key_down(egui::Key::A)));
        assert!(ctx.input(|input| input.key_down(egui::Key::B)));
        assert!(ctx.input_for(egui::ViewportId::ROOT, |input| {
            input.key_down(egui::Key::ArrowLeft)
        }));
        assert!(crate::ime_focus::ime_input_active_in_viewport(
            &ctx, viewport
        ));
        ctx.end_pass().drop_without_applying_deltas();
        let mut next = raw_input(viewport, 3.0, true);
        plugin.inject_logical_releases(&ctx, &mut next);
        assert!(
            next.events.is_empty(),
            "terminal releases last only one input frame"
        );

        let old_registration = ctx.viewport_registration(viewport).unwrap();
        let source = super::SyntheticRoutingTarget { hwnd, viewport };
        let point = egui::pos2(50.0, 30.0);
        let mut closing = raw_input(viewport, 3.5, true);
        closing.events = vec![
            key(egui::Key::ArrowRight, true),
            egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        ctx.begin_pass(closing);
        ctx.end_pass().drop_without_applying_deltas();
        {
            let mut input = state().lock().unwrap();
            input.record_synthetic_logical_input(
                source,
                old_registration,
                super::SyntheticLogicalInput::Key {
                    key: egui::Key::ArrowRight,
                    physical_key: Some(egui::Key::ArrowRight),
                },
                true,
            );
            input.record_synthetic_logical_input(
                source,
                old_registration,
                super::SyntheticLogicalInput::Primary {
                    owner: egui::Id::unique("pointer-track"),
                },
                true,
            );
            input.unregister_hwnd(hwnd);
        }
        // Logical retirement removes the old egui state. Reusing its ID is a
        // different lifetime, so the former lifetime has nothing to release.
        ctx.run_ui(raw_input(egui::ViewportId::ROOT, 4.0, true), |ui| {
            ui.ctx().approve_viewport_retirement(old_registration);
        })
        .drop_without_applying_deltas();
        assert!(ctx.viewport_registration(viewport).is_none());
        ctx.run_ui(raw_input(egui::ViewportId::ROOT, 5.0, true), |ui| {
            ui.ctx()
                .show_viewport_deferred(viewport, Default::default(), |_, _| {});
        })
        .drop_without_applying_deltas();
        assert_ne!(ctx.viewport_registration(viewport), Some(old_registration));
        state().lock().unwrap().register_hwnd(hwnd, viewport);
        let mut reopened = raw_input(viewport, 6.0, true);
        reopened.events = vec![
            key(egui::Key::ArrowRight, true),
            egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        let new_events = reopened.events.clone();
        plugin.inject_logical_releases(&ctx, &mut reopened);
        assert_eq!(
            reopened.events, new_events,
            "old logical releases cannot enter a reopened registration"
        );
        ctx.begin_pass(reopened);
        assert!(ctx.input(|input| input.key_down(egui::Key::ArrowRight)));
        assert!(ctx.input(|input| input.pointer.primary_down()));
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn terminal_synthetic_input_is_consumed_once_before_physical_takeover_and_real_discard() {
        let _serial = lock_test_input();
        for retire_before_takeover in [false, true] {
            clear_test_synthetic_input();
            let ctx = egui::Context::default();
            ctx.add_plugin(SyntheticInputPlugin::default());
            let widget_id = egui::Id::unique("terminal-pointer-widget");
            let rect = egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(110.0, 60.0));
            let pointer = |pressed| egui::Event::PointerButton {
                pos: rect.center(),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let key = |pressed| egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: Some(egui::Key::ArrowRight),
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let draw =
                |ui: &mut egui::Ui| ui.interact(rect, widget_id, egui::Sense::click_and_drag());
            ctx.run_ui(raw_input(egui::ViewportId::ROOT, 0.9, true), |ui| {
                draw(ui);
            })
            .drop_without_applying_deltas();
            let registration = ctx.viewport_registration(egui::ViewportId::ROOT).unwrap();
            let mut first = raw_input(egui::ViewportId::ROOT, 1.0, true);
            first.events = vec![key(true), pointer(true)];
            ctx.run_ui(first, |ui| {
                let response = draw(ui);
                assert!(response.is_pointer_button_down_on());
            })
            .drop_without_applying_deltas();
            let old_subclass = {
                let mut input = state().lock().unwrap();
                input.register_hwnd(0x870, egui::ViewportId::ROOT);
                let source = super::SyntheticRoutingTarget {
                    hwnd: 0x870,
                    viewport: egui::ViewportId::ROOT,
                };
                input.record_synthetic_logical_input(
                    source,
                    registration,
                    super::SyntheticLogicalInput::Primary { owner: widget_id },
                    true,
                );
                input.record_synthetic_logical_input(
                    source,
                    registration,
                    super::SyntheticLogicalInput::Key {
                        key: egui::Key::ArrowRight,
                        physical_key: Some(egui::Key::ArrowRight),
                    },
                    true,
                );
                let old = input
                    .installed_hwnds
                    .registration(0x870)
                    .unwrap()
                    .identity();
                if retire_before_takeover {
                    input.unregister_hwnd(0x870);
                    input.register_hwnd(0x870, egui::ViewportId::ROOT);
                }
                old
            };
            let mut takeover = raw_input(egui::ViewportId::ROOT, 1.01, true);
            takeover.events = vec![key(true), pointer(true)];
            let mut passes = 0;
            ctx.run_ui(takeover, |ui| {
                passes += 1;
                let response = draw(ui);
                assert!(
                    !response.clicked(),
                    "terminal cancellation must not commit a short click"
                );
                assert!(
                    !response.drag_stopped(),
                    "terminal cancellation must not finish a drag"
                );
                assert!(ui.input(|input| input.pointer.primary_down()));
                assert!(ui.input(|input| input.key_down(egui::Key::ArrowRight)));
                if passes == 1 {
                    ui.ctx()
                        .request_discard("terminal input ownership regression");
                }
            })
            .drop_without_applying_deltas();
            assert_eq!(passes, 2, "exercise egui's actual RawInput::take replay");
            {
                let mut input = state().lock().unwrap();
                if !retire_before_takeover {
                    input.unregister_hwnd(0x870);
                    input.register_hwnd(0x870, egui::ViewportId::ROOT);
                }
                assert_eq!(
                    input.unregister_subclass(0x870, old_subclass.subclass_id()),
                    None
                );
            }
            ctx.run_ui(raw_input(egui::ViewportId::ROOT, 1.02, true), |ui| {
                let response = draw(ui);
                assert!(ui.input(|input| input.pointer.primary_down()));
                assert!(ui.input(|input| input.key_down(egui::Key::ArrowRight)));
                assert!(!response.clicked() && !response.drag_stopped());
            })
            .drop_without_applying_deltas();
            let mut released = raw_input(egui::ViewportId::ROOT, 1.03, true);
            released.events = vec![key(false), pointer(false)];
            let mut committed = false;
            ctx.run_ui(released, |ui| {
                committed |= draw(ui).clicked();
            })
            .drop_without_applying_deltas();
            assert!(
                committed,
                "the successor's real physical click still completes normally"
            );
        }
    }

    fn synthetic_key_event(key: egui::Key, pressed: bool, repeat: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn prepare_key_delivery(
        ctx: &egui::Context,
        target: super::SyntheticRoutingTarget,
        time: f64,
        events: Vec<egui::Event>,
    ) {
        ctx.plugin::<SyntheticInputPlugin>().lock().prepared = Some(super::Arc::new(
            super::Mutex::new(super::PreparedSyntheticFrame {
                frame_nr: time as u64,
                time_key: super::RawInputTimeKey::from(Some(time)),
                raw_input_time: Some(time),
                batches: vec![super::SyntheticViewportBatch {
                    target,
                    events: events.into_iter().map(prepared_key).collect(),
                }],
                hold_attributions: Vec::new(),
                delivered_viewports: Vec::new(),
                final_modifiers: egui::Modifiers::NONE,
                armed: true,
                #[cfg(windows)]
                pointer_delivery: super::PreparedSyntheticPointerDelivery::Absent,
            }),
        ));
    }

    #[cfg(all(windows, feature = "test-script"))]
    fn prepare_test_script_tap(
        target: super::SyntheticRoutingTarget,
        op: u64,
    ) -> SyntheticInputPlugin {
        arm_test_synthetic_input(target.hwnd, target.viewport);
        let now = Instant::now();
        enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            now,
            SyntheticNavigationKey::Right,
            SyntheticModifiers::default(),
        ));
        enqueue_test_synthetic_command(
            SyntheticKeyCommand::up(now, SyntheticNavigationKey::Right).with_test_script_op(op),
        );
        let mut root = raw_input(egui::ViewportId::ROOT, 1.0, true);
        root.viewports.entry(target.viewport).or_default().focused = Some(true);
        let mut plugin = SyntheticInputPlugin::default();
        plugin.prepare_root(&root);
        let frame = plugin.prepared.as_ref().unwrap().lock().unwrap();
        assert_eq!(frame.batches.len(), 1);
        assert_eq!(frame.batches[0].target, target);
        let events = &frame.batches[0].events;
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].test_script_op, 0);
        assert_eq!(events[1].phase, super::SyntheticKeyPhase::Up);
        assert_eq!(events[1].test_script_op, op);
        drop(frame);
        plugin
    }

    #[cfg(all(windows, feature = "test-script"))]
    #[test]
    fn test_script_key_up_rejected_by_admission_does_not_complete() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        for already_held in [false, true] {
            let ctx = egui::Context::default();
            let physical = synthetic_key_event(egui::Key::ArrowRight, true, false);
            if already_held {
                let mut prior = raw_input(egui::ViewportId::ROOT, 0.5, true);
                prior.events.push(physical.clone());
                ctx.run_ui(prior, |_| {}).drop_without_applying_deltas();
            }
            let mut plugin = prepare_test_script_tap(
                super::SyntheticRoutingTarget {
                    hwnd: 0x891,
                    viewport: egui::ViewportId::ROOT,
                },
                1,
            );
            crate::test_script::observation::with_input_release_observer_for_test(|releases| {
                let mut input = raw_input(egui::ViewportId::ROOT, 1.0, true);
                if !already_held {
                    input.events.push(physical.clone());
                }
                let physical_events = input.events.clone();
                plugin.inject_prepared(&ctx, &mut input);
                assert_eq!(input.events, physical_events);
                assert!(releases().is_empty());
                // Discard replay cannot acquire a rejected tap after the physical edge vanishes.
                let mut replay = raw_input(egui::ViewportId::ROOT, 1.0, true);
                plugin.inject_prepared(&ctx, &mut replay);
                assert!(replay.events.is_empty());
                assert!(releases().is_empty());
            });
        }
    }

    #[cfg(all(windows, feature = "test-script"))]
    #[test]
    fn test_script_key_up_retired_hwnd_does_not_complete_for_same_viewport_successor() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let ctx = egui::Context::default();
        let viewport = egui::ViewportId::ROOT;
        let old = super::SyntheticRoutingTarget {
            hwnd: 0x892,
            viewport,
        };
        let successor = super::SyntheticRoutingTarget {
            hwnd: 0x893,
            viewport,
        };
        let mut plugin = prepare_test_script_tap(old, 1);
        // Two HWND transports can name one viewport. Retirement must remove both the old
        // Up and its operation, while a surviving transport remains independently deliverable.
        {
            let mut frame = plugin.prepared.as_ref().unwrap().lock().unwrap();
            let mut events = frame.batches[0].events.clone();
            events[1].test_script_op = 2;
            frame.batches.push(super::SyntheticViewportBatch {
                target: successor,
                events,
            });
        }
        {
            let mut input = state().lock().unwrap();
            input.register_hwnd(successor.hwnd, viewport);
            assert_eq!(input.unregister_hwnd(old.hwnd), Some(viewport));
        }
        crate::test_script::observation::with_input_release_observer_for_test(|releases| {
            let mut input = raw_input(viewport, 1.0, true);
            plugin.inject_prepared(&ctx, &mut input);
            assert_eq!(input.events.len(), 2);
            assert_eq!(releases(), vec![2], "retired op 1 must remain incomplete");
        });
    }

    #[cfg(all(windows, feature = "test-script"))]
    #[test]
    fn test_script_key_up_completes_only_in_its_child_raw_input() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let child = egui::ViewportId::from_hash_of("test-script-up-child");
        let sibling = egui::ViewportId::from_hash_of("test-script-up-sibling");
        let ctx = synthetic_test_context(&[child, sibling]);
        let mut plugin = prepare_test_script_tap(
            super::SyntheticRoutingTarget {
                hwnd: 0x894,
                viewport: child,
            },
            1,
        );
        crate::test_script::observation::with_input_release_observer_for_test(|releases| {
            for viewport in [egui::ViewportId::ROOT, sibling] {
                let mut input = raw_input(viewport, 1.0, true);
                plugin.inject_prepared(&ctx, &mut input);
                assert!(input.events.is_empty());
                assert!(releases().is_empty());
            }
            let mut input = raw_input(child, 1.0, true);
            plugin.inject_prepared(&ctx, &mut input);
            assert_eq!(input.events.len(), 2);
            assert_eq!(releases(), vec![1]);
        });
    }

    #[cfg(all(windows, feature = "test-script"))]
    #[test]
    fn test_script_key_up_discard_replay_notifies_exactly_once() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let ctx = egui::Context::default();
        ctx.add_plugin(prepare_test_script_tap(
            super::SyntheticRoutingTarget {
                hwnd: 0x895,
                viewport: egui::ViewportId::ROOT,
            },
            1,
        ));
        crate::test_script::observation::with_input_release_observer_for_test(|releases| {
            let mut passes = 0;
            ctx.run_ui(raw_input(egui::ViewportId::ROOT, 1.0, true), |ui| {
                passes += 1;
                assert!(ui.input(|input| input.events.iter().any(|event| matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::ArrowRight,
                        pressed: false,
                        ..
                    }
                ))));
                assert_eq!(releases(), vec![1]);
                if passes == 1 {
                    ui.ctx().request_discard("test-script Up replay");
                }
            })
            .drop_without_applying_deltas();
            assert_eq!(passes, 2);
            assert_eq!(releases(), vec![1]);
        });
    }

    #[test]
    #[expect(
        deprecated,
        reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
    )]
    fn synthetic_key_physical_takeover_survives_repeat_up_and_native_recreation() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let ctx = egui::Context::default();
        ctx.add_plugin(SyntheticInputPlugin::default());
        crate::ime_focus::install_ime_input_policy(&ctx);
        let viewport = egui::ViewportId::ROOT;
        let source = super::SyntheticRoutingTarget {
            hwnd: 0x871,
            viewport,
        };
        state().lock().unwrap().register_hwnd(source.hwnd, viewport);
        prepare_key_delivery(
            &ctx,
            source,
            1.0,
            vec![
                synthetic_key_event(egui::Key::ArrowRight, true, false),
                synthetic_key_event(egui::Key::ArrowLeft, true, false),
            ],
        );
        let mut first = raw_input(viewport, 1.0, true);
        first.events = vec![
            synthetic_key_event(egui::Key::A, true, false),
            egui::Event::Ime(egui::ImeEvent::Enabled),
        ];
        ctx.run_ui(first, |ui| {
            assert!(ui.input(|input| input.key_down(egui::Key::ArrowRight)
                && input.key_down(egui::Key::ArrowLeft)));
        })
        .drop_without_applying_deltas();
        prepare_key_delivery(
            &ctx,
            source,
            2.0,
            vec![
                synthetic_key_event(egui::Key::ArrowRight, true, true),
                synthetic_key_event(egui::Key::ArrowRight, false, false),
            ],
        );
        let mut takeover = raw_input(viewport, 2.0, true);
        takeover.events = vec![
            synthetic_key_event(egui::Key::ArrowRight, true, false),
            egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "継続".into(),
                active_range_chars: None,
            }),
        ];
        let mut passes = 0;
        ctx.run_ui(takeover, |ui| {
            passes += 1;
            assert!(ui.input(|input| input.key_down(egui::Key::ArrowRight)));
            if passes == 1 {
                let right = ui.input(|input| {
                    input
                        .raw
                        .events
                        .iter()
                        .filter_map(|event| match event {
                            egui::Event::Key {
                                key: egui::Key::ArrowRight,
                                pressed,
                                repeat,
                                ..
                            } => Some((*pressed, *repeat)),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                });
                assert_eq!(
                    right,
                    [(false, false), (true, false)],
                    "old owner ends before the fresh physical Down"
                );
                ui.ctx().request_discard("synthetic key physical handoff");
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(passes, 2);
        {
            let mut input = state().lock().unwrap();
            input.unregister_hwnd(source.hwnd);
            input.register_hwnd(source.hwnd, viewport);
        }
        // No replacement Down is supplied: the previous physical level itself
        // must survive, while the unrelated synthetic key ends normally.
        ctx.run_ui(raw_input(viewport, 3.0, true), |ui| {
            assert!(ui.input(
                |input| input.key_down(egui::Key::ArrowRight) && input.key_down(egui::Key::A)
            ));
            assert!(!ui.input(|input| input.key_down(egui::Key::ArrowLeft)));
            assert!(crate::ime_focus::ime_input_active_in_viewport(
                ui.ctx(),
                viewport
            ));
        })
        .drop_without_applying_deltas();
        // A later old timeline repeat/Up cannot reacquire terminal authority.
        prepare_key_delivery(
            &ctx,
            source,
            4.0,
            vec![
                synthetic_key_event(egui::Key::ArrowRight, true, true),
                synthetic_key_event(egui::Key::ArrowRight, false, false),
            ],
        );
        ctx.run_ui(raw_input(viewport, 4.0, true), |ui| {
            assert!(ui.input(|input| {
                input
                    .raw
                    .events
                    .iter()
                    .all(|event| !matches!(event, egui::Event::Key { .. }))
            }));
            assert!(ui.input(|input| input.key_down(egui::Key::ArrowRight)));
        })
        .drop_without_applying_deltas();
        let mut up = raw_input(viewport, 5.0, true);
        up.events
            .push(synthetic_key_event(egui::Key::ArrowRight, false, false));
        ctx.run_ui(up, |ui| {
            assert!(!ui.input(|input| input.key_down(egui::Key::ArrowRight)))
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn synthetic_key_down_cannot_acquire_a_retained_physical_key() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let ctx = egui::Context::default();
        ctx.add_plugin(SyntheticInputPlugin::default());
        let source = super::SyntheticRoutingTarget {
            hwnd: 0x872,
            viewport: egui::ViewportId::ROOT,
        };
        state()
            .lock()
            .unwrap()
            .register_hwnd(source.hwnd, source.viewport);
        let mut physical = raw_input(source.viewport, 1.0, true);
        physical
            .events
            .push(synthetic_key_event(egui::Key::ArrowRight, true, false));
        ctx.run_ui(physical, |_| {}).drop_without_applying_deltas();
        prepare_key_delivery(
            &ctx,
            source,
            2.0,
            vec![synthetic_key_event(egui::Key::ArrowRight, true, false)],
        );
        let mut passes = 0;
        ctx.run_ui(raw_input(source.viewport, 2.0, true), |ui| {
            passes += 1;
            assert!(ui.input(|input| input.key_down(egui::Key::ArrowRight)));
            assert!(ui.input(|input| {
                input
                    .raw
                    .events
                    .iter()
                    .all(|event| !matches!(event, egui::Event::Key { .. }))
            }));
            if passes == 1 {
                ui.ctx().request_discard("physical key already owns level");
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(passes, 2);
        state().lock().unwrap().unregister_hwnd(source.hwnd);
        ctx.run_ui(raw_input(source.viewport, 3.0, true), |ui| {
            assert!(ui.input(|input| input.key_down(egui::Key::ArrowRight)))
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn synthetic_key_physical_tap_rejection_is_stable_through_discard() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let ctx = egui::Context::default();
        ctx.add_plugin(SyntheticInputPlugin::default());
        let source = super::SyntheticRoutingTarget {
            hwnd: 0x873,
            viewport: egui::ViewportId::ROOT,
        };
        state()
            .lock()
            .unwrap()
            .register_hwnd(source.hwnd, source.viewport);
        prepare_key_delivery(
            &ctx,
            source,
            1.0,
            vec![synthetic_key_event(egui::Key::ArrowRight, true, false)],
        );
        let mut physical = raw_input(source.viewport, 1.0, true);
        physical.events = vec![
            synthetic_key_event(egui::Key::ArrowRight, true, false),
            synthetic_key_event(egui::Key::ArrowRight, false, false),
        ];
        let mut passes = 0;
        ctx.run_ui(physical, |ui| {
            passes += 1;
            assert!(!ui.input(|input| input.key_down(egui::Key::ArrowRight)));
            if passes == 1 {
                ui.ctx()
                    .request_discard("physical tap cannot become a synthetic hold");
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(passes, 2);
        // A fresh synthetic operation can acquire the now idle key normally.
        prepare_key_delivery(
            &ctx,
            source,
            2.0,
            vec![synthetic_key_event(egui::Key::ArrowRight, true, false)],
        );
        ctx.run_ui(raw_input(source.viewport, 2.0, true), |ui| {
            assert!(ui.input(|input| input.key_down(egui::Key::ArrowRight)))
        })
        .drop_without_applying_deltas();
        prepare_key_delivery(
            &ctx,
            source,
            3.0,
            vec![synthetic_key_event(egui::Key::ArrowRight, false, false)],
        );
        ctx.run_ui(raw_input(source.viewport, 3.0, true), |ui| {
            assert!(!ui.input(|input| input.key_down(egui::Key::ArrowRight)))
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn synthetic_key_takeover_keeps_other_registration_authority() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let child = egui::ViewportId::from_hash_of("synthetic-key-sibling");
        let ctx = synthetic_test_context(&[child]);
        let root = ctx.viewport_registration(egui::ViewportId::ROOT).unwrap();
        let sibling = ctx.viewport_registration(child).unwrap();
        let slot = super::SyntheticLogicalInput::Key {
            key: egui::Key::ArrowRight,
            physical_key: Some(egui::Key::ArrowRight),
        };
        let mut input = state().lock().unwrap();
        for (hwnd, registration) in [(0x874, root), (0x875, sibling)] {
            input.record_synthetic_logical_input(
                super::SyntheticRoutingTarget {
                    hwnd,
                    viewport: registration.viewport_id(),
                },
                registration,
                slot,
                true,
            );
        }
        input.relinquish_synthetic_keys(root, &[egui::Key::ArrowRight]);
        assert_eq!(
            input.take_synthetic_logical_terminations(root.viewport_id(), |_| true),
            [(root, slot)]
        );
        assert!(
            input
                .take_synthetic_logical_terminations(child, |_| true)
                .is_empty()
        );
        assert!(input.admit_synthetic_key(
            super::SyntheticRoutingTarget {
                hwnd: 0x875,
                viewport: child
            },
            sibling,
            &prepared_key(synthetic_key_event(egui::Key::ArrowRight, false, false)),
            true
        ));
    }

    #[test]
    fn synthetic_key_rejected_old_up_keeps_equal_new_up_through_discard() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let ctx = egui::Context::default();
        ctx.add_plugin(SyntheticInputPlugin::default());
        let source = super::SyntheticRoutingTarget {
            hwnd: 0x876,
            viewport: egui::ViewportId::ROOT,
        };
        state()
            .lock()
            .unwrap()
            .register_hwnd(source.hwnd, source.viewport);
        prepare_key_delivery(
            &ctx,
            source,
            1.0,
            vec![synthetic_key_event(egui::Key::ArrowRight, true, false)],
        );
        ctx.run_ui(raw_input(source.viewport, 1.0, true), |_| {})
            .drop_without_applying_deltas();
        for (time, pressed) in [(2.0, true), (3.0, false)] {
            let mut physical = raw_input(source.viewport, time, true);
            physical
                .events
                .push(synthetic_key_event(egui::Key::ArrowRight, pressed, false));
            ctx.run_ui(physical, |_| {}).drop_without_applying_deltas();
        }
        prepare_key_delivery(
            &ctx,
            source,
            4.0,
            vec![
                synthetic_key_event(egui::Key::ArrowRight, false, false),
                synthetic_key_event(egui::Key::ArrowRight, true, false),
                synthetic_key_event(egui::Key::ArrowRight, false, false),
            ],
        );
        let mut passes = 0;
        ctx.run_ui(raw_input(source.viewport, 4.0, true), |ui| {
            passes += 1;
            assert!(
                !ui.input(|input| input.key_down(egui::Key::ArrowRight)),
                "pass={passes}: the fresh hold must retain its own Up"
            );
            assert_eq!(
                ui.input(|input| input
                    .raw
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::Key { pressed, .. } => Some(*pressed),
                        _ => None,
                    })
                    .collect::<Vec<_>>()),
                [true, false]
            );
            if passes == 1 {
                ui.ctx()
                    .request_discard("distinct old/new Up have equal payloads");
            }
        })
        .drop_without_applying_deltas();
        assert_eq!(passes, 2);
    }

    #[cfg(windows)]
    #[test]
    fn synthetic_pointer_down_cannot_acquire_a_retained_physical_button() {
        let _serial = lock_test_input();
        let ctx = egui::Context::default();
        let viewport = egui::ViewportId::ROOT;
        let mut retained = raw_input(viewport, 1.0, true);
        retained.events.push(egui::Event::PointerButton {
            pos: egui::pos2(50.0, 30.0),
            button: egui::PointerButton::Secondary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        ctx.begin_pass(retained);
        ctx.end_pass().drop_without_applying_deltas();
        let backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _backend_scope = backend.enter(&ctx, viewport, 0x880);
        let witness = eframe::miv_test_script_window_witness::active().unwrap();
        let owner = SyntheticPointerOwner {
            identity: crate::test_script::TestScriptWindowIdentity::Root {
                context_serial: 81,
                hwnd: 0x880,
                backend_token: witness.token(),
            },
            items_generation: 7,
        };
        let step = pointer_step(
            owner.clone(),
            19,
            19 << 32,
            SyntheticPointerStepKind::Down {
                point: egui::pos2(50.0, 30.0),
            },
        );
        state().lock().unwrap().synthetic.pointer =
            SyntheticPointerTransaction::Prepared(step.clone());
        let _show = crate::test_script::pointer_input::enter_show(Some(
            crate::test_script::pointer_input::ShowOwner {
                identity: owner.identity,
                items_generation: owner.items_generation,
            },
        ));
        let mut plugin = SyntheticInputPlugin {
            prepared: Some(super::Arc::new(super::Mutex::new(PreparedSyntheticFrame {
                frame_nr: 1,
                time_key: super::RawInputTimeKey::from(Some(1.01)),
                raw_input_time: Some(1.01),
                batches: Vec::new(),
                hold_attributions: Vec::new(),
                delivered_viewports: Vec::new(),
                final_modifiers: egui::Modifiers::NONE,
                armed: true,
                pointer_delivery: PreparedSyntheticPointerDelivery::Pending(
                    PreparedSyntheticPointerStep {
                        raw_frame: 1,
                        raw_time_bits: 1.01_f64.to_bits(),
                        step,
                    },
                ),
            }))),
            ..Default::default()
        };
        let mut input = raw_input(viewport, 1.01, true);
        plugin.inject_prepared_pointer(&ctx, &mut input);
        assert!(input.events.is_empty());
        assert!(matches!(
            plugin.issues.front(),
            Some(SyntheticInputIssue::PointerPhysicalInputMixed { .. })
        ));
        assert!(ctx.input(|input| input.pointer.secondary_down()));
        assert!(!ctx.input(|input| input.pointer.primary_down()));
    }

    #[test]
    fn unregistered_hwnd_edge_is_explicitly_routed_to_root() {
        let mut input = KeyInputState::default();
        let (edge, should_log) = input.enqueue_raw_edge(0x301, raw_edge(0x27, true));

        assert_eq!(edge.source_hwnd, 0x301);
        assert_eq!(edge.source_viewport, egui::ViewportId::ROOT);
        assert!(should_log);
        assert_eq!(input.pending.pop_front(), Some(edge));
        let (_, should_log_again) = input.enqueue_raw_edge(0x301, raw_edge(0x27, false));
        assert!(!should_log_again, "one diagnostic per unregistered HWND");
    }

    #[test]
    fn synthetic_timeline_fans_out_the_same_order_to_win32_and_egui() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let viewport = egui::ViewportId::from_hash_of("synthetic-child");
        let hwnd = 0x401;
        arm_test_synthetic_input(hwnd, viewport);
        assert!(set_test_synthetic_repeat(Duration::from_millis(100), 20.0));
        let start = Instant::now() - Duration::from_millis(500);
        enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            start,
            SyntheticNavigationKey::Right,
            SyntheticModifiers::default(),
        ));
        enqueue_test_synthetic_command(SyntheticKeyCommand::up(
            start + Duration::from_millis(160),
            SyntheticNavigationKey::Right,
        ));

        let ctx = synthetic_test_context(&[viewport]);
        let mut plugin = SyntheticInputPlugin::default();
        let mut root = raw_input(egui::ViewportId::ROOT, 1.0, true);
        root.viewports.entry(viewport).or_default().focused = Some(true);
        run_input_hook(&ctx, &mut plugin, &mut root);
        assert!(root.events.is_empty());
        let mut child = raw_input(viewport, 1.0, true);
        run_input_hook(&ctx, &mut plugin, &mut child);

        let edges: Vec<_> = state()
            .lock()
            .expect("key input state poisoned")
            .pending
            .iter()
            .copied()
            .collect();
        assert_eq!(edges.len(), 4);
        assert_eq!(
            edges.iter().map(|edge| edge.pressed).collect::<Vec<_>>(),
            [true, true, true, false]
        );
        assert_eq!(
            edges.iter().map(|edge| edge.repeat).collect::<Vec<_>>(),
            [false, true, true, false]
        );
        assert!(edges.iter().all(|edge| edge.source_hwnd == hwnd));
        assert!(edges.iter().all(|edge| edge.source_viewport == viewport));

        let egui_edges: Vec<_> = child
            .events
            .iter()
            .filter_map(|event| match event {
                egui::Event::Key {
                    key,
                    pressed,
                    repeat,
                    ..
                } => Some((*key, *pressed, *repeat)),
                _ => None,
            })
            .collect();
        assert_eq!(egui_edges.len(), edges.len());
        assert_eq!(
            egui_edges.iter().map(|edge| edge.1).collect::<Vec<_>>(),
            edges.iter().map(|edge| edge.pressed).collect::<Vec<_>>()
        );
        assert!(
            egui_edges
                .iter()
                .all(|edge| edge.0 == egui::Key::ArrowRight)
        );
        assert!(egui_edges.iter().all(|edge| !edge.2));
    }

    #[test]
    fn synthetic_backspace_uses_the_parent_navigation_key() {
        let key = SyntheticNavigationKey::Backspace;
        assert_eq!(key.physical_slot(), PhysicalKeySlot::new(0x08, false));
        assert_eq!(key.scan_code(), 0x0E);
        assert_eq!(key.egui_key(), egui::Key::Backspace);
    }

    #[test]
    fn disarmed_level_reads_the_callers_own_os_source() {
        // The subclass proc stamps edge modifiers with `GetKeyState` so they
        // describe the message being processed, while held-key readers want
        // `GetAsyncKeyState`. Routing both through one hard-coded OS call would
        // silently give queued edges the modifier state at drain time instead.
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;

        let mut consulted = 0_u32;
        let level = physical_key_down_from_test_reader(PhysicalKeySlot::new(0x27, true), || {
            consulted += 1;
            true
        });
        assert!(level, "the disarmed path must return the caller's OS level");
        assert_eq!(consulted, 1, "the caller's OS source must be the only one");

        // Once armed, the timeline replaces the OS source entirely.
        arm_test_synthetic_input(0x403, egui::ViewportId::ROOT);
        let mut armed_consulted = 0_u32;
        let armed_level =
            physical_key_down_from_test_reader(PhysicalKeySlot::new(0x27, true), || {
                armed_consulted += 1;
                true
            });
        assert!(!armed_level, "no synthetic key is held yet");
        assert_eq!(
            armed_consulted, 0,
            "an armed timeline must not consult the OS"
        );
    }

    #[test]
    fn locked_keyboard_defaults_to_released_even_after_synthetic_clear_and_reset() {
        let _serial = lock_test_input();
        let slot = PhysicalKeySlot::new(0x11, false);
        let released = || {
            let mut consulted = false;
            assert!(!physical_key_down_from(slot, || {
                consulted = true;
                true
            }));
            assert!(
                !consulted,
                "the default test keyboard must not consult the OS"
            );
            assert!(!physical_key_down(slot));
        };
        released();
        assert!(!materialize_test_synthetic_input(Instant::now(), |_| Some(true)).armed);
        arm_test_synthetic_input(0x403, egui::ViewportId::ROOT);
        clear_test_synthetic_input();
        released();
        super::reset_test_input_state();
        released();

        // The plumbing helper's opt-in is scoped, including during unwinding.
        assert!(physical_key_down_from_test_reader(slot, || true));
        released();
        let panic = std::panic::catch_unwind(|| {
            physical_key_down_from_test_reader(slot, || panic!("injected reader panic"))
        });
        assert!(panic.is_err());
        released();
    }

    #[test]
    #[should_panic(expected = "test keyboard read requires lock_test_input()")]
    fn unlocked_keyboard_read_requires_its_own_test_input_lock() {
        physical_key_down_from(PhysicalKeySlot::new(0x11, false), || {
            panic!("an unlocked test must be rejected before consulting the OS")
        });
    }

    #[test]
    fn nested_input_guards_preserve_synthetic_keys_until_the_last_lease_drops() {
        for first_guard_drops_first in [false, true] {
            let first = lock_test_input();
            arm_test_synthetic_input(0x403, egui::ViewportId::ROOT);
            let start = Instant::now();
            enqueue_test_synthetic_command(SyntheticKeyCommand::down(
                start,
                SyntheticNavigationKey::Down,
                SyntheticModifiers::default(),
            ));
            materialize_test_synthetic_input(start, |_| Some(true));
            let slot = PhysicalKeySlot::new(0x28, false);
            assert!(physical_key_down(slot));

            let second = lock_test_input();
            assert!(
                physical_key_down(slot),
                "nested acquisition must not reset input"
            );
            if first_guard_drops_first {
                drop(first);
                assert!(
                    physical_key_down(slot),
                    "the newer lease still owns the scope"
                );
                drop(second);
            } else {
                drop(second);
                assert!(
                    physical_key_down(slot),
                    "the original lease still owns the scope"
                );
                drop(first);
            }
            assert!(
                std::panic::catch_unwind(|| physical_key_down(slot)).is_err(),
                "last-lease drop must revoke this thread's keyboard access"
            );

            let _fresh = lock_test_input();
            assert!(
                !physical_key_down(slot),
                "the next scope starts with released keys"
            );
        }
    }

    #[test]
    fn another_threads_input_lock_does_not_authorize_keyboard_reads() {
        let _serial = lock_test_input();
        // Even an armed timeline owned by another test must not hide a missing lock.
        arm_test_synthetic_input(0x403, egui::ViewportId::ROOT);
        let panic = std::thread::spawn(|| {
            std::panic::catch_unwind(|| physical_key_down(PhysicalKeySlot::new(0x11, false)))
                .expect_err("the helper thread does not own the input lock")
        })
        .join()
        .expect("the helper catches the expected keyboard assertion");
        let message = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .expect("keyboard assertion has a string panic message");
        assert!(message.contains("test keyboard read requires lock_test_input()"));
    }

    #[test]
    fn synthetic_level_stays_down_between_edges_and_across_frames() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        arm_test_synthetic_input(0x402, egui::ViewportId::ROOT);
        let start = Instant::now();
        enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            start,
            SyntheticNavigationKey::Down,
            SyntheticModifiers {
                ctrl: true,
                shift: false,
                alt: false,
            },
        ));
        let down = materialize_test_synthetic_input(start, |_| Some(true));
        assert_eq!(down.events.len(), 1);
        assert!(down.events[0].modifiers.ctrl);
        assert!(down.final_modifiers.ctrl);
        assert!(physical_key_down(PhysicalKeySlot::new(0x28, false)));
        assert!(physical_key_down(PhysicalKeySlot::new(0x11, false)));

        begin_frame();
        let between =
            materialize_test_synthetic_input(start + Duration::from_millis(100), |_| Some(true));
        assert!(between.events.is_empty());
        begin_frame();
        assert!(physical_key_down(PhysicalKeySlot::new(0x28, false)));
        assert!(physical_key_down(PhysicalKeySlot::new(0x11, false)));

        let repeats =
            materialize_test_synthetic_input(start + Duration::from_millis(300), |_| Some(true));
        assert!(repeats.events.iter().all(|event| event.repeat));
        begin_frame();
        assert!(physical_key_down(PhysicalKeySlot::new(0x28, false)));

        enqueue_test_synthetic_command(SyntheticKeyCommand::up(
            start + Duration::from_millis(400),
            SyntheticNavigationKey::Down,
        ));
        materialize_test_synthetic_input(start + Duration::from_millis(400), |_| Some(true));
        assert!(!physical_key_down(PhysicalKeySlot::new(0x28, false)));
        assert!(!physical_key_down(PhysicalKeySlot::new(0x11, false)));
    }

    #[test]
    fn synthetic_materialize_catches_up_all_repeats_after_a_long_sleep() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        arm_test_synthetic_input(0x403, egui::ViewportId::ROOT);
        let start = Instant::now();
        enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            start,
            SyntheticNavigationKey::PageDown,
            SyntheticModifiers::default(),
        ));
        materialize_test_synthetic_input(start, |_| Some(true));
        let first_repeat =
            materialize_test_synthetic_input(start + Duration::from_millis(250), |_| Some(true));
        assert_eq!(first_repeat.events.len(), 1);

        let caught_up =
            materialize_test_synthetic_input(start + Duration::from_millis(710), |_| Some(true));
        assert_eq!(caught_up.events.len(), 13);
        assert!(caught_up.events.iter().all(|event| event.repeat));
        assert!(
            caught_up
                .events
                .windows(2)
                .all(|pair| pair[0].at < pair[1].at)
        );
    }

    #[test]
    fn synthetic_hold_facts_report_levels_edges_and_accumulated_repeats() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let viewport = egui::ViewportId::from_hash_of("synthetic-facts");
        arm_test_synthetic_input(0x409, viewport);
        assert!(set_test_synthetic_repeat(Duration::from_millis(250), 30.0));
        let start = Instant::now();
        enqueue_test_synthetic_command(
            SyntheticKeyCommand::down(
                start,
                SyntheticNavigationKey::Right,
                SyntheticModifiers::default(),
            )
            .with_hold_id(7),
        );

        let down = materialize_test_synthetic_input(start, |_| Some(true));
        assert!(down.facts.iter().any(|fact| matches!(
            fact,
            SyntheticInputFact::HoldBegin {
                hold_id: 7,
                key: SyntheticNavigationKey::Right,
                target,
                repeat_delay,
                repeat_hz,
            } if target.viewport == viewport
                && *repeat_delay == Duration::from_millis(250)
                && (*repeat_hz - 30.0).abs() < 0.000_001
        )));
        assert!(down.facts.iter().any(|fact| matches!(
            fact,
            SyntheticInputFact::FrameInput {
                hold_id: 7,
                held: true,
                edge_count: 1,
                materialized_in_frame: 0,
            }
        )));

        let between =
            materialize_test_synthetic_input(start + Duration::from_millis(100), |_| Some(true));
        assert_eq!(
            between.facts,
            [SyntheticInputFact::FrameInput {
                hold_id: 7,
                held: true,
                edge_count: 0,
                materialized_in_frame: 0,
            }]
        );

        let accumulated =
            materialize_test_synthetic_input(start + Duration::from_millis(710), |_| Some(true));
        assert!(accumulated.facts.iter().any(|fact| matches!(
            fact,
            SyntheticInputFact::FrameInput {
                hold_id: 7,
                held: true,
                edge_count,
                materialized_in_frame,
            } if *edge_count > 1 && *materialized_in_frame > 1
        )));

        enqueue_test_synthetic_command(
            SyntheticKeyCommand::up(
                start + Duration::from_millis(711),
                SyntheticNavigationKey::Right,
            )
            .with_hold_id(7),
        );
        let released =
            materialize_test_synthetic_input(start + Duration::from_millis(711), |_| Some(true));
        assert!(released.facts.iter().any(|fact| matches!(
            fact,
            SyntheticInputFact::HoldEnd {
                hold_id: 7,
                down_count: 1,
                repeat_count,
                up_count: 1,
            } if *repeat_count > 1
        )));
        assert!(released.facts.iter().any(|fact| matches!(
            fact,
            SyntheticInputFact::FrameInput {
                hold_id: 7,
                held: false,
                edge_count: 1,
                ..
            }
        )));
    }

    #[test]
    fn synthetic_targeted_key_rejects_routing_changes_without_delivery_or_retry() {
        let expected = super::SyntheticRoutingTarget {
            hwnd: 101,
            viewport: egui::ViewportId::ROOT,
        };
        let child = egui::ViewportId::from_hash_of("targeted_key_foreground_changed");
        for actual in [
            Ok(super::SyntheticRoutingTarget {
                hwnd: 202,
                viewport: child,
            }),
            Ok(super::SyntheticRoutingTarget {
                hwnd: 202,
                viewport: egui::ViewportId::ROOT,
            }),
            Ok(super::SyntheticRoutingTarget {
                hwnd: 101,
                viewport: child,
            }),
            Err(SyntheticRoutingTargetError::NoForegroundWindow),
        ] {
            let mut timeline = super::SyntheticTimeline::default();
            timeline.arm();
            let at = Instant::now();
            timeline.enqueue(SyntheticKeyCommand::down_for_target(
                at,
                SyntheticNavigationKey::V,
                SyntheticModifiers {
                    ctrl: true,
                    ..Default::default()
                },
                expected,
            ));
            timeline.enqueue(SyntheticKeyCommand::up(at, SyntheticNavigationKey::V));
            let rejected = timeline.materialize(at, || actual, |_| Some(true), false);
            assert_eq!(
                rejected.issue,
                Some(SyntheticInputIssue::KeyTargetMismatch { expected, actual })
            );
            assert!(rejected.events.is_empty());
            assert!(timeline.held.is_empty());
            assert!(timeline.commands.is_empty());
            let later = timeline.materialize(
                at + Duration::from_secs(1),
                || Ok(expected),
                |_| Some(true),
                false,
            );
            assert!(
                later.events.is_empty(),
                "rejection cannot become a delayed paste"
            );
        }
    }

    #[test]
    fn synthetic_unregistered_foreground_is_typed_and_retryable() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let hwnd = 0x404;
        let viewport = egui::ViewportId::from_hash_of("late-synthetic-target");
        arm_test_synthetic_input_without_registration(hwnd);
        assert_eq!(
            resolve_synthetic_routing_target(),
            Err(SyntheticRoutingTargetError::UnregisteredForegroundWindow { hwnd })
        );
        let start = Instant::now();
        enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            start,
            SyntheticNavigationKey::Home,
            SyntheticModifiers::default(),
        ));
        let waiting = materialize_test_synthetic_input(start, |_| Some(true));
        assert_eq!(
            waiting.issue,
            Some(SyntheticInputIssue::WaitingForRouting(
                SyntheticRoutingTargetError::UnregisteredForegroundWindow { hwnd }
            ))
        );
        assert!(waiting.events.is_empty());

        register_test_synthetic_target(hwnd, viewport);
        let routed = materialize_test_synthetic_input(start, |_| Some(true));
        assert_eq!(routed.events.len(), 1);
        assert_eq!(routed.events[0].target.viewport, viewport);
    }

    #[test]
    fn synthetic_plugin_reinjects_without_double_materializing_same_time() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        arm_test_synthetic_input(0x405, egui::ViewportId::ROOT);
        enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            Instant::now() - Duration::from_millis(1),
            SyntheticNavigationKey::Enter,
            SyntheticModifiers {
                ctrl: true,
                shift: false,
                alt: false,
            },
        ));

        let ctx = egui::Context::default();
        let mut plugin = SyntheticInputPlugin::default();
        let mut first = raw_input(egui::ViewportId::ROOT, 7.0, true);
        run_input_hook(&ctx, &mut plugin, &mut first);
        let pending_after_first = state()
            .lock()
            .expect("key input state poisoned")
            .pending
            .len();
        let mut second = raw_input(egui::ViewportId::ROOT, 7.0, true);
        run_input_hook(&ctx, &mut plugin, &mut second);
        let pending_after_second = state()
            .lock()
            .expect("key input state poisoned")
            .pending
            .len();

        assert_eq!(pending_after_first, 1);
        assert_eq!(pending_after_second, pending_after_first);
        assert_eq!(first.events, second.events);
        assert_eq!(first.events.len(), 2);
        assert!(matches!(
            first.events.as_slice(),
            [egui::Event::ModifiersChanged(before), egui::Event::Key { modifiers, .. }]
                if before == modifiers && modifiers.ctrl && modifiers.command && !modifiers.mac_cmd
        ));
        assert!(
            state()
                .lock()
                .expect("key input state poisoned")
                .pending
                .front()
                .is_some_and(|edge| edge.ctrl)
        );
    }

    #[test]
    fn synthetic_pending_cap_preserves_repeat_folding_and_release() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let viewport = egui::ViewportId::from_hash_of("synthetic-cap");
        arm_test_synthetic_input(0x406, viewport);
        assert!(set_test_synthetic_repeat(Duration::from_millis(1), 1000.0));
        let start = Instant::now();
        enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            start,
            SyntheticNavigationKey::Right,
            SyntheticModifiers::default(),
        ));
        enqueue_test_synthetic_command(SyntheticKeyCommand::up(
            start + Duration::from_millis(400),
            SyntheticNavigationKey::Right,
        ));
        let materialized =
            materialize_test_synthetic_input(start + Duration::from_millis(400), |_| Some(true));
        assert!(materialized.events.len() > super::MAX_PENDING_EVENTS);
        assert_eq!(
            state()
                .lock()
                .expect("key input state poisoned")
                .pending
                .len(),
            super::MAX_PENDING_EVENTS
        );

        begin_frame();
        let result =
            consume_all_key_down_with_result(viewport, true, |edge| edge.virtual_key == 0x27);
        assert_eq!(result.matched_count, super::MAX_PENDING_EVENTS - 1);
        assert_eq!(result.triggered_count, 1);
        assert_eq!(
            consume_key_edges(viewport, |edge| edge.virtual_key == 0x27),
            (false, true)
        );
    }

    #[test]
    fn synthetic_modifier_changes_precede_their_edges_without_rewriting_received_keys() {
        let _serial = lock_test_input();
        let ctx = egui::Context::default();
        let key = |key, modifiers, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let received = key(egui::Key::A, egui::Modifiers::ALT, true);
        let mut plugin = SyntheticInputPlugin {
            prepared: Some(super::Arc::new(super::Mutex::new(
                super::PreparedSyntheticFrame {
                    frame_nr: 3,
                    time_key: super::RawInputTimeKey::from(Some(1.0)),
                    raw_input_time: Some(1.0),
                    batches: vec![super::SyntheticViewportBatch {
                        target: super::SyntheticRoutingTarget {
                            hwnd: 1,
                            viewport: egui::ViewportId::ROOT,
                        },
                        events: vec![
                            prepared_key(key(egui::Key::Enter, egui::Modifiers::CTRL, true)),
                            prepared_key(key(egui::Key::Enter, egui::Modifiers::NONE, false)),
                        ],
                    }],
                    hold_attributions: Vec::new(),
                    delivered_viewports: Vec::new(),
                    final_modifiers: egui::Modifiers::NONE,
                    armed: true,
                    #[cfg(windows)]
                    pointer_delivery: super::PreparedSyntheticPointerDelivery::Absent,
                },
            ))),
            ..Default::default()
        };
        let mut input = egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(egui::Modifiers::ALT),
                received.clone(),
            ],
            ..Default::default()
        };
        plugin.inject_prepared(&ctx, &mut input);
        assert_eq!(
            input.events,
            vec![
                egui::Event::ModifiersChanged(egui::Modifiers::ALT),
                received,
                egui::Event::ModifiersChanged(egui::Modifiers::CTRL),
                key(egui::Key::Enter, egui::Modifiers::CTRL, true),
                egui::Event::ModifiersChanged(egui::Modifiers::NONE),
                key(egui::Key::Enter, egui::Modifiers::NONE, false),
            ]
        );
        ctx.begin_pass(input);
        assert_eq!(ctx.input(|input| input.modifiers), egui::Modifiers::NONE);
        ctx.end_pass().drop_without_applying_deltas();
    }

    #[test]
    fn synthetic_plugin_records_undrawn_child_and_cancels_on_focus_loss() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let viewport = egui::ViewportId::from_hash_of("synthetic-focus-child");
        arm_test_synthetic_input(0x407, viewport);
        enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            Instant::now() - Duration::from_millis(1),
            SyntheticNavigationKey::End,
            SyntheticModifiers::default(),
        ));

        let ctx = synthetic_test_context(&[viewport]);
        let mut undrawn_plugin = SyntheticInputPlugin::default();
        let mut first_root = raw_input(egui::ViewportId::ROOT, 10.0, true);
        first_root.viewports.entry(viewport).or_default().focused = Some(true);
        run_input_hook(&ctx, &mut undrawn_plugin, &mut first_root);
        let mut next_root = raw_input(egui::ViewportId::ROOT, 11.0, true);
        next_root.viewports.entry(viewport).or_default().focused = Some(true);
        run_input_hook(&ctx, &mut undrawn_plugin, &mut next_root);
        assert!(undrawn_plugin.issues.iter().any(|issue| matches!(
            issue,
            SyntheticInputIssue::TargetViewportNotRendered {
                viewport: missed,
                event_count: 1,
                ..
            } if *missed == viewport
        )));

        clear_test_synthetic_input();
        arm_test_synthetic_input(0x408, viewport);
        enqueue_test_synthetic_command(SyntheticKeyCommand::down(
            Instant::now() - Duration::from_millis(1),
            SyntheticNavigationKey::End,
            SyntheticModifiers::default(),
        ));
        let mut focus_plugin = SyntheticInputPlugin::default();
        let mut focused_root = raw_input(egui::ViewportId::ROOT, 20.0, true);
        focused_root.viewports.entry(viewport).or_default().focused = Some(true);
        run_input_hook(&ctx, &mut focus_plugin, &mut focused_root);
        let mut focused_child = raw_input(viewport, 20.0, true);
        run_input_hook(&ctx, &mut focus_plugin, &mut focused_child);
        assert!(physical_key_down(PhysicalKeySlot::new(0x23, false)));

        let mut blurred_root = raw_input(egui::ViewportId::ROOT, 21.0, true);
        blurred_root.viewports.entry(viewport).or_default().focused = Some(false);
        run_input_hook(&ctx, &mut focus_plugin, &mut blurred_root);
        let mut blurred_child = raw_input(viewport, 21.0, false);
        run_input_hook(&ctx, &mut focus_plugin, &mut blurred_child);
        assert!(!physical_key_down(PhysicalKeySlot::new(0x23, false)));
        assert!(matches!(
            blurred_child.events.as_slice(),
            [egui::Event::Key { pressed: false, .. }]
        ));
        assert!(focus_plugin.issues.iter().any(|issue| matches!(
            issue,
            SyntheticInputIssue::FocusLost { viewport: lost } if *lost == viewport
        )));
    }

    #[cfg(windows)]
    fn pointer_owner(
        viewport: egui::ViewportId,
        context_serial: u64,
        backend_token: u64,
    ) -> SyntheticPointerOwner {
        SyntheticPointerOwner {
            identity: crate::test_script::TestScriptWindowIdentity::Detached {
                window_id: context_serial,
                context_serial,
                viewport_id: viewport,
                host_incarnation: context_serial,
                hwnd: 0x5000 + context_serial,
                backend_token,
            },
            items_generation: 7,
        }
    }

    #[cfg(windows)]
    fn pointer_step(
        owner: SyntheticPointerOwner,
        transaction_id: u64,
        step_id: u64,
        kind: SyntheticPointerStepKind,
    ) -> SyntheticPointerStep {
        let rect = egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(110.0, 40.0));
        SyntheticPointerStep {
            step_id,
            latch: SyntheticPointerLatch {
                transaction_id,
                owner,
                region: SyntheticPointerRegion::StillSeekTrack,
                mode: SyntheticPointerModeSignature {
                    spread_mode: "Single".to_string(),
                    reading_flow: "Paged".to_string(),
                    strip_rtl: false,
                    seek_bar_rtl: false,
                    strip_visible: true,
                    strip_locked: true,
                    bar_locked: true,
                },
                region_geometry_token: 11,
                press_page_index: 2,
                press_item_identity: "page-2".to_string(),
                widget_id: egui::Id::unique("pointer-track"),
                press_rect: rect,
                coordinate_frame: rect,
                press_pixels_per_point: 1.0,
                press_point: rect.center(),
            },
            kind,
            completion: None,
        }
    }

    #[cfg(windows)]
    #[test]
    fn cleanup_terminal_failure_accepts_only_its_exact_post_environment_ack() {
        let viewport = egui::ViewportId::from_hash_of("pointer-terminal-owner");
        let step = pointer_step(
            pointer_owner(viewport, 17, 23),
            5,
            5_u64 << 32 | 1,
            SyntheticPointerStepKind::CleanupUp {
                final_point: egui::pos2(80.0, 30.0),
            },
        );
        let handle = step.cancel_handle();
        let mut timeline = SyntheticPointerTransaction::Cancelling(
            SyntheticPointerCancelPhase::DeliveredCleanupAwaitingTail(step.clone()),
        );
        let error = timeline
            .finish_delivered_show(SyntheticPointerShowTail {
                step,
                primary_down: true,
                handler: SyntheticPointerHandlerProof::Missing,
            })
            .expect_err("cleanup with primary still down must fail");
        assert!(error.contains("did not release"));
        assert!(timeline.is_terminal_failure(&handle));

        let mut wrong = handle.clone();
        wrong.transaction_id += 1;
        assert!(!timeline.acknowledge_terminal_failure(&wrong));
        assert!(timeline.fail_delivered(&handle, error,));
        assert!(timeline.acknowledge_terminal_failure(&handle));
        assert!(timeline.is_idle());
    }

    #[cfg(windows)]
    #[test]
    fn cancelled_down_transport_is_stale_in_a_different_live_show() {
        let _serial = lock_test_input();
        let _cleanup = ClearSyntheticInput;
        let viewport = egui::ViewportId::from_hash_of("pointer-stale-transport");
        let old_step = pointer_step(
            pointer_owner(viewport, 19, 29),
            7,
            7_u64 << 32,
            SyntheticPointerStepKind::Down {
                point: egui::pos2(50.0, 30.0),
            },
        );
        let prepared = PreparedSyntheticPointerStep {
            raw_frame: 3,
            raw_time_bits: 1.0_f64.to_bits(),
            step: old_step.clone(),
        };
        {
            let mut input_state = state().lock().expect("key input state poisoned");
            input_state.synthetic.pointer = SyntheticPointerTransaction::Prepared(old_step);
            input_state.synthetic.pointer.cancel();
            assert!(input_state.synthetic.pointer.is_idle());
        }

        let mut plugin = SyntheticInputPlugin {
            prepared: Some(super::Arc::new(super::Mutex::new(PreparedSyntheticFrame {
                frame_nr: 3,
                time_key: super::RawInputTimeKey::from(Some(1.0)),
                raw_input_time: Some(1.0),
                batches: Vec::new(),
                hold_attributions: Vec::new(),
                delivered_viewports: Vec::new(),
                final_modifiers: egui::Modifiers::NONE,
                armed: true,
                pointer_delivery: PreparedSyntheticPointerDelivery::Pending(prepared),
            }))),
            ..Default::default()
        };
        let context = egui::Context::default();
        let backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
        let _backend_scope = backend.enter(&context, viewport, 0x7000);
        let active_witness = eframe::miv_test_script_window_witness::active()
            .expect("fixture must publish an active backend witness");
        let other_owner = pointer_owner(viewport, 20, active_witness.token());
        let _show = crate::test_script::pointer_input::enter_show(Some(
            crate::test_script::pointer_input::ShowOwner {
                identity: other_owner.identity,
                items_generation: other_owner.items_generation,
            },
        ));
        let mut input = raw_input(viewport, 1.005, true);
        plugin.inject_prepared_pointer(&context, &mut input);

        assert!(input.events.is_empty());
        assert!(plugin.issues.is_empty());
        assert!(matches!(
            state()
                .lock()
                .expect("key input state poisoned")
                .synthetic
                .pointer,
            SyntheticPointerTransaction::Idle
        ));
    }

    #[cfg(windows)]
    #[test]
    fn prepared_delivery_rejects_only_the_current_exact_step() {
        let viewport = egui::ViewportId::from_hash_of("pointer-delivery-disposition");
        let current = pointer_step(
            pointer_owner(viewport, 21, 31),
            9,
            9_u64 << 32,
            SyntheticPointerStepKind::Down {
                point: egui::pos2(50.0, 30.0),
            },
        );
        let stale = pointer_step(
            pointer_owner(viewport, 22, 32),
            10,
            10_u64 << 32,
            SyntheticPointerStepKind::Down {
                point: egui::pos2(50.0, 30.0),
            },
        );
        let mut timeline = SyntheticPointerTransaction::Prepared(current.clone());
        assert_eq!(
            timeline.resolve_prepared_delivery(&stale, true),
            PreparedPointerDeliveryDisposition::Stale
        );
        assert!(matches!(timeline, SyntheticPointerTransaction::Prepared(_)));
        assert_eq!(
            timeline.resolve_prepared_delivery(&current, true),
            PreparedPointerDeliveryDisposition::Rejected(current.cancel_handle())
        );
        assert!(
            timeline.is_idle(),
            "an undelivered Down cannot leave a hold"
        );
    }
}
