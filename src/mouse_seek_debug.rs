//! Native pump-call ownership and opt-in provenance trace for video Back/Forward.
//!
//! This trace is intentionally narrow and bounded. It records only Browser
//! Back/Forward, comparison Left/Right keys, and XButton1/XButton2. Enabling it
//! must not change dispatch, repeat, generation, overlay, or App decisions.
//! Pump/wndproc scopes always run; echo classification never consults trace flags.

use std::cell::Cell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::video::native_touch::NativeVideoWindowSource;
use crate::video::native_window::{
    NativeVideoMouseButton, NativeVideoWindowEvent, NativeVideoWindowEventEnvelope,
};

const TRACE_ENV: &str = "MIV_MOUSE_SEEK_DEBUG";
const TRACE_DATA_LINE_LIMIT: u32 = 4096;

static TRACE_ENABLED: OnceLock<bool> = OnceLock::new();
static NEXT_INPUT_RECEIPT_ID: AtomicU64 = AtomicU64::new(1);
static TRACE_DATA_LINES: AtomicU32 = AtomicU32::new(0);
static TRACE_CAP_REPORTED: AtomicBool = AtomicBool::new(false);

/// Stable identity for one decoded input receipt. Route-local envelope sequence
/// numbers are deliberately separate because pump/render clones are resequenced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeVideoInputReceipt {
    pub(crate) input_receipt_id: u64,
    pub(crate) origin: NativeVideoInputOrigin,
    /// OS occurrence tick for button messages, independent of queue drain time.
    pub(crate) mouse_button_message_time: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeVideoInputOrigin {
    Win32Key {
        window_source: NativeVideoWindowSource,
        receiver_hwnd: u64,
        message: u32,
    },
    Win32AppCommand {
        window_source: NativeVideoWindowSource,
        receiver_hwnd: u64,
        command_source_hwnd: u64,
        raw_command_word: u16,
        command: u16,
        device_flags: u16,
        key_state: u16,
        delivery: NativeAppCommandDelivery,
    },
    Win32MouseButton {
        window_source: NativeVideoWindowSource,
        receiver_hwnd: u64,
        message: u32,
        button_code: u16,
    },
    Win32MouseCleanup {
        window_source: NativeVideoWindowSource,
        receiver_hwnd: u64,
        cause_message: u32,
    },
    EguiBackdrop {
        viewport_id: egui::ViewportId,
    },
    Gamepad,
    #[cfg(test)]
    Test,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GetMessageRemoval {
    NoRemove,
    Remove,
    Unknown(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeWindowMessage {
    pub(crate) hwnd: u64,
    pub(crate) message: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeAppCommandDelivery {
    pub(crate) in_send_flags: u32,
    pub(crate) dispatching: bool,
    pub(crate) outer: Option<NativeWindowMessage>,
    pub(crate) pump_frame: Option<NativePumpFrameKind>,
    pub(crate) paired_receipt: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativePumpFrameKind {
    Peek,
    Translate,
    Dispatch,
}

#[derive(Clone, Copy)]
struct NativePumpMessage {
    message: NativeWindowMessage,
    wparam: usize,
    lparam: isize,
}

#[derive(Clone, Copy)]
struct NativePumpFrame {
    kind: NativePumpFrameKind,
    message: Option<NativePumpMessage>,
    entered: bool,
}

thread_local! {
    static PUMP_FRAME: Cell<Option<NativePumpFrame>> = const { Cell::new(None) };
    static WNDPROC_MESSAGE: Cell<Option<NativeWindowMessage>> = const { Cell::new(None) };
}

/// Positive pump-call ownership, independent of tracing and its line limit.
/// Restore the previous frame even through a nested pump.
/// Thread-bound guards must not restore another thread's TLS.
pub(crate) struct NativeMessageDispatchScope {
    previous: Option<NativePumpFrame>,
    _thread_bound: PhantomData<Rc<()>>,
}

pub(crate) fn begin_native_message_peek() -> NativeMessageDispatchScope {
    begin_native_pump_frame(NativePumpFrameKind::Peek, None)
}

pub(crate) fn begin_native_message_translate(
    hwnd: u64,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> NativeMessageDispatchScope {
    begin_native_pump_frame(
        NativePumpFrameKind::Translate,
        Some(NativePumpMessage {
            message: NativeWindowMessage { hwnd, message },
            wparam,
            lparam,
        }),
    )
}

pub(crate) fn begin_native_message_dispatch(
    hwnd: u64,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> NativeMessageDispatchScope {
    begin_native_pump_frame(
        NativePumpFrameKind::Dispatch,
        Some(NativePumpMessage {
            message: NativeWindowMessage { hwnd, message },
            wparam,
            lparam,
        }),
    )
}

fn begin_native_pump_frame(
    kind: NativePumpFrameKind,
    message: Option<NativePumpMessage>,
) -> NativeMessageDispatchScope {
    NativeMessageDispatchScope {
        previous: PUMP_FRAME.replace(Some(NativePumpFrame {
            kind,
            message,
            entered: false,
        })),
        _thread_bound: PhantomData,
    }
}

impl Drop for NativeMessageDispatchScope {
    fn drop(&mut self) {
        PUMP_FRAME.set(self.previous);
    }
}

pub(crate) struct NativeWndProcScope {
    outer: Option<NativeWindowMessage>,
    dispatching: bool,
    pump_frame: Option<NativePumpFrameKind>,
    _thread_bound: PhantomData<Rc<()>>,
}

pub(crate) fn enter_native_wnd_proc(
    hwnd: u64,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> NativeWndProcScope {
    let current = NativeWindowMessage { hwnd, message };
    let dispatching = PUMP_FRAME.with(|slot| {
        let Some(mut dispatch) = slot.get() else {
            return false;
        };
        if dispatch.kind != NativePumpFrameKind::Dispatch
            || dispatch.entered
            || !dispatch.message.is_some_and(|msg| {
                msg.message == current && msg.wparam == wparam && msg.lparam == lparam
            })
        {
            return false;
        }
        // A synchronous reentry with the same HWND/message is a separate receipt,
        // not the queued message whose DispatchMessageW is still on the stack.
        dispatch.entered = true;
        slot.set(Some(dispatch));
        true
    });
    NativeWndProcScope {
        outer: WNDPROC_MESSAGE.replace(Some(current)),
        dispatching,
        pump_frame: PUMP_FRAME.get().map(|frame| frame.kind),
        _thread_bound: PhantomData,
    }
}

impl NativeWndProcScope {
    pub(crate) fn app_command_delivery(&self, in_send_flags: u32) -> NativeAppCommandDelivery {
        NativeAppCommandDelivery {
            in_send_flags,
            dispatching: self.dispatching,
            outer: self.outer,
            pump_frame: self.pump_frame,
            paired_receipt: None,
        }
    }
}

impl Drop for NativeWndProcScope {
    fn drop(&mut self) {
        WNDPROC_MESSAGE.set(self.outer);
    }
}

fn app_command_delivery_label(delivery: NativeAppCommandDelivery) -> &'static str {
    if delivery.paired_receipt.is_some() {
        "os_key_echo"
    } else if delivery.dispatching {
        "queued"
    } else if delivery.in_send_flags & 0x000F != 0 {
        // ISMEX_SEND / NOTIFY / CALLBACK / REPLIED report a cross-thread send.
        "sent_cross_thread"
    } else if delivery.outer.is_some() {
        // Either a same-thread synchronous call or a queued message dispatched
        // by an untracked USER32 modal loop can arrive inside an outer wndproc.
        "nested"
    } else {
        match delivery.pump_frame {
            Some(NativePumpFrameKind::Peek) => "during_peek",
            Some(NativePumpFrameKind::Translate) => "during_translate",
            _ => "unknown",
        }
    }
}

impl NativeAppCommandDelivery {
    pub(crate) fn can_pair_os_key_echo(self) -> bool {
        self.in_send_flags & 0x000F == 0
            && self.outer.is_none()
            && matches!(
                self.pump_frame,
                Some(NativePumpFrameKind::Peek | NativePumpFrameKind::Translate)
            )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HookCandidate {
    Key {
        message: u32,
        virtual_key: u32,
        scan_code: u16,
        extended: bool,
        repeat: bool,
    },
    AppCommand {
        command_source_hwnd: u64,
        raw_command_word: u16,
        command: u16,
        device_flags: u16,
        key_state: u16,
    },
}

pub(crate) fn is_enabled() -> bool {
    *TRACE_ENABLED.get_or_init(|| {
        std::env::var(TRACE_ENV)
            .map(|value| debug_env_value_enabled(&value))
            .unwrap_or(false)
    })
}

fn debug_env_value_enabled(value: &str) -> bool {
    let value = value.trim();
    !(value.is_empty()
        || value == "0"
        || value.eq_ignore_ascii_case("false")
        || value.eq_ignore_ascii_case("off")
        || value.eq_ignore_ascii_case("no"))
}

fn should_prepare_record() -> bool {
    is_enabled() && !TRACE_CAP_REPORTED.load(Ordering::Acquire)
}

fn next_receipt(origin: NativeVideoInputOrigin) -> NativeVideoInputReceipt {
    NativeVideoInputReceipt {
        input_receipt_id: NEXT_INPUT_RECEIPT_ID.fetch_add(1, Ordering::Relaxed),
        origin,
        mouse_button_message_time: None,
    }
}

pub(crate) fn win32_key_receipt(
    window_source: NativeVideoWindowSource,
    receiver_hwnd: u64,
    message: u32,
) -> NativeVideoInputReceipt {
    next_receipt(NativeVideoInputOrigin::Win32Key {
        window_source,
        receiver_hwnd,
        message,
    })
}

pub(crate) fn win32_app_command_receipt(
    window_source: NativeVideoWindowSource,
    receiver_hwnd: u64,
    command_source_hwnd: u64,
    lparam: isize,
    delivery: NativeAppCommandDelivery,
) -> NativeVideoInputReceipt {
    let key_state = (lparam as u64 & 0xffff) as u16;
    let raw_command_word = ((lparam as u64 >> 16) & 0xffff) as u16;
    next_receipt(NativeVideoInputOrigin::Win32AppCommand {
        window_source,
        receiver_hwnd,
        command_source_hwnd,
        raw_command_word,
        command: raw_command_word & 0x0fff,
        device_flags: raw_command_word & 0xf000,
        key_state,
        delivery,
    })
}

pub(crate) fn win32_mouse_button_receipt(
    window_source: NativeVideoWindowSource,
    receiver_hwnd: u64,
    message: u32,
    button_code: u16,
) -> NativeVideoInputReceipt {
    let receipt = next_receipt(NativeVideoInputOrigin::Win32MouseButton {
        window_source,
        receiver_hwnd,
        message,
        button_code,
    });
    NativeVideoInputReceipt {
        #[cfg(windows)]
        mouse_button_message_time: Some(unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetMessageTime() as u32
        }),
        #[cfg(not(windows))]
        mouse_button_message_time: None,
        ..receipt
    }
}

pub(crate) fn win32_mouse_cleanup_receipt(
    window_source: NativeVideoWindowSource,
    receiver_hwnd: u64,
    cause_message: u32,
) -> NativeVideoInputReceipt {
    next_receipt(NativeVideoInputOrigin::Win32MouseCleanup {
        window_source,
        receiver_hwnd,
        cause_message,
    })
}

pub(crate) fn egui_backdrop_receipt(viewport_id: egui::ViewportId) -> NativeVideoInputReceipt {
    next_receipt(NativeVideoInputOrigin::EguiBackdrop { viewport_id })
}

pub(crate) fn gamepad_receipt() -> NativeVideoInputReceipt {
    next_receipt(NativeVideoInputOrigin::Gamepad)
}

#[cfg(test)]
pub(crate) fn test_receipt(input_receipt_id: u64) -> NativeVideoInputReceipt {
    NativeVideoInputReceipt {
        input_receipt_id,
        origin: NativeVideoInputOrigin::Test,
        mouse_button_message_time: None,
    }
}

pub(crate) fn is_comparison_key(virtual_key: u32) -> bool {
    matches!(virtual_key, 0x25 | 0x27 | 0xA6 | 0xA7)
}

fn candidate_event(event: &NativeVideoWindowEvent) -> Option<mimageviewer_safe_log::SafeText> {
    match event {
        NativeVideoWindowEvent::MouseActivationEaten(activation) => Some(crate::safe_format!(
            "kind=mouse_activation_eaten owner={} receiver_hwnd=0x{:X} generation={}",
            activation.owner.window_source.log_word(),
            activation.owner.receiver_hwnd,
            activation.owner.window_generation,
        )),
        NativeVideoWindowEvent::KeyDown(key) | NativeVideoWindowEvent::KeyUp(key)
            if is_comparison_key(key.virtual_key) =>
        {
            Some(crate::safe_format!(
                "kind=key edge={} vk=0x{:02X} scan=0x{:04X} extended={} repeat={} ctrl={} shift={} alt={}",
                if matches!(event, NativeVideoWindowEvent::KeyDown(_)) {
                    crate::safe_format!("down")
                } else {
                    crate::safe_format!("up")
                },
                key.virtual_key,
                key.scan_code,
                key.extended,
                key.repeat,
                key.ctrl,
                key.shift,
                key.alt,
            ))
        }
        NativeVideoWindowEvent::MouseButton(mouse)
            if matches!(
                mouse.button,
                NativeVideoMouseButton::Extra1 | NativeVideoMouseButton::Extra2
            ) =>
        {
            Some(crate::safe_format!(
                "kind=xbutton button={} edge={} double_click={} x={} y={} ctrl={} shift={}",
                match mouse.button {
                    NativeVideoMouseButton::Extra1 => "Extra1",
                    NativeVideoMouseButton::Extra2 => "Extra2",
                    _ => "other",
                },
                if mouse.down {
                    crate::safe_format!("down")
                } else {
                    crate::safe_format!("up")
                },
                mouse.double_click,
                mouse.x,
                mouse.y,
                mouse.ctrl,
                mouse.shift,
            ))
        }
        _ => None,
    }
}

fn event_receipt(event: &NativeVideoWindowEvent) -> Option<NativeVideoInputReceipt> {
    match event {
        NativeVideoWindowEvent::KeyDown(key) | NativeVideoWindowEvent::KeyUp(key) => {
            Some(key.receipt)
        }
        NativeVideoWindowEvent::MouseButton(mouse) => Some(mouse.receipt),
        NativeVideoWindowEvent::MouseActivationEaten(activation) => Some(activation.receipt),
        _ => None,
    }
}

fn emit(fields: mimageviewer_safe_log::SafeText) {
    if !is_enabled() || TRACE_CAP_REPORTED.load(Ordering::Acquire) {
        return;
    }
    match TRACE_DATA_LINES.try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
        (count < TRACE_DATA_LINE_LIMIT).then_some(count + 1)
    }) {
        Ok(_) => crate::log!("[mouse-seek-input] {fields}"),
        Err(_) if !TRACE_CAP_REPORTED.swap(true, Ordering::AcqRel) => {
            crate::log!(
                "[mouse-seek-input] trace_capped data_line_limit={TRACE_DATA_LINE_LIMIT} further_records=dropped"
            );
        }
        Err(_) => {}
    }
}

fn format_origin(origin: NativeVideoInputOrigin) -> mimageviewer_safe_log::SafeText {
    match origin {
        NativeVideoInputOrigin::Win32Key {
            window_source,
            receiver_hwnd,
            message,
        } => crate::safe_format!(
            "origin=win32_key window_source={} receiver_hwnd=0x{receiver_hwnd:X} message=0x{message:04X}",
            window_source.log_word()
        ),
        NativeVideoInputOrigin::Win32AppCommand {
            window_source,
            receiver_hwnd,
            command_source_hwnd,
            raw_command_word,
            command,
            device_flags,
            key_state,
            delivery,
        } => {
            let window_source = window_source.log_word();
            let delivery_label = app_command_delivery_label(delivery);
            let frame = match delivery.pump_frame {
                Some(NativePumpFrameKind::Peek) => "peek",
                Some(NativePumpFrameKind::Translate) => "translate",
                Some(NativePumpFrameKind::Dispatch) => "dispatch",
                None => "none",
            };
            let paired = delivery
                .paired_receipt
                .map(|id| crate::safe_format!(" paired_receipt={id}"))
                .unwrap_or_else(|| crate::safe_format!(""));
            let outer = match delivery.outer {
                Some(outer) => crate::safe_format!(
                    "outer_hwnd=0x{:X} outer_message=0x{:04X}",
                    outer.hwnd,
                    outer.message
                ),
                None => crate::safe_format!("outer_hwnd=none outer_message=none"),
            };
            crate::safe_format!(
                "origin=win32_appcommand window_source={window_source} receiver_hwnd=0x{receiver_hwnd:X} command_source_hwnd=0x{command_source_hwnd:X} raw_command_word=0x{raw_command_word:04X} command={command} device_flags=0x{device_flags:04X} key_state=0x{key_state:04X} in_send_flags=0x{:08X} dispatching={} {outer} pump_frame={frame} delivery={delivery_label}{paired}",
                delivery.in_send_flags,
                delivery.dispatching
            )
        }
        NativeVideoInputOrigin::Win32MouseButton {
            window_source,
            receiver_hwnd,
            message,
            button_code,
        } => crate::safe_format!(
            "origin=win32_mouse window_source={} receiver_hwnd=0x{receiver_hwnd:X} message=0x{message:04X} button_code={button_code}",
            window_source.log_word()
        ),
        NativeVideoInputOrigin::Win32MouseCleanup {
            window_source,
            receiver_hwnd,
            cause_message,
        } => crate::safe_format!(
            "origin=win32_mouse_cleanup window_source={} receiver_hwnd=0x{receiver_hwnd:X} cause_message=0x{cause_message:04X}",
            window_source.log_word()
        ),
        NativeVideoInputOrigin::EguiBackdrop { viewport_id } => {
            crate::safe_format!(
                "origin=egui_backdrop viewport_id={}",
                crate::log_words::viewport_id(viewport_id)
            )
        }
        NativeVideoInputOrigin::Gamepad => crate::safe_format!("origin=gamepad"),
        #[cfg(test)]
        NativeVideoInputOrigin::Test => crate::safe_format!("origin=test"),
    }
}

pub(crate) fn log_os_key_echo_suppressed(receipt: NativeVideoInputReceipt) {
    if should_prepare_record() {
        emit(crate::safe_format!(
            "stage=producer_receipt input_receipt_id={} {} outcome=os_key_echo_suppressed",
            receipt.input_receipt_id,
            format_origin(receipt.origin),
        ));
    }
}

fn origin_window_source(origin: NativeVideoInputOrigin) -> Option<NativeVideoWindowSource> {
    match origin {
        NativeVideoInputOrigin::Win32Key { window_source, .. }
        | NativeVideoInputOrigin::Win32AppCommand { window_source, .. }
        | NativeVideoInputOrigin::Win32MouseButton { window_source, .. }
        | NativeVideoInputOrigin::Win32MouseCleanup { window_source, .. } => Some(window_source),
        NativeVideoInputOrigin::EguiBackdrop { .. } | NativeVideoInputOrigin::Gamepad => None,
        #[cfg(test)]
        NativeVideoInputOrigin::Test => None,
    }
}

pub(crate) fn log_producer_enqueued(
    epoch: u64,
    generation: u64,
    source: NativeVideoWindowSource,
    event: &NativeVideoWindowEvent,
) {
    if !should_prepare_record() {
        return;
    }
    let Some(candidate) = candidate_event(event) else {
        return;
    };
    let Some(receipt) = event_receipt(event) else {
        return;
    };
    if let Some(origin_source) = origin_window_source(receipt.origin) {
        debug_assert_eq!(origin_source, source);
    }
    emit(crate::safe_format!(
        "stage=producer_enqueued input_receipt_id={} envelope_source={} envelope_epoch={epoch} envelope_generation={generation} {} {candidate}",
        receipt.input_receipt_id,
        source.log_word(),
        format_origin(receipt.origin),
    ));
}

pub(crate) fn log_render_gate(
    envelope: &NativeVideoWindowEventEnvelope,
    current_generation: u64,
    accepted: bool,
) {
    if !should_prepare_record() {
        return;
    }
    let Some(candidate) = candidate_event(&envelope.event) else {
        return;
    };
    let Some(receipt) = event_receipt(&envelope.event) else {
        return;
    };
    emit(crate::safe_format!(
        "stage=render_generation_gate disposition={} input_receipt_id={} render_route_sequence={} envelope_source={} envelope_epoch={} envelope_generation={} current_generation={} {} {candidate}",
        if accepted { "accepted" } else { "stale" },
        receipt.input_receipt_id,
        envelope.sequence,
        envelope.source.log_word(),
        envelope.epoch,
        envelope.generation,
        current_generation,
        format_origin(receipt.origin),
    ));
}

pub(crate) fn log_render_disposition(
    envelope: &NativeVideoWindowEventEnvelope,
    forwarded_to_app: bool,
) {
    if !should_prepare_record() {
        return;
    }
    let Some(candidate) = candidate_event(&envelope.event) else {
        return;
    };
    let Some(receipt) = event_receipt(&envelope.event) else {
        return;
    };
    emit(crate::safe_format!(
        "stage=render_disposition disposition={} input_receipt_id={} render_route_sequence={} envelope_source={} envelope_epoch={} envelope_generation={} {} {candidate}",
        if forwarded_to_app {
            "forwarded_to_app"
        } else {
            "overlay_owned"
        },
        receipt.input_receipt_id,
        envelope.sequence,
        envelope.source.log_word(),
        envelope.epoch,
        envelope.generation,
        format_origin(receipt.origin),
    ));
}

pub(crate) fn log_backdrop_observation(
    receipt: NativeVideoInputReceipt,
    virtual_key: u32,
    pressed: bool,
    repeat: bool,
) {
    if !should_prepare_record() {
        return;
    }
    if !is_comparison_key(virtual_key) {
        return;
    }
    emit(crate::safe_format!(
        "stage=backdrop_observed disposition={} input_receipt_id={} {} kind=key edge={} vk=0x{virtual_key:02X} scan=0x0000 extended=false repeat={repeat}",
        if pressed {
            "dispatch_to_app"
        } else {
            "diagnostic_only"
        },
        receipt.input_receipt_id,
        format_origin(receipt.origin),
        if pressed {
            crate::safe_format!("down")
        } else {
            crate::safe_format!("up")
        },
    ));
}

pub(crate) fn log_gamepad_observation(
    receipt: NativeVideoInputReceipt,
    virtual_key: u32,
    repeat: bool,
) {
    if !should_prepare_record() || !is_comparison_key(virtual_key) {
        return;
    }
    emit(crate::safe_format!(
        "stage=gamepad_observed disposition=dispatch_to_app input_receipt_id={} {} kind=key edge=down vk=0x{virtual_key:02X} scan=0x0000 extended=false repeat={repeat}",
        receipt.input_receipt_id,
        format_origin(receipt.origin),
    ));
}

pub(crate) fn log_app_received(event: &NativeVideoWindowEvent) {
    if !should_prepare_record() {
        return;
    }
    let Some(candidate) = candidate_event(event) else {
        return;
    };
    let Some(receipt) = event_receipt(event) else {
        return;
    };
    emit(crate::safe_format!(
        "stage=app_received input_receipt_id={} {} {candidate}",
        receipt.input_receipt_id,
        format_origin(receipt.origin),
    ));
}

pub(crate) fn log_app_key(
    receipt: NativeVideoInputReceipt,
    outcome: mimageviewer_safe_log::SafeText,
) {
    if !should_prepare_record() {
        return;
    }
    emit(crate::safe_format!(
        "stage=app_key_outcome input_receipt_id={} {} outcome={outcome}",
        receipt.input_receipt_id,
        format_origin(receipt.origin),
    ));
}

pub(crate) fn log_app_mouse(receipt: NativeVideoInputReceipt, outcome: &str) {
    if !should_prepare_record() {
        return;
    }
    emit(crate::safe_format!(
        "stage=app_mouse_outcome input_receipt_id={} {} outcome={outcome}",
        receipt.input_receipt_id,
        format_origin(receipt.origin),
    ));
}

pub(crate) fn log_app_mouse_hold_repeat(
    initial_receipt: NativeVideoInputReceipt,
    slot: &str,
    action: &str,
) {
    if !should_prepare_record() {
        return;
    }
    emit(crate::safe_format!(
        "stage=app_mouse_hold_repeat input_receipt_id={} {} slot={slot} action={action}",
        initial_receipt.input_receipt_id,
        format_origin(initial_receipt.origin),
    ));
}

pub(crate) fn classify_hook_candidate(
    message: u32,
    message_wparam: usize,
    message_lparam: isize,
) -> Option<HookCandidate> {
    // WM_KEYDOWN/UP and WM_SYSKEYDOWN/UP.
    if matches!(message, 0x0100 | 0x0101 | 0x0104 | 0x0105) {
        let virtual_key = (message_wparam & 0xff) as u32;
        if !is_comparison_key(virtual_key) {
            return None;
        }
        let raw = message_lparam as u64;
        return Some(HookCandidate::Key {
            message,
            virtual_key,
            scan_code: ((raw >> 16) & 0xff) as u16,
            extended: (raw & (1 << 24)) != 0,
            repeat: (raw & (1 << 30)) != 0,
        });
    }
    // WM_APPCOMMAND.
    if message == 0x0319 {
        let raw_command_word = ((message_lparam as u64 >> 16) & 0xffff) as u16;
        let command = raw_command_word & 0x0fff;
        if !matches!(command, 1 | 2) {
            return None;
        }
        return Some(HookCandidate::AppCommand {
            command_source_hwnd: message_wparam as u64,
            raw_command_word,
            command,
            device_flags: raw_command_word & 0xf000,
            key_state: (message_lparam as u64 & 0xffff) as u16,
        });
    }
    None
}

fn getmessage_removal(hook_wparam: usize) -> GetMessageRemoval {
    match hook_wparam {
        0 => GetMessageRemoval::NoRemove,
        1 => GetMessageRemoval::Remove,
        value => GetMessageRemoval::Unknown(value),
    }
}

pub(crate) fn log_hook_observation(hook_wparam: usize, hwnd: u64, candidate: HookCandidate) {
    if !should_prepare_record() {
        return;
    }
    let removal = match getmessage_removal(hook_wparam) {
        GetMessageRemoval::NoRemove => crate::safe_format!("NoRemove"),
        GetMessageRemoval::Remove => crate::safe_format!("Remove"),
        GetMessageRemoval::Unknown(value) => crate::safe_format!("Unknown({value})"),
    };
    match candidate {
        HookCandidate::Key {
            message,
            virtual_key,
            scan_code,
            extended,
            repeat,
        } => emit(crate::safe_format!(
            "stage=getmessage_hook removal={removal} hwnd=0x{hwnd:X} kind=key message=0x{message:04X} vk=0x{virtual_key:02X} scan=0x{scan_code:04X} extended={extended} repeat={repeat}"
        )),
        HookCandidate::AppCommand {
            command_source_hwnd,
            raw_command_word,
            command,
            device_flags,
            key_state,
        } => emit(crate::safe_format!(
            "stage=getmessage_hook removal={removal} hwnd=0x{hwnd:X} kind=appcommand command_source_hwnd=0x{command_source_hwnd:X} raw_command_word=0x{raw_command_word:04X} command={command} device_flags=0x{device_flags:04X} key_state=0x{key_state:04X}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn menu_dismiss_1335_only_mouse_button_receipts_carry_os_message_time() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::System::Threading::GetCurrentThreadId;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetMessageTime, MSG, PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostThreadMessageW, WM_APP,
        };

        // Own a real queued message on this test thread; do not depend on a
        // fresh worker thread's initial GetMessageTime value (which may be 0).
        const TEST_MESSAGE: u32 = WM_APP + 1335;
        let mut message = MSG::default();
        unsafe {
            let _ = PeekMessageW(&mut message, None, TEST_MESSAGE, TEST_MESSAGE, PM_NOREMOVE);
            PostThreadMessageW(GetCurrentThreadId(), TEST_MESSAGE, WPARAM(0), LPARAM(0)).unwrap();
            assert!(
                PeekMessageW(&mut message, None, TEST_MESSAGE, TEST_MESSAGE, PM_REMOVE).as_bool()
            );
        }
        assert_eq!(message.message, TEST_MESSAGE);
        let os_time = unsafe { GetMessageTime() as u32 };
        assert_ne!(
            os_time, 0,
            "the retrieved message must provide a nonzero OS timestamp"
        );
        assert_eq!(os_time, message.time);
        let source = NativeVideoWindowSource::Presenter;
        let button = win32_mouse_button_receipt(source, 0x1234, 0x0201, 0);
        assert_eq!(button.mouse_button_message_time, Some(os_time));
        for receipt in [
            win32_key_receipt(source, 0x1234, 0x0100),
            win32_mouse_cleanup_receipt(source, 0x1234, 0x0215),
            egui_backdrop_receipt(egui::ViewportId::ROOT),
            gamepad_receipt(),
            test_receipt(1335),
            win32_app_command_receipt(
                source,
                0x1234,
                0,
                1 << 16,
                NativeAppCommandDelivery {
                    in_send_flags: 0,
                    dispatching: false,
                    outer: None,
                    pump_frame: None,
                    paired_receipt: None,
                },
            ),
        ] {
            assert_eq!(receipt.mouse_button_message_time, None);
        }
    }

    #[test]
    fn hook_classifier_filters_unrelated_keys_and_commands() {
        assert!(classify_hook_candidate(0x0100, 0x41, 0).is_none());
        assert!(classify_hook_candidate(0x0319, 0, 3_isize << 16).is_none());
        assert!(matches!(
            classify_hook_candidate(0x0101, 0xA6, 0),
            Some(HookCandidate::Key {
                virtual_key: 0xA6,
                message: 0x0101,
                ..
            })
        ));
    }

    #[test]
    fn getmessage_hook_removal_values_stay_distinct() {
        assert_eq!(getmessage_removal(0), GetMessageRemoval::NoRemove);
        assert_eq!(getmessage_removal(1), GetMessageRemoval::Remove);
        assert_eq!(getmessage_removal(7), GetMessageRemoval::Unknown(7));
    }

    #[test]
    fn debug_env_false_spellings_stay_disabled() {
        for value in ["", "0", "false", "FALSE", "off", "No", "  false  "] {
            assert!(!debug_env_value_enabled(value), "value={value:?}");
        }
        for value in ["1", "true", "on", "yes", "trace"] {
            assert!(debug_env_value_enabled(value), "value={value:?}");
        }
    }

    #[test]
    fn app_command_classifier_preserves_device_and_key_state_bits() {
        let lparam = ((0x8002_u32 << 16) | 0x0005) as isize;
        assert_eq!(
            classify_hook_candidate(0x0319, 0xCAFE, lparam),
            Some(HookCandidate::AppCommand {
                command_source_hwnd: 0xCAFE,
                raw_command_word: 0x8002,
                command: 2,
                device_flags: 0x8000,
                key_state: 0x0005,
            })
        );
    }

    #[test]
    fn app_command_receipt_keeps_receiver_and_command_source_hwnds() {
        let delivery = NativeAppCommandDelivery {
            in_send_flags: 0,
            dispatching: true,
            outer: None,
            pump_frame: Some(NativePumpFrameKind::Dispatch),
            paired_receipt: None,
        };
        let receipt = win32_app_command_receipt(
            NativeVideoWindowSource::Presenter,
            0x1111,
            0x2222,
            ((0x4001_u32 << 16) | 0x000C) as isize,
            delivery,
        );
        assert!(matches!(
            receipt.origin,
            NativeVideoInputOrigin::Win32AppCommand {
                window_source: NativeVideoWindowSource::Presenter,
                receiver_hwnd: 0x1111,
                command_source_hwnd: 0x2222,
                raw_command_word: 0x4001,
                command: 1,
                device_flags: 0x4000,
                key_state: 0x000C,
                delivery: actual_delivery,
            } if actual_delivery == delivery
        ));
    }

    #[test]
    fn app_command_delivery_classifies_known_routes_without_claiming_a_nested_send() {
        let outer = Some(NativeWindowMessage {
            hwnd: 0x1111,
            message: 0x0101,
        });
        let modal_outer = Some(NativeWindowMessage {
            hwnd: 0x1111,
            message: 0x0112, // WM_SYSCOMMAND can enter USER32's move/size modal loop.
        });
        for (in_send_flags, dispatching, outer, expected) in [
            (0, true, None, "queued"),
            (0, true, outer, "queued"),
            (0, false, outer, "nested"),
            (0, false, modal_outer, "nested"),
            (1, false, None, "sent_cross_thread"),
            (2, false, outer, "sent_cross_thread"),
            (4, false, None, "sent_cross_thread"),
            (8, false, None, "sent_cross_thread"),
            (9, false, outer, "sent_cross_thread"),
            (0, false, None, "unknown"),
            (0x8000_0000, false, outer, "nested"),
        ] {
            let delivery = NativeAppCommandDelivery {
                in_send_flags,
                dispatching,
                outer,
                pump_frame: None,
                paired_receipt: None,
            };
            assert_eq!(
                app_command_delivery_label(delivery),
                expected,
                "{delivery:?}"
            );
        }
    }

    #[test]
    fn app_command_log_fields_keep_raw_flags_dispatch_and_outer_message_for_both_sources() {
        for source in [
            NativeVideoWindowSource::Presenter,
            NativeVideoWindowSource::Hud,
        ] {
            let receipt = win32_app_command_receipt(
                source,
                0x2222,
                0x3333,
                ((0x8001_u32 << 16) | 0x0005) as isize,
                NativeAppCommandDelivery {
                    in_send_flags: 0,
                    dispatching: false,
                    outer: Some(NativeWindowMessage {
                        hwnd: 0x1111,
                        message: 0x0101,
                    }),
                    pump_frame: None,
                    paired_receipt: None,
                },
            );
            assert_eq!(
                format_origin(receipt.origin).as_str(),
                format!(
                    "origin=win32_appcommand window_source={source:?} receiver_hwnd=0x2222 command_source_hwnd=0x3333 raw_command_word=0x8001 command=1 device_flags=0x8000 key_state=0x0005 in_send_flags=0x00000000 dispatching=false outer_hwnd=0x1111 outer_message=0x0101 pump_frame=none delivery=nested"
                )
            );
            let receipt = win32_app_command_receipt(
                source,
                0x2222,
                0x3333,
                1 << 16,
                NativeAppCommandDelivery {
                    in_send_flags: 0x8000_0001,
                    dispatching: false,
                    outer: None,
                    pump_frame: None,
                    paired_receipt: None,
                },
            );
            assert!(format_origin(receipt.origin).as_str().ends_with(
                "in_send_flags=0x80000001 dispatching=false outer_hwnd=none outer_message=none pump_frame=none delivery=sent_cross_thread"
            ));
        }
    }

    #[test]
    fn native_message_scopes_restore_outer_calls_and_distinguish_same_message_reentry() {
        let outer = NativeWindowMessage {
            hwnd: 0x1111,
            message: 0x0101,
        };
        {
            let _dispatch = begin_native_message_dispatch(outer.hwnd, outer.message, 0, 0);
            let key_up = enter_native_wnd_proc(outer.hwnd, outer.message, 0, 0);
            assert!(key_up.dispatching);
            {
                let nested = enter_native_wnd_proc(0x2222, 0x0319, 0, 0);
                assert_eq!(
                    nested.app_command_delivery(0),
                    NativeAppCommandDelivery {
                        in_send_flags: 0,
                        dispatching: false,
                        outer: Some(outer),
                        pump_frame: Some(NativePumpFrameKind::Dispatch),
                        paired_receipt: None,
                    }
                );
            }
            assert_eq!(WNDPROC_MESSAGE.get(), Some(outer));
            {
                // A nested pump can dispatch another queued command while KEYUP
                // remains on the stack. That command still owns its queue entry.
                let _nested_dispatch = begin_native_message_dispatch(0x2222, 0x0319, 0, 0);
                let queued = enter_native_wnd_proc(0x2222, 0x0319, 0, 0);
                assert!(queued.dispatching);
                assert_eq!(queued.outer, Some(outer));
                let reentry = enter_native_wnd_proc(0x2222, 0x0319, 0, 0);
                assert!(!reentry.dispatching);
                assert_eq!(
                    reentry.outer,
                    Some(NativeWindowMessage {
                        hwnd: 0x2222,
                        message: 0x0319
                    })
                );
            }
            assert_eq!(WNDPROC_MESSAGE.get(), Some(outer));
            // The outer DispatchMessage has already entered KEYUP once.
            let reentry = enter_native_wnd_proc(outer.hwnd, outer.message, 0, 0);
            assert!(!reentry.dispatching);
        }
        assert_eq!(WNDPROC_MESSAGE.get(), None);
        assert!(PUMP_FRAME.get().is_none());
        let outside = enter_native_wnd_proc(0x2222, 0x0319, 0, 0);
        assert_eq!(
            app_command_delivery_label(outside.app_command_delivery(0)),
            "unknown"
        );
    }

    #[test]
    fn native_dispatch_identity_requires_both_hwnd_and_message() {
        let _dispatch = begin_native_message_dispatch(0x1111, 0x0319, 0, 0);
        {
            let wrong_window = enter_native_wnd_proc(0x2222, 0x0319, 0, 0);
            assert!(!wrong_window.dispatching);
        }
        {
            let wrong_message = enter_native_wnd_proc(0x1111, 0x0101, 0, 0);
            assert!(!wrong_message.dispatching);
        }
        let matching = enter_native_wnd_proc(0x1111, 0x0319, 0, 0);
        assert!(matching.dispatching);
    }

    #[test]
    fn browser_key_echo_frames_restore_and_ignore_debug_setting_and_cap() {
        // Each setting gets a fresh OnceLock without mutating this process's
        // environment or logger state alongside unrelated parallel tests.
        const CHILD: &str = "MIV_BROWSER_KEY_ECHO_FRAME_TEST";
        if let Ok(setting) = std::env::var(CHILD) {
            assert_eq!(is_enabled(), setting != "off");
            if setting == "capped" {
                TRACE_CAP_REPORTED.store(true, Ordering::Release);
            }
            let observe = || {
                let scope = enter_native_wnd_proc(0x1111, 0x0319, 0x1111, 1 << 16);
                scope.app_command_delivery(0)
            };
            assert!(!observe().can_pair_os_key_echo());
            {
                let _peek = begin_native_message_peek();
                assert_eq!(app_command_delivery_label(observe()), "during_peek");
                assert!(observe().can_pair_os_key_echo());
                {
                    let _translate =
                        begin_native_message_translate(0x1111, 0x0100, 0xA6, 0x016A0001);
                    assert_eq!(app_command_delivery_label(observe()), "during_translate");
                    assert!(observe().can_pair_os_key_echo());
                    let message = PUMP_FRAME.get().unwrap().message.unwrap();
                    assert_eq!(
                        (
                            message.message.hwnd,
                            message.message.message,
                            message.wparam,
                            message.lparam
                        ),
                        (0x1111, 0x0100, 0xA6, 0x016A0001)
                    );
                }
                {
                    let _dispatch = begin_native_message_dispatch(0x1111, 0x0319, 0x1111, 1 << 16);
                    {
                        let wrong_params = enter_native_wnd_proc(0x1111, 0x0319, 0x2222, 1 << 16);
                        assert!(!wrong_params.dispatching);
                        assert!(!wrong_params.app_command_delivery(0).can_pair_os_key_echo());
                    }
                    let queued = observe();
                    assert!(queued.dispatching);
                    assert_eq!(app_command_delivery_label(queued), "queued");
                    assert!(!queued.can_pair_os_key_echo());
                    assert!(!observe().dispatching, "same message reentry is not queued");
                }
                assert_eq!(app_command_delivery_label(observe()), "during_peek");
                assert!(observe().can_pair_os_key_echo());
            }
            assert!(PUMP_FRAME.get().is_none());
            assert!(WNDPROC_MESSAGE.get().is_none());
            assert!(!observe().can_pair_os_key_echo());
            return;
        }
        for setting in ["off", "on", "capped"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "mouse_seek_debug::tests::browser_key_echo_frames_restore_and_ignore_debug_setting_and_cap", "--nocapture"])
                .env(CHILD, setting)
                .env(TRACE_ENV, if setting == "off" { "0" } else { "1" })
                .output().unwrap();
            assert!(
                output.status.success(),
                "{setting}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "child test must actually run"
            );
        }
    }

    #[test]
    fn browser_key_echo_log_keeps_paired_receipt_and_frame() {
        let receipt = win32_app_command_receipt(
            NativeVideoWindowSource::Presenter,
            0x1111,
            0x1111,
            1 << 16,
            NativeAppCommandDelivery {
                in_send_flags: 0,
                dispatching: false,
                outer: None,
                pump_frame: Some(NativePumpFrameKind::Peek),
                paired_receipt: Some(42),
            },
        );
        assert!(
            format_origin(receipt.origin)
                .as_str()
                .ends_with("pump_frame=peek delivery=os_key_echo paired_receipt=42")
        );
    }

    #[test]
    fn routed_win32_origin_exposes_its_window_source() {
        let receipt = win32_key_receipt(NativeVideoWindowSource::Hud, 0x1234, 0x0100);
        assert_eq!(
            origin_window_source(receipt.origin),
            Some(NativeVideoWindowSource::Hud)
        );
    }
}
