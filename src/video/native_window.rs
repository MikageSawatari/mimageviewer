use super::native_channel_fault::{
    NativeChannelFaultKind, NativeChannelFaults, NativeChannelRoute,
};
use std::ffi::c_void;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::Ime::{
    GCS_COMPSTR, GCS_RESULTSTR, IME_COMPOSITION_STRING, ISC_SHOWUICOMPOSITIONWINDOW,
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_F10, VK_LMENU, VK_MENU, VK_PROCESSKEY, VK_RMENU, VK_SHIFT,
};
use windows::Win32::UI::Input::Pointer::{
    GetPointerInfo, GetPointerType, POINTER_FLAG_CANCELED, POINTER_INFO,
};
use windows::Win32::UI::Input::{GetCurrentInputMessageSource, IMDT_TOUCH, INPUT_MESSAGE_SOURCE};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CREATESTRUCTW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT,
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GA_ROOT, GWL_STYLE, GWLP_USERDATA,
    GetAncestor, GetClientRect, GetForegroundWindow, GetParent, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, HTCLIENT, HWND_TOP, IDC_ARROW, InSendMessageEx, IsWindow,
    IsWindowVisible, IsZoomed, LoadCursorW, MA_ACTIVATE, MA_ACTIVATEANDEAT, MSG, PM_REMOVE,
    POINTER_INPUT_TYPE, PT_TOUCH, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassW,
    SC_MINIMIZE, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowLongPtrW,
    TranslateMessage, WINDOW_EX_STYLE, WINDOWPOS, WM_APPCOMMAND, WM_CANCELMODE, WM_CAPTURECHANGED,
    WM_CHAR, WM_CLOSE, WM_DESTROY, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_NULL, WM_POINTERCAPTURECHANGED, WM_POINTERDOWN,
    WM_POINTERENTER, WM_POINTERLEAVE, WM_POINTERUP, WM_POINTERUPDATE, WM_RBUTTONDBLCLK,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SIZE, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP,
    WM_WINDOWPOSCHANGED, WM_XBUTTONDBLCLK, WM_XBUTTONDOWN, WM_XBUTTONUP, WNDCLASSW, WS_CHILD,
    WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW, WS_POPUP,
    WS_VISIBLE,
};
use windows::core::w;

pub(crate) use super::native_touch::NativeVideoWindowSource;
use super::native_touch::{
    NativePointerTypeProbe, NativeTouchOwnership, NativeTouchOwnershipDecision,
    native_touch_followup_phase, native_touch_is_activation_tap,
    native_touch_mouse_discard_decision, native_touch_should_request_focus_claim,
};
pub use super::native_touch::{NativeVideoTouchEvent, NativeVideoTouchPhase};
use crate::touch_debug::{TouchDebugWindow, log_win32_message};

#[derive(Clone, Copy, Debug)]
pub struct NativeVideoKeyEvent {
    pub(crate) receipt: crate::mouse_seek_debug::NativeVideoInputReceipt,
    pub virtual_key: u32,
    pub scan_code: u16,
    pub extended: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub repeat: bool,
}

#[derive(Clone, Debug)]
pub enum NativeVideoImeEvent {
    Enabled,
    Preedit(String),
    Commit(String),
    Disabled,
}

impl NativeVideoWindowSource {
    fn touch_debug_window(self) -> TouchDebugWindow {
        match self {
            Self::Presenter => TouchDebugWindow::Presenter,
            Self::Hud => TouchDebugWindow::Hud,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeCursorOwnershipEdge {
    Leave,
    CaptureLost,
    Canceled,
    TrackingFailed,
}

#[derive(Clone, Debug)]
pub enum NativeVideoWindowEvent {
    /// 通常のウィンドウ操作 (`×` / Alt+F4 / taskbar close) による close request。
    /// App 側で viewer session close に接続し、stale `fullscreen_idx` を残さないために使う。
    /// `generation` は close を出した HWND の placement 世代 (`WindowState.generation`)。
    /// placement switch で旧 HWND が teardown されたあとに遅れて届く stale close を
    /// App 側が現世代と比較して棄却するために焼き込む。
    CloseRequested {
        generation: u64,
    },
    KeyDown(NativeVideoKeyEvent),
    KeyUp(NativeVideoKeyEvent),
    Text(char),
    Ime(NativeVideoImeEvent),
    MouseMove(NativeVideoMouseEvent),
    MouseButton(NativeVideoMouseButtonEvent),
    /// The activation press was eaten by USER32; this is a press boundary, not a click.
    MouseActivationEaten(NativeVideoMouseActivationEvent),
    MouseWheel(NativeVideoMouseWheelEvent),
    MouseLeave,
    Touch(NativeVideoTouchEvent),
    /// Cursor ownership edge for the pump-owned router. This is distinct from
    /// the generic `MouseLeave` consumed by egui pointer state.
    CursorOwnership(NativeCursorOwnershipEdge),
    /// presenter HWND の `WM_WINDOWPOSCHANGED` で発火。HUD overlay HWND を
    /// presenter のジオメトリに追従させるために pump thread が消費する。
    /// UI 側には転送しない。
    GeometryChanged {
        x: i32,
        y: i32,
        w: u32,
        h: u32,
        maximized: bool,
    },
    /// HUD overlay HWND の `WM_DPICHANGED` で発火。`suggested_rect` は
    /// `WM_DPICHANGED` の lparam で渡される新 DPI 用 RECT。
    /// pump/render route が pixels_per_point 更新 + resize + 次フレーム region 再計算に使う。
    DpiChanged {
        dpi: u32,
        suggested_rect: RECT,
    },
    /// HUD overlay HWND の `WM_WINDOWPOSCHANGING` で「自分より前に別 window が
    /// 割り込みそう」を検知したときに送る raise 要求。pump が typed raise task に
    /// 内部変換する。これは best-effort safety net。
    RequestRaiseHud,
    /// HUD button-down requested a presenter foreground/focus handoff. The
    /// wndproc only enqueues this; the pump applies USER32 focus work after
    /// message dispatch returns.
    RequestFocusClaim {
        foreground_hwnd_at_down: u64,
    },
    /// The OS lifetime of this HWND ended. The pump combines this with the
    /// stamped epoch and closes or loses the host without a render ack.
    Destroyed,
}

/// Generation-stamped event sent from a presenter/HUD wndproc.
#[derive(Clone, Debug)]
pub(crate) struct NativeVideoWindowEventEnvelope {
    pub(crate) sequence: u64,
    pub(crate) epoch: u64,
    pub(crate) generation: u64,
    pub(crate) source: NativeVideoWindowSource,
    pub(crate) event: NativeVideoWindowEvent,
    pub(crate) raise_diagnostic: Option<NativeRaiseSample>,
    #[cfg(feature = "test-script")]
    pub(crate) smoke_metadata: Option<super::native_ui_smoke::NativeUiSmokeMessageMetadata>,
}

/// Bounded provenance travels with the existing latest-value mailbox. A replaced
/// request retains its own epoch; it is never attributed to the replacement HWND.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct NativeRaiseSample {
    pub(crate) epoch: u64,
    pub(crate) sequence: u64,
    pub(crate) observed_us: u64,
    pub(crate) flags: u32,
    pub(crate) insert_after: i64,
}

const WINDOW_EVENT_LATEST_MOUSE_MOVE: usize = 0;
const WINDOW_EVENT_LATEST_GEOMETRY: usize = 1;
const WINDOW_EVENT_LATEST_DPI: usize = 2;
const WINDOW_EVENT_LATEST_RAISE: usize = 3;
const WINDOW_EVENT_LATEST_SLOTS: usize = 4;

fn native_window_event_latest_slot(event: &NativeVideoWindowEvent) -> Option<usize> {
    match event {
        NativeVideoWindowEvent::MouseMove(_) => Some(WINDOW_EVENT_LATEST_MOUSE_MOVE),
        NativeVideoWindowEvent::GeometryChanged { .. } => Some(WINDOW_EVENT_LATEST_GEOMETRY),
        NativeVideoWindowEvent::DpiChanged { .. } => Some(WINDOW_EVENT_LATEST_DPI),
        NativeVideoWindowEvent::RequestRaiseHud => Some(WINDOW_EVENT_LATEST_RAISE),
        NativeVideoWindowEvent::CloseRequested { .. }
        | NativeVideoWindowEvent::KeyDown(_)
        | NativeVideoWindowEvent::KeyUp(_)
        | NativeVideoWindowEvent::Text(_)
        | NativeVideoWindowEvent::Ime(_)
        | NativeVideoWindowEvent::MouseButton(_)
        | NativeVideoWindowEvent::MouseActivationEaten(_)
        | NativeVideoWindowEvent::MouseWheel(_)
        | NativeVideoWindowEvent::MouseLeave
        | NativeVideoWindowEvent::Touch(_)
        | NativeVideoWindowEvent::CursorOwnership(_)
        | NativeVideoWindowEvent::RequestFocusClaim { .. }
        | NativeVideoWindowEvent::Destroyed => None,
    }
}

struct NativeWindowEventRouteShared {
    next_sequence: AtomicU64,
    /// Read-only projection of the pump's existing Visible input owner.
    native_input_epoch: Arc<AtomicU64>,
    latest: Vec<LatestWindowEventSlot>,
    channel_fault: Arc<NativeChannelFaults>,
    raise_diagnostics: Option<NativeRaiseRouteDiagnostics>,
}

struct NativeRaiseRouteDiagnostics {
    tx: crossbeam_channel::Sender<(NativeRaiseSample, bool)>,
    rx: crossbeam_channel::Receiver<(NativeRaiseSample, bool)>,
    overflow: AtomicU64,
}

/// Lock-free single-value mailbox. Producer and consumer each take ownership
/// with one atomic swap, so a wndproc never waits for render-side draining.
struct LatestWindowEventSlot {
    value: AtomicPtr<NativeVideoWindowEventEnvelope>,
}

impl LatestWindowEventSlot {
    fn empty() -> Self {
        Self {
            value: AtomicPtr::new(std::ptr::null_mut()),
        }
    }

    fn publish(
        &self,
        event: NativeVideoWindowEventEnvelope,
    ) -> Option<NativeVideoWindowEventEnvelope> {
        let next = Box::into_raw(Box::new(event));
        let prior = self.value.swap(next, Ordering::AcqRel);
        (!prior.is_null()).then(|| unsafe { *Box::from_raw(prior) })
    }

    fn take(&self) -> Option<NativeVideoWindowEventEnvelope> {
        let value = self.value.swap(std::ptr::null_mut(), Ordering::AcqRel);
        (!value.is_null()).then(|| unsafe { *Box::from_raw(value) })
    }
}

impl Drop for LatestWindowEventSlot {
    fn drop(&mut self) {
        let value = *self.value.get_mut();
        if !value.is_null() {
            unsafe { drop(Box::from_raw(value)) };
        }
    }
}

/// Non-blocking bounded sender used directly by presenter/HUD wndprocs.
///
/// Mouse move, geometry, DPI, and HUD raise are latest-value slots. Close,
/// key, text, IME, button, wheel, touch, leave, and destroy use a bounded lossless
/// path. A full path raises an explicit session fault instead of blocking the
/// HWND owner or silently dropping input.
#[derive(Clone)]
pub(crate) struct NativeWindowEventRoute {
    lossless_tx: crossbeam_channel::Sender<NativeVideoWindowEventEnvelope>,
    shared: Arc<NativeWindowEventRouteShared>,
}

pub(crate) struct NativeWindowEventReceiver {
    lossless_rx: crossbeam_channel::Receiver<NativeVideoWindowEventEnvelope>,
    shared: Arc<NativeWindowEventRouteShared>,
}

pub(crate) fn native_window_event_route(
    lossless_capacity: usize,
    channel_fault: Arc<NativeChannelFaults>,
) -> (NativeWindowEventRoute, NativeWindowEventReceiver) {
    native_window_event_route_with_diagnostics(
        lossless_capacity,
        channel_fault,
        crate::perf::is_enabled(),
    )
}

fn native_window_event_route_with_diagnostics(
    lossless_capacity: usize,
    channel_fault: Arc<NativeChannelFaults>,
    collect_raise: bool,
) -> (NativeWindowEventRoute, NativeWindowEventReceiver) {
    let (lossless_tx, lossless_rx) = crossbeam_channel::bounded(lossless_capacity);
    let raise_diagnostics = collect_raise.then(|| {
        let (tx, rx) = crossbeam_channel::bounded(256);
        NativeRaiseRouteDiagnostics {
            tx,
            rx,
            overflow: AtomicU64::new(0),
        }
    });
    let shared = Arc::new(NativeWindowEventRouteShared {
        next_sequence: AtomicU64::new(1),
        native_input_epoch: Arc::new(AtomicU64::new(0)),
        latest: (0..WINDOW_EVENT_LATEST_SLOTS)
            .map(|_| LatestWindowEventSlot::empty())
            .collect(),
        channel_fault,
        raise_diagnostics,
    });
    (
        NativeWindowEventRoute {
            lossless_tx,
            shared: Arc::clone(&shared),
        },
        NativeWindowEventReceiver {
            lossless_rx,
            shared,
        },
    )
}

impl NativeWindowEventRoute {
    pub(crate) fn publish_native_input_epoch(&self, epoch: u64) {
        self.shared
            .native_input_epoch
            .store(epoch, Ordering::Release);
    }

    fn native_input_epoch(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.shared.native_input_epoch)
    }

    fn record_raise_diagnostic(&self, sample: NativeRaiseSample, replaced: bool) {
        if let Some(diagnostic) = &self.shared.raise_diagnostics
            && diagnostic.tx.try_send((sample, replaced)).is_err()
        {
            diagnostic.overflow.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn send(&self, mut envelope: NativeVideoWindowEventEnvelope) {
        envelope.sequence = self.shared.next_sequence.fetch_add(1, Ordering::Relaxed);
        if let Some(diagnostic) = &mut envelope.raise_diagnostic {
            diagnostic.sequence = envelope.sequence;
        }
        if let Some(slot) = native_window_event_latest_slot(&envelope.event) {
            if let Some(sample) = envelope.raise_diagnostic {
                self.record_raise_diagnostic(sample, false);
            }
            if let Some(prior) = self.shared.latest[slot].publish(envelope)
                && let Some(sample) = prior.raise_diagnostic
            {
                self.record_raise_diagnostic(sample, true);
            }
            return;
        }
        match self.lossless_tx.try_send(envelope) {
            Ok(()) => {}
            Err(crossbeam_channel::TrySendError::Full(_)) => self.shared.channel_fault.record(
                NativeChannelRoute::WindowEvent,
                NativeChannelFaultKind::Overflow,
            ),
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
                self.shared.channel_fault.record(
                    NativeChannelRoute::WindowEvent,
                    NativeChannelFaultKind::Disconnected,
                )
            }
        }
    }
}

impl NativeWindowEventReceiver {
    pub(crate) fn drain_raise_diagnostics(&self) -> (Vec<(NativeRaiseSample, bool)>, u64) {
        let Some(diagnostic) = &self.shared.raise_diagnostics else {
            return (Vec::new(), 0);
        };
        (
            diagnostic.rx.try_iter().collect(),
            diagnostic.overflow.swap(0, Ordering::Relaxed),
        )
    }
    pub(crate) fn drain(&self) -> Vec<NativeVideoWindowEventEnvelope> {
        let mut events: Vec<_> = self.lossless_rx.try_iter().collect();
        events.extend(self.shared.latest.iter().filter_map(|slot| slot.take()));
        events.sort_unstable_by_key(|event| event.sequence);
        events
    }
}

/// Per-HWND endpoint stored in `GWLP_USERDATA`. WndProc only decodes and
/// enqueues; the pump and render routes perform work after dispatch returns.
#[derive(Clone)]
pub(crate) struct NativeVideoWindowEventSink {
    /// Logical detached host, before the OS owner transform for placement.
    /// Canvas touch captures this registered host at native ingress.
    detached_activation_host: NativeDetachedTouchHost,
    epoch: u64,
    generation: u64,
    source: NativeVideoWindowSource,
    pump_route: NativeWindowEventRoute,
    render_route: NativeWindowEventRoute,
}

#[derive(Clone, Debug, Default)]
enum NativeDetachedTouchHost {
    #[default]
    Unbound,
    Unavailable,
    Bound {
        allocation: crate::key_input::NativeInputAllocationWitness,
        source_epoch: Arc<AtomicU64>,
        output_cancel: Arc<AtomicBool>,
    },
}

impl NativeVideoWindowEventSink {
    pub(crate) fn new(
        epoch: u64,
        generation: u64,
        source: NativeVideoWindowSource,
        pump_route: NativeWindowEventRoute,
        render_route: NativeWindowEventRoute,
    ) -> Self {
        Self {
            detached_activation_host: NativeDetachedTouchHost::Unbound,
            epoch,
            generation,
            source,
            pump_route,
            render_route,
        }
    }

    pub(crate) fn with_detached_activation_host(
        mut self,
        hwnd: u64,
        source_epoch: Arc<AtomicU64>,
        output_cancel: Arc<AtomicBool>,
    ) -> Self {
        self.detached_activation_host = if hwnd == 0 {
            NativeDetachedTouchHost::Unbound
        } else if let Some(allocation) =
            crate::key_input::native_input_allocation_witness_for_hwnd(hwnd)
        {
            NativeDetachedTouchHost::Bound {
                allocation,
                source_epoch,
                output_cancel,
            }
        } else {
            crate::key_input::report_native_window_input_failure(format!(
                "native canvas touch host allocation unavailable hwnd=0x{hwnd:x}"
            ));
            NativeDetachedTouchHost::Unavailable
        };
        self
    }

    #[cfg(test)]
    pub(crate) fn publish_input_epoch_for_test(&self, epoch: u64) {
        self.pump_route.publish_native_input_epoch(epoch);
    }

    #[cfg(test)]
    pub(crate) fn replacement_input_epoch_for_test(&self, epoch: u64) -> Self {
        let mut next = self.clone();
        next.epoch = epoch;
        next.generation = epoch;
        next
    }

    #[cfg(test)]
    pub(crate) fn owned_touch_for_test(
        &self,
        ownership: &mut NativeTouchOwnership,
        touch: NativeVideoTouchEvent,
    ) {
        if touch.phase == NativeVideoTouchPhase::Start {
            assert_eq!(
                ownership.begin(touch.pointer_id, true, NativePointerTypeProbe::Touch),
                NativeTouchOwnershipDecision::Owned
            );
        }
        ownership.record_client_position(touch.pointer_id, touch.x, touch.y);
        send_touch_event(
            ownership,
            Some(self),
            touch.source,
            touch.pointer_id,
            [touch.x, touch.y],
            touch.phase,
            touch.suppress_widget_primary,
        );
        if matches!(
            touch.phase,
            NativeVideoTouchPhase::End | NativeVideoTouchPhase::Cancel
        ) {
            ownership.release(touch.pointer_id);
        }
    }

    pub(super) fn mouse_input_owner(&self, receiver_hwnd: u64) -> NativeVideoMouseInputOwner {
        NativeVideoMouseInputOwner {
            window_source: self.source,
            receiver_hwnd,
            window_generation: self.generation,
        }
    }

    pub(crate) fn send(&self, event: NativeVideoWindowEvent) {
        let envelope = NativeVideoWindowEventEnvelope {
            sequence: 0,
            epoch: self.epoch,
            generation: self.generation,
            source: self.source,
            event,
            raise_diagnostic: None,
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        };
        self.dispatch(envelope);
    }

    pub(crate) fn send_hud_raise(&self, flags: u32, insert_after: i64) {
        self.send_hud_raise_with_clock(flags, insert_after, || {
            crate::perf::program_start().map_or(0, |start| {
                start.elapsed().as_micros().min(u128::from(u64::MAX)) as u64
            })
        });
    }

    fn send_hud_raise_with_clock(
        &self,
        flags: u32,
        insert_after: i64,
        observed_us: impl FnOnce() -> u64,
    ) {
        let diagnostic = if self.pump_route.shared.raise_diagnostics.is_some() {
            Some(NativeRaiseSample {
                epoch: self.epoch,
                flags,
                insert_after,
                observed_us: observed_us(),
                ..Default::default()
            })
        } else {
            None
        };
        self.dispatch(NativeVideoWindowEventEnvelope {
            sequence: 0,
            epoch: self.epoch,
            generation: self.generation,
            source: self.source,
            event: NativeVideoWindowEvent::RequestRaiseHud,
            raise_diagnostic: diagnostic,
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        });
    }

    #[cfg(feature = "test-script")]
    pub(crate) fn send_window_message(
        &self,
        hwnd: HWND,
        mut event: NativeVideoWindowEvent,
        entry: Option<super::native_ui_smoke::NativeUiSmokeMessageEntry>,
    ) -> Option<super::native_ui_smoke::NativeUiSmokeMessageMetadata> {
        let smoke_metadata = super::native_ui_smoke::message_metadata(hwnd, &event, entry);
        if let NativeVideoWindowEvent::MouseButton(button) = &mut event {
            button.smoke_metadata = smoke_metadata;
            if button.button == NativeVideoMouseButton::Left {
                super::native_ui_smoke::record_wndproc_button_identity(
                    smoke_metadata,
                    if button.down {
                        super::native_ui_smoke::NativeUiSmokeInputKind::LeftButtonDown
                    } else {
                        super::native_ui_smoke::NativeUiSmokeInputKind::LeftButtonUp
                    },
                );
            }
        }
        let envelope = NativeVideoWindowEventEnvelope {
            raise_diagnostic: None,
            sequence: 0,
            epoch: self.epoch,
            generation: self.generation,
            source: self.source,
            event,
            smoke_metadata,
        };
        self.dispatch(envelope);
        smoke_metadata
    }

    fn dispatch(&self, envelope: NativeVideoWindowEventEnvelope) {
        crate::mouse_seek_debug::log_producer_enqueued(
            envelope.epoch,
            envelope.generation,
            envelope.source,
            &envelope.event,
        );
        if matches!(
            envelope.event,
            NativeVideoWindowEvent::CloseRequested { .. }
                | NativeVideoWindowEvent::GeometryChanged { .. }
                | NativeVideoWindowEvent::DpiChanged { .. }
                | NativeVideoWindowEvent::RequestRaiseHud
                | NativeVideoWindowEvent::RequestFocusClaim { .. }
                | NativeVideoWindowEvent::Destroyed
                | NativeVideoWindowEvent::MouseMove(_)
                | NativeVideoWindowEvent::MouseButton(_)
                | NativeVideoWindowEvent::MouseWheel(_)
                | NativeVideoWindowEvent::Touch(_)
                | NativeVideoWindowEvent::CursorOwnership(_)
        ) {
            self.pump_route.send(envelope.clone());
        }
        if matches!(
            envelope.event,
            NativeVideoWindowEvent::KeyDown(_)
                | NativeVideoWindowEvent::KeyUp(_)
                | NativeVideoWindowEvent::Text(_)
                | NativeVideoWindowEvent::Ime(_)
                | NativeVideoWindowEvent::MouseMove(_)
                | NativeVideoWindowEvent::MouseButton(_)
                | NativeVideoWindowEvent::MouseActivationEaten(_)
                | NativeVideoWindowEvent::MouseWheel(_)
                | NativeVideoWindowEvent::MouseLeave
                | NativeVideoWindowEvent::Touch(_)
                | NativeVideoWindowEvent::GeometryChanged { .. }
                | NativeVideoWindowEvent::DpiChanged { .. }
        ) {
            self.render_route.send(envelope);
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct NativeVideoMouseActivationEvent {
    pub(crate) receipt: crate::mouse_seek_debug::NativeVideoInputReceipt,
    pub(crate) owner: NativeVideoMouseInputOwner,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeVideoMouseButton {
    Left,
    Right,
    Middle,
    Extra1,
    Extra2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeVideoMouseInputOwner {
    pub(crate) window_source: NativeVideoWindowSource,
    pub(crate) receiver_hwnd: u64,
    pub(crate) window_generation: u64,
}

#[cfg(test)]
pub(crate) fn test_mouse_input_owner() -> NativeVideoMouseInputOwner {
    NativeVideoMouseInputOwner {
        window_source: NativeVideoWindowSource::Presenter,
        receiver_hwnd: 1,
        window_generation: 1,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct NativeHeldMouseButtons {
    /// Buttons whose DOWN was reported and still needs a matching physical or
    /// synthetic UP.
    reported_bits: u8,
    /// Buttons pressed while this HWND actually owned Win32 mouse capture.
    /// Keeping this separate prevents an earlier non-X capture failure from
    /// blocking capture release after a later XButton hold ends.
    captured_bits: u8,
}

impl NativeHeldMouseButtons {
    const LEFT: u8 = 1 << 0;
    const RIGHT: u8 = 1 << 1;
    const MIDDLE: u8 = 1 << 2;
    const EXTRA1: u8 = 1 << 3;
    const EXTRA2: u8 = 1 << 4;

    fn bit(button: NativeVideoMouseButton) -> u8 {
        match button {
            NativeVideoMouseButton::Left => Self::LEFT,
            NativeVideoMouseButton::Right => Self::RIGHT,
            NativeVideoMouseButton::Middle => Self::MIDDLE,
            NativeVideoMouseButton::Extra1 => Self::EXTRA1,
            NativeVideoMouseButton::Extra2 => Self::EXTRA2,
        }
    }

    pub(super) fn press(&mut self, button: NativeVideoMouseButton) {
        self.reported_bits |= Self::bit(button);
    }

    pub(super) fn capture_succeeded(&mut self, button: NativeVideoMouseButton) {
        self.captured_bits |= Self::bit(button);
    }

    pub(super) fn capture_failed(&mut self) {
        self.captured_bits = 0;
    }

    /// Returns true only when this release removed the final button associated
    /// with capture currently owned by this HWND. Reported buttons from an
    /// earlier failed capture remain available for lifecycle cleanup, but do
    /// not keep a later successful capture stuck.
    pub(super) fn release(&mut self, button: NativeVideoMouseButton) -> bool {
        let bit = Self::bit(button);
        self.reported_bits &= !bit;
        let owned_capture = self.captured_bits & bit != 0;
        self.captured_bits &= !bit;
        owned_capture && self.captured_bits == 0
    }

    pub(super) fn debug_bits(self) -> u8 {
        self.reported_bits
    }

    fn take(&mut self) -> u8 {
        self.captured_bits = 0;
        std::mem::take(&mut self.reported_bits)
    }
}

/// §1.1361: `SetCapture` を持っている窓がもう一度呼ぶと (右を押したまま左を押した時など)、OS は
/// 同じ窓を lparam に入れた `WM_CAPTURECHANGED` を送る。キャプチャは失っていないので、押している
/// ボタンの離しを作ってはいけない。presenter と HUD の両方がこの判定を使う。
pub(super) fn capture_retaken_by_same_window(hwnd: HWND, lparam: LPARAM) -> bool {
    lparam.0 != 0 && lparam.0 == hwnd.0 as isize
}

pub(super) fn emit_synthetic_mouse_button_cleanup(
    held: &mut NativeHeldMouseButtons,
    sink: Option<&NativeVideoWindowEventSink>,
    owner: NativeVideoMouseInputOwner,
    cause_message: u32,
) {
    let bits = held.take();
    let Some(sink) = sink else {
        return;
    };
    for (bit, button) in [
        (NativeHeldMouseButtons::LEFT, NativeVideoMouseButton::Left),
        (NativeHeldMouseButtons::RIGHT, NativeVideoMouseButton::Right),
        (
            NativeHeldMouseButtons::MIDDLE,
            NativeVideoMouseButton::Middle,
        ),
        (
            NativeHeldMouseButtons::EXTRA1,
            NativeVideoMouseButton::Extra1,
        ),
        (
            NativeHeldMouseButtons::EXTRA2,
            NativeVideoMouseButton::Extra2,
        ),
    ] {
        if bits & bit == 0 {
            continue;
        }
        sink.send(NativeVideoWindowEvent::MouseButton(
            NativeVideoMouseButtonEvent {
                receipt: crate::mouse_seek_debug::win32_mouse_cleanup_receipt(
                    owner.window_source,
                    owner.receiver_hwnd,
                    cause_message,
                ),
                owner,
                button,
                down: false,
                double_click: false,
                x: 0,
                y: 0,
                shift: false,
                ctrl: false,
                #[cfg(feature = "test-script")]
                smoke_metadata: None,
            },
        ));
    }
}

pub(super) fn emit_synthetic_extra_button_release_if_held(
    held: &mut NativeHeldMouseButtons,
    sink: Option<&NativeVideoWindowEventSink>,
    owner: NativeVideoMouseInputOwner,
    button: NativeVideoMouseButton,
    cause_message: u32,
) {
    if !matches!(
        button,
        NativeVideoMouseButton::Extra1 | NativeVideoMouseButton::Extra2
    ) {
        return;
    }
    let bit = NativeHeldMouseButtons::bit(button);
    if held.reported_bits & bit == 0 {
        return;
    }
    held.reported_bits &= !bit;
    held.captured_bits &= !bit;
    let Some(sink) = sink else {
        return;
    };
    sink.send(NativeVideoWindowEvent::MouseButton(
        NativeVideoMouseButtonEvent {
            receipt: crate::mouse_seek_debug::win32_mouse_cleanup_receipt(
                owner.window_source,
                owner.receiver_hwnd,
                cause_message,
            ),
            owner,
            button,
            down: false,
            double_click: false,
            x: 0,
            y: 0,
            shift: false,
            ctrl: false,
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        },
    ));
}

pub(crate) fn native_video_mouse_seek_hold_terminal(event: &NativeVideoWindowEvent) -> bool {
    matches!(
        event,
        NativeVideoWindowEvent::MouseButton(button)
            if !button.down
                && matches!(button.button, NativeVideoMouseButton::Extra1 | NativeVideoMouseButton::Extra2)
    )
}

#[derive(Clone, Copy, Debug)]
pub struct NativeVideoMouseEvent {
    pub x: i32,
    pub y: i32,
    pub shift: bool,
    pub ctrl: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct NativeVideoMouseButtonEvent {
    pub(crate) receipt: crate::mouse_seek_debug::NativeVideoInputReceipt,
    pub(crate) owner: NativeVideoMouseInputOwner,
    pub button: NativeVideoMouseButton,
    pub down: bool,
    pub double_click: bool,
    pub x: i32,
    pub y: i32,
    pub shift: bool,
    pub ctrl: bool,
    #[cfg(feature = "test-script")]
    pub(crate) smoke_metadata: Option<super::native_ui_smoke::NativeUiSmokeMessageMetadata>,
}

#[derive(Clone, Copy, Debug)]
pub struct NativeVideoMouseWheelEvent {
    pub delta: i16,
    pub x: i32,
    pub y: i32,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum NativeVideoWindowMode {
    Windowed {
        width: u32,
        height: u32,
    },
    /// 通常 top-level window。`rect.left/top` は希望 outer position、
    /// `rect.right/bottom` は希望 client size から導いた右下 (screen coords)。
    WindowedAt {
        rect: RECT,
    },
    Borderless {
        rect: RECT,
    },
    /// メインウィンドウのクライアント領域に重ねる子ウィンドウ (`WS_CHILD`)。
    /// `rect` は親 (= `NativeVideoWindowConfig.owner_hwnd`) のクライアント座標。
    /// in-window 動画再生 (Phase 0) で使う。
    Child {
        rect: RECT,
    },
}

pub struct NativeVideoWindowConfig {
    pub mode: NativeVideoWindowMode,
    pub owner_hwnd: u64,
    /// `false` の場合、HWND は hidden で作成し、呼び出し側が DComp 初期化後に
    /// `show_and_raise` で表示する。native fullscreen presenter の透明期間を避けるため。
    pub initially_visible: bool,
    pub activate_on_show: bool,
    pub close_on_escape: bool,
    pub(crate) event_sink: Option<NativeVideoWindowEventSink>,
    /// この HWND を生成した presenter placement 世代。placement switch で
    /// window を rebuild するたびに presenter 側で +1 され、`WM_CLOSE` が
    /// `CloseRequested { generation }` に焼き込む。App 側は「現世代より古い
    /// close」を stale として棄却する (旧 HWND teardown 由来の遅延 close 対策)。
    pub generation: u64,
}

impl NativeVideoWindowConfig {
    pub fn test_windowed(width: u32, height: u32) -> Self {
        Self {
            mode: NativeVideoWindowMode::Windowed { width, height },
            owner_hwnd: 0,
            initially_visible: true,
            activate_on_show: true,
            close_on_escape: true,
            event_sink: None,
            generation: 0,
        }
    }
}

pub(crate) struct NativeVideoWindow {
    hwnd: HWND,
    generation: u64,
    owner_thread: std::thread::ThreadId,
    _not_send_or_sync: std::marker::PhantomData<std::rc::Rc<()>>,
}

struct WindowState {
    close_on_escape: bool,
    event_sink: Option<NativeVideoWindowEventSink>,
    ime_preediting: bool,
    /// Win32 capture owner for every mouse button held by this presenter HWND.
    held_mouse_buttons: NativeHeldMouseButtons,
    /// Whole-stream `PT_TOUCH` ownership for this presenter HWND. The HUD has
    /// an independent owner set in its own per-HWND `WindowState`.
    touch_ownership: NativeTouchOwnership,
    /// Browser key presses not yet paired with a pump-delivered OS echo (§9).
    /// KEYUP does not retire them: the echo can arrive after release.
    unpaired_browser_presses: [std::collections::VecDeque<u64>; 2],
    /// `NativeVideoWindowConfig.generation` の焼き込み。`WM_CLOSE` で
    /// `CloseRequested { generation }` を stamp するために保持する。
    generation: u64,
}

/// T31 (Codex P2 / 2026-05-16): クラス登録を 1 回に集約し、戻り値を見て
/// `ERROR_CLASS_ALREADY_EXISTS` 以外のエラーは propagation する。旧コードは
/// `RegisterClassW` を `create()` ごとに呼んで戻り値を捨てていたため、
/// (a) 多重起動時の競合ログが拾えない (b) 真のエラーが見過ごされる、の 2 問題
/// があった。`OnceLock<Result<(), String>>` でアトミック初期化する。
fn register_native_video_window_class() -> Result<(), String> {
    use std::sync::OnceLock;
    static REGISTER_RESULT: OnceLock<Result<(), String>> = OnceLock::new();
    REGISTER_RESULT
        .get_or_init(|| unsafe {
            let hmodule = GetModuleHandleW(None)
                .map_err(|e| format!("GetModuleHandleW for native video window class: {e:?}"))?;
            let hinstance = HINSTANCE(hmodule.0);
            let cursor = LoadCursorW(None, IDC_ARROW).ok();
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance,
                hCursor: cursor.unwrap_or_default(),
                lpszClassName: w!("mIVNativeVideoWindow"),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                let err = std::io::Error::last_os_error();
                // ERROR_CLASS_ALREADY_EXISTS = 1410 は同一プロセス内で他経路から
                // 同名クラスが先に登録された場合に出る。挙動上は OK。
                if err.raw_os_error() != Some(1410) {
                    return Err(format!("RegisterClassW NativeVideoWindow: {err:?}"));
                }
            }
            Ok(())
        })
        .clone()
}

/// in-window モードの presenter child HWND。main window のサブクラスプロシージャが
/// 親リサイズ時にこの HWND を同期リサイズする。pump thread が child publish 時に
/// 登録し、host destroy 時に 0 へクリアする。
static IN_WINDOW_VIDEO_CHILD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// pump thread から in-window child HWND を登録 / 解除する (`0` で解除)。
pub fn set_in_window_video_child(hwnd: u64) {
    IN_WINDOW_VIDEO_CHILD.store(hwnd, std::sync::atomic::Ordering::SeqCst);
}

const IN_WINDOW_RESIZE_SUBCLASS_ID: usize = 0x6D69_7631; // "miv1"

/// main window をサブクラス化し、`WM_SIZE` のたびに in-window presenter child を
/// 親クライアント領域へリサイズする。最大化 / 復元 / リサイズドラッグのすべてで
/// child が親に追従する (pump の periodic reflow と併用し、親の `WM_SIZE` を
/// 直接フックするので取りこぼし・遅延がない)。同じ `(proc, id)` の再登録は
/// `SetWindowSubclass` 側で冪等。
pub fn install_in_window_resize_subclass(main_hwnd: u64) -> bool {
    if main_hwnd == 0 {
        return false;
    }
    unsafe {
        SetWindowSubclass(
            HWND(main_hwnd as *mut _),
            Some(in_window_resize_subclass_proc),
            IN_WINDOW_RESIZE_SUBCLASS_ID,
            0,
        )
        .as_bool()
    }
}

fn detached_window_debug_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("MIV_DETACHED_WINDOW_DEBUG").is_some())
}

/// main window サブクラスプロシージャ。`WM_SIZE` を受けたら登録済みの in-window
/// child を親クライアント領域へリサイズする。`SWP_ASYNCWINDOWPOS` で UI スレッドを
/// ブロックせずに child owner pump へ要求を post する。それ以外のメッセージは素通し。
unsafe extern "system" fn in_window_resize_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _ref_data: usize,
) -> LRESULT {
    if msg == WM_SIZE {
        let child = IN_WINDOW_VIDEO_CHILD.load(std::sync::atomic::Ordering::SeqCst);
        if child != 0 {
            let child_hwnd = HWND(child as *mut _);
            unsafe {
                // handle 再利用への防御 (Codex P2): child が生きていて、かつその親が
                // いま resize されている `hwnd` であるときだけリサイズする。
                let is_our_child = IsWindow(Some(child_hwnd)).as_bool()
                    && GetParent(child_hwnd).is_ok_and(|p| p == hwnd);
                if is_our_child {
                    let mut rc = RECT::default();
                    if GetClientRect(hwnd, &mut rc).is_ok() {
                        let w = (rc.right - rc.left).max(1);
                        let h = (rc.bottom - rc.top).max(1);
                        if detached_window_debug_enabled() {
                            crate::logger::log(format!(
                                "[detached-window-debug] placement_trace \
                                 source=in_window_resize_subclass \
                                 event=native_set_window_pos hwnd=0x{:x} parent=0x{:x} \
                                 pos=(0,0) size={}x{}",
                                child_hwnd.0 as usize, hwnd.0 as usize, w, h
                            ));
                        }
                        let _ = crate::presentation_observer::set_window_pos(
                            child_hwnd,
                            None,
                            0,
                            0,
                            w,
                            h,
                            SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS,
                            crate::presentation_observer::WindowRole::Presenter,
                            "in_window_resize_subclass",
                        );
                    }
                }
            }
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

impl NativeVideoWindow {
    #[track_caller]
    fn assert_owner_thread(&self) {
        assert_eq!(
            std::thread::current().id(),
            self.owner_thread,
            "NativeVideoWindow operation ran on a non-owner thread"
        );
    }

    pub(crate) fn create(config: NativeVideoWindowConfig) -> Result<Self, String> {
        register_native_video_window_class()?;
        if matches!(config.mode, NativeVideoWindowMode::Child { .. }) && config.owner_hwnd == 0 {
            return Err(
                "Child native video window requires a parent HWND, but owner_hwnd is 0".to_string(),
            );
        }
        unsafe {
            let hmodule = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e:?}"))?;
            let hinstance = HINSTANCE(hmodule.0);

            let (ex_style, style, x, y, width, height, raise_on_show) = match config.mode {
                NativeVideoWindowMode::Windowed { width, height } => {
                    let mut style = WS_OVERLAPPEDWINDOW;
                    if config.initially_visible {
                        style |= WS_VISIBLE;
                    }
                    let ex_style = WINDOW_EX_STYLE::default();
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: width as i32,
                        bottom: height as i32,
                    };
                    AdjustWindowRectEx(&mut rect, style, false, ex_style)
                        .map_err(|e| format!("AdjustWindowRectEx: {e:?}"))?;
                    (
                        ex_style,
                        style,
                        CW_USEDEFAULT,
                        CW_USEDEFAULT,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        false,
                    )
                }
                NativeVideoWindowMode::WindowedAt { rect } => {
                    let mut style = WS_OVERLAPPEDWINDOW;
                    if config.initially_visible {
                        style |= WS_VISIBLE;
                    }
                    let ex_style = WINDOW_EX_STYLE::default();
                    let client_w = (rect.right - rect.left).max(1);
                    let client_h = (rect.bottom - rect.top).max(1);
                    let mut outer = RECT {
                        left: 0,
                        top: 0,
                        right: client_w,
                        bottom: client_h,
                    };
                    AdjustWindowRectEx(&mut outer, style, false, ex_style)
                        .map_err(|e| format!("AdjustWindowRectEx(WindowedAt): {e:?}"))?;
                    (
                        ex_style,
                        style,
                        rect.left,
                        rect.top,
                        outer.right - outer.left,
                        outer.bottom - outer.top,
                        false,
                    )
                }
                NativeVideoWindowMode::Borderless { rect } => {
                    let mut style = WS_POPUP | WS_CLIPSIBLINGS | WS_CLIPCHILDREN;
                    if config.initially_visible {
                        style |= WS_VISIBLE;
                    }
                    let ex_style = WS_EX_NOREDIRECTIONBITMAP;
                    (
                        ex_style,
                        style,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        true,
                    )
                }
                NativeVideoWindowMode::Child { rect } => {
                    // in-window 再生: presenter HWND を main HWND の子にする。
                    // 親クライアント座標で配置し、親に自動クリップ・自動移動させる。
                    let mut style = WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN;
                    if config.initially_visible {
                        style |= WS_VISIBLE;
                    }
                    // 子には WS_EX_NOREDIRECTIONBITMAP を付けない (Chromium の child
                    // compositor window と同じ。DComp target は子 HWND でも作れる)。
                    let ex_style = WINDOW_EX_STYLE::default();
                    (
                        ex_style,
                        style,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        false,
                    )
                }
            };

            let state = Box::new(WindowState {
                close_on_escape: config.close_on_escape,
                event_sink: config.event_sink,
                ime_preediting: false,
                held_mouse_buttons: NativeHeldMouseButtons::default(),
                touch_ownership: NativeTouchOwnership::default(),
                unpaired_browser_presses: Default::default(),
                generation: config.generation,
            });
            let state_ptr = Box::into_raw(state);
            let owner_hwnd = if config.owner_hwnd != 0 {
                Some(HWND(config.owner_hwnd as *mut _))
            } else {
                None
            };
            let hwnd = match CreateWindowExW(
                ex_style,
                w!("mIVNativeVideoWindow"),
                w!("mIV Native Video Window"),
                style,
                x,
                y,
                width,
                height,
                owner_hwnd,
                None,
                Some(hinstance),
                Some(state_ptr.cast()),
            ) {
                Ok(hwnd) => hwnd,
                Err(err) => {
                    let _ = Box::from_raw(state_ptr);
                    return Err(format!("CreateWindowExW: {err:?}"));
                }
            };
            crate::presentation_observer::register(
                crate::presentation_observer::WindowRole::Presenter,
                hwnd.0 as usize as u64,
            );
            crate::dwm_transitions::disable_transitions_for_window(hwnd);
            if config.initially_visible {
                let _ = if config.activate_on_show {
                    crate::presentation_observer::show_window(
                        hwnd,
                        SW_SHOW,
                        crate::presentation_observer::WindowRole::Presenter,
                        "NativeVideoWindow::create",
                    )
                } else {
                    crate::presentation_observer::show_window(
                        hwnd,
                        SW_SHOWNOACTIVATE,
                        crate::presentation_observer::WindowRole::Presenter,
                        "NativeVideoWindow::create",
                    )
                };
            }
            if config.initially_visible && raise_on_show && config.activate_on_show {
                bring_hwnd_to_front(hwnd);
                log_window_state("created", hwnd);
            } else if !config.initially_visible {
                log_window_state("created-hidden", hwnd);
            }
            Ok(Self {
                hwnd,
                generation: config.generation,
                owner_thread: std::thread::current().id(),
                _not_send_or_sync: std::marker::PhantomData,
            })
        }
    }

    pub(crate) fn hwnd(&self) -> HWND {
        self.assert_owner_thread();
        self.hwnd
    }

    pub(crate) fn generation(&self) -> u64 {
        self.assert_owner_thread();
        self.generation
    }

    pub(crate) fn show_and_raise(&self) -> bool {
        self.assert_owner_thread();
        if self.hwnd.0.is_null() {
            return false;
        }
        let t0 = std::time::Instant::now();
        unsafe {
            if !IsWindow(Some(self.hwnd)).as_bool() {
                return false;
            }
            crate::dwm_transitions::disable_transitions_for_window(self.hwnd);
        }
        let dwm_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let show_t0 = std::time::Instant::now();
        unsafe {
            let _ = crate::presentation_observer::show_window(
                self.hwnd,
                SW_SHOW,
                crate::presentation_observer::WindowRole::Presenter,
                "NativeVideoWindow::show_and_raise",
            );
        }
        let show_ms = show_t0.elapsed().as_secs_f64() * 1000.0;
        let raise_t0 = std::time::Instant::now();
        let raised = bring_hwnd_to_front(self.hwnd);
        let raise_ms = raise_t0.elapsed().as_secs_f64() * 1000.0;
        crate::logger::log(format!(
            "[native-video] show_and_raise dwm={dwm_ms:.1}ms show_window={show_ms:.1} \
             set_window_pos={raise_ms:.1}"
        ));
        log_window_state("shown", self.hwnd);
        raised
    }

    pub(crate) fn show_no_activate(&self) -> bool {
        self.assert_owner_thread();
        if self.hwnd.0.is_null() {
            return false;
        }
        let t0 = std::time::Instant::now();
        unsafe {
            if !IsWindow(Some(self.hwnd)).as_bool() {
                return false;
            }
            crate::dwm_transitions::disable_transitions_for_window(self.hwnd);
        }
        let dwm_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let show_t0 = std::time::Instant::now();
        unsafe {
            let _ = crate::presentation_observer::show_window(
                self.hwnd,
                SW_SHOWNOACTIVATE,
                crate::presentation_observer::WindowRole::Presenter,
                "NativeVideoWindow::show_no_activate",
            );
        }
        let show_ms = show_t0.elapsed().as_secs_f64() * 1000.0;
        let swp_t0 = std::time::Instant::now();
        unsafe {
            let _ = crate::presentation_observer::set_window_pos(
                self.hwnd,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                crate::presentation_observer::WindowRole::Presenter,
                "NativeVideoWindow::show_no_activate",
            );
        }
        crate::logger::log(format!(
            "[native-video] show_no_activate dwm={dwm_ms:.1}ms show_window={show_ms:.1} \
             set_window_pos={:.1}",
            swp_t0.elapsed().as_secs_f64() * 1000.0,
        ));
        log_window_state("shown-noactivate", self.hwnd);
        true
    }

    /// ウィンドウを非表示にする (`SW_HIDE`)。破棄はせず、後で `show_and_raise` /
    /// `show_no_activate` で再表示できる (Inc 7 hidden presenter: 動画→音声モード中は
    /// presenter ウィンドウを hide して egui 音楽ビューを見せる)。
    pub(crate) fn hide(&self) -> bool {
        self.assert_owner_thread();
        if self.hwnd.0.is_null() {
            return false;
        }
        unsafe {
            if !IsWindow(Some(self.hwnd)).as_bool() {
                return false;
            }
            crate::dwm_transitions::disable_transitions_for_window(self.hwnd);
            let _ = crate::presentation_observer::show_window(
                self.hwnd,
                SW_HIDE,
                crate::presentation_observer::WindowRole::Presenter,
                "NativeVideoWindow::hide",
            );
        }
        log_window_state("hidden", self.hwnd);
        true
    }

    pub(crate) fn destroy(&mut self) {
        self.assert_owner_thread();
        if self.hwnd.0.is_null() {
            return;
        }
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                // in-window child の global 登録を DestroyWindow の **前** に解除する。
                // 「DestroyWindow 後・解除前」の窓で main の WM_SIZE が来ると、再利用
                // された handle を subclass が掴む恐れがあるため (Codex P2)。CAS で
                // 「自分の HWND のときだけ」0 にする (fullscreen window では global は
                // 別値/0 なので no-op)。
                let _ = IN_WINDOW_VIDEO_CHILD.compare_exchange(
                    self.hwnd.0 as u64,
                    0,
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                );
                let _ = crate::presentation_observer::destroy_window(
                    self.hwnd,
                    crate::presentation_observer::WindowRole::Presenter,
                    "NativeVideoWindow::destroy",
                );
            }
        }
        crate::presentation_observer::unregister(
            crate::presentation_observer::WindowRole::Presenter,
            self.hwnd.0 as usize as u64,
        );
        self.hwnd = HWND::default();
    }
}

pub fn bring_to_front(hwnd_raw: u64) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut _);
        if !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        bring_hwnd_to_front(hwnd)
    }
}

/// HWND owner pump のメッセージループを即時に起こすため、
/// 良性の `WM_NULL` を post する (Inc 7 hidden presenter: hide/show コマンドを
/// アイドル中の presenter に素早く反映させる)。`WM_NULL` は wndproc で `DefWindowProcW`
/// に落ちるだけなので副作用は無い。
pub fn post_wake(hwnd_raw: u64) {
    if hwnd_raw == 0 {
        return;
    }
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut _);
        if !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }
}

pub fn minimize_window(hwnd_raw: u64) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut _);
        if !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        let ok = PostMessageW(
            Some(hwnd),
            WM_SYSCOMMAND,
            WPARAM(SC_MINIMIZE as usize),
            LPARAM(0),
        )
        .is_ok();
        log_window_state("minimize-posted", hwnd);
        ok
    }
}

pub fn foreground_belongs_to_current_process() -> bool {
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.0.is_null() {
            return true;
        }
        let mut foreground_pid = 0_u32;
        let _ = GetWindowThreadProcessId(foreground, Some(&mut foreground_pid));
        foreground_pid == 0 || foreground_pid == GetCurrentProcessId()
    }
}

pub fn foreground_hwnd() -> u64 {
    unsafe { GetForegroundWindow().0 as u64 }
}

/// Snapshot the strict process-owned foreground target once for physical input.
/// Unknown/null ownership suppresses gamepad actions, as at the old ingress.
#[cfg(not(test))]
pub(crate) fn foreground_process_hwnd() -> Option<u64> {
    unsafe {
        let hwnd = GetForegroundWindow();
        hwnd_belongs_to_current_process_strict(hwnd).then_some(hwnd.0 as u64)
    }
}

/// Foreground ownership shared by presenter recovery, HUD input and the VST host.
/// A bridge process is not sufficient evidence: only its registered, visible
/// editor window (or a child of that window) belongs to this UI group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ForegroundUiGroup {
    OwnProcess,
    RegisteredEditor,
    OtherBridgeWindow,
    External,
    Unknown,
}

pub(crate) fn classify_foreground_ui_group(
    foreground_hwnd: u64,
    foreground_pid: u32,
    own_pid: u32,
    root_hwnd: u64,
    editor_hwnd_pids: &std::collections::HashMap<u64, u32>,
    bridge_pids: &std::collections::HashSet<u32>,
) -> ForegroundUiGroup {
    if foreground_hwnd == 0 || foreground_pid == 0 {
        ForegroundUiGroup::Unknown
    } else if foreground_pid == own_pid {
        ForegroundUiGroup::OwnProcess
    } else if editor_hwnd_pids.get(&foreground_hwnd) == Some(&foreground_pid)
        || editor_hwnd_pids.get(&root_hwnd) == Some(&foreground_pid)
    {
        ForegroundUiGroup::RegisteredEditor
    } else if bridge_pids.contains(&foreground_pid) {
        ForegroundUiGroup::OtherBridgeWindow
    } else {
        ForegroundUiGroup::External
    }
}

pub(crate) fn hud_down_should_claim_presenter_focus(group: ForegroundUiGroup) -> bool {
    group != ForegroundUiGroup::RegisteredEditor
}

pub(crate) fn foreground_ui_group(
    editor_hwnd_pids: &std::collections::HashMap<u64, u32>,
    bridge_pids: &std::collections::HashSet<u32>,
) -> ForegroundUiGroup {
    let hwnd = unsafe { GetForegroundWindow() };
    ui_group_for_hwnd(hwnd.0 as u64, editor_hwnd_pids, bridge_pids)
}

pub(crate) fn ui_group_for_hwnd(
    hwnd_raw: u64,
    editor_hwnd_pids: &std::collections::HashMap<u64, u32>,
    bridge_pids: &std::collections::HashSet<u32>,
) -> ForegroundUiGroup {
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor};

    unsafe {
        if hwnd_raw == 0 {
            return ForegroundUiGroup::Unknown;
        }
        let hwnd = HWND(hwnd_raw as *mut _);
        let mut pid = 0_u32;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let root = GetAncestor(hwnd, GA_ROOT);
        let candidate = if editor_hwnd_pids.contains_key(&(hwnd.0 as u64)) {
            hwnd
        } else {
            root
        };
        let registered_visible = !candidate.0.is_null()
            && editor_hwnd_pids.contains_key(&(candidate.0 as u64))
            && IsWindow(Some(candidate)).as_bool()
            && IsWindowVisible(candidate).as_bool();
        let empty_editors = std::collections::HashMap::new();
        classify_foreground_ui_group(
            hwnd.0 as u64,
            pid,
            GetCurrentProcessId(),
            root.0 as u64,
            if registered_visible {
                editor_hwnd_pids
            } else {
                &empty_editors
            },
            bridge_pids,
        )
    }
}

static VST_BUTTON_TRACE_LINES: AtomicU32 = AtomicU32::new(0);

pub(crate) fn vst_button_editor_hint(editor_hwnds: &std::collections::HashSet<u64>) -> u64 {
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor};
    unsafe {
        let foreground = GetForegroundWindow();
        let root = if foreground.0.is_null() {
            foreground
        } else {
            GetAncestor(foreground, GA_ROOT)
        };
        [foreground.0 as u64, root.0 as u64]
            .into_iter()
            .find(|raw| editor_hwnds.contains(raw))
            .or_else(|| editor_hwnds.iter().copied().next())
            .unwrap_or(0)
    }
}

/// Normal-log probe for a VST button edge, bounded across the process. The
/// editor snapshot comes from the active bridge; no bridge IPC is performed.
pub(crate) fn log_vst_button_probe(
    edge: &str,
    editor_hwnds: &std::collections::HashSet<u64>,
    editor_raw_hint: Option<u64>,
    presenter_hwnd: u64,
    hud_hwnd: u64,
    toggle_ran: bool,
) {
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GWL_EXSTYLE, GetWindow, IsIconic, WS_EX_TOPMOST,
    };

    if editor_hwnds.is_empty() || VST_BUTTON_TRACE_LINES.fetch_add(1, Ordering::Relaxed) >= 64 {
        return;
    }
    unsafe {
        let foreground = GetForegroundWindow();
        let foreground_root = if foreground.0.is_null() {
            HWND(std::ptr::null_mut())
        } else {
            windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                foreground,
                windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
            )
        };
        let foreground_editor = [foreground.0 as u64, foreground_root.0 as u64]
            .into_iter()
            .find(|raw| editor_hwnds.contains(raw));
        let editor_raw = editor_raw_hint
            .or(foreground_editor)
            .or_else(|| editor_hwnds.iter().copied().next())
            .unwrap_or(0);
        let editor = HWND(editor_raw as *mut _);
        let editor_alive = editor_raw != 0 && IsWindow(Some(editor)).as_bool();
        let mut foreground_pid = 0_u32;
        if !foreground.0.is_null() {
            let _ = GetWindowThreadProcessId(foreground, Some(&mut foreground_pid));
        }
        let owner = if editor_alive {
            GetWindow(editor, GW_OWNER).unwrap_or_default().0 as u64
        } else {
            0
        };
        let topmost = |raw: u64| {
            raw != 0
                && (GetWindowLongPtrW(HWND(raw as *mut _), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0)
                    != 0
        };
        crate::logger::log(format!(
            "[vst-button] edge={edge} foreground=0x{:x} pid={} editor=0x{:x} editor_alive={} foreground_editor={} editor_count={} owner=0x{:x} visible={} topmost={} iconic={} presenter=0x{:x} presenter_topmost={} hud=0x{:x} hud_topmost={} toggle_ran={toggle_ran}",
            foreground.0 as u64,
            foreground_pid,
            editor_raw,
            editor_alive,
            foreground_editor.is_some(),
            editor_hwnds.len(),
            owner,
            editor_alive && IsWindowVisible(editor).as_bool(),
            editor_alive && topmost(editor_raw),
            editor_alive && IsIconic(editor).as_bool(),
            presenter_hwnd,
            topmost(presenter_hwnd),
            hud_hwnd,
            topmost(hud_hwnd),
        ));
    }
}

pub fn thread_focus_hwnd() -> u64 {
    unsafe { GetFocus().0 as u64 }
}

/// `foreground_belongs_to_current_process` の保守的版。
/// foreground=null / pid=0 の不確定ケースは false を返す
/// (= 「mIV が前面と確信できない」場合は奪還しない)。
pub fn foreground_belongs_to_current_process_strict() -> bool {
    hwnd_belongs_to_current_process_strict(unsafe { GetForegroundWindow() })
}

fn hwnd_belongs_to_current_process_strict(hwnd: HWND) -> bool {
    unsafe {
        if hwnd.0.is_null() {
            return false;
        }
        let mut foreground_pid = 0_u32;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut foreground_pid));
        foreground_pid != 0 && foreground_pid == GetCurrentProcessId()
    }
}

pub fn is_window_alive(hwnd_raw: u64) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    unsafe { IsWindow(Some(HWND(hwnd_raw as *mut _))).as_bool() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AttachSpanSamplePoint {
    BeforeAttach,
    AfterAttach,
    AfterFocus,
    AfterDetach,
}

impl AttachSpanSamplePoint {
    const fn as_str(self) -> &'static str {
        match self {
            Self::BeforeAttach => "before_attach",
            Self::AfterAttach => "after_attach",
            Self::AfterFocus => "after_focus",
            Self::AfterDetach => "after_detach",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct AttachSpanSample {
    point: AttachSpanSamplePoint,
    modifiers: crate::modifier_probe::SidedModifierSnapshot,
}

#[derive(Debug)]
struct AttachSpanProbe {
    enabled: bool,
    this_tid: u32,
    foreground_tid: u32,
    partner_is_miv_ui_thread: bool,
    samples: Vec<AttachSpanSample>,
}

impl AttachSpanProbe {
    fn new(
        enabled: bool,
        this_tid: u32,
        foreground_tid: u32,
        partner_is_miv_ui_thread: bool,
    ) -> Self {
        Self {
            enabled,
            this_tid,
            foreground_tid,
            partner_is_miv_ui_thread,
            samples: Vec::new(),
        }
    }

    fn record(&mut self, point: AttachSpanSamplePoint) {
        self.record_with(point, crate::modifier_probe::sample_sided_modifier_snapshot);
    }

    fn record_with(
        &mut self,
        point: AttachSpanSamplePoint,
        sample: impl FnOnce() -> crate::modifier_probe::SidedModifierSnapshot,
    ) {
        if !self.enabled {
            return;
        }
        self.samples.push(AttachSpanSample {
            point,
            modifiers: sample(),
        });
    }

    fn into_fields(
        self,
        attach_ok: bool,
        detach_ok: bool,
    ) -> Option<Vec<(&'static str, serde_json::Value)>> {
        if !self.enabled {
            return None;
        }
        let samples = self
            .samples
            .into_iter()
            .map(|sample| {
                let serde_json::Value::Object(mut fields) = sample.modifiers.into_value() else {
                    unreachable!("sided modifier snapshot must serialize as an object");
                };
                fields.insert(
                    "point".to_owned(),
                    serde_json::Value::from(sample.point.as_str()),
                );
                serde_json::Value::Object(fields)
            })
            .collect();
        Some(vec![
            ("this_tid", serde_json::Value::from(self.this_tid)),
            (
                "foreground_tid",
                serde_json::Value::from(self.foreground_tid),
            ),
            (
                "partner_is_miv_ui_thread",
                serde_json::Value::from(self.partner_is_miv_ui_thread),
            ),
            ("attach_ok", serde_json::Value::from(attach_ok)),
            ("detach_ok", serde_json::Value::from(detach_ok)),
            ("samples", serde_json::Value::Array(samples)),
        ])
    }

    fn emit(self, attach_ok: bool, detach_ok: bool) {
        let Some(fields) = self.into_fields(attach_ok, detach_ok) else {
            return;
        };
        crate::perf::event(
            "native_presenter",
            "attach_thread_input_probe",
            None,
            0,
            &fields,
        );
    }
}

/// `hwnd_raw` が child window なら、現在の親 HWND を返す。
///
/// HWND の生存だけでは、detached viewer host の再生成後も presenter child が旧 host の
/// 子として残っている状態を区別できない。呼び出し側はこの実 OS 関係を現在の registry
/// owner と比較し、必要なときだけ placement switch を行う。
pub fn window_parent(hwnd_raw: u64) -> Option<u64> {
    if hwnd_raw == 0 {
        return None;
    }
    unsafe {
        GetParent(HWND(hwnd_raw as *mut _))
            .ok()
            .map(|parent| parent.0 as usize as u64)
            .filter(|parent| *parent != 0)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ForegroundClaimReport {
    pub foreground_hwnd: u64,
    pub post_foreground_hwnd: u64,
    pub target_hwnd: u64,
    pub attach_thread_input_ok: bool,
    pub set_foreground_ok: bool,
    pub set_active_ok: bool,
    pub set_focus_ok: bool,
}

/// `SetForegroundWindow` cooperative ルールを掻い潜って HWND を最前面に上げる。
/// Alt+Tab で他アプリが foreground を持っている状態でも安定して動く best-effort。
/// 詳細ログ用に各 API 結果を返す。
///
/// `target_hwnd_raw == 0` または `!IsWindow(target)` の場合は何もせず、
/// 全 ok=false の report を返す (共通 utility なので呼び出し側で stale HWND を
/// 渡しても安全に no-op になる)。
pub fn claim_foreground(target_hwnd_raw: u64) -> ForegroundClaimReport {
    if target_hwnd_raw == 0 || !is_window_alive(target_hwnd_raw) {
        return ForegroundClaimReport {
            target_hwnd: target_hwnd_raw,
            ..ForegroundClaimReport::default()
        };
    }
    unsafe {
        let target = HWND(target_hwnd_raw as *mut c_void);
        let foreground = GetForegroundWindow();
        let this_tid = GetCurrentThreadId();
        let foreground_tid = if !foreground.0.is_null() {
            GetWindowThreadProcessId(foreground, None)
        } else {
            0
        };
        let ui_thread_id = crate::modifier_probe::ui_thread_id();
        let mut attach_probe = AttachSpanProbe::new(
            crate::perf::is_enabled(),
            this_tid,
            foreground_tid,
            ui_thread_id != 0 && foreground_tid == ui_thread_id,
        );
        attach_probe.record(AttachSpanSamplePoint::BeforeAttach);
        let attached = foreground_tid != 0
            && foreground_tid != this_tid
            && AttachThreadInput(this_tid, foreground_tid, true).as_bool();
        if attached {
            attach_probe.record(AttachSpanSamplePoint::AfterAttach);
        }
        let set_foreground_ok = crate::presentation_observer::set_foreground_window(
            target,
            crate::presentation_observer::WindowRole::Presenter,
            "claim_foreground",
        );
        let set_active_ok = crate::presentation_observer::set_active_window(
            target,
            crate::presentation_observer::WindowRole::Presenter,
            "claim_foreground",
        )
        .is_ok();
        let set_focus_ok = crate::presentation_observer::set_focus(
            Some(target),
            crate::presentation_observer::WindowRole::Presenter,
            "claim_foreground",
        )
        .is_ok();
        attach_probe.record(AttachSpanSamplePoint::AfterFocus);
        let post_foreground = GetForegroundWindow();
        let detach_ok = attached && AttachThreadInput(this_tid, foreground_tid, false).as_bool();
        attach_probe.record(AttachSpanSamplePoint::AfterDetach);
        attach_probe.emit(attached, detach_ok);
        ForegroundClaimReport {
            foreground_hwnd: foreground.0 as u64,
            post_foreground_hwnd: post_foreground.0 as u64,
            target_hwnd: target.0 as u64,
            attach_thread_input_ok: attached,
            set_foreground_ok,
            set_active_ok,
            set_focus_ok,
        }
    }
}

fn bring_hwnd_to_front(hwnd: HWND) -> bool {
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
        crate::presentation_observer::set_window_pos(
            hwnd,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            flags,
            crate::presentation_observer::WindowRole::Presenter,
            "bring_hwnd_to_front",
        )
        .is_ok()
    }
}

pub fn log_state(hwnd_raw: u64, label: &str) {
    if hwnd_raw == 0 {
        return;
    }
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut _);
        if IsWindow(Some(hwnd)).as_bool() {
            log_window_state(label, hwnd);
        }
    }
}

fn log_window_state(label: &str, hwnd: HWND) {
    unsafe {
        let mut rect = RECT::default();
        let rect_ok = GetWindowRect(hwnd, &mut rect).is_ok();
        let visible = IsWindowVisible(hwnd).as_bool();
        #[cfg(not(test))]
        let foreground = GetForegroundWindow();
        #[cfg(test)]
        let foreground = HWND(crate::test_native_focus::foreground_hwnd() as *mut _);
        crate::logger::log(format!(
            "[native-video] window {label}: hwnd=0x{:x} visible={} rect_ok={} rect=({},{} {}x{}) foreground=0x{:x}",
            hwnd.0 as usize,
            visible,
            rect_ok,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            foreground.0 as usize
        ));
        crate::perf::event(
            "native_presenter",
            "window_state",
            None,
            0,
            &[
                ("label", serde_json::Value::from(label)),
                ("hwnd", serde_json::Value::from(hwnd.0 as usize as u64)),
                ("visible", serde_json::Value::from(visible)),
                ("rect_ok", serde_json::Value::from(rect_ok)),
                ("left", serde_json::Value::from(rect.left)),
                ("top", serde_json::Value::from(rect.top)),
                ("width", serde_json::Value::from(rect.right - rect.left)),
                ("height", serde_json::Value::from(rect.bottom - rect.top)),
                (
                    "foreground",
                    serde_json::Value::from(foreground.0 as usize as u64),
                ),
            ],
        );
    }
}

impl Drop for NativeVideoWindow {
    fn drop(&mut self) {
        self.destroy();
    }
}

pub fn pump_thread_messages() -> bool {
    pump_thread_messages_inner(None)
}

pub(crate) fn pump_thread_messages_with_health(
    health: &super::native_window_health::NativeWindowHealth,
) -> bool {
    pump_thread_messages_inner(Some(health))
}

fn pump_thread_messages_inner(
    health: Option<&super::native_window_health::NativeWindowHealth>,
) -> bool {
    let mut quit = false;
    unsafe {
        let mut msg = MSG::default();
        loop {
            let has_message = {
                let _peek = crate::mouse_seek_debug::begin_native_message_peek();
                PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool()
            };
            if !has_message {
                break;
            }
            if msg.message == super::native_window_health::NATIVE_WINDOW_HEALTH_PING {
                if let Some(health) = health {
                    health.acknowledge_pump_ping(msg.lParam.0 as u64, msg.wParam.0 as u64);
                }
                continue;
            }
            if msg.message == windows::Win32::UI::WindowsAndMessaging::WM_QUIT {
                quit = true;
                break;
            }
            {
                let _translate = crate::mouse_seek_debug::begin_native_message_translate(
                    msg.hwnd.0 as usize as u64,
                    msg.message,
                    msg.wParam.0,
                    msg.lParam.0,
                );
                let _ = TranslateMessage(&msg);
            }
            {
                let _dispatch = crate::mouse_seek_debug::begin_native_message_dispatch(
                    msg.hwnd.0 as usize as u64,
                    msg.message,
                    msg.wParam.0,
                    msg.lParam.0,
                );
                DispatchMessageW(&msg);
            }
            if let Some(health) = health {
                health.record_message_dispatched();
            }
        }
    }
    quit
}

/// Ends the dedicated pump loop after its typed Shutdown reducer has destroyed
/// every pump-owned HWND. Individual HWND destruction never calls this.
pub(crate) fn post_typed_pump_quit() {
    unsafe { PostQuitMessage(0) };
}

/// `thread::sleep` の message 対応版。最大 `ms` ミリ秒待つが、呼び出しスレッドの
/// メッセージキューに何か届いた時点でタイムアウト前でも即座に返る。これにより
/// presenter スレッドのアイドル待機中に来た `WM_WINDOWPOSCHANGED` (リサイズ) 等を
/// 1 アイドル周期ぶん待たずに拾える。返ったあとは呼び出し側が通常どおりループ先頭で
/// `pump_thread_messages` する前提 (この関数自体はメッセージを除去しない)。
pub fn sleep_until_message(ms: u32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, QS_ALLINPUT,
    };
    unsafe {
        let _ = MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
    }
}

fn native_touch_gestures_disabled() -> bool {
    static DISABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DISABLED.get_or_init(|| std::env::var_os("MIV_DISABLE_TOUCH_GESTURES").is_some())
}

fn pointer_type_probe(pointer_id: u32) -> NativePointerTypeProbe {
    let mut pointer_type = POINTER_INPUT_TYPE::default();
    match unsafe { GetPointerType(pointer_id, &mut pointer_type) } {
        Ok(()) if pointer_type == PT_TOUCH => NativePointerTypeProbe::Touch,
        Ok(()) => NativePointerTypeProbe::NonTouch,
        Err(_) => NativePointerTypeProbe::Failed,
    }
}

#[derive(Clone, Copy)]
struct PointerClientInfo {
    x: i32,
    y: i32,
    cancelled: bool,
}

fn pointer_client_info(hwnd: HWND, pointer_id: u32) -> Option<PointerClientInfo> {
    let mut info = POINTER_INFO::default();
    unsafe { GetPointerInfo(pointer_id, &mut info) }.ok()?;
    let mut client = info.ptPixelLocation;
    // `ptPixelLocation` is in physical screen pixels. ScreenToClient is HWND
    // based, so the conversion remains valid when a presenter spans monitors.
    if !unsafe { ScreenToClient(hwnd, &mut client) }.as_bool() {
        return None;
    }
    Some(PointerClientInfo {
        x: client.x,
        y: client.y,
        cancelled: info.pointerFlags & POINTER_FLAG_CANCELED == POINTER_FLAG_CANCELED,
    })
}

fn send_touch_event(
    ownership: &mut NativeTouchOwnership,
    sink: Option<&NativeVideoWindowEventSink>,
    source: NativeVideoWindowSource,
    pointer_id: u32,
    position: [i32; 2],
    phase: NativeVideoTouchPhase,
    suppress_widget_primary: bool,
) {
    if let Some(sink) = sink {
        use crate::key_input::NativeMediaTouchRoute as Route;
        let mut route = ownership.input_route(pointer_id);
        if phase == NativeVideoTouchPhase::Start && matches!(route, Route::Unstarted) {
            route = match &sink.detached_activation_host {
                NativeDetachedTouchHost::Unbound => Route::Regular,
                NativeDetachedTouchHost::Unavailable => Route::Suppressed,
                NativeDetachedTouchHost::Bound {
                    allocation,
                    source_epoch,
                    output_cancel,
                } => crate::key_input::begin_native_media_touch(
                    allocation,
                    egui::Id::unique((
                        "native-canvas-contact",
                        sink.epoch,
                        source == NativeVideoWindowSource::Presenter,
                        pointer_id,
                    )),
                    Arc::clone(source_epoch),
                    sink.pump_route.native_input_epoch(),
                    sink.epoch,
                    Arc::clone(output_cancel),
                    source == NativeVideoWindowSource::Presenter,
                    ownership.only_contact(pointer_id),
                ),
            };
            ownership.set_input_route(pointer_id, route.clone());
        }
        if let Route::ActivateOnly(token) | Route::CommandOwned(token) = &route {
            if matches!(
                phase,
                NativeVideoTouchPhase::End | NativeVideoTouchPhase::Cancel
            ) {
                crate::key_input::end_native_media_touch(
                    token,
                    phase == NativeVideoTouchPhase::Cancel,
                );
            }
        }
        if matches!(route, Route::ActivateOnly(_) | Route::Suppressed) {
            return;
        }
        sink.send(NativeVideoWindowEvent::Touch(NativeVideoTouchEvent {
            source,
            pointer_id,
            x: position[0],
            y: position[1],
            phase,
            suppress_widget_primary,
        }));
    }
}

fn log_touch_ownership(
    source: NativeVideoWindowSource,
    pointer_id: u32,
    decision: NativeTouchOwnershipDecision,
) {
    match decision {
        NativeTouchOwnershipDecision::Owned => crate::touch_debug::log_native_touch_ownership(
            source.touch_debug_window(),
            pointer_id,
            true,
            "pt_touch_owned",
        ),
        NativeTouchOwnershipDecision::Passed(reason) => {
            crate::touch_debug::log_native_touch_ownership(
                source.touch_debug_window(),
                pointer_id,
                false,
                reason.label(),
            )
        }
    }
}

#[derive(Clone, Copy)]
struct NativeTouchPointerPolicy {
    source: NativeVideoWindowSource,
    suppress_widget_primary: bool,
    request_focus_claim: bool,
}

fn is_native_touch_pointer_message(msg: u32) -> bool {
    matches!(
        msg,
        WM_POINTERDOWN
            | WM_POINTERUPDATE
            | WM_POINTERUP
            | WM_POINTERCAPTURECHANGED
            | WM_POINTERENTER
            | WM_POINTERLEAVE
    )
}

fn presenter_root_is_foreground(hwnd: HWND, foreground: impl FnOnce() -> HWND) -> bool {
    let foreground = foreground();
    !foreground.0.is_null() && foreground == unsafe { GetAncestor(hwnd, GA_ROOT) }
}

fn presenter_mouse_activation_eats(
    is_child: bool,
    hit_test: u32,
    trigger_msg: u32,
    root_is_foreground: bool,
) -> bool {
    hit_test == HTCLIENT as u32
        && matches!(trigger_msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
        && (!is_child || !root_is_foreground)
}

fn handle_presenter_mouse_activation(
    hwnd: HWND,
    lparam: LPARAM,
    sink: Option<&NativeVideoWindowEventSink>,
    foreground: impl FnOnce() -> HWND,
) -> LRESULT {
    let trigger_msg = ((lparam.0 >> 16) & 0xffff) as u32;
    let is_child = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CHILD.0 != 0 };
    if presenter_mouse_activation_eats(
        is_child,
        (lparam.0 & 0xffff) as u32,
        trigger_msg,
        presenter_root_is_foreground(hwnd, foreground),
    ) {
        if let Some(sink) = sink {
            let owner = sink.mouse_input_owner(hwnd.0 as u64);
            sink.send(NativeVideoWindowEvent::MouseActivationEaten(
                NativeVideoMouseActivationEvent {
                    receipt: crate::mouse_seek_debug::win32_mouse_button_receipt(
                        owner.window_source,
                        owner.receiver_hwnd,
                        WM_MOUSEACTIVATE,
                        0,
                    ),
                    owner,
                },
            ));
        }
        LRESULT(MA_ACTIVATEANDEAT as isize)
    } else {
        LRESULT(MA_ACTIVATE as isize)
    }
}

fn presenter_touch_pointer_policy(
    ownership: &NativeTouchOwnership,
    hwnd: HWND,
    foreground: impl FnOnce() -> HWND,
    presenter_has_thread_focus: bool,
) -> NativeTouchPointerPolicy {
    let root_is_foreground = presenter_root_is_foreground(hwnd, foreground);
    NativeTouchPointerPolicy {
        source: NativeVideoWindowSource::Presenter,
        suppress_widget_primary: ownership.has_suppressed_widget_stream()
            || native_touch_is_activation_tap(root_is_foreground),
        request_focus_claim: native_touch_should_request_focus_claim(
            ownership.is_empty(),
            root_is_foreground,
            presenter_has_thread_focus,
        ),
    }
}

fn handle_presenter_pointer_message(hwnd: HWND, msg: u32, wparam: WPARAM) -> Option<LRESULT> {
    if !is_native_touch_pointer_message(msg) {
        return None;
    }
    let state = window_state_mut(hwnd)?;
    if msg != WM_POINTERDOWN {
        let WindowState {
            event_sink,
            touch_ownership,
            ..
        } = state;
        return handle_native_touch_pointer_message(
            hwnd,
            msg,
            wparam,
            touch_ownership,
            event_sink.as_ref(),
            NativeTouchPointerPolicy {
                source: NativeVideoWindowSource::Presenter,
                suppress_widget_primary: false,
                request_focus_claim: false,
            },
        );
    }
    let policy = presenter_touch_pointer_policy(
        &state.touch_ownership,
        hwnd,
        || unsafe { GetForegroundWindow() },
        unsafe { GetFocus() } == hwnd,
    );
    let WindowState {
        event_sink,
        touch_ownership,
        ..
    } = state;
    handle_native_touch_pointer_message(
        hwnd,
        msg,
        wparam,
        touch_ownership,
        event_sink.as_ref(),
        policy,
    )
}

pub(crate) fn handle_hud_pointer_message(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    ownership: &mut NativeTouchOwnership,
    sink: &NativeVideoWindowEventSink,
) -> Option<LRESULT> {
    handle_native_touch_pointer_message(
        hwnd,
        msg,
        wparam,
        ownership,
        Some(sink),
        NativeTouchPointerPolicy {
            source: NativeVideoWindowSource::Hud,
            suppress_widget_primary: false,
            request_focus_claim: true,
        },
    )
}

fn handle_native_touch_pointer_message(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    ownership: &mut NativeTouchOwnership,
    sink: Option<&NativeVideoWindowEventSink>,
    policy: NativeTouchPointerPolicy,
) -> Option<LRESULT> {
    if !is_native_touch_pointer_message(msg) {
        return None;
    }
    let pointer_id = (wparam.0 & 0xffff) as u32;
    if msg != WM_POINTERDOWN {
        return handle_owned_pointer_followup(ownership, sink, policy, hwnd, msg, pointer_id);
    }

    let enabled = !native_touch_gestures_disabled();
    let probe = if enabled {
        pointer_type_probe(pointer_id)
    } else {
        NativePointerTypeProbe::Touch
    };
    let decision = ownership.begin(pointer_id, enabled, probe);
    log_touch_ownership(policy.source, pointer_id, decision);
    if !matches!(decision, NativeTouchOwnershipDecision::Owned) {
        return None;
    }
    finish_owned_touch_pointer_down(
        ownership,
        sink,
        policy,
        pointer_id,
        pointer_client_info(hwnd, pointer_id),
    )
}

fn finish_owned_touch_pointer_down(
    ownership: &mut NativeTouchOwnership,
    sink: Option<&NativeVideoWindowEventSink>,
    policy: NativeTouchPointerPolicy,
    pointer_id: u32,
    info: Option<PointerClientInfo>,
) -> Option<LRESULT> {
    if policy.suppress_widget_primary {
        ownership.mark_suppress_widget_primary(pointer_id);
    }

    if let Some(info) = info {
        ownership.record_client_position(pointer_id, info.x, info.y);
        let phase = if info.cancelled {
            NativeVideoTouchPhase::Cancel
        } else {
            NativeVideoTouchPhase::Start
        };
        send_touch_event(
            ownership,
            sink,
            policy.source,
            pointer_id,
            [info.x, info.y],
            phase,
            policy.suppress_widget_primary,
        );
        if info.cancelled {
            ownership.release(pointer_id);
        }
    }
    if policy.request_focus_claim
        && ownership.contains(pointer_id)
        && let Some(sink) = sink
    {
        sink.send(NativeVideoWindowEvent::RequestFocusClaim {
            foreground_hwnd_at_down: foreground_hwnd(),
        });
    }
    Some(LRESULT(0))
}

fn handle_owned_pointer_followup(
    ownership: &mut NativeTouchOwnership,
    sink: Option<&NativeVideoWindowEventSink>,
    policy: NativeTouchPointerPolicy,
    hwnd: HWND,
    msg: u32,
    pointer_id: u32,
) -> Option<LRESULT> {
    let decision = ownership.followup(pointer_id);
    log_touch_ownership(policy.source, pointer_id, decision);
    if !matches!(decision, NativeTouchOwnershipDecision::Owned) {
        return None;
    }

    if msg == WM_POINTERCAPTURECHANGED {
        // No Cancel/capture-loss message was observed during the Phase 1
        // hardware gate. Keep this defensive path and its diagnostic live.
        let suppress_widget_primary = ownership.suppresses_widget_primary(pointer_id);
        if let Some(position) = ownership.last_client_position(pointer_id) {
            send_touch_event(
                ownership,
                sink,
                policy.source,
                pointer_id,
                position,
                NativeVideoTouchPhase::Cancel,
                suppress_widget_primary,
            );
        }
        ownership.release(pointer_id);
        return Some(LRESULT(0));
    }
    if matches!(msg, WM_POINTERENTER | WM_POINTERLEAVE) {
        return Some(LRESULT(0));
    }

    let Some(info) = pointer_client_info(hwnd, pointer_id) else {
        if msg == WM_POINTERUP {
            let suppress_widget_primary = ownership.suppresses_widget_primary(pointer_id);
            if let Some(position) = ownership.last_client_position(pointer_id) {
                send_touch_event(
                    ownership,
                    sink,
                    policy.source,
                    pointer_id,
                    position,
                    NativeVideoTouchPhase::Cancel,
                    suppress_widget_primary,
                );
            }
            ownership.release(pointer_id);
        }
        return Some(LRESULT(0));
    };
    ownership.record_client_position(pointer_id, info.x, info.y);
    // An activation tap is delivered like any other gesture; only its
    // synthetic primary press is withheld downstream.
    let suppress_widget_primary = ownership.suppresses_widget_primary(pointer_id);
    let phase = native_touch_followup_phase(info.cancelled, msg == WM_POINTERUP);
    send_touch_event(
        ownership,
        sink,
        policy.source,
        pointer_id,
        [info.x, info.y],
        phase,
        suppress_widget_primary,
    );
    if info.cancelled || msg == WM_POINTERUP {
        ownership.release(pointer_id);
    }
    Some(LRESULT(0))
}

pub(crate) fn cancel_hud_touch_streams(
    ownership: &mut NativeTouchOwnership,
    sink: &NativeVideoWindowEventSink,
) {
    while let Some(pointer_id) = ownership.first_pointer_id() {
        let suppress_widget_primary = ownership.suppresses_widget_primary(pointer_id);
        if let Some(position) = ownership.last_client_position(pointer_id) {
            send_touch_event(
                ownership,
                Some(sink),
                NativeVideoWindowSource::Hud,
                pointer_id,
                position,
                NativeVideoTouchPhase::Cancel,
                suppress_widget_primary,
            );
        }
        ownership.release(pointer_id);
    }
}

pub(crate) fn should_discard_promoted_touch_mouse(
    msg: u32,
    source_window: NativeVideoWindowSource,
) -> bool {
    let mut source = INPUT_MESSAGE_SOURCE::default();
    let query_succeeded = unsafe { GetCurrentInputMessageSource(&mut source) }.is_ok();
    let discard = native_touch_mouse_discard_decision(
        !native_touch_gestures_disabled(),
        query_succeeded,
        source.deviceType == IMDT_TOUCH,
    );
    if discard {
        crate::touch_debug::log_native_touch_mouse_discard(source_window.touch_debug_window(), msg);
    }
    discard
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let message_scope = crate::mouse_seek_debug::enter_native_wnd_proc(
        hwnd.0 as usize as u64,
        msg,
        wparam.0,
        lparam.0,
    );
    #[cfg(feature = "test-script")]
    // Capture before touch-source/debug helpers, then compare with the value read at the
    // established metadata match point. This trace is observational and covers only the
    // explicitly prepared move or ordinary left-button edge.
    let ui_smoke_message_entry = if matches!(
        msg,
        WM_MOUSEMOVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_LBUTTONDBLCLK
            | WM_MOUSEACTIVATE
            | WM_CAPTURECHANGED
            | WM_CANCELMODE
    ) {
        super::native_ui_smoke::capture_message_entry(hwnd, msg, lparam.0)
    } else {
        None
    };
    log_win32_message(TouchDebugWindow::Presenter, hwnd, msg, wparam, lparam);
    if let Some(result) = handle_presenter_pointer_message(hwnd, msg, wparam) {
        #[cfg(feature = "test-script")]
        super::native_ui_smoke::record_message_disposition(
            hwnd,
            ui_smoke_message_entry,
            lparam.0,
            "pointer_handled",
        );
        return result;
    }
    match msg {
        WM_NCCREATE => {
            let createstruct = lparam.0 as *const CREATESTRUCTW;
            if !createstruct.is_null() {
                let state = unsafe { (*createstruct).lpCreateParams } as *mut WindowState;
                if !state.is_null() {
                    unsafe {
                        let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEACTIVATE => {
            // Child presenters receive this on ordinary clicks too (cross-thread parent).
            // Only the clicked root's foreground identity decides whether to eat.
            let result = handle_presenter_mouse_activation(
                hwnd,
                lparam,
                window_state(hwnd).and_then(|state| state.event_sink.as_ref()),
                || unsafe { GetForegroundWindow() },
            );
            #[cfg(feature = "test-script")]
            super::native_ui_smoke::record_message_disposition(
                hwnd,
                ui_smoke_message_entry,
                lparam.0,
                if result.0 == MA_ACTIVATEANDEAT as isize {
                    "activate_and_eat"
                } else {
                    "activate"
                },
            );
            result
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if wparam.0 == 0x1b
                && let Some(state) = window_state(hwnd)
            {
                state
                    .touch_ownership
                    .cancel_detached_activation(crate::key_input::NativeInputCancelReason::Escape);
            }
            if let Some(state) = window_state_mut(hwnd)
                && let Some(sink) = state.event_sink.as_ref()
                && let Some(key) = native_key_event(hwnd, msg, wparam, lparam)
            {
                if matches!(key.virtual_key, 0xA6 | 0xA7) {
                    let presses =
                        &mut state.unpaired_browser_presses[(key.virtual_key - 0xA6) as usize];
                    if presses.len() == 64 {
                        presses.pop_front();
                    }
                    presses.push_back(key.receipt.input_receipt_id);
                }
                crate::key_debug::record_native_video_key(key, true);
                sink.send(NativeVideoWindowEvent::KeyDown(key));
            }
            if wparam.0 as u32 == 0x1B && window_state(hwnd).is_some_and(|s| s.close_on_escape) {
                unsafe {
                    let _ = crate::presentation_observer::destroy_window(
                        hwnd,
                        crate::presentation_observer::WindowRole::Presenter,
                        "presenter_wndproc_escape",
                    );
                }
                return LRESULT(0);
            }
            // Browser Back/Forward の押下は key message が所有する。OS が後から
            // pump 内に届ける APPCOMMAND との組は §9 (next-version-mouse-seek-plan.md)
            // の per-HWND FIFO で判定する。ここでは DefWindowProcW へ渡さない。
            if native_browser_keydown_message_handled(msg, wparam.0 as u32) {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KEYUP | WM_SYSKEYUP => {
            if let Some(sink) = window_state(hwnd).and_then(|s| s.event_sink.as_ref())
                && let Some(key) = native_key_event(hwnd, msg, wparam, lparam)
            {
                crate::key_debug::record_native_video_key(key, false);
                sink.send(NativeVideoWindowEvent::KeyUp(key));
            }
            if native_menu_keyup_message_handled(wparam.0 as u32) {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_APPCOMMAND => {
            let in_send_flags = unsafe { InSendMessageEx(None) };
            // Mouse driver が進む/戻るボタンを APPCOMMAND_BROWSER_BACKWARD/FORWARD で
            // 送ってくる経路 (Chrome / Explorer 等の標準ナビ経路) を受ける。
            // HIWORD(lparam) の下 12 bit が AppCommand コード。
            //  1 = APPCOMMAND_BROWSER_BACKWARD (= 戻る = Ctrl+↑ 相当)
            //  2 = APPCOMMAND_BROWSER_FORWARD  (= 進む = Ctrl+↓ 相当)
            let cmd_word = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let app_command = cmd_word & 0xFFF;
            let synth_vk = match app_command {
                1 => Some(0xA6_u32), // VK_BROWSER_BACK
                2 => Some(0xA7_u32), // VK_BROWSER_FORWARD
                _ => None,
            };
            if let Some(vk) = synth_vk
                && let Some(state) = window_state_mut(hwnd)
                && let Some(sink) = state.event_sink.as_ref()
            {
                let mut delivery = message_scope.app_command_delivery(in_send_flags);
                if cmd_word & 0xF000 == 0
                    && wparam.0 == hwnd.0 as usize
                    && delivery.can_pair_os_key_echo()
                {
                    delivery.paired_receipt =
                        state.unpaired_browser_presses[(vk - 0xA6) as usize].pop_front();
                }
                let receipt = crate::mouse_seek_debug::win32_app_command_receipt(
                    NativeVideoWindowSource::Presenter,
                    hwnd.0 as usize as u64,
                    wparam.0 as u64,
                    lparam.0,
                    delivery,
                );
                if delivery.paired_receipt.is_some() {
                    crate::mouse_seek_debug::log_os_key_echo_suppressed(receipt);
                    return LRESULT(1);
                }
                let key = NativeVideoKeyEvent {
                    receipt,
                    virtual_key: vk,
                    scan_code: 0,
                    extended: false,
                    shift: false,
                    ctrl: false,
                    alt: false,
                    repeat: false,
                };
                crate::key_debug::record_native_video_key(key, true);
                sink.send(NativeVideoWindowEvent::KeyDown(key));
                // WM_APPCOMMAND の規約: 処理した場合 TRUE を返す。
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32)
                && !ch.is_control()
                && let Some(sink) = window_state(hwnd).and_then(|s| s.event_sink.as_ref())
            {
                sink.send(NativeVideoWindowEvent::Text(ch));
            }
            LRESULT(0)
        }
        WM_IME_STARTCOMPOSITION => {
            if let Some(state) = window_state_mut(hwnd) {
                state.ime_preediting = false;
                send_ime_event(state, NativeVideoImeEvent::Enabled);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_IME_COMPOSITION => {
            if let Some(state) = window_state_mut(hwnd) {
                let flags = lparam.0 as u32;
                if flags == 0 {
                    state.ime_preediting = false;
                    send_ime_event(state, NativeVideoImeEvent::Preedit(String::new()));
                }
                if (flags & GCS_RESULTSTR.0) != 0
                    && let Some(text) = ime_composition_string(hwnd, GCS_RESULTSTR)
                {
                    state.ime_preediting = false;
                    send_ime_event(state, NativeVideoImeEvent::Preedit(String::new()));
                    if !text.is_empty() {
                        send_ime_event(state, NativeVideoImeEvent::Commit(text));
                    }
                }
                if (flags & GCS_COMPSTR.0) != 0
                    && let Some(text) = ime_composition_string(hwnd, GCS_COMPSTR)
                {
                    state.ime_preediting = true;
                    send_ime_event(state, NativeVideoImeEvent::Preedit(text));
                }
                // egui draws the preedit text itself; suppress the default IME
                // composition window that otherwise appears at the top-left.
                LRESULT(0)
            } else {
                unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
            }
        }
        WM_IME_ENDCOMPOSITION => {
            if let Some(state) = window_state_mut(hwnd) {
                if state.ime_preediting
                    && let Some(text) = ime_composition_string(hwnd, GCS_RESULTSTR)
                {
                    send_ime_event(state, NativeVideoImeEvent::Preedit(String::new()));
                    if !text.is_empty() {
                        send_ime_event(state, NativeVideoImeEvent::Commit(text));
                    }
                }
                state.ime_preediting = false;
                send_ime_event(state, NativeVideoImeEvent::Disabled);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_IME_SETCONTEXT => {
            let lparam = LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        // Keep this policy paired with the HUD `WM_SETCURSOR` branch in
        // `native_window_host/hud_window.rs` (2026-06-06 decision). The pump-owned
        // reducer is the only code that applies the presenter cursor. Calling
        // `DefWindowProcW` here would restore the class arrow on every mouse move,
        // overwriting both egui's non-arrow cursor and `SetCursor(None)` from auto-hide.
        // Do not call `SetCursor` here either: returning handled preserves exactly the
        // icon (including hidden) that the reducer last applied.
        WM_SETCURSOR => {
            let hit_test = signed_low_word(lparam.0);
            let trigger_message = ((lparam.0 as u32 >> 16) & 0xffff) as u16;
            let result = LRESULT(1);
            super::cursor_debug::log(format_args!(
                "layer=win32 event=WM_SETCURSOR window=presenter hwnd=0x{:016X} cursor_hwnd=0x{:016X} hit_test={hit_test} trigger_message=0x{trigger_message:04X} handler=explicit returned={}",
                hwnd.0 as usize as u64, wparam.0 as u64, result.0,
            ));
            result
        }
        WM_MOUSEMOVE => {
            super::cursor_debug::log(format_args!(
                "layer=win32 event=WM_MOUSEMOVE window=presenter hwnd=0x{:016X} client_px=({}, {})",
                hwnd.0 as usize as u64,
                signed_low_word(lparam.0),
                signed_high_word(lparam.0),
            ));
            if should_discard_promoted_touch_mouse(msg, NativeVideoWindowSource::Presenter) {
                return LRESULT(0);
            }
            if let Some(sink) = window_state(hwnd).and_then(|s| s.event_sink.as_ref()) {
                // CP9 実機 debug: presenter wndproc 経由の mouse は HUD region 外 (= 穴)
                // のときに来るので、これが頻発しているなら HUD region に問題がある。
                // 100ms 周期 rate limit で log。
                if std::env::var_os("MIV_HUD_DEBUG").is_some() {
                    static LAST_LOG_MS: std::sync::atomic::AtomicI64 =
                        std::sync::atomic::AtomicI64::new(0);
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    let last = LAST_LOG_MS.load(std::sync::atomic::Ordering::Relaxed);
                    if now_ms - last >= 100 {
                        LAST_LOG_MS.store(now_ms, std::sync::atomic::Ordering::Relaxed);
                        let evt = native_mouse_event(wparam, lparam);
                        crate::logger::log(format!(
                            "[HUD-DEBUG] presenter WM_MOUSEMOVE x={} y={}",
                            evt.x, evt.y
                        ));
                    }
                }
                let event = NativeVideoWindowEvent::MouseMove(native_mouse_event(wparam, lparam));
                #[cfg(feature = "test-script")]
                sink.send_window_message(hwnd, event, ui_smoke_message_entry);
                #[cfg(not(feature = "test-script"))]
                sink.send(event);
                if !track_mouse_leave(hwnd) {
                    sink.send(NativeVideoWindowEvent::CursorOwnership(
                        NativeCursorOwnershipEdge::TrackingFailed,
                    ));
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
        | WM_MBUTTONUP | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK
        | WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK => {
            if should_discard_promoted_touch_mouse(msg, NativeVideoWindowSource::Presenter) {
                #[cfg(feature = "test-script")]
                super::native_ui_smoke::record_message_disposition(
                    hwnd,
                    ui_smoke_message_entry,
                    lparam.0,
                    "touch_discard",
                );
                return LRESULT(0);
            }
            if let Some(state) = window_state_mut(hwnd) {
                let owner = state
                    .event_sink
                    .as_ref()
                    .map(|sink| sink.mouse_input_owner(hwnd.0 as usize as u64))
                    .unwrap_or(NativeVideoMouseInputOwner {
                        window_source: NativeVideoWindowSource::Presenter,
                        receiver_hwnd: hwnd.0 as usize as u64,
                        window_generation: state.generation,
                    });
                let event = native_mouse_button_event(owner, msg, wparam, lparam);
                #[cfg(feature = "test-script")]
                let mut smoke_metadata = None;
                if let Some(sink) = state.event_sink.as_ref() {
                    #[cfg(feature = "test-script")]
                    {
                        smoke_metadata = sink.send_window_message(
                            hwnd,
                            NativeVideoWindowEvent::MouseButton(event),
                            ui_smoke_message_entry,
                        );
                    }
                    #[cfg(not(feature = "test-script"))]
                    sink.send(NativeVideoWindowEvent::MouseButton(event));
                }
                if event.down {
                    state.held_mouse_buttons.press(event.button);
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                    if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() } == hwnd
                    {
                        state.held_mouse_buttons.capture_succeeded(event.button);
                    } else {
                        state.held_mouse_buttons.capture_failed();
                        emit_synthetic_extra_button_release_if_held(
                            &mut state.held_mouse_buttons,
                            state.event_sink.as_ref(),
                            owner,
                            event.button,
                            msg,
                        );
                    }
                    #[cfg(feature = "test-script")]
                    if event.button == NativeVideoMouseButton::Left {
                        let capture_owned =
                            unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() }
                                == hwnd
                                && state.held_mouse_buttons.debug_bits()
                                    & NativeHeldMouseButtons::LEFT
                                    != 0;
                        super::native_ui_smoke::record_wndproc_button_state(
                            smoke_metadata,
                            super::native_ui_smoke::NativeUiSmokeInputKind::LeftButtonDown,
                            capture_owned,
                        );
                    }
                } else if state.held_mouse_buttons.release(event.button) {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                #[cfg(feature = "test-script")]
                if !event.down && event.button == NativeVideoMouseButton::Left {
                    let capture_released =
                        unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() }
                            != hwnd
                            && state.held_mouse_buttons.debug_bits() & NativeHeldMouseButtons::LEFT
                                == 0;
                    super::native_ui_smoke::record_wndproc_button_state(
                        smoke_metadata,
                        super::native_ui_smoke::NativeUiSmokeInputKind::LeftButtonUp,
                        capture_released,
                    );
                }
            }
            // MouseButton(Extra1/Extra2) として decode 済みの XButton message は、この
            // HWND が DOWN / UP / DBLCLK を一括所有する。2 回目の物理押下を表す DBLCLK も
            // 自前 route へ流しているため、Win32 の処理済み契約に従って全種で TRUE を返す。
            // Browser-key の二重配送防止は上の WM_KEYDOWN branch が所有する。
            if native_xbutton_message_handled(msg) {
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSEWHEEL => {
            if should_discard_promoted_touch_mouse(msg, NativeVideoWindowSource::Presenter) {
                return LRESULT(0);
            }
            if let Some(sink) = window_state(hwnd).and_then(|s| s.event_sink.as_ref()) {
                sink.send(NativeVideoWindowEvent::MouseWheel(
                    native_mouse_wheel_event(hwnd, wparam, lparam),
                ));
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MOUSELEAVE => {
            if should_discard_promoted_touch_mouse(msg, NativeVideoWindowSource::Presenter) {
                return LRESULT(0);
            }
            // WndProc は decode/enqueue のみ。generic leave は egui pointer 用、source-stamped
            // ownership edge は pump-owned cursor router 用として別々に送る。
            if let Some(sink) = window_state(hwnd).and_then(|s| s.event_sink.as_ref()) {
                sink.send(NativeVideoWindowEvent::MouseLeave);
                sink.send(NativeVideoWindowEvent::CursorOwnership(
                    NativeCursorOwnershipEdge::Leave,
                ));
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CAPTURECHANGED if capture_retaken_by_same_window(hwnd, lparam) => unsafe {
            DefWindowProcW(hwnd, msg, wparam, lparam)
        },
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if let Some(state) = window_state_mut(hwnd) {
                state
                    .touch_ownership
                    .cancel_detached_activation(if msg == WM_CANCELMODE {
                        crate::key_input::NativeInputCancelReason::CancelMode
                    } else {
                        crate::key_input::NativeInputCancelReason::CaptureLost
                    });
                if let Some(sink) = state.event_sink.as_ref() {
                    sink.send(NativeVideoWindowEvent::CursorOwnership(
                        if msg == WM_CAPTURECHANGED && lparam.0 == 0 {
                            NativeCursorOwnershipEdge::CaptureLost
                        } else {
                            NativeCursorOwnershipEdge::Canceled
                        },
                    ));
                    let owner = sink.mouse_input_owner(hwnd.0 as usize as u64);
                    emit_synthetic_mouse_button_cleanup(
                        &mut state.held_mouse_buttons,
                        Some(sink),
                        owner,
                        msg,
                    );
                    // §1.1164: let the OS resolve region/z-order after self release.
                    if msg == WM_CAPTURECHANGED && lparam.0 == 0 {
                        rearm_mouse_leave_after_capture_release(hwnd, sink);
                    }
                } else {
                    state.held_mouse_buttons = NativeHeldMouseButtons::default();
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KILLFOCUS => {
            if let Some(state) = window_state(hwnd) {
                state.touch_ownership.cancel_detached_activation(
                    crate::key_input::NativeInputCancelReason::FocusLost,
                );
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_WINDOWPOSCHANGED => {
            // CP8: presenter HWND の位置 / サイズが変わったら HUD HWND に mirror する。
            // `lparam` は `WINDOWPOS*`。
            //
            // **Codex CP8 P1 反映**: `SWP_NOMOVE` / `SWP_NOSIZE` が立っているとき、その field
            // (x/y or cx/cy) は無視される値で、bogus。z-order 変更だけの `SetWindowPos(...,
            // SWP_NOMOVE | SWP_NOSIZE, ...)` でも `WM_WINDOWPOSCHANGED` が発火するため、
            // フラグを見ずに値を信じると HUD geometry / presenter.resize が bogus で走る。
            //
            // 対策:
            //   - `SWP_NOMOVE && SWP_NOSIZE` 両方なら event 発火せず skip。
            //   - どちらかだけ立っているなら `GetWindowRect(hwnd)` で現在値を取り直す。
            //
            // borderless `WS_POPUP` なので window cx/cy = client サイズ前提。
            if lparam.0 != 0 {
                let wp = lparam.0 as *const WINDOWPOS;
                if !wp.is_null() {
                    let (flags_value, mut x, mut y, mut w, mut h) = unsafe {
                        let p = &*wp;
                        (p.flags.0, p.x, p.y, p.cx, p.cy)
                    };
                    let no_move = (flags_value & SWP_NOMOVE.0) != 0;
                    let no_size = (flags_value & SWP_NOSIZE.0) != 0;
                    if !(no_move && no_size) {
                        if no_move || no_size {
                            // 片方だけ bogus なので `GetWindowRect` で現在値を取り直す。
                            let mut rc = windows::Win32::Foundation::RECT::default();
                            if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
                                if no_move {
                                    x = rc.left;
                                    y = rc.top;
                                }
                                if no_size {
                                    w = rc.right - rc.left;
                                    h = rc.bottom - rc.top;
                                }
                            }
                        }
                        let mut client = windows::Win32::Foundation::RECT::default();
                        let (w_u32, h_u32) = if unsafe { GetClientRect(hwnd, &mut client) }.is_ok()
                        {
                            (
                                (client.right - client.left).max(1) as u32,
                                (client.bottom - client.top).max(1) as u32,
                            )
                        } else {
                            (w.max(1) as u32, h.max(1) as u32)
                        };
                        if let Some(sink) = window_state(hwnd).and_then(|s| s.event_sink.as_ref()) {
                            sink.send(NativeVideoWindowEvent::GeometryChanged {
                                x,
                                y,
                                w: w_u32,
                                h: h_u32,
                                maximized: unsafe { IsZoomed(hwnd).as_bool() },
                            });
                        }
                    }
                    // 両方 NoMove + NoSize は z-order だけの変更 → event 発火しない。
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CLOSE => {
            if let Some(state) = window_state(hwnd)
                && let Some(sink) = state.event_sink.as_ref()
            {
                sink.send(NativeVideoWindowEvent::CloseRequested {
                    generation: state.generation,
                });
            }
            unsafe {
                let _ = crate::presentation_observer::destroy_window(
                    hwnd,
                    crate::presentation_observer::WindowRole::Presenter,
                    "presenter_wndproc_close",
                );
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some(state) = window_state_mut(hwnd) {
                if let Some(sink) = state.event_sink.as_ref() {
                    let owner = sink.mouse_input_owner(hwnd.0 as usize as u64);
                    emit_synthetic_mouse_button_cleanup(
                        &mut state.held_mouse_buttons,
                        Some(sink),
                        owner,
                        msg,
                    );
                    sink.send(NativeVideoWindowEvent::Destroyed);
                } else {
                    state.held_mouse_buttons = NativeHeldMouseButtons::default();
                }
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState;
            if !ptr.is_null() {
                unsafe {
                    if let Some(sink) = (*ptr).event_sink.as_ref() {
                        let owner = sink.mouse_input_owner(hwnd.0 as usize as u64);
                        emit_synthetic_mouse_button_cleanup(
                            &mut (*ptr).held_mouse_buttons,
                            Some(sink),
                            owner,
                            msg,
                        );
                    } else {
                        (*ptr).held_mouse_buttons = NativeHeldMouseButtons::default();
                    }
                    (*ptr).touch_ownership.clear();
                    let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let _ = Box::from_raw(ptr);
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn window_state(hwnd: HWND) -> Option<&'static WindowState> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WindowState;
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { &*ptr })
    }
}

fn window_state_mut(hwnd: HWND) -> Option<&'static mut WindowState> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowState;
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { &mut *ptr })
    }
}

fn send_ime_event(state: &WindowState, event: NativeVideoImeEvent) {
    if let Some(sink) = state.event_sink.as_ref() {
        sink.send(NativeVideoWindowEvent::Ime(event));
    }
}

fn ime_composition_string(hwnd: HWND, mode: IME_COMPOSITION_STRING) -> Option<String> {
    unsafe {
        let himc = ImmGetContext(hwnd);
        if himc.0.is_null() {
            return None;
        }
        let byte_len = ImmGetCompositionStringW(himc, mode, None, 0);
        let result = if byte_len < 0 {
            None
        } else if byte_len == 0 {
            Some(String::new())
        } else {
            let mut buf = vec![0_u16; byte_len as usize / 2];
            let read = ImmGetCompositionStringW(
                himc,
                mode,
                Some(buf.as_mut_ptr().cast::<c_void>()),
                byte_len as u32,
            );
            if read < 0 {
                None
            } else {
                buf.truncate(read as usize / 2);
                Some(String::from_utf16_lossy(&buf))
            }
        };
        let _ = ImmReleaseContext(hwnd, himc);
        result
    }
}

fn native_key_event(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<NativeVideoKeyEvent> {
    // This boundary owns both raw shortcut publication and its debug receipt.
    // IME-owned presses (including repeats) are not application keys. Preserve
    // releases for any held-key cleanup in the consumers.
    if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) && wparam.0 as u32 == u32::from(VK_PROCESSKEY.0) {
        return None;
    }
    // The native presenter WndProc is a separate input route and is explicitly
    // outside the app-side synthetic timeline.
    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
    let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
    let raw = lparam.0 as u64;
    Some(NativeVideoKeyEvent {
        receipt: crate::mouse_seek_debug::win32_key_receipt(
            NativeVideoWindowSource::Presenter,
            hwnd.0 as usize as u64,
            msg,
        ),
        virtual_key: wparam.0 as u32,
        scan_code: ((raw >> 16) & 0xff) as u16,
        extended: (raw & (1 << 24)) != 0,
        shift,
        ctrl,
        alt,
        repeat: ((lparam.0 as u64) & (1 << 30)) != 0,
    })
}

fn native_mouse_event(wparam: WPARAM, lparam: LPARAM) -> NativeVideoMouseEvent {
    NativeVideoMouseEvent {
        x: signed_low_word(lparam.0),
        y: signed_high_word(lparam.0),
        shift: mouse_shift(wparam),
        ctrl: mouse_ctrl(wparam),
    }
}

fn native_mouse_button_event(
    owner: NativeVideoMouseInputOwner,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> NativeVideoMouseButtonEvent {
    let button = match msg {
        WM_RBUTTONDOWN | WM_RBUTTONUP | WM_RBUTTONDBLCLK => NativeVideoMouseButton::Right,
        WM_MBUTTONDOWN | WM_MBUTTONUP | WM_MBUTTONDBLCLK => NativeVideoMouseButton::Middle,
        WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK => {
            // HIWORD(wparam): XBUTTON1=1 (back), XBUTTON2=2 (forward)
            match ((wparam.0 >> 16) & 0xFFFF) as u16 {
                2 => NativeVideoMouseButton::Extra2,
                _ => NativeVideoMouseButton::Extra1,
            }
        }
        _ => NativeVideoMouseButton::Left,
    };
    NativeVideoMouseButtonEvent {
        receipt: crate::mouse_seek_debug::win32_mouse_button_receipt(
            owner.window_source,
            owner.receiver_hwnd,
            msg,
            ((wparam.0 >> 16) & 0xFFFF) as u16,
        ),
        owner,
        button,
        down: mouse_message_is_down(msg),
        double_click: matches!(
            msg,
            WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK | WM_XBUTTONDBLCLK
        ),
        x: signed_low_word(lparam.0),
        y: signed_high_word(lparam.0),
        shift: mouse_shift(wparam),
        ctrl: mouse_ctrl(wparam),
        #[cfg(feature = "test-script")]
        smoke_metadata: None,
    }
}

fn native_mouse_wheel_event(
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> NativeVideoMouseWheelEvent {
    let mut point = POINT {
        x: signed_low_word(lparam.0),
        y: signed_high_word(lparam.0),
    };
    unsafe {
        let _ = ScreenToClient(hwnd, &mut point);
    }
    NativeVideoMouseWheelEvent {
        delta: signed_high_word(wparam.0 as isize) as i16,
        x: point.x,
        y: point.y,
        shift: mouse_shift(wparam),
        ctrl: mouse_ctrl(wparam),
        alt: unsafe { GetKeyState(VK_MENU.0 as i32) } < 0,
    }
}

fn mouse_message_is_down(msg: u32) -> bool {
    matches!(
        msg,
        WM_LBUTTONDOWN
            | WM_RBUTTONDOWN
            | WM_MBUTTONDOWN
            | WM_XBUTTONDOWN
            | WM_LBUTTONDBLCLK
            | WM_RBUTTONDBLCLK
            | WM_MBUTTONDBLCLK
            | WM_XBUTTONDBLCLK
    )
}

/// Native presenter/HUD が decode 済みの XButton message を既定処理へ渡さないための
/// 共有 ownership 判定。`CS_DBLCLKS` では 2 回目の down が `WM_XBUTTONDBLCLK` に
/// 置き換わるため、DOWN / UP / DBLCLK の 3 種を同じ HWND がすべて処理済みにする。
pub(super) const fn native_xbutton_message_handled(msg: u32) -> bool {
    matches!(msg, WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK)
}

/// Browser key は native route へ enqueue した時点で処理済みとし、既定処理による
/// `WM_APPCOMMAND` 再生成を止める。direct `WM_APPCOMMAND` は別 branch で扱う。
const fn native_browser_keydown_message_handled(msg: u32, virtual_key: u32) -> bool {
    matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) && matches!(virtual_key, 0xA6 | 0xA7)
}

/// Prevent default Alt/F10 release handling from starting the root's menu loop.
const fn native_menu_keyup_message_handled(virtual_key: u32) -> bool {
    virtual_key == VK_MENU.0 as u32
        || virtual_key == VK_LMENU.0 as u32
        || virtual_key == VK_RMENU.0 as u32
        || virtual_key == VK_F10.0 as u32
}

fn mouse_shift(wparam: WPARAM) -> bool {
    (wparam.0 & 0x0004) != 0
}

fn mouse_ctrl(wparam: WPARAM) -> bool {
    (wparam.0 & 0x0008) != 0
}

fn rearm_mouse_leave_after_capture_release(hwnd: HWND, sink: &NativeVideoWindowEventSink) {
    if !track_mouse_leave(hwnd) {
        crate::logger::log("[CURSOR] presenter release tracking failed".to_string());
        sink.send(NativeVideoWindowEvent::CursorOwnership(
            NativeCursorOwnershipEdge::TrackingFailed,
        ));
    }
}

fn track_mouse_leave(hwnd: HWND) -> bool {
    let mut track = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    unsafe { TrackMouseEvent(&mut track).is_ok() }
}

fn signed_low_word(value: isize) -> i32 {
    ((value as u32 & 0xffff) as i16) as i32
}

fn signed_high_word(value: isize) -> i32 {
    (((value as u32 >> 16) & 0xffff) as i16) as i32
}

#[cfg(test)]
#[path = "native_browser_key_echo_tests.rs"]
pub(crate) mod browser_key_echo_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn native_mouse_wheel_control_flag_comes_from_message_wparam() {
        use super::*;
        let delta = (360_usize) << 16;
        assert!(mouse_ctrl(WPARAM(delta | 0x0008)));
        assert!(!mouse_ctrl(WPARAM(delta)));
        assert!(!mouse_ctrl(WPARAM(delta | 0x0004)));
    }

    #[test]
    fn registered_editor_is_internal_but_an_external_foreground_is_not() {
        use super::{ForegroundUiGroup, classify_foreground_ui_group};
        let editors = std::collections::HashMap::from([(0x301_u64, 42_u32)]);
        let bridges = std::collections::HashSet::from([42_u32]);
        assert_eq!(
            classify_foreground_ui_group(0x302, 42, 7, 0x301, &editors, &bridges),
            ForegroundUiGroup::RegisteredEditor,
        );
        assert_eq!(
            classify_foreground_ui_group(0x401, 43, 7, 0x401, &editors, &bridges),
            ForegroundUiGroup::External,
        );
        assert_eq!(
            classify_foreground_ui_group(0x201, 7, 7, 0x201, &editors, &bridges),
            ForegroundUiGroup::OwnProcess,
        );
        assert_eq!(
            classify_foreground_ui_group(0, 0, 7, 0, &editors, &bridges),
            ForegroundUiGroup::Unknown,
        );
        assert_eq!(
            classify_foreground_ui_group(0x303, 42, 7, 0x303, &editors, &bridges),
            ForegroundUiGroup::OtherBridgeWindow,
        );
        assert_eq!(
            classify_foreground_ui_group(0x301, 43, 7, 0x301, &editors, &bridges),
            ForegroundUiGroup::External,
        );
        assert!(!super::hud_down_should_claim_presenter_focus(
            ForegroundUiGroup::RegisteredEditor,
        ));
        assert!(super::hud_down_should_claim_presenter_focus(
            ForegroundUiGroup::External,
        ));
    }
    use super::*;
    use std::sync::{Mutex, OnceLock};

    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetCursorPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW,
        SetForegroundWindow, SetWindowPos, ShowWindow, WS_EX_TOOLWINDOW,
    };

    static CURSOR_WINDOW_TEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

    struct TestTopLevelWindow(HWND);

    // Hidden USER32 windows: no foreground change, pump, desktop input or GPU.
    fn activation_test_window(parent: Option<HWND>) -> TestTopLevelWindow {
        TestTopLevelWindow(unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("activation identity test"),
                if parent.is_some() { WS_CHILD } else { WS_POPUP },
                0,
                0,
                32,
                32,
                parent,
                None,
                Some(HINSTANCE(GetModuleHandleW(None).unwrap().0)),
                None,
            )
            .unwrap()
        })
    }

    #[test]
    fn activation_1149_mouse_policy_uses_root_not_same_process() {
        let root = activation_test_window(None);
        let sibling = activation_test_window(None);
        let child = activation_test_window(Some(root.0));
        let mut root_pid = 0;
        let mut sibling_pid = 0;
        unsafe {
            GetWindowThreadProcessId(root.0, Some(&mut root_pid));
            GetWindowThreadProcessId(sibling.0, Some(&mut sibling_pid));
        }
        assert_ne!(root.0, sibling.0);
        assert_eq!(root_pid, sibling_pid);
        assert_eq!(root_pid, unsafe { GetCurrentProcessId() });
        // Same PID, distinct HWND is passed through the production root query.
        for (foreground, eats) in [(root.0, false), (sibling.0, true), (HWND::default(), true)] {
            let is_foreground = presenter_root_is_foreground(child.0, || foreground);
            assert_eq!(
                presenter_mouse_activation_eats(true, HTCLIENT, WM_LBUTTONDOWN, is_foreground),
                eats
            );
            assert_eq!(
                presenter_mouse_activation_eats(true, HTCLIENT, WM_LBUTTONDBLCLK, is_foreground),
                eats
            );
        }
        // External foreground has the same relevant fact: a different root.
        assert!(presenter_mouse_activation_eats(
            true,
            HTCLIENT,
            WM_LBUTTONDOWN,
            false
        ));
        assert!(presenter_mouse_activation_eats(
            false,
            HTCLIENT,
            WM_LBUTTONDOWN,
            true
        ));
        for is_child in [false, true] {
            for trigger in [WM_RBUTTONDOWN, WM_MBUTTONDOWN, WM_XBUTTONDOWN] {
                assert!(!presenter_mouse_activation_eats(
                    is_child, HTCLIENT, trigger, false
                ));
            }
            assert!(!presenter_mouse_activation_eats(
                is_child,
                2,
                WM_LBUTTONDOWN,
                false
            ));
        }
    }

    #[test]
    fn activation_1149_wndproc_dispatches_one_ordered_fact_without_button() {
        let root = activation_test_window(None);
        let sibling = activation_test_window(None);
        let child = activation_test_window(Some(root.0));
        let fault = Arc::new(NativeChannelFaults::default());
        let (pump, pump_rx) = native_window_event_route(8, Arc::clone(&fault));
        let (render, render_rx) = native_window_event_route(8, Arc::clone(&fault));
        let sink =
            NativeVideoWindowEventSink::new(7, 7, NativeVideoWindowSource::Presenter, pump, render);
        let param = LPARAM(((WM_LBUTTONDOWN as isize) << 16) | HTCLIENT as isize);
        for hwnd in [child.0, root.0] {
            assert_eq!(
                handle_presenter_mouse_activation(hwnd, param, Some(&sink), || sibling.0),
                LRESULT(MA_ACTIVATEANDEAT as isize)
            );
            sink.send(NativeVideoWindowEvent::MouseButton(
                native_mouse_button_event(
                    sink.mouse_input_owner(hwnd.0 as u64),
                    WM_LBUTTONUP,
                    WPARAM(0),
                    LPARAM(0),
                ),
            ));
            let pump_events = pump_rx.drain();
            assert!(matches!(&pump_events[..], [NativeVideoWindowEventEnvelope {
                event: NativeVideoWindowEvent::MouseButton(button), ..
            }] if !button.down));
            for events in [render_rx.drain()] {
                assert_eq!(events.len(), 2);
                assert!(events[0].sequence < events[1].sequence);
                match &events[0].event {
                    NativeVideoWindowEvent::MouseActivationEaten(event) => {
                        assert_eq!(event.owner, sink.mouse_input_owner(hwnd.0 as u64));
                        assert!(event.receipt.input_receipt_id > 0);
                    }
                    other => panic!("expected eaten fact, got {other:?}"),
                }
                assert!(
                    matches!(&events[1].event, NativeVideoWindowEvent::MouseButton(event) if !event.down)
                );
            }
        }
        assert_eq!(
            handle_presenter_mouse_activation(child.0, param, Some(&sink), || root.0),
            LRESULT(MA_ACTIVATE as isize)
        );
        assert!(render_rx.drain().is_empty());
        assert!(pump_rx.drain().is_empty());
        assert!(fault.snapshot().is_empty());
    }

    #[test]
    fn activation_1149_pointer_down_suppresses_widget_and_requests_focus_for_other_miv_root() {
        let root = activation_test_window(None);
        let sibling = activation_test_window(None);
        let child = activation_test_window(Some(root.0));
        let fault = Arc::new(NativeChannelFaults::default());
        let (pump, pump_rx) = native_window_event_route(8, Arc::clone(&fault));
        let (render, render_rx) = native_window_event_route(8, fault);
        let sink =
            NativeVideoWindowEventSink::new(7, 7, NativeVideoWindowSource::Presenter, pump, render);
        let mut ownership = NativeTouchOwnership::default();
        let active = presenter_touch_pointer_policy(&ownership, child.0, || root.0, true);
        assert!(!active.suppress_widget_primary);
        assert!(!active.request_focus_claim);
        let policy = presenter_touch_pointer_policy(&ownership, child.0, || sibling.0, true);
        assert!(policy.suppress_widget_primary);
        assert!(policy.request_focus_claim);
        assert_eq!(
            ownership.begin(1, true, NativePointerTypeProbe::Touch),
            NativeTouchOwnershipDecision::Owned
        );
        assert_eq!(
            finish_owned_touch_pointer_down(
                &mut ownership,
                Some(&sink),
                policy,
                1,
                Some(PointerClientInfo {
                    x: 10,
                    y: 20,
                    cancelled: false
                })
            ),
            Some(LRESULT(0))
        );
        let events = render_rx.drain();
        assert!(matches!(&events[..], [NativeVideoWindowEventEnvelope {
            event: NativeVideoWindowEvent::Touch(touch), ..
        }] if touch.phase == NativeVideoTouchPhase::Start && touch.suppress_widget_primary));
        assert_eq!(
            pump_rx
                .drain()
                .iter()
                .filter(|e| matches!(e.event, NativeVideoWindowEvent::RequestFocusClaim { .. }))
                .count(),
            1
        );
        let next = presenter_touch_pointer_policy(&ownership, child.0, || root.0, true);
        assert!(next.suppress_widget_primary);
        assert!(!next.request_focus_claim);
    }

    impl Drop for TestTopLevelWindow {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    // Only these hidden test HWNDs are subclassed. Never enter a menu loop or
    // close a window while observing USER32's default key handling.
    thread_local! {
        static MENU_KEY_COMMANDS: std::cell::RefCell<Vec<(usize, u32)>> = const {
            std::cell::RefCell::new(Vec::new())
        };
    }

    unsafe extern "system" fn menu_key_test_subclass(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        if msg == WM_SYSCOMMAND {
            MENU_KEY_COMMANDS.with_borrow_mut(|commands| {
                commands.push((hwnd.0 as usize, wparam.0 as u32 & 0xfff0));
            });
            return LRESULT(0);
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    struct MenuKeyTestWindow {
        // Drop the production child before its parent, including on assertion failure.
        presenter: NativeVideoWindow,
        _root: TestTopLevelWindow,
        receiver: NativeWindowEventReceiver,
        _pump_receiver: NativeWindowEventReceiver,
        faults: Arc<NativeChannelFaults>,
    }

    impl MenuKeyTestWindow {
        fn new() -> Self {
            MENU_KEY_COMMANDS.with_borrow_mut(Vec::clear);
            let root = TestTopLevelWindow(unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!("hidden menu key test"),
                    WS_OVERLAPPEDWINDOW,
                    0,
                    0,
                    64,
                    64,
                    None,
                    None,
                    Some(HINSTANCE(GetModuleHandleW(None).unwrap().0)),
                    None,
                )
                .unwrap()
            });
            assert!(
                unsafe { SetWindowSubclass(root.0, Some(menu_key_test_subclass), 1, 0) }.as_bool()
            );
            let faults = Arc::new(NativeChannelFaults::default());
            let (pump, pump_receiver) = native_window_event_route(32, Arc::clone(&faults));
            let (render, receiver) = native_window_event_route(32, Arc::clone(&faults));
            let presenter = NativeVideoWindow::create(NativeVideoWindowConfig {
                mode: NativeVideoWindowMode::Child {
                    rect: RECT {
                        left: 0,
                        top: 0,
                        right: 32,
                        bottom: 32,
                    },
                },
                owner_hwnd: root.0.0 as usize as u64,
                initially_visible: false,
                activate_on_show: false,
                close_on_escape: false,
                event_sink: Some(NativeVideoWindowEventSink::new(
                    1,
                    1,
                    NativeVideoWindowSource::Presenter,
                    pump,
                    render,
                )),
                generation: 1,
            })
            .expect("create hidden production video child");
            assert!(
                unsafe { SetWindowSubclass(presenter.hwnd(), Some(menu_key_test_subclass), 1, 0) }
                    .as_bool()
            );
            assert!(!unsafe { IsWindowVisible(root.0).as_bool() });
            assert!(!unsafe { IsWindowVisible(presenter.hwnd()).as_bool() });
            receiver.drain();
            pump_receiver.drain();
            Self {
                presenter,
                _root: root,
                receiver,
                _pump_receiver: pump_receiver,
                faults,
            }
        }

        fn send(&self, msg: u32, vk: u32, bits: LPARAM) -> LRESULT {
            unsafe {
                windows::Win32::UI::WindowsAndMessaging::SendMessageW(
                    self.presenter.hwnd(),
                    msg,
                    Some(WPARAM(vk as usize)),
                    Some(bits),
                )
            }
        }
    }

    /// USER32 may post a system command instead of sending it (Alt+F4 does). Deliver
    /// what is already queued on this thread to the capturing subclass, then take all.
    fn take_menu_key_commands() -> Vec<(usize, u32)> {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, WM_SYSCOMMAND, WM_SYSCOMMAND, PM_REMOVE) }
            .as_bool()
        {
            assert_eq!(msg.message, WM_SYSCOMMAND);
            unsafe { DispatchMessageW(&msg) };
        }
        MENU_KEY_COMMANDS.with_borrow_mut(std::mem::take)
    }

    fn menu_key_test_lparam(scan: u32, alt: bool, released: bool, extended: bool) -> LPARAM {
        LPARAM(
            (1_u32
                | (scan << 16)
                | (u32::from(extended) << 24)
                | (u32::from(alt) << 29)
                | if released { (1 << 30) | (1 << 31) } else { 0 }) as isize,
        )
    }

    #[test]
    fn native_menu_key_releases_do_not_send_keymenu_and_keep_key_events() {
        use windows::Win32::UI::WindowsAndMessaging::SC_KEYMENU;
        for (vk, scan, alt, extended, release) in [
            (VK_MENU.0, 0x38, true, false, WM_SYSKEYUP),
            (VK_LMENU.0, 0x38, true, false, WM_SYSKEYUP),
            (VK_RMENU.0, 0x38, true, true, WM_SYSKEYUP),
            (VK_F10.0, 0x44, false, false, WM_SYSKEYUP),
            (VK_F10.0, 0x44, false, false, WM_KEYUP),
        ] {
            let fixture = MenuKeyTestWindow::new();
            fixture.send(
                WM_SYSKEYDOWN,
                vk as u32,
                menu_key_test_lparam(scan, alt, false, extended),
            );
            assert_eq!(
                fixture.send(
                    release,
                    vk as u32,
                    menu_key_test_lparam(scan, false, true, extended)
                ),
                LRESULT(0)
            );
            let commands = take_menu_key_commands();
            assert!(
                !commands.iter().any(|(_, command)| *command == SC_KEYMENU),
                "vk={vk:#x}: {commands:?}"
            );
            let events = fixture.receiver.drain();
            let keys: Vec<_> = events
                .iter()
                .filter_map(|envelope| match &envelope.event {
                    NativeVideoWindowEvent::KeyDown(key) => Some((true, key)),
                    NativeVideoWindowEvent::KeyUp(key) => Some((false, key)),
                    _ => None,
                })
                .collect();
            assert_eq!(keys.len(), 2, "vk={vk:#x}");
            for ((down, key), expected_down) in keys.iter().zip([true, false]) {
                assert_eq!(*down, expected_down);
                assert_eq!(key.virtual_key, vk as u32);
                assert_eq!(key.scan_code, scan as u16);
                assert_eq!(key.extended, extended);
            }
            assert!(fixture.faults.snapshot().is_empty());
        }
    }

    #[test]
    fn native_menu_key_fix_preserves_alt_f4_default_close_command() {
        use windows::Win32::UI::Input::KeyboardAndMouse::VK_F4;
        use windows::Win32::UI::WindowsAndMessaging::SC_CLOSE;
        let fixture = MenuKeyTestWindow::new();
        fixture.send(
            WM_SYSKEYDOWN,
            VK_F4.0 as u32,
            menu_key_test_lparam(0x3e, true, false, false),
        );
        let commands = take_menu_key_commands();
        assert!(
            commands.iter().any(|(_, command)| *command == SC_CLOSE),
            "{commands:?}"
        );
        assert!(fixture.faults.snapshot().is_empty());
    }

    #[test]
    fn native_menu_key_fix_keeps_default_handling_of_other_alt_keys() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE};
        use windows::Win32::UI::WindowsAndMessaging::WM_SYSCHAR;
        let mut cases = vec![
            // Alt+Space, Alt+U and Alt+Enter also arrive as characters.
            (WM_SYSCHAR, 0x20, 0x39),
            (WM_SYSCHAR, u32::from(b'u'), 0x16),
            (WM_SYSCHAR, 0x0d, 0x1c),
        ];
        for (vk, scan) in [
            (u32::from(VK_SPACE.0), 0x39),
            (u32::from(b'U'), 0x16),
            (u32::from(VK_RETURN.0), 0x1c),
            (u32::from(VK_LEFT.0), 0x4b),
            (u32::from(VK_RIGHT.0), 0x4d),
        ] {
            cases.push((WM_SYSKEYDOWN, vk, scan));
            cases.push((WM_SYSKEYUP, vk, scan));
        }
        for (msg, value, scan) in cases {
            let fixture = MenuKeyTestWindow::new();
            let bits = menu_key_test_lparam(scan, true, msg == WM_SYSKEYUP, false);
            // Use USER32 itself as the baseline rather than guessing what a hidden
            // child does. Both paths intercept any system command.
            let expected = unsafe {
                DefWindowProcW(fixture.presenter.hwnd(), msg, WPARAM(value as usize), bits)
            };
            let expected_commands = take_menu_key_commands();
            assert_eq!(
                fixture.send(msg, value, bits),
                expected,
                "msg={msg:#x} value={value:#x}"
            );
            assert_eq!(
                take_menu_key_commands(),
                expected_commands,
                "msg={msg:#x} value={value:#x}"
            );
            assert!(fixture.faults.snapshot().is_empty());
        }
    }

    // Alt+Enter and Alt+Tab can move the focus while Alt is down, so one window sees
    // only the press and another only the release. No held state pairs them: a lone
    // release is still delivered once, and every key event carries its own modifiers.
    #[test]
    fn native_menu_key_release_without_its_press_is_delivered_once() {
        use windows::Win32::UI::WindowsAndMessaging::SC_KEYMENU;
        for (vk, scan, msg) in [
            (VK_MENU.0, 0x38, WM_SYSKEYUP),
            (VK_MENU.0, 0x38, WM_KEYUP),
            (VK_F10.0, 0x44, WM_SYSKEYUP),
        ] {
            let pressed = MenuKeyTestWindow::new();
            pressed.send(
                WM_SYSKEYDOWN,
                vk as u32,
                menu_key_test_lparam(scan, vk == VK_MENU.0, false, false),
            );
            let released = MenuKeyTestWindow::new();
            assert_eq!(
                released.send(
                    msg,
                    vk as u32,
                    menu_key_test_lparam(scan, false, true, false)
                ),
                LRESULT(0)
            );
            let commands = take_menu_key_commands();
            assert!(
                !commands.iter().any(|(_, command)| *command == SC_KEYMENU),
                "vk={vk:#x}: {commands:?}"
            );
            let count = |fixture: &MenuKeyTestWindow, down: bool| {
                fixture
                    .receiver
                    .drain()
                    .iter()
                    .filter(|envelope| match &envelope.event {
                        NativeVideoWindowEvent::KeyDown(_) => down,
                        NativeVideoWindowEvent::KeyUp(_) => !down,
                        _ => false,
                    })
                    .count()
            };
            assert_eq!(count(&pressed, true), 1);
            assert_eq!(count(&released, false), 1);
        }
    }

    struct ForegroundRestore(HWND);

    impl Drop for ForegroundRestore {
        fn drop(&mut self) {
            unsafe {
                if !self.0.0.is_null() && IsWindow(Some(self.0)).as_bool() {
                    let _ = SetForegroundWindow(self.0);
                }
            }
        }
    }

    fn wait_for_cursor_window_event(
        receiver: &NativeWindowEventReceiver,
        description: &str,
        mut predicate: impl FnMut(&NativeVideoWindowEventEnvelope) -> bool,
    ) -> NativeVideoWindowEventEnvelope {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let _ = pump_thread_messages();
            if let Some(event) = receiver.drain().into_iter().find(|event| predicate(event)) {
                return event;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {description}"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn key(virtual_key: u32) -> NativeVideoWindowEvent {
        NativeVideoWindowEvent::KeyDown(NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1),
            virtual_key,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        })
    }

    fn test_mouse_owner() -> NativeVideoMouseInputOwner {
        NativeVideoMouseInputOwner {
            window_source: NativeVideoWindowSource::Presenter,
            receiver_hwnd: 0,
            window_generation: 7,
        }
    }

    #[test]
    fn presenter_wndproc_handles_setcursor_without_defaulting_to_class_arrow() {
        let trigger = ((WM_MOUSEMOVE as isize) << 16) | HTCLIENT as isize;
        let result = unsafe { wnd_proc(HWND::default(), WM_SETCURSOR, WPARAM(0), LPARAM(trigger)) };

        assert_eq!(result, LRESULT(1));
    }

    #[test]
    fn native_xbutton_messages_are_fully_owned_after_decode() {
        for msg in [WM_XBUTTONDOWN, WM_XBUTTONUP, WM_XBUTTONDBLCLK] {
            assert!(
                native_xbutton_message_handled(msg),
                "processed XButton message 0x{msg:04x} must not reach DefWindowProc"
            );
        }
        for msg in [
            WM_LBUTTONDOWN,
            WM_LBUTTONUP,
            WM_LBUTTONDBLCLK,
            WM_RBUTTONDOWN,
            WM_MBUTTONUP,
        ] {
            assert!(!native_xbutton_message_handled(msg));
        }
    }

    #[test]
    fn native_xbutton_decode_preserves_single_and_double_click_press_count() {
        let wparam = WPARAM(1_usize << 16);
        let lparam = LPARAM(0);
        let single = [WM_XBUTTONDOWN, WM_XBUTTONUP];
        let double = [WM_XBUTTONDOWN, WM_XBUTTONUP, WM_XBUTTONDBLCLK, WM_XBUTTONUP];
        let press_count = |messages: &[u32]| {
            messages
                .iter()
                .map(|msg| native_mouse_button_event(test_mouse_owner(), *msg, wparam, lparam))
                .filter(|event| event.down)
                .count()
        };

        assert_eq!(press_count(&single), 1);
        assert_eq!(press_count(&double), 2);
        let second_press =
            native_mouse_button_event(test_mouse_owner(), WM_XBUTTONDBLCLK, wparam, lparam);
        assert_eq!(second_press.button, NativeVideoMouseButton::Extra1);
        assert!(second_press.down);
        assert!(second_press.double_click);
    }

    #[test]
    fn mouse_capture_releases_only_after_the_last_successfully_captured_button() {
        let mut held = NativeHeldMouseButtons::default();
        held.press(NativeVideoMouseButton::Extra1);
        held.capture_succeeded(NativeVideoMouseButton::Extra1);
        held.press(NativeVideoMouseButton::Extra2);
        held.capture_succeeded(NativeVideoMouseButton::Extra2);

        assert!(!held.release(NativeVideoMouseButton::Extra1));
        assert_eq!(held.debug_bits(), NativeHeldMouseButtons::EXTRA2);
        assert!(held.release(NativeVideoMouseButton::Extra2));
        assert_eq!(held.debug_bits(), 0);
    }

    #[test]
    fn failed_non_x_capture_cannot_keep_a_later_xbutton_capture_stuck() {
        let mut held = NativeHeldMouseButtons::default();
        held.press(NativeVideoMouseButton::Left);
        held.capture_failed();
        held.press(NativeVideoMouseButton::Extra1);
        held.capture_succeeded(NativeVideoMouseButton::Extra1);

        assert!(
            held.release(NativeVideoMouseButton::Extra1),
            "only successfully captured buttons own ReleaseCapture"
        );
        assert_eq!(
            held.debug_bits(),
            NativeHeldMouseButtons::LEFT,
            "the failed non-X press remains for lifecycle synthetic-up cleanup"
        );
    }

    #[test]
    fn lifecycle_cleanup_emits_one_lossless_release_for_each_reported_button() {
        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump_route, pump_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let (render_route, render_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let sink = NativeVideoWindowEventSink::new(
            9,
            7,
            NativeVideoWindowSource::Presenter,
            pump_route,
            render_route,
        );
        let owner = sink.mouse_input_owner(0x1234);
        let mut held = NativeHeldMouseButtons::default();
        held.press(NativeVideoMouseButton::Left);
        held.capture_failed();
        held.press(NativeVideoMouseButton::Extra2);
        held.capture_succeeded(NativeVideoMouseButton::Extra2);

        emit_synthetic_mouse_button_cleanup(&mut held, Some(&sink), owner, WM_CANCELMODE);

        assert_eq!(held.debug_bits(), 0);
        let assert_releases = |events: Vec<NativeVideoWindowEventEnvelope>| {
            assert_eq!(events.len(), 2);
            let buttons = events
                .into_iter()
                .map(|envelope| match envelope.event {
                    NativeVideoWindowEvent::MouseButton(event) => {
                        assert!(!event.down);
                        assert_eq!(event.owner, owner);
                        assert!(matches!(
                            event.receipt.origin,
                            crate::mouse_seek_debug::NativeVideoInputOrigin::Win32MouseCleanup {
                                window_source: NativeVideoWindowSource::Presenter,
                                receiver_hwnd: 0x1234,
                                cause_message: WM_CANCELMODE,
                            }
                        ));
                        event.button
                    }
                    other => panic!("unexpected cleanup event: {other:?}"),
                })
                .collect::<Vec<_>>();
            assert_eq!(
                buttons,
                [NativeVideoMouseButton::Left, NativeVideoMouseButton::Extra2]
            );
        };
        assert_releases(pump_rx.drain());
        assert_releases(render_rx.drain());
        assert!(overflow.snapshot().is_empty());
    }

    #[test]
    fn one_xbutton_receipt_survives_distinct_pump_and_render_sequences() {
        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump_route, pump_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let (render_route, render_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let sink = NativeVideoWindowEventSink::new(
            9,
            9,
            NativeVideoWindowSource::Presenter,
            pump_route,
            render_route,
        );
        sink.send(NativeVideoWindowEvent::RequestFocusClaim {
            foreground_hwnd_at_down: 0,
        });
        sink.send(NativeVideoWindowEvent::MouseButton(
            NativeVideoMouseButtonEvent {
                receipt: crate::mouse_seek_debug::test_receipt(77),
                owner: test_mouse_input_owner(),
                button: NativeVideoMouseButton::Extra1,
                down: true,
                double_click: false,
                x: 0,
                y: 0,
                shift: false,
                ctrl: false,
                #[cfg(feature = "test-script")]
                smoke_metadata: None,
            },
        ));

        let pump_mouse = pump_rx
            .drain()
            .into_iter()
            .find(|envelope| matches!(&envelope.event, NativeVideoWindowEvent::MouseButton(_)))
            .expect("pump receives XButton");
        let render_mouse = render_rx
            .drain()
            .into_iter()
            .find(|envelope| matches!(&envelope.event, NativeVideoWindowEvent::MouseButton(_)))
            .expect("render receives XButton");
        let receipt_id = |envelope: &NativeVideoWindowEventEnvelope| match &envelope.event {
            NativeVideoWindowEvent::MouseButton(mouse) => mouse.receipt.input_receipt_id,
            _ => unreachable!(),
        };
        assert_eq!(receipt_id(&pump_mouse), 77);
        assert_eq!(receipt_id(&render_mouse), 77);
        assert_eq!(pump_mouse.sequence, 2);
        assert_eq!(render_mouse.sequence, 1);
        assert!(overflow.snapshot().is_empty());
    }

    #[test]
    fn processkey_presses_do_not_publish_jis_shortcuts_but_releases_remain() {
        use crate::keymap::KeyName;

        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump_route, pump_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let (render_route, render_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let sink = NativeVideoWindowEventSink::new(
            9,
            9,
            NativeVideoWindowSource::Presenter,
            pump_route,
            render_route,
        );
        for (key, scan_code) in [
            (KeyName::JisCaret, 0x0d),
            (KeyName::JisAt, 0x1a),
            (KeyName::IntlYen, 0x7d),
            (KeyName::IntlRo, 0x73),
        ] {
            for msg in [WM_KEYDOWN, WM_SYSKEYDOWN] {
                for repeat in [false, true] {
                    let lparam = LPARAM((scan_code << 16) | (isize::from(repeat) << 30));
                    let ordinary = native_key_event(
                        HWND::default(),
                        msg,
                        WPARAM(key.to_vk() as usize),
                        lparam,
                    )
                    .expect("ordinary JIS press remains publishable");
                    assert_eq!(ordinary.repeat, repeat);
                    assert!(key.matches_win32(
                        ordinary.virtual_key,
                        ordinary.scan_code,
                        ordinary.extended
                    ));
                    sink.send(NativeVideoWindowEvent::KeyDown(ordinary));
                    assert!(pump_rx.drain().is_empty());
                    let events = render_rx.drain();
                    assert!(matches!(events.as_slice(), [envelope]
                        if matches!(&envelope.event, NativeVideoWindowEvent::KeyDown(event)
                            if key.matches_win32(event.virtual_key, event.scan_code, event.extended))));

                    let processed = native_key_event(HWND::default(), msg, WPARAM(0xE5), lparam);
                    assert!(processed.is_none(), "IME-owned {key:?} repeat={repeat}");
                    if let Some(event) = processed {
                        sink.send(NativeVideoWindowEvent::KeyDown(event));
                    }
                    assert!(pump_rx.drain().is_empty());
                    assert!(render_rx.drain().is_empty());
                }
            }
            for msg in [WM_KEYUP, WM_SYSKEYUP] {
                let release = native_key_event(
                    HWND::default(),
                    msg,
                    WPARAM(0xE5),
                    LPARAM((scan_code << 16) | (1 << 30) | (1 << 31)),
                )
                .expect("IME-owned release remains publishable for held-key cleanup");
                assert_eq!(release.virtual_key, 0xE5);
                assert!(key.matches_win32(
                    release.virtual_key,
                    release.scan_code,
                    release.extended
                ));
                sink.send(NativeVideoWindowEvent::KeyUp(release));
                assert!(pump_rx.drain().is_empty());
                let events = render_rx.drain();
                assert!(matches!(events.as_slice(), [envelope]
                    if matches!(&envelope.event, NativeVideoWindowEvent::KeyUp(event)
                        if key.matches_win32(event.virtual_key, event.scan_code, event.extended))));
            }
        }
        assert!(overflow.snapshot().is_empty());
    }

    #[test]
    fn native_browser_keydown_is_owned_before_default_appcommand_generation() {
        for msg in [WM_KEYDOWN, WM_SYSKEYDOWN] {
            for virtual_key in [0xA6, 0xA7] {
                assert!(native_browser_keydown_message_handled(msg, virtual_key));
            }
        }
        for virtual_key in [0x20, 0x25, 0x27] {
            assert!(!native_browser_keydown_message_handled(
                WM_KEYDOWN,
                virtual_key
            ));
        }
        assert!(!native_browser_keydown_message_handled(WM_KEYUP, 0xA6));
        assert!(!native_browser_keydown_message_handled(WM_APPCOMMAND, 0xA6));
    }

    fn attach_span_sample_points(fields: &[(&'static str, serde_json::Value)]) -> Vec<String> {
        fields
            .iter()
            .find_map(|(name, value)| (*name == "samples").then_some(value))
            .and_then(serde_json::Value::as_array)
            .expect("attach span samples field")
            .iter()
            .map(|sample| {
                sample
                    .get("point")
                    .and_then(serde_json::Value::as_str)
                    .expect("attach span sample point")
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn claim_foreground_modifier_probe_records_four_samples_after_successful_attach() {
        let mut probe = AttachSpanProbe::new(true, 10, 20, true);
        for point in [
            AttachSpanSamplePoint::BeforeAttach,
            AttachSpanSamplePoint::AfterAttach,
            AttachSpanSamplePoint::AfterFocus,
            AttachSpanSamplePoint::AfterDetach,
        ] {
            probe.record_with(point, crate::modifier_probe::SidedModifierSnapshot::default);
        }

        let fields = probe
            .into_fields(true, true)
            .expect("enabled probe must emit fields");
        assert_eq!(
            attach_span_sample_points(&fields),
            [
                "before_attach",
                "after_attach",
                "after_focus",
                "after_detach"
            ]
        );
        assert_eq!(
            fields
                .iter()
                .find_map(|(name, value)| (*name == "this_tid").then_some(value)),
            Some(&serde_json::Value::from(10))
        );
        assert_eq!(
            fields
                .iter()
                .find_map(|(name, value)| (*name == "foreground_tid").then_some(value)),
            Some(&serde_json::Value::from(20))
        );
        assert_eq!(
            fields.iter().find_map(|(name, value)| {
                (*name == "partner_is_miv_ui_thread").then_some(value)
            }),
            Some(&serde_json::Value::Bool(true))
        );
        assert_eq!(
            fields
                .iter()
                .find_map(|(name, value)| (*name == "attach_ok").then_some(value)),
            Some(&serde_json::Value::Bool(true))
        );
        assert_eq!(
            fields
                .iter()
                .find_map(|(name, value)| (*name == "detach_ok").then_some(value)),
            Some(&serde_json::Value::Bool(true))
        );
    }

    #[test]
    fn claim_foreground_modifier_probe_omits_after_attach_when_attach_is_unsuccessful() {
        let mut probe = AttachSpanProbe::new(true, 10, 30, false);
        for point in [
            AttachSpanSamplePoint::BeforeAttach,
            AttachSpanSamplePoint::AfterFocus,
            AttachSpanSamplePoint::AfterDetach,
        ] {
            probe.record_with(point, crate::modifier_probe::SidedModifierSnapshot::default);
        }

        let fields = probe
            .into_fields(false, false)
            .expect("enabled probe must emit fields");
        assert_eq!(
            attach_span_sample_points(&fields),
            ["before_attach", "after_focus", "after_detach"]
        );
    }

    #[test]
    fn claim_foreground_modifier_probe_is_silent_when_perf_is_disabled() {
        let mut sampled = 0;
        let mut probe = AttachSpanProbe::new(false, 10, 20, true);
        for point in [
            AttachSpanSamplePoint::BeforeAttach,
            AttachSpanSamplePoint::AfterAttach,
            AttachSpanSamplePoint::AfterFocus,
            AttachSpanSamplePoint::AfterDetach,
        ] {
            probe.record_with(point, || {
                sampled += 1;
                crate::modifier_probe::SidedModifierSnapshot::default()
            });
        }

        assert_eq!(sampled, 0);
        assert!(probe.into_fields(true, true).is_none());
    }

    #[test]
    fn window_event_sink_coalesces_mouse_and_keeps_key_ime_lossless() {
        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump_route, pump_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let (render_route, render_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let sink = NativeVideoWindowEventSink::new(
            7,
            7,
            NativeVideoWindowSource::Presenter,
            pump_route,
            render_route,
        );

        sink.send(key(0x41));
        sink.send(NativeVideoWindowEvent::Ime(NativeVideoImeEvent::Commit(
            "日本語".to_string(),
        )));
        sink.send(NativeVideoWindowEvent::MouseMove(NativeVideoMouseEvent {
            x: 1,
            y: 2,
            shift: false,
            ctrl: false,
        }));
        sink.send(NativeVideoWindowEvent::MouseMove(NativeVideoMouseEvent {
            x: 30,
            y: 40,
            shift: false,
            ctrl: false,
        }));
        sink.send(NativeVideoWindowEvent::RequestFocusClaim {
            foreground_hwnd_at_down: 0,
        });
        sink.send(NativeVideoWindowEvent::CloseRequested { generation: 7 });

        let pump = pump_rx.drain();
        assert_eq!(pump.len(), 3);
        assert!(matches!(
            pump[0].event,
            NativeVideoWindowEvent::MouseMove(NativeVideoMouseEvent { x: 30, y: 40, .. })
        ));
        assert_eq!(pump[0].source, NativeVideoWindowSource::Presenter);
        assert!(matches!(
            pump[1].event,
            NativeVideoWindowEvent::RequestFocusClaim { .. }
        ));
        assert!(matches!(
            pump[2].event,
            NativeVideoWindowEvent::CloseRequested { generation: 7 }
        ));

        let render = render_rx.drain();
        assert_eq!(render.len(), 3);
        assert!(matches!(
            render[0].event,
            NativeVideoWindowEvent::KeyDown(_)
        ));
        assert!(matches!(
            render[1].event,
            NativeVideoWindowEvent::Ime(NativeVideoImeEvent::Commit(_))
        ));
        assert!(matches!(
            render[2].event,
            NativeVideoWindowEvent::MouseMove(NativeVideoMouseEvent { x: 30, y: 40, .. })
        ));
        assert!(overflow.snapshot().is_empty());
    }

    #[test]
    fn touch_events_are_lossless_and_route_to_pump_and_render() {
        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump_route, pump_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let (render_route, render_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let sink = NativeVideoWindowEventSink::new(
            7,
            7,
            NativeVideoWindowSource::Presenter,
            pump_route,
            render_route,
        );
        for phase in [
            NativeVideoTouchPhase::Start,
            NativeVideoTouchPhase::Move,
            NativeVideoTouchPhase::End,
        ] {
            sink.send(NativeVideoWindowEvent::Touch(NativeVideoTouchEvent {
                source: NativeVideoWindowSource::Presenter,
                pointer_id: 42,
                x: 100,
                y: 200,
                phase,
                suppress_widget_primary: false,
            }));
        }

        let phases = |events: Vec<NativeVideoWindowEventEnvelope>| {
            events
                .into_iter()
                .map(|event| match event.event {
                    NativeVideoWindowEvent::Touch(touch) => {
                        assert_eq!(touch.source, NativeVideoWindowSource::Presenter);
                        touch.phase
                    }
                    other => panic!("unexpected event: {other:?}"),
                })
                .collect::<Vec<_>>()
        };
        let expected = vec![
            NativeVideoTouchPhase::Start,
            NativeVideoTouchPhase::Move,
            NativeVideoTouchPhase::End,
        ];
        assert_eq!(phases(pump_rx.drain()), expected);
        assert_eq!(phases(render_rx.drain()), expected);
        assert!(overflow.snapshot().is_empty());
    }

    #[test]
    fn hud_lifecycle_cleanup_cancels_and_releases_all_owned_streams() {
        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump_route, pump_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let (render_route, render_rx) = native_window_event_route(8, Arc::clone(&overflow));
        let sink = NativeVideoWindowEventSink::new(
            7,
            7,
            NativeVideoWindowSource::Hud,
            pump_route,
            render_route,
        );
        let mut ownership = NativeTouchOwnership::default();
        for (pointer_id, position) in [(11, [100, 200]), (12, [300, 400])] {
            assert_eq!(
                ownership.begin(pointer_id, true, NativePointerTypeProbe::Touch),
                NativeTouchOwnershipDecision::Owned
            );
            ownership.record_client_position(pointer_id, position[0], position[1]);
        }

        cancel_hud_touch_streams(&mut ownership, &sink);

        assert!(ownership.is_empty());
        let assert_cancels = |events: Vec<NativeVideoWindowEventEnvelope>| {
            assert_eq!(events.len(), 2);
            for event in events {
                assert_eq!(event.source, NativeVideoWindowSource::Hud);
                match event.event {
                    NativeVideoWindowEvent::Touch(touch) => {
                        assert_eq!(touch.source, NativeVideoWindowSource::Hud);
                        assert_eq!(touch.phase, NativeVideoTouchPhase::Cancel);
                    }
                    other => panic!("unexpected event: {other:?}"),
                }
            }
        };
        assert_cancels(pump_rx.drain());
        assert_cancels(render_rx.drain());
        assert!(overflow.snapshot().is_empty());
    }

    #[test]
    fn hud_raise_producer_coalesce_preserves_displaced_epoch_flags_and_sequence() {
        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump, receiver) =
            native_window_event_route_with_diagnostics(1, Arc::clone(&overflow), true);
        let (render, _render_receiver) =
            native_window_event_route_with_diagnostics(1, Arc::clone(&overflow), false);
        let first = NativeVideoWindowEventSink::new(
            7,
            7,
            NativeVideoWindowSource::Hud,
            pump.clone(),
            render.clone(),
        );
        let second =
            NativeVideoWindowEventSink::new(8, 8, NativeVideoWindowSource::Hud, pump, render);
        first.send_hud_raise_with_clock(0x10, -1, || 101);
        second.send_hud_raise_with_clock(0x20, 0, || 102);
        let events = receiver.drain();
        assert_eq!(events.len(), 1, "latest value semantics preserved");
        let surviving = events[0].raise_diagnostic.unwrap();
        assert_eq!(
            (
                events[0].epoch,
                surviving.epoch,
                surviving.flags,
                surviving.insert_after,
                surviving.observed_us
            ),
            (8, 8, 0x20, 0, 102)
        );
        let (samples, lost) = receiver.drain_raise_diagnostics();
        assert_eq!(lost, 0);
        assert_eq!(samples.len(), 3);
        assert_eq!((samples[0].0.epoch, samples[0].1), (7, false));
        assert_eq!((samples[1].0.epoch, samples[1].1), (8, false));
        assert_eq!((samples[2].0.epoch, samples[2].1), (7, true));
        assert_eq!(samples[2].0.sequence, samples[0].0.sequence);
        assert_eq!(
            (
                samples[2].0.flags,
                samples[2].0.insert_after,
                samples[2].0.observed_us
            ),
            (0x10, -1, 101)
        );
        assert!(surviving.sequence > samples[0].0.sequence);
        assert!(overflow.snapshot().is_empty());
    }

    #[test]
    fn hud_raise_diagnostics_off_skip_clock_and_overflow_never_faults_product_route() {
        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump, receiver) =
            native_window_event_route_with_diagnostics(1, Arc::clone(&overflow), false);
        let (render, _render_receiver) =
            native_window_event_route_with_diagnostics(1, Arc::clone(&overflow), false);
        let sink = NativeVideoWindowEventSink::new(
            7,
            7,
            NativeVideoWindowSource::Hud,
            pump,
            render.clone(),
        );
        sink.send_hud_raise_with_clock(0, -1, || panic!("disabled producer must not read clock"));
        assert!(
            receiver.shared.raise_diagnostics.is_none(),
            "OFF allocates no diagnostic channel"
        );
        assert!(receiver.drain()[0].raise_diagnostic.is_none());
        assert!(receiver.drain_raise_diagnostics().0.is_empty());
        let (pump, receiver) =
            native_window_event_route_with_diagnostics(1, Arc::clone(&overflow), true);
        let sink =
            NativeVideoWindowEventSink::new(9, 9, NativeVideoWindowSource::Hud, pump, render);
        for _ in 0..150 {
            sink.send_hud_raise_with_clock(0, -1, || 200);
        }
        let (samples, lost) = receiver.drain_raise_diagnostics();
        assert_eq!(samples.len(), 256);
        assert_eq!(
            lost, 43,
            "150 issued +149 replaced exceed bounded diagnostic side channel"
        );
        assert_eq!(
            receiver.drain().len(),
            1,
            "product latest event survives diagnostic overflow"
        );
        assert!(overflow.snapshot().is_empty());
    }

    #[test]
    fn lossless_window_event_overflow_is_an_explicit_session_fault() {
        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (route, _rx) = native_window_event_route(1, Arc::clone(&overflow));
        route.send(NativeVideoWindowEventEnvelope {
            raise_diagnostic: None,
            sequence: 0,
            epoch: 1,
            generation: 1,
            source: NativeVideoWindowSource::Presenter,
            event: key(0x41),
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        });
        route.send(NativeVideoWindowEventEnvelope {
            raise_diagnostic: None,
            sequence: 0,
            epoch: 1,
            generation: 1,
            source: NativeVideoWindowSource::Presenter,
            event: key(0x42),
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        });
        assert!(overflow.take().contains(
            NativeChannelRoute::WindowEvent,
            NativeChannelFaultKind::Overflow
        ));
    }

    #[test]
    fn native_channel_fault_window_sender_records_disconnect_without_overflow() {
        let faults = Arc::new(NativeChannelFaults::default());
        let (route, receiver) = native_window_event_route(1, Arc::clone(&faults));
        drop(receiver);
        route.send(NativeVideoWindowEventEnvelope {
            raise_diagnostic: None,
            sequence: 0,
            epoch: 1,
            generation: 1,
            source: NativeVideoWindowSource::Presenter,
            event: NativeVideoWindowEvent::Destroyed,
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        });
        let fault = faults.take();
        assert!(fault.contains(
            NativeChannelRoute::WindowEvent,
            NativeChannelFaultKind::Disconnected
        ));
        assert!(!fault.contains(
            NativeChannelRoute::WindowEvent,
            NativeChannelFaultKind::Overflow
        ));
    }

    #[cfg(feature = "test-script")]
    #[test]
    fn coalesced_mouse_move_keeps_only_the_metadata_of_the_surviving_event() {
        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (route, rx) = native_window_event_route(1, Arc::clone(&overflow));
        let mouse = |x, token| NativeVideoWindowEventEnvelope {
            raise_diagnostic: None,
            sequence: 0,
            epoch: 3,
            generation: 3,
            source: NativeVideoWindowSource::Presenter,
            event: NativeVideoWindowEvent::MouseMove(NativeVideoMouseEvent {
                x,
                y: 20,
                shift: false,
                ctrl: false,
            }),
            smoke_metadata: Some(
                super::super::native_ui_smoke::NativeUiSmokeMessageMetadata {
                    token,
                    receiver_hwnd: 0x200,
                    receiver_process_id: 1,
                    receiver_thread_id: 2,
                },
            ),
        };
        route.send(mouse(10, 41));
        route.send(mouse(30, 42));

        let events = rx.drain();
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events[0].event,
            NativeVideoWindowEvent::MouseMove(NativeVideoMouseEvent { x: 30, .. })
        ));
        assert_eq!(events[0].smoke_metadata.unwrap().token, 42);
        assert!(overflow.snapshot().is_empty());
    }

    #[test]
    #[ignore = "requires an interactive Windows input desktop; run explicitly"]
    fn stationary_cursor_routes_separate_top_level_window_show_and_hide() {
        let _guard = CURSOR_WINDOW_TEST_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap();
        let _foreground_restore = ForegroundRestore(unsafe { GetForegroundWindow() });
        let mut cursor = POINT::default();
        if let Err(error) = unsafe { GetCursorPos(&mut cursor) } {
            eprintln!("skipping interactive cursor-window test: GetCursorPos failed: {error:?}");
            return;
        }
        let rect = RECT {
            left: cursor.x - 32,
            top: cursor.y - 32,
            right: cursor.x + 32,
            bottom: cursor.y + 32,
        };
        let hmodule = unsafe { GetModuleHandleW(None).expect("GetModuleHandleW") };
        let cover = TestTopLevelWindow(
            unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!("mIV cursor ownership cover"),
                    WS_POPUP,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    None,
                    None,
                    Some(HINSTANCE(hmodule.0)),
                    None,
                )
            }
            .expect("create cover test window"),
        );
        unsafe {
            SetWindowPos(
                cover.0,
                Some(HWND_TOPMOST),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_SHOWWINDOW,
            )
            .expect("show initial cover test window");
        }
        let overflow = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (pump_route, pump_rx) = native_window_event_route(16, Arc::clone(&overflow));
        let (render_route, _render_rx) = native_window_event_route(16, Arc::clone(&overflow));
        let sink = NativeVideoWindowEventSink::new(
            41,
            41,
            NativeVideoWindowSource::Presenter,
            pump_route,
            render_route,
        );
        let presenter = NativeVideoWindow::create(NativeVideoWindowConfig {
            mode: NativeVideoWindowMode::Borderless { rect },
            owner_hwnd: 0,
            initially_visible: false,
            activate_on_show: false,
            close_on_escape: false,
            event_sink: Some(sink),
            generation: 41,
        })
        .expect("create presenter test window");
        assert!(presenter.show_no_activate());
        unsafe {
            SetWindowPos(
                presenter.hwnd(),
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .expect("raise presenter test window");
        }
        wait_for_cursor_window_event(&pump_rx, "presenter show seed", |event| {
            event.source == NativeVideoWindowSource::Presenter
                && matches!(event.event, NativeVideoWindowEvent::MouseMove(_))
        });

        unsafe {
            SetWindowPos(
                cover.0,
                Some(HWND_TOPMOST),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_SHOWWINDOW,
            )
            .expect("show cover test window");
        }
        wait_for_cursor_window_event(&pump_rx, "presenter leave after cover show", |event| {
            event.source == NativeVideoWindowSource::Presenter
                && matches!(
                    event.event,
                    NativeVideoWindowEvent::CursorOwnership(NativeCursorOwnershipEdge::Leave)
                )
        });

        unsafe {
            let _ = ShowWindow(cover.0, SW_HIDE);
        }
        assert!(!unsafe { IsWindowVisible(cover.0).as_bool() });
        assert!(overflow.snapshot().is_empty());
    }
}
